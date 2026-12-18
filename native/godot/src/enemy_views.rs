//! `EnemyView`s: one wind-up automaton per enemy slot, made at load, shown while the enemy is in
//! the level and alive, posed from the core's state each tick (docs/plan.md *Content*: they tell
//! you before they fire: raise the arm, a brief glint).
//!
//! - **The body** (one mesh, aged brass): piston legs, a barrel torso the size of the torso's hit
//!   capsule with teal enamel panels round it, a brass ball of a head the size of the head's hit
//!   sphere with a clock face on its front, and the left arm hanging. A winding key on its back and
//!   the clock's hands turn in the shader on effects time (`look::clockwork`), so they nearly stop
//!   when time does; that costs no call. Moved by transform when the enemy moves or turns. Only the
//!   torso and head can be hit, as the core defines them; the legs, arms and key are outside them.
//! - **The right arm** (a child node, pivoting at the shoulder): it hangs at rest; while
//!   **Aiming** it comes up over the first [`Feel::arm_raise_part`] of the telegraph until it points
//!   at the core's muzzle (the shoulder plus `arm_mm` ahead, where its bullets start); while
//!   **Firing** it stays up and drops over the second half of the recovery; a brawler **winding
//!   up** pulls it back behind the shoulder over the windup. The carried gun is drawn in its hand
//!   (`prop_views.rs` asks [`ArmRig::hold`]).
//! - **The telegraph's lights** (two child nodes, unshaded, shown only while Aiming): an amber disc
//!   that fills the clock face from its middle to its rim over the telegraph, full as it fires; and
//!   a glint just past the gun's own muzzle (the core's weapon data, for any gun) growing from [`Feel::glint_start_m`] to [`Feel::glint_end_m`].
//!
//! - **Its shadow** (a child node): a soft dark disc on the floor, so it stands on it. It moves
//!   with the body, at no call of its own.
//!
//! The pose is a function of the core's state and the time in it in **world time**
//! ([`ArmRig::pose`]), so it slows with the world. The arm and lights are set only when the pose
//! changes (every tick while aiming, firing or winding up; never for one walking). No GDScript.

use game_core::enemy::{Enemy, EnemyState, EnemyTunables};
use game_core::weapon::GunStats;
use game_core::world::World;
use godot::classes::{
    ArrayMesh, Material, MeshInstance3D, Node3D, ShaderMaterial, StandardMaterial3D,
};
use godot::prelude::*;

use crate::convert::{axis_basis, metres, unit};
use crate::look;
use crate::mesh::MeshBuilder;
use crate::presentation::Feel;

/// The arms' radius (m).
const ARM_RADIUS: f32 = 0.045;
/// The clock face's plane ahead of the head's centre, as a part of its radius, and the radius that
/// leaves the face on the sphere.
const FACE_AHEAD: f32 = 0.66;
const FACE_RADIUS: f32 = 0.82;
/// The amber light's size on the clock face as the telegraph starts, as a part of the face.
const LIGHT_START: f32 = 0.25;
/// The glint sits this far (m) past the end of the gun's barrel, on its line.
const GLINT_PAST: f32 = 0.02;
/// The shadow's radius (m), how dark its middle is, and how far over the floor it lies (m).
const SHADOW_RADIUS: f32 = 0.42;
const SHADOW_DARK: f32 = 0.72;
const SHADOW_UP: f32 = 0.008;
/// How fast the key and the clock's minute hand turn (rad a second of world time).
const KEY_RATE: f32 = 2.6;
const HAND_RATE: f32 = 1.5;

fn m(mm: i32) -> f32 {
    #[allow(clippy::cast_precision_loss)] // Millimetres of a body.
    let f = mm as f32 / 1_000.0;
    f
}

/// Where the gun arm is and how it moves, in the body's frame (feet at the origin, facing -z),
/// from the enemies' tunables, made at load.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ArmRig {
    /// The right shoulder (the arm's pivot).
    root: Vector3,
    /// The arm's length: from the shoulder to the core's muzzle.
    length: f32,
    /// Its direction hanging, aiming (at the muzzle) and pulled back for a punch.
    rest: Vector3,
    aim: Vector3,
    back: Vector3,
    raise_part: f32,
}

