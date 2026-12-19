//! The SMG: a watchmaker's Uzi. A pressed steel box with its magazine up through the handle, a
//! brass knob on top that runs back and forth with the bolt, walnut under the barrel and on the
//! handle, three wheels in its left side, and a winding key at its back, where the player sees it
//! most. Built with `gunsmith.rs`.
//!
//! The magazine is cut open down its sides: the cartridges in it are the rounds left, and one goes
//! with each round fired.

use game_core::fixed::Vec3;
use game_core::weapon::GunStats;
use godot::prelude::*;

use crate::gunsmith::{Finish, Maker, Part};
use crate::look;
use crate::mesh::{rounded, MeshBuilder};
use crate::prop_views::local;

/// The box: half its width, its underside and top from the bore, its back and front (z).
const WIDE: f32 = 0.0190;
const LOW: f32 = -0.0240;
const TOP: f32 = 0.0185;
const BACK: f32 = 0.1340;
const FRONT: f32 = -0.1180;
/// The port in its right side: its ends (z), and its edges from the bore.
const PORT: (f32, f32) = (-0.0080, -0.0560);
const PORT_EDGES: (f32, f32) = (-0.0110, 0.0080);
/// How deep the port is cut, out from the middle.
const PORT_FLOOR: f32 = -0.0060;
/// The wheels in its left side.
const WHEELS: [((f32, f32), f32, u32); 3] = [
    ((0.0130, -0.0010), 0.0105, 16),
    ((0.0318, -0.0010), 0.0090, 14),
    ((0.0478, -0.0010), 0.0078, 12),
];
const TRIGGER_PIVOT: (f32, f32) = (-0.0370, -0.0270);
/// The most cartridges that can be seen in the magazine, and the space each has.
const SEEN: u8 = 10;
const PITCH: f32 = 0.0088;

/// The box's cross-section (x right, y up from the bore), `trim` less all round; with `port`, cut
/// open on the right.
fn section(trim: f32, port: bool) -> Vec<Vector2> {
    let (w, low, top) = (WIDE - trim, LOW + trim, TOP - trim);
    let mut points = vec![(-w, low, 0.0030), (w, low, 0.0030)];
    if port {
        let (from, to) = PORT_EDGES;
        points.extend([
            (w, from, 0.0),
            (PORT_FLOOR, from, 0.0),
            (PORT_FLOOR, to, 0.0),
            (w, to, 0.0),
        ]);
    }
    points.extend([
        (w, top - 0.0045, 0.0030),
        (w - 0.0055, top, 0.0030),
        (-w + 0.0055, top, 0.0030),
        (-w, top - 0.0045, 0.0030),
    ]);
    rounded(&points)
}

