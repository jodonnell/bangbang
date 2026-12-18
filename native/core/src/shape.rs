//! Collision shapes and swept tests: where along a moving point's path it first touches a box, a
//! sphere or a capsule. Bullets use these per step, so nothing tunnels however far a step jumps.
//!
//! A sweep is the segment from `p0` to `p1`. A hit is reported as the fraction of the way along it,
//! in units of [`SWEEP_ONE`] (0 = at `p0`, `SWEEP_ONE` = at `p1`); a segment that starts inside the
//! shape hits at 0. Fractions are rounded toward `p0` (the square roots behind them round up), so a
//! reported contact errs early, by a rounding step at most, rather than late.
//!
//! Ranges: all maths is integer, in 128 bits. It is exact for one segment up to
//! [`MAX_SWEEP_MM`] long against shapes up to [`MAX_SHAPE_MM`] across (radius and capsule
//! length), anywhere within [`crate::fixed::MAX_COORD`]. Longer paths are swept in pieces by the
//! caller (see `bullet`).

use crate::fixed::{isqrt_wide, Vec3};

/// One whole segment, as a sweep fraction.
pub const SWEEP_ONE: u32 = 1 << 16;
/// The longest segment one sweep takes (about 16 m).
pub const MAX_SWEEP_MM: i32 = 1 << 14;
/// The largest radius or capsule length a sweep is exact for (about 4 m).
pub const MAX_SHAPE_MM: i32 = 1 << 12;

/// An axis-aligned box, with `min <= max` on every axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    /// A box from two opposite corners, in any order.
    #[must_use]
    pub fn new(a: Vec3, b: Vec3) -> Self {
        Self {
            min: Vec3::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)),
            max: Vec3::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)),
        }
    }

    /// A box from its centre and half its size on each axis.
    #[must_use]
    pub fn from_center(center: Vec3, half: Vec3) -> Self {
        Self::new(center - half, center + half)
    }

    #[must_use]
    pub fn contains(&self, p: Vec3) -> bool {
        (self.min.x..=self.max.x).contains(&p.x)
            && (self.min.y..=self.max.y).contains(&p.y)
            && (self.min.z..=self.max.z).contains(&p.z)
    }

    /// Whether the two (closed) boxes share a point.
    #[must_use]
    pub fn overlaps(&self, o: &Self) -> bool {
        self.min.x <= o.max.x
            && o.min.x <= self.max.x
            && self.min.y <= o.max.y
            && o.min.y <= self.max.y
            && self.min.z <= o.max.z
            && o.min.z <= self.max.z
    }

    /// The same box, `by` mm bigger on every side (square corners): sweeping a ball of radius
    /// `by` against the box is about sweeping its centre against this.
    #[must_use]
    pub fn grown(&self, by: i32) -> Self {
        let d = Vec3::new(by, by, by);
        Self {
            min: self.min - d,
            max: self.max + d,
        }
    }
}

/// A round shape that bullets can hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shape {
    Sphere {
        center: Vec3,
        radius: i32,
    },
    /// Every point within `radius` of the segment from `a` to `b`.
    Capsule {
        a: Vec3,
        b: Vec3,
        radius: i32,
    },
}

impl Shape {
    /// The same shape, `by` mm fatter: sweeping a ball of radius `by` against a shape is sweeping
    /// its centre against the shape grown by `by`.
    #[must_use]
    pub fn grown(self, by: i32) -> Self {
        match self {
            Self::Sphere { center, radius } => Self::Sphere {
                center,
                radius: radius + by,
            },
            Self::Capsule { a, b, radius } => Self::Capsule {
                a,
                b,
                radius: radius + by,
            },
        }
    }

