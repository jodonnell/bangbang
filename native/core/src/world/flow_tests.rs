//! Milestone 3 and 4 tests: enemies, waves, the start object, winning, dying and restarting.

use super::*;
use crate::alloc_count::allocations;
use crate::clock::SCALE_ONE;
use crate::enemy::EnemyKind;
use crate::level::EnemySpawn;
use crate::prop::PropKind;
use crate::test_rng::Lcg;

const TICK: u32 = 8_333;
const EYES: Vec3 = Vec3::new(0, 1_600, 0);
const LEFT: usize = 0;
const RIGHT: usize = 1;

/// Full speed: world time runs at real time.
fn real_time() -> WorldTunables {
    let mut t = WorldTunables::default();
    t.time.min_scale = SCALE_ONE;
    t
}

/// The player's tracked state, as a test drives it.
#[derive(Clone, Copy, Debug)]
struct Rig {
    eyes: Vec3,
    pos: [Vec3; 2],
    hands: [HandInput; 2],
}

impl Rig {
    fn new() -> Self {
        Self {
            eyes: EYES,
            pos: [
                EYES + Vec3::new(-250, -500, -300),
                EYES + Vec3::new(250, -500, -300),
            ],
            hands: [HandInput::default(); 2],
        }
    }

    fn input(&self) -> TickInput {
        TickInput {
            tick_us: TICK,
            poses: Poses {
                eyes: self.eyes,
                neck: self.eyes + Vec3::new(0, -80, 90),
                left_hand: self.pos[LEFT],
                right_hand: self.pos[RIGHT],
            },
            hands: self.hands,
            action: false,
        }
    }

    fn step(&self, world: &mut World, events: &mut Vec<Event>) {
        world.step(&self.input(), events);
    }
}

/// Every event of a run, with the world time at the start and end of its tick.
type Log = Vec<(i64, i64, Event)>;

/// Steps with `rig(tick, world)` choosing the input until `stop` says so or `ticks` pass.
fn run(
    world: &mut World,
    ticks: usize,
    mut rig: impl FnMut(usize, &World) -> Rig,
    mut stop: impl FnMut(&World, &Event) -> bool,
) -> Log {
    let mut events = World::new_event_buffer();
    let mut log = Vec::new();
    for i in 0..ticks {
        let r = rig(i, world);
        let before = world.now_us();
        r.step(world, &mut events);
        let mut done = false;
        for e in &events {
            log.push((before, world.now_us(), *e));
            done |= stop(world, e);
        }
        if done {
            break;
        }
    }
    log
}

fn count(log: &Log, f: impl Fn(&Event) -> bool) -> usize {
    log.iter().filter(|(_, _, e)| f(e)).count()
}

fn kills(log: &Log) -> Vec<Kill> {
    log.iter()
        .filter_map(|(_, _, e)| match e {
            Event::EnemyKilled(k) => Some(*k),
            _ => None,
        })
        .collect()
}

fn spawn(kind: EnemyKind, wave: u8, doorway: usize, path: &[Vec3]) -> EnemySpawn {
    EnemySpawn {
        kind,
        wave,
        delay_us: 0,
        doorway,
        path: path.to_vec(),
    }
}

/// The arena with these enemies instead of its own.
fn arena_with(enemies: Vec<EnemySpawn>) -> LevelDesc {
    LevelDesc {
        enemies,
        ..LevelDesc::arena()
    }
}

/// The same, as a sandbox: no start object, so it plays at once and the player can't die.
fn sandbox_with(enemies: Vec<EnemySpawn>) -> LevelDesc {
    LevelDesc {
        start: None,
        ..arena_with(enemies)
    }
}

/// A pistol enemy from the front-left doorway (D0) to a standoff 4 m in front of the player, in
/// the clear (no cover between).
fn pistol_in_front() -> EnemySpawn {
    spawn(
        EnemyKind::Pistol,
        0,
        0,
        &[Vec3::new(-2_500, 0, -4_300), Vec3::new(-1_000, 0, -4_000)],
    )
}

/// A brawler from the right doorway (D3), round the table's side.
fn brawler() -> EnemySpawn {
    spawn(
        EnemyKind::Fists,
        0,
        3,
        &[Vec3::new(3_000, 0, -1_500), Vec3::new(1_500, 0, -300)],
    )
}

/// A world for `level` with `t`, started: the right hand pressed its grip on the start object.
fn begun(level: LevelDesc, t: WorldTunables) -> World {
    let mut world = World::new(level, t);
    let mut rig = Rig::new();
    rig.pos[RIGHT] = world.start_object().expect("a start object");
    rig.hands[RIGHT].grip = true;
    let mut events = World::new_event_buffer();
    rig.step(&mut world, &mut events);
    // With no first-wave delay, the first enemies come in on the same tick.
    assert_eq!(events.first(), Some(&Event::LevelStarted), "{events:?}");
    assert!(events[1..]
        .iter()
        .all(|e| matches!(e, Event::EnemySpawned { .. })));
    assert_eq!(world.phase(), Phase::Playing);
    world
}

/// Tunables with no wait before the first wave.
fn prompt(mut t: WorldTunables) -> WorldTunables {
    t.flow.first_wave_delay_us = 0;
    t
}

#[test]
fn the_start_object_starts_the_level() {
    let t = WorldTunables::default();
    let mut world = World::new(LevelDesc::arena(), t);
    assert_eq!(world.phase(), Phase::Start);
    let start = world.start_object().expect("shown before the start");
    // Standing around, even for a long time, brings no one: the room waits.
    let log = run(&mut world, 3_000, |_, _| Rig::new(), |_, _| false);
    assert!(log.is_empty(), "{log:?}");
    assert!(world
        .enemies()
        .iter()
        .all(|e| e.state == EnemyState::Waiting));
    // A press out of reach of it does nothing; a press on it starts the level.
    let mut rig = Rig::new();
    rig.pos[RIGHT] = start + Vec3::new(0, 0, 300);
    rig.hands[RIGHT].grip = true;
    let mut events = World::new_event_buffer();
    rig.step(&mut world, &mut events);
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(world.phase(), Phase::Start);
    rig.hands[RIGHT].grip = false;
    rig.step(&mut world, &mut events);
    rig.pos[RIGHT] = start + Vec3::new(0, 150, 0);
    rig.hands[RIGHT].grip = true;
    let started_at = world.now_us();
    rig.step(&mut world, &mut events);
    assert_eq!(events, [Event::LevelStarted]);
    assert_eq!(world.phase(), Phase::Playing);
    assert_eq!(world.start_object(), None, "gone while playing");
    assert_eq!(world.hand(Hand::Right).held, None, "it isn't held");
    assert_eq!(
        world.wave(),
        (0, started_at + i64::from(t.flow.first_wave_delay_us))
    );
}

#[test]
fn an_enemy_walks_its_path_in_world_time_and_barely_moves_in_slow_time() {
    let level = arena_with(vec![pistol_in_front()]);
    let path = level.enemies[0].path.clone();
    let door = level.doorways[0];
    let mut flown = Vec::new();
    for t in [prompt(real_time()), prompt(WorldTunables::default())] {
        let mut world = begun(level.clone(), t);
        let log = run(&mut world, 120, |_, _| Rig::new(), |_, _| false);
        assert!(log.is_empty() || t.time.min_scale == SCALE_ONE, "{log:?}");
        let e = world.enemies()[0];
        assert!(e.is_active());
        // Exactly where its path puts it after this much world time.
        assert_eq!(e.pos, e.predict(world.now_us(), &path), "on its path");
        flown.push((world.now_us(), (e.pos - door).length()));
    }
    let ((real_t, real_d), (slow_t, slow_d)) = (flown[0], flown[1]);
    // A second of real time: at real speed it walked 1.4 m, the first 1000 mm leg and 400 mm of
    // the next (towards (1500, 300)/1530), so it stands at about (392, 1078) from the doorway;
    // standing still, the world crawled and so did it.
    assert!(real_t > 990_000, "{real_t}");
    assert!((real_d - 1_147).abs() <= 15, "{real_d}");
    // (Most of the slow world's time is the scale falling after the hand's jump to the start
    // object and back: about 0.16 s. Standing still, it gains 0.03 s a second.)
    assert!(slow_t * 5 < real_t, "{slow_t} vs {real_t}");
    assert!(slow_d * 5 < real_d, "{slow_d} vs {real_d}");
}

