//! Generator output: placed rooms, doorways and loot spots.

use std::collections::VecDeque;

use bevy_math::{IVec3, UVec3, Vec3};

use crate::catalog::{RoomCatalog, RoomKind};
use crate::grid::{Facing, cell_floor_center};

/// The station's first doorway: on face `facing` of grid cell `cell`, which is OUTSIDE the
/// station (the landing pad side). The first room occupies `cell + facing.offset()`.
#[derive(Clone, Copy, Debug)]
pub struct Entrance {
    pub cell: IVec3,
    pub facing: Facing,
}

/// Which side of a doorway.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomRef {
    Entrance,
    Room(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoorState {
    /// Passable, joining two spaces.
    Open { a: RoomRef, b: RoomRef },
    /// A connector that got no room: rendered as a closed door, the edge of the station.
    /// The cell on the other side ([`Doorway::other_cell`]) is never occupied by any piece:
    /// two connectors on one face always share a single Open doorway, and no connector ever
    /// faces another piece's plain wall.
    Capped { room: RoomRef },
}

/// A doorway on face `facing` of world cell `cell` (`cell` belongs to one of the joined
/// rooms; each doorway appears exactly once).
///
/// There is at most one doorway per wall face, and every connector of every placed room is
/// in exactly one doorway: an Open one accounts for the connectors on both of its sides, a
/// Capped one for its room's connector only.
///
/// Exactly which side: for [`DoorState::Open`] `{ a, b }`, `cell` is `a`'s cell and `facing`
/// points from `a` into `b` (when `a` is [`RoomRef::Entrance`], `cell` is
/// [`Entrance::cell`]). For [`DoorState::Capped`], `cell` is the capped room's cell and
/// `facing` points out of it.
#[derive(Clone, Copy, Debug)]
pub struct Doorway {
    pub cell: IVec3,
    pub facing: Facing,
    pub state: DoorState,
}

impl Doorway {
    /// The cell on the other side of the doorway.
    pub fn other_cell(&self) -> IVec3 {
        self.cell + self.facing.offset()
    }

    /// World-space center of the doorway's threshold (on the floor, in the middle of the
    /// shared wall).
    pub fn floor_center(&self, cell_size: Vec3) -> Vec3 {
        cell_floor_center(self.cell, cell_size) + self.facing.offset().as_vec3() * cell_size * 0.5
    }
}

/// A room placed in the world grid.
#[derive(Clone, Debug)]
pub struct PlacedRoom {
    /// Index into `RoomCatalog::rooms`.
    pub def: usize,
    pub kind: RoomKind,
    /// Minimum (world grid) cell of the rotated footprint.
    pub origin: IVec3,
    /// Rotated size in cells.
    pub size: UVec3,
    pub quarter_turns: u8,
    /// Door steps from the entrance (first room = 1), along the shortest path through Open
    /// doorways.
    pub depth: u32,
}

impl PlacedRoom {
    /// Every world cell of the footprint.
    pub fn cells(&self) -> impl Iterator<Item = IVec3> + '_ {
        let size = self.size.as_ivec3();
        (0..size.y).flat_map(move |y| {
            (0..size.z)
                .flat_map(move |z| (0..size.x).map(move |x| self.origin + IVec3::new(x, y, z)))
        })
    }

    pub fn contains(&self, cell: IVec3) -> bool {
        let rel = cell - self.origin;
        rel.cmpge(IVec3::ZERO).all() && rel.cmplt(self.size.as_ivec3()).all()
    }

    /// One past the maximum cell of the footprint.
    pub fn end(&self) -> IVec3 {
        self.origin + self.size.as_ivec3()
    }

    /// World cells and facings of this room's connectors, in the def's connector order.
    /// `catalog` must be the one the layout was generated from.
    pub fn connectors<'a>(
        &'a self,
        catalog: &'a RoomCatalog,
    ) -> impl Iterator<Item = (IVec3, Facing)> + 'a {
        catalog.rooms[self.def]
            .rotated_connectors(self.quarter_turns)
            .map(|c| (self.origin + c.cell.as_ivec3(), c.facing))
    }
}

