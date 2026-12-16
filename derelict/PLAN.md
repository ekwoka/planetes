# DERELICT: Implementation Plan

This plan slices the derelict vertical slice into crates and milestones. [README.md](README.md) is the design pitch. This file decides **what gets built, where it lives, and in what order**.

## Where we are

Already working in the sandbox (`src/`, `planetes_station_gen`, `planetes_character`):

- A first-person `bevy_ahoy` character with `Interact`, pull/drop/throw (`planetes_character`).
- Physical props: `PickupItem` (≤ 10 kg) and `HeavyProp` (≥ 60 kg), held via avian_pickup, with hold/push-limit tuning, pickup targeting and floating labels (`src/props.rs`, `hold.rs`, `push_limit.rs`, `pickup_target.rs`, `labels.rs`).
- Procedural station layouts (`planetes_station_gen`): pure, deterministic per seed, with per-room `depth` and `LootSpawn`s.
- Gray-box station geometry, a landing pad, a regenerate button, a minimap and fall reset (`src/station.rs`, `minimap.rs`, `fall_reset.rs`).
- Seeded loot placement (`plan_loot`), which rolls the item catalog's station loot table by room depth and spawns each item as a prop carrying `WorldItem`, with name/rarity/value labels.

Still missing for the slice: items as data, inventory, a run loop with extraction and death, persistence, an economy, oxygen/suit vitals, hazards and tools.

### Screenshots

#### Current state

One run of the loop, all taken with `planetes_capture` (station seed 22):

