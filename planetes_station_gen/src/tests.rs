use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::f32::consts::FRAC_PI_2;

use bevy_math::{IVec3, Quat, UVec3, Vec3};

use crate::*;

pub(crate) fn entrance() -> Entrance {
    Entrance {
        cell: IVec3::new(0, 0, 4),
        facing: Facing::NegZ,
    }
}

pub(crate) fn seeded(seed: u64) -> GenSettings {
    GenSettings {
        seed: Some(seed),
        ..Default::default()
    }
}

// ---------------------------------------------------------------- Rotation

#[test]
fn facing_rotation_matches_quat() {
    for facing in Facing::ALL {
        for q in 0..8u8 {
            let by_quat =
                Quat::from_rotation_y(f32::from(q) * FRAC_PI_2) * facing.offset().as_vec3();
            let ours = facing.rotated(q).offset().as_vec3();
            assert!(
                by_quat.distance(ours) < 1e-5,
                "{facing:?} x{q}: {by_quat} vs {ours}"
            );
        }
    }
}

#[test]
fn facing_rotation_round_trips() {
    for facing in Facing::ALL {
        assert_eq!(facing.rotated(4), facing);
        assert_eq!(facing.opposite().opposite(), facing);
        assert_eq!(facing.rotated(2), facing.opposite());
        for q in 0..4u8 {
            assert_eq!(facing.rotated(q).rotated(4 - q), facing);
            assert_eq!(facing.offset() + facing.opposite().offset(), IVec3::ZERO);
        }
    }
}

#[test]
fn cell_rotation_matches_quat() {
    let size = UVec3::new(3, 2, 5);
    for q in 0..4u8 {
        let rot = Quat::from_rotation_y(f32::from(q) * FRAC_PI_2);
        // The rotated box's minimum corner, from its 8 corners.
        let s = size.as_vec3();
        let min = (0..8)
            .map(|i| {
                rot * Vec3::new(
                    s.x * (i & 1) as f32,
                    s.y * ((i >> 1) & 1) as f32,
                    s.z * ((i >> 2) & 1) as f32,
                )
            })
            .fold(Vec3::splat(f32::MAX), Vec3::min);
        let rotated_size = rotate_size(size, q);
        for x in 0..size.x {
            for y in 0..size.y {
                for z in 0..size.z {
                    let cell = UVec3::new(x, y, z);
                    let center = rot * (cell.as_vec3() + 0.5) - min;
                    let expected = center.floor().as_uvec3();
                    let got = rotate_cell(cell, size, q);
                    assert_eq!(got, expected, "cell {cell} turn {q}");
                    assert!(got.cmplt(rotated_size).all());
                }
            }
        }
    }
    assert_eq!(
        rotate_cell(UVec3::new(1, 1, 2), size, 4),
        UVec3::new(1, 1, 2)
    );
}

#[test]
fn rotated_connectors_stay_on_boundary() {
    let catalog = RoomCatalog::default_catalog();
    for def in &catalog.rooms {
        for q in 0..4u8 {
            let size = def.rotated_size(q);
            let rotated: Vec<_> = def.rotated_connectors(q).collect();
            for c in &rotated {
                assert!(c.cell.cmplt(size).all(), "{} x{q}", def.name);
                assert!(
                    c.facing.is_boundary(c.cell, size),
                    "{} x{q}: {c:?}",
                    def.name
                );
            }
            // Rotating the rotated def the rest of the way gets back to the original.
            let back: Vec<_> = rotated
                .iter()
                .map(|c| c.rotated(size, (4 - q) % 4))
                .collect();
            assert_eq!(back, def.connectors, "{} x{q}", def.name);
        }
    }
}

// ---------------------------------------------------------------- Catalog

#[test]
fn default_catalog_parses() {
    let catalog = RoomCatalog::from_ron(DEFAULT_CATALOG_RON).expect("default catalog is valid");
    for kind in [RoomKind::Hallway, RoomKind::Room] {
        for n in 1..=4 {
            assert!(
                catalog
                    .rooms
                    .iter()
                    .any(|r| r.kind == kind && r.connectors.len() == n),
                "no {kind:?} with {n} connectors"
            );
        }
    }
    assert!(catalog.rooms.iter().any(|r| r.size.y > 1), "no tall room");
    assert!(catalog.rooms.iter().any(|r| r.loot_slots > 0));
}

fn catalog_with(def: &str) -> Result<RoomCatalog, CatalogError> {
    RoomCatalog::from_ron(&format!("(rooms: [{def}])"))
}

fn problem(def: &str) -> RoomProblem {
    match catalog_with(def) {
        Err(CatalogError::InvalidRoom { problem, .. }) => problem,
        other => panic!("expected an invalid room, got {other:?}"),
    }
}

