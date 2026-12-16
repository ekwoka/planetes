use std::collections::{BTreeMap, HashSet};

use bevy_math::UVec2;
use rand::SeedableRng;
use rand::rngs::StdRng;

use crate::*;

fn def(id: &str) -> ItemDef {
    ItemDef {
        id: ItemId::from(id),
        name: id.to_owned(),
        description: String::new(),
        category: ItemCategory::Material,
        rarity: Rarity::Common,
        base_value: 1,
        mass: 1.0,
        size: Some(UVec2::ONE),
        stack: 1,
        prop: "crate".to_owned(),
        tags: Vec::new(),
        container: None,
        tool: None,
        consumable: None,
    }
}

fn item_problem(items: Vec<ItemDef>) -> (usize, ItemProblem) {
    match ItemCatalog::new(items, BTreeMap::new()) {
        Err(CatalogError::InvalidItem { index, problem, .. }) => (index, problem),
        other => panic!("expected an invalid item, got {other:?}"),
    }
}

fn table(entries: Vec<LootEntry>) -> LootTable {
    LootTable {
        rolls: CountRange::ONE,
        rarity: None,
        entries,
    }
}

fn entry(drop: LootDrop) -> LootEntry {
    LootEntry {
        drop,
        weight: 1.0,
        count: CountRange::ONE,
        rarity: None,
        min_depth: 0,
        max_depth: None,
    }
}

fn loot_problem(tables: Vec<(&str, LootTable)>) -> (String, LootProblem) {
    let tables = tables.into_iter().map(|(n, t)| (n.to_owned(), t)).collect();
    match ItemCatalog::new(vec![def("a")], tables) {
        Err(CatalogError::InvalidLootTable { table, problem }) => (table, problem),
        other => panic!("expected an invalid loot table, got {other:?}"),
    }
}

// ---------------------------------------------------------------- Default catalog

#[test]
fn default_catalog_loads() {
    let catalog = ItemCatalog::default_catalog();
    assert!(catalog.items().len() >= 15);
    for id in [
        "scrap_metal",
        "copper_wire",
        "polymer_sheet",
        "circuit_board",
        "servo",
        "power_cell",
        "data_chip",
        "black_box",
        "o2_canister",
        "patch_kit",
        "cutter",
        "scanner",
        "sling_bag",
        "backpack",
        "server_rack",
        "reactor_core",
    ] {
        assert!(catalog.contains(id), "missing {id}");
    }
    // Grid sizes from the plan.
    assert_eq!(
        catalog.get("sling_bag").unwrap().container,
        Some(UVec2::new(4, 3))
    );
    assert_eq!(
        catalog.get("backpack").unwrap().container,
        Some(UVec2::new(6, 5))
    );
    // Large items are hand-carry only.
    assert!(!catalog.get("server_rack").unwrap().is_stowable());
    assert!(!catalog.get("reactor_core").unwrap().is_stowable());
    assert!(catalog.loot_table(DEFAULT_LOOT_TABLE).is_some());
}

#[test]
fn default_catalog_items_fit_somewhere() {
    // Every stowable item fits the 10x20 stash, and every empty bag fits it too.
    let catalog = ItemCatalog::default_catalog();
    for def in catalog.items() {
        if let Some(size) = def.size {
            assert!(
                size.cmple(UVec2::new(10, 20)).all()
                    || UVec2::new(size.y, size.x).cmple(UVec2::new(10, 20)).all(),
                "{} doesn't fit the stash",
                def.id
            );
        }
    }
}

#[test]
fn ron_round_trip() {
    let catalog = ItemCatalog::default_catalog();
    let ron = catalog.to_ron().unwrap();
    let back = ItemCatalog::from_ron(&ron).unwrap();
    assert_eq!(catalog, back);
    assert_eq!(back.get("cutter"), catalog.get("cutter"));

    let item = catalog.instance("cutter", ItemUid::new(1, 2), 1).unwrap();
    let ron = ron::to_string(&item).unwrap();
    let back: ItemInstance = ron::from_str(&ron).unwrap();
    assert_eq!(item, back);

    // Stateless instances skip `state` entirely.
    let wire = catalog.instance("copper_wire", ItemUid(5), 3).unwrap();
    let ron = ron::to_string(&wire).unwrap();
    assert!(!ron.contains("state"), "{ron}");
    assert_eq!(ron::from_str::<ItemInstance>(&ron).unwrap(), wire);
}

