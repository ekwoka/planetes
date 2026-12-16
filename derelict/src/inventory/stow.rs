//! The stow/unstow bridge between world props and the loadout.
//!
//! # Stowing (G)
//!
//! [`Stow`] puts a world item into the player's [`PlayerLoadout`]. What it takes, first
//! match:
//! 1. the prop the player is **holding** (the camera's avian_pickup [`Holding`]);
//!    [`PickupTarget`] never names a held prop, so this is checked first;
//! 2. the [`PickupTarget`], if it is a [`WorldItem`];
//! 3. the [`LookTarget`], if it is a [`WorldItem`] (a light prop the pull wouldn't grab
//!    right now, or a heavy one, which then says "carry it").
//!
//! [`stow_world_item`] decides, and the prop follows:
//! - **all of it** went in: the prop is despawned;
//! - **part of it** topped up stacks ([`Stowed::Partial`]): the prop stays with the rest,
//!   its [`WorldItem`], label, mass and family rewritten together
//!   ([`planetes_props::set_world_item`]);
//! - **nothing** fits: the prop is untouched and the HUD says why ("Too big to stow: carry
//!   it" for hand-carry items, "No room" when full).
//!
//! A held prop is let go first (its `Holding` removed, which is what avian_pickup's own
//! drop does), so the hold ends cleanly, then despawned or rewritten.
//!
//! # Bags
//!
//! A bag (a `Container` item) stowed while the back slot is empty goes **on the back**
//! instead of into a grid. A bag dropped into the world with contents keeps them as a
//! [`WorldBag`] next to its [`WorldItem`]; stowing or equipping that prop brings the whole
//! [`Bag`] back. A full bag can't go in a grid (the "no nested bags" rule), so with the back
//! taken it stays in the world ("Empty the bag first").
//!
//! # Dropping
//!
//! [`spawn_taken`] puts an item taken out of the loadout (the inventory screen's drop) back
//! in the world in front of the player, as [`spawn_item`] draws it, with its [`WorldBag`]
//! when it is a bag with contents. The prop is not `StationLoot`, so the next deploy
//! clears it.

use avian3d::prelude::Mass;
use bevy::prelude::*;
use bevy_ahoy::camera::CharacterControllerCamera;
use bevy_ahoy::pickup::prelude::Holding;
use bevy_enhanced_input::prelude::Fire;
use planetes_character::Stow;
use planetes_inventory::{Bag, InventoryError, Loadout, Stowed};
use planetes_items::{ItemCatalog, ItemCategory, ItemInstance};
use planetes_props::item::{HEAVY_ITEM_MASS, item_label};
use planetes_props::{
    HeavyProp, ItemLabel, LookTarget, PickupItem, PickupTarget, PropShapes, WorldItem,
    set_world_item, spawn_item,
};

use super::moves::{Taken, inventory_notice};
use crate::catalog::Catalog;
use crate::loadout::PlayerLoadout;
use crate::run::{HudNotice, RunPlayer, RunState};

/// The contents of a bag lying in the world, next to the bag prop's [`WorldItem`] (which
/// holds the same bag item). See "Bags" in the [module docs](self).
#[derive(Component, Clone, Debug, PartialEq)]
pub struct WorldBag(pub Bag);

/// What [`stow_world_item`] did.
#[derive(Clone, Debug, PartialEq)]
pub enum StowOutcome {
    /// All of it is in the loadout.
    All,
    /// Part of it topped up stacks; this is the rest, which stays in the world.
    Partial(ItemInstance),
    /// It was a bag, and went on the back.
    EquippedBag,
}

/// Stows world item `item` (with its bag contents, if it is a [`WorldBag`]) into
/// `loadout`. See the [module docs](self). On `Err` nothing changed.
pub fn stow_world_item(
    loadout: &mut Loadout,
    catalog: &ItemCatalog,
    item: ItemInstance,
    bag: Option<Bag>,
) -> Result<StowOutcome, InventoryError> {
    let is_bag = catalog
        .def_of(&item)
        .is_some_and(|def| def.category == ItemCategory::Container && def.container.is_some());
    if is_bag && loadout.back.is_none() {
        let bag = match bag {
            Some(bag) => bag,
            None => Bag::new(catalog, item).map_err(|rejected| rejected.error)?,
        };
        loadout.equip_back(bag).map_err(|rejected| rejected.error)?;
        return Ok(StowOutcome::EquippedBag);
    }
    if bag.as_ref().is_some_and(|bag| !bag.is_empty()) {
        return Err(InventoryError::BagNotEmpty);
    }
    match loadout.stow(catalog, item) {
        Ok(Stowed::All) => Ok(StowOutcome::All),
        Ok(Stowed::Partial(rest)) => Ok(StowOutcome::Partial(rest)),
        Err(rejected) => Err(rejected.error),
    }
}

/// The notice for a stow that didn't happen.
pub fn stow_notice(error: &InventoryError) -> String {
    match error {
        InventoryError::BagNotEmpty => "Back slot taken: empty that bag first".to_owned(),
        other => inventory_notice(other),
    }
}

/// Every item a world prop stands for: the item, or a bag item and its contents.
pub fn world_item_contents(item: &WorldItem, bag: Option<&WorldBag>) -> Vec<ItemInstance> {
    match bag {
        Some(bag) => bag.0.items().cloned().collect(),
        None => vec![item.0.clone()],
    }
}

