//! Fixed-point maths for the world: integer vectors and the unit conventions.
//!
//! Units, everywhere in the core:
//!
//! - **Positions and lengths** in millimetres, as `i32`.
//! - **Velocities** in millimetres per second, as `i32`.
//! - **Time** in microseconds: `i64` for clocks, `u32` for one tick's step.
//!
//! Godot's poses are floats in metres; the bridge quantizes them to millimetres before they get
//! here, so nothing in the core touches a float.
//!
//! Ranges: the products and quotients here (`dot`, `length_sq`, `length`, `scale`, `with_length`,
//! `lerp`, `travel`) are exact for vector components up to [`MAX_COORD`] (2^30 mm, about
//! 1 000 km) in magnitude, a huge margin over an arena of tens of metres. They are widened (`dot`
//! and `length_sq` to 64 bits, scaling to 128 bits) and saturate rather than wrap when a result
//! leaves `i32`. `+`, `-` and negation are plain `i32` operations (they panic on overflow in debug
//! builds): the sum or difference of two components below [`MAX_COORD`] in magnitude always fits.

use std::ops::{Add, Neg, Sub};

/// Millimetres in a metre.
pub const MM_PER_M: i32 = 1_000;
/// Microseconds in a second.
pub const US_PER_S: i64 = 1_000_000;
/// The largest component magnitude for which every routine here is exact.
pub const MAX_COORD: i32 = 1 << 30;
/// The length of a unit direction vector (a hand's forward or up): directions are [`Vec3`]s of
/// this length, so they keep about four significant digits.
pub const DIR_ONE: i32 = 1 << 14;

/// Divides and rounds to the nearest integer, halves away from zero. `d` must not be zero.
#[must_use]
pub fn div_round(n: i128, d: i128) -> i128 {
    // The same sums in 64 bits when they provably fit (both within ±2^62, so negating either and
    // adding half of `d` can't overflow): a 128-bit division is a slow library call, and this is
    // on every bullet's path every tick. Identical results (see `div_round_wide`).
    const FAST: i128 = 1 << 62;
    if (-FAST..=FAST).contains(&n) && (-FAST..=FAST).contains(&d) {
        #[allow(clippy::cast_possible_truncation)] // Both checked to be within ±2^62.
        let (n, d) = (n as i64, d as i64);
        let (n, d) = if d < 0 { (-n, -d) } else { (n, d) };
        let q = if n >= 0 {
            (n + d / 2) / d
        } else {
            -((-n + d / 2) / d)
        };
        return q.into();
    }
    div_round_wide(n, d)
}

/// [`div_round`] in 128 bits throughout: the general case, and the reference the fast path is
/// tested against.
pub(crate) fn div_round_wide(n: i128, d: i128) -> i128 {
    let (n, d) = if d < 0 { (-n, -d) } else { (n, d) };
    if n >= 0 {
        (n + d / 2) / d
    } else {
        -((-n + d / 2) / d)
    }
}

/// `a × b / c`, rounded to nearest, with a 128-bit intermediate. Saturates to `i64`. `c` must not
/// be zero.
#[must_use]
pub fn mul_div_round(a: i64, b: i64, c: i64) -> i64 {
    saturate_i64(div_round(i128::from(a) * i128::from(b), i128::from(c)))
}

/// Clamps a wide value into `i64`.
#[must_use]
pub fn saturate_i64(v: i128) -> i64 {
    #[allow(clippy::cast_possible_truncation)] // Clamped first.
    let out = v.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
    out
}

/// Clamps a wide value into `i32`.
#[must_use]
pub fn saturate_i32(v: i128) -> i32 {
    #[allow(clippy::cast_possible_truncation)] // Clamped first.
    let out = v.clamp(i128::from(i32::MIN), i128::from(i32::MAX)) as i32;
    out
}

/// Clamps a wide unsigned value into `u32`.
#[must_use]
pub fn saturate_u32(v: u128) -> u32 {
    u32::try_from(v).unwrap_or(u32::MAX)
}

/// Floor of the square root.
#[must_use]
pub fn isqrt(v: u64) -> u64 {
    v.isqrt()
}

/// Floor of the square root, for 128-bit intermediates.
#[must_use]
pub fn isqrt_wide(v: u128) -> u128 {
    v.isqrt()
}