/// The enemy-time of each `EnemyAiming` and `EnemyFired` in a log, with its tick's end time.
fn telegraphs_and_shots(log: &Log) -> (Vec<(i64, i64)>, Vec<i64>) {
    let aims = log
        .iter()
        .filter_map(|(_, end, e)| match e {
            Event::EnemyAiming { fire_at_us, .. } => Some((*end, *fire_at_us)),
            _ => None,
        })
        .collect();
    let shots = log
        .iter()
        .filter_map(|(_, end, e)| matches!(e, Event::EnemyFired { .. }).then_some(*end))
        .collect();
    (aims, shots)
}

#[test]
fn the_telegraph_always_precedes_a_shot_by_its_full_world_time() {
    // In a sandbox (the player can't die), at real speed and in slow time.
    for t in [prompt(real_time()), prompt(WorldTunables::default())] {
        let level = sandbox_with(vec![pistol_in_front()]);
        let mut world = World::new(level, t);
        let mut shot_bullets = Vec::new();
        let log = run(
            &mut world,
            60_000,
            |_, _| Rig::new(),
            |w, e| {
                if let Event::EnemyFired { .. } = e {
                    let first = w.bullets().iter().find(|b| b.alive).map(|b| b.age_us);
                    shot_bullets.push((w.now_us(), first));
                }
                shot_bullets.len() == 3
            },
        );
        let (aims, shots) = telegraphs_and_shots(&log);
        assert_eq!(shots.len(), 3, "{log:?}");
        let tel = i64::from(t.enemies.telegraph_us);
        for (k, &shot_end) in shots.iter().enumerate() {
            let (raised_end, fire_at) = aims[k];
            // The arm went up a full telegraph before the shot: the tick it went up ended no
            // later than the moment it fires, and the shot fired at exactly that moment.
            assert!(raised_end <= fire_at, "{raised_end} {fire_at}");
            let raised_from = log
                .iter()
                .find(|(_, _, e)| {
                    matches!(e, Event::EnemyAiming { fire_at_us, .. } if *fire_at_us == fire_at)
                })
                .unwrap()
                .0;
            assert!(fire_at - raised_from >= tel, "{fire_at} - {raised_from}");
            assert!(
                shot_end >= fire_at && shot_end - fire_at < 100_000,
                "{shot_end}"
            );
        }
        // The first shot's bullet has flown since its fire time (not from the end of the tick),
        // at the enemies' speed.
        let (now, Some(age)) = shot_bullets[0] else {
            panic!("no bullet")
        };
        assert_eq!(age, now - aims[0].1);
        assert!(age > 0, "the shot came due mid-tick");
        let b = world.bullets().iter().find(|b| b.alive).unwrap();
        assert_eq!(b.owner, Team::Enemy);
        assert_eq!(b.velocity.length(), t.enemies.bullet_speed_mm_s);
    }
}

/// Runs a started arena with `enemy` (and a second wave, so a kill doesn't win and freeze the
/// level) and a still player (or `rig(tick, world)`) until the player dies, the enemy dies, or
/// `ticks` pass.
fn duel(enemy: EnemySpawn, ticks: usize, rig: impl FnMut(usize, &World) -> Rig) -> (World, Log) {
    let later = EnemySpawn {
        wave: 1,
        ..pistol_in_front()
    };
    let mut world = begun(arena_with(vec![enemy, later]), prompt(real_time()));
    let log = run(&mut world, ticks, rig, |_, e| {
        matches!(e, Event::PlayerKilled { .. } | Event::EnemyKilled(_))
    });
    (world, log)
}

#[test]
fn a_shot_at_the_eyes_kills_a_still_player_and_freezes_the_world() {
    let (mut world, log) = duel(pistol_in_front(), 2_000, |_, _| Rig::new());
    let Some((_, _, Event::PlayerKilled { cause })) = log.last() else {
        panic!("{log:?}")
    };
    assert!(
        matches!(
            cause,
            DeathCause::Shot {
                part: BodyPart::Head,
                ..
            }
        ),
        "{cause:?}"
    );
    assert_eq!(count(&log, |e| matches!(e, Event::PlayerHit { .. })), 1);
    assert_eq!(world.phase(), Phase::Dead);
    assert!(
        world.start_object().is_some(),
        "the start object comes back"
    );
    // Frozen: nothing advances, however the player moves (short of grabbing the start object).
    let frozen = world.digest();
    let now = world.now_us();
    let log = run(
        &mut world,
        600,
        |i, _| {
            let mut r = Rig::new();
            r.eyes.x += i32::try_from(i).unwrap();
            r.pos[LEFT].z -= i32::try_from(i * 3).unwrap();
            r
        },
        |_, _| false,
    );
    assert!(log.is_empty(), "{log:?}");
    assert_eq!(world.now_us(), now);
    assert_eq!(world.digest(), frozen);
}

#[test]
fn a_dodge_during_the_telegraph_and_flight_survives() {
    // When the arm goes up, step 500 mm to the side over half a second (real time).
    let mut raised = None;
    let mut world = begun(arena_with(vec![pistol_in_front()]), prompt(real_time()));
    let log = run(
        &mut world,
        1_200,
        |i, w| {
            // Move once the shot is in the air: it was aimed at where the eyes were.
            if raised.is_none() && w.live_bullets() > 0 {
                raised = Some(i);
            }
            let mut r = Rig::new();
            let moved = raised.map_or(0, |f| (i - f).min(60));
            let dx = i32::try_from(moved).unwrap() * 500 / 60;
            r.eyes.x += dx;
            r.pos[LEFT].x += dx;
            r.pos[RIGHT].x += dx;
            r
        },
        |_, e| matches!(e, Event::BulletHitWall { .. } | Event::PlayerKilled { .. }),
    );
    assert!(raised.is_some());
    assert!(
        count(&log, |e| matches!(e, Event::EnemyFired { .. })) >= 1,
        "{log:?}"
    );
    assert_eq!(count(&log, |e| matches!(e, Event::PlayerKilled { .. })), 0);
    assert_eq!(world.phase(), Phase::Playing);
    // The shot flew on past, into the back wall.
    assert!(matches!(
        log.last(),
        Some((_, _, Event::BulletHitWall { wall: 3, .. }))
    ));
}

#[test]
fn a_brawler_reaches_and_kills_a_still_player() {
    let (world, log) = duel(brawler(), 2_000, |_, _| Rig::new());
    let windup = log
        .iter()
        .find_map(|(_, end, e)| match e {
            Event::EnemyWindup { strike_at_us, .. } => Some((*end, *strike_at_us)),
            _ => None,
        })
        .expect("a windup");
    let struck = log
        .iter()
        .position(|(_, _, e)| *e == Event::EnemyStruck { enemy: 0 })
        .expect("a strike");
    assert!(windup.1 - windup.0 + i64::from(TICK) >= i64::from(world.tunables().enemies.windup_us));
    assert!(matches!(
        log[struck + 1].2,
        Event::PlayerKilled {
            cause: DeathCause::Struck { enemy: 0, .. }
        }
    ));
    assert_eq!(world.phase(), Phase::Dead);
    // It came round the table: it stands beside it, not in it.
    let e = world.enemies()[0];
    for b in &world.level().boxes {
        assert!(
            !b.contains(e.pos + Vec3::new(0, 1, 0)),
            "{:?} in {b:?}",
            e.pos
        );
    }
}

