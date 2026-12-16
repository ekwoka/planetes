//! The plasma cutter: a hold tool that cuts live wires, locker locks and sealed doors.
//!
//! Every frame the use button is held, `planetes_equipment` triggers an [`EquipmentUse`]
//! with the camera ray's hit. If the hit collider is something the cutter cuts
//! ([`CutKind`]: a live wire's junction, a locked locker, a sealed door, none of them
//! [`Neutralized`]), the use is [consumed](EquipmentUse::consume) (fuel burns at the
//! catalog's `use_cost` per second, only while on a valid target) and the frame's `dt` is
//! added to the user's [`CutterProgress`]. When it reaches the target's
//! [`CutKind::secs`], [`CutThrough`] is triggered and the hazards module does the rest.
//!
//! Progress belongs to **one target**: aiming at another one starts over, so a cut can't
//! be split across targets. Letting go (or looking away at a wall) keeps it, so a cut can
//! be resumed on the same target, as with a real torch eating into the same seam.
//!
//! The hazard and door colliders are the [`Hazard`] / [`SealedDoor`] entities themselves
//! (children of the station's one static body), so the target is the hit's `entity`, not
//! its `body` (which is the station).

use bevy::prelude::*;
use planetes_equipment::{EquipmentUse, UseSlot};
use planetes_items::ToolKind;
use planetes_station::{Hazard, SealedDoor};

use crate::hazards::{CutKind, CutThrough, Neutralized};

/// How long (in s) after the last cutting frame the HUD still shows the progress.
pub const PROGRESS_LINGER_SECS: f32 = 0.25;

/// How far the cutter is through its current target. Required by `Equipped` (see the
/// tools plugin), so every tool user has one.
#[derive(Component, Default, Clone, Copy, Debug, PartialEq)]
pub struct CutterProgress {
    /// What is being cut, and what it is.
    pub target: Option<(Entity, CutKind)>,
    /// Seconds of cutting on it so far.
    pub done: f32,
    /// Seconds since the last cutting frame.
    pub idle: f32,
}

impl CutterProgress {
    /// Cuts `target` (a `kind`) for `dt` seconds. Another target than the current one
    /// starts over. Returns `true` when this cut gets through, and resets.
    pub fn advance(&mut self, target: Entity, kind: CutKind, dt: f32) -> bool {
        if self.target.map(|(entity, _)| entity) != Some(target) {
            *self = Self {
                target: Some((target, kind)),
                ..default()
            };
        }
        self.done += dt.max(0.0);
        self.idle = 0.0;
        if self.done >= kind.secs() {
            *self = Self::default();
            true
        } else {
            false
        }
    }

    /// `done` as a fraction of the target's time.
    pub fn fraction(&self) -> f32 {
        self.target
            .map_or(0.0, |(_, kind)| (self.done / kind.secs()).clamp(0.0, 1.0))
    }

    /// What is being cut right now (within [`PROGRESS_LINGER_SECS`] of the last frame).
    pub fn cutting(&self) -> Option<CutKind> {
        self.target
            .filter(|_| self.idle <= PROGRESS_LINGER_SECS)
            .map(|(_, kind)| kind)
    }
}

/// The cutter's behavior: see the [module docs](self).
pub(crate) fn cut(
    mut use_: On<EquipmentUse>,
    hazards: Query<(&Hazard, Has<Neutralized>)>,
    doors: Query<&SealedDoor>,
    mut progress: Query<&mut CutterProgress>,
    mut commands: Commands,
) {
    if use_.tool != ToolKind::Cutter || use_.slot != UseSlot::Primary {
        return;
    }
    let Some(hit) = use_.hit else {
        return;
    };
    let kind = if let Ok((hazard, neutralized)) = hazards.get(hit.entity) {
        CutKind::of_hazard(hazard, neutralized)
    } else {
        doors
            .get(hit.entity)
            .ok()
            .map(|door| CutKind::Door(door.door))
    };
    let Some(kind) = kind else {
        return;
    };
    use_.consume();
    let (user, dt) = (use_.user, use_.dt);
    let Ok(mut progress) = progress.get_mut(user) else {
        return;
    };
    if progress.advance(hit.entity, kind, dt) {
        commands.trigger(CutThrough { entity: hit.entity });
    }
}

pub(crate) fn tick_progress(time: Res<Time>, mut progress: Query<&mut CutterProgress>) {
    let dt = time.delta_secs();
    for mut progress in &mut progress {
        if progress.target.is_some() {
            progress.idle += dt;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_accumulates_and_resets_on_another_target() {
        let a = Entity::from_raw_u32(1).unwrap();
        let b = Entity::from_raw_u32(2).unwrap();
        let mut progress = CutterProgress::default();
        assert!(!progress.advance(a, CutKind::Lock, 1.0));
        assert!(!progress.advance(a, CutKind::Lock, 1.0));
        assert!((progress.fraction() - 2.0 / CutKind::Lock.secs()).abs() < 1e-5);
        // Another target starts over.
        assert!(!progress.advance(b, CutKind::Wire, 0.5));
        assert_eq!(progress.done, 0.5);
        assert_eq!(progress.cutting(), Some(CutKind::Wire));
        // Through.
        assert!(progress.advance(b, CutKind::Wire, CutKind::Wire.secs()));
        assert_eq!(progress, CutterProgress::default());
        assert_eq!(progress.cutting(), None);
    }
}
