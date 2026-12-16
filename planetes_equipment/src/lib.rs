//! # Planetes Equipment
//!
//! What's in the player's hands and how it's used: the [`Equipped`] slot, the use pipeline
//! behind the [`UseEquipped`] / [`AltUseEquipped`] actions, tool charge, and the
//! [hands rule](#hands-rule) against avian_pickup. Shared by every prototype, and later by
//! ballistic weapons.
//!
//! **Out of bounds:** what any specific tool does. Tools are behaviors the game registers
//! as observers on [`EquipmentUse`]; this crate never looks at what was hit. Cycling the
//! tool belt ([`CycleEquipped`]) and stowing loot ([`Stow`]) are input actions only: the
//! game decides what they mean.
//!
//! ```ignore
//! app.add_plugins((EnhancedInputPlugin, PhysicsPlugins::default(), AhoyPlugins::default()))
//!     .add_plugins(planetes_character::plugin)
//!     .add_plugins(planetes_props::plugin)
//!     .add_plugins(EquipmentPlugin);
//!
//! // Equip a tool (from the tool belt, say).
//! let def = catalog.get("cutter").unwrap();
//! equipped.equip(EquippedItem::from_def(def, instance).unwrap());
//!
//! // A tool behavior.
//! app.add_observer(|mut use_: On<EquipmentUse>| {
//!     if use_.tool == ToolKind::Scanner && use_.pressed {
//!         // ... pulse ...
//!         use_.consume();
//!     }
//! });
//! ```
//!
//! # Bindings
//!
//! The actions are declared and bound in `planetes_character` (so it doesn't depend on
//! this crate); this is the subset that concerns the hands.
//!
//! | Action           | Mouse / Keyboard        | Gamepad            | While a tool is equipped | While holding a prop    |
//! |------------------|-------------------------|--------------------|--------------------------|-------------------------|
//! | `UseEquipped`    | Left mouse              | RT                 | primary use              | blocked (`HandsFull`)   |
//! | `AltUseEquipped` | Right mouse             | LT                 | secondary use            | blocked (`HandsFull`)   |
//! | `PullObject`     | Hold right mouse or E   | Hold LT            | **blocked**              | (avian_pickup ignores)  |
//! | `DropObject`     | Press right mouse or E  | Press LT           | (nothing held)           | drops the prop          |
//! | `ThrowObject`    | Press left mouse        | Press RT           | (nothing held)           | throws the prop         |
//! | `CycleEquipped`  | Mouse wheel (every moving frame; read the sign), Press Q | Press D-pad right / left | game-defined | game-defined |
//! | `Stow`           | Press G                 | Press D-pad down   | game-defined             | game-defined            |
//!
//! Use and AltUse deliberately share buttons with Throw and Pull/Drop: the hands rule
//! makes them exclusive, so the mouse buttons and triggers are the tool's while a tool is
//! out and the prop's while a prop is held. Nothing sets `consume_input`, so every action
//! on a shared button still sees it; the rule alone decides which one acts. E (Pull/Drop)
//! and F (Interact) are taken, so Stow is G, and Q joins the wheel for cycling.
//!
//! One overlap remains by design: holding a prop *with* a tool equipped (equipped after
//! the pickup, since equipping blocks pulling), left mouse throws the prop and also
//! reports [`UseBlocked`] `HandsFull` for that press.
//!
//! # Hands rule
//!
//! **You can't use a tool and haul loot at the same time.** Hauling a big prop means you
//! can't scan or cut, which is real tension for free.
//!
//! - While the pickup actor (the player's camera) is avian_pickup `Holding` a prop,
//!   Use/AltUse do nothing: a press triggers [`UseBlocked`] with
//!   [`BlockReason::HandsFull`] instead of an [`EquipmentUse`]. A refused press stays
//!   refused while its button is held, even once the hands are empty (the prop was just
//!   thrown by that same click): a [hold](UseMode::Hold) tool only acts again after a
//!   fresh press.
//! - While a tool is [`Equipped`], pulling props is blocked by the
//!   [`BlockedWhileEquipped`] input condition, which the plugin puts on every
//!   `Action<PullObject>` (as a required component) and keeps in sync with [`Equipped`].
//!   Dropping is never blocked, so a prop held when a tool is equipped can still be put
//!   down.
//!
//! # Use pipeline
//!
//! In [`EquipmentSystems`], in `Update`:
//!
//! 1. **Input.** The player's use actions become [`UseRequest`] messages: one per frame
//!    the button is down, flagged `pressed` on the first. Game code (AI, tests) can write
//!    requests too.
//! 2. **Use.** For each request with an [`Equipped`] tool (others are ignored):
//!    - The tool's [`UseMode`] comes from [`EquipmentSettings`]: a [press](UseMode::Press)
//!      tool acts only on the `pressed` frame and costs `use_cost`; a
//!      [hold](UseMode::Hold) tool acts every frame and costs `use_cost × dt`.
//!    - A ray is cast from the camera along its view, with
//!      `planetes_props::pickup::pickup_query_filter()`, up to the tool's range.
//!    - The [hands rule](#hands-rule) and the charge are checked ([`decide_use`]); a
//!      refused press triggers [`UseBlocked`] (`HandsFull` or `NoCharge`).
//!    - [`EquipmentUse`] is triggered on the user, carrying the item, tool kind, slot,
//!      ray (origin, direction) and hit ([`UseHit`]: entity, body, point, normal, distance) and `dt`.
//!    - If any observer [consumed](EquipmentUse::consume) it, the cost is taken from the
//!      item's charge ([`ItemState::charge`](planetes_items::ItemState::charge)). When
//!      that empties it, [`EquipmentDepleted`] is triggered, after clearing [`Equipped`]
//!      if the tool is [`consumed_when_empty`](planetes_items::ToolParams::consumed_when_empty)
//!      (the patch kit).
//!
//! ## Charge is paid by observers
//!
//! A use is only charged if an observer calls [`EquipmentUse::consume`]. The cutter aimed
//! at a bare wall hits nothing it acts on, so it costs nothing; the scanner's observer
//! consumes every pulse. The alternative (always charge, let observers refund) puts the
//! burden on every tool to remember the refund and charges unhandled tools for nothing;
//! opt-in ties the cost to the one place that knows an effect happened, and consuming is
//! idempotent, so several observers reacting to one use never pay twice. The cost itself
//! is the pipeline's (see [`use_cost`]), so all tools spend charge the same way.
//!
//! ## Ballistic weapons
//!
//! Weapons will plug into the same pipeline: equipped like tools, an observer on
//! [`EquipmentUse`] for their kind spends ammo through `consume` and hands
//! the use ray ([`EquipmentUse::origin`], [`EquipmentUse::direction`]) to
//! `avian_bullet_trajectory` to fly a real projectile instead of
//! using the hitscan [`UseHit`].
//!
//! # Plugin order
//!
//! Add [`EquipmentPlugin`] after `EnhancedInputPlugin` and avian's `PhysicsPlugins`, as a
//! plugin, before the app's first update: registering [`BlockedWhileEquipped`] needs the
//! condition registry `EnhancedInputPlugin` inserts in `build` and consumes in `finish`,
//! and the required components must be registered before any player is spawned.

