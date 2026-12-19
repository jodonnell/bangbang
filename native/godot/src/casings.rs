//! Spent cases: every round fired throws one out of its gun's side, brass from the pistol and the
//! SMG, a red shell from the shotgun, the enemies' too. Drawing only: nothing in the core knows of
//! them, and they pass through everything but the level's boxes.
//!
//! They fly on **effects time** (`game_world.rs`), so a case hangs turning in the air while the
//! world is slow. They bounce off the bench, the cover and the floor, then lie where they stop
//! until the pool ([`POOL`] a kind, the oldest first) needs them or the level restarts.
//!
//! A kind is one `MultiMesh` (one draw), uploaded in one call and only while something moves.
//! Nothing is allocated in play.

use game_core::weapon::{GunKind, GunStats};
use godot::classes::multi_mesh::TransformFormat;
use godot::classes::{MultiMesh, MultiMeshInstance3D, Node3D, ShaderMaterial};
use godot::prelude::*;

use crate::look;
use crate::mesh::MeshBuilder;
use crate::prop_views::local;
use crate::surfaces::noise;

/// How many of a kind there can be.
const POOL: usize = 24;
/// Floats per instance: a 3×4 transform, row by row.
const FLOATS: usize = 12;
/// The longest step of flight (s): a case moves a few centimetres in it.
const STEP: f32 = 0.008;
const GRAVITY: f32 = 9.81;
/// What a bounce gives back of the speed into the surface, and keeps of the speed along it.
const RESTITUTION: f32 = 0.42;
const FRICTION: f32 = 0.65;
/// A bounce off a top slower than this (m/s, up) is the last.
const REST_SPEED: f32 = 0.35;

/// The kinds of case.
#[derive(Clone, Copy, Debug)]
enum Kind {
    Brass,
    Shell,
}

impl Kind {
    const ALL: [Self; 2] = [Self::Brass, Self::Shell];

    fn of(gun: GunKind) -> Self {
        match gun {
            GunKind::Pistol | GunKind::Smg => Self::Brass,
            GunKind::Shotgun => Self::Shell,
        }
    }

    /// Its length and radius (m).
    fn size(self) -> (f32, f32) {
        match self {
            Self::Brass => (0.021, 0.0052),
            Self::Shell => (0.056, 0.0095),
        }
    }

    /// Its mesh about local z, its open mouth to -z.
    fn mesh(self) -> MeshBuilder {
        let (length, r) = self.size();
        let h = length / 2.0;
        let mut b = MeshBuilder::new();
        let t = Transform3D::IDENTITY;
        // The base's rim, the groove ahead of it, and the wall up to the mouth.
        let base = match self {
            Self::Brass => h,
            Self::Shell => h - 0.014,
        };
        let rim = [
            (h, 0.0),
            (h, r * 0.92),
            (h - 0.0012, r),
            (h - 0.0022, r),
            (h - 0.0028, r * 0.84),
            (h - 0.0040, r * 0.96),
        ];
        b.lathe(&rim, 12, t, look::BRASS);
        b.lathe(
            &[(h - 0.0040, r * 0.96), (base.min(h - 0.0041), r * 0.96)],
            12,
            t,
            look::BRASS,
        );
        let wall = match self {
            Self::Brass => look::BRASS,
            Self::Shell => look::SHELL,
        };
        b.lathe(
            &[
                (base.min(h - 0.0040), r * 0.95),
                (-h, r * 0.92),
                (-h, r * 0.78),
            ],
            12,
            t,
            wall,
        );
        b.lathe(
            &[
                (-h, r * 0.78),
                (-h + length * 0.5, r * 0.7),
                (-h + length * 0.5, 0.0),
            ],
            10,
            t,
            look::BORE,
        );
        b
    }
}

