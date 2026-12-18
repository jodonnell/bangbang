//! `BulletField`'s drawing: every bullet of the pool in one `MultiMeshInstance3D`, instance `i`
//! for pool slot `i` (dead slots are a zero transform, drawn as nothing), updated each tick from
//! the core's bullet slice in one packed `set_buffer` call (docs/plan.md *Frame rate*: no
//! per-instance calls).
//!
//! A bullet is a pointed streak: a bright head at the bullet and a thin trail behind it along its
//! velocity, one instance stretched by its transform (no extra geometry, no transparency). The
//! trail is the distance the bullet covers in [`TRAIL_WORLD_US`] of world time (at least
//! [`TRAIL_MIN_MM`], at most [`TRAIL_MAX_MM`]), and never longer than the way it has come, so it
//! doesn't reach back past the muzzle.
//!
//! The MultiMesh has no per-instance colours: in the Compatibility renderer those make the server
//! repack (and copy) the whole buffer on every upload. Instead the team is in the transform's
//! handedness: a player's bullet has its x column mirrored (the streak is symmetric, so the shape
//! doesn't change), and the shader colours a mirrored instance cyan, the rest (the enemies') hot
//! yellow.
//!
//! The same walk over the pool spots near misses: an enemy bullet that comes within
//! `near_mm` of the eyes counts once (for a haptic pulse and a whizz), at no extra scan.

use game_core::bullet::{Bullet, Team, MAX_BULLETS};
use game_core::fixed::{Vec3, US_PER_S};
use godot::classes::multi_mesh::TransformFormat;
use godot::classes::{MultiMesh, MultiMeshInstance3D, Shader, ShaderMaterial};
use godot::prelude::*;

use crate::convert::metres;
use crate::look;
use crate::mesh::MeshBuilder;

/// Floats per instance: a 3×4 transform, row by row.
const FLOATS: usize = 12;
/// The trail covers this much world time of the bullet's flight...
const TRAIL_WORLD_US: i64 = 60_000;
/// ...within these lengths (mm).
const TRAIL_MIN_MM: i32 = 120;
const TRAIL_MAX_MM: i32 = 700;
/// The streak's half-width (m): a little wider than the core's 15 mm bullet, to read at range.
const WIDTH: f32 = 0.02;
/// How far ahead of its widest point the head's tip is, as a part of the trail's length.
const NOSE: f32 = 0.06;

const SHADER: &str = r"
shader_type spatial;
render_mode unshaded, cull_disabled;

// 1 for a player's bullet: its instance transform is mirrored (bullet_field.rs).
varying float player;

void vertex() {
	player = determinant(mat3(MODEL_MATRIX)) < 0.0 ? 1.0 : 0.0;
}

void fragment() {
	// The vertex colours run from the head (white-hot) to the tail (orange); a player's bullet
	// takes their brightness in cyan.
	float lum = dot(COLOR.rgb, vec3(0.3, 0.5, 0.2));
	vec3 cyan = vec3(0.35, 0.95, 1.0) * (0.4 + 0.75 * lum);
	ALBEDO = mix(COLOR.rgb, cyan, player);
}
";

#[derive(Debug)]
pub(crate) struct BulletField {
    node: Gd<MultiMeshInstance3D>,
    multimesh: Gd<MultiMesh>,
    buffer: PackedFloat32Array,
    /// The MultiMesh's visible instance count: the highest drawn slot + 1 (the pool fills the
    /// lowest free slot first, so the dead tail isn't drawn at all). In GLES3 changing it only
    /// sets a number while the server keeps no data cache (no per-instance calls, no colours).
    visible: usize,
    /// Which slots are drawn (non-zero) in the buffer now.
    drawn: [bool; MAX_BULLETS],
    /// Which enemy bullets have already counted as a near miss.
    near: [bool; MAX_BULLETS],
    /// Uploads so far, and how many found the buffer moved (copied on write) since the last.
    uploads: u64,
    buffer_moves: u64,
    last_ptr: usize,
}

impl BulletField {
    /// The field, every instance hidden. `bounds` (m) is the room: the MultiMesh's fixed AABB,
    /// so no upload makes the server walk the instances for one.
    pub(crate) fn new(bounds: Aabb) -> Self {
        let mut mesh = MeshBuilder::new();
        mesh.streak(NOSE, 6, look::ENEMY_BULLET_HEAD, look::ENEMY_BULLET_TAIL);
        let mut multimesh = MultiMesh::new_gd();
        multimesh.set_transform_format(TransformFormat::TRANSFORM_3D);
        multimesh.set_mesh(&mesh.commit());
        multimesh.set_instance_count(i32::try_from(MAX_BULLETS).unwrap_or(i32::MAX));
        multimesh.set_custom_aabb(bounds);
        let mut buffer = PackedFloat32Array::new();
        buffer.resize(MAX_BULLETS * FLOATS);
        multimesh.set_buffer(&buffer);
        let mut shader = Shader::new_gd();
        shader.set_code(SHADER);
        let mut material = ShaderMaterial::new_gd();
        material.set_shader(&shader);
        let mut node = MultiMeshInstance3D::new_alloc();
        node.set_name("Bullets");
        node.set_multimesh(&multimesh);
        node.set_material_override(&material);
        node.set_cast_shadows_setting(
            godot::classes::geometry_instance_3d::ShadowCastingSetting::OFF,
        );
        multimesh.set_visible_instance_count(0);
        Self {
            node,
            multimesh,
            buffer,
            visible: 0,
            drawn: [false; MAX_BULLETS],
            near: [false; MAX_BULLETS],
            uploads: 0,
            buffer_moves: 0,
            last_ptr: 0,
        }
    }

