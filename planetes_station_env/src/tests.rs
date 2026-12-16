use std::collections::HashSet;

use bevy_math::IVec3;
use planetes_station_gen::{
    DoorState, Entrance, Facing, GenSettings, RoomCatalog, RoomKind, RoomRef, StationLayout,
    generate,
};

use crate::*;

const SEEDS: u64 = 100;

fn layout(catalog: &RoomCatalog, seed: u64) -> StationLayout {
    let settings = GenSettings {
        seed: Some(seed),
        ..Default::default()
    };
    let entrance = Entrance {
        cell: IVec3::new(0, 0, 4),
        facing: Facing::NegZ,
    };
    generate(catalog, &settings, entrance)
}

/// Every default-catalog layout over `SEEDS` seeds.
fn layouts(catalog: &RoomCatalog) -> Vec<StationLayout> {
    (0..SEEDS).map(|s| layout(catalog, s)).collect()
}

/// Settings that make every rule fire a lot.
fn harsh() -> EnvSettings {
    EnvSettings {
        hazard_chance: 0.6,
        hazard_depth_bonus: 0.05,
        hallway_hazard_scale: 1.0,
        leak_chance: 0.3,
        seal_chance: 0.8,
        seal_depth_bonus: 0.1,
        ..Default::default()
    }
}

/// Open-door room pairs, with door index, skipping sealed ones if `env` is given.
fn open_edges<'a>(
    layout: &'a StationLayout,
    env: Option<&'a StationEnv>,
) -> impl Iterator<Item = (usize, usize, usize)> + 'a {
    layout.doors.iter().enumerate().filter_map(move |(i, d)| {
        if env.is_some_and(|e| e.doors[i] != DoorEnv::Open) {
            return None;
        }
        match d.state {
            DoorState::Open {
                a: RoomRef::Room(a),
                b: RoomRef::Room(b),
            } => Some((i, a, b)),
            _ => None,
        }
    })
}

#[test]
fn deterministic_per_seed() {
    let catalog = RoomCatalog::default_catalog();
    for settings in [EnvSettings::default(), harsh()] {
        let mut differs = 0;
        for l in layouts(&catalog).iter().take(30) {
            let a = plan_env(l, &catalog, &settings, l.seed);
            let b = plan_env(l, &catalog, &settings, l.seed);
            assert_eq!(a, b, "seed {}", l.seed);
            if plan_env(l, &catalog, &settings, l.seed ^ 1) != a {
                differs += 1;
            }
        }
        assert!(differs > 20, "the seed barely matters: {differs}/30");
    }
}

#[test]
fn vectors_are_parallel_to_the_layout() {
    let catalog = RoomCatalog::default_catalog();
    for l in layouts(&catalog) {
        let env = plan_env(&l, &catalog, &harsh(), l.seed);
        assert_eq!(env.rooms.len(), l.rooms.len());
        assert_eq!(env.doors.len(), l.doors.len());
        for (door, state) in l.doors.iter().zip(&env.doors) {
            match door.state {
                DoorState::Capped { .. } => assert_eq!(*state, DoorEnv::Capped),
                DoorState::Open { a, b } => {
                    assert_ne!(*state, DoorEnv::Capped);
                    if a == RoomRef::Entrance || b == RoomRef::Entrance {
                        assert_eq!(*state, DoorEnv::Open, "entrance sealed");
                    }
                }
            }
        }
        // Every hazard is inside its own piece, on its lowest floor.
        for (room, re) in l.rooms.iter().zip(&env.rooms) {
            for h in &re.hazards {
                assert!(room.contains(h.cell()), "{h:?} outside {room:?}");
                assert_eq!(h.cell().y, room.origin.y);
            }
        }
    }
    // An empty layout plans an empty env.
    let empty = StationLayout::default();
    assert_eq!(
        plan_env(&empty, &catalog, &EnvSettings::default(), 0),
        StationEnv::default()
    );
}

