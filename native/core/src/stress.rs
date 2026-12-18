//! The stress schedule (docs/plan.md *Milestones* 0, the renderer A/B; *Measuring*: "a debug level
//! that spawns the caps all at once"): holds the game's content caps on screen for a whole soak,
//! deterministically, so a soak measures the worst moment of the level for as long as it runs.
//!
//! It plays [`LevelDesc::stress`] (the arena's room, cover, table and props, twelve enemies all
//! allowed alive at once, no start object so nothing can end it) and, each tick:
//!
//! - **Input** ([`Stress::input`]): the player stands on the spot, eyes 1.6 m up looking ahead
//!   (towards -z, where every enemy stands), hands still (a waving fist would punch the brawlers);
//!   every tick counts as an action, so world time runs at exactly real speed.
//! - **After the world's step** ([`Stress::after_step`]):
//!   - **Bullets:** tops the live bullets up to [`STRESS_BULLETS`] (at most [`FIRE_PER_TICK`] a
//!     tick), fired from the front wall across the room past the player (none closer than
//!     [`CLEARANCE_MM`] to the eyes: no near-miss pulses), at the enemies' bullet speed, as the
//!     enemies' team (so they never kill an enemy). The enemies' own shots come on top.
//!   - **Bursts:** from [`FIRST_KILL_US`] on, kills one live enemy every [`KILL_EVERY_US`] of
//!     world time (round robin over the slots), as a shot to the head would: an `EnemyKilled`
//!     event, which the kill-effect view plays (M3b; until it lands, the kill hides the enemy), and its
//!     gun tossed (props flying). Each kill first brings back the enemy that died
//!     [`RESPAWN_AFTER_US`] earlier (at its doorway, with its gun), so [`STRESS_BURSTS`] are
//!     dying at any moment and the other nine are alive (walking in, aiming, firing).
//!
//! Its events go into the step's own buffer after the world's, each only while the buffer has room
//! (a deferred kill or respawn comes the next tick), so the buffer never grows; nothing here
//! allocates after [`Stress::new`].

use crate::bullet::Team;
use crate::clock::Poses;
use crate::enemy::MAX_ENEMIES;
use crate::fixed::Vec3;
use crate::level::LevelDesc;
use crate::world::{Event, HandInput, Phase, TickInput, World};

/// The live bullets the schedule keeps in the room (the plan's cap: about 300).
pub const STRESS_BULLETS: usize = 300;
/// Enemies dying at once (the plan's three bursts): [`RESPAWN_AFTER_US`] / [`KILL_EVERY_US`].
pub const STRESS_BURSTS: usize = 3;
/// The most bullets the schedule fires in one tick (it fills the room in about half a second).
pub const FIRE_PER_TICK: usize = 6;
/// World µs between kills, and from a kill to the enemy's return.
pub const KILL_EVERY_US: i64 = 500_000;
pub const RESPAWN_AFTER_US: i64 = 1_500_000;
/// World µs before the first kill: the enemies walk in first.
pub const FIRST_KILL_US: i64 = 2_000_000;
/// The closest the schedule's bullets pass the eyes (mm).
pub const CLEARANCE_MM: i64 = 600;
/// The real tick the schedule assumes when the caller gives none (µs, 120 Hz).
pub const STRESS_TICK_US: u32 = 8_333;

/// The schedule's state between ticks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stress {
    spot: Vec3,
    next_kill_us: i64,
    next_victim: usize,
    /// Per enemy slot: the world time it died (it comes back [`RESPAWN_AFTER_US`] later).
    died_at: [Option<i64>; MAX_ENEMIES],
    /// Bullets aimed so far (fired or skipped): the emitter pattern's index.
    aimed: u64,
    /// Kills and returns so far.
    pub kills: u64,
    pub respawns: u64,
}

impl Stress {
    /// The schedule for `level` (normally [`LevelDesc::stress`]), standing on its player spot.
    #[must_use]
    pub fn new(level: &LevelDesc) -> Self {
        Self {
            spot: level.player_spot,
            next_kill_us: FIRST_KILL_US,
            next_victim: 0,
            died_at: [None; MAX_ENEMIES],
            aimed: 0,
            kills: 0,
            respawns: 0,
        }
    }

    /// Where the eyes are (mm).
    #[must_use]
    pub fn eyes(&self) -> Vec3 {
        self.spot + Vec3::new(0, 1_600, 0)
    }