    pub(crate) fn node(&self) -> Gd<MultiMeshInstance3D> {
        self.node.clone()
    }

    /// (uploads, times the buffer was found moved): a moved buffer means the server kept a
    /// reference and the write copied it, an allocation this view is meant never to make.
    pub(crate) fn upload_stats(&self) -> (u64, u64) {
        (self.uploads, self.buffer_moves)
    }

    /// Draws `bullets` (the pool's slots) and returns how many enemy bullets came within
    /// `near_mm` of `eyes` for the first time this tick, and where the first of them is (m, for
    /// the whizz). Uploads only when something changed.
    pub(crate) fn sync(
        &mut self,
        bullets: &[Bullet],
        eyes: Vec3,
        near_mm: i32,
    ) -> (u32, Option<Vector3>) {
        let near_sq = u64::from(near_mm.unsigned_abs()).pow(2);
        let mut changed = false;
        let mut near_misses = 0;
        let mut near_at = None;
        let mut highest = 0;
        let buffer = self.buffer.as_mut_slice();
        let ptr = buffer.as_ptr() as usize;
        for (slot, b) in bullets.iter().enumerate().take(MAX_BULLETS) {
            let out = &mut buffer[slot * FLOATS..(slot + 1) * FLOATS];
            if !b.alive {
                self.near[slot] = false;
                if self.drawn[slot] {
                    self.drawn[slot] = false;
                    out.fill(0.0);
                    changed = true;
                }
                continue;
            }
            if b.owner == Team::Enemy && !self.near[slot] && (b.pos - eyes).length_sq() <= near_sq {
                self.near[slot] = true;
                near_misses += 1;
                near_at = near_at.or(Some(metres(b.pos)));
            }
            write_streak(out, b);
            self.drawn[slot] = true;
            highest = slot + 1;
            changed = true;
        }
        if changed {
            if self.uploads > 0 && ptr != self.last_ptr {
                self.buffer_moves += 1;
            }
            self.last_ptr = ptr;
            self.uploads += 1;
            self.multimesh.set_buffer(&self.buffer);
        }
        self.set_visible(highest);
        (near_misses, near_at)
    }

    /// Shows slot 0 as a tiny streak at `at` (m), so the shader is compiled and the instanced
    /// path drawn once during loading; `None` hides it again.
    pub(crate) fn warm(&mut self, at: Option<Vector3>) {
        let out = &mut self.buffer.as_mut_slice()[..FLOATS];
        match at {
            Some(p) => out.copy_from_slice(&[
                0.001, 0.0, 0.0, p.x, 0.0, 0.001, 0.0, p.y, 0.0, 0.0, 0.001, p.z,
            ]),
            None => out.fill(0.0),
        }
        self.drawn[0] = at.is_some();
        self.multimesh.set_buffer(&self.buffer);
        self.set_visible(usize::from(at.is_some()));
    }

    fn set_visible(&mut self, count: usize) {
        if count != self.visible {
            self.visible = count;
            self.multimesh
                .set_visible_instance_count(i32::try_from(count).unwrap_or(i32::MAX));
        }
    }
}

/// One bullet's instance: at its position, the streak's z axis stretched back along its velocity
/// by the trail's length, its x and y the width (x mirrored for a player's bullet).
fn write_streak(out: &mut [f32], b: &Bullet) {
    let speed = b.velocity.length();
    let trail = i32::try_from(i64::from(speed) * TRAIL_WORLD_US / US_PER_S)
        .unwrap_or(TRAIL_MAX_MM)
        .clamp(TRAIL_MIN_MM, TRAIL_MAX_MM)
        .min((b.pos - b.origin).length());
    let back = -crate::convert::unit(b.velocity);
    let back = if back == Vector3::ZERO {
        Vector3::BACK
    } else {
        back
    };
    let hint = if back.y.abs() > 0.9 {
        Vector3::RIGHT
    } else {
        Vector3::UP
    };
    let x = hint.cross(back).normalized();
    let y = back.cross(x);
    #[allow(clippy::cast_precision_loss)] // Under a metre.
    let length = (trail.max(1) as f32 / 1_000.0).max(WIDTH);
    let sign = if b.owner == Team::Player { -1.0 } else { 1.0 };
    let (x, y, z) = (x * (WIDTH * sign), y * WIDTH, back * length);
    let o = metres(b.pos);
    out.copy_from_slice(&[x.x, y.x, z.x, o.x, x.y, y.y, z.y, o.y, x.z, y.z, z.z, o.z]);
}
