//! The patch kit: a press tool with a few patches (3 in the catalog), gone when the last is
//! used.
//!
//! - **Use** on a hull breach (a [`Hazard`] `Breach` that isn't [`Neutralized`]) seals it:
//!   one patch, then [`SealBreach`] (see [`hazards`](crate::hazards): the plate, and the
//!   room re-pressurizing).
//! - **Alt use** patches your own suit: one patch restores [`PATCH_SUIT_REPAIR`] of
//!   [`SuitIntegrity`], unless the suit is intact (no patch wasted).
//!
//! Aimed at anything else, a use does nothing and costs nothing.

use bevy::prelude::*;
use planetes_equipment::{EquipmentUse, UseSlot};
use planetes_items::ToolKind;
use planetes_station::Hazard;
use planetes_station_env::HazardSpawn;
use planetes_vitals::{SuitIntegrity, VitalsCommandsExt};

use crate::hazards::{Neutralized, SealBreach};
use crate::run::HudNotice;

/// Suit integrity (of 1) one patch restores: a torn suit at 30 % takes two patches.
pub const PATCH_SUIT_REPAIR: f32 = 0.35;

/// The patch kit's behavior: see the [module docs](self).
pub(crate) fn patch(
    mut use_: On<EquipmentUse>,
    hazards: Query<&Hazard, Without<Neutralized>>,
    suits: Query<&SuitIntegrity>,
    mut notice: ResMut<HudNotice>,
    mut commands: Commands,
) {
    if use_.tool != ToolKind::PatchKit || !use_.pressed {
        return;
    }
    match use_.slot {
        UseSlot::Primary => {
            let breach = use_.hit.map(|hit| hit.entity).filter(|&entity| {
                hazards
                    .get(entity)
                    .is_ok_and(|hazard| matches!(hazard.kind, HazardSpawn::Breach { .. }))
            });
            match breach {
                Some(breach) => {
                    use_.consume();
                    commands.trigger(SealBreach { entity: breach });
                }
                None => notice.show("Aim at a hull breach, or [right mouse] to patch your suit"),
            }
        }
        UseSlot::Alt => {
            let user = use_.user;
            let Ok(suit) = suits.get(user) else {
                return;
            };
            if suit.current >= 1.0 {
                notice.show("Suit intact");
                return;
            }
            use_.consume();
            commands.entity(user).repair_suit(PATCH_SUIT_REPAIR);
            let after = (suit.current + PATCH_SUIT_REPAIR).min(1.0);
            notice.show(format!("Suit patched: {:.0}%", after * 100.0));
        }
    }
}
