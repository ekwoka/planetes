//! Props that are items: [`WorldItem`] and [`spawn_item`].
//!
//! An item lying in the world is an ordinary prop (a [`PropShape`] from the [`PropShapes`]
//! registry, picked by the def's [`prop`](ItemDef::prop) key) that also carries the
//! [`ItemInstance`] it stands for, in [`WorldItem`]. Heavy props that are not items
//! (pillars, pallets) stay plain [`HeavyProp`](crate::HeavyProp)s without one.
//!
//! The shape gives the prop its colliders, meshes and color; the *item* gives it its name
//! (the def's, not the shape's: a "Cargo Crate" item on the "Large Crate" shape is labeled
//! "Cargo Crate"), its mass and its family. The physics [`Mass`](avian3d::prelude::Mass) is
//! the def's mass times the stack count ([`item_mass`]), the same number encumbrance
//! uses, so what the player feels pushing or carrying it matches the inventory. From
//! [`HEAVY_ITEM_MASS`] (the pickup limit, 20 kg) up an item is a
//! [`HeavyProp`](crate::HeavyProp), pushed rather than picked up, even on a shape
//! registered as light (the server rack, the reactor core); below it, a
//! [`PickupItem`](crate::PickupItem). There is no band in between: a prop avian_pickup
//! refuses is always a heavy prop, labeled with the push hint.
//!
//! # Missing shapes
//!
//! An item whose `prop` key isn't registered (a new item before its art, a typo in the
//! RON) still spawns, as a generic box sized from its grid footprint and mass
//! ([`fallback_shape`]), with a warning. An item whose def isn't in the catalog at all (an
//! old save, a removed item) spawns as a generic box too, named by its id. Losing an item
//! silently would be worse than drawing it as a box.
//!
//! # Labels
//!
//! [`spawn_item`] adds an [`ItemLabel`] with the item's name, rarity and value
//! ([`item_label`]); a [`PickupItem`](crate::PickupItem) that has one shows it instead of
//! its plain [`Name`], while it is the [`PickupTarget`](crate::PickupTarget). Heavy items
//! (from [`HEAVY_ITEM_MASS`] up) can't be picked up, but they are loot to push back to the
//! ship, so they are labeled too: the [`ItemLabel`] plus
//! [`HEAVY_ITEM_HINT`](crate::HEAVY_ITEM_HINT), shown while the player looks at them (the
//! [`LookTarget`](crate::LookTarget)). Heavy props that are not items stay unlabeled.

use bevy::prelude::*;
use planetes_items::{ItemCatalog, ItemDef, ItemInstance, Rarity};

use crate::shape::{Part, PropShape, PropShapes, Shape, prop_scene};

/// The item a physical prop is: on every prop spawned by [`spawn_item`].
///
/// The instance is the same value that moves into grids and the stash, so stowing the prop
/// and dropping it again keeps its uid, count and state.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct WorldItem(pub ItemInstance);

/// The text of an item prop's floating label: name, rarity and value (see [`item_label`]).
///
/// Kept apart from the label itself so that, whichever of this and
/// [`PickupItem`](crate::PickupItem) lands on the entity first, the label ends up showing
/// this text rather than the plain [`Name`] (see the observers in the crate root).
/// Change it to change the label.
#[derive(Component, Clone, Debug, PartialEq, Eq)]
pub struct ItemLabel(pub String);

/// Item props this heavy (kg, the whole stack) or heavier are [`HeavyProp`](crate::HeavyProp)s,
/// pushed rather than picked up, whatever their shape says.
///
/// The same as [`MAX_PICKUP_MASS`](crate::pickup::MAX_PICKUP_MASS), the mass from which
/// avian_pickup refuses a prop, so every item is either one the player can pick up or a
/// heavy prop labeled with the push hint. With two thresholds, a stack between them (say
/// 20 scrap at 30 kg) would be a [`PickupItem`](crate::PickupItem) that can't be picked
/// up and has no hint.
pub const HEAVY_ITEM_MASS: f32 = crate::pickup::MAX_PICKUP_MASS;
/// Smallest physics mass (kg) of an item prop.
const MIN_ITEM_MASS: f32 = 0.05;

