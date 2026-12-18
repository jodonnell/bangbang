//! The small views: muzzle flashes (a pool shown for a few frames after a shot), the floating
//! start object, and the time-scale gauge on the left wrist. All made at load; in play they only
//! move, show, hide, or (the gauge) set one shader uniform when its value changes.

use godot::classes::{MeshInstance3D, Node3D, ShaderMaterial, StandardMaterial3D};
use godot::prelude::*;

use crate::look;
use crate::mesh::MeshBuilder;

/// Muzzle flashes in the pool: one per hand and one per enemy that can fire at once, and spare.
pub(crate) const FLASHES: usize = 8;
/// Frames (presentation time, real) a flash stays up.
const FLASH_FRAMES: u8 = 3;
/// A flash's size (m): its radius and its length along the barrel.
const FLASH_RADIUS: f32 = 0.035;
const FLASH_LENGTH: f32 = 0.09;

/// The pooled muzzle flashes.
#[derive(Debug)]
pub(crate) struct Flashes {
    nodes: Vec<Gd<MeshInstance3D>>,
    /// Frames left for each; 0 is hidden.
    left: [u8; FLASHES],
    next: usize,
    /// Flashes shown so far.
    pub(crate) shown: u64,
}

impl Flashes {
    pub(crate) fn new(parent: &mut Gd<Node3D>, material: &Gd<StandardMaterial3D>) -> Self {
        let mut b = MeshBuilder::new();
        b.streak(1.0, 6, look::FLASH, look::FLASH);
        let mesh = b.commit();
        let mut nodes = Vec::with_capacity(FLASHES);
        for i in 0..FLASHES {
            let mut node = MeshInstance3D::new_alloc();
            node.set_name(&format!("Flash{i}"));
            node.set_mesh(&mesh);
            node.set_material_override(material);
            node.set_cast_shadows_setting(
                godot::classes::geometry_instance_3d::ShadowCastingSetting::OFF,
            );
            node.set_visible(false);
            parent.add_child(&node);
            nodes.push(node);
        }
        Self {
            nodes,
            left: [0; FLASHES],
            next: 0,
            shown: 0,
        }
    }

    /// Shows the next flash in the pool at `at`, pointing along `forward` (unit).
    pub(crate) fn fire(&mut self, at: Vector3, forward: Vector3) {
        let i = self.next;
        self.next = (self.next + 1) % FLASHES;
        let basis = crate::convert::axis_basis(forward);
        // The streak runs from its nose (-z) to its tail (+z), symmetric: centre it ahead of the
        // muzzle.
        let basis = Basis::from_cols(
            basis.col_a() * FLASH_RADIUS,
            basis.col_b() * FLASH_RADIUS,
            basis.col_c() * (FLASH_LENGTH / 2.0),
        );
        let node = &mut self.nodes[i];
        node.set_transform(Transform3D::new(basis, at + forward * (FLASH_LENGTH / 2.0)));
        if self.left[i] == 0 {
            node.set_visible(true);
        }
        self.left[i] = FLASH_FRAMES;
        self.shown += 1;
    }

    /// One frame passes: flashes that are done hide.
    pub(crate) fn tick(&mut self) {
        for (i, left) in self.left.iter_mut().enumerate() {
            if *left > 0 {
                *left -= 1;
                if *left == 0 {
                    self.nodes[i].set_visible(false);
                }
            }
        }
    }

    /// Hides every flash.
    pub(crate) fn clear(&mut self) {
        for (i, left) in self.left.iter_mut().enumerate() {
            if *left > 0 {
                *left = 0;
                self.nodes[i].set_visible(false);
            }
        }
    }

    /// How many flash nodes are shown.
    pub(crate) fn up(&self) -> usize {
        self.nodes.iter().filter(|n| n.is_visible()).count()
    }

