use crate::player::client::ClientPlayerPlugin;
use crate::voxels::client::ClientVoxelsPlugin;
use avian3d::parry::glamx::Vec3;
use bevy::app::{App, Plugin, Startup};
use bevy::light::DirectionalLight;
use bevy::prelude::*;
use crate::graphics::GraphicsPlugin;
use crate::machines::client::ClientMachinesPlugin;

pub struct ClientPlugin;

impl Plugin for ClientPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, setup);

        app.add_plugins(GraphicsPlugin);
        app.add_plugins(ClientPlayerPlugin);
        app.add_plugins(ClientVoxelsPlugin);
        app.add_plugins(ClientMachinesPlugin);
    }
}

fn setup(
    mut commands: Commands,
) {
    commands.spawn((
        // DirectionalLight {
        //     contact_shadows_enabled: false,
        //     shadow_maps_enabled: false,
        //     ..default()
        // },
        Transform::from_xyz(-4.0, 8.0, -4.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    commands.spawn((
        PointLight {
            color: Color::srgb(1.0, 0.0, 0.0),
            intensity: 100000.0,
            radius: 0.2,
            range: 20.0,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_xyz(0.0, 1.0, 0.0),
    ));
}