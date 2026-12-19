//! The bridge's one float boundary: the headset's poses (metres, Godot's axes, floats) turned into
//! a tick's integer input. Everything here is pure, so the conversions are unit-tested here rather
//! than through Godot; nothing in [`crate::world::World::step`] touches a float.
//!
//! Godot's conventions, which the bridge passes through as plain arrays: positions in metres, y up;
//! a basis given by its columns `x` (right), `y` (up) and `z` (back: Godot's forward is -z).
//!
//! - **Positions** are rounded to the nearest millimetre ([`mm`]).
//! - **The head** is passed to the core as two points ([`head_points`]): the eyes (the headset's
//!   origin: the head hitbox, what enemies aim at) and the neck pivot, [`NECK_DOWN_MM`] below and
//!   [`NECK_BACK_MM`] behind the eyes *in the head's own frame*, whose motion drives the time
//!   scale. Turning the head swings the eyes about 10 cm but barely moves the neck, so looking
//!   around doesn't speed time up (docs/plan.md *The time model*).
//! - **A hand** is its controller's grip pose for the position (the palm, where props are held)
//!   and its aim pose for the orientation: forward is the aim pose's -z (the way the controller
//!   points, which is where a gun's barrel goes: the guns' muzzle and grip offsets are in this
//!   frame), up its y. The two are made orthonormal here ([`hand_dirs`]) before quantizing, since
//!   [`crate::fixed::Frame::new`] doesn't re-orthogonalize.

use crate::clock::Poses;
use crate::fixed::{Vec3, DIR_ONE};
use crate::world::{HandInput, TickInput};

/// The neck pivot sits this far below the eyes, along the head's down (mm).
pub const NECK_DOWN_MM: f32 = 80.0;
/// And this far behind them, along the head's back (mm).
pub const NECK_BACK_MM: f32 = 90.0;

/// A position or direction as Godot gives it.
pub type Float3 = [f32; 3];

/// A tracked pose: its origin (m) and its basis's columns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloatPose {
    pub origin: Float3,
    /// Right.
    pub x: Float3,
    /// Up.
    pub y: Float3,
    /// Back (Godot's forward is -z).
    pub z: Float3,
}

impl Default for FloatPose {
    /// At the origin, unrotated.
    fn default() -> Self {
        Self {
            origin: [0.0; 3],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
            z: [0.0, 0.0, 1.0],
        }
    }
}

/// One hand this tick: where its grip pose is, how its aim pose is turned, and its buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FloatHand {
    pub grip: FloatPose,
    /// The aim pose's basis (its origin is unused).
    pub aim: FloatPose,
    pub grip_pressed: bool,
    pub trigger_pressed: bool,
    /// The magazine button (A on the right controller, X on the left).
    pub eject_pressed: bool,
}

/// Metres to the nearest millimetre. Not a number gives 0; out-of-range values saturate.
#[must_use]
pub fn mm(metres: f32) -> i32 {
    // `as` saturates and maps NaN to 0.
    #[allow(clippy::cast_possible_truncation)]
    let out = (f64::from(metres) * 1_000.0).round() as i32;
    out
}

/// A point in metres to millimetres.
#[must_use]
pub fn point_mm(p: Float3) -> Vec3 {
    Vec3::new(mm(p[0]), mm(p[1]), mm(p[2]))
}

fn dot(a: Float3, b: Float3) -> f64 {
    a.iter()
        .zip(b)
        .map(|(p, q)| f64::from(*p) * f64::from(q))
        .sum()
}

fn wide(a: Float3) -> [f64; 3] {
    a.map(f64::from)
}

/// `v` at length [`DIR_ONE`], rounded; `None` when it has no usable direction (zero, tiny or not
/// finite).
fn unit_dir(v: [f64; 3]) -> Option<Vec3> {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if !len.is_finite() || len < 1e-6 {
        return None;
    }
    let s = f64::from(DIR_ONE) / len;
    // At most DIR_ONE in magnitude.
    #[allow(clippy::cast_possible_truncation)]
    let c = |x: f64| (x * s).round() as i32;
    Some(Vec3::new(c(v[0]), c(v[1]), c(v[2])))
}

/// The eyes and the neck pivot of a head pose, in mm (see the module docs).
#[must_use]
pub fn head_points(head: &FloatPose) -> (Vec3, Vec3) {
    let unit = |v: Float3| {
        let len = dot(v, v).sqrt();
        if len.is_finite() && len > 1e-6 {
            wide(v).map(|c| c / len)
        } else {
            [0.0; 3]
        }
    };
    let (up, back) = (unit(head.y), unit(head.z));
    let o = wide(head.origin);
    let down = f64::from(NECK_DOWN_MM) / 1_000.0;
    let behind = f64::from(NECK_BACK_MM) / 1_000.0;
    #[allow(clippy::cast_possible_truncation)] // Metres in the play space.
    let neck = [0, 1, 2].map(|i| (o[i] - up[i] * down + back[i] * behind) as f32);
    (point_mm(head.origin), point_mm(neck))
}

