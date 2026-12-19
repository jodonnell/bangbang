//! Grabbable things: guns and plain props (a bottle, an ashtray, a mug, a bat), their states and
//! flight, and the hand tracking that throwing and punching read.
//!
//! A prop is resting at a spot, held in a hand, thrown or falling. Held props follow the hand in
//! real time; thrown and falling ones are part of the slowed world and fly in **world** time:
//! a throw keeps the hand's speed in mm per world second, so in slow time it drifts away slowly.
//!
//! Flight is ballistic (`origin + v·t + ½·g·t²`, computed from the release, not summed, as
//! bullets are), bounces at most once, then comes to rest. The prop's capsule keeps the hand's
//! orientation at release: `spin` is for drawing only, collision doesn't rotate.
//!
//! The props live in a fixed array made at level load (at most [`MAX_PROPS`]); nothing is created
//! during play.

use crate::fixed::{saturate_i32, Frame, Vec3, DIR_ONE, US_PER_S};
use crate::shape::Shape;
use crate::weapon::{Gun, GunKind};

/// The most props a level can hold, guns included.
pub const MAX_PROPS: usize = 32;
/// How many kinds of prop there are.
pub const PROP_KINDS: usize = 8;
/// Hand samples kept to measure hand velocity: 24 ticks covers 192 ms at 120 Hz, enough for a
/// throw's lookback and window together.
const TRACK: usize = 24;

/// What a prop is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PropKind {
    Pistol,
    Shotgun,
    Smg,
    Bottle,
    Ashtray,
    Mug,
    Bat,
    /// A pistol's magazine (`reload`); its gun state's `shots_left` is the rounds in it.
    Magazine,
}

impl PropKind {
    pub const ALL: [Self; PROP_KINDS] = [
        Self::Pistol,
        Self::Shotgun,
        Self::Smg,
        Self::Bottle,
        Self::Ashtray,
        Self::Mug,
        Self::Bat,
        Self::Magazine,
    ];

    /// The gun this is, if it is one.
    #[must_use]
    pub fn gun(self) -> Option<GunKind> {
        match self {
            Self::Pistol => Some(GunKind::Pistol),
            Self::Shotgun => Some(GunKind::Shotgun),
            Self::Smg => Some(GunKind::Smg),
            Self::Bottle | Self::Ashtray | Self::Mug | Self::Bat | Self::Magazine => None,
        }
    }

    /// Whether it is a melee prop: swung fast, it deflects bullets (others only block them), and
    /// it hits with its whole length rather than its tip. Only the bat (the plan's "pipe or bat").
    #[must_use]
    pub fn is_melee(self) -> bool {
        matches!(self, Self::Bat)
    }

    #[must_use]
    pub fn index(self) -> usize {
        match self {
            Self::Pistol => 0,
            Self::Shotgun => 1,
            Self::Smg => 2,
            Self::Bottle => 3,
            Self::Ashtray => 4,
            Self::Mug => 5,
            Self::Bat => 6,
            Self::Magazine => 7,
        }
    }
}

/// Which hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hand {
    Left,
    Right,
}

impl Hand {
    pub const ALL: [Self; 2] = [Self::Left, Self::Right];

    #[must_use]
    pub fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
        }
    }

    #[must_use]
    pub fn other(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// A kind's collision shape: a sphere (`half_length_mm` 0) or a capsule along the prop's axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PropShape {
    pub radius_mm: i32,
    /// Half the capsule's axis length.
    pub half_length_mm: i32,
}

impl PropShape {
    /// The radius of a ball around the centre that holds the whole shape, whichever way it turns.
    #[must_use]
    pub fn bounding_radius(&self) -> i32 {
        self.radius_mm + self.half_length_mm
    }
}

