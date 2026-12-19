//! The shotgun: a watchmaker's double, for its two shells. Two barrels side by side on a blued
//! action with wheels in its sides and a hammer for each, a walnut handle as the pistol's, and a
//! steel rail of a stock over the hand. Built with `gunsmith.rs`.
//!
//! **It breaks open** with each shot: the barrels drop on their hinge as the shell flies out, and
//! shut as the gun gets ready. Empty, it hangs open, both chambers bare.

use game_core::fixed::Vec3;
use game_core::weapon::GunStats;
use godot::prelude::*;

use crate::gunsmith::{Finish, Maker, Part};
use crate::look;
use crate::mesh::{rounded, MeshBuilder};
use crate::pistol;
use crate::prop_views::local;

/// The barrels: how far each is from the middle, and their back end (z).
const APART: f32 = 0.0134;
pub(crate) const BREECH: f32 = 0.0850;
/// What they turn on.
const HINGE: (f32, f32) = (-0.0360, -0.0180);
/// Half the action's width.
const WIDE: f32 = 0.0235;
const HAMMER_PIVOT: (f32, f32) = (-0.1500, 0.0060);
/// The wheels in its sides.
const WHEELS: [((f32, f32), f32, u32); 2] = [
    ((-0.1290, -0.0015), 0.0092, 14),
    ((-0.1115, -0.0015), 0.0090, 14),
];

/// A frame at `x` out, for shapes turned about a line along the gun: forward, or facing back.
fn line(m: &Maker, x: f32, back: bool) -> Transform3D {
    let turn = if back { std::f32::consts::PI } else { 0.0 };
    Transform3D::new(
        Basis::from_axis_angle(Vector3::UP, turn),
        Vector3::new(x, m.bore, 0.0),
    )
}

fn barrels(m: &mut Maker, mouth: f32) {
    let along = m.along();
    for (i, x) in [(0_u8, APART), (1, -APART)] {
        m.part(Part::Break, HINGE);
        let (front, back) = (line(m, x, false), line(m, x, true));
        m.add(Finish::Steel, along, |b| {
            b.lathe(
                &[
                    (BREECH, 0.0096),
                    (BREECH, 0.0130),
                    (BREECH - 0.0006, 0.0134),
                    (0.0200, 0.0134),
                    (-0.0700, 0.0122),
                    (mouth + 0.0008, 0.0116),
                    (mouth, 0.0110),
                    (mouth, 0.0092),
                ],
                20,
                front,
                look::GUN_SLIDE,
            );
            b.lathe(
                &[
                    (mouth, 0.0092),
                    (mouth + 0.030, 0.0088),
                    (mouth + 0.030, 0.0),
                ],
                16,
                front,
                look::BORE,
            );
            // The chamber, seen from behind.
            b.lathe(
                &[
                    (-BREECH, 0.0096),
                    (-BREECH + 0.040, 0.0090),
                    (-BREECH + 0.040, 0.0),
                ],
                16,
                back,
                look::BORE,
            );
        });
        // The shell in it, gone once it is fired.
        m.part(Part::Shell(i + 1), HINGE);
        m.add(Finish::Steel, along, |b| {
            b.lathe(
                &[
                    (-BREECH + 0.0040, 0.0094),
                    (-BREECH - 0.0004, 0.0094),
                    (-BREECH - 0.0008, 0.0088),
                    (-BREECH - 0.0008, 0.0030),
                ],
                16,
                back,
                look::BRASS,
            );
            b.lathe(
                &[
                    (-BREECH - 0.0008, 0.0030),
                    (-BREECH - 0.0004, 0.0026),
                    (-BREECH - 0.0004, 0.0),
                ],
                10,
                back,
                look::COPPER,
            );
        });
    }
    m.part(Part::Break, HINGE);
    // The rib between them, a bead at its end, two brass bands, and the lump that locks them down.
    let rib = [
        (-0.0042, 0.0020),
        (0.0042, 0.0020),
        (0.0034, 0.0128),
        (-0.0034, 0.0128),
    ]
    .map(|(x, y)| Vector2::new(x, y));
    m.add(Finish::Steel, along, |b| {
        b.extrude(
            &rib,
            (BREECH - 0.0010, mouth + 0.0020),
            (0.0006, 0.0010),
            along,
            look::GUN_BLUE,
        );
    });
    let f = -mouth;
    m.plate(
        &[
            (f - 0.0180, 0.0120, 0.0),
            (f - 0.0080, 0.0120, 0.0),
            (f - 0.0120, 0.0178, 0.0015),
            (f - 0.0176, 0.0178, 0.0004),
        ],
        (0.0015, -0.0015),
        0.0003,
        look::GUN_DARK,
    );
    m.dot(0.0, 0.0158, mouth + 0.0182);
    for z in [mouth + 0.0300, -0.1000] {
        for x in [-APART, APART] {
            let t = line(m, x, false);
            m.add(Finish::Steel, along, |b| {
                b.lathe(
                    &[
                        (z + 0.0040, 0.0110),
                        (z + 0.0034, 0.0132),
                        (z - 0.0034, 0.0132),
                        (z - 0.0040, 0.0110),
                    ],
                    20,
                    t,
                    look::BRASS,
                );
            });
        }
    }
    m.plate(
        &[
            (-0.0800, -0.0250, 0.0030),
            (-0.0420, -0.0250, 0.0020),
            (-0.0420, -0.0050, 0.0),
            (-0.0800, -0.0050, 0.0),
        ],
        (0.0070, -0.0070),
        0.0008,
        look::GUN_SLIDE,
    );
    // The walnut under them, its chequering along the gun.
    let frame = Transform3D::new(
        Basis::from_cols(Vector3::RIGHT, Vector3::FORWARD, Vector3::UP),
        Vector3::new(0.0, m.bore - 0.0150, -0.0270),
    );
    let shape = rounded(&[
        (-0.0140, -0.0330, 0.0070),
        (0.0140, -0.0330, 0.0070),
        (0.0262, -0.0180, 0.0070),
        (0.0262, -0.0020, 0.0020),
        (-0.0262, -0.0020, 0.0020),
        (-0.0262, -0.0180, 0.0070),
    ]);
    m.add(Finish::Walnut, frame, |b| {
        b.extrude(
            &shape,
            (0.0230, -0.0770),
            (0.0015, 0.0060),
            along,
            look::WALNUT,
        );
    });
}

