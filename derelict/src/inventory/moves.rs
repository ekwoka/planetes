//! Inventory moves as pure functions: a move request in, a mutated loadout (and stash)
//! out, or an error and nothing changed.
//!
//! The inventory screen and the hub only turn pointer input into calls of these; every
//! rule lives in `planetes_inventory` and is checked here through its API, so the UI can't
//! put an item anywhere the rules don't allow. That keeps the logic testable without a
//! renderer (see the tests in [`inventory`](super)).
//!
//! # Areas
//!
//! An item is somewhere in an [`Area`]: one of the grids (pockets, the bag on the back,
//! the hub's stash) or one of the slots (tool belt, hands, back). A move names the item by
//! area and uid, and where it should go as a [`Dest`]: an area, plus the top-left cell
//! and rotation for a grid.
//!
//! # Transactions
//!
//! Every operation works on a copy of the [`Containers`] and writes it back only when the
//! whole operation succeeded. A swap that can't put the displaced item back, a split whose
//! part doesn't fit: the error comes back and the originals are untouched. The copies are
//! a few small grids (the stash is the biggest, 200 cells), so this costs nothing next to
//! the frame.
//!
//! # What a move does
//!
//! - **Within one grid**, onto free cells: the item moves (and turns) in place
//!   ([`Grid::move_item`]).
//! - **Onto a stack** of the same kind (in a grid, or a belt slot holding a stack): as
//!   many as fit top it up; the rest stays where it was.
//! - **Anywhere else**: the item is taken out and put in. A grid takes it at the cell
//!   ([`Grid::place`]); the belt and hands take it through [`Loadout::equip_belt`] /
//!   [`Loadout::equip_hands`] (which check what may go there), and whatever was in that
//!   slot is **swapped** back to where the moved item came from; the back takes a bag
//!   ([`Bag::new`] + [`Loadout::equip_back`]), and the bag it replaces must be empty to
//!   swap.
//! - A **split** (`count` less than the stack) takes `count` items off as a new stack with
//!   a new uid from the [`Containers::uids`] stream, and moves that.
//! - A bag on the back can only go into a grid when it is empty: its contents live in its
//!   [`Bag`], not in the item ([`InventoryError::BagNotEmpty`]). To the world it goes
//!   whole ([`take_out`] hands back the [`Bag`]).

use bevy::math::{IVec2, UVec2};
use planetes_inventory::{Bag, Grid, InventoryError, Loadout, Stash, Stowed, TOOL_BELT_SLOTS};
use planetes_items::{ItemCatalog, ItemCategory, ItemInstance, ItemUid, ItemUidSource};

/// Where an item is (or goes): a grid or a slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Area {
    /// The suit pockets grid.
    Pockets,
    /// The grid of the bag on the back.
    Bag,
    /// The hub's stash grid.
    Stash,
    /// The back slot: the bag itself.
    Back,
    /// A tool belt slot.
    Belt(usize),
    /// The hands.
    Hands,
}

impl Area {
    /// Whether this is a grid (items have a cell and rotation in it) rather than a slot.
    pub fn is_grid(self) -> bool {
        matches!(self, Self::Pockets | Self::Bag | Self::Stash)
    }
}

/// Where a move puts an item: an area and, for a grid, the item's top-left cell and
/// whether it is turned a quarter. Slots ignore `cell` and `rotated`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dest {
    pub area: Area,
    pub cell: UVec2,
    pub rotated: bool,
}

impl Dest {
    /// A slot destination.
    pub fn slot(area: Area) -> Self {
        Self {
            area,
            cell: UVec2::ZERO,
            rotated: false,
        }
    }

    /// A grid destination.
    pub fn cell(area: Area, cell: UVec2, rotated: bool) -> Self {
        Self {
            area,
            cell,
            rotated,
        }
    }
}

/// The containers a move works on: a loadout, the stash in the hub, and the uid stream
/// split stacks draw from.
pub struct Containers<'a> {
    pub loadout: &'a mut Loadout,
    /// The stash, in the hub; `None` during a run ([`Area::Stash`] is then an error).
    pub stash: Option<&'a mut Stash>,
    /// Where split-off stacks get their uids. A uid already in the containers is skipped.
    pub uids: &'a mut ItemUidSource,
}

