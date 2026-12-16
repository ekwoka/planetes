//! The player's loadout: pockets, back slot, tool belt and hands.

use bevy_math::UVec2;
use planetes_items::{ItemCatalog, ItemCategory, ItemInstance, ItemUid};
use serde::{Deserialize, Serialize};

use crate::bag::Bag;
use crate::error::{InventoryError, Rejected};
use crate::grid::{Grid, check_count, stowable_def};

/// Size of the suit pockets grid.
pub const POCKETS_SIZE: UVec2 = UVec2::new(4, 2);

/// Number of tool belt slots.
pub const TOOL_BELT_SLOTS: usize = 3;

/// What a player carries: fixed suit pockets, an optional bag on the back, a tool belt of
/// quick slots, and the item in the hands.
///
/// Physical props being held or pushed are not part of the loadout; they stay in the world.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loadout {
    /// The suit pockets ([`POCKETS_SIZE`]).
    pub pockets: Grid,
    /// The equipped bag, with its contents.
    #[serde(default)]
    pub back: Option<Bag>,
    /// Quick slots for tools and consumables.
    #[serde(default)]
    pub tool_belt: [Option<ItemInstance>; TOOL_BELT_SLOTS],
    /// The equipped tool.
    #[serde(default)]
    pub hands: Option<ItemInstance>,
}

impl Default for Loadout {
    fn default() -> Self {
        Self::new()
    }
}

impl Loadout {
    /// Empty pockets, no bag, nothing equipped.
    pub fn new() -> Self {
        Self {
            pockets: Grid::new(POCKETS_SIZE),
            back: None,
            tool_belt: Default::default(),
            hands: None,
        }
    }

    /// Stows `item` in the pockets and bag.
    ///
    /// 1. Existing stacks of the same kind are topped up, pockets first, then the bag
    ///    ([`Grid::top_up`]); this may stow part of the item.
    /// 2. Whatever is left goes to the first free spot in the **bag first**, then the
    ///    pockets ([`Grid::auto_place`]). Fresh loot fills the bag and the small pockets
    ///    stay free for what you want at hand, and they keep what's in them when you swap
    ///    bags.
    ///
    /// The three outcomes are kept apart so a caller can't mistake a partial stow for a
    /// failed one (and, say, leave the whole stack in the world while part of it is also
    /// in the bag):
    /// - `Ok(`[`Stowed::All`]`)`: all of it is in the loadout.
    /// - `Ok(`[`Stowed::Partial`]`(rest))`: some of it topped up existing stacks and is
    ///   in the loadout now; `rest` is what didn't fit (the remaining count, with the
    ///   original uid). The caller owns `rest`, e.g. leaves it in the world.
    /// - `Err(rejected)`: **nothing changed**; `rejected.item` is the item as given. The
    ///   error says why: a hand-carry item ([`InventoryError::NotStowable`]), an unknown
    ///   def, a bad count, a uid that's already somewhere in the loadout
    ///   ([`InventoryError::DuplicateUid`]), or no space at all
    ///   ([`InventoryError::NoSpace`]).
    pub fn stow(
        &mut self,
        catalog: &ItemCatalog,
        mut item: ItemInstance,
    ) -> Result<Stowed, Rejected> {
        if let Err(error) = stowable_def(catalog, &item) {
            return Err(Rejected::new(item, error));
        }
        if self.uid_elsewhere(item.uid, None) {
            let error = InventoryError::DuplicateUid(item.uid);
            return Err(Rejected::new(item, error));
        }
        let given = item.count;
        self.pockets.top_up(catalog, &mut item);
        if let Some(bag) = &mut self.back {
            bag.grid_mut().top_up(catalog, &mut item);
        }
        if item.count == 0 {
            return Ok(Stowed::All);
        }
        let item = match &mut self.back {
            Some(bag) => match bag.grid_mut().auto_place(catalog, item) {
                Ok(()) => return Ok(Stowed::All),
                Err(rejected) => rejected.item,
            },
            None => item,
        };
        match self.pockets.auto_place(catalog, item) {
            Ok(()) => Ok(Stowed::All),
            Err(rejected) if rejected.item.count < given => Ok(Stowed::Partial(rejected.item)),
            Err(rejected) => Err(rejected),
        }
    }

    /// Equips `bag` on the back, returning the one that was there.
    ///
    /// Rejects (handing the bag back, nothing changed) a bag whose item or contents share
    /// a uid with anything else carried (hands, tool belt, pockets), or with each other.
    /// The bag being replaced doesn't count: it comes back out.
    pub fn equip_back(&mut self, bag: Bag) -> Result<Option<Bag>, Rejected<Bag>> {
        let bag_uid = bag.item().uid;
        let duplicate = bag
            .grid()
            .items()
            .map(|i| i.uid)
            .find(|&uid| uid == bag_uid)
            .or_else(|| {
                bag.items()
                    .map(|i| i.uid)
                    .find(|&uid| self.uid_elsewhere(uid, Some(Slot::Back)))
            });
        if let Some(uid) = duplicate {
            return Err(Rejected::new(bag, InventoryError::DuplicateUid(uid)));
        }
        Ok(self.back.replace(bag))
    }

    /// Takes the bag off the back.
    pub fn take_back(&mut self) -> Option<Bag> {
        self.back.take()
    }

