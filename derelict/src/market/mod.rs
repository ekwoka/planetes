//! The economy in the hub (milestone D6): **quick-sell** against `planetes_market`, a
//! small **vendor**, a **market view** of how prices move, and the rule that keeps the free
//! kit from being a credit faucet.
//!
//! The price model (indices, in-batch sale pressure, the per-run tick) is
//! `planetes_market`'s, with its `items` feature: `ItemDef`s are [`Priced`] by id and tags,
//! and `sale_lines` prices a tool by its charge. The profile holds the
//! [`MarketState`] (`Profile::market`); the run code ticks it
//! once per finished run. This module adds what the player does with it between runs:
//!
//! - [`sell`]: selecting stash and bulk items ([`Selection`], pure), quoting the selection
//!   ([`quote_selection`]) and selling it ([`Profile::sell`]): credits in, items out, the
//!   quote committed to the market, so dumping lowers future prices. A quote made against
//!   an older market (another sale, a tick) is refused and quoted again.
//! - [`vendor`]: buying O2 canisters, patch kits, a cutter or a sling bag with credits
//!   ([`VendorStock`], [`Profile::buy`]), priced off the market index with a markup that
//!   makes buy-then-sell never pay.
//! - [`MarketHistory`]: the last few market states, so the market view can show a dump
//!   pushing a price down and the runs after it bringing it back.
//! - **Loaners**: [`Profile::finish_run`] never banks the free kit (it is returned to the
//!   ship), and [`Profile::reclaim_loaners`] takes any loaner still found in the profile (an
//!   older save) back out. See "The kit is a loaner" in [`loadout`](crate::loadout).
//! - [`panel`]: the hub's right-hand column, with three tabs (SELL, VENDOR, MARKET), and
//!   the click selection on the stash grid.
//!
//! # Controls (hub)
//!
//! | Input                          | Does                                                  |
//! |--------------------------------|-------------------------------------------------------|
//! | Click a stash item             | select / deselect the whole stack (SELL tab)          |
//! | Right click a stash item       | select / deselect every unit of that kind             |
//! | Click a bulk storage line      | select / deselect it; right click: all of that kind   |
//! | `to stash` on a bulk line      | move it into the stash (refused if it has no room)    |
//! | `-` / `+` on a sell line       | one unit less / more of that kind (partial stacks)    |
//! | `all` / `x` on a sell line     | every unit of that kind / none of it                  |
//! | SELL button                    | sell the selection at the quote shown                 |
//! | BUY button (VENDOR tab)        | buy one                                               |
//! | Tab, or click a tab's title    | next tab / that tab                                   |
//!
//! Dragging still moves items between the stash and the next run's loadout: a click is a
//! press and release on the same item without moving.
//!
//! # Where state lives
//!
//! Everything that matters is in the [`Profile`] (credits, stash, bulk, market, history),
//! which is saved whenever it changes, so a sale or a purchase is saved at once. The
//! selection and the quote on screen are session state ([`Selection`], [`SellQuote`]):
//! they are re-derived from the profile whenever it changes (sold or moved items drop out
//! of the selection, and the quote is redone).

pub mod demo;
pub mod panel;
pub mod sell;
pub mod vendor;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use bevy::prelude::*;
use planetes_inventory::Loadout;
use planetes_items::{ItemCatalog, ItemInstance};
use planetes_market::MarketState;
use serde::{Deserialize, Serialize};

use crate::catalog::Catalog;
use crate::profile::{MarketTuning, Profile};
use crate::run::{HudNotice, RunState};

pub use planetes_market::Priced;
pub use sell::{
    Pick, SaleQuote, Selection, SellError, SellQuote, Source, quote_selection, sellable,
};
pub use vendor::{BuyError, Purchase, VendorItem, VendorStock, vendor_price};

/// How many market states [`MarketHistory`] keeps.
pub const HISTORY_POINTS: usize = 10;

/// The headless part: the selection and quote, applying [`MarketAction`]s, the market
/// history and reclaiming loaners. [`panel::plugin`] adds the hub's UI.
pub fn plugin(app: &mut App) {
    app.init_resource::<Selection>()
        .init_resource::<SellQuote>()
        .init_resource::<VendorStock>()
        .init_resource::<panel::HubTab>()
        .add_message::<MarketAction>()
        .add_systems(
            Update,
            (
                reclaim_and_record.run_if(resource_changed::<Profile>),
                apply_market_actions,
                refresh_quote,
            )
                .chain(),
        );
    // `DERELICT_DEBUG_INVENTORY=sell|vendor|market`: after the profile plugin.
    demo::setup(app);
}

