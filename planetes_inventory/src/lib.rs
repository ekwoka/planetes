//! Grid inventories over [`planetes_items`]: rotatable item footprints, stacks, bags, a
//! player [`Loadout`] and the hub [`Stash`].
//!
//! The crate is pure (no `bevy_ecs`, no UI, no physical props) and deterministic: every
//! operation depends only on its inputs, so the same moves always give the same grids.
//!
//! ```
//! use bevy_math::UVec2;
//! use planetes_inventory::{Bag, Grid, InventoryError, Loadout, Stowed};
//! use planetes_items::{ItemCatalog, ItemUidSource};
//!
//! let catalog = ItemCatalog::default_catalog();
//! let mut uids = ItemUidSource::new(1);
//!
//! let mut loadout = Loadout::new();
//! let backpack = catalog.instance("backpack", uids.next_uid(), 1).unwrap();
//! loadout.equip_back(Bag::new(&catalog, backpack).unwrap()).unwrap();
//!
//! let wire = catalog.instance("copper_wire", uids.next_uid(), 4).unwrap();
//! assert_eq!(loadout.stow(&catalog, wire).unwrap(), Stowed::All);
//! assert_eq!(loadout.total_mass(&catalog), 2.0 + 4.0 * 0.5);
//!
//! // A server rack has no size: it is carried by hand.
//! let rack = catalog.instance("server_rack", uids.next_uid(), 1).unwrap();
//! let rejected = loadout.stow(&catalog, rack).unwrap_err();
//! assert_eq!(rejected.error, InventoryError::NotStowable("server_rack".into()));
//! ```
//!
//! # Grids
//!
//! A [`Grid`] holds [`Placement`]s: an item stack, its top-left cell and whether it is
//! turned a quarter. Footprints (`ItemDef::size`) and stack limits come from the
//! [`ItemCatalog`](planetes_items::ItemCatalog), so operations that need them take it.
//! [`Grid::place`] / [`Grid::check`] enforce bounds, overlap, stack limits and unique uids;
//! [`Grid::auto_place`] tops up existing stacks and then takes the first free spot,
//! scanning rows top to bottom, unrotated before rotated. Operations that take an item by
//! value hand it back in a [`Rejected`] on failure, with an [`InventoryError`].
//!
//! # Bags
//!
//! A bag's contents live in a [`Bag`] (the container item plus its grid), not in the
//! `ItemInstance`. An instance of a container def is always an empty bag, so it can go in
//! any grid like any item; a `Bag` holding items can't be placed until it is emptied
//! ([`Grid::place_bag`] rejects it with [`InventoryError::BagNotEmpty`]). That is the "no
//! nested bags" rule, enforced by the types, and it keeps
//! [`ItemInstance`](planetes_items::ItemInstance) free of a dependency on this crate.
//!
//! # Loadout and stash
//!
//! A [`Loadout`] has suit pockets ([`POCKETS_SIZE`], 4x2), an optional [`Bag`] on the back,
//! a tool belt of [`TOOL_BELT_SLOTS`] and the hands. [`Loadout::stow`] tops up stacks
//! (pockets, then bag) and places the rest bag first, then pockets. It reports
//! [`Stowed::All`] or [`Stowed::Partial`] (some topped up stacks, the rest handed back);
//! an `Err` always means nothing changed. A uid is never in the loadout twice:
//! `stow`, [`Loadout::equip_back`] and the slot setters reject duplicates.
//! [`Loadout::take_all`] empties it for banking or a death wipe.
//!
//! A [`Stash`] is a [`STASH_SIZE`] (10x20) grid with [`Stash::bank`], which auto-places a
//! batch of items (largest first) and returns the overflow.
//!
//! # Bevy
//!
//! No `bevy` feature: everything here is plain serde data. A Bevy crate that wants these
//! as components wraps them (e.g. `#[derive(Component)] struct PlayerLoadout(Loadout)`);
//! deriving `Reflect` would also need it on `ItemInstance` and isn't worth it yet.

mod bag;
mod error;
mod grid;
mod loadout;
mod stash;
#[cfg(test)]
mod tests;

pub use bag::Bag;
pub use error::{InventoryError, Rejected};
pub use grid::{Grid, Placement};
pub use loadout::{Loadout, POCKETS_SIZE, Stowed, TOOL_BELT_SLOTS};
pub use stash::{STASH_SIZE, Stash};