#[test]
fn a_brawler_leaned_away_from_misses() {
    // Lean 400 mm back once it starts winding up: the punch is committed, so the fist lands on
    // air. (Then it comes again.)
    let mut wound = false;
    let mut world = begun(arena_with(vec![brawler()]), prompt(real_time()));
    let log = run(
        &mut world,
        600,
        |_, w| {
            wound |= matches!(w.enemies()[0].state, EnemyState::WindingUp { .. });
            let mut r = Rig::new();
            if wound {
                r.eyes.z += 400;
            }
            r
        },
        |_, e| matches!(e, Event::EnemyStruck { .. }),
    );
    assert!(
        matches!(log.last(), Some((_, _, Event::EnemyStruck { enemy: 0 }))),
        "{log:?}"
    );
    assert_eq!(world.phase(), Phase::Playing);
    // Standing still instead, the same strike kills.
    let (world, _) = duel(brawler(), 600, |_, _| Rig::new());
    assert_eq!(world.phase(), Phase::Dead);
}

/// Punches enemy 0's head with the left hand at `mm_s`, from 300 mm in front of it, once it is
/// within `within` mm (horizontally) of the eyes. Returns the log.
fn punch_when_close(enemy: EnemySpawn, within: i32, mm_s: i32) -> (World, Log) {
    let mut from: Option<(usize, Vec3, Vec3)> = None;
    let t = WorldTunables::default().enemies;
    let out = duel(enemy, 2_000, move |i, w| {
        let e = w.enemies()[0];
        let flat = Vec3::new(e.pos.x - EYES.x, 0, e.pos.z - EYES.z).length();
        let mut r = Rig::new();
        if from.is_none() && e.is_active() && flat <= within {
            let head = e.shapes(&t)[0];
            let Shape::Sphere { center, .. } = head else {
                unreachable!()
            };
            let toward = (center - EYES).with_length(300);
            from = Some((i, center - toward, toward.with_length(1_000)));
        }
        if let Some((start, at, dir)) = from {
            let k = i64::try_from(i - start).unwrap();
            r.pos[LEFT] = at + dir.scale(i64::from(mm_s) * i64::from(TICK) * k, 1_000_000_000);
        }
        r
    });
    out
}

#[test]
fn a_brawler_is_killed_by_a_punch() {
    let (world, log) = punch_when_close(brawler(), 1_200, 3_000);
    let kill = kills(&log);
    assert_eq!(kill.len(), 1, "{log:?}");
    assert_eq!(kill[0].cause, KillCause::Punched);
    assert!(
        kill[0].impulse.length() >= 2_000,
        "the punch's push: {:?}",
        kill[0].impulse
    );
    assert_eq!(count(&log, |e| matches!(e, Event::PlayerKilled { .. })), 0);
    assert_eq!(world.enemies()[0].state, EnemyState::Dead);
    // Too slow a push does nothing, and it kills you.
    let (world, log) = punch_when_close(brawler(), 1_200, 1_000);
    assert!(kills(&log).is_empty());
    assert_eq!(world.phase(), Phase::Dead);
}

/// A gun of `kind` in the right hand, aimed at `aim`; the rest of the rig still.
fn armed(world: &mut World, kind: PropKind) -> Rig {
    let prop = world
        .props()
        .iter()
        .position(|p| p.kind == kind && p.state == PropState::Resting)
        .expect("on the table");
    let mut rig = Rig::new();
    rig.pos[RIGHT] = world.props()[prop].pos + Vec3::new(0, 60, 0);
    let mut events = World::new_event_buffer();
    rig.step(world, &mut events); // Open the hand first (it may hold the start object's grip).
    rig.hands[RIGHT].grip = true;
    rig.step(world, &mut events);
    assert_eq!(world.hand(Hand::Right).held, Some(prop), "{events:?}");
    rig.pos[RIGHT] = Vec3::new(250, 1_300, -350);
    rig
}

/// Aims `rig`'s right hand so a pistol's muzzle line passes through `at`.
fn aim_at(rig: &mut Rig, at: Vec3) {
    let muzzle_up = Vec3::new(0, 60, 0);
    rig.hands[RIGHT].forward = at - (rig.pos[RIGHT] + muzzle_up);
    rig.hands[RIGHT].up = Vec3::new(0, 1, 0);
}

/// An enemy standing still at its standoff 4 m in front (once it is aiming).
fn aiming(world: &World) -> bool {
    matches!(world.enemies()[0].state, EnemyState::Aiming { .. })
}

#[test]
fn a_player_bullet_kills_an_enemy_at_once_and_it_stops_firing() {
    let mut world = begun(arena_with(vec![pistol_in_front()]), prompt(real_time()));
    let mut rig = armed(&mut world, PropKind::Pistol);
    let log = run(&mut world, 2_000, |_, _| rig, |w, _| aiming(w));
    assert!(!log.is_empty());
    let e = world.enemies()[0];
    let [_, torso] = e.shapes(&world.tunables().enemies);
    let Shape::Capsule { a, b, .. } = torso else {
        unreachable!()
    };
    aim_at(&mut rig, Vec3::lerp(a, b, 1, 2));
    rig.hands[RIGHT].trigger = true;
    let log = run(
        &mut world,
        200,
        |_, _| rig,
        |_, e| matches!(e, Event::EnemyKilled(_)),
    );
    let k = kills(&log);
    assert_eq!(k.len(), 1, "{log:?}");
    assert_eq!(k[0].cause, KillCause::Shot);
    assert_eq!(k[0].gun, Some(world.level_props));
    assert!(
        k[0].impulse.z < 0,
        "pushed away from the player: {:?}",
        k[0].impulse
    );
    let shot = log
        .iter()
        .position(|(_, _, e)| {
            matches!(
                e,
                Event::TargetShot {
                    target: Foe::Enemy(0),
                    ..
                }
            )
        })
        .unwrap();
    assert!(matches!(log[shot + 1].2, Event::EnemyKilled(_)));
    // It died before its shot: the telegraph gave the player time. It never fires now, and
    // bullets fly through where it stood.
    assert_eq!(count(&log, |e| matches!(e, Event::EnemyFired { .. })), 0);
    assert!(!world.foe_alive(Foe::Enemy(0)));
    let later = run(&mut world, 600, |_, _| Rig::new(), |_, _| false);
    assert_eq!(
        count(&later, |e| matches!(
            e,
            Event::EnemyFired { .. } | Event::EnemyAiming { .. }
        )),
        0
    );
    assert_eq!(world.phase(), Phase::Won, "it was the only one");
}

#[test]
fn a_thrown_prop_kills_an_enemy_at_once() {
    // Throw the bottle at its chest as it stands aiming 4 m away: 9 m/s, aimed a little high for
    // the drop (no boost: it flies as the hand moved).
    let mut t = real_time();
    t.props.throw_boost_permille = 1_000;
    t.props.throw_boost_up_permille = 1_000;
    let mut world = begun(arena_with(vec![pistol_in_front()]), prompt(t));
    run(&mut world, 2_000, |_, _| Rig::new(), |w, _| aiming(w));
    let bottle = world
        .props()
        .iter()
        .position(|p| p.kind == PropKind::Bottle)
        .unwrap();
    let e = world.enemies()[0];
    let target = e.pos + Vec3::new(0, 1_300, 0);
    let from = Vec3::new(200, 1_300, -400);
    let flat = (target - from).length();
    // Rise to cancel the drop over the flight: ½ g t² at t = d / v.
    let speed = 9_000;
    let tof = i64::from(flat) * 1_000_000 / speed;
    let rise = 9_810 * tof * tof / 2 / 1_000_000_000_000;
    let v = (target + Vec3::new(0, i32::try_from(rise).unwrap(), 0) - from).with_length(9_000);
    let mut rig = Rig::new();
    rig.pos[RIGHT] = world.props()[bottle].pos;
    rig.hands[RIGHT].grip = true;
    let mut events = World::new_event_buffer();
    for _ in 0..3 {
        rig.step(&mut world, &mut events);
    }
    assert_eq!(world.hand(Hand::Right).held, Some(bottle));
    // Wind up behind the release point and swing through it.
    let back = from - v.travel(12 * i64::from(TICK));
    // It jumps there, so it settles first: the jump mustn't count as the swing.
    rig.pos[RIGHT] = back;
    for _ in 0..20 {
        rig.step(&mut world, &mut events);
    }
    for k in 0..=12 {
        rig.pos[RIGHT] = back + v.travel(k * i64::from(TICK));
        rig.hands[RIGHT].grip = k < 12;
        rig.step(&mut world, &mut events);
    }
    assert!(events.contains(&Event::Threw {
        hand: Hand::Right,
        prop: bottle
    }));
    let log = run(
        &mut world,
        200,
        |_, _| rig,
        |_, e| matches!(e, Event::EnemyKilled(_)),
    );
    let k = kills(&log);
    assert_eq!(k.len(), 1, "{log:?}");
    assert_eq!(k[0].cause, KillCause::Thrown);
    assert!(log.iter().any(|(_, _, e)| matches!(
        e,
        Event::TargetHitByProp {
            target: Foe::Enemy(0),
            ..
        }
    )));
}

