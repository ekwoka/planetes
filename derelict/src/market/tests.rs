//! Tests of D6: selection, quote and sell on a `Profile`, stale quotes, the vendor, the
//! kit-faucet rule, the market history, and the market plugin in a headless `App`.

use bevy::prelude::*;
use bevy::state::app::StatesPlugin;
use planetes_items::{ItemCatalog, ItemInstance, ItemUidSource};
use planetes_market::{MarketSettings, Priced, quote, sale_lines, tick};

use super::sell::{Avail, index_badge, kind_lines, price_run};
use super::*;
use crate::loadout::{KIT_OXYGEN, KIT_SCANNER, loaner};
use crate::profile::{ItemFate, MarketTuning, ReportLine, RunOutcome};
use crate::run::HudNotice;

fn catalog() -> ItemCatalog {
    ItemCatalog::default_catalog()
}

fn item(catalog: &ItemCatalog, uids: &mut ItemUidSource, id: &str, count: u16) -> ItemInstance {
    catalog
        .instance(id, uids.next_uid(), count)
        .unwrap_or_else(|| panic!("no {id} in the default catalog"))
}

/// A profile with two copper wire stacks (10 + 6), 3 data chips and a cutter in the
/// stash, and a server rack in bulk.
fn stocked(catalog: &ItemCatalog) -> Profile {
    let mut uids = ItemUidSource::new(0x5E11);
    let mut profile = Profile::default();
    let items = vec![
        item(catalog, &mut uids, "copper_wire", 10),
        item(catalog, &mut uids, "copper_wire", 6),
        item(catalog, &mut uids, "data_chip", 3),
        item(catalog, &mut uids, "cutter", 1),
        item(catalog, &mut uids, "server_rack", 1),
    ];
    profile.bank(catalog, items);
    profile
}

fn units_in_profile(profile: &Profile, id: &str) -> u32 {
    profile
        .stash
        .grid
        .items()
        .chain(&profile.bulk)
        .filter(|i| i.def == id)
        .map(|i| u32::from(i.count))
        .sum()
}

fn uid_of(profile: &Profile, id: &str, count: u16) -> planetes_items::ItemUid {
    profile
        .stash
        .grid
        .items()
        .chain(&profile.bulk)
        .find(|i| i.def == id && i.count == count)
        .map(|i| i.uid)
        .unwrap_or_else(|| panic!("no {id} x{count}"))
}

// ------------------------------------------------------------------ Selection (pure)

#[test]
fn toggle_selects_a_whole_stack_and_again_deselects_it() {
    let catalog = catalog();
    let profile = stocked(&catalog);
    let available = sellable(&profile, &catalog);
    let wire = available
        .iter()
        .find(|a| a.item.def == "copper_wire")
        .unwrap();
    let mut selection = Selection::default();
    selection.toggle(wire.source, wire.item);
    assert_eq!(
        selection.count(wire.source, wire.item.uid),
        Some(wire.item.count)
    );
    selection.toggle(wire.source, wire.item);
    assert!(selection.is_empty());
}

#[test]
fn toggle_kind_selects_every_unit_then_none() {
    let catalog = catalog();
    let profile = stocked(&catalog);
    let available = sellable(&profile, &catalog);
    let mut selection = Selection::default();
    selection.toggle_kind(&available, "copper_wire");
    assert_eq!(selection.units_of(&available, "copper_wire"), (16, 16));
    assert_eq!(selection.units_of(&available, "data_chip"), (0, 3));
    // Partly selected: "all" fills it rather than clearing.
    selection.adjust_kind(&available, "copper_wire", -3);
    selection.toggle_kind(&available, "copper_wire");
    assert_eq!(selection.units_of(&available, "copper_wire"), (16, 16));
    selection.toggle_kind(&available, "copper_wire");
    assert_eq!(selection.units_of(&available, "copper_wire"), (0, 16));
}

#[test]
fn adjust_kind_selects_partial_stacks_one_unit_at_a_time() {
    let catalog = catalog();
    let profile = stocked(&catalog);
    let available = sellable(&profile, &catalog);
    let mut selection = Selection::default();
    assert_eq!(selection.adjust_kind(&available, "copper_wire", 12), 12);
    // The first stack fills first, then the second.
    let counts: Vec<u16> = available
        .iter()
        .filter(|a| a.item.def == "copper_wire")
        .filter_map(|a| selection.count(a.source, a.item.uid))
        .collect();
    assert_eq!(counts.iter().sum::<u16>(), 12);
    assert!(counts.contains(&10) || counts.contains(&6), "{counts:?}");
    // Can't add more than there is, nor remove below none.
    assert_eq!(selection.adjust_kind(&available, "copper_wire", 10), 4);
    assert_eq!(selection.adjust_kind(&available, "copper_wire", -20), 16);
    assert!(selection.is_empty());
    selection.deselect_kind(&available, "copper_wire");
    assert!(selection.is_empty());
}

