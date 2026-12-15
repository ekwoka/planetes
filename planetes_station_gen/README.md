# planetes_station_gen

Procedural space-station interiors: rooms and hallways on a 3D cell grid, joined by doorways, grown outward from one entrance until every branch dead-ends (or loops back into another branch).

Room and hallway templates (size in cells, doorway connectors, weight, loot slots) come from a commented RON catalog; the default one is `assets/station/default.rooms.ron`, also embedded as `RoomCatalog::default_catalog()`.

```rust
use bevy_math::IVec3;
use planetes_station_gen::{Entrance, Facing, GenSettings, RoomCatalog, generate};

let catalog = RoomCatalog::default_catalog();
let settings = GenSettings { seed: Some(42), ..Default::default() };
let layout = generate(&catalog, &settings, Entrance { cell: IVec3::ZERO, facing: Facing::NegZ });
// layout.rooms (every placed piece), layout.doors (Open or Capped), layout.loot
```

Rooms are always separated by corridors: a `Room` never shares a doorway with another `Room`, every hallway path between two rooms (or a room and the entrance, or two doorways of the same room) is at least `min_hallway_run` hallway cells long, and rooms keep `room_spacing` cells apart on the grid. Corridors end in a room once they reach `max_hallway_run`, if one fits. `min_rooms`/`max_rooms` count `Room` pieces only; `max_pieces` caps hallways and rooms together. Hallways never close a loop shorter than `min_loop_length` hallway cells (at least 5), and no 2x2 window of cells spanning more than one piece (hallways, rooms or both) has all four inner faces passable, so there are no 2x2 rings of any pieces around a solid column.

Growth only opens doors: each connector either gets a piece, is joined by a later piece facing it (a loop), or is left unconnected. Once generation settles, every connector still unconnected gets a closed (`Capped`) door; that is the only place doors are closed.

Closed doors only mark the edge of the station: the cell behind a `Capped` door is never occupied by any piece. Two doorways that line up are always joined (Open), and no doorway ever faces another piece's plain wall. A placement must join every connector across its boundary; if such a forced join would break a rule (corridor runs, loop length, 2x2 rings), the piece is not placed there at all rather than left with an unjoined door.

The generator is pure and deterministic per seed; it doesn't touch `bevy_ecs`. With the `bevy` feature (default), `RoomCatalog` is an asset and `StationGenPlugin` registers a loader for `*.rooms.ron` files.

See the crate docs (`cargo doc -p planetes_station_gen --open`) for the grid and doorway conventions, the algorithm, and how to tune `GenSettings`. `cargo test -p planetes_station_gen --release stats -- --ignored --nocapture` prints typical numbers for the default settings.

Depends only on the Bevy subcrates it uses (`bevy_math`, plus `bevy_app`/`bevy_asset`/`bevy_reflect` for the `bevy` feature), not the `bevy` umbrella crate.
