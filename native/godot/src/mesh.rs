//! Building low-poly placeholder meshes at load: boxes, capsules, cylinders, spheres and pointed
//! streaks, each with flat normals and a vertex colour, merged into one `ArrayMesh` surface. Every
//! view's geometry is made here once, when the level loads; nothing is built during play.

use godot::classes::mesh::{ArrayType, PrimitiveType};
use godot::classes::ArrayMesh;
use godot::prelude::*;

/// Accumulates triangles, then makes one `ArrayMesh` surface of them.
#[derive(Debug, Default)]
pub(crate) struct MeshBuilder {
    vertices: Vec<Vector3>,
    normals: Vec<Vector3>,
    colors: Vec<Color>,
}

impl MeshBuilder {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// A triangle `a`, `b`, `c` (clockwise seen from its front, Godot's winding), flat-shaded.
    pub(crate) fn triangle(&mut self, a: Vector3, b: Vector3, c: Vector3, color: Color) {
        let normal = (c - a).cross(b - a).normalized_or_zero();
        for v in [a, b, c] {
            self.vertices.push(v);
            self.normals.push(normal);
            self.colors.push(color);
        }
    }

    /// A quad `a b c d` (clockwise seen from its front).
    pub(crate) fn quad(&mut self, q: [Vector3; 4], color: Color) {
        self.triangle(q[0], q[1], q[2], color);
        self.triangle(q[0], q[2], q[3], color);
    }

    /// A box between `min` and `max`, transformed by `t`, every face facing out.
    pub(crate) fn cuboid(&mut self, min: Vector3, max: Vector3, t: Transform3D, color: Color) {
        let p = |x: bool, y: bool, z: bool| {
            t * Vector3::new(
                if x { max.x } else { min.x },
                if y { max.y } else { min.y },
                if z { max.z } else { min.z },
            )
        };
        let (f, tr) = (false, true);
        // Each face clockwise from outside.
        self.quad(
            [p(f, f, tr), p(f, tr, tr), p(tr, tr, tr), p(tr, f, tr)],
            color,
        ); // +z
        self.quad([p(tr, f, f), p(tr, tr, f), p(f, tr, f), p(f, f, f)], color); // -z
        self.quad(
            [p(tr, f, tr), p(tr, tr, tr), p(tr, tr, f), p(tr, f, f)],
            color,
        ); // +x
        self.quad([p(f, f, f), p(f, tr, f), p(f, tr, tr), p(f, f, tr)], color); // -x
        self.quad(
            [p(f, tr, tr), p(f, tr, f), p(tr, tr, f), p(tr, tr, tr)],
            color,
        ); // +y
        self.quad([p(f, f, f), p(f, f, tr), p(tr, f, tr), p(tr, f, f)], color); // -y
    }

    /// A box of `size` centred at `center`, rotated by `basis` about its centre.
    pub(crate) fn block(&mut self, center: Vector3, size: Vector3, basis: Basis, color: Color) {
        let half = size * 0.5;
        self.cuboid(-half, half, Transform3D::new(basis, center), color);
    }

    /// A tapered tube along local -z, from `z0` to `z1` (z0 > z1, so it points along -z) with
    /// radii `r0` and `r1`, capped, `sides` around, transformed by `t`.
    pub(crate) fn tube(
        &mut self,
        ends: (f32, f32),
        radii: (f32, f32),
        sides: u32,
        t: Transform3D,
        color: Color,
    ) {
        let (z0, z1) = ends;
        let (r0, r1) = radii;
        let ring = |r: f32, z: f32, i: u32| {
            let a = std::f32::consts::TAU * frac(i, sides);
            t * Vector3::new(r * a.cos(), r * a.sin(), z)
        };
        let (c0, c1) = (
            t * Vector3::new(0.0, 0.0, z0),
            t * Vector3::new(0.0, 0.0, z1),
        );
        for i in 0..sides {
            let j = (i + 1) % sides;
            let (a0, b0, a1, b1) = (
                ring(r0, z0, i),
                ring(r0, z0, j),
                ring(r1, z1, i),
                ring(r1, z1, j),
            );
            self.quad([a0, b0, b1, a1], color);
            self.triangle(c0, b0, a0, color);
            self.triangle(c1, a1, b1, color);
        }
    }

