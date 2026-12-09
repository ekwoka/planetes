//! Raw mouse look on macOS from Apple's GameController framework (`GCMouse`).
//!
//! On macOS, winit's mouse motion, which Bevy sums into [`AccumulatedMouseMotion`], is in
//! points after the system's pointer acceleration. `GCMouse` reports raw deltas that
//! ignore the user's tracking speed, which is what a first-person camera wants.
//!
//! While the primary window's cursor is [`CursorGrabMode::Locked`], [`GcMousePlugin`]
//! replaces [`AccumulatedMouseMotion::delta`] with the frame's GC motion, Y-flipped by
//! [`GC_Y_SIGN`] and scaled by [`GcMouseSettings::motion_scale`]. Nothing else changes:
//! [`MouseMotion`] messages keep winit's deltas. On other platforms the plugin does
//! nothing, so it can be added unconditionally.
//!
//! # Choosing the source
//!
//! - GC motion is used from the first GC callback on.
//! - If winit keeps reporting locked motion with no GC callback for
//!   [`GC_STARVATION_SECONDS`] (and at least [`GC_STARVATION_FRAMES`] frames), winit's
//!   motion is used until the next GC callback. This covers e.g. the trackpad, which
//!   isn't a `GCMouse`.
//! - GC motion from while unlocked is discarded. While GC is the source, the
//!   delta on the frame the lock starts is zeroed: its motion is from before the lock.
//!
//! GameController only reports mouse input to apps with the Input Monitoring permission
//! (System Settings > Privacy & Security), and may ignore unbundled binaries or apps that
//! aren't frontmost. Without GC callbacks, winit's motion is used.
//!
//! # Ordering
//!
//! The override runs in [`PreUpdate`] in [`GcMotionOverride`], after [`InputSystems`].
//! Systems that change the primary window's [`CursorOptions::grab_mode`] in [`PreUpdate`]
//! should run before it, so it sees this frame's lock state, and systems that read
//! [`AccumulatedMouseMotion`] for look must run after it:
//!
//! ```ignore
//! use bevy::prelude::*;
//! use bevy_gc_mouse::{GcMotionOverride, GcMousePlugin};
//!
//! App::new()
//!     .add_plugins(GcMousePlugin { motion_scale: 0.25 })
//!     .configure_sets(PreUpdate, GcMotionOverride.after(grab_cursor).before(read_look))
//!     .add_systems(PreUpdate, (grab_cursor, read_look));
//! ```
//!
//! [`MouseMotion`]: bevy_input::mouse::MouseMotion
//! [`AccumulatedMouseMotion`]: bevy_input::mouse::AccumulatedMouseMotion
//! [`AccumulatedMouseMotion::delta`]: bevy_input::mouse::AccumulatedMouseMotion::delta
//! [`CursorGrabMode::Locked`]: bevy_window::CursorGrabMode::Locked
//! [`CursorOptions::grab_mode`]: bevy_window::CursorOptions::grab_mode

#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "macos", test))]
mod source;

use bevy_app::prelude::*;
use bevy_ecs::prelude::*;
use bevy_input::InputSystems;
// Outside macOS, `bevy_window` is only used by the doc links above, which cargo's
// `unused_dependencies` lint doesn't see.
#[cfg(not(target_os = "macos"))]
use bevy_window as _;

/// Sign applied to GC's Y delta to match winit's convention (+y = mouse moved toward the
/// user).
///
/// Apple doesn't document the direction of `GCMouseMoved`'s `deltaY`. GameController's
/// other axes (`GCControllerDirectionPad`, `GCDeviceCursor`) are up-positive, so this
/// assumes the same. X is right-positive in both.
pub const GC_Y_SIGN: f32 = -1.0;

/// How long winit may report locked motion without any GC callback before winit's motion
/// is used instead.
pub const GC_STARVATION_SECONDS: f32 = 0.25;

/// Minimum number of frames for that fallback, so a single long frame can't trigger it.
pub const GC_STARVATION_FRAMES: u32 = 8;

/// Adds the GC override (see the [crate docs](crate)) and inserts [`GcMouseSettings`].
#[derive(Debug, Clone, Copy)]
pub struct GcMousePlugin {
    /// Initial [`GcMouseSettings::motion_scale`].
    pub motion_scale: f32,
}

impl GcMousePlugin {
    /// Creates the plugin with the given initial [`GcMouseSettings::motion_scale`].
    ///
    /// Shorthand for `GcMousePlugin { motion_scale }`, e.g.
    /// `app.add_plugins(GcMousePlugin::with_scale(0.25))`.
    pub fn with_scale(motion_scale: f32) -> Self {
        Self { motion_scale }
    }
}

impl Default for GcMousePlugin {
    fn default() -> Self {
        Self { motion_scale: 1.0 }
    }
}

impl Plugin for GcMousePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(GcMouseSettings {
            motion_scale: self.motion_scale,
        });
        app.configure_sets(PreUpdate, GcMotionOverride.after(InputSystems));
        #[cfg(target_os = "macos")]
        macos::build(app);
    }
}

/// Settings of the GC override. Can be changed at runtime.
#[derive(Resource, Debug, Clone, Copy)]
pub struct GcMouseSettings {
    /// Multiplier converting GC deltas to winit-equivalent units, so a look sensitivity
    /// tuned for winit carries over. Defaults to `1.0`.
    ///
    /// GC's unit isn't documented. To calibrate, move the mouse slowly and steadily
    /// (where winit's acceleration is closest to linear) and use the ratio of the summed
    /// winit deltas to the summed GC deltas.
    pub motion_scale: f32,
}

impl Default for GcMouseSettings {
    fn default() -> Self {
        Self { motion_scale: 1.0 }
    }
}

/// The [`PreUpdate`] system set that overrides
/// [`AccumulatedMouseMotion`](bevy_input::mouse::AccumulatedMouseMotion), ordered after
/// [`InputSystems`]. See the [crate docs](crate#ordering) for what to order around it.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct GcMotionOverride;