#[test]
fn a_dead_enemys_gun_falls_can_be_caught_and_fired() {
    // A pistol enemy whose standoff is 1.5 m in front; punched dead while it aims.
    let close = spawn(
        EnemyKind::Pistol,
        0,
        3,
        &[Vec3::new(3_000, 0, -1_500), Vec3::new(1_500, 0, -1_500)],
    );
    let (mut world, log) = punch_when_close(close, 2_200, 3_000);
    let k = kills(&log);
    assert_eq!(k.len(), 1, "{log:?}");
    let gun = k[0].gun.expect("it had a gun");
    let ammo = world.props()[gun].gun.shots_left;
    let Some((flight, false)) = world.props()[gun].flight() else {
        panic!("falling: {:?}", world.props()[gun])
    };
    assert!(flight.velocity.y > 0, "popped up: {flight:?}");
    // Hold the right hand's grip where it will be 300 ms into its fall.
    let g = world.tunables().props.gravity_mm_s2;
    let catch_at = flight.pos_at(300_000, g);
    let mut rig = Rig::new();
    rig.pos[RIGHT] = catch_at;
    rig.hands[RIGHT].grip = true;
    let log = run(
        &mut world,
        200,
        |_, _| rig,
        |_, e| matches!(e, Event::Caught { .. }),
    );
    assert!(
        matches!(log.last(), Some((_, _, Event::Caught { hand: Hand::Right, prop })) if *prop == gun),
        "{log:?}"
    );
    // And it fires.
    rig.hands[RIGHT].trigger = true;
    let log = run(&mut world, 2, |_, _| rig, |_, _| false);
    assert_eq!(
        count(&log, |e| *e
            == Event::GunFired {
                hand: Hand::Right,
                prop: gun
            }),
        1
    );
    assert_eq!(world.props()[gun].gun.shots_left, ammo - 1);
}

#[test]
fn a_dead_enemys_gun_reaches_the_player_from_anywhere_in_the_arena() {
    // From every spot an arena enemy with a gun walks to: its gun comes within a hand's reach of
    // a point in front of the chest, touching nothing on the way.
    let t = prompt(real_time());
    let mut farthest = 0;
    for (i, spot) in LevelDesc::arena().enemies.iter().enumerate() {
        if spot.kind == EnemyKind::Fists {
            continue;
        }
        let mut world = begun(arena_with(vec![pistol_in_front()]), t);
        let mut events = World::new_event_buffer();
        let rig = Rig::new();
        rig.step(&mut world, &mut events);
        let from = *spot.path.last().unwrap() + Vec3::new(0, 1_300, 0);
        let gun = world.level_props;
        world.enemies[0].gun = None; // Only the gun matters here.
        world.props[gun].pos = from;
        world.drop_gun(gun, true);
        let away = Vec3::new(from.x - EYES.x, 0, from.z - EYES.z);
        farthest = farthest.max(away.length());
        let catch_at = EYES + away.with_length(400) - Vec3::new(0, 400, 0);
        let mut nearest = i32::MAX;
        for _ in 0..110 {
            rig.step(&mut world, &mut events);
            let touched = events
                .iter()
                .any(|e| matches!(e, Event::PropBounced { prop, .. } if *prop == gun));
            assert!(!touched || nearest <= 100, "{i} from {from:?}: {events:?}");
            nearest = nearest.min((world.props[gun].pos - catch_at).length());
        }
        assert!(nearest <= 100, "{i} from {from:?}: {nearest} mm short");
    }
    assert!(farthest >= 3_000, "{farthest}");
}

#[test]
fn enemy_ammo_runs_out_by_the_weapon_rules() {
    for (kind, shots) in [(EnemyKind::Pistol, 5), (EnemyKind::Shotgun, 2)] {
        let enemy = spawn(
            kind,
            0,
            0,
            &[Vec3::new(-2_500, 0, -4_300), Vec3::new(-1_000, 0, -4_000)],
        );
        let mut world = World::new(sandbox_with(vec![enemy]), prompt(real_time()));
        let log = run(
            &mut world,
            12_000,
            |_, _| Rig::new(),
            |_, e| matches!(e, Event::EnemyDisarmed { .. }),
        );
        let fired = count(&log, |e| matches!(e, Event::EnemyFired { .. }));
        assert_eq!(fired, shots, "{kind:?}");
        let gun = world.level_props;
        assert!(matches!(
            log.last(),
            Some((_, _, Event::EnemyDisarmed { enemy: 0, prop })) if *prop == gun
        ));
        assert_eq!(world.props()[gun].gun.shots_left, 0);
        let pellets = usize::from(
            world
                .tunables()
                .guns
                .stats(crate::weapon::GunKind::Shotgun)
                .pellets,
        );
        let bullets = log
            .iter()
            .filter(|(_, _, e)| {
                matches!(
                    e,
                    Event::PlayerHit { .. }
                        | Event::BulletHitWall { .. }
                        | Event::BulletBlocked { .. }
                )
            })
            .count()
            + world.live_bullets();
        let per_shot = if kind == EnemyKind::Shotgun {
            pellets
        } else {
            1
        };
        assert_eq!(bullets, shots * per_shot, "{kind:?}");
        // Out of ammo, it charges.
        assert_eq!(world.enemies()[0].gun, None);
        assert_eq!(world.enemies()[0].state, EnemyState::Charging);
        assert!(world.props()[gun].flight().is_some(), "the gun falls");
    }
}

/// Kills each enemy the moment it comes in (an aimbot with a wand), logging spawns and kills.
fn cull(world: &mut World, ticks: usize) -> Log {
    let mut events = World::new_event_buffer();
    let mut log = Vec::new();
    let rig = Rig::new();
    for _ in 0..ticks {
        let before = world.now_us();
        rig.step(world, &mut events);
        for e in &events {
            log.push((before, world.now_us(), *e));
        }
        for i in 0..world.enemy_count {
            if world.enemies[i].is_active() {
                let pos = world.enemies[i].pos;
                let mut kill_events = Vec::new();
                world.kill(
                    Foe::Enemy(i),
                    KillCause::Shot,
                    pos,
                    Vec3::ZERO,
                    &mut kill_events,
                );
                let now = world.now_us();
                log.extend(kill_events.iter().map(|e| (now, now, *e)));
            }
        }
        // The flow notices on the next step.
        if world.phase() == Phase::Won {
            break;
        }
    }
    log
}

#[test]
fn waves_come_in_order_after_their_delay_two_three_four_then_win() {
    let t = real_time();
    let mut world = begun(LevelDesc::arena(), t);
    // The first wave is due a delay after the tick the start object was grabbed in began.
    let (_, first_due) = world.wave();
    let log = cull(&mut world, 20_000);
    assert_eq!(world.phase(), Phase::Won, "{log:?}");
    assert_eq!(count(&log, |e| *e == Event::LevelWon), 1);
    let spawns: Vec<(i64, usize)> = log
        .iter()
        .filter_map(|(_, end, e)| match e {
            Event::EnemySpawned { enemy } => Some((*end, *enemy)),
            _ => None,
        })
        .collect();
    let level = world.level().clone();
    let waves: Vec<u8> = spawns.iter().map(|&(_, i)| level.enemies[i].wave).collect();
    assert_eq!(waves, [0, 0, 1, 1, 1, 2, 2, 2, 2], "{spawns:?}");
    let cleared: Vec<(i64, u8)> = log
        .iter()
        .filter_map(|(_, end, e)| match e {
            Event::WaveCleared { wave } => Some((*end, *wave)),
            _ => None,
        })
        .collect();
    assert_eq!(cleared.iter().map(|c| c.1).collect::<Vec<_>>(), [0, 1, 2]);
    // The first wave comes after the first delay; each later one the wave delay after the tick
    // its last enemy died in, and each enemy after its own delay within the wave. Each comes in
    // the tick its time falls in, and walks from that exact moment.
    let gap = i64::from(t.flow.wave_delay_us);
    for &(at, i) in &spawns {
        let e = &level.enemies[i];
        let wave_at = match e.wave {
            0 => first_due,
            w => cleared[usize::from(w) - 1].0 + gap,
        };
        let due = wave_at + i64::from(e.delay_us);
        assert!(
            at >= due && at - due <= i64::from(TICK),
            "{i}: {at} vs {due}"
        );
        assert_eq!(world.enemies()[i].leg.start_us, due, "{i}");
    }
    // Won: frozen.
    let frozen = world.digest();
    let later = run(&mut world, 100, |_, _| Rig::new(), |_, _| false);
    assert!(later.is_empty());
    assert_eq!(world.digest(), frozen);
}

