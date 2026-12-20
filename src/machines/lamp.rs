use bevy::prelude::*;
use lightyear::prelude::AppComponentExt;
use serde::{Deserialize, Serialize};
use crate::voxels::entities::BlockEntity;
use crate::voxels::{block_to_world, VOXEL_SIZE, block_to_chunk_local};

pub struct ClientLampPlugin;

impl Plugin for ClientLampPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(on_light_block_added);
    }
}

pub struct LampProtocolPlugin;
impl Plugin for LampProtocolPlugin {
    fn build(&self, app: &mut App) {
        app.component::<LightBlockEntityComponent>().replicate();
    }
}

#[derive(Component, Reflect, Serialize, Deserialize, Debug, Copy, Clone)]
#[reflect(Component)]
pub struct LightBlockEntityComponent;

fn on_light_block_added(
    trigger: On<Add<LightBlockEntityComponent>>,
    block_entities: Query<&BlockEntity>,
    mut commands: Commands,
) {
    let Ok(block_entity) = block_entities.get(trigger.entity) else { warn!("No block entity on light block!"); return };

    info!("Block pos {}, world pos: {}", block_entity.pos, block_to_world(block_entity.pos));

    commands.entity(trigger.entity)
        .insert((
            PointLight {
                color: Color::srgb(1.0, 0.99, 0.87),
                intensity: 10000.0,
                radius: VOXEL_SIZE / 2.0,
                range: 7.0,
                ..Default::default()
            },
            block_entity.entity_transform()
        ));
}