#[test]
fn prune_drops_gone_stacks_and_caps_counts() {
    let catalog = catalog();
    let mut profile = stocked(&catalog);
    let mut selection = Selection::default();
    let available = sellable(&profile, &catalog);
    selection.toggle_kind(&available, "copper_wire");
    selection.toggle_kind(&available, "data_chip");
    let chips = uid_of(&profile, "data_chip", 3);
    let ten = uid_of(&profile, "copper_wire", 10);
    profile.stash.grid.remove(chips);
    profile.stash.grid.item_mut(ten).unwrap().count = 4;
    let available = sellable(&profile, &catalog);
    assert!(selection.prune(&available));
    assert_eq!(selection.count(Source::Stash, chips), None);
    assert_eq!(selection.count(Source::Stash, ten), Some(4));
    assert!(!selection.prune(&available), "nothing more to prune");
}

#[test]
fn loaners_and_worthless_items_are_not_sellable() {
    let catalog = catalog();
    let mut profile = stocked(&catalog);
    let mut uids = ItemUidSource::new(77);
    profile
        .bulk
        .push(loaner(item(&catalog, &mut uids, KIT_SCANNER, 1)));
    let available: Vec<Avail<'_>> = sellable(&profile, &catalog);
    assert!(available.iter().all(|a| !a.item.state.loaner));
    assert!(
        available
            .iter()
            .any(|a| a.item.def == "server_rack" && a.source == Source::Bulk)
    );
}

#[test]
fn resolve_sorts_by_kind_then_most_valuable_unit_first() {
    let catalog = catalog();
    let mut profile = stocked(&catalog);
    let mut uids = ItemUidSource::new(78);
    let mut empty_cutter = item(&catalog, &mut uids, "cutter", 1);
    empty_cutter.state.charge = Some(0.0);
    profile.bulk.push(empty_cutter);
    let available = sellable(&profile, &catalog);
    let mut selection = Selection::default();
    selection.toggle_kind(&available, "cutter");
    selection.toggle_kind(&available, "copper_wire");
    let picks = selection.resolve(&available, &catalog);
    let ids: Vec<&str> = picks.iter().map(|p| p.item.def.as_str()).collect();
    assert_eq!(ids, ["copper_wire", "copper_wire", "cutter", "cutter"]);
    // The full cutter (stash) sells before the empty one (bulk), at the higher index.
    assert_eq!(
        picks[2].item.state.charge,
        catalog.get("cutter").unwrap().initial_charge()
    );
    assert_eq!(picks[3].item.state.charge, Some(0.0));
}

// ------------------------------------------------------------------ Quote and sell

#[test]
fn selling_adds_credits_removes_items_and_lowers_the_index() {
    let catalog = catalog();
    let settings = MarketSettings::default();
    let mut profile = stocked(&catalog);
    let available = sellable(&profile, &catalog);
    let mut selection = Selection::default();
    selection.toggle_kind(&available, "copper_wire");
    selection.adjust_kind(&available, "data_chip", 2);
    selection.toggle_kind(&available, "server_rack");

    let sale = quote_selection(&profile, &catalog, &settings, &selection)
        .unwrap()
        .expect("something selected");
    // In-batch pressure: 16 wires, each no dearer than the one before, the last cheaper.
    let kinds = kind_lines(&sale.quote);
    let wire = kinds.iter().find(|k| k.def == "copper_wire").unwrap();
    assert_eq!(wire.unit_prices.len(), 16);
    assert!(wire.unit_prices.windows(2).all(|w| w[0] >= w[1]));
    assert!(wire.unit_prices[15] < wire.unit_prices[0]);
    assert_eq!(wire.index, 1.0);

    let total = profile.sell(&catalog, &sale).expect("a fresh quote sells");
    assert_eq!(total, sale.quote.total);
    assert_eq!(profile.credits, total);
    assert_eq!(units_in_profile(&profile, "copper_wire"), 0);
    assert_eq!(
        units_in_profile(&profile, "data_chip"),
        1,
        "one chip of 3 left"
    );
    assert_eq!(units_in_profile(&profile, "server_rack"), 0);
    assert_eq!(units_in_profile(&profile, "cutter"), 1, "not selected");
    let wire_def = catalog.get("copper_wire").unwrap();
    assert!(profile.market.index_of(&wire_def.market_item()) < 0.6);
    // The history saw the sale.
    assert_eq!(
        profile.market_history.points.last().unwrap().revision,
        profile.market.revision
    );

    // Selling the same kind again now pays less per unit.
    let mut uids = ItemUidSource::new(99);
    profile
        .stash
        .grid
        .auto_place(&catalog, item(&catalog, &mut uids, "copper_wire", 5))
        .unwrap();
    let available = sellable(&profile, &catalog);
    let mut again = Selection::default();
    again.toggle_kind(&available, "copper_wire");
    let second = quote_selection(&profile, &catalog, &settings, &again)
        .unwrap()
        .unwrap();
    assert!(second.quote.lines[0].unit_prices[0] < wire.unit_prices[0]);
}