    /// This tick's input: standing still with the hands still (a moving fist would punch the
    /// brawlers that come close), every tick an action, so world time runs at real speed.
    pub fn input(&self, tick_us: u32) -> TickInput {
        let eyes = self.eyes();
        TickInput {
            tick_us,
            poses: Poses {
                eyes,
                neck: eyes + Vec3::new(0, -80, 90),
                left_hand: self.spot + Vec3::new(-300, 1_100, -300),
                right_hand: self.spot + Vec3::new(300, 1_100, -300),
            },
            hands: [HandInput::default(), HandInput::default()],
            action: true,
        }
    }

    /// Holds the caps after the world's step: returns, kills, then bullets (see the module notes).
    /// Appends its events to `events` while it has room.
    pub fn after_step(&mut self, world: &mut World, events: &mut Vec<Event>) {
        if world.phase() != Phase::Playing {
            return;
        }
        let now = world.now_us();
        let count = world.enemies().len();
        // Anyone not in the level and not counted dead (a fresh world's waiting enemies are let in
        // by the world) is due back after the usual delay.
        for i in 0..count {
            let e = &world.enemies()[i];
            if !e.is_active() && e.state != crate::enemy::EnemyState::Waiting {
                self.died_at[i].get_or_insert(now);
            }
        }
        // A death outside the rotation (none is expected) comes back after the usual delay.
        for i in 0..count {
            let late = self.died_at[i].is_some_and(|t| now >= t + RESPAWN_AFTER_US + KILL_EVERY_US);
            if late && room(events) && world.stress_respawn(i, events) {
                self.died_at[i] = None;
                self.respawns += 1;
            }
        }
        if now >= self.next_kill_us && count > 0 {
            // The oldest of the dying comes back as the next one dies, so exactly
            // STRESS_BURSTS are dying at once (each for RESPAWN_AFTER_US).
            let dying = self.died_at[..count].iter().flatten().count();
            let oldest = (0..count)
                .filter_map(|i| Some((self.died_at[i]?, i)))
                .min()
                .map(|(_, i)| i);
            let mut ready = dying < STRESS_BURSTS;
            if let (false, Some(i)) = (ready, oldest) {
                if room(events) && world.stress_respawn(i, events) {
                    self.died_at[i] = None;
                    self.respawns += 1;
                    ready = true;
                }
            }
            let victim = (0..count)
                .map(|k| (self.next_victim + k) % count)
                .find(|&i| world.enemies()[i].is_active());
            if let (true, true, Some(i)) = (ready, room(events), victim) {
                world.stress_kill(i, events);
                self.died_at[i] = Some(now);
                self.kills += 1;
                self.next_victim = (i + 1) % count;
                self.next_kill_us += KILL_EVERY_US;
            }
        }
        let speed = world.tunables().enemies.bullet_speed_mm_s;
        let eyes = world.eyes();
        let mut fired = 0;
        let mut tries = 0;
        while world.live_bullets() < STRESS_BULLETS
            && fired < FIRE_PER_TICK
            && tries < 4 * FIRE_PER_TICK
        {
            tries += 1;
            let (from, through) = emitter(self.aimed);
            self.aimed += 1;
            if closest_approach(from, through, eyes) < CLEARANCE_MM {
                continue;
            }
            let velocity = (through - from).with_length(speed);
            if world.stress_fire(from, velocity, Team::Enemy).is_some() {
                fired += 1;
            }
        }
    }
}

/// Whether the event buffer has room for one more without growing.
fn room(events: &Vec<Event>) -> bool {
    events.len() < events.capacity()
}

/// The `k`th bullet's origin on the front wall and a point it passes through near the player
/// (1 m in front of the eyes' plane, 0.8 to 3 m to a side, 0.2 to 2.8 m up), spread over the room
/// by fixed strides (a deterministic pattern, no randomness).
fn emitter(k: u64) -> (Vec3, Vec3) {
    let spread = |stride: u64, span: u64| i32::try_from((k * stride) % span).unwrap_or(0);
    let side = if k.is_multiple_of(2) { -1 } else { 1 };
    let from = Vec3::new(
        -3_600 + spread(1_373, 7_200),
        400 + spread(977, 2_200),
        -5_350,
    );
    let through = Vec3::new(
        side * (800 + spread(571, 2_200)),
        200 + spread(733, 2_600),
        -1_000,
    );
    (from, through)
}