/// The action the barrels shut down on to, its hammers, and the notch they aim by.
fn action(m: &mut Maker) {
    m.part(Part::Still, (0.0, 0.0));
    m.plate(
        &[
            (-0.1760, -0.0180, 0.0040),
            (-0.1500, -0.0245, 0.0100),
            (-0.0400, -0.0265, 0.0060),
            (-0.0280, -0.0220, 0.0050),
            (-0.0280, -0.0125, 0.0),
            (-0.0858, -0.0125, 0.0),
            (-0.0858, 0.0128, 0.0010),
            (-0.1050, 0.0138, 0.0080),
            (-0.1500, 0.0090, 0.0200),
            (-0.1800, 0.0000, 0.0060),
        ],
        (WIDE, -WIDE),
        0.0030,
        look::GUN_BLUE,
    );
    let panel = Transform3D::new(Basis::IDENTITY, Vector3::new(0.0, m.bore - 0.0192, 0.0660));
    let side = m.side(0.0);
    for way in [-1.0_f32, 1.0] {
        let x = way * WIDE;
        let scroll = rounded(&[
            (-0.0840, -0.0252, 0.0015),
            (-0.0480, -0.0252, 0.0015),
            (-0.0480, -0.0132, 0.0015),
            (-0.0840, -0.0132, 0.0015),
        ]);
        m.add(Finish::Engraved, panel, |b| {
            b.extrude(
                &scroll,
                (x + 0.0002, x - 0.0002),
                (0.0, 0.0),
                side,
                look::GUN_SLIDE,
            );
        });
        // The hinge's pin.
        m.turned(
            HINGE,
            way,
            &[
                (WIDE - 0.001, 0.0040),
                (WIDE + 0.0008, 0.0040),
                (WIDE + 0.0012, 0.0034),
                (WIDE + 0.0012, 0.0),
            ],
            14,
            look::BRASS,
        );
        m.screw((-0.0930, -0.0020), way, WIDE - 0.0001, 0.0024, look::BRASS);
        m.train(way, WIDE, ((-0.1400, -0.0115), (-0.1005, 0.0082)), &WHEELS);
        // A hammer for each barrel.
        let (px, py) = HAMMER_PIVOT;
        let x = way * 0.0125;
        m.part(Part::Hammer, HAMMER_PIVOT);
        m.plate(
            &[
                (px + 0.0045, py - 0.0020, 0.0),
                (px + 0.0010, py + 0.0090, 0.0020),
                (px + 0.0020, py + 0.0140, 0.0010),
                (px - 0.0085, py + 0.0190, 0.0010),
                (px - 0.0115, py + 0.0168, 0.0008),
                (px - 0.0060, py + 0.0105, 0.0030),
                (px - 0.0050, py - 0.0020, 0.0),
            ],
            (x + 0.0032, x - 0.0032),
            0.0008,
            look::GUN_SLIDE,
        );
        m.part(Part::Still, (0.0, 0.0));
    }
    let notch = rounded(&[
        (-0.0080, 0.0120, 0.0),
        (0.0080, 0.0120, 0.0),
        (0.0070, 0.0182, 0.0012),
        (0.0024, 0.0182, 0.0004),
        (0.0024, 0.0148, 0.0008),
        (-0.0024, 0.0148, 0.0008),
        (-0.0024, 0.0182, 0.0004),
        (-0.0070, 0.0182, 0.0012),
    ]);
    let along = m.along();
    m.add(Finish::Steel, along, |b| {
        b.extrude(
            &notch,
            (0.1060, 0.1000),
            (0.0005, 0.0005),
            along,
            look::GUN_DARK,
        );
    });
    for x in [-0.0046, 0.0046] {
        m.dot(x, 0.0160, 0.10605);
    }
}

