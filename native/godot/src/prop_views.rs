//! `PropView`s: one placeholder mesh node per prop slot, made at load and synced from the core's
//! props each tick by transform: resting, held (in the hand's frame, so a gun's barrel is the
//! hand's forward), thrown or falling (the core's spin, for drawing only), carried by an enemy
//! (in its hand, posed with its arm, `enemy_views.rs`; hidden while that enemy hasn't come in). A
//! view's visibility is set only when it changes, and a prop at rest that hasn't moved costs a
//! comparison.
//!
//! The meshes are low-poly primitives with distinct silhouettes, one per kind, made once and
//! shared: a pistol (short slide, angled grip), a shotgun (long double tube, pump, stock), an SMG
//! (boxy body, long magazine ahead of the grip), a bottle, an ashtray, a mug and a bat. A gun's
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
            PropKind::Bottle => {
                b.tube(
                    (0.14, -0.02),
                    (0.04, 0.04),
                    8,
                    Transform3D::IDENTITY,
                    look::BOTTLE,
                );
                b.tube(
                    (-0.02, -0.15),
                    (0.016, 0.014),
                    6,
                    Transform3D::IDENTITY,
                    look::BOTTLE,
                );
            }
            PropKind::Ashtray => {
                b.tube((0.015, -0.015), (0.06, 0.06), 10, upright(), look::ASHTRAY);
            }
            PropKind::Mug => {
                b.tube((0.045, -0.045), (0.042, 0.042), 10, upright(), look::MUG);
                b.block(
                    Vector3::new(0.055, 0.0, 0.0),
                    Vector3::new(0.02, 0.055, 0.015),
                    Basis::IDENTITY,
                    look::MUG,
                );
            }
            PropKind::Bat => {
                b.tube(
                    (0.41, -0.41),
                    (0.018, 0.035),
                    8,
                    Transform3D::IDENTITY,
                    look::BAT,
                );
                b.tube(
                    (0.43, 0.39),
                    (0.026, 0.026),
                    8,
                    Transform3D::IDENTITY,
                    look::BAT,
                );
            }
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

fn pistol(b: &mut MeshBuilder, s: &GunStats) {
    let muzzle = local(s.muzzle, s.grip);
    let hand = local(Vec3::ZERO, s.grip);
    let back = hand.z + 0.035;
    let slide = Vector3::new(0.028, 0.045, back - muzzle.z);
    let mid = Vector3::new(0.0, muzzle.y - 0.012, (back + muzzle.z) / 2.0);
    b.block(mid, slide, Basis::IDENTITY, look::GUN);
    let top = Vector3::new(0.0, muzzle.y + 0.012, mid.z);
    b.block(
        top,
        Vector3::new(0.022, 0.006, slide.z * 0.95),
        Basis::IDENTITY,
        look::GUN_SLIDE,
    );
    let tilt = Basis::from_axis_angle(Vector3::RIGHT, -0.26);
    b.block(
        hand + Vector3::new(0.0, -0.01, 0.0),
        Vector3::new(0.026, 0.1, 0.034),
        tilt,
        look::GUN,
    );
}

fn smg(b: &mut MeshBuilder, s: &GunStats) {
    let muzzle = local(s.muzzle, s.grip);
    let hand = local(Vec3::ZERO, s.grip);
    let back = hand.z + 0.06;
    let front = muzzle.z + 0.035;
    let body = Vector3::new(0.045, 0.07, back - front);
    b.block(
        Vector3::new(0.0, muzzle.y - 0.025, (back + front) / 2.0),
        body,
        Basis::IDENTITY,
        look::GUN,
    );
    let barrel = Transform3D::new(Basis::IDENTITY, Vector3::new(0.0, muzzle.y, 0.0));
    b.tube(
        (front, muzzle.z),
        (0.011, 0.011),
        6,
        barrel,
        look::GUN_SLIDE,
    );
    b.block(
        hand,
        Vector3::new(0.03, 0.09, 0.035),
        Basis::IDENTITY,
        look::GUN,
    );
    let magazine = Vector3::new(0.0, muzzle.y - 0.06 - 0.08, hand.z - 0.1);
    b.block(
        magazine,
        Vector3::new(0.025, 0.16, 0.035),
        Basis::IDENTITY,
        look::GUN_SLIDE,
    );
}

fn shotgun(b: &mut MeshBuilder, s: &GunStats) {
    let muzzle = local(s.muzzle, s.grip);
    let hand = local(Vec3::ZERO, s.grip);
    let barrel = Transform3D::new(Basis::IDENTITY, Vector3::new(0.0, muzzle.y, 0.0));
    b.tube(
        (hand.z - 0.05, muzzle.z),
        (0.014, 0.014),
        8,
        barrel,
        look::GUN,
    );
    let tube = Transform3D::new(Basis::IDENTITY, Vector3::new(0.0, muzzle.y - 0.028, 0.0));
    b.tube(
        (hand.z - 0.1, muzzle.z + 0.06),
        (0.012, 0.012),
        6,
        tube,
        look::GUN,
    );
    let pump = Vector3::new(0.0, muzzle.y - 0.028, muzzle.z + 0.17);
    b.block(
        pump,
        Vector3::new(0.042, 0.045, 0.13),
        Basis::IDENTITY,
        look::GUN_SLIDE,
    );
    let receiver = Vector3::new(0.0, muzzle.y - 0.015, hand.z - 0.08);
    b.block(
        receiver,
        Vector3::new(0.04, 0.06, 0.15),
        Basis::IDENTITY,
        look::GUN,
    );
    b.block(
        hand,
        Vector3::new(0.03, 0.08, 0.035),
        Basis::from_axis_angle(Vector3::RIGHT, -0.35),
        look::GUN,
    );
    let stock = Vector3::new(0.0, hand.y + 0.005, hand.z + 0.13);
    b.block(
        stock,
        Vector3::new(0.035, 0.065, 0.24),
        Basis::from_axis_angle(Vector3::RIGHT, 0.15),
        look::GUN,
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
        PropState::Held { hand, .. } => frame_basis(&world.hand(hand).frame),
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