/// Every constant of grabbing, throwing, flight and punching. The bridge fills it from the
/// tunables resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PropTunables {
    /// Each kind's shape, indexed by [`PropKind::index`].
    pub shapes: [PropShape; PROP_KINDS],
    /// How far from a hand's grab point a prop's surface may be and still be grabbed or caught.
    pub reach_mm: i32,
    /// An empty hand's radius for punches.
    pub fist_radius_mm: i32,
    /// The real time over which a throw's velocity is averaged (not the last frame alone).
    pub throw_window_us: u32,
    /// How long before the release that window may end (real time): the fastest one counts, since
    /// a hand has usually slowed by the time the fingers let go.
    pub throw_lookback_us: u32,
    /// A throw leaves at this much of the hand's speed, in permille. A drop isn't boosted.
    pub throw_boost_permille: i32,
    /// The same for the upward part of a throw: less, so a hard one flies flat, not into the
    /// ceiling.
    pub throw_boost_up_permille: i32,
    /// Where the bat's centre sits in the hand's frame: the hand is near its handle's end. Guns
    /// have their own grips, and everything else is held by its centre.
    pub bat_grip: Vec3,
    /// The real time over which a punch's speed is measured: shorter, to catch the peak.
    pub punch_window_us: u32,
    /// Releases at least this fast (mm/s) are throws: lethal, and an action. Slower ones drop.
    pub throw_min_speed_mm_s: i32,
    /// Throws are capped at this speed (tracking glitches can read absurd speeds).
    pub throw_max_speed_mm_s: i32,
    /// A hand or held prop touching a target at least this fast (mm/s) hits it: a fist by the
    /// hand's speed, a held prop by its tip's (a wrist flick counts; a hand moving while the tip
    /// stays put doesn't), both over `punch_window_us`.
    pub punch_min_speed_mm_s: i32,
    /// A bullet hitting a held melee prop whose tip moves at least this fast (mm/s, as for
    /// punches) is deflected: reflected off the prop's surface and turned into a player bullet.
    /// Slower, or any other prop, it is blocked.
    pub deflect_min_speed_mm_s: i32,
    /// A deflected bullet's speed, in permille of its speed before.
    pub deflect_speed_permille: i32,
    /// Downwards, in mm/s².
    pub gravity_mm_s2: i32,
    /// The part of the speed into a surface that a bounce gives back, in permille.
    pub restitution_permille: i32,
    /// The part of the speed along a surface that a bounce keeps, in permille.
    pub friction_permille: i32,
    /// A bounce off a floor slower than this (mm/s, off the floor) lands instead.
    pub rest_speed_mm_s: i32,
    /// Drawing only: spin in millidegrees per second for each mm/s of release speed.
    pub spin_mdeg_per_mm: i32,
    /// World µs after which a prop still in flight stops where it is (it left the level).
    pub flight_lifetime_us: u32,
}

impl Default for PropTunables {
    /// Starting values, to be tuned on the headset.
    fn default() -> Self {
        let shape = |radius_mm, half_length_mm| PropShape {
            radius_mm,
            half_length_mm,
        };
        Self {
            shapes: [
                shape(40, 90),  // Pistol.
                shape(40, 380), // Shotgun.
                shape(45, 150), // SMG.
                shape(40, 120), // Bottle.
                shape(60, 0),   // Ashtray.
                shape(50, 0),   // Mug.
                shape(35, 380), // Bat.
                shape(16, 40),  // Magazine.
            ],
            reach_mm: 100,
            fist_radius_mm: 50,
            throw_window_us: 60_000,
            throw_lookback_us: 80_000,
            throw_boost_permille: 2_500,
            throw_boost_up_permille: 1_800,
            bat_grip: Vec3::new(0, 0, 300), // The handle ends 130 mm behind the hand.
            punch_window_us: 30_000,
            throw_min_speed_mm_s: 1_500,
            throw_max_speed_mm_s: 25_000,
            punch_min_speed_mm_s: 2_000,
            deflect_min_speed_mm_s: 3_000,
            deflect_speed_permille: 1_000,
            gravity_mm_s2: 9_810,
            restitution_permille: 300,
            friction_permille: 600,
            rest_speed_mm_s: 400,
            spin_mdeg_per_mm: 150, // 5 m/s spins at 750°/s.
            flight_lifetime_us: 30_000_000,
        }
    }
}

impl PropTunables {
    #[must_use]
    pub fn shape(&self, kind: PropKind) -> &PropShape {
        &self.shapes[kind.index()]
    }
}

/// A ballistic flight, from a release or a bounce.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Flight {
    /// Where it started, in mm.
    pub origin: Vec3,
    /// Its velocity when it started, in mm per world second.
    pub velocity: Vec3,
    /// World µs since it started.
    pub age_us: i64,
    /// Whether it has bounced: the next surface stops it.
    pub bounced: bool,
}

impl Flight {
    /// Where it is `age_us` world µs after it started, rounded to the nearest mm.
    #[must_use]
    pub fn pos_at(&self, age_us: i64, gravity_mm_s2: i32) -> Vec3 {
        let drop = i128::from(gravity_mm_s2) * i128::from(age_us) * i128::from(age_us);
        let one = i128::from(US_PER_S) * i128::from(US_PER_S) * 2;
        let dy = saturate_i32(crate::fixed::div_round(drop, one));
        let p = self.origin + self.velocity.travel(age_us);
        Vec3::new(p.x, p.y.saturating_sub(dy), p.z)
    }

