//! The kill's burst (docs/plan.md *Feel and polish*: the enemy breaks into precomputed fragments
//! animated by a shader that reads world time, so it plays in slow motion for free and costs no
//! physics): the automaton flies apart into cogs, springs, enamel panels and its clock face.
//!
//! - **Pieces**, made once at load: [`PIECES`] of them, placed through the body's hit volumes by
//!   `game_core::burst::layout`, in one `ArrayMesh` surface whose vertices carry their piece's
//!   data: `CUSTOM0` = (direction, spin rate), `CUSTOM1` = (centre, piece number).
//! - **A pool of [`BURSTS`] instances**, one per enemy the core allows in a level, so every enemy
//!   can be bursting at once (the stress level); one draw each, unshaded, opaque, each with its
//!   own `ShaderMaterial`. A kill takes the free one (or the oldest) and sets its transform (the
//!   enemy's feet and facing at death) and three uniforms: `kill_time` (effects time, s), `push`
//!   (the hit's velocity times [`Feel::burst_push`], m/s, in the body's frame) and `hit` (where it
//!   was hit, body frame). Its culling box is worked out from the same push
//!   (`game_core::burst::bounds`), so it holds every piece wherever it flies.
//! - **The vertex shader** moves each piece from where it was: out along its direction at the
//!   burst speed plus the push (more for pieces near the hit), spinning about an axis across its
//!   direction, falling with gravity, never below the floor, and shrinking away over the last part
//!   of its lifetime, all as a function of `fx_time - kill_time`. `fx_time` is a global shader
//!   uniform (project.godot `[shader_globals]`), the bridge's effects time: world time while the
//!   level plays, so the burst slows with the world; once the world freezes (won or dead) it runs
//!   on at [`Feel::frozen_rate`] of real time, so the last kill's burst still plays out.
//! - Per tick only the bursting instances are checked; one past its lifetime is hidden. A
//!   restart hides them all. Nothing is made after load.

use game_core::burst::{
    bounds, layout, Body, Flight, Piece, PieceKind, FLOOR, NEAR_HIT, PUSH_EVERYWHERE, PUSH_NEAR,
};
use game_core::enemy::{EnemyTunables, MAX_ENEMIES};
use game_core::fixed::DIR_ONE;
use game_core::world::{Kill, World};
use godot::classes::{ArrayMesh, MeshInstance3D, Node3D, Shader, ShaderMaterial};
use godot::prelude::*;

use crate::convert::{axis_basis, metres, unit};
use crate::enemy_views::clock_face;
use crate::look;
use crate::mesh::MeshBuilder;
use crate::presentation::Feel;

/// Pieces an enemy bursts into.
pub(crate) const PIECES: usize = 32;
/// The most bursts drawn at once: one per enemy slot.
pub(crate) const BURSTS: usize = MAX_ENEMIES;
/// The global shader uniform with the effects time (s), declared in project.godot.
pub(crate) const FX_TIME: &str = "fx_time";

const SHADER: &str = r"
// The effects time (s): world time in play (native/godot/src/burst.rs).
global uniform float fx_time;
// When this burst started (effects time, s); far in the future while unused.
uniform float kill_time = 1.0e9;
// The hit's push (m/s) and where it hit (m), in the body's frame.
uniform vec3 push = vec3(0.0);
uniform vec3 hit = vec3(0.0, 1.2, 0.0);
uniform float speed = 1.4;
uniform float spin = 7.0;
uniform float gravity = 6.0;
uniform float lifetime = 2.0;

varying mediump vec3 world_normal;
varying vec3 to_eye;
varying mediump vec4 lamp;

void vertex() {
	float t = clamp(fx_time - kill_time, 0.0, lifetime);
	vec3 dir = CUSTOM0.xyz;
	vec3 centre = CUSTOM1.xyz;
	vec3 axis = normalize(cross(dir, vec3(0.31, 0.95, 0.12)) + vec3(0.0001));
	float a = spin * CUSTOM0.w * t;
	float near = 1.0 - clamp(distance(centre, hit) / NEAR_HIT, 0.0, 1.0);
	vec3 velocity = dir * speed + push * (PUSH_EVERYWHERE + PUSH_NEAR * near);
	vec3 at = centre + velocity * t;
	at.y = max(at.y - 0.5 * gravity * t * t, FLOOR);
	float size = 1.0 - smoothstep(lifetime * 0.55, lifetime, t);
	VERTEX = at + turn(VERTEX - centre, axis, a) * size;
	vec3 n = turn(NORMAL, axis, a);
	world_normal = mat3(MODEL_MATRIX) * n;
	vec3 world = (MODEL_MATRIX * vec4(VERTEX, 1.0)).xyz;
	to_eye = CAMERA_POSITION_WORLD - world;
	lamp = lamps(world);
}

