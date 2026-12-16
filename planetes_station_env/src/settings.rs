//! Environment knobs.

use serde::{Deserialize, Serialize};

/// Environment knobs. See the crate docs for the rules they feed. Every field has a
/// default, so a RON file only needs the ones it changes.
///
/// Every chance below is per **depth step past the safe zone**: a room at depth `d` is
/// `steps = d - safe_depth` steps out (so the first room that can have anything is at step
/// 1), and a chance `base + bonus * (steps - 1)` is clamped to `0..=1`. Depth is
/// `PlacedRoom::depth`: Open-door steps from the entrance, where every hallway piece counts
/// as a step (rooms in the default catalog sit roughly 3 to 6 steps apart).
///
/// The fields are grouped by what they mainly move:
/// - **Safe zone**: how far in the station is clean;
/// - **Hazards**: how many, and of which kinds;
/// - **Atmosphere**: slow leaks (breaches come from the hazard rolls);
/// - **Sealed doors**: how many doors need the cutter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvSettings {
    // ------------------------------------------------------------------ Safe zone
    /// **Safe zone**. Pieces at this depth or shallower are always Pressurized, get no
    /// hazards and none of their doors are sealed. Values below 1 are treated as 1: the
    /// pieces next to the entrance are always clean. Raise it for a longer clean approach.
    pub safe_depth: u32,

    // ------------------------------------------------------------------ Hazards
    /// **Hazards**. Chance that each hazard slot of a piece one step past the safe zone
    /// spawns a hazard.
    pub hazard_chance: f32,
    /// **Hazards** (depth scaling). Added to `hazard_chance` per further depth step, so
    /// deeper pieces get more hazards (more slots fill), up to `max_hazards_per_room`.
    pub hazard_depth_bonus: f32,
    /// **Hazards** (severity cap). Hazard slots per piece. Each slot rolls the depth-scaled
    /// chance once; deep pieces approach this many hazards. `0` disables hazards.
    pub max_hazards_per_room: u32,
    /// **Hazards**. Multiplier on the hazard chance in hallways, which only get live wires
    /// and are far more numerous than rooms. `0` keeps hallways clean.
    pub hallway_hazard_scale: f32,
    /// **Hazard mix**. Relative weight of a breach, when one is allowed (a `Room` piece
    /// without a breach yet, with a free outer wall face on its lowest floor). Every breach
    /// makes its room a vacuum source. `0` disables breaches.
    pub breach_weight: f32,
    /// **Hazard mix**. Relative weight of a live wire (any piece with a free floor cell).
    pub live_wire_weight: f32,
    /// **Hazard mix**. Relative weight of a locked locker (rooms with free `loot_slots`
    /// and a free floor cell).
    pub locker_weight: f32,

    // ------------------------------------------------------------------ Atmosphere
    /// **Atmosphere**. Chance that a piece one step past the safe zone has a slow leak,
    /// making it Thin without a visible breach. Leaks don't spread.
    pub leak_chance: f32,
    /// **Atmosphere** (depth scaling). Added to `leak_chance` per further depth step.
    pub leak_depth_bonus: f32,

    // ------------------------------------------------------------------ Sealed doors
    /// **Sealed doors**. Chance that an Open door between two pieces past the safe zone is
    /// sealed, at the depth step of its shallower side, if the sealing rule allows it.
    pub seal_chance: f32,
    /// **Sealed doors** (depth scaling). Added to `seal_chance` per further depth step.
    pub seal_depth_bonus: f32,
    /// **Sealed doors**. Also allow sealing the only door of a dead-end `Room` with
    /// `loot_slots > 0`, which then is a bonus room only a cutter opens
    /// ([`RoomEnv::sealed_off`](crate::RoomEnv::sealed_off)). `false` keeps every room
    /// reachable without a cutter.
    pub seal_bonus_rooms: bool,
}

impl Default for EnvSettings {
    fn default() -> Self {
        Self {
            safe_depth: 3,
            hazard_chance: 0.12,
            hazard_depth_bonus: 0.02,
            max_hazards_per_room: 3,
            hallway_hazard_scale: 0.15,
            breach_weight: 0.7,
            live_wire_weight: 1.0,
            locker_weight: 1.0,
            leak_chance: 0.03,
            leak_depth_bonus: 0.01,
            seal_chance: 0.15,
            seal_depth_bonus: 0.02,
            seal_bonus_rooms: true,
        }
    }
}

impl EnvSettings {
    /// `safe_depth`, at least 1.
    pub fn safe_depth(&self) -> u32 {
        self.safe_depth.max(1)
    }

    /// Whether a piece at `depth` is in the safe zone.
    pub fn is_safe(&self, depth: u32) -> bool {
        depth <= self.safe_depth()
    }

    /// `base + bonus * (steps - 1)` at `depth`, clamped to `0..=1`; 0 in the safe zone.
    pub(crate) fn chance(&self, base: f32, bonus: f32, depth: u32) -> f32 {
        if self.is_safe(depth) {
            return 0.0;
        }
        let steps = depth - self.safe_depth();
        let chance = base + bonus * (steps - 1) as f32;
        if chance.is_finite() {
            chance.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}
