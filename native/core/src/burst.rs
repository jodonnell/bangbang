//! The pieces a killed automaton flies apart into: cogs, springs, enamel panels and its clock
//! face. [`layout`] places them through the body once, at load; the bridge builds one mesh of them
//! and a shader moves them (`native/godot/src/burst.rs`). Presentation data in metres, as floats:
//! nothing in the simulation reads it.

use std::f32::consts::TAU;

/// What a piece looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PieceKind {
    Cog,
    Spring,
    /// A curved teal enamel plate off the casing.
    Panel,
    /// The clock face: one a burst.
    Dial,
}

/// One piece, in the body's frame (feet at the origin, facing -z).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub kind: PieceKind,
    /// Its centre before the burst, in the body.
    pub at: [f32; 3],
    /// The unit direction it flies in: outwards, and a little up or down.
    pub direction: [f32; 3],
    /// Its spin rate, as a multiple of the burst's (0.5 to 1.5).
    pub spin: f32,
    /// Its radius or half-length.
    pub size: f32,
}

/// The body's hit volumes, which the pieces fill: the torso's capsule and the head's sphere.
#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub torso_bottom: f32,
    pub torso_top: f32,
    pub torso_radius: f32,
    pub head_height: f32,
    pub head_radius: f32,
}

/// The golden ratio's fraction: multiples of it spread evenly, in any number, without a pattern.
const GOLDEN: f32 = 0.618_034;

/// `count` pieces of `body`: the clock face first, then cogs, panels and springs in turn, from the
/// shins to the neck. Panels sit on the casing, cogs and springs inside it. The same every time.
#[must_use]
pub fn layout(body: &Body, count: usize) -> Vec<Piece> {
    #[allow(clippy::cast_precision_loss)] // Small counts.
    let spread = |i: usize, step: f32| (i as f32 * step).fract();
    let low = 0.15;
    (0..count)
        .map(|i| {
            if i == 0 {
                let up = 0.4_f32;
                return Piece {
                    kind: PieceKind::Dial,
                    at: [0.0, body.head_height, -0.6 * body.head_radius],
                    direction: [0.0, up, -(1.0 - up * up).sqrt()],
                    spin: 1.0,
                    size: body.head_radius,
                };
            }
            let kind = match i % 3 {
                0 => PieceKind::Spring,
                1 => PieceKind::Cog,
                _ => PieceKind::Panel,
            };
            let (across, size) = match kind {
                PieceKind::Panel => (1.0, 0.09),
                PieceKind::Cog => (0.55, 0.05 + 0.04 * spread(i, 0.37)),
                PieceKind::Spring | PieceKind::Dial => (0.4, 0.07),
            };
            let (sin, cos) = (TAU * spread(i, GOLDEN)).sin_cos();
            let r = across * body.torso_radius;
            #[allow(clippy::cast_precision_loss)] // Small counts.
            let height = (i as f32 - 0.5) / (count - 1) as f32;
            let up = 0.9 * spread(i, 0.43) - 0.3;
            let out = (1.0 - up * up).sqrt();
            Piece {
                kind,
                at: [r * cos, low + (body.torso_top - low) * height, r * sin],
                direction: [out * cos, up, out * sin],
                spin: 0.5 + spread(i, 0.71),
                size,
            }
        })
        .collect()
}

/// How a piece takes the hit's push: at least this part of it everywhere, and up to this much more
/// the nearer it was to the hit, within this distance (m). Pieces stop at this height (m). The
/// burst's shader is built with the same numbers.
pub const PUSH_EVERYWHERE: f32 = 0.35;
pub const PUSH_NEAR: f32 = 1.0;
pub const NEAR_HIT: f32 = 1.2;
pub const FLOOR: f32 = 0.03;

/// What moves the pieces: their speed outwards (m/s), gravity (m/s²) and how long they last (s).
#[derive(Clone, Copy, Debug)]
pub struct Flight {
    pub speed: f32,
    pub gravity: f32,
    pub lifetime: f32,
}

