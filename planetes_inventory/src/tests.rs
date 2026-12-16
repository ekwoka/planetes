use bevy_math::UVec2;
use planetes_items::{ItemCatalog, ItemInstance, ItemUid, ItemUidSource};

use crate::*;

struct Fixture {
    catalog: ItemCatalog,
    uids: std::cell::Cell<ItemUidSource>,
}

impl Fixture {
    fn new() -> Self {
        Self {
            catalog: ItemCatalog::default_catalog(),
            uids: std::cell::Cell::new(ItemUidSource::new(1234)),
        }
    }

    fn uid(&self) -> ItemUid {
        let mut uids = self.uids.get();
        let uid = uids.next_uid();
        self.uids.set(uids);
        uid
    }

    fn item(&self, id: &str, count: u16) -> ItemInstance {
        self.catalog
            .instance(id, self.uid(), count)
            .unwrap_or_else(|| panic!("no item {id}"))
    }

    fn bag(&self, id: &str) -> Bag {
        let item = self.item(id, 1);
        Bag::new(&self.catalog, item).unwrap()
    }
}

fn v(x: u32, y: u32) -> UVec2 {
    UVec2::new(x, y)
}

// ---------------------------------------------------------------- Placement

#[test]
fn place_checks_bounds_and_overlap() {
    let f = Fixture::new();
    let mut grid = Grid::new(v(4, 2));
    let cutter = f.item("cutter", 1); // 3x1
    let cutter_uid = cutter.uid;
    grid.place(&f.catalog, cutter, v(0, 0), false).unwrap();

    // Sticks out to the right / bottom.
    let sheet = f.item("polymer_sheet", 1); // 2x1
    assert_eq!(
        grid.check(&f.catalog, &sheet, v(3, 0), false),
        Err(InventoryError::OutOfBounds)
    );
    assert_eq!(
        grid.check(&f.catalog, &sheet, v(0, 2), false),
        Err(InventoryError::OutOfBounds)
    );
    assert_eq!(
        grid.check(&f.catalog, &sheet, v(u32::MAX, 0), false),
        Err(InventoryError::OutOfBounds)
    );
    // Overlaps the cutter.
    assert_eq!(
        grid.check(&f.catalog, &sheet, v(2, 0), false),
        Err(InventoryError::Overlaps(cutter_uid))
    );
    // Free spot right of it, rotated: (1x2) at x=3 fits; unrotated at row 1 fits too.
    assert!(grid.fits(&f.catalog, &sheet, v(0, 1), false));
    assert!(!grid.fits(&f.catalog, &sheet, v(3, 0), false));
    assert!(grid.fits(&f.catalog, &sheet, v(3, 0), true));

    // A rejected item comes back intact.
    let rejected = grid
        .place(&f.catalog, sheet.clone(), v(2, 0), false)
        .unwrap_err();
    assert_eq!(rejected.item, sheet);
    assert_eq!(rejected.error, InventoryError::Overlaps(cutter_uid));

    grid.place(&f.catalog, sheet.clone(), v(3, 0), true)
        .unwrap();
    assert_eq!(grid.at(&f.catalog, v(3, 1)).unwrap().item.uid, sheet.uid);
    assert_eq!(grid.at(&f.catalog, v(1, 0)).unwrap().item.uid, cutter_uid);
    assert!(grid.at(&f.catalog, v(0, 1)).is_none());
    assert_eq!(grid.len(), 2);
}

#[test]
fn place_checks_item_rules() {
    let f = Fixture::new();
    let mut grid = Grid::new(v(10, 10));
    let rack = f.item("server_rack", 1);
    assert_eq!(
        grid.check(&f.catalog, &rack, v(0, 0), false),
        Err(InventoryError::NotStowable("server_rack".into()))
    );
    let mut scrap = f.item("scrap_metal", 11);
    assert_eq!(
        grid.check(&f.catalog, &scrap, v(0, 0), false),
        Err(InventoryError::OverStack { count: 11, max: 10 })
    );
    scrap.count = 0;
    assert_eq!(
        grid.check(&f.catalog, &scrap, v(0, 0), false),
        Err(InventoryError::ZeroCount)
    );
    let mut unknown = f.item("scrap_metal", 1);
    unknown.def = "nope".into();
    assert_eq!(
        grid.check(&f.catalog, &unknown, v(0, 0), false),
        Err(InventoryError::UnknownItem("nope".into()))
    );
    let wire = f.item("copper_wire", 1);
    grid.place(&f.catalog, wire.clone(), v(0, 0), false)
        .unwrap();
    assert_eq!(
        grid.check(&f.catalog, &wire, v(5, 5), false),
        Err(InventoryError::DuplicateUid(wire.uid))
    );
}

