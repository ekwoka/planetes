//! Takes the shots of a [`CaptureScript`], one after the other.
//!
//! [`CaptureRunner`] is a small state machine, advanced once a frame by [`run_capture`]:
//!
//! 1. [`Phase::Waiting`]: count down the shot's `wait` (only while [`capture_ready`]).
//! 2. [`Phase::Preparing`]: the shot's capture camera and hidden UI are in place; give the
//!    renderer [`PREPARE_FRAMES`] frames to draw them before capturing.
//! 3. [`Phase::Saving`]: a [`Screenshot`] entity is out, observed by bevy's
//!    [`save_to_disk`] and by [`mark_captured`]. `save_to_disk` writes the file
//!    synchronously inside its observer, so once the image has been captured and the file
//!    exists (it is deleted beforehand), the shot is done. Restore the scene and go on with
//!    the next shot, or finish (and exit, if asked to).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bevy::camera::{Camera, Camera3d, PerspectiveProjection, Projection};
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk};

use crate::settings::{CaptureScript, Shot};

/// Frames to render with the shot's setup (capture camera, hidden UI) before capturing.
///
/// Cameras switched on or off, and visibility changes, take effect in the next extracted
/// frame; a couple more cover pipelines compiled for the new camera.
pub const PREPARE_FRAMES: u32 = 3;

/// Gives up on a shot if its file hasn't appeared this long after asking for it.
pub const SAVE_TIMEOUT: Duration = Duration::from_secs(20);

/// The [`order`](Camera::order) of the capture camera, above any game camera.
pub const CAPTURE_CAMERA_ORDER: isize = 1000;

/// Holds the capture: while any entity has this component, the current shot's `wait` stops
/// counting down (and the shot isn't taken).
///
/// Optional: apps that don't need it can ignore it. Spawn an entity with it (or insert it
/// on one) while something the shot should show isn't ready yet, e.g. a level is being
/// generated or streamed in, and remove or despawn it when done:
///
/// ```ignore
/// let hold = commands.spawn((Name::new("Generating station"), CaptureHold)).id();
/// // ... later, once generated:
/// commands.entity(hold).despawn();
/// ```
///
/// The `wait` resumes from where it stopped, it doesn't restart.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct CaptureHold;

/// Run condition: `true` when nothing [holds](CaptureHold) the capture.
pub fn capture_ready(holds: Query<(), With<CaptureHold>>) -> bool {
    holds.is_empty()
}

/// Marks the capture camera spawned for a shot with a [`CameraPose`](crate::CameraPose).
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct CaptureCamera;

/// The progress of a scripted capture. Inserted by [`CapturePlugin`](crate::CapturePlugin)
/// only when a script (or one-shot capture) was requested.
#[derive(Resource, Debug)]
pub struct CaptureRunner {
    /// Shots not taken yet; the front one is the current shot.
    pub shots: VecDeque<Shot>,
    /// Exit the app after the last shot.
    pub exit: bool,
    /// What the current shot is doing.
    pub phase: Phase,
    /// Shots saved so far.
    pub saved: usize,
    /// Shots that failed.
    pub failed: usize,
}

impl CaptureRunner {
    /// A runner about to wait for the first shot of `script`.
    pub fn new(script: CaptureScript) -> Self {
        let shots: VecDeque<Shot> = script.shots.into();
        let phase = match shots.front() {
            Some(shot) => Phase::Waiting {
                remaining: shot.wait,
            },
            None => Phase::Done,
        };
        Self {
            shots,
            exit: script.exit,
            phase,
            saved: 0,
            failed: 0,
        }
    }
}

/// What the current shot of a [`CaptureRunner`] is doing.
#[derive(Debug)]
pub enum Phase {
    /// Counting down the shot's `wait` (seconds left).
    Waiting {
        /// Seconds left to wait.
        remaining: f32,
    },
    /// The shot's setup is in place; rendering a few frames before capturing.
    Preparing {
        /// Frames left before capturing.
        frames: u32,
        /// What to undo after the shot.
        restore: Restore,
    },
    /// The screenshot was requested; waiting for its file.
    Saving {
        /// When it was requested (real time since startup).
        since: Duration,
        /// What to undo after the shot.
        restore: Restore,
    },
    /// All shots are done.
    Done,
}

