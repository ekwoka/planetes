//! Generation knobs.

use bevy_math::UVec3;
use serde::{Deserialize, Serialize};

/// Generation knobs. See the crate docs' "How to tune" section for recipes.
///
/// The fields are grouped by what they mainly move:
/// - **Size and depth limits**: how big the station may get and how deep its branches go;
/// - **Spacing and corridors**: how far apart rooms sit and how long the hallways between
///   them are;
/// - **Branch pruning**: how many side branches survive (and so how big a station is
///   between its floor and its caps);
/// - **Piece mix**: rooms versus hallways;
/// - **Loops**: how often branches join up;
/// - **Loot**.
///
/// "Rooms" in the limits below means pieces of kind `Room` only. Hallways are capped
/// separately, by `max_pieces` (and `max_extent`). `StationLayout::room_count` counts the
/// same thing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GenSettings {
    // ------------------------------------------------------------------ Seed
    /// Base RNG seed. `None` picks a random one; either way the base seed ends up in
    /// `StationLayout::seed`, and passing it back reproduces the layout (with the same
    /// catalog and settings), even if a retry (see `max_attempts`) produced it.
    pub seed: Option<u64>,

    // ------------------------------------------------------------------ Size and depth limits
    /// **Size** (hard cap). Max number of `Room` pieces. Once this many exist, growth stops
    /// (the bridging pass may still add hallways that close loops); every connector still
    /// unconnected then gets a closed door. `0` places nothing (the entrance is capped).
    pub max_rooms: u32,
    /// **Size** (floor). Random pruning is switched off until this many `Room` pieces
    /// exist, and if a run still ends with fewer (every connector was blocked), another run
    /// is made with a seed derived from the base seed, up to `max_attempts` runs in total.
    /// Clamped to `max_rooms`.
    pub min_rooms: u32,
    /// **Size** (hard cap). Max number of pieces of either kind, hallways included. Mostly
    /// bounds how much corridor a station can have; `max_rooms` usually bites first.
    pub max_pieces: u32,
    /// **Depth** (hard cap). Max *placement* depth: door steps from the entrance along the
    /// branch a piece was grown from; the first piece is depth 1. Nothing is grown from
    /// pieces at this depth (their connectors only get a piece by a join, otherwise a closed
    /// door). Loops can make the reported `PlacedRoom::depth` (the shortest door distance)
    /// lower than the placement depth, never higher. Every hallway piece counts as one step,
    /// so with corridors between rooms this needs to be a few times the number of rooms you
    /// want along one branch. Low values give a wide, shallow station; high values allow
    /// long winding branches. `0` places nothing (the entrance is capped).
    pub max_depth: u32,
    /// **Size/sprawl** (hard cap). Max bounding box of the whole station in cells (x, y, z).
    /// Pieces that would stretch the box beyond it don't fit. A tight box also packs pieces
    /// closer together, which makes **loops** more likely.
    pub max_extent: UVec3,
    /// **Sprawl**. Keep the station entirely on the inside of the entrance: no piece may
    /// occupy a cell on the entrance cell's side of the entrance doorway's plane, so the
    /// landing pad side stays clear.
    pub keep_entrance_side_clear: bool,
    /// Total number of runs (the first plus retries with seeds derived from the base seed)
    /// to try for one that reaches `min_rooms`. The run with the most rooms is returned if
    /// none does. `0` is treated as `1`.
    pub max_attempts: u32,

    // ------------------------------------------------------------------ Spacing and corridors
    /// **Corridors** (hard rule). Min number of hallway cells on any path from one room's
    /// doorway to another's (or to the entrance, or to another doorway of the same room)
    /// that only goes through hallways.
    /// Hallway cells are counted as walked: from the cell of the connector a path enters a
    /// hallway piece by to the cell of the one it leaves by, both included (a 1-cell
    /// junction counts 1, a straight 3-cell hallway end to end counts 3). The entrance
    /// counts as a room here, so the first piece is always a hallway when this is above 0.
    ///
    /// Independently of this value, a `Room` never connects straight to another `Room`:
    /// there is always at least one hallway in between.
    pub min_hallway_run: u32,
    /// **Corridors** (soft cap). Once a frontier connector is this many hallway cells from
    /// the nearest room, growth from it places a `Room` if any fits. Between
    /// `min_hallway_run` and this, the weight of `Room` pieces ramps up linearly to 4x, so
    /// corridors usually end in a room well before. `0` (or anything at or below
    /// `min_hallway_run`) forces a room as soon as one is allowed.
    pub max_hallway_run: u32,
    /// **Spacing** (hard rule). Min gap, in cells, between the footprints of any two
    /// `Room` pieces, on every axis and diagonally (no other room cell within this many
    /// cells of a room's box). Hallways may sit in the gap, including flush against a
    /// room's wall where they are not connected to it (parallel corridors hugging a room
    /// are fine). `0` lets rooms touch (still never joined by a doorway directly).
    pub room_spacing: u32,

    // ------------------------------------------------------------------ Branch pruning
    /// **Branchiness/size**. Base chance that growth leaves a connector unconnected (prunes
    /// it) instead of attaching a piece, once `min_rooms` is reached. Higher = fewer side
    /// branches and a smaller station. An unconnected connector can still be joined by a
    /// later piece or bridged at the end (see `loop_bias`); a later piece in front of it must
    /// join it, or not go there. Whatever is still unconnected once generation settles gets
    /// a closed door, which then always faces empty space.
    pub cap_chance: f32,
    /// **Branchiness/size/depth**. How much the pruning chance grows as the station fills up:
    /// the chance is `cap_chance + cap_chance_growth * progress`, where `progress` is the
    /// largest of `rooms / max_rooms`, `pieces / max_pieces` and `depth / max_depth` (each
    /// 0..=1). Higher = growth dies off sooner, giving fewer but more varied rooms instead
    /// of filling every gap up to `max_rooms`. `0` with `cap_chance = 0` grows until the
    /// limits or space run out.
    pub cap_chance_growth: f32,

    // ------------------------------------------------------------------ Piece mix
    /// **Branchiness/size**. Multiplier on the catalog weights of `Hallway` defs. More
    /// hallway weight means more corridor pieces per corridor (and more junctions).
    pub hallway_weight: f32,
    /// **Size**. Multiplier on the catalog weights of `Room` defs, where a room is allowed
    /// at all (see `min_hallway_run`). Higher = corridors end in a room sooner.
    pub room_weight: f32,

    // ------------------------------------------------------------------ Loops
    /// **Loops**. Chance (0..=1), per placement, that the generator only considers the
    /// candidates that join the most unconnected connectors of existing rooms (closing a
    /// loop now) or, if none do, the ones that leave a new connector right next to another
    /// branch's unconnected one (so a later piece can close it). In the bridging pass, also
    /// the chance each skipped connector is offered a bridging piece, if one fits.
    /// `0` = joins only happen by accident (mostly tree-like); `1` = steer toward loops at
    /// every step. Joins obey the same corridor rules as attachments, and the loop rule
    /// (`min_loop_length`).
    pub loop_bias: f32,
    /// **Loops** (hard rule). Min number of hallway cells around any loop made of hallways
    /// only, counted like `min_hallway_run` (every hallway cell on the loop once). Short
    /// rings of corridor around a solid core look like a pillar in the middle of a bigger
    /// space; this keeps loops real circuits. Loops on the grid have an even length: 4 is
    /// a ring around one 2x2 window, 8 one around a single cell, 10 one around a 1x2 core.
    /// Values below 5 are treated as 5, so the 4-cell ring is always forbidden. Loops that
    /// pass through a `Room` are not limited by this: they hold at least `min_hallway_run`
    /// hallway cells (a loop out of a room and back into the same one has just that one
    /// corridor). A separate, fixed rule forbids the 2x2 ring for every piece kind, rooms
    /// included. Higher values mean fewer loops; see `loop_bias`.
    pub min_loop_length: u32,

    // ------------------------------------------------------------------ Loot
    /// **Loot**. Chance (0..=1) that each loot slot of a depth-1 room spawns loot.
    pub loot_chance: f32,
    /// **Loot**. Added to `loot_chance` per door step beyond the first, so deeper rooms
    /// are richer. The total is clamped to 1.
    pub loot_depth_bonus: f32,
}

impl Default for GenSettings {
    fn default() -> Self {
        Self {
            seed: None,
            max_rooms: 20,
            min_rooms: 9,
            max_pieces: 160,
            max_depth: 48,
            max_extent: UVec3::new(40, 4, 40),
            keep_entrance_side_clear: true,
            max_attempts: 8,
            min_hallway_run: 3,
            max_hallway_run: 9,
            room_spacing: 1,
            cap_chance: 0.03,
            cap_chance_growth: 0.45,
            hallway_weight: 1.0,
            room_weight: 1.0,
            loop_bias: 0.65,
            min_loop_length: 10,
            loot_chance: 0.35,
            loot_depth_bonus: 0.02,
        }
    }
}
