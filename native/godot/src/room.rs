//! The room, built at load from the level's data (`LevelDesc::boxes` and `box_kinds`): every box
//! coloured by its kind, and each doorway a dark panel on the wall it is nearest, all merged into
//! one `ArrayMesh` surface with one unshaded material (one draw call).
//!
//! **The lamplight is baked**: the faces that show inside the room are cut into cells, and each
//! cell corner's colour is its surface's, lit once at load by a dim indigo night and the pools of
//! [`LAMPS`], with the soft shadows the level's boxes cast in them and the dark where surfaces meet
//! ([`Boxes`]). The wood's grain is one texture over it (`look::wood`). No light runs in play. The material's albedo tints the whole room when the level ends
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
/// The cells the visible faces are cut into (m): finer where the boxes' shadows fall (the floor, the
/// cover and the table).
const CELL: f32 = 0.25;
const FINE_CELL: f32 = 0.125;
/// Shadow rays to each lamp, spread over a bulb of this radius (m) for soft edges.
const SHADOW_RAYS: u8 = 6;
const BULB: f32 = 0.16;
/// How near (m) another surface darkens the night on this one, and how much at most.
const NEAR: f32 = 0.45;
const NEAR_DARK: f32 = 0.75;
/// Metres the wood texture spans along and across its planks.
const WOOD_SPAN: (f32, f32) = (1.6, 1.0);
/// The walls are darker below this height (m).
const DADO: f32 = 1.0;

/// The colour a box of `kind` is drawn in at height `y`, before the light.
fn colour(kind: BoxKind, y: f32) -> Color {
    match kind {
        BoxKind::Floor => look::FLOOR,
        BoxKind::Ceiling => look::CEILING,
        BoxKind::Wall if y < DADO => look::WAINSCOT,
        BoxKind::Wall => look::WALL,
        BoxKind::Cover => look::COVER,
        BoxKind::Table => look::TABLE,
    }
}

/// Where in the wood texture `p` is, on a face of `kind` facing `normal`: planks run ahead on the
/// floor and ceiling, upright on the walls and along the cover and the table.
fn wood_at(kind: BoxKind, p: Vector3, normal: Vector3) -> Vector2 {
    // The horizontal way across the face (a wall's, or a top's shorter one).
    let side = if normal.x.abs() > 0.5 { p.z } else { p.x };
    let (along, across) = match kind {
        BoxKind::Floor | BoxKind::Ceiling => (p.z, p.x),
        BoxKind::Wall => (p.y, side),
        BoxKind::Cover | BoxKind::Table if normal.y.abs() > 0.5 => (p.x, p.z),
        BoxKind::Cover | BoxKind::Table => (side, p.y),
    };
    Vector2::new(along / WOOD_SPAN.0, across / WOOD_SPAN.1)
}

/// The level's boxes (their corners, m), for the rays the baked light casts.
#[derive(Debug)]
pub(crate) struct Boxes(Vec<(Vector3, Vector3)>);

impl Boxes {
    pub(crate) fn new(level: &LevelDesc) -> Self {
        Self(
            level
                .boxes
                .iter()
                .map(|a| (metres(a.min), metres(a.max)))
                .collect(),
        )
    }

    /// How far along `ray` (0 to 1) from `from` the first box is, if one is in the way.
    pub(crate) fn hit(&self, from: Vector3, ray: Vector3) -> Option<f32> {
        let mut nearest: Option<f32> = None;
        for (min, max) in &self.0 {
            let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
            for (at, along, lo, hi) in [
                (from.x, ray.x, min.x, max.x),
                (from.y, ray.y, min.y, max.y),
                (from.z, ray.z, min.z, max.z),
            ] {
                if along.abs() < 1e-9 {
                    if at <= lo || at >= hi {
                        leave = -1.0;
                    }
                    continue;
                }
                let (a, b) = ((lo - at) / along, (hi - at) / along);
                enter = enter.max(a.min(b));
                leave = leave.min(a.max(b));
            }
            if enter < leave && nearest.is_none_or(|n| enter < n) {
                nearest = Some(enter);
            }
        }
        nearest
    }

    /// How much of `lamp` shows from `p` (0 to 1).
    fn lamp_shows(&self, p: Vector3, lamp: Vector3) -> f32 {
        let mut seen = 0.0;
        for i in 0..SHADOW_RAYS {
            let a = std::f32::consts::TAU * f32::from(i) / f32::from(SHADOW_RAYS);
            let bulb = lamp + Vector3::new(a.cos(), 0.0, a.sin()) * BULB;
            if self.hit(p, bulb - p).is_none() {
                seen += 1.0;
            }
        }
        seen / f32::from(SHADOW_RAYS)
    }

