//! Grid directions, quarter-turn rotation and grid-to-world helpers.

use bevy_math::{IVec3, UVec3, Vec3};
use serde::{Deserialize, Serialize};

/// A horizontal cell face. Doorways only sit on walls (no vertical connections yet).
/// Grid axes match Bevy: +Y up, -Z is "forward" for an unrotated camera.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Facing {
    PosX,
    NegX,
    PosZ,
    NegZ,
}

impl Facing {
    /// All four facings, in counter-clockwise order seen from above, starting at +X.
    /// `Facing::ALL[i].rotated(1) == Facing::ALL[(i + 1) % 4]`.
    pub const ALL: [Self; 4] = [Self::PosX, Self::NegZ, Self::NegX, Self::PosZ];

    /// Unit grid step out through this face.
    pub fn offset(self) -> IVec3 {
        match self {
            Self::PosX => IVec3::X,
            Self::NegX => IVec3::NEG_X,
            Self::PosZ => IVec3::Z,
            Self::NegZ => IVec3::NEG_Z,
        }
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::PosX => Self::NegX,
            Self::NegX => Self::PosX,
            Self::PosZ => Self::NegZ,
            Self::NegZ => Self::PosZ,
        }
    }

    /// Rotated by `quarter_turns` x 90 degrees counter-clockwise seen from above (+Y),
    /// i.e. the same sense as `Quat::from_rotation_y(quarter_turns as f32 * FRAC_PI_2)`.
    ///
    /// One turn maps `PosX -> NegZ -> NegX -> PosZ -> PosX`.
    pub fn rotated(self, quarter_turns: u8) -> Self {
        Self::ALL[(self.ccw_index() + usize::from(quarter_turns % 4)) % 4]
    }

    /// Position in [`Facing::ALL`].
    fn ccw_index(self) -> usize {
        match self {
            Self::PosX => 0,
            Self::NegZ => 1,
            Self::NegX => 2,
            Self::PosZ => 3,
        }
    }

    /// Whether this face of local `cell` lies on the outer boundary of a `size` footprint.
    pub fn is_boundary(self, cell: UVec3, size: UVec3) -> bool {
        match self {
            Self::PosX => cell.x + 1 == size.x,
            Self::NegX => cell.x == 0,
            Self::PosZ => cell.z + 1 == size.z,
            Self::NegZ => cell.z == 0,
        }
    }
}

/// Size of a `size` footprint after `quarter_turns` (x and z swap on odd turns).
pub fn rotate_size(size: UVec3, quarter_turns: u8) -> UVec3 {
    if quarter_turns % 2 == 1 {
        UVec3::new(size.z, size.y, size.x)
    } else {
        size
    }
}

/// Where local `cell` of an unrotated `size` footprint ends up after `quarter_turns`
/// (counter-clockwise from above, matching [`Facing::rotated`]). The result is a local cell
/// of the rotated footprint (size [`rotate_size`]), whose minimum corner is again `(0, 0, 0)`.
pub fn rotate_cell(cell: UVec3, size: UVec3, quarter_turns: u8) -> UVec3 {
    let (mut cell, mut size) = (cell, size);
    for _ in 0..quarter_turns % 4 {
        // A point (x, z) rotates to (z, -x). Re-basing to the new minimum corner gives
        // x' = z and z' = size.x - 1 - x for whole cells.
        cell = UVec3::new(cell.z, cell.y, size.x - 1 - cell.x);
        size = UVec3::new(size.z, size.y, size.x);
    }
    cell
}

/// World-space minimum corner of grid `cell` (its floor corner). Cell `c` spans
/// `[c * cell_size, (c + 1) * cell_size)` on every axis.
pub fn cell_min(cell: IVec3, cell_size: Vec3) -> Vec3 {
    cell.as_vec3() * cell_size
}

/// World-space center of grid `cell`'s floor.
pub fn cell_floor_center(cell: IVec3, cell_size: Vec3) -> Vec3 {
    cell_min(cell, cell_size) + Vec3::new(0.5, 0.0, 0.5) * cell_size
}