/// Why a move failed. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MoveError {
    /// A rule of `planetes_inventory` said no.
    Inventory(InventoryError),
    /// The item isn't in the area the request said.
    Missing,
    /// No bag is on the back, so there is no bag grid.
    NoBag,
    /// There is no stash here (during a run).
    NoStash,
    /// A split of `0`, or of a non-stack.
    BadSplit,
    /// The item can't be equipped by the quick key: it isn't a tool, bag or consumable.
    NothingToEquip,
}

impl From<InventoryError> for MoveError {
    fn from(error: InventoryError) -> Self {
        Self::Inventory(error)
    }
}

impl MoveError {
    /// The short notice the player sees for this error.
    pub fn notice(&self) -> String {
        match self {
            Self::Inventory(error) => inventory_notice(error),
            Self::Missing => "That item moved".to_owned(),
            Self::NoBag => "No bag on your back".to_owned(),
            Self::NoStash => "The stash is in the hub".to_owned(),
            Self::BadSplit => "Can't split that".to_owned(),
            Self::NothingToEquip => "Nothing to equip".to_owned(),
        }
    }
}

/// The short notice the player sees for an inventory rule saying no.
pub fn inventory_notice(error: &InventoryError) -> String {
    use InventoryError as E;
    match error {
        E::NotStowable(_) => "Too big to stow: carry it".to_owned(),
        E::NoSpace | E::OutOfBounds | E::Overlaps(_) => "No room".to_owned(),
        E::BagNotEmpty => "Empty the bag first".to_owned(),
        E::NotABag(_) => "Only bags go on your back".to_owned(),
        E::NotEquippable(_) => "That doesn't go in that slot".to_owned(),
        E::StackFull => "That stack is full".to_owned(),
        E::DuplicateUid(_) => "You already carry that".to_owned(),
        other => format!("Can't: {other}"),
    }
}

/// What [`take_out`] took: a plain item, or the bag from the back with its contents.
#[derive(Clone, Debug, PartialEq)]
pub enum Taken {
    Item(ItemInstance),
    Bag(Bag),
}

impl Taken {
    /// The item (for a bag, the bag item itself).
    pub fn item(&self) -> &ItemInstance {
        match self {
            Self::Item(item) => item,
            Self::Bag(bag) => bag.item(),
        }
    }
}

/// Where a taken item was: to swap a displaced item back into.
#[derive(Clone, Copy, Debug)]
struct Origin {
    area: Area,
    pos: UVec2,
}

/// Owned copies of the containers, worked on and written back on success.
struct Work {
    loadout: Loadout,
    stash: Option<Stash>,
}

impl Containers<'_> {
    fn work(&self) -> Work {
        Work {
            loadout: self.loadout.clone(),
            stash: self.stash.as_deref().cloned(),
        }
    }

    fn commit(&mut self, work: Work) {
        *self.loadout = work.loadout;
        if let (Some(stash), Some(new)) = (self.stash.as_deref_mut(), work.stash) {
            *stash = new;
        }
    }

    /// Runs `op` on a copy and commits it if it succeeds.
    fn transact<T>(
        &mut self,
        op: impl FnOnce(&mut Work, &mut ItemUidSource) -> Result<T, MoveError>,
    ) -> Result<T, MoveError> {
        let mut work = self.work();
        let out = op(&mut work, self.uids)?;
        self.commit(work);
        Ok(out)
    }
}

/// Moves item `uid` from `from` to `dest`; `count` less than the stack splits that many
/// off and moves them. See the [module docs](self) for what a move does.
pub fn move_item(
    containers: &mut Containers,
    catalog: &ItemCatalog,
    from: Area,
    uid: ItemUid,
    count: Option<u16>,
    dest: Dest,
) -> Result<(), MoveError> {
    containers.transact(|work, uids| work.move_item(catalog, uids, from, uid, count, dest))
}

/// Takes item `uid` (or `count` of it) out of `from`, for dropping it in the world. The bag
/// on the back comes out whole, contents and all.
pub fn take_out(
    containers: &mut Containers,
    catalog: &ItemCatalog,
    from: Area,
    uid: ItemUid,
    count: Option<u16>,
) -> Result<Taken, MoveError> {
    containers.transact(|work, uids| {
        work.take(catalog, uids, from, uid, count)
            .map(|(taken, _)| taken)
    })
}