/// Grid cell size (in meters) a [`fallback_shape`] box is drawn at, per footprint cell.
pub const FALLBACK_CELL_SIZE: f32 = 0.15;
/// Density (kg/m³) a [`fallback_shape`] box is sized from: roughly packed equipment.
const FALLBACK_DENSITY: f32 = 400.0;
/// Color of a [`fallback_shape`]: a loud magenta, so missing art stands out in testing.
const FALLBACK_COLOR: Color = Color::srgb(0.75, 0.25, 0.7);

/// Spawns `item` as a prop at `transform`, with [`WorldItem`] and an [`ItemLabel`].
///
/// The shape is [`item_shape`]: the def's [`prop`](ItemDef::prop) key in `shapes`, renamed
/// to the item's name. An unknown key, or an item whose def isn't in `catalog`, warns and
/// spawns a [`fallback_shape`] instead (see the [module docs](self)), so this always
/// spawns.
pub fn spawn_item<'a>(
    commands: &'a mut Commands,
    shapes: &PropShapes,
    catalog: &ItemCatalog,
    item: ItemInstance,
    transform: Transform,
) -> EntityCommands<'a> {
    let label = match catalog.def_of(&item) {
        Some(def) => {
            if shapes.get(&def.prop).is_none() {
                warn!(
                    "Item \"{}\" names unknown prop shape \"{}\"; spawning it as a generic box",
                    def.id, def.prop
                );
            }
            item_label(def, &item)
        }
        None => {
            warn!(
                "Item \"{}\" isn't in the item catalog; spawning it as a generic box",
                item.def
            );
            item.def.to_string()
        }
    };
    let shape = item_shape(shapes, catalog, &item);
    let mut entity = commands.spawn_scene(prop_scene(&shape, transform));
    entity.insert((WorldItem(item), ItemLabel(label)));
    entity
}

/// Rewrites the prop `entity` to stand for `item` instead of what it was: its
/// [`WorldItem`], its [`ItemLabel`] (so its floating label), its physics
/// [`Mass`](avian3d::prelude::Mass) ([`item_mass`]) and its family ([`PickupItem`](crate::PickupItem)
/// below [`HEAVY_ITEM_MASS`], [`HeavyProp`](crate::HeavyProp) from it), all together, so the
/// four never disagree. The shape (colliders, meshes) stays: use this when a stack changes
/// count (a partial stow leaves the rest in the world), not to turn one item into another.
///
/// An item whose def `catalog` doesn't know keeps its label text as the id and a mass of
/// the old prop's.
///
/// While avian_pickup holds a prop it swaps the prop's `Mass` for a pickup mass and puts
/// the real one back on release, which would undo the mass written here. Release the prop
/// first (remove `Holding` from the actor), in an earlier command: commands apply one at a
/// time with the observers' commands flushed in between, so the release has restored the
/// old mass by the time this one's write lands.
pub fn set_world_item(entity: &mut EntityCommands, catalog: &ItemCatalog, item: ItemInstance) {
    let Some(def) = catalog.def_of(&item) else {
        let label = item.def.to_string();
        entity.insert((WorldItem(item), ItemLabel(label)));
        return;
    };
    let mass = item_mass(def, &item);
    let label = item_label(def, &item);
    entity.insert((
        WorldItem(item),
        ItemLabel(label),
        avian3d::prelude::Mass(mass),
    ));
    if mass >= HEAVY_ITEM_MASS {
        entity
            .remove::<crate::PickupItem>()
            .insert(crate::HeavyProp);
    } else {
        entity
            .remove::<crate::HeavyProp>()
            .insert(crate::PickupItem);
    }
}

