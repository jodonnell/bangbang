//! The world: world time, bullets, the level and (for milestone 1) one turret, stepped once per
//! physics tick from the player's poses.
//!
//! [`World::step`] writes the tick's events into a buffer the caller owns and reuses, and nothing
//! in a step allocates: the 120 Hz no-dropped-frames rule.

use std::hash::{Hash, Hasher};

use crate::bullet::{Bullet, BulletHit, BulletPool, Struck, Target, Team, MAX_BULLETS};
use crate::clock::{Poses, TimeTunables, WorldClock};
use crate::fixed::Vec3;
use crate::level::LevelDesc;
use crate::shape::Shape;

/// The most turret shots one tick fires; a backlog past that (from a tiny period) is dropped.
pub const MAX_SHOTS_PER_TICK: usize = 8;
/// The most events one step can write: every bullet hitting something, plus every shot fired.
pub const MAX_EVENTS_PER_TICK: usize = MAX_BULLETS + 2 * MAX_SHOTS_PER_TICK;

/// The player's hittable body, hung from the tracked head. Hands can't be hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlayerBody {
    /// The head sphere's radius, around the tracked head position, in mm.
    pub head_radius_mm: i32,
    /// How far below the head the torso capsule's axis starts, in mm.
    pub torso_top_mm: i32,
    /// How far below the head the torso capsule's axis ends, in mm.
    pub torso_bottom_mm: i32,
    pub torso_radius_mm: i32,
}

impl Default for PlayerBody {
    fn default() -> Self {
        Self {
            head_radius_mm: 110,
            torso_top_mm: 250,
            torso_bottom_mm: 750,
            torso_radius_mm: 160,
        }
    }
}

/// Every world constant. The bridge fills it from the tunables resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WorldTunables {
    pub time: TimeTunables,
    /// World µs between turret shots; the first comes one period in.
    pub turret_period_us: u32,
    /// The turret's bullet speed in mm/s: slow enough to dodge.
    pub turret_bullet_speed_mm_s: i32,
    pub bullet_radius_mm: i32,
    /// World µs after which a bullet that hit nothing disappears.
    pub bullet_lifetime_us: u32,
    pub body: PlayerBody,
}

impl Default for WorldTunables {
    fn default() -> Self {
        Self {
            time: TimeTunables::default(),
            turret_period_us: 2_000_000,
            turret_bullet_speed_mm_s: 4_000,
            bullet_radius_mm: 15,
            bullet_lifetime_us: 20_000_000,
            body: PlayerBody::default(),
        }
    }
}

/// One physics tick's input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TickInput {
    /// Real µs since the last tick (the display's predicted frame time).
    pub tick_us: u32,
    pub poses: Poses,
    /// The player fired, threw or punched this tick: buys a burst of world time.
    pub action: bool,
}

/// The part of the player a bullet hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BodyPart {
    Head,
    Torso,
}

/// Something that happened during a step, for the bridge to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Event {
    /// The turret fired the bullet in this slot.
    TurretFired { bullet: usize },
    /// The turret tried to fire with every bullet slot in use; the shot was dropped.
    BulletRefused,
    /// A bullet stopped against the level box at index `wall`.
    BulletHitWall {
        bullet: usize,
        wall: usize,
        at: Vec3,
    },
    /// A bullet hit the player.
    PlayerHit {
        bullet: usize,
        part: BodyPart,
        at: Vec3,
    },
}

/// Indices into [`World::targets`].
const HEAD: usize = 0;
const TORSO: usize = 1;

/// Everything that lives in world time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct World {
    tunables: WorldTunables,
    level: LevelDesc,
    clock: WorldClock,
    bullets: BulletPool,
    /// World µs of the turret's next shot.
    next_shot_us: i64,
    /// The player's hittable shapes this tick.
    targets: [Target; 2],
}

