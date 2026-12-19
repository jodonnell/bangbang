//! Guns: their kinds and stats, ammo, the fire cooldown in world time, the SMG's burst and the
//! shotgun's fixed pellet pattern.
//!
//! A gun is a prop (see `prop`) with a [`Gun`] state. Ammo counts trigger pulls: rounds for the
//! pistol, shells for the shotgun, bursts for the SMG. An empty gun clicks. The pistol takes
//! magazines (`reload`); the others don't reload, and you throw them.
//!
//! Everything a gun waits for (its cooldown, the gaps in a burst) is measured in **world** time, so
//! a still player can't empty a gun into a frozen room: each shot buys a burst of world time, and
//! the cooldown runs out only as world time passes.

use crate::fixed::{Frame, Vec3};

/// The most bullets one round fires (the shotgun's pellets).
pub const MAX_PELLETS: usize = 6;
/// The most rounds one trigger pull fires (the SMG's burst).
pub const MAX_BURST: usize = 3;

/// The pellet ring around the centre pellet: cos and sin, in permille, of 0°, 72°, 144°, 216° and
/// 288°. Fixed, so a shotgun blast is the same every time.
const RING: [(i32, i32); MAX_PELLETS - 1] = [
    (1_000, 0),
    (309, 951),
    (-809, 588),
    (-809, -588),
    (309, -951),
];

/// The three guns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GunKind {
    Pistol,
    Shotgun,
    Smg,
}

impl GunKind {
    /// Whether it is loaded by magazines (`reload`).
    #[must_use]
    pub fn takes_magazines(self) -> bool {
        matches!(self, Self::Pistol)
    }
}

/// One gun kind's numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GunStats {
    /// Trigger pulls a full gun has: rounds, shells or bursts.
    pub shots: u8,
    /// Bullets per round: 1, or the shotgun's pellets (1 at the centre, the rest on a ring), at
    /// most [`MAX_PELLETS`].
    pub pellets: u8,
    /// Rounds per trigger pull: 1, or the SMG's burst, at most [`MAX_BURST`].
    pub burst: u8,
    /// World µs between the rounds of a burst.
    pub burst_interval_us: u32,
    /// World µs from a pull until the next pull fires. At least the whole burst.
    pub cooldown_us: u32,
    /// In mm/s. Player bullets are faster than the turret's and enemies'.
    pub bullet_speed_mm_s: i32,
    /// How wide the pellet ring is: sideways mm per mm forward, in permille (the tangent of the
    /// cone's half-angle). 0 for single-bullet guns.
    pub spread_permille: i32,
    /// The muzzle in the hand's frame, in mm (`x` right, `y` up, `z` forward).
    pub muzzle: Vec3,
    /// Where the gun's centre sits in the hand's frame when held: guns snap to this grip.
    pub grip: Vec3,
}

impl GunStats {
    /// The same stats with counts clamped to what the pool sizes allow (1..=[`MAX_PELLETS`]
    /// pellets, 1..=[`MAX_BURST`] rounds) and a cooldown no shorter than the burst.
    #[must_use]
    pub fn sanitized(self) -> Self {
        let pellets = self.pellets.clamp(1, max_u8(MAX_PELLETS));
        let burst = self.burst.clamp(1, max_u8(MAX_BURST));
        let whole_burst = u32::from(burst) * self.burst_interval_us;
        Self {
            pellets,
            burst,
            cooldown_us: self.cooldown_us.max(whole_burst).max(1),
            bullet_speed_mm_s: self.bullet_speed_mm_s.max(1),
            ..self
        }
    }
}

fn max_u8(n: usize) -> u8 {
    u8::try_from(n).unwrap_or(u8::MAX)
}

/// Every gun kind's stats. The bridge fills it from the tunables resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WeaponTunables {
    pub pistol: GunStats,
    pub shotgun: GunStats,
    pub smg: GunStats,
}

impl Default for WeaponTunables {
    /// Starting values, to be tuned on the headset.
    fn default() -> Self {
        Self {
            pistol: GunStats {
                shots: 8,
                pellets: 1,
                burst: 1,
                burst_interval_us: 0,
                cooldown_us: 150_000,
                bullet_speed_mm_s: 12_000,
                spread_permille: 0,
                muzzle: Vec3::new(0, 60, 160),
                grip: Vec3::new(0, 30, 40),
            },
            shotgun: GunStats {
                shots: 2,
                pellets: 6,
                burst: 1,
                burst_interval_us: 0,
                cooldown_us: 500_000,
                bullet_speed_mm_s: 10_000,
                spread_permille: 90, // About 5°: a 27 cm ring at 3 m.
                muzzle: Vec3::new(0, 50, 520),
                grip: Vec3::new(0, 20, 200),
            },
            smg: GunStats {
                shots: 3,
                pellets: 1,
                burst: 3,
                burst_interval_us: 70_000,
                cooldown_us: 400_000,
                bullet_speed_mm_s: 12_000,
                spread_permille: 0,
                muzzle: Vec3::new(0, 60, 260),
                grip: Vec3::new(0, 30, 80),
            },
        }
    }
}

