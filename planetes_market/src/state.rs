//! The saved market: price indices per item and per tag.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::item::MarketItem;

/// What a price index is stored under.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PriceKey {
    /// An item's own index, by item id.
    Item(String),
    /// A tag bucket, the fallback for items without an index of their own.
    Tag(String),
}

/// The market's memory, saved in the player profile.
///
/// Indices are multipliers on an item's base value (1.0 = base value). A missing key means
/// 1.0 (items fall back to their tags first, see [`MarketState::index_of`]). Maps are
/// sorted, so serialization is stable.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MarketState {
    /// Price index per item id.
    pub items: BTreeMap<String, f32>,
    /// Price index per tag bucket.
    pub tags: BTreeMap<String, f32>,
    /// Completed ticks (runs). Folded into the drift seed, so consecutive ticks with the
    /// same seed still drift differently.
    pub ticks: u64,
    /// Bumped by every [`commit`](crate::commit) and tick; a [`Quote`](crate::Quote) made
    /// against an older revision can't be committed.
    pub revision: u64,
}

impl MarketState {
    /// The current index of `item`: its own index, else the mean of its known tag indices,
    /// else 1.0. Not clamped (indices in the state always are, unless edited by hand).
    pub fn index_of(&self, item: &MarketItem<'_>) -> f32 {
        self.items
            .get(item.id)
            .copied()
            .unwrap_or_else(|| tag_fallback(&self.tags, item.tags))
    }

    /// The stored index under `key`, if any.
    pub fn get(&self, key: &PriceKey) -> Option<f32> {
        match key {
            PriceKey::Item(id) => self.items.get(id).copied(),
            PriceKey::Tag(tag) => self.tags.get(tag).copied(),
        }
    }

    /// Starts tracking an item at its current (fallback) index, so it drifts on ticks even
    /// before it is first sold. Does nothing if it is already tracked.
    pub fn track_item(&mut self, item: &MarketItem<'_>) {
        if !self.items.contains_key(item.id) {
            let index = tag_fallback(&self.tags, item.tags);
            self.items.insert(item.id.to_owned(), index);
        }
    }

    /// Starts tracking a tag bucket at 1.0, so it drifts on ticks. Does nothing if it is
    /// already tracked.
    pub fn track_tag(&mut self, tag: &str) {
        self.tags.entry(tag.to_owned()).or_insert(1.0);
    }
}

/// The mean of the indices of `tags` found in `known`, or 1.0 when none are.
pub(crate) fn tag_fallback(known: &BTreeMap<String, f32>, tags: &[String]) -> f32 {
    let (sum, n) = tags
        .iter()
        .filter_map(|t| known.get(t))
        .fold((0.0, 0u32), |(s, n), i| (s + i, n + 1));
    if n == 0 { 1.0 } else { sum / n as f32 }
}
