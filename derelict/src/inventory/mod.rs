//! The inventory in play (milestone D2): stowing world items, the inventory screen, the
//! hands, encumbrance, and the hub's stash and deploy loadout widgets.
//!
//! The rules (grids, stacks, bags, slots, mass) are `planetes_inventory`'s; this module
//! connects them to the world, the input and the screen:
//!
//! - [`moves`]: inventory moves as pure functions (move, turn, split, drop, quick-equip),
//!   transactional and tested without a renderer. The screen and the hub only turn pointer
//!   input into these.
//! - [`stow`]: G puts the held / targeted world item into the loadout (or a bag on the
//!   back), dropping puts items back in the world; [`WorldBag`] keeps a dropped bag's
//!   contents with its prop.
//! - [`equip`]: the loadout's hands are the one owner of the tool in them, and
//!   `planetes_equipment::Equipped` mirrors them (charge written back every frame); wheel/Q
//!   cycles belt tools, 1–3 pick a slot.
//! - [`encumbrance`]: carried mass slows the player ([`EncumbranceSettings`]).
//! - [`view`] and [`screen`]: the grid and slot widgets, the inventory screen (Tab), and
//!   the drag-and-drop pointer handling shared with the hub.
//! - [`debug`](mod@debug): `DERELICT_DEBUG_INVENTORY`, demo inventories for screenshots.
//!
//! # Controls
//!
//! | Key                 | Does                                                        |
//! |---------------------|-------------------------------------------------------------|
//! | G                   | stow what you hold or aim at (a bag goes on an empty back)  |
//! | Tab                 | open / close the inventory (Esc closes too)                 |
//! | Mouse wheel, Q      | cycle the hands through the belt tools and empty hands      |
//! | 1, 2, 3             | take that belt slot's tool; again to put it away            |
//!
//! In the inventory screen (and the hub's grids) see [`screen`] for the pointer controls.
//!
//! [`plugin`] is the headless part (stow, hands sync, encumbrance, applying moves), which
//! the tests run without a window; [`ui_plugin`] adds the keys, the screen and the pointer.

pub mod debug;
pub mod encumbrance;
pub mod equip;
pub mod moves;
pub mod screen;
pub mod stow;
pub mod view;

#[cfg(test)]
mod tests;

use bevy::prelude::*;
use planetes_equipment::EquipmentSystems;

pub use encumbrance::{Encumbrance, EncumbranceSettings};
pub use screen::{InventoryAction, InventoryOpen};
pub use stow::{StowRequest, WorldBag};

/// Stowing, the hands sync, encumbrance and applying inventory actions; runs headless.
pub fn plugin(app: &mut App) {
    app.init_resource::<InventoryOpen>()
        .init_resource::<screen::DragState>()
        .init_resource::<screen::HoveredBlock>()
        .init_resource::<screen::SplitUids>()
        .init_resource::<EncumbranceSettings>()
        .add_message::<InventoryAction>()
        .add_observer(stow::request_stow)
        .add_observer(stow::stow)
        .add_observer(equip::cycle_on_input)
        .add_observer(equip::remove_depleted)
        .add_systems(
            Update,
            (
                // The systems that change the loadout run after the banking: see
                // "Loadout changes and banking" in `run`.
                equip::sync_equipment
                    .after(EquipmentSystems::Use)
                    .after(crate::run::BankRun),
                encumbrance::apply_encumbrance,
                screen::apply_actions.after(crate::run::BankRun),
            ),
        );
}

/// The keys, the inventory screen and the pointer; needs a window and the UI.
pub fn ui_plugin(app: &mut App) {
    app.add_systems(Startup, screen::spawn_ghost).add_systems(
        Update,
        (
            screen::toggle_screen,
            equip::number_keys.after(crate::run::BankRun).run_if(
                |state: Res<State<crate::run::RunState>>, open: Res<InventoryOpen>| {
                    state.is_playing() && !open.0
                },
            ),
            screen::sync_screen,
            screen::handle_pointer.before(screen::apply_actions),
            screen::style_drag,
            screen::update_notice_lines,
        )
            .chain(),
    );
}
