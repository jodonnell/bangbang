//! The room, built at load from the level's data (`LevelDesc::boxes` and `box_kinds`): every box
//! coloured by its kind, and each doorway a dark panel on the wall it is nearest, all merged into
//! one `ArrayMesh` surface with one unshaded material (one draw call).
//!
//! **The lamplight is baked**: the faces that show inside the room are cut into cells, and each
//! cell corner's colour is its surface's, lit once at load by a dim indigo night and the pools of
//! [`LAMPS`]. No light runs in play. The material's albedo tints the whole room when the level ends
//! (`look::TINT_*`), a parameter change, not a rebuild. The geometry is exactly the level's boxes:
//! collision and picture agree.

use game_core::fixed::Vec3;
use game_core::level::{BoxKind, LevelDesc};
use game_core::shape::Aabb;
use godot::classes::{ArrayMesh, MeshInstance3D, StandardMaterial3D};
use godot::prelude::*;

use crate::convert::metres;
use crate::look;
use crate::mesh::MeshBuilder;

/// A doorway's panel: its width and height (m), and how far it stands off its wall (m).
const DOOR_WIDTH: f32 = 1.2;
const DOOR_HEIGHT: f32 = 2.2;
const DOOR_DEPTH: f32 = 0.01;

/// The hanging lamps' bulbs (m): over the table, over each cover and behind the player. Above head
/// height, out of the enemies' way; they are only drawn (`scenery.rs`).
pub(crate) const LAMPS: [Vector3; 5] = [
    Vector3::new(0.0, 2.55, -0.9),
    Vector3::new(-2.1, 2.5, -2.9),
    Vector3::new(2.1, 2.5, -2.9),
    Vector3::new(0.0, 2.5, -4.4),
    Vector3::new(0.0, 2.5, 1.5),
];
/// A lamp's colour and strength, and the night everywhere else.
const LAMPLIGHT: Vector3 = Vector3::new(7.5, 3.7, 1.0);
const NIGHT: Vector3 = Vector3::new(0.22, 0.24, 0.48);
/// The cells the visible faces are cut into (m).
const CELL: f32 = 0.25;
/// The walls are darker below this height (m).
const DADO: f32 = 1.0;

/// The colour a box of `kind` is drawn in at `p`, before the light: boards and panels alternate a
/// little.
fn colour(kind: BoxKind, p: Vector3) -> Color {
    let (base, board) = match kind {
        BoxKind::Floor => (look::FLOOR, p.x / 0.5),
        BoxKind::Ceiling => (look::CEILING, 0.0),
        BoxKind::Wall if p.y < DADO => (look::WAINSCOT, (p.x + p.z) / 0.5),
        BoxKind::Wall => (look::WALL, 0.0),
        BoxKind::Cover => (look::COVER, p.y / 0.25),
        BoxKind::Table => (look::TABLE, (p.z + p.y) / 0.125),
    };
    #[allow(clippy::cast_possible_truncation)] // Metres of a room.
    let odd = (board.floor() as i32).rem_euclid(2) == 1;
    let shade = if odd { 0.8 } else { 1.0 };
    Color::from_rgb(base.r * shade, base.g * shade, base.b * shade)
}

/// The light at `p` on a surface facing `normal`: the night and each lamp's pool.
fn light(p: Vector3, normal: Vector3) -> Vector3 {
    let mut sum = NIGHT;
    for lamp in LAMPS {
        let d = lamp - p;
        let far = d.length().max(0.2);
        let toward = d / far;
        // The shade keeps the light in a cone below it, with a soft edge.
        let cone = ((toward.y - 0.68) / 0.3).clamp(0.0, 1.0);
        let facing = normal.dot(toward).max(0.0);
        sum += LAMPLIGHT * (cone * cone * facing / (1.0 + far * far * 0.4));
    }
    sum
}

/// `base` (linear) lit by `l`, as the sRGB a [`look::baked`] vertex colour holds.
fn lit(base: Color, l: Vector3) -> Color {
    let encode = |v: f32| v.clamp(0.0, 1.0).powf(1.0 / 2.2);
    Color::from_rgb(
        encode(base.r * l.x),
        encode(base.g * l.y),
        encode(base.b * l.z),
    )
}

/// One face of a box from corner `at` along `u` and `v`, facing `normal` (`u`, `v` so that their
/// corners run clockwise seen from its front), in cells of [`CELL`] if it shows, whole if not.
fn face(b: &mut MeshBuilder, kind: BoxKind, f: [Vector3; 3], normal: Vector3, shows: bool) {
    let [at, u, v] = f;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // A room's size.
    let cells = |side: Vector3| {
        if shows {
            ((side.length() / CELL).round() as u32).max(1)
        } else {
            1
        }
    };
    let (nu, nv) = (cells(u), cells(v));
    #[allow(clippy::cast_precision_loss)] // A room's cells.
    let point = |i: u32, j: u32| at + u * (i as f32 / nu as f32) + v * (j as f32 / nv as f32);
    for i in 0..nu {
        for j in 0..nv {
            let q = [
                point(i, j),
                point(i + 1, j),
                point(i + 1, j + 1),
                point(i, j + 1),
            ];
            let base = colour(kind, (q[0] + q[2]) / 2.0);
            let c = q.map(|p| lit(base, light(p, normal)));
            b.triangle_colors([q[0], q[1], q[2]], [c[0], c[1], c[2]]);
            b.triangle_colors([q[0], q[2], q[3]], [c[0], c[2], c[3]]);
        }
    }
}

