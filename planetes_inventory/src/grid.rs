//! The grid container: placements, stacks, and first-fit auto-placement.

use bevy_math::UVec2;
use planetes_items::{ItemCatalog, ItemDef, ItemInstance, ItemUid};
use serde::{Deserialize, Serialize};

use crate::error::{InventoryError, Rejected};

/// One item stack in a [`Grid`]: its top-left cell `pos` and whether it is turned a
/// quarter (footprint `(h, w)` instead of `(w, h)`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub item: ItemInstance,
    pub pos: UVec2,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rotated: bool,
}

impl Placement {
    /// The footprint in cells, rotation applied. Items whose def is missing from `catalog`
    /// count as 1x1.
    pub fn footprint(&self, catalog: &ItemCatalog) -> UVec2 {
        footprint(catalog, &self.item, self.rotated)
    }

    /// Whether this placement covers `cell`.
    pub fn covers(&self, catalog: &ItemCatalog, cell: UVec2) -> bool {
        let max = self.pos + self.footprint(catalog);
        cell.cmpge(self.pos).all() && cell.cmplt(max).all()
    }
}

fn footprint(catalog: &ItemCatalog, item: &ItemInstance, rotated: bool) -> UVec2 {
    catalog
        .def_of(item)
        .and_then(|def| def.footprint(rotated))
        .unwrap_or(UVec2::ONE)
}

fn overlaps(a_pos: UVec2, a_size: UVec2, b_pos: UVec2, b_size: UVec2) -> bool {
    a_pos.x < b_pos.x + b_size.x
        && b_pos.x < a_pos.x + a_size.x
        && a_pos.y < b_pos.y + b_size.y
        && b_pos.y < a_pos.y + a_size.y
}

/// A Tarkov-style grid container: item stacks with `w x h` footprints at cell positions,
/// never overlapping and never sticking out. Cell `(0, 0)` is the top-left; `x` runs along
/// a row, `y` down the rows.
///
/// Item footprints and stack limits come from the [`ItemCatalog`], so operations that need
/// them take it. Every item in a grid has a `size`, a `count` in `1..=stack`, and a uid
/// unique in the grid.
///
/// A grid holds plain [`ItemInstance`]s, so a bag in a grid is always empty. Contents only
/// exist in a [`Bag`](crate::Bag), which can't be placed until emptied
/// ([`Grid::place_bag`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grid {
    size: UVec2,
    placements: Vec<Placement>,
}

impl Grid {
    /// An empty grid of `size` cells (width, height).
    pub fn new(size: UVec2) -> Self {
        Self {
            size,
            placements: Vec::new(),
        }
    }

    pub fn size(&self) -> UVec2 {
        self.size
    }

    /// Every placement, in placement order.
    pub fn placements(&self) -> &[Placement] {
        &self.placements
    }

    /// Every placement, in placement order.
    pub fn iter(&self) -> impl Iterator<Item = &Placement> {
        self.placements.iter()
    }

    /// Every item, in placement order.
    pub fn items(&self) -> impl Iterator<Item = &ItemInstance> {
        self.placements.iter().map(|p| &p.item)
    }

    /// Number of stacks.
    pub fn len(&self) -> usize {
        self.placements.len()
    }

    pub fn is_empty(&self) -> bool {
        self.placements.is_empty()
    }

    pub fn contains(&self, uid: ItemUid) -> bool {
        self.index_of(uid).is_some()
    }

    /// The placement of item `uid`.
    pub fn get(&self, uid: ItemUid) -> Option<&Placement> {
        self.placements.iter().find(|p| p.item.uid == uid)
    }

    /// Item `uid`, to change its state (e.g. spend charge). Don't change its `def`, `uid`
    /// or (out of `1..=stack`) its `count`: use the grid's operations for those.
    pub fn item_mut(&mut self, uid: ItemUid) -> Option<&mut ItemInstance> {
        self.placements
            .iter_mut()
            .find(|p| p.item.uid == uid)
            .map(|p| &mut p.item)
    }

    /// The placement covering `cell`, if any.
    pub fn at(&self, catalog: &ItemCatalog, cell: UVec2) -> Option<&Placement> {
        self.placements.iter().find(|p| p.covers(catalog, cell))
    }