    /// How far `p` is from the shape's core (the sphere's centre, the capsule's axis segment), in
    /// mm, rounded down. `p` is inside the shape when this is at most the radius.
    #[must_use]
    pub fn core_distance(&self, p: Vec3) -> i32 {
        match *self {
            Self::Sphere { center, .. } => (p - center).length(),
            Self::Capsule { a, b, .. } => {
                let (u, m) = (sub(wide(b), wide(a)), sub(wide(p), wide(a)));
                let (uu, mu) = (dot(u, u), dot(m, u));
                // Squared distance to the closest point a + u·t, t = mu/uu clamped to [0, 1],
                // scaled by uu² so it stays an integer.
                let sq = if uu == 0 || mu <= 0 {
                    dot(m, m)
                } else if mu >= uu {
                    let e = sub(wide(p), wide(b));
                    dot(e, e)
                } else {
                    let off = [
                        m[0] * uu - u[0] * mu,
                        m[1] * uu - u[1] * mu,
                        m[2] * uu - u[2] * mu,
                    ];
                    (dot(off, off) / uu) / uu
                };
                let d = isqrt_wide(u128::try_from(sq).unwrap_or(0));
                i32::try_from(d).unwrap_or(i32::MAX)
            }
        }
    }

    /// The point of the shape's core (the sphere's centre, the capsule's axis segment) nearest
    /// `p`, rounded to the millimetre: `p` minus it is the outward normal at a surface point `p`.
    #[must_use]
    pub fn nearest_core_point(&self, p: Vec3) -> Vec3 {
        match *self {
            Self::Sphere { center, .. } => center,
            Self::Capsule { a, b, .. } => {
                let u = b - a;
                let uu = i64::try_from(u.length_sq()).unwrap_or(i64::MAX);
                let mu = (p - a).dot(u);
                if uu == 0 || mu <= 0 {
                    a
                } else if mu >= uu {
                    b
                } else {
                    Vec3::lerp(a, b, mu, uu)
                }
            }
        }
    }

    /// The smallest box around the shape. A sweep that misses it misses the shape: it is the
    /// reject [`Shape::sweep`] starts with (the segment's box grown by the radius against the
    /// core's box), turned round so it can be computed once per shape.
    #[must_use]
    pub fn bounds(&self) -> Aabb {
        match *self {
            Self::Sphere { center, radius } => Aabb::new(center, center).grown(radius),
            Self::Capsule { a, b, radius } => Aabb::new(a, b).grown(radius),
        }
    }

    /// The radius around the core.
    #[must_use]
    pub fn radius(&self) -> i32 {
        match *self {
            Self::Sphere { radius, .. } | Self::Capsule { radius, .. } => radius,
        }
    }

    /// Where the segment `p0`→`p1` first touches the shape, as a sweep fraction.
    #[must_use]
    pub fn sweep(&self, p0: Vec3, p1: Vec3) -> Option<u32> {
        match *self {
            Self::Sphere { center, radius } => sweep_sphere(p0, p1, center, radius),
            Self::Capsule { a, b, radius } => sweep_capsule(p0, p1, a, b, radius),
        }
    }
}

fn wide(v: Vec3) -> [i128; 3] {
    [v.x.into(), v.y.into(), v.z.into()]
}

