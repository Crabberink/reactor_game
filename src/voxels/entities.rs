use std::time::Duration;
use bevy::ecs::reflect::ReflectCommandExt;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::time::common_conditions::on_timer;
use lightyear::prelude::{AppComponentExt, NetworkTarget, Replicate};
use serde::{Deserialize, Serialize};
use crate::block_id_palette;
use crate::blockdefs::{BlockId, BlockPrefabRegistry, BlockRegistry};
use crate::voxels::{world_to_chunk, BlockPos, VoxelWorld, block_to_chunk, block_to_world, block_to_chunk_local, VOXEL_SIZE};
use crate::voxels::protocol::Chunk;
use crate::voxels::shared::ChunkMap;

pub struct BlockEntityPlugin;
impl Plugin for BlockEntityPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(handle_block_entity_added);
        app.add_observer(handle_block_entity_removed);

        app.register_required_components::<Chunk, BlockEntityMap>();

        app.add_systems(FixedUpdate, test_block_entity_system.run_if(on_timer(Duration::from_secs_f32(1.0))));
    }
}

#[derive(Component, Reflect, Serialize, Deserialize, Debug, Copy, Clone)]
#[reflect(Component)]
pub struct TestBlockEntityComponent {
    pub dist: i32,
}

fn test_block_entity_system(
    block_registry: Res<BlockRegistry>,
    query: Query<(&BlockEntity, &TestBlockEntityComponent)>,
    mut voxel_world: VoxelWorld,
) {
    block_id_palette!(block_registry, {
		"rg_air" => air_id,
	});

    for (block_entity, test_entity) in query.iter() {
        voxel_world.set_block(block_entity.pos - IVec3::new(0, test_entity.dist, 0), air_id);
    }
}

#[derive(Component, Serialize, Deserialize, Default, Clone, PartialEq, Debug, Deref, DerefMut)]
pub struct BlockEntityMap(pub HashMap<BlockPos, Entity>);

pub(super) fn spawn_block_entity(
    commands: &mut Commands,
    prefabs: &BlockPrefabRegistry,
    pos: BlockPos,
    id: BlockId,
    chunk: Entity,
) {
    let mut entity = commands.spawn((BlockEntity { pos }));

    for c in prefabs.0.get(&id).into_iter().flatten() {
        if let Ok(cloned_comp) = c.reflect_clone() {
            entity.insert_reflect(cloned_comp);
        }
    }
}

fn handle_block_entity_added(
    trigger: On<Add<BlockEntity>>,
    q: Query<&BlockEntity>,
    chunk_map: Res<ChunkMap>,
    mut entity_maps: Query<&mut BlockEntityMap>,
    mut commands: Commands,
) {
    info!("Added block entity");

    let Ok(entity) = q.get(trigger.entity) else { return };
    let Some(chunk_entity) = chunk_map.chunks.get(&block_to_chunk(entity.pos)) else { return };
    let Ok(mut map) = entity_maps.get_mut(*chunk_entity) else {
        error!("Chunk entity with no block map: {chunk_entity}");
        return
    };

    map.0.insert(entity.pos, trigger.entity);
    commands.entity(trigger.entity)
        .insert(ChildOf(*chunk_entity))
        .insert(Replicate::to_clients(NetworkTarget::All));
}

fn handle_block_entity_removed(
    trigger: On<Remove<BlockEntity>>,
    q: Query<&BlockEntity>,
    chunk_map: Res<ChunkMap>,
    mut entity_maps: Query<&mut BlockEntityMap>,
) {
    let Ok(entity) = q.get(trigger.entity) else { return };
    let Some(chunk_entity) = chunk_map.chunks.get(&block_to_chunk(entity.pos)) else { return };
    let Ok(mut map) = entity_maps.get_mut(*chunk_entity) else {
        error!("Chunk entity with no block map: {chunk_entity}");
        return
    };

    map.0.remove(&entity.pos);
}

#[derive(Component, Reflect, Serialize, Deserialize, Clone)]
#[reflect(Component)]
pub struct BlockEntity {
    pub pos: BlockPos,
}

impl BlockEntity {
    pub fn entity_transform(&self) -> Transform {
        // Block entities are children of their chunk, so they need to be offset by their local pos
        let local_translate = block_to_world(block_to_chunk_local(self.pos));

        Transform::from_translation(local_translate + Vec3::splat(VOXEL_SIZE / 2.0))
    }
}