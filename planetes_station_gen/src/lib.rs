//! Procedural space-station interiors: rooms and hallways on a 3D cell grid, joined by
//! doorways, grown outward from one entrance until every branch dead-ends. Rooms are always
//! separated by corridors of hallway pieces and kept apart on the grid.
//!
//! The generator is pure (no `bevy_ecs`): give it a [`RoomCatalog`], [`GenSettings`] and an
//! [`Entrance`], and [`generate`] returns a [`StationLayout`] of [`PlacedRoom`]s,
//! [`Doorway`]s and [`LootSpawn`]s. Turning that into meshes, colliders and items is up to
//! the consumer.
//!
//! ```
//! use bevy_math::IVec3;
//! use planetes_station_gen::{Entrance, Facing, GenSettings, RoomCatalog, generate};
//!
//! let catalog = RoomCatalog::default_catalog();
//! let settings = GenSettings { seed: Some(42), ..Default::default() };
//! let entrance = Entrance { cell: IVec3::ZERO, facing: Facing::NegZ };
//! let layout = generate(&catalog, &settings, entrance);
//! assert_eq!(layout.seed, 42);
//! assert!(layout.room_count() >= settings.min_rooms as usize);
//! ```
//!
//! # Grid convention
//!
//! The world is a grid of cells addressed by [`IVec3`](bevy_math::IVec3), with Bevy's axes:
//! +Y up, -Z forward. Cell `c` spans `[c * cell_size, (c + 1) * cell_size)` on every axis, so
//! its floor is at `y = c.y * cell_size.y`. `cell_size` is the consumer's choice; see
//! [`cell_min`] and [`cell_floor_center`].
//!
//! A [`RoomDef`] has a `size` in cells and is written unrotated with its minimum cell at
//! local `(0, 0, 0)`. A [`PlacedRoom`] is that def turned by `quarter_turns` x 90 degrees
//! counter-clockwise seen from above (the sense of `Quat::from_rotation_y`, see
//! [`Facing::rotated`]), then moved so its minimum cell is `origin`; `size` is the rotated
//! size. To place a mesh authored for the unrotated def, rotate it about the footprint
//! center by `Quat::from_rotation_y(quarter_turns as f32 * FRAC_PI_2)`. Rooms never overlap.
//!
//! # Doorway convention
//!
//! A connector ([`ConnectorDef`]) is a wall face of one of a def's boundary cells: face
//! `facing` of local cell `cell`. Doorways are only on walls (no floors/ceilings). Two
//! connectors join when they are the same face seen from both sides: cell `a` facing `f`,
//! and cell `a + f.offset()` facing `f.opposite()`.
//!
//! Every connector of every placed room ends up in exactly one [`Doorway`]:
//! - [`DoorState::Open`] `{ a, b }` joins two spaces. `cell` is in `a` and `facing` points
//!   into `b`. The first doorway is always `Open { a: Entrance, b: Room(0) }` at
//!   [`Entrance::cell`]/[`Entrance::facing`].
//! - [`DoorState::Capped`] `{ room }` is a connector that got nothing: render a closed door.
//!   `cell` is in `room`, `facing` points out. The cell on the other side is never occupied
//!   by any piece: a closed door is always the edge of the station.
//!
//! There is at most one doorway per wall face. When two rooms have connectors on the same
//! face, they always share one Open doorway, and no connector ever faces another piece's
//! plain wall.
//!
//! # Algorithm
//!
//! Growth only ever opens doors. A connector is either attached to (a piece is placed
//! through it), joined (a later piece has a connector on the same face), or left
//! *unconnected*; doors are only closed at the very end, on whatever is still unconnected.
//!
//! Pieces come in two kinds, [`RoomKind::Hallway`] and [`RoomKind::Room`], and every
//! placement (attachment or join) obeys the **corridor rules**:
//! - a `Room` never shares a doorway with another `Room`;
//! - every path from a room's doorway to another room's (or the entrance's) that only goes
//!   through hallways walks at least `min_hallway_run` hallway cells, also when it leads
//!   back into the same room. Each unconnected connector knows its *run*: the hallway
//!   cells from the nearest room or the entrance to it, kept up to date as pieces are
//!   placed. A `Room` only fits where every connector it would attach to or join has a
//!   run of at least `min_hallway_run`, and where, for every two hallway connectors it
//!   would attach to or join, the shortest hallway-only path already between them (if
//!   any) is at least `min_hallway_run` cells: the room closes that path back into itself.
//!   A hallway only fits if, for every two connectors it would attach to or join, their
//!   runs plus the cells walked through it between them reach `min_hallway_run`. Every new
//!   path goes through the new piece, so checking these keeps the rule for the station;
//! - a `Room`'s box keeps `room_spacing` cells (on every axis, diagonals included) from
//!   every other `Room`'s box. Hallways may fill that gap, and may run flush along a
//!   room's wall without a door into it.
//!
//! and the **wall rule**: a placement joins every connector facing one of its own across
//! its boundary, and leaves no doorway facing a plain wall: none of its connectors may face
//! another piece's cell without a connector there, and no existing unconnected connector
//! may face one of its cells without a connector of the new piece there. Those joins are
//! forced: when one would break a corridor, loop or window rule, the piece doesn't go
//! there at all (it is never placed with the two doors left unjoined). So every connector
//! left unconnected faces a cell no piece occupies, and closed doors only mark the edge of
//! the station. A connector skipped by growth may only stay unconnected while nothing is
//! placed in front of it: any later piece there must join it.
//!
//! and the **loop rule**: every loop made of hallways only is at least `min_loop_length`
//! hallway cells around (at least 5, so never a ring of four cells around a 2x2 window,
//! which would leave a solid column in what looks like one bigger space). Hallways may
//! still run side by side; they just may not be connected into such a tight ring. A
//! hallway that would attach to or join two existing hallway connectors closes a loop
//! through itself: the cells walked through it between the two, plus the shortest
//! hallway-only path already between them. Every new loop goes through the new piece (and
//! a shortest loop never enters a piece twice), so checking that for every pair keeps the
//! rule for the station. Loops through a `Room` are not limited by `min_loop_length`: by
//! the corridor rules each hallway stretch of them holds at least `min_hallway_run`
//! hallway cells, also a loop that leaves a room and comes back into the same one
//! (whether a hallway or the room itself closed it).
//!
//! and the **window rule**: no placement completes a 2x2 window (in any axis plane) of
//! occupied cells, of any piece kinds and not all in one piece, whose four inner faces are
//! all passable (inside one piece, or an Open doorway). This is the 2x2 ring the loop rule
//! cannot see when it goes through a room, e.g. three hallway cells around the corner of a
//! 1x1 room with doors on two adjacent walls. Such a ring through the new piece crosses its
//! boundary through at least two doorways the placement opens, so only placements that
//! attach and join are checked, on the windows around those doorways.
//!
//! 1. Place a first piece in the cell in front of the entrance, attached by one of its
//!    connectors. The entrance counts as a room for the corridor rules, so with
//!    `min_hallway_run` above 0 this is a hallway. Its other connectors are unconnected;
//!    the ones facing a free cell form the *frontier*. With `max_rooms`, `max_pieces` or
//!    `max_depth` of 0, or if nothing fits, nothing is placed.
//! 2. Until the frontier is empty, take a random frontier connector that is still
//!    unconnected and either
//!    - **skip** it (leave it unconnected): when `max_rooms`, `max_pieces` or `max_depth`
//!      is reached, when no piece fits, or at random (pruning) with a chance that grows as
//!      the station fills up (`cap_chance`, `cap_chance_growth`, off below `min_rooms`). A
//!      skipped connector stays joinable, and by the wall rule any later piece in front of
//!      it must join it; or
//!    - **attach** a piece: every catalog def, in each of its 4 rotations, by each of its
//!      connectors that faces back, is a candidate if its footprint only covers free cells,
//!      keeps the station inside `max_extent` and keeps the wall, corridor, loop and window
//!      rules (with every join it would make). One is picked by
//!      catalog weight (each def gets its weight in total, however many ways it fits),
//!      scaled by `hallway_weight` / `room_weight`. `Room` weight ramps up (to 4x) as the
//!      connector's run goes from `min_hallway_run` to `max_hallway_run`; at or past
//!      `max_hallway_run`, only rooms are considered if any fits. While below `min_rooms`
//!      with nothing else left to grow, pieces that keep the station growing are preferred.
//! 3. When a piece is placed, each of its other connectors **joins** an unconnected
//!    connector of an existing room facing it across the same face (one Open doorway; this
//!    is how branches loop back into each other), whether that one was skipped or not
//!    tried yet. Otherwise it stays unconnected (by the wall rule it faces no piece), and
//!    joins the frontier if it faces a free cell. Joins only add doorways, so door
//!    distances only shrink and `max_depth` still holds.
//! 4. **Loop bias**: with chance `loop_bias` per placement, only the candidates that would
//!    join the most unconnected connectors are considered; if none join any, only the ones
//!    whose new connectors land next to another branch's unconnected connector (one bridging
//!    piece away from a loop, which a later piece or the bridging pass may close). Such a
//!    pair only counts if the loop it sets up could keep the loop rule: when both sides are
//!    hallways already linked by hallways, the existing path, the cells through the new
//!    piece and the bridge (1 cell, or 2 if the two face different cells) must reach
//!    `min_loop_length`. Otherwise the bias would steer toward rings that can never close.
//! 5. **Bridging pass**: once the frontier is empty, each connector growth skipped that is
//!    still unconnected is, with chance `loop_bias`, offered a piece that joins at least one
//!    other unconnected connector and leaves no new connector facing a free cell, if one
//!    fits. (Connectors growth never tried all face the entrance side, so this covers every
//!    unconnected connector a piece could still go in front of.) Reaching `max_rooms` does
//!    not stop bridging hallways.
//! 6. **Settle**: every connector still unconnected (skipped, or facing the entrance side)
//!    gets a [`DoorState::Capped`] doorway. This is the only place a door is closed, and by
//!    the wall rule each closed door faces a cell no piece occupies: the edge of the
//!    station, never a door between two pieces. If no room was placed, the entrance itself
//!    is the single
//!    `Capped { room: Entrance }` doorway.
//! 7. If a run ends with fewer than `min_rooms` rooms, it is retried with seeds derived
//!    from the base seed, for at most `max_attempts` runs in total; the first run that
//!    reaches `min_rooms` (or else the one with the most rooms) is returned.
//! 8. Depths are recomputed as the shortest Open-doorway distance, then loot is rolled:
//!    each of a room's `loot_slots` spawns with `loot_chance + loot_depth_bonus * (depth -
//!    1)`, on a random cell of the room's lowest floor.
//!
//! `min_rooms` and `max_rooms` count `Room` pieces only ([`StationLayout::room_count`]);
//! `max_pieces` caps all pieces, hallways included.
//!
//! Everything is driven by one seeded [`StdRng`](rand::rngs::StdRng) per attempt, so the
//! same base seed, catalog and settings always give the same layout. With `seed: None` a
//! random base seed is picked. [`StationLayout::seed`] is always the base seed, even when a
//! retry won ([`StationLayout::attempt`] says which), so feeding it back reproduces the
//! layout.
//!
//! # How to tune
//!
//! See [`GenSettings`] for every knob. Rules of thumb:
//! - **Bigger station**: raise `max_rooms` and `min_rooms`, lower `cap_chance_growth`, widen
//!   `max_extent`, and raise `max_pieces` and `max_depth` to match (every hallway piece is a
//!   piece and a door step). A run stops at whichever of `max_rooms`, `max_pieces`,
//!   `max_extent`, `max_depth` or random pruning bites first.
//! - **Smaller, sparser station with more varied rooms**: raise `cap_chance` /
//!   `cap_chance_growth` (more connectors left unconnected, so more closed doors); keep
//!   `min_rooms` as the floor you never want to go under.
//! - **Longer corridors between rooms**: raise `min_hallway_run` (hard minimum) and
//!   `max_hallway_run` (where a room becomes forced); lower `room_weight`. **Shorter**: the
//!   opposite. **Rooms further apart on the grid**: raise `room_spacing`.
//! - **Deeper, windier branches**: raise `max_depth` and `hallway_weight`, lower
//!   `cap_chance`. **Shallower, wider**: lower `max_depth`.
//! - **More loops**: raise `loop_bias` (up to 1) and tighten `max_extent` so branches run
//!   into each other, or lower `min_loop_length` (down to 5); catalogs with more 3- and
//!   4-connector pieces loop more. **Bigger circuits** (no short rings): raise
//!   `min_loop_length`.
//!   **Tree-like/maze**: `loop_bias = 0` (accidental joins still happen).
//! - **Corridor look**: the per-def `weight`s in the catalog: long straights versus 1-cell
//!   corners and junctions.
//! - **Loot**: `loot_chance` for the base rate, `loot_depth_bonus` to reward going deep,
//!   and per-def `loot_slots` in the catalog.
//!
//! # Catalog
//!
//! Defs come from a RON file; see `assets/station/default.rooms.ron` for a commented
//! example, embedded as [`RoomCatalog::default_catalog`]. [`RoomCatalog::validate`] lists
//! what is rejected. A catalog without 1-connector defs is allowed (connectors left
//! unconnected get closed doors, which end branches).
//!
//! # Bevy
//!
//! With the `bevy` feature (default), [`RoomCatalog`] is an `Asset` and
//! [`StationGenPlugin`] (or [`register`]) adds a loader for `*.rooms.ron` files.

mod catalog;
mod generate;
mod grid;
mod layout;
#[cfg(feature = "bevy")]
mod plugin;
mod settings;
#[cfg(test)]
mod tests;

pub use catalog::{
    CatalogError, ConnectorDef, DEFAULT_CATALOG_RON, RoomCatalog, RoomDef, RoomKind, RoomProblem,
};
pub use generate::generate;
pub use grid::{Facing, cell_floor_center, cell_min, rotate_cell, rotate_size};
pub use layout::{DoorState, Doorway, Entrance, LootSpawn, PlacedRoom, RoomRef, StationLayout};
#[cfg(feature = "bevy")]
pub use plugin::{RoomCatalogLoadError, RoomCatalogLoader, StationGenPlugin, register};
pub use settings::GenSettings;