/// An arm's pose: its direction in the body's frame, and the telegraph's progress (0 to 1)
/// while aiming.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pose {
    pub(crate) arm: Vector3,
    pub(crate) glint: Option<f32>,
}

impl ArmRig {
    pub(crate) fn new(t: &EnemyTunables, feel: &Feel) -> Self {
        let root = Vector3::new(m(t.torso_radius_mm) + 0.02, m(t.shoulder_mm), 0.0);
        let muzzle = Vector3::new(0.0, m(t.shoulder_mm), -m(t.arm_mm));
        let reach = muzzle - root;
        Self {
            root,
            length: reach.length(),
            rest: Vector3::new(0.1, -1.0, -0.15).normalized(),
            aim: reach.normalized_or_zero(),
            back: Vector3::new(0.25, -0.35, 1.0).normalized(),
            raise_part: feel.arm_raise_part.clamp(0.01, 1.0),
        }
    }

    /// Enemy `e`'s arm at world time `now_us` (see the module docs).
    pub(crate) fn pose(&self, e: &Enemy, now_us: i64, t: &EnemyTunables) -> Pose {
        let part = |start: i64, length: u32| {
            #[allow(clippy::cast_precision_loss)] // Within a second or two of world time.
            let p = (now_us - start) as f32 / length.max(1) as f32;
            p.clamp(0.0, 1.0)
        };
        match e.state {
            EnemyState::Aiming { fire_at_us } => {
                let p = part(fire_at_us - i64::from(t.telegraph_us), t.telegraph_us);
                let r = smoothstep(0.0, self.raise_part, p);
                Pose {
                    arm: nlerp(self.rest, self.aim, r),
                    glint: Some(p),
                }
            }
            EnemyState::Firing { until_us } => {
                let q = part(until_us - i64::from(t.recover_us), t.recover_us);
                Pose {
                    arm: nlerp(self.aim, self.rest, smoothstep(0.5, 1.0, q)),
                    glint: None,
                }
            }
            EnemyState::WindingUp { strike_at_us } => {
                let p = part(strike_at_us - i64::from(t.windup_us), t.windup_us);
                Pose {
                    arm: nlerp(self.rest, self.back, smoothstep(0.0, 1.0, p)),
                    glint: None,
                }
            }
            _ => Pose {
                arm: self.rest,
                glint: None,
            },
        }
    }

    /// The arm's node transform (in the body's frame) for `pose`.
    fn arm_transform(&self, pose: &Pose) -> Transform3D {
        Transform3D::new(axis_basis(pose.arm), self.root)
    }

    /// The arm's tip (the hand) in the body's frame.
    fn tip(&self, pose: &Pose) -> Vector3 {
        self.root + pose.arm * self.length
    }

    /// Which way a gun in the hand points, in the body's frame: along the hanging arm, turning to
    /// straight ahead (where the enemy faces, and shoots) as the arm comes level.
    fn barrel(pose: &Pose) -> Vector3 {
        nlerp(
            pose.arm,
            Vector3::FORWARD,
            (1.0 + pose.arm.y).clamp(0.0, 1.0),
        )
    }

    /// A carried gun's transform in the body's frame: its centre in the hand, its -z along
    /// [`ArmRig::barrel`].
    fn held(&self, pose: &Pose) -> Transform3D {
        Transform3D::new(axis_basis(Self::barrel(pose)), self.tip(pose))
    }

    /// Where the glint goes for a gun of `stats`, in the body's frame: just past the gun's own
    /// muzzle, on its barrel's line.
    fn glint_at(&self, pose: &Pose, stats: &GunStats) -> Vector3 {
        let muzzle = crate::prop_views::local(stats.muzzle, stats.grip);
        self.held(pose) * (muzzle + Vector3::FORWARD * GLINT_PAST)
    }