    /// Every flash shown at `at` (warming), or hidden.
    pub(crate) fn warm(&mut self, at: Option<Transform3D>) {
        for (i, node) in self.nodes.iter_mut().enumerate() {
            if let Some(t) = at {
                node.set_transform(t);
            }
            node.set_visible(at.is_some());
            self.left[i] = 0;
        }
    }
}

/// The start object: a mint sphere of the start's grab radius.
pub(crate) fn start_object(radius: f32, material: &Gd<StandardMaterial3D>) -> Gd<MeshInstance3D> {
    let mut b = MeshBuilder::new();
    b.sphere(Vector3::ZERO, radius, 6, 10, look::START);
    let mut node = MeshInstance3D::new_alloc();
    node.set_name("StartObject");
    node.set_mesh(&b.commit());
    node.set_material_override(material);
    node.set_cast_shadows_setting(godot::classes::geometry_instance_3d::ShadowCastingSetting::OFF);
    node.set_visible(false);
    node
}

/// The time-scale gauge on the left wrist: a dark backing and a bar whose fill (a shader uniform)
/// is the world's time scale, from cold blue (stopped) to white (real time).
#[derive(Debug)]
pub(crate) struct Gauge {
    root: Gd<Node3D>,
    material: Gd<ShaderMaterial>,
    fill_name: StringName,
    /// The fill last set, in 1/256ths: the uniform is set only when this changes.
    last: Option<u32>,
}

/// Where the gauge sits on the hand (the controller's grip pose: -z ahead, so +z is the wrist).
const GAUGE_AT: Vector3 = Vector3::new(0.0, 0.035, 0.075);

impl Gauge {
    /// The gauge, as a child of `hand` (the left hand's node).
    pub(crate) fn new(hand: &mut Gd<Node3D>, backing_material: &Gd<StandardMaterial3D>) -> Self {
        let mut root = Node3D::new_alloc();
        root.set_name("ScaleGauge");
        root.set_position(GAUGE_AT);
        let mut back = MeshBuilder::new();
        back.block(
            Vector3::new(0.0, -0.003, 0.0),
            Vector3::new(0.088, 0.006, 0.016),
            Basis::IDENTITY,
            look::ENEMY_VISOR,
        );
        let mut backing = MeshInstance3D::new_alloc();
        backing.set_name("Backing");
        backing.set_mesh(&back.commit());
        backing.set_material_override(backing_material);
        root.add_child(&backing);
        let mut bar = MeshBuilder::new();
        bar.block(
            Vector3::new(0.0, 0.5, 0.0),
            Vector3::ONE,
            Basis::IDENTITY,
            Color::WHITE,
        );
        let material = look::gauge();
        let mut fill = MeshInstance3D::new_alloc();
        fill.set_name("Fill");
        fill.set_mesh(&bar.commit());
        fill.set_material_override(&material);
        fill.set_scale(Vector3::new(0.08, 0.004, 0.01));
        root.add_child(&fill);
        hand.add_child(&root);
        Self {
            root,
            material,
            fill_name: StringName::from("fill"),
            last: None,
        }
    }

    /// Shows the time scale `scale` (0 to 1).
    pub(crate) fn show(&mut self, scale: f32) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0 to 256.
        let step = (scale.clamp(0.0, 1.0) * 256.0).round() as u32;
        if self.last == Some(step) {
            return;
        }
        self.last = Some(step);
        #[allow(clippy::cast_precision_loss)] // 0 to 256.
        let fill = step as f32 / 256.0;
        self.material
            .set_shader_parameter(&self.fill_name, &fill.to_variant());
    }

    pub(crate) fn set_visible(&mut self, visible: bool) {
        self.root.set_visible(visible);
    }

    pub(crate) fn is_visible(&self) -> bool {
        self.root.is_visible()
    }

    /// The fill last shown (0 to 1), if any.
    pub(crate) fn fill(&self) -> Option<f32> {
        #[allow(clippy::cast_precision_loss)] // 0 to 256.
        self.last.map(|s| s as f32 / 256.0)
    }
}
