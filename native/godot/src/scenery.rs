//! The workshop's scenery: slow gears and clocks on the walls, a brass frame round each doorway,
//! a rail and a skirting along the walls, beams under the ceiling, trim on the table and the cover
//! and a shade and bulb for each lamp (`room::LAMPS`). One mesh, one draw call, made at load;
//! the clockwork turns in the shader on effects time (`look::clockwork`), so it nearly stops when
//! the world does. Only drawn: it lies flat on the walls or hangs overhead, nothing collides with
//! it. Kept dim and above head height behind the enemies, so they stand out against it.

use game_core::level::{BoxKind, LevelDesc};
use godot::classes::{MeshInstance3D, ShaderMaterial};
use godot::prelude::*;

use crate::convert::metres;
use crate::look;
use crate::mesh::MeshBuilder;
use crate::room::{door_panels, LAMPS};
use crate::surfaces::noise;

/// How far the scenery stands off its wall (m).
const OFF_WALL: f32 = 0.035;
/// A doorway frame's width and depth (m).
const FRAME: f32 = 0.07;
const FRAME_DEPTH: f32 = 0.05;

/// How far down a lamp's shaft of light shows (m).
const SHAFT: f32 = 1.5;
/// The dust: how many motes, and how far each drifts (m).
const MOTES: usize = 160;
const DRIFT: f32 = 0.14;
/// The longest piece of a rail or beam (m): each corner is lit by the lamps near it.
const PIECE: f32 = 0.5;

/// The scenery's node.
pub(crate) fn build(level: &LevelDesc, material: &Gd<ShaderMaterial>) -> Gd<MeshInstance3D> {
    let mut b = MeshBuilder::new();
    let (lo, hi) = level
        .boxes
        .iter()
        .fold((Vector3::ZERO, Vector3::ZERO), |(lo, hi), a| {
            (lo.coord_min(metres(a.min)), hi.coord_max(metres(a.max)))
        });
    // The walls' inner faces (the boxes are 0.2 m thick).
    let (left, right, front, back) = (lo.x + 0.2, hi.x - 0.2, lo.z + 0.2, hi.z - 0.2);
    let wall = |at: Vector3, inward: Vector3| {
        // Local -z faces into the room.
        Transform3D::new(Basis::looking_at(inward), at + inward * OFF_WALL)
    };
    let front_at = |x: f32, y: f32| wall(Vector3::new(x, y, front), Vector3::BACK);
    let back_at = |x: f32, y: f32| wall(Vector3::new(x, y, back), Vector3::FORWARD);
    let left_at = |z: f32, y: f32| wall(Vector3::new(left, y, z), Vector3::RIGHT);
    let right_at = |z: f32, y: f32| wall(Vector3::new(right, y, z), Vector3::LEFT);
    clock(&mut b, front_at(0.0, 2.3), 0.55);
    gears(&mut b, front_at(-1.25, 2.4), 0.42, 0.22);
    gears(&mut b, front_at(1.25, 2.4), 0.42, -0.22);
    gears(&mut b, left_at(-0.4, 1.9), 0.75, 0.15);
    gears(&mut b, right_at(-0.4, 1.9), 0.75, 0.15);
    clock(&mut b, left_at(-4.3, 2.2), 0.45);
    clock(&mut b, right_at(-4.3, 2.2), 0.45);
    clock(&mut b, back_at(0.0, 1.9), 0.8);
    b.spin(Vector3::ZERO, Vector3::UP, 0.0);
    for (min, max) in door_panels(level) {
        frame(&mut b, min, max);
    }
    let inner = (
        Vector3::new(left, 0.0, front),
        Vector3::new(right, hi.y - 0.2, back),
    );
    rails(&mut b, inner, &door_panels(level));
    beams(&mut b, inner);
    for (i, a) in level.boxes.iter().enumerate() {
        if matches!(level.box_kind(i), BoxKind::Cover | BoxKind::Table) {
            trim(&mut b, metres(a.min), metres(a.max));
        }
    }
    for lamp in LAMPS {
        hanging_lamp(&mut b, lamp, hi.y - 0.2);
    }
    let mut node = MeshInstance3D::new_alloc();
    node.set_name("Scenery");
    node.set_mesh(&b.commit_custom());
    node.set_material_override(material);
    node.set_cast_shadows_setting(godot::classes::geometry_instance_3d::ShadowCastingSetting::OFF);
    node
}