impl World {
    #[must_use]
    pub fn new(level: LevelDesc, tunables: WorldTunables) -> Self {
        let tunables = WorldTunables {
            turret_period_us: tunables.turret_period_us.max(1_000),
            ..tunables
        };
        Self {
            clock: WorldClock::new(tunables.time),
            bullets: BulletPool::new(
                MAX_BULLETS,
                tunables.bullet_radius_mm,
                tunables.bullet_lifetime_us.into(),
            ),
            next_shot_us: tunables.turret_period_us.into(),
            targets: player_targets(&tunables.body, Vec3::ZERO),
            tunables,
            level,
        }
    }

    /// An event buffer big enough that [`World::step`] never grows it.
    #[must_use]
    pub fn new_event_buffer() -> Vec<Event> {
        Vec::with_capacity(MAX_EVENTS_PER_TICK)
    }

    /// One physics tick. Clears `events`, then fills it with what happened.
    pub fn step(&mut self, input: &TickInput, events: &mut Vec<Event>) {
        events.clear();
        let tick = self.clock.tick(input.tick_us, &input.poses, input.action);
        let dt = i64::from(tick.world_dt_us);
        let now = self.clock.now_us();
        let head = input.poses.head;
        self.targets = player_targets(&self.tunables.body, head);

        let (boxes, targets) = (&self.level.boxes, &self.targets);
        self.bullets
            .step(dt, boxes, targets, |hit| events.push(hit_event(hit)));

        let mut shots = 0;
        while self.next_shot_us <= now {
            if shots == MAX_SHOTS_PER_TICK {
                // Drop the backlog rather than fire a volley.
                let period = i64::from(self.tunables.turret_period_us);
                let missed = (now - self.next_shot_us) / period + 1;
                self.next_shot_us += missed * period;
                break;
            }
            shots += 1;
            let fired_at = self.next_shot_us;
            self.next_shot_us += i64::from(self.tunables.turret_period_us);
            let from = self.level.turret;
            let speed = self.tunables.turret_bullet_speed_mm_s;
            let aim = match (head - from).with_length(speed) {
                Vec3::ZERO => Vec3::new(0, 0, speed),
                aim => aim,
            };
            match self.bullets.spawn(from, aim, Team::Enemy) {
                Ok(slot) => {
                    events.push(Event::TurretFired { bullet: slot });
                    // Fly it from the moment it was fired, not from the end of the tick.
                    let late = now - fired_at;
                    if let Some(hit) = self.bullets.advance(slot, late, boxes, targets) {
                        events.push(hit_event(hit));
                    }
                }
                Err(_) => events.push(Event::BulletRefused),
            }
        }
    }

    /// World µs since the start.
    #[must_use]
    pub fn now_us(&self) -> i64 {
        self.clock.now_us()
    }

    #[must_use]
    pub fn clock(&self) -> &WorldClock {
        &self.clock
    }

    /// Every bullet slot, for drawing (dead ones too: check `alive`).
    #[must_use]
    pub fn bullets(&self) -> &[Bullet] {
        self.bullets.slots()
    }

    /// How many bullets are alive.
    #[must_use]
    pub fn live_bullets(&self) -> usize {
        self.bullets.live()
    }

    #[must_use]
    pub fn level(&self) -> &LevelDesc {
        &self.level
    }

    #[must_use]
    pub fn tunables(&self) -> &WorldTunables {
        &self.tunables
    }

    /// A hash of the whole simulation state (64-bit FNV-1a), to check that two runs are identical.
    ///
    /// It hashes through `std::hash::Hash`, which writes integers in native byte order and `usize`
    /// at pointer width: digests match across the Mac, the Quest and Windows (all 64-bit
    /// little-endian), not on wasm32. It walks every bullet slot (about 28 µs with the full pool),
    /// so it is for tests and replay checks, not for every tick.
    #[must_use]
    pub fn digest(&self) -> u64 {
        let mut h = Fnv1a::default();
        self.clock.hash(&mut h);
        self.bullets.hash(&mut h);
        self.next_shot_us.hash(&mut h);
        self.targets.hash(&mut h);
        h.finish()
    }
}

