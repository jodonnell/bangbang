//! World time: how fast it runs, from how the player moves.
//!
//! Each tick the bridge passes the real tick length and the tracked positions of the neck and both
//! hands. [`TimeModel`] turns them into a time scale; [`WorldClock`] advances world time by
//! `tick × scale` and keeps the running total.
//!
//! ```text
//! speed(src) = |pos now − pos about one window ago| / that time        (mm/s, per source)
//! motion     = max over sources of weight(src) × max(0, speed(src) − deadzone)
//! target     = clamp(min + motion / full_speed, min, 1)
//! scale      = move_toward(scale, target, (1 − min) × tick / (rise or fall time))
//! ```
//!
//! - Only positions are inputs, so turning the head in place barely counts. The head's speed is
//!   read at [`Poses::neck`], not at the eyes, which swing on a ~10 cm arm when the head turns.
//! - Speed is measured over a short window of real time, not one tick, so a 1 mm quantization flip
//!   or tracking jitter reads as a tiny speed, and the deadzone can be small.
//! - Smoothing is a linear approach with a rate set in real time: the scale climbs from `min` to 1
//!   in `rise_us` and falls back in `fall_us`, whatever the tick rate.
//! - An action (firing, throwing, punching) adds a burst of world time, delivered over the next
//!   ticks at `burst_rate`: during a burst world time runs at least that fast.
//!
//! The scale is an integer in parts of [`SCALE_ONE`] (a million). Everything is integer and
//! deterministic.

use crate::fixed::{saturate_u32, Vec3, US_PER_S};

/// A time scale of 1: world time runs at real time.
pub const SCALE_ONE: u32 = 1_000_000;
/// The slowest a burst can be delivered: a tenth of real time.
pub const MIN_BURST_RATE: u32 = SCALE_ONE / 10;
/// Samples of past poses kept to measure speed over a window (covers 533 ms at 120 Hz, and the
/// default window at up to 1 kHz).
const HISTORY: usize = 64;

/// Every constant of the time model. The bridge fills it from the tunables resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TimeTunables {
    /// The scale when standing still, in parts of [`SCALE_ONE`].
    pub min_scale: u32,
    /// The weighted speed above the deadzone, in mm/s, at which time runs at real time.
    pub full_speed_mm_s: u32,
    /// Speeds below this (mm/s, per source) count as still: tracking jitter and sway.
    pub deadzone_mm_s: u32,
    /// How much head speed counts, in parts per thousand.
    pub head_weight_permille: u32,
    /// How much each hand's speed counts, in parts per thousand.
    pub hand_weight_permille: u32,
    /// The real time over which speed is measured, in µs.
    pub speed_window_us: u32,
    /// Real µs for the scale to climb from `min_scale` to 1.
    pub rise_us: u32,
    /// Real µs for the scale to fall from 1 to `min_scale`.
    pub fall_us: u32,
    /// World µs of time one action buys.
    pub burst_world_us: u32,
    /// How fast a burst is delivered, in parts of [`SCALE_ONE`]: world µs per real µs.
    pub burst_rate: u32,
    /// The most burst time that can be owed at once, in world µs.
    pub burst_max_pending_us: u32,
}

impl Default for TimeTunables {
    /// Starting values, to be tuned on the headset.
    fn default() -> Self {
        Self {
            min_scale: 30_000,             // 0.03: almost stopped, but visibly alive.
            full_speed_mm_s: 1_000,        // A brisk lean or step.
            deadzone_mm_s: 50,             // Above jitter plus 1 mm quantization over the window.
            head_weight_permille: 1_000,   // The head counts fully.
            hand_weight_permille: 400,     // Hands count less: a hand at 2.5 m/s is full speed.
            speed_window_us: 50_000,       // 6 ticks at 120 Hz.
            rise_us: 50_000,               // Responsive.
            fall_us: 200_000,              // No strobing when you stop.
            burst_world_us: 80_000,        // An action buys 80 ms of world time...
            burst_rate: SCALE_ONE,         // ...delivered at real-time speed.
            burst_max_pending_us: 240_000, // Three actions' worth.
        }
    }
}