/// Splits half of stack `uid` (rounded down) off into the first free spot of the same
/// grid. A stack of one, or a slot item, can't be split this way.
pub fn split_half(
    containers: &mut Containers,
    catalog: &ItemCatalog,
    area: Area,
    uid: ItemUid,
) -> Result<ItemUid, MoveError> {
    containers.transact(|work, uids| {
        if !area.is_grid() {
            return Err(MoveError::BadSplit);
        }
        let count = work.item(area, uid).ok_or(MoveError::Missing)?.count;
        if count < 2 {
            return Err(MoveError::BadSplit);
        }
        let (taken, _) = work.take(catalog, uids, area, uid, Some(count / 2))?;
        let Taken::Item(part) = taken else {
            return Err(MoveError::BadSplit);
        };
        let new_uid = part.uid;
        let grid = work.grid_mut(area)?;
        let (pos, rotated) = grid
            .find_space(catalog, &part)
            .ok_or(MoveError::Inventory(InventoryError::NoSpace))?;
        grid.place(catalog, part, pos, rotated)
            .map_err(|rejected| rejected.error)?;
        Ok(new_uid)
    })
}

/// The quick "equip" key on item `uid` in `area`:
/// - a tool on the belt or in a grid goes to the hands (what was there swaps back);
/// - the tool in the hands goes to the first free belt slot, or is stowed;
/// - a bag in a grid goes on the back (an empty bag there swaps back);
/// - a consumable in a grid goes to the first free belt slot.
pub fn quick_equip(
    containers: &mut Containers,
    catalog: &ItemCatalog,
    area: Area,
    uid: ItemUid,
) -> Result<(), MoveError> {
    containers.transact(|work, uids| {
        let item = work.item(area, uid).ok_or(MoveError::Missing)?;
        let category = catalog
            .def_of(item)
            .ok_or_else(|| InventoryError::UnknownItem(item.def.clone()))?
            .category;
        match (area, category) {
            (Area::Hands, _) => work.put_away_hands(catalog, None),
            (Area::Back, _) => Err(MoveError::NothingToEquip),
            (_, ItemCategory::Tool) => {
                work.move_item(catalog, uids, area, uid, None, Dest::slot(Area::Hands))
            }
            (_, ItemCategory::Container) if area.is_grid() => {
                work.move_item(catalog, uids, area, uid, None, Dest::slot(Area::Back))
            }
            (_, ItemCategory::Consumable) if area.is_grid() => {
                let slot = (0..TOOL_BELT_SLOTS)
                    .find(|&slot| work.loadout.tool_belt[slot].is_none())
                    .ok_or(MoveError::Inventory(InventoryError::NoSpace))?;
                work.move_item(catalog, uids, area, uid, None, Dest::slot(Area::Belt(slot)))
            }
            _ => Err(MoveError::NothingToEquip),
        }
    })
}

/// Puts the tool in the hands away: to belt slot `preferred` if it is free, else the first
/// free belt slot, else stowed in the pockets or bag. Empty hands are fine.
pub fn put_away_hands(
    loadout: &mut Loadout,
    catalog: &ItemCatalog,
    preferred: Option<usize>,
) -> Result<(), MoveError> {
    let mut work = Work {
        loadout: loadout.clone(),
        stash: None,
    };
    work.put_away_hands(catalog, preferred)?;
    *loadout = work.loadout;
    Ok(())
}

/// Item `uid` anywhere in `loadout`, to change its state (a tool's charge).
pub fn item_mut(loadout: &mut Loadout, uid: ItemUid) -> Option<&mut ItemInstance> {
    if let Some(item) = loadout.hands.as_mut().filter(|item| item.uid == uid) {
        return Some(item);
    }
    if let Some(item) = loadout
        .tool_belt
        .iter_mut()
        .flatten()
        .find(|item| item.uid == uid)
    {
        return Some(item);
    }
    if loadout.pockets.contains(uid) {
        return loadout.pockets.item_mut(uid);
    }
    loadout
        .back
        .as_mut()
        .and_then(|bag| bag.grid_mut().item_mut(uid))
}