/// The player's head sphere and the torso capsule hung below it.
fn player_targets(body: &PlayerBody, head: Vec3) -> [Target; 2] {
    let below = |mm: i32| Vec3::new(head.x, head.y - mm, head.z);
    let mut t = [Target {
        shape: Shape::Sphere {
            center: head,
            radius: body.head_radius_mm,
        },
        team: Team::Player,
    }; 2];
    t[TORSO].shape = Shape::Capsule {
        a: below(body.torso_top_mm),
        b: below(body.torso_bottom_mm),
        radius: body.torso_radius_mm,
    };
    t
}

fn hit_event(hit: BulletHit) -> Event {
    match hit.struck {
        Struck::Wall(wall) => Event::BulletHitWall {
            bullet: hit.slot,
            wall,
            at: hit.at,
        },
        Struck::Target(i) => Event::PlayerHit {
            bullet: hit.slot,
            part: if i == HEAD {
                BodyPart::Head
            } else {
                BodyPart::Torso
            },
            at: hit.at,
        },
    }
}

/// 64-bit FNV-1a: a small, fixed hash, so digests don't depend on std's randomized hasher.
#[derive(Debug)]
struct Fnv1a(u64);

impl Default for Fnv1a {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher for Fnv1a {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::SCALE_ONE;

    const TICK: u32 = 8_333;
    /// The test room's back wall (behind the player).
    const BACK_WALL: usize = 3;

    fn poses(head: Vec3) -> Poses {
        Poses {
            head,
            left_hand: head + Vec3::new(-250, -500, -300),
            right_hand: head + Vec3::new(250, -500, -300),
        }
    }

    fn standing() -> Vec3 {
        Vec3::new(0, 1_600, 0)
    }

    fn input(head: Vec3) -> TickInput {
        TickInput {
            tick_us: TICK,
            poses: poses(head),
            action: false,
        }
    }

    /// Steps until `stop` says so or `max_ticks` pass, calling `head(tick)` for the head position.
    /// Returns every event with the world time of its tick.
    fn run(
        world: &mut World,
        max_ticks: usize,
        mut head: impl FnMut(usize, &World) -> Vec3,
        mut stop: impl FnMut(&Event) -> bool,
    ) -> Vec<(i64, i64, Event)> {
        let mut events = World::new_event_buffer();
        let mut log = Vec::new();
        for i in 0..max_ticks {
            let h = head(i, world);
            let before = world.now_us();
            world.step(&input(h), &mut events);
            let mut done = false;
            for e in &events {
                log.push((before, world.now_us(), *e));
                done |= stop(e);
            }
            if done {
                break;
            }
        }
        log
    }

    fn player_hits(log: &[(i64, i64, Event)]) -> Vec<(i64, i64, Event)> {
        log.iter()
            .filter(|(_, _, e)| matches!(e, Event::PlayerHit { .. }))
            .copied()
            .collect()
    }

    fn is_hit_or_wall(e: &Event) -> bool {
        matches!(e, Event::PlayerHit { .. } | Event::BulletHitWall { .. })
    }

    #[test]
    fn turret_fires_on_its_world_time_schedule() {
        let t = WorldTunables::default();
        let mut world = World::new(LevelDesc::test_room(), t);
        // Full speed for the test's sake: scale 1.
        let mut fast = t;
        fast.time.min_scale = SCALE_ONE;
        let mut fast_world = World::new(LevelDesc::test_room(), fast);
        let fired = |log: &[(i64, i64, Event)]| -> Vec<(i64, i64)> {
            log.iter()
                .filter(|(_, _, e)| matches!(e, Event::TurretFired { .. }))
                .map(|(a, b, _)| (*a, *b))
                .collect()
        };
        let period = i64::from(t.turret_period_us);
        let slow = fired(&run(&mut world, 30_000, |_, _| standing(), |_| false));
        let fast = fired(&run(&mut fast_world, 1_000, |_, _| standing(), |_| false));
        // Shot k is fired in the tick whose world time span holds k × period, at either speed.
        for shots in [&slow, &fast] {
            assert!(!shots.is_empty());
            for (k, (before, after)) in shots.iter().enumerate() {
                let due = (i64::try_from(k).unwrap() + 1) * period;
                assert!(
                    *before < due && due <= *after,
                    "shot {k}: {before}..{after}"
                );
            }
        }
        assert_eq!(slow.len(), 3, "30000 ticks at 0.03 is 7.5 s of world time");
        assert_eq!(fast.len(), 4, "1000 ticks at 1 is 8.3 s of world time");
    }