#[test]
fn safe_zone_is_clean() {
    let catalog = RoomCatalog::default_catalog();
    let zero = EnvSettings {
        safe_depth: 0,
        ..harsh()
    };
    for settings in [EnvSettings::default(), harsh(), zero] {
        let safe = settings.safe_depth.max(1);
        for l in layouts(&catalog) {
            let env = plan_env(&l, &catalog, &settings, l.seed);
            for (i, (room, re)) in l.rooms.iter().zip(&env.rooms).enumerate() {
                if room.depth <= safe {
                    assert_eq!(
                        re.atmosphere,
                        Atmosphere::Pressurized,
                        "seed {} room {i}",
                        l.seed
                    );
                    assert!(re.hazards.is_empty(), "seed {} room {i}", l.seed);
                    assert!(!re.sealed_off);
                }
            }
            for (d, a, b) in open_edges(&l, None) {
                if l.rooms[a].depth.min(l.rooms[b].depth) <= safe {
                    assert_eq!(env.doors[d], DoorEnv::Open);
                }
            }
        }
    }
}

#[test]
fn sealed_doors_keep_the_reachability_rule() {
    let catalog = RoomCatalog::default_catalog();
    let no_bonus = EnvSettings {
        seal_bonus_rooms: false,
        ..harsh()
    };
    let (mut sealed, mut bonus) = (0, 0);
    for settings in [EnvSettings::default(), harsh(), no_bonus] {
        for l in layouts(&catalog) {
            let env = plan_env(&l, &catalog, &settings, l.seed);
            let reached = env.reachable(&l);
            sealed += env.sealed_count();
            for (i, room) in l.rooms.iter().enumerate() {
                assert_eq!(env.rooms[i].sealed_off, !reached[i]);
                if reached[i] {
                    continue;
                }
                bonus += 1;
                // A bonus room: a dead-end loot `Room` whose only Open door is sealed.
                assert!(
                    settings.seal_bonus_rooms,
                    "seed {} room {i} cut off",
                    l.seed
                );
                assert_eq!(room.kind, RoomKind::Room);
                assert!(catalog.rooms[room.def].loot_slots > 0);
                let doors: Vec<usize> = l
                    .doors
                    .iter()
                    .enumerate()
                    .filter(|(_, d)| match d.state {
                        DoorState::Open { a, b } => a == RoomRef::Room(i) || b == RoomRef::Room(i),
                        DoorState::Capped { .. } => false,
                    })
                    .map(|(d, _)| d)
                    .collect();
                assert_eq!(doors.len(), 1, "seed {} room {i}", l.seed);
                assert_eq!(env.doors[doors[0]], DoorEnv::Sealed);
            }
            // With a cutter (every door passable), everything is reachable.
            assert!(l.door_distances().iter().all(Option::is_some));
        }
    }
    assert!(
        sealed > 0 && bonus > 0,
        "rule never exercised: {sealed} sealed, {bonus} bonus"
    );
}

#[test]
fn hazards_rise_with_depth() {
    let catalog = RoomCatalog::default_catalog();
    let settings = EnvSettings::default();
    let safe = settings.safe_depth();
    // Hazards per Room piece, by depth step past the safe zone: shallow vs deep thirds.
    let mut by_step: Vec<(u32, usize)> = Vec::new();
    for l in layouts(&catalog) {
        let env = plan_env(&l, &catalog, &settings, l.seed);
        for (room, re) in l.rooms.iter().zip(&env.rooms) {
            if room.kind == RoomKind::Room && room.depth > safe {
                by_step.push((room.depth - safe, re.hazards.len()));
            }
        }
    }
    by_step.sort_unstable();
    let third = by_step.len() / 3;
    let avg = |s: &[(u32, usize)]| s.iter().map(|x| x.1).sum::<usize>() as f32 / s.len() as f32;
    let (shallow, deep) = (
        avg(&by_step[..third]),
        avg(&by_step[by_step.len() - third..]),
    );
    assert!(
        deep > shallow * 1.3,
        "shallow {shallow:.2} vs deep {deep:.2} hazards per room"
    );
}

