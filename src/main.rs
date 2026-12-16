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

mod minimap;

use avian3d::prelude::*;
use bevy::gltf::GltfPlugin;
use bevy::light::DirectionalLightShadowMap;
use bevy::{
    asset::AssetMetaCheck,
    image::{ImageAddressMode, ImageSamplerDescriptor},
    prelude::*,
};
use bevy_ahoy::AhoyPlugins;
use bevy_enhanced_input::prelude::EnhancedInputPlugin;
#[cfg(feature = "editor")]
use planetes_character::cursor::{CaptureAllowed, CursorSystems};
#[cfg(feature = "editor")]
use planetes_editor::EditorMode;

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
        app.add_plugins(planetes_capture::CapturePlugin);
        // Props, holding them, push limits, floating labels and pickup targeting.
        app.add_plugins(planetes_props::plugin);
        app.add_plugins(planetes_character::cursor::plugin);
        // Add other plugins.
        #[cfg(feature = "editor")]
        {
            app.add_plugins(planetes_editor::plugin);
            // The editor's edit mode counts as being in a menu: no cursor capture.
            app.add_systems(
                PreUpdate,
                allow_capture_in_view_mode.in_set(CursorSystems::Gate),
            );
        }
        app.insert_resource(DirectionalLightShadowMap { size: 4096 });
        app.insert_resource(ClearColor(planetes_station::SPACE_COLOR));
        // The level's lighting, and the player (with its camera) on the landing pad.
        app.add_systems(Startup, (spawn_level, planetes_station::spawn_player));
        // The landing pad, its button and the generated station.
        app.add_plugins(planetes_station::plugin);
        // The minimap of the station, in a corner of the screen.
        app.add_plugins(minimap::plugin);
    }
}

/// Spawns the level's lighting. The ground is the landing pad (see `planetes_station`).
fn spawn_level(mut commands: Commands) {
    commands.spawn_scene(planetes_station::starlight());
}

/// Lets the cursor be captured only while the editor is in [`EditorMode::View`].
#[cfg(feature = "editor")]
fn allow_capture_in_view_mode(
    editor: Option<Res<State<EditorMode>>>,
    mut allowed: ResMut<CaptureAllowed>,
) {
    let view = editor.is_some_and(|mode| *mode.get() == EditorMode::View);
    allowed.set_if_neq(CaptureAllowed(view));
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
