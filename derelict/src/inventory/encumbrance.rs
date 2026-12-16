//! Encumbrance: what you carry slows you down.
//!
//! The carried mass is the loadout's ([`Loadout::total_mass`]: pockets, bag and contents,
//! belt, hands) plus the prop held in front of the camera (its item, and a dropped bag's
//! contents). Pushing a heavy prop isn't carrying it: that is physics, and the push itself
//! slows you, so it doesn't count.
//!
//! [`EncumbranceSettings::factor`] turns the mass into a speed factor: full speed up to
//! `free_mass`, then linearly slower, reaching `slow_factor` at `slow_mass` and carrying on
//! down the same slope to the `min_factor` floor. [`apply_encumbrance`] scales the ahoy
//! [`CharacterController`]'s `speed` and `max_speed` by it, from the values the
//! controller had when the player was first seen ([`BaseMovement`]), and keeps an
//! [`Encumbrance`] on the player for the HUD.
//!
//! [`Loadout::total_mass`]: planetes_inventory::Loadout::total_mass

use bevy::prelude::*;
use bevy_ahoy::CharacterController;
use bevy_ahoy::camera::CharacterControllerCamera;
use bevy_ahoy::pickup::prelude::Holding;
use planetes_items::ItemCatalog;
use planetes_props::WorldItem;

use super::stow::{WorldBag, world_item_contents};
use crate::catalog::Catalog;
use crate::loadout::PlayerLoadout;
use crate::run::RunPlayer;

/// How mass slows the player. See the [module docs](self).
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct EncumbranceSettings {
    /// Up to this mass (kg) the player moves at full speed. 15 kg is a kit, a full pocket
    /// and a few finds: looting a little costs nothing.
    pub free_mass: f32,
    /// At this mass (kg) the player moves at [`slow_factor`](Self::slow_factor) of full
    /// speed. 40 kg is a full backpack of metal, or a held toolbox on top of a loaded bag.
    pub slow_mass: f32,
    /// The speed factor at [`slow_mass`](Self::slow_mass).
    pub slow_factor: f32,
    /// The slowest the player gets, however much they carry: never a crawl, so an
    /// overloaded player can still walk back to the ship (and decide what to drop).
    pub min_factor: f32,
}

impl Default for EncumbranceSettings {
    fn default() -> Self {
        Self {
            free_mass: 15.0,
            slow_mass: 40.0,
            slow_factor: 0.5,
            min_factor: 0.4,
        }
    }
}

/// How encumbered the player is, in words, for the HUD.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncumbranceStatus {
    /// Full speed.
    Light,
    /// Slower, still under `slow_mass`.
    Burdened,
    /// At or over `slow_mass`.
    Heavy,
    /// At the speed floor.
    Overloaded,
}

impl EncumbranceStatus {
    pub fn word(self) -> &'static str {
        match self {
            Self::Light => "LIGHT",
            Self::Burdened => "BURDENED",
            Self::Heavy => "HEAVY",
            Self::Overloaded => "OVERLOADED",
        }
    }
}

impl EncumbranceSettings {
    /// The speed factor for carrying `mass` kg. See the [module docs](self).
    pub fn factor(&self, mass: f32) -> f32 {
        if !mass.is_finite() {
            return self.min_factor;
        }
        if mass <= self.free_mass {
            return 1.0;
        }
        let span = (self.slow_mass - self.free_mass).max(f32::EPSILON);
        let slope = (1.0 - self.slow_factor) / span;
        (1.0 - slope * (mass - self.free_mass)).clamp(self.min_factor, 1.0)
    }

    /// The status word for carrying `mass` kg.
    pub fn status(&self, mass: f32) -> EncumbranceStatus {
        let factor = self.factor(mass);
        if factor >= 1.0 {
            EncumbranceStatus::Light
        } else if factor <= self.min_factor {
            EncumbranceStatus::Overloaded
        } else if mass < self.slow_mass {
            EncumbranceStatus::Burdened
        } else {
            EncumbranceStatus::Heavy
        }
    }
}

/// The player's carried mass and speed factor, written by [`apply_encumbrance`].
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct Encumbrance {
    /// Kilograms carried: the loadout plus a held prop.
    pub mass: f32,
    /// Speed factor, `min_factor..=1`.
    pub factor: f32,
}

/// The controller's unencumbered speeds, taken from it the first time the player is seen.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct BaseMovement {
    pub speed: f32,
    pub max_speed: f32,
}

/// The mass of the prop held by `camera`, if it is an item.
pub fn held_mass(
    catalog: &ItemCatalog,
    camera: Option<Entity>,
    holding: &Query<&Holding>,
    items: &Query<(&WorldItem, Option<&WorldBag>)>,
) -> f32 {
    camera
        .and_then(|camera| holding.get(camera).ok())
        .and_then(|holding| items.get(holding.0).ok())
        .map_or(0.0, |(item, bag)| {
            world_item_contents(item, bag)
                .iter()
                .map(|item| catalog.mass_of(item))
                .sum()
        })
}

/// Scales every run player's speed by what they carry. See the [module docs](self).
pub fn apply_encumbrance(
    settings: Res<EncumbranceSettings>,
    catalog: Catalog,
    mut players: Query<
        (
            Entity,
            &PlayerLoadout,
            Option<&CharacterControllerCamera>,
            &mut CharacterController,
            Option<&BaseMovement>,
            Option<&Encumbrance>,
        ),
        With<RunPlayer>,
    >,
    holding: Query<&Holding>,
    items: Query<(&WorldItem, Option<&WorldBag>)>,
    mut commands: Commands,
) {
    let catalog = catalog.get();
    for (player, loadout, camera, mut controller, base, current) in &mut players {
        let base = match base {
            Some(base) => *base,
            None => {
                let base = BaseMovement {
                    speed: controller.speed,
                    max_speed: controller.max_speed,
                };
                commands.entity(player).insert(base);
                base
            }
        };
        let mass = loadout.total_mass(catalog)
            + held_mass(catalog, camera.map(|camera| camera.get()), &holding, &items);
        let factor = settings.factor(mass);
        let speed = base.speed * factor;
        let max_speed = base.max_speed * factor;
        if controller.speed != speed || controller.max_speed != max_speed {
            controller.speed = speed;
            controller.max_speed = max_speed;
        }
        let encumbrance = Encumbrance { mass, factor };
        if current != Some(&encumbrance) {
            commands.entity(player).insert(encumbrance);
        }
    }
}