/// Where a gun of `kind` throws its cases from, in the prop's local frame.
fn port(kind: GunKind, s: &GunStats) -> Vector3 {
    let muzzle = local(s.muzzle, s.grip);
    let hand = local(game_core::fixed::Vec3::ZERO, s.grip);
    match kind {
        GunKind::Pistol => Vector3::new(0.010, muzzle.y + 0.008, -0.012),
        GunKind::Smg => Vector3::new(0.026, muzzle.y - 0.004, (hand.z + muzzle.z) / 2.0 + 0.02),
        GunKind::Shotgun => Vector3::new(0.013, muzzle.y + 0.016, crate::shotgun::BREECH),
    }
}

/// One case in flight or at rest.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Case {
    at: Vector3,
    velocity: Vector3,
    /// How it was turned when it left, then turned about `axis` by `angle`.
    basis: Basis,
    axis: Vector3,
    angle: f32,
    /// Radians a second.
    spin: f32,
    flying: bool,
}

impl Case {
    /// The `n`th case, thrown from `gun` (a prop's transform) at `port`: out to its right, up and a
    /// little back, each a bit different but the same every time.
    fn thrown(gun: &Transform3D, port: Vector3, n: usize) -> Self {
        let vary = |seed: u32| noise(n, 3, 300 + seed) * 2.0 - 1.0;
        let way = Vector3::new(
            1.55 + 0.30 * vary(0),
            1.75 + 0.30 * vary(1),
            0.45 + 0.25 * vary(2),
        );
        let axis = Vector3::new(0.35 * vary(3), 1.0, 0.5 + 0.3 * vary(4));
        Self {
            at: *gun * port,
            velocity: gun.basis * way,
            basis: gun.basis,
            axis: (gun.basis * axis).normalized_or_zero(),
            angle: 0.0,
            spin: 24.0 + 8.0 * vary(5),
            flying: true,
        }
    }

    /// Flies on for `dt` seconds among `boxes` (their corners), `radius` thick.
    fn fly(&mut self, dt: f32, boxes: &[(Vector3, Vector3)], radius: f32) {
        let mut left = dt;
        while self.flying && left > 0.0 {
            let step = left.min(STEP);
            left -= STEP;
            let from = self.at;
            self.velocity.y -= GRAVITY * step;
            self.at += self.velocity * step;
            self.angle += self.spin * step;
            for &(min, max) in boxes {
                self.bounce(
                    from,
                    min - Vector3::splat(radius),
                    max + Vector3::splat(radius),
                );
            }
        }
    }

    /// Puts it back on the side of the box `min` to `max` it came in by since `from`, if it is in
    /// it, and turns its speed back. One that started inside (a gun pushed into a wall) goes on.
    fn bounce(&mut self, from: Vector3, min: Vector3, max: Vector3) {
        let (p, inside) = (self.at.to_array(), |p: [f32; 3]| {
            (0..3).all(|i| p[i] > min.to_array()[i] && p[i] < max.to_array()[i])
        });
        if !inside(p) {
            return;
        }
        let (from, min, max) = (from.to_array(), min.to_array(), max.to_array());
        let Some(i) = (0..3).find(|&i| from[i] <= min[i] || from[i] >= max[i]) else {
            return;
        };
        let mut at = p;
        let mut velocity = self.velocity.to_array().map(|v| v * FRICTION);
        at[i] = if from[i] <= min[i] { min[i] } else { max[i] };
        velocity[i] = -self.velocity.to_array()[i] * RESTITUTION;
        self.at = Vector3::from_array(at);
        self.velocity = Vector3::from_array(velocity);
        self.spin *= -0.7;
        if i == 1 && from[1] >= max[1] && velocity[1] < REST_SPEED {
            self.lie();
        }
    }

    /// Comes to rest on its side, pointing the way it was.
    fn lie(&mut self) {
        let along = self.turned().col_c();
        let flat = Vector3::new(along.x, 0.0, along.z);
        let z = if flat.length_squared() > 1e-4 {
            flat.normalized()
        } else {
            Vector3::BACK
        };
        *self = Self {
            at: self.at,
            basis: Basis::from_cols(Vector3::UP.cross(z), Vector3::UP, z),
            ..Self::default()
        };
    }

