//! The hub stash: one large grid, plus banking helpers.

use bevy_math::UVec2;
use planetes_items::{ItemCatalog, ItemInstance};
use serde::{Deserialize, Serialize};

use crate::bag::Bag;
use crate::grid::Grid;
use crate::loadout::Loadout;

/// Size of the default stash grid.
pub const STASH_SIZE: UVec2 = UVec2::new(10, 20);

/// The hub's storage: a large [`Grid`] (same rules as any other), plus helpers that bank
/// many items at once and hand back what didn't fit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stash {
    pub grid: Grid,
}

impl Default for Stash {
    fn default() -> Self {
        Self::new()
    }
}

impl Stash {
    /// An empty stash of [`STASH_SIZE`].
    pub fn new() -> Self {
        Self::with_size(STASH_SIZE)
    }

    pub fn with_size(size: UVec2) -> Self {
        Self {
            grid: Grid::new(size),
        }
    }

    /// [`auto_place`](Grid::auto_place)s every item and returns the overflow: items that
    /// didn't fit, hand-carry items (no `size`) and anything else the grid rejects.
    ///
    /// Items go in largest footprint first (ties keep their given order), which packs
    /// tighter than arrival order; stacks still top up existing ones. Deterministic for the
    /// same stash and items. The overflow keeps the given order.
    pub fn bank(
        &mut self,
        catalog: &ItemCatalog,
        items: impl IntoIterator<Item = ItemInstance>,
    ) -> Vec<ItemInstance> {
        let mut items: Vec<(usize, ItemInstance)> = items.into_iter().enumerate().collect();
        let area = |item: &ItemInstance| {
            catalog
                .def_of(item)
                .and_then(|d| d.size)
                .map_or(0, |s| s.x * s.y)
        };
        items.sort_by_key(|(_, item)| std::cmp::Reverse(area(item)));
        let mut overflow: Vec<(usize, ItemInstance)> = Vec::new();
        for (i, item) in items {
            if let Err(rejected) = self.grid.auto_place(catalog, item) {
                overflow.push((i, rejected.item));
            }
        }
        overflow.sort_by_key(|(i, _)| *i);
        overflow.into_iter().map(|(_, item)| item).collect()
    }

    /// Banks a bag: its contents, then the emptied bag item. Returns the overflow.
    pub fn bank_bag(&mut self, catalog: &ItemCatalog, bag: Bag) -> Vec<ItemInstance> {
        let (item, mut contents) = bag.into_parts();
        contents.push(item);
        self.bank(catalog, contents)
    }

    /// Banks everything in `loadout` (see [`Loadout::take_all`]), leaving it empty.
    /// Returns the overflow.
    pub fn bank_loadout(
        &mut self,
        catalog: &ItemCatalog,
        loadout: &mut Loadout,
    ) -> Vec<ItemInstance> {
        self.bank(catalog, loadout.take_all())
    }

    /// Total mass in the stash, in kilograms.
    pub fn mass(&self, catalog: &ItemCatalog) -> f32 {
        self.grid.mass(catalog)
    }

    /// Total base value in the stash, in credits.
    pub fn value(&self, catalog: &ItemCatalog) -> u64 {
        self.grid.value(catalog)
    }
}