/// How close the line from `from` through `through`, onwards, comes to `point` (mm).
fn closest_approach(from: Vec3, through: Vec3, point: Vec3) -> i64 {
    let d = through - from;
    let v = point - from;
    let dot = |a: Vec3, b: Vec3| {
        i64::from(a.x) * i64::from(b.x)
            + i64::from(a.y) * i64::from(b.y)
            + i64::from(a.z) * i64::from(b.z)
    };
    let len2 = dot(d, d).max(1);
    let t = dot(v, d).max(0);
    // The closest point, from `from`: d × t / len2, per axis.
    let along = |c: i32| i64::from(c) * t / len2;
    let gap = Vec3::new(
        i32::try_from(i64::from(v.x) - along(d.x)).unwrap_or(i32::MAX),
        i32::try_from(i64::from(v.y) - along(d.y)).unwrap_or(i32::MAX),
        i32::try_from(i64::from(v.z) - along(d.z)).unwrap_or(i32::MAX),
    );
    i64::from(gap.length())
}

/// Plays the stress schedule from a fresh world of `level` for `ticks` ticks of
/// [`STRESS_TICK_US`], calling `each` after every tick with the world and the tick's events.
pub fn run(
    level: LevelDesc,
    tunables: crate::world::WorldTunables,
    ticks: u32,
    mut each: impl FnMut(&World, &[Event]),
) -> World {
    let mut world = World::new(level, tunables);
    let mut stress = Stress::new(world.level());
    let mut events = World::new_event_buffer();
    for _ in 0..ticks {
        let input = stress.input(STRESS_TICK_US);
        world.step(&input, &mut events);
        stress.after_step(&mut world, &mut events);
        each(&world, &events);
    }
    world
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alloc_count::allocations;
    use crate::prop::PropState;
    use crate::world::WorldTunables;

    const SECOND: u32 = 120;

    #[test]
    fn holds_the_caps_for_the_whole_run() {
        let warm = 3 * SECOND;
        let mut tick = 0;
        let mut kills_at: Vec<u32> = Vec::new();
        let (mut min_bullets, mut min_alive, mut max_dead) = (usize::MAX, usize::MAX, 0);
        let (mut bullet_sum, mut counted) = (0, 0);
        let mut ticks_with_flying = 0;
        let mut most_flying = 0;
        let world = run(
            LevelDesc::stress(),
            WorldTunables::default(),
            20 * SECOND,
            |w, events| {
                tick += 1;
                for e in events {
                    if matches!(e, Event::EnemyKilled(_)) {
                        kills_at.push(tick);
                    }
                    assert!(
                        !matches!(e, Event::PlayerKilled { .. }),
                        "the sandbox can't die"
                    );
                }
                assert_eq!(w.phase(), Phase::Playing, "tick {tick}");
                if tick < warm {
                    return;
                }
                min_bullets = min_bullets.min(w.live_bullets());
                bullet_sum += w.live_bullets();
                counted += 1;
                let alive = w.enemies().iter().filter(|e| e.is_active()).count();
                min_alive = min_alive.min(alive);
                max_dead = max_dead.max(w.enemies().len() - alive);
                let flying = w
                    .props()
                    .iter()
                    .filter(|p| matches!(p.state, PropState::Falling(_) | PropState::Thrown(_)))
                    .count();
                ticks_with_flying += u32::from(flying > 0);
                most_flying = most_flying.max(flying);
            },
        );
        assert_eq!(world.enemies().len(), MAX_ENEMIES);
        // Topped up each tick (a tick where more than a tick's fill hit something can end short).
        assert!(
            min_bullets >= STRESS_BULLETS - FIRE_PER_TICK,
            "{min_bullets} bullets at the least"
        );
        assert!(
            bullet_sum / counted >= STRESS_BULLETS,
            "{} on average",
            bullet_sum / counted
        );
        assert!(
            min_alive >= MAX_ENEMIES - STRESS_BURSTS,
            "{min_alive} alive at the least"
        );
        assert_eq!(max_dead, STRESS_BURSTS, "dying at once");
        // A kill every half second from 2 s on: three in any 1.5 s window.
        assert_eq!(kills_at.len(), 36, "{kills_at:?}");
        // 500 ms of world time is 60.002 ticks of 8333 µs: 60 or 61 ticks apart.
        assert!(
            kills_at
                .windows(2)
                .all(|w| (60..=61).contains(&(w[1] - w[0]))),
            "{kills_at:?}"
        );
        assert!(most_flying >= 2, "{most_flying} props flying at most");
        assert!(
            ticks_with_flying > (20 * SECOND - warm) / 2,
            "props flying in {ticks_with_flying} ticks"
        );
    }

    #[test]
    fn every_enemy_dies_and_comes_back() {
        let mut spawned = [0u32; MAX_ENEMIES];
        let mut killed = [0u32; MAX_ENEMIES];
        run(
            LevelDesc::stress(),
            WorldTunables::default(),
            20 * SECOND,
            |_, events| {
                for e in events {
                    match e {
                        Event::EnemySpawned { enemy } => spawned[*enemy] += 1,
                        Event::EnemyKilled(k) => killed[k.enemy] += 1,
                        _ => {}
                    }
                }
            },
        );
        assert!(killed.iter().all(|&k| k >= 2), "{killed:?}");
        assert!(spawned.iter().all(|&s| s >= 3), "{spawned:?}");
    }

    #[test]
    fn its_bullets_keep_clear_of_the_eyes() {
        let eyes = LevelDesc::stress().player_spot + Vec3::new(0, 1_600, 0);
        let mut skipped = 0;
        for k in 0..10_000 {
            let (from, through) = emitter(k);
            assert!(from.z < -5_000 && through.z == -1_000);
            if closest_approach(from, through, eyes) < CLEARANCE_MM {
                skipped += 1;
            }
        }
        assert!(skipped < 2_000, "{skipped} of 10000 skipped");
        // Every bullet the schedule fires (from the front wall, as it leaves) keeps clear of the
        // eyes along its whole path (the enemies' own shots, from their guns, are theirs to aim).
        let mut fired = 0;
        run(
            LevelDesc::stress(),
            WorldTunables::default(),
            5 * SECOND,
            |w, _| {
                for b in w.bullets() {
                    if b.alive && b.age_us == 0 && b.origin.z == -5_350 {
                        fired += 1;
                        let gap = closest_approach(b.origin, b.origin + b.velocity, eyes);
                        // The velocity's rounding turns the line a hair.
                        assert!(
                            gap >= CLEARANCE_MM - 20,
                            "a bullet passes {gap} mm from the eyes"
                        );
                    }
                }
            },
        );
        assert!(fired >= STRESS_BULLETS, "{fired} bullets checked");
        // A line straight at the eyes passes at 0; one 1 m to the side at 1 m.
        let at = |x| {
            closest_approach(
                Vec3::new(x, 1_600, -5_000),
                Vec3::new(x, 1_600, -1_000),
                eyes,
            )
        };
        assert_eq!(at(0), 0);
        assert_eq!(at(1_000), 1_000);
        // Behind the start it doesn't count: the line only goes onwards.
        assert_eq!(
            closest_approach(
                Vec3::new(0, 1_600, -1_000),
                Vec3::new(0, 1_600, -5_000),
                eyes
            ),
            1_000
        );
    }

    #[test]
    fn is_deterministic_and_allocates_nothing() {
        let digest = |ticks| {
            run(
                LevelDesc::stress(),
                WorldTunables::default(),
                ticks,
                |_, _| {},
            )
            .digest()
        };
        assert_eq!(digest(6 * SECOND), digest(6 * SECOND));
        let mut world = World::new(LevelDesc::stress(), WorldTunables::default());
        let mut stress = Stress::new(world.level());
        let mut events = World::new_event_buffer();
        let capacity = events.capacity();
        let ((), n) = allocations(|| {
            for _ in 0..10 * SECOND {
                let input = stress.input(STRESS_TICK_US);
                world.step(&input, &mut events);
                stress.after_step(&mut world, &mut events);
            }
        });
        assert_eq!(n, 0, "allocations over 10 s of stress");
        assert_eq!(events.capacity(), capacity);
        assert!(stress.kills > 10 && stress.respawns > 10);
    }

    #[test]
    fn a_full_buffer_defers_the_kill() {
        let mut world = run(
            LevelDesc::stress(),
            WorldTunables::default(),
            3 * SECOND,
            |_, _| {},
        );
        let mut stress = Stress::new(world.level());
        let mut events: Vec<Event> = Vec::with_capacity(1);
        events.push(Event::LevelWon);
        stress.after_step(&mut world, &mut events);
        assert_eq!(events.len(), 1, "no room: nothing added");
        assert_eq!(stress.kills, 0);
        events.clear();
        stress.after_step(&mut world, &mut events);
        assert_eq!(stress.kills, 1, "room again: the kill comes");
        assert!(matches!(events[0], Event::EnemyKilled(_)));
    }
}
