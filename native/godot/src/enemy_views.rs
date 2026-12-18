//! `EnemyView`s, minimal for now: one placeholder body per enemy slot (legs, a torso capsule and a
//! head sphere matching the core's hitboxes, a dark visor showing which way it faces), made at
//! load, shown while the enemy is in the level and alive, moved by transform each tick. The
//! telegraph, the shatter and the rest of the polish come with the next task (M3b).

use game_core::enemy::{Enemy, EnemyTunables};
use game_core::world::World;
use godot::classes::{ArrayMesh, MeshInstance3D, Node3D, StandardMaterial3D};
use godot::prelude::*;

use crate::convert::{axis_basis, metres, unit};
use crate::look;
use crate::mesh::MeshBuilder;

/// The placeholder body, feet at the origin, facing -z, sized from the enemies' tunables.
pub(crate) fn body_mesh(t: &EnemyTunables) -> Gd<ArrayMesh> {
    let m = |mm: i32| {
        #[allow(clippy::cast_precision_loss)] // Millimetres of a body.
        let f = mm as f32 / 1_000.0;
        f
    };
    let mut b = MeshBuilder::new();
    let (torso_r, head_r) = (m(t.torso_radius_mm), m(t.head_radius_mm));
    let hip = m(t.torso_bottom_mm);
    for side in [-1.0, 1.0] {
        let x = side * torso_r * 0.5;
        b.capsule(
            Vector3::new(x, 0.07, 0.0),
            Vector3::new(x, hip - 0.05, 0.0),
            0.07,
            6,
            look::ENEMY_LEGS,
        );
    }
    b.capsule(
        Vector3::new(0.0, hip, 0.0),
        Vector3::new(0.0, m(t.torso_top_mm), 0.0),
        torso_r,
        8,
        look::ENEMY,
    );
    let head = Vector3::new(0.0, m(t.head_height_mm), 0.0);
    b.sphere(head, head_r, 5, 8, look::ENEMY);
    b.block(
        head + Vector3::new(0.0, 0.02, -head_r * 0.85),
        Vector3::new(head_r * 1.3, head_r * 0.4, head_r * 0.4),
        Basis::IDENTITY,
        look::ENEMY_VISOR,
    );
    b.commit()
}

/// One view per enemy slot.
#[derive(Debug)]
pub(crate) struct EnemyViews {
    nodes: Vec<Gd<MeshInstance3D>>,
    shown: Vec<bool>,
    /// The feet and facing each view last drew.
    last: Vec<Option<(game_core::fixed::Vec3, game_core::fixed::Vec3)>>,
}

impl EnemyViews {
    pub(crate) fn new(
        world: &World,
        parent: &mut Gd<Node3D>,
        material: &Gd<StandardMaterial3D>,
    ) -> Self {
        let mesh = body_mesh(&world.tunables().enemies);
        let mut nodes = Vec::with_capacity(world.enemies().len());
        for i in 0..world.enemies().len() {
            let mut node = MeshInstance3D::new_alloc();
            node.set_name(&format!("Enemy{i}"));
            node.set_mesh(&mesh);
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
            nodes,
            shown: vec![false; n],
            last: vec![None; n],
        }
    }

    pub(crate) fn sync(&mut self, world: &World) {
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
        }
    }

    /// Every view shown at `at` (warming), or hidden again.
    pub(crate) fn warm(&mut self, at: Option<Transform3D>) {
        for (i, node) in self.nodes.iter_mut().enumerate() {
            if let Some(t) = at {
                node.set_transform(t);
            }
            node.set_visible(at.is_some());
            self.shown[i] = at.is_some();
            self.last[i] = None;
        }
    }

    /// How many views are shown.
    pub(crate) fn shown_count(&self) -> usize {
        self.shown.iter().filter(|s| **s).count()
    }
}

fn enemy_transform(e: &Enemy) -> Transform3D {
    Transform3D::new(axis_basis(unit(e.facing)), metres(e.pos))
}