impl TimeTunables {
    /// The same tunables, with values that would divide by zero, stop world time for good or
    /// leave a burst owed forever clamped to something usable: `min_scale` to 1 ppm..=1 and
    /// `burst_rate` to at least [`MIN_BURST_RATE`]. The model applies this to whatever it is given.
    #[must_use]
    pub fn sanitized(self) -> Self {
        Self {
            min_scale: self.min_scale.clamp(1, SCALE_ONE),
            burst_rate: self.burst_rate.max(MIN_BURST_RATE),
            full_speed_mm_s: self.full_speed_mm_s.max(1),
            speed_window_us: self.speed_window_us.max(1),
            rise_us: self.rise_us.max(1),
            fall_us: self.fall_us.max(1),
            ..self
        }
    }
}

/// Tracked positions this tick, in mm, in the play space.
///
/// The head is passed as two points, both computed by the bridge from the headset's full pose:
/// `eyes`, the midpoint between the eyes (the head hitbox, what enemies aim at, the torso's
/// anchor), and `neck`, the head's pivot (about 80 mm below and 90 mm behind the eyes, in the
/// head's own frame), whose motion drives the time scale. A fixed world-space offset can't stand
/// in for either: the neck sits behind the eyes in whatever direction the head faces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Poses {
    /// The midpoint between the eyes. The time model ignores it.
    pub eyes: Vec3,
    /// The head's pivot near the top of the neck: the head's speed for the time model.
    pub neck: Vec3,
    pub left_hand: Vec3,
    pub right_hand: Vec3,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
struct Sample {
    real_us: i64,
    poses: Poses,
}

/// The time model's state: the current scale, recent poses and any burst still owed.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TimeModel {
    tunables: TimeTunables,
    scale: u32,
    /// World µs of burst still to deliver.
    pending_burst_us: u32,
    /// Real µs since the model started.
    real_us: i64,
    /// A ring of recent samples; `newest` is the index of the last one written.
    history: [Sample; HISTORY],
    newest: usize,
    count: usize,
}

/// What the model decided for one tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TimeStep {
    /// The motion scale, in parts of [`SCALE_ONE`].
    pub scale: u32,
    /// World µs that a burst guarantees this tick (0 when none is owed).
    pub burst_us: u32,
}

impl TimeModel {
    #[must_use]
    pub fn new(tunables: TimeTunables) -> Self {
        let tunables = tunables.sanitized();
        Self {
            scale: tunables.min_scale,
            tunables,
            pending_burst_us: 0,
            real_us: 0,
            history: [Sample::default(); HISTORY],
            newest: 0,
            count: 0,
        }
    }

    #[must_use]
    pub fn tunables(&self) -> &TimeTunables {
        &self.tunables
    }

    /// The current scale, in parts of [`SCALE_ONE`].
    #[must_use]
    pub fn scale(&self) -> u32 {
        self.scale
    }

    /// World µs of burst still owed.
    #[must_use]
    pub fn pending_burst_us(&self) -> u32 {
        self.pending_burst_us
    }

    /// Forgets past poses, so the next tick measures no speed: for a recenter or tracking loss,
    /// where positions jump without the player moving.
    pub fn forget_motion(&mut self) {
        self.count = 0;
    }

    /// One tick: `tick_us` of real time has passed, the player is at `poses`, and `action` says
    /// whether they fired, threw or punched this tick.
    pub fn tick(&mut self, tick_us: u32, poses: &Poses, action: bool) -> TimeStep {
        let t = self.tunables;
        if tick_us == 0 {
            return TimeStep {
                scale: self.scale,
                burst_us: 0,
            };
        }
        self.real_us += i64::from(tick_us);
        self.push(poses);

        let target = self.target();
        let span = u64::from(SCALE_ONE - t.min_scale);
        let (current, target) = (u64::from(self.scale), u64::from(target));
        let over = if target > current {
            t.rise_us
        } else {
            t.fall_us
        };
        let max_step = (span * u64::from(tick_us) + u64::from(over) / 2) / u64::from(over);
        let next = if target > current {
            (current + max_step).min(target)
        } else {
            current.saturating_sub(max_step).max(target)
        };
        self.scale = saturate_u32(next.into());

        if action {
            self.pending_burst_us = self
                .pending_burst_us
                .saturating_add(t.burst_world_us)
                .min(t.burst_max_pending_us.max(t.burst_world_us));
        }
        let chunk = u64::from(tick_us) * u64::from(t.burst_rate) / u64::from(SCALE_ONE);
        let burst_us = saturate_u32(chunk.into()).min(self.pending_burst_us);
        self.pending_burst_us -= burst_us;

        TimeStep {
            scale: self.scale,
            burst_us,
        }
    }

