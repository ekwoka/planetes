//! # Planetes Sandbox
//!
//! This is a sandbox binary for playing around with the tools that make up the Planetes Ecosystem.
//!
//! Core logic is not implemented in this binary, but simply pulled together to test.
//!
//! ## Features
//! - `editor` - Load and use the Planetes Editor
//! - `dev` - Enables basic Bevy Dev features

// Support configuring Bevy lints within code.
#![cfg_attr(bevy_lint, feature(register_tool), register_tool(bevy))]
// Disable console on Windows for non-dev builds.
#![cfg_attr(not(feature = "dev"), windows_subsystem = "windows")]

mod cursor;
mod fall_reset;
mod hold;
mod labels;
mod minimap;
mod pickup;
mod pickup_target;
mod props;
mod push_limit;
mod smoothing;
mod station;

use avian3d::prelude::*;
use bevy::gltf::GltfPlugin;
use bevy::light::DirectionalLightShadowMap;
use bevy::{
    asset::AssetMetaCheck,
    image::{ImageAddressMode, ImageSamplerDescriptor},
    prelude::*,
};
use bevy_ahoy::AhoyPlugins;
use bevy_ahoy::camera::CharacterControllerCamera;
use bevy_ahoy::pickup::prelude::{
    AvianPickupActor, AvianPickupActorHoldConfig, AvianPickupActorPullConfig,
};
use bevy_enhanced_input::prelude::EnhancedInputPlugin;

use planetes_character::player;

use crate::pickup::{
    HOLD_ANGULAR_EASING, HOLD_DISTANCE, HOLD_PITCH_LIMIT, MAX_PICKUP_MASS, pickup_query_filter,
};

/// Runs the Sandbox
fn main() -> AppExit {
    App::new().add_plugins(AppPlugin).run()
}

/// Current Core Planetes builder plugin
#[cfg(feature = "dev")]
pub struct AppPlugin;

#[cfg(not(feature = "dev"))]
struct AppPlugin;

impl Plugin for AppPlugin {
    fn build(&self, app: &mut App) {
        // Add Bevy plugins.
        app.add_plugins((
            DefaultPlugins
                .set(AssetPlugin {
                    // Wasm builds will check for meta files (that don't exist) if this isn't set.
                    // This causes errors and even panics on web build on itch.
                    // See https://github.com/bevyengine/bevy_github_ci_template/issues/48.
                    meta_check: AssetMetaCheck::Never,
                    unapproved_path_mode: bevy::asset::UnapprovedPathMode::Deny,
                    ..default()
                })
                .set(WindowPlugin {
                    primary_window: Window {
                        title: if cfg!(feature = "editor") {
                            "Planetes Editor".to_string()
                        } else {
                            "Planetes".to_string()
                        },
                        fit_canvas_to_parent: true,
                        position: WindowPosition::At(IVec2::new(100, 600)),
                        ..default()
                    }
                    .into(),
                    ..default()
                })
                .set(ImagePlugin {
                    default_sampler: default_image_sampler_descriptor(),
                })
                .set(GltfPlugin::default()),
            EnhancedInputPlugin,
            PhysicsPlugins::default(),
            AhoyPlugins::default(),
        ));
        // Must be added after `EnhancedInputPlugin` (see `planetes_character`'s docs).
        app.add_plugins(planetes_character::plugin);
        app.add_plugins(hold::plugin);
        app.add_plugins(push_limit::plugin);
        app.add_plugins(cursor::plugin);
        app.add_plugins(labels::plugin);
        app.add_plugins(pickup_target::plugin);
        // Add other plugins.
        #[cfg(feature = "editor")]
        app.add_plugins(planetes_editor::plugin);
        app.insert_resource(DirectionalLightShadowMap { size: 4096 });
        // Space: nearly black, so the station's own lights do the work.
        app.insert_resource(ClearColor(Color::srgb(0.004, 0.005, 0.012)));
        // Spawn the main camera.
        app.add_systems(Startup, (spawn_level, spawn_camera));
        app.add_plugins(props::plugin);
        // The landing pad, its button and the generated station.
        app.add_plugins(station::plugin);
        // The minimap of the station, in a corner of the screen.
        app.add_plugins(minimap::plugin);
        app.add_plugins(smoothing::plugin);
    }
}

/// Identifies the camera to be used for Anchored UI Elements from bevy_ui_anchor::AnchorUiPlugin
#[derive(Component, Default, Clone)]
struct UICamera;

/// Spawns the player, on the landing pad facing the station's entrance, and its camera.
fn spawn_camera(settings: Res<station::StationSettings>, mut commands: Commands) {
    let spawn = station::player_spawn(&settings);
    commands.spawn_scene(bsn! {
        #Player
        @player()
        spawn
        CharacterControllerCamera[
            #Camera
            Camera {
                order: 2,
                is_active: true
            }
            Camera3d
            UICamera
            // The camera is the avian_pickup actor (ahoy requires it on `CharacterControllerCameraOf`).
            // It sits inside the player capsule, so its queries must skip the player's own
            // collider. Held props don't collide with the player (see `hold`); the hold
            // constants are about looks and reaching other props (see `pickup`).
            // (`actor_filter` is unused by avian_pickup 0.7, so it keeps its default.)
            AvianPickupActor {
                prop_filter: {pickup_query_filter()},
                obstacle_filter: {pickup_query_filter()},
                pull: AvianPickupActorPullConfig { max_prop_mass: MAX_PICKUP_MASS },
                hold: AvianPickupActorHoldConfig {
                    preferred_distance: HOLD_DISTANCE,
                    pitch_range: {-HOLD_PITCH_LIMIT..=HOLD_PITCH_LIMIT},
                    angular_velocity_easing: HOLD_ANGULAR_EASING,
                },
            }
        ]
    });
}

/// Spawns the level's lighting. The ground is the landing pad (see [`station`]).
fn spawn_level(mut commands: Commands) {
    commands.spawn_scene(bsn! {
        DirectionalLight {
            color: Color::srgb(0.65, 0.75, 0.90),
            illuminance: 800.0,
            shadow_maps_enabled: false,
        }
        Transform::from_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_3,))
    });
}

/// Creates the default image sampler to allow textures to be tiled.
pub(crate) fn default_image_sampler_descriptor() -> ImageSamplerDescriptor {
    ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        address_mode_w: ImageAddressMode::Repeat,
        anisotropy_clamp: 16,
        ..ImageSamplerDescriptor::linear()
    }
}