#[test]
fn validation_rejects_bad_catalogs() {
    assert!(matches!(
        RoomCatalog::from_ron("(rooms: [])"),
        Err(CatalogError::Empty)
    ));
    assert!(matches!(
        RoomCatalog::from_ron("(rooms: 3)"),
        Err(CatalogError::Parse(_))
    ));
    assert!(matches!(
        catalog_with(
            r#"(name: "x", kind: Room, size: (1, 1, 1), connectors: [(cell: (0, 0, 0), facing: NegZ)], wieght: 2.0)"#
        ),
        Err(CatalogError::Parse(_))
    ));
    assert_eq!(
        problem(
            r#"(name: "x", kind: Room, size: (0, 1, 1), connectors: [(cell: (0, 0, 0), facing: NegZ)])"#
        ),
        RoomProblem::ZeroSize
    );
    assert_eq!(
        problem(r#"(name: "x", kind: Room, size: (1, 1, 1), connectors: [])"#),
        RoomProblem::NoConnectors
    );
    assert_eq!(
        problem(
            r#"(name: "x", kind: Room, size: (2, 1, 2), connectors: [(cell: (2, 0, 0), facing: NegZ)])"#
        ),
        RoomProblem::ConnectorOutside { connector: 0 }
    );
    assert_eq!(
        problem(
            r#"(name: "x", kind: Room, size: (2, 1, 2), connectors: [(cell: (0, 0, 0), facing: NegZ), (cell: (0, 0, 0), facing: PosX)])"#
        ),
        RoomProblem::ConnectorNotOnBoundary { connector: 1 }
    );
    assert_eq!(
        problem(
            r#"(name: "x", kind: Room, size: (2, 1, 2), connectors: [(cell: (1, 0, 0), facing: NegZ), (cell: (1, 0, 0), facing: NegZ)])"#
        ),
        RoomProblem::DuplicateConnector { connector: 1 }
    );
    assert_eq!(
        problem(
            r#"(name: "x", kind: Room, size: (1, 1, 1), connectors: [(cell: (0, 0, 0), facing: NegZ)], weight: -1.0)"#
        ),
        RoomProblem::BadWeight(-1.0)
    );
    // Defaults fill in weight and loot.
    let ok = catalog_with(r#"(name: "x", kind: Hallway, size: (1, 1, 1), connectors: [(cell: (0, 0, 0), facing: PosX)])"#)
        .expect("valid");
    assert_eq!(ok.rooms[0].weight, 1.0);
    assert_eq!(ok.rooms[0].loot_slots, 0);
}

// ---------------------------------------------------------------- Generation invariants

/// Checks every structural promise of a layout.
pub(crate) fn check_layout(
    catalog: &RoomCatalog,
    settings: &GenSettings,
    entrance: Entrance,
    layout: &StationLayout,
) {
    let seed = layout.seed;
    // No overlaps, nothing on the entrance side.
    let mut owner: HashMap<IVec3, usize> = HashMap::new();
    for (i, room) in layout.rooms.iter().enumerate() {
        let def = &catalog.rooms[room.def];
        assert_eq!(room.kind, def.kind);
        assert_eq!(room.size, def.rotated_size(room.quarter_turns));
        for cell in room.cells() {
            assert!(room.contains(cell));
            if let Some(other) = owner.insert(cell, i) {
                panic!("seed {seed}: rooms {other} and {i} overlap at {cell}");
            }
            assert_ne!(cell, entrance.cell, "seed {seed}: room {i} on the entrance");
            if settings.keep_entrance_side_clear {
                assert!(
                    (cell - entrance.cell).dot(entrance.facing.offset()) > 0,
                    "seed {seed}: {cell} behind entrance"
                );
            }
        }
        assert_eq!(
            room.cells().count() as u32,
            room.size.x * room.size.y * room.size.z
        );
    }

    // Every connector is accounted for by exactly one doorway.
    let mut uses: HashMap<(IVec3, Facing), (usize, u32)> = HashMap::new();
    for (i, room) in layout.rooms.iter().enumerate() {
        for key in room.connectors(catalog) {
            assert!(
                uses.insert(key, (i, 0)).is_none(),
                "seed {seed}: duplicate connector {key:?}"
            );
        }
    }
    let mut use_connector = |key: (IVec3, Facing), room: usize| {
        let entry = uses.get_mut(&key).unwrap_or_else(|| {
            panic!("seed {seed}: doorway {key:?} is not a connector of room {room}")
        });
        assert_eq!(
            entry.0, room,
            "seed {seed}: doorway {key:?} in the wrong room"
        );
        entry.1 += 1;
    };
    // One doorway per wall face, whichever side it is written from.
    let mut faces: HashMap<(IVec3, Facing), usize> = HashMap::new();
    for (i, door) in layout.doors.iter().enumerate() {
        // `(cell, f)` and `(cell + f.offset(), f.opposite())` are the same face: key it
        // from the side whose facing points along +X or +Z.
        let face = match door.facing {
            Facing::PosX | Facing::PosZ => (door.cell, door.facing),
            Facing::NegX | Facing::NegZ => (door.other_cell(), door.facing.opposite()),
        };
        if let Some(j) = faces.insert(face, i) {
            panic!(
                "seed {seed}: doorways {j} {:?} and {i} {door:?} on the same face",
                layout.doors[j]
            );
        }
    }

    let mut entrance_doors = 0;
    for door in &layout.doors {
        match door.state {
            DoorState::Open { a, b } => {
                let RoomRef::Room(b) = b else {
                    panic!("seed {seed}: entrance on the b side");
                };
                // Face-adjacent cells of the two named rooms.
                assert!(
                    layout.rooms[b].contains(door.other_cell()),
                    "seed {seed}: {door:?}"
                );
                use_connector((door.other_cell(), door.facing.opposite()), b);
                match a {
                    RoomRef::Entrance => {
                        entrance_doors += 1;
                        assert_eq!((door.cell, door.facing), (entrance.cell, entrance.facing));
                        assert_eq!(b, 0);
                    }
                    RoomRef::Room(a) => {
                        assert_ne!(a, b);
                        assert!(layout.rooms[a].contains(door.cell), "seed {seed}: {door:?}");
                        use_connector((door.cell, door.facing), a);
                    }
                }
            }
            DoorState::Capped {
                room: RoomRef::Room(r),
            } => {
                assert!(layout.rooms[r].contains(door.cell));
                use_connector((door.cell, door.facing), r);
            }
            DoorState::Capped {
                room: RoomRef::Entrance,
            } => {
                assert!(layout.rooms.is_empty());
                assert_eq!(
                    (door.cell, door.facing),
                    (entrance.cell, entrance.facing),
                    "seed {seed}"
                );
                entrance_doors += 1;
            }
        }
    }
    assert_eq!(entrance_doors, 1, "seed {seed}");
    for (key, (room, n)) in &uses {
        assert_eq!(
            *n, 1,
            "seed {seed}: connector {key:?} of room {room} used {n} times"
        );
    }

    // Closed doors only at the edge of the station, and no doorway into a plain wall:
    // - every Capped doorway faces a cell no piece occupies;
    // - a connector facing an occupied cell faces a connector of that piece on the same
    //   face (never its plain wall);
    // - and two connectors on one face always share an Open doorway.
    for door in &layout.doors {
        if let DoorState::Capped {
            room: RoomRef::Room(r),
        } = door.state
        {
            assert!(
                !owner.contains_key(&door.other_cell()),
                "seed {seed}: room {r}'s capped door {door:?} faces room {:?}",
                owner.get(&door.other_cell())
            );
        }
    }
    for (&(cell, facing), &(room, _)) in &uses {
        let front = cell + facing.offset();
        let Some(&other) = owner.get(&front) else {
            continue;
        };
        let mirror = (front, facing.opposite());
        assert!(
            uses.get(&mirror).is_some_and(|&(r, _)| r == other),
            "seed {seed}: room {room}'s connector {:?} faces room {other}'s plain wall",
            (cell, facing)
        );
        let face = match facing {
            Facing::PosX | Facing::PosZ => (cell, facing),
            Facing::NegX | Facing::NegZ => mirror,
        };
        let door = &layout.doors[faces[&face]];
        assert!(
            matches!(door.state, DoorState::Open { .. }),
            "seed {seed}: aligned connectors of rooms {room} and {other} not joined: {door:?}"
        );
    }

    // Reachable through Open doorways, at the reported depth.
    for (i, d) in layout.door_distances().into_iter().enumerate() {
        assert_eq!(d, Some(layout.rooms[i].depth), "seed {seed}: room {i}");
    }

    // Corridors: no doorway joins two rooms, and every hallway-only path between two
    // rooms (or a room and the entrance) is at least `min_hallway_run` cells, including a
    // corridor that leaves a room and comes back into the same one.
    for door in &layout.doors {
        if let DoorState::Open {
            a: RoomRef::Room(a),
            b: RoomRef::Room(b),
        } = door.state
        {
            assert!(
                layout.rooms[a].kind == RoomKind::Hallway
                    || layout.rooms[b].kind == RoomKind::Hallway,
                "seed {seed}: rooms {a} and {b} share a doorway"
            );
        }
    }
    for run in hallway_runs(catalog, layout) {
        assert!(
            run.cells >= settings.min_hallway_run,
            "seed {seed}: {run:?} is shorter than {}",
            settings.min_hallway_run
        );
    }

    // Loops: every hallway-only loop is at least `min_loop_length` cells (and never a
    // 4-cell ring around a 2x2 window), and no 2x2 ring of any pieces at all.
    let min_loop = crate::generate::min_loop(settings);
    for (door, cells) in hallway_loops(catalog, layout) {
        assert!(
            cells >= min_loop,
            "seed {seed}: a {cells}-cell hallway loop through {:?} (min {min_loop})",
            layout.doors[door]
        );
    }
    let rings = tight_rings(layout);
    assert!(rings.is_empty(), "seed {seed}: 2x2 rings at {rings:?}");

    // Spacing: no room cell within `room_spacing` cells (Chebyshev) of another room's box.
    let rooms: Vec<_> = layout
        .rooms
        .iter()
        .enumerate()
        .filter(|(_, r)| r.kind == RoomKind::Room)
        .collect();
    let gap = i32::try_from(settings.room_spacing).unwrap_or(i32::MAX);
    for (n, &(i, a)) in rooms.iter().enumerate() {
        for &(j, b) in &rooms[n + 1..] {
            // Cells strictly between the two boxes, on the axis where they are furthest
            // apart.
            let between = (a.origin - b.end()).max(b.origin - a.end()).max_element();
            assert!(
                between >= gap,
                "seed {seed}: rooms {i} and {j} only {between} cells apart"
            );
        }
    }

    // Limits.
    assert!(
        layout.room_count() <= settings.max_rooms as usize,
        "seed {seed}"
    );
    assert!(
        layout.rooms.len() <= settings.max_pieces as usize,
        "seed {seed}"
    );
    for room in &layout.rooms {
        assert!(
            room.depth >= 1 && room.depth <= settings.max_depth,
            "seed {seed}"
        );
    }
    if let Some((lo, hi)) = layout.bounds() {
        let extent = (hi - lo + IVec3::ONE).as_uvec3();
        assert!(
            extent.cmple(settings.max_extent).all(),
            "seed {seed}: extent {extent}"
        );
    }

    // Loot.
    let mut per_room = vec![0u32; layout.rooms.len()];
    for loot in &layout.loot {
        let room = &layout.rooms[loot.room];
        assert!(room.contains(loot.cell));
        assert_eq!(loot.cell.y, room.origin.y);
        assert_eq!(loot.depth, room.depth);
        per_room[loot.room] += 1;
    }
    for (i, n) in per_room.into_iter().enumerate() {
        assert!(n <= catalog.rooms[layout.rooms[i].def].loot_slots);
    }
}

#[test]
fn seed_sweep_invariants() {
    let catalog = RoomCatalog::default_catalog();
    for seed in 0..200 {
        let settings = seeded(seed);
        let layout = generate(&catalog, &settings, entrance());
        check_layout(&catalog, &settings, entrance(), &layout);
        assert!(
            layout.room_count() >= settings.min_rooms as usize,
            "seed {seed}: {} rooms",
            layout.room_count()
        );
    }
}

#[test]
fn long_corridor_sweep_invariants() {
    // Long minimum corridors, also above `min_loop_length` (so a hallway-only loop back out
    // of the door it left by is shorter than a corridor may be), where rooms joining two
    // connectors of the same corridor network could close a short corridor into themselves.
    let catalog = RoomCatalog::default_catalog();
    for min_hallway_run in 6..=8 {
        for min_loop_length in [0, 10] {
            for seed in 0..250 {
                let settings = GenSettings {
                    min_hallway_run,
                    max_hallway_run: min_hallway_run + 4,
                    min_loop_length,
                    ..seeded(seed)
                };
                let layout = generate(&catalog, &settings, entrance());
                check_layout(&catalog, &settings, entrance(), &layout);
            }
        }
    }
}

#[test]
fn deterministic() {
    let catalog = RoomCatalog::default_catalog();
    for seed in [0, 1, 7, 12345, u64::MAX] {
        let a = generate(&catalog, &seeded(seed), entrance());
        let b = generate(&catalog, &seeded(seed), entrance());
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
    }
    // A random seed is reported and reproduces the layout.
    let random = generate(&catalog, &GenSettings::default(), entrance());
    let again = generate(&catalog, &seeded(random.seed), entrance());
    assert_eq!(format!("{random:?}"), format!("{again:?}"));
}

#[test]
fn different_seeds_differ() {
    let catalog = RoomCatalog::default_catalog();
    let a = generate(&catalog, &seeded(1), entrance());
    let b = generate(&catalog, &seeded(2), entrance());
    assert_ne!(format!("{:?}", a.rooms), format!("{:?}", b.rooms));
}

#[test]
fn limits_are_respected() {
    let catalog = RoomCatalog::default_catalog();
    let tight = [
        GenSettings {
            max_rooms: 5,
            min_rooms: 5,
            ..Default::default()
        },
        GenSettings {
            max_depth: 3,
            ..Default::default()
        },
        GenSettings {
            max_extent: UVec3::new(6, 2, 6),
            min_rooms: 3,
            ..Default::default()
        },
        GenSettings {
            cap_chance: 0.0,
            cap_chance_growth: 0.0,
            max_rooms: 120,
            ..Default::default()
        },
        GenSettings {
            cap_chance: 1.0,
            min_rooms: 1,
            ..Default::default()
        },
        GenSettings {
            keep_entrance_side_clear: false,
            ..Default::default()
        },
        GenSettings {
            loop_bias: 1.0,
            ..Default::default()
        },
        GenSettings {
            loop_bias: 1.0,
            max_extent: UVec3::new(12, 2, 12),
            ..Default::default()
        },
        GenSettings {
            max_pieces: 12,
            ..Default::default()
        },
        GenSettings {
            min_hallway_run: 0,
            max_hallway_run: 0,
            room_spacing: 0,
            ..Default::default()
        },
        GenSettings {
            min_hallway_run: 6,
            max_hallway_run: 6,
            room_spacing: 3,
            ..Default::default()
        },
        GenSettings {
            min_hallway_run: 1,
            max_hallway_run: 40,
            room_weight: 0.2,
            ..Default::default()
        },
        GenSettings {
            min_loop_length: 0,
            loop_bias: 1.0,
            ..Default::default()
        },
        GenSettings {
            min_loop_length: 24,
            loop_bias: 1.0,
            max_extent: UVec3::new(12, 2, 12),
            ..Default::default()
        },
        GenSettings {
            min_hallway_run: 0,
            max_hallway_run: 0,
            min_loop_length: 6,
            loop_bias: 1.0,
            ..Default::default()
        },
        GenSettings {
            room_spacing: u32::MAX,
            min_rooms: 1,
            ..Default::default()
        },
    ];
    for base in tight {
        for seed in 0..200 {
            let settings = GenSettings {
                seed: Some(seed),
                ..base.clone()
            };
            let layout = generate(&catalog, &settings, entrance());
            check_layout(&catalog, &settings, entrance(), &layout);
        }
    }
    // Always leaving connectors unconnected stops right after the first room (once
    // `min_rooms` is reached; the corridor leading to it is not pruned).
    let settings = GenSettings {
        seed: Some(3),
        cap_chance: 1.0,
        min_rooms: 1,
        ..Default::default()
    };
    assert_eq!(generate(&catalog, &settings, entrance()).room_count(), 1);
    // With max_rooms 5 and no random pruning below it, the station fills to 5.
    let settings = GenSettings {
        seed: Some(3),
        max_rooms: 5,
        min_rooms: 5,
        ..Default::default()
    };
    assert_eq!(generate(&catalog, &settings, entrance()).room_count(), 5);
}

#[test]
fn nothing_fits_caps_the_entrance() {
    let catalog = RoomCatalog::default_catalog();
    let settings = GenSettings {
        seed: Some(1),
        max_extent: UVec3::ZERO,
        ..Default::default()
    };
    let layout = generate(&catalog, &settings, entrance());
    assert!(layout.rooms.is_empty());
    assert_eq!(layout.doors.len(), 1);
    assert_eq!(
        layout.doors[0].state,
        DoorState::Capped {
            room: RoomRef::Entrance
        }
    );
}

#[test]
fn zero_limits_place_nothing() {
    let catalog = RoomCatalog::default_catalog();
    for settings in [
        GenSettings {
            max_rooms: 0,
            ..seeded(5)
        },
        GenSettings {
            max_depth: 0,
            ..seeded(5)
        },
        GenSettings {
            max_pieces: 0,
            ..seeded(5)
        },
    ] {
        let layout = generate(&catalog, &settings, entrance());
        check_layout(&catalog, &settings, entrance(), &layout);
        assert!(layout.rooms.is_empty(), "{settings:?}");
        assert_eq!(layout.doors.len(), 1);
        assert_eq!(
            layout.doors[0].state,
            DoorState::Capped {
                room: RoomRef::Entrance
            }
        );
    }
    // A limit of 1 still allows exactly the first room.
    let settings = GenSettings {
        max_depth: 1,
        ..seeded(5)
    };
    let layout = generate(&catalog, &settings, entrance());
    check_layout(&catalog, &settings, entrance(), &layout);
    assert_eq!(layout.rooms.len(), 1);
}

#[test]
fn zero_max_attempts_runs_once() {
    let catalog = RoomCatalog::default_catalog();
    for seed in 0..20 {
        let settings = GenSettings {
            max_attempts: 0,
            ..seeded(seed)
        };
        let layout = generate(&catalog, &settings, entrance());
        check_layout(&catalog, &settings, entrance(), &layout);
        assert!(!layout.rooms.is_empty());
        assert_eq!(layout.attempt, 0);
        let one = GenSettings {
            max_attempts: 1,
            ..seeded(seed)
        };
        assert_eq!(
            format!("{layout:?}"),
            format!("{:?}", generate(&catalog, &one, entrance()))
        );
    }
}

#[test]
fn base_seed_reproduces_retried_layouts() {
    // Usually too small to reach `min_rooms`, so every attempt runs and the biggest wins,
    // often a retry.
    let catalog = RoomCatalog::default_catalog();
    let tight = GenSettings {
        max_extent: UVec3::new(7, 2, 7),
        min_rooms: 20,
        ..Default::default()
    };
    let mut retried = 0;
    for seed in 0..200 {
        let settings = GenSettings {
            seed: Some(seed),
            ..tight.clone()
        };
        let layout = generate(&catalog, &settings, entrance());
        check_layout(&catalog, &settings, entrance(), &layout);
        assert_eq!(layout.seed, seed);
        assert!(layout.attempt < settings.max_attempts);
        if layout.room_count() < 20 && layout.attempt > 0 {
            retried += 1;
        }
        let again = generate(&catalog, &settings, entrance());
        assert_eq!(format!("{layout:?}"), format!("{again:?}"), "seed {seed}");
    }
    assert!(
        retried > 0,
        "no seed missed min_rooms and kept a retry: the test proves nothing"
    );
    // Same with a random base seed.
    for _ in 0..20 {
        let random = generate(&catalog, &tight, entrance());
        let again = generate(
            &catalog,
            &GenSettings {
                seed: Some(random.seed),
                ..tight.clone()
            },
            entrance(),
        );
        assert_eq!(format!("{random:?}"), format!("{again:?}"));
    }
}

#[test]
fn huge_extent_does_not_wrap() {
    let catalog = RoomCatalog::default_catalog();
    let clamped = GenSettings {
        max_extent: UVec3::splat(i32::MAX as u32),
        ..seeded(11)
    };
    let expected = generate(&catalog, &clamped, entrance());
    for max_extent in [
        UVec3::MAX,
        UVec3::splat(i32::MAX as u32 + 1),
        UVec3::new(u32::MAX, 4, u32::MAX),
    ] {
        let settings = GenSettings {
            max_extent,
            ..seeded(11)
        };
        let layout = generate(&catalog, &settings, entrance());
        check_layout(&catalog, &settings, entrance(), &layout);
        assert!(layout.room_count() >= settings.min_rooms as usize);
        if max_extent.y == u32::MAX {
            assert_eq!(format!("{layout:?}"), format!("{expected:?}"));
        }
    }
}

#[test]
fn one_doorway_per_face_sweep() {
    // Two rooms with connectors on one face must share a single Open doorway, never
    // leave one Capped each; `check_layout` asserts there is only one doorway per face.
    let catalog = RoomCatalog::default_catalog();
    for seed in 0..2000 {
        let settings = seeded(seed);
        let layout = generate(&catalog, &settings, entrance());
        check_layout(&catalog, &settings, entrance(), &layout);
    }
}

#[test]
fn single_dead_end_catalog_and_other_facings() {
    // A catalog of only stubs: one room, then done.
    let catalog = RoomCatalog::from_ron(
        r#"(rooms: [(name: "stub", kind: Hallway, size: (1, 1, 1), connectors: [(cell: (0, 0, 0), facing: PosX)])])"#,
    )
    .expect("valid");
    for facing in Facing::ALL {
        let entrance = Entrance {
            cell: IVec3::new(2, 1, -3),
            facing,
        };
        let settings = seeded(9);
        let layout = generate(&catalog, &settings, entrance);
        check_layout(&catalog, &settings, entrance, &layout);
        assert_eq!(layout.rooms.len(), 1);
        assert_eq!(layout.rooms[0].origin, entrance.cell + facing.offset());
    }
}

#[test]
fn default_settings_make_loops() {
    let catalog = RoomCatalog::default_catalog();
    let with_loops = (0..100)
        .filter(|&seed| generate(&catalog, &seeded(seed), entrance()).loop_count() > 0)
        .count();
    assert!(with_loops >= 60, "only {with_loops}/100 seeds have a loop");

    // Turning the bias off gives fewer loops.
    let no_bias = (0..100)
        .filter(|&seed| {
            let settings = GenSettings {
                loop_bias: 0.0,
                ..seeded(seed)
            };
            generate(&catalog, &settings, entrance()).loop_count() > 0
        })
        .count();
    assert!(no_bias < with_loops, "{no_bias} vs {with_loops}");
}

#[test]
fn loot_scales_with_chance() {
    let catalog = RoomCatalog::default_catalog();
    let count = |loot_chance: f32| -> usize {
        (0..50)
            .map(|seed| {
                let settings = GenSettings {
                    loot_chance,
                    loot_depth_bonus: 0.0,
                    ..seeded(seed)
                };
                generate(&catalog, &settings, entrance()).loot.len()
            })
            .sum()
    };
    assert_eq!(count(0.0), 0);
    assert!(count(1.0) > count(0.3));
}

// ---------------------------------------------------------------- Hallway runs

/// One side of an Open doorway: the entrance, or connector `connector` of piece `piece`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Entrance,
    Piece { piece: usize, connector: usize },
}

/// The shortest hallway-only path from one room-like doorway to another.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HallwayRun {
    /// The doorway (index into `StationLayout::doors`) the path starts at, on the side of
    /// `from`.
    pub from_door: usize,
    pub from: RoomRef,
    /// The doorway the path ends at, on the side of `to`.
    pub to_door: usize,
    pub to: RoomRef,
    /// Hallway cells walked in between (`0` for a doorway joining `from` and `to` directly).
    pub cells: u32,
}

