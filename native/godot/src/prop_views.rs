//! `PropView`s: one mesh node per prop slot, made at load and synced from the core's
//! props each tick by transform: resting, held (in the hand's frame, so a gun's barrel is the
//! hand's forward), thrown or falling (the core's spin, for drawing only), carried by an enemy
//! (in its hand, posed with its arm, `enemy_views.rs`; hidden while that enemy hasn't come in). A
//! view's visibility is set only when it changes, and a prop at rest that hasn't moved costs a
//! comparison.
//!
//! The meshes are built of primitives with distinct silhouettes, one per kind, made once and
//! shared: a pistol (slide, sights, angled wooden grip), a shotgun (long double tube, wooden pump
//! and stock), an SMG (boxy body, long magazine ahead of the grip), a corked bottle, an ashtray, a
//! mug of coffee and a bat with a taped handle. A gun's
//! mesh is built from its stats, so its barrel ends at the core's muzzle and its handle sits at
//! the hand: in a prop's local frame (Godot's: x right, y up, -z forward, the origin at the prop's
//! centre) the hand is at `-grip` and the muzzle at `muzzle - grip` (converted from the core's
//! +z-forward hand frame).

use game_core::fixed::Vec3;
use game_core::prop::{Prop, PropKind, PropState, PROP_KINDS};
use game_core::weapon::GunStats;
use game_core::world::{World, WorldTunables};
use godot::classes::{ArrayMesh, MeshInstance3D, Node3D, ShaderMaterial};
use godot::prelude::*;

use crate::convert::{axis_basis, frame_basis, metres, unit};
use crate::enemy_views::ArmRig;
use crate::gloves::held_turn;
use crate::look;
use crate::mesh::MeshBuilder;

/// One mesh per prop kind, by `PropKind::index`.
pub(crate) fn prop_meshes(t: &WorldTunables) -> [Gd<ArrayMesh>; PROP_KINDS] {
    PropKind::ALL.map(|kind| {
        let mut b = MeshBuilder::new();
        match kind {
            PropKind::Pistol => pistol(&mut b, &t.guns.pistol),
            PropKind::Shotgun => shotgun(&mut b, &t.guns.shotgun),
            PropKind::Smg => smg(&mut b, &t.guns.smg),
            PropKind::Bottle => bottle(&mut b),
            PropKind::Ashtray => ashtray(&mut b),
            PropKind::Mug => mug(&mut b),
            PropKind::Bat => bat(&mut b),
        }
        b.commit()
    })
}

/// Turns a tube along -z upright (along +y), centred.
fn upright() -> Transform3D {
    Transform3D::new(
        Basis::from_cols(Vector3::RIGHT, Vector3::BACK, Vector3::DOWN),
        Vector3::ZERO,
    )
}

/// A core hand-frame offset (mm, +z forward) relative to the gun's centre (`grip`), in the prop's
/// local frame (m, -z forward).
pub(crate) fn local(offset: Vec3, grip: Vec3) -> Vector3 {
    let d = metres(offset - grip);
    Vector3::new(d.x, d.y, -d.z)
}

/// Sections of a turned shape along -z: each (z, radius) joined to the next, `sides` around.
fn turned(b: &mut MeshBuilder, sections: &[(f32, f32)], sides: u32, t: Transform3D, color: Color) {
    for pair in sections.windows(2) {
        b.tube(
            (pair[0].0, pair[1].0),
            (pair[0].1, pair[1].1),
            sides,
            t,
            color,
        );
    }
}

fn bottle(b: &mut MeshBuilder) {
    let body = [
        (0.14, 0.034),
        (0.134, 0.04),
        (-0.01, 0.04),
        (-0.035, 0.034),
        (-0.06, 0.02),
        (-0.08, 0.015),
        (-0.13, 0.014),
    ];
    turned(b, &body, 16, Transform3D::IDENTITY, look::BOTTLE);
    let lip = (0.0175, 0.0175);
    b.tube(
        (-0.126, -0.138),
        lip,
        12,
        Transform3D::IDENTITY,
        look::BOTTLE,
    );
    b.tube(
        (-0.138, -0.15),
        (0.0115, 0.0125),
        10,
        Transform3D::IDENTITY,
        look::CORK,
    );
    b.tube(
        (0.11, 0.02),
        (0.0406, 0.0406),
        16,
        Transform3D::IDENTITY,
        look::LABEL,
    );
}