fn dot(a: [i128; 3], b: [i128; 3]) -> i128 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: [i128; 3], b: [i128; 3]) -> [i128; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// The square root rounded up, so a contact time computed from it is never late.
fn ceil_sqrt(v: i128) -> i128 {
    let u = u128::try_from(v).unwrap_or(0);
    let s = isqrt_wide(u);
    let s = if s * s < u { s + 1 } else { s };
    i128::try_from(s).unwrap_or(i128::MAX)
}

/// `num / den` (with `0 <= num <= den`, `den > 0`) as a sweep fraction, rounded down.
fn fraction(num: i128, den: i128) -> u32 {
    let f = num * i128::from(SWEEP_ONE) / den;
    u32::try_from(f.clamp(0, i128::from(SWEEP_ONE))).unwrap_or(SWEEP_ONE)
}

/// Where the segment `p0`→`p1` first enters `aabb` (slab test, exact rationals).
///
/// A segment whose bounding box misses `aabb` can't touch it, so that is checked first: six
/// compares instead of the slab test's 128-bit products, and the answer for almost every pair of
/// a bullet and a box. The result is exactly [`sweep_box_slab`]'s.
#[must_use]
pub fn sweep_box(p0: Vec3, p1: Vec3, aabb: &Aabb) -> Option<u32> {
    if !Aabb::new(p0, p1).overlaps(aabb) {
        return None;
    }
    sweep_box_slab(p0, p1, aabb)
}

/// The slab test alone, for any segment: [`sweep_box`] without its cheap reject (the reference it
/// is tested against).
#[must_use]
pub fn sweep_box_slab(p0: Vec3, p1: Vec3, aabb: &Aabb) -> Option<u32> {
    let (p, q) = (wide(p0), wide(p1));
    let (lo, hi) = (wide(aabb.min), wide(aabb.max));
    // Entry and exit times as fractions num/den with den > 0, starting with the whole segment.
    let (mut enter_n, mut enter_d) = (0_i128, 1_i128);
    let (mut exit_n, mut exit_d) = (1_i128, 1_i128);
    for i in 0..3 {
        let d = q[i] - p[i];
        if d == 0 {
            if p[i] < lo[i] || p[i] > hi[i] {
                return None;
            }
            continue;
        }
        let (en, xn, den) = if d > 0 {
            (lo[i] - p[i], hi[i] - p[i], d)
        } else {
            (p[i] - hi[i], p[i] - lo[i], -d)
        };
        if en * enter_d > enter_n * den {
            (enter_n, enter_d) = (en, den);
        }
        if xn * exit_d < exit_n * den {
            (exit_n, exit_d) = (xn, den);
        }
        if enter_n * exit_d > exit_n * enter_d {
            return None;
        }
    }
    Some(fraction(enter_n, enter_d))
}

/// Where the segment `p0`→`p1` first comes within `radius` of `center`.
#[must_use]
pub fn sweep_sphere(p0: Vec3, p1: Vec3, center: Vec3, radius: i32) -> Option<u32> {
    let reach = Aabb::new(p0, p1).grown(radius);
    if !reach.contains(center) {
        return None;
    }
    let m = sub(wide(p0), wide(center));
    let d = sub(wide(p1), wide(p0));
    let r = i128::from(radius);
    let k = dot(m, m) - r * r;
    if k <= 0 {
        return Some(0);
    }
    let a = dot(d, d);
    let b = dot(m, d);
    if a == 0 || b >= 0 {
        return None;
    }
    let disc = b * b - a * k;
    if disc < 0 {
        return None;
    }
    let t_num = -b - ceil_sqrt(disc);
    (t_num <= a).then(|| fraction(t_num, a))
}

/// Where the segment `p0`→`p1` first comes within `radius` of the segment `a`→`b`.
///
/// A capsule is the union of a finite cylinder and a sphere at each end, so its first contact is the
/// earliest of the two end spheres and the cylinder's side (within the axis's span).
#[must_use]
pub fn sweep_capsule(p0: Vec3, p1: Vec3, a: Vec3, b: Vec3, radius: i32) -> Option<u32> {
    let reach = Aabb::new(p0, p1).grown(radius);
    if !reach.overlaps(&Aabb::new(a, b)) {
        return None;
    }
    let ends = [
        sweep_sphere(p0, p1, a, radius),
        sweep_sphere(p0, p1, b, radius),
    ];
    let side = sweep_cylinder_side(p0, p1, a, b, radius);
    ends.into_iter().chain([side]).flatten().min()
}

/// The side of the cylinder of `radius` around `a`→`b`, between its end planes. After Ericson,
/// *Real-Time Collision Detection*, 5.3.7, in integers.
fn sweep_cylinder_side(p0: Vec3, p1: Vec3, a: Vec3, b: Vec3, radius: i32) -> Option<u32> {
    let u = sub(wide(b), wide(a));
    let m = sub(wide(p0), wide(a));
    let d = sub(wide(p1), wide(p0));
    let dd = dot(u, u);
    if dd == 0 {
        return None;
    }
    let (md, nd, nn, mn) = (dot(m, u), dot(d, u), dot(d, d), dot(m, d));
    let r = i128::from(radius);
    let k = dot(m, m) - r * r;
    let c = dd * k - md * md;
    if c <= 0 {
        // Starts inside the infinite cylinder: a hit now if also between the end planes; otherwise
        // the path can only enter through an end, which the end spheres cover.
        return (0..=dd).contains(&md).then_some(0);
    }
    let qa = dd * nn - nd * nd;
    if qa == 0 {
        return None;
    }
    let qb = dd * mn - nd * md;
    if qb >= 0 {
        return None;
    }
    let disc = qb * qb - qa * c;
    if disc < 0 {
        return None;
    }
    let t_num = -qb - ceil_sqrt(disc);
    if !(0..=qa).contains(&t_num) {
        return None;
    }
    let axial = md * qa + t_num * nd;
    (0..=dd * qa).contains(&axial).then(|| fraction(t_num, qa))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALF: u32 = SWEEP_ONE / 2;

    fn v(x: i32, y: i32, z: i32) -> Vec3 {
        Vec3::new(x, y, z)
    }

    #[test]
    fn box_hits_misses_and_starts_inside() {
        let wall = Aabb::from_center(v(0, 0, 0), v(100, 1_000, 1_000));
        // Head-on from the left: enters at x = -100, a quarter of the way from -300 to 500.
        assert_eq!(
            sweep_box(v(-300, 0, 0), v(500, 0, 0), &wall),
            Some(SWEEP_ONE / 4)
        );
        // From the right.
        assert_eq!(sweep_box(v(300, 0, 0), v(-100, 0, 0), &wall), Some(HALF));
        // Stops short.
        assert_eq!(sweep_box(v(-300, 0, 0), v(-101, 0, 0), &wall), None);
        // Touches the face exactly.
        assert_eq!(
            sweep_box(v(-300, 0, 0), v(-100, 0, 0), &wall),
            Some(SWEEP_ONE)
        );
        // Passes beside it.
        assert_eq!(sweep_box(v(-300, 1_001, 0), v(300, 1_001, 0), &wall), None);
        // Diagonal that clips past the corner.
        assert_eq!(sweep_box(v(-300, 900, 0), v(0, 1_300, 0), &wall), None);
        // Starts inside.
        assert_eq!(sweep_box(v(0, 0, 0), v(5_000, 0, 0), &wall), Some(0));
        // A point segment (no motion) inside and outside.
        assert_eq!(sweep_box(v(50, 0, 0), v(50, 0, 0), &wall), Some(0));
        assert_eq!(sweep_box(v(500, 0, 0), v(500, 0, 0), &wall), None);
    }

    #[test]
    fn thin_wall_is_hit_by_a_huge_step() {
        // A 2 mm wall, and one step that jumps 16 m straight through it.
        let wall = Aabb::new(v(5_000, -1_000, -1_000), v(5_002, 1_000, 1_000));
        let hit = sweep_box(v(0, 0, 0), v(MAX_SWEEP_MM, 0, 0), &wall).expect("hits");
        let at = Vec3::lerp(
            v(0, 0, 0),
            v(MAX_SWEEP_MM, 0, 0),
            hit.into(),
            SWEEP_ONE.into(),
        );
        assert!((4_999..=5_000).contains(&at.x), "{at:?}");
    }

    #[test]
    fn sphere_hits_misses_and_starts_inside() {
        let c = v(1_000, 0, 0);
        assert_eq!(
            sweep_sphere(v(0, 0, 0), v(2_000, 0, 0), c, 100),
            Some(fraction(900, 2_000))
        );
        assert_eq!(
            sweep_sphere(v(0, 0, 0), v(800, 0, 0), c, 100),
            None,
            "short"
        );
        assert_eq!(
            sweep_sphere(v(0, 101, 0), v(2_000, 101, 0), c, 100),
            None,
            "beside"
        );
        assert!(
            sweep_sphere(v(0, 99, 0), v(2_000, 99, 0), c, 100).is_some(),
            "grazes"
        );
        assert_eq!(
            sweep_sphere(v(1_050, 0, 0), v(5_000, 0, 0), c, 100),
            Some(0),
            "inside"
        );
        assert_eq!(
            sweep_sphere(v(1_200, 0, 0), v(5_000, 0, 0), c, 100),
            None,
            "away"
        );
        assert_eq!(sweep_sphere(v(0, 0, 0), v(0, 0, 0), c, 100), None, "still");
        // Straight through in one huge step.
        assert!(
            sweep_sphere(v(-MAX_SWEEP_MM / 2, 0, 0), v(MAX_SWEEP_MM / 2, 0, 0), c, 10).is_some()
        );
    }

    #[test]
    fn capsule_side_and_ends() {
        // A standing capsule from y = 0 to y = 1000, radius 150, at the origin.
        let (a, b, r) = (v(0, 0, 0), v(0, 1_000, 0), 150);
        // Side, head-on: contact at x = -150, a quarter of the way from -1150 to 2850.
        assert_eq!(
            sweep_capsule(v(-1_150, 500, 0), v(2_850, 500, 0), a, b, r),
            Some(SWEEP_ONE / 4)
        );
        // Over the top end, inside the top sphere's reach (y = 1100 is 100 above b).
        assert!(sweep_capsule(v(-1_000, 1_100, 0), v(1_000, 1_100, 0), a, b, r).is_some());
        // Over the top, past the end plane but within the top sphere: the infinite cylinder would
        // be touched at x = -150, but that point is above the axis's span, so the contact is the
        // sphere's, at x = -sqrt(150² - 140²) ≈ -53.9.
        let (p0, p1) = (v(-1_000, 1_140, 0), v(1_000, 1_140, 0));
        let hit = sweep_capsule(p0, p1, a, b, r).expect("hits the top sphere");
        let at = Vec3::lerp(p0, p1, hit.into(), SWEEP_ONE.into());
        assert!((-55..=-53).contains(&at.x), "{at:?}");
        // Over the top, out of reach.
        assert_eq!(
            sweep_capsule(v(-1_000, 1_151, 0), v(1_000, 1_151, 0), a, b, r),
            None
        );
        // Down along the axis from above: enters the top sphere at y = 1150.
        assert_eq!(
            sweep_capsule(v(0, 2_150, 0), v(0, 150, 0), a, b, r),
            Some(fraction(1_000, 2_000))
        );
        // Parallel to the axis, beside it.
        assert_eq!(
            sweep_capsule(v(200, -500, 0), v(200, 2_000, 0), a, b, r),
            None
        );
        // Starts inside.
        assert_eq!(
            sweep_capsule(v(10, 300, 10), v(5_000, 300, 0), a, b, r),
            Some(0)
        );
        // Through in one huge step.
        let hit = sweep_capsule(v(-8_000, 500, 1), v(8_000, 500, 1), a, b, r).expect("hits");
        let at = Vec3::lerp(
            v(-8_000, 500, 1),
            v(8_000, 500, 1),
            hit.into(),
            SWEEP_ONE.into(),
        );
        assert!((-151..=-149).contains(&at.x), "{at:?}");
        // A tilted capsule: a diagonal path that crosses near its middle.
        let (ta, tb) = (v(0, 0, 0), v(1_000, 1_000, 0));
        assert!(sweep_capsule(v(0, 1_000, -2_000), v(1_000, 0, 2_000), ta, tb, 50).is_some());
        assert_eq!(
            sweep_capsule(v(0, 1_000, -2_000), v(0, 1_000, 2_000), ta, tb, 50),
            None
        );
    }

    #[test]
    fn core_distance_to_spheres_and_capsules() {
        let s = Shape::Sphere {
            center: v(0, 0, 0),
            radius: 50,
        };
        assert_eq!(s.core_distance(v(30, 40, 0)), 50);
        assert_eq!(s.radius(), 50);
        let c = Shape::Capsule {
            a: v(0, 0, 0),
            b: v(0, 1_000, 0),
            radius: 100,
        };
        assert_eq!(c.core_distance(v(300, 500, 0)), 300, "beside the axis");
        assert_eq!(c.core_distance(v(0, -200, 0)), 200, "below the bottom end");
        assert_eq!(c.core_distance(v(0, 1_300, 400)), 500, "past the top end");
        assert_eq!(c.core_distance(v(30, 999, -40)), 50);
    }

    /// A seeded random point near the origin's few metres, or (now and then) far out.
    fn point(rng: &mut crate::test_rng::Lcg, span: i32) -> Vec3 {
        v(
            rng.range(-span, span),
            rng.range(-span, span),
            rng.range(-span, span),
        )
    }

    /// A segment that is often near `around`: grazing, touching, inside or just missing it, and
    /// now and then axis-aligned or a single point.
    fn segment(rng: &mut crate::test_rng::Lcg, around: Vec3, span: i32) -> (Vec3, Vec3) {
        let p0 = around + point(rng, span);
        let reach = rng.pick(&[0, 1, 2, 30, 300, span, MAX_SWEEP_MM / 2]);
        let mut d = point(rng, reach);
        match rng.next() % 6 {
            0 => d = v(d.x, 0, 0),
            1 => d = v(0, d.y, d.z),
            2 => d = Vec3::ZERO,
            _ => {}
        }
        (p0, p0 + d)
    }

    #[test]
    fn the_box_reject_changes_no_answer() {
        // Differential: the cheap reject plus the slab test against the slab test alone.
        let mut rng = crate::test_rng::Lcg(0xb0c5);
        let mut hits = 0;
        for i in 0..200_000 {
            let span = [50, 1_000, 5_000][i % 3];
            let a = point(&mut rng, span);
            let half = point(&mut rng, span / 2);
            let aabb = Aabb::from_center(a, v(half.x.abs(), half.y.abs(), half.z.abs()));
            // Snap one end to a face or corner now and then, so touching is tested exactly.
            let (p0, mut p1) = segment(&mut rng, a, span);
            if i % 5 == 0 {
                p1 = v(aabb.min.x, p1.y, rng.pick(&[aabb.min.z, aabb.max.z, p1.z]));
            }
            let fast = sweep_box(p0, p1, &aabb);
            assert_eq!(
                fast,
                sweep_box_slab(p0, p1, &aabb),
                "{p0:?} {p1:?} {aabb:?}"
            );
            hits += usize::from(fast.is_some());
        }
        assert!(
            hits > 10_000,
            "the cases hit often enough to mean something: {hits}"
        );
    }

    #[test]
    fn a_sweep_that_misses_the_bounds_misses_the_shape() {
        // The reject the bullets run once per target per step: missing `bounds` is a miss.
        let mut rng = crate::test_rng::Lcg(0x5afe);
        let mut near_misses = 0;
        for i in 0..100_000 {
            let c = point(&mut rng, 2_000);
            let radius = rng.range(0, 400);
            let shape = if i % 2 == 0 {
                Shape::Sphere { center: c, radius }
            } else {
                Shape::Capsule {
                    a: c,
                    b: c + point(&mut rng, 1_000),
                    radius,
                }
            };
            let (p0, p1) = segment(&mut rng, c, 1_500);
            if !shape.bounds().overlaps(&Aabb::new(p0, p1)) {
                assert_eq!(shape.sweep(p0, p1), None, "{shape:?} {p0:?} {p1:?}");
            } else if shape.sweep(p0, p1).is_none() {
                near_misses += 1;
            }
            // The bounds are not too tight: a path straight in along an axis that just touches
            // the shape's outermost point on that side (an end sphere's pole) hits, at its end,
            // and so overlaps the bounds.
            let ends = match shape {
                Shape::Sphere { center, .. } => [center, center],
                Shape::Capsule { a, b, .. } => [a, b],
            };
            for axis in 0..3 {
                for sign in [-1_i32, 1] {
                    let key = |p: &Vec3| i64::from(sign) * p.wide()[axis];
                    let end = *ends.iter().max_by_key(|p| key(p)).unwrap();
                    let unit = |k: i32| match axis {
                        0 => v(k, 0, 0),
                        1 => v(0, k, 0),
                        _ => v(0, 0, k),
                    };
                    let pole = end + unit(sign * radius);
                    let from = pole + unit(sign * 500);
                    let seg = Aabb::new(from, pole);
                    assert!(shape.sweep(from, pole).is_some(), "{shape:?} {pole:?}");
                    assert!(shape.bounds().overlaps(&seg), "{shape:?} {pole:?}");
                }
            }
        }
        assert!(near_misses > 1_000, "{near_misses}");
    }

    #[test]
    fn degenerate_capsule_is_a_sphere() {
        let p = v(0, 0, 0);
        assert_eq!(
            sweep_capsule(v(-1_000, 0, 0), v(1_000, 0, 0), p, p, 100),
            sweep_sphere(v(-1_000, 0, 0), v(1_000, 0, 0), p, 100)
        );
    }
}