/// What the player asked the hub's market to do; `apply_market_actions` applies them.
#[derive(Message, Clone, Debug, PartialEq)]
pub enum MarketAction {
    /// Select or deselect one stack, whole.
    Toggle {
        source: Source,
        uid: planetes_items::ItemUid,
    },
    /// Select every unit of `def`, or none if they all are.
    ToggleKind { def: String },
    /// Select `delta` more (or fewer) units of `def`.
    Adjust { def: String, delta: i32 },
    /// Deselect every unit of `def`.
    Deselect { def: String },
    /// Deselect everything.
    Clear,
    /// Sell the quote on screen.
    Sell,
    /// Buy one of the vendor's stock line `index`.
    Buy { index: usize },
    /// Move bulk item `uid` into the stash ([`Profile::bulk_to_stash`]).
    ToStash { uid: planetes_items::ItemUid },
    /// Show a tab.
    Tab(panel::HubTab),
}

/// Recent market states, oldest first: one point per market revision (every sale and
/// every per-run tick bumps it), at most [`HISTORY_POINTS`]. Saved with the profile.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MarketHistory {
    pub points: Vec<MarketPoint>,
}

/// The market at one revision: each tracked item's index.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MarketPoint {
    /// [`MarketState::revision`].
    pub revision: u64,
    /// [`MarketState::ticks`]: runs completed when this was recorded, so the view can tell
    /// a sale from a run passing.
    pub ticks: u64,
    /// Every tracked item's index.
    pub items: BTreeMap<String, f32>,
}

impl MarketHistory {
    /// Records `market` unless its revision is the last one recorded. Returns whether it
    /// did. Drops the oldest point past [`HISTORY_POINTS`].
    pub fn record(&mut self, market: &MarketState) -> bool {
        if self
            .points
            .last()
            .is_some_and(|last| last.revision == market.revision)
        {
            return false;
        }
        self.points.push(MarketPoint {
            revision: market.revision,
            ticks: market.ticks,
            items: market.items.clone(),
        });
        let excess = self.points.len().saturating_sub(HISTORY_POINTS);
        self.points.drain(..excess);
        true
    }

    /// `id`'s index at every recorded point, with whether a run passed since the point
    /// before (the market ticked). An item not tracked yet at a point counts as 1.0 (it
    /// had never been sold, so it sold at about base value).
    pub fn series(&self, id: &str) -> Vec<(f32, bool)> {
        let mut last_ticks = None;
        self.points
            .iter()
            .map(|point| {
                let ticked = last_ticks.is_some_and(|ticks| point.ticks > ticks);
                last_ticks = Some(point.ticks);
                (point.items.get(id).copied().unwrap_or(1.0), ticked)
            })
            .collect()
    }
}

/// D6's additions to [`Profile`]: see [`sell`] and [`vendor`] for selling and buying.
impl Profile {
    /// Removes every loaner (the free kit, see [`loadout`](crate::loadout)) from the stash,
    /// bulk storage and the next run's loadout. Returns them. Extraction banks whatever
    /// comes home; this takes the kit back right after.
    pub fn reclaim_loaners(&mut self, catalog: &ItemCatalog) -> Vec<ItemInstance> {
        let mut reclaimed = Vec::new();
        let uids: Vec<_> = self
            .stash
            .grid
            .items()
            .filter(|item| item.state.loaner)
            .map(|item| item.uid)
            .collect();
        reclaimed.extend(
            uids.into_iter()
                .filter_map(|uid| self.stash.grid.remove(uid)),
        );
        let (loaners, owned): (Vec<_>, Vec<_>) = std::mem::take(&mut self.bulk)
            .into_iter()
            .partition(|item| item.state.loaner);
        self.bulk = owned;
        reclaimed.extend(loaners);
        if self.next_loadout.items().any(|item| item.state.loaner) {
            let (loaners, keep) = strip_loaners(&mut self.next_loadout);
            reclaimed.extend(loaners);
            // The player's own items from a loaner bag: into the stash, else bulk.
            let overflow = crate::profile::bank_into_grid(&mut self.stash.grid, catalog, keep);
            self.bulk.extend(overflow);
        }
        reclaimed
    }

