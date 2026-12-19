//! Between Godot's floats and the core's integers: the tick's input into the core (through
//! `game_core::pose`, where the rules for it live and are tested), and the core's state back into
//! transforms for drawing. Nothing here allocates.

use game_core::fixed::{Frame, Vec3, DIR_ONE, MM_PER_M};
use game_core::pose::{tick_input, FloatHand, FloatPose};
use game_core::world::TickInput;
use godot::prelude::*;

use crate::input::{HandInput, InputSnapshot};

/// The core's input for a tick of `tick_us` from the rig's snapshot: the head's eyes and neck,
/// each hand's grip position, aim and fist directions and its buttons (`game_core::pose`).
pub(crate) fn snapshot_input(snapshot: &InputSnapshot, tick_us: u32) -> TickInput {
    let hand = |h: &HandInput| FloatHand {
        grip: float_pose(&Transform3D::new(h.fist_basis(), h.transform.origin)),
        aim: float_pose(&Transform3D::new(h.aim_basis(), h.transform.origin)),
        grip_pressed: h.grip_pressed,
        trigger_pressed: h.trigger_pressed,
        eject_pressed: h.eject,
    };
    tick_input(
        tick_us,
        &float_pose(&snapshot.head),
        &[hand(&snapshot.hands[0]), hand(&snapshot.hands[1])],
    )
}

fn float_pose(t: &Transform3D) -> FloatPose {
    let a = |v: Vector3| [v.x, v.y, v.z];
    FloatPose {
        origin: a(t.origin),
        x: a(t.basis.col_a()),
        y: a(t.basis.col_b()),
        z: a(t.basis.col_c()),
    }
}

/// A point in mm as metres.
pub(crate) fn metres(v: Vec3) -> Vector3 {
    #[allow(clippy::cast_precision_loss)] // Millimetres in a room: exact in f32.
    let f = |c: i32| c as f32 / MM_PER_M as f32;
    Vector3::new(f(v.x), f(v.y), f(v.z))
}

/// A direction of length [`DIR_ONE`] (or any length) as a unit vector; zero stays zero.
pub(crate) fn unit(v: Vec3) -> Vector3 {
    #[allow(clippy::cast_precision_loss)] // Within ±2^14.
    let f = |c: i32| c as f32 / DIR_ONE as f32;
    Vector3::new(f(v.x), f(v.y), f(v.z)).normalized_or_zero()
}

/// A hand frame's orientation as a Godot basis: x right, y up, -z forward.
pub(crate) fn frame_basis(frame: &Frame) -> Basis {
    let forward = unit(frame.forward);
    let up = unit(frame.up);
    let right = forward.cross(up).normalized_or_zero();
    // Re-orthogonalize the rounding away: up from right and forward.
    let up = right.cross(forward);
    Basis::from_cols(right, up, -forward)
}

/// A basis whose -z points along `axis` (a prop's capsule axis, an enemy's facing), its up as near
/// world up as it can be.
pub(crate) fn axis_basis(axis: Vector3) -> Basis {
    let z = -axis.normalized_or_zero();
    if z == Vector3::ZERO {
        return Basis::IDENTITY;
    }
    let hint = if z.y.abs() > 0.99 {
        Vector3::BACK
    } else {
        Vector3::UP
    };
    let x = hint.cross(z).normalized();
    let y = z.cross(x);
    Basis::from_cols(x, y, z)
}
