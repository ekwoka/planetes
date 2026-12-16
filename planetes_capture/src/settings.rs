//! What to capture: the capture script format ([`CaptureScript`], [`Shot`], [`CameraPose`]),
//! the [`CaptureOverrides`] for reproducible runs, and parsing them all from the environment
//! ([`CaptureSettings::from_env`]).

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use serde::Deserialize;

/// Path of the PNG for a one-shot capture of the normal game view.
pub const ENV_CAPTURE: &str = "PLANETES_CAPTURE";
/// Seconds to wait before a one-shot capture ([`DEFAULT_DELAY`] when unset).
pub const ENV_CAPTURE_DELAY: &str = "PLANETES_CAPTURE_DELAY";
/// `0`/`false`/`no`/`off` keeps the app running after the last shot.
pub const ENV_CAPTURE_EXIT: &str = "PLANETES_CAPTURE_EXIT";
/// Path of a RON [`CaptureScript`].
pub const ENV_CAPTURE_SCRIPT: &str = "PLANETES_CAPTURE_SCRIPT";
/// Primary window size as `WxH` in pixels ([`DEFAULT_CAPTURE_SIZE`] when capturing).
pub const ENV_CAPTURE_SIZE: &str = "PLANETES_CAPTURE_SIZE";
/// Station seed override, see [`CaptureOverrides`].
pub const ENV_SEED: &str = "PLANETES_SEED";

/// Default delay (in seconds) before a one-shot capture: enough for assets to load and
/// physics to settle in the sandbox.
pub const DEFAULT_DELAY: f32 = 3.0;
/// Default window size (in pixels) while capturing.
pub const DEFAULT_CAPTURE_SIZE: UVec2 = UVec2::new(1600, 900);
/// Default vertical field of view (in degrees) of the capture camera, Bevy's default.
pub const DEFAULT_FOV_DEGREES: f32 = 45.0;

/// A list of screenshots to take, one after the other, read from the RON file named by
/// [`ENV_CAPTURE_SCRIPT`].
///
/// In RON either the full struct, `(shots: [...], exit: false)`, or just the list of shots,
/// `[...]` (which exits after the last one). `Option` fields may be written without
/// `Some(...)`. See `planetes_capture/examples/sandbox.capture.ron` for a commented example.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureScript {
    /// The shots, in order.
    pub shots: Vec<Shot>,
    /// Exit the app (`AppExit::Success`) once the last shot is saved. Default `true`.
    ///
    /// [`ENV_CAPTURE_EXIT`], when set, overrides it.
    #[serde(default = "default_true")]
    pub exit: bool,
}

/// One screenshot of a [`CaptureScript`].
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shot {
    /// Seconds to wait after the previous shot (or after startup, for the first one) before
    /// taking this one. Only counts while nothing holds the capture (see
    /// [`CaptureHold`](crate::CaptureHold)). Default `0`.
    #[serde(default)]
    pub wait: f32,
    /// Where to save the image, relative to the current directory. The extension picks the
    /// format (`.png` normally). Missing parent directories are created.
    pub path: PathBuf,
    /// Take the shot from a dedicated capture camera at this pose; `None` captures the
    /// normal game view.
    #[serde(default)]
    pub camera: Option<CameraPose>,
    /// Hide every root UI node during the shot. Default `false`.
    ///
    /// Untargeted UI is drawn on the capture camera during a posed shot, so a posed shot
    /// behind a full-screen menu (derelict's hub) needs this, or the menu fills the image.
    #[serde(default)]
    pub hide_ui: bool,
}

/// Where a capture camera is placed, in world space.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraPose {
    /// The camera's position. In RON a tuple: `(x, y, z)`.
    pub position: Vec3,
    /// The point the camera looks at. In RON a tuple: `(x, y, z)`.
    pub look_at: Vec3,
    /// Vertical field of view in degrees; `None` is [`DEFAULT_FOV_DEGREES`].
    #[serde(default)]
    pub fov_degrees: Option<f32>,
}

