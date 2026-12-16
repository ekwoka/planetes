//! What the player carries during a run: [`PlayerLoadout`], and what every deploy starts
//! with ([`deploy_loadout`]: the hub's chosen items plus the free kit, [`basic_kit`]).
//!
//! The loadout is a plain [`planetes_inventory::Loadout`] (pure data: pockets, the bag on
//! the back, the tool belt and the hands) wrapped as a component on the player, so the
//! inventory rules stay in the pure crate and this module only decides what goes in it.
//! It is the **single source of truth** for what the player carries, the tool in the hands
//! included: `planetes_equipment::Equipped` only mirrors `hands` (see
//! [`inventory::equip`](crate::inventory::equip)), so banking and the death wipe, which read
//! this component, always see the right items and charges.
//!
//! # The basic kit
//!
//! Every deploy hands out the same free kit (see `PLAN.md`, open question 3): a
//! [`KIT_SCANNER`] on the first tool belt slot and one [`KIT_OXYGEN`] canister in the
//! pockets. The cutter and bags have to be found, or brought from the stash through the
//! hub's deploy loadout, which the kit is added to. Whatever the player carried before is
//! gone by then: everything carried is either banked at extraction or lost on death, so a
//! new run never starts with leftovers.
//!
//! The scanner goes on the belt rather than in the hands: an equipped tool blocks pulling
//! props (the "hands rule" in `planetes_equipment`), and the player should start with free
//! hands.
//!
//! ## The kit is a loaner
//!
//! The kit is created from nothing every deploy, so if it were banked on extraction like
//! loot it would be a free item and credit source (a scanner a run, sold for 120 cr). So
//! every kit item is marked a **loaner** (`ItemState::loaner`, see [`loaner`]): it works
//! like any other item during the run, but it is the ship's, not the player's. When the
//! run ends, [`Profile::finish_run`] sets loaners aside before banking (or losing)
//! anything: the results list them as **returned to ship**, out of the banked and lost
//! totals, and they never reach the stash, bulk, the sell list or a later loadout. As a
//! safety net for older saves, the market module also **reclaims** any loaner it finds in
//! the profile ([`Profile::reclaim_loaners`]). Loaners never stack with owned items, so a
//! kit canister can't hide in (or swallow) a stack of found ones. The kit is "you always
//! start with a scanner and one canister", never "a scanner and a canister more each run".
//! Dev builds' F1–F3 tools (see [`tools`](crate::tools)) are loaners too.
//!
//! [`Profile::finish_run`]: crate::profile::Profile::finish_run
//! [`Profile::reclaim_loaners`]: crate::profile::Profile::reclaim_loaners
//!
//! Kit uids come from an [`ItemUidSource`] seeded with the run seed salted by
//! [`KIT_UID_SALT`] and the profile's per-run salt: a different stream from the station's
//! loot (which salts the same seed its own way), and a new one for every run even when a
//! seed repeats (see "Uids" in [`profile`](crate::profile)).

use bevy::prelude::*;
use planetes_inventory::{Loadout, Stowed, TOOL_BELT_SLOTS};
use planetes_items::{ItemCatalog, ItemInstance, ItemUid, ItemUidSource};

/// The player's loadout during a run. See the [module docs](self).
#[derive(Component, Clone, Debug, Default, PartialEq, Deref, DerefMut)]
pub struct PlayerLoadout(pub Loadout);

/// Item id of the kit's scanner.
pub const KIT_SCANNER: &str = "scanner";
/// Item id of the kit's oxygen canister.
pub const KIT_OXYGEN: &str = "o2_canister";
/// Tool belt slot the kit's scanner goes in.
pub const KIT_SCANNER_SLOT: usize = 0;
/// Mixed into the run seed to seed the kit's [`ItemUidSource`].
pub const KIT_UID_SALT: u64 = 0xD3_C0DE_0000_0B17;

/// `item` marked a loaner: lent for one run, reclaimed on extraction, never sold. See "The
/// kit is a loaner" in the [module docs](self).
pub fn loaner(mut item: ItemInstance) -> ItemInstance {
    item.state.loaner = true;
    item
}

/// The free kit for the run with seed `run_seed`: see the [module docs](self).
///
/// An item the catalog doesn't have (or rejects) is left out with a warning rather than
/// failing the deploy: the run is still playable without it. Same as
/// [`deploy_loadout`] with no run salt and nothing chosen.
pub fn basic_kit(catalog: &ItemCatalog, run_seed: u64) -> Loadout {
    deploy_loadout(catalog, run_seed, 0, Loadout::new(), |_| false)
}

/// The loadout a run starts with: the `chosen` items (the hub's deploy loadout, as the
/// player arranged it) plus the free kit.
///
/// The chosen items keep their places; the kit fits in around them: the scanner on
/// [`KIT_SCANNER_SLOT`] if it is free, else the first free belt slot, else stowed; the
/// canister stowed (in a stack of its own: kit items are [loaners](loaner), which never
/// stack with the player's own). A kit item with
/// no room left is skipped with a warning: it is free, and the player chose to fill the
/// space.
///
/// Kit uids come from `run_seed ^ KIT_UID_SALT ^ run_salt`. `run_salt` comes from the
/// profile's uid stream, so a repeated seed still gives new uids (see "Uids" in
/// [`profile`](crate::profile)). As a last guard a kit uid is redrawn while it is already
/// in the loadout or `taken` (the rest of the profile) says it is in use, so the
/// loadout's duplicate-uid rejection can't drop a kit item.
pub fn deploy_loadout(
    catalog: &ItemCatalog,
    run_seed: u64,
    run_salt: u64,
    chosen: Loadout,
    taken: impl Fn(ItemUid) -> bool,
) -> Loadout {
    let mut uids = ItemUidSource::new(run_seed ^ KIT_UID_SALT ^ run_salt);
    let mut loadout = chosen;
    let mut next_uid = |loadout: &Loadout| loop {
        let uid = uids.next_uid();
        if !loadout.contains(uid) && !taken(uid) {
            break uid;
        }
    };

    let uid = next_uid(&loadout);
    match catalog.instance(KIT_SCANNER, uid, 1).map(loaner) {
        Some(scanner) => {
            let slot = (KIT_SCANNER_SLOT..TOOL_BELT_SLOTS)
                .chain(0..KIT_SCANNER_SLOT)
                .find(|&slot| loadout.tool_belt[slot].is_none());
            let placed = match slot {
                Some(slot) => loadout
                    .equip_belt(catalog, slot, scanner)
                    .map(|_| ())
                    .map_err(|rejected| rejected.error),
                None => loadout
                    .stow(catalog, scanner)
                    .map(|_| ())
                    .map_err(|rejected| rejected.error),
            };
            if let Err(error) = placed {
                warn!("Kit: no room for the scanner ({error})");
            }
        }
        None => warn!("Kit: no \"{KIT_SCANNER}\" in the item catalog"),
    }

    let uid = next_uid(&loadout);
    match catalog.instance(KIT_OXYGEN, uid, 1).map(loaner) {
        Some(canister) => match loadout.stow(catalog, canister) {
            Ok(Stowed::All) => {}
            // A single canister can't be split, but don't lose the rest silently either.
            Ok(Stowed::Partial(rest)) => warn!("Kit: {} canister(s) didn't fit", rest.count),
            Err(rejected) => warn!("Kit: no room for the O2 canister ({})", rejected.error),
        },
        None => warn!("Kit: no \"{KIT_OXYGEN}\" in the item catalog"),
    }

    loadout
}