    /// Where enemy `e`'s carried gun is drawn at world time `now_us`: in its hand, pointing as
    /// [`ArmRig::barrel`] says (at the core's muzzle, along its facing, once the arm is up).
    pub(crate) fn hold(&self, e: &Enemy, now_us: i64, t: &EnemyTunables) -> Transform3D {
        enemy_transform(e) * self.held(&self.pose(e, now_us, t))
    }
}

fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// From `a` to `b` (unit vectors less than 180° apart) by `t`, normalized.
fn nlerp(a: Vector3, b: Vector3, t: f32) -> Vector3 {
    a.lerp(b, t).normalized_or_zero()
}

/// A clock face of `radius` at `at`, facing -z: a brass rim, an ivory dial, quarter marks and two
/// hands, `turning` on effects time or still (a burst's piece keeps its own data).
pub(crate) fn clock_face(b: &mut MeshBuilder, at: Vector3, radius: f32, turning: bool) {
    let place = |z: f32| Transform3D::new(Basis::IDENTITY, at + Vector3::new(0.0, 0.0, -z));
    b.tube(
        (0.03, 0.0),
        (radius, radius),
        24,
        place(0.0),
        look::BRASS_DARK,
    );
    b.disc(radius * 0.88, 24, place(0.002), look::DIAL);
    let hand = |b: &mut MeshBuilder, turn: f32, from: f32, to: f32, width: f32| {
        let about = Basis::from_axis_angle(Vector3::BACK, turn);
        b.cuboid(
            Vector3::new(-width / 2.0, from * radius, -0.012),
            Vector3::new(width / 2.0, to * radius, -0.007),
            Transform3D::new(about, at),
            look::DIAL_HAND,
        );
    };
    for quarter in 0_u8..4 {
        let turn = std::f32::consts::FRAC_PI_2 * f32::from(quarter);
        hand(b, turn, 0.62, 0.84, 0.014);
    }
    if turning {
        b.spin(at, Vector3::BACK, HAND_RATE);
    }
    hand(b, 0.5, -0.1, 0.72, 0.014);
    if turning {
        b.spin(at, Vector3::BACK, HAND_RATE / 12.0);
    }
    hand(b, -1.2, -0.1, 0.48, 0.02);
    if turning {
        b.spin(Vector3::ZERO, Vector3::UP, 0.0);
    }
}

/// The clock face's centre in the body's frame.
fn face_at(t: &EnemyTunables) -> Vector3 {
    Vector3::new(0.0, m(t.head_height_mm), -FACE_AHEAD * m(t.head_radius_mm))
}

