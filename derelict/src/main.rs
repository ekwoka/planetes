//! Runs DERELICT.
//!
//! `cargo run -p derelict` from the workspace root, or the built binary
//! (`target/debug/derelict`) directly. Assets are shared with the sandbox, in the workspace
//! root's `assets/` (see [`asset_path`]).
//!
//! Captures and the run seed come from the environment (see `planetes_capture`), the save
//! file from `PLANETES_PROFILE` (see `derelict::profile`; a capture without it keeps the
//! profile in memory), `DERELICT_AUTODEPLOY=1` skips the hub at startup (captures of the
//! station need it: the station is generated on Deploy), and
//! `DERELICT_DEBUG_INVENTORY=1|hub` sets up a demo inventory (see
//! `derelict::inventory::debug`).

// Support configuring Bevy lints within code.
#![cfg_attr(bevy_lint, feature(register_tool), register_tool(bevy))]
// Disable console on Windows for non-dev builds.
#![cfg_attr(not(feature = "dev"), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};

use bevy::asset::{AssetMetaCheck, UnapprovedPathMode};
use bevy::image::{ImageAddressMode, ImageSamplerDescriptor};
use bevy::prelude::*;
use derelict::DerelictPlugin;

fn main() -> AppExit {
    App::new()
        .add_plugins(
            DefaultPlugins
                .set(AssetPlugin {
                    file_path: asset_path(),
                    // Wasm builds will check for meta files (that don't exist) if this isn't set.
                    // This causes errors and even panics on web build on itch.
                    // See https://github.com/bevyengine/bevy_github_ci_template/issues/48.
                    meta_check: AssetMetaCheck::Never,
                    unapproved_path_mode: UnapprovedPathMode::Deny,
                    ..default()
                })
                .set(WindowPlugin {
                    primary_window: Window {
                        title: "DERELICT".to_owned(),
                        fit_canvas_to_parent: true,
                        ..default()
                    }
                    .into(),
                    ..default()
                })
                .set(ImagePlugin {
                    default_sampler: default_image_sampler_descriptor(),
                }),
        )
        // F12 screenshots, and the env-driven captures agents use (see `planetes_capture`).
        .add_plugins(planetes_capture::CapturePlugin)
        .add_plugins(DerelictPlugin)
        .run()
}

/// The asset folder, relative to the root Bevy resolves it against.
///
/// Bevy's asset root is, in order: `BEVY_ASSET_ROOT` if set, else `CARGO_MANIFEST_DIR` if
/// set at *runtime* (only under `cargo run`, where it is this crate's `derelict/`), else
/// the executable's directory. The shared assets are in the workspace root's `assets/`, so:
/// - `BEVY_ASSET_ROOT` set: `assets` under it (point it at the directory holding
///   `assets/`);
/// - under `cargo run`: `../assets`;
/// - otherwise (running the binary directly, or a packaged build): `assets` next to the
///   executable if it's there, else the nearest `assets/` up from the executable's
///   directory (`target/debug/derelict` finds the workspace's `../../assets`), else
///   `assets` anyway (Bevy then logs the missing files);
/// - on the web: `assets`, served next to the page.
fn asset_path() -> String {
    const ASSETS: &str = "assets";
    if cfg!(target_arch = "wasm32") || std::env::var_os("BEVY_ASSET_ROOT").is_some() {
        return ASSETS.to_owned();
    }
    if std::env::var_os("CARGO_MANIFEST_DIR").is_some() {
        return format!("../{ASSETS}");
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .and_then(|dir| find_assets_up(&dir, ASSETS))
        .unwrap_or_else(|| ASSETS.to_owned())
}

/// `assets` relative to `dir`: `dir/assets` if it exists, else `../assets`, `../../assets`,
/// ... up to the file system root. Looks for the item catalog to tell the game's assets
/// from any other `assets` folder.
fn find_assets_up(dir: &Path, assets: &str) -> Option<String> {
    let mut relative = PathBuf::new();
    for ancestor in dir.ancestors() {
        if ancestor.join(assets).join("items").is_dir() {
            return Some(relative.join(assets).to_string_lossy().into_owned());
        }
        relative.push("..");
    }
    None
}

/// The default image sampler: repeats, so textures can be tiled.
fn default_image_sampler_descriptor() -> ImageSamplerDescriptor {
    ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        address_mode_w: ImageAddressMode::Repeat,
        anisotropy_clamp: 16,
        ..ImageSamplerDescriptor::linear()
    }
}