fn receiver(m: &mut Maker) {
    m.part(Part::Still, (0.0, 0.0));
    let along = m.along();
    let mut piece = |trim: f32, port: bool, ends: (f32, f32), bevels: (f32, f32), color: Color| {
        m.add(Finish::Steel, along, |b| {
            b.extrude(&section(trim, port), ends, bevels, along, color);
        });
    };
    // A blued cap behind, the box in two lengths with the port between, a blued collar in front.
    piece(
        -0.0012,
        false,
        (BACK, BACK - 0.0100),
        (0.0016, 0.0008),
        look::GUN_BLUE,
    );
    piece(
        0.0,
        false,
        (BACK - 0.0100, PORT.0),
        (0.0, 0.0),
        look::GUN_SLIDE,
    );
    piece(0.0, true, PORT, (0.0, 0.0), look::GUN_SLIDE);
    piece(
        0.0,
        false,
        (PORT.1, FRONT + 0.0080),
        (0.0, 0.0),
        look::GUN_SLIDE,
    );
    piece(
        -0.0010,
        false,
        (FRONT + 0.0080, FRONT),
        (0.0006, 0.0014),
        look::GUN_BLUE,
    );
    // The port's dark lining.
    let (from, to) = PORT_EDGES;
    let (edge, wall) = (WIDE - 0.0006, 0.0003);
    let lining = [
        (edge, from),
        (edge, from + wall),
        (PORT_FLOOR + wall, from + wall),
        (PORT_FLOOR + wall, to - wall),
        (edge, to - wall),
        (edge, to),
        (PORT_FLOOR, to),
        (PORT_FLOOR, from),
    ]
    .map(|(x, y)| Vector2::new(x, y));
    m.add(Finish::Steel, along, |b| {
        b.extrude(&lining, PORT, (0.0, 0.0), along, look::GUN_DARK);
    });
    // The ribs pressed into its sides, and the engraving behind the port and the wheels.
    for way in [-1.0_f32, 1.0] {
        let x = way * WIDE;
        for y in [-0.0165, -0.0200] {
            m.plate(
                &[
                    (-0.1140, y - 0.0007, 0.0005),
                    (0.1000, y - 0.0007, 0.0005),
                    (0.1000, y + 0.0007, 0.0005),
                    (-0.1140, y + 0.0007, 0.0005),
                ],
                (x + 0.0002, x - 0.0002),
                0.0,
                look::GUN_DARK,
            );
        }
        let middle = Transform3D::new(Basis::IDENTITY, Vector3::new(0.0, m.bore - 0.0010, 0.0620));
        let outline = rounded(&[
            (-0.0980, -0.0080, 0.0015),
            (-0.0260, -0.0080, 0.0015),
            (-0.0260, 0.0060, 0.0015),
            (-0.0980, 0.0060, 0.0015),
        ]);
        let side = m.side(0.0);
        m.add(Finish::Engraved, middle, |b| {
            b.extrude(
                &outline,
                (x + 0.0002, x - 0.0002),
                (0.0, 0.0),
                side,
                look::GUN_SLIDE,
            );
        });
        for f in [-0.1080, 0.0800, 0.1000] {
            m.screw((f, -0.0010), way, WIDE - 0.0001, 0.0026, look::BRASS);
        }
    }
    m.train(-1.0, WIDE, ((-0.0010, -0.0125), (0.0570, 0.0105)), &WHEELS);
    // The slot the knob runs in.
    let slot = [
        (-0.0036, TOP - 0.0004),
        (0.0036, TOP - 0.0004),
        (0.0036, TOP + 0.0002),
        (-0.0036, TOP + 0.0002),
    ]
    .map(|(x, y)| Vector2::new(x, y));
    m.add(Finish::Steel, along, |b| {
        b.extrude(&slot, (0.0250, -0.0420), (0.0, 0.0), along, look::GUN_DARK);
    });
}

/// The bolt in the port, and its knob on top, which go back together.
fn bolt(m: &mut Maker) {
    m.part(Part::Slide, (0.0, 0.0));
    let along = m.along();
    let (from, to) = PORT_EDGES;
    let block = rounded(&[
        (PORT_FLOOR + 0.0005, from + 0.0006, 0.0),
        (WIDE - 0.0030, from + 0.0006, 0.0015),
        (WIDE - 0.0030, to - 0.0006, 0.0015),
        (PORT_FLOOR + 0.0005, to - 0.0006, 0.0),
    ]);
    m.add(Finish::Steel, along, |b| {
        b.extrude(
            &block,
            (PORT.0 - 0.0002, PORT.1 + 0.0030),
            (0.0, 0.0012),
            along,
            look::BRASS,
        );
    });
    let up = Transform3D::new(
        Basis::from_axis_angle(Vector3::RIGHT, std::f32::consts::FRAC_PI_2),
        Vector3::new(0.0, m.bore + TOP, -0.0340),
    );
    m.add(Finish::Steel, along, |b| {
        b.lathe(
            &[
                (0.0010, 0.0030),
                (-0.0030, 0.0030),
                (-0.0036, 0.0058),
                (-0.0048, 0.0066),
                (-0.0076, 0.0066),
                (-0.0090, 0.0054),
                (-0.0094, 0.0),
            ],
            16,
            up,
            look::BRASS,
        );
    });
}

