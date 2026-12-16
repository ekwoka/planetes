//! Quick-sell: choosing what to sell ([`Selection`]), pricing it ([`quote_selection`]) and
//! selling it ([`Profile::sell`]). All pure, so the tests drive it without an app.
//!
//! # Selecting
//!
//! Anything in the stash grid or bulk storage can be sold ([`sellable`]), except loaners
//! (the free kit, which is reclaimed anyway) and items the catalog doesn't know or values
//! at nothing. The [`Selection`] maps a stack (where it is and its uid) to how many of it
//! to sell, so a stack can be sold in part. It is edited with:
//! - [`Selection::toggle`]: a whole stack in or out (a click);
//! - [`Selection::toggle_kind`]: every unit of one item id, or none (a right click, `all`);
//! - [`Selection::adjust_kind`]: one unit more or less of an item id (`+` / `-`), filling
//!   or emptying stacks one at a time;
//! - [`Selection::prune`]: after the profile changed, drops stacks that are gone and caps
//!   counts at what is left.
//!
//! # Quoting
//!
//! [`quote_selection`] resolves the selection into [`Pick`]s (sorted by item id, then the
//! most valuable unit first, so a half-charged cutter sells after a full one: the larger
//! base value gets the higher index), builds `planetes_market::sale_lines` from them and
//! [`quote`]s them: one line per pick, with the in-batch pressure. Lines of the same item
//! id share that pressure, so the 10th copper wire sells for less than the 1st wherever it
//! sits.
//!
//! # Selling
//!
//! [`Profile::sell`] checks that the quote still matches the profile (every pick still
//! there, the quote's lines the picks' items and counts), then commits the quote to the
//! market, which **refuses a stale quote** (made before another sale or a tick:
//! `planetes_market`'s revision check), then takes the items out and adds the credits. A
//! refused sale changes nothing; the hub quotes again and shows the new prices, so a sale
//! never goes through at a price the player didn't see.

use std::collections::BTreeMap;
use std::fmt;

use bevy::prelude::*;
use planetes_items::{ItemCatalog, ItemInstance, ItemUid};
use planetes_market::{
    MarketSettings, MarketState, Quote, StaleQuote, UnknownItem, commit, quote, sale_lines,
    unit_value,
};

use crate::profile::Profile;

/// Where a sellable item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    /// The stash grid.
    Stash,
    /// Bulk storage.
    Bulk,
}

/// An item that can be sold, where it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Avail<'a> {
    pub source: Source,
    pub item: &'a ItemInstance,
}

/// Every item in the stash and bulk storage that can be sold: not a loaner, known to the
/// catalog and worth something. Stash first, in grid order, then bulk in list order.
pub fn sellable<'a>(profile: &'a Profile, catalog: &ItemCatalog) -> Vec<Avail<'a>> {
    let sellable = |item: &&ItemInstance| {
        !item.state.loaner && catalog.def_of(item).is_some_and(|def| def.base_value > 0)
    };
    let stash = profile
        .stash
        .grid
        .items()
        .filter(sellable)
        .map(|item| Avail {
            source: Source::Stash,
            item,
        });
    let bulk = profile.bulk.iter().filter(sellable).map(|item| Avail {
        source: Source::Bulk,
        item,
    });
    stash.chain(bulk).collect()
}

/// What the player chose to sell: how many of each stack. See the [module docs](self).
#[derive(Resource, Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection(pub BTreeMap<(Source, ItemUid), u16>);

