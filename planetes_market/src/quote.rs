//! Pricing a batch of sales, and committing it.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::item::SaleLine;
use crate::settings::MarketSettings;
use crate::state::{MarketState, tag_fallback};

/// The price of one [`SaleLine`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuoteLine {
    /// The item id sold.
    pub id: String,
    /// Price of each unit, in sale order. Never increases.
    pub unit_prices: Vec<u64>,
    /// Sum of `unit_prices`.
    pub subtotal: u64,
    /// The item's index before the first unit of this line.
    pub start_index: f32,
    /// The item's index after the last unit of this line (what [`commit`] stores, if this
    /// is the item's last line in the quote).
    pub end_index: f32,
}

/// The price of a batch: one [`QuoteLine`] per [`SaleLine`], in the same order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quote {
    pub lines: Vec<QuoteLine>,
    /// Sum of every line's subtotal: the credits the sale pays.
    pub total: u64,
    /// Tag bucket indices after the sale, for [`commit`].
    pub tag_indices: BTreeMap<String, f32>,
    /// The [`MarketState::revision`] this quote was made against.
    pub revision: u64,
}

/// [`commit`] was given a quote made against an older state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StaleQuote {
    /// The revision the quote was made against.
    pub quoted: u64,
    /// The state's current revision.
    pub current: u64,
}

impl fmt::Display for StaleQuote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "quote was made at market revision {} but the market is at {}",
            self.quoted, self.current
        )
    }
}

impl std::error::Error for StaleQuote {}

/// Prices `lines` against `state` without changing it.
///
/// Every unit sold multiplies its item's index by `1 - pressure_per_unit` (clamped to
/// `floor..=ceiling`), and the next unit of the same item id, in this line or a later one,
/// sells at the lowered index. A unit's price is `round(base_value * index)` (nearest,
/// halves away from zero), at least 1 if `base_value > 0`. Lines with a count of 0 get no
/// unit prices and change nothing.
pub fn quote(state: &MarketState, settings: &MarketSettings, lines: &[SaleLine<'_>]) -> Quote {
    let item_factor = settings.item_factor();
    let tag_factor = settings.tag_factor();
    let mut items: BTreeMap<&str, f32> = BTreeMap::new();
    let mut tags: BTreeMap<String, f32> = BTreeMap::new();
    let mut out = Vec::with_capacity(lines.len());

    for line in lines {
        let item = &line.item;
        let start = match items.get(item.id) {
            Some(&index) => index,
            None => settings.clamp(state.items.get(item.id).copied().unwrap_or_else(|| {
                // Tag fallback, seeing the tag pressure of earlier lines in this batch.
                let mut known = state.tags.clone();
                known.extend(tags.iter().map(|(k, v)| (k.clone(), *v)));
                tag_fallback(&known, item.tags)
            })),
        };

        let mut index = start;
        let unit_prices: Vec<u64> = (0..line.count)
            .map(|_| {
                let price = unit_price(item.base_value, index);
                index = settings.clamp(index * item_factor);
                price
            })
            .collect();

        if line.count > 0 {
            items.insert(item.id, index);
            for tag in item.tags {
                let current = tags
                    .get(tag)
                    .copied()
                    .unwrap_or_else(|| settings.clamp(state.tags.get(tag).copied().unwrap_or(1.0)));
                let pressed = (0..line.count).fold(current, |i, _| settings.clamp(i * tag_factor));
                tags.insert(tag.clone(), pressed);
            }
        }

        out.push(QuoteLine {
            id: item.id.to_owned(),
            subtotal: unit_prices.iter().sum(),
            unit_prices,
            start_index: start,
            end_index: index,
        });
    }

    Quote {
        total: out.iter().map(|l| l.subtotal).sum(),
        lines: out,
        tag_indices: tags,
        revision: state.revision,
    }
}

/// Applies a sale's pressure to `state`: every sold item's index becomes the one its last
/// line ended at, and every touched tag bucket the one the quote ended at. Bumps
/// [`MarketState::revision`].
///
/// Refuses (changing nothing) a quote made against another revision of the state: quote
/// again after any commit or tick.
pub fn commit(state: &mut MarketState, quote: &Quote) -> Result<(), StaleQuote> {
    if quote.revision != state.revision {
        return Err(StaleQuote {
            quoted: quote.revision,
            current: state.revision,
        });
    }
    for line in quote.lines.iter().filter(|l| !l.unit_prices.is_empty()) {
        state.items.insert(line.id.clone(), line.end_index);
    }
    for (tag, index) in &quote.tag_indices {
        state.tags.insert(tag.clone(), *index);
    }
    state.revision += 1;
    Ok(())
}

/// `round(base_value * index)`, at least 1 for a non-zero base value.
fn unit_price(base_value: u32, index: f32) -> u64 {
    if base_value == 0 {
        return 0;
    }
    let price = (f64::from(base_value) * f64::from(index.max(0.0))).round();
    // `as` saturates; a u32 times a clamped index can't overflow u64 anyway.
    (price as u64).max(1)
}