#[test]
fn at_most_four_enemies_are_alive_at_once_and_the_caps_hold() {
    // Twenty enemies in one wave, and forty props on the table.
    let enemies: Vec<EnemySpawn> = (0..20).map(|_| pistol_in_front()).collect();
    let mut level = sandbox_with(enemies);
    let spot = level.props[0];
    level.props = (0..40).map(|_| spot).collect();
    let mut world = World::new(level, prompt(real_time()));
    assert_eq!(world.enemies().len(), MAX_ENEMIES);
    assert_eq!(world.props().len(), MAX_PROPS);
    // Each armed enemy keeps its gun: the level's props give way.
    assert_eq!(world.level_props, MAX_PROPS - MAX_ENEMIES);
    let log = run(&mut world, 400, |_, _| Rig::new(), |_, _| false);
    let active = world.enemies().iter().filter(|e| e.is_active()).count();
    assert_eq!(active, MAX_ACTIVE_ENEMIES);
    assert_eq!(
        count(&log, |e| matches!(e, Event::EnemySpawned { .. })),
        MAX_ACTIVE_ENEMIES
    );
    // Killing one lets the next one in, at once.
    let mut events = Vec::new();
    world.kill(
        Foe::Enemy(1),
        KillCause::Shot,
        Vec3::ZERO,
        Vec3::ZERO,
        &mut events,
    );
    let held_back_until = world.now_us();
    let log = run(&mut world, 1, |_, _| Rig::new(), |_, _| false);
    assert_eq!(
        count(&log, |e| *e == Event::EnemySpawned { enemy: 4 }),
        1,
        "{log:?}"
    );
    // Held back by the cap, it walks from the start of the tick it came in, not from when it was
    // due (long ago) nor from the end of the tick.
    assert_eq!(world.enemies()[4].leg.start_us, held_back_until);
}

/// The bullet pool's and props' storage, to check nothing reallocated.
fn storage(world: &World) -> (usize, usize, usize, usize) {
    (
        world.bullets().as_ptr() as usize,
        world.bullets().len(),
        world.props().as_ptr() as usize,
        world.props().len(),
    )
}

#[test]
fn restarting_from_dead_matches_a_fresh_world_without_allocating() {
    let level = arena_with(vec![pistol_in_front(), brawler()]);
    let t = prompt(real_time());
    let fresh = World::new(level.clone(), t);
    let mut world = begun(level, t);
    run(
        &mut world,
        3_000,
        |_, _| Rig::new(),
        |_, e| matches!(e, Event::PlayerKilled { .. }),
    );
    assert_eq!(world.phase(), Phase::Dead);
    world.carried_action = true; // As if an SMG round was due when the player died.
    let before = storage(&world);
    let ((), allocs) = allocations(|| world.restart());
    assert_eq!(allocs, 0, "restart allocates nothing");
    assert_eq!(storage(&world), before, "and keeps its pools");
    assert_eq!(world.phase(), Phase::Start);
    assert_eq!(world.digest(), fresh.digest());
    assert_eq!(world, fresh);
    // And the same inputs from here give the same run as a fresh world's.
    let mut fresh = fresh;
    let script = |i: usize, w: &World| {
        let mut r = Rig::new();
        if let Some(s) = w.start_object() {
            r.pos[RIGHT] = s;
            r.hands[RIGHT].grip = i % 2 == 1;
        }
        r
    };
    let a = run(&mut world, 1_500, script, |_, _| false);
    let b = run(&mut fresh, 1_500, script, |_, _| false);
    assert_eq!(a, b);
    assert_eq!(world.digest(), fresh.digest());
}

#[test]
fn grabbing_the_start_object_when_dead_restarts_and_starts_the_level() {
    let level = arena_with(vec![pistol_in_front()]);
    let t = prompt(real_time());
    let mut world = begun(level.clone(), t);
    run(
        &mut world,
        3_000,
        |_, _| Rig::new(),
        |_, e| matches!(e, Event::PlayerKilled { .. }),
    );
    assert_eq!(world.phase(), Phase::Dead);
    // A press away from it does nothing.
    let mut rig = Rig::new();
    rig.hands[RIGHT].grip = true;
    let mut events = World::new_event_buffer();
    rig.step(&mut world, &mut events);
    assert!(events.is_empty());
    rig.hands[RIGHT].grip = false;
    rig.step(&mut world, &mut events);
    // A press on it: the level restarts and starts, in one tick, as a fresh world's first tick
    // would with the same input.
    rig.pos[RIGHT] = world.start_object().unwrap();
    rig.hands[RIGHT].grip = true;
    let ((), allocs) = allocations(|| rig.step(&mut world, &mut events));
    assert_eq!(allocs, 0);
    assert_eq!(
        events,
        [
            Event::Restarted,
            Event::LevelStarted,
            Event::EnemySpawned { enemy: 0 }
        ]
    );
    assert_eq!(world.phase(), Phase::Playing);
    let mut fresh = World::new(level, t);
    let mut fresh_events = World::new_event_buffer();
    rig.step(&mut fresh, &mut fresh_events);
    assert_eq!(world.digest(), fresh.digest());
}

#[test]
fn restarting_from_won_matches_a_fresh_world() {
    let level = LevelDesc::arena();
    let t = real_time();
    let fresh = World::new(level.clone(), t);
    let mut world = begun(level, t);
    cull(&mut world, 20_000);
    assert_eq!(world.phase(), Phase::Won);
    let before = storage(&world);
    let ((), allocs) = allocations(|| world.restart());
    assert_eq!(allocs, 0);
    assert_eq!(storage(&world), before);
    assert_eq!(world, fresh);
    assert_eq!(world.digest(), fresh.digest());
}

#[test]
fn a_tick_allocates_nothing_in_a_busy_fight() {
    // Four enemies at once, firing, with the player shooting back and props in the air.
    let mut world = World::new(
        sandbox_with((0..4).map(|_| pistol_in_front()).collect()),
        prompt(real_time()),
    );
    let mut rig = armed(&mut world, PropKind::Smg);
    rig.hands[RIGHT].forward = Vec3::new(-1_000, 0, -4_000);
    let mut events = World::new_event_buffer();
    let mut total = 0;
    for i in 0..3_000 {
        rig.hands[RIGHT].trigger = i % 50 == 0;
        let ((), n) = allocations(|| rig.step(&mut world, &mut events));
        total += n;
    }
    assert!(world
        .enemies()
        .iter()
        .any(|e| e.state != EnemyState::Waiting));
    assert_eq!(total, 0);
}