fn ashtray(b: &mut MeshBuilder) {
    b.tube((0.015, 0.008), (0.054, 0.06), 20, upright(), look::ASHTRAY);
    b.tube((0.008, -0.009), (0.06, 0.06), 20, upright(), look::ASHTRAY);
    ring(b, (0.06, 0.046), (-0.009, -0.015), 20, look::ASHTRAY);
    b.tube((0.0, -0.0095), (0.047, 0.047), 20, upright(), look::ASH);
}

/// An upright rim: the sides and top of a ring between radii `r` (outer, inner) from `z.0` up to
/// `z.1` (a tube's z: up is less).
fn ring(b: &mut MeshBuilder, r: (f32, f32), z: (f32, f32), sides: u32, color: Color) {
    let t = upright();
    let at = |i: u32, r: f32, z: f32| {
        #[allow(clippy::cast_precision_loss)] // A few sides.
        let a = std::f32::consts::TAU * (i % sides) as f32 / sides as f32;
        t * Vector3::new(r * a.cos(), r * a.sin(), z)
    };
    let out = |i: u32, sign: f32| (at(i, sign, 0.0) - at(i, 0.0, 0.0)).normalized_or_zero();
    for i in 0..sides {
        // The outside and the inside are round, so their normals are too.
        let mut round = |r: f32, z0: f32, z1: f32, sign: f32| {
            let (a, c) = (out(i, sign), out(i + 1, sign));
            b.smooth_quad(
                [
                    (at(i, r, z0), a),
                    (at(i + 1, r, z0), c),
                    (at(i + 1, r, z1), c),
                    (at(i, r, z1), a),
                ],
                color,
            );
        };
        round(r.0, z.0, z.1, 1.0);
        round(r.1, z.1, z.0, -1.0);
        let q = |r0: f32, z0: f32, r1: f32, z1: f32| {
            [
                at(i, r0, z0),
                at(i + 1, r0, z0),
                at(i + 1, r1, z1),
                at(i, r1, z1),
            ]
        };
        b.quad(q(r.0, z.1, r.1, z.1), color);
    }
}

fn mug(b: &mut MeshBuilder) {
    let body = [(0.045, 0.037), (0.04, 0.041), (-0.03, 0.042)];
    turned(b, &body, 28, upright(), look::MUG);
    ring(b, (0.042, 0.037), (-0.03, -0.045), 28, look::MUG);
    // The coffee, below the rim.
    b.tube(
        (-0.029, -0.033),
        (0.0375, 0.0375),
        20,
        upright(),
        look::COFFEE,
    );
    // The handle: an arc beside it.
    let quarter = std::f32::consts::FRAC_PI_2;
    b.hoop(
        (0.026, 0.0055),
        (-quarter, quarter),
        12,
        Transform3D::new(Basis::IDENTITY, Vector3::new(0.039, 0.0, 0.0)),
        look::MUG,
    );
}

fn bat(b: &mut MeshBuilder) {
    let body = [
        (0.41, 0.0165),
        (0.16, 0.0165),
        (0.0, 0.022),
        (-0.16, 0.032),
        (-0.385, 0.035),
        (-0.403, 0.031),
        (-0.41, 0.02),
    ];
    turned(b, &body, 16, Transform3D::IDENTITY, look::BAT);
    turned(
        b,
        &[(0.43, 0.02), (0.424, 0.026), (0.406, 0.026), (0.395, 0.018)],
        16,
        Transform3D::IDENTITY,
        look::BAT,
    );
    // The grip's tape, in turns.
    for i in 0_u8..9 {
        let z = 0.395 - 0.025 * f32::from(i);
        b.tube(
            (z, z - 0.024),
            (0.0178, 0.0186),
            12,
            Transform3D::IDENTITY,
            look::BAT_GRIP,
        );
    }
}