    /// Whether the profile holds any loaner: exactly what [`Self::reclaim_loaners`] takes
    /// out (the stash, bulk, and every item of the next run's loadout, bag included), so
    /// after a reclaim this is always `false`.
    pub fn has_loaners(&self) -> bool {
        self.stash
            .grid
            .items()
            .chain(&self.bulk)
            .chain(self.next_loadout.items())
            .any(|item| item.state.loaner)
    }
}

/// Takes the loaners out of `loadout`, keeping everything else where it was. Returns the
/// loaners, and the player's own items that can't stay: the contents of a loaner bag on
/// the back (the bag goes, its owned contents are handed back for the stash or bulk).
/// Afterwards `loadout.items()` holds no loaner.
fn strip_loaners(loadout: &mut Loadout) -> (Vec<ItemInstance>, Vec<ItemInstance>) {
    let mut out = Vec::new();
    let mut keep = Vec::new();
    if loadout
        .back
        .as_ref()
        .is_some_and(|bag| bag.item().state.loaner)
        && let Some(bag) = loadout.take_back()
    {
        let (item, contents) = bag.into_parts();
        out.push(item);
        for content in contents {
            if content.state.loaner {
                out.push(content);
            } else {
                keep.push(content);
            }
        }
    }
    let mut take = |slot: &mut Option<ItemInstance>| {
        if slot.as_ref().is_some_and(|item| item.state.loaner) {
            out.extend(slot.take());
        }
    };
    take(&mut loadout.hands);
    for slot in &mut loadout.tool_belt {
        take(slot);
    }
    let pocket_loaners: Vec<_> = loadout
        .pockets
        .items()
        .filter(|item| item.state.loaner)
        .map(|item| item.uid)
        .collect();
    out.extend(
        pocket_loaners
            .into_iter()
            .filter_map(|uid| loadout.pockets.remove(uid)),
    );
    if let Some(bag) = loadout.back.as_mut() {
        let bag_loaners: Vec<_> = bag
            .grid()
            .items()
            .filter(|item| item.state.loaner)
            .map(|item| item.uid)
            .collect();
        out.extend(
            bag_loaners
                .into_iter()
                .filter_map(|uid| bag.grid_mut().remove(uid)),
        );
    }
    (out, keep)
}

/// Takes loaners back out of the profile and records the market history, whenever the
/// profile changed. Writes only if there is something to do, so it doesn't keep the
/// profile "changed" (and saving) every frame.
fn reclaim_and_record(
    catalog: Catalog,
    mut profile: ResMut<Profile>,
    mut notice: ResMut<HudNotice>,
) {
    // `has_loaners` checks exactly what `reclaim_loaners` removes, so this can't keep
    // finding (and changing) the profile every frame.
    if profile.has_loaners() {
        let reclaimed = profile.reclaim_loaners(catalog.get());
        debug!(
            "Reclaimed {} loaner stack(s) (the free kit)",
            reclaimed.len()
        );
        notice.show("The free kit went back to the ship's locker");
    }
    let revision = profile.market.revision;
    if profile
        .market_history
        .points
        .last()
        .is_none_or(|last| last.revision != revision)
    {
        let market = profile.market.clone();
        profile.market_history.record(&market);
    }
}