/// The body without its right arm, feet at the origin, facing -z, sized from the tunables.
pub(crate) fn body_mesh(t: &EnemyTunables) -> MeshBuilder {
    let mut b = MeshBuilder::new();
    let (torso_r, head_r) = (m(t.torso_radius_mm), m(t.head_radius_mm));
    let (hip, top) = (m(t.torso_bottom_mm), m(t.torso_top_mm));
    // A tube runs along its local -z: here, up.
    let up = Basis::from_cols(Vector3::RIGHT, Vector3::BACK, Vector3::DOWN);
    for side in [-1.0, 1.0] {
        let x = side * torso_r * 0.52;
        let leg = Transform3D::new(up, Vector3::new(x, 0.0, 0.0));
        b.tube((-0.06, -0.46), (0.05, 0.062), 10, leg, look::BRASS_DARK);
        b.tube((-0.44, -hip), (0.045, 0.07), 10, leg, look::BRASS);
        b.sphere(Vector3::new(x, 0.46, 0.0), 0.066, 6, 10, look::ENAMEL);
        b.block(
            Vector3::new(x, 0.04, -0.04),
            Vector3::new(0.11, 0.08, 0.24),
            Basis::IDENTITY,
            look::BRASS_DARK,
        );
    }
    // The torso: the hit capsule itself, with enamel panels standing just off it.
    b.capsule(
        Vector3::new(0.0, hip, 0.0),
        Vector3::new(0.0, top, 0.0),
        torso_r,
        28,
        look::BRASS,
    );
    let middle = (hip + top) / 2.0;
    // A belt between the panels' rows, and bands over and under them.
    for (y, high) in [(middle, 0.013), (hip - 0.004, 0.008), (top + 0.004, 0.008)] {
        b.tube(
            (-(y - high), -(y + high)),
            (torso_r + 0.006, torso_r + 0.006),
            28,
            Transform3D::new(up, Vector3::ZERO),
            look::BRASS_DARK,
        );
    }
    // Rivets down the strips between the panels.
    for i in 0_u8..6 {
        let a = std::f32::consts::TAU * f32::from(i) / 6.0;
        let out = Vector3::new(a.cos(), 0.0, a.sin());
        for y in [hip + 0.035, middle - 0.045, middle + 0.045, top - 0.035] {
            b.rivet(out * torso_r + Vector3::UP * y, out, 0.011, look::SPRING);
        }
    }
    for i in 0_u8..6 {
        let angle = std::f32::consts::TAU * (f32::from(i) + 0.5) / 6.0;
        for heights in [(hip + 0.01, middle - 0.02), (middle + 0.02, top - 0.01)] {
            b.plate(
                torso_r + 0.004,
                angle,
                0.4,
                heights,
                Transform3D::IDENTITY,
                look::ENAMEL,
            );
        }
    }
    let head = Vector3::new(0.0, m(t.head_height_mm), 0.0);
    // The neck: rings between the shoulders and the head.
    for i in 0_u8..3 {
        let y = top + torso_r - 0.012 + 0.017 * f32::from(i);
        let r = 0.074 - 0.007 * f32::from(i);
        b.tube(
            (-y, -(y + 0.013)),
            (r, r * 0.94),
            18,
            Transform3D::new(up, Vector3::ZERO),
            if i == 1 {
                look::SPRING
            } else {
                look::BRASS_DARK
            },
        );
    }
    // Flat behind the clock face.
    b.cut_sphere(
        head,
        head_r,
        (0.03 - FACE_AHEAD * head_r).min(0.0),
        look::BRASS,
    );
    clock_face(&mut b, face_at(t), head_r * FACE_RADIUS, true);
    b.shade(|p, n| body_shade(p, n, (hip, top), torso_r));
    // The left arm, hanging (the mirror of the right's rest).
    let rig = ArmRig::new(t, &Feel::default());
    let root = Vector3::new(-rig.root.x, rig.root.y, rig.root.z);
    let rest = Vector3::new(-rig.rest.x, rig.rest.y, rig.rest.z);
    arm(&mut b, rig.length, Transform3D::new(axis_basis(rest), root));
    // The key on its back, turning about its stem.
    let stem = Vector3::new(0.0, middle + 0.08, 0.0);
    b.spin(stem, Vector3::BACK, KEY_RATE);
    let at = |z: f32| Transform3D::new(Basis::IDENTITY, stem + Vector3::new(0.0, 0.0, z));
    b.tube(
        (torso_r + 0.12, torso_r - 0.02),
        (0.018, 0.018),
        8,
        at(0.0),
        look::SPRING,
    );
    b.block(
        stem + Vector3::new(0.0, 0.0, torso_r + 0.1),
        Vector3::new(0.2, 0.05, 0.025),
        Basis::IDENTITY,
        look::SPRING,
    );
    for side in [-0.12, 0.12] {
        let lobe = stem + Vector3::new(side, 0.0, torso_r + 0.1);
        b.tube(
            (0.014, -0.014),
            (0.075, 0.075),
            16,
            Transform3D::new(Basis::IDENTITY, lobe),
            look::SPRING,
        );
    }
    b.spin(Vector3::ZERO, Vector3::UP, 0.0);
    b
}