/// A barrel along -z at height `y`, dark at its mouth (which ends the gun: the core's muzzle).
fn barrel(b: &mut MeshBuilder, ends: (f32, f32), y: f32, radius: f32, color: Color) {
    let t = Transform3D::new(Basis::IDENTITY, Vector3::new(0.0, y, 0.0));
    b.tube((ends.0, ends.1 + 0.0005), (radius, radius), 12, t, color);
    let mouth = (radius * 0.65, radius * 0.65);
    b.tube((ends.1 + 0.002, ends.1), mouth, 10, t, look::GUN_DARK);
}

/// A trigger and the guard round it, below a frame whose underside is at `under`, from `z0` (by
/// the grip) ahead to `z1`.
fn trigger(b: &mut MeshBuilder, under: f32, z0: f32, z1: f32) {
    let (low, mid) = (under - 0.03, (z0 + z1) / 2.0);
    b.cuboid(
        Vector3::new(-0.005, low, z1),
        Vector3::new(0.005, low + 0.004, z0),
        Transform3D::IDENTITY,
        look::GUN,
    );
    b.cuboid(
        Vector3::new(-0.005, low, z1 - 0.004),
        Vector3::new(0.005, under, z1),
        Transform3D::IDENTITY,
        look::GUN,
    );
    b.block(
        Vector3::new(0.0, under - 0.011, mid + 0.004),
        Vector3::new(0.006, 0.022, 0.006),
        Basis::from_axis_angle(Vector3::RIGHT, 0.25),
        look::GUN_DARK,
    );
}

fn pistol(b: &mut MeshBuilder, s: &GunStats) {
    let muzzle = local(s.muzzle, s.grip);
    let hand = local(Vec3::ZERO, s.grip);
    let back = hand.z + 0.035;
    let length = back - muzzle.z;
    let mid = (back + muzzle.z) / 2.0;
    // The slide over the frame, its top edges cut back.
    let slide =
        |width: f32, height: f32, y: f32, shorter: f32, color: Color, b: &mut MeshBuilder| {
            b.block(
                Vector3::new(0.0, muzzle.y + y, mid),
                Vector3::new(width, height, length - shorter),
                Basis::IDENTITY,
                color,
            );
        };
    slide(0.027, 0.020, -0.001, 0.004, look::GUN_SLIDE, b);
    slide(0.019, 0.006, 0.012, 0.006, look::GUN_SLIDE, b);
    slide(0.023, 0.018, -0.02, 0.016, look::GUN, b);
    barrel(b, (mid, muzzle.z), muzzle.y, 0.0075, look::GUN);
    // Grooves at the slide's back, the ejection port, and the sights.
    for i in 0_u8..5 {
        b.block(
            Vector3::new(0.0, muzzle.y - 0.001, back - 0.012 - 0.007 * f32::from(i)),
            Vector3::new(0.0285, 0.016, 0.003),
            Basis::IDENTITY,
            look::GUN_DARK,
        );
    }
    b.block(
        Vector3::new(0.006, muzzle.y + 0.006, mid - 0.01),
        Vector3::new(0.0165, 0.0135, 0.036),
        Basis::IDENTITY,
        look::GUN_DARK,
    );
    for (z, wide) in [(muzzle.z + 0.012, 0.003), (back - 0.01, 0.013)] {
        b.block(
            Vector3::new(0.0, muzzle.y + 0.018, z),
            Vector3::new(wide, 0.007, 0.006),
            Basis::IDENTITY,
            look::GUN_DARK,
        );
    }
    trigger(b, muzzle.y - 0.028, hand.z - 0.012, hand.z - 0.062);
    let tilt = Basis::from_axis_angle(Vector3::RIGHT, -0.26);
    let grip = hand + Vector3::new(0.0, -0.01, 0.0);
    b.block(grip, Vector3::new(0.022, 0.1, 0.036), tilt, look::GUN);
    b.block(
        grip,
        Vector3::new(0.028, 0.078, 0.027),
        tilt,
        look::GUN_GRIP,
    );
    b.block(
        grip + tilt * Vector3::new(0.0, -0.052, 0.0),
        Vector3::new(0.026, 0.007, 0.04),
        tilt,
        look::GUN_DARK,
    );
}

