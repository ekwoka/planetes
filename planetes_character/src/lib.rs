//! # Planetes Character
//!
//! The player character: its scene ([`player`]) and its input context ([`PlayerInput`]).
//!
//! - [`player`] is a [`CharacterController`] (bevy_ahoy's kinematic character controller)
//!   with a capsule collider on [`PLAYER_LAYER`] and the [`PlayerInput`] actions bound to
//!   keyboard, mouse and gamepad. It has no camera: the app adds one through ahoy's
//!   `CharacterControllerCamera` relationship, and that camera is ahoy's pickup actor.
//! - [`plugin`] registers [`PlayerInput`], the custom input conditions
//!   [`BlockedWhileHolding`] and [`RequireReleaseAfterHold`], the observers that flip them
//!   when the player's camera starts or stops holding a prop, and [`GcMousePlugin`] for raw
//!   mouse look on macOS.
//!
//! Everything else about the props the player handles (pickup tuning, how a held prop
//! moves, push limits) and the cursor capture that turns [`PlayerInput`] on and off is
//! left to the app.
//!
//! # Bindings
//!
//! | Action        | Mouse / Keyboard       | Gamepad        |
//! |---------------|------------------------|----------------|
//! | Movement      | WASD                   | Left stick     |
//! | Jump          | Space                  | South (A)      |
//! | Look          | Mouse motion           | Right stick    |
//! | Pull / pick up| Hold right mouse or E  | Hold LT        |
//! | Drop          | Press right mouse or E | Press LT       |
//! | Throw         | Press left mouse       | Press RT       |
//! | Interact      | Press F                | Press West (X) |
//!
//! [`Interact`] is the "use" key for things in the world that aren't props (buttons,
//! switches, ...). This crate only declares and binds it: the app decides what the player
//! is pointing at and observes `Fire<Interact>`. It works while holding a prop, and E stays
//! Pull/Drop, so it gets its own key.
//!
//! This mirrors Source's gravity gun / use-key model that avian_pickup implements:
//! holding the pull button tugs a prop towards you (or grabs it right away if it is
//! within reach), the held prop then floats in front of the camera until you press
//! the pull button again to drop it or throw it. avian_pickup ignores `Pull` while
//! holding and `Drop`/`Throw` while not holding, which is what lets Pull and Drop
//! share a button. Pull deliberately does **not** set `consume_input`, otherwise it
//! would swallow the button before Drop gets to see the press.
//!
//! After a prop leaves your hands, the pull button must be released before it pulls
//! again (see [`RequireReleaseAfterHold`]), so holding the button after a drop does
//! not immediately re-grab the prop. Jumping is disabled while holding something
//! (see [`BlockedWhileHolding`]). Jump only fires on press (no auto-hop while held, as
//! in ahoy's playground), so Space held through a drop or throw doesn't jump either;
//! ahoy's jump buffer still catches a press made just before landing.
//!
//! # Plugin order
//!
//! Add [`plugin`] after `EnhancedInputPlugin`, as a plugin (so it runs during plugin
//! build): registering the input context and the custom conditions needs the registries
//! `EnhancedInputPlugin` inserts in `build`, and must happen before its `finish`
//! consumes them. Mouse look also needs the app to order
//! [`GcMotionOverride`](bevy_gc_mouse::GcMotionOverride) after whatever locks the cursor
//! and before `EnhancedInputSystems::Update`; see the `bevy_gc_mouse` docs.
//!
//! ```ignore
//! app.add_plugins((EnhancedInputPlugin, PhysicsPlugins::default(), AhoyPlugins::default()))
//!     .add_plugins(planetes_character::plugin);
//! ```

mod conditions;

use avian3d::prelude::{Collider, CollisionLayers, LayerMask};
use bevy_ahoy::{
    CharacterController,
    input::{DropObject, Jump, Movement, PullObject, RotateCamera, ThrowObject},
};
use bevy_app::App;
use bevy_ecs::component::Component;
use bevy_enhanced_input::{
    action::{Action, relationship::Actions},
    binding::{Binding, relationship::Bindings},
    context::InputContextAppExt,
    modifier::{dead_zone::DeadZone, delta_scale::DeltaScale, scale::Scale},
    prelude::{InputAction, InputConditionAppExt, Press},
    preset::{
        axial::{self, left_stick},
        cardinal::wasd_keys,
    },
};
use bevy_gc_mouse::GcMousePlugin;
use bevy_input::{
    gamepad::{GamepadAxis, GamepadButton},
    keyboard::KeyCode,
    mouse::MouseButton,
};
use bevy_scene::{Scene, bsn};
use bevy_transform::components::Transform;

pub use conditions::{BlockedWhileHolding, RequireReleaseAfterHold};

/// Mouse look sensitivity, in degrees of camera turn per mouse count.
///
/// ahoy's `rotate_camera` reads the `RotateCamera` value as degrees, and the mouse
/// binding reports raw counts (the frame's `AccumulatedMouseMotion`), so without a
/// scale every count turned the view a whole degree. This is ahoy's example value.
///
/// Tuned for winit's deltas. On macOS `bevy_gc_mouse` may replace them with
/// GameController's, scaled by [`GC_MOTION_SCALE`] to match, so this stays the one
/// sensitivity.
pub const MOUSE_LOOK_SENSITIVITY: f32 = 1.0;

