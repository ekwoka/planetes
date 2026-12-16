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
//! [`cursor`] captures the mouse while playing and turns [`PlayerInput`] on and off with
//! it; apps add [`cursor::plugin`] themselves (it needs bevy_state and a primary window).
//! Everything about the props the player handles (pickup tuning, how a held prop moves,
//! push limits) lives in `planetes_props`.
//!
//! # Bindings
//!
//! | Action          | Mouse / Keyboard        | Gamepad                    |
//! |-----------------|-------------------------|----------------------------|
//! | Movement        | WASD                    | Left stick                 |
//! | Jump            | Space                   | South (A)                  |
//! | Look            | Mouse motion            | Right stick                |
//! | Pull / pick up  | Hold right mouse or E   | Hold LT                    |
//! | Drop            | Press right mouse or E  | Press LT                   |
//! | Throw           | Press left mouse        | Press RT                   |
//! | Interact        | Press F                 | Press West (X)             |
//! | UseEquipped     | Left mouse              | RT                         |
//! | AltUseEquipped  | Right mouse             | LT                         |
//! | CycleEquipped   | Mouse wheel, Press Q    | Press D-pad right / left   |
//! | Stow            | Press G                 | Press D-pad down           |
//!
//! [`Interact`] is the "use" key for things in the world that aren't props (buttons,
//! switches, ...). This crate only declares and binds it: `planetes_props`' interaction
//! targeting (`Interactable`) decides what the player is pointing at and triggers
//! `Interacted` on it. It works while holding a prop, and E stays Pull/Drop, so it gets
//! its own key.
//!
//! The equipment actions ([`UseEquipped`], [`AltUseEquipped`], [`CycleEquipped`],
//! [`Stow`]) are likewise only declared and bound here; `planetes_equipment` reads the use
//! actions, and the game decides what cycling and stowing mean. Use and AltUse share the
//! mouse buttons and triggers with Throw and Pull/Drop on purpose: the hands are either
//! *tool hands* or *loot hands*. `planetes_equipment` blocks Pull while a tool is
//! equipped (so right mouse / LT is AltUse), and blocks Use/AltUse while a prop is held
//! (so they are Throw and Drop). None of these actions sets `consume_input`, so every
//! action sharing a button still sees it and the hands rule alone decides which one acts.
//! E stays Pull/Drop and F stays Interact, so Stow gets G (the "put it away" key next to
//! them), and Q, the classic "next weapon" key, joins the wheel for cycling.
//!
//! CycleEquipped's conditions sit on its bindings, not on the action: Q and the D-pad
//! have `Press` (once per press), while the wheel has none, so it fires on every frame
//! with a non-zero wheel delta. An action-level `Press` would need a frame without wheel
//! input between fires, so a continuous scroll (one notch per frame) would cycle only
//! once. Notches that land in the same frame add up to one delta and cycle once; a
//! trackpad's smooth scroll, which reports a small delta nearly every frame, cycles
//! about once per frame.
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
pub mod cursor;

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
    modifier::{
        dead_zone::DeadZone, delta_scale::DeltaScale, negate::Negate, scale::Scale,
        swizzle_axis::SwizzleAxis,
    },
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

/// Collision layer of trigger volumes: sensors that only *detect* the player, such as
/// `planetes_station`'s atmosphere volumes and hazard areas (and the game's own, like a
/// ship hold).
///
/// Put such a sensor on `CollisionLayers::new(SENSOR_LAYER, PLAYER_LAYER)`: it overlaps the
/// player (whose collider is on [`PLAYER_LAYER`] and collides with every layer) and nothing
/// else, so props tumbling through it make no contact pairs.
///
/// Why a layer of its own: avian's spatial queries (ray and shape casts) hit sensors, and a
/// ray cast from inside a room-sized volume hits it at distance 0. Character movement
/// already skips sensors, but raycasts aimed at the world (the pickup actor's, button and
/// tool targeting) must leave this layer out, as
/// `planetes_props::pickup::pickup_query_filter` does.
pub const SENSOR_LAYER: LayerMask = LayerMask(1 << 2);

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

/// Primary use of whatever is equipped in the player's hands (fire the cutter, pulse the
/// scanner, apply a patch).
///
/// Active every frame the button is down (left mouse or gamepad RT): it has no condition,
/// so `planetes_equipment` can tell a press (`Start`) from a hold (`Fire` every frame)
/// and serve both press and hold-to-use tools. See the [crate docs](crate#bindings) for
/// how it shares its buttons with Throw.
#[derive(Debug, InputAction)]
#[action_output(bool)]
pub struct UseEquipped;

/// Secondary use of whatever is equipped (right mouse or gamepad LT).
///
/// Same shape as [`UseEquipped`]; what "secondary" means is up to the tool. It shares its
/// buttons with Pull/Drop, which `planetes_equipment` keeps apart (see the
/// [crate docs](crate#bindings)).
#[derive(Debug, InputAction)]
#[action_output(bool)]
pub struct AltUseEquipped;