/// How open a point `p` of the body, facing `n`, is (0 dark to 1): shaded under the torso, round
/// the neck, between the legs and towards the floor. `hips` is the torso's axis, bottom and top.
fn body_shade(p: Vector3, n: Vector3, hips: (f32, f32), torso_r: f32) -> f32 {
    let (hip, top) = hips;
    let crotch = hip - torso_r;
    // The legs: darkest where they meet the torso, and inside.
    let leg = if p.y < hip - 0.02 && p.x.hypot(p.z) < torso_r {
        let under = smoothstep(crotch - 0.22, crotch + 0.06, p.y);
        let inside = (-n.x * p.x.signum()).max(0.0);
        (1.0 - 0.55 * under) * (1.0 - 0.35 * inside)
    } else {
        1.0
    };
    let neck = top + torso_r;
    let collar = 1.0
        - 0.5
            * (1.0 - smoothstep(0.0, 0.06, (p.y - neck).abs()))
            * (1.0 - smoothstep(0.07, 0.13, p.x.hypot(p.z)));
    let floor = 0.6 + 0.4 * smoothstep(0.0, 0.35, p.y);
    let down = 1.0 - 0.3 * (-n.y).max(0.0);
    leg * collar * floor * down
}

/// An arm along local -z from its shoulder (the origin) to its hand at `length`, at `t`: an enamel
/// shoulder, a brass tube each side of the elbow, a dark fist.
fn arm(b: &mut MeshBuilder, length: f32, t: Transform3D) {
    let elbow = length * 0.48;
    b.sphere(t.origin, ARM_RADIUS * 1.6, 6, 12, look::ENAMEL);
    b.tube(
        (0.0, -elbow),
        (ARM_RADIUS, ARM_RADIUS * 0.8),
        10,
        t,
        look::BRASS,
    );
    b.sphere(
        t * Vector3::new(0.0, 0.0, -elbow),
        ARM_RADIUS * 1.15,
        6,
        10,
        look::BRASS_DARK,
    );
    b.tube(
        (-elbow, -length),
        (ARM_RADIUS * 0.8, ARM_RADIUS),
        10,
        t,
        look::BRASS,
    );
    b.sphere(
        t * Vector3::new(0.0, 0.0, -length),
        ARM_RADIUS * 1.1,
        6,
        10,
        look::BRASS_DARK,
    );
}

/// The glint: a bright star of three spikes, 1 m across (scaled to its size).
fn glint_mesh() -> Gd<ArrayMesh> {
    let mut b = MeshBuilder::new();
    b.octahedron(Vector3::ZERO, 0.3, look::GLINT);
    let mut spike = MeshBuilder::new();
    spike.octahedron(Vector3::ZERO, 0.5, look::GLINT);
    let thin = Basis::from_scale(Vector3::new(1.0, 0.12, 0.12));
    for turn in [
        Basis::IDENTITY,
        Basis::from_axis_angle(Vector3::BACK, std::f32::consts::FRAC_PI_2),
        Basis::from_axis_angle(Vector3::UP, std::f32::consts::FRAC_PI_2),
    ] {
        b.append(&spike, Transform3D::new(turn * thin, Vector3::ZERO));
    }
    b.commit()
}

/// The clock face's amber light: a disc of radius 1 facing -z (scaled to its size).
fn face_light_mesh() -> Gd<ArrayMesh> {
    let mut b = MeshBuilder::new();
    b.disc(1.0, 24, Transform3D::IDENTITY, look::AMBER);
    b.commit()
}

/// The shadow: dark in the middle, clear at the rim, facing up.
fn shadow_mesh() -> Gd<ArrayMesh> {
    const SIDES: u8 = 16;
    let mut b = MeshBuilder::new();
    let shade = |part: f32| Color::from_rgba(0.01, 0.005, 0.03, SHADOW_DARK * part);
    let at = |i: u8, r: f32| {
        let a = std::f32::consts::TAU * f32::from(i % SIDES) / f32::from(SIDES);
        Vector3::new(a.cos() * r, SHADOW_UP, a.sin() * r)
    };
    let (middle, rim) = (SHADOW_RADIUS * 0.4, SHADOW_RADIUS);
    for i in 0..SIDES {
        let (a, c) = (at(i, middle), at(i + 1, middle));
        let (d, e) = (at(i, rim), at(i + 1, rim));
        let (dark, half, clear) = (shade(1.0), shade(0.75), shade(0.0));
        b.triangle_colors([Vector3::UP * SHADOW_UP, a, c], [dark, half, half]);
        b.triangle_colors([a, d, e], [half, clear, clear]);
        b.triangle_colors([a, e, c], [half, clear, half]);
    }
    b.commit()
}