/// A 3D integer vector: a position in mm or a velocity in mm/s. Y is up, as in Godot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Vec3 {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl Vec3 {
    pub const ZERO: Self = Self::new(0, 0, 0);

    #[must_use]
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    /// The components widened to `i64`.
    #[must_use]
    pub fn wide(self) -> [i64; 3] {
        [self.x.into(), self.y.into(), self.z.into()]
    }

    /// The dot product, widened to `i64` (exact for components up to [`MAX_COORD`]).
    #[must_use]
    pub fn dot(self, other: Self) -> i64 {
        let (a, b) = (self.wide(), other.wide());
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    /// The squared length, exact.
    #[must_use]
    pub fn length_sq(self) -> u64 {
        let [x, y, z] = self.wide().map(i64::unsigned_abs);
        x * x + y * y + z * z
    }

    /// The length, rounded down to a whole millimetre (or mm/s).
    #[must_use]
    pub fn length(self) -> i32 {
        saturate_i32(i128::from(isqrt(self.length_sq())))
    }

    /// Every component times `num / den`, rounded to nearest. `den` must not be zero.
    #[must_use]
    pub fn scale(self, num: i64, den: i64) -> Self {
        let f = |c: i32| saturate_i32(div_round(i128::from(c) * i128::from(num), i128::from(den)));
        Self::new(f(self.x), f(self.y), f(self.z))
    }

    /// This vector's direction at length `len` (to within a millimetre per component). The zero
    /// vector has no direction and stays zero.
    #[must_use]
    pub fn with_length(self, len: i32) -> Self {
        // Scale up before the square root, so short vectors keep a precise direction.
        let sq = u128::from(self.length_sq());
        if sq == 0 {
            return Self::ZERO;
        }
        const PRECISION: u128 = 1 << 20;
        let scaled_len = isqrt_wide(sq * PRECISION * PRECISION);
        let den = i128::try_from(scaled_len).unwrap_or(i128::MAX);
        let f = |c: i32| {
            let n = i128::from(c) * i128::from(len) * i128::try_from(PRECISION).unwrap_or(1);
            saturate_i32(div_round(n, den))
        };
        Self::new(f(self.x), f(self.y), f(self.z))
    }

    /// The point `num / den` of the way from `a` to `b`, rounded to nearest. `den` must not be zero.
    #[must_use]
    pub fn lerp(a: Self, b: Self, num: i64, den: i64) -> Self {
        let f = |p: i32, q: i32| {
            let d = i128::from(q) - i128::from(p);
            saturate_i32(i128::from(p) + div_round(d * i128::from(num), i128::from(den)))
        };
        Self::new(f(a.x, b.x), f(a.y, b.y), f(a.z, b.z))
    }

    /// The cross product of two directions of length [`DIR_ONE`], divided by [`DIR_ONE`] and
    /// rounded: for perpendicular unit directions, the third unit direction of the frame.
    #[must_use]
    pub fn cross_dir(self, o: Self) -> Self {
        let (a, b) = (self.wide(), o.wide());
        let f = |v: i64| saturate_i32(div_round(v.into(), DIR_ONE.into()));
        Self::new(
            f(a[1] * b[2] - a[2] * b[1]),
            f(a[2] * b[0] - a[0] * b[2]),
            f(a[0] * b[1] - a[1] * b[0]),
        )
    }

    /// The distance covered in `dt_us` microseconds at this velocity (mm/s), rounded to nearest.
    #[must_use]
    pub fn travel(self, dt_us: i64) -> Self {
        self.scale(dt_us, US_PER_S)
    }
}

impl Add for Vec3 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl Sub for Vec3 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Neg for Vec3 {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z)
    }
}

/// A position and an orientation, as a right-handed frame of unit directions of length
/// [`DIR_ONE`]: a tracked hand. Local coordinates are `x` along `right`, `y` along `up` and `z`
/// along `forward` (note: forward is local +z here, where Godot's is -z).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Frame {
    pub pos: Vec3,
    pub forward: Vec3,
    pub up: Vec3,
}

impl Default for Frame {
    /// At the origin, facing -z (Godot's forward), y up.
    fn default() -> Self {
        Self {
            pos: Vec3::ZERO,
            forward: Vec3::new(0, 0, -DIR_ONE),
            up: Vec3::new(0, DIR_ONE, 0),
        }
    }
}