/// What a shot changed, to undo afterwards.
#[derive(Debug, Default)]
pub struct Restore {
    /// The capture camera, if the shot spawned one.
    camera: Option<Entity>,
    /// Cameras that were active and got switched off.
    deactivated: Vec<Entity>,
    /// Root UI nodes that got hidden, with their previous visibility.
    hidden_ui: Vec<(Entity, Visibility)>,
}

/// Set by [`mark_captured`] when the current shot's image has been captured.
#[derive(Resource, Debug, Default)]
pub struct ShotCaptured(pub bool);

/// Observer on the screenshot entity: notes that the image has arrived. Bevy's
/// [`save_to_disk`] observer, on the same entity, writes the file.
pub fn mark_captured(_captured: On<ScreenshotCaptured>, mut flag: ResMut<ShotCaptured>) {
    flag.0 = true;
}

/// Advances the [`CaptureRunner`] by one frame. See the [module docs](self).
pub fn run_capture(
    mut runner: ResMut<CaptureRunner>,
    mut captured: ResMut<ShotCaptured>,
    time: Res<Time<Real>>,
    holds: Query<(), With<CaptureHold>>,
    mut cameras: Query<(Entity, &mut Camera), Without<CaptureCamera>>,
    mut ui_roots: Query<(Entity, &mut Visibility), (With<Node>, Without<ChildOf>)>,
    mut commands: Commands,
    mut exit: MessageWriter<AppExit>,
) {
    let runner = &mut *runner;
    match &mut runner.phase {
        Phase::Done => {}
        Phase::Waiting { remaining } => {
            if !capture_ready(holds) {
                return;
            }
            *remaining -= time.delta_secs();
            if *remaining > 0.0 {
                return;
            }
            let Some(shot) = runner.shots.front() else {
                runner.phase = Phase::Done;
                return;
            };
            let restore = prepare_shot(shot, &mut cameras, &mut ui_roots, &mut commands);
            runner.phase = Phase::Preparing {
                frames: PREPARE_FRAMES,
                restore,
            };
        }
        Phase::Preparing { frames, restore } => {
            if *frames > 0 {
                *frames -= 1;
                return;
            }
            let restore = std::mem::take(restore);
            let Some(shot) = runner.shots.front() else {
                runner.phase = Phase::Done;
                return;
            };
            match request_screenshot(&shot.path, &mut commands) {
                Ok(()) => {
                    captured.0 = false;
                    runner.phase = Phase::Saving {
                        since: time.elapsed(),
                        restore,
                    };
                }
                Err(error) => {
                    error!("Capture: cannot save {}: {error}", shot.path.display());
                    runner.failed += 1;
                    finish_shot(
                        runner,
                        restore,
                        &mut cameras,
                        &mut ui_roots,
                        &mut commands,
                        &mut exit,
                    );
                }
            }
        }
        Phase::Saving { since, restore } => {
            let Some(shot) = runner.shots.front() else {
                runner.phase = Phase::Done;
                return;
            };
            if captured.0 && shot.path.exists() {
                info!("Capture: saved {}", shot.path.display());
                runner.saved += 1;
            } else if time.elapsed().saturating_sub(*since) > SAVE_TIMEOUT {
                error!(
                    "Capture: {} wasn't written within {SAVE_TIMEOUT:?}",
                    shot.path.display()
                );
                runner.failed += 1;
            } else {
                return;
            }
            let restore = std::mem::take(restore);
            finish_shot(
                runner,
                restore,
                &mut cameras,
                &mut ui_roots,
                &mut commands,
                &mut exit,
            );
        }
    }
}