    fn push(&mut self, poses: &Poses) {
        self.newest = (self.newest + 1) % HISTORY;
        self.history[self.newest] = Sample {
            real_us: self.real_us,
            poses: *poses,
        };
        self.count = (self.count + 1).min(HISTORY);
    }

    /// The scale that the current motion asks for.
    fn target(&self) -> u32 {
        let t = &self.tunables;
        let Some(then) = self.reference() else {
            return t.min_scale;
        };
        let now = self.history[self.newest];
        // Until a full window of history exists (just after the start or `forget_motion`), divide
        // by the window anyway: a jitter step over one short tick must not read as a fast move.
        let dt = (now.real_us - then.real_us).max(t.speed_window_us.into());
        let speed = |a: Vec3, b: Vec3, weight: u32| -> u64 {
            let raw = speed_mm_s(b - a, dt);
            raw.saturating_sub(t.deadzone_mm_s.into()) * u64::from(weight) / 1_000
        };
        let (p, q) = (then.poses, now.poses);
        let motion = speed(p.neck, q.neck, t.head_weight_permille)
            .max(speed(p.left_hand, q.left_hand, t.hand_weight_permille))
            .max(speed(p.right_hand, q.right_hand, t.hand_weight_permille));
        let extra = u128::from(motion) * u128::from(SCALE_ONE) / u128::from(t.full_speed_mm_s);
        let target = u128::from(t.min_scale) + extra;
        saturate_u32(target.min(SCALE_ONE.into()))
    }

    /// The sample to measure speed from: the newest one at least a window old, or the oldest kept
    /// if none is that old yet (the speed is then still divided by the whole window). `None` with
    /// only the current sample.
    fn reference(&self) -> Option<Sample> {
        let now = self.history[self.newest].real_us;
        let window = i64::from(self.tunables.speed_window_us);
        let mut found = None;
        for back in 1..self.count {
            let s = self.history[(self.newest + HISTORY - back) % HISTORY];
            found = Some(s);
            if now - s.real_us >= window {
                break;
            }
        }
        found
    }
}

/// The speed, in mm/s, of covering `delta` mm in `dt_us` µs.
fn speed_mm_s(delta: Vec3, dt_us: i64) -> u64 {
    let Ok(dt) = u128::try_from(dt_us) else {
        return 0;
    };
    if dt == 0 {
        return 0;
    }
    let per_s = u128::try_from(US_PER_S).unwrap_or(1);
    let sq = u128::from(delta.length_sq()) * per_s * per_s / (dt * dt);
    u64::try_from(sq.isqrt()).unwrap_or(u64::MAX)
}

/// What one tick of the clock did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ClockTick {
    /// The motion scale, in parts of [`SCALE_ONE`].
    pub scale: u32,
    /// World µs that passed this tick: `tick × scale`, or the burst's share if that is more.
    pub world_dt_us: u32,
}

/// World time, driven by the time model.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct WorldClock {
    model: TimeModel,
    now_us: i64,
    /// The fraction of a world µs not yet delivered, in parts of [`SCALE_ONE`].
    remainder: u64,
}

impl WorldClock {
    #[must_use]
    pub fn new(tunables: TimeTunables) -> Self {
        Self {
            model: TimeModel::new(tunables),
            now_us: 0,
            remainder: 0,
        }
    }

    /// World µs since the start.
    #[must_use]
    pub fn now_us(&self) -> i64 {
        self.now_us
    }

    #[must_use]
    pub fn model(&self) -> &TimeModel {
        &self.model
    }

    pub fn model_mut(&mut self) -> &mut TimeModel {
        &mut self.model
    }