    fn index_of(&self, uid: ItemUid) -> Option<usize> {
        self.placements.iter().position(|p| p.item.uid == uid)
    }

    /// Checks that `item` could be placed at `pos` (rotated or not), and says why not.
    /// See [`Grid::place`] for the rules.
    pub fn check(
        &self,
        catalog: &ItemCatalog,
        item: &ItemInstance,
        pos: UVec2,
        rotated: bool,
    ) -> Result<(), InventoryError> {
        let def = stowable_def(catalog, item)?;
        if self.contains(item.uid) {
            return Err(InventoryError::DuplicateUid(item.uid));
        }
        self.check_area(catalog, footprint_of(def, rotated), pos, None)
    }

    /// Whether `item` could be placed at `pos` (rotated or not).
    pub fn fits(
        &self,
        catalog: &ItemCatalog,
        item: &ItemInstance,
        pos: UVec2,
        rotated: bool,
    ) -> bool {
        self.check(catalog, item, pos, rotated).is_ok()
    }

    /// Whether the area at `pos` of `size` is inside the grid and free, ignoring the
    /// placement of `ignore`.
    fn check_area(
        &self,
        catalog: &ItemCatalog,
        size: UVec2,
        pos: UVec2,
        ignore: Option<ItemUid>,
    ) -> Result<(), InventoryError> {
        let end_x = pos.x.checked_add(size.x);
        let end_y = pos.y.checked_add(size.y);
        if end_x.is_none_or(|x| x > self.size.x) || end_y.is_none_or(|y| y > self.size.y) {
            return Err(InventoryError::OutOfBounds);
        }
        match self.placements.iter().find(|p| {
            Some(p.item.uid) != ignore && overlaps(pos, size, p.pos, p.footprint(catalog))
        }) {
            Some(p) => Err(InventoryError::Overlaps(p.item.uid)),
            None => Ok(()),
        }
    }

    /// Places `item` with its top-left cell at `pos`, turned a quarter if `rotated`.
    ///
    /// Rejects (and hands back) an item whose def is unknown or has no `size`, whose
    /// `count` is 0 or over the def's `stack`, whose uid is already in the grid, or whose
    /// footprint would stick out of the grid or overlap another item. Never merges into a
    /// stack; see [`Grid::merge_stack`] and [`Grid::auto_place`].
    pub fn place(
        &mut self,
        catalog: &ItemCatalog,
        item: ItemInstance,
        pos: UVec2,
        rotated: bool,
    ) -> Result<(), Rejected> {
        match self.check(catalog, &item, pos, rotated) {
            Ok(()) => {
                self.placements.push(Placement { item, pos, rotated });
                Ok(())
            }
            Err(error) => Err(Rejected::new(item, error)),
        }
    }

    /// Takes item `uid` out of the grid.
    pub fn remove(&mut self, uid: ItemUid) -> Option<ItemInstance> {
        self.index_of(uid).map(|i| self.placements.remove(i).item)
    }

    /// Moves item `uid` to `pos`, turned a quarter if `rotated`. Its old spot doesn't
    /// block the new one. On failure nothing changes.
    pub fn move_item(
        &mut self,
        catalog: &ItemCatalog,
        uid: ItemUid,
        pos: UVec2,
        rotated: bool,
    ) -> Result<(), InventoryError> {
        let i = self.index_of(uid).ok_or(InventoryError::NotFound(uid))?;
        let size = footprint(catalog, &self.placements[i].item, rotated);
        self.check_area(catalog, size, pos, Some(uid))?;
        let p = &mut self.placements[i];
        p.pos = pos;
        p.rotated = rotated;
        Ok(())
    }

    /// The first free spot for `item`, as `(pos, rotated)`: scans every row top to bottom,
    /// left to right, with the item unrotated, then again rotated (unless it is square).
    /// So items keep their natural orientation whenever it fits anywhere.
    pub fn find_space(&self, catalog: &ItemCatalog, item: &ItemInstance) -> Option<(UVec2, bool)> {
        let def = stowable_def(catalog, item).ok()?;
        let size = footprint_of(def, false);
        let turns: &[bool] = if size.x == size.y {
            &[false]
        } else {
            &[false, true]
        };
        for &rotated in turns {
            let size = footprint_of(def, rotated);
            if size.cmpgt(self.size).any() {
                continue;
            }
            for y in 0..=self.size.y - size.y {
                for x in 0..=self.size.x - size.x {
                    let pos = UVec2::new(x, y);
                    if self.check_area(catalog, size, pos, None).is_ok() {
                        return Some((pos, rotated));
                    }
                }
            }
        }
        None
    }