/// A hand's forward and up (each of length [`DIR_ONE`], perpendicular to within rounding) from
/// its aim pose's basis: forward is -z; up is y made perpendicular to forward (Gram-Schmidt).
/// A degenerate basis falls back: no forward gives the default frame's; an up along forward
/// takes the basis's x crossed with forward, then world up, made perpendicular.
#[must_use]
pub fn hand_dirs(aim: &FloatPose) -> (Vec3, Vec3) {
    let neg = |v: [f64; 3]| v.map(|c| -c);
    let z = wide(aim.z);
    let Some(forward) = unit_dir(neg(z)) else {
        let d = HandInput::default();
        return (d.forward, d.up);
    };
    let len = (z[0] * z[0] + z[1] * z[1] + z[2] * z[2]).sqrt();
    let f = neg(z).map(|c| c / len);
    let perpendicular = |v: [f64; 3]| {
        let along = v[0] * f[0] + v[1] * f[1] + v[2] * f[2];
        [
            v[0] - f[0] * along,
            v[1] - f[1] * along,
            v[2] - f[2] * along,
        ]
    };
    let x = wide(aim.x);
    // x × forward is up for a right-handed basis (x right, y up, -z forward).
    let x_cross_f = [
        x[1] * f[2] - x[2] * f[1],
        x[2] * f[0] - x[0] * f[2],
        x[0] * f[1] - x[1] * f[0],
    ];
    let up = [wide(aim.y), x_cross_f, [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]
        .into_iter()
        .find_map(|candidate| {
            let p = perpendicular(candidate);
            let len = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            (len > 1e-3).then(|| unit_dir(p)).flatten()
        })
        .unwrap_or(HandInput::default().up);
    (forward, up)
}

/// The tick's input for the world: `tick_us` long, the head and both hands (left, right)
/// converted as the module docs say.
#[must_use]
pub fn tick_input(tick_us: u32, head: &FloatPose, hands: &[FloatHand; 2]) -> TickInput {
    let (eyes, neck) = head_points(head);
    let hand = |h: &FloatHand| {
        let (forward, up) = hand_dirs(&h.aim);
        HandInput {
            forward,
            up,
            fist: Some(hand_dirs(&h.grip)),
            grip: h.grip_pressed,
            trigger: h.trigger_pressed,
            eject: h.eject_pressed,
        }
    };
    TickInput {
        tick_us,
        poses: Poses {
            eyes,
            neck,
            left_hand: point_mm(hands[0].grip.origin),
            right_hand: point_mm(hands[1].grip.origin),
        },
        hands: [hand(&hands[0]), hand(&hands[1])],
        action: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixed::Frame;

    fn rot_y(deg: f32) -> FloatPose {
        let (s, c) = deg.to_radians().sin_cos();
        FloatPose {
            origin: [0.0; 3],
            x: [c, 0.0, -s],
            y: [0.0, 1.0, 0.0],
            z: [s, 0.0, c],
        }
    }

    #[test]
    fn metres_round_to_the_nearest_millimetre() {
        assert_eq!(mm(1.2345), 1_235);
        assert_eq!(mm(-1.2345), -1_235);
        assert_eq!(mm(0.0004), 0);
        assert_eq!(mm(0.0006), 1);
        assert_eq!(mm(-0.0006), -1);
        assert_eq!(mm(f32::NAN), 0);
        assert_eq!(mm(f32::INFINITY), i32::MAX);
        assert_eq!(mm(-1e12), i32::MIN);
        assert_eq!(point_mm([0.25, 1.6, -0.65]), Vec3::new(250, 1_600, -650));
    }

    #[test]
    fn the_neck_sits_behind_and_below_the_eyes_in_the_heads_frame() {
        let mut head = FloatPose {
            origin: [0.1, 1.6, -0.2],
            ..FloatPose::default()
        };
        let (eyes, neck) = head_points(&head);
        assert_eq!(eyes, Vec3::new(100, 1_600, -200));
        assert_eq!(neck, Vec3::new(100, 1_520, -110));
        // Turned 90° to the left (facing -x): behind is +x.
        head.x = rot_y(90.0).x;
        head.z = rot_y(90.0).z;
        let (_, neck) = head_points(&head);
        assert_eq!(neck, Vec3::new(190, 1_520, -200));
        // Looking straight down: the head's up points ahead (-z) and its back points up.
        head.x = [1.0, 0.0, 0.0];
        head.y = [0.0, 0.0, -1.0];
        head.z = [0.0, 1.0, 0.0];
        let (eyes, neck) = head_points(&head);
        assert_eq!(neck - eyes, Vec3::new(0, 90, 80));
        // A scaled basis (Godot may hand one over) gives the same points.
        let scaled = FloatPose {
            origin: [0.1, 1.6, -0.2],
            x: [2.0, 0.0, 0.0],
            y: [0.0, 2.0, 0.0],
            z: [0.0, 0.0, 2.0],
        };
        assert_eq!(head_points(&scaled).1, Vec3::new(100, 1_520, -110));
    }

    #[test]
    fn turning_the_head_moves_the_eyes_more_than_the_neck() {
        // A head turning about its neck pivot: the eyes swing, the pivot stays.
        let pivot = [0.0_f32, 1.52, 0.09];
        let at = |deg: f32| {
            let r = rot_y(deg);
            let o = [0, 1, 2].map(|i| pivot[i] + r.y[i] * 0.08 - r.z[i] * 0.09);
            FloatPose { origin: o, ..r }
        };
        let (e0, n0) = head_points(&at(0.0));
        let (e1, n1) = head_points(&at(60.0));
        assert!((e1 - e0).length() > 80, "{:?}", e1 - e0);
        assert!((n1 - n0).length() <= 1, "{:?}", n1 - n0);
    }

    #[test]
    fn hand_directions_are_unit_and_orthonormal() {
        // Unrotated: forward -z, up y.
        let (f, u) = hand_dirs(&FloatPose::default());
        assert_eq!(f, Vec3::new(0, 0, -DIR_ONE));
        assert_eq!(u, Vec3::new(0, DIR_ONE, 0));
        // A skewed, scaled basis comes out perpendicular, unit, and right-handed.
        let skewed = FloatPose {
            origin: [0.0; 3],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, -0.4],
            z: [0.0, 0.3, 3.0],
        };
        let (f, u) = hand_dirs(&skewed);
        assert!((f.length() - DIR_ONE).abs() <= 1, "{f:?}");
        assert!((u.length() - DIR_ONE).abs() <= 1, "{u:?}");
        assert!(f.dot(u).abs() <= i64::from(DIR_ONE), "{}", f.dot(u)); // Within rounding.
        let frame = Frame::new(Vec3::ZERO, f, u);
        assert!(frame.right().x > DIR_ONE - 50, "{:?}", frame.right());
        // Forward follows -z exactly in direction.
        assert_eq!(f.y.signum(), -1);
        // Up along forward (pointing straight up with y = -z) falls back to x × forward.
        let degenerate = FloatPose {
            origin: [0.0; 3],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
            z: [0.0, -1.0, 0.0],
        };
        let (f, u) = hand_dirs(&degenerate);
        assert_eq!(f, Vec3::new(0, DIR_ONE, 0));
        assert_eq!(u, Vec3::new(0, 0, DIR_ONE));
        // No forward at all: the default frame.
        let none = FloatPose {
            z: [0.0; 3],
            ..FloatPose::default()
        };
        let d = HandInput::default();
        assert_eq!(hand_dirs(&none), (d.forward, d.up));
        let nan = FloatPose {
            z: [f32::NAN; 3],
            ..FloatPose::default()
        };
        assert_eq!(hand_dirs(&nan), (d.forward, d.up));
    }

    #[test]
    fn a_tick_input_takes_positions_from_the_grip_and_directions_from_the_aim() {
        let head = FloatPose {
            origin: [0.0, 1.6, 0.0],
            ..FloatPose::default()
        };
        let right = FloatHand {
            grip: FloatPose {
                origin: [0.25, 1.3, -0.35],
                // The grip pose's own basis is ignored for directions.
                x: [0.0, 1.0, 0.0],
                y: [-1.0, 0.0, 0.0],
                z: [0.0, 0.0, 1.0],
            },
            aim: rot_y(90.0),
            grip_pressed: true,
            trigger_pressed: false,
            eject_pressed: true,
        };
        let left = FloatHand {
            grip: FloatPose {
                origin: [-0.3, 1.1, -0.3],
                ..FloatPose::default()
            },
            trigger_pressed: true,
            eject_pressed: false,
            ..FloatHand::default()
        };
        let input = tick_input(8_333, &head, &[left, right]);
        assert_eq!(input.tick_us, 8_333);
        assert_eq!(input.poses.eyes, Vec3::new(0, 1_600, 0));
        assert_eq!(input.poses.neck, Vec3::new(0, 1_520, 90));
        assert_eq!(input.poses.left_hand, Vec3::new(-300, 1_100, -300));
        assert_eq!(input.poses.right_hand, Vec3::new(250, 1_300, -350));
        assert_eq!(input.hands[1].forward, Vec3::new(-DIR_ONE, 0, 0));
        assert_eq!(input.hands[1].up, Vec3::new(0, DIR_ONE, 0));
        assert!(input.hands[1].grip && !input.hands[1].trigger);
        assert!(!input.hands[0].grip && input.hands[0].trigger);
        assert!(!input.action);
    }
}