    fn turned(&self) -> Basis {
        if self.axis == Vector3::ZERO {
            self.basis
        } else {
            Basis::from_axis_angle(self.axis, self.angle) * self.basis
        }
    }
}

/// One kind's cases and their drawing.
#[derive(Debug)]
struct Field {
    multimesh: Gd<MultiMesh>,
    buffer: PackedFloat32Array,
    cases: [Case; POOL],
    /// How many slots have been used, and the next one: a full pool gives up its oldest.
    used: usize,
    next: usize,
    radius: f32,
    changed: bool,
}

impl Field {
    fn new(
        kind: Kind,
        bounds: Aabb,
        parent: &mut Gd<Node3D>,
        material: &Gd<ShaderMaterial>,
    ) -> Self {
        let mut multimesh = MultiMesh::new_gd();
        multimesh.set_transform_format(TransformFormat::TRANSFORM_3D);
        multimesh.set_mesh(&kind.mesh().commit());
        multimesh.set_instance_count(i32::try_from(POOL).unwrap_or(i32::MAX));
        multimesh.set_custom_aabb(bounds);
        multimesh.set_visible_instance_count(0);
        let mut buffer = PackedFloat32Array::new();
        buffer.resize(POOL * FLOATS);
        let mut node = MultiMeshInstance3D::new_alloc();
        node.set_name(&format!("{kind:?}"));
        node.set_multimesh(&multimesh);
        node.set_material_override(material);
        node.set_cast_shadows_setting(
            godot::classes::geometry_instance_3d::ShadowCastingSetting::OFF,
        );
        parent.add_child(&node);
        Self {
            multimesh,
            buffer,
            cases: [Case::default(); POOL],
            used: 0,
            next: 0,
            radius: kind.size().1,
            changed: false,
        }
    }

    fn add(&mut self, case: Case) {
        self.cases[self.next] = case;
        self.next = (self.next + 1) % POOL;
        if self.used < POOL {
            self.used += 1;
            self.show(self.used);
        }
        self.changed = true;
    }

    fn show(&mut self, count: usize) {
        self.multimesh
            .set_visible_instance_count(i32::try_from(count).unwrap_or(i32::MAX));
    }

    fn tick(&mut self, dt: f32, boxes: &[(Vector3, Vector3)]) {
        if dt > 0.0 {
            for case in self.cases[..self.used].iter_mut().filter(|c| c.flying) {
                case.fly(dt, boxes, self.radius);
                self.changed = true;
            }
        }
        if !std::mem::take(&mut self.changed) {
            return;
        }
        let (out, _) = self.buffer.as_mut_slice().as_chunks_mut::<FLOATS>();
        for (out, case) in out.iter_mut().zip(&self.cases[..self.used]) {
            write(out, &Transform3D::new(case.turned(), case.at));
        }
        self.multimesh.set_buffer(&self.buffer);
    }

    fn clear(&mut self) {
        (self.used, self.next, self.changed) = (0, 0, false);
        self.show(0);
    }
}

/// `t` as an instance's floats.
fn write(out: &mut [f32], t: &Transform3D) {
    let (x, y, z, o) = (t.basis.col_a(), t.basis.col_b(), t.basis.col_c(), t.origin);
    out.copy_from_slice(&[x.x, y.x, z.x, o.x, x.y, y.y, z.y, o.y, x.z, y.z, z.z, o.z]);
}

/// Every case, and what they bounce off.
#[derive(Debug)]
pub(crate) struct Casings {
    /// By [`Kind`].
    fields: [Field; 2],
    boxes: Vec<(Vector3, Vector3)>,
    thrown: usize,
    /// The effects time they have flown to (µs).
    flown_us: i64,
}

impl Casings {
    /// Empty pools under `parent`, for a level of `boxes` (their corners, m) within `bounds`.
    pub(crate) fn new(
        boxes: Vec<(Vector3, Vector3)>,
        bounds: Aabb,
        parent: &mut Gd<Node3D>,
        material: &Gd<ShaderMaterial>,
    ) -> Self {
        Self {
            fields: Kind::ALL.map(|kind| Field::new(kind, bounds, parent, material)),
            boxes,
            thrown: 0,
            flown_us: 0,
        }
    }