/// A blade between two ears in front, a notch between two behind, a lit dot on each.
fn sights(m: &mut Maker) {
    m.part(Part::Still, (0.0, 0.0));
    let ear = |f: f32| {
        [
            (f - 0.0060, TOP - 0.0010, 0.0),
            (f + 0.0060, TOP - 0.0010, 0.0),
            (f + 0.0040, TOP + 0.0130, 0.0030),
            (f - 0.0040, TOP + 0.0130, 0.0030),
        ]
    };
    for (f, out) in [(0.1010, 0.0078), (-0.1060, 0.0098)] {
        for x in [-out, out] {
            m.plate(&ear(f), (x + 0.0011, x - 0.0011), 0.0004, look::GUN_BLUE);
        }
    }
    m.plate(
        &[
            (0.0985, TOP - 0.0010, 0.0),
            (0.1040, TOP - 0.0010, 0.0),
            (0.1010, TOP + 0.0095, 0.0005),
            (0.0987, TOP + 0.0095, 0.0003),
        ],
        (0.0014, -0.0014),
        0.0003,
        look::GUN_DARK,
    );
    m.dot(0.0, TOP + 0.0078, -0.0983);
    let notch = rounded(&[
        (-0.0090, TOP - 0.0010, 0.0),
        (0.0090, TOP - 0.0010, 0.0),
        (0.0090, TOP + 0.0095, 0.0010),
        (0.0024, TOP + 0.0095, 0.0004),
        (0.0024, TOP + 0.0045, 0.0010),
        (-0.0024, TOP + 0.0045, 0.0010),
        (-0.0024, TOP + 0.0095, 0.0004),
        (-0.0090, TOP + 0.0095, 0.0010),
    ]);
    let along = m.along();
    m.add(Finish::Steel, along, |b| {
        b.extrude(
            &notch,
            (0.1080, 0.1045),
            (0.0004, 0.0004),
            along,
            look::GUN_DARK,
        );
    });
    for x in [-0.0053, 0.0053] {
        m.dot(x, TOP + 0.0072, 0.10805);
    }
}

/// The barrel, its mouth at the core's muzzle, and the ribbed brass nut that holds it.
fn barrel(m: &mut Maker, mouth: f32) {
    m.part(Part::Still, (0.0, 0.0));
    let along = m.along();
    let mut nut = vec![(FRONT + 0.0010, 0.0155)];
    for i in 0_u8..4 {
        let z = FRONT - 0.0010 - 0.0036 * f32::from(i);
        nut.extend([
            (z, 0.0155),
            (z - 0.0006, 0.0143),
            (z - 0.0018, 0.0143),
            (z - 0.0024, 0.0155),
        ]);
    }
    nut.extend([
        (FRONT - 0.0165, 0.0150),
        (FRONT - 0.0180, 0.0130),
        (FRONT - 0.0180, 0.0080),
    ]);
    m.add(Finish::Steel, along, |b| {
        b.lathe(&nut, 20, along, look::BRASS);
        b.lathe(
            &[
                (FRONT, 0.0085),
                (mouth + 0.0130, 0.0085),
                (mouth + 0.0120, 0.0105),
                (mouth + 0.0012, 0.0105),
                (mouth, 0.0094),
                (mouth, 0.0056),
            ],
            20,
            along,
            look::GUN_SLIDE,
        );
        b.lathe(
            &[
                (mouth, 0.0056),
                (mouth + 0.014, 0.0050),
                (mouth + 0.014, 0.0),
            ],
            14,
            along,
            look::BORE,
        );
    });
}

/// The winding key at the back: a brass stem and two round wings, unwinding as it fires.
fn key(m: &mut Maker) {
    let along = m.along();
    m.part(Part::Still, (0.0, 0.0));
    m.add(Finish::Steel, along, |b| {
        // A collar, facing back.
        let back = Transform3D::new(
            Basis::from_axis_angle(Vector3::UP, std::f32::consts::PI),
            along.origin,
        );
        b.lathe(
            &[
                (-BACK + 0.0010, 0.0105),
                (-BACK - 0.0012, 0.0105),
                (-BACK - 0.0020, 0.0095),
                (-BACK - 0.0020, 0.0),
            ],
            20,
            back,
            look::BRASS,
        );
        b.lathe(
            &[
                (-BACK - 0.0015, 0.0072),
                (-BACK - 0.0023, 0.0070),
                (-BACK - 0.0023, 0.0),
            ],
            18,
            back,
            look::GUN_DARK,
        );
    });
    m.part(Part::Key, (0.0, 0.0));
    m.add(Finish::Steel, along, |b| {
        let stem = Transform3D::new(
            Basis::from_axis_angle(Vector3::UP, std::f32::consts::PI),
            along.origin,
        );
        b.lathe(
            &[
                (-BACK, 0.0030),
                (-BACK - 0.0110, 0.0030),
                (-BACK - 0.0125, 0.0018),
                (-BACK - 0.0125, 0.0),
            ],
            12,
            stem,
            look::BRASS,
        );
        // The wings: rings in the plane of the stem, level when wound.
        let flat = Basis::from_axis_angle(Vector3::RIGHT, std::f32::consts::FRAC_PI_2);
        for x in [-0.0092_f32, 0.0092] {
            let t = Transform3D::new(flat, along.origin + Vector3::new(x, 0.0, BACK + 0.0090));
            b.hoop(
                (0.0062, 0.0017),
                (0.0, std::f32::consts::TAU),
                16,
                t,
                look::BRASS,
            );
        }
    });
}