#[test]
fn defaults_fill_in() {
    let catalog = ItemCatalog::from_ron(
        r#"(items: [(id: "x", name: "X", category: Junk, base_value: 1, mass: 0.5, prop: "ball")])"#,
    )
    .unwrap();
    let x = catalog.get("x").unwrap();
    assert_eq!(x.stack, 1);
    assert_eq!(x.rarity, Rarity::Common);
    assert_eq!(x.size, None);
    assert!(catalog.loot_tables().is_empty());
}

#[test]
fn instances_start_charged() {
    let catalog = ItemCatalog::default_catalog();
    let cutter = catalog.instance("cutter", ItemUid(1), 1).unwrap();
    assert_eq!(cutter.state.charge, Some(100.0));
    let o2 = catalog.instance("o2_canister", ItemUid(2), 2).unwrap();
    assert_eq!(o2.state, ItemState::default());
    assert!(o2.same_kind(&catalog.instance("o2_canister", ItemUid(3), 1).unwrap()));
    assert!(catalog.instance("nope", ItemUid(4), 1).is_none());
    assert_eq!(catalog.mass_of(&o2), 3.0);
    assert_eq!(catalog.value_of(&o2), 60);
}

// ---------------------------------------------------------------- Validation

#[test]
fn rejects_empty_catalog() {
    assert!(matches!(
        ItemCatalog::new(Vec::new(), BTreeMap::new()),
        Err(CatalogError::Empty)
    ));
}

#[test]
fn rejects_duplicate_ids() {
    assert_eq!(
        item_problem(vec![def("a"), def("b"), def("a")]),
        (2, ItemProblem::DuplicateId { first: 0 })
    );
}

#[test]
fn rejects_bad_ids_and_names() {
    assert_eq!(item_problem(vec![def("")]).1, ItemProblem::EmptyId);
    assert_eq!(item_problem(vec![def("a b")]).1, ItemProblem::IdWhitespace);
    let mut d = def("a");
    d.name = " ".into();
    assert_eq!(item_problem(vec![d]).1, ItemProblem::EmptyName);
    let mut d = def("a");
    d.prop.clear();
    assert_eq!(item_problem(vec![d]).1, ItemProblem::EmptyProp);
}

#[test]
fn rejects_bad_numbers() {
    let mut d = def("a");
    d.size = Some(UVec2::new(2, 0));
    assert_eq!(item_problem(vec![d]).1, ItemProblem::ZeroSize);
    let mut d = def("a");
    d.stack = 0;
    assert_eq!(item_problem(vec![d]).1, ItemProblem::ZeroStack);
    let mut d = def("a");
    d.mass = -1.0;
    assert_eq!(item_problem(vec![d]).1, ItemProblem::BadMass(-1.0));
    let mut d = def("a");
    d.mass = f32::NAN;
    assert!(matches!(item_problem(vec![d]).1, ItemProblem::BadMass(_)));
}