/// Takes item `uid` out of `loadout`, wherever it is (not the bag on the back).
pub fn remove_item(loadout: &mut Loadout, uid: ItemUid) -> Option<ItemInstance> {
    if loadout.hands.as_ref().is_some_and(|item| item.uid == uid) {
        return loadout.take_hands();
    }
    if let Some(slot) = (0..TOOL_BELT_SLOTS).find(|&slot| {
        loadout.tool_belt[slot]
            .as_ref()
            .is_some_and(|i| i.uid == uid)
    }) {
        return loadout.take_belt(slot);
    }
    loadout.pockets.remove(uid).or_else(|| {
        loadout
            .back
            .as_mut()
            .and_then(|bag| bag.grid_mut().remove(uid))
    })
}

/// The top-left cell an item lands on when the pointer is over cell `hovered` of a grid,
/// holding the item by its cell `grab` (counted from the item's top-left). `None` when
/// that would put the item's corner left of or above the grid.
pub fn drop_cell(hovered: UVec2, grab: UVec2) -> Option<UVec2> {
    let cell = hovered.as_ivec2() - grab.as_ivec2();
    cell.cmpge(IVec2::ZERO).all().then(|| cell.as_uvec2())
}

impl Work {
    fn grid(&self, area: Area) -> Option<&Grid> {
        match area {
            Area::Pockets => Some(&self.loadout.pockets),
            Area::Bag => self.loadout.back.as_ref().map(Bag::grid),
            Area::Stash => self.stash.as_ref().map(|stash| &stash.grid),
            _ => None,
        }
    }

    fn grid_mut(&mut self, area: Area) -> Result<&mut Grid, MoveError> {
        match area {
            Area::Pockets => Ok(&mut self.loadout.pockets),
            Area::Bag => self
                .loadout
                .back
                .as_mut()
                .map(Bag::grid_mut)
                .ok_or(MoveError::NoBag),
            Area::Stash => self
                .stash
                .as_mut()
                .map(|stash| &mut stash.grid)
                .ok_or(MoveError::NoStash),
            _ => Err(MoveError::Missing),
        }
    }

    /// Item `uid` in `area`, if it is there.
    fn item(&self, area: Area, uid: ItemUid) -> Option<&ItemInstance> {
        let found = match area {
            Area::Pockets | Area::Bag | Area::Stash => {
                return self.grid(area)?.get(uid).map(|p| &p.item);
            }
            Area::Back => self.loadout.back.as_ref().map(Bag::item),
            Area::Belt(slot) => self.loadout.tool_belt.get(slot)?.as_ref(),
            Area::Hands => self.loadout.hands.as_ref(),
        };
        found.filter(|item| item.uid == uid)
    }

    fn item_mut(&mut self, area: Area, uid: ItemUid) -> Option<&mut ItemInstance> {
        let found = match area {
            Area::Pockets | Area::Bag | Area::Stash => {
                return self.grid_mut(area).ok()?.item_mut(uid);
            }
            Area::Back => None,
            Area::Belt(slot) => self.loadout.tool_belt.get_mut(slot)?.as_mut(),
            Area::Hands => self.loadout.hands.as_mut(),
        };
        found.filter(|item| item.uid == uid)
    }

    fn contains(&self, uid: ItemUid) -> bool {
        self.loadout.contains(uid) || self.stash.as_ref().is_some_and(|s| s.grid.contains(uid))
    }

    /// A uid for a split-off stack: the next from `uids` that isn't here already.
    fn split_uid(&self, uids: &mut ItemUidSource) -> ItemUid {
        loop {
            let uid = uids.next_uid();
            if !self.contains(uid) {
                return uid;
            }
        }
    }

    /// The stack at `dest` that `item` would top up: a different stack of the same kind, in
    /// a stacking def, under the destination cell (grid) or in the slot. A full one too, so
    /// dropping onto it says "full" rather than "overlaps".
    fn stack_target(
        &self,
        catalog: &ItemCatalog,
        item: &ItemInstance,
        dest: Dest,
    ) -> Option<ItemUid> {
        catalog.def_of(item).filter(|def| def.is_stackable())?;
        let target = match dest.area {
            Area::Pockets | Area::Bag | Area::Stash => {
                &self.grid(dest.area)?.at(catalog, dest.cell)?.item
            }
            Area::Belt(slot) => self.loadout.tool_belt.get(slot)?.as_ref()?,
            Area::Back | Area::Hands => return None,
        };
        (target.uid != item.uid && target.same_kind(item)).then_some(target.uid)
    }