/// The walnut under the barrel, its chequering along the gun, cut for the fingers.
fn forend(m: &mut Maker) {
    m.part(Part::Still, (0.0, 0.0));
    let along = m.along();
    let middle = Vector3::new(0.0, m.bore - 0.0345, -0.0560);
    // The texture's y runs along the gun.
    let frame = Transform3D::new(
        Basis::from_cols(Vector3::RIGHT, Vector3::FORWARD, Vector3::UP),
        middle,
    );
    let shape = rounded(&[
        (-0.0120, -0.0460, 0.0060),
        (0.0120, -0.0460, 0.0060),
        (0.0180, -0.0360, 0.0050),
        (0.0180, LOW + 0.0005, 0.0),
        (-0.0180, LOW + 0.0005, 0.0),
        (-0.0180, -0.0360, 0.0050),
    ]);
    m.add(Finish::Walnut, frame, |b| {
        b.extrude(
            &shape,
            (-0.0120, -0.1000),
            (0.0030, 0.0030),
            along,
            look::WALNUT,
        );
    });
    for way in [-1.0, 1.0] {
        for f in [0.0185, 0.0935] {
            m.screw((f, -0.0300), way, 0.0180, 0.0022, look::BRASS);
        }
    }
}

/// The trigger's housing, its guard, and the handle the magazine goes up through.
fn handle(m: &mut Maker, hand: (f32, f32)) {
    m.part(Part::Still, (0.0, 0.0));
    let (f, y) = hand;
    let outline = [
        (f - 0.0185, y - 0.0500, 0.0015),
        (f + 0.0185, y - 0.0500, 0.0015),
        (f + 0.0175, y + 0.0100, 0.0100),
        (f + 0.0200, -0.0330, 0.0060),
        (-0.0060, -0.0330, 0.0030),
        (-0.0030, LOW + 0.0010, 0.0),
        (f - 0.0400, LOW + 0.0010, 0.0),
        (f - 0.0360, -0.0320, 0.0050),
        (f - 0.0190, -0.0400, 0.0080),
        (f - 0.0175, y + 0.0050, 0.0100),
    ];
    m.plate(&outline, (0.0122, -0.0122), 0.0024, look::GUN_BLUE);
    let guard = [
        (-0.0620, -0.0310, 0.0),
        (-0.0620, -0.0450, 0.0060),
        (-0.0540, -0.0630, 0.0080),
        (-0.0150, -0.0630, 0.0080),
        (-0.0100, -0.0310, 0.0),
        (-0.0138, -0.0310, 0.0),
        (-0.0182, -0.0598, 0.0060),
        (-0.0525, -0.0598, 0.0070),
        (-0.0588, -0.0440, 0.0050),
        (-0.0588, -0.0310, 0.0),
    ];
    m.plate(&guard, (0.0046, -0.0046), 0.0010, look::GUN_BLUE);
    let panel = Transform3D::new(Basis::IDENTITY, Vector3::new(0.0, m.bore + y - 0.0090, -f));
    let side = panel
        * Transform3D::new(
            Basis::from_cols(Vector3::FORWARD, Vector3::UP, Vector3::RIGHT),
            Vector3::ZERO,
        );
    let shape = rounded(&[
        (-0.0145, -0.0385, 0.0040),
        (0.0145, -0.0385, 0.0040),
        (0.0135, 0.0000, 0.0150),
        (0.0145, 0.0385, 0.0060),
        (-0.0145, 0.0385, 0.0060),
        (-0.0135, 0.0000, 0.0150),
    ]);
    for way in [-1.0_f32, 1.0] {
        let (ends, bevels) = if way > 0.0 {
            ((0.0154, 0.0114), (0.0020, 0.0))
        } else {
            ((-0.0114, -0.0154), (0.0, 0.0020))
        };
        m.add(Finish::Walnut, panel, |b| {
            b.extrude(&shape, ends, bevels, side, look::WALNUT);
        });
        for up in [-0.0345, 0.0345] {
            m.screw((f, y - 0.0090 + up), way, 0.0152, 0.0024, look::BRASS);
        }
        m.turned(
            TRIGGER_PIVOT,
            way,
            &[
                (0.0110, 0.0018),
                (0.0126, 0.0018),
                (0.0129, 0.0012),
                (0.0129, 0.0),
            ],
            10,
            look::GUN_SLIDE,
        );
    }
    let (px, py) = TRIGGER_PIVOT;
    m.part(Part::Trigger, TRIGGER_PIVOT);
    m.plate(
        &[
            (px - 0.0060, py + 0.0005, 0.0010),
            (px - 0.0070, py - 0.0160, 0.0060),
            (px - 0.0020, py - 0.0270, 0.0010),
            (px + 0.0010, py - 0.0275, 0.0012),
            (px - 0.0025, py - 0.0160, 0.0070),
            (px + 0.0030, py + 0.0005, 0.0010),
        ],
        (0.0034, -0.0034),
        0.0010,
        look::BRASS,
    );
}

