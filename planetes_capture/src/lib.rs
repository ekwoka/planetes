//! # Planetes Capture
//!
//! Saves screenshots of the running game to image files, so visual progress can be attached
//! to docs, by humans (a hotkey) and by agents running the game non-interactively
//! (environment variables).
//!
//! Add [`CapturePlugin`] after `DefaultPlugins`:
//!
//! ```ignore
//! app.add_plugins(planetes_capture::CapturePlugin);
//! ```
//!
//! # Hotkey
//!
//! F12 saves the primary window to `screenshots/<unix-time-ms>.png`, relative to the
//! current directory (created if missing).
//!
//! # One-shot capture
//!
//! ```sh
//! PLANETES_CAPTURE=shots/game.png cargo run
//! ```
//!
//! | Variable                 | Meaning                                                          |
//! |--------------------------|------------------------------------------------------------------|
//! | `PLANETES_CAPTURE`       | Save one shot of the normal game view to this path.              |
//! | `PLANETES_CAPTURE_DELAY` | Seconds to wait first (default [`DEFAULT_DELAY`], 3).            |
//! | `PLANETES_CAPTURE_EXIT`  | `0` keeps the app running after the last shot (default: exit).   |
//! | `PLANETES_CAPTURE_SCRIPT`| A RON [`CaptureScript`] of several shots; wins over the above.   |
//! | `PLANETES_CAPTURE_SIZE`  | Window size `WxH` (default 1600x900 while capturing).            |
//! | `PLANETES_SEED`          | A `u64` exposed as [`CaptureOverrides::seed`].                   |
//!
//! Once the last file is written the app exits with `AppExit::Success` (or an error exit
//! code if a shot failed). Malformed variables or an unreadable script log an error and
//! exit with an error right away, so an agent's run doesn't hang.
//!
//! # Scripted capture
//!
//! `PLANETES_CAPTURE_SCRIPT=<path.ron>` takes a list of [`Shot`]s, each `wait` seconds
//! after the previous one. A shot with a [`CameraPose`] is taken from a dedicated
//! [`CaptureCamera`] (a `Camera3d` with order [`CAPTURE_CAMERA_ORDER`]); every other camera
//! is switched off (`is_active = false`) for that shot and back on afterwards, so the
//! player's camera is never moved. A shot without one captures the normal game view.
//! `hide_ui: true` hides every root UI node during the shot. See
//! `planetes_capture/examples/sandbox.capture.ron` for a commented example.
//!
//! UI that targets a specific camera (`UiTargetCamera`) isn't drawn while that camera is
//! switched off, so pose shots usually show no game UI anyway. UI without one goes to the
//! default UI camera, which during a posed shot is the capture camera: a full-screen menu
//! (derelict's hub) covers the shot and turns it (nearly) black unless `hide_ui: true`.
//! `hide_ui` sets `Visibility::Hidden` once, so UI whose visibility another system rewrites
//! every frame (such as bevy_ui_anchor's anchored labels) stays visible.
//!
//! # Window size
//!
//! While capturing (or whenever `PLANETES_CAPTURE_SIZE` is set) the primary window is
//! resized at startup with its scale factor forced to 1, so the saved images are exactly
//! `W x H` pixels on any display. Otherwise the window is left alone.
//!
//! # Readiness
//!
//! The `wait` of a shot only counts down while nothing holds the capture. An app that
//! needs time before it's worth capturing (generating a level, streaming assets) spawns an
//! entity with [`CaptureHold`] while busy and despawns it when done. [`capture_ready`] is
//! the matching run condition. Both are optional.
//!
//! # Reproducible runs
//!
//! [`CaptureOverrides`] is always inserted, parsed from `PLANETES_SEED`. The plugin only
//! exposes it: apps should read it where they pick a seed (e.g. station generation), so a
//! capture run can be repeated exactly.

// Support configuring Bevy lints within code.
#![cfg_attr(bevy_lint, feature(register_tool), register_tool(bevy))]

mod runner;
mod settings;

#[cfg(test)]
mod tests;

use bevy::prelude::*;
use bevy::window::{PrimaryWindow, WindowResolution};

pub use runner::{
    CAPTURE_CAMERA_ORDER, CaptureCamera, CaptureHold, CaptureRunner, HOTKEY_DIR, PREPARE_FRAMES,
    Phase, SAVE_TIMEOUT, ShotCaptured, capture_ready, hotkey_screenshot, mark_captured,
    run_capture,
};
pub use settings::{
    CameraPose, CaptureOverrides, CaptureScript, CaptureSettings, DEFAULT_CAPTURE_SIZE,
    DEFAULT_DELAY, DEFAULT_FOV_DEGREES, ENV_CAPTURE, ENV_CAPTURE_DELAY, ENV_CAPTURE_EXIT,
    ENV_CAPTURE_SCRIPT, ENV_CAPTURE_SIZE, ENV_SEED, Shot, parse_bool, parse_script, parse_seconds,
    parse_size,
};

/// The capture plugin: the F12 hotkey, plus the one-shot or scripted capture and window
/// size read from the environment ([`CaptureSettings::from_env`]) when it's built.
///
/// Always inserts [`CaptureOverrides`]; inserts [`CaptureRunner`] only when capturing.
pub struct CapturePlugin;

/// The window size to apply at startup, see [`resize_primary_window`].
#[derive(Resource, Clone, Copy, Debug)]
struct CaptureWindowSize(UVec2);

impl Plugin for CapturePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ShotCaptured>()
            .add_systems(Update, hotkey_screenshot);

        let settings = match CaptureSettings::from_env() {
            Ok(settings) => settings,
            Err(error) => {
                error!("Capture: {error}");
                app.insert_resource(CaptureOverrides::default())
                    .add_systems(Update, exit_with_error);
                return;
            }
        };

        app.insert_resource(settings.overrides);
        if let Some(size) = settings.window_size {
            app.insert_resource(CaptureWindowSize(size))
                .add_systems(PreStartup, resize_primary_window);
        }
        if let Some(script) = settings.script {
            info!(
                "Capture: {} shot(s), exit afterwards: {}",
                script.shots.len(),
                script.exit
            );
            app.insert_resource(CaptureRunner::new(script))
                .add_systems(Last, run_capture);
        }
    }
}

/// Sets the primary window to [`CaptureWindowSize`] physical pixels, with scale factor 1.
fn resize_primary_window(
    size: Res<CaptureWindowSize>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
) {
    let mut resolution = WindowResolution::new(size.0.x, size.0.y);
    resolution.set_scale_factor_override(Some(1.0));
    window.resolution = resolution;
}

/// Frames to run before [`exit_with_error`] exits: exiting on the very first frame leaves
/// the sandbox hanging on shutdown (its window is destroyed, but the process never ends).
const ERROR_EXIT_FRAMES: u32 = 10;

/// Exits with an error once [`ERROR_EXIT_FRAMES`] frames have run, after the capture
/// settings failed to parse, so an agent's run ends instead of waiting for a shot that
/// will never come.
fn exit_with_error(mut frames: Local<u32>, mut exit: MessageWriter<AppExit>) {
    *frames += 1;
    if *frames == ERROR_EXIT_FRAMES {
        exit.write(AppExit::error());
    }
}