#[test]
fn a_stale_quote_is_refused_and_requoted() {
    let catalog = catalog();
    let settings = MarketSettings::default();
    let mut profile = stocked(&catalog);
    let available = sellable(&profile, &catalog);
    let mut selection = Selection::default();
    selection.toggle_kind(&available, "copper_wire");
    let sale = quote_selection(&profile, &catalog, &settings, &selection)
        .unwrap()
        .unwrap();
    let shown = SellQuote(Some(sale.clone()));
    assert!(!shown.is_stale(&profile.market));

    // A run passes: the market ticks under the quote.
    tick(&mut profile.market, &settings, 3);
    assert!(shown.is_stale(&profile.market));
    let before = profile.clone();
    assert!(matches!(
        profile.sell(&catalog, &sale),
        Err(SellError::Stale(_))
    ));
    assert_eq!(profile, before, "a refused sale changes nothing");

    let fresh = quote_selection(&profile, &catalog, &settings, &selection)
        .unwrap()
        .unwrap();
    assert_eq!(fresh.quote.revision, profile.market.revision);
    assert!(profile.sell(&catalog, &fresh).is_ok());
}

#[test]
fn a_quote_for_items_no_longer_there_is_refused() {
    let catalog = catalog();
    let settings = MarketSettings::default();
    let mut profile = stocked(&catalog);
    let available = sellable(&profile, &catalog);
    let mut selection = Selection::default();
    selection.toggle_kind(&available, "data_chip");
    let sale = quote_selection(&profile, &catalog, &settings, &selection)
        .unwrap()
        .unwrap();
    let chips = uid_of(&profile, "data_chip", 3);
    profile.stash.grid.item_mut(chips).unwrap().count = 1;
    let before = profile.clone();
    assert_eq!(
        profile.sell(&catalog, &sale),
        Err(SellError::Missing(chips))
    );
    assert_eq!(profile, before);
}

#[test]
fn price_text_shows_the_pressure() {
    assert_eq!(price_run(&[12, 12, 11], 9), "12, 12, 11");
    assert_eq!(
        price_run(&[12, 12, 11, 11, 10, 10, 10, 9, 9, 9, 8], 5),
        "12, 12, 11, 11, ..., 8"
    );
    assert_eq!(index_badge(1.0), "=");
    assert_eq!(index_badge(0.85), "v15%");
    assert_eq!(index_badge(1.03), "^3%");
}

// ------------------------------------------------------------------ Vendor

#[test]
fn buying_takes_credits_and_places_the_item() {
    let catalog = catalog();
    let settings = MarketSettings::default();
    let mut profile = Profile {
        credits: 1000,
        ..default()
    };
    let stock = VendorStock::default();
    let canister = stock.items.iter().find(|l| l.id == KIT_OXYGEN).unwrap();
    let price = profile.vendor_price(&catalog, &settings, canister).unwrap();
    assert_eq!(price, 60, "30 cr base, 2x markup, index 1.0");
    let counter = profile.uid_counter;
    let market = profile.market.clone();

    let purchase = profile
        .buy(&catalog, &settings, canister)
        .expect("affordable");
    assert_eq!(purchase.price, price);
    assert!(!purchase.to_bulk);
    assert_eq!(profile.credits, 1000 - price);
    assert_eq!(units_in_profile(&profile, KIT_OXYGEN), 1);
    assert!(!purchase.item.state.loaner, "bought items are the player's");
    assert!(
        profile.uid_counter > counter,
        "a fresh uid from the profile"
    );
    assert_eq!(profile.market, market, "buying doesn't move the market");

    // A second one tops up the stack.
    profile.buy(&catalog, &settings, canister).unwrap();
    assert_eq!(units_in_profile(&profile, KIT_OXYGEN), 2);
}

