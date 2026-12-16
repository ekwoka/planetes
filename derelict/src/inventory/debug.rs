//! `DERELICT_DEBUG_INVENTORY`: demo inventories for screenshots and quick testing.
//!
//! A capture can't press keys, so this sets the inventory up instead:
//!
//! - `DERELICT_DEBUG_INVENTORY=1` (or `run`): deploys at startup, swaps the run's loadout
//!   for [`demo_loadout`] (a backpack with loot, stacks in the pockets, tools on the belt,
//!   a cutter in the hands) and opens the inventory screen.
//! - `DERELICT_DEBUG_INVENTORY=hub`: stays in the hub with [`demo_profile`] (a stash of
//!   assorted finds and a deploy loadout with a sling bag and a cutter).
//! - `sell`, `vendor`, `market`: the hub demo with a few runs of market history, on that
//!   tab of the market column (`sell` with a selection quoted). See
//!   [`market::demo`](crate::market::demo).
//!
//! Either way the profile lives in memory only (whatever `PLANETES_PROFILE` says), so a
//! demo never touches a real save. Unset, empty or `0`: off.

use bevy::prelude::*;
use planetes_inventory::{Bag, Loadout};
use planetes_items::{ItemCatalog, ItemInstance, ItemUidSource};

use super::screen::InventoryOpen;
use crate::catalog::Catalog;
use crate::loadout::PlayerLoadout;
use crate::profile::{Profile, ProfileStore};
use crate::run::{RunPlayer, RunState};

/// The environment variable. See the [module docs](self).
pub const DEBUG_INVENTORY_ENV: &str = "DERELICT_DEBUG_INVENTORY";
/// Seed of the demo items' uids.
const DEMO_UID_SEED: u64 = 0xDE30_0000_0001;

/// Which demo, from [`DEBUG_INVENTORY_ENV`].
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugInventory {
    Run,
    Hub,
}

impl DebugInventory {
    /// From the environment; `None` when off.
    pub fn from_env() -> Option<Self> {
        let value = std::env::var(DEBUG_INVENTORY_ENV).ok()?;
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "0" | "false" | "off" | "no" => None,
            // The market demos (`sell`, `vendor`, `market`) are the hub demo on another tab:
            // see `market::demo`.
            "hub" | "sell" | "vendor" | "market" => Some(Self::Hub),
            _ => Some(Self::Run),
        }
    }
}

/// Sets the demo up, if [`DEBUG_INVENTORY_ENV`] asks for one. Must run before the profile
/// plugin (it inserts the in-memory profile the plugin then keeps).
pub fn setup(app: &mut App) {
    let Some(mode) = DebugInventory::from_env() else {
        return;
    };
    info!("{DEBUG_INVENTORY_ENV}: {mode:?} demo, profile in memory only");
    let catalog = ItemCatalog::default_catalog();
    app.insert_resource(mode)
        .insert_resource(ProfileStore { path: None });
    match mode {
        DebugInventory::Hub => {
            app.insert_resource(demo_profile(&catalog));
        }
        DebugInventory::Run => {
            app.insert_resource(Profile::default())
                .add_systems(Startup, |mut next: ResMut<NextState<RunState>>| {
                    next.set(RunState::Deploying);
                })
                .add_systems(OnEnter(RunState::InRun), seed_run_demo);
        }
    }
}

/// Swaps in the demo loadout and opens the inventory, on the first run only.
fn seed_run_demo(
    catalog: Catalog,
    mut players: Query<&mut PlayerLoadout, With<RunPlayer>>,
    mut open: ResMut<InventoryOpen>,
    mut done: Local<bool>,
) {
    if *done {
        return;
    }
    *done = true;
    for mut loadout in &mut players {
        loadout.0 = demo_loadout(catalog.get());
    }
    open.0 = true;
}

fn item(
    catalog: &ItemCatalog,
    uids: &mut ItemUidSource,
    id: &str,
    count: u16,
) -> Option<ItemInstance> {
    let item = catalog.instance(id, uids.next_uid(), count);
    if item.is_none() {
        warn!("Demo: no \"{id}\" in the item catalog");
    }
    item
}

