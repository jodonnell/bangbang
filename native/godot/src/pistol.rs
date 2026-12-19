//! The pistol: a watchmaker's automatic, the thing nearest the player's eyes for most of a level.
//! A satin steel slide with engraved sides and cut grips, a blued frame with a train of brass
//! wheels on ruby bearings let into it, and chequered walnut held by brass screws. Built with
//! `gunsmith.rs`, which moves its parts: the slide, the trigger, the hammer and the wheels.

use game_core::fixed::Vec3;
use game_core::weapon::GunStats;
use godot::prelude::*;

use crate::gunsmith::{Finish, Maker, Part};
use crate::look;
use crate::mesh::{rounded, MeshBuilder};
use crate::prop_views::local;

/// How far the handle leans back (radians).
const LEAN: f32 = -0.26;
/// Where the parts turn, in the outlines' plane.
const TRIGGER_PIVOT: (f32, f32) = (0.003, -0.024);
const HAMMER_PIVOT: (f32, f32) = (-0.0655, -0.013);
/// The wheels: where, their radius and teeth.
const WHEELS: [((f32, f32), f32, u32); 2] = [
    ((0.044, -0.0185), 0.0078, 12),
    ((0.0575, -0.0185), 0.0064, 10),
];

/// The slide's cross-section (x right, y up from the bore), `trim` narrower all round its sides;
/// with `port`, the opening at its upper right where the cases come out.
fn slide_section(trim: f32, port: bool) -> Vec<Vector2> {
    let w = 0.0128 - trim;
    let top = 0.0150 - trim;
    if port {
        return rounded(&[
            (-w, -0.0105, 0.0008),
            (w, -0.0105, 0.0008),
            (w, 0.0010, 0.0),
            (0.0030, 0.0010, 0.0),
            (0.0030, top, 0.0),
            (-0.0066, top, 0.0046),
            (-w, 0.0070, 0.0055),
        ]);
    }
    rounded(&[
        (-w, -0.0105, 0.0008),
        (w, -0.0105, 0.0008),
        (w, 0.0070, 0.0055),
        (0.0066, top, 0.0046),
        (-0.0066, top, 0.0046),
        (-w, 0.0070, 0.0055),
    ])
}

fn slide(m: &mut Maker, front: f32) {
    let along = m.along();
    m.part(Part::Slide, (0.0, 0.0));
    let mut piece = |trim: f32, port: bool, ends: (f32, f32), bevels: (f32, f32), color: Color| {
        m.add(Finish::Steel, along, |b| {
            b.extrude(&slide_section(trim, port), ends, bevels, along, color);
        });
    };
    let steel = look::GUN_SLIDE;
    // From the back: the end, the cuts to grip it by, the port, and the long front.
    piece(0.0, false, (0.0660, 0.0600), (0.0012, 0.0), steel);
    for i in 0_u8..7 {
        let z = 0.0600 - 0.0036 * f32::from(i);
        piece(0.0011, false, (z, z - 0.0018), (0.0, 0.0), look::GUN_DARK);
        piece(
            0.0,
            false,
            (z - 0.0018, z - 0.0036),
            (0.0004, 0.0004),
            steel,
        );
    }
    piece(0.0, false, (0.0348, 0.0040), (0.0, 0.0), steel);
    piece(0.0, true, (0.0040, -0.0330), (0.0, 0.0), steel);
    piece(0.0, false, (-0.0330, front), (0.0, 0.0014), steel);
    // The engraving: thin plates on the flats, ahead of the port.
    let panel = Transform3D::new(
        Basis::IDENTITY,
        Vector3::new(0.0, m.bore - 0.00235, -0.0720),
    );
    for way in [-1.0_f32, 1.0] {
        let x = way * 0.0128;
        let outline = rounded(&[
            (0.0360, -0.0093, 0.0015),
            (0.1080, -0.0093, 0.0015),
            (0.1080, 0.0046, 0.0015),
            (0.0360, 0.0046, 0.0015),
        ]);
        let side = m.side(0.0);
        m.add(Finish::Engraved, panel, |b| {
            b.extrude(&outline, (x + 0.0002, x - 0.0002), (0.0, 0.0), side, steel);
        });
    }
    // The brass bushing the barrel comes through.
    m.add(Finish::Steel, along, |b| {
        b.lathe(
            &[
                (front + 0.001, 0.0092),
                (front - 0.0016, 0.0092),
                (front - 0.0024, 0.0084),
                (front - 0.0024, 0.0066),
            ],
            24,
            along,
            look::BRASS,
        );
    });
    sights(m, front);
}

