//! The workshop's scenery: slow gears and clocks on the walls, a brass frame round each doorway
//! and a shade and bulb for each lamp (`room::LAMPS`). One mesh, one draw call, made at load;
//! the clockwork turns in the shader on effects time (`look::clockwork`), so it nearly stops when
//! the world does. Only drawn: it lies flat on the walls or hangs overhead, nothing collides with
//! it. Kept dim and above head height behind the enemies, so they stand out against it.

use game_core::level::LevelDesc;
use godot::classes::{MeshInstance3D, ShaderMaterial};
use godot::prelude::*;

use crate::convert::metres;
use crate::look;
use crate::mesh::MeshBuilder;
use crate::room::{door_panels, LAMPS};

/// How far the scenery stands off its wall (m).
const OFF_WALL: f32 = 0.035;
/// A doorway frame's width and depth (m).
const FRAME: f32 = 0.07;
const FRAME_DEPTH: f32 = 0.05;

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
        20,
        t,
        look::FRAME,
    );
    let ahead = |z: f32| t * Transform3D::new(Basis::IDENTITY, Vector3::new(0.0, 0.0, -z));
    b.disc(radius, 20, ahead(0.004), look::WALL_DIAL);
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

/// A lamp with its bulb at `at`, hanging from the ceiling at height `ceiling`.
fn hanging_lamp(b: &mut MeshBuilder, at: Vector3, ceiling: f32) {
    // A tube runs along its local -z: here, up.
    let up = Basis::from_cols(Vector3::RIGHT, Vector3::BACK, Vector3::DOWN);
    let t = Transform3D::new(up, at);
    b.tube((-0.02, -0.16), (0.2, 0.05), 10, t, look::LAMP_SHADE);
    b.tube(
        (-0.16, -(ceiling - at.y)),
        (0.008, 0.008),
        4,
        t,
        look::GEAR_HUB,
    );
    b.glow();
    b.sphere(at, 0.055, 4, 8, look::LAMP_BULB);
    b.spin(Vector3::ZERO, Vector3::UP, 0.0);
}
