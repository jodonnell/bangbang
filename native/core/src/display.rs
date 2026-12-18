//! The headset's display: which refresh rate to ask the runtime for, how long a game tick is, and
//! how far the display moved on between two frames.
//!
//! Ticking (docs/plan.md *Frame rate*): the game steps exactly once per displayed frame, never a
//! second tick to catch up nor none when two frames start close together: pfp's FR53 found that
//! stepping by the wall clock gave frames of 0 or 2 ticks, and every extra tick landed on a frame
//! near its budget. The one tick covers the real time the display actually moved on
//! ([`tick_length_us`]): one refresh period on a frame shown on time, two after a late frame (so a
//! hand's speed, measured from pose deltas over the tick, stays true), clamped to
//! [`MAX_TICK_REFRESHES`] after a long stall so nothing is flung, and zero when the display time
//! did not move. [`DisplaySteps`] counts the frames of each kind for the headset log.

/// The rate the game runs at on the Quest 3 (docs/plan.md *Frame rate*).
pub const TARGET_REFRESH_HZ: f32 = 120.0;

/// The tick length (µs) without a headset: the flat rig on the desktop, the tests and the smoke
/// run tick as the headset does at its target rate, 1/120 s. Equal to `tick_us(TARGET_REFRESH_HZ)`.
pub const DESKTOP_TICK_US: u32 = 8_333;

/// The most refreshes one tick covers: a stall longer than this (a hitch, a system overlay)
/// advances the game by this much and no more.
pub const MAX_TICK_REFRESHES: u64 = 4;

/// Rates (Hz) a display can really run at. Anything else (a runtime reports 0 before its session
/// begins) is not trusted, and [`tick_us`] falls back to the target rate.
const PLAUSIBLE_HZ: std::ops::RangeInclusive<f32> = 30.0..=1000.0;

/// The rate in `available` (what the runtime offers, in Hz) that matches `target` within half a
/// hertz, or `None` when it offers none (the runtime then keeps its own default). Runtimes report
/// rates like 119.99, so this returns the runtime's own value, not `target`.
pub fn requestable_refresh_rate(available: &[f32], target: f32) -> Option<f32> {
    available
        .iter()
        .copied()
        .find(|rate| (rate - target).abs() < 0.5)
}

/// Whether the renderer (Godot's rendering method, `mobile`, with or without its driver) foveates
/// through the viewport's variable rate shading: Godot 4.7.2's Mobile renderer attaches OpenXR's
/// density map only when the viewport's `vrs_mode` is XR (`render_forward_mobile.cpp`), and
/// `OpenXRInterface.foveation_level` reads as set either way. Compatibility foveates its OpenGL
/// swapchains without it.
#[must_use]
pub fn foveates_through_vrs(renderer: &str) -> bool {
    renderer.split_whitespace().next() == Some("mobile")
}

/// One tick (µs) for a display refreshing at `refresh_hz`: its period, rounded to the nearest
/// microsecond. An implausible rate (0, negative, not finite, under 30 or over 1000 Hz) gives the
/// target rate's period.
#[must_use]
pub fn tick_us(refresh_hz: f32) -> u32 {
    let hz = if refresh_hz.is_finite() && PLAUSIBLE_HZ.contains(&refresh_hz) {
        refresh_hz
    } else {
        TARGET_REFRESH_HZ
    };
    let period = (1e6 / f64::from(hz)).round();
    // In 1_000..=33_334 by the range above.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let period = period as u32;
    period
}

/// The refreshes of `period_ns` the predicted display time moved on from `last_ns` to `now_ns`,
/// rounded to the nearest (0 when it did not move or went back), or `None` when there is no step
/// to measure: either time is 0 or less (none: the first frame, no headset), or no period.
#[must_use]
pub fn refreshes_between(last_ns: i64, now_ns: i64, period_ns: i64) -> Option<u64> {
    if last_ns <= 0 || now_ns <= 0 || period_ns <= 0 {
        return None;
    }
    Some(refreshes(now_ns - last_ns, period_ns))
}

/// The real time (µs) a tick covers, for a display of `period_us` whose predicted display time
/// moved on `refreshes` refreshes since the last tick: that many periods, at most
/// [`MAX_TICK_REFRESHES`]; 0 for a display that did not move on (the core does nothing in a tick of
/// 0); one period when there is no step to measure (`None`: the desktop, the first frame).
#[must_use]
pub fn tick_length_us(period_us: u32, refreshes: Option<u64>) -> u32 {
    let Some(refreshes) = refreshes else {
        return period_us;
    };
    // At most MAX_TICK_REFRESHES, so it fits.
    #[allow(clippy::cast_possible_truncation)]
    let refreshes = refreshes.min(MAX_TICK_REFRESHES) as u32;
    period_us.saturating_mul(refreshes)
}