#[test]
fn params_match_category() {
    // Container only on Container, and required there.
    let mut d = def("a");
    d.container = Some(UVec2::new(2, 2));
    assert_eq!(
        item_problem(vec![d]).1,
        ItemProblem::UnexpectedParams("container")
    );
    let mut d = def("a");
    d.category = ItemCategory::Container;
    assert_eq!(
        item_problem(vec![d]).1,
        ItemProblem::MissingParams("container")
    );
    let mut d = def("a");
    d.category = ItemCategory::Container;
    d.container = Some(UVec2::new(0, 2));
    assert_eq!(item_problem(vec![d]).1, ItemProblem::ZeroContainer);
    let mut d = def("a");
    d.category = ItemCategory::Container;
    d.container = Some(UVec2::new(2, 2));
    d.stack = 2;
    assert_eq!(item_problem(vec![d]).1, ItemProblem::StackedContainer);
    // A bag must hold more cells than it takes up: a 2x2 bag with a 4x1 grid does not.
    let mut d = def("a");
    d.category = ItemCategory::Container;
    d.size = Some(UVec2::new(2, 2));
    d.container = Some(UVec2::new(4, 1));
    let (_, problem) = item_problem(vec![d.clone()]);
    assert_eq!(
        problem,
        ItemProblem::ContainerNotLarger {
            size: UVec2::new(2, 2),
            grid: UVec2::new(4, 1),
        }
    );
    assert_eq!(
        problem.to_string(),
        "container size 2x2 (4 cells) is not smaller than its 4x1 grid (4 cells)"
    );
    d.container = Some(UVec2::new(1, 5));
    assert!(ItemCatalog::new(vec![d.clone()], Default::default()).is_ok());
    // A hand-carry container (no size) has nothing to compare.
    d.size = None;
    d.container = Some(UVec2::ONE);
    assert!(ItemCatalog::new(vec![d], Default::default()).is_ok());

    // Tool params.
    let tool = ToolParams {
        kind: ToolKind::Scanner,
        max_charge: 5.0,
        use_cost: 1.0,
        consumed_when_empty: false,
    };
    let mut d = def("a");
    d.tool = Some(tool);
    assert_eq!(
        item_problem(vec![d]).1,
        ItemProblem::UnexpectedParams("tool")
    );
    let mut d = def("a");
    d.category = ItemCategory::Tool;
    assert_eq!(item_problem(vec![d]).1, ItemProblem::MissingParams("tool"));
    let mut d = def("a");
    d.category = ItemCategory::Tool;
    d.tool = Some(ToolParams {
        max_charge: 0.0,
        ..tool
    });
    assert!(matches!(item_problem(vec![d]).1, ItemProblem::BadParam(_)));
    let mut d = def("a");
    d.category = ItemCategory::Tool;
    d.tool = Some(tool);
    d.stack = 3;
    assert_eq!(item_problem(vec![d]).1, ItemProblem::ChargedStack);

    // Consumable params.
    let o2 = ConsumableParams {
        oxygen: 10.0,
        suit_repair: 0.0,
        health: 0.0,
        charges: 1,
    };
    let mut d = def("a");
    d.consumable = Some(o2);
    assert_eq!(
        item_problem(vec![d]).1,
        ItemProblem::UnexpectedParams("consumable")
    );
    let mut d = def("a");
    d.category = ItemCategory::Consumable;
    assert_eq!(
        item_problem(vec![d]).1,
        ItemProblem::MissingParams("consumable")
    );
    let mut d = def("a");
    d.category = ItemCategory::Consumable;
    d.consumable = Some(ConsumableParams { charges: 0, ..o2 });
    assert!(matches!(item_problem(vec![d]).1, ItemProblem::BadParam(_)));
    // Single-use consumables stack; multi-use ones can't.
    let mut d = def("a");
    d.category = ItemCategory::Consumable;
    d.consumable = Some(o2);
    d.stack = 5;
    assert!(ItemCatalog::new(vec![d.clone()], BTreeMap::new()).is_ok());
    d.consumable = Some(ConsumableParams { charges: 2, ..o2 });
    assert_eq!(item_problem(vec![d]).1, ItemProblem::ChargedStack);
}

