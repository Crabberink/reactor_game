use arc_bytes::ArcBytes;
use crate::voxels::Chunk;
use bevy::app::App;
use bevy::asset::AssetServer;
use bevy::ecs::entity::EntityHashMap;
use bevy::log::{error, info};
use bevy::prelude::{AppTypeRegistry, Commands, Entity, Plugin, Query, With, World};
use bevy::world_serialization::serde::WorldDeserializer;
use lightyear::prelude::{NetworkTarget, Replicate, ReplicationSender, VisibilityExt};
use crate::voxels::entities::BlockEntityPlugin;
use serde::de::*;

pub struct ServerVoxelsPlugin;

impl Plugin for ServerVoxelsPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(BlockEntityPlugin);
    }
}

pub fn spawn_chunk(
    chunk: Chunk,
    clients: Query<Entity, With<ReplicationSender>>,
    commands: &mut Commands,
) -> Entity {
    let chunk = commands.spawn((
        chunk,
        // Everyone for now
        Replicate::to_clients(NetworkTarget::All),
    )).id();

    for entity in clients.iter() {
        commands.lose_visibility(chunk, entity);
    }

    chunk
}

pub fn spawn_chunk_entities_from_data(entity_data: Option<ArcBytes<'static>>, chunk_entity: Entity, commands: &mut Commands) {
    let e = chunk_entity;
    let Some(data) = entity_data else { return };

    commands.queue(move |world: &mut World| {
        let type_registry = world.resource::<AppTypeRegistry>().clone();
        let mut asset_server = world.resource::<AssetServer>().clone();

        let mut deserializer = rmp_serde::Deserializer::new(data.as_slice());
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