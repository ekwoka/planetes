//! Planner output: per-room atmosphere and hazards, per-doorway state.

use std::collections::VecDeque;

use bevy_math::IVec3;
use planetes_station_gen::{DoorState, Facing, RoomRef, StationLayout};
use serde::{Deserialize, Serialize};

/// The air in a room. Ordered from best to worst: `Pressurized < Thin < Vacuum`, so the
/// worse of two is their `max`.
///
/// Deliberately has no `Default`: "no atmosphere given" must never silently mean
/// breathable. Say which one you mean; a place outside every room is
/// [`Atmosphere::Vacuum`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Atmosphere {
    /// Breathable: no oxygen drain (or a refill).
    Pressurized,
    /// Leaking or bordering vacuum: reduced drain.
    Thin,
    /// Full oxygen drain.
    Vacuum,
}

/// Something dangerous (or locked) in a room. Every cell is a world grid cell of the room it
/// belongs to, on that room's lowest floor (like loot cells).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HazardSpawn {
    /// A hull breach on face `facing` of `cell`: an outer wall of the room (the cell beyond
    /// is not occupied by any piece) without a doorway. Vents its room to vacuum; a patch
    /// kit seals it. Only in pieces of kind `Room`, at most one per room.
    Breach { cell: IVec3, facing: Facing },
    /// Exposed live wiring somewhere in `cell`: a damage volume. The scanner reveals it; the
    /// cutter can cut its junction. In rooms and hallways.
    LiveWire { cell: IVec3 },
    /// A locker with a cuttable lock in `cell`, holding loot. Only in rooms with
    /// `loot_slots > 0`, and never more lockers than loot slots.
    LockedLocker { cell: IVec3 },
}

impl HazardSpawn {
    /// The cell the hazard is in.
    pub fn cell(&self) -> IVec3 {
        match *self {
            Self::Breach { cell, .. } | Self::LiveWire { cell } | Self::LockedLocker { cell } => {
                cell
            }
        }
    }
}

/// What is wrong with one placed piece (room or hallway).
///
/// No `Default`, for the same reason as [`Atmosphere`]: use [`RoomEnv::new`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoomEnv {
    pub atmosphere: Atmosphere,
    pub hazards: Vec<HazardSpawn>,
    /// Only reachable from the entrance through a [`DoorEnv::Sealed`] door: a bonus room
    /// for players carrying a cutter. See the crate docs' sealing rule.
    pub sealed_off: bool,
}

impl RoomEnv {
    /// A room with `atmosphere`, no hazards, not sealed off.
    pub const fn new(atmosphere: Atmosphere) -> Self {
        Self {
            atmosphere,
            hazards: Vec::new(),
            sealed_off: false,
        }
    }
}

/// The state of one doorway, mirroring [`DoorState`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DoorEnv {
    /// An Open doorway left passable.
    Open,
    /// An Open doorway welded shut: the cutter opens it. Blocks air like a wall until then.
    Sealed,
    /// A Capped doorway (the station's edge), unchanged.
    Capped,
}

/// The environment of a [`StationLayout`]: `rooms[i]` belongs to `layout.rooms[i]` and
/// `doors[i]` to `layout.doors[i]`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StationEnv {
    pub rooms: Vec<RoomEnv>,
    pub doors: Vec<DoorEnv>,
}

impl StationEnv {
    /// Total hazards over all rooms.
    pub fn hazard_count(&self) -> usize {
        self.rooms.iter().map(|r| r.hazards.len()).sum()
    }

    /// Number of [`DoorEnv::Sealed`] doors.
    pub fn sealed_count(&self) -> usize {
        self.doors.iter().filter(|d| **d == DoorEnv::Sealed).count()
    }

    /// Number of rooms with `atmosphere`.
    pub fn atmosphere_count(&self, atmosphere: Atmosphere) -> usize {
        self.rooms
            .iter()
            .filter(|r| r.atmosphere == atmosphere)
            .count()
    }

    /// For every room of `layout`, whether it can be reached from the entrance through
    /// Open doors only (no cutter). `layout` must be the one this env was planned for.
    pub fn reachable(&self, layout: &StationLayout) -> Vec<bool> {
        reachable(layout, |door| {
            self.doors.get(door) != Some(&DoorEnv::Sealed)
        })
    }
}

/// For every room, whether the entrance reaches it through Open doorways for which
/// `passable(door index)` holds.
pub(crate) fn reachable(layout: &StationLayout, passable: impl Fn(usize) -> bool) -> Vec<bool> {
    let mut adjacency = vec![Vec::new(); layout.rooms.len()];
    let mut seen = vec![false; layout.rooms.len()];
    let mut queue = VecDeque::new();
    for (i, door) in layout.doors.iter().enumerate() {
        let DoorState::Open { a, b } = door.state else {
            continue;
        };
        if !passable(i) {
            continue;
        }
        match (a, b) {
            (RoomRef::Room(a), RoomRef::Room(b)) => {
                adjacency[a].push(b);
                adjacency[b].push(a);
            }
            (RoomRef::Entrance, RoomRef::Room(r)) | (RoomRef::Room(r), RoomRef::Entrance) => {
                if !seen[r] {
                    seen[r] = true;
                    queue.push_back(r);
                }
            }
            (RoomRef::Entrance, RoomRef::Entrance) => {}
        }
    }
    while let Some(r) = queue.pop_front() {
        for &n in &adjacency[r] {
            if !seen[n] {
                seen[n] = true;
                queue.push_back(n);
            }
        }
    }
    seen
}
