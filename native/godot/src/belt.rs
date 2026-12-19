//! The player's belt: a leather strap round the front of the waist with a brass buckle, and a pouch
//! for each spare magazine, on the side the core hangs them (`game_core::reload`). One mesh and one
//! draw; the magazines in it are props (`prop_views.rs`).

use game_core::reload::Belt;
use game_core::world::World;
use godot::classes::{ArrayMesh, MeshInstance3D, Node3D, ShaderMaterial};
use godot::prelude::*;

use crate::convert::{metres, unit};
use crate::look;
use crate::mesh::MeshBuilder;

/// The strap's half-width and half-depth round the waist, its height and thickness (m).
const ROUND: (f32, f32) = (0.200, 0.185);
const TALL: f32 = 0.040;
const THICK: f32 = 0.004;
/// Its middle is this far under the magazines' (m).
const DOWN: f32 = 0.030;
/// How far round to each side it goes (radians), in how many pieces.
const REACH: f32 = 1.9;
const PIECES: u8 = 28;

/// How a magazine in the pouch at `at` stands: upright, its rounds facing out from the belt.
pub(crate) fn pouch_basis(belt: &Belt, at: Vector3) -> Basis {
    let mut out = at - metres(belt.pos);
    out.y = 0.0;
    let out = out.normalized_or_zero();
    if out == Vector3::ZERO {
        return Basis::IDENTITY;
    }
    // A magazine's top is to its -z, its front to its -y.
    Basis::from_cols(out.cross(Vector3::UP), -out, Vector3::DOWN)
}

fn strap(b: &mut MeshBuilder) {
    let at = |i: u8, inwards: f32, y: f32| {
        let a = REACH * (f32::from(i) / f32::from(PIECES) * 2.0 - 1.0);
        Vector3::new(
            (ROUND.0 - inwards) * a.sin(),
            y - DOWN,
            -(ROUND.1 - inwards) * a.cos(),
        )
    };
    let out = |i: u8| {
        let p = at(i, 0.0, DOWN);
        Vector3::new(p.x / ROUND.0, 0.0, p.z / ROUND.1).normalized_or_zero()
    };
    let (lo, hi) = (-TALL / 2.0, TALL / 2.0);
    for i in 0..PIECES {
        let j = i + 1;
        let (a, c) = (out(i), out(j));
        b.smooth_quad(
            [
                (at(i, 0.0, lo), a),
                (at(j, 0.0, lo), c),
                (at(j, 0.0, hi), c),
                (at(i, 0.0, hi), a),
            ],
            look::LEATHER,
        );
        b.smooth_quad(
            [
                (at(i, THICK, hi), -a),
                (at(j, THICK, hi), -c),
                (at(j, THICK, lo), -c),
                (at(i, THICK, lo), -a),
            ],
            look::LEATHER_TIP,
        );
        let top = [
            at(i, 0.0, hi),
            at(j, 0.0, hi),
            at(j, THICK, hi),
            at(i, THICK, hi),
        ];
        b.quad(top, look::LEATHER_TIP);
        let under = [
            at(i, THICK, lo),
            at(j, THICK, lo),
            at(j, 0.0, lo),
            at(i, 0.0, lo),
        ];
        b.quad(under, look::LEATHER_TIP);
    }
}

