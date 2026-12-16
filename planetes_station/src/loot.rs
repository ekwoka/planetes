//! Seeded loot placement: which items spawn at each of a layout's [`LootSpawn`]s, and where.
//!
//! [`plan_loot`] rolls the item catalog's station loot table ([`STATION_LOOT_TABLE`]) once
//! per spawn, at the spawn's room depth, so deeper rooms get the better loot the table's
//! rarity curves describe. Every rolled [`ItemInstance`] becomes one [`LootPick`], spawned
//! as an item prop (`planetes_props::spawn_item`) that carries its instance in
//! `WorldItem`.
//!
//! Big rooms sometimes also get a heavy piece of decor ([`DECOR_LOOT`]: boulders, pillars,
//! pallet stacks). Those are plain heavy props, not items: something to push around and
//! hide behind, worth nothing.
//!
//! # Determinism
//!
//! Everything is drawn from the layout's seed ([`StationLayout::seed`]) with distinct
//! salts: one RNG for the loot rolls, one for placement and decor, and the
//! [`ItemUidSource`] for the items' uids. A fixed `GenSettings::seed` (with the same item
//! catalog and prop shapes) rebuilds the same loot with the same uids. Keeping rolls and
//! placement on separate streams means tuning one doesn't reshuffle the other.
//!
//! # Placement
//!
//! Each pick lands at a random clear spot on its cell's floor, dropped from a little above
//! it so it tumbles and settles. When one spawn rolls several items (a count above the
//! item's stack size, or a table with several rolls), they are spread apart: each tries a
//! few spots for one that clears the picks already placed there, and if none does, it is
//! dropped from above them instead, so nothing spawns inside anything else. Heavy items
//! stand upright instead of tumbling, like the decor.

use std::f32::consts::{PI, TAU};

use bevy::prelude::*;
use planetes_items::{DEFAULT_LOOT_TABLE, ItemCatalog, ItemInstance, ItemUidSource};
use planetes_props::PropShapes;
use planetes_props::item::item_shape;
use planetes_station_gen::{LootSpawn, RoomKind, StationLayout, cell_floor_center};
use rand::rngs::StdRng;
use rand::{Rng, RngExt, SeedableRng};

use crate::StationSettings;
use crate::geometry::WALL_THICKNESS;

/// The loot table each [`LootSpawn`] rolls, by name in the item catalog.
pub const STATION_LOOT_TABLE: &str = DEFAULT_LOOT_TABLE;

/// Chance of a heavy piece of decor at a loot spot of a big room, on top of its items.
const DECOR_CHANCE: f32 = 0.2;
/// Smallest floor area (in cells) of a room that can get decor.
const DECOR_MIN_CELLS: u32 = 4;
/// Mixed into [`StationLayout::seed`] to seed placement and decor, so loot doesn't replay
/// the generator's own random stream.
const PLACEMENT_SEED_SALT: u64 = 0x1007_5EED_C0FF_EE00;
/// Mixed into [`StationLayout::seed`] to seed the loot table rolls.
const ROLL_SEED_SALT: u64 = 0x1007_7AB1_E5D1_CE00;
/// Mixed into [`StationLayout::seed`] to seed the [`ItemUidSource`] of the loot.
const UID_SEED_SALT: u64 = 0x1007_0071_D5EE_D000;
/// Spots tried for a pick before dropping it from above the picks already placed.
const SPOT_ATTEMPTS: usize = 8;
/// Clearance (in m) kept between the bounding spheres of picks at one spawn.
const PICK_GAP: f32 = 0.05;

/// The heavy decor props big rooms can get, by [`PropShapes`] key. The order matters:
/// picks are by index, so reordering changes the decor of every seed.
pub const DECOR_LOOT: [&str; 3] = ["boulder", "pillar", "pallet_stack"];