/// Cycle what is equipped, e.g. through the tool belt. Fires once per key or d-pad press
/// and on every frame the wheel scrolls (see the [crate docs](crate#bindings)), with a
/// positive value for next (wheel up, Q, D-pad right) or a negative one for previous
/// (wheel down, D-pad left); read its sign.
///
/// What cycling means is up to the game, which observes `On<Fire<CycleEquipped>>`.
#[derive(Debug, InputAction)]
#[action_output(f32)]
pub struct CycleEquipped;

/// Stow the targeted world item into the inventory (G or gamepad D-pad down).
///
/// Fires once per press. What is targeted, and whether it fits, is up to the game, which
/// observes `On<Fire<Stow>>`.
#[derive(Debug, InputAction)]
#[action_output(bool)]
pub struct Stow;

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
            --
            // No condition: active every frame the button is down, so equipment can serve
            // both press (`Start`) and hold (`Fire`) tools.
            Action::<UseEquipped>::new()
            Bindings [
                Binding(MouseButton::Left)
                --
                Binding(GamepadButton::RightTrigger2)
            ]
            --
            Action::<AltUseEquipped>::new()
            Bindings [
                Binding(MouseButton::Right)
                --
                Binding(GamepadButton::LeftTrigger2)
            ]
            --
            Action::<CycleEquipped>::new()
            // Per-binding conditions: see the crate docs on CycleEquipped.
            Bindings [
                // Vertical scrolling; without the swizzle an `f32` action reads X. No
                // condition, so every frame with a wheel delta fires.
                Binding::mouse_wheel()
                ~SwizzleAxis::YXZ
                --
                Binding(KeyCode::KeyQ)
                Press
                --
                Binding(GamepadButton::DPadRight)
                Press
                --
                Binding(GamepadButton::DPadLeft)
                Press
                ~Negate::all()
            ]
            --
            Action::<Stow>::new()
            Press
            Bindings [
                Binding(KeyCode::KeyG)
                --
                Binding(GamepadButton::DPadDown)
            ]
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_app::TaskPoolPlugin;
    use bevy_asset::AssetPlugin;
    use bevy_ecs::{entity::Entity, observer::On, resource::Resource, system::ResMut};
    use bevy_enhanced_input::{EnhancedInputPlugin, prelude::Fire};
    use bevy_input::{
        ButtonInput, InputPlugin,
        mouse::{MouseScrollUnit, MouseWheel},
        touch::TouchPhase,
    };
    use bevy_scene::{ScenePlugin, WorldSceneExt};
    use bevy_time::TimePlugin;

    /// How many times `CycleEquipped` fired, and the sum of their values.
    #[derive(Resource, Default)]
    struct Cycles(usize, f32);

    /// An app with the player spawned and every `Fire<CycleEquipped>` counted.
    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((
            TaskPoolPlugin::default(),
            TimePlugin,
            AssetPlugin::default(),
            ScenePlugin,
            InputPlugin,
            EnhancedInputPlugin,
        ))
        .add_plugins(plugin)
        .init_resource::<Cycles>()
        .add_observer(
            |cycle: On<Fire<CycleEquipped>>, mut cycles: ResMut<Cycles>| {
                cycles.0 += 1;
                cycles.1 += cycle.value;
            },
        );
        app.finish();
        app.world_mut().spawn_scene(player()).expect("player");
        app.update();
        app
    }

    /// Scrolls `notches` lines (up is positive) during the next frame.
    fn scroll(app: &mut App, notches: f32) {
        app.world_mut().write_message(MouseWheel {
            unit: MouseScrollUnit::Line,
            x: 0.0,
            y: notches,
            window: Entity::PLACEHOLDER,
            phase: TouchPhase::Moved,
        });
    }

    fn cycles(app: &App) -> (usize, f32) {
        let cycles = app.world().resource::<Cycles>();
        (cycles.0, cycles.1)
    }

    /// A continuous scroll (one notch every frame) cycles once per notch, not once per
    /// scroll as an action-level `Press` would.
    #[test]
    fn every_wheel_notch_cycles_even_on_consecutive_frames() {
        let mut app = app();
        for _ in 0..3 {
            scroll(&mut app, 1.0);
            app.update();
        }
        assert_eq!(cycles(&app), (3, 3.0));
        app.update();
        assert_eq!(cycles(&app).0, 3, "no wheel delta, no cycle");
        for _ in 0..2 {
            scroll(&mut app, -1.0);
            app.update();
        }
        assert_eq!(cycles(&app), (5, 1.0));
    }

    #[test]
    fn keys_cycle_once_per_press() {
        let mut app = app();
        let press = |app: &mut App, down: bool| {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            if down {
                keys.press(KeyCode::KeyQ);
            } else {
                keys.release(KeyCode::KeyQ);
            }
        };
        press(&mut app, true);
        for _ in 0..4 {
            app.update();
        }
        assert_eq!(cycles(&app), (1, 1.0), "held Q cycles once");
        press(&mut app, false);
        app.update();
        press(&mut app, true);
        app.update();
        app.update();
        assert_eq!(cycles(&app), (2, 2.0));
    }
}