#[test]
fn move_and_remove() {
    let f = Fixture::new();
    let mut grid = Grid::new(v(4, 2));
    let cutter = f.item("cutter", 1);
    let uid = cutter.uid;
    grid.place(&f.catalog, cutter, v(0, 0), false).unwrap();
    // Moving onto its own old cells is fine.
    grid.move_item(&f.catalog, uid, v(1, 0), false).unwrap();
    assert_eq!(grid.get(uid).unwrap().pos, v(1, 0));
    // Rotated, a 3-tall cutter doesn't fit a 2-tall grid.
    assert_eq!(
        grid.move_item(&f.catalog, uid, v(0, 0), true),
        Err(InventoryError::OutOfBounds)
    );
    // Failure changes nothing.
    assert_eq!(grid.get(uid).unwrap().pos, v(1, 0));
    assert!(!grid.get(uid).unwrap().rotated);

    let wire = f.item("copper_wire", 1);
    let wire_uid = wire.uid;
    grid.place(&f.catalog, wire, v(0, 1), false).unwrap();
    assert_eq!(
        grid.move_item(&f.catalog, wire_uid, v(2, 0), false),
        Err(InventoryError::Overlaps(uid))
    );
    assert_eq!(
        grid.move_item(&f.catalog, ItemUid(1), v(0, 0), false),
        Err(InventoryError::NotFound(ItemUid(1)))
    );

    assert_eq!(grid.remove(uid).unwrap().def, "cutter");
    assert!(grid.remove(uid).is_none());
    grid.move_item(&f.catalog, wire_uid, v(3, 0), false)
        .unwrap();
}

#[test]
fn rotation_swaps_footprint() {
    let f = Fixture::new();
    let mut grid = Grid::new(v(2, 3));
    let toolbox = f.item("toolbox", 1); // 3x2
    // Only fits rotated (2x3).
    assert!(!grid.fits(&f.catalog, &toolbox, v(0, 0), false));
    assert!(grid.fits(&f.catalog, &toolbox, v(0, 0), true));
    grid.auto_place(&f.catalog, toolbox.clone()).unwrap();
    let p = grid.get(toolbox.uid).unwrap();
    assert!(p.rotated);
    assert_eq!(p.footprint(&f.catalog), v(2, 3));
}

// ---------------------------------------------------------------- Auto-place

#[test]
fn auto_place_first_fit_row_major() {
    let f = Fixture::new();
    let mut grid = Grid::new(v(4, 3));
    let a = f.item("black_box", 1); // 2x2
    let b = f.item("black_box", 1);
    let c = f.item("cutter", 1); // 3x1
    let d = f.item("servo", 1); // 1x2
    for item in [&a, &b, &c] {
        grid.auto_place(&f.catalog, item.clone()).unwrap();
    }
    let rejected = grid.auto_place(&f.catalog, d.clone()).unwrap_err();
    assert_eq!(rejected.error, InventoryError::NoSpace);
    assert_eq!(grid.get(a.uid).unwrap().pos, v(0, 0));
    assert_eq!(grid.get(b.uid).unwrap().pos, v(2, 0));
    assert_eq!(grid.get(c.uid).unwrap().pos, v(0, 2));
    // Unrotated (1x2) fits nowhere (only (3, 2) is free); rotated (2x1) doesn't either.
    assert!(grid.get(d.uid).is_none());
}

#[test]
fn auto_place_prefers_unrotated_then_rotates() {
    let f = Fixture::new();
    let mut grid = Grid::new(v(3, 3));
    let blocker = f.item("cutter", 1); // 3x1, fill rows 0 and 1
    grid.place(&f.catalog, blocker, v(0, 0), false).unwrap();
    let blocker = f.item("cutter", 1);
    grid.place(&f.catalog, blocker, v(0, 1), false).unwrap();
    // A 1x2 servo fits nowhere unrotated (only row 2 is free), so it lies down.
    let servo = f.item("servo", 1);
    grid.auto_place(&f.catalog, servo.clone()).unwrap();
    let p = grid.get(servo.uid).unwrap();
    assert_eq!((p.pos, p.rotated), (v(0, 2), true));
}