/// Hallway cells walked through a hallway piece from one of its connector cells to another.
fn walk(a: IVec3, b: IVec3) -> u32 {
    (a - b).abs().element_sum().unsigned_abs() + 1
}

/// For every Open doorway between two hallway pieces that lies on a hallway-only loop, the
/// cells around the shortest such loop through it: the shortest hallway-only path from one
/// side to the other that doesn't cross the doorway itself, counted like [`hallway_runs`]
/// (every hallway cell on the loop once).
pub(crate) fn hallway_loops(catalog: &RoomCatalog, layout: &StationLayout) -> Vec<(usize, u32)> {
    let connectors: Vec<Vec<IVec3>> = layout
        .rooms
        .iter()
        .map(|r| r.connectors(catalog).map(|(cell, _)| cell).collect())
        .collect();
    let mut by_face: HashMap<(IVec3, Facing), (usize, usize)> = HashMap::new();
    for (piece, r) in layout.rooms.iter().enumerate() {
        for (connector, key) in r.connectors(catalog).enumerate() {
            by_face.insert(key, (piece, connector));
        }
    }
    let piece_at = |cell: IVec3, facing: Facing| by_face.get(&(cell, facing)).copied();
    let is_hallway = |p: usize| layout.rooms[p].kind == RoomKind::Hallway;
    // Per hallway connector in a doorway between two hallways: (door, other side).
    let mut link: HashMap<(usize, usize), (usize, (usize, usize))> = HashMap::new();
    let mut doors = Vec::new();
    for (k, door) in layout.doors.iter().enumerate() {
        let DoorState::Open {
            a: RoomRef::Room(_),
            ..
        } = door.state
        else {
            continue;
        };
        let (Some(a), Some(b)) = (
            piece_at(door.cell, door.facing),
            piece_at(door.other_cell(), door.facing.opposite()),
        ) else {
            panic!("doorway {door:?} is not on two connectors");
        };
        if is_hallway(a.0) && is_hallway(b.0) {
            link.insert(a, (k, b));
            link.insert(b, (k, a));
            doors.push((k, a, b));
        }
    }

    let mut out = Vec::new();
    for (k, a, b) in doors {
        // Dijkstra over the hallway connectors a path enters by, from `b` back to `a`.
        let mut best: HashMap<(usize, usize), u32> = HashMap::from([(b, 0)]);
        let mut heap = BinaryHeap::from([Reverse((0u32, b.0, b.1))]);
        let mut shortest: Option<u32> = None;
        while let Some(Reverse((d, h, c))) = heap.pop() {
            if best.get(&(h, c)).is_some_and(|&x| x < d) {
                continue;
            }
            for c2 in 0..connectors[h].len() {
                if c2 == c {
                    continue;
                }
                let nd = d + walk(connectors[h][c], connectors[h][c2]);
                if (h, c2) == a {
                    shortest = Some(shortest.map_or(nd, |s| s.min(nd)));
                    continue;
                }
                let Some(&(k2, next)) = link.get(&(h, c2)) else {
                    continue;
                };
                if k2 != k && best.get(&next).is_none_or(|&x| nd < x) {
                    best.insert(next, nd);
                    heap.push(Reverse((nd, next.0, next.1)));
                }
            }
        }
        if let Some(cells) = shortest {
            out.push((k, cells));
        }
    }
    out
}