/// The shape `item` is drawn with: its def's prop, renamed to the item's name, or a
/// [`fallback_shape`] when the key is unknown. An item whose def isn't in `catalog` gets a
/// generic box named by its id.
///
/// Silent, so planning code (the station's loot placement sizes picks with it) can call it
/// freely; [`spawn_item`] does the warning.
pub fn item_shape(shapes: &PropShapes, catalog: &ItemCatalog, item: &ItemInstance) -> PropShape {
    let Some(def) = catalog.def_of(item) else {
        return fallback_box(item.def.as_str(), None, 1.0);
    };
    let shape = shapes
        .get(&def.prop)
        .cloned()
        .unwrap_or_else(|| fallback_shape(def));
    let mass = item_mass(def, item);
    PropShape {
        name: def.name.clone(),
        mass,
        heavy: mass >= HEAVY_ITEM_MASS,
        ..shape
    }
}

/// The physics mass of `item`'s prop: the def's mass times the stack count, the same mass
/// encumbrance uses. Kept a little above zero (a def may say 0 kg, avian needs a positive
/// mass).
pub fn item_mass(def: &ItemDef, item: &ItemInstance) -> f32 {
    let mass = def.mass * f32::from(item.count.max(1));
    if mass.is_finite() {
        mass.max(MIN_ITEM_MASS)
    } else {
        1.0
    }
}

/// A plain box standing in for `def` when its prop shape is missing.
///
/// Sized from the grid footprint ([`FALLBACK_CELL_SIZE`] per cell across, and as tall as
/// the mass needs at a packed-equipment density), or for hand-carry items (no `size`) a
/// cube from the mass alone. Its mass is the def's, and it is heavy from
/// [`HEAVY_ITEM_MASS`] up, like every item prop.
pub fn fallback_shape(def: &ItemDef) -> PropShape {
    fallback_box(&def.name, def.size, def.mass)
}

fn fallback_box(name: &str, size: Option<UVec2>, mass: f32) -> PropShape {
    let mass = if mass.is_finite() {
        mass.max(MIN_ITEM_MASS)
    } else {
        1.0
    };
    let extent = match size {
        Some(size) => {
            let x = size.x.max(1) as f32 * FALLBACK_CELL_SIZE;
            let z = size.y.max(1) as f32 * FALLBACK_CELL_SIZE;
            let y = (mass / (FALLBACK_DENSITY * x * z)).clamp(0.04, 0.6);
            Vec3::new(x, y, z)
        }
        None => Vec3::splat((mass / FALLBACK_DENSITY).cbrt().clamp(0.3, 1.2)),
    };
    PropShape {
        name: name.to_owned(),
        parts: vec![Part::new(Shape::Box(extent))],
        mass,
        color: FALLBACK_COLOR,
        heavy: mass >= HEAVY_ITEM_MASS,
    }
}

/// The label text of `item`: its name (with the count for a stack), then its rarity
/// tag and stack value, e.g.
///
/// ```text
/// Copper Wire x3
/// [Common] value: 36 cr
/// ```
pub fn item_label(def: &ItemDef, item: &ItemInstance) -> String {
    let value = u64::from(def.base_value) * u64::from(item.count);
    let count = if item.count > 1 {
        format!(" x{}", item.count)
    } else {
        String::new()
    };
    format!(
        "{}{count}\n[{}] value: {value} cr",
        def.name,
        rarity_name(def.rarity)
    )
}