    /// Indices of the stacks `item` could merge into, in row-major position order (top
    /// rows first, then left to right).
    fn merge_targets(&self, catalog: &ItemCatalog, item: &ItemInstance) -> Vec<usize> {
        let Some(def) = catalog.def_of(item).filter(|d| d.is_stackable()) else {
            return Vec::new();
        };
        let mut targets: Vec<usize> = (0..self.placements.len())
            .filter(|&i| {
                let p = &self.placements[i];
                p.item.uid != item.uid && p.item.same_kind(item) && p.item.count < def.stack
            })
            .collect();
        targets.sort_by_key(|&i| {
            let pos = self.placements[i].pos;
            (pos.y, pos.x)
        });
        targets
    }

    /// Tops up existing stacks of the same kind with `item`, in row-major position order,
    /// moving as many as fit. Returns how many moved; `item.count` drops by that much (to
    /// 0 if all of it merged). Never places a new stack.
    pub fn top_up(&mut self, catalog: &ItemCatalog, item: &mut ItemInstance) -> u16 {
        let Some(max) = catalog.def_of(item).map(|d| d.stack) else {
            return 0;
        };
        let mut moved = 0;
        for i in self.merge_targets(catalog, item) {
            if item.count == 0 {
                break;
            }
            let target = &mut self.placements[i].item;
            let n = item.count.min(max - target.count);
            target.count += n;
            item.count -= n;
            moved += n;
        }
        moved
    }

    /// Stows `item` wherever it goes, all or nothing:
    /// 1. it tops up existing stacks of the same def and state, in row-major position
    ///    order (see [`Grid::top_up`]);
    /// 2. whatever is left takes the first free spot from [`Grid::find_space`] (rows top to
    ///    bottom, left to right; unrotated first, then rotated), keeping `item`'s uid.
    ///
    /// If the rest doesn't fit, nothing changes and the item comes back with
    /// [`InventoryError::NoSpace`]. If it all merged into existing stacks, its uid is gone.
    /// Deterministic: the same grid and item always give the same result.
    pub fn auto_place(
        &mut self,
        catalog: &ItemCatalog,
        item: ItemInstance,
    ) -> Result<(), Rejected> {
        if let Err(error) = stowable_def(catalog, &item) {
            return Err(Rejected::new(item, error));
        }
        if self.contains(item.uid) {
            let error = InventoryError::DuplicateUid(item.uid);
            return Err(Rejected::new(item, error));
        }
        let mut rest = item.clone();
        let mut trial = self.clone();
        trial.top_up(catalog, &mut rest);
        if rest.count > 0 {
            let Some((pos, rotated)) = trial.find_space(catalog, &rest) else {
                return Err(Rejected::new(item, InventoryError::NoSpace));
            };
            trial.placements.push(Placement {
                item: rest,
                pos,
                rotated,
            });
        }
        *self = trial;
        Ok(())
    }

    /// Places an empty `bag`'s item like [`Grid::place`]. A bag that holds anything is
    /// handed back with [`InventoryError::BagNotEmpty`]: bags never nest with contents.
    pub fn place_bag(
        &mut self,
        catalog: &ItemCatalog,
        bag: crate::Bag,
        pos: UVec2,
        rotated: bool,
    ) -> Result<(), Rejected<crate::Bag>> {
        if !bag.is_empty() {
            return Err(Rejected::new(bag, InventoryError::BagNotEmpty));
        }
        self.place(catalog, bag.item().clone(), pos, rotated)
            .map_err(|r| Rejected::new(bag, r.error))
    }