/// What a [`LootPick`] spawns.
#[derive(Clone, Debug, PartialEq)]
pub enum Loot {
    /// An item, spawned with `planetes_props::spawn_item`.
    Item(ItemInstance),
    /// A plain (non-item) prop, by its key in [`PropShapes`].
    Decor(String),
}

/// One loot prop to spawn, and where.
#[derive(Clone, Debug, PartialEq)]
pub struct LootPick {
    pub loot: Loot,
    pub transform: Transform,
}

/// The loot of a layout: the station loot table ([`STATION_LOOT_TABLE`]) rolled once per
/// [`LootSpawn`] at its depth, plus the occasional [`DECOR_LOOT`] prop in big rooms. See the
/// [module docs](self) for determinism and placement.
///
/// A catalog without the station table gives no items (only decor). Item props missing from
/// `shapes` are placed as the generic box `spawn_item` falls back to; decor keys missing
/// from `shapes` are skipped.
///
/// Same as [`plan_loot_with_uid_salt`] with a salt of 0.
pub fn plan_loot(
    layout: &StationLayout,
    settings: &StationSettings,
    shapes: &PropShapes,
    catalog: &ItemCatalog,
) -> Vec<LootPick> {
    plan_loot_with_uid_salt(layout, settings, shapes, catalog, 0)
}

/// [`plan_loot`], with `uid_salt` mixed into the seed the items' uids come from.
///
/// Only the uids change: which items roll and where they land still depend on the layout
/// seed alone, so the same seed still gives the same station. A game that replays seeds
/// (a fixed `PLANETES_SEED`) and keeps items between runs passes a salt that differs per
/// run ([`LootUidSalt`](crate::LootUidSalt)), so the second run's loot never reuses the
/// first run's uids.
pub fn plan_loot_with_uid_salt(
    layout: &StationLayout,
    settings: &StationSettings,
    shapes: &PropShapes,
    catalog: &ItemCatalog,
    uid_salt: u64,
) -> Vec<LootPick> {
    let mut rolls = StdRng::seed_from_u64(layout.seed ^ ROLL_SEED_SALT);
    let mut place = StdRng::seed_from_u64(layout.seed ^ PLACEMENT_SEED_SALT);
    let mut uids = ItemUidSource::new(layout.seed ^ UID_SEED_SALT ^ uid_salt);
    let decor: Vec<&str> = DECOR_LOOT
        .iter()
        .copied()
        .filter(|key| shapes.get(key).is_some())
        .collect();
    let mut picks = Vec::new();
    for spawn in &layout.loot {
        let items = catalog
            .roll_loot(STATION_LOOT_TABLE, spawn.depth, &mut rolls, &mut uids)
            .unwrap_or_default();
        let mut spot = SpawnSpot::new(spawn, layout, settings);

        // The chance is drawn whatever the room, and before checking for decor shapes, so
        // the stream of draws (and so the rest of the placement) doesn't depend on either.
        let wants_decor = place.random_range(0.0..1.0) < DECOR_CHANCE;
        if wants_decor && spot.big_room && !decor.is_empty() {
            let key = decor[place.random_range(0..decor.len())];
            if let Some(shape) = shapes.get(key) {
                let position = spot.place(&mut place, shape.bounding_radius());
                // Upright with a random yaw, a small gap above the floor to settle.
                let transform =
                    Transform::from_translation(position + Vec3::Y * (shape.bottom() + 0.05))
                        .with_rotation(Quat::from_rotation_y(place.random_range(0.0..TAU)));
                picks.push(LootPick {
                    loot: Loot::Decor(key.to_owned()),
                    transform,
                });
            }
        }

        for item in items {
            let shape = item_shape(shapes, catalog, &item);
            let radius = shape.bounding_radius();
            let position = spot.place(&mut place, radius);
            // Random orientation, dropped from a little above the floor so it tumbles and
            // settles. Heavy items (a server rack, a cargo crate) stand upright like decor
            // instead; the values are drawn either way, so the stream stays the same.
            let drop = radius + place.random_range(0.1..0.4);
            let (yaw, pitch, roll) = (
                place.random_range(0.0..TAU),
                place.random_range(-PI..PI),
                place.random_range(-PI..PI),
            );
            let (height, rotation) = if shape.heavy {
                (shape.bottom() + 0.05, Quat::from_rotation_y(yaw))
            } else {
                (drop, Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll))
            };
            picks.push(LootPick {
                loot: Loot::Item(item),
                transform: Transform::from_translation(position + Vec3::Y * height)
                    .with_rotation(rotation),
            });
        }
    }
    picks
}