/// A clock of `radius` on the wall at `t`: a dark dial, twelve marks and two turning hands.
fn clock(b: &mut MeshBuilder, t: Transform3D, radius: f32) {
    b.spin(Vector3::ZERO, Vector3::UP, 0.0);
    b.tube(
        (OFF_WALL, 0.0),
        (radius * 1.08, radius * 1.08),
        32,
        t,
        look::FRAME,
    );
    let ahead = |z: f32| t * Transform3D::new(Basis::IDENTITY, Vector3::new(0.0, 0.0, -z));
    b.disc(radius, 32, ahead(0.004), look::WALL_DIAL);
    let hand = |b: &mut MeshBuilder, turn: f32, from: f32, to: f32, width: f32| {
        let about = Transform3D::new(Basis::from_axis_angle(Vector3::BACK, turn), Vector3::ZERO);
        b.cuboid(
            Vector3::new(-width / 2.0, from * radius, -0.012),
            Vector3::new(width / 2.0, to * radius, -0.006),
            t * about,
            look::WALL_MARK,
        );
    };
    for i in 0_u8..12 {
        let long = if i % 3 == 0 { 0.74 } else { 0.84 };
        hand(
            b,
            std::f32::consts::TAU * f32::from(i) / 12.0,
            long,
            0.93,
            0.03 * radius,
        );
    }
    // Clockwise seen from the room: about the local +z axis, away from the viewer.
    let axis = t.basis.col_c();
    b.spin(t.origin, axis, 0.5);
    hand(b, 0.9, -0.12, 0.78, 0.04 * radius);
    b.spin(t.origin, axis, 0.5 / 12.0);
    hand(b, -1.1, -0.12, 0.5, 0.06 * radius);
}

/// Two meshing gears on the wall at `t`: one of `radius` turning at `rate` (rad/s), and one half
/// its size at its upper side, turning twice as fast the other way.
fn gears(b: &mut MeshBuilder, t: Transform3D, radius: f32, rate: f32) {
    let axis = t.basis.col_c();
    b.spin(t.origin, axis, rate);
    b.gear(radius, 0.04, 16, t, (look::GEAR, look::GEAR_HUB));
    let reach = radius * 1.38;
    let small = t * Transform3D::new(
        Basis::IDENTITY,
        Vector3::new(reach * 0.94, reach * 0.34, 0.0),
    );
    b.spin(small.origin, axis, -2.0 * rate);
    b.gear(radius * 0.5, 0.04, 8, small, (look::FRAME, look::GEAR_HUB));
}

/// A frame round the doorway panel between `min` and `max`.
fn frame(b: &mut MeshBuilder, min: Vector3, max: Vector3) {
    let size = max - min;
    let along = if size.x > size.z {
        Vector3::RIGHT
    } else {
        Vector3::BACK
    };
    let across = Vector3::UP.cross(along).abs();
    let mid = (min + max) / 2.0;
    let width = size.dot(along);
    for side in [-0.5, 0.5] {
        b.block(
            mid + along * (side * (width + FRAME)),
            along * FRAME + across * FRAME_DEPTH + Vector3::new(0.0, size.y, 0.0),
            Basis::IDENTITY,
            look::FRAME,
        );
    }
    b.block(
        mid + Vector3::new(0.0, (size.y + FRAME) / 2.0, 0.0),
        along * (width + 2.0 * FRAME) + across * FRAME_DEPTH + Vector3::new(0.0, FRAME, 0.0),
        Basis::IDENTITY,
        look::FRAME,
    );
}