    /// Stows an empty `bag`'s item like [`Grid::auto_place`]. A bag that holds anything is
    /// handed back with [`InventoryError::BagNotEmpty`].
    pub fn auto_place_bag(
        &mut self,
        catalog: &ItemCatalog,
        bag: crate::Bag,
    ) -> Result<(), Rejected<crate::Bag>> {
        if !bag.is_empty() {
            return Err(Rejected::new(bag, InventoryError::BagNotEmpty));
        }
        self.auto_place(catalog, bag.item().clone())
            .map_err(|r| Rejected::new(bag, r.error))
    }

    /// Moves as many items as fit from stack `from` into stack `into` (same def and
    /// state). Returns how many moved; `from` is removed once empty.
    pub fn merge_stack(
        &mut self,
        catalog: &ItemCatalog,
        from: ItemUid,
        into: ItemUid,
    ) -> Result<u16, InventoryError> {
        if from == into {
            return Err(InventoryError::SameStack);
        }
        let f = self.index_of(from).ok_or(InventoryError::NotFound(from))?;
        let t = self.index_of(into).ok_or(InventoryError::NotFound(into))?;
        let (source, target) = (&self.placements[f].item, &self.placements[t].item);
        if !source.same_kind(target) {
            return Err(InventoryError::Mismatch);
        }
        let def = catalog
            .def_of(target)
            .ok_or_else(|| InventoryError::UnknownItem(target.def.clone()))?;
        if !def.is_stackable() {
            return Err(InventoryError::NotStackable(def.id.clone()));
        }
        let n = source.count.min(def.stack.saturating_sub(target.count));
        if n == 0 {
            return Err(InventoryError::StackFull);
        }
        self.placements[t].item.count += n;
        self.placements[f].item.count -= n;
        if self.placements[f].item.count == 0 {
            self.placements.remove(f);
        }
        Ok(n)
    }

    /// Takes `count` items off stack `uid` as a new stack with uid `new_uid` (same def and
    /// state), and returns it; place it with [`Grid::place`] or anywhere else. The rest
    /// stays put. `count` must leave at least one on each side.
    pub fn split_stack(
        &mut self,
        uid: ItemUid,
        count: u16,
        new_uid: ItemUid,
    ) -> Result<ItemInstance, InventoryError> {
        let i = self.index_of(uid).ok_or(InventoryError::NotFound(uid))?;
        if new_uid == uid || self.contains(new_uid) {
            return Err(InventoryError::DuplicateUid(new_uid));
        }
        let item = &mut self.placements[i].item;
        if count == 0 || count >= item.count {
            return Err(InventoryError::BadSplit {
                count,
                have: item.count,
            });
        }
        item.count -= count;
        Ok(ItemInstance {
            uid: new_uid,
            count,
            ..item.clone()
        })
    }

    /// Total mass of everything in the grid, in kilograms.
    pub fn mass(&self, catalog: &ItemCatalog) -> f32 {
        self.items().map(|i| catalog.mass_of(i)).sum()
    }

    /// Total base value of everything in the grid, in credits.
    pub fn value(&self, catalog: &ItemCatalog) -> u64 {
        self.items().map(|i| catalog.value_of(i)).sum()
    }

    /// Empties the grid, returning every item in placement order.
    pub fn take_all(&mut self) -> Vec<ItemInstance> {
        self.placements.drain(..).map(|p| p.item).collect()
    }
}

fn footprint_of(def: &ItemDef, rotated: bool) -> UVec2 {
    def.footprint(rotated).unwrap_or(UVec2::ONE)
}

/// The def of `item`, if it may go in a grid: known, with a `size`, and a count in
/// `1..=stack`.
pub(crate) fn stowable_def<'a>(
    catalog: &'a ItemCatalog,
    item: &ItemInstance,
) -> Result<&'a ItemDef, InventoryError> {
    let def = catalog
        .def_of(item)
        .ok_or_else(|| InventoryError::UnknownItem(item.def.clone()))?;
    if !def.is_stowable() {
        return Err(InventoryError::NotStowable(def.id.clone()));
    }
    check_count(def, item)?;
    Ok(def)
}

pub(crate) fn check_count(def: &ItemDef, item: &ItemInstance) -> Result<(), InventoryError> {
    if item.count == 0 {
        return Err(InventoryError::ZeroCount);
    }
    if item.count > def.stack {
        return Err(InventoryError::OverStack {
            count: item.count,
            max: def.stack,
        });
    }
    Ok(())
}