#[test]
fn steps_never_grow_the_event_buffer_in_the_worst_enemy_tick() {
    // The turret fixture fills the bullet pool with slow bullets; four shotgunners stand aiming
    // close by, ammo full; a shotgun in each of the player's hands; props falling. Then one
    // enormous tick: everything fires, every bullet lands.
    let close = spawn(EnemyKind::Shotgun, 0, 3, &[Vec3::new(1_500, 0, -1_500)]);
    let mut level = sandbox_with((0..4).map(|_| close.clone()).collect());
    level.turret = Some(Vec3::new(0, 1_600, -2_500));
    let rig0 = Rig::new();
    level.props = vec![
        crate::level::PropSpot {
            kind: PropKind::Shotgun,
            pos: rig0.pos[LEFT],
            axis: Vec3::new(0, 0, -1),
        },
        crate::level::PropSpot {
            kind: PropKind::Shotgun,
            pos: rig0.pos[RIGHT],
            axis: Vec3::new(0, 0, -1),
        },
    ];
    // Two mugs to drop as well.
    for x in [-300, 300] {
        level.props.push(crate::level::PropSpot {
            kind: PropKind::Mug,
            pos: Vec3::new(x, 2_500, -1_000),
            axis: Vec3::new(1, 0, 0),
        });
    }
    let mut t = prompt(real_time());
    t.turret_period_us = 2_000;
    t.turret_bullet_speed_mm_s = 200;
    // Deep magazines, so each enemy fires as often as its transitions allow in one tick.
    t.guns.shotgun.shots = 200;
    // They come in during the long tick, so their spawns are in it too.
    t.flow.first_wave_delay_us = 5_000_000;
    let mut world = World::new(level, t);
    let mut rig = rig0;
    rig.hands[LEFT].grip = true;
    rig.hands[RIGHT].grip = true;
    let mut events = World::new_event_buffer();
    let capacity = events.capacity();
    while world.live_bullets() < MAX_BULLETS {
        rig.step(&mut world, &mut events);
    }
    for p in 2..4 {
        let origin = world.props[p].pos;
        world.props[p].state = PropState::Falling(Flight {
            origin,
            ..Flight::default()
        });
    }
    rig.hands[LEFT].trigger = true;
    rig.hands[RIGHT].trigger = true;
    let long = TickInput {
        tick_us: 30_000_000,
        ..rig.input()
    };
    world.step(&long, &mut events);
    assert_eq!(events.capacity(), capacity);
    assert!(events.len() <= MAX_EVENTS_PER_TICK);
    let enemy_shots = events
        .iter()
        .filter(|e| matches!(e, Event::EnemyFired { .. }))
        .count();
    assert_eq!(enemy_shots, 4 * MAX_ENEMY_STEPS / 2, "{events:?}");
    let spawns = events
        .iter()
        .filter(|e| matches!(e, Event::EnemySpawned { .. }))
        .count();
    assert_eq!(spawns, 4);
    // Each enemy's share: its spawn, then per transition a shot and a hit or refusal per pellet.
    assert_eq!(EVENTS_PER_ENEMY, 1 + MAX_ENEMY_STEPS * (1 + MAX_PELLETS));
    // The enemies' share of the budget (sized for any level's cap) is needed: without it (and with no bat deflecting, the
    // deflections' share), this tick would not fit.
    let without_enemies =
        MAX_EVENTS_PER_TICK - DEFLECT_EVENTS - ACTIVE_ENEMY_CAPACITY * EVENTS_PER_ENEMY;
    assert!(events.len() > without_enemies, "{}", events.len());
}

