//! What a level is made of. For now: the solid boxes (walls, cover, tables) and where the turret
//! stands. Spawn points, enemy paths and waves come with the enemies.

use crate::fixed::Vec3;
use crate::shape::Aabb;

/// A level's static description, built by the bridge from the level scene at load.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LevelDesc {
    /// Solid geometry, in mm. Bullets stop at the first one they touch.
    pub boxes: Vec<Aabb>,
    /// Where the turret's muzzle is, in mm.
    pub turret: Vec3,
}

impl LevelDesc {
    /// A test room: a 6 × 3 × 6 m box of walls around the origin (floor at y = 0), the turret
    /// 2.5 m in front of the player (towards -z) at head height.
    #[must_use]
    pub fn test_room() -> Self {
        const T: i32 = 100; // Wall thickness.
        let wall = |c: (i32, i32, i32), h: (i32, i32, i32)| {
            Aabb::from_center(Vec3::new(c.0, c.1, c.2), Vec3::new(h.0, h.1, h.2))
        };
        Self {
            boxes: vec![
                wall((0, -T, 0), (3_000, T, 3_000)),             // Floor.
                wall((0, 3_000 + T, 0), (3_000, T, 3_000)),      // Ceiling.
                wall((0, 1_500, -3_000 - T), (3_000, 1_500, T)), // Front.
                wall((0, 1_500, 3_000 + T), (3_000, 1_500, T)),  // Back.
                wall((-3_000 - T, 1_500, 0), (T, 1_500, 3_000)), // Left.
                wall((3_000 + T, 1_500, 0), (T, 1_500, 3_000)),  // Right.
            ],
            turret: Vec3::new(0, 1_600, -2_500),
        }
    }
}