#[test]
fn auto_place_is_deterministic() {
    let fill = || {
        let f = Fixture::new();
        let mut grid = Grid::new(v(6, 5));
        let ids = [
            "scrap_metal",
            "polymer_sheet",
            "toolbox",
            "servo",
            "black_box",
            "scrap_metal",
            "cutter",
            "book",
            "o2_canister",
            "toaster",
        ];
        let mut rejected = Vec::new();
        for (i, id) in ids.iter().cycle().take(25).enumerate() {
            let count = if *id == "scrap_metal" { 7 } else { 1 };
            let item = f.item(id, count);
            if let Err(r) = grid.auto_place(&f.catalog, item) {
                rejected.push((i, r.item.uid));
            }
        }
        (grid, rejected)
    };
    let (a, ra) = fill();
    let (b, rb) = fill();
    assert_eq!(a, b);
    assert_eq!(ra, rb);
    assert!(!ra.is_empty());
    // Never overlapping, never out of bounds.
    let catalog = ItemCatalog::default_catalog();
    for y in 0..5 {
        for x in 0..6 {
            let covering = a.iter().filter(|p| p.covers(&catalog, v(x, y))).count();
            assert!(covering <= 1, "cell ({x}, {y}) covered {covering} times");
        }
    }
    for p in a.iter() {
        assert!((p.pos + p.footprint(&catalog)).cmple(a.size()).all());
    }
}

#[test]
fn auto_place_merges_stacks_first_and_is_atomic() {
    let f = Fixture::new();
    let mut grid = Grid::new(v(2, 1));
    let first = f.item("scrap_metal", 8);
    let first_uid = first.uid;
    grid.auto_place(&f.catalog, first).unwrap();
    // 5 more: 2 top up the first stack, 3 start a new one.
    let second = f.item("scrap_metal", 5);
    let second_uid = second.uid;
    grid.auto_place(&f.catalog, second).unwrap();
    assert_eq!(grid.get(first_uid).unwrap().item.count, 10);
    assert_eq!(grid.get(second_uid).unwrap().item.count, 3);
    assert_eq!(grid.get(second_uid).unwrap().pos, v(1, 0));

    // 4 more: 7 fit by merging, so it all merges and the uid is gone.
    let third = f.item("scrap_metal", 4);
    let third_uid = third.uid;
    grid.auto_place(&f.catalog, third).unwrap();
    assert_eq!(grid.get(second_uid).unwrap().item.count, 7);
    assert!(!grid.contains(third_uid));

    // 5 more: 3 could merge but the other 2 have nowhere to go: nothing changes.
    let before = grid.clone();
    let fourth = f.item("scrap_metal", 5);
    let rejected = grid.auto_place(&f.catalog, fourth.clone()).unwrap_err();
    assert_eq!(rejected.error, InventoryError::NoSpace);
    assert_eq!(rejected.item, fourth);
    assert_eq!(grid, before);

    // Charged tools never merge, even with the same def.
    let mut grid = Grid::new(v(1, 1));
    grid.auto_place(&f.catalog, f.item("patch_kit", 1)).unwrap();
    assert_eq!(
        grid.auto_place(&f.catalog, f.item("patch_kit", 1))
            .unwrap_err()
            .error,
        InventoryError::NoSpace
    );
}

// ---------------------------------------------------------------- Stacks