/// One view per enemy slot: the body, its gun arm and its telegraph's lights.
#[derive(Debug)]
pub(crate) struct EnemyViews {
    nodes: Vec<Gd<MeshInstance3D>>,
    arms: Vec<Gd<MeshInstance3D>>,
    glints: Vec<Gd<MeshInstance3D>>,
    lights: Vec<Gd<MeshInstance3D>>,
    /// Where a clock face's light goes (the body's frame) and its full radius.
    face: Vector3,
    face_radius: f32,
    shown: Vec<bool>,
    glint_shown: Vec<bool>,
    /// The feet and facing each view last drew, and its pose.
    last: Vec<Option<(game_core::fixed::Vec3, game_core::fixed::Vec3)>>,
    last_pose: Vec<Option<Pose>>,
    rig: ArmRig,
    feel: Feel,
}

impl EnemyViews {
    pub(crate) fn new(
        world: &World,
        parent: &mut Gd<Node3D>,
        material: &Gd<ShaderMaterial>,
        glow: &Gd<StandardMaterial3D>,
        feel: &Feel,
    ) -> Self {
        let t = &world.tunables().enemies;
        let rig = ArmRig::new(t, feel);
        let body = body_mesh(t).commit_custom();
        let mut arm_builder = MeshBuilder::new();
        arm(&mut arm_builder, rig.length, Transform3D::IDENTITY);
        let arm_mesh = arm_builder.commit_custom();
        let glint = glint_mesh();
        let light = face_light_mesh();
        let (shade, shade_material) = (shadow_mesh(), look::shadow().upcast::<Material>());
        let (material, glow) = (
            material.clone().upcast::<Material>(),
            glow.clone().upcast::<Material>(),
        );
        let n = world.enemies().len();
        let (mut nodes, mut arms, mut glints, mut lights) = (
            Vec::with_capacity(n),
            Vec::with_capacity(n),
            Vec::with_capacity(n),
            Vec::with_capacity(n),
        );
        let make = |name: &str, mesh: &Gd<ArrayMesh>, material: &Gd<Material>| {
            let mut node = MeshInstance3D::new_alloc();
            node.set_name(name);
            node.set_mesh(mesh);
            node.set_material_override(material);
            node.set_cast_shadows_setting(
                godot::classes::geometry_instance_3d::ShadowCastingSetting::OFF,
            );
            node
        };
        let rest = Pose {
            arm: rig.rest,
            glint: None,
        };
        for i in 0..n {
            let mut node = make(&format!("Enemy{i}"), &body, &material);
            node.set_visible(false);
            let mut a = make("Arm", &arm_mesh, &material);
            a.set_transform(rig.arm_transform(&rest));
            node.add_child(&a);
            let mut g = make("Glint", &glint, &glow);
            g.set_visible(false);
            node.add_child(&g);
            let mut l = make("FaceLight", &light, &glow);
            l.set_visible(false);
            node.add_child(&l);
            node.add_child(&make("Shadow", &shade, &shade_material));
            parent.add_child(&node);
            nodes.push(node);
            arms.push(a);
            glints.push(g);
            lights.push(l);
        }
        Self {
            nodes,
            arms,
            glints,
            lights,
            // Just ahead of the dial, behind the hands.
            face: face_at(t) + Vector3::new(0.0, 0.0, -0.005),
            face_radius: m(t.head_radius_mm) * FACE_RADIUS * 0.88,
            shown: vec![false; n],
            glint_shown: vec![false; n],
            last: vec![None; n],
            last_pose: vec![None; n],
            rig,
            feel: *feel,
        }
    }

    /// The arm rig, for drawing carried guns in the hand.
    pub(crate) fn rig(&self) -> ArmRig {
        self.rig
    }