impl Frame {
    /// A frame from a position and two directions of any length (the bridge's quantized basis).
    /// They are rescaled to [`DIR_ONE`]; a zero direction falls back to the default one.
    ///
    /// `forward` and `up` must be perpendicular (the bridge passes an orthonormal basis): they are
    /// not re-orthogonalized, and a skewed pair gives a skewed, shortened `right`.
    #[must_use]
    pub fn new(pos: Vec3, forward: Vec3, up: Vec3) -> Self {
        let d = Self::default();
        let unit = |v: Vec3, fallback: Vec3| match v.with_length(DIR_ONE) {
            Vec3::ZERO => fallback,
            u => u,
        };
        Self {
            pos,
            forward: unit(forward, d.forward),
            up: unit(up, d.up),
        }
    }

    /// The third direction: `forward × up`.
    #[must_use]
    pub fn right(&self) -> Vec3 {
        self.forward.cross_dir(self.up)
    }

    /// The world direction (not position) of a local offset in mm.
    #[must_use]
    pub fn rotate(&self, local: Vec3) -> Vec3 {
        let one = i64::from(DIR_ONE);
        self.right().scale(local.x.into(), one)
            + self.up.scale(local.y.into(), one)
            + self.forward.scale(local.z.into(), one)
    }

    /// The world position of a local point in mm.
    #[must_use]
    pub fn to_world(&self, local: Vec3) -> Vec3 {
        self.pos + self.rotate(local)
    }