    #[test]
    fn a_shot_flies_from_the_moment_it_was_due() {
        // At full speed a tick is 8333 world µs, so the shot due at 2 s falls inside a tick: the
        // bullet has already flown for the rest of that tick when the step returns.
        let mut t = WorldTunables::default();
        t.time.min_scale = SCALE_ONE;
        let level = LevelDesc::test_room();
        let mut world = World::new(level.clone(), t);
        let log = run(
            &mut world,
            1_000,
            |_, _| standing(),
            |e| matches!(e, Event::TurretFired { .. }),
        );
        let (_, now, Event::TurretFired { bullet }) = *log.last().unwrap() else {
            panic!("{log:?}")
        };
        let late = now - i64::from(t.turret_period_us);
        assert!(late > 0, "the shot is due mid-tick");
        let b = world.bullets()[bullet];
        assert_eq!(b.age_us, late);
        let flown = i64::from(b.pos.z - level.turret.z);
        let want = late * i64::from(t.turret_bullet_speed_mm_s) / 1_000_000;
        assert!((flown - want).abs() <= 1, "{flown} vs {want}");
    }

    #[test]
    fn a_still_player_is_hit_in_the_head_at_the_expected_world_time() {
        let t = WorldTunables::default();
        let level = LevelDesc::test_room();
        let mut world = World::new(level.clone(), t);
        let log = run(&mut world, 20_000, |_, _| standing(), is_hit_or_wall);
        let hits = player_hits(&log);
        assert_eq!(hits.len(), 1, "{log:?}");
        let (before, after, event) = hits[0];
        let Event::PlayerHit { part, at, .. } = event else {
            unreachable!()
        };
        assert_eq!(part, BodyPart::Head);
        // Contact when the bullet is head radius + bullet radius from the head's centre.
        let gap = (standing() - level.turret).length() - t.body.head_radius_mm - t.bullet_radius_mm;
        let flight = i64::from(gap) * 1_000_000 / i64::from(t.turret_bullet_speed_mm_s);
        let expected = i64::from(t.turret_period_us) + flight;
        // Positions are whole millimetres, rounded to nearest, so contact can come up to half a
        // millimetre of flight early: 125 µs at 4 m/s.
        let early = 500_000 / i64::from(t.turret_bullet_speed_mm_s);
        assert!(
            before < expected && expected - early <= after,
            "{before}..{after} vs {expected}"
        );
        assert!((at.z - (standing().z - 125)).abs() <= 1, "{at:?}");
    }

    #[test]
    fn stepping_out_of_the_way_avoids_the_shot() {
        let t = WorldTunables::default();
        let mut world = World::new(LevelDesc::test_room(), t);
        // Stand still until the turret fires, then step 400 mm to the side and stay there.
        let mut fired_at = None;
        let log = run(
            &mut world,
            200_000,
            |i, w| {
                if fired_at.is_none() && w.live_bullets() > 0 {
                    fired_at = Some(i);
                }
                match fired_at {
                    Some(f) => {
                        let dx = i32::try_from((i - f).min(60)).unwrap() * 400 / 60;
                        standing() + Vec3::new(dx, 0, 0)
                    }
                    None => standing(),
                }
            },
            is_hit_or_wall,
        );
        assert!(player_hits(&log).is_empty(), "{log:?}");
        let walls: Vec<_> = log
            .iter()
            .filter_map(|(_, _, e)| match e {
                Event::BulletHitWall { wall, .. } => Some(*wall),
                _ => None,
            })
            .collect();
        assert_eq!(walls, [BACK_WALL], "the bullet flies on into the back wall");
    }

