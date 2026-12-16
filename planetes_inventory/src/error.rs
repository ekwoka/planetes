//! Why an inventory operation failed.

use std::fmt;

use planetes_items::{ItemId, ItemInstance, ItemUid};

/// Why an inventory operation failed. Operations that take an item by value return it
/// back with the reason, as a [`Rejected`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InventoryError {
    /// The catalog has no def with this id.
    UnknownItem(ItemId),
    /// The def has no `size`: it's carried by hand and never goes in a grid.
    NotStowable(ItemId),
    /// The item's `count` is 0.
    ZeroCount,
    /// The item's `count` is more than its def's `stack`.
    OverStack { count: u16, max: u16 },
    /// An item with this uid is already in the grid (or slot).
    DuplicateUid(ItemUid),
    /// The footprint would stick out of the grid.
    OutOfBounds,
    /// The footprint would overlap this placed item.
    Overlaps(ItemUid),
    /// No item with this uid is here.
    NotFound(ItemUid),
    /// The def doesn't stack (`stack` is 1).
    NotStackable(ItemId),
    /// The two stacks are of different defs or in different states.
    Mismatch,
    /// Tried to merge a stack into itself.
    SameStack,
    /// The target stack is already full.
    StackFull,
    /// A split must leave at least one item on each side: `count` must be in
    /// `1..have`.
    BadSplit { count: u16, have: u16 },
    /// There is no free spot (nor stack to top up) for the item.
    NoSpace,
    /// A bag that holds items can't go in another grid; empty it first.
    BagNotEmpty,
    /// The def has no `container` grid, so it can't be equipped as a bag.
    NotABag(ItemId),
    /// The def can't go in this slot (hands take tools; the tool belt takes tools and
    /// consumables).
    NotEquippable(ItemId),
    /// There is no tool belt slot with this index.
    BadSlot(usize),
}

impl fmt::Display for InventoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownItem(id) => write!(f, "unknown item {:?}", id.as_str()),
            Self::NotStowable(id) => {
                write!(
                    f,
                    "{:?} is carried by hand and can't be stowed",
                    id.as_str()
                )
            }
            Self::ZeroCount => write!(f, "item count is 0"),
            Self::OverStack { count, max } => {
                write!(f, "count {count} is over the stack limit of {max}")
            }
            Self::DuplicateUid(uid) => write!(f, "item {uid} is already here"),
            Self::OutOfBounds => write!(f, "doesn't fit inside the grid there"),
            Self::Overlaps(uid) => write!(f, "overlaps item {uid}"),
            Self::NotFound(uid) => write!(f, "item {uid} is not here"),
            Self::NotStackable(id) => write!(f, "{:?} doesn't stack", id.as_str()),
            Self::Mismatch => write!(f, "the stacks hold different items"),
            Self::SameStack => write!(f, "can't merge a stack into itself"),
            Self::StackFull => write!(f, "the stack is full"),
            Self::BadSplit { count, have } => {
                write!(f, "can't split {count} off a stack of {have}")
            }
            Self::NoSpace => write!(f, "no space"),
            Self::BagNotEmpty => write!(f, "the bag holds items; empty it first"),
            Self::NotABag(id) => write!(f, "{:?} is not a bag", id.as_str()),
            Self::NotEquippable(id) => {
                write!(f, "{:?} can't be equipped in that slot", id.as_str())
            }
            Self::BadSlot(slot) => write!(f, "there is no slot {slot}"),
        }
    }
}

impl std::error::Error for InventoryError {}

/// An item an operation didn't take, handed back with the reason. `T` is an
/// [`ItemInstance`] or a [`Bag`](crate::Bag).
#[derive(Clone, Debug, PartialEq)]
pub struct Rejected<T = ItemInstance> {
    pub item: T,
    pub error: InventoryError,
}

impl<T> Rejected<T> {
    pub fn new(item: T, error: InventoryError) -> Self {
        Self { item, error }
    }
}

impl<T> fmt::Display for Rejected<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(f)
    }
}

impl<T: fmt::Debug> std::error::Error for Rejected<T> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}
