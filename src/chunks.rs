use crate::voxels::protocol::Chunk;
use crate::voxels::server::spawn_chunk;
use crate::voxels::shared::ChunkMap;
use crate::voxels::{CHUNK_SIZE, ChunkPos};
use crate::{block_id_palette, blockdefs::BlockRegistry, voxels::{self, world_to_chunk}, world_generation, LoadingState};
use avian3d::prelude::Position;
use bevy::tasks::futures::check_ready;
use bevy::tasks::{AsyncComputeTaskPool, IoTaskPool, Task};
use bevy::{platform::collections::HashSet, prelude::*};
use lightyear::prelude::{ControlledBy, ReplicateLike, Replicated, ReplicationSender, VisibilityExt};
use std::collections::VecDeque;
use std::thread::spawn;
use bevy::log::tracing;
use bevy::log::tracing_subscriber::registry;
use bevy::reflect::TypeRegistry;
use bevy::world_serialization::serde::{DynamicWorldSerializer, WorldDeserializer};
use lightyear::utils::collections::EntityHashMap;
use crate::blockdefs::SharedBlockRegistry;
use crate::saving::chunks::{ChunkKey, ChunkSave};
use crate::saving::WorldStore;
use crate::voxels::entities::BlockEntityMap;
use serde::de::DeserializeSeed;

pub struct ServerChunksPlugin;

impl Plugin for ServerChunksPlugin {
	fn build(&self, app: &mut App) {
        app
            .add_systems(Update,
                (update_loaded_chunks, collect_generated_chunks).chain()
                .before(voxels::mesh::queue_generate_chunk_mesh)
                .before(voxels::collision::shared::queue_generate_chunk_collider)
                .run_if(in_state(LoadingState::Loaded)
            ));

        app.add_systems(Update, (update_player_pending_chunks, update_visible_chunks).chain());
        app.add_observer(hide_chunks_for_new_client);

        app.init_resource::<InFlight>();
	}
}

#[derive(Component, Default)]
pub struct ChunkStream {
    center: Option<ChunkPos>,
    pending: VecDeque<ChunkPos>,
    visible: HashSet<ChunkPos>,
    hiding: HashSet<ChunkPos>,
}

#[derive(Component)]
pub struct ChunkLoader {
    pub range: i32,
    pub last_chunk_pos: Option<IVec3>,
}

impl ChunkLoader {
    pub fn of_range(range: i32) -> ChunkLoader {
        ChunkLoader { range, last_chunk_pos: None }
    }
}

#[derive(Component)]
struct ChunkGenTask { pos: ChunkPos, task: Task<(Chunk, Option<Vec<u8>>)> }

#[derive(Resource, Default, Deref, DerefMut)]
struct InFlight(HashSet<ChunkPos>);

const MAX_IN_FLIGHT: usize = 32;

fn update_loaded_chunks(
    shared_block_registry: Res<SharedBlockRegistry>,
    store: Res<WorldStore>,
    mut loaded: ResMut<ChunkMap>,
    mut in_flight: ResMut<InFlight>,
    mut loaders: Query<(&Position, &mut ChunkLoader)>,
    mut streams: Query<&mut ChunkStream>,
    mut commands: Commands,
) {
    let mut desired: HashSet<IVec3> = HashSet::new();

    for (position, mut loader) in loaders.iter_mut() {
        let current_chunk = world_to_chunk(position.0);

        loader.last_chunk_pos = Some(current_chunk);

        desired.extend(chunks_in_range(current_chunk, loader.range));
    }

    let io_task_pool = IoTaskPool::get();

    let mut chunks_to_queue: Vec<ChunkPos> = desired.iter()
        .filter(|p| !loaded.chunks.contains_key(*p) && !in_flight.contains(*p))
        .copied()
        .collect();

    chunks_to_queue.sort_by_key(|p| {
        loaders.iter()
            .map(|(pos, _)| (*p - world_to_chunk(pos.0)).length_squared())
            .min()
            .unwrap_or(i32::MAX)
    });

    for &pos in chunks_to_queue.iter().take(MAX_IN_FLIGHT.saturating_sub(in_flight.len())) {
        let store = store.clone();
        let registry = shared_block_registry.clone();

        let load_task = io_task_pool.spawn(async move {
            match store.get(ChunkKey { dim: 0, pos }) {
                Ok(Some(mut save)) => {
                    let entities = save.take_entities();

                    match Chunk::from_save(save, pos, &registry) {
                        Ok(chunk) => (chunk, entities),
                        Err(err) => {
                            error!("Failed to load chunk {pos}: {:?}, regenerating", err);

                            let gen_task = AsyncComputeTaskPool::get().spawn(async move {
                                world_generation::generate_chunk(pos, &registry)
                            });

                            return (gen_task.await, None);
                        }
                    }
                },
                _ => {
                    let gen_task = AsyncComputeTaskPool::get().spawn(async move {
                        world_generation::generate_chunk(pos, &registry)
                    });

                    return (gen_task.await, None);
                }
            }
        });

        commands.spawn(ChunkGenTask { pos, task: load_task });
        in_flight.insert(pos);
    }

    loaded.chunks.retain(|pos, chunk_entity| {
        if desired.contains(pos) { return true; }

        let chunk_entity = chunk_entity.clone();
        let store = store.clone();
        let pos = *pos;

        commands.queue(move |world: &mut World| {
            let Some(chunk) = world
                .get_entity_mut(chunk_entity)
                .ok()
                .and_then(|mut e| e.take::<Chunk>()) else { return; };

            let Some(entity_map) = world
                .get_entity_mut(chunk_entity)
                .ok()
                .and_then(|mut e| e.take::<BlockEntityMap>()) else { return; };

            let type_registry = world.resource::<AppTypeRegistry>().read();

            let dyn_world = DynamicWorldBuilder::from_world(world, &type_registry)
                .deny_component::<ChildOf>()
                .deny_component::<ReplicateLike>()
                .deny_component::<Replicated>()
                .extract_entities(entity_map.values().map(|e| e.clone()))
                .build();

            let serializer = DynamicWorldSerializer::new(&dyn_world, &type_registry);
            let bytes = rmp_serde::to_vec(&serializer);

            drop(type_registry);

            let block_registry = world.resource::<SharedBlockRegistry>().clone();

            if let Ok(chunk_entity) = world.get_entity_mut(chunk_entity) {
                chunk_entity.despawn();
            }

            IoTaskPool::get().spawn(async move {
                let save = chunk.to_save(&block_registry).with_entities(bytes.ok());

                store.put_many(&[(
                    ChunkKey {
                        dim: 0,
                        pos,
                    },
                    save
                )]).expect("Write should succeed");
            }).detach();
        });

        for mut s in &mut streams {
            s.visible.remove(&pos);
        }

        false
    });
}