    /// Its velocity `age_us` world µs after it started, in mm/s.
    #[must_use]
    pub fn velocity_at(&self, age_us: i64, gravity_mm_s2: i32) -> Vec3 {
        let dv = Vec3::new(0, gravity_mm_s2, 0).travel(age_us);
        self.velocity - dv
    }
}

/// Where a prop is and what moves it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PropState {
    /// Still, where it was placed or where it landed.
    #[default]
    Resting,
    /// In a hand, at `grip` in the hand's frame (mm).
    Held { hand: Hand, grip: Vec3 },
    /// Thrown: flying, and it kills what it hits until it first touches something.
    Thrown(Flight),
    /// Dropped, bounced or knocked away: flying, harmless.
    Falling(Flight),
    /// An enemy's gun, in the enemy slot's hand: it follows the enemy, and nobody can take it
    /// until the enemy drops it.
    Carried { enemy: usize },
    /// A magazine in the pistol that is prop `gun`.
    Loaded { gun: usize },
    /// A magazine on the player's belt.
    Belted { slot: usize },
}

/// One prop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Prop {
    pub kind: PropKind,
    pub state: PropState,
    /// Its centre, in mm.
    pub pos: Vec3,
    /// The direction of its capsule's axis, of length [`DIR_ONE`].
    pub axis: Vec3,
    /// Drawing only: the axis it tumbles about in flight (length [`DIR_ONE`]) and how fast, in
    /// millidegrees per world second.
    pub spin_axis: Vec3,
    pub spin_mdeg_s: i32,
    /// The gun's ammo and timing; unused for plain props.
    pub gun: Gun,
}

impl Prop {
    /// A prop resting at `pos` with its axis along `axis` (any length).
    #[must_use]
    pub fn resting(kind: PropKind, pos: Vec3, axis: Vec3, gun: Gun) -> Self {
        let axis = match axis.with_length(DIR_ONE) {
            Vec3::ZERO => Vec3::new(DIR_ONE, 0, 0),
            a => a,
        };
        Self {
            kind,
            state: PropState::Resting,
            pos,
            axis,
            spin_axis: Vec3::new(DIR_ONE, 0, 0),
            spin_mdeg_s: 0,
            gun,
        }
    }

    /// Its collision shape where it is now.
    #[must_use]
    pub fn shape(&self, tunables: &PropTunables) -> Shape {
        let s = tunables.shape(self.kind);
        if s.half_length_mm == 0 {
            return Shape::Sphere {
                center: self.pos,
                radius: s.radius_mm,
            };
        }
        let half = self.axis.scale(s.half_length_mm.into(), DIR_ONE.into());
        Shape::Capsule {
            a: self.pos - half,
            b: self.pos + half,
            radius: s.radius_mm,
        }
    }

    /// The far end of its axis (a bat's tip), in mm.
    #[must_use]
    pub fn tip(&self, tunables: &PropTunables) -> Vec3 {
        let s = tunables.shape(self.kind);
        self.pos + self.axis.scale(s.half_length_mm.into(), DIR_ONE.into())
    }

    /// Whether a hand can take it: anything not already in a hand (or an enemy's).
    #[must_use]
    pub fn is_free(&self) -> bool {
        !matches!(
            self.state,
            PropState::Held { .. } | PropState::Carried { .. } | PropState::Loaded { .. }
        )
    }

    /// Its flight, and whether it is lethal (thrown), if it is flying.
    #[must_use]
    pub fn flight(&self) -> Option<(Flight, bool)> {
        match self.state {
            PropState::Thrown(f) => Some((f, true)),
            PropState::Falling(f) => Some((f, false)),
            PropState::Resting
            | PropState::Held { .. }
            | PropState::Carried { .. }
            | PropState::Loaded { .. }
            | PropState::Belted { .. } => None,
        }
    }
}

/// The velocity after bouncing off a surface facing `normal` (a unit axis such as `(0, 1, 0)`, of
/// length 1, not [`DIR_ONE`]): the part into the surface reflected and scaled by restitution, the
/// rest scaled by friction. A velocity that isn't moving into the surface is returned unchanged.
#[must_use]
pub fn bounce(velocity: Vec3, normal: Vec3, tunables: &PropTunables) -> Vec3 {
    let into = velocity.dot(normal); // Negative when moving into the surface.
    if into >= 0 {
        return velocity;
    }
    let along = velocity - normal.scale(into, 1);
    let off = normal.scale(-into * i64::from(tunables.restitution_permille), 1_000);
    along.scale(tunables.friction_permille.into(), 1_000) + off
}