/// A bead on a blade in front, a notch behind, a lit dot on each: cyan, as the player's shots.
fn sights(m: &mut Maker, front: f32) {
    let along = m.along();
    let f = -front;
    m.plate(
        &[
            (f - 0.0122, 0.0145, 0.0),
            (f - 0.0040, 0.0145, 0.0),
            (f - 0.0080, 0.0203, 0.0015),
            (f - 0.0120, 0.0203, 0.0003),
        ],
        (0.0014, -0.0014),
        0.0003,
        look::GUN_DARK,
    );
    m.dot(0.0, 0.0184, front + 0.0124);
    let notch = rounded(&[
        (-0.0085, 0.0140, 0.0),
        (0.0085, 0.0140, 0.0),
        (0.0070, 0.0205, 0.0012),
        (0.0022, 0.0205, 0.0004),
        (0.0022, 0.0162, 0.0008),
        (-0.0022, 0.0162, 0.0008),
        (-0.0022, 0.0205, 0.0004),
        (-0.0070, 0.0205, 0.0012),
    ]);
    m.add(Finish::Steel, along, |b| {
        b.extrude(
            &notch,
            (0.0600, 0.0530),
            (0.0005, 0.0005),
            along,
            look::GUN_DARK,
        );
    });
    for x in [-0.0046, 0.0046] {
        m.dot(x, 0.0182, 0.06005);
    }
}

/// The barrel: bored, its mouth the gun's foremost point (the core's muzzle), its brass chamber
/// showing in the open port.
fn barrel(m: &mut Maker, mouth: f32) {
    m.part(Part::Still, (0.0, 0.0));
    let along = m.along();
    m.add(Finish::Steel, along, |b| {
        b.lathe(
            &[
                (-0.030, 0.0066),
                (mouth + 0.0008, 0.0066),
                (mouth, 0.0058),
                (mouth, 0.0046),
            ],
            20,
            along,
            look::GUN_SLIDE,
        );
        b.lathe(
            &[
                (mouth, 0.0046),
                (mouth + 0.012, 0.0042),
                (mouth + 0.012, 0.0),
            ],
            14,
            along,
            look::BORE,
        );
        b.lathe(
            &[
                (0.0060, 0.0),
                (0.0060, 0.0070),
                (0.0052, 0.0078),
                (-0.0345, 0.0078),
            ],
            16,
            along,
            look::BRASS,
        );
    });
}

/// The frame: the rails under the slide, the handle's core and the tang over the hand, one piece,
/// and the guard round the trigger.
fn frame(m: &mut Maker, hand: (f32, f32), front: f32) {
    m.part(Part::Still, (0.0, 0.0));
    let f = -front;
    // A point of the handle: `out` ahead of its middle, `up` along it.
    let grip = |out: f32, up: f32, cut: f32| {
        let (s, c) = LEAN.sin_cos();
        (hand.0 - up * s + out * c, hand.1 + up * c + out * s, cut)
    };
    let outline = [
        grip(-0.0180, -0.0590, 0.0020),
        grip(0.0180, -0.0590, 0.0020),
        grip(0.0165, -0.0150, 0.0100),
        grip(0.0180, 0.0240, 0.0060),
        (-0.0130, -0.0290, 0.0030),
        (0.0260, -0.0290, 0.0030),
        (0.0330, -0.0275, 0.0030),
        (f - 0.0120, -0.0265, 0.0080),
        (f - 0.0080, -0.0100, 0.0020),
        (-0.0640, -0.0100, 0.0020),
        (-0.0760, -0.0150, 0.0030),
        (-0.0745, -0.0185, 0.0015),
        (-0.0560, -0.0250, 0.0100),
        grip(-0.0175, 0.0150, 0.0060),
        grip(-0.0195, -0.0200, 0.0150),
    ];
    m.plate(&outline, (0.0113, -0.0113), 0.0024, look::GUN_BLUE);
    // The guard: a band bent round the finger's place, squared off in front.
    let guard = [
        (-0.0200, -0.0270, 0.0),
        (-0.0200, -0.0420, 0.0060),
        (-0.0120, -0.0600, 0.0080),
        (0.0250, -0.0600, 0.0080),
        (0.0300, -0.0270, 0.0),
        (0.0262, -0.0270, 0.0),
        (0.0218, -0.0568, 0.0060),
        (-0.0105, -0.0568, 0.0070),
        (-0.0168, -0.0410, 0.0050),
        (-0.0168, -0.0270, 0.0),
    ];
    m.plate(&guard, (0.0046, -0.0046), 0.0010, look::GUN_BLUE);
    // The magazine's brass floor.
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
    // The catch that holds the slide back, the safety, and the pins, on the left.
    m.plate(
        &[
            (-0.0180, -0.0165, 0.0010),
            (0.0080, -0.0175, 0.0012),
            (0.0080, -0.0130, 0.0012),
            (-0.0060, -0.0125, 0.0010),
            (-0.0180, -0.0115, 0.0010),
        ],
        (-0.0108, -0.0132),
        0.0006,
        look::GUN_SLIDE,
    );
    m.plate(
        &[
            (-0.0600, -0.0185, 0.0015),
            (-0.0380, -0.0160, 0.0012),
            (-0.0380, -0.0125, 0.0012),
            (-0.0600, -0.0125, 0.0015),
        ],
        (-0.0108, -0.0134),
        0.0006,
        look::GUN_SLIDE,
    );
    for way in [-1.0, 1.0] {
        for at in [TRIGGER_PIVOT, (-0.0300, -0.0220)] {
            m.turned(
                at,
                way,
                &[
                    (0.0100, 0.0016),
                    (0.0117, 0.0016),
                    (0.0120, 0.0011),
                    (0.0120, 0.0),
                ],
                10,
                look::GUN_SLIDE,
            );
        }
    }
}

