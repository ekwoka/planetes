//! The planner: hazards, sealed doors, then atmosphere.

use std::collections::{HashMap, HashSet, VecDeque};

use bevy_math::IVec3;
use planetes_station_gen::{DoorState, Facing, RoomCatalog, RoomKind, RoomRef, StationLayout};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

use crate::env::{Atmosphere, DoorEnv, HazardSpawn, RoomEnv, StationEnv, reachable};
use crate::settings::EnvSettings;

/// XORed into the seed passed to [`plan_env`], so the environment rolls don't repeat the
/// layout's (or the loot's) random stream when fed the same `StationLayout::seed`.
pub const ENV_SEED_SALT: u64 = 0xE1A7_5EED_DEAD_A100;

/// Plans the environment of `layout`. `catalog` must be the one the layout was generated
/// from. Pass `layout.seed` (or any per-run seed) as `seed`; it is salted with
/// [`ENV_SEED_SALT`] internally. The same layout, catalog, settings and seed always give the
/// same [`StationEnv`].
///
/// Runs, in order (see the crate docs for each rule):
/// 1. hazards per piece, in `layout.rooms` order;
/// 2. leaks per piece, in the same order;
/// 3. sealed doors, in `layout.doors` order;
/// 4. atmosphere propagation from breached and leaking pieces.
pub fn plan_env(
    layout: &StationLayout,
    catalog: &RoomCatalog,
    settings: &EnvSettings,
    seed: u64,
) -> StationEnv {
    let mut rng = StdRng::seed_from_u64(seed ^ ENV_SEED_SALT);
    // Every piece starts pressurized; step 4 works out the real atmosphere.
    let mut rooms: Vec<RoomEnv> = vec![RoomEnv::new(Atmosphere::Pressurized); layout.rooms.len()];

    // ---------------------------------------------------------------- 1. Hazards
    let occupied: HashMap<IVec3, usize> = layout
        .rooms
        .iter()
        .enumerate()
        .flat_map(|(i, r)| r.cells().map(move |c| (c, i)))
        .collect();
    let door_faces: HashSet<(IVec3, Facing)> = layout
        .doors
        .iter()
        .flat_map(|d| [(d.cell, d.facing), (d.other_cell(), d.facing.opposite())])
        .collect();
    for (i, env) in rooms.iter_mut().enumerate() {
        env.hazards = roll_hazards(
            i,
            layout,
            catalog,
            settings,
            &occupied,
            &door_faces,
            &mut rng,
        );
    }

    // ---------------------------------------------------------------- 2. Leaks
    let leaking: Vec<bool> = layout
        .rooms
        .iter()
        .map(|room| {
            let chance =
                settings.chance(settings.leak_chance, settings.leak_depth_bonus, room.depth);
            chance > 0.0 && rng.random::<f32>() < chance
        })
        .collect();

    // ---------------------------------------------------------------- 3. Sealed doors
    let doors = seal_doors(layout, catalog, settings, &mut rng);
    let passable = |d: usize| doors[d] == DoorEnv::Open;
    for (room, reached) in rooms.iter_mut().zip(reachable(layout, passable)) {
        room.sealed_off = !reached;
    }

    // ---------------------------------------------------------------- 4. Atmosphere
    let atmosphere = propagate(layout, settings, &rooms, &leaking, &doors);
    for (room, atmosphere) in rooms.iter_mut().zip(atmosphere) {
        room.atmosphere = atmosphere;
    }

    StationEnv { rooms, doors }
}

