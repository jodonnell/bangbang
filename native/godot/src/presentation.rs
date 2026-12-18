//! `PresentationTunables`: the feel values of the views and the audio (`res://presentation.tres`),
//! apart from the core's rules (`GameTunables`): the telegraph's glint and arm, the burst, the
//! death flash, and how the world's sound follows the time scale. Read once at load into a
//! [`Feel`]; a new resource holds [`Feel::default`]. Every value is an untried default, to be
//! tuned in the headset.

// godot-rust's `#[export]` generates `pub` accessors on this crate-private class.
#![allow(unreachable_pub)]

use godot::classes::{IResource, Resource};
use godot::prelude::*;

/// The feel values, as the views use them (metres, seconds, Hz).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Feel {
    /// The telegraph's glint at the muzzle: its size (m) when the arm goes up and when it fires.
    pub(crate) glint_start_m: f32,
    pub(crate) glint_end_m: f32,
    /// The part of the telegraph (0 to 1) the gun arm takes to come up.
    pub(crate) arm_raise_part: f32,
    /// The burst: pieces fly out at this speed (m/s of world time), take this part of the hit's
    /// velocity, spin at this rate (rad/s, times each piece's own 0.5 to 1.5), fall with this
    /// gravity (m/s²), and are gone after this long (s of world time).
    pub(crate) burst_speed: f32,
    pub(crate) burst_push: f32,
    pub(crate) burst_spin: f32,
    pub(crate) burst_gravity: f32,
    pub(crate) burst_lifetime: f32,
    /// Once the world is frozen (won or dead), effects time runs at this part of real time, so
    /// the last kill's burst still plays out, slowly.
    pub(crate) frozen_rate: f32,
    /// The death flash around the head: how long it fades (s, real) and its starting opacity.
    pub(crate) flash_seconds: f32,
    pub(crate) flash_alpha: f32,
    /// The World bus' low-pass cutoff at the slowest time and at real time (Hz, exponential in
    /// between), and its pitch at the slowest time (1 at real time).
    pub(crate) cutoff_min_hz: f32,
    pub(crate) cutoff_max_hz: f32,
    pub(crate) pitch_min: f32,
    /// A whizz waits this long (s, real) after the last; at most this many sounds start a tick.
    pub(crate) whizz_gap: f32,
    pub(crate) sounds_per_tick: u32,
}

impl Default for Feel {
    fn default() -> Self {
        Self {
            glint_start_m: 0.012,
            glint_end_m: 0.07,
            arm_raise_part: 0.35,
            burst_speed: 1.4,
            burst_push: 0.12,
            burst_spin: 7.0,
            burst_gravity: 6.0,
            burst_lifetime: 2.0,
            frozen_rate: 0.35,
            flash_seconds: 0.3,
            flash_alpha: 0.35,
            cutoff_min_hz: 500.0,
            cutoff_max_hz: 20_000.0,
            pitch_min: 0.6,
            whizz_gap: 0.12,
            sounds_per_tick: 6,
        }
    }
}

/// The feel values as a resource (see the module docs and [`Feel`]).
#[derive(GodotClass, Debug)]
#[class(base = Resource, tool)]
pub(crate) struct PresentationTunables {
    base: Base<Resource>,
    #[export_group(name = "Telegraph")]
    #[export]
    glint_start_m: f64,
    #[export]
    glint_end_m: f64,
    #[export]
    arm_raise_part: f64,
    #[export_group(name = "Burst")]
    #[export]
    burst_speed_m_s: f64,
    #[export]
    burst_push: f64,
    #[export]
    burst_spin_rad_s: f64,
    #[export]
    burst_gravity_m_s2: f64,
    #[export]
    burst_lifetime_s: f64,
    #[export]
    frozen_time_rate: f64,
    #[export_group(name = "Death flash")]
    #[export]
    flash_seconds: f64,
    #[export]
    flash_alpha: f64,
    #[export_group(name = "Audio")]
    #[export]
    audio_cutoff_min_hz: f64,
    #[export]
    audio_cutoff_max_hz: f64,
    #[export]
    audio_pitch_min: f64,
    #[export]
    audio_whizz_gap_s: f64,
    #[export]
    audio_sounds_per_tick: f64,
}

impl PresentationTunables {
    /// The values for the views.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Small values.
    pub(crate) fn to_feel(&self) -> Feel {
        Feel {
            glint_start_m: self.glint_start_m as _,
            glint_end_m: self.glint_end_m as _,
            arm_raise_part: self.arm_raise_part as _,
            burst_speed: self.burst_speed_m_s as _,
            burst_push: self.burst_push as _,
            burst_spin: self.burst_spin_rad_s as _,
            burst_gravity: self.burst_gravity_m_s2 as _,
            burst_lifetime: self.burst_lifetime_s as _,
            frozen_rate: self.frozen_time_rate as _,
            flash_seconds: self.flash_seconds as _,
            flash_alpha: self.flash_alpha as _,
            cutoff_min_hz: self.audio_cutoff_min_hz as _,
            cutoff_max_hz: self.audio_cutoff_max_hz as _,
            pitch_min: self.audio_pitch_min as _,
            whizz_gap: self.audio_whizz_gap_s as _,
            sounds_per_tick: self.audio_sounds_per_tick as _,
        }
    }
}

#[godot_api]
impl IResource for PresentationTunables {
    fn init(base: Base<Resource>) -> Self {
        let d = Feel::default();
        Self {
            base,
            glint_start_m: f64::from(d.glint_start_m),
            glint_end_m: f64::from(d.glint_end_m),
            arm_raise_part: f64::from(d.arm_raise_part),
            burst_speed_m_s: f64::from(d.burst_speed),
            burst_push: f64::from(d.burst_push),
            burst_spin_rad_s: f64::from(d.burst_spin),
            burst_gravity_m_s2: f64::from(d.burst_gravity),
            burst_lifetime_s: f64::from(d.burst_lifetime),
            frozen_time_rate: f64::from(d.frozen_rate),
            flash_seconds: f64::from(d.flash_seconds),
            flash_alpha: f64::from(d.flash_alpha),
            audio_cutoff_min_hz: f64::from(d.cutoff_min_hz),
            audio_cutoff_max_hz: f64::from(d.cutoff_max_hz),
            audio_pitch_min: f64::from(d.pitch_min),
            audio_whizz_gap_s: f64::from(d.whizz_gap),
            audio_sounds_per_tick: f64::from(d.sounds_per_tick),
        }
    }
}

#[godot_api]
impl PresentationTunables {
    /// Whether these are the defaults ([`Feel::default`]).
    #[func]
    fn is_default(&self) -> bool {
        self.to_feel() == Feel::default()
    }
}
