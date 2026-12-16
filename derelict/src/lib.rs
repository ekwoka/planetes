//! # DERELICT
//!
//! A station extraction prototype: board a derelict space station from a landing pad, loot
//! it, and get back out. See `README.md` for the pitch and `PLAN.md` for how it is built.
//!
//! This crate is the game itself. The reusable pieces live in the `planetes_*` crates:
//! - `planetes_character`: the first-person player, its input and cursor capture;
//! - `planetes_props`: physical props as data, holding and floating labels;
//! - `planetes_items`: the item catalog (`assets/items/default.items.ron`) and loot tables;
//! - `planetes_inventory`: grids, the loadout and the stash;
//! - `planetes_market`: quick-sell prices, ticked once per run;
//! - `planetes_vitals`: oxygen, health and suit, atmosphere and damage volumes, death;
//! - `planetes_equipment`: the hands, the tool use pipeline and charge;
//! - `planetes_station`: the landing pad and the gray-box station it generates, with its
//!   loot rolled from the item catalog.
//!
//! # The loop
//!
//! Hub → Deploy → loot the station → carry it to the ship's hold → leave from the console →
//! results → hub; or die and lose what you carried. The modules:
//! - [`run`]: the [`RunState`](run::RunState) machine: deploying, the launch countdown,
//!   banking, death;
//! - [`ship`]: the gray-box ship on the landing pad: cabin, cargo hold, console;
//! - [`loadout`]: the player's [`PlayerLoadout`](loadout::PlayerLoadout) and the free basic
//!   kit;
//! - [`inventory`]: stowing loot, the inventory screen (Tab), the hands and encumbrance;
//! - [`profile`]: the saved [`Profile`](profile::Profile) (stash, bulk storage, market,
//!   counts), banking and the death wipe;
//! - [`market`]: quick-sell, the vendor and the market view in the hub, and taking the
//!   free kit back after a run (D6);
//! - [`hub`], [`results`], [`hud`]: the screens, over [`ui`]'s shared pieces;
//! - [`catalog`]: the item catalog as a system parameter;
//! - [`survival`]: the player's oxygen, the ship's cabin air, O2 canisters and their HUD (D4);
//! - [`hazards`]: live wires, breaches, locked lockers and sealed doors made live (D5);
//! - [`tools`]: the cutter, scanner and patch kit behaviors on `planetes_equipment` (D5);
//! - [`debug_env`]: `DERELICT_DEBUG_*` variables for captures (teleport, vitals, a scan).
//!
//! The station is generated when a run deploys, so the pad's "Generate station" button is
//! left out (`planetes_station::pad::PadOptions`) and so is `planetes_station`'s startup
//! generation (`NoStartupStation`), even for a capture or a `PLANETES_SEED`: captures of a
//! station use `DERELICT_AUTODEPLOY=1`, and wait for the deployed station to settle (see
//! "Captures" in [`run`]).
//!
//! The app (see `main.rs`) adds `DefaultPlugins` (with its window and asset settings) and
//! `planetes_capture::CapturePlugin` before this plugin.

pub mod catalog;
pub mod debug_env;
pub mod hazards;
pub mod hub;
pub mod hud;
pub mod inventory;
pub mod loadout;
pub mod market;
pub mod profile;
pub mod results;
pub mod run;
pub mod ship;
pub mod survival;
pub mod tools;
pub mod ui;

#[cfg(test)]
mod tests;

use avian3d::prelude::PhysicsPlugins;
use bevy::light::DirectionalLightShadowMap;
use bevy::prelude::*;
use bevy_ahoy::AhoyPlugins;
use bevy_enhanced_input::prelude::EnhancedInputPlugin;
use planetes_equipment::{EquipmentPlugin, EquipmentSystems};
use planetes_items::ItemsPlugin;
use planetes_station::capture::NoStartupStation;
use planetes_station::pad::PadOptions;
use planetes_vitals::VitalsPlugin;

/// The game: input, physics, the player, props, the station, the ship and the run loop.
///
/// Needs `DefaultPlugins` (or at least the windowing, asset, render, state and UI
/// plugins) added before it.
pub struct DerelictPlugin;

impl Plugin for DerelictPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            EnhancedInputPlugin,
            PhysicsPlugins::default(),
            AhoyPlugins::default(),
        ));
        // The `*.items.ron` loader, before the station loads its item catalog with it (the
        // station would add it too, but the game owns its item data).
        app.add_plugins(ItemsPlugin);
        // Deploying generates the station; there's no button for it, and no startup
        // generation either (a deploy holds captures itself: see "Captures" in `run`).
        app.insert_resource(PadOptions {
            generate_button: false,
        })
        .insert_resource(NoStartupStation);
        // Must be added after `EnhancedInputPlugin` (see `planetes_character`'s docs).
        app.add_plugins((
            planetes_character::plugin,
            planetes_props::plugin,
            planetes_character::cursor::plugin,
            planetes_station::plugin,
        ));
        app.add_plugins(VitalsPlugin::default());
        // The hands: after `EnhancedInputPlugin` (it registers an input condition). Tools are
        // only used while InRun (not during the launch countdown: see `tools`); the loadout
        // owns the tool and `Equipped` mirrors it (see `inventory::equip`).
        app.add_plugins(EquipmentPlugin).configure_sets(
            Update,
            EquipmentSystems::Use.run_if(in_state(run::RunState::InRun)),
        );
        // Before the profile plugin: a debug demo brings its own in-memory profile.
        inventory::debug::setup(app);
        app.add_plugins((
            profile::plugin,
            run::plugin,
            run::world_plugin,
            ship::plugin,
            hub::plugin,
            results::plugin,
            hud::plugin,
            inventory::plugin,
            inventory::ui_plugin,
        ));
        app.add_plugins((market::plugin, market::panel::plugin));
        app.add_plugins((
            survival::plugin,
            hazards::plugin,
            tools::plugin,
            debug_env::plugin,
        ));
        app.insert_resource(DirectionalLightShadowMap { size: 4096 });
        app.insert_resource(ClearColor(planetes_station::SPACE_COLOR));
        app.add_systems(Startup, spawn_starlight);
    }
}

/// Spawns the light of the space around the station.
fn spawn_starlight(mut commands: Commands) {
    commands.spawn_scene(planetes_station::starlight());
}