/// For every Open doorway with a room (or the entrance) on one side, the shortest paths
/// through hallways only to every other doorway with a room (or the entrance) on the far
/// side. Rooms and the entrance end a path; hallway pieces count the cells walked between
/// the connectors used ([`walk`]).
pub(crate) fn hallway_runs(catalog: &RoomCatalog, layout: &StationLayout) -> Vec<HallwayRun> {
    let connectors: Vec<Vec<(IVec3, Facing)>> = layout
        .rooms
        .iter()
        .map(|r| r.connectors(catalog).collect())
        .collect();
    let mut by_face: HashMap<(IVec3, Facing), Side> = HashMap::new();
    for (piece, list) in connectors.iter().enumerate() {
        for (connector, &key) in list.iter().enumerate() {
            by_face.insert(key, Side::Piece { piece, connector });
        }
    }
    // Per Open doorway, its two sides; per connector, (door, other side).
    let mut sides = Vec::new();
    let mut link: HashMap<(usize, usize), (usize, Side)> = HashMap::new();
    for (k, door) in layout.doors.iter().enumerate() {
        let DoorState::Open { a, .. } = door.state else {
            continue;
        };
        let sa = match a {
            RoomRef::Entrance => Side::Entrance,
            RoomRef::Room(_) => by_face[&(door.cell, door.facing)],
        };
        let sb = by_face[&(door.other_cell(), door.facing.opposite())];
        for (x, y) in [(sa, sb), (sb, sa)] {
            if let Side::Piece { piece, connector } = x {
                link.insert((piece, connector), (k, y));
            }
        }
        sides.push((k, sa, sb));
    }
    let is_hallway = |s: Side| matches!(s, Side::Piece { piece, .. } if layout.rooms[piece].kind == RoomKind::Hallway);
    let room_ref = |s: Side| match s {
        Side::Entrance => RoomRef::Entrance,
        Side::Piece { piece, .. } => RoomRef::Room(piece),
    };

    let mut out = Vec::new();
    for &(k, sa, sb) in &sides {
        for (from, first) in [(sa, sb), (sb, sa)] {
            if is_hallway(from) {
                continue;
            }
            let Side::Piece { piece, connector } = first else {
                continue;
            };
            if !is_hallway(first) {
                out.push(HallwayRun {
                    from_door: k,
                    from: room_ref(from),
                    to_door: k,
                    to: room_ref(first),
                    cells: 0,
                });
                continue;
            }
            // Dijkstra over the hallway connectors a path enters by.
            let mut best: HashMap<(usize, usize), u32> = HashMap::from([((piece, connector), 0)]);
            let mut ends: HashMap<usize, (RoomRef, u32)> = HashMap::new();
            let mut heap = BinaryHeap::from([Reverse((0u32, piece, connector))]);
            while let Some(Reverse((d, h, c))) = heap.pop() {
                if best.get(&(h, c)).is_some_and(|&b| b < d) {
                    continue;
                }
                for (c2, &(cell, _)) in connectors[h].iter().enumerate() {
                    if c2 == c {
                        continue;
                    }
                    let nd = d + walk(connectors[h][c].0, cell);
                    let Some(&(k2, next)) = link.get(&(h, c2)) else {
                        continue;
                    };
                    match next {
                        Side::Piece { piece, connector } if is_hallway(next) => {
                            if best.get(&(piece, connector)).is_none_or(|&b| nd < b) {
                                best.insert((piece, connector), nd);
                                heap.push(Reverse((nd, piece, connector)));
                            }
                        }
                        // Back out through the door it started from: a hallway-only loop,
                        // bound by `min_loop_length`, not a corridor.
                        _ if k2 == k => {}
                        _ => {
                            let e = ends.entry(k2).or_insert((room_ref(next), nd));
                            e.1 = e.1.min(nd);
                        }
                    }
                }
            }
            let mut ends: Vec<_> = ends.into_iter().collect();
            ends.sort_unstable_by_key(|&(k2, _)| k2);
            for (to_door, (to, cells)) in ends {
                out.push(HallwayRun {
                    from_door: k,
                    from: room_ref(from),
                    to_door,
                    to,
                    cells,
                });
            }
        }
    }
    out
}

