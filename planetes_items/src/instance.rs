//! Item instances: one concrete stack of a def, wherever it is.

use serde::{Deserialize, Serialize};

use crate::catalog::ItemDef;
use crate::id::{ItemId, ItemUid};

/// The per-instance state of an item, beyond its def and count.
///
/// Deliberately small: one optional field per kind of state rather than per-tool structs,
/// so any item can carry any of it, and new fields (`#[serde(default)]`) keep old saves
/// loading. The default (everything `None`) is what stackable items have.
///
/// A bag's contents are *not* here. Only an empty bag can be placed in a grid, so a bag in
/// a grid (or a stack of loot) never has contents; the one bag that does is the equipped
/// one, which `planetes_inventory` keeps as its `Bag` (the instance plus its grid). That
/// keeps `ItemInstance` a plain, non-recursive value with no dependency on the inventory
/// crate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemState {
    /// Charge, fuel or uses left: a tool's charge (from [`ToolParams::max_charge`]), or a
    /// multi-use consumable's charges left. `None` for items that don't track it.
    ///
    /// [`ToolParams::max_charge`]: crate::ToolParams::max_charge
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charge: Option<f32>,
    /// A **loaner**: lent to the player for one run (a game's free starting kit, say) and
    /// not theirs to keep or sell. The flag only marks the item; what it means is up to
    /// the game. Since it is part of the state, a loaner never stacks with an owned item
    /// of the same def ([`ItemInstance::same_kind`]), so it can't hide inside an owned
    /// stack (or absorb one).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub loaner: bool,
}

impl ItemState {
    /// Whether this is the default (empty) state.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// One stack of an item: `count` items of def `def`, sharing one `uid` and `state`.
///
/// The same value moves between the world (as a prop), grids, the hands and the stash; the
/// `uid` stays the same throughout (splitting a stack gives the split-off part a new one).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemInstance {
    pub uid: ItemUid,
    /// The [`ItemDef::id`] this is an instance of.
    pub def: ItemId,
    /// Items in this stack, from 1 to the def's [`stack`](ItemDef::stack).
    pub count: u16,
    #[serde(default, skip_serializing_if = "ItemState::is_default")]
    pub state: ItemState,
}

impl ItemInstance {
    /// A fresh instance of `def`. Same as [`ItemDef::instance`].
    pub fn new(def: &ItemDef, uid: ItemUid, count: u16) -> Self {
        def.instance(uid, count)
    }

    /// Whether `other` could merge into the same stack as this: same def and same state.
    /// (Whether the def stacks at all, and how far, is [`ItemDef::stack`].)
    pub fn same_kind(&self, other: &ItemInstance) -> bool {
        self.def == other.def && self.state == other.state
    }
}