#[test]
fn hazard_kinds_follow_the_rules() {
    let catalog = RoomCatalog::default_catalog();
    let mut breaches = 0;
    for l in layouts(&catalog) {
        let env = plan_env(&l, &catalog, &harsh(), l.seed);
        let door_faces: HashSet<(IVec3, Facing)> = l
            .doors
            .iter()
            .flat_map(|d| [(d.cell, d.facing), (d.other_cell(), d.facing.opposite())])
            .collect();
        for (room, re) in l.rooms.iter().zip(&env.rooms) {
            let mut cells = HashSet::new();
            let (mut room_breaches, mut lockers) = (0, 0);
            for h in &re.hazards {
                match *h {
                    HazardSpawn::Breach { cell, facing } => {
                        breaches += 1;
                        room_breaches += 1;
                        assert_eq!(room.kind, RoomKind::Room, "breach in a hallway");
                        let beyond = cell + facing.offset();
                        assert!(!room.contains(beyond), "breach on an inner face");
                        assert_eq!(l.room_at(beyond), None, "breach into another piece");
                        assert!(!door_faces.contains(&(cell, facing)), "breach on a door");
                    }
                    HazardSpawn::LiveWire { cell } => assert!(cells.insert(cell)),
                    HazardSpawn::LockedLocker { cell } => {
                        lockers += 1;
                        assert!(cells.insert(cell));
                        assert_eq!(room.kind, RoomKind::Room);
                    }
                }
            }
            assert!(room_breaches <= 1);
            assert!(lockers <= catalog.rooms[room.def].loot_slots);
            assert!(re.hazards.len() <= harsh().max_hazards_per_room as usize);
        }
    }
    assert!(breaches > 0);
}

#[test]
fn atmosphere_follows_the_model() {
    let catalog = RoomCatalog::default_catalog();
    let mut vacuum_hallways = 0;
    for settings in [EnvSettings::default(), harsh()] {
        for l in layouts(&catalog) {
            let env = plan_env(&l, &catalog, &settings, l.seed);
            let breached = |i: usize| {
                env.rooms[i]
                    .hazards
                    .iter()
                    .any(|h| matches!(h, HazardSpawn::Breach { .. }))
            };
            for (i, re) in env.rooms.iter().enumerate() {
                if breached(i) {
                    assert_eq!(re.atmosphere, Atmosphere::Vacuum);
                }
                // Vacuum without a breach only in hallways, fed by a vacuum neighbor.
                if re.atmosphere == Atmosphere::Vacuum && !breached(i) {
                    assert_eq!(l.rooms[i].kind, RoomKind::Hallway);
                    vacuum_hallways += 1;
                    let fed = open_edges(&l, Some(&env)).any(|(_, a, b)| {
                        (a == i && env.rooms[b].atmosphere == Atmosphere::Vacuum)
                            || (b == i && env.rooms[a].atmosphere == Atmosphere::Vacuum)
                    });
                    assert!(fed, "seed {} piece {i}: vacuum from nowhere", l.seed);
                }
            }
            // Vacuum spreads through every Open door out of the safe zone: fully into
            // hallways, at least Thin into rooms. Sealed doors are barriers.
            for (_, a, b) in open_edges(&l, Some(&env)) {
                for (from, to) in [(a, b), (b, a)] {
                    if env.rooms[from].atmosphere != Atmosphere::Vacuum
                        || settings.is_safe(l.rooms[to].depth)
                    {
                        continue;
                    }
                    let min = match l.rooms[to].kind {
                        RoomKind::Hallway => Atmosphere::Vacuum,
                        RoomKind::Room => Atmosphere::Thin,
                    };
                    assert!(env.rooms[to].atmosphere >= min, "seed {}", l.seed);
                }
            }
        }
    }
    assert!(vacuum_hallways > 0);
}