/// The handle, the guard and the trigger, where the pistol has them, and the stock over the hand.
fn handle(m: &mut Maker, hand: (f32, f32)) {
    m.part(Part::Still, (0.0, 0.0));
    let grip = |out: f32, up: f32, cut: f32| pistol::grip(hand, out, up, cut);
    let (f, y) = hand;
    m.plate(
        &[
            grip(-0.0180, -0.0590, 0.0020),
            grip(0.0180, -0.0590, 0.0020),
            grip(0.0165, -0.0150, 0.0100),
            grip(0.0180, 0.0240, 0.0060),
            (f + 0.0270, y + 0.0340, 0.0030),
            (f + 0.0500, y + 0.0350, 0.0),
            (f + 0.0500, y + 0.0580, 0.0),
            (f - 0.0050, y + 0.0590, 0.0060),
            (f - 0.0345, y + 0.0510, 0.0030),
            (f - 0.0335, y + 0.0470, 0.0015),
            (f - 0.0160, y + 0.0410, 0.0100),
            grip(-0.0175, 0.0150, 0.0060),
            grip(-0.0195, -0.0200, 0.0150),
        ],
        (0.0113, -0.0113),
        0.0024,
        look::GUN_BLUE,
    );
    m.plate(
        &[
            grip(-0.0195, -0.0640, 0.0010),
            grip(0.0200, -0.0640, 0.0015),
            grip(0.0200, -0.0592, 0.0005),
            grip(-0.0195, -0.0592, 0.0005),
        ],
        (0.0122, -0.0122),
        0.0010,
        look::BRASS,
    );
    pistol::panels(m, hand);
    pistol::guard_and_trigger(m, (f + 0.0400, y + 0.0660));
    // The stock: a rail back over the hand, walnut for the cheek, and a blued butt.
    m.part(Part::Still, (0.0, 0.0));
    m.plate(
        &[
            (-0.4260, -0.0060, 0.0),
            (-0.2150, 0.0000, 0.0200),
            (-0.1500, -0.0060, 0.0),
            (-0.1500, 0.0050, 0.0040),
            (-0.2150, 0.0090, 0.0200),
            (-0.4260, 0.0050, 0.0),
        ],
        (0.0048, -0.0048),
        0.0018,
        look::GUN_BLUE,
    );
    let along = m.along();
    let cheek = Transform3D::new(
        Basis::from_cols(Vector3::RIGHT, Vector3::FORWARD, Vector3::UP),
        Vector3::new(0.0, m.bore, 0.3500),
    );
    let shape = rounded(&[
        (-0.0090, -0.0150, 0.0050),
        (0.0090, -0.0150, 0.0050),
        (0.0115, 0.0040, 0.0060),
        (0.0060, 0.0125, 0.0050),
        (-0.0060, 0.0125, 0.0050),
        (-0.0115, 0.0040, 0.0060),
    ]);
    m.add(Finish::Walnut, cheek, |b| {
        b.extrude(
            &shape,
            (0.3960, 0.3040),
            (0.0030, 0.0050),
            along,
            look::WALNUT,
        );
    });
    m.plate(
        &[
            (-0.4420, -0.0620, 0.0040),
            (-0.4330, -0.0640, 0.0040),
            (-0.4260, -0.0300, 0.0200),
            (-0.4240, 0.0140, 0.0040),
            (-0.4360, 0.0180, 0.0060),
            (-0.4450, -0.0220, 0.0200),
        ],
        (0.0100, -0.0100),
        0.0034,
        look::GUN_BLUE,
    );
}

/// The shotgun, for `gunsmith::Style::material`. Load time only.
pub(crate) fn build(s: &GunStats) -> MeshBuilder {
    let muzzle = local(s.muzzle, s.grip);
    let at = local(Vec3::ZERO, s.grip);
    let mut m = Maker::new(muzzle.y);
    barrels(&mut m, muzzle.z);
    action(&mut m);
    handle(&mut m, (-at.z, at.y - muzzle.y - 0.0060));
    // Shade where parts meet: along the barrels' join, and under everything.
    let bore = muzzle.y;
    m.b.shade(|p, n| {
        let join = (1.0 - (p.x / 0.006).abs()).clamp(0.0, 1.0) * f32::from(p.z < 0.0);
        let low = (1.0 - ((bore - 0.0125 - p.y) / 0.006).abs()).clamp(0.0, 1.0);
        1.0 - 0.2 * join - 0.3 * low * n.x.abs() - 0.3 * (-n.y).max(0.0)
    });
    m.b
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::weapon::WeaponTunables;

    #[test]
    fn the_mesh_is_small_enough_for_a_headset() {
        let triangles = build(&WeaponTunables::default().shotgun).len() / 3;
        assert!(triangles < 8_000, "{triangles} triangles");
    }
}
