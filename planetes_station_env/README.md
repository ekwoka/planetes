# planetes_station_env

What is wrong with each room of a `planetes_station_gen` station: atmosphere, hazards and sealed doors. A pure post-pass over a `StationLayout`, so the generator stays geometry-only.

```rust
use planetes_station_env::{EnvSettings, plan_env};

let env = plan_env(&layout, &catalog, &EnvSettings::default(), layout.seed);
// env.rooms[i] belongs to layout.rooms[i]: atmosphere, hazards, sealed_off
// env.doors[i] belongs to layout.doors[i]: Open, Sealed or Capped
```

- **Safe zone**: pieces at depth `<= safe_depth` (at least 1) are always Pressurized, with no hazards and no sealed doors.
- **Hazards** (`Breach`, `LiveWire`, `LockedLocker`): per-piece slots that fill with a depth-scaled chance. Breaches go on an outer wall face without a doorway, in rooms only. Lockers only go in rooms with loot slots. Hallways only get live wires.
- **Sealed doors**: only on loop doors (every room stays reachable without them), or on the single door of a dead-end loot room, which then becomes a cutter-only bonus room (`RoomEnv::sealed_off`).
- **Atmosphere**: breached rooms are Vacuum, and leaks make a piece Thin. Vacuum floods hallways through Open doors, turns the rooms it reaches Thin, and stops at sealed doors and at the safe zone.

The planner is deterministic per seed (salted with `ENV_SEED_SALT`). See the crate docs (`cargo doc -p planetes_station_env --open`) for the exact rules and how to tune `EnvSettings`. `cargo test -p planetes_station_env --release stats -- --ignored --nocapture` prints typical numbers for the default settings.

Depends on `planetes_station_gen`, `bevy_math`, `serde` and `rand`, not the `bevy` umbrella crate.
