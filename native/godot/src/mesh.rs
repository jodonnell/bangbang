//! Building low-poly meshes at load: boxes, capsules, cylinders, spheres, gears, coils and pointed
//! streaks, each with flat normals and a vertex colour, merged into one `ArrayMesh` surface. Every
//! view's geometry is made here once, when the level loads; nothing is built during play.
//!
//! A mesh can carry two more `vec4`s a vertex for its shader ([`MeshBuilder::set_custom`],
//! [`MeshBuilder::commit_custom`]): what each part turns about (`look::clockwork`), or which way a
//! burst's piece flies (`burst.rs`).

use godot::classes::mesh::{ArrayCustomFormat, ArrayFormat, ArrayType, PrimitiveType};
use godot::classes::ArrayMesh;
use godot::obj::{EngineBitfield, EngineEnum};
use godot::prelude::*;

/// A vertex' `CUSTOM0` and `CUSTOM1`.
type Custom = [f32; 8];

/// Accumulates triangles, then makes one `ArrayMesh` surface of them.
#[derive(Debug, Default)]
pub(crate) struct MeshBuilder {
    vertices: Vec<Vector3>,
    normals: Vec<Vector3>,
    colors: Vec<Color>,
    customs: Vec<Custom>,
    /// What the next triangles carry.
    custom: Custom,
}

impl MeshBuilder {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// A triangle `a`, `b`, `c` (clockwise seen from its front, Godot's winding), flat-shaded.
    pub(crate) fn triangle(&mut self, a: Vector3, b: Vector3, c: Vector3, color: Color) {
        self.triangle_colors([a, b, c], [color; 3]);
    }

    /// A triangle (clockwise seen from its front) with a colour per vertex.
    pub(crate) fn triangle_colors(&mut self, t: [Vector3; 3], colors: [Color; 3]) {
        let normal = (t[2] - t[0]).cross(t[1] - t[0]).normalized_or_zero();
        for (v, color) in t.into_iter().zip(colors) {
            self.vertices.push(v);
            self.normals.push(normal);
            self.colors.push(color);
            self.customs.push(self.custom);
        }
    }

    /// What the triangles added from here on carry in `CUSTOM0` and `CUSTOM1` (zeros at first).
    pub(crate) fn set_custom(&mut self, custom0: (Vector3, f32), custom1: (Vector3, f32)) {
        let ((a, aw), (b, bw)) = (custom0, custom1);
        self.custom = [a.x, a.y, a.z, aw, b.x, b.y, b.z, bw];
    }

    /// The triangles added from here on give their own light in `look::clockwork`'s shader (a bulb).
    pub(crate) fn glow(&mut self) {
        self.set_custom((Vector3::ZERO, 0.0), (Vector3::UP, 1.0));
    }