/// Asks to stow what `entity` (a run player) is targeting. Triggered by the [`Stow`]
/// action (G); tests trigger it directly.
#[derive(EntityEvent, Clone, Copy, Debug)]
pub struct StowRequest {
    pub entity: Entity,
}

/// G while playing: a [`StowRequest`].
pub fn request_stow(fire: On<Fire<Stow>>, state: Res<State<RunState>>, mut commands: Commands) {
    if state.is_playing() {
        commands.trigger(StowRequest {
            entity: fire.context,
        });
    }
}

/// Stows the held prop, else the pickup target, else the look target. See the
/// [module docs](self).
pub fn stow(
    request: On<StowRequest>,
    catalog: Catalog,
    mut players: Query<(&mut PlayerLoadout, Option<&CharacterControllerCamera>), With<RunPlayer>>,
    holding: Query<&Holding>,
    pickup: Option<Res<PickupTarget>>,
    look: Option<Res<LookTarget>>,
    items: Query<(&WorldItem, Option<&WorldBag>)>,
    mut notice: ResMut<HudNotice>,
    mut commands: Commands,
) {
    let catalog = catalog.get();
    let Ok((mut loadout, camera)) = players.get_mut(request.entity) else {
        return;
    };
    let camera = camera.map(|camera| camera.get());
    let held = camera
        .and_then(|camera| holding.get(camera).ok())
        .map(|holding| holding.0)
        .filter(|&prop| items.contains(prop));
    let target = held
        .or_else(|| pickup.and_then(|t| t.0).filter(|&e| items.contains(e)))
        .or_else(|| look.and_then(|t| t.0).filter(|&e| items.contains(e)));
    let Some(prop) = target else {
        notice.show("Nothing to stow");
        return;
    };
    let Ok((item, bag)) = items.get(prop) else {
        return;
    };
    let name = item_name(catalog, &item.0);
    let given = item.0.count;

    let mut work = loadout.0.clone();
    let outcome = stow_world_item(&mut work, catalog, item.0.clone(), bag.map(|b| b.0.clone()));
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(error) => {
            notice.show(stow_notice(&error));
            return;
        }
    };
    loadout.0 = work;
    // Let go before the prop is despawned or rewritten: see the module docs.
    if held.is_some()
        && let Some(camera) = camera
    {
        commands.entity(camera).remove::<Holding>();
    }
    match outcome {
        StowOutcome::All => {
            commands.entity(prop).despawn();
            notice.show(format!("Stowed {name}"));
        }
        StowOutcome::EquippedBag => {
            commands.entity(prop).despawn();
            notice.show(format!("{name} on your back"));
        }
        StowOutcome::Partial(rest) => {
            let stowed = given - rest.count;
            set_world_item(&mut commands.entity(prop), catalog, rest);
            notice.show(format!("Stowed {stowed} {name}: no room for the rest"));
        }
    }
}

/// The display name of `item`'s def, or its id.
pub fn item_name(catalog: &ItemCatalog, item: &ItemInstance) -> String {
    catalog
        .def_of(item)
        .map_or_else(|| item.def.to_string(), |def| def.name.clone())
}

/// Spawns `taken` as a world prop at `transform`: see "Dropping" in the
/// [module docs](self). A bag with contents gets its [`WorldBag`], the mass of the bag and
/// its contents, and a label saying how much it holds.
pub fn spawn_taken(
    commands: &mut Commands,
    shapes: &PropShapes,
    catalog: &ItemCatalog,
    taken: Taken,
    transform: Transform,
) -> Entity {
    match taken {
        Taken::Item(item) => spawn_item(commands, shapes, catalog, item, transform).id(),
        Taken::Bag(bag) => match bag.into_item() {
            Ok(item) => spawn_item(commands, shapes, catalog, item, transform).id(),
            Err(bag) => {
                let mut label = catalog.def_of(bag.item()).map_or_else(
                    || bag.item().def.to_string(),
                    |def| item_label(def, bag.item()),
                );
                label.push_str(&format!("\nHolds {} stack(s)", bag.grid().len()));
                let mass = bag.mass(catalog);
                let mut entity =
                    spawn_item(commands, shapes, catalog, bag.item().clone(), transform);
                entity.insert((ItemLabel(label), Mass(mass), WorldBag(bag)));
                // The family follows the total mass, as `set_world_item` does for a
                // stack: the bag's shape alone is light, but a full bag can be too heavy
                // to pick up, and then it must be a heavy prop (pushed, and labeled).
                if mass >= HEAVY_ITEM_MASS {
                    entity.remove::<PickupItem>().insert(HeavyProp);
                } else {
                    entity.remove::<HeavyProp>().insert(PickupItem);
                }
                entity.id()
            }
        },
    }
}

/// Where a dropped item appears: a little in front of and below the camera, upright and
/// facing the way the camera does.
pub fn drop_transform(camera: &GlobalTransform) -> Transform {
    let forward = camera.forward().as_vec3();
    let flat = Vec3::new(forward.x, 0.0, forward.z).normalize_or(Vec3::NEG_Z);
    let position = camera.translation() + flat * 1.3 + Vec3::NEG_Y * 0.4;
    Transform::from_translation(position).looking_to(flat, Vec3::Y)
}