#[test]
fn rejects_bad_loot_tables() {
    let (name, problem) =
        loot_problem(vec![("t", table(vec![entry(LootDrop::Item("zz".into()))]))]);
    assert_eq!(name, "t");
    assert_eq!(
        problem,
        LootProblem::UnknownItem {
            entry: 0,
            item: "zz".into()
        }
    );

    let (_, problem) = loot_problem(vec![("t", table(vec![entry(LootDrop::Table("u".into()))]))]);
    assert_eq!(
        problem,
        LootProblem::UnknownTable {
            entry: 0,
            table: "u".into()
        }
    );

    let mut e = entry(LootDrop::Nothing);
    e.weight = -1.0;
    let (_, problem) = loot_problem(vec![("t", table(vec![e]))]);
    assert_eq!(
        problem,
        LootProblem::BadWeight {
            entry: 0,
            weight: -1.0
        }
    );

    let mut e = entry(LootDrop::Item("a".into()));
    e.count = CountRange(3, 1);
    assert_eq!(
        loot_problem(vec![("t", table(vec![e]))]).1,
        LootProblem::BadCount { entry: 0 }
    );

    let mut e = entry(LootDrop::Item("a".into()));
    e.min_depth = 4;
    e.max_depth = Some(2);
    assert_eq!(
        loot_problem(vec![("t", table(vec![e]))]).1,
        LootProblem::BadDepthRange { entry: 0 }
    );

    let mut t = table(vec![entry(LootDrop::Nothing)]);
    t.rarity = Some(RarityCurve {
        rare: DepthCurve::flat(f32::INFINITY),
        ..Default::default()
    });
    assert_eq!(loot_problem(vec![("t", t)]).1, LootProblem::BadCurve);
}

#[test]
fn rejects_loot_cycles() {
    let (_, problem) = loot_problem(vec![
        ("a", table(vec![entry(LootDrop::Table("b".into()))])),
        ("b", table(vec![entry(LootDrop::Table("c".into()))])),
        ("c", table(vec![entry(LootDrop::Table("a".into()))])),
    ]);
    assert_eq!(
        problem,
        LootProblem::Cycle(vec!["a".into(), "b".into(), "c".into(), "a".into()])
    );
    let (_, problem) = loot_problem(vec![(
        "self",
        table(vec![entry(LootDrop::Table("self".into()))]),
    )]);
    assert!(matches!(problem, LootProblem::Cycle(_)));

    // Shared (diamond) nesting is fine.
    let tables = [
        (
            "top",
            table(vec![
                entry(LootDrop::Table("l".into())),
                entry(LootDrop::Table("r".into())),
            ]),
        ),
        ("l", table(vec![entry(LootDrop::Table("leaf".into()))])),
        ("r", table(vec![entry(LootDrop::Table("leaf".into()))])),
        ("leaf", table(vec![entry(LootDrop::Item("a".into()))])),
    ]
    .into_iter()
    .map(|(n, t)| (n.to_owned(), t))
    .collect();
    assert!(ItemCatalog::new(vec![def("a")], tables).is_ok());
}

#[test]
fn errors_read_well() {
    let err = ItemCatalog::new(vec![def("a"), def("a")], BTreeMap::new()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "item catalog def 1 (\"a\"): id is already used by item 0"
    );
    let err = ItemCatalog::from_ron("(items: [").unwrap_err();
    assert!(
        err.to_string().starts_with("item catalog RON error"),
        "{err}"
    );
    let err = ItemCatalog::from_ron(
        r#"(items: [(id: "a", name: "A", category: Junk, base_value: 1, mass: 1.0, prop: "p")],
            loot_tables: { "t": (entries: [(drop: Item("b"))]) })"#,
    )
    .unwrap_err();
    assert_eq!(
        err.to_string(),
        "item catalog loot table \"t\": entry 0 names unknown item \"b\""
    );
}

// ---------------------------------------------------------------- Uids

#[test]
fn uids_are_deterministic_and_distinct() {
    assert_eq!(ItemUid::new(1, 2), ItemUid::new(1, 2));
    assert_ne!(ItemUid::new(1, 2), ItemUid::new(2, 1));
    assert_ne!(ItemUid::new(0, 0), ItemUid(0));
    let mut source = ItemUidSource::new(99);
    let uids: HashSet<_> = (0..10_000).map(|_| source.next_uid()).collect();
    assert_eq!(uids.len(), 10_000);
    assert_eq!(source.next_index(), 10_000);
    let mut resumed = ItemUidSource::starting_at(99, 10_000);
    assert_eq!(resumed.next_uid(), ItemUid::new(99, 10_000));
    // The formula is part of the save format. (`mix(0) == 0`, so seed 0 matches plain
    // SplitMix64.)
    assert_eq!(ItemUid::new(0, 0), ItemUid(0xe220_a839_7b1d_cdaf));
    assert_eq!(ItemUid::new(1, 0), ItemUid(0xbfef_8030_ddc2_d772));
    assert_eq!(ItemUid::new(0xdead_beef, 7), ItemUid(0x8017_1b68_e985_267a));
}