/// Counts, frame by frame, how many display refreshes the runtime's predicted display time moved
/// on: one for a frame shown on time, two or more after a late frame (a refresh shown twice), none
/// when it did not move. Fed the predicted display time each frame (ns, any clock), the display
/// period (ns) and the ticks the frame ran. Integer only; never allocates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplaySteps {
    last_ns: Option<i64>,
    /// Frames recorded, the first one included.
    pub frames: u64,
    /// Ticks the recorded frames ran.
    pub ticks: u64,
    /// Frames that ran no tick, and frames that ran two or more.
    pub frames_without_tick: u64,
    pub frames_with_extra_ticks: u64,
    /// Frames whose display time moved on by exactly one refresh.
    pub on_time: u64,
    /// Frames whose display time did not move on (or went back).
    pub stalled: u64,
    /// Frames whose display time moved on by two refreshes or more: each follows a late frame.
    pub late: u64,
    /// The refreshes skipped in all: one per refresh past the first in a step.
    pub missed_refreshes: u64,
    /// Frames without a usable display time (none yet, or no period), which count no step.
    pub untimed: u64,
}

impl DisplaySteps {
    /// Records a frame shown at `display_ns` (0 or less for none) on a display of `period_ns`, that
    /// ran `ticks` ticks. Returns the refreshes the display moved on since the last frame with a
    /// display time, or `None` when there is no step to count (the first such frame, or none).
    pub fn record(&mut self, display_ns: i64, period_ns: i64, ticks: u32) -> Option<u64> {
        self.frames += 1;
        self.ticks += u64::from(ticks);
        match ticks {
            0 => self.frames_without_tick += 1,
            1 => {}
            _ => self.frames_with_extra_ticks += 1,
        }
        if display_ns <= 0 || period_ns <= 0 {
            self.untimed += 1;
            return None;
        }
        let last = self.last_ns.replace(display_ns);
        let Some(step) = last.and_then(|last| refreshes_between(last, display_ns, period_ns))
        else {
            self.untimed += 1;
            return None;
        };
        match step {
            0 => self.stalled += 1,
            1 => self.on_time += 1,
            n => {
                self.late += 1;
                self.missed_refreshes += n - 1;
            }
        }
        Some(step)
    }
}