| | |
|---|---|
| ![The hub: the stash grid, the next run's loadout and the market column](docs/screenshots/hub-loadout.png) | ![The landing pad: the ship on the back of the pad, its opening and the cargo hold's marked floor](docs/screenshots/landing-pad.png) |
| **1. Hub:** stash, next-run loadout, market column, Deploy. | **2. Ship on the pad:** the ship you arrive in and leave with; drop loot in its cargo hold. |
| ![The whole station for seed 22 from straight above, lamps colored by atmosphere, the ship at the bottom](docs/screenshots/station-overview.png) | ![An observation room from above with its loot and their labels](docs/screenshots/loot-room.png) |
| **3. Station:** generated on Deploy, lamps colored by air (white, amber, red). | **4. Loot:** labelled with name, rarity and value; a locked locker and a sealed door. |
| ![The survival HUD in a vented room: O2 low, AIR VACUUM, the suit leaking, a hull breach](docs/screenshots/hud-o2.png) | ![The inventory screen over the run: a cutter in the hands, tools on the belt, a backpack of loot](docs/screenshots/inventory.png) |
| **5. Hazards and O2:** a hull breach vents the room; the HUD counts the air down. | **6. Inventory:** hands, belt, back, pockets and the bag. |
| ![The hub's SELL tab: a quoted selection with per-unit prices falling as the batch grows](docs/screenshots/quick-sell.png) | |
| **7. Quick-sell:** bank the loot, sell it in the hub; dumping a lot pushes the price down. | |

#### Regenerating them

Every screenshot in this file is refreshed by one script, run from anywhere (it opens a window per capture and takes a few minutes):

```sh
derelict/docs/screenshots/regenerate.sh
```

It builds `derelict`, then runs each capture below in turn with a scratch `PLANETES_PROFILE` in a temp dir, so your real save is never read or written. The individual commands are listed with each milestone's shots and in the script.

The station shots use a fixed seed (22). The overview, loot room and depth shots:

```sh
DERELICT_AUTODEPLOY=1 PLANETES_SEED=22 PLANETES_NO_CEILINGS=1 PLANETES_SHOW_ALL_LABELS=1 \
PLANETES_CAPTURE_SCRIPT=derelict/docs/screenshots/plan.capture.ron \
cargo run -p derelict
```

`DERELICT_AUTODEPLOY=1` deploys a run at startup with that seed (DERELICT only generates the station when a run deploys), and the shots wait until it has and its loot has settled. `PLANETES_NO_CEILINGS=1` leaves out the ceilings so the overhead shots can see into the rooms, and `PLANETES_SHOW_ALL_LABELS=1` shows every item's and hazard's label rather than only the one the player aims at (labels show through walls). The camera poses are in [`docs/screenshots/plan.capture.ron`](docs/screenshots/plan.capture.ron).

| | |
|---|---|
| ![The whole generated station from straight above, the ship on the landing pad at the bottom](docs/screenshots/station-overview.png) | ![The station at an angle from behind the ship on the pad: corridors, rooms and lamps](docs/screenshots/station-depth.png) |
| **Overview:** the station for seed 22 from straight above (top is -Z), the ship on the landing pad at the bottom, item and hazard labels over the rooms. | **Depth:** corridors, rooms, door frames, closed doors (red) and room lamps (colored by atmosphere, see D4), from behind the ship on the pad. |
| ![An observation room from above with its loot and their labels](docs/screenshots/loot-room.png) | |
| **Loot room:** an observation room with loot rolled from the item catalog, labelled with name, rarity and value, plus a locked locker and a sealed door. | |

The ship and pad have their own shots under [D3](#d3-run-loop-ship-hold-extraction-death-persistence), the station's environment (atmosphere, hazards, sealed doors) under [D4](#d4-oxygen--atmosphere).

## Design decisions (locked)

| Area | Decision |
|---|---|
| **Inventory** | Hybrid. Small and medium items stow into **grid containers** (Tarkov-style w×h footprints, rotatable). Suit pockets are a fixed grid, and **bags/backpacks** are equippable items that carry their own grid. Items that are too large, or that don't fit, stay **physical** and are carried by hand (or pushed, if heavy) to extraction. |
| **Extraction** | **Ship hold on the landing pad.** The ship docked at the pad has a hold volume. Physical items dropped inside are banked when you leave. Leaving with the ship *is* extraction, and the ship is a safe zone. |
| **Economy (slice)** | **Quick-sell only**, against a **dynamic market**. Prices react to what you sell and recover/drift once per completed run (**per-run tick**). Crafting, auction and storefront are planned (crate seams and data shapes) but not built in the slice. Base materials quick-sell; crafted items and gear will later go to auction/storefront. |
| **Threats** | **Oxygen/suit timer** and **environmental hazards**. No AI enemies, no station-wide clock in the slice. |
| **Weapons** | **Tools first**: cutter/torch, scanner, patch kit. Later combat uses `avian_bullet_trajectory` ballistics, built on the same equipment/use pipeline as the tools. |

## Crate map

Rules, matching `planetes_station_gen`:

- **Rules live in pure crates.** Those crates have no ECS, are deterministic, and are unit-testable without an `App`. An optional `bevy` feature adds `Asset`/`Reflect`/loaders.
- **Bevy crates are thin adapters**: components, systems, input and UI over the pure rules.
- **Reusable `planetes_*` crates** must make sense for NAVIGATOR, FOUNDRY and the final game. Anything that only makes sense for this prototype goes in `derelict`.
- Library crates depend on Bevy subcrates rather than the `bevy` umbrella where practical.
- **The sandbox (`src/`) stays a testbed.** It consumes the same crates, so code moves *out* of it, not into `derelict`.

```
                         ┌───────────────────────────── pure (no ECS) ─────────────────────────────┐
                         │                                                                        │
                         │  planetes_items ◄──── planetes_inventory                               │
                         │       ▲   ▲                                                             │
                         │       │   └───────── planetes_market                                   │
                         │       │                                                                │
                         │  planetes_station_gen ◄── planetes_station_env                          │
                         │                                                                        │
                         └────────────────────────────────────────────────────────────────────────┘
                                 ▲                ▲                     ▲
 ┌──────────────── bevy ─────────┼────────────────┼─────────────────────┼──────────────────────────┐
 │                               │                │                     │                          │
 │  planetes_ui (theme, widgets, meters, labels, interaction prompt)                               │
 │  planetes_props ──────────────┘ (item → prop)  │                     │                          │
 │  planetes_station (gray-box builder) ──────────┴─────────────────────┘                          │
 │  planetes_vitals (O2 / health / suit, atmosphere volumes)                                       │
 │  planetes_equipment (hands, slots, Use/AltUse, charge) ──► planetes_character                    │
 │                                                                                                 │
 │  derelict  (game: run state machine, ship hold, hub, quick-sell, tools, hazards, HUD, saves)    │
 │  planetes_sandbox (src/, testbed)                                                               │
 └─────────────────────────────────────────────────────────────────────────────────────────────────┘
```

### Pure crates

#### `planetes_items` (new)
The item catalog and loot tables, as data. It is shared by every prototype.

- `ItemCatalog`: a RON asset (`assets/items/*.items.ron`), validated on load like `RoomCatalog`.
- `ItemDef`:
  - `id`, `name`, `category` (`Material`, `Component`, `Data`, `Consumable`, `Tool`, `Container`, `Gear`, plus later `Weapon` and `Ammo`)
  - `rarity`, `base_value`, `mass`
  - `size: Option<UVec2>` grid footprint. `None` means hand-carry only.
  - `stack: u16`
  - `prop`: a key into the prop shapes that `planetes_props` renders.
  - Optional `container: UVec2` for bags, and `tool`/`consumable` params.
  - `tags` for market/crafting buckets.
- `ItemInstance`:
  - `def`, `count`
  - `state` (charge/fuel/condition), as a small enum or map rather than per-tool structs
  - `uid: ItemUid`, deterministic from (run seed, spawn index), per the README's networking note
- `LootTable`: weighted entries with depth/rarity curves, stored **inside the catalog file** (`loot_tables`) so one validation pass covers them. `roll(&catalog, &table, depth, rng, uids) -> Vec<ItemInstance>`. ✅ Built.
  - `depth` is `planetes_station_gen`'s room depth, which counts every hallway piece as a step: loot spawns land at about 2–33 (median ~12). The default curves are tuned over that range: mostly common near the entrance, uncommon common by mid-station, and rare/exotic meaningful past ~25. The big hauls are gated by `min_depth` (server rack 8, reactor core 14).
- **Out of bounds:** where items are in the world, ECS, prices that change (market), and recipes (crafting, later).
- **Tests:** catalog validation (unknown ids, zero sizes, a bag whose own footprint isn't smaller than its grid) and loot rolls that are reproducible per seed with correct depth weighting. Whether a bag fits a *particular* grid (pockets, another bag) depends on that grid, so it's checked at placement, not in the catalog.

#### `planetes_inventory` (new)
Grid containers and their rules.

- `Grid { size: UVec2, placements: Vec<Placement> }` where `Placement { item: ItemInstance, pos: UVec2, rotated: bool }`.
- Operations: `fits`, `place`, `remove`, `move_within`, `auto_place` (first-fit, then try rotation), `merge_stack`, `split_stack`.
- `Loadout`: fixed slots (`pockets: Grid`, `back: Option<Bag>`, `hands`, `tool_belt: [Option<ItemInstance>; 3]`). **Bag contents are not stored in `ItemInstance`:** only *empty* bags may be placed in a grid, so the one bag with contents is the equipped one, held as `Bag { item, grid }`. A full bag dropped into the world keeps its `Bag` as a component next to the prop. ✅ Built.
  - `stow` returns `Ok(Stowed::All)`, `Ok(Stowed::Partial(rest))` (some topped up existing stacks; the stow bridge leaves `rest` in the world), or `Err(Rejected)`, which always means nothing changed. A uid is never in the loadout twice (`stow`, `equip_back` and the slot setters reject duplicates).
- Rules:
  - A bag holding items can't be stowed in another grid; empty it first. This avoids recursion and keeps the UI simple.
  - Total mass is computed across the loadout and drives encumbrance.
- `Stash`: the hub's large grid, using the same type.
- **Out of bounds:** UI, ECS, and physical props.
- **Tests:** placement, collision and rotation edge cases; stack merge/split; nested-bag rejection; mass totals; `auto_place` determinism.

#### `planetes_market` (new)
A dynamic price model.

- `MarketState { items, tags, ticks, revision }`: price indices per item id and per tag bucket (sorted maps). An item with no index of its own falls back to its tags, so new items get sensible prices. ✅ Built.
- `quote(state, settings, &[SaleLine]) -> Quote`: per-line prices with **sale pressure inside the batch**. The 10th identical item sells for less than the 1st, so dumping lowers your own price. The market is **id-based** and knows no catalog: a `SaleLine` is a `MarketItem { id, base_value, tags }` times a count, built from anything that implements `Priced`.
  - The optional `items` feature implements `Priced` for `planetes_items::ItemDef` (a third crate couldn't: orphan rule) and adds `sale_lines(&catalog, &[ItemInstance])`: one line per instance, in order. Charge is priced in: tools and multi-use consumables sell at `base_value × (0.5 + 0.5 × charge_fraction)`, while sale pressure stays per item id.
- `commit(state, sale)` applies the pressure to the index.
- `tick(state, rng)`, once per completed run (extract **or** death): mean-revert toward 1.0, plus seeded drift. This is the seam where outside influence (other players) will later feed in: `tick` will take an extra `external: &[PricePressure]`.
- Future (not slice): `Listing`/`Storefront` types and auction resolution on `tick`.
- **Out of bounds:** credits/wallet (that's profile data in `derelict`), UI, crafting.
- **Tests:** batch pressure is monotone, recovery converges, ticks are deterministic per seed, and unknown items fall back to their tag bucket.

#### `planetes_station_env` (new)
What's *wrong* with each room. It is a pure post-pass over a `StationLayout`, so the generator stays geometry-only.

- `plan_env(layout, catalog, &EnvSettings, seed) -> StationEnv`
- `RoomEnv { atmosphere: Pressurized | Thin | Vacuum, hazards: Vec<HazardSpawn> }`. `Atmosphere` has no `Default`, so "unspecified" can never silently mean breathable; outside every room is Vacuum (as in `planetes_vitals`).
- Pure: it depends on `planetes_station_gen` with `default-features = false` (no `bevy` asset/loader feature).
- `DoorEnv { Open | Sealed }`: welded doors that the cutter opens. These only go on `Open` doorways, never on `Capped` ones, since capped doors face empty space.
- `HazardSpawn` kinds:
  - `Breach { cell, facing }`: vents its room over time; the patch kit seals it.
  - `LiveWire { cell }`: a damage volume; the scanner reveals it and the cutter can cut its junction.
  - `LockedLocker { cell }`: loot behind a cuttable lock.
- Rules:
  - Severity scales with `depth`, like `loot_depth_bonus`.
  - Rooms with depth ≤ 1 and the entrance are always pressurized.
  - Vacuum is contiguous through open doors unless a door is sealed.
  - Sealed doors never cut off the *only* path to a loot room unless the run's loadout has a cutter. Alternatively, never on the shortest path from the entrance (see open questions).
- **Out of bounds:** meshes, damage numbers, ECS.
- **Tests:** determinism per seed, depth scaling, connectivity (every room reachable without a cutter, or the chosen rule), and no hazards in the entrance room.

`planetes_station_gen` itself only gets small additive changes. Optional `tags: Vec<String>` on `RoomDef` (e.g. `"airlock"`, `"storage"`, `"reactor"`) let the env and loot passes bias by room type. It also needs to expose door adjacency/paths if `station_env` needs more than `StationLayout` already has.

### Bevy crates

#### `planetes_props` (extracted from `src/`)
Physical props and holding.

- Moves `props.rs`, `hold.rs`, `push_limit.rs`, `pickup.rs`, `pickup_target.rs` and `labels.rs` (the label part) out of the sandbox.
- `ItemKind`/`HeavyKind` become **data**: `PropShape` (parts list) keyed by name. `ItemDef.prop` points at one, so adding an item is a RON edit.
- A `WorldItem(ItemInstance)` component sits on any physical prop that *is* an item. Heavy non-item props (pallets, pillars) remain plain `HeavyProp`s.
- **Targeting, one ray per kind:** `Lookable` → `LookTarget` → `show_labels` (floating labels); `Interactable { reach, enabled }` → `InteractTarget` → the on-screen prompt and an `Interacted` event on `Interact` (F). A thing the player reads gets `Lookable` and a label; a thing the player uses gets `Interactable`, an `InteractPrompt` and an `Interacted` observer. No game code casts its own targeting ray. ✅ Built.
- **Out of bounds:** inventory, stowing. That belongs in `derelict`, which is the only place that knows about both the grid and the world.

#### `planetes_ui` (new, extracted from `derelict::ui` and `planetes_props::labels`)
The game's shared UI: one place for how it looks and behaves. ✅ Built.

- `theme`: the palette (`TEXT`, `DIM`, `GOOD`, `BAD`, `ACCENT`, surfaces, control colors), named font sizes (`font::*`) and the stacking order (`z::*`).
- `widgets`: bundles for screens, modals, the HUD overlay, banners, sections, cards, rows/columns/clusters, text, buttons, small buttons, tabs, the selection outline and the drag ghost. Gameplay code builds from these instead of raw `bevy_ui` nodes, so a style change lands everywhere.
- `interaction`: `HoverTint` (hover look wired by the plugin) and `write_on_click(msg)`.
- `meter`: bars driven by a `Meter { fraction, color }` value (health, O2, cut progress).
- `labels`: `FloatingLabel`s anchored to world entities, through the `UICamera`.
- `prompt`: the on-screen `InteractPrompt` (a pill just below-right of the crosshair) for the `PromptFocus` entity. It only draws; targeting is `planetes_props`'.
- **Out of bounds:** what is targeted, game state, physics.

#### `planetes_station` (extracted from `src/station.rs`)
The gray-box station builder.

- `station_geometry`, doors/frames/panels and lights, built from `StationLayout`, plus `StationEnv` hooks for door state and per-room markers/lighting tint by atmosphere. ✅ Built (`environment`: `CurrentStationEnv`, per-piece `AtmosphereVolume`s, lamp/light tint, `SealedDoor` panels and `OpenSealedDoor`, `Hazard` markers; see D4/D5).
- The landing pad stays a sandbox/derelict concern; the pad becomes the ship dock in derelict.
- The loot placement stays a thin spawn step that calls `planetes_items::LootTable` instead of picking `ItemKind`s.

#### `planetes_vitals` (new)
Survival stats, as reusable components.

- `Oxygen { current, capacity }`, `Health`, `SuitIntegrity` (a leak multiplier on O2 drain).
- `Atmosphere` volumes, which are sensor colliders with a `RoomEnv` atmosphere. The entity's effective atmosphere is the **best** volume it's in (so standing in a doorway between a pressurized and a vented room lets you breathe), defaulting to vacuum. ✅ Built.
- Drain = `base(atmosphere) × exertion(sprint) × leak(integrity)`. Pressurized volumes refill.
- At 0 O2: suffocation damage over time, not instant death (fairness pillar).
- `DamageVolume` + `Damage` message → `Health`. `Died` event.
- **Out of bounds:** what a death means (that's the `derelict` run loop), HUD styling, and hazard placement.

#### `planetes_equipment` (new)
What's in your hands and how it's used. Shared later with weapons.

- An `Equipped` slot on the player.
- `Use`/`AltUse`/`Cycle` input actions, which join `planetes_character`'s `PlayerInput`.
- `Charge { current, max }` per equipped instance.
- `EquipmentUse` event carrying the camera ray hit.
- **Hands rule:** holding a physical prop (avian_pickup `Holding`) blocks tool use, and equipping a tool blocks pulling. Hauling big loot means you can't scan or cut, which is real tension at no extra cost.
- Tools are *behaviors registered by the game* via observers on `EquipmentUse` filtered by item category/tag. Ballistic weapons later plug in the same way, calling into `avian_bullet_trajectory`.
- **Out of bounds:** what any specific tool does.

#### `derelict` (the game crate: currently an empty lib)
Becomes `DerelictPlugin` plus a binary target, and owns everything specific to this prototype:

- **Run state machine** (`States`): `Hub → Deploying → InRun → Extracting → Results`, with `Died → Results`.
- **Ship + hold:** the landing-pad ship. The hold is a sensor volume. A `Leave` interaction at the ship console is a short countdown, which cancels if you step off the ship. On completion, every `WorldItem` in the hold volume and everything in your loadout is banked.
- **Stow/unstow bridge:** `Interact` (or a dedicated `Stow` action) on a targeted `WorldItem` whose def has a `size` does an `auto_place` into the loadout and despawns the prop. Dropping from the inventory UI spawns the prop in front of you. If it doesn't fit, nothing happens and a prompt says "carry it".
- **Encumbrance:** loadout mass plus the held prop scales `CharacterController` speed, with thresholds.
- **Tools:**
  - Cutter: opens `Sealed` doors and `LockedLocker`s, and cuts `LiveWire` junctions; uses fuel.
  - Scanner: a pulse that reveals item values (labels), room atmosphere and hazards within a radius, through walls, for N seconds; uses charge.
  - Patch kit: a **tool** with 3 charges (`consumed_when_empty`), used from the hands. Seals a `Breach` (the room re-pressurizes over time) or restores `SuitIntegrity`.
- **Hazard spawning** from `StationEnv`: breach visuals, a vent force pulling loose props (and you) toward the breach (optional), live wire `DamageVolume`s, sealed door panels.
- **Hub:** stash grid and loadout editing (`bevy_ui_html`), quick-sell (quote → confirm → credits), "Deploy" (new seed).
- **Profile/persistence:** `Profile { credits, stash, bulk, market, runs_completed, deaths }` in RON under the platform data dir (or `$PLANETES_PROFILE`), saved when it changes. `bulk` holds hand-carry items and stash overflow (see D3). A mid-run `active_run` comes with safe logout (deferred). A death wipes the loadout and the hold and ticks the market. An extraction banks everything and ticks the market.
- **HUD:** O2, health, suit, tool charge, encumbrance, and the stow/use prompts.

## Milestones

Each one is playable and testable on its own, and later ones only add. The README's milestones 1–2 are effectively done in the sandbox. Third-person is deferred and not needed for these.

### D0: Carve out the sandbox (prerequisite)
- [x] Extract `planetes_props` and `planetes_station` from `src/` with no behavior change. The sandbox runs as before on top of them.
- [x] Prop shapes become data (`PropShape` registry); `ItemKind`/`HeavyKind` enums go away.
- [x] Make `derelict` a plugin + bin that boots the station and player from those crates.
- **Done when:** `cargo test --workspace` is green, the sandbox looks identical, and `cargo run -p derelict` reaches the landing pad.

![The landing pad in `cargo run -p derelict`: the ship on the back of the pad, no generate button (Deploy generates the station)](docs/screenshots/landing-pad.png)

**Landing pad:** from the station entrance's corner of the pad, looking back across the deck at the ship (D3) and its cargo hold. The sandbox's generate button is gone: DERELICT generates the station on Deploy ([`ship.capture.ron`](docs/screenshots/ship.capture.ron) has the command).

### D1: Items & loot as data
- [x] `planetes_items`: catalog, RON loader, loot tables, `ItemInstance` with deterministic `ItemUid`.
- [x] Starter catalog of about 15 items across categories:
  - materials: scrap metal, copper wire, polymer sheet
  - components: circuit board, servo, power cell
  - data: data chip, black box
  - consumables: O2 canister, patch kit
  - tools: cutter, scanner
  - containers: sling bag, backpack
  - large: server rack, reactor core
- [x] Station loot spawns via `LootTable` by room depth (and tag, once rooms have tags). Each prop carries `WorldItem`.
- [ ] (Optional) `tags` on `RoomDef`.
- **Done when:** the same seed gives the same items, and labels show item name, rarity and value.

![Loot in an observation room, labelled with name, rarity and value](docs/screenshots/loot-room.png)

### D2: Inventory
- [x] `planetes_inventory`: grid, stacks, loadout, bags, mass.
- [x] Stow/unstow bridge in `derelict`. A large/non-fitting item stays physical.
- [x] Inventory UI: loadout grids, drag/rotate/drop, and equipping a bag into the back slot.
- [x] Encumbrance affects movement.
- [x] Loadout transfer in the hub (moved here from D3): the stash grid and a "next run" loadout.
- [x] `planetes_equipment` in the game: `Equipped` mirrors the loadout's hands; cycling and 1–3.
- **Done when:** you can fill a backpack, drop items back into the world, and carry a server rack by hand at reduced speed. Done; the server rack (90 kg) is a pushed prop, so the "carried by hand" case is a held prop (up to the 20 kg pickup limit) adding to the stowed load, and pushing stays physics.

How it works (details in the `derelict::inventory` module docs):

- **Stow (G)** (`inventory/stow.rs`): stows the prop you're **holding** (the camera's avian_pickup `Holding`, which `PickupTarget` never names), else the `PickupTarget`, else the `LookTarget`, if it is a `WorldItem`, via `Loadout::stow`. All of it: the prop despawns. Part of it (stacks topped up, no room for the rest): the prop stays with the rest, its `WorldItem`, label, physics mass and light/heavy family rewritten together by `planetes_props::set_world_item`. None: the prop is untouched and the HUD says "Too big to stow: carry it" (no grid size) or "No room". A held prop is let go first (its `Holding` removed, like avian_pickup's own drop). A **bag** stowed with an empty back goes **on the back**; a bag dropped with contents keeps them as a `WorldBag` component next to its prop, and stowing it brings the whole bag back (with the back taken: "empty that bag first"). The ship banks a `WorldBag`'s contents too.
- **Inventory screen (Tab)** (`inventory/screen.rs`, `view.rs`): an overlay with the hands, the 3 belt slots, the back slot, the pockets grid and the bag's grid; items are w×h blocks colored by rarity, their name abbreviated to fit and their count (or a tool's charge when not full) in the corner. While it is open the cursor is free and player input off (the run's cursor gate reads `InventoryOpen`); the world keeps running. Drag to move (R turns while dragging, Shift takes half a stack, right click cancels), release off the panel or press X over an item to **drop** it in front of you (`spawn_item`, plus its `WorldBag`), H splits half a stack, E equips (belt tool → hands, bag → back, consumable → belt). Every move goes through the pure, transactional functions in `inventory/moves.rs` (tested without a renderer); a refused move changes nothing (the item snaps back) and shows why.
- **Hands** (`inventory/equip.rs`): the loadout's `hands` is the **single owner** of the equipped tool. `planetes_equipment::Equipped` (now in `DerelictPlugin`, its use pipeline gated to `InRun`) mirrors it: after the pipeline every frame, the mirror's charge is written back to the same uid in the loadout, then the mirror follows the hands. A tool used up (`EquipmentDepleted { removed: true }`) is removed from the loadout too, so banking and death always see the right items and charges. Mouse wheel / Q cycles *empty hands* and the belt tools (the tool goes back to the slot it came from, `HandsOrigin`); 1–3 take a slot's tool, the same key again puts it away.
- **Encumbrance** (`inventory/encumbrance.rs`): carried mass = `Loadout::total_mass` + the held prop (a bag's contents included). `EncumbranceSettings` (documented resource): full speed to 15 kg, linear to 50% at 40 kg, on down to a 40% floor; it scales ahoy's `speed` and `max_speed` from the controller's own values. Pushing is untouched. The HUD shows `LOAD 30.9 kg BURDENED (68% speed)` (Light / Burdened / Heavy / Overloaded).
- **Hub loadout** (`hub.rs`, `profile.rs`): the hub shows the 10×20 stash grid and a **NEXT RUN** loadout with the same widgets and drag and drop. Moving an item there takes it out of the stash at once; it is saved as `Profile::next_loadout` (so it survives restarts) and can be moved back until you deploy. Deploy takes it whole (`Profile::take_deploy_loadout`) and adds the free kit around the player's arrangement (scanner on the first free belt slot, the canister stowed); from then on the items are at risk: lost on death, banked on extraction.
- **Uids** (`profile.rs`): kit and loot uids are functions of the run seed, and seeds repeat (`PLANETES_SEED`). Every deploy draws a run salt from the profile's own saved uid stream (`Profile::uid_counter`) and mixes it into the kit's uid seed and the station loot's (`planetes_station::LootUidSalt`, an additive hook: `plan_loot_with_uid_salt`). Kit uids are also redrawn if they'd clash with the chosen loadout or the profile, and banking re-uids any item whose uid is already in the profile, so a duplicate never lands in bulk by mistake.
- **Small additive changes elsewhere:** `planetes_props::set_world_item`; `planetes_station::{LootUidSalt, plan_loot_with_uid_salt}` (salt 0 is the old behavior).

| Inventory screen | Hub: stash and next run |
|---|---|
| ![The inventory screen: a cutter in the hands, scanner and patch kit on the belt, a backpack of loot](docs/screenshots/inventory.png) | ![The hub: the stash grid, the next run's loadout with a sling bag and a cutter, the market column with bulk storage](docs/screenshots/hub-loadout.png) |

Regenerate them from the workspace root. `DERELICT_DEBUG_INVENTORY` seeds a demo in an in-memory profile (it never touches your save): `1` deploys and opens the inventory with a demo loadout, `hub` stays in the hub with a demo stash and next-run loadout.

```sh
DERELICT_DEBUG_INVENTORY=1 PLANETES_SEED=22 \
PLANETES_CAPTURE=derelict/docs/screenshots/inventory.png cargo run -p derelict
DERELICT_DEBUG_INVENTORY=hub \
PLANETES_CAPTURE=derelict/docs/screenshots/hub-loadout.png cargo run -p derelict
```

### D3: Run loop, ship-hold extraction, death, persistence
- [x] Run state machine and the ship at the landing pad (a gray-box hull with a hold volume and a console).
- [x] Leave countdown and banking of the loadout plus hold contents into the stash.
- [x] `planetes_vitals` health only, with a debug-kill key, plus the death screen listing lost items.
- [x] `Profile` save/load; the stash persists across launches.
- [x] Minimal hub: stash view and Deploy.
- [x] Loadout transfer in the hub (moved to D2, built with the inventory UI).
- **Done when:** the README's full loop works without oxygen: deploy → loot → extract (or die) → stash → redeploy. Done, except that loot only reaches the ship by hand (carried or pushed into the hold); stowing it into the loadout is D2.

How it works (details in the `derelict` module docs):

- **States** (`run.rs`): `Hub → Deploying → InRun ⇄ Extracting → Results → Hub`, and `InRun → Dead → Results`. Deploying picks the run seed (`PLANETES_SEED` if set, else random), regenerates the station with it, and replaces the player with a fresh one on the pad carrying the free kit. It waits for the room and item catalogs to finish loading first (a failed one falls back to the embedded catalog, with a warning), so a deploy at startup uses the RON assets. DERELICT opts out of `planetes_station`'s startup generation (`NoStartupStation`); a deploy holds capture shots (`CaptureHold`) until its loot has settled. Vitals run in `InRun` and `Extracting` (the air can run out during the countdown; the ship refills it), not in the hub or results. Death wins: the countdown doesn't bank on a frame the player died. Every `Update` system that changes the loadout (the inventory screen's actions, number keys, the canister key, the hands sync, the dev keys) runs after the banking (`run::BankRun`), so a drop in the countdown's last frame finds the loadout already banked and changes nothing, instead of taking the item out before its prop exists. The cursor is captured in `InRun`/`Extracting` only. `DERELICT_AUTODEPLOY=1` skips the hub at startup (captures, quick tests).
- **Ship** (`ship.rs`): a gray-box cabin on the back of the pad, open toward the entrance; the player spawns inside. The hold is a marked area of the cabin floor (green floor, glowing outline, an always-visible "CARGO HOLD" label that doubles as a way back). The console (a desk with a glowing launch panel and a light, `Interactable` within 5 m while playing) starts a 5 s launch countdown on F, with the on-screen prompt "Leave station [F]"; F again ("Cancel launch [F]") or stepping out of the cabin cancels it. On launch everything whose body center is in the hold, the whole loadout and a prop held aboard are banked. "In the hold"/"aboard" are point-in-box tests in the ship's frame; the hold's avian `Sensor` is on no collision layer, so pickup and console rays aren't stopped by it.
- **Kit** (`loadout.rs`): `PlayerLoadout(Loadout)` on the player. Every deploy: empty pockets, a scanner on the first tool belt slot (hands stay free for props), one O2 canister in the pockets. Kit uids come from the run seed with their own salt. The kit is a **loaner** (resolved in D6): its items carry `ItemState::loaner`, and `Profile::finish_run` sets loaners aside before banking or losing anything (Results lists them, dimmed, as "returned to ship", out of both totals), so the kit is "you always start with a scanner and a canister", never a free item or credit source, and never takes stash space from the player's own loot (see D6).
- **Bulk storage** (`profile.rs`): hand-carry-only items (no grid `size`: server rack, reactor core) can't go in the stash grid, so they go to `Profile::bulk`, an unlimited list. Grid items the stash has no room for overflow there too, so an extraction never loses anything; a grid item in bulk (overflow, or a purchase made with a full stash) has a **to stash** button on its bulk line (`Profile::bulk_to_stash`: tops up stacks, then a free spot, all or nothing; refused with a notice if the stash has no room), so bulk is never a dead end. Unknown item ids also land in bulk.
- **Profile**: `Profile { credits, stash, bulk, market, runs_completed, deaths }` as RON at `$PLANETES_PROFILE`, else `<data dir>/planetes/derelict/profile.ron` (macOS `~/Library/Application Support`, Windows `%APPDATA%`, else `$XDG_DATA_HOME` or `~/.local/share`). Saved whenever it changes (today: as Results is entered), through a uniquely named temp file that is `sync_all`ed and then renamed over it. A corrupt file (read, but not a profile) is moved to `profile.ron.bak.<unix secs>` (never over an existing backup) and a fresh profile started, with a warning; a file that can't be read at all (permissions, ...) is left alone, and the session plays on an in-memory profile without saving; so does a corrupt file whose backup rename fails (it is the only copy, so an error is logged and nothing overwrites it). A capture (`planetes_capture`'s `CaptureRunner`) without `PLANETES_PROFILE` uses an in-memory profile, so it never touches the real save. `runs_completed` counts every finished run (extracted or not), as the market's per-run tick does; the market ticks once per run, seeded by the run seed.
- **Death**: `Died` on the player → `Dead` (a 2 s "signal lost" screen) → Results ("Run Failed" with every lost item and its value). The loadout and the hold are lost; `deaths += 1`. Dev builds: K kills. Falling off the station still uses `fall_reset`. Results shows the cause ("Suffocated", "Electrocuted", ...).
- **Hub**: a full-screen panel (plain `bevy_ui`) over the world, which keeps running behind it with the last player's input off: credits, runs/extracted/deaths, the stash (a list in D3, the grid and the next-run loadout since D2), bulk storage, Deploy (or Enter). No 3D hub scene yet.
- **Station hook**: `planetes_station::pad::PadOptions { generate_button }` (additive, default `true`); DERELICT turns the generate button off since Deploy generates the station.
- **Assets**: `derelict/src/main.rs` resolves the asset folder for `cargo run` (`../assets` from `CARGO_MANIFEST_DIR`), `BEVY_ASSET_ROOT`, and running the binary directly (the nearest `assets/` up from the executable).

Screenshots (`planetes_capture`):

| | |
|---|---|
| ![The hub of a new profile: an empty stash grid, an empty next-run loadout, the market column's SELL tab, Deploy](docs/screenshots/hub.png) | ![The ship on the back of the landing pad from above the station's roof, its opening toward the entrance and the cargo hold inside](docs/screenshots/ship.png) |
| **Hub:** a new profile, before its first run: the stash grid, the next-run loadout (free kit on loan), the market column with bulk storage, Deploy. | **The ship on the pad:** the cabin on the back of the pad, its opening toward the station's entrance; the green hold and its label show through the opening. |
| ![Inside the cabin: the cargo hold's green floor, glowing corner posts and CARGO HOLD label](docs/screenshots/ship-hold.png) | ![The player's view on spawn from inside the cabin, out through the opening to the station's entrance, with the full run HUD](docs/screenshots/ship-player.png) |
| **The cargo hold:** the marked floor items are banked from, its label visible from anywhere. | **First-person view from the spawn:** out through the cabin's opening, across the pad to the entrance; the HUD reads health, load, a full tank, `AIR PRESSURIZED` (the cabin) and the suit. |

Regenerate them from the workspace root (the ship shots' poses are in [`docs/screenshots/ship.capture.ron`](docs/screenshots/ship.capture.ron), which also takes `landing-pad.png`). `hub.png` is a new profile's hub, so give it a scratch `PLANETES_PROFILE` that doesn't exist yet:

```sh
DERELICT_AUTODEPLOY=1 PLANETES_SEED=22 \
PLANETES_CAPTURE_SCRIPT=derelict/docs/screenshots/ship.capture.ron \
cargo run -p derelict
PLANETES_PROFILE=/tmp/derelict-scratch-profile.ron \
PLANETES_CAPTURE=derelict/docs/screenshots/hub.png cargo run -p derelict
```

### D4: Oxygen & atmosphere
- [x] `planetes_vitals`: O2, suit integrity, atmosphere volumes, suffocation.
  - Every run player gets `Oxygen` (180 s; see `derelict::survival` for the budget), `SuitIntegrity` and `Exertion` when `RunPlayer` is added. The player's collider is on `PLAYER_LAYER` and collides with every layer, so it overlaps the station's and the ship's sensors (tested with avian's real overlaps).
  - Suffocation (and any other `Died`) → `Dead` → Results with the cause.
- [x] `planetes_station_env`: atmosphere per room (no hazards yet). The station builder tints lights by atmosphere and draws door markers.
  - Station side (`planetes_station::environment`): every `RegenerateStation` plans the env (`plan_env` with `StationEnvSettings` and the layout's seed) into `CurrentStationEnv`, and spawns one `AtmosphereVolume` sensor per piece (rooms and hallways, tagged `StationPiece(i)`, parallel to `layout.rooms`). The landing pad has none: outside is vacuum, and the **ship must bring its own pressurized volume** (derelict, D3/D4).
  - Volumes are on `planetes_character::SENSOR_LAYER`, colliding only with `PLAYER_LAYER`. avian's ray casts hit sensors, so `pickup_query_filter` (pickup, button, equipment) now leaves that layer out. Game code casting rays into the station must too; any new trigger volume (the ship hold) should use the same layers (`planetes_station::trigger_layers`).
  - Instead of door markers, every piece has a **lamp panel** under its ceiling, unlit in its atmosphere's color (white / amber / red), and its point light is tinted to match. From a doorway the next piece's lamp is in view, which is the same information. `tint_room_lights` re-tints both when a volume's `AtmosphereVolume` changes, so breaching or re-pressurizing a room at runtime is setting that one component.
- [x] O2 canisters (consumable from inventory); the ship refills.
  - The ship's cabin is a `Pressurized` `AtmosphereVolume` sensor on `trigger_layers()` (`ShipAtmosphere`), so stepping aboard refills the tank at 10 s/s. The cargo hold's sensor stays on no layer.
  - **C** uses an O2 canister: `take_consumable` (pure, reusable for any consumable by kind or uid) searches pockets, then the bag, then the tool belt, and takes one use (a multi-charge item loses a charge). `UseConsumable` applies it through `VitalsCommandsExt` and shows a notice. A full tank refuses, so no canister is wasted.
- [x] HUD with O2 warnings (visual now, audio stub).
  - Under health: `O2 <s> | m:ss left` at the current rate ("full" or "refilling" when it isn't draining), a bar (blue, amber under 30 %, red under 10 %), `AIR <kind>` in its color, `SUIT <%>` (with the leak multiplier). A flashing **O2 LOW / O2 CRITICAL / NO OXYGEN** banner with a canister hint. The audio stub logs `[audio] O2 alarm` on `OxygenLow`/`OxygenDepleted`.
- **Done when:** a 5–10 minute run has a clear O2 budget, and pushing deeper visibly trades O2 for loot.

![The survival HUD in a vented room: O2 low, 0:20 left, AIR VACUUM, suit 70 % and leaking, the flashing O2 LOW banner](docs/screenshots/hud-o2.png)

**O2 HUD:** seed 22's deepest room, vented by the hull breach on the right, with 22 % of the tank and a torn suit ([`hud-o2.capture.ron`](docs/screenshots/hud-o2.capture.ron) has the command).

| | |
|---|---|
| ![Seed 22 from straight above: white, amber and red lamps over the pieces](docs/screenshots/atmosphere-overview.png) | ![Inside a vented room: a red-ringed hull breach, a striped live wire and a locked locker, under a red lamp](docs/screenshots/hazards.png) |
| **Atmosphere:** seed 22 from above, without ceilings. Lamps show each piece's air: white pressurized, amber thin, red vacuum. The two breached rooms (far north, far east) flood the corridors around them. | **Hazards:** the deepest room, vented by its hull breach (left wall). A live wire on the floor in front of it, a locked locker against the far right wall. |
| ![A welded-shut doorway in an amber-lit room](docs/screenshots/sealed-door.png) | |
| **Sealed door:** a doorway welded shut (dark panel, glowing seams), the cutter's job. Capped doors at the station's edge stay bright red. | |

Regenerate them from the workspace root with ([`docs/screenshots/d4.capture.ron`](docs/screenshots/d4.capture.ron) has the poses):

```sh
DERELICT_AUTODEPLOY=1 PLANETES_SEED=22 PLANETES_NO_CEILINGS=1 \
PLANETES_CAPTURE_SCRIPT=derelict/docs/screenshots/d4.capture.ron \
cargo run -p derelict
```

### D5: Hazards & tools
- [x] `planetes_equipment`: hands slot, Use/AltUse, charge, and the hands rule against avian_pickup.
  - The hands rule holds for hold tools too: a use refused while holding a prop stays refused until a fresh press, so letting go of a prop with the button down doesn't start the cutter.
  - Which tool is equipped comes from `Loadout.hands` (D2); `Equipped` mirrors it. Dev builds also have **F1** cutter, **F2** scanner, **F3** patch kit (a fresh, full tool into `Loadout.hands`, as a **loaner**, so it is returned to the ship at extraction and can't be sold; the tool that was there goes back to the belt or pockets, or is dropped with no room) and **F4** (puts the hands' tool back on the belt).
- [x] `station_env` hazards: breaches, live wires, sealed doors, locked lockers, all depth-scaled.
  - Planned by `planetes_station_env`, drawn by `planetes_station::environment` as markers (no behavior): a `SealedDoor { door }` panel with a solid collider in every sealed doorway, and a `Hazard { piece, kind }` per `HazardSpawn` whose entity is its solid collider (a breach on the wall's inside face, a striped plate and junction box for a live wire, a locker with a lock light). A ray hit's entity is the hazard or the panel itself.
  - Hooks for derelict: trigger `OpenSealedDoor { door }` when the cutter opens a door (it despawns the panel, marks the door Open in `CurrentStationEnv` and clears `sealed_off` on rooms it reaches; atmosphere doesn't re-propagate, so set the volumes if needed). Add `planetes_vitals::DamageVolume` to a live wire's `HazardArea` child (already a sensor on the trigger layers, sized to the danger zone). A sealed breach is despawning its `Hazard` and stepping its room's volume back to Pressurized.
- [x] Cutter, scanner and patch kit behaviors in `derelict` (`derelict::tools`).
  - **Cutter** (hold LMB, 5 fuel/s, 4.5 m): cuts a live wire in 2 s, a locker's lock in 3 s, a sealed door in 4 s. Progress is per target: looking at something else starts over. Fuel is only spent while on a valid target. The HUD shows `CUTTING <thing>` with a bar. A cut door triggers `OpenSealedDoor`. A cut locker turns its light green and spills 1–3 items rolled from the new `locker` loot table (the station table's rarity curve bumped up, weighted to components and survival gear), seeded by the run seed and the locker's index, so the same locker always holds the same things (their uids also mix in the run's `LootUidSalt`, so a repeated seed gives the same items with fresh uids).
  - **Scanner** (press LMB, 1 charge): a 20 m pulse. For 8 s it shows labels through walls for items, hazards and sealed doors (`planetes_props::Revealed`), plus `ROOM AIR: <kind>` over every room in range. The HUD shows `SCAN <s>`.
  - **Patch kit** (3 charges): LMB on a hull breach seals it (a plate over the hole). RMB repairs the suit by 35 %; an intact suit costs nothing.
- [x] Hazard damage → suit integrity/health. Breaches vent rooms; sealing re-pressurizes them.
  - A live wire's `HazardArea` deals 15 HP/s (Electrical) and wears the suit (4 %/s) until it's cut. Sparks flicker over it.
  - Sealing the last open breach of a piece steps its volume Vacuum → Thin (4 s) → Pressurized (10 s); another open breach in the same piece keeps it vented. When it finishes, vented hallways next to it that no other open breach feeds go Thin (a simple neighbour rule; the full flood isn't re-run).
  - Every hazard and sealed door has a look-at label saying what it is and which tool handles it.
  - Breach vent force: skipped. A push toward the hole would fight the character controller every frame and mostly reads as a bug without sound or particles. The O2 drain is the breach's threat for now.
- **Done when:** deeper rooms are dangerous but readable, each tool has a clear use in most runs, and no death feels unexplained.

![A scanner pulse in seed 22's observation room: SEALED DOOR, LOCKED LOCKER, Copper Wire, Server Rack and ROOM AIR: THIN labels, SCAN 7 s on the HUD](docs/screenshots/scanner.png)

**Scanner:** a pulse from the doorway of seed 22's observation room. It labels the sealed door, the locked locker, the loose loot and the room's air ([`scanner.capture.ron`](docs/screenshots/scanner.capture.ron) has the command).

Debug variables for captures and quick checks (`derelict::debug_env`, with `DERELICT_AUTODEPLOY=1`):

| Variable | Effect |
|---|---|
| `DERELICT_DEBUG_TELEPORT=x,y,z[,yaw]` | Start the run there, facing `yaw` degrees (0 looks down -Z). |
| `DERELICT_DEBUG_OXYGEN=0.25` | Start with that fraction of the tank. |
| `DERELICT_DEBUG_SUIT=0.6` | Start with that suit integrity. |
| `DERELICT_DEBUG_SCAN=2` | A scanner pulse at the player that many seconds into the run. |

### D6: Quick-sell market
- [x] `planetes_market`: index, batch pressure, per-run tick, tag fallback.
- [x] Hub quick-sell UI: select items from the stash → quote with per-line pressure → sell → credits.
- [x] Market state in the `Profile`; it ticks on every completed run.
- [x] Market view: each sold item's index over the last few sales and runs.
- [x] Vendor (open question 2): O2 canisters, patch kits, a spare cutter and a sling bag for credits.
- [x] The free kit is no longer a credit faucet (loaners).
- **Done when:** selling 20 copper wire is noticeably worse than selling 5 per run over 4 runs, and prices recover between runs. Done: the test `dumping_pays_less_than_selling_a_little_each_run` sells both ways and checks that pacing pays over 15% more, and that the index rises after every run.

How it works (details in the `derelict::market` module docs):

- **Market column** (`market/panel.rs`): the hub's right-hand column (it replaced the bulk storage list) has three tabs, SELL, VENDOR and MARKET (click a title, or Tab). It fills itself in after the hub rebuilds, and again whenever the profile, the selection, the quote or the tab changes. Buttons only write `MarketAction` messages, which `market::plugin` applies, so everything below runs headless in the tests.
- **Selecting** (`market/sell.rs`, pure): anything in the stash grid or bulk storage can be sold, except loaners and items worth nothing. On the SELL tab, **click** a stash item (press and release without moving: a drag still moves it) or a bulk line to select the whole stack, **right click** to select every unit of that kind (again: none). Each kind in the quote has `-` / `+` (one unit less or more, so stacks can be sold in part), `all` and `x`. Selected stash items get an amber overlay, with `n/m` on a partly selected stack. The `Selection` (stack → count) is pruned whenever the profile changes, so sold or moved items drop out.
- **Quote** (`quote_selection`): the selection resolved into picks (sorted by item id, then the most valuable unit first: a full cutter before a half-empty one gets the higher index), priced with `planetes_market`'s `sale_lines` (charge priced in) and `quote`. The panel shows one block per kind: `16 x Copper Wire  93% v7%` (the index now vs base: `v` under, `^` over, `=` at base; ASCII since the font has no arrows), then every unit's price in sale order, `11, 11, 10, 10, 9, 9, 9, 8, ..., 6 = 133 cr`, so the in-batch pressure is visible; then the total and **SELL n FOR x CR**.
- **Sell** (`Profile::sell`): checks every pick is still there and the quote's lines match the picks, then `commit`s the quote (the market's revision check refuses a **stale** quote: a tick or another sale since), takes the items out (partial stacks shrink), adds the credits and records the market history. A refused sale changes nothing. The quote on screen is redone whenever the selection, the profile or the market revision changes, so it is never stale for long; if Sell does meet a stale quote, the hub re-quotes and says "Prices changed: re-quoted, check and sell again", so nothing ever sells at a price the player didn't see. The profile saves on change, so a sale is saved at once.
- **Market view** (MARKET tab): every item the market tracks, with its index now and its history, e.g. `100 > 61 | 81 > 81 | 89 | 93`: `>` a sale, `|` a run passing (the market ticked). `Profile::market_history` (`MarketHistory`, saved, `#[serde(default)]`) keeps the last 10 market revisions; every sale and every tick is one.
- **Vendor** (`market/vendor.rs`, VENDOR tab): `VendorStock` (a resource, RON-friendly with defaults: `(items: [(id: "o2_canister"), (id: "cutter", markup: 2.5)])`) lists O2 canisters, patch kits, a cutter and a sling bag at markup 2.0. A unit costs `ceil(base_value × max(index, 1) × max(markup, ceiling))`: 60, 80, 440 and 180 cr at base. The vendor follows the market up but never down (a low index is the player's own dumping), and the markup is raised to at least the market's ceiling (2.0), so buy-then-sell can't profit at any pair of indices, even buying low and selling after a recovery (`buying_then_selling_never_profits` checks every pair). Buying doesn't move the market: the market is what salvage buyers pay, the vendor is a separate supplier, and an upward push would let a player raise their own sell price by buying. `Profile::buy` refuses without enough credits; else it takes the price and puts a fresh item (a uid from `Profile::fresh_uid`) in the stash (`auto_place`, which tops up stacks), or bulk if the stash is full (the notice says "Stash full: stored in bulk"; the bulk line's **to stash** button brings it in once there is room).
- **The kit faucet** (`loadout.rs`, `market/mod.rs`): the free kit is a **loaner**. `planetes_items::ItemState` gained `loaner: bool` (`#[serde(default)]`, written only when set, so old saves and owned items look the same); `deploy_loadout` marks the kit's scanner and canister with it. During a run a loaner is an ordinary item. When the run ends, `Profile::finish_run` partitions loaners out before banking (or, on a death, losing) the rest: they are reported as `ItemFate::Returned` ("returned to ship", dimmed on Results, in neither the banked nor the lost total), never touch the stash or bulk (so a kit scanner can't take the last stash spot and push the player's own loot into bulk) and never reach the save. Dev builds' F1–F3 tools are loaners too. `Profile::reclaim_loaners` (run by the market plugin whenever the profile has a loaner, `Profile::has_loaners`, which checks exactly what it removes) stays as a safety net for older saves: it takes loaners out of the stash, bulk and next loadout (a loaner bag there goes, its owned contents move to the stash or bulk), with a "The free kit went back to the ship's locker" notice. Being part of the state, a loaner never stacks with an owned item, so a kit canister can't hide in (or swallow) a found stack. Sell lists skip loaners anyway.
  - Why not the alternatives: making kit items sell for 0 would still pile up free scanners and canisters (and undercut the vendor's canisters); giving the kit only when the loadout lacks it still creates items every run (stash your scanner, get another). A loaner keeps "you always start with a scanner and one canister" and creates nothing, and the only cross-crate change is one field on `ItemState`.
- **Cargo**: `derelict` enables `planetes_market`'s `items` feature.

| Quick-sell: a selection, in-batch pressure, and wire still down from a dump | Vendor |
|---|---|
| ![The hub's SELL tab: 16 copper wire at 93% of base, each unit cheaper than the one before, two of five data chips, the server rack from bulk](docs/screenshots/quick-sell.png) | ![The hub's VENDOR tab: O2 canister 60 cr, patch kit 80, plasma cutter 440, sling bag 180](docs/screenshots/vendor.png) |
| **Market view** | |
| ![The hub's MARKET tab: copper wire dumped to 61%, recovering to 93% over three runs](docs/screenshots/market.png) | |

Regenerate them from the workspace root. The `sell`, `vendor` and `market` values of `DERELICT_DEBUG_INVENTORY` are the hub demo (in memory, never your save) with three runs of market history played in (`market::demo`), on that tab; `sell` also selects every copper wire, two data chips and the server rack.

```sh
DERELICT_DEBUG_INVENTORY=sell PLANETES_CAPTURE=derelict/docs/screenshots/quick-sell.png cargo run -p derelict
DERELICT_DEBUG_INVENTORY=vendor PLANETES_CAPTURE=derelict/docs/screenshots/vendor.png cargo run -p derelict
DERELICT_DEBUG_INVENTORY=market PLANETES_CAPTURE=derelict/docs/screenshots/market.png cargo run -p derelict
```

## Refinement (D7–D12)

D0–D6 make the loop work. These milestones make it **feel** good: every step below is about the player understanding what is happening, wanting to go back in, and the numbers holding up over many runs. Same rules as before: each is playable on its own, later ones only add, and pure logic goes in pure crates.

Order: D7 first (every later milestone adds prompts, HUD lines or screens through it). D8 and D9 can run in parallel. D10 needs D9's run log. D11 and D12 are independent of each other.

### D7: Readability & interaction
The player should never wonder what they can do, what they are looking at, or why something happened.

- [x] `planetes_ui`: the shared theme and widgets; every DERELICT screen and HUD element built from them.
- [x] Entities are spawned as BSN scenes (`bsn!` + `spawn_scene`): `planetes_ui` widgets are scene functions that screens include and patch (`@ui::card() Node { .. }`), click handlers are `on(..)` in the scene, and world objects (ship, station, props) are scene functions too.
- [x] On-screen interaction prompt instead of floating "use" labels, so it can't drift out of view up close.
- [x] One targeting ray per kind: `Lookable` (labels) and `Interactable` (prompt + `Interacted`). The station button and ship console moved onto it.
- [x] The ship console is easy to find: a bigger desk, a glowing launch panel at eye level, a light.
- [x] Menus stay inside the window: `planetes_ui::FitToWindow` scales a screen's or modal's contents down (never up) and centers them, so the hub, inventory and results fit at 1280×720 and smaller. Drag and drop follows the scale.
- [ ] **Button guide (lower left)** (`planetes_ui::ButtonGuide`), replacing the static hint line (`[G] stow | [Tab] inventory | ... | [K] debug kill`). A column of key-cap + action rows along the lower-left edge, above the window's bottom margin:
  - **Standing rows**, always shown during a run, for the controls that are never contextual: `[WASD] move`, `[Space] jump`, `[Shift] sprint`, `[Ctrl] crouch`, `[Tab] inventory`, `[C] O2 canister` (dimmed when there is none to use). Read from the input bindings (`bevy_enhanced_input` actions), not typed out, so a rebind shows up.
  - **Contextual rows**, added at the top of the guide (accent-colored, with a short slide/fade-in) while they are **active**, and removed when they stop being so: `[E] pick up` / `[G] stow` on a pickup item, `[LMB] cut` / `[LMB] patch` when the equipped tool has a valid target, `[R] rotate` / `[X] drop` while holding a prop, `[F] leave station` at the console. A row is active when its action would do something *now*, decided by the system that owns the action (pickup targeting, `ToolTarget`, `InteractTarget`), which publishes a `GuideEntry { action, label, priority }` on its own entity; one `planetes_ui` system collects them, sorts by priority and builds the rows. Debug keys (`[K]`) only in debug builds.
  - The on-screen interaction prompt stays (it is the "what is this" next to the aim); the guide is the "which key". The same `Interactable` feeds both, so they can't disagree.
  - Hidden with the rest of the HUD (`hide_ui`) and while a menu is open (menus keep their own key line).
- [ ] **Crosshair** (`planetes_ui`): a small dot, tinted when the aim has a target (prompt, label, tool target), so the player knows the aim is "live" before reading anything.
- [ ] **Way back to the ship:** a HUD marker pointing at the ship when it is off screen (distance in m), shown when O2 drops under 50 % or the loadout is past Burdened. The CARGO HOLD label stays as the in-view cue.
- [ ] **Notices with a source:** `HudNotice` gains a kind (`Info`, `Warn`, `Refused`) colored from the theme, and refusals say what to do ("No room: drop something or equip a bag").
- [ ] **Death explained in-world:** on `Died`, before the signal-lost screen, a half-second freeze with the cause and its source highlighted (the live wire, the breach), then Results names the room ("Electrocuted in Storage, depth 18").
- **Done when:** a first-time player, told only "loot the station and get back to the ship", finds the console, uses every tool on a valid target and extracts without reading this file; and no HUD text is left that isn't relevant to the current aim or state.

### D8: Feedback: audio & juice
D5 skipped the breach vent force because "without sound or particles it reads as a bug". This milestone adds the senses the threats need.

- [ ] Audio, replacing the `[audio]` stub: footsteps by surface, breathing that speeds up as O2 drops, the O2 alarm, a breach's hiss (louder nearer), the cutter, the scanner pulse, item pickup/stow/drop, the launch countdown and engine. One `derelict::audio` module listening to the events that already exist (`OxygenLow`, `EquipmentUse`, `OpenSealedDoor`, `RequestLeave`, ...); no gameplay system plays a sound directly.
- [ ] Screen feedback through `planetes_ui`: a red edge on damage, a narrowing vignette under 25 % O2, frost at the edges in vacuum, a crack overlay that grows as the suit is damaged.
- [ ] Particles: breach venting (a stream out of the hole), sparks at the cutter's contact point, the scanner's expanding ring.
- [ ] Revisit the breach vent force with audio and particles in place: a weak pull on loose props only (not the player), so a vented room visibly empties toward the hole.
- [ ] Tool and prop feel: the cutter beam's length follows its reach, the held prop sways with movement, a thump when a heavy prop lands in the hold.
- **Done when:** with the HUD hidden (`hide_ui`), a player can tell they are in vacuum, losing air, near a live wire, and that the launch is counting down.

### D9: Run pacing & onboarding
- [ ] **Run log** (`derelict::stats`, pure data in the profile): per run, the seed, duration, deepest depth reached, O2 used, canisters used, damage taken by kind, value extracted/lost, and the cause of death. Results shows the highlights; the profile keeps the last 50 runs.
- [ ] **First runs:** the first deploy of a new profile uses a fixed, gentle seed (shallow, one sealed door, no live wires near the entrance), and hints appear once each as the player meets a thing for the first time (first item, first breach, first sealed door, first full pockets). Seen hints are saved; a hub toggle turns them back on.
- [ ] **Station briefing on Deploy:** before the run, a short card with what the scanner on the ship "knows": the station's size, how many rooms are vented, and a danger rating from `planetes_station_env` (pure: `StationEnv::danger(&layout) -> Danger`). The player chooses a station from 2–3 seeds offered, trading danger for expected value.
- [ ] **Pause & abandon:** Esc pauses a run (vitals stop, cursor free). From pause, **abandon** ends the run as a death ("Abandoned"), so it can't be used to dodge one.
- **Done when:** a new player's first three runs each end in under 10 minutes with at least one extraction, and the run log shows the O2 budget, not the player's confusion, ending most deaths.

### D10: Balance from data
- [ ] **Headless runs** (`derelict` test harness, no renderer): a scripted "greedy" and "careful" bot walking the station's room graph (no physics, distances from the layout) with the real O2, loot and hazard numbers, over 1,000 seeds. It reports the extraction rate, value per minute, and how often each room depth kills.
- [ ] Tune from that and the D9 run log: the O2 budget (180 s tank, canister value), loot depth curves, hazard severity by depth, the vendor's markup and the market's recovery rate. All of it already lives in RON or documented resources; this milestone is choosing the numbers and writing down why.
- [ ] Economy guard rails as tests: the best "careful" strategy can afford a cutter within 5 runs; dumping is always worse than pacing (D6's test, over the tuned numbers); no item buys and sells at a profit after the tuning.
- [ ] A `TUNING.md` next to this file: every knob, its value, and the measurement it came from.
- **Done when:** the careful bot extracts in 70–85 % of runs, the greedy bot in 35–55 %, and greedy earns more per *successful* run but less per hour.

### D11: Hub & inventory polish
- [ ] **Item details:** hovering an item (stash, loadout, market) shows a `planetes_ui` tooltip card: name, rarity, mass, size, value now (with the market index), charge, and what it is for ("Opens sealed doors").
- [ ] **Stash tools:** sort (by value, kind, size), a filter row by category, and "stack all" to merge partial stacks. Pure functions in `planetes_inventory` (`Grid::sorted`, `Grid::compact`), tested for keeping every item.
- [ ] **Loadout presets:** save the NEXT RUN layout as a preset; "refill from stash" puts the same items back from what you own (never from the vendor without a confirm).
- [ ] **Quick-sell shortcuts:** "sell all materials", "sell duplicates over N", with the quote shown before anything sells.
- [ ] **Settings** (hub and pause): mouse sensitivity, invert Y, FOV, volumes (D8), key bindings for `planetes_character`'s actions, UI scale (a `planetes_ui` theme multiplier). Saved beside the profile, not in it.
- **Done when:** sorting out the stash and kitting up after a run takes under a minute, and no hub action needs this file to discover.

### D12: Quality & stability
- [ ] **Visual regression:** `regenerate.sh` shots compared against committed ones with a per-pixel tolerance in CI (`planetes_capture` gains a `compare` mode). The ship, hub, market and HUD shots catch UI and layout changes.
- [ ] **Save safety:** a `version` field in `Profile` with explicit migrations (today's `#[serde(default)]`s become version 1), and a test that loads every committed fixture save.
- [ ] **Performance:** a frame budget for the deepest seeds (station meshes batched per material, labels culled by distance, hazard sparks pooled), measured with `bevy/trace` and recorded in `TUNING.md`.
- [ ] Refresh the screenshots in this file for D7's console and prompt, and keep a shot per milestone.
- **Done when:** `cargo test --workspace` plus the capture compare is the whole pre-merge check, and a profile written by any earlier build loads.

## Later (planned, not in the slice)
- **Crafting** (`planetes_crafting`, pure): recipes from materials/components into gear. Shared with FOUNDRY.
- **Storefront/auction** in `planetes_market`: list crafted items and gear; listings resolve on `tick` against simulated demand. Base materials stay quick-sell only.
- **Ballistic weapons:** `Weapon`/`Ammo` categories, `planetes_equipment` behaviors using `avian_bullet_trajectory`, plus security defenses as the first targets.
- **Mid-run safe logout:** save the seed plus a station delta (taken items, opened doors, sealed breaches). See open questions.
- Third-person camera, zero-G sections, audio.

## Cross-cutting conventions
- **Determinism:** every random roll (layout, env, loot, market tick) is seeded from the run seed via distinct salts, the way `plan_loot` already salts `StationLayout::seed`.
- **Data first:** items, loot tables, env settings and market tuning are RON assets with hot reload in dev.
- **Testing:** pure crates carry the logic tests. Bevy crates get a few headless `App` tests for the glue (stow round-trip, extraction banking, death wipe).
- **Workflow:** one milestone per branch chunk. D1/D2 pure crates and D4's `station_env` can be built in parallel since they don't touch the same files.

## Open questions

The first six were decided as proposed (D3); answers kept below for the reasoning.

1. **Hold on death:** if you die after loading items into the ship hold, are they lost? **Decided: yes.** Extraction only happens when the ship leaves, so the hold is staging, not a bank.
2. **Buying gear in the slice?** Quick-sell only leaves credits with nothing to spend on. **Decided** (built in D6, with a sling bag too): a tiny fixed-list vendor (O2 canisters, patch kits, a spare cutter) priced off the market index, so death costs something.
3. **Starting loadout / softlock:** if you die with your only cutter and have no credits, can you still play? **Decided** (built in D3): a free basic kit each deploy (pockets, scanner, 1 O2 canister). The cutter and bags must be found or bought.
4. **Sealed doors vs. reachability:** may sealed doors gate rooms only reachable through them (so a run without a cutter misses loot), or must every room stay reachable? **Decided:** gate only — never seal the sole path to a room unless that branch's loot is bonus loot.
5. **Mid-run logout:** is it required in the slice (README M4), or is "logout only from the hub" enough for now? **Decided: defer.**
6. **Grid sizes:** **Decided:** suit pockets 4×2, sling bag 4×3, backpack 6×5, stash 10×20. These are tuning values, but the hub UI layout depends on them.

Raised by the refinement milestones, still open:

7. **Choosing a station (D9):** offer 2–3 seeds with a danger rating, or keep one random station per deploy? Choice adds a decision before every run but lets players farm easy stations. **Proposed:** offer choices, but the safest one pays less (its loot table is shallower).
8. **Abandoning a run (D9):** should abandon from the pause menu count as a death (everything lost), or bank the hold as if the ship left? **Proposed:** a death, so it can't be used to escape one; quitting the app mid-run does the same until mid-run logout exists.
9. **Button guide density (D7):** keep the standing rows forever, or fade them out after a few runs (or behind a setting) once the player knows them? **Proposed:** shown for the profile's first 5 runs, then collapsed to just the contextual rows plus `[Tab] inventory`; a hub toggle brings them back.