/// The room's mesh: every level box, and one panel per doorway.
pub(crate) fn room_mesh(level: &LevelDesc) -> Gd<ArrayMesh> {
    let mut b = MeshBuilder::new();
    let boxes: Vec<(Vector3, Vector3)> = level
        .boxes
        .iter()
        .map(|a| (metres(a.min), metres(a.max)))
        .collect();
    let (lo, hi) = boxes
        .iter()
        .fold((Vector3::ZERO, Vector3::ZERO), |(lo, hi), (a, b)| {
            (lo.coord_min(*a), hi.coord_max(*b))
        });
    let inside = |p: Vector3, (a, b): (Vector3, Vector3)| {
        p.x > a.x && p.y > a.y && p.z > a.z && p.x < b.x && p.y < b.y && p.z < b.z
    };
    for (i, &(min, max)) in boxes.iter().enumerate() {
        let kind = level.box_kind(i);
        let s = max - min;
        let (x, y, z) = (
            Vector3::new(s.x, 0.0, 0.0),
            Vector3::new(0.0, s.y, 0.0),
            Vector3::new(0.0, 0.0, s.z),
        );
        // Corner and sides clockwise from the front, as Godot winds its faces.
        let faces = [
            ([min, z, x], Vector3::DOWN),
            ([min + y, x, z], Vector3::UP),
            ([min, x, y], Vector3::FORWARD),
            ([min + z, y, x], Vector3::BACK),
            ([min, y, z], Vector3::LEFT),
            ([min + x, z, y], Vector3::RIGHT),
        ];
        for (f, normal) in faces {
            let front = f[0] + (f[1] + f[2]) / 2.0 + normal * 0.02;
            let shows = inside(front, (lo, hi)) && !boxes.iter().any(|b| inside(front, *b));
            face(&mut b, kind, f, normal, shows);
        }
    }
    for (min, max) in door_panels(level) {
        let dark = lit(look::DOORWAY, Vector3::ONE);
        b.cuboid(min, max, Transform3D::IDENTITY, dark);
    }
    b.commit()
}

/// Every doorway's panel: the corners of a thin box on its wall.
pub(crate) fn door_panels(level: &LevelDesc) -> Vec<(Vector3, Vector3)> {
    level
        .doorways
        .iter()
        .filter_map(|&door| door_panel(level, door))
        .collect()
}

/// The room's node and its material (for the tint).
pub(crate) fn build(level: &LevelDesc) -> (Gd<MeshInstance3D>, Gd<StandardMaterial3D>) {
    let material = look::baked();
    let mut node = MeshInstance3D::new_alloc();
    node.set_name("Room");
    node.set_mesh(&room_mesh(level));
    node.set_material_override(&material);
    node.set_cast_shadows_setting(godot::classes::geometry_instance_3d::ShadowCastingSetting::OFF);
    (node, material)
}

/// The panel for the doorway at `door` (its feet, mm): a thin dark box on the face of the wall
/// box nearest it, facing into the room, centred on the doorway. `None` without walls.
fn door_panel(level: &LevelDesc, door: Vec3) -> Option<(Vector3, Vector3)> {
    let (wall, _) = level
        .boxes
        .iter()
        .enumerate()
        .filter(|(i, _)| level.box_kind(*i) == BoxKind::Wall)
        .map(|(_, b)| (b, gap(b, door)))
        .min_by_key(|(_, g)| *g)?;
    let p = metres(door);
    let (lo, hi) = (metres(wall.min), metres(wall.max));
    let (half_w, d) = (DOOR_WIDTH / 2.0, DOOR_DEPTH);
    // The face is the side of the wall box towards the doorway, along x or z.
    let dx = if p.x > hi.x { p.x - hi.x } else { lo.x - p.x };
    let dz = if p.z > hi.z { p.z - hi.z } else { lo.z - p.z };
    let (min, max) = if dx >= dz {
        let face = if p.x > hi.x { hi.x } else { lo.x };
        let (a, b) = if p.x > hi.x {
            (face, face + d)
        } else {
            (face - d, face)
        };
        (
            Vector3::new(a, 0.0, p.z - half_w),
            Vector3::new(b, DOOR_HEIGHT, p.z + half_w),
        )
    } else {
        let face = if p.z > hi.z { hi.z } else { lo.z };
        let (a, b) = if p.z > hi.z {
            (face, face + d)
        } else {
            (face - d, face)
        };
        (
            Vector3::new(p.x - half_w, 0.0, a),
            Vector3::new(p.x + half_w, DOOR_HEIGHT, b),
        )
    };
    Some((min, max))
}

/// How far `p` is from box `b` (mm, squared, horizontally).
fn gap(b: &Aabb, p: Vec3) -> u64 {
    let out = |v: i32, lo: i32, hi: i32| (lo - v).max(v - hi).max(0);
    Vec3::new(out(p.x, b.min.x, b.max.x), 0, out(p.z, b.min.z, b.max.z)).length_sq()
}
