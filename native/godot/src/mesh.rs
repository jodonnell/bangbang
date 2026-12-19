//! Building low-poly meshes at load: boxes, capsules, cylinders, spheres, gears, coils and pointed
//! streaks, each with a vertex colour, merged into one indexed `ArrayMesh` surface (vertices alike
//! in everything are shared). Round sides (tubes, spheres, plates) have smooth normals, so
//! `look::light`'s highlights run round them; everything else is flat. Every view's geometry is
//! made here once, when the level loads; nothing is built during play.
//!
//! A mesh can carry two more `vec4`s a vertex for its shader ([`MeshBuilder::set_custom`],
//! [`MeshBuilder::commit_custom`]): what each part turns about (`look::clockwork`), or which way a
//! burst's piece flies (`burst.rs`).

use std::collections::HashMap;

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
    /// Texture coordinates, in the surface only once one is not zero ([`MeshBuilder::set_uvs`]).
    uvs: Vec<Vector2>,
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
            self.vertex(v, normal, color);
        }
    }

    /// One vertex of a triangle (three calls make one, clockwise seen from its front).
    pub(crate) fn vertex(&mut self, at: Vector3, normal: Vector3, color: Color) {
        self.vertices.push(at);
        self.normals.push(normal);
        self.colors.push(color);
        self.customs.push(self.custom);
        self.uvs.push(Vector2::ZERO);
    }

    /// A quad `a b c d` (clockwise seen from its front) with a normal per corner; a corner that
    /// meets its neighbour (a sphere's pole) leaves one triangle.
    pub(crate) fn smooth_quad(&mut self, q: [(Vector3, Vector3); 4], color: Color) {
        for t in [[0, 1, 2], [0, 2, 3]] {
            let [a, b, c] = t.map(|i| q[i].0);
            if (b - a).cross(c - a).length_squared() < 1e-16 {
                continue;
            }
            for i in t {
                self.vertex(q[i].0, q[i].1, color);
            }
        }
    }

    /// Gives the last `uvs.len()` vertices their texture coordinates, in the order they were added.
    pub(crate) fn set_uvs(&mut self, uvs: &[Vector2]) {
        let from = self.uvs.len().saturating_sub(uvs.len());
        self.uvs[from..].copy_from_slice(uvs);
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
            // Round the side the normal leans with the taper.
            let lean = (r0 - r1) / (z0 - z1).abs().max(1e-6);
            let normal = |i: u32| {
                let a = std::f32::consts::TAU * frac(i, sides);
                (t.basis * Vector3::new(a.cos(), a.sin(), -lean)).normalized_or_zero()
            };
            let (na, nb) = (normal(i), normal(j));
            self.smooth_quad([(a0, na), (b0, nb), (b1, nb), (a1, na)], color);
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
            let lon = std::f32::consts::TAU * frac(side % sides, sides);
            let out = Vector3::new(lat.sin() * lon.cos(), lat.cos(), lat.sin() * lon.sin());
            (center + out * radius, out)
        };
        for r in 0..rings {
            for s in 0..sides {
                self.smooth_quad(
                    [
                        point(r, s),
                        point(r + 1, s),
                        point(r + 1, s + 1),
                        point(r, s + 1),
                    ],
                    color,
                );
            }
        }
    }

    /// A rivet's head: a low dome of `radius` at `at`, standing out along `out` (unit).
    pub(crate) fn rivet(&mut self, at: Vector3, out: Vector3, radius: f32, color: Color) {
        const SIDES: u8 = 6;
        let basis = Basis::looking_at(out);
        let rim = |i: u8| {
            let a = std::f32::consts::TAU * f32::from(i % SIDES) / f32::from(SIDES);
            let way = basis * Vector3::new(a.cos(), a.sin(), 0.0);
            (at + way * radius, (way + out * 0.4).normalized_or_zero())
        };
        for i in 0..SIDES {
            for (p, n) in [(at + out * radius * 0.7, out), rim(i), rim(i + 1)] {
                self.vertex(p, n, color);
            }
        }
    }

    /// A sphere as [`MeshBuilder::sphere`]'s, its front cut flat at `front` (local z).
    pub(crate) fn cut_sphere(&mut self, at: Vector3, radius: f32, front: f32, color: Color) {
        let mut ball = Self::new();
        ball.sphere(Vector3::ZERO, radius, 10, 18, color);
        for v in &mut ball.vertices {
            v.z = v.z.max(front);
        }
        self.append(&ball, Transform3D::new(Basis::IDENTITY, at));
    }

    /// A round wire of radius `wire` bent about local z at `radius`, from angle `arc.0` to `arc.1`
    /// (radians, 0 is +x) in `steps`, its ends open.
    pub(crate) fn hoop(
        &mut self,
        (radius, wire): (f32, f32),
        arc: (f32, f32),
        steps: u32,
        t: Transform3D,
        color: Color,
    ) {
        const ROUND: u32 = 10;
        let at = |i: u32, j: u32| {
            let along = arc.0 + (arc.1 - arc.0) * frac(i, steps);
            let about = std::f32::consts::TAU * frac(j % ROUND, ROUND);
            let out = Vector3::new(along.cos(), along.sin(), 0.0);
            let n = out * about.cos() + Vector3::BACK * about.sin();
            (
                t * (out * radius + n * wire),
                (t.basis * n).normalized_or_zero(),
            )
        };
        for i in 0..steps {
            for j in 0..ROUND {
                self.smooth_quad(
                    [at(i, j), at(i, j + 1), at(i + 1, j + 1), at(i + 1, j)],
                    color,
                );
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
    /// `z = 1`. Scaled per instance into a bullet and its trail. Its colours run through `colors`:
    /// the tip, the widest part, the back.
    pub(crate) fn streak(&mut self, nose: f32, sides: u32, colors: [Color; 3]) {
        let [head, middle, tail] = colors;
        let ring = |i: u32| {
            let a = std::f32::consts::TAU * frac(i, sides);
            Vector3::new(a.cos(), a.sin(), 0.0)
        };
        let (front, back) = (Vector3::new(0.0, 0.0, -nose), Vector3::new(0.0, 0.0, 1.0));
        for i in 0..sides {
            let (a, b) = (ring(i), ring(i + 1));
            self.triangle_colors([front, a, b], [head, middle, middle]);
            self.triangle_colors([back, b, a], [tail, middle, middle]);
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

    /// A quad whose front is the side its normals point to, whichever way its corners run.
    fn facing_quad(&mut self, q: [(Vector3, Vector3); 4], color: Color) {
        let (a, b, c) = (q[0].0, q[1].0, q[2].0);
        let front = (c - a).cross(b - a) + (q[3].0 - a).cross(c - a);
        let out = q.iter().fold(Vector3::ZERO, |sum, (_, n)| sum + *n);
        let q = if front.dot(out) < 0.0 {
            [q[0], q[3], q[2], q[1]]
        } else {
            q
        };
        self.smooth_quad(q, color);
    }

    /// `outline` (anticlockwise seen from local +z, hollows allowed) drawn out along local z from
    /// `ends.0` back to `ends.1` (less), its edges at each end cut back by `bevels`. Corners of the
    /// outline blunter than about 35 degrees are smooth, and a bevel's normals run from the side's
    /// to the end's, so it shines as a rounded edge.
    pub(crate) fn extrude(
        &mut self,
        outline: &[Vector2],
        ends: (f32, f32),
        bevels: (f32, f32),
        t: Transform3D,
        color: Color,
    ) {
        let n = outline.len();
        let edge = |i: usize| outline[(i + 1) % n] - outline[i % n];
        let out = |i: usize| {
            let e = edge(i);
            Vector2::new(e.y, -e.x).normalized_or_zero()
        };
        // The normal of edge `i` at its corner `j`: shared with the edge it meets there, the longer
        // one's for the most part, where the corner is blunt.
        let normal = |i: usize, j: usize| {
            let other = if i % n == j % n { i + n - 1 } else { i + 1 };
            let (a, b) = (out(i), out(other));
            if a.dot(b) < 0.82 {
                return a;
            }
            let weight = |i: usize| edge(i).length_squared();
            (a * weight(i) + b * weight(other)).normalized_or_zero()
        };
        // Corner `i` moved in by `bevel` from both its edges.
        let inset = |i: usize, bevel: f32| {
            let (a, b) = (out(i + n - 1), out(i));
            outline[i % n] - (a + b) * (bevel / (1.0 + a.dot(b)).max(0.3))
        };
        let place = |p: Vector2, z: f32| t * Vector3::new(p.x, p.y, z);
        let turn = |v: Vector3| (t.basis * v).normalized_or_zero();
        let caps = [
            (ends.0, ends.0 - bevels.0, bevels.0, 1.0),
            (ends.1, ends.1 + bevels.1, bevels.1, -1.0),
        ];
        for i in 0..n {
            let (a, b) = (outline[i], outline[(i + 1) % n]);
            let (na, nb) = (normal(i, i), normal(i, i + 1));
            let (na, nb) = (
                turn(Vector3::new(na.x, na.y, 0.0)),
                turn(Vector3::new(nb.x, nb.y, 0.0)),
            );
            let (z0, z1) = (caps[0].1, caps[1].1);
            self.facing_quad(
                [
                    (place(a, z0), na),
                    (place(b, z0), nb),
                    (place(b, z1), nb),
                    (place(a, z1), na),
                ],
                color,
            );
            for (end, side, bevel, way) in caps {
                if bevel > 0.0 {
                    let cap = turn(Vector3::new(0.0, 0.0, way));
                    self.facing_quad(
                        [
                            (place(a, side), na),
                            (place(b, side), nb),
                            (place(inset(i + 1, bevel), end), cap),
                            (place(inset(i, bevel), end), cap),
                        ],
                        color,
                    );
                }
            }
        }
        for (end, _, bevel, way) in caps {
            let face: Vec<Vector2> = (0..n).map(|i| inset(i, bevel)).collect();
            let cap = turn(Vector3::new(0.0, 0.0, way));
            for [a, b, c] in triangulate(&face) {
                let (b, c) = if way > 0.0 { (c, b) } else { (b, c) };
                for p in [a, b, c] {
                    self.vertex(place(p, end), cap, color);
                }
            }
        }
    }

    /// A shape turned about local z: `profile`'s (z, radius) points joined in order, facing out
    /// where they run towards -z, in where they run back (a bore). Blunt corners are smooth.
    pub(crate) fn lathe(
        &mut self,
        profile: &[(f32, f32)],
        sides: u32,
        t: Transform3D,
        color: Color,
    ) {
        let out = |i: usize| {
            let (a, b) = (profile[i], profile[i + 1]);
            Vector2::new(b.1 - a.1, a.0 - b.0).normalized_or_zero()
        };
        let last = profile.len().saturating_sub(1);
        let blend = |i: usize, other: Option<usize>| {
            let n = out(i);
            match other.map(out) {
                Some(m) if n.dot(m) > 0.82 => (n + m).normalized_or_zero(),
                _ => n,
            }
        };
        for i in 0..last {
            let normals = [
                blend(i, i.checked_sub(1)),
                blend(i, (i + 1 < last).then_some(i + 1)),
            ];
            let at = |side: u32, end: usize| {
                let a = std::f32::consts::TAU * frac(side % sides, sides);
                let (way, (z, r), n) = (
                    Vector3::new(a.cos(), a.sin(), 0.0),
                    profile[i + end],
                    normals[end],
                );
                (
                    t * (way * r + Vector3::new(0.0, 0.0, z)),
                    (t.basis * (way * n.y + Vector3::new(0.0, 0.0, n.x))).normalized_or_zero(),
                )
            };
            for s in 0..sides {
                self.facing_quad([at(s, 0), at(s + 1, 0), at(s + 1, 1), at(s, 1)], color);
            }
        }
    }

    /// How many vertices there are so far, for [`MeshBuilder::map_box`].
    pub(crate) fn len(&self) -> usize {
        self.vertices.len()
    }

    /// Lays a texture over the triangles added since `from`, seen square on from the side of
    /// `frame` each faces most: its x along the frame's -z (along x, on the ends), its middle at
    /// the frame's origin, `span` metres of it. `CUSTOM0` gets the way its x runs, and `layer`.
    pub(crate) fn map_box(
        &mut self,
        from: usize,
        frame: Transform3D,
        span: (f32, f32),
        layer: f32,
    ) {
        let inverse = frame.affine_inverse();
        for i in (from..self.vertices.len().saturating_sub(2)).step_by(3) {
            let p = [0, 1, 2].map(|k| inverse * self.vertices[i + k]);
            let n = (p[2] - p[0]).cross(p[1] - p[0]);
            let m = n.abs();
            // The face it lies nearest to, and the way the texture's y runs on it.
            let (face, across) = if m.y > m.x && m.y > m.z {
                (Vector3::new(0.0, n.y.signum(), 0.0), Vector3::LEFT)
            } else if m.x >= m.z {
                (Vector3::new(n.x.signum(), 0.0, 0.0), Vector3::UP)
            } else {
                (Vector3::new(0.0, 0.0, n.z.signum()), Vector3::UP)
            };
            let along = across.cross(face);
            let way = (frame.basis * along).normalized_or_zero();
            for (k, p) in p.iter().enumerate() {
                self.uvs[i + k] =
                    Vector2::new(p.dot(along) / span.0 + 0.5, p.dot(across) / span.1 + 0.5);
                self.customs[i + k][..4].copy_from_slice(&[way.x, way.y, way.z, layer]);
            }
        }
    }

    /// Adds everything in `other`, moved by `t`.
    pub(crate) fn append(&mut self, other: &Self, t: Transform3D) {
        // Normals by the inverse transpose, so a squashed copy's stay upright on its surface.
        let turn = t.basis.inverse().transposed();
        for ((v, n), color) in other.vertices.iter().zip(&other.normals).zip(&other.colors) {
            self.vertex(t * *v, (turn * *n).normalized_or_zero(), *color);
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
        const STEPS: u32 = 4;
        let (y0, y1) = heights;
        let at = |i: u32, y: f32| {
            let a = angle - half + 2.0 * half * frac(i, STEPS);
            let out = Vector3::new(a.cos(), 0.0, a.sin());
            (
                t * (out * radius + Vector3::UP * y),
                (t.basis * out).normalized_or_zero(),
            )
        };
        for i in 0..STEPS {
            self.smooth_quad([at(i, y0), at(i + 1, y0), at(i + 1, y1), at(i, y1)], color);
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

    /// Darkens every vertex so far by `open` (0 dark to 1 as it is) at its place and normal: the
    /// shade where parts meet. A colour's gloss stays.
    pub(crate) fn shade(&mut self, open: impl Fn(Vector3, Vector3) -> f32) {
        for ((color, at), normal) in self
            .colors
            .iter_mut()
            .zip(&self.vertices)
            .zip(&self.normals)
        {
            let k = open(*at, *normal).clamp(0.0, 1.0);
            *color = Color::from_rgba(color.r * k, color.g * k, color.b * k, color.a);
        }
    }

    /// One surface of everything added: triangles with normals and colours.
    pub(crate) fn commit(&self) -> Gd<ArrayMesh> {
        let (kept, index) = self.weld();
        let mut mesh = ArrayMesh::new_gd();
        mesh.add_surface_from_arrays(PrimitiveType::TRIANGLES, &self.arrays(&kept, &index));
        mesh
    }

    /// As [`MeshBuilder::commit`], with each vertex' `CUSTOM0` and `CUSTOM1` as four floats.
    pub(crate) fn commit_custom(&self) -> Gd<ArrayMesh> {
        let (kept, index) = self.weld();
        let mut arrays = self.arrays(&kept, &index);
        let half = |from: usize| -> PackedFloat32Array {
            kept.iter()
                .flat_map(|&i| self.customs[i][from..from + 4].iter().copied())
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

    /// The vertices that differ from every one before them, and each triangle corner's place among
    /// them.
    fn weld(&self) -> (Vec<usize>, Vec<i32>) {
        let mut seen: HashMap<[u32; 20], i32> = HashMap::with_capacity(self.vertices.len());
        let mut kept = Vec::new();
        let mut index = Vec::with_capacity(self.vertices.len());
        for i in 0..self.vertices.len() {
            let (v, n, c, uv) = (
                self.vertices[i],
                self.normals[i],
                self.colors[i],
                self.uvs[i],
            );
            let mut key = [0_u32; 20];
            let values = [v.x, v.y, v.z, n.x, n.y, n.z, c.r, c.g, c.b, c.a, uv.x, uv.y];
            for (k, value) in key.iter_mut().zip(values.iter().chain(&self.customs[i])) {
                *k = value.to_bits();
            }
            index.push(*seen.entry(key).or_insert_with(|| {
                kept.push(i);
                i32::try_from(kept.len() - 1).unwrap_or(i32::MAX)
            }));
        }
        (kept, index)
    }

    fn arrays(&self, kept: &[usize], index: &[i32]) -> VarArray {
        let mut arrays = VarArray::new();
        arrays.resize(slot(ArrayType::MAX), &Variant::nil());
        let vertices: PackedVector3Array = kept.iter().map(|&i| self.vertices[i]).collect();
        let normals: PackedVector3Array = kept.iter().map(|&i| self.normals[i]).collect();
        let colors: PackedColorArray = kept.iter().map(|&i| self.colors[i]).collect();
        arrays.set(slot(ArrayType::VERTEX), &vertices.to_variant());
        arrays.set(slot(ArrayType::NORMAL), &normals.to_variant());
        arrays.set(slot(ArrayType::COLOR), &colors.to_variant());
        if self.uvs.iter().any(|uv| *uv != Vector2::ZERO) {
            let uvs: PackedVector2Array = kept.iter().map(|&i| self.uvs[i]).collect();
            arrays.set(slot(ArrayType::TEX_UV), &uvs.to_variant());
        }
        let index = PackedInt32Array::from(index);
        arrays.set(slot(ArrayType::INDEX), &index.to_variant());
        arrays
    }
}

/// `points` (x, y, how far back its corner is cut) as an outline with its corners rounded.
pub(crate) fn rounded(points: &[(f32, f32, f32)]) -> Vec<Vector2> {
    const STEPS: u8 = 3;
    let n = points.len();
    let at = |i: usize| Vector2::new(points[i % n].0, points[i % n].1);
    let mut outline = Vec::with_capacity(n * 4);
    for (i, &(.., cut)) in points.iter().enumerate() {
        let corner = at(i);
        if cut <= 0.0 {
            outline.push(corner);
            continue;
        }
        let toward = |other: Vector2| corner + (other - corner).normalized_or_zero() * cut;
        let (a, b) = (toward(at(i + n - 1)), toward(at(i + 1)));
        for k in 0..=STEPS {
            let t = f32::from(k) / f32::from(STEPS);
            outline.push(a.lerp(corner, t).lerp(corner.lerp(b, t), t));
        }
    }
    outline
}

/// Twice the area of `a b c`, positive anticlockwise.
fn doubled_area(a: Vector2, b: Vector2, c: Vector2) -> f32 {
    (b - a).cross(c - a)
}

/// The triangles (anticlockwise) that fill `outline` (anticlockwise, not crossing itself), cutting
/// one ear after another.
fn triangulate(outline: &[Vector2]) -> Vec<[Vector2; 3]> {
    let mut left = outline.to_vec();
    let mut triangles = Vec::with_capacity(left.len());
    while left.len() > 3 {
        let n = left.len();
        let corner = |i: usize| [left[(i + n - 1) % n], left[i], left[(i + 1) % n]];
        let ear = (0..n).find(|&i| {
            let [a, b, c] = corner(i);
            doubled_area(a, b, c) > 0.0
                && left.iter().all(|&p| {
                    p == a
                        || p == b
                        || p == c
                        || doubled_area(a, b, p) < 0.0
                        || doubled_area(b, c, p) < 0.0
                        || doubled_area(c, a, p) < 0.0
                })
        });
        // No ear: corners in a line, which leave nothing to fill.
        let i = ear.unwrap_or(0);
        if ear.is_some() {
            triangles.push(corner(i));
        }
        left.remove(i);
    }
    if let [a, b, c] = left[..] {
        triangles.push([a, b, c]);
    }
    triangles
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

#[cfg(test)]
mod tests {
    use super::*;

    fn area(triangles: &[[Vector2; 3]]) -> f32 {
        triangles
            .iter()
            .map(|[a, b, c]| doubled_area(*a, *b, *c) / 2.0)
            .sum()
    }

    #[test]
    fn a_hollow_outline_is_filled_without_its_hollow() {
        // A C: 3 by 3 with a 2 by 1 bite out of its right side.
        let c = [
            (0.0, 0.0),
            (3.0, 0.0),
            (3.0, 1.0),
            (1.0, 1.0),
            (1.0, 2.0),
            (3.0, 2.0),
            (3.0, 3.0),
            (0.0, 3.0),
        ]
        .map(|(x, y)| Vector2::new(x, y));
        let triangles = triangulate(&c);
        assert_eq!(triangles.len(), 6);
        assert!((area(&triangles) - 7.0).abs() < 1e-4);
        let bite = Vector2::new(2.0, 1.5);
        assert!(triangles.iter().all(|[a, b, c]| {
            doubled_area(*a, *b, bite) < 0.0
                || doubled_area(*b, *c, bite) < 0.0
                || doubled_area(*c, *a, bite) < 0.0
        }));
    }

    #[test]
    fn every_face_of_an_extrusion_looks_out() {
        let square =
            [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| Vector2::new(x, y));
        let mut b = MeshBuilder::new();
        b.extrude(
            &square,
            (1.0, -1.0),
            (0.2, 0.0),
            Transform3D::IDENTITY,
            Color::WHITE,
        );
        // 4 sides, 4 bevels, 2 ends, two triangles each.
        assert_eq!(b.vertices.len(), 60);
        for t in b.vertices.chunks(3) {
            let front = (t[2] - t[0]).cross(t[1] - t[0]);
            assert!(front.dot(t[0] + t[1] + t[2]) > 0.0, "{t:?}");
        }
    }

    #[test]
    fn a_texture_runs_along_the_gun_on_its_sides() {
        let mut b = MeshBuilder::new();
        b.block(Vector3::ZERO, Vector3::ONE, Basis::IDENTITY, Color::WHITE);
        b.map_box(0, Transform3D::IDENTITY, (1.0, 1.0), 2.0);
        for (i, n) in b.normals.iter().enumerate() {
            let way = Vector3::new(b.customs[i][0], b.customs[i][1], b.customs[i][2]);
            assert!(way.dot(*n).abs() < 1e-6 && (way.length() - 1.0).abs() < 1e-6);
            if n.x.abs() > 0.5 {
                assert!(way.z.abs() > 0.99, "along the gun on its sides");
            }
        }
        assert!(b.uvs.iter().all(|uv| (0.0..=1.0).contains(&uv.x)));
    }
}