void fragment() {
	ALBEDO = finish(COLOR, normalize(world_normal), normalize(to_eye), lamp);
}
";

/// The pooled bursts.
#[derive(Debug)]
pub(crate) struct Bursts {
    nodes: Vec<Gd<MeshInstance3D>>,
    materials: Vec<Gd<ShaderMaterial>>,
    /// Effects time (µs) each started, while it is shown.
    started: [Option<i64>; BURSTS],
    /// The enemy each shows.
    enemy: [usize; BURSTS],
    /// What each flies by, for the culling box (worked out at each kill from its push).
    pieces: Vec<Piece>,
    flight: Flight,
    lifetime_us: i64,
    push: f32,
    names: Names,
    /// Bursts started so far.
    pub(crate) started_total: u64,
}

#[derive(Debug)]
struct Names {
    kill_time: StringName,
    push: StringName,
    hit: StringName,
}

/// The pieces of an enemy's body.
fn pieces(t: &EnemyTunables) -> Vec<Piece> {
    #[allow(clippy::cast_precision_loss)] // Millimetres of a body.
    let m = |mm: i32| mm as f32 / 1_000.0;
    let body = Body {
        torso_bottom: m(t.torso_bottom_mm),
        torso_top: m(t.torso_top_mm),
        torso_radius: m(t.torso_radius_mm),
        head_height: m(t.head_height_mm),
        head_radius: m(t.head_radius_mm),
    };
    layout(&body, PIECES)
}

/// The pieces' mesh, every vertex carrying its piece's data.
fn pieces_mesh(pieces: &[Piece]) -> Gd<ArrayMesh> {
    let mut b = MeshBuilder::new();
    for (i, p) in pieces.iter().enumerate() {
        let vector = |v: [f32; 3]| Vector3::new(v[0], v[1], v[2]);
        let (at, direction) = (vector(p.at), vector(p.direction));
        #[allow(clippy::cast_precision_loss)] // Under PIECES.
        let number = i as f32;
        b.set_custom((direction, p.spin), (at, number));
        // Each lies its own way; a panel and the face start as they were on the body.
        let tumbled = Basis::from_euler(EulerOrder::YXZ, Vector3::new(number, number * 1.7, 0.0));
        match p.kind {
            PieceKind::Cog => b.gear(
                p.size,
                0.02,
                7,
                Transform3D::new(tumbled, at),
                (look::BRASS, look::BRASS_DARK),
            ),
            PieceKind::Spring => b.coil(
                p.size * 0.35,
                p.size * 2.0,
                4,
                0.012,
                Transform3D::new(tumbled, at),
                look::SPRING,
            ),
            PieceKind::Panel => {
                let flat = Vector3::new(at.x, 0.0, at.z);
                b.plate(
                    flat.length(),
                    flat.z.atan2(flat.x),
                    0.42,
                    (at.y - p.size, at.y + p.size),
                    Transform3D::IDENTITY,
                    look::ENAMEL,
                );
            }
            PieceKind::Dial => clock_face(&mut b, at, p.size, false),
        }
    }
    b.commit_custom()
}

impl Bursts {
    pub(crate) fn new(world: &World, parent: &mut Gd<Node3D>, feel: &Feel) -> Self {
        let pieces = pieces(&world.tunables().enemies);
        let mesh = pieces_mesh(&pieces);
        let mut shader = Shader::new_gd();
        shader.set_code(&format!(
            "shader_type spatial;\nrender_mode unshaded, cull_disabled;\n\
             const float NEAR_HIT = {NEAR_HIT:?};\nconst float PUSH_EVERYWHERE = {PUSH_EVERYWHERE:?};\n\
             const float PUSH_NEAR = {PUSH_NEAR:?};\nconst float FLOOR = {FLOOR:?};\n{}{SHADER}",
            look::light()
        ));
        let mut nodes = Vec::with_capacity(BURSTS);
        let mut materials = Vec::with_capacity(BURSTS);
        for i in 0..BURSTS {
            let mut material = ShaderMaterial::new_gd();
            material.set_shader(&shader);
            for (name, value) in [
                ("speed", feel.burst_speed),
                ("spin", feel.burst_spin),
                ("gravity", feel.burst_gravity),
                ("lifetime", feel.burst_lifetime),
            ] {
                material.set_shader_parameter(name, &value.to_variant());
            }
            let mut node = MeshInstance3D::new_alloc();
            node.set_name(&format!("Burst{i}"));
            node.set_mesh(&mesh);
            node.set_material_override(&material);
            node.set_cast_shadows_setting(
                godot::classes::geometry_instance_3d::ShadowCastingSetting::OFF,
            );
            node.set_visible(false);
            parent.add_child(&node);
            nodes.push(node);
            materials.push(material);
        }
        #[allow(clippy::cast_possible_truncation)] // Seconds to µs.
        let lifetime_us = (f64::from(feel.burst_lifetime.max(0.0)) * 1e6) as i64;
        Self {
            nodes,
            materials,
            started: [None; BURSTS],
            enemy: [0; BURSTS],
            pieces,
            flight: Flight {
                speed: feel.burst_speed,
                gravity: feel.burst_gravity,
                lifetime: feel.burst_lifetime,
            },
            lifetime_us,
            push: feel.burst_push,
            names: Names {
                kill_time: StringName::from("kill_time"),
                push: StringName::from("push"),
                hit: StringName::from("hit"),
            },
            started_total: 0,
        }
    }