    /// A low-poly sphere (`rings` bands of `sides`) of `radius` at `center`.
    pub(crate) fn sphere(
        &mut self,
        center: Vector3,
        radius: f32,
        rings: u32,
        sides: u32,
        color: Color,
    ) {
        let point = |ring: u32, side: u32| {
            let lat = std::f32::consts::PI * frac(ring, rings);
            let lon = std::f32::consts::TAU * frac(side, sides);
            center + Vector3::new(lat.sin() * lon.cos(), lat.cos(), lat.sin() * lon.sin()) * radius
        };
        for r in 0..rings {
            for s in 0..sides {
                let (a, b) = (point(r, s), point(r, s + 1));
                let (c, d) = (point(r + 1, s + 1), point(r + 1, s));
                if r == 0 {
                    self.triangle(a, d, c, color);
                } else if r + 1 == rings {
                    self.triangle(a, d, b, color);
                } else {
                    self.quad([a, d, c, b], color);
                }
            }
        }
    }

    /// An upright capsule (along y) from `bottom` to `top` (the ends of its axis) of `radius`.
    pub(crate) fn capsule(
        &mut self,
        bottom: Vector3,
        top: Vector3,
        radius: f32,
        sides: u32,
        color: Color,
    ) {
        let up = Basis::from_cols(Vector3::RIGHT, Vector3::BACK, Vector3::DOWN);
        // The tube's -z runs up from `bottom`.
        let length = top.y - bottom.y;
        self.tube(
            (0.0, -length),
            (radius, radius),
            sides,
            Transform3D::new(up, bottom),
            color,
        );
        self.sphere(top, radius, 4, sides, color);
        self.sphere(bottom, radius, 4, sides, color);
    }

    /// A pointed streak along local +z: a tip at `z = -nose`, widest (radius 1) at 0, a point at
    /// `z = 1`. Scaled per instance into a bullet and its trail. `head` colours the front half,
    /// `tail` the back.
    pub(crate) fn streak(&mut self, nose: f32, sides: u32, head: Color, tail: Color) {
        let ring = |i: u32| {
            let a = std::f32::consts::TAU * frac(i, sides);
            Vector3::new(a.cos(), a.sin(), 0.0)
        };
        let (front, back) = (Vector3::new(0.0, 0.0, -nose), Vector3::new(0.0, 0.0, 1.0));
        for i in 0..sides {
            let (a, b) = (ring(i), ring(i + 1));
            self.triangle(front, a, b, head);
            self.triangle(back, b, a, tail);
        }
    }

    /// One surface of everything added: triangles with normals and colours.
    pub(crate) fn commit(&self) -> Gd<ArrayMesh> {
        let slot = |kind: ArrayType| usize::try_from(kind.ord()).unwrap_or(0);
        let mut arrays = VarArray::new();
        arrays.resize(slot(ArrayType::MAX), &Variant::nil());
        let vertices = PackedVector3Array::from(self.vertices.as_slice());
        let normals = PackedVector3Array::from(self.normals.as_slice());
        let colors = PackedColorArray::from(self.colors.as_slice());
        arrays.set(slot(ArrayType::VERTEX), &vertices.to_variant());
        arrays.set(slot(ArrayType::NORMAL), &normals.to_variant());
        arrays.set(slot(ArrayType::COLOR), &colors.to_variant());
        let mut mesh = ArrayMesh::new_gd();
        mesh.add_surface_from_arrays(PrimitiveType::TRIANGLES, &arrays);
        mesh
    }
}

/// `i / n` as a float, for walking round a ring.
fn frac(i: u32, n: u32) -> f32 {
    #[allow(clippy::cast_precision_loss)] // Small counts.
    let f = i as f32 / n.max(1) as f32;
    f
}