    /// One tick of real time; see [`TimeModel::tick`].
    pub fn tick(&mut self, tick_us: u32, poses: &Poses, action: bool) -> ClockTick {
        let step = self.model.tick(tick_us, poses, action);
        // Carry the fraction of a µs to the next tick, so slow time doesn't drift.
        let scaled = u64::from(tick_us) * u64::from(step.scale) + self.remainder;
        let one = u64::from(SCALE_ONE);
        self.remainder = scaled % one;
        let normal = saturate_u32((scaled / one).into());
        let world_dt_us = normal.max(step.burst_us);
        self.now_us += i64::from(world_dt_us);
        ClockTick {
            scale: step.scale,
            world_dt_us,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ_120: u32 = 8_333;
    const HZ_90: u32 = 11_111;
    const HZ_72: u32 = 13_889;

    fn still() -> Poses {
        Poses {
            eyes: Vec3::new(0, 1_680, -90),
            neck: Vec3::new(0, 1_600, 0),
            left_hand: Vec3::new(-250, 1_100, -300),
            right_hand: Vec3::new(250, 1_100, -300),
        }
    }

    fn min() -> u32 {
        TimeTunables::default().min_scale
    }

    /// Poses with the head moved `dx` mm along x.
    fn head_at(dx: i32) -> Poses {
        let mut p = still();
        p.neck.x += dx;
        p
    }

    /// Head x position at real time `t_us` when moving at `mm_s` since time 0.
    fn moving(mm_s: i64, t_us: i64) -> i32 {
        i32::try_from(mm_s * t_us / US_PER_S).unwrap()
    }

    /// A tiny deterministic random source (an LCG), so jitter tests repeat exactly.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            self.0 >> 33
        }
    }

    #[test]
    fn stays_at_min_when_still() {
        let mut clock = WorldClock::new(TimeTunables::default());
        for _ in 0..1_200 {
            let tick = clock.tick(HZ_120, &still(), false);
            assert_eq!(tick.scale, min());
        }
        // 10 s of real time at 0.03 is 300 ms of world time, to the µs.
        assert_eq!(clock.now_us(), 1_200 * i64::from(HZ_120) * 3 / 100);
    }

    #[test]
    fn stays_at_min_with_jitter_below_the_deadzone() {
        // Each axis of each source flickers by a millimetre (quantization of a pose sitting on a
        // rounding boundary), at random, every tick.
        let mut clock = WorldClock::new(TimeTunables::default());
        let mut rng = Lcg(7);
        let mut jitter = |v: Vec3| {
            let mut f = || i32::try_from(rng.next() % 2).unwrap();
            Vec3::new(v.x + f(), v.y + f(), v.z + f())
        };
        for _ in 0..2_400 {
            let s = still();
            let p = Poses {
                eyes: s.eyes,
                neck: jitter(s.neck),
                left_hand: jitter(s.left_hand),
                right_hand: jitter(s.right_hand),
            };
            assert_eq!(clock.tick(HZ_120, &p, false).scale, min());
        }
    }

    #[test]
    fn turning_the_head_in_place_stays_at_min() {
        // Looking around moves the tracked neck point by a millimetre or two at most: a 1.5 mm
        // circle, once a second. The eyes swing round it on a 90 mm arm, and don't count.
        let mut clock = WorldClock::new(TimeTunables::default());
        for i in 0..1_200_u32 {
            let angle = f64::from(i) * f64::from(HZ_120) / 1e6 * std::f64::consts::TAU;
            #[allow(clippy::cast_possible_truncation)]
            let (dx, dz) = (
                (angle.cos() * 1.5).round() as i32,
                (angle.sin() * 1.5).round() as i32,
            );
            let mut p = still();
            p.neck.x += dx;
            p.neck.z += dz;
            #[allow(clippy::cast_possible_truncation)]
            let (ex, ez) = (
                (angle.sin() * 90.0).round() as i32,
                (-angle.cos() * 90.0).round() as i32,
            );
            p.eyes = p.neck + Vec3::new(ex, 80, ez);
            assert_eq!(clock.tick(HZ_120, &p, false).scale, min(), "tick {i}");
        }
    }

    #[test]
    fn rises_to_one_when_moving_fast() {
        let mut clock = WorldClock::new(TimeTunables::default());
        let mut t = 0;
        for _ in 0..60 {
            t += i64::from(HZ_120);
            clock.tick(HZ_120, &head_at(moving(1_500, t)), false);
        }
        assert_eq!(clock.model().scale(), SCALE_ONE);
        // At full speed a tick of real time is a tick of world time.
        t += i64::from(HZ_120);
        let tick = clock.tick(HZ_120, &head_at(moving(1_500, t)), false);
        assert_eq!(tick.world_dt_us, HZ_120);
    }

    #[test]
    fn scale_tracks_speed_between_min_and_one() {
        // Half of full speed above the deadzone gives min + 0.5.
        let tunables = TimeTunables::default();
        let speed = i64::from(tunables.deadzone_mm_s + tunables.full_speed_mm_s / 2);
        let mut clock = WorldClock::new(tunables);
        let mut t = 0;
        for _ in 0..120 {
            t += i64::from(HZ_120);
            clock.tick(HZ_120, &head_at(moving(speed, t)), false);
        }
        let want = min() + SCALE_ONE / 2;
        let got = clock.model().scale();
        // 1 mm of rounding over the 50 ms window is 20 mm/s, 2% of the scale.
        assert!(got.abs_diff(want) <= 20_000, "{got} vs {want}");
    }