#[test]
fn the_digest_covers_enemies_and_the_flow() {
    let mut world = begun(arena_with(vec![pistol_in_front()]), prompt(real_time()));
    run(&mut world, 120, |_, _| Rig::new(), |_, _| false);
    assert!(world.enemies()[0].is_active());
    let base = world.digest();
    type Change = (&'static str, fn(&mut World));
    let changes: [Change; 7] = [
        ("an enemy's position", |w| w.enemies[0].pos.x += 1),
        ("an enemy's state", |w| {
            w.enemies[0].state = EnemyState::Charging
        }),
        ("an enemy's leg", |w| w.enemies[0].leg.start_us += 1),
        ("an enemy's re-plan", |w| w.enemies[0].next_plan_us += 1),
        ("the phase", |w| w.phase = Phase::Won),
        ("the wave", |w| w.wave += 1),
        ("the wave's time", |w| w.wave_at_us += 1),
    ];
    for (what, change) in changes {
        let mut w = world.clone();
        change(&mut w);
        assert_ne!(w.digest(), base, "{what}");
    }
}

#[test]
fn the_bot_plays_the_level_through_and_wins() {
    let run = || crate::bot::scripted_run(LevelDesc::arena(), WorldTunables::default(), 400_000);
    let a = run();
    assert_eq!(a.phase, Phase::Won, "{a:?}");
    assert_eq!(a.kills, 9);
    let b = run();
    assert_eq!(a, b, "deterministic");
}

/// The worst moment the core plans for, timed: four enemies walking and firing, the bullet pool
/// full, every prop in the air, the player firing an SMG. Run in release:
/// `cargo test --release -p game_core worst_case_tick -- --ignored --nocapture`.
#[test]
#[ignore = "a benchmark: run in release, by hand"]
fn worst_case_tick() {
    use std::time::{Duration, Instant};
    let mut level = sandbox_with((0..4).map(|_| pistol_in_front()).collect());
    level.turret = Some(Vec3::new(0, 1_600, -2_500));
    let mut t = prompt(real_time());
    t.turret_period_us = 2_000;
    t.turret_bullet_speed_mm_s = 200;
    let mut world = World::new(level, t);
    let mut rig = armed(&mut world, PropKind::Smg);
    rig.hands[RIGHT].forward = Vec3::new(4_000, -200, -1_000); // Clear of the enemies.
    let mut events = World::new_event_buffer();
    while world.live_bullets() < MAX_BULLETS {
        rig.step(&mut world, &mut events);
    }
    let (mut total, mut worst, mut n) = (Duration::ZERO, Duration::ZERO, 0_u32);
    for i in 0..2_000 {
        // Every prop but the held SMG thrown up again (outside the timing).
        let held = world.hand(Hand::Right).held;
        for p in 0..world.props.len() {
            if Some(p) != held && !matches!(world.props[p].state, PropState::Carried { .. }) {
                world.props[p].state = PropState::Thrown(Flight {
                    origin: Vec3::new(-1_000 + 60 * i32::try_from(p).unwrap(), 1_500, 1_500), // Behind the player.
                    velocity: Vec3::new(0, 3_000, 0),
                    ..Flight::default()
                });
            }
        }
        rig.hands[RIGHT].trigger = i % 20 == 0;
        let start = Instant::now();
        rig.step(&mut world, &mut events);
        let took = start.elapsed();
        total += took;
        worst = worst.max(took);
        n += 1;
    }
    let active = world.enemies().iter().filter(|e| e.is_active()).count();
    eprintln!(
        "worst-case tick: mean {:?}, max {:?} over {n} ticks; {} bullets, {active} enemies active",
        total / n,
        worst,
        world.live_bullets()
    );
    assert_eq!(active, 4);
}

/// The arena at the content caps, timed per tick: the arena's boxes and props, four gunmen (two
/// pistols behind the cover, two shotgunners close in) standing and firing with deep magazines,
/// the bullet pool topped up to 512 every tick with bullets of both teams flying every way
/// through the room at the enemies' and the player's speeds, every free prop thrown again each
/// tick, the player holding a pistol (left) and an SMG (right), both firing, hands moving. An
/// enemy that dies is put back (outside the timing), so four stay active. Run in release:
/// `cargo test --release -p game_core arena_at_caps_tick -- --ignored --nocapture`.
///
/// It prints the mean, p50, p99 and max of `World::step`, and the final world's digest: the state
/// is deterministic (only the timings vary), so the digest must not change when only speed does.
#[test]
#[ignore = "a benchmark: run in release, by hand"]
fn arena_at_caps_tick() {
    use std::time::{Duration, Instant};
    const TICKS: usize = 5_000;
    let arena = LevelDesc::arena();
    let gunmen: Vec<EnemySpawn> = [0, 1, 2, 6]
        .iter()
        .map(|&i| EnemySpawn {
            wave: 0,
            delay_us: 0,
            ..arena.enemies[i].clone()
        })
        .collect();
    assert_eq!(
        gunmen.iter().map(|e| e.kind).collect::<Vec<_>>(),
        [
            EnemyKind::Pistol,
            EnemyKind::Pistol,
            EnemyKind::Shotgun,
            EnemyKind::Shotgun
        ]
    );
    let level = sandbox_with(gunmen);
    let mut t = prompt(real_time());
    t.guns.pistol.shots = 250;
    t.guns.shotgun.shots = 250;
    t.guns.smg.shots = 250;
    let mut world = World::new(level, t);
    // Both hands take a gun from the table.
    let find = |w: &World, kind: PropKind| {
        w.props()
            .iter()
            .position(|p| p.kind == kind && p.state == PropState::Resting)
            .expect("on the table")
    };
    let (pistol, smg) = (find(&world, PropKind::Pistol), find(&world, PropKind::Smg));
    let mut rig = Rig::new();
    rig.pos[LEFT] = world.props()[pistol].pos + Vec3::new(0, 60, 0);
    rig.pos[RIGHT] = world.props()[smg].pos + Vec3::new(0, 60, 0);
    let mut events = World::new_event_buffer();
    rig.step(&mut world, &mut events);
    rig.hands[LEFT].grip = true;
    rig.hands[RIGHT].grip = true;
    rig.step(&mut world, &mut events);
    assert_eq!(world.hand(Hand::Left).held, Some(pistol));
    assert_eq!(world.hand(Hand::Right).held, Some(smg));
    // Wait for the gunmen to reach their standoffs and start aiming.
    for _ in 0..2_000 {
        rig.step(&mut world, &mut events);
        if world.enemies()[..4].iter().all(|e| {
            matches!(
                e.state,
                EnemyState::Aiming { .. } | EnemyState::Firing { .. }
            )
        }) {
            break;
        }
    }
    assert_eq!(world.enemies().iter().filter(|e| e.is_active()).count(), 4);
    let (mut enemies, mut props) = (world.enemies, world.props.clone());
    let (mut revived, mut enemy_shots) = (0, 0);
    let room = Aabb::new(
        Vec3::new(-3_900, 50, -5_400),
        Vec3::new(3_900, 2_950, 2_400),
    );
    let mut rng = Lcg(0x5eed_c0de);
    let mut times = Vec::with_capacity(TICKS);
    for i in 0..TICKS {
        // Outside the timing: put an enemy killed last tick back as it was before that tick (with
        // its gun), top the pool up, throw the props.
        for (e, before) in enemies.iter().enumerate().take(4) {
            if !world.enemies[e].is_active() {
                world.enemies[e] = *before;
                if let Some(g) = before.gun {
                    world.props[g] = props[g];
                }
                revived += 1;
            }
        }
        enemies = world.enemies;
        props.clone_from(&world.props);
        while world.live_bullets() < MAX_BULLETS {
            let origin = Vec3::new(
                rng.range(room.min.x, room.max.x),
                rng.range(room.min.y, room.max.y),
                rng.range(room.min.z, room.max.z),
            );
            if world.level.boxes.iter().any(|b| b.contains(origin)) {
                continue;
            }
            let dir = Vec3::new(
                rng.range(-1_000, 1_000),
                rng.range(-300, 300),
                rng.range(-1_000, 1_000),
            );
            let (team, speed) = if rng.coin() {
                (Team::Enemy, 4_000)
            } else {
                (Team::Player, rng.range(10_000, 12_000))
            };
            let velocity = dir.with_length(speed);
            if velocity != Vec3::ZERO {
                world.bullets.spawn(origin, velocity, team).unwrap();
            }
        }
        for p in 0..world.props.len() {
            if matches!(
                world.props[p].state,
                PropState::Resting | PropState::Falling(_)
            ) {
                let x = -3_000 + 200 * i32::try_from(p).unwrap();
                world.props[p].state = PropState::Thrown(Flight {
                    origin: Vec3::new(x, 1_200, -1_500),
                    velocity: Vec3::new(rng.range(-3_000, 3_000), 3_000, rng.range(-4_000, 0)),
                    ..Flight::default()
                });
            }
        }
        // Hands sway (a punch-speed swing now and then); both triggers pulled on a cadence.
        let sway = i32::try_from(i % 60).unwrap() * 12;
        rig.pos[LEFT] = EYES + Vec3::new(-300 + sway, -400, -350);
        rig.pos[RIGHT] = EYES + Vec3::new(300 - sway, -400, -350);
        rig.hands[LEFT].forward = Vec3::new(rng.range(-600, 600), 0, -1_000);
        rig.hands[RIGHT].forward = Vec3::new(rng.range(-600, 600), 0, -1_000);
        rig.hands[LEFT].trigger = i % 30 == 0;
        rig.hands[RIGHT].trigger = i % 20 == 0;
        let start = Instant::now();
        rig.step(&mut world, &mut events);
        times.push(start.elapsed());
        enemy_shots += events
            .iter()
            .filter(|e| matches!(e, Event::EnemyFired { .. }))
            .count();
        assert!(world.live_bullets() > 400, "the pool stays near full");
    }
    let active = world.enemies().iter().filter(|e| e.is_active()).count();
    let mut sorted = times.clone();
    sorted.sort();
    let n = u32::try_from(TICKS).unwrap();
    let mean = times.iter().sum::<Duration>() / n;
    eprintln!(
        "arena at caps: mean {mean:?}, p50 {:?}, p99 {:?}, max {:?} over {TICKS} ticks; \
         {} bullets, {active} enemies active ({revived} put back, {enemy_shots} enemy shots); digest {}",
        sorted[TICKS / 2],
        sorted[TICKS * 99 / 100],
        sorted[TICKS - 1],
        world.live_bullets(),
        world.digest()
    );
    assert_eq!(active, 4);
    assert_eq!(world.hand(Hand::Left).held, Some(pistol));
    assert_eq!(world.hand(Hand::Right).held, Some(smg));
}

#[test]
fn the_bot_loops_through_restarts_and_wins_every_run_the_same() {
    let runs = crate::bot::scripted_loop(LevelDesc::arena(), WorldTunables::default(), 4, 400_000);
    assert_eq!(runs.len(), 4);
    let fresh = crate::bot::scripted_run(LevelDesc::arena(), WorldTunables::default(), 400_000);
    for r in &runs {
        assert_eq!(r.phase, Phase::Won, "{runs:?}");
        assert_eq!(r.kills, 9);
        // Bit-identical: each restarted run is a fresh world's run.
        assert_eq!(*r, fresh, "{runs:?}");
    }
}

#[test]
fn the_bot_holds_fire_without_a_clear_line() {
    // A full-width, full-height wall between the player and the doorways: the enemy walks in
    // behind it and shoots into it. The bot takes a gun but never fires into the wall.
    let mut level = arena_with(vec![spawn(
        EnemyKind::Pistol,
        0,
        0,
        &[Vec3::new(0, 0, -4_000)],
    )]);
    let in_the_open = level.clone();
    level.boxes.push(crate::shape::Aabb::new(
        Vec3::new(-3_900, 0, -3_100),
        Vec3::new(3_900, 3_000, -2_900),
    ));
    level.box_kinds.push(crate::level::BoxKind::Wall);
    for (level, walled) in [(level, true), (in_the_open, false)] {
        let mut world = World::new(level, prompt(real_time()));
        let mut bot = crate::bot::Bot::new(world.level());
        let mut events = World::new_event_buffer();
        let (mut fired, mut held) = (0, false);
        for _ in 0..900 {
            let input = bot.input(&world);
            world.step(&input, &mut events);
            fired += events
                .iter()
                .filter(|e| matches!(e, Event::GunFired { .. }))
                .count();
            held |= world.hand(Hand::Right).held.is_some();
            if world.phase() != Phase::Playing {
                break;
            }
        }
        assert!(held, "it took a gun");
        assert_eq!(fired == 0, walled, "walled {walled}: fired {fired}");
    }
}

#[test]
fn dying_with_a_gun_in_hand_then_grabbing_the_start_object_restarts_with_full_guns() {
    let mut world = begun(arena_with(vec![pistol_in_front()]), prompt(real_time()));
    let mut rig = armed(&mut world, PropKind::Pistol);
    let pistol = world.hand(Hand::Right).held.unwrap();
    let full = world.props()[pistol].gun.shots_left;
    // One shot into the floor, then stand there, grip down, until shot.
    rig.hands[RIGHT].forward = Vec3::new(0, -1_000, -300);
    rig.hands[RIGHT].trigger = true;
    let log = run(
        &mut world,
        3_000,
        |_, _| rig,
        |_, e| matches!(e, Event::PlayerKilled { .. }),
    );
    assert_eq!(count(&log, |e| matches!(e, Event::GunFired { .. })), 1);
    assert_eq!(world.phase(), Phase::Dead);
    assert_eq!(world.props()[pistol].gun.shots_left, full - 1);
    let mut events = World::new_event_buffer();
    // Moving the hand to the start object with the grip still down presses nothing.
    rig.hands[RIGHT].trigger = false;
    rig.pos[RIGHT] = world.start_object().unwrap();
    rig.step(&mut world, &mut events);
    assert!(events.is_empty(), "{events:?}");
    // Let go (the dead world notes it), then press: the level restarts, guns full again.
    rig.hands[RIGHT].grip = false;
    rig.step(&mut world, &mut events);
    assert!(events.is_empty(), "{events:?}");
    rig.hands[RIGHT].grip = true;
    rig.step(&mut world, &mut events);
    assert_eq!(events[..2], [Event::Restarted, Event::LevelStarted]);
    assert_eq!(world.props()[pistol].gun.shots_left, full);
    assert_eq!(world.props()[pistol].state, PropState::Resting);
    assert_eq!(world.props()[pistol].pos, world.level().props[pistol].pos);
}

#[test]
fn a_late_round_in_the_killing_tick_passes_through_the_corpse() {
    // An SMG burst at an enemy 1.2 m away, all in one 200 ms tick: the first round kills it in
    // the tick's flight; the second, due 70 ms in and flown 130 ms, reaches where it stood and
    // must find nothing there.
    let near = spawn(EnemyKind::Pistol, 0, 0, &[Vec3::new(250, 0, -1_500)]);
    let mut world = World::new(sandbox_with(vec![near]), prompt(real_time()));
    run(&mut world, 3_000, |_, _| Rig::new(), |w, _| aiming(w));
    assert!(aiming(&world));
    let mut rig = armed(&mut world, PropKind::Smg);
    let [_, torso] = world.enemies()[0].shapes(&world.tunables().enemies);
    let Shape::Capsule { a, b, .. } = torso else {
        unreachable!()
    };
    aim_at(&mut rig, Vec3::lerp(a, b, 1, 2));
    rig.hands[RIGHT].trigger = true;
    let long = TickInput {
        tick_us: 200_000,
        ..rig.input()
    };
    let mut events = World::new_event_buffer();
    world.step(&long, &mut events);
    let fired = events
        .iter()
        .filter(|e| matches!(e, Event::GunFired { .. }))
        .count();
    assert!(fired >= 2, "{events:?}");
    let shot = events
        .iter()
        .filter(|e| {
            matches!(
                e,
                Event::TargetShot {
                    target: Foe::Enemy(0),
                    ..
                }
            )
        })
        .count();
    assert_eq!(shot, 1, "{events:?}");
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::EnemyKilled(_)))
            .count(),
        1
    );
}