/// Recent positions of one hand in real time, to measure its velocity over a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HandTracker {
    samples: [(i64, Vec3); TRACK],
    newest: usize,
    count: usize,
}

impl Default for HandTracker {
    fn default() -> Self {
        Self {
            samples: [(0, Vec3::ZERO); TRACK],
            newest: 0,
            count: 0,
        }
    }
}

impl HandTracker {
    /// Records the hand at `pos` at real time `real_us`.
    pub fn push(&mut self, real_us: i64, pos: Vec3) {
        self.newest = (self.newest + 1) % TRACK;
        self.samples[self.newest] = (real_us, pos);
        self.count = (self.count + 1).min(TRACK);
    }

    /// The hand's average velocity in mm/s over about the last `window_us` of real time: from
    /// the newest sample at least that old (or the oldest kept) to now, divided by at least the
    /// window, so one jittery tick reads as a small speed.
    #[must_use]
    pub fn velocity(&self, window_us: u32) -> Vec3 {
        self.velocity_ending(0, window_us)
    }

    /// The fastest of the average velocities over `window_us` that ended within the last
    /// `lookback_us`; the latest of equals. At most [`TRACK`]² / 2 samples read, on a release only.
    #[must_use]
    pub fn peak_velocity(&self, window_us: u32, lookback_us: u32) -> Vec3 {
        let now_us = self.samples[self.newest].0;
        let mut peak = self.velocity(window_us);
        for end in 1..self.count {
            let (at_us, _) = self.samples[(self.newest + TRACK - end) % TRACK];
            if now_us - at_us > i64::from(lookback_us) {
                break;
            }
            let v = self.velocity_ending(end, window_us);
            if v.length() > peak.length() {
                peak = v;
            }
        }
        peak
    }

    /// [`Self::velocity`] as it was `end` samples ago.
    fn velocity_ending(&self, end: usize, window_us: u32) -> Vec3 {
        if self.count < end + 2 {
            return Vec3::ZERO;
        }
        let (now_us, now) = self.samples[(self.newest + TRACK - end) % TRACK];
        let window = i64::from(window_us.max(1));
        let mut then = (now_us, now);
        for back in end + 1..self.count {
            then = self.samples[(self.newest + TRACK - back) % TRACK];
            if now_us - then.0 >= window {
                break;
            }
        }
        let dt = (now_us - then.0).max(window);
        (now - then.1).scale(US_PER_S, dt)
    }
}

/// A grabbing hand this tick.
#[derive(Clone, Copy, Debug)]
pub struct Reach {
    pub pos: Vec3,
    pub reach_mm: i32,
}

/// The prop nearest `hand` whose surface is within reach, among the free ones. Ties go to the
/// lower index. Costs one distance per prop (at most [`MAX_PROPS`]).
#[must_use]
pub fn nearest_in_reach(props: &[Prop], hand: Reach, tunables: &PropTunables) -> Option<usize> {
    props
        .iter()
        .enumerate()
        .filter(|(_, p)| p.is_free())
        .filter_map(|(i, p)| {
            let shape = p.shape(tunables);
            let gap = shape.core_distance(hand.pos) - shape.radius();
            (gap <= hand.reach_mm).then_some((gap, i))
        })
        .min()
        .map(|(_, i)| i)
}