    /// The local coordinates of a world point, in mm.
    #[must_use]
    pub fn to_local(&self, world: Vec3) -> Vec3 {
        let d = world - self.pos;
        let one = i128::from(DIR_ONE);
        let f = |axis: Vec3| saturate_i32(div_round(d.dot(axis).into(), one));
        Vec3::new(f(self.right()), f(self.up), f(self.forward))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_rotate_and_invert() {
        let f = Frame::default();
        // Facing -z with y up, right is +x.
        assert_eq!(f.right(), Vec3::new(DIR_ONE, 0, 0));
        assert_eq!(f.to_world(Vec3::new(10, 20, 30)), Vec3::new(10, 20, -30));
        // Turned to face +x: right is +z.
        let g = Frame::new(Vec3::new(5, 6, 7), Vec3::new(3, 0, 0), Vec3::new(0, 9, 0));
        assert_eq!(g.forward, Vec3::new(DIR_ONE, 0, 0));
        assert_eq!(g.right(), Vec3::new(0, 0, DIR_ONE));
        let local = Vec3::new(-40, 25, 150);
        let w = g.to_world(local);
        assert_eq!(w, Vec3::new(5 + 150, 6 + 25, 7 - 40));
        assert_eq!(g.to_local(w), local);
        // A zero direction falls back to the default.
        assert_eq!(
            Frame::new(Vec3::ZERO, Vec3::ZERO, Vec3::ZERO),
            Frame::default()
        );
    }

    #[test]
    fn isqrt_edges() {
        assert_eq!(isqrt(0), 0);
        assert_eq!(isqrt(1), 1);
        assert_eq!(isqrt(2), 1);
        assert_eq!(isqrt(3), 1);
        assert_eq!(isqrt(4), 2);
        assert_eq!(isqrt(u64::MAX), u64::from(u32::MAX));
        for n in [7_u64, 1_000, 65_535, 1 << 31, u64::from(u32::MAX)] {
            assert_eq!(isqrt(n * n), n);
            assert_eq!(isqrt(n * n - 1), n - 1);
            assert_eq!(isqrt(n * n + 2 * n), n);
        }
        assert_eq!(isqrt_wide(u128::MAX), u128::from(u64::MAX));
    }

    #[test]
    fn rounding_division() {
        assert_eq!(div_round(5, 2), 3);
        assert_eq!(div_round(-5, 2), -3);
        assert_eq!(div_round(4, 3), 1);
        assert_eq!(div_round(-4, 3), -1);
        assert_eq!(div_round(5, -2), -3);
        assert_eq!(mul_div_round(i64::MAX, 2, 2), i64::MAX);
        assert_eq!(mul_div_round(i64::MAX, 4, 1), i64::MAX, "saturates");
    }

    #[test]
    fn the_64_bit_division_is_exactly_the_128_bit_one() {
        // Differential: the fast path against the general one, at the edges of its range and
        // either side of them, and on seeded random values of every size.
        let edge: i128 = 1 << 62;
        let mut values: Vec<i128> = vec![0, 1, 2, 3, 7, 1_000_000, edge - 1, edge, edge + 1];
        values.extend([i128::from(i64::MAX), i128::from(i64::MAX) + 1, 1 << 100]);
        let neg: Vec<i128> = values.iter().map(|v| -v).collect();
        values.extend(neg);
        let mut rng = crate::test_rng::Lcg(0x0d17_1de5);
        for _ in 0..20_000 {
            let bits = rng.next() % 70;
            let mag =
                (i128::from(rng.next()) << 31 | i128::from(rng.next())) >> (62 - bits.min(62));
            values.push(if rng.coin() { mag } else { -mag });
        }
        for (i, &n) in values.iter().enumerate() {
            for &d in values[i % 37..]
                .iter()
                .step_by(37)
                .chain(&[1, -1, 2, -2, 3, 1_000_000])
            {
                if d != 0 {
                    assert_eq!(div_round(n, d), div_round_wide(n, d), "{n} / {d}");
                }
            }
        }
        // The vector routines on the bullet path agree with their 128-bit definitions.
        for _ in 0..20_000 {
            let c = rng.range(-MAX_COORD, MAX_COORD);
            let num = i64::from(rng.range(-30_000_000, 30_000_000));
            let den = i64::from(rng.range(1, 2_000_000));
            let v = Vec3::new(c, c / 3, -c / 7);
            let wide =
                |c: i32| saturate_i32(div_round_wide(i128::from(c) * i128::from(num), den.into()));
            assert_eq!(
                v.scale(num, den),
                Vec3::new(wide(v.x), wide(v.y), wide(v.z))
            );
        }
    }

    #[test]
    fn vector_arithmetic() {
        let a = Vec3::new(1, -2, 3);
        let b = Vec3::new(10, 20, -30);
        assert_eq!(a + b, Vec3::new(11, 18, -27));
        assert_eq!(b - a, Vec3::new(9, 22, -33));
        assert_eq!(-a, Vec3::new(-1, 2, -3));
        assert_eq!(a.dot(b), 10 - 40 - 90);
        assert_eq!(Vec3::new(3, 4, 12).length(), 13);
        assert_eq!(Vec3::new(1, 1, 1).length(), 1, "rounds down");
        assert_eq!(b.scale(1, 3), Vec3::new(3, 7, -10), "rounds to nearest");
        assert_eq!(
            Vec3::lerp(Vec3::ZERO, Vec3::new(100, -100, 7), 1, 4),
            Vec3::new(25, -25, 2)
        );
        assert_eq!(Vec3::lerp(a, b, 1, 1), b);
        assert_eq!(Vec3::lerp(a, b, 0, 1), a);
    }

    #[test]
    fn with_length_keeps_direction() {
        assert_eq!(Vec3::ZERO.with_length(500), Vec3::ZERO);
        assert_eq!(
            Vec3::new(0, 0, -3).with_length(4_000),
            Vec3::new(0, 0, -4_000)
        );
        let v = Vec3::new(3, 4, 0).with_length(5_000);
        assert_eq!(v, Vec3::new(3_000, 4_000, 0));
        // A short diagonal keeps a precise direction.
        let d = Vec3::new(1, 1, 1).with_length(1_000);
        assert_eq!(d, Vec3::new(577, 577, 577));
        let long = Vec3::new(40_000, -12_345, 7).with_length(4_000);
        assert!((long.length() - 4_000).abs() <= 2, "{long:?}");
    }

    #[test]
    fn no_overflow_at_documented_ranges() {
        let m = MAX_COORD;
        let far = Vec3::new(m, -m, m);
        assert_eq!(far.length_sq(), 3 * (1_u64 << 60));
        assert_eq!(far.dot(far), 3 * (1_i64 << 60));
        let len = far.length();
        assert!(len > 1_859_000_000 && len < 1_860_000_000, "{len}");
        assert_eq!(far.with_length(1_000), Vec3::new(577, -577, 577));
        assert_eq!(Vec3::lerp(-far, far, 1, 2), Vec3::ZERO);
        // The fastest bullet we plan for (500 m/s) over an hour of world time: exact.
        let v = Vec3::new(500_000, -500_000, 1);
        let hour = 3_600 * US_PER_S;
        assert_eq!(
            v.travel(hour),
            Vec3::new(1_800_000_000, -1_800_000_000, 3_600)
        );
        // Past the i32 range it saturates rather than wrapping.
        assert_eq!(v.travel(2 * hour), Vec3::new(i32::MAX, i32::MIN, 7_200));
        assert_eq!(v.travel(2 * US_PER_S), Vec3::new(1_000_000, -1_000_000, 2));
        assert_eq!(Vec3::new(4_000, 0, 0).travel(8_333), Vec3::new(33, 0, 0));
    }
}