#[test]
fn merge_and_split_stacks() {
    let f = Fixture::new();
    let mut grid = Grid::new(v(4, 2));
    let a = f.item("copper_wire", 6);
    let b = f.item("copper_wire", 7);
    let (a_uid, b_uid) = (a.uid, b.uid);
    grid.place(&f.catalog, a, v(0, 0), false).unwrap();
    grid.place(&f.catalog, b, v(1, 0), false).unwrap();

    // Only 4 fit into a (stack 10).
    assert_eq!(grid.merge_stack(&f.catalog, b_uid, a_uid), Ok(4));
    assert_eq!(grid.get(a_uid).unwrap().item.count, 10);
    assert_eq!(grid.get(b_uid).unwrap().item.count, 3);
    assert_eq!(
        grid.merge_stack(&f.catalog, b_uid, a_uid),
        Err(InventoryError::StackFull)
    );
    assert_eq!(grid.merge_stack(&f.catalog, a_uid, b_uid), Ok(7));
    assert_eq!(grid.get(a_uid).unwrap().item.count, 3);
    assert_eq!(grid.get(b_uid).unwrap().item.count, 10);
    // Merging everything removes the source stack.
    let c = f.item("copper_wire", 2);
    let c_uid = c.uid;
    grid.place(&f.catalog, c, v(2, 0), false).unwrap();
    assert_eq!(grid.merge_stack(&f.catalog, c_uid, a_uid), Ok(2));
    assert!(!grid.contains(c_uid));
    assert_eq!(grid.get(a_uid).unwrap().item.count, 5);
    assert_eq!(
        grid.merge_stack(&f.catalog, b_uid, b_uid),
        Err(InventoryError::SameStack)
    );

    // Split 4 off, place them.
    let new_uid = f.uid();
    let split = grid.split_stack(b_uid, 4, new_uid).unwrap();
    assert_eq!((split.uid, split.count), (new_uid, 4));
    assert_eq!(grid.get(b_uid).unwrap().item.count, 6);
    grid.place(&f.catalog, split, v(3, 1), false).unwrap();
    assert_eq!(
        grid.split_stack(b_uid, 6, f.uid()),
        Err(InventoryError::BadSplit { count: 6, have: 6 })
    );
    assert_eq!(
        grid.split_stack(b_uid, 0, f.uid()),
        Err(InventoryError::BadSplit { count: 0, have: 6 })
    );
    assert_eq!(
        grid.split_stack(b_uid, 1, new_uid),
        Err(InventoryError::DuplicateUid(new_uid))
    );

    // Different defs, or non-stacking defs, don't merge.
    let sheet = f.item("polymer_sheet", 1);
    let sheet_uid = sheet.uid;
    grid.place(&f.catalog, sheet, v(0, 1), false).unwrap();
    assert_eq!(
        grid.merge_stack(&f.catalog, sheet_uid, b_uid),
        Err(InventoryError::Mismatch)
    );
    let mut grid = Grid::new(v(4, 1));
    let x = f.item("ball", 1);
    let y = f.item("ball", 1);
    let (x_uid, y_uid) = (x.uid, y.uid);
    grid.place(&f.catalog, x, v(0, 0), false).unwrap();
    grid.place(&f.catalog, y, v(1, 0), false).unwrap();
    assert_eq!(
        grid.merge_stack(&f.catalog, x_uid, y_uid),
        Err(InventoryError::NotStackable("ball".into()))
    );
}

// ---------------------------------------------------------------- Bags

#[test]
fn bags_only_nest_when_empty() {
    let f = Fixture::new();
    let mut stash = Grid::new(v(10, 20));
    let mut sling = f.bag("sling_bag");
    assert_eq!(sling.grid().size(), v(4, 3));
    let wire = f.item("copper_wire", 1);
    sling.grid_mut().auto_place(&f.catalog, wire).unwrap();

    // A bag with contents is refused, and comes back with its contents.
    let rejected = stash
        .place_bag(&f.catalog, sling, v(0, 0), false)
        .unwrap_err();
    assert_eq!(rejected.error, InventoryError::BagNotEmpty);
    let sling = rejected.item;
    assert_eq!(sling.grid().len(), 1);
    let sling = match sling.clone().into_item() {
        Ok(_) => panic!("a full bag is not a plain item"),
        Err(bag) => bag,
    };
    let mut sling_again = sling.clone();
    let rejected = stash.auto_place_bag(&f.catalog, sling).unwrap_err();
    assert_eq!(rejected.error, InventoryError::BagNotEmpty);

    // Emptied, it goes in like any item.
    let wire_uid = sling_again.grid().items().next().unwrap().uid;
    sling_again.grid_mut().remove(wire_uid).unwrap();
    stash.auto_place_bag(&f.catalog, sling_again).unwrap();
    assert_eq!(stash.len(), 1);

    // An empty bag fits even in the pockets; a placed bag item can become a bag again.
    let mut loadout = Loadout::new();
    let backpack = f.bag("backpack");
    let empty = backpack.into_item().unwrap();
    // 3x3 doesn't fit 4x2 pockets.
    assert!(loadout.stow(&f.catalog, empty.clone()).is_err());
    let sling_item = f.item("sling_bag", 1);
    assert_eq!(
        loadout.stow(&f.catalog, sling_item.clone()).unwrap(),
        Stowed::All
    );
    let back = loadout.pockets.remove(sling_item.uid).unwrap();
    assert!(
        loadout
            .equip_back(Bag::new(&f.catalog, back).unwrap())
            .unwrap()
            .is_none()
    );
    // Non-containers aren't bags.
    let wire = f.item("copper_wire", 1);
    assert_eq!(
        Bag::new(&f.catalog, wire).unwrap_err().error,
        InventoryError::NotABag("copper_wire".into())
    );
}