#[test]
fn uids_from_gamma_shifted_seeds_do_not_overlap() {
    // Regression: with a plain `seed + (index + 1) * GAMMA` state, `(s + GAMMA, i - 1)` and
    // `(s, i)` produced the same uid, so seeds a multiple of GAMMA apart shared their streams.
    const GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
    for seed in [0_u64, 1, 42, 0xdead_beef] {
        for index in 1..64_u64 {
            assert_ne!(
                ItemUid::new(seed, index),
                ItemUid::new(seed.wrapping_add(GAMMA), index - 1)
            );
        }
        let a: HashSet<_> = (0..1000).map(|i| ItemUid::new(seed, i)).collect();
        let b: HashSet<_> = (0..1000)
            .map(|i| ItemUid::new(seed.wrapping_add(GAMMA.wrapping_mul(3)), i))
            .collect();
        assert!(a.is_disjoint(&b));
    }
}

// ---------------------------------------------------------------- Loot

fn roll_many(catalog: &ItemCatalog, seed: u64, depth: u32, n: usize) -> Vec<ItemInstance> {
    let table = catalog.loot_table(DEFAULT_LOOT_TABLE).unwrap();
    let mut rng = StdRng::seed_from_u64(seed);
    let mut uids = ItemUidSource::new(seed);
    (0..n)
        .flat_map(|_| roll(catalog, table, depth, &mut rng, &mut uids))
        .collect()
}

#[test]
fn loot_is_deterministic_per_seed() {
    let catalog = ItemCatalog::default_catalog();
    let a = roll_many(&catalog, 7, 3, 50);
    let b = roll_many(&catalog, 7, 3, 50);
    assert_eq!(a, b);
    assert!(!a.is_empty());
    let c = roll_many(&catalog, 8, 3, 50);
    assert_ne!(a, c);
    // Uids are unique within a run.
    let uids: HashSet<_> = a.iter().map(|i| i.uid).collect();
    assert_eq!(uids.len(), a.len());
}

#[test]
fn loot_respects_stack_and_counts() {
    let catalog = ItemCatalog::default_catalog();
    for item in roll_many(&catalog, 3, 4, 500) {
        let def = catalog.def_of(&item).unwrap();
        assert!(item.count >= 1 && item.count <= def.stack, "{item:?}");
    }

    // A big count splits into full stacks.
    let mut e = entry(LootDrop::Item("scrap_metal".into()));
    e.count = CountRange(25, 25);
    let t = table(vec![e]);
    let mut uids = ItemUidSource::new(0);
    let items = roll(&catalog, &t, 1, &mut StdRng::seed_from_u64(0), &mut uids);
    let counts: Vec<u16> = items.iter().map(|i| i.count).collect();
    assert_eq!(counts, [10, 10, 5]);
    assert_eq!(uids.next_index(), 3);
}

#[test]
fn loot_respects_min_depth() {
    let catalog = ItemCatalog::default_catalog();
    // The big hauls are gated: no server rack before depth 8, no reactor core before 14.
    for depth in [0, 2, 4, 7] {
        assert!(
            roll_many(&catalog, 11, depth, 400)
                .iter()
                .all(|i| i.def != "server_rack" && i.def != "reactor_core"),
            "big haul at depth {depth}"
        );
    }
    assert!(
        roll_many(&catalog, 11, 13, 400)
            .iter()
            .all(|i| i.def != "reactor_core")
    );
    let deep = roll_many(&catalog, 11, 25, 2000);
    assert!(deep.iter().any(|i| i.def == "server_rack"));
    assert!(deep.iter().any(|i| i.def == "reactor_core"));
}