/// The floor of one [`LootSpawn`]'s cell, and the picks already placed on it.
struct SpawnSpot {
    /// Center of the cell's floor.
    floor: Vec3,
    /// Half the floor space around `floor` that is clear of walls.
    clear_half: f32,
    /// Whether the spawn's room is big enough for decor.
    big_room: bool,
    /// `(position on the floor, bounding radius)` of the picks placed so far.
    placed: Vec<(Vec3, f32)>,
}

impl SpawnSpot {
    fn new(spawn: &LootSpawn, layout: &StationLayout, settings: &StationSettings) -> Self {
        let room = layout.rooms.get(spawn.room);
        let is_hallway = room.is_some_and(|room| room.kind == RoomKind::Hallway);
        let big_room = room.is_some_and(|room| {
            room.kind == RoomKind::Room && room.size.x * room.size.z >= DECOR_MIN_CELLS
        });
        let clear_half = if is_hallway {
            settings.hallway_size.x * 0.5
        } else {
            settings.cell_size.x.min(settings.cell_size.z) * 0.5 - WALL_THICKNESS
        };
        Self {
            floor: cell_floor_center(spawn.cell, settings.cell_size),
            clear_half,
            big_room,
            placed: Vec::new(),
        }
    }

    /// A spot on the floor for a pick of `radius`, clear of the walls and, if one of
    /// [`SPOT_ATTEMPTS`] tries finds it, of the picks already placed. Otherwise the last try,
    /// raised above everything placed so far so it drops onto them rather than into them.
    ///
    /// Always draws the same number of values, so the stream doesn't depend on crowding.
    fn place(&mut self, rng: &mut impl Rng, radius: f32) -> Vec3 {
        let limit = self.clear_half - radius - 0.1;
        let mut position = self.floor;
        let mut clear = false;
        for _ in 0..SPOT_ATTEMPTS {
            let x = rng.random_range(-1.0..1.0f32);
            let z = rng.random_range(-1.0..1.0f32);
            if clear {
                continue;
            }
            position = self.floor + Vec3::new(x, 0.0, z) * limit.max(0.0);
            clear = self.placed.iter().all(|&(other, other_radius)| {
                other.distance(position) >= other_radius + radius + PICK_GAP
            });
        }
        let lift = if clear {
            0.0
        } else {
            self.placed.iter().map(|&(_, r)| 2.0 * r + PICK_GAP).sum()
        };
        self.placed.push((position, radius));
        position + Vec3::Y * lift
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use planetes_station_gen::RoomCatalog;
    use std::collections::HashSet;

    fn layout(seed: u64) -> (StationLayout, StationSettings) {
        let catalog = RoomCatalog::default_catalog();
        let mut settings = StationSettings::default();
        settings.generator.seed = Some(seed);
        let layout =
            planetes_station_gen::generate(&catalog, &settings.generator, settings.entrance);
        (layout, settings)
    }

    fn items(plan: &[LootPick]) -> impl Iterator<Item = &ItemInstance> {
        plan.iter().filter_map(|pick| match &pick.loot {
            Loot::Item(item) => Some(item),
            Loot::Decor(_) => None,
        })
    }

    #[test]
    fn loot_is_reproducible_from_the_seed() {
        let shapes = PropShapes::default();
        let items_catalog = ItemCatalog::default_catalog();
        let mut plans = Vec::new();
        for seed in [3, 3, 4] {
            let (layout, settings) = layout(seed);
            let plan = plan_loot(&layout, &settings, &shapes, &items_catalog);
            // Every spawn rolls at least one item.
            assert!(items(&plan).count() >= layout.loot.len());
            plans.push(plan);
        }
        assert!(!plans[0].is_empty());
        assert_eq!(plans[0], plans[1]);
        assert_ne!(plans[0], plans[2]);
        // Uids are unique within a station, and items are known defs.
        let mut uids = HashSet::new();
        for item in items(&plans[0]) {
            assert!(uids.insert(item.uid), "{item:?}");
            assert!(items_catalog.def_of(item).is_some(), "{item:?}");
        }
        // Decor is only ever the decor props.
        for pick in plans.iter().flatten() {
            if let Loot::Decor(key) = &pick.loot {
                assert!(DECOR_LOOT.contains(&key.as_str()), "{pick:?}");
            }
        }
    }

    #[test]
    fn a_uid_salt_changes_only_the_uids() {
        let shapes = PropShapes::default();
        let items_catalog = ItemCatalog::default_catalog();
        let (layout, settings) = layout(3);
        let plain = plan_loot(&layout, &settings, &shapes, &items_catalog);
        assert_eq!(
            plan_loot_with_uid_salt(&layout, &settings, &shapes, &items_catalog, 0),
            plain
        );
        let salted = plan_loot_with_uid_salt(&layout, &settings, &shapes, &items_catalog, 77);
        assert_eq!(salted.len(), plain.len());
        for (a, b) in plain.iter().zip(&salted) {
            assert_eq!(a.transform, b.transform);
            match (&a.loot, &b.loot) {
                (Loot::Item(a), Loot::Item(b)) => {
                    assert_eq!((&a.def, a.count), (&b.def, b.count));
                    assert_ne!(a.uid, b.uid);
                }
                (a, b) => assert_eq!(a, b),
            }
        }
    }

    #[test]
    fn every_spawned_item_has_a_builtin_shape() {
        let shapes = PropShapes::default();
        let items_catalog = ItemCatalog::default_catalog();
        let mut seen = HashSet::new();
        for seed in 0..20 {
            let (layout, settings) = layout(seed);
            for item in items(&plan_loot(&layout, &settings, &shapes, &items_catalog)) {
                let def = items_catalog.def_of(item).expect("known def");
                assert!(shapes.get(&def.prop).is_some(), "{}: {}", def.id, def.prop);
                seen.insert(def.id.clone());
            }
        }
        // Enough seeds to see a good spread of the table.
        assert!(seen.len() > 10, "{seen:?}");
    }

    #[test]
    fn picks_at_one_spawn_do_not_overlap() {
        let shapes = PropShapes::default();
        let mut spot = SpawnSpot {
            floor: Vec3::ZERO,
            clear_half: 2.3,
            big_room: false,
            placed: Vec::new(),
        };
        let mut rng = StdRng::seed_from_u64(7);
        let radius = shapes.get("toolbox").expect("toolbox").bounding_radius();
        let positions: Vec<_> = (0..6).map(|_| spot.place(&mut rng, radius)).collect();
        for (i, a) in positions.iter().enumerate() {
            for b in &positions[..i] {
                assert!(a.distance(*b) >= 2.0 * radius, "{a} {b}");
            }
        }
    }

    #[test]
    fn no_station_table_means_decor_only() {
        let (layout, settings) = layout(3);
        let shapes = PropShapes::default();
        let empty_tables = ItemCatalog::new(
            ItemCatalog::default_catalog().items().to_vec(),
            Default::default(),
        )
        .expect("valid");
        let plan = plan_loot(&layout, &settings, &shapes, &empty_tables);
        assert!(plan.iter().all(|pick| matches!(pick.loot, Loot::Decor(_))));
        // And with no decor shapes either, nothing at all.
        assert!(plan_loot(&layout, &settings, &PropShapes::empty(), &empty_tables).is_empty());
    }
}
