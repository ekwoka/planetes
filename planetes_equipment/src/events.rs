//! What goes in ([`UseRequest`]) and what comes out ([`EquipmentUse`], [`UseBlocked`],
//! [`EquipmentDepleted`]).

use bevy_ecs::{entity::Entity, event::EntityEvent, message::Message};
use bevy_math::{Dir3, Vec3};
use planetes_items::{ItemId, ItemInstance, ItemUid, ToolKind};

use crate::UseMode;

/// Which use button: [`UseEquipped`](planetes_character::UseEquipped) or
/// [`AltUseEquipped`](planetes_character::AltUseEquipped).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UseSlot {
    Primary,
    Alt,
}

/// Asks to use `user`'s [`Equipped`](crate::Equipped) item this frame.
///
/// The plugin writes these from the player's use actions in
/// [`EquipmentSystems::Input`](crate::EquipmentSystems::Input): one per frame the
/// button is down, with `pressed` on its first frame. Anything else that should use
/// equipment (an AI, a cutscene, a test) writes them the same way, before
/// [`EquipmentSystems::Use`](crate::EquipmentSystems::Use).
///
/// [Press](UseMode::Press) tools only act on requests with `pressed`; [hold](UseMode::Hold)
/// tools act on every request, so send one per frame for as long as the use lasts.
#[derive(Message, Clone, Copy, Debug, PartialEq, Eq)]
pub struct UseRequest {
    pub user: Entity,
    pub slot: UseSlot,
    /// The first frame of this press (the action's `Start`).
    pub pressed: bool,
}

/// Where the use ray hit, avian's `RayHitData` plus the point and the rigid body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UseHit {
    /// The collider that was hit.
    pub entity: Entity,
    /// The rigid body the collider belongs to, if any. Props are built from several
    /// collider parts, so game code that looks for a component on the prop (a door, a
    /// locker) usually wants this rather than [`entity`](Self::entity).
    pub body: Option<Entity>,
    /// World-space point of the hit.
    pub point: Vec3,
    /// World-space surface normal at the hit.
    pub normal: Vec3,
    /// Distance from the ray origin, in m.
    pub distance: f32,
}

/// A use of an equipped tool: triggered on the user for every use that passed the
/// [hands rule](crate#hands-rule) and the charge check.
///
/// **Tools are observers of this event**, registered by the game and filtered by
/// [`tool`](Self::tool) (or by the item's def/tags through [`def`](Self::def) and the
/// catalog). This crate implements no tool behavior.
///
/// **Charge is paid only if an observer calls [`consume`](Self::consume).** The cutter
/// pointed at a bare wall does nothing, so it shouldn't burn fuel; a scanner pulse always
/// does something, so its observer always consumes. Opt-in rather than opt-out because
/// the observer that knows the use did something is the one that pays for it: an
/// unhandled tool, or one aimed at nothing it acts on, stays free, and the cost can never
/// be paid twice however many observers react (consuming is idempotent). The cost is
/// fixed by the pipeline ([`cost`](Self::cost)); other fields are a snapshot, and changing
/// them in an observer has no effect.
///
/// ```ignore
/// app.add_observer(|mut use_: On<EquipmentUse>, doors: Query<&mut Sealed>| {
///     if use_.tool != ToolKind::Cutter { return; }
///     let Some(door) = use_.hit.and_then(|hit| hit.body) else { return; };
///     if let Ok(mut sealed) = doors.get_mut(door) {
///         sealed.cut(use_.dt);
///         use_.consume();
///     }
/// });
/// ```
///
/// Ballistic weapons plug in the same way later: an observer on their kind that hands
/// [`origin`](Self::origin) and [`direction`](Self::direction) to
/// `avian_bullet_trajectory` instead of using the hitscan
/// [`hit`](Self::hit).
#[derive(EntityEvent, Clone, Debug, PartialEq)]
pub struct EquipmentUse {
    /// Who used it (the entity with [`Equipped`](crate::Equipped)).
    #[event_target]
    pub user: Entity,
    /// The equipped instance's uid.
    pub item: ItemUid,
    /// The equipped instance's def, to look up the catalog entry (tags, name).
    pub def: ItemId,
    pub tool: ToolKind,
    pub slot: UseSlot,
    pub mode: UseMode,
    /// The first frame of this press. Always `true` for press tools; for hold tools,
    /// where a sound or effect should start.
    pub pressed: bool,
    /// Where the use ray starts: the camera.
    pub origin: Vec3,
    /// The use ray's direction: the camera's view.
    pub direction: Dir3,
    /// What the ray hit within the tool's range, if anything.
    pub hit: Option<UseHit>,
    /// Frame time, in s. A hold tool's effect per frame should scale with it, like its
    /// cost does.
    pub dt: f32,
    /// Charge before this use.
    pub charge: f32,
    cost: f32,
    consumed: bool,
}

impl EquipmentUse {
    /// A use event with the given snapshot, not yet consumed.
    pub fn new(
        user: Entity,
        item: &ItemInstance,
        tool: ToolKind,
        slot: UseSlot,
        mode: UseMode,
        pressed: bool,
        origin: Vec3,
        direction: Dir3,
        hit: Option<UseHit>,
        dt: f32,
        cost: f32,
    ) -> Self {
        Self {
            user,
            item: item.uid,
            def: item.def.clone(),
            tool,
            slot,
            mode,
            pressed,
            origin,
            direction,
            hit,
            dt,
            charge: item.state.charge.unwrap_or(0.0),
            cost,
            consumed: false,
        }
    }

    /// Pay for this use: [`cost`](Self::cost) is taken from the item's charge once every
    /// observer has run. Calling it again (or from several observers) charges only once.
    pub fn consume(&mut self) {
        self.consumed = true;
    }

    /// Whether an observer has [consumed](Self::consume) this use so far.
    pub fn is_consumed(&self) -> bool {
        self.consumed
    }

    /// What this use costs if consumed: `use_cost` for a press, `use_cost × dt` for a
    /// frame of a hold.
    pub fn cost(&self) -> f32 {
        self.cost
    }
}

/// Why a use didn't happen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockReason {
    /// The pickup actor is holding a prop: see the [hands rule](crate#hands-rule).
    HandsFull,
    /// Not enough charge for a press, or none left for a hold.
    NoCharge,
}

/// Triggered on the user when a use button is pressed with a tool equipped but the use
/// is refused. For the HUD ("hands full", an empty click).
///
/// Only on the press (the request's `pressed` frame), never every frame of a hold. Not
/// triggered with nothing equipped: an empty-handed click isn't a refused use.
#[derive(EntityEvent, Clone, Copy, Debug, PartialEq, Eq)]
pub struct UseBlocked {
    #[event_target]
    pub user: Entity,
    pub slot: UseSlot,
    pub reason: BlockReason,
}

/// Triggered on the user when a consumed use empties the equipped item's charge.
///
/// If the tool is [consumed when empty](planetes_items::ToolParams::consumed_when_empty)
/// (the patch kit), [`Equipped`](crate::Equipped) has already been cleared and `removed`
/// is `true`: the item is gone. Otherwise it stays equipped at 0 charge, to be recharged
/// or swapped.
#[derive(EntityEvent, Clone, Debug, PartialEq)]
pub struct EquipmentDepleted {
    #[event_target]
    pub user: Entity,
    /// The item as it was when it ran out (charge 0).
    pub item: ItemInstance,
    pub tool: ToolKind,
    /// Whether the item was removed from the hands.
    pub removed: bool,
}