    #[test]
    fn rising_takes_the_shot_in_the_torso() {
        let t = WorldTunables::default();
        let mut world = World::new(LevelDesc::test_room(), t);
        // The bullet is aimed at the head; rise 400 mm after it's fired and it meets the torso.
        let mut fired = false;
        let log = run(
            &mut world,
            200_000,
            |_, w| {
                fired |= w.live_bullets() > 0;
                standing() + Vec3::new(0, if fired { 400 } else { 0 }, 0)
            },
            is_hit_or_wall,
        );
        let hits = player_hits(&log);
        assert!(
            matches!(
                hits[..],
                [(
                    _,
                    _,
                    Event::PlayerHit {
                        part: BodyPart::Torso,
                        ..
                    }
                )]
            ),
            "{log:?}"
        );
    }

    /// A player who waits `reaction_us` of real time after the shot, then sidesteps 400 mm over
    /// half a second. Returns whether they were hit.
    fn dodge(tunables: WorldTunables, reaction_us: usize) -> bool {
        let mut world = World::new(LevelDesc::test_room(), tunables);
        let reaction_ticks = reaction_us / usize::try_from(TICK).unwrap();
        let mut fired_at = None;
        let log = run(
            &mut world,
            200_000,
            |i, w| {
                if fired_at.is_none() && w.live_bullets() > 0 {
                    fired_at = Some(i);
                }
                let moving = fired_at.map_or(0, |f| i.saturating_sub(f + reaction_ticks).min(60));
                standing() + Vec3::new(i32::try_from(moving).unwrap() * 400 / 60, 0, 0)
            },
            is_hit_or_wall,
        );
        !player_hits(&log).is_empty()
    }

    #[test]
    fn dodging_works_because_time_is_slow() {
        let slow = WorldTunables::default();
        let mut real_time = slow;
        real_time.time.min_scale = SCALE_ONE;
        // Half a second to react, then the same sidestep.
        assert!(
            !dodge(slow, 500_000),
            "slow time: the bullet barely moved while you reacted"
        );
        assert!(
            dodge(real_time, 500_000),
            "real time: it's almost on you by then"
        );
        // Without the reaction delay, the sidestep is fast enough either way.
        assert!(!dodge(real_time, 0));
    }

    /// A scripted session: drifting, leaning, flicking hands and acting, from a fixed seed.
    fn scripted(world: &mut World, ticks: usize, seed: u64) -> Vec<Event> {
        let mut rng = seed;
        let mut next = move || {
            rng = rng.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            i32::try_from(rng >> 54).unwrap() // 0..1024
        };
        let mut events = World::new_event_buffer();
        let mut all = Vec::new();
        let mut head = standing();
        for i in 0..ticks {
            head = head + Vec3::new(next() % 15 - 7, 0, next() % 15 - 7);
            let mut p = poses(head);
            p.right_hand.x += next() / 4;
            let tick_us = TICK + u32::try_from(next() % 3).unwrap();
            let action = i % 97 == 0;
            world.step(
                &TickInput {
                    tick_us,
                    poses: p,
                    action,
                },
                &mut events,
            );
            all.extend_from_slice(&events);
        }
        all
    }

    #[test]
    fn the_same_inputs_give_bit_identical_state() {
        let make = || World::new(LevelDesc::test_room(), WorldTunables::default());
        let (mut a, mut b, mut c) = (make(), make(), make());
        let ea = scripted(&mut a, 6_000, 42);
        let eb = scripted(&mut b, 6_000, 42);
        scripted(&mut c, 6_000, 43);
        assert!(ea.iter().any(|e| matches!(e, Event::TurretFired { .. })));
        assert_eq!(a.digest(), b.digest());
        assert_eq!(a, b);
        assert_eq!(ea, eb);
        assert_ne!(
            a.digest(),
            c.digest(),
            "and different inputs give a different state"
        );
    }