/// A suggested loot spot: somewhere on the floor of world cell `cell` in room `room`.
/// Loot cells are always on the room's lowest floor.
#[derive(Clone, Copy, Debug)]
pub struct LootSpawn {
    pub room: usize,
    pub cell: IVec3,
    pub depth: u32,
}

#[derive(Clone, Debug, Default)]
pub struct StationLayout {
    /// The base seed: `GenSettings::seed`, or the random one picked when that is `None`.
    /// Log it: passing it back (with the same catalog and settings) reproduces this layout,
    /// even when it came from a retry.
    pub seed: u64,
    /// Which attempt (0-based) produced this layout. Retries run with seeds derived from
    /// `seed`, see `GenSettings::max_attempts`. Informational only.
    pub attempt: u32,
    pub rooms: Vec<PlacedRoom>,
    pub doors: Vec<Doorway>,
    pub loot: Vec<LootSpawn>,
}

impl StationLayout {
    /// The room covering `cell`, if any. Linear scan.
    pub fn room_at(&self, cell: IVec3) -> Option<usize> {
        self.rooms.iter().position(|r| r.contains(cell))
    }

    /// Number of placed pieces of kind [`RoomKind::Room`] (what `GenSettings::min_rooms` and
    /// `max_rooms` count).
    pub fn room_count(&self) -> usize {
        self.rooms
            .iter()
            .filter(|r| r.kind == RoomKind::Room)
            .count()
    }

    /// Number of placed pieces of kind [`RoomKind::Hallway`].
    pub fn hallway_count(&self) -> usize {
        self.rooms.len() - self.room_count()
    }

    /// Number of Open doorways (including the entrance).
    pub fn open_door_count(&self) -> usize {
        self.doors
            .iter()
            .filter(|d| matches!(d.state, DoorState::Open { .. }))
            .count()
    }

    /// Number of Capped doorways.
    pub fn capped_door_count(&self) -> usize {
        self.doors.len() - self.open_door_count()
    }

    /// Number of independent loops in the Open-doorway graph (entrance + rooms as nodes).
    /// The graph is connected, so this is `open doors - rooms`. `0` means tree-like.
    pub fn loop_count(&self) -> usize {
        self.open_door_count().saturating_sub(self.rooms.len())
    }

    /// Inclusive minimum and maximum cells of all rooms, or `None` when there are none.
    pub fn bounds(&self) -> Option<(IVec3, IVec3)> {
        self.rooms.iter().fold(None, |acc, r| {
            let (lo, hi) = (r.origin, r.end() - IVec3::ONE);
            Some(acc.map_or((lo, hi), |(a, b): (IVec3, IVec3)| (a.min(lo), b.max(hi))))
        })
    }

    /// Room indices adjacent to `room` through Open doorways (the entrance is skipped).
    pub fn neighbors(&self, room: usize) -> impl Iterator<Item = usize> + '_ {
        self.doors.iter().filter_map(move |d| match d.state {
            DoorState::Open {
                a: RoomRef::Room(a),
                b: RoomRef::Room(b),
            } if a == room => Some(b),
            DoorState::Open {
                a: RoomRef::Room(a),
                b: RoomRef::Room(b),
            } if b == room => Some(a),
            _ => None,
        })
    }

    /// Shortest Open-doorway distance from the entrance for every room (first room = 1),
    /// or `None` for unreachable rooms (never produced by [`generate`](crate::generate)).
    pub fn door_distances(&self) -> Vec<Option<u32>> {
        let mut dist = vec![None; self.rooms.len()];
        let mut queue = VecDeque::new();
        for d in &self.doors {
            if let DoorState::Open { a, b } = d.state {
                for (x, y) in [(a, b), (b, a)] {
                    if let (RoomRef::Entrance, RoomRef::Room(r)) = (x, y)
                        && dist[r].is_none()
                    {
                        dist[r] = Some(1);
                        queue.push_back(r);
                    }
                }
            }
        }
        while let Some(r) = queue.pop_front() {
            let next = dist[r].map_or(1, |d| d + 1);
            for n in self.neighbors(r).collect::<Vec<_>>() {
                if dist[n].is_none() {
                    dist[n] = Some(next);
                    queue.push_back(n);
                }
            }
        }
        dist
    }
}
