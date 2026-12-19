//! The player's input for one tick: where the head and both hands are, and how far each hand's
//! trigger and grip are pulled. `PlayerRig` builds one per tick from the headset, the flat rig or a
//! scripted pose source; the core gets it, quantized, from M1b on. Poses are in the rig's space
//! (the XR origin's: metres, the floor at y = 0, -Z ahead at the start).
//!
//! Tests and the smoke run write snapshots as dictionaries (`PlayerRig.script_poses()`) and read
//! them back (`GameRoot.snapshot()`):
//!
//! ```text
//! { "head": Transform3D, "head_tracked": bool,
//!   "left":  { "transform": Transform3D, "tracked": bool, "aim": Basis,
//!              "trigger": float, "trigger_pressed": bool, "grip": float, "grip_pressed": bool,
//!              "eject": bool },
//!   "right": { ...the same } }
//! ```
//!
//! Reading one, a missing key takes its default: the identity transform, tracked, values 0, and a
//! button pressed when its value reaches [`PRESS_THRESHOLD`]. `aim` (the way the hand points, see
//! [`HandInput::aim`]) is written only when the hand has one, and read as the transform's basis
//! when missing.
//!
//! An untracked hand presses nothing: whatever the source says, a snapshot's untracked hand has
//! its trigger and grip at 0 and released, and keeps the transform of the tick before
//! ([`InputSnapshot::released_when_untracked`]). A controller that drops out with its trigger held
//! must not keep a gun firing or a prop held.

use godot::prelude::*;

use crate::gloves::GRIP_TILT;

/// Index of the left hand in [`InputSnapshot::hands`].
pub(crate) const LEFT: usize = 0;
/// Index of the right hand.
pub(crate) const RIGHT: usize = 1;
/// The dictionary key of each hand, by index.
pub(crate) const HAND_KEYS: [&str; 2] = ["left", "right"];
/// A trigger or grip value at or above this counts as pressed when a scripted pose gives none.
pub(crate) const PRESS_THRESHOLD: f32 = 0.5;

/// One hand's controller.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HandInput {
    /// Whether the runtime tracks it this tick. An untracked hand keeps its last transform.
    pub(crate) tracked: bool,
    /// The controller's grip pose in the rig's space.
    pub(crate) transform: Transform3D,
    /// The controller's aim pose's basis, when it differs from the grip pose's (the headset's
    /// controllers): the way the hand points, which the core's hand frame (a gun's barrel) takes.
    /// `None` (the flat rig, scripts): the grip pose's basis.
    pub(crate) aim: Option<Basis>,
    /// How far the trigger is pulled, 0 to 1.
    pub(crate) trigger: f32,
    pub(crate) trigger_pressed: bool,
    /// How far the grip is squeezed, 0 to 1.
    pub(crate) grip: f32,
    pub(crate) grip_pressed: bool,
    /// The magazine button: A on the right controller, X on the left.
    pub(crate) eject: bool,
}

impl Default for HandInput {
    fn default() -> Self {
        Self {
            tracked: false,
            transform: Transform3D::IDENTITY,
            aim: None,
            trigger: 0.0,
            trigger_pressed: false,
            grip: 0.0,
            grip_pressed: false,
            eject: false,
        }
    }
}

/// Everything the player does in one tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct InputSnapshot {
    /// The head (the camera between the eyes) in the rig's space.
    pub(crate) head: Transform3D,
    pub(crate) head_tracked: bool,
    /// By [`LEFT`] and [`RIGHT`].
    pub(crate) hands: [HandInput; 2],
    /// The flat rig's reload key: the game moves the free hand through a reload
    /// (`game_core::reloader`). Not in the dictionary.
    pub(crate) reload: bool,
}

impl Default for InputSnapshot {
    fn default() -> Self {
        Self {
            head: Transform3D::IDENTITY,
            head_tracked: false,
            hands: [HandInput::default(); 2],
            reload: false,
        }
    }
}

impl InputSnapshot {
    /// This snapshot with every untracked hand released and left where `last` had it (module
    /// docs).
    #[must_use]
    pub(crate) fn released_when_untracked(mut self, last: &Self) -> Self {
        for (hand, last) in self.hands.iter_mut().zip(&last.hands) {
            if !hand.tracked {
                *hand = HandInput {
                    tracked: false,
                    transform: last.transform,
                    aim: last.aim,
                    ..HandInput::default()
                };
            }
        }
        self
    }