/// Sets up the scene for `shot`: spawns its capture camera (switching the other cameras
/// off) and hides the UI, as asked. Returns what to undo afterwards.
fn prepare_shot(
    shot: &Shot,
    cameras: &mut Query<(Entity, &mut Camera), Without<CaptureCamera>>,
    ui_roots: &mut Query<(Entity, &mut Visibility), (With<Node>, Without<ChildOf>)>,
    commands: &mut Commands,
) -> Restore {
    let mut restore = Restore::default();
    if let Some(pose) = shot.camera {
        for (entity, mut camera) in cameras.iter_mut() {
            if camera.is_active {
                camera.is_active = false;
                restore.deactivated.push(entity);
            }
        }
        let camera = commands
            .spawn((
                Name::new("Capture camera"),
                CaptureCamera,
                Camera3d::default(),
                Camera {
                    order: CAPTURE_CAMERA_ORDER,
                    ..default()
                },
                Projection::Perspective(PerspectiveProjection {
                    fov: pose.fov(),
                    ..default()
                }),
                pose.transform(),
            ))
            .id();
        restore.camera = Some(camera);
    }
    if shot.hide_ui {
        for (entity, mut visibility) in ui_roots.iter_mut() {
            if *visibility != Visibility::Hidden {
                restore.hidden_ui.push((entity, *visibility));
                *visibility = Visibility::Hidden;
            }
        }
    }
    restore
}

/// Removes any stale file at `path`, creates its directory and spawns a [`Screenshot`] of
/// the primary window that saves to it.
fn request_screenshot(path: &Path, commands: &mut Commands) -> std::io::Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    commands
        .spawn(Screenshot::primary_window())
        .observe(save_to_disk(PathBuf::from(path)))
        .observe(mark_captured);
    Ok(())
}

/// Undoes `restore`, drops the current shot and moves on to the next one, or finishes.
fn finish_shot(
    runner: &mut CaptureRunner,
    restore: Restore,
    cameras: &mut Query<(Entity, &mut Camera), Without<CaptureCamera>>,
    ui_roots: &mut Query<(Entity, &mut Visibility), (With<Node>, Without<ChildOf>)>,
    commands: &mut Commands,
    exit: &mut MessageWriter<AppExit>,
) {
    if let Some(camera) = restore.camera {
        commands.entity(camera).despawn();
    }
    for entity in restore.deactivated {
        if let Ok((_, mut camera)) = cameras.get_mut(entity) {
            camera.is_active = true;
        }
    }
    for (entity, previous) in restore.hidden_ui {
        if let Ok((_, mut visibility)) = ui_roots.get_mut(entity) {
            *visibility = previous;
        }
    }

    runner.shots.pop_front();
    if let Some(next) = runner.shots.front() {
        runner.phase = Phase::Waiting {
            remaining: next.wait,
        };
        return;
    }
    runner.phase = Phase::Done;
    info!(
        "Capture: done, {} saved, {} failed",
        runner.saved, runner.failed
    );
    if runner.exit {
        exit.write(if runner.failed == 0 {
            AppExit::Success
        } else {
            AppExit::error()
        });
    }
}

/// Saves a screenshot of the primary window to `screenshots/<unix-time-ms>.png` when F12
/// is pressed.
pub fn hotkey_screenshot(keys: Res<ButtonInput<KeyCode>>, mut commands: Commands) {
    if !keys.just_pressed(KeyCode::F12) {
        return;
    }
    let path = hotkey_path();
    if let Err(error) = std::fs::create_dir_all(HOTKEY_DIR) {
        error!("Capture: cannot create {HOTKEY_DIR}/: {error}");
        return;
    }
    info!("Capture: saving {}", path.display());
    commands
        .spawn(Screenshot::primary_window())
        .observe(save_to_disk(path));
}

/// The directory (relative to the current one) the F12 hotkey saves to.
pub const HOTKEY_DIR: &str = "screenshots";

/// `screenshots/<unix-time-ms>.png`.
fn hotkey_path() -> PathBuf {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis())
        .unwrap_or_default();
    Path::new(HOTKEY_DIR).join(format!("{millis}.png"))
}
