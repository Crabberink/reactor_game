use crate::voxels::protocol::Chunk;
use crate::voxels::server::{spawn_chunk, spawn_chunk_entities_from_data};
use crate::voxels::shared::ChunkMap;
use crate::voxels::{ChunkPos};
use crate::{voxels::{self, world_to_chunk}, world_generation, LoadingState};
use avian3d::prelude::Position;
use bevy::tasks::futures::check_ready;
use bevy::tasks::{AsyncComputeTaskPool, IoTaskPool, Task};
use bevy::{platform::collections::HashSet, prelude::*};
use lightyear::prelude::{ControlledBy, ReplicateLike, Replicated, ReplicationSender, VisibilityExt};
use std::collections::VecDeque;
use arc_bytes::ArcBytes;
use bevy::world_serialization::serde::{DynamicWorldSerializer};
use crate::blockdefs::SharedBlockRegistry;
use crate::saving::chunks::{ChunkKey, ChunkSaveQueue};
use crate::saving::{WorldStore};
use crate::voxels::entities::BlockEntityMap;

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
struct ChunkGenTask { pos: ChunkPos, task: Task<Result<(Chunk, Option<ArcBytes<'static>>), ()>> }

#[derive(Resource, Default, Deref, DerefMut)]
struct InFlight(HashSet<ChunkPos>);

const MAX_IN_FLIGHT: usize = 32;

fn update_loaded_chunks(
    shared_block_registry: Res<SharedBlockRegistry>,
    store: Res<WorldStore>,
    save_queue: Res<ChunkSaveQueue>,
    clients: Query<Entity, With<ReplicationSender>>,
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

        if let Some(save) = save_queue.get(&ChunkKey::new(pos))  {
            let chunk = Chunk::from_save(save, pos, &registry).expect("New ChunkSave should be valid.");

            let chunk_entity = spawn_chunk(chunk, clients, &mut commands);

            let entities_bytes = save.get_entities();
            spawn_chunk_entities_from_data(entities_bytes, chunk_entity, &mut commands);
        };

        let load_task = io_task_pool.spawn(async move {
            match store.get(ChunkKey { dim: 0, pos }) {
                // There is a saved chunk
                Ok(Some(save)) => {
                    let entities = save.get_entities();

                    match Chunk::from_save(&save, pos, &registry) {
                        Ok(chunk) => Ok((chunk, entities)),
                        Err(err) => {
                            error!("Failed to load chunk {pos}: {:?}, regenerating", err);

                            let gen_task = AsyncComputeTaskPool::get().spawn(async move {
                                world_generation::generate_chunk(pos, &registry)
                            });

                            return Ok((gen_task.await, None));
                        }
                    }
                },
                // There is no saved chunk
                Ok(None) => {
                    let gen_task = AsyncComputeTaskPool::get().spawn(async move {
                        world_generation::generate_chunk(pos, &registry)
                    });

                    return Ok((gen_task.await, None));
                },
                // There was an error retrieving the chunk
                Err(e) => {
                    match e {
                        redb::Error::Corrupted(e) => panic!("Save is corrupted: {e}"),
                        redb::Error::LockPoisoned(e) => panic!("Save Lock is poisoned: {:?}", e),
                        redb::Error::TableTypeMismatch(e) => panic!("Save Chunk TableType mismatch: {:?}", e),
                        redb::Error::TypeDefinitionChanged(e) => panic!("Save Chunk TypeDefinition mismatch: {:?}", e),
                        redb::Error::WouldBlock => return Err(()),
                        e => panic!("Unexpected error during chunk loading: {e}")
                    }
                }
            }
        });

        commands.spawn(ChunkGenTask { pos, task: load_task });
        in_flight.insert(pos);
    }

    loaded.chunks.retain(|pos, chunk_entity| {
        if desired.contains(pos) { return true; }

        let chunk_entity = chunk_entity.clone();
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

            let mut chunk_save_queue = world.resource_mut::<ChunkSaveQueue>();
            let save = chunk.to_save(&block_registry).with_entities(bytes.ok());
            chunk_save_queue.add_save(ChunkKey::new(pos), save);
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
        let Some(gen_result) = check_ready(&mut handle.task) else { continue };
        let Ok((chunk, entity_data)) = gen_result else {
            warn!("Skipped chunk at due to load error.");
            continue;
        };

        in_flight.remove(&handle.pos);
        commands.entity(e).despawn();

        let entity = spawn_chunk(chunk, clients, &mut commands);
        spawn_chunk_entities_from_data(entity_data, entity, &mut commands);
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