// ---------------------------------------------------------------- Stats

/// Prints typical stats. `cargo test -p planetes_station_gen --release stats -- --ignored
/// --nocapture`
#[test]
#[ignore = "prints stats only"]
fn stats() {
    let catalog = RoomCatalog::default_catalog();
    let start = std::time::Instant::now();
    let layouts: Vec<_> = (0..100)
        .map(|s| generate(&catalog, &seeded(s), entrance()))
        .collect();
    let elapsed = start.elapsed();

    let spread = |name: &str, mut v: Vec<usize>| {
        v.sort_unstable();
        let avg = v.iter().sum::<usize>() as f32 / v.len() as f32;
        println!(
            "{name:<16} min {:>4} median {:>4} max {:>4} avg {avg:>7.2}",
            v[0],
            v[v.len() / 2],
            v[v.len() - 1],
        );
    };
    spread("pieces", layouts.iter().map(|l| l.rooms.len()).collect());
    spread(
        "rooms",
        layouts.iter().map(StationLayout::room_count).collect(),
    );
    spread(
        "hallways",
        layouts.iter().map(StationLayout::hallway_count).collect(),
    );
    spread(
        "hallway cells",
        layouts
            .iter()
            .map(|l| {
                l.rooms
                    .iter()
                    .filter(|r| r.kind == RoomKind::Hallway)
                    .map(|r| r.cells().count())
                    .sum()
            })
            .collect(),
    );
    let extents: Vec<IVec3> = layouts
        .iter()
        .filter_map(StationLayout::bounds)
        .map(|(lo, hi)| hi - lo + IVec3::ONE)
        .collect();
    spread("bbox x", extents.iter().map(|e| e.x as usize).collect());
    spread("bbox z", extents.iter().map(|e| e.z as usize).collect());
    spread(
        "bbox x*z cells",
        extents.iter().map(|e| (e.x * e.z) as usize).collect(),
    );
    spread(
        "max depth",
        layouts
            .iter()
            .map(|l| l.rooms.iter().map(|r| r.depth).max().unwrap_or(0) as usize)
            .collect(),
    );
    spread(
        "caps",
        layouts
            .iter()
            .map(StationLayout::capped_door_count)
            .collect(),
    );
    spread(
        "loops",
        layouts.iter().map(StationLayout::loop_count).collect(),
    );
    spread("loot", layouts.iter().map(|l| l.loot.len()).collect());

    // Per room: the shortest hallway run to any other room.
    let mut shortest = Vec::new();
    let mut direct = 0;
    for l in &layouts {
        let runs = hallway_runs(&catalog, l);
        direct += runs
            .iter()
            .filter(|r| {
                r.cells == 0
                    && r.from_door == r.to_door
                    && matches!((r.from, r.to), (RoomRef::Room(_), RoomRef::Room(_)))
            })
            .count()
            / 2;
        for (i, _) in l
            .rooms
            .iter()
            .enumerate()
            .filter(|(_, r)| r.kind == RoomKind::Room)
        {
            let min = runs
                .iter()
                .filter(|r| {
                    r.from == RoomRef::Room(i) && matches!(r.to, RoomRef::Room(j) if j != i)
                })
                .map(|r| r.cells)
                .min();
            if let Some(min) = min {
                shortest.push(min as usize);
            }
        }
    }
    spread("shortest run", shortest.clone());
    println!(
        "shortest hallway run from a room to another room: avg {:.2}, rooms with a 0 run {}",
        shortest.iter().sum::<usize>() as f32 / shortest.len().max(1) as f32,
        shortest.iter().filter(|&&n| n == 0).count(),
    );
    println!("room-to-room doorways: {direct}");
    let hallways: usize = layouts.iter().map(StationLayout::hallway_count).sum();
    let pieces: usize = layouts.iter().map(|l| l.rooms.len()).sum();
    println!("hallway share {:.2}", hallways as f32 / pieces as f32);
    println!(
        "loops: {}% of seeds have one",
        layouts.iter().filter(|l| l.loop_count() > 0).count()
    );
    println!(
        "retried: {}% of seeds",
        layouts.iter().filter(|l| l.attempt > 0).count()
    );
    println!("time: {elapsed:?} for 100 seeds ({:?} each)", elapsed / 100);

    // 2x2 rings (of any pieces) over a wider sweep.
    let (mut rings, mut ringed) = (0, 0);
    for seed in 0..2000 {
        let n = tight_rings(&generate(&catalog, &seeded(seed), entrance())).len();
        rings += n;
        ringed += usize::from(n > 0);
    }
    println!("2x2 rings over 2000 seeds: {rings} in {ringed} seeds");
}