// ---------------------------------------------------------------- Loadout

#[test]
fn loadout_mass_and_items() {
    let f = Fixture::new();
    let mut loadout = Loadout::new();
    assert_eq!(loadout.pockets.size(), v(4, 2));
    assert_eq!(loadout.total_mass(&f.catalog), 0.0);

    let cutter = f.item("cutter", 1); // 3.5
    assert!(loadout.equip_hands(&f.catalog, cutter).unwrap().is_none());
    let o2 = f.item("o2_canister", 2); // 2 x 1.5
    loadout.equip_belt(&f.catalog, 0, o2).unwrap();
    let scanner = f.item("scanner", 1); // 0.8
    loadout.equip_belt(&f.catalog, 2, scanner).unwrap();
    let backpack = f.bag("backpack"); // 2.0
    loadout.equip_back(backpack).unwrap();
    let scrap = f.item("scrap_metal", 10); // 15.0
    assert_eq!(loadout.stow(&f.catalog, scrap).unwrap(), Stowed::All);
    let chip = f.item("data_chip", 2); // 0.1
    assert_eq!(loadout.stow(&f.catalog, chip).unwrap(), Stowed::All);

    let expected = 3.5 + 3.0 + 0.8 + 2.0 + 15.0 + 0.1;
    assert!((loadout.total_mass(&f.catalog) - expected).abs() < 1e-4);
    assert_eq!(loadout.items().count(), 6);
    // Loot went into the bag, not the pockets.
    assert!(loadout.pockets.is_empty());
    assert_eq!(loadout.back.as_ref().unwrap().grid().len(), 2);
    let value = loadout.total_value(&f.catalog);
    assert_eq!(value, 220 + 2 * 30 + 120 + 260 + 10 * 8 + 2 * 150);

    // Slot rules.
    let wire = f.item("copper_wire", 1);
    assert_eq!(
        loadout
            .equip_hands(&f.catalog, wire.clone())
            .unwrap_err()
            .error,
        InventoryError::NotEquippable("copper_wire".into())
    );
    assert_eq!(
        loadout.equip_belt(&f.catalog, 3, wire).unwrap_err().error,
        InventoryError::BadSlot(3)
    );
    let o2 = f.item("o2_canister", 1);
    assert_eq!(
        loadout.equip_hands(&f.catalog, o2).unwrap_err().error,
        InventoryError::NotEquippable("o2_canister".into())
    );
    // Swapping returns the previous item; the same uid can't be in two slots.
    let scanner = loadout.take_belt(2).unwrap();
    let old = loadout.equip_hands(&f.catalog, scanner.clone()).unwrap();
    assert_eq!(old.unwrap().def, "cutter");
    let dup = loadout.equip_belt(&f.catalog, 1, scanner).unwrap_err();
    assert_eq!(dup.error, InventoryError::DuplicateUid(dup.item.uid));

    // Taking everything empties it.
    let all = loadout.take_all();
    assert_eq!(all.len(), 5);
    assert_eq!(all.last().unwrap().def, "backpack");
    assert_eq!(loadout, Loadout::new());
}