fn collect_generated_chunks(
    mut tasks: Query<(Entity, &mut ChunkGenTask)>,
    mut in_flight: ResMut<InFlight>,
    clients: Query<Entity, With<ReplicationSender>>,
    mut commands: Commands,
) {
    for (e, mut handle) in tasks.iter_mut().take(8) {
        let Some((chunk, entity_data)) = check_ready(&mut handle.task) else { continue };

        in_flight.remove(&handle.pos);
        commands.entity(e).despawn();

        spawn_chunk(chunk, clients, &mut commands);
        if let Some(entity_data) = entity_data {
            commands.queue(move |world: &mut World| {
                let type_registry = world.resource::<AppTypeRegistry>().clone();
                let mut asset_server = world.resource::<AssetServer>().clone();

                let mut deserializer = rmp_serde::Deserializer::new(entity_data.as_slice());
                let world_deserializer = WorldDeserializer {
                    type_registry: &type_registry.read(),
                    load_from_path: &mut asset_server,
                };

                let Ok(dynamic_world) = world_deserializer.deserialize(&mut deserializer) else {
                    error!("Failed to deserialize chunk entities for {e:?}");
                    return;
                };

                if dynamic_world.entities.len() > 0 {
                    info!("Dynamic world has {} entities", dynamic_world.entities.len());
                    for entity in dynamic_world.entities.iter() {
                        info!("Entity {e:?} has {} components", entity.components.len());

                        for comp in entity.components.iter() {
                            info!("Comp {comp:?}");
                        }
                    }
                }

                let mut entity_map = EntityHashMap::default();

                if let Err(err) = dynamic_world.write_to_world(world, &mut entity_map) {
                    error!("Failed to load chunk entities for {e:?}: {err}");
                    return;
                }

                if entity_map.len() > 0 { info!("Loaded chunk entities amount {}", entity_map.len()); }
            });
        }
    }
}

pub const CHUNK_STREAM_RANGE: i32 = 5;

fn update_player_pending_chunks(
    mut players: Query<(&mut ChunkStream, &ChunkLoader, &Position)>,
) {
    players.par_iter_mut().for_each(|(mut stream, loader, pos)| {
        let old_center = stream.center;
        let new_center = world_to_chunk(pos.0);
        if old_center == Some(new_center) { return; }
        stream.center = Some(new_center);

        let mut wanted = chunks_in_range(new_center, loader.range);
        wanted.retain(|c| { !stream.visible.contains(c) });

        let mut add: Vec<_> = wanted.iter().copied().collect();
        add.sort_by_key(|c| { (c - new_center).length_squared() });

        stream.pending = add.into();

        let keep = chunks_in_range(new_center, loader.range + 1);
        let to_hide: HashSet<_> = stream.visible.difference(&keep).cloned().collect();

        stream.hiding = to_hide;
    });
}

const SIMULTANEOUS_VISIBILITY_CHANGE: i32 = 10;

fn update_visible_chunks(
    chunk_map: Res<ChunkMap>,
    mut players: Query<(&ControlledBy, &mut ChunkStream)>,
    mut commands: Commands,
) {
    for (controlled_by, mut stream) in &mut players {
        for _ in 0..SIMULTANEOUS_VISIBILITY_CHANGE {
            let Some(pos) = stream.pending.pop_front() else { break };

            let Some(chunk) = chunk_map.chunks.get(&pos) else {
                stream.pending.push_back(pos); // It might just not be loaded yet, put it back in the queue
                continue;
            };

            commands.gain_visibility(*chunk, controlled_by.owner);
            stream.visible.insert(pos);
        }

        //idk man
        let stream = &mut *stream;

        for &pos in stream.hiding.iter() {
            stream.visible.remove(&pos);

            let Some(chunk) = chunk_map.chunks.get(&pos) else { continue };

            commands.lose_visibility(*chunk, controlled_by.owner);
        }

        stream.hiding.clear();
    }
}

fn hide_chunks_for_new_client(
    trigger: On<Add<ReplicationSender>>,
    chunks: Query<Entity, With<Chunk>>,
    mut commands: Commands,
) {
    for chunk in &chunks {
        commands.lose_visibility(chunk, trigger.entity);
    }
}

fn chunks_in_range(position: ChunkPos, range: i32) -> HashSet<ChunkPos> {
    let mut desired: HashSet<IVec3> = HashSet::new();

    let range_sq = range * range;

    for x in -range..=range {
        for y in -range..=range {
            for z in -range..=range {
                let offset = ChunkPos::new(x,y,z);

                if offset.length_squared() > range_sq { continue; }

                desired.insert(position + IVec3::new(x, y, z));
            }
        }
    }

    desired
}