#[test]
fn buying_without_the_credits_is_refused() {
    let catalog = catalog();
    let settings = MarketSettings::default();
    let mut profile = Profile {
        credits: 100,
        ..default()
    };
    let cutter = VendorItem {
        id: "cutter".to_owned(),
        markup: super::vendor::DEFAULT_MARKUP,
    };
    let before = profile.clone();
    assert_eq!(
        profile.buy(&catalog, &settings, &cutter),
        Err(BuyError::TooExpensive {
            price: 440,
            credits: 100
        })
    );
    assert_eq!(profile, before);
    let nothing = VendorItem {
        id: "unobtainium".to_owned(),
        markup: 2.0,
    };
    assert!(matches!(
        profile.buy(&catalog, &settings, &nothing),
        Err(BuyError::UnknownItem(_))
    ));
}

#[test]
fn a_full_stash_sends_purchases_to_bulk() {
    let catalog = catalog();
    let settings = MarketSettings::default();
    let mut profile = Profile {
        credits: 10_000,
        stash: planetes_inventory::Stash::with_size(UVec2::new(1, 1)),
        ..default()
    };
    let sling = VendorItem {
        id: "sling_bag".to_owned(),
        markup: 2.0,
    };
    let purchase = profile.buy(&catalog, &settings, &sling).unwrap();
    assert!(purchase.to_bulk);
    assert_eq!(profile.bulk.len(), 1);
}

#[test]
fn buying_then_selling_never_profits() {
    let catalog = catalog();
    let settings = MarketSettings::default();
    // Even a stock list asking for no markup at all.
    let mut lines = VendorStock::default().items;
    lines.push(VendorItem {
        id: "patch_kit".to_owned(),
        markup: 1.0,
    });
    let steps: Vec<f32> = (0..=35).map(|i| 0.25 + i as f32 * 0.05).collect();
    for line in &lines {
        let def = catalog.get(&line.id).unwrap();
        for &buy_at in &steps {
            let mut market = planetes_market::MarketState::default();
            market.items.insert(line.id.clone(), buy_at);
            let price = vendor_price(def, &market, &settings, line.markup);
            // Sell it at any index the market can reach, then or later: the first unit of
            // a batch gets the best price.
            for &sell_at in &steps {
                let mut later = planetes_market::MarketState::default();
                later.items.insert(line.id.clone(), sell_at);
                let fresh = def.instance(planetes_items::ItemUid(1), 1);
                let lines = sale_lines(&catalog, std::slice::from_ref(&fresh)).unwrap();
                let sold = quote(&later, &settings, &lines).total;
                assert!(
                    sold <= price,
                    "{}: bought at index {buy_at} for {price}, sold at {sell_at} for {sold}",
                    line.id
                );
            }
        }
    }
}

#[test]
fn vendor_prices_follow_the_index_up_but_not_down() {
    let catalog = catalog();
    let settings = MarketSettings::default();
    let def = catalog.get("patch_kit").unwrap();
    let mut market = planetes_market::MarketState::default();
    let base = vendor_price(def, &market, &settings, 2.0);
    market.items.insert("patch_kit".to_owned(), 0.4);
    assert_eq!(vendor_price(def, &market, &settings, 2.0), base);
    market.items.insert("patch_kit".to_owned(), 1.1);
    assert!(vendor_price(def, &market, &settings, 2.0) > base);
}

#[test]
fn vendor_stock_round_trips_as_ron_with_defaults() {
    let stock: VendorStock = ron::from_str("(items: [(id: \"cutter\")])").unwrap();
    assert_eq!(stock.items[0].markup, super::vendor::DEFAULT_MARKUP);
    let default: VendorStock = ron::from_str("()").unwrap();
    assert_eq!(default, VendorStock::default());
    let text = ron::to_string(&VendorStock::default()).unwrap();
    assert_eq!(
        ron::from_str::<VendorStock>(&text).unwrap(),
        VendorStock::default()
    );
    let catalog = catalog();
    for line in &default.items {
        assert!(
            catalog.get(&line.id).is_some(),
            "{} in the catalog",
            line.id
        );
    }
}

// ------------------------------------------------------------------ The kit faucet