/// The run demo: see the [module docs](self). Items that don't fit are left out.
pub fn demo_loadout(catalog: &ItemCatalog) -> Loadout {
    let mut uids = ItemUidSource::new(DEMO_UID_SEED);
    let mut loadout = Loadout::new();
    let mut add = |loadout: &mut Loadout, id: &str, count: u16| {
        if let Some(item) = item(catalog, &mut uids, id, count) {
            let _ = loadout.stow(catalog, item);
        }
    };
    // Pockets first (no bag yet), then the bag fills.
    add(&mut loadout, "o2_canister", 2);
    add(&mut loadout, "data_chip", 3);
    add(&mut loadout, "patch_kit", 1);
    add(&mut loadout, "circuit_board", 2);
    let mut uids2 = ItemUidSource::new(DEMO_UID_SEED ^ 1);
    if let Some(backpack) = item(catalog, &mut uids2, "backpack", 1)
        && let Ok(bag) = Bag::new(catalog, backpack)
    {
        let _ = loadout.equip_back(bag);
    }
    let mut add = |loadout: &mut Loadout, id: &str, count: u16| {
        if let Some(item) = item(catalog, &mut uids2, id, count) {
            let _ = loadout.stow(catalog, item);
        }
    };
    add(&mut loadout, "black_box", 1);
    add(&mut loadout, "copper_wire", 7);
    add(&mut loadout, "power_cell", 2);
    add(&mut loadout, "servo", 1);
    add(&mut loadout, "polymer_sheet", 3);
    add(&mut loadout, "toaster", 1);
    add(&mut loadout, "sling_bag", 1);
    if let Some(scanner) = item(catalog, &mut uids2, "scanner", 1) {
        let _ = loadout.equip_belt(catalog, 0, scanner);
    }
    if let Some(kit) = item(catalog, &mut uids2, "patch_kit", 1) {
        let _ = loadout.equip_belt(catalog, 2, kit);
    }
    if let Some(mut cutter) = item(catalog, &mut uids2, "cutter", 1) {
        cutter.state.charge = cutter.state.charge.map(|charge| charge * 0.65);
        let _ = loadout.equip_hands(catalog, cutter);
    }
    loadout
}

/// The hub demo: see the [module docs](self).
pub fn demo_profile(catalog: &ItemCatalog) -> Profile {
    let mut uids = ItemUidSource::new(DEMO_UID_SEED ^ 2);
    let mut profile = Profile {
        credits: 1840,
        runs_completed: 7,
        deaths: 2,
        ..default()
    };
    let stash: Vec<ItemInstance> = [
        ("backpack", 1),
        ("black_box", 1),
        ("toolbox", 1),
        ("cutter", 1),
        ("scanner", 1),
        ("power_cell", 3),
        ("servo", 2),
        ("circuit_board", 4),
        ("copper_wire", 10),
        ("copper_wire", 6),
        ("scrap_metal", 8),
        ("polymer_sheet", 4),
        ("data_chip", 5),
        ("o2_canister", 3),
        ("patch_kit", 1),
        ("patch_kit", 1),
        ("toaster", 1),
        ("coffee_mug", 2),
    ]
    .into_iter()
    .filter_map(|(id, count)| item(catalog, &mut uids, id, count))
    .collect();
    profile.bank(catalog, stash);
    if let Some(rack) = item(catalog, &mut uids, "server_rack", 1) {
        profile.bulk.push(rack);
    }

    let mut next = Loadout::new();
    if let Some(sling) = item(catalog, &mut uids, "sling_bag", 1)
        && let Ok(bag) = Bag::new(catalog, sling)
    {
        let _ = next.equip_back(bag);
    }
    if let Some(cutter) = item(catalog, &mut uids, "cutter", 1) {
        let _ = next.equip_belt(catalog, 1, cutter);
    }
    for (id, count) in [("patch_kit", 1), ("o2_canister", 2)] {
        if let Some(item) = item(catalog, &mut uids, id, count) {
            let _ = next.stow(catalog, item);
        }
    }
    profile.next_loadout = next;
    profile
}
