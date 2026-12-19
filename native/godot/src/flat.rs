//! The flat rig: the player rig's input from mouse and keyboard when no headset is running (the
//! Mac, `make run`). It moves a head and two hands as a headset would, so the rest of the game
//! cannot tell the difference. There is no locomotion in the game; moving the head a little inside
//! the play space is for testing dodges.
//!
//! Bindings (README *Flat rig*):
//!
//! | Input | Does |
//! | --- | --- |
//! | Click in the window | Captures the mouse (that click fires nothing); Esc releases it |
//! | Mouse (captured) | Looks around; the hands follow the view, so they aim where you look |
//! | W A S D | Moves the head within the 2 × 2 m play space |
//! | C (hold) | Crouches |
//! | Space (hold) | Raises both hands to the face (a guard) |
//! | Z / X (hold) | Punches with the left / right hand |
//! | Arrow keys (hold) | Moves both hands left, right, up and down |
//! | Left / right mouse button (captured) | Right / left trigger |
//! | Q / E (hold) | Left / right grip |
//! | R | Reloads the pistol you hold: the free hand does it |
//!
//! The motion here is plain maths on Godot's vector types; `PlayerRig` reads the devices into
//! [`FlatControls`] (or takes a test's), and [`FlatRig::advance`] does the rest.

use godot::builtin::EulerOrder;
use godot::prelude::*;

use crate::input::{HandInput, InputSnapshot, LEFT, RIGHT};

/// Radians the view turns per pixel of mouse motion.
pub(crate) const MOUSE_RADIANS_PER_PIXEL: f32 = 0.0025;
/// The furthest the view tilts up or down (radians), short of straight up or down.
const PITCH_LIMIT: f32 = 1.45;
/// The head's height standing and crouched (m).
pub(crate) const STAND_HEIGHT: f32 = 1.7;
const CROUCH_HEIGHT: f32 = 1.15;
/// How fast the head walks and crouches (m/s).
const WALK_SPEED: f32 = 1.2;
const CROUCH_SPEED: f32 = 2.5;
/// Half the play space's side (m): the head stays within ±this of the start on x and z.
pub(crate) const PLAY_HALF_SIDE: f32 = 1.0;
/// Where each hand rests, in the head's space (m): low and ahead, either side.
pub(crate) const HAND_REST: [Vector3; 2] = [
    Vector3::new(-0.18, -0.25, -0.4),
    Vector3::new(0.18, -0.25, -0.4),
];
/// How much higher a raised hand is (m), and how much further ahead a punching one.
const RAISE_LIFT: f32 = 0.2;
pub(crate) const PUNCH_REACH: f32 = 0.3;
/// How fast a hand moves to where the keys put it (m/s): a punch is a fast hand.
pub(crate) const HAND_SPEED: f32 = 4.0;
/// How fast the arrow keys move the hands (m/s), and how far they go from rest (m).
const NUDGE_SPEED: f32 = 0.5;
const NUDGE_LIMIT: f32 = 0.3;

/// What the player holds down this tick, read from the devices or given by a test.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FlatControls {
    /// The view's turn since the last tick (radians): x turns right, y tilts down.
    pub(crate) look: Vector2,
    /// The walking direction, each axis -1 to 1: x right, y forward.
    pub(crate) walk: Vector2,
    pub(crate) crouch: bool,
    pub(crate) raise: bool,
    /// By hand.
    pub(crate) punch: [bool; 2],
    /// The hands' move, each axis -1 to 1: x right, y up.
    pub(crate) nudge: Vector2,
    pub(crate) trigger: [bool; 2],
    pub(crate) grip: [bool; 2],
    pub(crate) reload: bool,
}

/// The flat rig's state: the view's angles, the head's position and the hands' places by the head.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FlatRig {
    /// Radians: yaw positive turns left (about +Y), pitch positive looks up.
    yaw: f32,
    pitch: f32,
    /// In the rig's space.
    head: Vector3,
    /// Where the arrow keys have moved the hands from rest, in the head's space.
    nudge: Vector3,
    /// Each hand's place in the head's space.
    hands: [Vector3; 2],
}

impl Default for FlatRig {
    fn default() -> Self {
        Self {
            yaw: 0.0,
            pitch: 0.0,
            head: Vector3::new(0.0, STAND_HEIGHT, 0.0),
            nudge: Vector3::ZERO,
            hands: HAND_REST,
        }
    }
}

impl FlatRig {
    /// Moves the rig by `controls` held for `dt` seconds.
    pub(crate) fn advance(&mut self, controls: &FlatControls, dt: f32) {
        self.yaw -= controls.look.x;
        self.pitch = (self.pitch - controls.look.y).clamp(-PITCH_LIMIT, PITCH_LIMIT);

        let walk = controls.walk.limit_length(Some(1.0)) * (WALK_SPEED * dt);
        let (sin, cos) = self.yaw.sin_cos();
        let forward = Vector3::new(-sin, 0.0, -cos);
        let right = Vector3::new(cos, 0.0, -sin);
        let moved = self.head + right * walk.x + forward * walk.y;
        let height = if controls.crouch {
            CROUCH_HEIGHT
        } else {
            STAND_HEIGHT
        };
        let y = move_toward(self.head.y, height, CROUCH_SPEED * dt);
        self.head = Vector3::new(
            moved.x.clamp(-PLAY_HALF_SIDE, PLAY_HALF_SIDE),
            y,
            moved.z.clamp(-PLAY_HALF_SIDE, PLAY_HALF_SIDE),
        );

        let nudge = Vector3::new(controls.nudge.x, controls.nudge.y, 0.0);
        self.nudge = (self.nudge + nudge * (NUDGE_SPEED * dt))
            .clamp(Vector3::splat(-NUDGE_LIMIT), Vector3::splat(NUDGE_LIMIT));
        for side in [LEFT, RIGHT] {
            let mut target = HAND_REST[side] + self.nudge;
            if controls.raise {
                target.y += RAISE_LIFT;
            }
            if controls.punch[side] {
                target.z -= PUNCH_REACH;
            }
            self.hands[side] = self.hands[side].move_toward(target, HAND_SPEED * dt);
        }
    }

    /// The input this state gives with `controls` held.
    pub(crate) fn snapshot(&self, controls: &FlatControls) -> InputSnapshot {
        let view = Basis::from_euler(EulerOrder::YXZ, Vector3::new(self.pitch, self.yaw, 0.0));
        let head = Transform3D::new(view, self.head);
        let hand = |side: usize| {
            let value = |held: bool| if held { 1.0 } else { 0.0 };
            HandInput {
                tracked: true,
                transform: Transform3D::new(view, head * self.hands[side]),
                aim: None,
                trigger: value(controls.trigger[side]),
                trigger_pressed: controls.trigger[side],
                grip: value(controls.grip[side]),
                grip_pressed: controls.grip[side],
                eject: false,
            }
        };
        InputSnapshot {
            head,
            head_tracked: true,
            hands: [hand(LEFT), hand(RIGHT)],
            reload: controls.reload,
        }
    }
}

fn move_toward(from: f32, to: f32, delta: f32) -> f32 {
    if (to - from).abs() <= delta {
        to
    } else {
        from + delta.copysign(to - from)
    }
}