impl WeaponTunables {
    #[must_use]
    pub fn stats(&self, kind: GunKind) -> &GunStats {
        match kind {
            GunKind::Pistol => &self.pistol,
            GunKind::Shotgun => &self.shotgun,
            GunKind::Smg => &self.smg,
        }
    }

    /// Every kind's stats sanitized (see [`GunStats::sanitized`]).
    #[must_use]
    pub fn sanitized(self) -> Self {
        Self {
            pistol: self.pistol.sanitized(),
            shotgun: self.shotgun.sanitized(),
            smg: self.smg.sanitized(),
        }
    }
}

/// What pulling the trigger did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pull {
    /// The first round of the pull fires now.
    Fired,
    /// Out of ammo: a click.
    Click,
    /// Still cooling down: nothing happens (the pull is not queued).
    Cooling,
}

/// One gun's state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Gun {
    /// Trigger pulls left, the one in the chamber among them.
    pub shots_left: u8,
    /// Whether the next one is in the chamber: the pistol's slide brings it up from the magazine as
    /// it closes, after a shot or drawn by hand.
    pub chambered: bool,
    /// The magazine in it (a prop's index), if it takes them and has one.
    pub magazine: Option<usize>,
    /// Trigger pulls that have fired so far.
    pub pulls: u16,
    /// World µs from which the next pull fires.
    pub ready_at_us: i64,
    /// Rounds of the current burst still to fire.
    pub burst_left: u8,
    /// World µs at which the burst's next round is due.
    pub next_round_us: i64,
}

impl Gun {
    /// A full gun, ready to fire.
    #[must_use]
    pub fn new(stats: &GunStats) -> Self {
        Self {
            shots_left: stats.shots,
            chambered: stats.shots > 0,
            ..Self::default()
        }
    }

    /// Whether it has rounds but none in the chamber: its slide is back, and waits to be drawn.
    #[must_use]
    pub fn needs_slide(&self) -> bool {
        !self.chambered && self.shots_left > 0
    }

    /// Takes its magazine out: which, and the rounds in it. The round in the chamber stays.
    pub fn take_magazine(&mut self) -> Option<(usize, u8)> {
        let magazine = self.magazine.take()?;
        let chamber = u8::from(self.chambered);
        let rounds = self.shots_left.saturating_sub(chamber);
        self.shots_left = chamber;
        Some((magazine, rounds))
    }

    /// Puts `magazine` in, with `rounds` in it.
    pub fn insert(&mut self, magazine: usize, rounds: u8) {
        self.magazine = Some(magazine);
        self.shots_left = self.shots_left.saturating_add(rounds);
    }

    /// The slide was drawn and let go: the next round goes into the chamber, if there is one.
    pub fn draw_slide(&mut self) {
        self.chambered = self.shots_left > 0;
    }

    /// The trigger was pressed at world time `now_us`.
    pub fn pull(&mut self, stats: &GunStats, now_us: i64) -> Pull {
        if !self.chambered {
            return Pull::Click;
        }
        if now_us < self.ready_at_us {
            return Pull::Cooling;
        }
        self.shots_left -= 1;
        self.chambered = self.shots_left > 0;
        self.pulls = self.pulls.saturating_add(1);
        self.ready_at_us = now_us + i64::from(stats.cooldown_us);
        self.burst_left = stats.burst.saturating_sub(1);
        self.next_round_us = now_us + i64::from(stats.burst_interval_us);
        Pull::Fired
    }

    /// The world time of the burst's next round if it is due by `now_us`, which it then counts
    /// as fired. Call until `None` to fire every round due this tick.
    pub fn due_round(&mut self, stats: &GunStats, now_us: i64) -> Option<i64> {
        if self.burst_left == 0 || self.next_round_us > now_us {
            return None;
        }
        let at = self.next_round_us;
        self.burst_left -= 1;
        self.next_round_us += i64::from(stats.burst_interval_us);
        Some(at)
    }

