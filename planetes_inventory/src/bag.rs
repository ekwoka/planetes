//! Bags: a container item together with its grid.

use planetes_items::{ItemCatalog, ItemInstance};
use serde::{Deserialize, Serialize};

use crate::error::{InventoryError, Rejected};
use crate::grid::{Grid, check_count};

/// A container item (a def with a `container` grid) together with its contents.
///
/// This is where a bag's contents live: not in its [`ItemInstance`], which stays plain
/// data. An `ItemInstance` of a container def is an *empty* bag; wrap it with
/// [`Bag::new`] to give it a grid, and [`Bag::into_item`] turns an empty bag back into a
/// plain instance that can be placed in another grid. A bag holding items can't be, which
/// is the "no nested bags with contents" rule. (A game that drops a full bag into the
/// world keeps the `Bag`, e.g. as a component next to the prop.)
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bag {
    item: ItemInstance,
    grid: Grid,
}

impl Bag {
    /// An empty bag made from `item`, with a grid of its def's `container` size. Rejects an
    /// unknown def, a def without `container`, or a count other than 1.
    pub fn new(catalog: &ItemCatalog, item: ItemInstance) -> Result<Self, Rejected> {
        let Some(def) = catalog.def_of(&item) else {
            let error = InventoryError::UnknownItem(item.def.clone());
            return Err(Rejected::new(item, error));
        };
        let Some(size) = def.container else {
            let error = InventoryError::NotABag(def.id.clone());
            return Err(Rejected::new(item, error));
        };
        if let Err(error) = check_count(def, &item) {
            return Err(Rejected::new(item, error));
        }
        Ok(Self {
            item,
            grid: Grid::new(size),
        })
    }

    /// The bag item itself.
    pub fn item(&self) -> &ItemInstance {
        &self.item
    }

    pub fn grid(&self) -> &Grid {
        &self.grid
    }

    pub fn grid_mut(&mut self) -> &mut Grid {
        &mut self.grid
    }

    /// Whether the bag holds nothing.
    pub fn is_empty(&self) -> bool {
        self.grid.is_empty()
    }

    /// The plain bag item, if the bag is empty; otherwise the bag back.
    pub fn into_item(self) -> Result<ItemInstance, Bag> {
        if self.is_empty() {
            Ok(self.item)
        } else {
            Err(self)
        }
    }

    /// Empties the bag: its item and every item it held (in placement order).
    pub fn into_parts(mut self) -> (ItemInstance, Vec<ItemInstance>) {
        let contents = self.grid.take_all();
        (self.item, contents)
    }

    /// Mass of the bag and its contents, in kilograms.
    pub fn mass(&self, catalog: &ItemCatalog) -> f32 {
        catalog.mass_of(&self.item) + self.grid.mass(catalog)
    }

    /// Base value of the bag and its contents, in credits.
    pub fn value(&self, catalog: &ItemCatalog) -> u64 {
        catalog.value_of(&self.item) + self.grid.value(catalog)
    }

    /// The bag item, then every item inside.
    pub fn items(&self) -> impl Iterator<Item = &ItemInstance> {
        std::iter::once(&self.item).chain(self.grid.items())
    }
}