    /// Starts a burst for `kill` at effects time `fx_us`: the free instance, or the oldest.
    pub(crate) fn start(&mut self, kill: &Kill, fx_us: i64) {
        let i = (0..BURSTS)
            .find(|&i| self.started[i].is_none())
            .or_else(|| (0..BURSTS).min_by_key(|&i| self.started[i].unwrap_or(i64::MAX)))
            .unwrap_or(0);
        let facing = if kill.facing == game_core::fixed::Vec3::ZERO {
            game_core::fixed::Vec3::new(0, 0, DIR_ONE)
        } else {
            kill.facing
        };
        let body = Transform3D::new(axis_basis(unit(facing)), metres(kill.pos));
        let inverse = body.basis.transposed();
        let push = inverse * metres(kill.impulse) * self.push;
        let hit = body.affine_inverse() * metres(kill.at);
        let m = &mut self.materials[i];
        m.set_shader_parameter(&self.names.kill_time, &fx_seconds(fx_us).to_variant());
        m.set_shader_parameter(&self.names.push, &push.to_variant());
        m.set_shader_parameter(&self.names.hit, &hit.to_variant());
        let node = &mut self.nodes[i];
        node.set_transform(body);
        let (lo, hi) = bounds(&self.pieces, &self.flight, [push.x, push.y, push.z]);
        let (lo, hi) = (Vector3::from_array(lo), Vector3::from_array(hi));
        node.set_custom_aabb(Aabb::new(lo, hi - lo));
        if self.started[i].is_none() {
            node.set_visible(true);
        }
        self.started[i] = Some(fx_us);
        self.enemy[i] = kill.enemy;
        self.started_total += 1;
    }

    /// Hides each burst past its lifetime at effects time `fx_us`.
    pub(crate) fn tick(&mut self, fx_us: i64) {
        for i in 0..BURSTS {
            if self.started[i].is_some_and(|at| fx_us - at >= self.lifetime_us) {
                self.started[i] = None;
                self.nodes[i].set_visible(false);
            }
        }
    }

    /// Hides every burst (a restart).
    pub(crate) fn clear(&mut self) {
        for i in 0..BURSTS {
            if self.started[i].take().is_some() {
                self.nodes[i].set_visible(false);
            }
        }
    }

    /// Every instance shown at `at` mid-burst (warming the shader with the mesh), or hidden.
    pub(crate) fn warm(&mut self, at: Option<Transform3D>, fx_us: i64) {
        for i in 0..BURSTS {
            if let Some(t) = at {
                self.nodes[i].set_transform(t);
                self.materials[i].set_shader_parameter(
                    &self.names.kill_time,
                    &(fx_seconds(fx_us) - 0.2).to_variant(),
                );
            }
            self.nodes[i].set_visible(at.is_some());
            self.started[i] = None;
        }
    }

    /// How many are shown.
    pub(crate) fn shown(&self) -> usize {
        self.nodes.iter().filter(|n| n.is_visible()).count()
    }

    /// Instance `i`: {shown, enemy, kill_time (s), push, hit, position, culling (its box, in
    /// the body's frame), facing, started_usec, lifetime_usec}. Allocates:
    /// for tests.
    pub(crate) fn info(&self, i: usize) -> VarDictionary {
        let (Some(node), Some(m)) = (self.nodes.get(i), self.materials.get(i)) else {
            return VarDictionary::new();
        };
        vdict! {
            "shown" => node.is_visible(),
            "enemy" => i64::try_from(self.enemy[i]).unwrap_or(-1),
            "kill_time" => &m.get_shader_parameter(&self.names.kill_time),
            "push" => &m.get_shader_parameter(&self.names.push),
            "hit" => &m.get_shader_parameter(&self.names.hit),
            "position" => node.get_position(),
            "culling" => node.get_custom_aabb(),
            "facing" => -node.get_transform().basis.col_c(),
            "started_usec" => self.started[i].unwrap_or(-1),
            "lifetime_usec" => self.lifetime_us,
        }
    }
}

/// Effects time (µs) as the shader's seconds.
pub(crate) fn fx_seconds(us: i64) -> f32 {
    #[allow(clippy::cast_precision_loss)] // A run of minutes: well within f32's precision.
    let s = us as f32 / 1e6;
    s
}