#[test]
fn the_kit_is_a_loaner_and_is_reclaimed_after_extraction() {
    let catalog = catalog();
    let mut profile = Profile::default();
    let mut uids = ItemUidSource::new(0x0C17);
    // The player's own scanner and canisters, chosen for the run.
    let own_scanner = item(&catalog, &mut uids, KIT_SCANNER, 1);
    let own_canisters = item(&catalog, &mut uids, KIT_OXYGEN, 2);
    let _ = profile.next_loadout.stow(&catalog, own_scanner).unwrap();
    let _ = profile.next_loadout.stow(&catalog, own_canisters).unwrap();

    let (mut loadout, _) = profile.take_deploy_loadout(&catalog, 31);
    let loaners: Vec<&ItemInstance> = loadout.items().filter(|i| i.state.loaner).collect();
    let mut kit: Vec<&str> = loaners.iter().map(|i| i.def.as_str()).collect();
    kit.sort_unstable();
    assert_eq!(kit, [KIT_OXYGEN, KIT_SCANNER], "exactly the kit is on loan");
    // The kit canister didn't merge into the player's stack.
    let canister_stacks: Vec<u16> = loadout
        .items()
        .filter(|i| i.def == KIT_OXYGEN)
        .map(|i| i.count)
        .collect();
    assert_eq!(canister_stacks.len(), 2, "{canister_stacks:?}");

    // Extraction banks the player's own items; the kit goes back to the ship.
    let report = profile.finish_run(
        &catalog,
        &MarketSettings::default(),
        RunOutcome::Extracted,
        31,
        1.0,
        loadout.take_all(),
    );
    let returned: Vec<&ReportLine> = report
        .lines
        .iter()
        .filter(|line| line.fate == ItemFate::Returned)
        .collect();
    assert_eq!(returned.len(), 2);
    assert!(returned.iter().all(|line| line.item.state.loaner));
    assert!(!profile.has_loaners(), "the kit never reaches the profile");
    assert!(profile.reclaim_loaners(&catalog).is_empty());
    assert_eq!(
        units_in_profile(&profile, KIT_SCANNER),
        1,
        "only the player's own"
    );
    assert_eq!(
        units_in_profile(&profile, KIT_OXYGEN),
        2,
        "only the player's own"
    );

    // So ten runs of the kit leave the profile exactly as rich as before.
    let credits = profile.credits;
    for seed in 0..10 {
        let (mut loadout, _) = profile.take_deploy_loadout(&catalog, seed);
        profile.finish_run(
            &catalog,
            &MarketSettings::default(),
            RunOutcome::Extracted,
            seed,
            1.0,
            loadout.take_all(),
        );
    }
    assert_eq!(units_in_profile(&profile, KIT_SCANNER), 1);
    assert_eq!(units_in_profile(&profile, KIT_OXYGEN), 2);
    assert_eq!(profile.credits, credits);
}

/// Loaners are set aside before banking: they can't take the last stash spot from an owned
/// item and push it into bulk.
#[test]
fn owned_items_get_the_stash_space_not_loaners() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(0x10A7);
    // Room for exactly one 1x2 item.
    let mut profile = Profile {
        stash: planetes_inventory::Stash::with_size(UVec2::new(1, 2)),
        ..default()
    };
    // As `take_all` orders them: the belt's kit scanner before the pockets' canister,
    // both 1x2, so before this rule the loaner took the spot.
    let kit_scanner = loaner(item(&catalog, &mut uids, KIT_SCANNER, 1));
    let own_canister = item(&catalog, &mut uids, KIT_OXYGEN, 1);
    let report = profile.finish_run(
        &catalog,
        &MarketSettings::default(),
        RunOutcome::Extracted,
        3,
        1.0,
        vec![kit_scanner.clone(), own_canister.clone()],
    );
    assert!(profile.stash.grid.contains(own_canister.uid));
    assert!(profile.bulk.is_empty());
    assert!(!profile.has_loaners());
    let fate = |uid| {
        report
            .lines
            .iter()
            .find(|line| line.item.uid == uid)
            .map(|line| line.fate)
    };
    assert_eq!(fate(own_canister.uid), Some(ItemFate::Stash));
    assert_eq!(fate(kit_scanner.uid), Some(ItemFate::Returned));
    // The banked total is the canister's alone.
    assert_eq!(
        report.value(&catalog, ItemFate::Stash) + report.value(&catalog, ItemFate::Bulk),
        catalog.value_of(&own_canister)
    );
}

/// On a death, loaners are returned, not lost: the lost total is the player's own items.
#[test]
fn loaners_are_returned_not_lost_on_death() {
    let catalog = catalog();
    let mut profile = Profile::default();
    let mut uids = ItemUidSource::new(0xDEAD);
    let own = item(&catalog, &mut uids, "cutter", 1);
    let _ = profile.next_loadout.stow(&catalog, own.clone()).unwrap();
    let (mut loadout, _) = profile.take_deploy_loadout(&catalog, 4);
    let report = profile.finish_run(
        &catalog,
        &MarketSettings::default(),
        RunOutcome::Died(planetes_vitals::DamageKind::Generic),
        4,
        1.0,
        loadout.take_all(),
    );
    let lost: Vec<&str> = report
        .lines
        .iter()
        .filter(|line| line.fate == ItemFate::Lost)
        .map(|line| line.item.def.as_str())
        .collect();
    assert_eq!(lost, ["cutter"]);
    let mut returned: Vec<&str> = report
        .lines
        .iter()
        .filter(|line| line.fate == ItemFate::Returned)
        .map(|line| line.item.def.as_str())
        .collect();
    returned.sort_unstable();
    assert_eq!(returned, [KIT_OXYGEN, KIT_SCANNER]);
    assert_eq!(
        report.value(&catalog, ItemFate::Lost),
        catalog.value_of(&own)
    );
    assert_eq!(profile.deaths, 1);
}