    /// Stops a burst (the gun left the hand).
    pub fn stop_burst(&mut self) {
        self.burst_left = 0;
    }
}

/// The muzzle's position for a gun held in `hand`.
#[must_use]
pub fn muzzle(stats: &GunStats, hand: &Frame) -> Vec3 {
    hand.to_world(stats.muzzle)
}

/// The velocities of one round's bullets, in mm/s, into `out`; returns how many. The first flies
/// along the hand's forward; the others sit on a ring at `spread_permille`, starting to the right
/// and going round through up, 72° apart.
pub fn round_velocities(stats: &GunStats, hand: &Frame, out: &mut [Vec3; MAX_PELLETS]) -> usize {
    let n = usize::from(stats.pellets).clamp(1, MAX_PELLETS);
    let (fwd, right, up) = (hand.forward, hand.right(), hand.up);
    out[0] = fwd.with_length(stats.bullet_speed_mm_s);
    for (slot, &(c, s)) in out[1..n].iter_mut().zip(RING.iter()) {
        let k = i64::from(stats.spread_permille);
        let dir = fwd.scale(1_000, 1)
            + right.scale(i64::from(c) * k, 1_000)
            + up.scale(i64::from(s) * k, 1_000);
        *slot = dir.with_length(stats.bullet_speed_mm_s);
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixed::DIR_ONE;

    fn stats() -> WeaponTunables {
        WeaponTunables::default().sanitized()
    }

    #[test]
    fn ammo_per_kind_and_an_empty_click() {
        let t = stats();
        for (kind, shots) in [
            (GunKind::Pistol, 8),
            (GunKind::Shotgun, 2),
            (GunKind::Smg, 3),
        ] {
            let s = t.stats(kind);
            let mut gun = Gun::new(s);
            let mut now = 0;
            let mut fired = 0;
            for _ in 0..10 {
                match gun.pull(s, now) {
                    Pull::Fired => fired += 1,
                    Pull::Click => break,
                    Pull::Cooling => panic!("waited out the cooldown"),
                }
                now += i64::from(s.cooldown_us);
            }
            assert_eq!(fired, shots, "{kind:?}");
            assert_eq!(gun.pull(s, now), Pull::Click, "{kind:?} stays empty");
            assert_eq!(gun.shots_left, 0);
        }
    }

    #[test]
    fn the_cooldown_runs_in_world_time() {
        let t = stats();
        let s = &t.pistol;
        let mut gun = Gun::new(s);
        assert_eq!(gun.pull(s, 1_000), Pull::Fired);
        let ready = 1_000 + i64::from(s.cooldown_us);
        assert_eq!(gun.pull(s, ready - 1), Pull::Cooling);
        assert_eq!(gun.shots_left, 7, "a pull while cooling costs nothing");
        assert_eq!(gun.pull(s, ready), Pull::Fired);
    }

    #[test]
    fn an_smg_pull_fires_its_burst_over_world_time() {
        let t = stats();
        let s = &t.smg;
        let mut gun = Gun::new(s);
        assert_eq!(gun.pull(s, 0), Pull::Fired);
        let gap = i64::from(s.burst_interval_us);
        assert_eq!(gun.due_round(s, gap - 1), None, "not due yet");
        assert_eq!(gun.due_round(s, gap), Some(gap));
        assert_eq!(gun.due_round(s, gap), None);
        // A long step catches up on both remaining rounds at once, at their own times.
        let mut gun = Gun::new(s);
        gun.pull(s, 0);
        assert_eq!(gun.due_round(s, 10 * gap), Some(gap));
        assert_eq!(gun.due_round(s, 10 * gap), Some(2 * gap));
        assert_eq!(gun.due_round(s, 10 * gap), None, "three rounds a burst");
        assert_eq!(gun.shots_left, 2, "a burst is one shot");
        // Stopped bursts fire nothing more.
        let mut gun = Gun::new(s);
        gun.pull(s, 0);
        gun.stop_burst();
        assert_eq!(gun.due_round(s, 10 * gap), None);
    }

    #[test]
    fn sanitizing_keeps_the_cooldown_past_the_burst() {
        let mut s = stats().smg;
        s.cooldown_us = 1;
        s.burst = 99;
        s.pellets = 0;
        let s = s.sanitized();
        assert_eq!(usize::from(s.burst), MAX_BURST);
        assert_eq!(s.pellets, 1);
        assert_eq!(s.cooldown_us, 3 * s.burst_interval_us);
    }

    #[test]
    fn a_magazine_comes_out_but_the_chambered_round_stays() {
        let t = stats();
        let s = &t.pistol;
        let mut gun = Gun::new(s);
        assert_eq!(gun.take_magazine(), None, "none in it");
        gun.magazine = Some(3);
        gun.pull(s, 0);
        assert_eq!(gun.take_magazine(), Some((3, 6)), "seven left, one up");
        assert_eq!(gun.shots_left, 1);
        // Reloaded with a round up: ready at once, with one more than a magazine holds.
        gun.insert(4, s.shots);
        assert!(!gun.needs_slide());
        assert_eq!(gun.shots_left, 9);
        let mut now = i64::from(s.cooldown_us);
        while gun.pull(s, now) == Pull::Fired {
            now += i64::from(s.cooldown_us);
        }
        assert_eq!(gun.pulls, 10);
        assert_eq!(gun.take_magazine(), Some((4, 0)));
        // Reloaded empty: it clicks until the slide is drawn.
        gun.draw_slide();
        assert!(!gun.chambered, "nothing to bring up");
        gun.insert(3, 6);
        assert!(gun.needs_slide());
        assert_eq!(gun.pull(s, now), Pull::Click);
        gun.draw_slide();
        assert_eq!(gun.pull(s, now), Pull::Fired);
        assert_eq!(gun.shots_left, 5);
    }

    /// The angle between two vectors, in degrees.
    fn degrees(a: Vec3, b: Vec3) -> f64 {
        let f = |v: Vec3| [f64::from(v.x), f64::from(v.y), f64::from(v.z)];
        let (a, b) = (f(a), f(b));
        let dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let len = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        (dot / (len(a) * len(b)))
            .clamp(-1.0, 1.0)
            .acos()
            .to_degrees()
    }

    #[test]
    fn the_shotgun_pattern_is_fixed_and_spread_as_specified() {
        let t = stats();
        let s = &t.shotgun;
        // A hand aimed along +x, tilted: any frame works the same.
        let hand = Frame::new(
            Vec3::new(100, 1_200, -50),
            Vec3::new(5, 0, -2),
            Vec3::new(0, 1, 0),
        );
        let mut a = [Vec3::ZERO; MAX_PELLETS];
        let mut b = [Vec3::ZERO; MAX_PELLETS];
        assert_eq!(round_velocities(s, &hand, &mut a), 6);
        round_velocities(s, &hand, &mut b);
        assert_eq!(a, b, "deterministic");
        // The cone's half-angle: atan(90/1000) is 5.14°.
        let half_angle = (f64::from(s.spread_permille) / 1_000.0).atan().to_degrees();
        assert!(degrees(a[0], hand.forward) < 0.05, "the centre pellet");
        for (i, p) in a.iter().enumerate() {
            let speed = p.length();
            assert!(
                (speed - s.bullet_speed_mm_s).abs() <= 2,
                "pellet {i}: {speed}"
            );
            if i > 0 {
                let off = degrees(*p, hand.forward);
                assert!((off - half_angle).abs() < 0.05, "pellet {i}: {off}°");
                // Neighbours on the ring are 72° apart around the axis: the chord between two
                // ring pellets subtends 2·asin(sin(half)·sin(36°)).
                let next = a[if i == 5 { 1 } else { i + 1 }];
                let want = 2.0
                    * (half_angle.to_radians().sin() * 36_f64.to_radians().sin())
                        .asin()
                        .to_degrees();
                let got = degrees(*p, next);
                assert!((got - want).abs() < 0.05, "pellets {i}: {got}° vs {want}°");
            }
        }
        // The first ring pellet is to the right of the aim, the second up and to the right.
        let right = hand.right();
        assert!(a[1].dot(right) > 0 && a[1].dot(hand.up).abs() < i64::from(DIR_ONE) * 20);
        assert!(a[2].dot(hand.up) > 0);
    }

    #[test]
    fn single_bullet_guns_fire_along_the_aim_from_the_muzzle() {
        let t = stats();
        let hand = Frame::default();
        let mut out = [Vec3::ZERO; MAX_PELLETS];
        assert_eq!(round_velocities(&t.pistol, &hand, &mut out), 1);
        assert_eq!(out[0], Vec3::new(0, 0, -t.pistol.bullet_speed_mm_s));
        let m = t.pistol.muzzle;
        assert_eq!(muzzle(&t.pistol, &hand), Vec3::new(m.x, m.y, -m.z));
    }
}