#[test]
fn env_round_trips_through_ron() {
    let catalog = RoomCatalog::default_catalog();
    let l = layout(&catalog, 7);
    let env = plan_env(&l, &catalog, &harsh(), l.seed);
    let text = ron::to_string(&env).expect("serialize");
    let back: StationEnv = ron::from_str(&text).expect("deserialize");
    assert_eq!(back, env);
    let settings: EnvSettings = ron::from_str("(safe_depth: 5)").expect("settings");
    assert_eq!(settings.safe_depth, 5);
    assert_eq!(settings.seal_chance, EnvSettings::default().seal_chance);
}

/// Prints typical stats. `cargo test -p planetes_station_env --release stats -- --ignored
/// --nocapture`
#[test]
#[ignore = "prints stats only"]
fn stats() {
    let catalog = RoomCatalog::default_catalog();
    let settings = EnvSettings::default();
    let layouts = layouts(&catalog);
    let start = std::time::Instant::now();
    let envs: Vec<_> = layouts
        .iter()
        .map(|l| plan_env(l, &catalog, &settings, l.seed))
        .collect();
    let elapsed = start.elapsed();

    let spread = |name: &str, mut v: Vec<usize>| {
        v.sort_unstable();
        let avg = v.iter().sum::<usize>() as f32 / v.len() as f32;
        println!(
            "{name:<20} min {:>4} median {:>4} max {:>4} avg {avg:>7.2}",
            v[0],
            v[v.len() / 2],
            v[v.len() - 1],
        );
    };
    let count = |f: &dyn Fn(&StationLayout, &StationEnv) -> usize| -> Vec<usize> {
        layouts.iter().zip(&envs).map(|(l, e)| f(l, e)).collect()
    };
    spread("pieces", count(&|l, _| l.rooms.len()));
    spread(
        "max depth",
        count(&|l, _| l.rooms.iter().map(|r| r.depth as usize).max().unwrap_or(0)),
    );
    spread("hazards", count(&|_, e| e.hazard_count()));
    let kind = |k: fn(&HazardSpawn) -> bool| {
        move |_: &StationLayout, e: &StationEnv| {
            e.rooms
                .iter()
                .flat_map(|r| &r.hazards)
                .filter(|h| k(h))
                .count()
        }
    };
    spread(
        "breaches",
        count(&kind(|h| matches!(h, HazardSpawn::Breach { .. }))),
    );
    spread(
        "live wires",
        count(&kind(|h| matches!(h, HazardSpawn::LiveWire { .. }))),
    );
    spread(
        "lockers",
        count(&kind(|h| matches!(h, HazardSpawn::LockedLocker { .. }))),
    );
    spread(
        "vacuum pieces",
        count(&|_, e| e.atmosphere_count(Atmosphere::Vacuum)),
    );
    spread(
        "thin pieces",
        count(&|_, e| e.atmosphere_count(Atmosphere::Thin)),
    );
    spread("sealed doors", count(&|_, e| e.sealed_count()));
    spread(
        "bonus rooms",
        count(&|_, e| e.rooms.iter().filter(|r| r.sealed_off).count()),
    );

    // Hazards per Room piece by depth.
    let mut by_depth: std::collections::BTreeMap<u32, (usize, usize)> = Default::default();
    for (l, e) in layouts.iter().zip(&envs) {
        for (room, re) in l.rooms.iter().zip(&e.rooms) {
            if room.kind == RoomKind::Room {
                let entry = by_depth.entry(room.depth / 4 * 4).or_default();
                entry.0 += 1;
                entry.1 += re.hazards.len();
            }
        }
    }
    for (depth, (rooms, hazards)) in by_depth {
        println!(
            "rooms at depth {depth:>2}-{:<2}: {rooms:>4}, {:.2} hazards each",
            depth + 3,
            hazards as f32 / rooms as f32
        );
    }
    println!(
        "planning time: {:?} total, {:?} per station",
        elapsed,
        elapsed / layouts.len() as u32
    );
}