// ---------------------------------------------------------------- Tight rings

/// The minimum cell of every 2x2 window (in any axis plane) of occupied cells, of any piece
/// kinds and not all in one piece, whose four inner faces are all passable: inside one
/// piece or through an Open doorway. Each is a ring of four cells around a solid column.
pub(crate) fn tight_rings(layout: &StationLayout) -> Vec<IVec3> {
    let mut owner: HashMap<IVec3, usize> = HashMap::new();
    for (i, room) in layout.rooms.iter().enumerate() {
        owner.extend(room.cells().map(|c| (c, i)));
    }
    // Open faces, keyed by the cell on their minimum side and the axis they cross.
    let mut open: HashSet<(IVec3, IVec3)> = HashSet::new();
    for door in &layout.doors {
        if matches!(door.state, DoorState::Open { .. }) {
            let (a, b) = (door.cell, door.other_cell());
            open.insert((a.min(b), (b - a).abs()));
        }
    }
    let passable = |a: IVec3, axis: IVec3| match (owner.get(&a), owner.get(&(a + axis))) {
        (Some(p), Some(q)) => p == q || open.contains(&(a, axis)),
        _ => false,
    };
    let mut cells: Vec<IVec3> = owner.keys().copied().collect();
    cells.sort_unstable_by_key(|c| c.to_array());
    let mut out = Vec::new();
    for c in cells {
        for (u, v) in [
            (IVec3::X, IVec3::Z),
            (IVec3::X, IVec3::Y),
            (IVec3::Y, IVec3::Z),
        ] {
            let one_piece = [c + u, c + v, c + u + v]
                .iter()
                .all(|k| owner.get(k) == owner.get(&c));
            if !one_piece
                && passable(c, u)
                && passable(c, v)
                && passable(c + u, v)
                && passable(c + v, u)
            {
                out.push(c);
            }
        }
    }
    out
}