    #[test]
    fn a_full_pool_refuses_shots_and_says_so() {
        let mut t = WorldTunables::default();
        t.time.min_scale = SCALE_ONE;
        t.turret_period_us = 2_000;
        t.turret_bullet_speed_mm_s = 100; // Slow: none land before the pool fills.
        let mut world = World::new(LevelDesc::test_room(), t);
        let mut events = World::new_event_buffer();
        let (mut fired, mut refused) = (0, 0);
        for _ in 0..160 {
            world.step(&input(standing()), &mut events);
            for e in &events {
                match e {
                    Event::TurretFired { .. } => fired += 1,
                    Event::BulletRefused => refused += 1,
                    _ => {}
                }
            }
        }
        // 160 ticks of 8333 µs is 666 shots at one every 2 ms.
        assert_eq!(fired, MAX_BULLETS);
        assert_eq!(world.live_bullets(), MAX_BULLETS);
        assert_eq!(fired + refused, 666);
        assert!(world.bullets().iter().all(|b| b.alive));
    }

    #[test]
    fn one_long_tick_fires_at_most_the_cap_and_drops_the_backlog() {
        let mut t = WorldTunables::default();
        t.time.min_scale = SCALE_ONE;
        t.turret_period_us = 1_000;
        let mut world = World::new(LevelDesc::test_room(), t);
        let mut events = World::new_event_buffer();
        let capacity = events.capacity();
        let fired = |events: &[Event]| {
            events
                .iter()
                .filter(|e| matches!(e, Event::TurretFired { .. }))
                .count()
        };
        // A whole second in one tick: 1000 shots are due, but only the cap fires.
        let long = TickInput {
            tick_us: 1_000_000,
            ..input(standing())
        };
        world.step(&long, &mut events);
        assert_eq!(fired(&events), MAX_SHOTS_PER_TICK);
        assert!(!events.contains(&Event::BulletRefused));
        assert_eq!(events.capacity(), capacity);
        // The rest were dropped: the next shot is the first one due after the long tick.
        assert_eq!(world.next_shot_us, 1_001_000);
        let short = TickInput {
            tick_us: 1_000,
            ..input(standing())
        };
        world.step(&short, &mut events);
        assert_eq!(fired(&events), 1);
        world.step(&short, &mut events);
        assert_eq!(fired(&events), 1);
    }

    #[test]
    fn the_digest_covers_every_part_of_the_state() {
        let mut t = WorldTunables::default();
        t.time.min_scale = SCALE_ONE;
        let mut world = World::new(LevelDesc::test_room(), t);
        let mut events = World::new_event_buffer();
        while world.live_bullets() == 0 {
            world.step(&input(standing()), &mut events);
        }
        let base = world.digest();
        let slot = world.bullets().iter().position(|b| b.alive).unwrap();

        let mut w = world.clone();
        w.clock.tick(1, &poses(standing()), false);
        assert_ne!(w.digest(), base, "clock");

        let mut w = world.clone();
        w.bullets.advance(slot, 1_000, &[], &[]);
        assert_ne!(w.digest(), base, "a bullet");

        let mut w = world.clone();
        w.next_shot_us += 1;
        assert_ne!(w.digest(), base, "the turret's schedule");

        let mut w = world.clone();
        w.targets = player_targets(&t.body, standing() + Vec3::new(1, 0, 0));
        assert_ne!(w.digest(), base, "the player's targets");

        assert_eq!(world.clone().digest(), base, "and a copy hashes the same");
    }

    #[test]
    fn steps_never_grow_the_event_buffer() {
        let mut t = WorldTunables::default();
        t.time.min_scale = SCALE_ONE;
        t.turret_period_us = 1_000;
        let mut world = World::new(LevelDesc::test_room(), t);
        let mut events = World::new_event_buffer();
        let capacity = events.capacity();
        let mut most = 0;
        for _ in 0..2_000 {
            world.step(&input(standing()), &mut events);
            most = most.max(events.len());
        }
        assert_eq!(events.capacity(), capacity);
        assert!(most >= MAX_SHOTS_PER_TICK, "{most}");
    }
}