/// Loaners never reach the saved profile, on an extraction or a death.
#[test]
fn loaners_never_touch_the_saved_file() {
    let catalog = catalog();
    let dir = std::env::temp_dir().join(format!(
        "derelict-loaners-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos())
    ));
    let path = dir.join("profile.ron");
    let mut profile = Profile::default();
    for (seed, outcome) in [
        (1, RunOutcome::Extracted),
        (2, RunOutcome::Died(planetes_vitals::DamageKind::Generic)),
    ] {
        let (mut loadout, _) = profile.take_deploy_loadout(&catalog, seed);
        profile.finish_run(
            &catalog,
            &MarketSettings::default(),
            outcome,
            seed,
            1.0,
            loadout.take_all(),
        );
        crate::profile::save_profile(&path, &profile).expect("saved");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(!text.contains("loaner"), "{text}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn loaners_survive_a_save_and_load() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(5);
    let kit = loaner(item(&catalog, &mut uids, KIT_SCANNER, 1));
    let text = ron::to_string(&kit).unwrap();
    assert!(text.contains("loaner"));
    let back: ItemInstance = ron::from_str(&text).unwrap();
    assert!(back.state.loaner);
    // Owned items don't write the flag (old saves and new ones look the same).
    let owned = item(&catalog, &mut uids, KIT_SCANNER, 1);
    assert!(!ron::to_string(&owned).unwrap().contains("loaner"));
}

// ------------------------------------------------------------------ History

#[test]
fn history_records_each_revision_once_and_marks_runs() {
    let catalog = catalog();
    let settings = MarketSettings::default();
    let mut profile = stocked(&catalog);
    super::demo::demo_market(&mut profile, &catalog, &settings);
    let series = profile.market_history.series("copper_wire");
    // Start, the dump, a tick, the chip sale, two ticks.
    assert_eq!(series.len(), 6);
    assert_eq!(series[0], (1.0, false));
    assert!(series[1].0 < 0.65, "dumped: {series:?}");
    assert!(series[2].1, "a run passed");
    assert!(series[2].0 > series[1].0, "and the price recovered");
    assert!(series[5].0 > series[2].0);
    let market = profile.market.clone();
    assert!(!profile.market_history.record(&market), "same revision");
    for _ in 0..20 {
        tick(&mut profile.market, &settings, 1);
        let market = profile.market.clone();
        profile.market_history.record(&market);
    }
    assert_eq!(profile.market_history.points.len(), HISTORY_POINTS);
}

// ------------------------------------------------------------------ The plugin

fn app(profile: Profile) -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, StatesPlugin))
        .init_state::<RunState>()
        .init_resource::<HudNotice>()
        .init_resource::<MarketTuning>()
        .insert_resource(profile)
        .add_plugins(super::plugin);
    app.update();
    app
}

#[test]
fn the_hub_sells_the_selection_through_actions() {
    let catalog = catalog();
    let mut app = app(stocked(&catalog));
    app.world_mut().write_message(MarketAction::ToggleKind {
        def: "copper_wire".to_owned(),
    });
    app.update();
    let total = app
        .world()
        .resource::<SellQuote>()
        .0
        .as_ref()
        .expect("quoted")
        .quote
        .total;
    assert!(total > 0);
    app.world_mut().write_message(MarketAction::Sell);
    app.update();
    let profile = app.world().resource::<Profile>();
    assert_eq!(profile.credits, total);
    assert_eq!(units_in_profile(profile, "copper_wire"), 0);
    assert!(app.world().resource::<Selection>().is_empty());
}

#[test]
fn the_hub_requotes_when_the_market_ticks() {
    let catalog = catalog();
    let mut app = app(stocked(&catalog));
    app.world_mut().write_message(MarketAction::ToggleKind {
        def: "data_chip".to_owned(),
    });
    app.update();
    let before = app.world().resource::<SellQuote>().0.clone().unwrap();
    {
        let mut profile = app.world_mut().resource_mut::<Profile>();
        profile.market.items.insert("data_chip".to_owned(), 0.5);
        tick(&mut profile.market, &MarketSettings::default(), 9);
    }
    app.update();
    let after = app.world().resource::<SellQuote>().0.clone().unwrap();
    assert_ne!(after.quote.revision, before.quote.revision);
    assert_eq!(
        after.quote.revision,
        app.world().resource::<Profile>().market.revision
    );
    assert!(after.quote.total < before.quote.total);
}