/// The walls' dado rail and skirting, between the corners of the room's inside, broken at the
/// doors.
fn rails(b: &mut MeshBuilder, inner: (Vector3, Vector3), doors: &[(Vector3, Vector3)]) {
    let (lo, hi) = inner;
    // (height from, to, how far it stands off the wall)
    for (y0, y1, out) in [(0.0, 0.12, 0.018), (0.975, 1.03, 0.028)] {
        for (along_x, wall, inward) in [
            (true, lo.z, 1.0),
            (true, hi.z, -1.0),
            (false, lo.x, 1.0),
            (false, hi.x, -1.0),
        ] {
            let (from, to) = if along_x { (lo.x, hi.x) } else { (lo.z, hi.z) };
            // This wall's doors, as spans along it.
            let mut gaps: Vec<(f32, f32)> = doors
                .iter()
                .filter_map(|(a, c)| {
                    let (near, span) = if along_x {
                        ((a.z - wall).abs().min((c.z - wall).abs()), (a.x, c.x))
                    } else {
                        ((a.x - wall).abs().min((c.x - wall).abs()), (a.z, c.z))
                    };
                    let on_it = near < 0.05 && (span.1 - span.0) > 0.5;
                    on_it.then_some((span.0 - FRAME, span.1 + FRAME))
                })
                .collect();
            gaps.sort_by(|a, b| a.0.total_cmp(&b.0));
            gaps.push((to, to));
            let mut at = from;
            for (start, end) in gaps {
                if start > at {
                    let (w0, w1) = (wall.min(wall + inward * out), wall.max(wall + inward * out));
                    let (min, max) = if along_x {
                        (Vector3::new(at, y0, w0), Vector3::new(start, y1, w1))
                    } else {
                        (Vector3::new(w0, y0, at), Vector3::new(w1, y1, start))
                    };
                    pieces(b, min, max, look::TRIM);
                }
                at = end;
            }
        }
    }
}

/// Dark beams across under the ceiling.
fn beams(b: &mut MeshBuilder, inner: (Vector3, Vector3)) {
    let (lo, hi) = inner;
    for z in [-4.9_f32, -3.65, -1.9, 0.3, 2.1] {
        if z > lo.z && z < hi.z {
            pieces(
                b,
                Vector3::new(lo.x, hi.y - 0.13, z - 0.08),
                Vector3::new(hi.x, hi.y, z + 0.08),
                look::BEAM,
            );
        }
    }
}