mod condition;
mod equipped;
mod events;
mod rules;
mod settings;
mod systems;

#[cfg(test)]
mod tests;

use bevy_ahoy::input::PullObject;
use bevy_app::{App, Plugin, PreUpdate, Update};
use bevy_ecs::schedule::{IntoScheduleConfigs, SystemSet};
use bevy_enhanced_input::prelude::{Action, EnhancedInputSystems, InputConditionAppExt};
use planetes_character::PlayerInput;

pub use condition::BlockedWhileEquipped;
pub use equipped::{Equipped, EquippedItem};
pub use events::{
    BlockReason, EquipmentDepleted, EquipmentUse, UseBlocked, UseHit, UseRequest, UseSlot,
};
pub use planetes_character::{AltUseEquipped, CycleEquipped, Stow, UseEquipped};
pub use rules::{CHARGE_EPSILON, can_afford, decide_use, spend, use_cost};
pub use settings::{EquipmentSettings, ToolUseConfig, UseMode};

/// Adds the use pipeline, the [`BlockedWhileEquipped`] condition and its sync, and
/// (unless the app inserted its own) the default [`EquipmentSettings`].
///
/// Makes [`Equipped`] a required component of `PlayerInput` and [`BlockedWhileEquipped`]
/// one of `Action<PullObject>`. See the [crate docs](crate#plugin-order) for where to add
/// it.
pub struct EquipmentPlugin;

impl Plugin for EquipmentPlugin {
    fn build(&self, app: &mut App) {
        // Custom conditions must be registered before `EnhancedInputPlugin::finish`, i.e.
        // during plugin build.
        app.add_input_condition::<BlockedWhileEquipped>();
        app.register_required_components::<PlayerInput, Equipped>()
            .register_required_components::<Action<PullObject>, BlockedWhileEquipped>();

        app.init_resource::<EquipmentSettings>()
            .init_resource::<systems::PendingUses>()
            .init_resource::<systems::DisarmedUses>()
            .add_message::<UseRequest>();

        // Before BEI evaluates this frame's input, so the pull is blocked in the first
        // frame after equipping.
        app.add_systems(
            PreUpdate,
            condition::sync_blocked_while_equipped.before(EnhancedInputSystems::Update),
        );
        app.configure_sets(
            Update,
            (EquipmentSystems::Input, EquipmentSystems::Use).chain(),
        );
        app.add_systems(
            Update,
            (
                systems::read_use_input.in_set(EquipmentSystems::Input),
                (systems::resolve_uses, systems::apply_uses)
                    .chain()
                    .in_set(EquipmentSystems::Use),
            ),
        );
    }
}

/// The use pipeline's systems, in `Update`, in order.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EquipmentSystems {
    /// Writes [`UseRequest`]s from the player's use actions. Game code writing its own
    /// requests orders itself before [`Use`](Self::Use).
    Input,
    /// Resolves requests and triggers [`EquipmentUse`], [`UseBlocked`] and
    /// [`EquipmentDepleted`]. Tool observers run inside it. Gate it with `run_if` for game
    /// states (the hub has no tools).
    Use,
}