/// Applies the [`MarketAction`]s. Selection changes only touch the [`Selection`]; selling
/// and buying change the [`Profile`] (which saves it).
#[allow(clippy::too_many_arguments)]
fn apply_market_actions(
    mut actions: MessageReader<MarketAction>,
    state: Res<State<RunState>>,
    catalog: Catalog,
    tuning: Res<MarketTuning>,
    stock: Res<VendorStock>,
    mut profile: ResMut<Profile>,
    mut selection: ResMut<Selection>,
    mut quote: ResMut<SellQuote>,
    mut tab: ResMut<panel::HubTab>,
    mut notice: ResMut<HudNotice>,
) {
    if *state.get() != RunState::Hub {
        actions.clear();
        return;
    }
    let catalog = catalog.get();
    for action in actions.read() {
        apply_market_action(
            action,
            catalog,
            &tuning.0,
            &stock,
            &mut profile,
            &mut selection,
            &mut quote,
            &mut tab,
            &mut notice,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_market_action(
    action: &MarketAction,
    catalog: &ItemCatalog,
    settings: &planetes_market::MarketSettings,
    stock: &VendorStock,
    profile: &mut ResMut<Profile>,
    selection: &mut ResMut<Selection>,
    quote: &mut ResMut<SellQuote>,
    tab: &mut ResMut<panel::HubTab>,
    notice: &mut ResMut<HudNotice>,
) {
    let available = || sellable(profile, catalog);
    match action {
        MarketAction::Toggle { source, uid } => {
            let items = available();
            if let Some(found) = items
                .iter()
                .find(|a| a.source == *source && a.item.uid == *uid)
            {
                selection.toggle(*source, found.item);
            } else {
                notice.show("That can't be sold");
            }
        }
        MarketAction::ToggleKind { def } => {
            let items = available();
            selection.toggle_kind(&items, def);
        }
        MarketAction::Adjust { def, delta } => {
            let items = available();
            selection.adjust_kind(&items, def, *delta);
        }
        MarketAction::Deselect { def } => {
            let items = available();
            selection.deselect_kind(&items, def);
        }
        MarketAction::Clear => selection.clear(),
        MarketAction::Tab(new) => {
            tab.set_if_neq(*new);
        }
        MarketAction::Sell => {
            let Some(sale) = quote.0.clone() else {
                notice.show("Select something to sell first");
                return;
            };
            match profile.sell(catalog, &sale) {
                Ok(credits) => {
                    let units: u32 = sale.picks.iter().map(|p| u32::from(p.item.count)).sum();
                    notice.show(format!("Sold {units} item(s) for {credits} cr"));
                    selection.clear();
                    quote.0 = None;
                }
                Err(SellError::Stale(_)) => {
                    // Prices moved under the quote: quote again and let the player look.
                    quote.0 = quote_selection(profile, catalog, settings, selection)
                        .ok()
                        .flatten();
                    notice.show("Prices changed: re-quoted, check and sell again");
                }
                Err(error) => {
                    quote.0 = None;
                    selection.set_changed();
                    notice.show(format!("Can't sell: {error}"));
                }
            }
        }
        MarketAction::ToStash { uid } => {
            let name = profile
                .bulk
                .iter()
                .find(|item| item.uid == *uid)
                .map(|item| crate::inventory::stow::item_name(catalog, item));
            match profile.bulk_to_stash(catalog, *uid) {
                Ok(_) => notice.show(format!("Moved {} to the stash", name.unwrap_or_default())),
                Err(error) => notice.show(error.to_string()),
            }
        }
        MarketAction::Buy { index } => {
            let Some(line) = stock.items.get(*index) else {
                return;
            };
            match profile.buy(catalog, settings, line) {
                Ok(purchase) => {
                    let name = catalog
                        .def_of(&purchase.item)
                        .map_or_else(|| line.id.clone(), |def| def.name.clone());
                    notice.show(if purchase.to_bulk {
                        format!(
                            "Bought {name} for {} cr. Stash full: stored in bulk",
                            purchase.price
                        )
                    } else {
                        format!("Bought {name} for {} cr: in the stash", purchase.price)
                    });
                }
                Err(error) => notice.show(error.to_string()),
            }
        }
    }
}

/// Keeps the [`SellQuote`] in step: drops sold or moved items from the selection when the
/// profile changes, and quotes again when the selection or the profile changed, or the
/// quote is stale (the market moved: a tick, a sale).
fn refresh_quote(
    profile: Res<Profile>,
    catalog: Catalog,
    tuning: Res<MarketTuning>,
    mut selection: ResMut<Selection>,
    mut quote: ResMut<SellQuote>,
) {
    let catalog = catalog.get();
    if profile.is_changed() {
        let available = sellable(&profile, catalog);
        if selection.bypass_change_detection().prune(&available) {
            selection.set_changed();
        }
    }
    let stale = quote.is_stale(&profile.market);
    if !(stale || selection.is_changed() || profile.is_changed()) {
        return;
    }
    let fresh = match quote_selection(&profile, catalog, &tuning.0, &selection) {
        Ok(fresh) => fresh,
        Err(error) => {
            warn!("Can't quote the selection: {error}");
            None
        }
    };
    quote.set_if_neq(SellQuote(fresh));
}
