//! The room, built at load from the level's data (`LevelDesc::boxes` and `box_kinds`): every box
//! a flat-shaded block coloured by its kind, and each doorway a dark panel on the wall it is
//! nearest, all merged into one `ArrayMesh` surface with one vertex-lit material (one draw call).
//! The material's albedo tints the whole room when the level ends (`look::TINT_*`), a parameter
//! change, not a rebuild.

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

/// The colour a box of `kind` is drawn in.
fn colour(kind: BoxKind) -> Color {
    match kind {
        BoxKind::Floor => look::FLOOR,
        BoxKind::Ceiling => look::CEILING,
        BoxKind::Wall => look::WALL,
        BoxKind::Cover => look::COVER,
        BoxKind::Table => look::TABLE,
    }
}

/// The room's mesh: one block per level box, one panel per doorway.
pub(crate) fn room_mesh(level: &LevelDesc) -> Gd<ArrayMesh> {
    let mut b = MeshBuilder::new();
    for (i, aabb) in level.boxes.iter().enumerate() {
        let kind = level.box_kind(i);
        b.cuboid(
            metres(aabb.min),
            metres(aabb.max),
            Transform3D::IDENTITY,
            colour(kind),
        );
    }
    for &door in &level.doorways {
        if let Some((min, max)) = door_panel(level, door) {
            b.cuboid(min, max, Transform3D::IDENTITY, look::DOORWAY);
        }
    }
    b.commit()
}

/// The room's node and its material (for the tint).
pub(crate) fn build(level: &LevelDesc) -> (Gd<MeshInstance3D>, Gd<StandardMaterial3D>) {
    let material = look::lit();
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