/// A long box in pieces of at most [`PIECE`] along its longer side.
fn pieces(b: &mut MeshBuilder, min: Vector3, max: Vector3, color: Color) {
    let size = max - min;
    let along = if size.x > size.z {
        Vector3::RIGHT * size.x
    } else {
        Vector3::BACK * size.z
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // A room's size.
    let n = (along.length() / PIECE).ceil().clamp(1.0, 100.0) as u8;
    let step = along / f32::from(n);
    for i in 0..n {
        b.cuboid(
            min + step * f32::from(i),
            max - step * f32::from(n - 1 - i),
            Transform3D::IDENTITY,
            color,
        );
    }
}

/// Brass edging round a bench's or cover's top, a few millimetres proud of the box between `min`
/// and `max`: what collides stays the box.
fn trim(b: &mut MeshBuilder, min: Vector3, max: Vector3) {
    const PROUD: f32 = 0.004;
    const HIGH: f32 = 0.025;
    let y = (max.y - HIGH, max.y + 0.0005);
    for (a, c) in [
        ((min.x - PROUD, min.z - PROUD), (max.x + PROUD, min.z)),
        ((min.x - PROUD, max.z), (max.x + PROUD, max.z + PROUD)),
        ((min.x - PROUD, min.z), (min.x, max.z)),
        ((max.x, min.z), (max.x + PROUD, max.z)),
    ] {
        b.cuboid(
            Vector3::new(a.0, y.0, a.1),
            Vector3::new(c.0, y.1, c.1),
            Transform3D::IDENTITY,
            look::EDGE,
        );
    }
}

/// What hangs in the air, in one mesh and one draw (`look::air`): a halo round each lamp, the
/// shaft of light under it, and dust drifting through the shafts on effects time, so it hangs still
/// when the world does.
pub(crate) fn air() -> Gd<MeshInstance3D> {
    const HALO: f32 = 0.42;
    const MOTE: f32 = 0.0022;
    let mut b = MeshBuilder::new();
    for lamp in LAMPS {
        b.set_custom((lamp, 0.0), (Vector3::ZERO, 0.0));
        spot(&mut b, HALO, 20, Color::WHITE);
        b.set_custom((Vector3::ZERO, 0.0), (Vector3::ZERO, -1.0));
        shaft(&mut b, lamp);
    }
    for i in 0..MOTES {
        let r = |seed: u32| noise(i, 3, seed);
        let lamp = LAMPS[i % LAMPS.len()];
        // Down the shaft and out from its middle, more of them low, where it is wide.
        let down = 0.15 + r(1).sqrt() * (SHAFT + 0.2);
        let out = r(2).sqrt() * shaft_radius(down);
        let turn = std::f32::consts::TAU * r(3);
        let at = lamp + Vector3::new(out * turn.cos(), -down, out * turn.sin());
        let each_way = Vector3::new(0.25 + r(4) * 0.4, 0.15 + r(5) * 0.3, 0.25 + r(6) * 0.4);
        b.set_custom((at, DRIFT), (each_way, std::f32::consts::TAU * r(7)));
        let bright = 0.8 + 0.5 * r(8) - 0.25 * down;
        spot(
            &mut b,
            MOTE * (0.7 + r(9) * 0.9),
            5,
            Color::from_rgb(bright, bright, bright),
        );
    }
    let mut node = MeshInstance3D::new_alloc();
    node.set_name("Air");
    node.set_mesh(&b.commit_custom());
    node.set_material_override(&look::air());
    // The shader puts the discs in their places: the mesh's own box doesn't hold them.
    let (lo, hi) = LAMPS.iter().fold((LAMPS[0], LAMPS[0]), |(lo, hi), at| {
        (lo.coord_min(*at), hi.coord_max(*at))
    });
    let room = Aabb::new(lo, hi - lo).grow(shaft_radius(SHAFT) + DRIFT);
    node.set_custom_aabb(room.expand(Vector3::new(lo.x, lo.y - SHAFT - 0.4, lo.z)));
    node.set_cast_shadows_setting(godot::classes::geometry_instance_3d::ShadowCastingSetting::OFF);
    node
}

/// A disc of `radius` about the origin, `middle` fading to black at its rim.
fn spot(b: &mut MeshBuilder, radius: f32, sides: u8, middle: Color) {
    let at = |i: u8| {
        let a = std::f32::consts::TAU * f32::from(i % sides) / f32::from(sides);
        Vector3::new(a.cos(), a.sin(), 0.0) * radius
    };
    for i in 0..sides {
        b.triangle_colors(
            [Vector3::ZERO, at(i), at(i + 1)],
            [middle, Color::BLACK, Color::BLACK],
        );
    }
}

/// How wide a lamp's shaft is `down` below its bulb (m).
fn shaft_radius(down: f32) -> f32 {
    0.17 + 0.52 * down
}

/// The shaft of light under `lamp`: an open cone fading out downwards.
fn shaft(b: &mut MeshBuilder, lamp: Vector3) {
    const SIDES: u8 = 28;
    const STEPS: u8 = 5;
    let at = |i: u8, j: u8| {
        let a = std::f32::consts::TAU * f32::from(i % SIDES) / f32::from(SIDES);
        let part = f32::from(j) / f32::from(STEPS);
        let out = Vector3::new(a.cos(), 0.0, a.sin());
        let bright = 0.72 * (1.0 - part);
        (
            lamp + out * shaft_radius(part * SHAFT) + Vector3::DOWN * (part * SHAFT),
            out,
            Color::from_rgb(bright, bright, bright),
        )
    };
    for i in 0..SIDES {
        for j in 0..STEPS {
            for (i, j) in [
                (i, j),
                (i + 1, j),
                (i + 1, j + 1),
                (i, j),
                (i + 1, j + 1),
                (i, j + 1),
            ] {
                let (p, normal, color) = at(i, j);
                b.vertex(p, normal, color);
            }
        }
    }
}

/// A lamp with its bulb at `at`, hanging from the ceiling at height `ceiling`.
fn hanging_lamp(b: &mut MeshBuilder, at: Vector3, ceiling: f32) {
    // A tube runs along its local -z: here, up.
    let up = Basis::from_cols(Vector3::RIGHT, Vector3::BACK, Vector3::DOWN);
    let t = Transform3D::new(up, at);
    b.tube((-0.02, -0.14), (0.2, 0.06), 20, t, look::LAMP_SHADE);
    b.tube((-0.14, -0.19), (0.035, 0.025), 10, t, look::FRAME);
    b.tube((-0.012, -0.024), (0.204, 0.204), 20, t, look::FRAME);
    b.tube(
        (-0.16, -(ceiling - at.y)),
        (0.008, 0.008),
        4,
        t,
        look::GEAR_HUB,
    );
    b.glow();
    b.sphere(at, 0.055, 6, 12, look::LAMP_BULB);
    b.spin(Vector3::ZERO, Vector3::UP, 0.0);
}