/// Display name of a rarity, for labels.
pub fn rarity_name(rarity: Rarity) -> &'static str {
    match rarity {
        Rarity::Common => "Common",
        Rarity::Uncommon => "Uncommon",
        Rarity::Rare => "Rare",
        Rarity::Exotic => "Exotic",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use planetes_items::{ItemId, ItemUid};

    #[test]
    fn label_shows_name_count_rarity_and_stack_value() {
        let catalog = ItemCatalog::default_catalog();
        let wire = catalog
            .instance("copper_wire", ItemUid(1), 3)
            .expect("copper_wire");
        let def = catalog.def_of(&wire).expect("def");
        assert_eq!(
            item_label(def, &wire),
            format!("Copper Wire x3\n[Common] value: {} cr", def.base_value * 3)
        );
        let rack = catalog
            .instance("server_rack", ItemUid(2), 1)
            .expect("server_rack");
        let def = catalog.def_of(&rack).expect("def");
        assert_eq!(
            item_label(def, &rack),
            format!("Server Rack\n[Rare] value: {} cr", def.base_value)
        );
    }

    #[test]
    fn every_default_item_has_a_builtin_shape() {
        let catalog = ItemCatalog::default_catalog();
        let shapes = PropShapes::default();
        for def in catalog.items() {
            assert!(shapes.get(&def.prop).is_some(), "{}: {}", def.id, def.prop);
        }
    }

    #[test]
    fn item_shape_takes_the_item_name() {
        let catalog = ItemCatalog::default_catalog();
        let shapes = PropShapes::default();
        let rack = catalog
            .instance("server_rack", ItemUid(1), 1)
            .expect("server_rack");
        let shape = item_shape(&shapes, &catalog, &rack);
        let prop = shapes.get("server_rack").expect("shape");
        assert_eq!(shape.name, "Server Rack");
        assert_eq!(shape.parts, prop.parts);

        // The item's name, not the shape's.
        let crate_ = catalog
            .instance("cargo_crate", ItemUid(2), 1)
            .expect("cargo_crate");
        assert_ne!(shapes.get("crate").expect("crate").name, "Cargo Crate");
        assert_eq!(item_shape(&shapes, &catalog, &crate_).name, "Cargo Crate");
    }

    #[test]
    fn item_mass_and_family_follow_the_item() {
        let catalog = ItemCatalog::default_catalog();
        let shapes = PropShapes::default();
        for def in catalog.items() {
            for count in [1, def.stack] {
                let item = def.instance(ItemUid(1), count);
                let shape = item_shape(&shapes, &catalog, &item);
                let mass = def.mass * f32::from(count);
                assert_eq!(shape.mass, mass.max(MIN_ITEM_MASS), "{} x{count}", def.id);
                assert_eq!(shape.heavy, mass >= HEAVY_ITEM_MASS, "{} x{count}", def.id);
            }
        }
        // Heavy even though their shapes are registered as light.
        for id in ["server_rack", "reactor_core"] {
            assert!(!shapes.get(id).expect("shape").heavy, "{id}");
            let item = catalog.instance(id, ItemUid(1), 1).expect("item");
            assert!(item_shape(&shapes, &catalog, &item).heavy, "{id}");
        }
        let wire = catalog
            .instance("copper_wire", ItemUid(1), 1)
            .expect("copper_wire");
        assert!(!item_shape(&shapes, &catalog, &wire).heavy);
    }

    #[test]
    fn unknown_props_and_defs_fall_back_to_a_box() {
        let catalog = ItemCatalog::default_catalog();
        let wire = catalog
            .instance("copper_wire", ItemUid(1), 1)
            .expect("copper_wire");
        let shape = item_shape(&PropShapes::empty(), &catalog, &wire);
        assert_eq!(shape.name, "Copper Wire");
        assert_eq!(shape, fallback_shape(catalog.def_of(&wire).expect("def")));

        let ghost = ItemInstance {
            def: ItemId::new("no_such_item"),
            ..wire
        };
        let shape = item_shape(&PropShapes::default(), &catalog, &ghost);
        assert_eq!(shape.name, "no_such_item");
        assert!(!shape.heavy);
    }

    #[test]
    fn fallback_boxes_follow_footprint_and_mass() {
        let catalog = ItemCatalog::default_catalog();
        for def in catalog.items() {
            let shape = fallback_shape(def);
            assert_eq!(shape.heavy, def.mass >= HEAVY_ITEM_MASS, "{}", def.id);
            assert_eq!(shape.mass, def.mass.max(MIN_ITEM_MASS), "{}", def.id);
            let [part] = shape.parts.as_slice() else {
                panic!("{}: one part", def.id);
            };
            let Shape::Box(extent) = part.shape else {
                panic!("{}: a box", def.id);
            };
            if let Some(size) = def.size {
                assert_eq!(extent.x, size.x as f32 * FALLBACK_CELL_SIZE, "{}", def.id);
                assert_eq!(extent.z, size.y as f32 * FALLBACK_CELL_SIZE, "{}", def.id);
            }
            assert!(extent.min_element() > 0.0, "{}", def.id);
        }
    }
}