/// `elapsed_ns` in whole refreshes of `period_ns` (> 0), rounded to the nearest; 0 for a step back.
fn refreshes(elapsed_ns: i64, period_ns: i64) -> u64 {
    if elapsed_ns <= 0 {
        return 0;
    }
    u64::try_from((elapsed_ns + period_ns / 2) / period_ns).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_mobile_foveates_through_the_viewport() {
        assert!(foveates_through_vrs("mobile"));
        assert!(foveates_through_vrs("mobile (vulkan)"));
        assert!(!foveates_through_vrs("gl_compatibility"));
        assert!(!foveates_through_vrs("gl_compatibility (opengl3)"));
        assert!(!foveates_through_vrs(""));
    }

    #[test]
    fn picks_the_runtimes_value_for_the_target() {
        let quest3 = [72.0, 80.0, 90.0, 119.99];
        assert_eq!(
            requestable_refresh_rate(&quest3, TARGET_REFRESH_HZ),
            Some(119.99)
        );
    }

    #[test]
    fn none_when_the_target_is_not_offered() {
        assert_eq!(
            requestable_refresh_rate(&[72.0, 90.0], TARGET_REFRESH_HZ),
            None
        );
        assert_eq!(requestable_refresh_rate(&[], TARGET_REFRESH_HZ), None);
    }

    #[test]
    fn a_tick_is_one_display_period() {
        assert_eq!(tick_us(120.0), 8_333);
        assert_eq!(tick_us(119.99), 8_334);
        assert_eq!(tick_us(90.0), 11_111);
        assert_eq!(tick_us(72.0), 13_889);
        assert_eq!(tick_us(TARGET_REFRESH_HZ), DESKTOP_TICK_US);
    }

    #[test]
    fn an_implausible_rate_ticks_at_the_target() {
        for rate in [0.0, -90.0, 5.0, 5_000.0, f32::NAN, f32::INFINITY] {
            assert_eq!(tick_us(rate), DESKTOP_TICK_US, "rate {rate}");
        }
    }

    const PERIOD: i64 = 8_333_333;

    #[test]
    fn a_tick_covers_the_refreshes_the_display_moved_on() {
        assert_eq!(tick_length_us(8_333, Some(1)), 8_333, "on time");
        assert_eq!(tick_length_us(8_333, Some(2)), 16_666, "after a late frame");
        assert_eq!(tick_length_us(8_333, Some(3)), 24_999);
        assert_eq!(
            tick_length_us(8_333, Some(0)),
            0,
            "the display did not move on"
        );
        assert_eq!(
            tick_length_us(8_333, None),
            8_333,
            "no display time: one period"
        );
    }

    #[test]
    fn a_long_stall_ticks_at_most_four_refreshes() {
        assert_eq!(MAX_TICK_REFRESHES, 4);
        assert_eq!(tick_length_us(8_333, Some(4)), 33_332);
        assert_eq!(tick_length_us(8_333, Some(5)), 33_332);
        assert_eq!(tick_length_us(8_333, Some(u64::MAX)), 33_332);
    }

    #[test]
    fn refreshes_between_display_times() {
        let t0 = 5_000_000_000;
        assert_eq!(refreshes_between(t0, t0 + PERIOD + 4_000, PERIOD), Some(1));
        assert_eq!(
            refreshes_between(t0, t0 + 2 * PERIOD - 4_000, PERIOD),
            Some(2)
        );
        assert_eq!(refreshes_between(t0, t0, PERIOD), Some(0));
        assert_eq!(
            refreshes_between(t0, t0 - PERIOD, PERIOD),
            Some(0),
            "a step back"
        );
        assert_eq!(refreshes_between(0, t0, PERIOD), None, "no last time");
        assert_eq!(refreshes_between(t0, 0, PERIOD), None, "no time now");
        assert_eq!(refreshes_between(t0, t0 + PERIOD, 0), None, "no period");
    }

    #[test]
    fn counts_frames_on_time_late_and_stalled() {
        let mut steps = DisplaySteps::default();
        let t0 = 1_000_000_000;
        assert_eq!(
            steps.record(t0, PERIOD, 1),
            None,
            "the first frame has no step"
        );
        // Jitter of a few µs either way still reads as one refresh.
        assert_eq!(steps.record(t0 + PERIOD + 3_000, PERIOD, 1), Some(1));
        assert_eq!(steps.record(t0 + 2 * PERIOD - 2_000, PERIOD, 1), Some(1));
        // A late frame: the display moved on two refreshes, then three.
        assert_eq!(steps.record(t0 + 4 * PERIOD, PERIOD, 1), Some(2));
        assert_eq!(steps.record(t0 + 7 * PERIOD, PERIOD, 1), Some(3));
        // The same display time again.
        assert_eq!(steps.record(t0 + 7 * PERIOD, PERIOD, 1), Some(0));
        assert_eq!(steps.frames, 6);
        assert_eq!(steps.ticks, 6);
        assert_eq!(steps.on_time, 2);
        assert_eq!(steps.late, 2);
        assert_eq!(steps.missed_refreshes, 3);
        assert_eq!(steps.stalled, 1);
        assert_eq!(steps.untimed, 1);
    }

    #[test]
    fn counts_frames_by_their_ticks() {
        let mut steps = DisplaySteps::default();
        steps.record(0, PERIOD, 1);
        steps.record(0, PERIOD, 0);
        steps.record(0, PERIOD, 2);
        steps.record(0, PERIOD, 3);
        assert_eq!(steps.frames, 4);
        assert_eq!(steps.ticks, 6);
        assert_eq!(steps.frames_without_tick, 1);
        assert_eq!(steps.frames_with_extra_ticks, 2);
        assert_eq!(steps.untimed, 4, "no display time, no step");
        assert_eq!(steps.on_time + steps.late + steps.stalled, 0);
    }

    #[test]
    fn a_frame_without_display_time_keeps_the_last_one() {
        let mut steps = DisplaySteps::default();
        steps.record(PERIOD, PERIOD, 1);
        steps.record(0, PERIOD, 1);
        assert_eq!(steps.record(2 * PERIOD, PERIOD, 1), Some(1));
        assert_eq!(steps.record(PERIOD, PERIOD, 1), Some(0), "a step back");
    }
}
