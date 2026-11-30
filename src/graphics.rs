use bevy::core_pipeline::prepass::{DeferredPrepass, DepthPrepass, MotionVectorPrepass};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::light::{CascadeShadowConfig, CascadeShadowConfigBuilder};
use bevy::pbr::DefaultOpaqueRendererMethod;
use bevy::prelude::*;
use crate::chunks::CHUNK_STREAM_RANGE;
use crate::voxels::{CHUNK_SIZE, VOXEL_SIZE};

pub struct GraphicsPlugin;
impl Plugin for GraphicsPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(ClearColor(FOG_COLOR));
        app.insert_resource(DefaultOpaqueRendererMethod::default());
    }
}

const FOG_COLOR: Color = Color::srgb(0.6, 0.7, 0.8);

#[derive(Bundle)]
pub struct GraphicsBundle {
    camera: Camera3d,
    tonemapping: Tonemapping,
    distance_fog: DistanceFog,
    cascade_shadow_config: CascadeShadowConfig,
    msaa: Msaa,
    depth_prepass: DepthPrepass,
    motion_vector_prepass: MotionVectorPrepass,
    deferred_prepass: DeferredPrepass,
}

impl Default for GraphicsBundle {
    fn default() -> Self {
        GraphicsBundle {
            camera: Camera3d::default(),
            tonemapping: Tonemapping::None,
            distance_fog: DistanceFog {
                color: FOG_COLOR,
                falloff: FogFalloff::Linear {
                    start: VOXEL_SIZE * CHUNK_SIZE as f32 * (CHUNK_STREAM_RANGE as f32 - 1.5),
                    end: VOXEL_SIZE * CHUNK_SIZE as f32 * (CHUNK_STREAM_RANGE as f32 - 0.5),
                },
                ..default()
            },
            cascade_shadow_config: CascadeShadowConfigBuilder {
                num_cascades: 2,
                maximum_distance: 48.0,
                ..default()
            }.build(),
            msaa: Msaa::Off,
            depth_prepass: DepthPrepass,
            motion_vector_prepass: MotionVectorPrepass,
            deferred_prepass: DeferredPrepass,
        }
    }
}