    /// How open the space over `p` (facing `normal`) is: 1, less what stands within [`NEAR`].
    fn open(&self, p: Vector3, normal: Vector3) -> f32 {
        let u = if normal.y.abs() > 0.5 {
            Vector3::RIGHT
        } else {
            Vector3::UP
        };
        let v = normal.cross(u);
        let mut dark = 0.0;
        let mut rays = 0.0;
        for (tilt, around) in [(0.4_f32, 6_u8), (1.0, 8)] {
            for i in 0..around {
                let a = std::f32::consts::TAU * (f32::from(i) + 0.5) / f32::from(around);
                let out = normal * tilt.cos() + (u * a.cos() + v * a.sin()) * tilt.sin();
                if let Some(at) = self.hit(p, out * NEAR) {
                    dark += 1.0 - at;
                }
                rays += 1.0;
            }
        }
        1.0 - NEAR_DARK * dark / rays
    }
}

/// The light at `p` on a surface facing `normal`: the night and each lamp's pool, less what
/// `boxes` keep off it.
fn light(boxes: &Boxes, p: Vector3, normal: Vector3) -> Vector3 {
    // Just off the surface, so it doesn't shade itself.
    let from = p + normal * 0.01;
    let mut sum = NIGHT;
    for lamp in LAMPS {
        let d = lamp - p;
        let far = d.length().max(0.2);
        let toward = d / far;
        // The shade keeps the light in a cone below it, with a soft edge.
        let cone = ((toward.y - 0.68) / 0.3).clamp(0.0, 1.0);
        let facing = normal.dot(toward).max(0.0);
        let strength = cone * cone * facing / (1.0 + far * far * 0.4);
        if strength > 0.0 {
            sum += LAMPLIGHT * (strength * boxes.lamp_shows(from, lamp));
        }
    }
    sum * boxes.open(from, normal)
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
/// corners run clockwise seen from its front), in cells if it shows, whole and unlit if not.
fn face(
    b: &mut MeshBuilder,
    boxes: &Boxes,
    kind: BoxKind,
    f: [Vector3; 3],
    normal: Vector3,
    shows: bool,
) {
    let [at, u, v] = f;
    let cell = match kind {
        BoxKind::Wall | BoxKind::Ceiling => CELL,
        BoxKind::Floor | BoxKind::Cover | BoxKind::Table => FINE_CELL,
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // A room's size.
    let cells = |side: Vector3| {
        if shows {
            ((side.length() / cell).round() as usize).max(1)
        } else {
            1
        }
    };
    let (nu, nv) = (cells(u), cells(v));
    #[allow(clippy::cast_precision_loss)] // A room's cells.
    let point = |i: usize, j: usize| at + u * (i as f32 / nu as f32) + v * (j as f32 / nv as f32);
    // Each corner's light once: up to four cells share it.
    let lights: Vec<Vector3> = (0..=nu)
        .flat_map(|i| (0..=nv).map(move |j| (i, j)))
        .map(|(i, j)| {
            if shows {
                light(boxes, point(i, j), normal)
            } else {
                NIGHT
            }
        })
        .collect();
    for i in 0..nu {
        for j in 0..nv {
            let corners = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
            let q = corners.map(|(i, j)| point(i, j));
            let base = colour(kind, (q[0].y + q[2].y) / 2.0);
            let c = corners.map(|(i, j)| lit(base, lights[i * (nv + 1) + j]));
            let w = q.map(|p| wood_at(kind, p, normal));
            b.triangle_colors([q[0], q[1], q[2]], [c[0], c[1], c[2]]);
            b.triangle_colors([q[0], q[2], q[3]], [c[0], c[2], c[3]]);
            b.set_uvs(&[w[0], w[1], w[2], w[0], w[2], w[3]]);
        }
    }
}

/// The room's mesh: every level box, and one panel per doorway.
pub(crate) fn room_mesh(level: &LevelDesc) -> Gd<ArrayMesh> {
    let mut b = MeshBuilder::new();
    let boxes = Boxes::new(level);
    let (lo, hi) = boxes
        .0
        .iter()
        .fold((Vector3::ZERO, Vector3::ZERO), |(lo, hi), (a, b)| {
            (lo.coord_min(*a), hi.coord_max(*b))
        });
    let inside = |p: Vector3, (a, b): (Vector3, Vector3)| {
        p.x > a.x && p.y > a.y && p.z > a.z && p.x < b.x && p.y < b.y && p.z < b.z
    };
    for (i, &(min, max)) in boxes.0.iter().enumerate() {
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
            let shows = inside(front, (lo, hi)) && !boxes.0.iter().any(|b| inside(front, *b));
            face(&mut b, &boxes, kind, f, normal, shows);
        }
    }
    for (min, max) in door_panels(level) {
        let dark = lit(look::DOORWAY, Vector3::ONE);
        b.cuboid(min, max, Transform3D::IDENTITY, dark);
        // One spot of the texture, clear of its seams: a doorway has no grain.
        b.set_uvs(&[Vector2::new(0.3, 0.06); 36]);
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