/// Rolls the hazards of piece `i`: `max_hazards_per_room` slots, each spawning with the
/// depth-scaled chance (scaled down in hallways) and picking a kind by weight among the
/// kinds the piece still allows (a slot with no allowed kind spawns nothing).
fn roll_hazards(
    i: usize,
    layout: &StationLayout,
    catalog: &RoomCatalog,
    settings: &EnvSettings,
    occupied: &HashMap<IVec3, usize>,
    door_faces: &HashSet<(IVec3, Facing)>,
    rng: &mut StdRng,
) -> Vec<HazardSpawn> {
    let room = &layout.rooms[i];
    let mut chance = settings.chance(
        settings.hazard_chance,
        settings.hazard_depth_bonus,
        room.depth,
    );
    let is_room = room.kind == RoomKind::Room;
    if !is_room {
        chance = (chance * settings.hallway_hazard_scale.max(0.0)).min(1.0);
    }
    if chance <= 0.0 {
        return Vec::new();
    }
    let loot_slots = catalog.rooms.get(room.def).map_or(0, |d| d.loot_slots);

    // Free cells on the lowest floor, and outer wall faces there without a doorway.
    let mut free: Vec<IVec3> = room.cells().filter(|c| c.y == room.origin.y).collect();
    let breach_faces: Vec<(IVec3, Facing)> = if is_room {
        free.iter()
            .flat_map(|&c| Facing::ALL.map(|f| (c, f)))
            .filter(|&(c, f)| {
                let beyond = c + f.offset();
                !room.contains(beyond)
                    && !occupied.contains_key(&beyond)
                    && !door_faces.contains(&(c, f))
            })
            .collect()
    } else {
        Vec::new()
    };

    let mut hazards = Vec::new();
    let mut lockers = 0;
    let mut breached = false;
    for _ in 0..settings.max_hazards_per_room {
        if rng.random::<f32>() >= chance {
            continue;
        }
        let weights = [
            // Breach
            if is_room && !breached && !breach_faces.is_empty() {
                settings.breach_weight
            } else {
                0.0
            },
            // Live wire
            if free.is_empty() {
                0.0
            } else {
                settings.live_wire_weight
            },
            // Locker
            if is_room && lockers < loot_slots && !free.is_empty() {
                settings.locker_weight
            } else {
                0.0
            },
        ]
        .map(|w| if w.is_finite() { w.max(0.0) } else { 0.0 });
        let total: f32 = weights.iter().sum();
        if total <= 0.0 {
            continue;
        }
        let mut pick = rng.random::<f32>() * total;
        let kind = weights
            .iter()
            .position(|&w| {
                pick -= w;
                w > 0.0 && pick < 0.0
            })
            // Float rounding can leave `pick` at ~0 past the end: take the last allowed.
            .unwrap_or_else(|| weights.iter().rposition(|&w| w > 0.0).unwrap_or(1));
        match kind {
            0 => {
                let (cell, facing) = breach_faces[rng.random_range(0..breach_faces.len())];
                breached = true;
                hazards.push(HazardSpawn::Breach { cell, facing });
            }
            1 => {
                let cell = free.remove(rng.random_range(0..free.len()));
                hazards.push(HazardSpawn::LiveWire { cell });
            }
            _ => {
                let cell = free.remove(rng.random_range(0..free.len()));
                lockers += 1;
                hazards.push(HazardSpawn::LockedLocker { cell });
            }
        }
    }
    hazards
}