#[cfg(test)]
mod app_tests {
    use super::*;
    use crate::{FloatingLabel, HeavyProp, LabelShown, PickupItem};
    use avian3d::prelude::Mass;
    use planetes_items::ItemUid;

    /// Just enough of an app to spawn prop scenes and run the label observers.
    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            AssetPlugin::default(),
            bevy::mesh::MeshPlugin,
            bevy::scene::ScenePlugin,
        ))
        .init_asset::<StandardMaterial>()
        .add_observer(crate::label_pickup_items)
        .add_observer(crate::label_heavy_items)
        .add_observer(crate::label_item_props);
        app.finish();
        app
    }

    #[test]
    fn spawned_items_carry_their_instance_mass_and_item_label() {
        let mut app = app();
        let catalog = ItemCatalog::default_catalog();
        let shapes = PropShapes::default();
        let wire = catalog
            .instance("copper_wire", ItemUid(8), 3)
            .expect("copper_wire");
        let rack = catalog
            .instance("server_rack", ItemUid(9), 1)
            .expect("server_rack");
        let (light, heavy, plain) = {
            let world = app.world_mut();
            let mut queue = bevy::ecs::world::CommandQueue::default();
            let mut commands = Commands::new(&mut queue, world);
            let mut spawn = |item: &ItemInstance| {
                spawn_item(
                    &mut commands,
                    &shapes,
                    &catalog,
                    item.clone(),
                    Transform::default(),
                )
                .id()
            };
            let light = spawn(&wire);
            let heavy = spawn(&rack);
            let plain = crate::spawn_prop(&mut commands, &shapes, "wrench", Transform::default())
                .expect("wrench")
                .id();
            queue.apply(world);
            (light, heavy, plain)
        };
        app.update();
        let world = app.world();

        // A light item: pickable, the stack's mass, and the item's label.
        let def = catalog.def_of(&wire).expect("def");
        assert_eq!(
            world.get::<WorldItem>(light),
            Some(&WorldItem(wire.clone()))
        );
        assert!(world.get::<PickupItem>(light).is_some());
        assert_eq!(world.get::<Mass>(light), Some(&Mass(def.mass * 3.0)));
        assert_eq!(
            world.get::<Name>(light).map(Name::as_str),
            Some("Copper Wire")
        );
        assert_eq!(
            world.get::<FloatingLabel>(light),
            Some(&FloatingLabel(item_label(def, &wire)))
        );

        // A 90 kg item on a light shape: heavy and pushed, but labeled like a light item,
        // plus the hint, and hidden until the player looks at it.
        let def = catalog.def_of(&rack).expect("def");
        assert_eq!(
            world.get::<WorldItem>(heavy),
            Some(&WorldItem(rack.clone()))
        );
        assert!(world.get::<HeavyProp>(heavy).is_some());
        assert!(world.get::<PickupItem>(heavy).is_none());
        assert_eq!(world.get::<Mass>(heavy), Some(&Mass(def.mass)));
        assert_eq!(
            world.get::<Name>(heavy).map(Name::as_str),
            Some("Server Rack")
        );
        assert_eq!(
            world.get::<FloatingLabel>(heavy),
            Some(&FloatingLabel(format!(
                "Server Rack\n[Rare] value: {} cr\n{}",
                def.base_value,
                crate::HEAVY_ITEM_HINT
            )))
        );
        assert_eq!(world.get::<LabelShown>(heavy), Some(&LabelShown(false)));

        // Plain props keep their name-only label.
        assert!(world.get::<WorldItem>(plain).is_none());
        assert_eq!(
            world.get::<FloatingLabel>(plain),
            Some(&FloatingLabel("Wrench".to_owned()))
        );
    }

    /// A stack between the pickup limit and the old 60 kg heavy threshold used to be a
    /// `PickupItem` avian_pickup refused, with no hint. Now it is heavy and says so.
    #[test]
    fn stacks_too_heavy_to_pick_up_are_heavy_props_with_the_hint() {
        let mut app = app();
        let mut scrap = ItemCatalog::default_catalog()
            .get("scrap_metal")
            .expect("scrap_metal")
            .clone();
        scrap.stack = 40;
        let catalog = ItemCatalog::new(vec![scrap], Default::default()).expect("catalog");
        let shapes = PropShapes::default();
        // 20 x 1.5 kg: over the pickup limit, under the old heavy threshold.
        let stack = catalog
            .instance("scrap_metal", ItemUid(1), 20)
            .expect("scrap_metal");
        let def = catalog.def_of(&stack).expect("def");
        assert_eq!(item_mass(def, &stack), 30.0);
        assert!(item_mass(def, &stack) >= crate::pickup::MAX_PICKUP_MASS);

        let entity = {
            let world = app.world_mut();
            let mut queue = bevy::ecs::world::CommandQueue::default();
            let mut commands = Commands::new(&mut queue, world);
            let entity = spawn_item(
                &mut commands,
                &shapes,
                &catalog,
                stack.clone(),
                Transform::default(),
            )
            .id();
            queue.apply(world);
            entity
        };
        app.update();
        let world = app.world();

        assert!(world.get::<HeavyProp>(entity).is_some());
        assert!(world.get::<PickupItem>(entity).is_none());
        assert_eq!(world.get::<Mass>(entity), Some(&Mass(30.0)));
        assert_eq!(
            world.get::<FloatingLabel>(entity),
            Some(&FloatingLabel(crate::heavy_item_label(&item_label(
                def, &stack
            ))))
        );
    }
}