impl CameraPose {
    /// The camera's transform: at [`position`](Self::position), looking at
    /// [`look_at`](Self::look_at) with +Y up.
    ///
    /// Looking (nearly) straight up or down, +Y can't be the up direction, so -Z is used
    /// instead: the top of the image then points along -Z (into the station, for the
    /// sandbox).
    pub fn transform(&self) -> Transform {
        let direction = (self.look_at - self.position).normalize_or_zero();
        let up = if direction.cross(Vec3::Y).length_squared() < 1e-6 {
            Vec3::NEG_Z
        } else {
            Vec3::Y
        };
        Transform::from_translation(self.position).looking_at(self.look_at, up)
    }

    /// The vertical field of view in radians.
    pub fn fov(&self) -> f32 {
        self.fov_degrees.unwrap_or(DEFAULT_FOV_DEGREES).to_radians()
    }
}

/// Values an app can use to make captured runs reproducible. Parsed from the environment
/// by [`CapturePlugin`](crate::CapturePlugin) whether or not a capture is running, and
/// always inserted.
///
/// The capture plugin only exposes them: apps should read this resource where they pick
/// the value, e.g. a station generator should use `seed` (when `Some`) instead of a random
/// one.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CaptureOverrides {
    /// From [`ENV_SEED`] (`PLANETES_SEED=<u64>`): the seed for procedural generation.
    pub seed: Option<u64>,
}

/// Everything [`CapturePlugin`](crate::CapturePlugin) reads from the environment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CaptureSettings {
    /// The shots to take, `None` when not capturing (only the F12 hotkey works then).
    pub script: Option<CaptureScript>,
    /// The primary window's size in pixels, `None` to leave the window alone.
    pub window_size: Option<UVec2>,
    /// See [`CaptureOverrides`].
    pub overrides: CaptureOverrides,
}

impl CaptureSettings {
    /// Reads the settings from the process environment (see the `ENV_*` constants).
    ///
    /// The script file named by [`ENV_CAPTURE_SCRIPT`] is read here too.
    pub fn from_env() -> Result<Self, String> {
        Self::from_vars(
            |name| std::env::var(name).ok(),
            |path| std::fs::read_to_string(path).map_err(|error| error.to_string()),
        )
    }

    /// Builds the settings from `var` (an environment lookup) and `read` (reads a script
    /// file). [`from_env`](Self::from_env) with the I/O passed in, for tests.
    ///
    /// - [`ENV_CAPTURE_SCRIPT`] wins over [`ENV_CAPTURE`] if both are set.
    /// - [`ENV_CAPTURE`] makes a one-shot script: one shot of the game view after
    ///   [`ENV_CAPTURE_DELAY`] seconds.
    /// - [`ENV_CAPTURE_EXIT`] overrides the script's `exit`.
    /// - [`ENV_CAPTURE_SIZE`] sets the window size; while capturing it defaults to
    ///   [`DEFAULT_CAPTURE_SIZE`].
    ///
    /// Empty variables count as unset. Malformed values are errors.
    pub fn from_vars(
        var: impl Fn(&str) -> Option<String>,
        read: impl Fn(&Path) -> Result<String, String>,
    ) -> Result<Self, String> {
        let var = |name: &str| var(name).filter(|value| !value.trim().is_empty());

        let mut script =
            if let Some(path) = var(ENV_CAPTURE_SCRIPT) {
                let path = PathBuf::from(path);
                let text = read(&path).map_err(|error| {
                    format!("{ENV_CAPTURE_SCRIPT}: reading {}: {error}", path.display())
                })?;
                Some(parse_script(&text).map_err(|error| {
                    format!("{ENV_CAPTURE_SCRIPT}: {}: {error}", path.display())
                })?)
            } else if let Some(path) = var(ENV_CAPTURE) {
                let wait = match var(ENV_CAPTURE_DELAY) {
                    Some(delay) => parse_seconds(&delay)
                        .map_err(|error| format!("{ENV_CAPTURE_DELAY}: {error}"))?,
                    None => DEFAULT_DELAY,
                };
                Some(CaptureScript {
                    shots: vec![Shot {
                        wait,
                        path: path.into(),
                        camera: None,
                        hide_ui: false,
                    }],
                    exit: true,
                })
            } else {
                None
            };

        if let (Some(script), Some(exit)) = (&mut script, var(ENV_CAPTURE_EXIT)) {
            script.exit =
                parse_bool(&exit).map_err(|error| format!("{ENV_CAPTURE_EXIT}: {error}"))?;
        }

        let window_size = match var(ENV_CAPTURE_SIZE) {
            Some(size) => {
                Some(parse_size(&size).map_err(|error| format!("{ENV_CAPTURE_SIZE}: {error}"))?)
            }
            None => script.is_some().then_some(DEFAULT_CAPTURE_SIZE),
        };

        let seed = var(ENV_SEED)
            .map(|seed| {
                seed.trim()
                    .parse::<u64>()
                    .map_err(|error| format!("{ENV_SEED}: `{seed}`: {error}"))
            })
            .transpose()?;

        Ok(Self {
            script,
            window_size,
            overrides: CaptureOverrides { seed },
        })
    }
}