fn smg(b: &mut MeshBuilder, s: &GunStats) {
    let muzzle = local(s.muzzle, s.grip);
    let hand = local(Vec3::ZERO, s.grip);
    let back = hand.z + 0.06;
    let front = muzzle.z + 0.035;
    let mid = (back + front) / 2.0;
    let length = back - front;
    for (width, height, y, shorter, color) in [
        (0.044, 0.044, -0.012, 0.0, look::GUN),
        (0.032, 0.008, 0.013, 0.006, look::GUN),
        (0.036, 0.026, -0.047, 0.03, look::GUN_DARK),
    ] {
        b.block(
            Vector3::new(0.0, muzzle.y + y, mid),
            Vector3::new(width, height, length - shorter),
            Basis::IDENTITY,
            color,
        );
    }
    barrel(b, (front, muzzle.z), muzzle.y, 0.011, look::GUN_SLIDE);
    let collar = Transform3D::new(Basis::IDENTITY, Vector3::new(0.0, muzzle.y, 0.0));
    b.tube(
        (front + 0.001, front - 0.009),
        (0.017, 0.017),
        12,
        collar,
        look::GUN,
    );
    // The bolt's slot and handle, and the sights.
    b.block(
        Vector3::new(0.0, muzzle.y - 0.004, mid - 0.02),
        Vector3::new(0.0455, 0.01, 0.07),
        Basis::IDENTITY,
        look::GUN_DARK,
    );
    b.block(
        Vector3::new(0.024, muzzle.y - 0.004, mid - 0.035),
        Vector3::new(0.01, 0.01, 0.01),
        Basis::IDENTITY,
        look::GUN_SLIDE,
    );
    for (z, wide) in [(front + 0.012, 0.004), (back - 0.014, 0.018)] {
        b.block(
            Vector3::new(0.0, muzzle.y + 0.022, z),
            Vector3::new(wide, 0.012, 0.008),
            Basis::IDENTITY,
            look::GUN_DARK,
        );
    }
    trigger(b, muzzle.y - 0.058, hand.z - 0.014, hand.z - 0.06);
    b.block(
        hand,
        Vector3::new(0.024, 0.09, 0.038),
        Basis::IDENTITY,
        look::GUN,
    );
    b.block(
        hand + Vector3::new(0.0, -0.006, 0.0),
        Vector3::new(0.03, 0.074, 0.029),
        Basis::IDENTITY,
        look::GUN_GRIP,
    );
    let magazine = Vector3::new(0.0, muzzle.y - 0.06 - 0.08, hand.z - 0.1);
    b.block(
        magazine,
        Vector3::new(0.022, 0.16, 0.035),
        Basis::IDENTITY,
        look::GUN_SLIDE,
    );
    for i in 0_u8..4 {
        b.block(
            magazine + Vector3::new(0.0, 0.03 - 0.03 * f32::from(i), 0.0),
            Vector3::new(0.0245, 0.005, 0.0365),
            Basis::IDENTITY,
            look::GUN,
        );
    }
}