/// `bevy_gc_mouse::GcMouseSettings::motion_scale` for the game: converts GameController
/// mouse deltas to winit-equivalent units so [`MOUSE_LOOK_SENSITIVITY`] carries over.
/// Calibrated against winit by moving the mouse slowly and comparing summed deltas.
pub const GC_MOTION_SCALE: f32 = 0.25;

/// Right stick look speed at full deflection, in degrees per second.
///
/// A stick reports a deflection, not a distance, so the binding multiplies it by the
/// frame's delta time (`DeltaScale`) to keep the turn rate independent of the frame
/// rate. ahoy's examples scale the stick by 4° per frame instead, which is this
/// speed at 60 fps.
pub const STICK_LOOK_SPEED: f32 = 240.0;

/// Collision layer the player's own collider is a member of.
///
/// Everything else stays on avian's default layer. The player still collides with all
/// layers; the separate layer exists so that queries made from inside the capsule (such
/// as those of the pickup actor, which ahoy puts in the player's camera) can leave the
/// player out with `SpatialQueryFilter::from_mask(!PLAYER_LAYER)`.
pub const PLAYER_LAYER: LayerMask = LayerMask(1 << 1);

/// The player's input context. [`player`] puts its actions on the player entity.
#[derive(Component, Default, Clone)]
pub struct PlayerInput;

/// Interact with whatever the player is looking at (press a button, flip a switch, ...).
///
/// Fires once per press (F or gamepad West); see the [crate docs](crate#bindings). What it
/// does is up to the app, which observes `On<Fire<Interact>>`.
#[derive(Debug, InputAction)]
#[action_output(bool)]
pub struct Interact;

/// Registers the [`PlayerInput`] context, its custom conditions and their observers, and
/// [`GcMousePlugin`].
///
/// Must be added after `EnhancedInputPlugin`, during plugin build (see the
/// [crate docs](crate#plugin-order)).
pub fn plugin(app: &mut App) {
    app.add_input_context::<PlayerInput>();
    // Custom conditions must be registered before `EnhancedInputPlugin::finish` runs,
    // i.e. during plugin build, which is where this is called from.
    app.add_input_condition::<BlockedWhileHolding>()
        .add_input_condition::<RequireReleaseAfterHold>()
        .add_observer(conditions::on_pickup)
        .add_observer(conditions::on_release);
    // macOS: mouse look from GameController's raw GCMouse deltas instead of winit's
    // accelerated ones, falling back to winit when GC delivers nothing. A no-op on
    // other platforms; the app orders its `GcMotionOverride` set.
    app.add_plugins(GcMousePlugin::with_scale(GC_MOTION_SCALE));
}

/// The player character.
///
/// See the [crate docs](crate#bindings) for its bindings and how they interact.
///
/// The collider sits on [`PLAYER_LAYER`] so the pickup actor can ignore it.
pub fn player() -> impl Scene {
    bsn! {
        CharacterController
        Collider::capsule(1.0, 2.0)
        CollisionLayers::new(PLAYER_LAYER, LayerMask::ALL)
        Transform::from_xyz(0.0, 10.0, 0.0)
        PlayerInput
        Actions<PlayerInput> [
            Action::<Movement>::new()
            DeadZone
            Bindings [
               {wasd_keys()}
               --
               {left_stick()}
            ]
            --
            Action::<Jump>::new()
            Press
            BlockedWhileHolding
            Bindings [
                Binding(KeyCode::Space)
                --
                Binding(GamepadButton::South)
            ]
            --
            Action::<RotateCamera>::new()
            Bindings [
                Binding::mouse_motion()
                ~Scale::splat(MOUSE_LOOK_SENSITIVITY)
                --
                // Modifiers run in order: the dead zone needs the raw -1..=1 deflection.
                {axial::new(
                    (
                        GamepadAxis::RightStickX,
                        DeadZone::default(),
                        Scale::splat(STICK_LOOK_SPEED),
                        DeltaScale::default(),
                    ),
                    (
                        GamepadAxis::RightStickY,
                        DeadZone::default(),
                        Scale::splat(STICK_LOOK_SPEED),
                        DeltaScale::default(),
                    ),
                )}
            ]
            --
            Action::<PullObject>::new()
            RequireReleaseAfterHold
            Bindings [
                Binding(MouseButton::Right)
                --
                Binding(KeyCode::KeyE)
                --
                Binding(GamepadButton::LeftTrigger2)
            ]
            --
            Action::<DropObject>::new()
            Press
            Bindings [
                Binding(MouseButton::Right)
                --
                Binding(KeyCode::KeyE)
                --
                Binding(GamepadButton::LeftTrigger2)
            ]
            --
            Action::<ThrowObject>::new()
            Press
            Bindings [
                Binding(MouseButton::Left)
                --
                Binding(GamepadButton::RightTrigger2)
            ]
            --
            Action::<Interact>::new()
            Press
            Bindings [
                Binding(KeyCode::KeyF)
                --
                Binding(GamepadButton::West)
            ]
        ]
    }
}