/// The spin a release at `velocity` gives, about the hand's right axis.
#[must_use]
pub fn release_spin(velocity: Vec3, hand: &Frame, tunables: &PropTunables) -> (Vec3, i32) {
    let rate = i64::from(velocity.length()) * i64::from(tunables.spin_mdeg_per_mm);
    (hand.right(), saturate_i32(rate.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weapon::Gun;

    fn prop(kind: PropKind, pos: Vec3) -> Prop {
        Prop::resting(kind, pos, Vec3::new(1, 0, 0), Gun::default())
    }

    #[test]
    fn grabs_the_nearest_prop_within_reach_only() {
        let t = PropTunables::default();
        let hand = Vec3::new(0, 1_000, 0);
        let props = [
            prop(PropKind::Mug, Vec3::new(0, 1_000, 200)), // Surface 150 away: out of reach.
            prop(PropKind::Mug, Vec3::new(0, 1_000, 120)), // Surface 70 away.
            prop(PropKind::Ashtray, Vec3::new(0, 1_000, -130)), // Surface 70 away: a tie.
            prop(PropKind::Mug, Vec3::new(0, 1_090, 0)),   // Surface 40 away, but held.
        ];
        let mut props = props;
        props[3].state = PropState::Held {
            hand: Hand::Left,
            grip: Vec3::ZERO,
        };
        let reach = Reach {
            pos: hand,
            reach_mm: t.reach_mm,
        };
        assert_eq!(nearest_in_reach(&props, reach, &t), Some(1));
        props[1].pos.z = 150; // 100 away: still in reach, but no longer the nearest.
        props[2].pos.z = -140; // 80 away.
        assert_eq!(nearest_in_reach(&props, reach, &t), Some(2));
        props[2].pos.z = -161; // 101 away: out of reach.
        props[1].pos.z = 151;
        assert_eq!(nearest_in_reach(&props, reach, &t), None);
        // A capsule counts from its axis, not its centre: a bat's end is within reach.
        let bat = [prop(PropKind::Bat, Vec3::new(400, 1_000, 0))];
        assert_eq!(nearest_in_reach(&bat, reach, &t), Some(0));
    }

    #[test]
    fn flight_is_ballistic() {
        let f = Flight {
            origin: Vec3::new(0, 1_000, 0),
            velocity: Vec3::new(2_000, 3_000, 0),
            age_us: 0,
            bounced: false,
        };
        // After 0.5 s: x 1000, y 1000 + 1500 - 9810·0.125 = 1273.75 -> 1274 (rounded).
        assert_eq!(f.pos_at(500_000, 9_810), Vec3::new(1_000, 1_274, 0));
        assert_eq!(
            f.velocity_at(500_000, 9_810),
            Vec3::new(2_000, 3_000 - 4_905, 0)
        );
    }

    #[test]
    fn bounces_reflect_and_damp() {
        let t = PropTunables::default();
        let v = bounce(Vec3::new(1_000, -2_000, 0), Vec3::new(0, 1, 0), &t);
        assert_eq!(v, Vec3::new(600, 600, 0));
        let v = bounce(Vec3::new(-3_000, 0, 500), Vec3::new(1, 0, 0), &t);
        assert_eq!(v, Vec3::new(900, 0, 300));
        // Already moving away (or along): untouched.
        let away = Vec3::new(700, 2_000, -40);
        assert_eq!(bounce(away, Vec3::new(0, 1, 0), &t), away);
        let along = Vec3::new(700, 0, -40);
        assert_eq!(bounce(along, Vec3::new(0, 1, 0), &t), along);
    }

    #[test]
    fn hand_velocity_is_averaged_over_the_window() {
        let mut tr = HandTracker::default();
        // 3 m/s along x at 120 Hz, then one jittery last frame 8 mm off.
        let tick = 8_333_i64;
        let mut t = 0;
        for i in 0..12 {
            let x = i32::try_from(3_000 * t / 1_000_000).unwrap();
            tr.push(t, Vec3::new(x, 0, 0));
            if i < 11 {
                t += tick;
            }
        }
        let v = tr.velocity(60_000);
        assert!((v.x - 3_000).abs() <= 60, "{v:?}");
        let mut jittery = tr;
        let (last_t, last) = jittery.samples[jittery.newest];
        jittery.samples[jittery.newest] = (last_t, last + Vec3::new(8, -8, 0));
        let j = jittery.velocity(60_000);
        // 8 mm over 66.7 ms is 120 mm/s: a 4% change, where the last frame alone would read
        // 3 m/s + 960 mm/s.
        assert!((j.x - v.x).abs() <= 130 && (j.y + 120).abs() <= 10, "{j:?}");
        assert_eq!(HandTracker::default().velocity(60_000), Vec3::ZERO);
        assert_eq!(
            HandTracker::default().peak_velocity(60_000, 80_000),
            Vec3::ZERO
        );
    }

    #[test]
    fn peak_velocity_finds_the_fastest_recent_window_only() {
        // 10 ticks at 4 m/s, then `still` ticks at rest.
        let tracker = |still: usize| {
            let mut tr = HandTracker::default();
            let (mut t, mut x) = (0_i64, 0);
            for i in 0..=10 + still {
                tr.push(t, Vec3::new(x, 0, 0));
                t += 10_000;
                x += if i < 10 { 40 } else { 0 };
            }
            tr
        };
        let late = tracker(5);
        assert_eq!(late.velocity(60_000).x, 667, "the last window has slowed");
        assert_eq!(late.peak_velocity(60_000, 80_000).x, 4_000);
        // The fast window ended 50 ms ago: a shorter lookback sees only part of it.
        assert_eq!(late.peak_velocity(60_000, 50_000).x, 4_000);
        assert_eq!(late.peak_velocity(60_000, 40_000).x, 3_333);
        assert_eq!(late.peak_velocity(60_000, 0), late.velocity(60_000));
        // Long over: nothing left of it.
        assert_eq!(tracker(13).peak_velocity(60_000, 60_000), Vec3::ZERO);
    }
}