fn shotgun(b: &mut MeshBuilder, s: &GunStats) {
    let muzzle = local(s.muzzle, s.grip);
    let hand = local(Vec3::ZERO, s.grip);
    barrel(
        b,
        (hand.z - 0.05, muzzle.z),
        muzzle.y,
        0.014,
        look::GUN_SLIDE,
    );
    let tube = Transform3D::new(Basis::IDENTITY, Vector3::new(0.0, muzzle.y - 0.028, 0.0));
    b.tube(
        (hand.z - 0.1, muzzle.z + 0.06),
        (0.012, 0.012),
        12,
        tube,
        look::GUN,
    );
    b.tube(
        (muzzle.z + 0.066, muzzle.z + 0.052),
        (0.0145, 0.0145),
        12,
        tube,
        look::GUN_DARK,
    );
    b.block(
        Vector3::new(0.0, muzzle.y + 0.016, muzzle.z + 0.01),
        Vector3::new(0.004, 0.007, 0.006),
        Basis::IDENTITY,
        look::EDGE,
    );
    // The pump: wood, ribbed, round the tube.
    let pump = muzzle.z + 0.17;
    turned(
        b,
        &[
            (pump + 0.065, 0.018),
            (pump + 0.055, 0.022),
            (pump - 0.055, 0.022),
            (pump - 0.065, 0.018),
        ],
        12,
        tube,
        look::GUN_GRIP,
    );
    for i in 0_u8..7 {
        let z = pump + 0.045 - 0.015 * f32::from(i);
        b.tube((z, z - 0.006), (0.0232, 0.0232), 12, tube, look::GUN_GRIP);
    }
    let receiver = Vector3::new(0.0, muzzle.y - 0.015, hand.z - 0.08);
    b.block(
        receiver,
        Vector3::new(0.036, 0.05, 0.15),
        Basis::IDENTITY,
        look::GUN,
    );
    b.block(
        receiver,
        Vector3::new(0.028, 0.06, 0.146),
        Basis::IDENTITY,
        look::GUN,
    );
    b.block(
        receiver + Vector3::new(0.006, 0.008, -0.015),
        Vector3::new(0.0255, 0.02, 0.06),
        Basis::IDENTITY,
        look::GUN_DARK,
    );
    trigger(b, muzzle.y - 0.044, hand.z - 0.016, hand.z - 0.064);
    let tilt = Basis::from_axis_angle(Vector3::RIGHT, -0.35);
    b.block(
        hand,
        Vector3::new(0.028, 0.085, 0.035),
        tilt,
        look::GUN_GRIP,
    );
    let drop = Basis::from_axis_angle(Vector3::RIGHT, 0.15);
    let stock = Vector3::new(0.0, hand.y + 0.005, hand.z + 0.13);
    b.block(
        stock,
        Vector3::new(0.034, 0.058, 0.23),
        drop,
        look::GUN_GRIP,
    );
    b.block(
        stock,
        Vector3::new(0.026, 0.066, 0.226),
        drop,
        look::GUN_GRIP,
    );
    b.block(
        stock + drop * Vector3::new(0.0, 0.0, 0.118),
        Vector3::new(0.035, 0.068, 0.012),
        drop,
        look::GUN_DARK,
    );
}

/// How each kind lies on a surface, relative to its core pose (the centre, level, a radius above the
/// surface): a gun on its side, its handle to the right; the rest as they are; each lowered or
/// raised so its mesh, not the core's rounder shape, touches the surface.
fn rest_poses(
    meshes: &[Gd<ArrayMesh>; PROP_KINDS],
    t: &WorldTunables,
) -> [Transform3D; PROP_KINDS] {
    PropKind::ALL.map(|kind| {
        let basis = if kind.gun().is_some() {
            Basis::from_axis_angle(Vector3::BACK, std::f32::consts::FRAC_PI_2)
        } else {
            Basis::IDENTITY
        };
        let lowest = (Transform3D::new(basis, Vector3::ZERO) * meshes[kind.index()].get_aabb())
            .position
            .y;
        let surface = -metres(Vec3::new(0, t.props.shape(kind).radius_mm, 0)).y;
        Transform3D::new(basis, Vector3::new(0.0, surface - lowest, 0.0))
    })
}

/// The prop views: one node per prop slot.
#[derive(Debug)]
pub(crate) struct PropViews {
    /// How each kind lies at rest ([`rest_poses`]).
    rest: [Transform3D; PROP_KINDS],
    nodes: Vec<Gd<MeshInstance3D>>,
    shown: Vec<bool>,
    /// What each view last drew (a resting prop that is unchanged is skipped).
    last: Vec<Option<Prop>>,
}