/// The wheels let into the frame's sides.
fn wheels(m: &mut Maker) {
    for way in [-1.0_f32, 1.0] {
        m.train(way, 0.0118, ((0.0345, -0.0262), (0.0655, -0.0108)), &WHEELS);
    }
}

fn trigger_and_hammer(m: &mut Maker) {
    m.part(Part::Trigger, TRIGGER_PIVOT);
    m.plate(
        &[
            (-0.0030, -0.0235, 0.0010),
            (-0.0040, -0.0400, 0.0060),
            (0.0010, -0.0510, 0.0010),
            (0.0040, -0.0515, 0.0012),
            (0.0005, -0.0400, 0.0070),
            (0.0060, -0.0235, 0.0010),
        ],
        (0.0034, -0.0034),
        0.0010,
        look::BRASS,
    );
    m.part(Part::Hammer, HAMMER_PIVOT);
    m.plate(
        &[
            (-0.0620, -0.0140, 0.0),
            (-0.0672, -0.0030, 0.0020),
            (-0.0672, 0.0020, 0.0010),
            (-0.0750, 0.0062, 0.0010),
            (-0.0780, 0.0040, 0.0008),
            (-0.0725, -0.0020, 0.0030),
            (-0.0715, -0.0140, 0.0),
        ],
        (0.0036, -0.0036),
        0.0008,
        look::GUN_SLIDE,
    );
}

/// The walnut panels, each with two brass screws and a medallion.
fn handle(m: &mut Maker, hand: (f32, f32)) {
    m.part(Part::Still, (0.0, 0.0));
    let lean = Basis::from_axis_angle(Vector3::RIGHT, LEAN);
    let middle = Vector3::new(0.0, m.bore + hand.1, -hand.0);
    // The panel's middle is a little below the hand's.
    let panel = Transform3D::new(lean, middle + lean * Vector3::new(0.0, -0.0120, 0.0));
    let outline = rounded(&[
        (-0.0140, -0.0400, 0.0040),
        (0.0140, -0.0400, 0.0040),
        (0.0130, 0.0000, 0.0150),
        (0.0140, 0.0385, 0.0060),
        (-0.0135, 0.0360, 0.0080),
        (-0.0140, 0.0000, 0.0150),
    ]);
    let side = panel
        * Transform3D::new(
            Basis::from_cols(Vector3::FORWARD, Vector3::UP, Vector3::RIGHT),
            Vector3::ZERO,
        );
    for way in [-1.0_f32, 1.0] {
        let ends = if way > 0.0 {
            (0.0146, 0.0105)
        } else {
            (-0.0105, -0.0146)
        };
        let bevels = if way > 0.0 {
            (0.0020, 0.0)
        } else {
            (0.0, 0.0020)
        };
        m.add(Finish::Walnut, panel, |b| {
            b.extrude(&outline, ends, bevels, side, look::WALNUT);
        });
        let on = |out: f32, up: f32| {
            let p = panel * Vector3::new(0.0, up, -out);
            (-p.z, p.y - m.bore)
        };
        let (top, bottom) = (on(0.0, 0.0335), on(0.0, -0.0355));
        m.screw(top, way, 0.0144, 0.0024, look::BRASS);
        m.screw(bottom, way, 0.0144, 0.0024, look::BRASS);
    }
}

/// The pistol, for `gunsmith::Style::material`. Load time only.
pub(crate) fn build(s: &GunStats) -> MeshBuilder {
    let muzzle = local(s.muzzle, s.grip);
    let at = local(Vec3::ZERO, s.grip);
    let mut m = Maker::new(muzzle.y);
    let hand = (-at.z, at.y - muzzle.y - 0.006);
    let front = muzzle.z + 0.0055;
    frame(&mut m, hand, front);
    handle(&mut m, hand);
    wheels(&mut m);
    trigger_and_hammer(&mut m);
    barrel(&mut m, muzzle.z);
    slide(&mut m, front);
    // Shade where parts meet: under the slide, and down in the handle's corner.
    let bore = muzzle.y;
    m.b.shade(|p, n| {
        let under = (1.0 - ((bore - 0.0105 - p.y) / 0.006).abs()).clamp(0.0, 1.0);
        let below = (-n.y).max(0.0);
        1.0 - 0.35 * under * n.x.abs() - 0.3 * below
    });
    m.b
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::weapon::WeaponTunables;

    #[test]
    fn the_mesh_is_small_enough_for_a_headset() {
        let triangles = build(&WeaponTunables::default().pistol).len() / 3;
        assert!(triangles < 8_000, "{triangles} triangles");
    }
}
