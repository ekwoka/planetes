//! [`planetes_items`] support (the `items` feature): [`Priced`] for [`ItemDef`], and sale
//! lines built straight from [`ItemInstance`]s.
//!
//! The orphan rule means only this crate or `planetes_items` can implement [`Priced`] for
//! [`ItemDef`]; it lives here, behind a feature, so `planetes_market` stays usable without
//! any item catalog and `planetes_items` doesn't depend on the market.

use std::fmt;

use planetes_items::{ItemCatalog, ItemDef, ItemId, ItemInstance};

use crate::item::{MarketItem, Priced, SaleLine};

impl Priced for ItemDef {
    /// The item id, so prices are tracked per def (never per instance).
    fn market_id(&self) -> &str {
        self.id.as_str()
    }

    /// The def's `base_value`: the price of a fresh (fully charged) item.
    fn base_value(&self) -> u32 {
        self.base_value
    }

    fn market_tags(&self) -> &[String] {
        &self.tags
    }
}

/// How much `item`'s charge is worth, as a multiplier on its def's base value:
/// `0.5 + 0.5 * charge_fraction`.
///
/// `charge_fraction` is the instance's [`charge`](planetes_items::ItemState::charge) over a
/// fresh instance's ([`ItemDef::initial_charge`]: a tool's `max_charge`, or a multi-use
/// consumable's `charges`), clamped to `0..=1`. A full tool sells at its base value and an
/// empty one at half: the hardware is worth something even when the fuel isn't. Items that
/// don't track charge, and instances with no charge recorded, count as full (`1.0`).
pub fn charge_factor(def: &ItemDef, item: &ItemInstance) -> f32 {
    let (Some(max), Some(charge)) = (def.initial_charge(), item.state.charge) else {
        return 1.0;
    };
    if max <= 0.0 || !max.is_finite() || !charge.is_finite() {
        return 1.0;
    }
    0.5 + 0.5 * (charge / max).clamp(0.0, 1.0)
}

/// The base value of one unit of `item` as the market should see it: its def's
/// `base_value` times [`charge_factor`], rounded to the nearest credit (halves away from
/// zero).
pub fn unit_value(def: &ItemDef, item: &ItemInstance) -> u32 {
    let factor = charge_factor(def, item);
    if factor >= 1.0 {
        return def.base_value;
    }
    // `as` saturates; the product is at most `base_value`.
    (f64::from(def.base_value) * f64::from(factor)).round() as u32
}

/// An [`ItemInstance`] whose def isn't in the catalog, so it can't be priced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownItem {
    /// Position in the slice given to [`sale_lines`].
    pub index: usize,
    pub def: ItemId,
}

impl fmt::Display for UnknownItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "item {} to sell has unknown def {:?}",
            self.index,
            self.def.as_str()
        )
    }
}

impl std::error::Error for UnknownItem {}

/// One [`SaleLine`] per instance of `items`, in the same order, so `quote(..).lines[i]`
/// prices `items[i]`.
///
/// Each line sells the instance's whole stack (`count`) under its def's id and tags. Its
/// base value is [`unit_value`]: the def's `base_value`, scaled down by the instance's
/// charge. Charge only changes the base value of that line; sale pressure still applies per
/// item id, so selling a half-empty cutter pushes the cutter price down as much as a full
/// one (the market is saturated by cutters, not by fuel).
///
/// Fails on the first instance whose def isn't in `catalog`.
///
/// ```
/// use planetes_items::{ItemCatalog, ItemUidSource};
/// use planetes_market::{MarketSettings, MarketState, quote, sale_lines};
///
/// let catalog = ItemCatalog::default_catalog();
/// let mut uids = ItemUidSource::new(1);
/// let wire = catalog.instance("copper_wire", uids.next_uid(), 3).unwrap();
/// let mut cutter = catalog.instance("cutter", uids.next_uid(), 1).unwrap();
/// cutter.state.charge = Some(0.0); // out of fuel: half price
///
/// let lines = sale_lines(&catalog, &[wire, cutter]).unwrap();
/// let q = quote(&MarketState::default(), &MarketSettings::default(), &lines);
/// assert_eq!(q.lines[0].unit_prices[0], 12);
/// assert_eq!(q.lines[1].unit_prices, vec![110]);
/// ```
pub fn sale_lines<'a>(
    catalog: &'a ItemCatalog,
    items: &[ItemInstance],
) -> Result<Vec<SaleLine<'a>>, UnknownItem> {
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let def = catalog.def_of(item).ok_or_else(|| UnknownItem {
                index,
                def: item.def.clone(),
            })?;
            Ok(SaleLine {
                item: MarketItem {
                    base_value: unit_value(def, item),
                    ..def.market_item()
                },
                count: u32::from(item.count),
            })
        })
        .collect()
}
