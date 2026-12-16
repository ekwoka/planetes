//! The vendor: a short fixed list of gear to buy with credits (`PLAN.md`, decided open
//! question 2), so credits matter and death costs something.
//!
//! # Prices
//!
//! One unit of a stock line costs
//!
//! ```text
//! ceil(base_value * max(index, 1.0) * max(markup, settings.ceiling))
//! ```
//!
//! credits, where `index` is the item's current market index (its own, else its tags',
//! as quick-sell sees it) and `markup` the line's ([`VendorItem::markup`], default
//! [`DEFAULT_MARKUP`]).
//!
//! - **The vendor follows the market up, never down.** A price index under 1.0 means the
//!   *player* flooded the market; the vendor doesn't pass that on, or dumping cutters and
//!   buying them back cheap would be a strategy. Above 1.0 (drift) it charges more.
//! - **Buy-then-sell never pays, at any index.** The best a unit ever sells for is
//!   `base_value * ceiling` (the market's highest index: the first unit of a batch, at the
//!   ceiling), and the cheapest it is ever bought for is `base_value * markup` (index
//!   floored at 1.0). So the markup is raised to at least [`MarketSettings::ceiling`]
//!   (2.0 by default), whatever the stock list says. Even buying at a low index and
//!   selling after the market recovered can't profit, because the buy price never fell.
//!   The test `buying_then_selling_never_profits` checks every pair of indices.
//!
//! # Buying
//!
//! [`Profile::buy`] takes the credits and places the item in the stash
//! (`Grid::auto_place`, which also tops up a stack), or in bulk storage if the stash has
//! no room, with a fresh uid from the profile's own stream (`Profile::fresh_uid`).
//!
//! **Buying doesn't move the market.** The quick-sell market models what buyers pay for
//! salvage; the vendor is a supplier with its own stock. Pushing the index up on purchases
//! would also let a player raise the sell price of an item by buying it, which is the
//! loop the markup rule above closes. (The price still follows the index up, so a market
//! that drifted high is dearer at the vendor too.)

use std::fmt;

use bevy::prelude::*;
use planetes_items::{ItemCatalog, ItemDef, ItemInstance};
use planetes_market::{MarketSettings, MarketState, Priced};
use serde::{Deserialize, Serialize};

use crate::profile::Profile;

/// The markup of a stock line that doesn't set its own.
pub const DEFAULT_MARKUP: f32 = 2.0;

/// The vendor's stock: what it sells, and the markup on each. RON-friendly: every field
/// has a default, so a file only lists what it changes.
///
/// ```ron
/// (items: [(id: "o2_canister"), (id: "cutter", markup: 2.5)])
/// ```
#[derive(Resource, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VendorStock {
    pub items: Vec<VendorItem>,
}

impl Default for VendorStock {
    /// O2 canisters, patch kits, a spare cutter and a sling bag, all at
    /// [`DEFAULT_MARKUP`].
    fn default() -> Self {
        Self {
            items: ["o2_canister", "patch_kit", "cutter", "sling_bag"]
                .into_iter()
                .map(|id| VendorItem {
                    id: id.to_owned(),
                    markup: DEFAULT_MARKUP,
                })
                .collect(),
        }
    }
}

/// One line of [`VendorStock`]: an item id, sold one at a time, without limit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VendorItem {
    /// The item's id in the catalog.
    pub id: String,
    /// Price multiplier on top of the base value and index. Raised to at least the market
    /// ceiling (see the [module docs](self)).
    #[serde(default = "default_markup")]
    pub markup: f32,
}

fn default_markup() -> f32 {
    DEFAULT_MARKUP
}

/// The price of one fresh `def` at the vendor, with markup `markup`. See the
/// [module docs](self).
pub fn vendor_price(
    def: &ItemDef,
    market: &MarketState,
    settings: &MarketSettings,
    markup: f32,
) -> u64 {
    let index = settings.clamp(market.index_of(&def.market_item())).max(1.0);
    let markup = if markup.is_finite() { markup } else { 0.0 };
    let markup = markup.max(settings.ceiling).max(1.0);
    let price = (f64::from(def.base_value) * f64::from(index) * f64::from(markup)).ceil();
    // `as` saturates; a u32 times two small factors can't overflow anyway.
    price as u64
}

/// What [`Profile::buy`] bought.
#[derive(Clone, Debug, PartialEq)]
pub struct Purchase {
    /// The item as it was made (before it maybe merged into a stash stack).
    pub item: ItemInstance,
    /// Credits paid.
    pub price: u64,
    /// Whether it went to bulk storage because the stash had no room.
    pub to_bulk: bool,
}

/// Why [`Profile::buy`] refused. It changed nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuyError {
    /// The stock line names an item the catalog doesn't have.
    UnknownItem(String),
    /// Not enough credits.
    TooExpensive { price: u64, credits: u64 },
}

impl fmt::Display for BuyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownItem(id) => write!(f, "The vendor has no {id:?}"),
            Self::TooExpensive { price, credits } => {
                write!(f, "Not enough credits: {price} cr, you have {credits}")
            }
        }
    }
}

impl std::error::Error for BuyError {}

impl Profile {
    /// The vendor price of `line` now.
    pub fn vendor_price(
        &self,
        catalog: &ItemCatalog,
        settings: &MarketSettings,
        line: &VendorItem,
    ) -> Option<u64> {
        let def = catalog.get(&line.id)?;
        Some(vendor_price(def, &self.market, settings, line.markup))
    }

    /// Buys one of `line`: takes its [price](vendor_price), and puts a fresh instance in
    /// the stash, or bulk storage if the stash has no room. The market doesn't move. See
    /// the [module docs](self).
    pub fn buy(
        &mut self,
        catalog: &ItemCatalog,
        settings: &MarketSettings,
        line: &VendorItem,
    ) -> Result<Purchase, BuyError> {
        let def = catalog
            .get(&line.id)
            .ok_or_else(|| BuyError::UnknownItem(line.id.clone()))?;
        let price = vendor_price(def, &self.market, settings, line.markup);
        if price > self.credits {
            return Err(BuyError::TooExpensive {
                price,
                credits: self.credits,
            });
        }
        let mut uid = self.fresh_uid();
        while self.contains_uid(uid) {
            uid = self.fresh_uid();
        }
        let item = def.instance(uid, 1);
        self.credits -= price;
        let to_bulk = match self.stash.grid.auto_place(catalog, item.clone()) {
            Ok(()) => false,
            Err(rejected) => {
                self.bulk.push(rejected.item);
                true
            }
        };
        Ok(Purchase {
            item,
            price,
            to_bulk,
        })
    }
}