    pub(crate) fn sync(&mut self, world: &World) {
        let t = &world.tunables().enemies;
        let now = world.now_us();
        for (i, e) in world.enemies().iter().enumerate() {
            let Some(node) = self.nodes.get_mut(i) else {
                break;
            };
            let show = e.is_active();
            if show && self.last[i] != Some((e.pos, e.facing)) {
                self.last[i] = Some((e.pos, e.facing));
                node.set_transform(enemy_transform(e));
            }
            if self.shown[i] != show {
                self.shown[i] = show;
                node.set_visible(show);
            }
            let pose = show.then(|| self.rig.pose(e, now, t));
            if let Some(p) = pose.filter(|p| self.last_pose[i] != Some(*p)) {
                self.arms[i].set_transform(self.rig.arm_transform(&p));
                if let Some(g) = p.glint {
                    let gun = e.gun.and_then(|g| world.props().get(g)?.kind.gun());
                    let glint_at = gun.map_or_else(
                        || self.rig.tip(&p),
                        |kind| self.rig.glint_at(&p, world.tunables().guns.stats(kind)),
                    );
                    let size = self.feel.glint_start_m
                        + (self.feel.glint_end_m - self.feel.glint_start_m) * g;
                    self.glints[i].set_transform(Transform3D::new(
                        Basis::from_scale(Vector3::splat(size.max(1e-4))),
                        glint_at,
                    ));
                    let fill = self.face_radius * (LIGHT_START + (1.0 - LIGHT_START) * g);
                    self.lights[i].set_transform(Transform3D::new(
                        Basis::from_scale(Vector3::splat(fill)),
                        self.face,
                    ));
                }
            }
            self.last_pose[i] = pose;
            let glint = pose.is_some_and(|p| p.glint.is_some());
            if self.glint_shown[i] != glint {
                self.glint_shown[i] = glint;
                self.glints[i].set_visible(glint);
                self.lights[i].set_visible(glint);
            }
        }
    }

    /// Every view shown at `at` (warming), glint included, or hidden again.
    pub(crate) fn warm(&mut self, at: Option<Transform3D>) {
        for (i, node) in self.nodes.iter_mut().enumerate() {
            if let Some(t) = at {
                node.set_transform(t);
            }
            node.set_visible(at.is_some());
            self.glints[i].set_visible(at.is_some());
            self.lights[i].set_visible(at.is_some());
            self.shown[i] = at.is_some();
            self.glint_shown[i] = at.is_some();
            self.last[i] = None;
            self.last_pose[i] = None;
        }
    }

    /// How many views are shown.
    pub(crate) fn shown_count(&self) -> usize {
        self.shown.iter().filter(|s| **s).count()
    }

    /// Enemy `i`'s view as drawn: {shown, arm_dir (world, unit), glint_shown, glint_size (m),
    /// glint_at (world), light_shown, light_fill (of the clock face, 0 to 1), light_at}. Allocates:
    /// for tests.
    pub(crate) fn info(&self, i: usize) -> VarDictionary {
        let (Some(node), Some(arm), Some(glint), Some(light)) = (
            self.nodes.get(i),
            self.arms.get(i),
            self.glints.get(i),
            self.lights.get(i),
        ) else {
            return VarDictionary::new();
        };
        let body = node.get_transform();
        let arm_dir = (body.basis * -arm.get_transform().basis.col_c()).normalized_or_zero();
        let g = glint.get_transform();
        vdict! {
            "shown" => node.is_visible(),
            "arm_dir" => arm_dir,
            "glint_shown" => glint.is_visible(),
            "glint_size" => g.basis.col_a().length(),
            "glint_at" => body * g.origin,
            "light_shown" => light.is_visible(),
            "light_fill" => light.get_transform().basis.col_a().length() / self.face_radius,
            "light_at" => body * light.get_transform().origin,
        }
    }
}

/// Where enemy `e`'s body is drawn: at its feet, facing its facing.
pub(crate) fn enemy_transform(e: &Enemy) -> Transform3D {
    Transform3D::new(axis_basis(unit(e.facing)), metres(e.pos))
}