#[test]
fn stow_tops_up_then_bag_then_pockets() {
    let f = Fixture::new();
    let mut loadout = Loadout::new();
    // No bag: pockets.
    let wire = f.item("copper_wire", 6);
    let wire_uid = wire.uid;
    assert_eq!(loadout.stow(&f.catalog, wire).unwrap(), Stowed::All);
    assert!(loadout.pockets.contains(wire_uid));

    // With a bag: new stacks go to the bag, but the pockets' stack is topped up first.
    loadout.equip_back(f.bag("sling_bag")).unwrap();
    let more = f.item("copper_wire", 7);
    let more_uid = more.uid;
    assert_eq!(loadout.stow(&f.catalog, more).unwrap(), Stowed::All);
    assert_eq!(loadout.pockets.get(wire_uid).unwrap().item.count, 10);
    let bag = loadout.back.as_ref().unwrap();
    assert_eq!(bag.grid().get(more_uid).unwrap().item.count, 3);

    // 2x2 black boxes: one fits the bag (next to the wire), then one the pockets.
    for _ in 0..2 {
        let bb = f.item("black_box", 1);
        assert_eq!(loadout.stow(&f.catalog, bb).unwrap(), Stowed::All);
    }
    assert_eq!(loadout.back.as_ref().unwrap().grid().len(), 2);
    assert_eq!(loadout.pockets.len(), 2);
    let before = loadout.clone();
    let bb = f.item("black_box", 1);
    assert_eq!(
        loadout.stow(&f.catalog, bb.clone()),
        Err(Rejected::new(bb, InventoryError::NoSpace))
    );

    // Now nothing fits: handed back. Hand-carry items always are.
    let toolbox = f.item("toolbox", 1);
    assert_eq!(
        loadout.stow(&f.catalog, toolbox.clone()),
        Err(Rejected::new(toolbox, InventoryError::NoSpace))
    );
    let rack = f.item("server_rack", 1);
    assert_eq!(
        loadout.stow(&f.catalog, rack.clone()),
        Err(Rejected::new(
            rack,
            InventoryError::NotStowable("server_rack".into())
        ))
    );
    // `Err` means the loadout is untouched.
    assert_eq!(loadout, before);

    // A partial stow tops up what it can and hands back the rest, with its uid, as `Ok`:
    // part of the item did move.
    let mut loadout = Loadout::new();
    for y in 0..2 {
        for x in 0..4 {
            let wire = f.item("copper_wire", 9);
            loadout
                .pockets
                .place(&f.catalog, wire, v(x, y), false)
                .unwrap();
        }
    }
    let lots = f.item("copper_wire", 10);
    let lots_uid = lots.uid;
    let Stowed::Partial(rest) = loadout.stow(&f.catalog, lots).unwrap() else {
        panic!("expected a partial stow");
    };
    assert_eq!((rest.uid, rest.count), (lots_uid, 2));
    assert!(loadout.pockets.items().all(|i| i.count == 10));
    // 8 stowed + 2 handed back: nothing made or lost.
    let carried: u16 = loadout.items().map(|i| i.count).sum();
    assert_eq!(carried + rest.count, 8 * 9 + 10);
    assert_eq!(Stowed::Partial(rest.clone()).rest(), Some(rest.clone()));
    assert_eq!(Stowed::All.rest(), None);
    // With every stack full, the rest is rejected outright and nothing changes.
    let before = loadout.clone();
    let rejected = loadout.stow(&f.catalog, rest.clone()).unwrap_err();
    assert_eq!(rejected, Rejected::new(rest, InventoryError::NoSpace));
    assert_eq!(loadout, before);
}

#[test]
fn loadout_rejects_duplicate_uids() {
    let f = Fixture::new();
    let mut loadout = Loadout::new();
    loadout.equip_back(f.bag("sling_bag")).unwrap();

    // Stowing an item whose uid is already carried (anywhere) is rejected untouched, even
    // when it could merge into a stack.
    let wire = f.item("copper_wire", 3);
    assert_eq!(loadout.stow(&f.catalog, wire.clone()).unwrap(), Stowed::All);
    let before = loadout.clone();
    let rejected = loadout.stow(&f.catalog, wire.clone()).unwrap_err();
    assert_eq!(rejected.error, InventoryError::DuplicateUid(wire.uid));
    assert_eq!(rejected.item, wire);
    assert_eq!(loadout, before);

    let cutter = f.item("cutter", 1);
    loadout.equip_hands(&f.catalog, cutter.clone()).unwrap();
    let before = loadout.clone();
    let mut copy = cutter.clone();
    copy.def = "scrap_metal".into();
    copy.state = Default::default();
    let rejected = loadout.stow(&f.catalog, copy).unwrap_err();
    assert_eq!(rejected.error, InventoryError::DuplicateUid(cutter.uid));
    // The bag's own uid counts too.
    let mut copy = f.item("phone", 1);
    copy.uid = loadout.back.as_ref().unwrap().item().uid;
    assert_eq!(
        loadout.stow(&f.catalog, copy).unwrap_err().error,
        InventoryError::DuplicateUid(loadout.back.as_ref().unwrap().item().uid)
    );

    // A bag whose item or contents clash with what's carried can't go on the back.
    let mut bag = f.bag("backpack");
    let mut clash = f.item("servo", 1);
    clash.uid = cutter.uid;
    bag.grid_mut().auto_place(&f.catalog, clash).unwrap();
    let rejected = loadout.equip_back(bag).unwrap_err();
    assert_eq!(rejected.error, InventoryError::DuplicateUid(cutter.uid));
    assert_eq!(loadout, before);

    // Nor can a bag holding an item with its own uid.
    let mut bag = f.bag("backpack");
    let mut inner = f.item("servo", 1);
    inner.uid = bag.item().uid;
    bag.grid_mut().auto_place(&f.catalog, inner).unwrap();
    let uid = bag.item().uid;
    assert_eq!(
        loadout.equip_back(bag).unwrap_err().error,
        InventoryError::DuplicateUid(uid)
    );

    // Swapping bags is fine: the old bag's uids leave with it.
    let old = loadout.take_back().unwrap();
    let old_uid = old.item().uid;
    let new = f.bag("backpack");
    assert!(loadout.equip_back(new).unwrap().is_none());
    let back_again = loadout.equip_back(old).unwrap().unwrap();
    assert_eq!(back_again.item().def, "backpack");
    assert_eq!(loadout.back.as_ref().unwrap().item().uid, old_uid);
}