#[test]
fn the_plugin_reclaims_banked_loaners() {
    let catalog = catalog();
    let mut profile = stocked(&catalog);
    let mut uids = ItemUidSource::new(6);
    profile
        .stash
        .grid
        .auto_place(&catalog, loaner(item(&catalog, &mut uids, KIT_OXYGEN, 1)))
        .unwrap();
    profile
        .bulk
        .push(loaner(item(&catalog, &mut uids, KIT_SCANNER, 1)));
    let mut app = app(profile);
    app.update();
    let profile = app.world().resource::<Profile>();
    assert_eq!(units_in_profile(profile, KIT_OXYGEN), 0);
    assert_eq!(units_in_profile(profile, KIT_SCANNER), 0);
    assert_eq!(units_in_profile(profile, "copper_wire"), 16);
}

/// An old save with a loaner bag on the next run's back: the bag goes, the player's own
/// items in it go to the stash, and the reclaim happens once (it doesn't keep finding
/// loaners and changing the profile every frame).
#[test]
fn a_loaner_bag_in_the_next_loadout_is_reclaimed_keeping_its_contents() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(0xBA6);
    let mut profile = Profile::default();
    let mut bag =
        planetes_inventory::Bag::new(&catalog, loaner(item(&catalog, &mut uids, "sling_bag", 1)))
            .unwrap();
    let chips = item(&catalog, &mut uids, "data_chip", 3);
    bag.grid_mut().auto_place(&catalog, chips.clone()).unwrap();
    bag.grid_mut()
        .auto_place(&catalog, loaner(item(&catalog, &mut uids, KIT_OXYGEN, 1)))
        .unwrap();
    // Some wire in the pockets (stowed before the bag is on, so it isn't in the bag).
    let wire = item(&catalog, &mut uids, "copper_wire", 4);
    let _ = profile.next_loadout.stow(&catalog, wire.clone()).unwrap();
    profile.next_loadout.equip_back(bag).unwrap();
    assert!(profile.has_loaners());

    // Pure: everything loaner goes, the chips are kept.
    let mut pure = profile.clone();
    let reclaimed = pure.reclaim_loaners(&catalog);
    let mut ids: Vec<&str> = reclaimed.iter().map(|i| i.def.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(ids, [KIT_OXYGEN, "sling_bag"]);
    assert!(!pure.has_loaners());
    assert!(pure.next_loadout.back.is_none());
    assert!(pure.stash.grid.contains(chips.uid));
    assert!(pure.next_loadout.contains(wire.uid), "the rest stays");

    // Through the plugin: once, then the profile is left alone.
    let mut app = app(profile);
    let changed = app.world().resource_ref::<Profile>().last_changed();
    for _ in 0..3 {
        app.update();
    }
    let profile = app.world().resource_ref::<Profile>();
    assert_eq!(profile.last_changed(), changed, "no change every frame");
    assert!(!profile.has_loaners());
    assert!(profile.stash.grid.contains(chips.uid));
    assert!(profile.next_loadout.contains(wire.uid));
}

/// Bulk is not a dead end: a grid item in bulk moves into the stash when there's room,
/// and is refused (changing nothing) when there isn't, or when it is hand-carry only.
#[test]
fn bulk_items_move_into_the_stash_when_there_is_room() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(0xB01C);
    let mut profile = Profile {
        stash: planetes_inventory::Stash::with_size(UVec2::new(3, 1)),
        ..default()
    };
    let cutter = item(&catalog, &mut uids, "cutter", 1);
    let blocker = item(&catalog, &mut uids, "copper_wire", 10);
    let rack = item(&catalog, &mut uids, "server_rack", 1);
    profile
        .stash
        .grid
        .auto_place(&catalog, blocker.clone())
        .unwrap();
    profile.bulk = vec![cutter.clone(), rack.clone()];

    // No room (the wire takes a cell of the 3x1 the cutter needs).
    let before = profile.clone();
    assert_eq!(
        profile.bulk_to_stash(&catalog, cutter.uid),
        Err(crate::profile::ToStashError::NoRoom)
    );
    assert_eq!(profile, before);
    // Hand-carry only.
    assert_eq!(
        profile.bulk_to_stash(&catalog, rack.uid),
        Err(crate::profile::ToStashError::HandCarry)
    );
    assert_eq!(profile, before);

    // Make room: now it goes.
    profile.stash.grid.remove(blocker.uid);
    assert_eq!(
        profile.bulk_to_stash(&catalog, cutter.uid),
        Ok(cutter.clone())
    );
    assert!(profile.stash.grid.contains(cutter.uid));
    assert_eq!(profile.bulk, vec![rack.clone()]);
    assert_eq!(
        profile.bulk_to_stash(&catalog, cutter.uid),
        Err(crate::profile::ToStashError::NotInBulk)
    );

    // A stack tops up the stash's stack of its kind.
    let mut profile = Profile::default();
    let some = item(&catalog, &mut uids, "copper_wire", 4);
    let more = item(&catalog, &mut uids, "copper_wire", 5);
    profile
        .stash
        .grid
        .auto_place(&catalog, some.clone())
        .unwrap();
    profile.bulk.push(more.clone());
    profile.bulk_to_stash(&catalog, more.uid).unwrap();
    assert_eq!(profile.stash.grid.get(some.uid).unwrap().item.count, 9);
    assert!(profile.bulk.is_empty());
}