    #[test]
    fn hands_count_less_than_the_head() {
        let tunables = TimeTunables::default();
        let speed = i64::from(tunables.deadzone_mm_s) + 500;
        // 0: the head moves, 1: the right hand, 2: the left hand.
        let run = |which: u8| {
            let mut clock = WorldClock::new(tunables);
            let mut t = 0;
            for _ in 0..120 {
                t += i64::from(HZ_120);
                let mut p = still();
                match which {
                    0 => p.neck.x += moving(speed, t),
                    1 => p.right_hand.x += moving(speed, t),
                    _ => p.left_hand.z -= moving(speed, t),
                }
                clock.tick(HZ_120, &p, false);
            }
            clock.model().scale()
        };
        let (head, hand, left) = (run(0), run(1), run(2));
        assert_eq!(left, hand, "both hands count the same");
        assert!(
            head.abs_diff(min() + SCALE_ONE / 2) <= 20_000,
            "head {head}"
        );
        assert!(
            hand.abs_diff(min() + SCALE_ONE / 5) <= 20_000,
            "hand {hand}"
        );
    }

    /// Real µs from the start of a fast move until the scale reaches 1, and from the end of the
    /// move until it is back at min.
    fn rise_and_fall(tick_us: u32) -> (i64, i64) {
        let mut clock = WorldClock::new(TimeTunables::default());
        let tick = i64::from(tick_us);
        // Settle, still.
        for _ in 0..100 {
            clock.tick(tick_us, &still(), false);
        }
        // Move fast (20 m/s: the target saturates on the first tick at every rate).
        let (mut t, mut rise) = (0, None);
        while t < 500_000 {
            t += tick;
            let s = clock
                .tick(tick_us, &head_at(moving(20_000, t)), false)
                .scale;
            if s == SCALE_ONE && rise.is_none() {
                rise = Some(t);
            }
        }
        let stop_x = moving(20_000, t);
        let (mut since, mut fall) = (0, None);
        while fall.is_none() && since < 2_000_000 {
            since += tick;
            if clock.tick(tick_us, &head_at(stop_x), false).scale == min() {
                fall = Some(since);
            }
        }
        (rise.unwrap(), fall.unwrap())
    }

    #[test]
    fn rise_and_fall_take_their_time_at_any_tick_rate() {
        let t = TimeTunables::default();
        // Rise: min to 1 takes rise_us, rounded up to a whole tick.
        let rise_ideal = i64::from(t.rise_us);
        // Fall: the speed window drains first (the window, give or take a tick), then fall_us.
        let fall_ideal = i64::from(t.fall_us) + i64::from(t.speed_window_us);
        let mut results = Vec::new();
        for tick in [HZ_72, HZ_90, HZ_120] {
            let (rise, fall) = rise_and_fall(tick);
            let tick = i64::from(tick);
            assert!(
                (rise_ideal..rise_ideal + tick).contains(&rise),
                "rise {rise} at tick {tick}, want {rise_ideal}"
            );
            assert!(
                (fall_ideal - tick..fall_ideal + 2 * tick).contains(&fall),
                "fall {fall} at tick {tick}, want {fall_ideal}"
            );
            results.push((rise, fall));
        }
        // And the rates agree with each other within one slow tick.
        for (rise, fall) in &results {
            assert!(
                (rise - results[0].0).abs() <= i64::from(HZ_72),
                "{results:?}"
            );
            assert!(
                (fall - results[0].1).abs() <= 2 * i64::from(HZ_72),
                "{results:?}"
            );
        }
        // Falling is slower than rising.
        assert!(results
            .iter()
            .all(|(r, f)| f - i64::from(t.speed_window_us) > 3 * r));
    }

