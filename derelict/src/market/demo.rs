//! Market demos for screenshots: `DERELICT_DEBUG_INVENTORY=sell`, `vendor` or `market`.
//!
//! Each is the hub demo (`inventory::debug`, an in-memory profile) plus a few runs of
//! market history ([`demo_market`]: copper wire and scrap dumped two runs ago, data chips
//! one run ago, both recovering since), shown on that tab of the market column. `sell`
//! also selects every copper wire, two data chips and the server rack in bulk, so the
//! quote shows in-batch pressure on a price that is still down from the dump.

use bevy::prelude::*;
use planetes_items::{ItemCatalog, ItemInstance, ItemUidSource};
use planetes_market::{MarketSettings, commit, quote, sale_lines, tick};

use super::panel::HubTab;
use super::sell::{Selection, sellable};
use crate::inventory::debug::{DEBUG_INVENTORY_ENV, DebugInventory};
use crate::profile::Profile;

/// Seed of the demo's sold items' uids (never in the profile).
const DEMO_SOLD_UIDS: u64 = 0xDE60_0000_0001;

/// Which market demo the environment asks for, if any.
fn demo_tab() -> Option<HubTab> {
    let value = std::env::var(DEBUG_INVENTORY_ENV).ok()?;
    match value.trim().to_ascii_lowercase().as_str() {
        "sell" => Some(HubTab::Sell),
        "vendor" => Some(HubTab::Vendor),
        "market" => Some(HubTab::Market),
        _ => None,
    }
}

/// Sets the demo up on top of the hub demo's profile. Needs the [`Profile`] and
/// [`DebugInventory`] resources already in the app (the inventory demo and the profile
/// plugin run first).
pub fn setup(app: &mut App) {
    let Some(tab) = demo_tab() else {
        return;
    };
    if app.world().get_resource::<DebugInventory>() != Some(&DebugInventory::Hub) {
        return;
    }
    let catalog = ItemCatalog::default_catalog();
    let settings = MarketSettings::default();
    let mut profile = app.world().resource::<Profile>().clone();
    demo_market(&mut profile, &catalog, &settings);
    let mut selection = Selection::default();
    if tab == HubTab::Sell {
        let available = sellable(&profile, &catalog);
        selection.toggle_kind(&available, "copper_wire");
        selection.adjust_kind(&available, "data_chip", 2);
        selection.toggle_kind(&available, "server_rack");
    }
    app.insert_resource(profile)
        .insert_resource(selection)
        .insert_resource(tab);
}

/// Plays three runs of market history into `profile`: run 1 dumps 12 copper wire and 8
/// scrap metal, run 2 sells 5 data chips, run 3 sells nothing; the market ticks after
/// each, and every step is recorded in the history.
pub fn demo_market(profile: &mut Profile, catalog: &ItemCatalog, settings: &MarketSettings) {
    let mut uids = ItemUidSource::new(DEMO_SOLD_UIDS);
    let mut sell = |profile: &mut Profile, batch: &[(&str, u16)]| {
        let items: Vec<ItemInstance> = batch
            .iter()
            .filter_map(|(id, count)| catalog.instance(id, uids.next_uid(), *count))
            .collect();
        let Ok(lines) = sale_lines(catalog, &items) else {
            return;
        };
        let sale = quote(&profile.market, settings, &lines);
        // The demo keeps its credits: this is history, not a sale to pay for now.
        let _ = commit(&mut profile.market, &sale);
        let market = profile.market.clone();
        profile.market_history.record(&market);
    };
    let tick_run = |profile: &mut Profile, seed: u64| {
        tick(&mut profile.market, settings, seed);
        let market = profile.market.clone();
        profile.market_history.record(&market);
    };
    let market = profile.market.clone();
    profile.market_history.record(&market);
    sell(
        profile,
        &[("copper_wire", 10), ("copper_wire", 2), ("scrap_metal", 8)],
    );
    tick_run(profile, 11);
    sell(profile, &[("data_chip", 5)]);
    tick_run(profile, 12);
    tick_run(profile, 13);
}
