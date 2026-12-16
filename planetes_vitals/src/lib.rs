//! # Planetes Vitals
//!
//! Reusable survival stats: oxygen, health and suit integrity, the atmosphere volumes that
//! drain or refill oxygen, and the damage that ends a run. The rules are pure functions
//! ([`oxygen_rate`], [`leak_multiplier`], [`suffocation_damage`], [`oxygen_level`],
//! [`best_atmosphere`]); the systems in [`VitalsPlugin`] only feed them components and
//! write the results back.
//!
//! What a death *means* (the run loop), HUD styling and where hazards go are the game's.
//!
//! ```ignore
//! app.add_plugins(VitalsPlugin::default());
//! commands.spawn_scene(bsn! {
//!     @planetes_character::player() // or any entity with a collider
//!     ~{Oxygen::full(300.0)}
//!     ~{Health::full(100.0)}
//!     SuitIntegrity
//! });
//! // A pressurized room: a sensor covering it.
//! commands.spawn_scene(bsn! {
//!     Sensor
//!     ~{Collider::cuboid(8.0, 3.0, 8.0)}
//!     ~{AtmosphereVolume(Atmosphere::Pressurized)}
//! });
//! ```
//!
//! # Oxygen
//!
//! [`Oxygen`] is measured in seconds of breathing at the base rate. Each step it changes by
//! [`oxygen_rate`]: `base(atmosphere) × exertion × leak(integrity)` while draining, where
//! the base rates are [`AtmosphereRates`] (Vacuum the full rate, Thin a fraction of it) and
//! a negative base is a refill (Pressurized), which exertion and leaks don't touch.
//! [`Exertion`] is set by the app (sprinting), and a damaged [`SuitIntegrity`] leaks along
//! the linear curve `1 + leak_factor × (1 − integrity)`.
//!
//! At 0 oxygen the entity suffocates: [`VitalsSettings::suffocation_damage`] health per
//! second, as [`Damage`] of kind [`DamageKind::Suffocation`]. Damage over time rather than
//! instant death, so an empty tank is a race back to air rather than a game over.
//!
//! [`OxygenLevel`] tracks the tank against [`OxygenThresholds`] (with hysteresis) and
//! triggers [`OxygenLevelChanged`], plus [`OxygenLow`] / [`OxygenDepleted`] when it gets
//! worse: once per threshold crossing, never every frame, so the HUD and audio can react
//! to the events directly.
//!
//! # Atmosphere volumes
//!
//! A room's air is an [`AtmosphereVolume`] on an avian sensor collider. Every step, each
//! [`Oxygen`] entity's [`InAtmosphere`] is set from avian's [`CollidingEntities`](avian3d::prelude::CollidingEntities) on it
//! (which [`Oxygen`] requires): the **best** atmosphere among the volumes it overlaps, or
//! Vacuum outside all of them. Best, because a volume is breathable air: anywhere a
//! pressurized room reaches, you breathe, and a doorway where a pressurized room overlaps a
//! vented hallway gives the pressurized air. (`derelict/PLAN.md` first said "worst"; best is
//! the rule that doesn't punish standing in a doorway.)
//!
//! Volumes may change at runtime: the result is recomputed from the current component
//! values every step, so a breach venting a room is `*volume = AtmosphereVolume(Vacuum)`,
//! and a gradual vent or re-pressurization is the game stepping it through `Thin`. See
//! [`AtmosphereVolume`].
//!
//! # Damage and death
//!
//! Everything that hurts goes through the [`Damage`] message: suffocation,
//! [`DamageVolume`] sensors (live wires; they can also wear the suit), and anything the
//! game sends (falls, a debug kill key). When [`Health`] reaches 0 the entity gets the
//! [`Dead`] marker and [`Died`] is triggered exactly once; from then on vitals ignore it.
//!
//! # Consumables
//!
//! [`Oxygen::restore`], [`SuitIntegrity::repair`] and [`Health::heal`] on the components,
//! or the same as commands through [`VitalsCommandsExt`]
//! (`commands.entity(player).restore_oxygen(60.0)`) when the game only has the entity.
//!
//! # Schedule and pausing
//!
//! [`VitalsSystems`] runs in [`Update`] by default (see [`VitalsPlugin::schedule`]), scaled
//! by the generic [`Time`](bevy_time::Time), which is virtual time in `Update`: pausing
//! virtual time pauses vitals too. `Update` rather than `FixedUpdate` because the rules are
//! plain rates times delta (nothing to integrate or keep deterministic), and because game
//! code sending [`Damage`] from `Update` then never has a message land between fixed steps.
//! The sensor overlaps it reads come from avian's fixed-step physics and are at most one
//! physics step old, which nobody can feel in a breathing rate.
//!
//! Vitals stop while a [`VitalsPaused`] resource exists (menus, cutscenes, the hub). For
//! any other condition, configure the set: `app.configure_sets(Update,
//! VitalsSystems.run_if(in_state(Run::InRun)))`.

