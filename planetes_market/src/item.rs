//! What the market needs to know about an item.

/// A borrowed view of an item, as the market sees it: the key its price is tracked under,
/// its base value in credits, and its tags (the fallback buckets).
///
/// The game builds these from its own item definitions, directly or via [`Priced`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarketItem<'a> {
    /// The item's id: the key its own price index is stored under.
    pub id: &'a str,
    /// Price in credits at index 1.0.
    pub base_value: u32,
    /// Bucket keys used when the market has no index for `id` yet, and pushed down a little
    /// when the item sells. Order doesn't matter.
    pub tags: &'a [String],
}

/// Anything the market can price. Implement this for the game's item definition type to
/// pass it to [`SaleLine::new`].
pub trait Priced {
    /// The key the item's own price index is stored under. Must be stable across saves.
    fn market_id(&self) -> &str;
    /// Price in credits at index 1.0.
    fn base_value(&self) -> u32;
    /// Tag buckets, see [`MarketItem::tags`].
    fn market_tags(&self) -> &[String];

    /// This item as a [`MarketItem`].
    fn market_item(&self) -> MarketItem<'_> {
        MarketItem {
            id: self.market_id(),
            base_value: self.base_value(),
            tags: self.market_tags(),
        }
    }
}

impl Priced for MarketItem<'_> {
    fn market_id(&self) -> &str {
        self.id
    }

    fn base_value(&self) -> u32 {
        self.base_value
    }

    fn market_tags(&self) -> &[String] {
        self.tags
    }

    fn market_item(&self) -> MarketItem<'_> {
        *self
    }
}

/// One line of a sale: `count` units of `item`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SaleLine<'a> {
    pub item: MarketItem<'a>,
    pub count: u32,
}

impl<'a> SaleLine<'a> {
    /// `count` units of any [`Priced`] item.
    pub fn new(item: &'a impl Priced, count: u32) -> Self {
        Self {
            item: item.market_item(),
            count,
        }
    }
}