    /// As a dictionary (module docs). Allocates: for tests and tools, not the tick.
    pub(crate) fn to_dictionary(self) -> VarDictionary {
        let mut dict = vdict! {
            "head" => self.head,
            "head_tracked" => self.head_tracked,
        };
        for (key, hand) in HAND_KEYS.iter().zip(&self.hands) {
            dict.set(*key, &hand.to_dictionary());
        }
        dict
    }

    /// From a dictionary (module docs); missing keys take their defaults.
    pub(crate) fn from_dictionary(dict: &VarDictionary) -> Self {
        let mut hands = [HandInput::default(); 2];
        for (hand, key) in hands.iter_mut().zip(HAND_KEYS) {
            *hand = dict
                .get(key)
                .and_then(|value| value.try_to::<VarDictionary>().ok())
                .map_or_else(HandInput::scripted_default, |hand| {
                    HandInput::from_dictionary(&hand)
                });
        }
        Self {
            head: transform(dict, "head"),
            head_tracked: flag(dict, "head_tracked").unwrap_or(true),
            hands,
            reload: false,
        }
    }
}

impl HandInput {
    /// The basis the hand points by: the aim pose's, or the grip pose's without one.
    pub(crate) fn aim_basis(&self) -> Basis {
        self.aim.unwrap_or(self.transform.basis)
    }

    /// The basis of the closed fist (-z through it towards the thumb): the grip pose's. A hand
    /// without an aim of its own has its aim for a transform, and its fist is turned up from it as
    /// a controller's is.
    pub(crate) fn fist_basis(&self) -> Basis {
        if self.aim.is_some() {
            self.transform.basis
        } else {
            self.transform.basis * Basis::from_axis_angle(Vector3::RIGHT, GRIP_TILT)
        }
    }

    /// A scripted hand's defaults: tracked at the identity, nothing pressed.
    fn scripted_default() -> Self {
        Self {
            tracked: true,
            ..Self::default()
        }
    }

    fn to_dictionary(self) -> VarDictionary {
        let mut dict = vdict! {
            "transform" => self.transform,
            "tracked" => self.tracked,
            "trigger" => self.trigger,
            "trigger_pressed" => self.trigger_pressed,
            "grip" => self.grip,
            "grip_pressed" => self.grip_pressed,
            "eject" => self.eject,
        };
        if let Some(aim) = self.aim {
            dict.set("aim", aim);
        }
        dict
    }

    fn from_dictionary(dict: &VarDictionary) -> Self {
        let trigger = number(dict, "trigger").clamp(0.0, 1.0);
        let grip = number(dict, "grip").clamp(0.0, 1.0);
        Self {
            tracked: flag(dict, "tracked").unwrap_or(true),
            transform: transform(dict, "transform"),
            aim: dict
                .get("aim")
                .and_then(|value| value.try_to::<Basis>().ok()),
            trigger,
            trigger_pressed: flag(dict, "trigger_pressed").unwrap_or(trigger >= PRESS_THRESHOLD),
            grip,
            grip_pressed: flag(dict, "grip_pressed").unwrap_or(grip >= PRESS_THRESHOLD),
            eject: flag(dict, "eject").unwrap_or(false),
        }
    }
}

fn transform(dict: &VarDictionary, key: &str) -> Transform3D {
    dict.get(key)
        .and_then(|value| value.try_to::<Transform3D>().ok())
        .unwrap_or(Transform3D::IDENTITY)
}

fn flag(dict: &VarDictionary, key: &str) -> Option<bool> {
    dict.get(key).and_then(|value| value.try_to::<bool>().ok())
}

/// A float or an int under `key`, as f32; 0 when missing.
fn number(dict: &VarDictionary, key: &str) -> f32 {
    let Some(value) = dict.get(key) else {
        return 0.0;
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)] // Values of 0 to 1.
    let number = value
        .try_to::<f64>()
        .ok()
        .or_else(|| value.try_to::<i64>().ok().map(|int| int as f64))
        .unwrap_or(0.0) as f32;
    number
}
