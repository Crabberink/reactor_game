use std::time::Duration;
use bevy::ecs::reflect::ReflectCommandExt;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::time::common_conditions::on_timer;
use serde::{Deserialize, Serialize};
use crate::block_id_palette;
use crate::blockdefs::{BlockId, BlockPrefabRegistry, BlockRegistry};
use crate::voxels::{BlockPos, VoxelWorld};

pub struct BlockEntityPlugin;
impl Plugin for BlockEntityPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BlockEntityMap>();

        app.add_observer(handle_block_entity_added);
        app.add_observer(handle_block_entity_removed);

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

#[derive(Resource, Serialize, Deserialize, Default, Clone, PartialEq, Debug, Deref, DerefMut)]
pub struct BlockEntityMap(pub HashMap<BlockPos, Entity>);

pub(super) fn spawn_block_entity(
    commands: &mut Commands,
    prefabs: &BlockPrefabRegistry,
    pos: BlockPos,
    id: BlockId,
    chunk: Entity,
) {
    let mut entity = commands.spawn((BlockEntity { pos }, ChildOf(chunk)));

    for c in prefabs.0.get(&id).into_iter().flatten() {
        if let Ok(cloned_comp) = c.reflect_clone() {
            entity.insert_reflect(cloned_comp);
        }
    }
}

fn handle_block_entity_added(
    trigger: On<Add<BlockEntity>>,
    q: Query<&BlockEntity>,
    mut map: ResMut<BlockEntityMap>,
) {
    info!("handle_block_entity_added");
    let Ok(entity) = q.get(trigger.entity) else { return };

    map.0.insert(entity.pos, trigger.entity);
}

fn handle_block_entity_removed(
    trigger: On<Remove<BlockEntity>>,
    q: Query<&BlockEntity>,
    mut map: ResMut<BlockEntityMap>,
) {
    let Ok(entity) = q.get(trigger.entity) else { return };

    if map.0.get(&entity.pos) != Some(&trigger.entity) {
        return;
    }

    map.0.remove(&entity.pos);
}

#[derive(Component, Reflect, Serialize, Deserialize, Clone)]
pub struct BlockEntity {
    pub pos: BlockPos,
}