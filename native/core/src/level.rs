//! What a level is made of. For now: the solid boxes (walls, cover, tables), where the turret
//! stands and where the props start. Spawn points, enemy paths and waves come with the enemies.

use crate::fixed::Vec3;
use crate::prop::PropKind;
use crate::shape::Aabb;

/// Where a prop starts, resting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PropSpot {
    pub kind: PropKind,
    /// Its centre, in mm.
    pub pos: Vec3,
    /// The direction its capsule lies along (a gun's barrel), any length.
    pub axis: Vec3,
}

/// A level's static description, built by the bridge from the level scene at load.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LevelDesc {
    /// Solid geometry, in mm. Bullets stop at the first one they touch; props bounce off them.
    pub boxes: Vec<Aabb>,
    /// Where the turret's muzzle is (the top of its body), in mm.
    pub turret: Vec3,
    /// The props, guns included. The world takes the first `prop::MAX_PROPS`.
    pub props: Vec<PropSpot>,
}

/// The test room's table: its top's height and the line its props lie along.
pub const TABLE_TOP_MM: i32 = 750;
pub const TABLE_Z_MM: i32 = -650;

impl LevelDesc {
    /// A test room: a 6 × 3 × 6 m box of walls around the origin (floor at y = 0), the turret
    /// 2.5 m in front of the player (towards -z) at head height, and a table just in front of the
    /// player (its near edge 40 cm away) with a pistol, a shotgun, an SMG, a bottle and a bat on
    /// it, from left to right. Guns lie pointing away from the player, as does the bat.
    #[must_use]
    pub fn test_room() -> Self {
        const T: i32 = 100; // Wall thickness.
        let wall = |c: (i32, i32, i32), h: (i32, i32, i32)| {
            Aabb::from_center(Vec3::new(c.0, c.1, c.2), Vec3::new(h.0, h.1, h.2))
        };
        let on_table = |kind: PropKind, x: i32, radius: i32| PropSpot {
            kind,
            pos: Vec3::new(x, TABLE_TOP_MM + radius, TABLE_Z_MM),
            axis: Vec3::new(0, 0, -1),
        };
        Self {
            boxes: vec![
                wall((0, -T, 0), (3_000, T, 3_000)),             // Floor.
                wall((0, 3_000 + T, 0), (3_000, T, 3_000)),      // Ceiling.
                wall((0, 1_500, -3_000 - T), (3_000, 1_500, T)), // Front.
                wall((0, 1_500, 3_000 + T), (3_000, 1_500, T)),  // Back.
                wall((-3_000 - T, 1_500, 0), (T, 1_500, 3_000)), // Left.
                wall((3_000 + T, 1_500, 0), (T, 1_500, 3_000)),  // Right.
                // The table: 1.6 × 0.5 m, 75 cm high, from z = -400 to -900.
                wall(
                    (0, TABLE_TOP_MM / 2, TABLE_Z_MM),
                    (800, TABLE_TOP_MM / 2, 250),
                ),
            ],
            turret: Vec3::new(0, 1_600, -2_500),
            // Radii match `PropTunables::default`, so each rests on the table top.
            props: vec![
                on_table(PropKind::Pistol, -500, 40),
                on_table(PropKind::Shotgun, -250, 40),
                on_table(PropKind::Smg, 0, 45),
                on_table(PropKind::Bottle, 250, 40),
                on_table(PropKind::Bat, 500, 35),
            ],
        }
    }
}
