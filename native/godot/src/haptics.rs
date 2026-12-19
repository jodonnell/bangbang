//! Haptics: the world's events turned into controller pulses (docs/plan.md *Feel and polish*:
//! grab, fire, empty click, hit, throw, a faint pulse as bullets pass close).
//!
//! Each tick the events ask for pulses ([`Haptics::want`]); at the end of the tick at most one
//! goes to each hand, the strongest asked for, so a busy tick (an SMG burst, a shotgun's pellets
//! all blocked) can't spam the motor. A faint pulse (a near miss) also waits [`FAINT_GAP_US`] of
//! real time after the hand's last pulse. Pulses go to OpenXR's `haptic` action (the action map's
//! haptic output) on the hand's tracker when the headset runs; every pulse sent is also kept in a
//! small ring ([`Haptics::log`]), which the headless tests read in place of the motors.
//!
//! The strengths and lengths are untried defaults, to tune in the headset.

use godot::classes::XrInterface;
use godot::prelude::*;

use crate::input::{LEFT, RIGHT};

/// What a pulse is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PulseKind {
    Grab,
    Fire,
    Click,
    Throw,
    Block,
    Deflect,
    Punch,
    NearMiss,
    MagazineOut,
    MagazineIn,
    Slide,
    Start,
    Death,
}

impl PulseKind {
    /// (amplitude 0 to 1, duration in seconds).
    fn feel(self) -> (f32, f32) {
        match self {
            Self::Grab => (0.4, 0.03),
            Self::Fire => (0.9, 0.05),
            Self::Click => (0.25, 0.015),
            Self::Throw => (0.5, 0.04),
            Self::Block => (0.8, 0.06),
            Self::Deflect => (0.95, 0.07),
            Self::Punch => (1.0, 0.07),
            Self::NearMiss => (0.15, 0.02),
            Self::MagazineOut => (0.35, 0.025),
            Self::MagazineIn => (0.7, 0.04),
            Self::Slide => (0.85, 0.05),
            Self::Start => (0.5, 0.06),
            Self::Death => (1.0, 0.25),
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Grab => "grab",
            Self::Fire => "fire",
            Self::Click => "click",
            Self::Throw => "throw",
            Self::Block => "block",
            Self::Deflect => "deflect",
            Self::Punch => "punch",
            Self::NearMiss => "near_miss",
            Self::MagazineOut => "magazine_out",
            Self::MagazineIn => "magazine_in",
            Self::Slide => "slide",
            Self::Start => "start",
            Self::Death => "death",
        }
    }

    const ALL: [Self; 13] = [
        Self::Grab,
        Self::Fire,
        Self::Click,
        Self::Throw,
        Self::Block,
        Self::Deflect,
        Self::Punch,
        Self::NearMiss,
        Self::MagazineOut,
        Self::MagazineIn,
        Self::Slide,
        Self::Start,
        Self::Death,
    ];

    /// The kind with this [`PulseKind::name`].
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }

    fn faint(self) -> bool {
        self == Self::NearMiss
    }
}

/// A faint pulse waits this long (real µs) after the hand's last pulse.
const FAINT_GAP_US: i64 = 100_000;
/// Pulses kept for the tests.
const LOG: usize = 64;

/// A pulse sent: the hand, what for, and the real time (µs of ticks) it went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sent {
    pub(crate) hand: usize,
    pub(crate) kind: PulseKind,
    pub(crate) at_us: i64,
}

/// The pulses asked for this tick and the sink they go to.
#[derive(Debug)]
pub(crate) struct Haptics {
    wanted: [Option<PulseKind>; 2],
    last_at_us: [Option<i64>; 2],
    log: [Option<Sent>; LOG],
    /// Pulses sent so far (the log keeps the last [`LOG`]).
    pub(crate) sent: u64,
    xr: Option<XrSink>,
}

/// OpenXR's haptic output: the interface, the action's name and the hands' top-level paths, made
/// once. Godot 4.7.2's `trigger_haptic_pulse` maps a tracker name like `left_hand` to its path by
/// building a String on every call; the paths themselves go straight through.
#[derive(Debug)]
struct XrSink {
    interface: Gd<XrInterface>,
    action: GString,
    trackers: [StringName; 2],
}

impl Haptics {
    pub(crate) fn new() -> Self {
        Self {
            wanted: [None; 2],
            last_at_us: [None; 2],
            log: [None; LOG],
            sent: 0,
            xr: None,
        }
    }

    /// Sends pulses to the headset's controllers from now on.
    pub(crate) fn use_xr(&mut self, interface: Gd<XrInterface>) {
        self.xr = Some(XrSink {
            interface,
            action: GString::from("haptic"),
            trackers: [
                StringName::from("left_hand"),
                StringName::from("right_hand"),
            ],
        });
    }

    /// Asks for a pulse on `hand` this tick (the strongest asked for goes).
    pub(crate) fn want(&mut self, hand: usize, kind: PulseKind) {
        let Some(slot) = self.wanted.get_mut(hand) else {
            return;
        };
        if slot.is_none_or(|w| kind.feel().0 > w.feel().0) {
            *slot = Some(kind);
        }
    }

    /// Asks for a pulse on both hands.
    pub(crate) fn want_both(&mut self, kind: PulseKind) {
        self.want(LEFT, kind);
        self.want(RIGHT, kind);
    }

    /// Sends this tick's pulses, at real time `now_us`.
    pub(crate) fn flush(&mut self, now_us: i64) {
        for hand in [LEFT, RIGHT] {
            let Some(kind) = self.wanted[hand].take() else {
                continue;
            };
            if kind.faint() && self.last_at_us[hand].is_some_and(|t| now_us - t < FAINT_GAP_US) {
                continue;
            }
            self.last_at_us[hand] = Some(now_us);
            let (amplitude, duration) = kind.feel();
            if let Some(xr) = self.xr.as_mut() {
                xr.interface.trigger_haptic_pulse(
                    &xr.action,
                    &xr.trackers[hand],
                    0.0,
                    f64::from(amplitude),
                    f64::from(duration),
                    0.0,
                );
            }
            #[allow(clippy::cast_possible_truncation)] // Wraps round the ring.
            let at = (self.sent % LOG as u64) as usize;
            self.log[at] = Some(Sent {
                hand,
                kind,
                at_us: now_us,
            });
            self.sent += 1;
        }
    }

    /// Forgets the pulses asked for and when the last went (a restart).
    pub(crate) fn reset(&mut self) {
        self.wanted = [None; 2];
        self.last_at_us = [None; 2];
    }

    /// The pulses sent, oldest first (at most the last [`LOG`]).
    pub(crate) fn log(&self) -> impl Iterator<Item = &Sent> {
        let start = if self.sent > LOG as u64 {
            #[allow(clippy::cast_possible_truncation)]
            let s = (self.sent % LOG as u64) as usize;
            s
        } else {
            0
        };
        (0..LOG).filter_map(move |i| self.log[(start + i) % LOG].as_ref())
    }
}