    /// Puts tool `item` in the hands, returning what was there. Only defs with tool params
    /// can be equipped.
    pub fn equip_hands(
        &mut self,
        catalog: &ItemCatalog,
        item: ItemInstance,
    ) -> Result<Option<ItemInstance>, Rejected> {
        if let Err(error) = check_equippable(catalog, &item, |c| c == ItemCategory::Tool) {
            return Err(Rejected::new(item, error));
        }
        if self.uid_elsewhere(item.uid, Some(Slot::Hands)) {
            let error = InventoryError::DuplicateUid(item.uid);
            return Err(Rejected::new(item, error));
        }
        Ok(self.hands.replace(item))
    }

    /// Empties the hands.
    pub fn take_hands(&mut self) -> Option<ItemInstance> {
        self.hands.take()
    }

    /// Puts a tool or consumable in tool belt slot `slot`, returning what was there.
    pub fn equip_belt(
        &mut self,
        catalog: &ItemCatalog,
        slot: usize,
        item: ItemInstance,
    ) -> Result<Option<ItemInstance>, Rejected> {
        if slot >= TOOL_BELT_SLOTS {
            return Err(Rejected::new(item, InventoryError::BadSlot(slot)));
        }
        if let Err(error) = check_equippable(catalog, &item, |c| {
            matches!(c, ItemCategory::Tool | ItemCategory::Consumable)
        }) {
            return Err(Rejected::new(item, error));
        }
        if self.uid_elsewhere(item.uid, Some(Slot::Belt(slot))) {
            let error = InventoryError::DuplicateUid(item.uid);
            return Err(Rejected::new(item, error));
        }
        Ok(self.tool_belt[slot].replace(item))
    }

    /// Empties tool belt slot `slot`.
    pub fn take_belt(&mut self, slot: usize) -> Option<ItemInstance> {
        self.tool_belt.get_mut(slot).and_then(Option::take)
    }

    /// Every item carried: hands, tool belt, pockets, then the bag and its contents.
    pub fn items(&self) -> impl Iterator<Item = &ItemInstance> {
        self.hands
            .iter()
            .chain(self.tool_belt.iter().flatten())
            .chain(self.pockets.items())
            .chain(self.back.iter().flat_map(Bag::items))
    }

    /// Whether item `uid` is anywhere in the loadout.
    pub fn contains(&self, uid: ItemUid) -> bool {
        self.items().any(|i| i.uid == uid)
    }

    /// Whether `uid` is anywhere in the loadout other than slot `except` (`None`: anywhere
    /// at all).
    fn uid_elsewhere(&self, uid: ItemUid, except: Option<Slot>) -> bool {
        let skip = |slot| except == Some(slot);
        let in_hands = !skip(Slot::Hands) && self.hands.as_ref().is_some_and(|i| i.uid == uid);
        let in_belt = self
            .tool_belt
            .iter()
            .enumerate()
            .any(|(s, i)| !skip(Slot::Belt(s)) && i.as_ref().is_some_and(|i| i.uid == uid));
        let in_back = !skip(Slot::Back)
            && self
                .back
                .as_ref()
                .is_some_and(|b| b.items().any(|i| i.uid == uid));
        in_hands || in_belt || in_back || self.pockets.contains(uid)
    }

    /// Total mass carried, bag and contents included, in kilograms. Drives encumbrance.
    pub fn total_mass(&self, catalog: &ItemCatalog) -> f32 {
        self.items().map(|i| catalog.mass_of(i)).sum()
    }

    /// Total base value carried, in credits.
    pub fn total_value(&self, catalog: &ItemCatalog) -> u64 {
        self.items().map(|i| catalog.value_of(i)).sum()
    }

    /// Empties the whole loadout (for banking or a death wipe): hands, tool belt, pockets,
    /// the bag's contents, then the (now empty) bag item itself.
    pub fn take_all(&mut self) -> Vec<ItemInstance> {
        let mut out: Vec<ItemInstance> = self.hands.take().into_iter().collect();
        out.extend(self.tool_belt.iter_mut().filter_map(Option::take));
        out.extend(self.pockets.take_all());
        if let Some(bag) = self.back.take() {
            let (item, contents) = bag.into_parts();
            out.extend(contents);
            out.push(item);
        }
        out
    }
}

/// What [`Loadout::stow`] did with an item it took (fully or in part).
#[must_use = "a partial stow hands back the rest, which the caller must keep"]
#[derive(Clone, Debug, PartialEq)]
pub enum Stowed {
    /// All of it is in the loadout.
    All,
    /// Part of it topped up existing stacks; this is the rest, which didn't fit (the
    /// remaining count, with the original uid).
    Partial(ItemInstance),
}

impl Stowed {
    /// The part that didn't fit, if any.
    pub fn rest(self) -> Option<ItemInstance> {
        match self {
            Self::All => None,
            Self::Partial(rest) => Some(rest),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Hands,
    Belt(usize),
    Back,
}

fn check_equippable(
    catalog: &ItemCatalog,
    item: &ItemInstance,
    allowed: impl Fn(ItemCategory) -> bool,
) -> Result<(), InventoryError> {
    let def = catalog
        .def_of(item)
        .ok_or_else(|| InventoryError::UnknownItem(item.def.clone()))?;
    if !allowed(def.category) {
        return Err(InventoryError::NotEquippable(def.id.clone()));
    }
    check_count(def, item)
}