/// The share of items rolled from the default table at `depth` whose rarity passes `keep`.
fn rarity_share(catalog: &ItemCatalog, depth: u32, keep: impl Fn(Rarity) -> bool) -> f32 {
    let items = roll_many(catalog, 5, depth, 4000);
    let kept = items
        .iter()
        .filter(|i| keep(catalog.def_of(i).unwrap().rarity))
        .count();
    kept as f32 / items.len() as f32
}

#[test]
fn depth_shifts_rarity() {
    // Loot spawns land at station depths of about 2-33 (median ~12; every hallway piece is a
    // step), so rarity has to keep rising across that whole range.
    let catalog = ItemCatalog::default_catalog();
    let rare_plus = |depth| rarity_share(&catalog, depth, |r| r >= Rarity::Rare);
    let common = |depth| rarity_share(&catalog, depth, |r| r == Rarity::Common);
    let uncommon = |depth| rarity_share(&catalog, depth, |r| r == Rarity::Uncommon);
    let exotic = |depth| rarity_share(&catalog, depth, |r| r == Rarity::Exotic);

    let (r4, r12, r25) = (rare_plus(4), rare_plus(12), rare_plus(25));
    assert!(
        r4 < r12 && r12 < r25,
        "rare+ share: depth 4 {r4}, depth 12 {r12}, depth 25 {r25}"
    );
    // Near the entrance: mostly common, little rare.
    assert!(r4 < 0.06, "rare+ share at depth 4: {r4}");
    assert!(common(4) > 0.6, "common share at depth 4: {}", common(4));
    // Mid-station: uncommon is common.
    assert!(
        uncommon(12) > 0.3,
        "uncommon share at depth 12: {}",
        uncommon(12)
    );
    // Deep: rare and exotic matter.
    assert!(r25 > 0.15, "rare+ share at depth 25: {r25}");
    assert!(
        exotic(25) > 0.01,
        "exotic share at depth 25: {}",
        exotic(25)
    );
    // And it keeps moving past the median rather than saturating early.
    assert!(rare_plus(30) > rare_plus(20));
    assert!(common(25) < common(12) && common(12) < common(4));

    // The curve itself.
    let curve = catalog
        .loot_table(DEFAULT_LOOT_TABLE)
        .unwrap()
        .rarity
        .unwrap();
    for (a, b) in [(2, 12), (12, 20), (20, 27)] {
        assert!(curve.at(Rarity::Common, a) > curve.at(Rarity::Common, b));
        assert!(curve.at(Rarity::Uncommon, a) < curve.at(Rarity::Uncommon, b));
        assert!(curve.at(Rarity::Rare, a) < curve.at(Rarity::Rare, b));
        assert!(curve.at(Rarity::Exotic, a) < curve.at(Rarity::Exotic, b));
    }
    assert_eq!(curve.at(Rarity::Exotic, 4), 0.0);
    assert_eq!(curve.at(Rarity::Common, 100), 0.2);
}

#[test]
fn nothing_and_empty_tables_roll_nothing() {
    let catalog = ItemCatalog::default_catalog();
    let t = table(vec![entry(LootDrop::Nothing)]);
    let mut uids = ItemUidSource::new(0);
    assert!(roll(&catalog, &t, 1, &mut StdRng::seed_from_u64(0), &mut uids).is_empty());
    // Every entry out of depth range: nothing, no panic.
    let mut e = entry(LootDrop::Item("scrap_metal".into()));
    e.min_depth = 10;
    let t = table(vec![e]);
    assert!(roll(&catalog, &t, 1, &mut StdRng::seed_from_u64(0), &mut uids).is_empty());
    assert_eq!(uids.next_index(), 0);
    assert!(
        catalog
            .roll_loot("missing", 1, &mut StdRng::seed_from_u64(0), &mut uids)
            .is_none()
    );
}