impl PropViews {
    /// A view per prop of `world`, under `parent`, every one hidden until the first sync.
    pub(crate) fn new(
        world: &World,
        parent: &mut Gd<Node3D>,
        material: &Gd<ShaderMaterial>,
    ) -> Self {
        let meshes = prop_meshes(world.tunables());
        let mut nodes = Vec::with_capacity(world.props().len());
        for (i, p) in world.props().iter().enumerate() {
            let mut node = MeshInstance3D::new_alloc();
            node.set_name(&format!("Prop{i}"));
            node.set_mesh(&meshes[p.kind.index()]);
            node.set_material_override(material);
            node.set_cast_shadows_setting(
                godot::classes::geometry_instance_3d::ShadowCastingSetting::OFF,
            );
            node.set_visible(false);
            parent.add_child(&node);
            nodes.push(node);
        }
        let n = nodes.len();
        Self {
            rest: rest_poses(&meshes, world.tunables()),
            nodes,
            shown: vec![false; n],
            last: vec![None; n],
        }
    }

    pub(crate) fn node(&self, i: usize) -> Option<Gd<MeshInstance3D>> {
        self.nodes.get(i).cloned()
    }

    /// Moves each view to its prop (an enemy's gun into its hand, posed by `arms`).
    pub(crate) fn sync(&mut self, world: &World, arms: &ArmRig) {
        for (i, p) in world.props().iter().enumerate() {
            let Some(node) = self.nodes.get_mut(i) else {
                break;
            };
            let resting = matches!(p.state, PropState::Resting);
            if resting && self.last[i] == Some(*p) {
                continue;
            }
            self.last[i] = Some(*p);
            let transform = prop_transform(world, p, arms, &self.rest[p.kind.index()]);
            let show = transform.is_some();
            if let Some(t) = transform {
                node.set_transform(t);
            }
            if self.shown[i] != show {
                self.shown[i] = show;
                node.set_visible(show);
            }
        }
    }

    /// Forgets what was drawn, so the next sync moves every view (a restart).
    pub(crate) fn invalidate(&mut self) {
        self.last.fill(None);
    }

    /// Every view shown at `at` (warming their meshes and material), or back to normal.
    pub(crate) fn warm(&mut self, at: Option<Transform3D>) {
        for (i, node) in self.nodes.iter_mut().enumerate() {
            if let Some(t) = at {
                node.set_transform(t);
            }
            node.set_visible(at.is_some());
            self.shown[i] = at.is_some();
        }
        self.invalidate();
    }
}

/// Where prop `p` is drawn, or `None` when it is hidden (an enemy's gun before the enemy comes
/// in). A carried gun is in its enemy's hand, as `arms` poses it (at the core's muzzle once the
/// arm is up, where the core has it while the enemy aims and fires).
fn prop_transform(
    world: &World,
    p: &Prop,
    arms: &ArmRig,
    rest: &Transform3D,
) -> Option<Transform3D> {
    let basis = match p.state {
        PropState::Held { hand, .. } => {
            frame_basis(&world.hand(hand).frame) * held_turn(p.kind, hand.index())
        }
        PropState::Carried { enemy } => {
            let e = world.enemies().get(enemy).filter(|e| e.is_active())?;
            return Some(arms.hold(e, world.now_us(), &world.tunables().enemies));
        }
        PropState::Thrown(f) | PropState::Falling(f) => {
            let spin_axis = unit(p.spin_axis);
            // Degrees turned: a presentation angle, wrapped before it is narrowed.
            #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
            let radians = ((i64::from(p.spin_mdeg_s) as f64 * f.age_us as f64 / 1e9)
                .rem_euclid(360.0)
                .to_radians()) as f32;
            let base = axis_basis(unit(p.axis));
            if spin_axis == Vector3::ZERO || radians == 0.0 {
                base
            } else {
                Basis::from_axis_angle(spin_axis, radians) * base
            }
        }
        PropState::Resting => {
            return Some(Transform3D::new(axis_basis(unit(p.axis)), metres(p.pos)) * *rest);
        }
    };
    Some(Transform3D::new(basis, metres(p.pos)))
}
