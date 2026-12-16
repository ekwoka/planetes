//! The charge math and the use decision, as pure functions the systems feed.

use planetes_items::ToolParams;

use crate::{BlockReason, UseMode};

/// Charge below this counts as empty, so float error (`3.0 - 1.0 - 1.0 - 1.0`, or a
/// hold's `cost × dt` slices) can't leave a sliver that never reads as depleted.
pub const CHARGE_EPSILON: f32 = 1e-4;

/// What one use costs: `use_cost` for a [press](UseMode::Press), `use_cost × dt` for a
/// frame of a [hold](UseMode::Hold). Never negative.
pub fn use_cost(tool: &ToolParams, mode: UseMode, dt: f32) -> f32 {
    let cost = match mode {
        UseMode::Press => tool.use_cost,
        UseMode::Hold => tool.use_cost * dt.max(0.0),
    };
    cost.max(0.0)
}

/// Whether `charge` pays for a use costing `cost`.
///
/// A press needs the whole cost. A hold only needs *some* charge: its last frame may
/// cost more than is left, and [`spend`] clamps it to empty, so a torch burns down to 0
/// instead of stalling at a sliver smaller than one frame's cost (which would never
/// deplete). Free uses (`cost == 0`) always pass.
pub fn can_afford(charge: f32, cost: f32, mode: UseMode) -> bool {
    if cost <= 0.0 {
        return true;
    }
    match mode {
        UseMode::Press => charge + CHARGE_EPSILON >= cost,
        UseMode::Hold => charge > CHARGE_EPSILON,
    }
}

/// The charge left after paying `cost`, clamped to `0`, and snapped to `0` within
/// [`CHARGE_EPSILON`].
pub fn spend(charge: f32, cost: f32) -> f32 {
    let left = charge - cost.max(0.0);
    if left <= CHARGE_EPSILON { 0.0 } else { left }
}

/// Whether a use may go ahead, and at what cost.
///
/// The [hands rule](crate#hands-rule) first (`holding` a prop blocks every use), then
/// the charge. Returns the cost to charge if an observer
/// [consumes](crate::EquipmentUse::consume) the use.
pub fn decide_use(
    tool: &ToolParams,
    charge: f32,
    mode: UseMode,
    holding: bool,
    dt: f32,
) -> Result<f32, BlockReason> {
    if holding {
        return Err(BlockReason::HandsFull);
    }
    let cost = use_cost(tool, mode, dt);
    if can_afford(charge, cost, mode) {
        Ok(cost)
    } else {
        Err(BlockReason::NoCharge)
    }
}