impl Selection {
    /// How many of the stack are selected, if any.
    pub fn count(&self, source: Source, uid: ItemUid) -> Option<u16> {
        self.0.get(&(source, uid)).copied()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Deselects everything.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Selects the whole stack, or deselects it if any of it was selected.
    pub fn toggle(&mut self, source: Source, item: &ItemInstance) {
        if self.0.remove(&(source, item.uid)).is_none() {
            self.0.insert((source, item.uid), item.count);
        }
    }

    /// Selects every unit of item `def` in `available`, or deselects them all if they
    /// already were.
    pub fn toggle_kind(&mut self, available: &[Avail<'_>], def: &str) {
        let of_kind = || available.iter().filter(|a| a.item.def == def);
        let all = of_kind().all(|a| self.count(a.source, a.item.uid) == Some(a.item.count));
        if all {
            self.deselect_kind(available, def);
        } else {
            for a in of_kind() {
                self.0.insert((a.source, a.item.uid), a.item.count);
            }
        }
    }

    /// Deselects every unit of item `def` among `available`.
    pub fn deselect_kind(&mut self, available: &[Avail<'_>], def: &str) {
        for a in available.iter().filter(|a| a.item.def == def) {
            self.0.remove(&(a.source, a.item.uid));
        }
    }

    /// Selects `delta` more units of item `def` (fewer if negative), one at a time: adding
    /// fills the first stack (in `available` order) that isn't fully selected, removing
    /// empties the last selected one. Stops early when there is nothing left to add or
    /// remove. Returns how many units it changed.
    pub fn adjust_kind(&mut self, available: &[Avail<'_>], def: &str, delta: i32) -> u32 {
        let of_kind: Vec<&Avail<'_>> = available.iter().filter(|a| a.item.def == def).collect();
        let mut changed = 0;
        for _ in 0..delta.unsigned_abs() {
            let step = if delta > 0 {
                of_kind
                    .iter()
                    .find(|a| self.count(a.source, a.item.uid).unwrap_or(0) < a.item.count)
                    .map(|a| {
                        *self.0.entry((a.source, a.item.uid)).or_insert(0) += 1;
                    })
            } else {
                of_kind
                    .iter()
                    .rev()
                    .find(|a| self.count(a.source, a.item.uid).is_some())
                    .map(|a| {
                        let key = (a.source, a.item.uid);
                        match self.0.get_mut(&key) {
                            Some(count) if *count > 1 => *count -= 1,
                            _ => {
                                self.0.remove(&key);
                            }
                        }
                    })
            };
            if step.is_none() {
                break;
            }
            changed += 1;
        }
        changed
    }

    /// Drops stacks that are no longer `available` and caps the others at their count.
    /// Returns whether anything changed.
    pub fn prune(&mut self, available: &[Avail<'_>]) -> bool {
        let before = self.0.clone();
        self.0.retain(|(source, uid), count| {
            match available
                .iter()
                .find(|a| a.source == *source && a.item.uid == *uid)
            {
                Some(a) => {
                    *count = (*count).min(a.item.count);
                    *count > 0
                }
                None => false,
            }
        });
        self.0 != before
    }

    /// Units of item `def` selected, and available.
    pub fn units_of(&self, available: &[Avail<'_>], def: &str) -> (u32, u32) {
        available
            .iter()
            .filter(|a| a.item.def == def)
            .fold((0, 0), |(selected, total), a| {
                (
                    selected + u32::from(self.count(a.source, a.item.uid).unwrap_or(0)),
                    total + u32::from(a.item.count),
                )
            })
    }

    /// The selection as [`Pick`]s, in sale order: by item id, then most valuable unit
    /// first (charge), then stash before bulk, then uid. Stacks that aren't `available`
    /// are left out.
    pub fn resolve(&self, available: &[Avail<'_>], catalog: &ItemCatalog) -> Vec<Pick> {
        let mut picks: Vec<(u32, Pick)> = available
            .iter()
            .filter_map(|a| {
                let count = self.count(a.source, a.item.uid)?.min(a.item.count);
                let value = catalog
                    .def_of(a.item)
                    .map_or(0, |def| unit_value(def, a.item));
                (count > 0).then(|| {
                    (
                        value,
                        Pick {
                            source: a.source,
                            item: ItemInstance {
                                count,
                                ..a.item.clone()
                            },
                        },
                    )
                })
            })
            .collect();
        picks.sort_by(|(va, a), (vb, b)| {
            a.item
                .def
                .cmp(&b.item.def)
                .then(vb.cmp(va))
                .then(a.source.cmp(&b.source))
                .then(a.item.uid.cmp(&b.item.uid))
        });
        picks.into_iter().map(|(_, pick)| pick).collect()
    }
}

/// One stack to sell: where it is, and the instance with `count` set to how many of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub source: Source,
    pub item: ItemInstance,
}

/// A quote for a selection: the picks it prices (one quote line each, in order) and the
/// market's quote.
#[derive(Clone, Debug, PartialEq)]
pub struct SaleQuote {
    pub picks: Vec<Pick>,
    pub quote: Quote,
}

/// The quote the hub shows, if anything is selected.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct SellQuote(pub Option<SaleQuote>);

impl SellQuote {
    /// Whether the quote was made against an older market (it would be refused).
    pub fn is_stale(&self, market: &MarketState) -> bool {
        self.0
            .as_ref()
            .is_some_and(|sale| sale.quote.revision != market.revision)
    }
}

/// Quotes `selection` against `profile`'s market. `Ok(None)` when nothing (available) is
/// selected; an error for an item the catalog doesn't know (never, for a pruned
/// selection: [`sellable`] skips those).
pub fn quote_selection(
    profile: &Profile,
    catalog: &ItemCatalog,
    settings: &MarketSettings,
    selection: &Selection,
) -> Result<Option<SaleQuote>, UnknownItem> {
    let available = sellable(profile, catalog);
    let picks = selection.resolve(&available, catalog);
    if picks.is_empty() {
        return Ok(None);
    }
    let items: Vec<ItemInstance> = picks.iter().map(|pick| pick.item.clone()).collect();
    let lines = sale_lines(catalog, &items)?;
    let quote = quote(&profile.market, settings, &lines);
    Ok(Some(SaleQuote { picks, quote }))
}

/// Why [`Profile::sell`] refused. It changed nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum SellError {
    /// The market moved since the quote: quote again.
    Stale(StaleQuote),
    /// A picked stack is gone, or has fewer items than picked.
    Missing(ItemUid),
    /// The quote doesn't price the picks (a bug, or a hand-made quote).
    Mismatch,
}

impl fmt::Display for SellError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stale(stale) => write!(f, "prices changed ({stale})"),
            Self::Missing(uid) => write!(f, "item {uid:?} is no longer there"),
            Self::Mismatch => write!(f, "the quote doesn't match the items"),
        }
    }
}

impl std::error::Error for SellError {}

impl Profile {
    /// Sells `sale`: takes its picks out of the stash and bulk storage, adds its total to
    /// the credits, commits its quote to the market (pressing those prices down) and
    /// records the market history. Returns the credits earned.
    ///
    /// Refuses, changing nothing, a quote made against an older market
    /// ([`SellError::Stale`]: quote again), picks that aren't there any more, and a quote
    /// whose lines don't match the picks. See the [module docs](self).
    pub fn sell(&mut self, catalog: &ItemCatalog, sale: &SaleQuote) -> Result<u64, SellError> {
        if sale.quote.lines.len() != sale.picks.len() {
            return Err(SellError::Mismatch);
        }
        for (pick, line) in sale.picks.iter().zip(&sale.quote.lines) {
            if line.id != pick.item.def.as_str()
                || line.unit_prices.len() != usize::from(pick.item.count)
            {
                return Err(SellError::Mismatch);
            }
        }
        // Every pick must be there in full, counting picks of the same stack together.
        let mut wanted: BTreeMap<(Source, ItemUid), u32> = BTreeMap::new();
        for pick in &sale.picks {
            *wanted.entry((pick.source, pick.item.uid)).or_default() += u32::from(pick.item.count);
        }
        let available = sellable(self, catalog);
        for (&(source, uid), &count) in &wanted {
            let there = available
                .iter()
                .find(|a| a.source == source && a.item.uid == uid)
                .map_or(0, |a| u32::from(a.item.count));
            if there < count {
                return Err(SellError::Missing(uid));
            }
        }

        commit(&mut self.market, &sale.quote).map_err(SellError::Stale)?;
        for pick in &sale.picks {
            self.take_units(pick.source, pick.item.uid, pick.item.count);
        }
        self.credits += sale.quote.total;
        let market = self.market.clone();
        self.market_history.record(&market);
        Ok(sale.quote.total)
    }

    /// Takes `count` items out of stack `uid` in `source` (the whole stack if that is all
    /// of it). The caller checked they are there.
    fn take_units(&mut self, source: Source, uid: ItemUid, count: u16) {
        match source {
            Source::Stash => {
                let all = self
                    .stash
                    .grid
                    .get(uid)
                    .is_some_and(|placement| placement.item.count <= count);
                if all {
                    self.stash.grid.remove(uid);
                } else if let Some(item) = self.stash.grid.item_mut(uid) {
                    item.count -= count;
                }
            }
            Source::Bulk => {
                if let Some(index) = self.bulk.iter().position(|item| item.uid == uid) {
                    if self.bulk[index].count <= count {
                        self.bulk.remove(index);
                    } else {
                        self.bulk[index].count -= count;
                    }
                }
            }
        }
    }
}

/// A quote's lines grouped by item id, for display: one per kind, in quote order.
#[derive(Clone, Debug, PartialEq)]
pub struct KindLine {
    pub def: String,
    /// Every unit's price, in sale order.
    pub unit_prices: Vec<u64>,
    pub subtotal: u64,
    /// The kind's index before this sale (vs 1.0 = base value).
    pub index: f32,
    /// The kind's index after it.
    pub end_index: f32,
}

/// `quote`'s lines merged by item id (lines of one id are adjacent in a [`SaleQuote`]).
pub fn kind_lines(quote: &Quote) -> Vec<KindLine> {
    let mut out: Vec<KindLine> = Vec::new();
    for line in &quote.lines {
        match out.last_mut() {
            Some(kind) if kind.def == line.id => {
                kind.unit_prices.extend(&line.unit_prices);
                kind.subtotal += line.subtotal;
                kind.end_index = line.end_index;
            }
            _ => out.push(KindLine {
                def: line.id.clone(),
                unit_prices: line.unit_prices.clone(),
                subtotal: line.subtotal,
                index: line.start_index,
                end_index: line.end_index,
            }),
        }
    }
    out
}

/// Unit prices as text, at most `max` of them: `12, 12, 11, 11, 10, ..., 9`. ASCII only
/// (the default font has no ellipsis).
pub fn price_run(prices: &[u64], max: usize) -> String {
    let max = max.max(2);
    if prices.len() <= max {
        return join(prices);
    }
    let head = join(&prices[..max - 1]);
    format!("{head}, ..., {}", prices[prices.len() - 1])
}

fn join(prices: &[u64]) -> String {
    prices
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// An index against base value as a short ASCII badge: `v15%` (15% under base), `^3%`,
/// or `=` (within half a percent).
pub fn index_badge(index: f32) -> String {
    let percent = ((index - 1.0) * 100.0).round() as i32;
    match percent {
        0 => "=".to_owned(),
        p if p < 0 => format!("v{}%", -p),
        p => format!("^{p}%"),
    }
}