#[cfg(test)]
mod set_world_item_tests {
    use super::*;
    use crate::{HeavyProp, PickupItem};
    use avian3d::prelude::Mass;
    use planetes_items::ItemUid;

    #[test]
    fn rewrites_item_label_mass_and_family_together() {
        let mut app = App::new();
        let catalog = ItemCatalog::default_catalog();
        let wire = catalog
            .instance("copper_wire", ItemUid(1), 10)
            .expect("copper_wire");
        let prop = app
            .world_mut()
            .spawn((WorldItem(wire.clone()), PickupItem))
            .id();
        let rest = ItemInstance { count: 4, ..wire };
        {
            let world = app.world_mut();
            let mut queue = bevy::ecs::world::CommandQueue::default();
            let mut commands = Commands::new(&mut queue, world);
            set_world_item(&mut commands.entity(prop), &catalog, rest.clone());
            queue.apply(world);
        }
        let def = catalog.def_of(&rest).expect("def");
        let world = app.world();
        assert_eq!(world.get::<WorldItem>(prop), Some(&WorldItem(rest.clone())));
        assert_eq!(
            world.get::<ItemLabel>(prop),
            Some(&ItemLabel(item_label(def, &rest)))
        );
        assert_eq!(world.get::<Mass>(prop), Some(&Mass(def.mass * 4.0)));
        assert!(world.get::<PickupItem>(prop).is_some());
        assert!(world.get::<HeavyProp>(prop).is_none());
    }
}