// ---------------------------------------------------------------- Stash

#[test]
fn stash_banks_and_overflows() {
    let f = Fixture::new();
    let mut stash = Stash::with_size(v(4, 4));
    let items = vec![
        f.item("copper_wire", 1),
        f.item("server_rack", 1), // hand-carry: always overflows
        f.item("black_box", 1),
        f.item("backpack", 1), // 3x3: goes in first (largest)
        f.item("black_box", 1),
        f.item("copper_wire", 3), // merges with the first wire
    ];
    let overflow = stash.bank(&f.catalog, items.clone());
    // 3x3 backpack at (0,0); wire in (3,0); one black box can't fit anywhere 2x2 free...
    let banked: Vec<_> = stash
        .grid
        .items()
        .map(|i| i.def.as_str().to_owned())
        .collect();
    assert!(banked.contains(&"backpack".to_owned()));
    let over_ids: Vec<&str> = overflow.iter().map(|i| i.def.as_str()).collect();
    assert_eq!(over_ids, ["server_rack", "black_box", "black_box"]);
    // Overflow keeps the given order.
    assert_eq!(overflow[1].uid, items[2].uid);
    let wire = stash.grid.get(items[0].uid).unwrap();
    assert_eq!(wire.item.count, 4);

    // Banking a loadout empties it.
    let mut stash = Stash::new();
    assert_eq!(stash.grid.size(), v(10, 20));
    let mut loadout = Loadout::new();
    let mut bag = f.bag("backpack");
    bag.grid_mut()
        .auto_place(&f.catalog, f.item("toolbox", 1))
        .unwrap();
    loadout.equip_back(bag).unwrap();
    assert_eq!(
        loadout.stow(&f.catalog, f.item("scrap_metal", 5)).unwrap(),
        Stowed::All
    );
    let cutter = f.item("cutter", 1);
    loadout.equip_hands(&f.catalog, cutter).unwrap();
    let mass = loadout.total_mass(&f.catalog);
    let overflow = stash.bank_loadout(&f.catalog, &mut loadout);
    assert!(overflow.is_empty());
    assert_eq!(loadout, Loadout::new());
    assert_eq!(stash.grid.len(), 4);
    assert!((stash.mass(&f.catalog) - mass).abs() < 1e-4);

    // Banking a full bag unpacks it.
    let mut bag = f.bag("sling_bag");
    bag.grid_mut()
        .auto_place(&f.catalog, f.item("phone", 1))
        .unwrap();
    assert!(stash.bank_bag(&f.catalog, bag).is_empty());
    assert_eq!(stash.grid.len(), 6);
}

#[test]
fn serde_round_trip() {
    let f = Fixture::new();
    let mut loadout = Loadout::new();
    loadout.equip_back(f.bag("sling_bag")).unwrap();
    assert_eq!(
        loadout.stow(&f.catalog, f.item("toolbox", 1)).unwrap(),
        Stowed::All
    );
    assert_eq!(
        loadout.stow(&f.catalog, f.item("servo", 2)).unwrap(),
        Stowed::All
    );
    let cutter = f.item("cutter", 1);
    loadout.equip_hands(&f.catalog, cutter).unwrap();
    let ron = ron::to_string(&loadout).unwrap();
    let back: Loadout = ron::from_str(&ron).unwrap();
    assert_eq!(loadout, back);
}