/// Parses a [`CaptureScript`] from RON: either the struct or a bare list of shots.
/// `Option` fields may omit `Some(...)`.
pub fn parse_script(text: &str) -> Result<CaptureScript, String> {
    let options =
        ron::Options::default().with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME);
    let script = match options.from_str::<CaptureScript>(text) {
        Ok(script) => script,
        Err(struct_error) => match options.from_str::<Vec<Shot>>(text) {
            Ok(shots) => CaptureScript { shots, exit: true },
            // Report the struct form's error unless the text is clearly a list.
            Err(list_error) if text.trim_start().starts_with('[') => {
                return Err(list_error.to_string());
            }
            Err(_) => return Err(struct_error.to_string()),
        },
    };
    if script.shots.is_empty() {
        return Err("the script has no shots".to_string());
    }
    for (index, shot) in script.shots.iter().enumerate() {
        if !shot.wait.is_finite() || shot.wait < 0.0 {
            return Err(format!(
                "shot {index}: `wait` must be a non-negative number of seconds"
            ));
        }
        if shot.path.as_os_str().is_empty() {
            return Err(format!("shot {index}: `path` is empty"));
        }
        if let Some(fov) = shot.camera.and_then(|camera| camera.fov_degrees)
            && !(fov > 0.0 && fov < 180.0)
        {
            return Err(format!(
                "shot {index}: `fov_degrees` must be between 0 and 180"
            ));
        }
    }
    Ok(script)
}

/// Parses a window size written `WxH` (also `W*H` or `W,H`), both positive.
pub fn parse_size(text: &str) -> Result<UVec2, String> {
    let invalid = || format!("`{text}` is not a size like `1600x900`");
    let (width, height) = text
        .trim()
        .split_once(['x', 'X', '*', ','])
        .ok_or_else(invalid)?;
    let width: u32 = width.trim().parse().map_err(|_| invalid())?;
    let height: u32 = height.trim().parse().map_err(|_| invalid())?;
    if width == 0 || height == 0 {
        return Err(invalid());
    }
    Ok(UVec2::new(width, height))
}

/// Parses a non-negative number of seconds.
pub fn parse_seconds(text: &str) -> Result<f32, String> {
    match text.trim().parse::<f32>() {
        Ok(seconds) if seconds.is_finite() && seconds >= 0.0 => Ok(seconds),
        _ => Err(format!("`{text}` is not a non-negative number of seconds")),
    }
}

/// Parses a boolean flag: `1`/`true`/`yes`/`on` or `0`/`false`/`no`/`off`, any case.
pub fn parse_bool(text: &str) -> Result<bool, String> {
    match text.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        _ => Err(format!("`{text}` is not a boolean (use 1/0, true/false)")),
    }
}

/// Serde default for `true` fields.
fn default_true() -> bool {
    true
}