/// The box (its corners, in the body's frame) that holds every one of `pieces` all through a burst
/// pushed at `push` (m/s), wherever it was hit: what the view is culled by.
#[must_use]
pub fn bounds(pieces: &[Piece], flight: &Flight, push: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let (life, g) = (flight.lifetime.max(0.0), flight.gravity.max(0.0));
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in pieces {
        // A spinning piece reaches a little past its size (a panel to its corner).
        let reach = p.size * 1.5;
        for part in [PUSH_EVERYWHERE, PUSH_EVERYWHERE + PUSH_NEAR] {
            for k in 0..3 {
                let v = p.direction[k] * flight.speed + push[k] * part;
                let mut ends = [p.at[k], p.at[k] + v * life];
                if k == 1 {
                    // It rises until gravity has used up its speed, and stops at the floor.
                    let top = if g > 0.0 {
                        (v / g).clamp(0.0, life)
                    } else {
                        life
                    };
                    let height = |t: f32| (p.at[1] + v * t - 0.5 * g * t * t).max(FLOOR);
                    ends = [height(life).min(p.at[1]), height(top).max(p.at[1])];
                }
                lo[k] = lo[k].min(ends[0].min(ends[1]) - reach);
                hi[k] = hi[k].max(ends[0].max(ends[1]) + reach);
            }
        }
    }
    if pieces.is_empty() {
        return ([0.0; 3], [0.0; 3]);
    }
    (lo, hi)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: Body = Body {
        torso_bottom: 0.9,
        torso_top: 1.4,
        torso_radius: 0.18,
        head_height: 1.65,
        head_radius: 0.12,
    };
    const COUNT: usize = 32;

    fn of(kind: PieceKind) -> usize {
        layout(&BODY, COUNT)
            .iter()
            .filter(|p| p.kind == kind)
            .count()
    }

    #[test]
    fn makes_the_count_asked_for_the_same_every_time() {
        let a = layout(&BODY, COUNT);
        assert_eq!(a.len(), COUNT);
        assert_eq!(a, layout(&BODY, COUNT));
        assert!(layout(&BODY, 0).is_empty());
    }

    #[test]
    fn one_clock_face_and_plenty_of_each_other_kind() {
        assert_eq!(of(PieceKind::Dial), 1);
        for kind in [PieceKind::Cog, PieceKind::Spring, PieceKind::Panel] {
            assert!(of(kind) >= COUNT / 4, "{kind:?}: {}", of(kind));
        }
    }

    #[test]
    fn the_clock_face_starts_on_the_front_of_the_head() {
        let p = layout(&BODY, COUNT)[0];
        assert_eq!(p.kind, PieceKind::Dial);
        assert!((p.at[1] - BODY.head_height).abs() < 1e-6);
        assert!(p.at[2] < 0.0 && p.direction[2] < -0.5, "{p:?}");
    }

    #[test]
    fn pieces_start_inside_the_body_from_its_shins_to_its_neck() {
        let pieces = layout(&BODY, COUNT);
        assert_eq!(pieces.len(), COUNT);
        for p in &pieces {
            assert!(p.at[0].hypot(p.at[2]) <= BODY.torso_radius + 1e-5, "{p:?}");
            assert!(p.at[1] > 0.1 && p.at[1] <= BODY.head_height, "{p:?}");
            assert!(p.size > 0.02 && p.size < 0.15, "{p:?}");
        }
        let heights = |lo: f32, hi: f32| {
            pieces
                .iter()
                .filter(|p| p.at[1] >= lo && p.at[1] < hi)
                .count()
        };
        assert!(heights(0.0, 0.8) >= 4 && heights(0.8, 1.6) >= 10);
    }

    #[test]
    fn directions_are_unit_lead_outwards_and_go_all_round() {
        let pieces = layout(&BODY, COUNT);
        assert_eq!(pieces.len(), COUNT);
        let mut quadrants = [0; 4];
        for p in &pieces {
            let [x, y, z] = p.direction;
            assert!((x * x + y * y + z * z - 1.0).abs() < 1e-4, "{p:?}");
            assert!(p.at[0] * x + p.at[2] * z > 0.0, "{p:?}");
            quadrants[usize::from(x > 0.0) + 2 * usize::from(z > 0.0)] += 1;
        }
        assert!(quadrants.iter().all(|n| *n >= 4), "{quadrants:?}");
    }

    /// Where the shader has `p`'s centre `t` seconds in.
    fn flown(p: &Piece, f: &Flight, push: [f32; 3], hit: [f32; 3], t: f32) -> [f32; 3] {
        let d = (0..3)
            .map(|k| (p.at[k] - hit[k]).powi(2))
            .sum::<f32>()
            .sqrt();
        let part = PUSH_EVERYWHERE + PUSH_NEAR * (1.0 - (d / NEAR_HIT).clamp(0.0, 1.0));
        let mut at: [f32; 3] =
            std::array::from_fn(|k| p.at[k] + (p.direction[k] * f.speed + push[k] * part) * t);
        at[1] = (at[1] - 0.5 * f.gravity * t * t).max(FLOOR);
        at
    }

    #[test]
    fn the_bounds_hold_every_piece_all_the_way_and_little_more() {
        let flight = Flight {
            speed: 1.4,
            gravity: 6.0,
            lifetime: 2.0,
        };
        let pieces = layout(&BODY, COUNT);
        // A push per axis and both ways, a still one, and a hard throw.
        for push in [
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.5],
            [0.0, 0.0, -1.5],
            [1.5, 0.0, 0.0],
            [-1.5, 0.0, 0.0],
            [0.5, 4.0, 3.0],
            [0.5, -4.0, 3.0],
        ] {
            let (lo, hi) = bounds(&pieces, &flight, push);
            let (mut seen_lo, mut seen_hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for p in &pieces {
                // The last two give a piece the most push and the least.
                for hit in [[0.0, 1.65, 0.0], [0.0, 1.1, 0.1], p.at, [0.0, 9.0, 0.0]] {
                    for step in 0_u8..=40 {
                        let t = flight.lifetime * f32::from(step) / 40.0;
                        let at = flown(p, &flight, push, hit, t);
                        for k in 0..3 {
                            assert!(
                                at[k] - p.size >= lo[k] && at[k] + p.size <= hi[k],
                                "{push:?} {p:?} at {t}: {at:?} outside {lo:?} {hi:?}"
                            );
                            seen_lo[k] = seen_lo[k].min(at[k]);
                            seen_hi[k] = seen_hi[k].max(at[k]);
                        }
                    }
                }
            }
            for k in 0..3 {
                assert!(
                    seen_lo[k] - lo[k] < 0.3 && hi[k] - seen_hi[k] < 0.3,
                    "{push:?}: loose on axis {k}: {lo:?} {hi:?}, seen {seen_lo:?} {seen_hi:?}"
                );
            }
        }
    }

    #[test]
    fn spins_vary_within_their_range() {
        let pieces = layout(&BODY, COUNT);
        assert_eq!(pieces.len(), COUNT);
        assert!(pieces.iter().all(|p| (0.5..=1.5).contains(&p.spin)));
        let (lo, hi) = pieces.iter().fold((2.0_f32, 0.0_f32), |(lo, hi), p| {
            (lo.min(p.spin), hi.max(p.spin))
        });
        assert!(hi - lo > 0.5, "{lo} to {hi}");
    }
}