mod components;
mod events;
mod rules;
mod settings;
mod systems;

#[cfg(test)]
mod tests;

use bevy_app::{App, Plugin, Update};
use bevy_ecs::{
    resource::Resource,
    schedule::{
        InternedScheduleLabel, IntoScheduleConfigs, ScheduleLabel, SystemSet,
        common_conditions::{not, resource_exists},
    },
    system::EntityCommands,
    world::EntityWorldMut,
};

pub use components::{
    AtmosphereVolume, DamageKind, DamageVolume, Dead, Exertion, Health, InAtmosphere, Oxygen,
    OxygenLevel, SuitIntegrity,
};
pub use events::{Damage, Died, OxygenDepleted, OxygenLevelChanged, OxygenLow};
pub use planetes_station_env::Atmosphere;
pub use rules::{
    best_atmosphere, leak_multiplier, oxygen_level, oxygen_rate, step_oxygen, suffocation_damage,
};
pub use settings::{AtmosphereRates, OxygenThresholds, VitalsSettings};

/// Adds the vitals systems, the [`Damage`] message and (unless the app inserted its own)
/// the default [`VitalsSettings`].
pub struct VitalsPlugin {
    /// The schedule [`VitalsSystems`] runs in. Defaults to [`Update`]; see the
    /// [crate docs](crate#schedule-and-pausing) for why. Systems scale by `Res<Time>`, so
    /// `FixedUpdate` works as well if the game wants it.
    pub schedule: InternedScheduleLabel,
}

impl Default for VitalsPlugin {
    fn default() -> Self {
        Self {
            schedule: Update.intern(),
        }
    }
}

impl VitalsPlugin {
    /// Runs the vitals in `schedule` instead of [`Update`].
    pub fn in_schedule(schedule: impl ScheduleLabel) -> Self {
        Self {
            schedule: schedule.intern(),
        }
    }
}

impl Plugin for VitalsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<VitalsSettings>()
            .add_message::<crate::Damage>()
            .configure_sets(
                self.schedule,
                VitalsSystems.run_if(not(resource_exists::<VitalsPaused>)),
            )
            .add_systems(
                self.schedule,
                (
                    systems::track_atmosphere,
                    systems::breathe,
                    systems::apply_damage_volumes,
                    systems::apply_damage,
                    systems::update_oxygen_level,
                )
                    .chain()
                    .in_set(VitalsSystems),
            );
    }
}

/// Every vitals system, in [`VitalsPlugin::schedule`]. In order: atmosphere tracking,
/// breathing (and suffocation), damage volumes, applying [`Damage`], oxygen level events.
///
/// Order game systems that set [`Exertion`] or change volumes `.before(VitalsSystems)` to
/// have them count in the same frame, and gate it with `run_if` for game states.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VitalsSystems;

/// While this resource exists, [`VitalsSystems`] doesn't run: insert it for menus and
/// remove it to resume.
#[derive(Resource, Clone, Copy, Debug, Default)]
pub struct VitalsPaused;

/// The consumables API as entity commands, for game code that holds the entity rather than
/// the component (using an O2 canister or patch kit from the inventory).
///
/// Each does nothing if the entity lacks the component. None of them revives a [`Dead`]
/// entity.
pub trait VitalsCommandsExt {
    /// [`Oxygen::restore`] `amount` seconds.
    fn restore_oxygen(&mut self, amount: f32) -> &mut Self;
    /// [`SuitIntegrity::repair`] `amount` integrity.
    fn repair_suit(&mut self, amount: f32) -> &mut Self;
    /// [`Health::heal`] `amount` health.
    fn heal(&mut self, amount: f32) -> &mut Self;
}

impl VitalsCommandsExt for EntityCommands<'_> {
    fn restore_oxygen(&mut self, amount: f32) -> &mut Self {
        self.queue(move |mut entity: EntityWorldMut| {
            if let Some(mut oxygen) = entity.get_mut::<Oxygen>() {
                oxygen.restore(amount);
            }
        })
    }

    fn repair_suit(&mut self, amount: f32) -> &mut Self {
        self.queue(move |mut entity: EntityWorldMut| {
            if let Some(mut suit) = entity.get_mut::<SuitIntegrity>() {
                suit.repair(amount);
            }
        })
    }

    fn heal(&mut self, amount: f32) -> &mut Self {
        self.queue(move |mut entity: EntityWorldMut| {
            if let Some(mut health) = entity.get_mut::<Health>() {
                health.heal(amount);
            }
        })
    }
}