    /// A round was fired from a gun of `kind`, drawn at `gun`.
    pub(crate) fn throw(&mut self, kind: GunKind, stats: &GunStats, gun: &Transform3D) {
        let case = Case::thrown(gun, port(kind, stats), self.thrown);
        self.thrown += 1;
        self.fields[Kind::of(kind) as usize].add(case);
    }

    /// Flies every case on to effects time `fx_us`.
    pub(crate) fn tick(&mut self, fx_us: i64) {
        #[allow(clippy::cast_precision_loss)] // A frame's µs.
        let dt = (fx_us - self.flown_us).clamp(0, 100_000) as f32 / 1e6;
        self.flown_us = fx_us;
        for field in &mut self.fields {
            field.tick(dt, &self.boxes);
        }
    }

    /// Takes every case away (a restart).
    pub(crate) fn clear(&mut self) {
        self.thrown = 0;
        for field in &mut self.fields {
            field.clear();
        }
    }

    /// One of each kind shown at `at` (warming), or none.
    pub(crate) fn warm(&mut self, at: Option<Transform3D>) {
        for field in &mut self.fields {
            field.clear();
            if let Some(t) = at {
                write(&mut field.buffer.as_mut_slice()[..FLOATS], &t);
                field.multimesh.set_buffer(&field.buffer);
                field.show(1);
            }
        }
    }

    /// Where each case is and whether it still flies. Allocates: for tests.
    pub(crate) fn list(&self) -> Vec<(Vector3, bool)> {
        self.fields
            .iter()
            .flat_map(|f| f.cases[..f.used].iter().map(|c| (c.at, c.flying)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RADIUS: f32 = 0.005;

    fn floor() -> (Vector3, Vector3) {
        (Vector3::new(-5.0, -0.1, -5.0), Vector3::new(5.0, 0.0, 5.0))
    }

    fn thrown(n: usize) -> Case {
        let gun = Transform3D::new(Basis::IDENTITY, Vector3::new(0.0, 1.3, 0.0));
        Case::thrown(&gun, Vector3::ZERO, n)
    }

    #[test]
    fn a_case_flies_out_to_the_right_and_up() {
        for n in 0..50 {
            let mut case = thrown(n);
            let from = case.at;
            case.fly(0.05, &[floor()], RADIUS);
            assert!(case.at.x > from.x + 0.04 && case.at.y > from.y, "{n}");
        }
    }

    #[test]
    fn it_bounces_and_comes_to_rest_on_its_side_on_the_floor() {
        for n in 0..50 {
            let mut case = thrown(n);
            let (mut falling, mut bounces) = (false, 0);
            for _ in 0..500 {
                case.fly(0.01, &[floor()], RADIUS);
                assert!(case.at.y >= RADIUS - 1e-5, "never through the floor");
                if falling && case.velocity.y > 0.0 {
                    bounces += 1;
                }
                falling = case.velocity.y < 0.0;
            }
            assert!(!case.flying && bounces >= 1, "{n}: {bounces} bounces");
            assert!((case.at.y - RADIUS).abs() < 1e-4);
            assert!(case.turned().col_c().y.abs() < 1e-5, "on its side");
        }
    }

    #[test]
    fn it_bounces_back_off_a_wall() {
        let wall = (Vector3::new(0.2, 0.0, -5.0), Vector3::new(0.4, 3.0, 5.0));
        let mut case = thrown(0);
        for _ in 0..500 {
            case.fly(0.01, &[floor(), wall], RADIUS);
            assert!(case.at.x <= 0.2 - RADIUS + 1e-5);
        }
        assert!(!case.flying);
    }

    #[test]
    fn frozen_time_leaves_it_where_it_is() {
        let mut case = thrown(0);
        case.fly(0.05, &[floor()], RADIUS);
        let before = case;
        case.fly(0.0, &[floor()], RADIUS);
        assert_eq!(case, before);
    }
}