/// The sealing rule. Every Open door between two pieces past the safe zone rolls the
/// depth-scaled seal chance (at its shallower side's depth), in `layout.doors` order. A door
/// that hits is sealed only if, with it and every door sealed before it closed,
/// - every room is still reachable from the entrance, except bonus rooms sealed earlier
///   (the door is on a loop), or
/// - with `seal_bonus_rooms`, one side is a dead-end `Room` with `loot_slots > 0` whose only
///   Open door is this one; it becomes a bonus room.
///
/// Entrance doors and Capped doors are never sealed.
fn seal_doors(
    layout: &StationLayout,
    catalog: &RoomCatalog,
    settings: &EnvSettings,
    rng: &mut StdRng,
) -> Vec<DoorEnv> {
    let mut doors: Vec<DoorEnv> = layout
        .doors
        .iter()
        .map(|d| match d.state {
            DoorState::Open { .. } => DoorEnv::Open,
            DoorState::Capped { .. } => DoorEnv::Capped,
        })
        .collect();

    // Open-door degree of every piece, the entrance door included.
    let mut degree = vec![0u32; layout.rooms.len()];
    for d in &layout.doors {
        if let DoorState::Open { a, b } = d.state {
            for side in [a, b] {
                if let RoomRef::Room(r) = side {
                    degree[r] += 1;
                }
            }
        }
    }
    let is_bonus_candidate = |r: usize| {
        let room = &layout.rooms[r];
        room.kind == RoomKind::Room
            && degree[r] == 1
            && catalog
                .rooms
                .get(room.def)
                .is_some_and(|d| d.loot_slots > 0)
    };

    let mut bonus = vec![false; layout.rooms.len()];
    for (i, door) in layout.doors.iter().enumerate() {
        let DoorState::Open {
            a: RoomRef::Room(a),
            b: RoomRef::Room(b),
        } = door.state
        else {
            continue;
        };
        let depth = layout.rooms[a].depth.min(layout.rooms[b].depth);
        let chance = settings.chance(settings.seal_chance, settings.seal_depth_bonus, depth);
        if chance <= 0.0 || rng.random::<f32>() >= chance {
            continue;
        }

        let still_open = |d: usize| d != i && doors[d] == DoorEnv::Open;
        let reached = reachable(layout, still_open);
        if reached.iter().zip(&bonus).all(|(&r, &b)| r || b) {
            doors[i] = DoorEnv::Sealed;
        } else if settings.seal_bonus_rooms
            && let Some(leaf) = [a, b].into_iter().find(|&r| is_bonus_candidate(r))
        {
            doors[i] = DoorEnv::Sealed;
            bonus[leaf] = true;
        }
    }
    doors
}

/// The atmosphere model. Sources: a piece with a breach is Vacuum; a leaking piece is at
/// least Thin. Vacuum then spreads through Open (not Sealed) doors:
/// - into a hallway: it becomes Vacuum and spreads on (hallways are open ducts);
/// - into a `Room`: it becomes at least Thin and stops there (a room holds some pressure);
/// - never into the safe zone, which is always Pressurized (an inner airlock).
///
/// Thin never spreads.
fn propagate(
    layout: &StationLayout,
    settings: &EnvSettings,
    rooms: &[RoomEnv],
    leaking: &[bool],
    doors: &[DoorEnv],
) -> Vec<Atmosphere> {
    let n = layout.rooms.len();
    let mut adjacency = vec![Vec::new(); n];
    for (d, door) in layout.doors.iter().enumerate() {
        if doors[d] != DoorEnv::Open {
            continue;
        }
        if let DoorState::Open {
            a: RoomRef::Room(a),
            b: RoomRef::Room(b),
        } = door.state
        {
            adjacency[a].push(b);
            adjacency[b].push(a);
        }
    }

    let mut atmosphere = vec![Atmosphere::Pressurized; n];
    let mut queue = VecDeque::new();
    for i in 0..n {
        if settings.is_safe(layout.rooms[i].depth) {
            continue;
        }
        if rooms[i]
            .hazards
            .iter()
            .any(|h| matches!(h, HazardSpawn::Breach { .. }))
        {
            atmosphere[i] = Atmosphere::Vacuum;
            queue.push_back(i);
        } else if leaking[i] {
            atmosphere[i] = Atmosphere::Thin;
        }
    }
    while let Some(r) = queue.pop_front() {
        for &next in &adjacency[r] {
            let room = &layout.rooms[next];
            if settings.is_safe(room.depth) || atmosphere[next] == Atmosphere::Vacuum {
                continue;
            }
            if room.kind == RoomKind::Hallway {
                atmosphere[next] = Atmosphere::Vacuum;
                queue.push_back(next);
            } else {
                atmosphere[next] = atmosphere[next].max(Atmosphere::Thin);
            }
        }
    }
    atmosphere
}