    /// The triangles added from here on turn about `axis` (unit) through `pivot` at `rate`
    /// (rad a second of effects time) in `look::clockwork`'s shader; a rate of 0 stands still.
    pub(crate) fn spin(&mut self, pivot: Vector3, axis: Vector3, rate: f32) {
        self.set_custom((pivot, rate), (axis, 0.0));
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

    /// A sphere as [`MeshBuilder::sphere`]'s, its front cut flat at `front` (local z).
    pub(crate) fn cut_sphere(&mut self, at: Vector3, radius: f32, front: f32, color: Color) {
        let mut ball = Self::new();
        ball.sphere(Vector3::ZERO, radius, 6, 12, color);
        for v in &mut ball.vertices {
            v.z = v.z.max(front);
        }
        self.append(&ball, Transform3D::new(Basis::IDENTITY, at));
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

    /// A regular octahedron of `radius` at `center`, its points along the axes.
    pub(crate) fn octahedron(&mut self, center: Vector3, radius: f32, color: Color) {
        let r = radius;
        let (top, bottom) = (center + Vector3::UP * r, center + Vector3::DOWN * r);
        let ring = [
            center + Vector3::RIGHT * r,
            center + Vector3::BACK * r,
            center + Vector3::LEFT * r,
            center + Vector3::FORWARD * r,
        ];
        for i in 0..4 {
            let (a, b) = (ring[i], ring[(i + 1) % 4]);
            self.triangle(top, a, b, color);
            self.triangle(bottom, b, a, color);
        }
    }

    /// Adds everything in `other`, moved by `t`.
    pub(crate) fn append(&mut self, other: &Self, t: Transform3D) {
        for tri in other.vertices.chunks(3).zip(other.colors.chunks(3)) {
            if let ([a, b, c], [color, ..]) = tri {
                self.triangle(t * *a, t * *b, t * *c, *color);
            }
        }
    }

    /// A gear of `radius` about local z, `thickness` deep and centred on the origin, with `teeth`
    /// teeth, a darker rim behind its hub on both faces.
    pub(crate) fn gear(
        &mut self,
        radius: f32,
        thickness: f32,
        teeth: u32,
        t: Transform3D,
        colors: (Color, Color),
    ) {
        let (body, hub) = colors;
        let h = thickness / 2.0;
        let n = teeth * 4;
        // Each tooth is four steps round: two out, two in.
        let at = |i: u32, z: f32| {
            let r = if i % 4 < 2 { radius } else { radius * 0.8 };
            let a = std::f32::consts::TAU * frac(i % n, n);
            t * Vector3::new(r * a.cos(), r * a.sin(), z)
        };
        let (front, back) = (
            t * Vector3::new(0.0, 0.0, -h),
            t * Vector3::new(0.0, 0.0, h),
        );
        for i in 0..n {
            let (a, b) = (at(i, -h), at(i + 1, -h));
            let (c, d) = (at(i, h), at(i + 1, h));
            self.triangle(front, a, b, body);
            self.triangle(back, d, c, body);
            self.quad([c, d, b, a], body);
        }
        self.tube((h * 1.6, -h * 1.6), (radius * 0.3, radius * 0.3), 6, t, hub);
    }

    /// A coil spring about local z: `turns` turns of `radius` over `length`, centred, a flat
    /// ribbon `wire` wide (seen from both sides only in a shader that doesn't cull).
    pub(crate) fn coil(
        &mut self,
        radius: f32,
        length: f32,
        turns: u32,
        wire: f32,
        t: Transform3D,
        color: Color,
    ) {
        const STEPS: u32 = 7;
        let n = turns * STEPS;
        let at = |i: u32, side: f32| {
            let a = std::f32::consts::TAU * frac(i, STEPS);
            let z = length * (frac(i, n) - 0.5) + side * wire / 2.0;
            t * Vector3::new(radius * a.cos(), radius * a.sin(), z)
        };
        for i in 0..n {
            self.quad(
                [at(i, 1.0), at(i, -1.0), at(i + 1, -1.0), at(i + 1, 1.0)],
                color,
            );
        }
    }

    /// A curved plate standing off an upright cylinder of `radius` about the y axis: `half` radians
    /// either side of `angle` (0 is +x, a quarter turn +z), from height `y0` to `y1`.
    pub(crate) fn plate(
        &mut self,
        radius: f32,
        angle: f32,
        half: f32,
        heights: (f32, f32),
        t: Transform3D,
        color: Color,
    ) {
        const STEPS: u32 = 2;
        let (y0, y1) = heights;
        let at = |i: u32, y: f32| {
            let a = angle - half + 2.0 * half * frac(i, STEPS);
            t * Vector3::new(radius * a.cos(), y, radius * a.sin())
        };
        for i in 0..STEPS {
            self.quad([at(i, y0), at(i + 1, y0), at(i + 1, y1), at(i, y1)], color);
        }
    }

    /// A flat disc of `radius` about local z, facing local -z.
    pub(crate) fn disc(&mut self, radius: f32, sides: u32, t: Transform3D, color: Color) {
        let at = |i: u32| {
            let a = std::f32::consts::TAU * frac(i % sides, sides);
            t * Vector3::new(radius * a.cos(), radius * a.sin(), 0.0)
        };
        for i in 0..sides {
            self.triangle(t.origin, at(i), at(i + 1), color);
        }
    }

    /// One surface of everything added: triangles with normals and colours.
    pub(crate) fn commit(&self) -> Gd<ArrayMesh> {
        let mut mesh = ArrayMesh::new_gd();
        mesh.add_surface_from_arrays(PrimitiveType::TRIANGLES, &self.arrays());
        mesh
    }

    /// As [`MeshBuilder::commit`], with each vertex' `CUSTOM0` and `CUSTOM1` as four floats.
    pub(crate) fn commit_custom(&self) -> Gd<ArrayMesh> {
        let mut arrays = self.arrays();
        let half = |from: usize| -> PackedFloat32Array {
            self.customs
                .iter()
                .flat_map(|c| c[from..from + 4].iter().copied())
                .collect()
        };
        arrays.set(slot(ArrayType::CUSTOM0), &half(0).to_variant());
        arrays.set(slot(ArrayType::CUSTOM1), &half(4).to_variant());
        let rgba = u64::try_from(ArrayCustomFormat::RGBA_FLOAT.ord()).unwrap_or(0);
        let flags = ArrayFormat::try_from_ord(
            (rgba << ArrayFormat::CUSTOM0_SHIFT.ord()) | (rgba << ArrayFormat::CUSTOM1_SHIFT.ord()),
        )
        .unwrap_or_default();
        let mut mesh = ArrayMesh::new_gd();
        mesh.add_surface_from_arrays_ex(PrimitiveType::TRIANGLES, &arrays)
            .flags(flags)
            .done();
        mesh
    }

    fn arrays(&self) -> VarArray {
        let mut arrays = VarArray::new();
        arrays.resize(slot(ArrayType::MAX), &Variant::nil());
        let vertices = PackedVector3Array::from(self.vertices.as_slice());
        let normals = PackedVector3Array::from(self.normals.as_slice());
        let colors = PackedColorArray::from(self.colors.as_slice());
        arrays.set(slot(ArrayType::VERTEX), &vertices.to_variant());
        arrays.set(slot(ArrayType::NORMAL), &normals.to_variant());
        arrays.set(slot(ArrayType::COLOR), &colors.to_variant());
        arrays
    }
}

/// `kind`'s place in a surface's arrays.
fn slot(kind: ArrayType) -> usize {
    usize::try_from(kind.ord()).unwrap_or(0)
}

/// `i / n` as a float, for walking round a ring.
fn frac(i: u32, n: u32) -> f32 {
    #[allow(clippy::cast_precision_loss)] // Small counts.
    let f = i as f32 / n.max(1) as f32;
    f
}