    fn move_item(
        &mut self,
        catalog: &ItemCatalog,
        uids: &mut ItemUidSource,
        from: Area,
        uid: ItemUid,
        count: Option<u16>,
        dest: Dest,
    ) -> Result<(), MoveError> {
        let item = self.item(from, uid).ok_or(MoveError::Missing)?.clone();
        let count = match count {
            Some(0) => return Err(MoveError::BadSplit),
            Some(n) if n < item.count => Some(n),
            _ => None,
        };

        // Onto a stack of the same kind: top it up, leave the rest.
        if let Some(target) = self.stack_target(catalog, &item, dest) {
            return self.top_up(catalog, from, &item, count, dest.area, target);
        }
        // Moving or turning within one grid.
        if from == dest.area && from.is_grid() && count.is_none() {
            self.grid_mut(from)?
                .move_item(catalog, uid, dest.cell, dest.rotated)?;
            return Ok(());
        }
        let (taken, origin) = self.take(catalog, uids, from, uid, count)?;
        self.put(catalog, taken, dest, origin)
    }

    /// Moves as many of `item` (or `count` of it) as fit from `from` into stack `target` in
    /// `to`.
    fn top_up(
        &mut self,
        catalog: &ItemCatalog,
        from: Area,
        item: &ItemInstance,
        count: Option<u16>,
        to: Area,
        target: ItemUid,
    ) -> Result<(), MoveError> {
        let stack = catalog
            .def_of(item)
            .ok_or_else(|| InventoryError::UnknownItem(item.def.clone()))?
            .stack;
        let room = {
            let target = self.item(to, target).ok_or(MoveError::Missing)?;
            stack.saturating_sub(target.count)
        };
        let moved = count.unwrap_or(item.count).min(room);
        if moved == 0 {
            return Err(InventoryError::StackFull.into());
        }
        if moved == item.count {
            self.remove(from, item.uid)?;
        } else {
            self.item_mut(from, item.uid)
                .ok_or(MoveError::Missing)?
                .count -= moved;
        }
        self.item_mut(to, target).ok_or(MoveError::Missing)?.count += moved;
        Ok(())
    }

    /// Removes item `uid` from `area` whole (not the back).
    fn remove(&mut self, area: Area, uid: ItemUid) -> Result<ItemInstance, MoveError> {
        if self.item(area, uid).is_none() {
            return Err(MoveError::Missing);
        }
        let removed = match area {
            Area::Pockets | Area::Bag | Area::Stash => self.grid_mut(area)?.remove(uid),
            Area::Belt(slot) => self.loadout.take_belt(slot),
            Area::Hands => self.loadout.take_hands(),
            Area::Back => None,
        };
        removed.ok_or(MoveError::Missing)
    }

    /// Takes item `uid` (or `count` of it, as a new stack) out of `from`.
    fn take(
        &mut self,
        catalog: &ItemCatalog,
        uids: &mut ItemUidSource,
        from: Area,
        uid: ItemUid,
        count: Option<u16>,
    ) -> Result<(Taken, Origin), MoveError> {
        let item = self.item(from, uid).ok_or(MoveError::Missing)?.clone();
        let pos = self
            .grid(from)
            .and_then(|grid| grid.get(uid))
            .map_or(UVec2::ZERO, |p| p.pos);
        let origin = Origin { area: from, pos };
        let split = count.filter(|&n| n < item.count);

        if from == Area::Back {
            if split.is_some() {
                return Err(MoveError::BadSplit);
            }
            let bag = self.loadout.take_back().ok_or(MoveError::Missing)?;
            return Ok((Taken::Bag(bag), origin));
        }
        let Some(n) = split else {
            return Ok((Taken::Item(self.remove(from, uid)?), origin));
        };
        if n == 0 || !catalog.def_of(&item).is_some_and(|def| def.is_stackable()) {
            return Err(MoveError::BadSplit);
        }
        let new_uid = self.split_uid(uids);
        let part = if from.is_grid() {
            self.grid_mut(from)?.split_stack(uid, n, new_uid)?
        } else {
            let slot_item = self.item_mut(from, uid).ok_or(MoveError::Missing)?;
            slot_item.count -= n;
            ItemInstance {
                uid: new_uid,
                count: n,
                ..slot_item.clone()
            }
        };
        Ok((Taken::Item(part), origin))
    }