    #[test]
    fn world_time_over_a_move_is_the_same_at_any_tick_rate() {
        // 1 s of real time: still, a lean, still. World time elapsed should agree across rates.
        let run = |tick_us: u32| {
            let mut clock = WorldClock::new(TimeTunables::default());
            let mut t = 0_i64;
            while t < 1_000_000 {
                t += i64::from(tick_us);
                let x = if t < 300_000 {
                    0
                } else if t < 600_000 {
                    moving(1_200, t - 300_000)
                } else {
                    moving(1_200, 300_000)
                };
                clock.tick(tick_us, &head_at(x), false);
            }
            // Normalize to exactly 1 s of real time.
            clock.now_us() * 1_000_000 / t
        };
        let (a, b, c) = (run(HZ_72), run(HZ_90), run(HZ_120));
        // About 300 ms of full time plus the ramps, plus the min floor.
        assert!((350_000..500_000).contains(&c), "{c}");
        // Within 2% of each other.
        for other in [a, b] {
            assert!((other - c).abs() <= c / 50, "{a} {b} {c}");
        }
    }

    #[test]
    fn action_burst_delivers_its_world_time_then_stops() {
        let t = TimeTunables::default();
        let mut clock = WorldClock::new(t);
        for _ in 0..100 {
            clock.tick(HZ_120, &still(), false);
        }
        let floor = clock.tick(HZ_120, &still(), false).world_dt_us;
        assert!(
            (249..=250).contains(&floor),
            "8333 µs at 0.03 is 249.99 µs: {floor}"
        );
        let start = clock.now_us();
        let mut burst_ticks = 0;
        let first = clock.tick(HZ_120, &still(), true);
        assert_eq!(first.world_dt_us, HZ_120, "the burst starts the same tick");
        let mut tick = first;
        while tick.world_dt_us > floor + 1 {
            burst_ticks += 1;
            tick = clock.tick(HZ_120, &still(), false);
        }
        let delivered = clock.now_us() - start - i64::from(tick.world_dt_us);
        assert_eq!(delivered, i64::from(t.burst_world_us), "exactly the burst");
        assert_eq!(burst_ticks, 10, "80 ms at real time is 10 ticks of 8.3 ms");
        assert_eq!(clock.model().pending_burst_us(), 0);
        assert_eq!(
            clock.model().scale(),
            min(),
            "a burst doesn't touch the motion scale"
        );
        // And it's over: back to the floor.
        for _ in 0..50 {
            assert!(clock.tick(HZ_120, &still(), false).world_dt_us <= floor + 1);
        }
    }

    #[test]
    fn bursts_add_up_to_a_cap() {
        let t = TimeTunables::default();
        let mut model = TimeModel::new(t);
        for _ in 0..10 {
            model.tick(1, &still(), true);
        }
        assert!(model.pending_burst_us() <= t.burst_max_pending_us);
        assert!(model.pending_burst_us() + 10 >= t.burst_max_pending_us);
    }

    #[test]
    fn a_zero_tick_does_nothing() {
        let mut clock = WorldClock::new(TimeTunables::default());
        let before = clock.clone();
        let tick = clock.tick(0, &head_at(5_000), true);
        assert_eq!(tick.world_dt_us, 0);
        assert_eq!(clock, before);
    }

    #[test]
    fn forgetting_motion_ignores_a_tracking_jump() {
        let mut clock = WorldClock::new(TimeTunables::default());
        for _ in 0..10 {
            clock.tick(HZ_120, &still(), false);
        }
        clock.model_mut().forget_motion();
        for _ in 0..10 {
            assert_eq!(clock.tick(HZ_120, &head_at(2_000), false).scale, min());
        }
    }

    #[test]
    fn broken_tunables_are_sanitized() {
        let broken = TimeTunables {
            min_scale: 5 * SCALE_ONE,
            full_speed_mm_s: 0,
            speed_window_us: 0,
            rise_us: 0,
            fall_us: 0,
            ..TimeTunables::default()
        };
        let mut clock = WorldClock::new(broken);
        for i in 0..100 {
            let tick = clock.tick(HZ_120, &head_at(i * 10), i % 7 == 0);
            assert_eq!(tick.scale, SCALE_ONE);
        }
        // A zero floor would stop world time for good, and a zero burst rate would owe bursts
        // forever: both are clamped.
        let frozen = TimeTunables {
            min_scale: 0,
            burst_rate: 0,
            ..TimeTunables::default()
        };
        let mut clock = WorldClock::new(frozen);
        assert_eq!(clock.model().scale(), 1);
        clock.tick(HZ_120, &still(), true);
        for _ in 0..100 {
            clock.tick(HZ_120, &still(), false);
        }
        assert_eq!(
            clock.model().pending_burst_us(),
            0,
            "the burst was delivered"
        );
        assert!(clock.now_us() >= i64::from(frozen.burst_world_us));
    }
}