/// The belt with `pouches` on `side`, in its own frame (x right, -z ahead).
fn build(side: i32, pouches: usize) -> MeshBuilder {
    let mut b = MeshBuilder::new();
    strap(&mut b);
    // The buckle: a brass frame, the strap showing in it, and its pin.
    let front = Vector3::new(0.0, -DOWN, -ROUND.1 - 0.001);
    let mut plate = |size: (f32, f32), ahead: f32, color: Color| {
        let size = Vector3::new(size.0, size.1, 0.006);
        b.block(
            front - Vector3::new(0.0, 0.0, ahead),
            size,
            Basis::IDENTITY,
            color,
        );
    };
    plate((0.056, 0.050), 0.0, look::BRASS);
    plate((0.040, 0.034), 0.0012, look::LEATHER_TIP);
    plate((0.034, 0.005), 0.0026, look::BRASS);
    let mut belt = Belt::new(game_core::fixed::Vec3::ZERO);
    belt.side = side;
    for slot in 0..pouches {
        let at = metres(belt.slot(slot));
        let stands = pouch_basis(&belt, at);
        let at = at - metres(belt.pos);
        let local = |x: f32, out: f32, up: f32| at + stands * Vector3::new(x, -out, -up);
        // Open at the top, its rim turned over, a stud on its front.
        b.block(
            local(0.0, -0.004, -0.028),
            Vector3::new(0.027, 0.044, 0.060),
            stands,
            look::LEATHER,
        );
        b.block(
            local(0.0, -0.004, -0.001),
            Vector3::new(0.0295, 0.0465, 0.009),
            stands,
            look::LEATHER_TIP,
        );
        b.block(
            local(0.0, 0.0182, -0.030),
            Vector3::new(0.008, 0.0035, 0.008),
            stands,
            look::BRASS,
        );
    }
    b
}

/// The belt's view.
#[derive(Debug)]
pub(crate) struct BeltView {
    node: Gd<MeshInstance3D>,
    /// With the pouches on the left, and on the right.
    meshes: [Gd<ArrayMesh>; 2],
    shown: Option<Belt>,
    /// Whether there is anything on it to show it for.
    used: bool,
}

impl BeltView {
    /// Load time only.
    pub(crate) fn new(world: &World, parent: &mut Gd<Node3D>, lit: &Gd<ShaderMaterial>) -> Self {
        let pouches = usize::from(world.tunables().reload.belt_magazines);
        let meshes = [-1, 1].map(|side| build(side, pouches).commit());
        let mut node = MeshInstance3D::new_alloc();
        node.set_name("Belt");
        node.set_mesh(&meshes[0]);
        node.set_material_override(lit);
        node.set_visible(false);
        parent.add_child(&node);
        Self {
            node,
            meshes,
            shown: None,
            used: pouches > 0,
        }
    }

    pub(crate) fn node(&self) -> Gd<MeshInstance3D> {
        self.node.clone()
    }

    pub(crate) fn sync(&mut self, world: &World) {
        let belt = *world.belt();
        if !self.used || self.shown == Some(belt) {
            return;
        }
        if self.shown.is_none_or(|b| b.side != belt.side) {
            self.node.set_mesh(&self.meshes[usize::from(belt.side > 0)]);
            self.node.set_visible(true);
        }
        self.shown = Some(belt);
        let ahead = unit(belt.forward);
        let basis = Basis::from_cols(ahead.cross(Vector3::UP), Vector3::UP, -ahead);
        self.node
            .set_transform(Transform3D::new(basis, metres(belt.pos)));
    }

    /// Shown at `at` while the views warm, then as the world has it.
    pub(crate) fn warm(&mut self, at: Option<Transform3D>) {
        if let Some(t) = at {
            self.node.set_transform(t);
        }
        self.node.set_visible(at.is_some());
        self.shown = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::fixed::Vec3;

    #[test]
    fn the_pouches_stand_on_the_strap() {
        for side in [-1, 1] {
            let mut belt = Belt::new(Vec3::ZERO);
            belt.side = side;
            for slot in 0..game_core::reload::BELT_SLOTS {
                let at = metres(belt.slot(slot));
                let from = at - metres(belt.pos);
                let round = (from.x / ROUND.0).hypot(from.z / ROUND.1);
                assert!((1.05..1.25).contains(&round), "slot {slot}: {round}");
                let stands = pouch_basis(&belt, at);
                assert!((stands.determinant() - 1.0).abs() < 1e-4);
                assert!((stands * Vector3::FORWARD).y > 0.99, "upright");
            }
        }
    }

    #[test]
    fn the_belt_is_small() {
        assert!(build(1, 4).len() / 3 < 600);
    }
}