    /// Puts `taken` at `dest`. A slot's previous occupant goes back to `origin`.
    fn put(
        &mut self,
        catalog: &ItemCatalog,
        taken: Taken,
        dest: Dest,
        origin: Origin,
    ) -> Result<(), MoveError> {
        let item = match taken {
            Taken::Bag(bag) => match dest.area {
                Area::Back => {
                    self.loadout
                        .equip_back(bag)
                        .map_err(|rejected| rejected.error)?;
                    return Ok(());
                }
                Area::Belt(_) | Area::Hands => {
                    return Err(InventoryError::NotEquippable(bag.item().def.clone()).into());
                }
                _ => bag.into_item().map_err(|_| InventoryError::BagNotEmpty)?,
            },
            Taken::Item(item) => item,
        };
        let displaced = match dest.area {
            Area::Pockets | Area::Bag | Area::Stash => {
                self.grid_mut(dest.area)?
                    .place(catalog, item, dest.cell, dest.rotated)
                    .map_err(|rejected| rejected.error)?;
                None
            }
            Area::Belt(slot) => self
                .loadout
                .equip_belt(catalog, slot, item)
                .map_err(|rejected| rejected.error)?,
            Area::Hands => self
                .loadout
                .equip_hands(catalog, item)
                .map_err(|rejected| rejected.error)?,
            Area::Back => {
                let bag = Bag::new(catalog, item).map_err(|rejected| rejected.error)?;
                match self
                    .loadout
                    .equip_back(bag)
                    .map_err(|rejected| rejected.error)?
                {
                    Some(old) => Some(old.into_item().map_err(|_| InventoryError::BagNotEmpty)?),
                    None => None,
                }
            }
        };
        match displaced {
            Some(old) => self.restore(catalog, old, origin),
            None => Ok(()),
        }
    }

    /// Puts an item displaced by a swap where the moved item came from: the same slot,
    /// or the same cell of the same grid (else anywhere in that grid).
    fn restore(
        &mut self,
        catalog: &ItemCatalog,
        item: ItemInstance,
        origin: Origin,
    ) -> Result<(), MoveError> {
        match origin.area {
            Area::Pockets | Area::Bag | Area::Stash => {
                let grid = self.grid_mut(origin.area)?;
                let spot = [false, true]
                    .into_iter()
                    .find(|&rotated| grid.fits(catalog, &item, origin.pos, rotated))
                    .map(|rotated| (origin.pos, rotated))
                    .or_else(|| grid.find_space(catalog, &item))
                    .ok_or(MoveError::Inventory(InventoryError::NoSpace))?;
                grid.place(catalog, item, spot.0, spot.1)
                    .map_err(|rejected| rejected.error)?;
            }
            Area::Belt(slot) => {
                self.loadout
                    .equip_belt(catalog, slot, item)
                    .map_err(|rejected| rejected.error)?;
            }
            Area::Hands => {
                self.loadout
                    .equip_hands(catalog, item)
                    .map_err(|rejected| rejected.error)?;
            }
            Area::Back => {
                let bag = Bag::new(catalog, item).map_err(|rejected| rejected.error)?;
                self.loadout
                    .equip_back(bag)
                    .map_err(|rejected| rejected.error)?;
            }
        }
        Ok(())
    }

    fn put_away_hands(
        &mut self,
        catalog: &ItemCatalog,
        preferred: Option<usize>,
    ) -> Result<(), MoveError> {
        let Some(item) = self.loadout.take_hands() else {
            return Ok(());
        };
        let free = preferred
            .filter(|&slot| slot < TOOL_BELT_SLOTS && self.loadout.tool_belt[slot].is_none())
            .or_else(|| (0..TOOL_BELT_SLOTS).find(|&s| self.loadout.tool_belt[s].is_none()));
        if let Some(slot) = free {
            self.loadout
                .equip_belt(catalog, slot, item)
                .map_err(|rejected| rejected.error)?;
            return Ok(());
        }
        match self.loadout.stow(catalog, item) {
            Ok(Stowed::All) => Ok(()),
            Ok(Stowed::Partial(_)) | Err(_) => Err(InventoryError::NoSpace.into()),
        }
    }
}
