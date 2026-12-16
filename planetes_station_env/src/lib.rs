//! What is *wrong* with each room of a generated station: its atmosphere, its hazards, and
//! which doors are welded shut. A pure post-pass over a
//! [`StationLayout`](planetes_station_gen::StationLayout), so the generator stays
//! geometry-only.
//!
//! The planner is pure (no `bevy_ecs`): give it the layout, the
//! [`RoomCatalog`](planetes_station_gen::RoomCatalog) it was generated from, [`EnvSettings`]
//! and a seed, and [`plan_env`] returns a [`StationEnv`].
//! Turning that into volumes, damage, door panels and lighting is up to the consumer.
//!
//! ```
//! use bevy_math::IVec3;
//! use planetes_station_env::{EnvSettings, plan_env};
//! use planetes_station_gen::{Entrance, Facing, GenSettings, RoomCatalog, generate};
//!
//! let catalog = RoomCatalog::default_catalog();
//! let gen_settings = GenSettings { seed: Some(42), ..Default::default() };
//! let entrance = Entrance { cell: IVec3::ZERO, facing: Facing::NegZ };
//! let layout = generate(&catalog, &gen_settings, entrance);
//!
//! let env = plan_env(&layout, &catalog, &EnvSettings::default(), layout.seed);
//! assert_eq!(env.rooms.len(), layout.rooms.len());
//! assert_eq!(env.doors.len(), layout.doors.len());
//! ```
//!
//! # Output
//!
//! [`StationEnv::rooms`] is parallel to `layout.rooms` (hallways included) and
//! [`StationEnv::doors`] to `layout.doors`. Each [`RoomEnv`] has an [`Atmosphere`], a list
//! of [`HazardSpawn`]s (cells on the piece's lowest floor, like loot) and a `sealed_off`
//! flag. Each [`DoorEnv`] mirrors its doorway: Open doorways stay [`DoorEnv::Open`] or
//! become [`DoorEnv::Sealed`]; Capped ones stay [`DoorEnv::Capped`].
//!
//! # Rules
//!
//! **Depth.** Everything scales with `PlacedRoom::depth` (Open-door steps from the
//! entrance; every hallway piece counts as a step). Pieces at depth `<=`
//! [`EnvSettings::safe_depth`] (at least 1, so the pieces next to the entrance always
//! qualify) are the **safe zone**: always Pressurized, no hazards, no sealed doors. Past
//! it, every chance is `base + bonus * (steps - 1)`, where `steps = depth - safe_depth`.
//!
//! **Hazards.** Every piece past the safe zone has `max_hazards_per_room` slots; each
//! spawns a hazard with the depth-scaled `hazard_chance` (times `hallway_hazard_scale` in
//! hallways). So deeper pieces have more hazards on average, up to the cap: that count is
//! the hazards' severity. A slot that hits picks a kind by weight among the ones the piece
//! allows:
//! - [`HazardSpawn::Breach`]: `Room` pieces only, at most one per room, on an outer wall face
//!   of the room's lowest floor: a face on the room's boundary with no doorway on it and no
//!   piece beyond it (the hull). A room without such a face gets no breach.
//! - [`HazardSpawn::LiveWire`]: any piece, on a free floor cell.
//! - [`HazardSpawn::LockedLocker`]: `Room` pieces with `loot_slots > 0` only, at most
//!   `loot_slots` per room, on a free floor cell.
//!
//! Live wires and lockers each take their own cell; a breach is on a wall and takes none.
//!
//! **Sealed doors** (cutter-gated). Every Open door between two pieces past the safe zone
//! rolls the depth-scaled `seal_chance` (at its shallower side's depth), in `layout.doors`
//! order. The entrance doorway is never sealed. A door that hits is only sealed if
//! - **loop door**: with it (and every door sealed so far) closed, every room is still
//!   reachable from the entrance through Open doors, apart from bonus rooms sealed earlier;
//!   or
//! - **bonus room** (with [`EnvSettings::seal_bonus_rooms`]): it is the only Open door of a
//!   dead-end `Room` piece with `loot_slots > 0`. That room alone is cut off, and gets
//!   [`RoomEnv::sealed_off`]: its loot is a bonus for a player with a cutter.
//!
//! Otherwise the door stays Open. So without a cutter, every room is reachable except
//! bonus rooms, and every bonus room is a single dead-end loot room behind one sealed door.
//! Nothing behind a sealed door is ever needed to reach anything else.
//!
//! **Atmosphere.** Sources first: a piece with a breach is Vacuum; a piece past the safe
//! zone also rolls a slow *leak* (`leak_chance`, depth-scaled) that makes it Thin. Then
//! vacuum spreads through Open doors (Sealed doors are pressure barriers):
//! - a hallway next to vacuum becomes Vacuum and passes it on, so a breach empties the
//!   whole corridor network around its room up to the next rooms;
//! - a `Room` next to vacuum becomes (at least) Thin and stops it: rooms hold some
//!   pressure;
//! - the safe zone is never touched: it stays Pressurized, as if behind an inner airlock.
//!
//! Thin never spreads. The result does not depend on the order sources are processed.
//!
//! # Determinism
//!
//! One [`StdRng`](rand::rngs::StdRng) seeded from `seed ^ ENV_SEED_SALT` drives every
//! roll, in a fixed order (hazards per piece, leaks per piece, then seals per door), so the
//! same layout, catalog, settings and seed always give the same environment. Pass
//! `layout.seed` to tie the environment to the layout; the salt keeps its stream apart from
//! the layout's and the loot's.
//!
//! # How to tune
//!
//! See [`EnvSettings`]. Rules of thumb:
//! - **Longer clean approach**: raise `safe_depth`.
//! - **More dangerous overall**: raise `hazard_chance`; **steeper with depth**: raise
//!   `hazard_depth_bonus`; **nastier worst case**: raise `max_hazards_per_room`.
//! - **More vacuum**: raise `breach_weight` (each breach floods the corridors around its
//!   room). **Atmosphere without visible hazards** (e.g. before tools exist): set the hazard
//!   weights other than `breach_weight` to 0, or rely on `leak_chance`.
//! - **More cutter use**: raise `seal_chance`/`seal_depth_bonus`. Stations with more loops
//!   (`GenSettings::loop_bias`) have more sealable loop doors. `seal_bonus_rooms = false`
//!   keeps every room reachable without a cutter.

mod env;
mod plan;
mod settings;
#[cfg(test)]
mod tests;

pub use env::{Atmosphere, DoorEnv, HazardSpawn, RoomEnv, StationEnv};
pub use plan::{ENV_SEED_SALT, plan_env};
pub use settings::EnvSettings;