/// The magazine below the handle, cut open on both sides over `rounds` cartridges.
fn magazine(m: &mut Maker, hand: (f32, f32), rounds: u8) {
    m.part(Part::Still, (0.0, 0.0));
    let (f, top) = (hand.0, hand.1 - 0.0480);
    let rounds = rounds.min(SEEN);
    let slot_top = top - 0.0065;
    let slot_low = slot_top - PITCH * f32::from(rounds) - 0.0010;
    let low = slot_low - 0.0050;
    let block = |half: f32, from: f32, to: f32, cut: f32| {
        [
            (f - half, from, cut),
            (f + half, from, cut),
            (f + half, to, cut),
            (f - half, to, cut),
        ]
    };
    m.plate(
        &block(0.0155, low, top, 0.0015),
        (0.0096, -0.0096),
        0.0012,
        look::GUN_SLIDE,
    );
    m.plate(
        &block(0.0180, low - 0.0045, low + 0.0005, 0.0012),
        (0.0115, -0.0115),
        0.0010,
        look::BRASS,
    );
    let along = m.along();
    for way in [-1.0_f32, 1.0] {
        m.part(Part::Still, (0.0, 0.0));
        let x = way * 0.0096;
        m.plate(
            &block(0.0122, slot_low, slot_top, 0.0030),
            (x + 0.0002, x - 0.0002),
            0.0,
            look::BORE,
        );
        for i in 0..rounds {
            // The lowest goes first: the spring pushes the rest up.
            m.part(Part::Round, (f32::from(rounds - i), 0.0));
            let y = slot_top - 0.0005 - PITCH * (f32::from(i) + 0.5);
            let t = Transform3D::new(Basis::IDENTITY, Vector3::new(way * 0.0072, m.bore + y, -f));
            m.add(Finish::Steel, along, |b| {
                b.lathe(
                    &[
                        (0.0112, 0.0),
                        (0.0112, 0.0039),
                        (-0.0020, 0.0039),
                        (-0.0030, 0.0033),
                    ],
                    8,
                    t,
                    look::BRASS,
                );
                b.lathe(
                    &[(-0.0030, 0.0033), (-0.0075, 0.0026), (-0.0108, 0.0)],
                    8,
                    t,
                    look::COPPER,
                );
            });
        }
    }
}

/// The SMG, for `gunsmith::Style::material`. Load time only.
pub(crate) fn build(s: &GunStats) -> MeshBuilder {
    let muzzle = local(s.muzzle, s.grip);
    let at = local(Vec3::ZERO, s.grip);
    let mut m = Maker::new(muzzle.y);
    let hand = (-at.z, at.y - muzzle.y);
    receiver(&mut m);
    bolt(&mut m);
    sights(&mut m);
    barrel(&mut m, muzzle.z);
    key(&mut m);
    forend(&mut m);
    handle(&mut m, hand);
    magazine(&mut m, hand, s.shots.saturating_mul(s.burst));
    // Shade where parts meet: under the box, and under everything.
    let bore = muzzle.y;
    m.b.shade(|p, n| {
        let under = (1.0 - ((bore + LOW - p.y) / 0.008).abs()).clamp(0.0, 1.0);
        1.0 - 0.35 * under * n.x.abs() - 0.3 * (-n.y).max(0.0)
    });
    m.b
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::weapon::WeaponTunables;

    #[test]
    fn the_mesh_is_small_enough_for_a_headset() {
        let triangles = build(&WeaponTunables::default().smg).len() / 3;
        assert!(triangles < 10_000, "{triangles} triangles");
    }
}