/// The stress level with all twelve enemies in and walked to their standoffs.
fn stress_world() -> World {
    let stress = crate::stress::Stress::new(&LevelDesc::stress());
    let mut world = World::new(LevelDesc::stress(), WorldTunables::default());
    let mut events = World::new_event_buffer();
    for _ in 0..600 {
        world.step(&stress.input(TICK), &mut events);
    }
    assert_eq!(world.enemies().len(), 12);
    assert!(world.enemies().iter().all(Enemy::is_active));
    world
}

/// Every enemy of the stress level can be shot, the fifth onward too, with a gun in each hand (the
/// most targets a tick has).
#[test]
fn every_stress_enemy_can_be_hit() {
    let mut world = stress_world();
    for (hand, hs) in world.hands.iter_mut().enumerate() {
        hs.held = Some(hand);
        world.props[hand].state = PropState::Held {
            hand: Hand::ALL[hand],
            grip: Vec3::ZERO,
        };
    }
    let mut input = crate::stress::Stress::new(&LevelDesc::stress()).input(TICK);
    for hand in &mut input.hands {
        hand.grip = true;
    }
    let mut events = World::new_event_buffer();
    world.step(&input, &mut events);
    assert_eq!(
        world.target_count,
        2 + 2 + 2 * 12,
        "head, torso, two held guns, twelve enemies' heads and torsos"
    );
    for i in 0..12 {
        let mut w = world.clone();
        let head = w.enemies()[i].pos + Vec3::new(0, w.tunables.enemies.head_height_mm, 0);
        w.stress_fire(
            head + Vec3::new(0, 0, 200),
            Vec3::new(0, 0, -20_000),
            Team::Player,
        )
        .expect("a free bullet slot");
        let mut killed = Vec::new();
        for _ in 0..3 {
            w.step(&input, &mut events);
            killed.extend(events.iter().filter_map(|e| match e {
                Event::EnemyKilled(k) => Some(k.enemy),
                _ => None,
            }));
        }
        assert_eq!(killed, [i], "the shot at enemy {i}");
    }
}

#[test]
fn a_stress_respawn_keeps_to_the_active_cap() {
    let mut world = stress_world();
    let mut events = World::new_event_buffer();
    world.level.max_active = Some(11);
    assert!(world.stress_kill(0, &mut events) && world.stress_kill(5, &mut events));
    events.clear();
    assert!(
        world.stress_respawn(5, &mut events),
        "ten alive, eleven allowed"
    );
    assert!(!world.stress_respawn(5, &mut events), "it is alive already");
    assert!(!world.stress_respawn(0, &mut events), "eleven alive");
    assert!(!world.enemies()[0].is_active());
    assert_eq!(events, [Event::EnemySpawned { enemy: 5 }], "one return");
    assert!(world.stress_kill(1, &mut events));
    assert!(world.stress_respawn(0, &mut events), "room again");
}

/// A returning enemy takes its own gun back, out of the player's hand, full.
#[test]
fn a_stress_respawn_gives_the_gun_back() {
    let mut world = stress_world();
    let mut events = World::new_event_buffer();
    for i in [0, 7, 9] {
        let gun = world.enemies()[i].gun.expect("an armed enemy");
        assert_eq!(world.props[gun].state, PropState::Carried { enemy: i });
        assert!(world.stress_kill(i, &mut events));
        assert_ne!(world.props[gun].state, PropState::Carried { enemy: i });
        world.hands[RIGHT].held = Some(gun);
        world.props[gun].state = PropState::Held {
            hand: Hand::Right,
            grip: Vec3::ZERO,
        };
        world.props[gun].gun.shots_left = 0;
        let (from, up) = (Vec3::new(0, 1_200, 0), Vec3::new(0, DIR_ONE, 0));
        world.hands[RIGHT].prev_pose = Some((gun, from, up));
        world.hands[RIGHT].swept = Some(Motion::new((from, up), (from + Vec3::new(0, 0, 50), up)));
        assert!(world.stress_respawn(i, &mut events));
        assert_eq!(world.hands[RIGHT].held, None, "out of the hand");
        assert_eq!(world.hands[RIGHT].prev_pose, None, "and out of its swing");
        assert_eq!(world.hands[RIGHT].swept, None);
        assert_eq!(world.enemies()[i].gun, Some(gun), "its own gun");
        assert_eq!(world.props[gun].state, PropState::Carried { enemy: i });
        assert!(world.props[gun].gun.shots_left > 0, "loaded");
    }
}

/// The event budget's shares, in numbers: sized for twelve active enemies (the stress level's cap),
/// the deflections' share included, not for the arena's four. Change them only with the rules.
#[test]
fn the_event_budget_covers_twelve_active_enemies() {
    assert_eq!(ACTIVE_ENEMY_CAPACITY, 12);
    // Every bullet in the pool, 8 turret shots, and each enemy's pellets.
    assert_eq!(DEFLECT_EVENTS, 512 + 8 + 12 * MAX_ENEMY_STEPS * MAX_PELLETS);
    assert_eq!(MAX_EVENTS_PER_TICK, 2_434);
}