/// Through the hub's actions: buying with a full stash says it went to bulk, and the
/// `to stash` action brings it in once there is room.
#[test]
fn the_hub_moves_bulk_to_the_stash_through_actions() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(0xB1C);
    let mut profile = Profile {
        stash: planetes_inventory::Stash::with_size(UVec2::new(1, 1)),
        credits: 10_000,
        ..default()
    };
    let blocker = item(&catalog, &mut uids, "data_chip", 5);
    profile
        .stash
        .grid
        .auto_place(&catalog, blocker.clone())
        .unwrap();
    let mut app = app(profile);
    let index = VendorStock::default()
        .items
        .iter()
        .position(|line| line.id == "patch_kit")
        .expect("patch kits for sale");
    app.world_mut().write_message(MarketAction::Buy { index });
    app.update();
    let notice = |app: &App| {
        app.world()
            .resource::<HudNotice>()
            .current()
            .unwrap_or_default()
            .to_owned()
    };
    assert!(
        notice(&app).contains("Stash full: stored in bulk"),
        "{}",
        notice(&app)
    );
    let kit = app.world().resource::<Profile>().bulk[0].uid;

    // No room yet: refused, with a notice.
    app.world_mut()
        .write_message(MarketAction::ToStash { uid: kit });
    app.update();
    assert!(
        notice(&app).starts_with("No room in the stash"),
        "{}",
        notice(&app)
    );
    assert_eq!(app.world().resource::<Profile>().bulk.len(), 1);

    // Make room, then it moves.
    app.world_mut()
        .resource_mut::<Profile>()
        .stash
        .grid
        .remove(blocker.uid);
    app.world_mut()
        .write_message(MarketAction::ToStash { uid: kit });
    app.update();
    let profile = app.world().resource::<Profile>();
    assert!(profile.bulk.is_empty());
    assert!(profile.stash.grid.contains(kit));
    assert!(
        notice(&app).starts_with("Moved Patch Kit"),
        "{}",
        notice(&app)
    );
}

/// D6's "done when": selling 20 copper wire at once is noticeably worse than 5 a run over
/// 4 runs, and prices recover between runs.
#[test]
fn dumping_pays_less_than_selling_a_little_each_run() {
    let catalog = catalog();
    let settings = MarketSettings::default();
    let mut uids = ItemUidSource::new(0xD6);
    let sell_wire = |profile: &mut Profile, uids: &mut ItemUidSource, count: u16| {
        let mut left = count;
        while left > 0 {
            let stack = left.min(10);
            profile
                .stash
                .grid
                .auto_place(&catalog, item(&catalog, uids, "copper_wire", stack))
                .unwrap();
            left -= stack;
        }
        let available = sellable(profile, &catalog);
        let mut selection = Selection::default();
        selection.toggle_kind(&available, "copper_wire");
        let sale = quote_selection(profile, &catalog, &settings, &selection)
            .unwrap()
            .unwrap();
        profile.sell(&catalog, &sale).unwrap()
    };

    let mut dumper = Profile::default();
    let dumped = sell_wire(&mut dumper, &mut uids, 20);

    let mut patient = Profile::default();
    let mut paced = 0;
    let mut after_sale = Vec::new();
    for run in 0..4 {
        paced += sell_wire(&mut patient, &mut uids, 5);
        after_sale.push(patient.market.items["copper_wire"]);
        tick(&mut patient.market, &settings, run);
        assert!(
            patient.market.items["copper_wire"] > after_sale[run as usize],
            "recovers between runs"
        );
    }
    assert!(
        paced as f64 > dumped as f64 * 1.15,
        "paced {paced} vs dumped {dumped}"
    );
}
