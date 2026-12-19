//! Milestone 6 tests: swings judged by the tip, deflecting bullets with a melee prop, melee kills
//! with a prop's whole length, and every prop lethal when thrown.

use super::*;
use crate::alloc_count::allocations;
use crate::clock::SCALE_ONE;
use crate::enemy::EnemyKind;
use crate::level::{EnemySpawn, PropSpot};
use crate::prop::PropKind;

const TICK: u32 = 8_333;
const EYES: Vec3 = Vec3::new(0, 1_600, 0);
const RIGHT: usize = 1;
/// Where a held prop's centre sits in the turret's line of fire (the test room's turret is at
/// (0, 1600, -2500), and aims along +z at the eyes).
const CENTRE: Vec3 = Vec3::new(0, 1_600, -400);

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
                left_hand: self.pos[0],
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

fn count(events: &[Event], f: impl Fn(&Event) -> bool) -> usize {
    events.iter().filter(|e| f(e)).count()
}

/// A direction of length `DIR_ONE` from float components.
fn dir(x: f64, y: f64, z: f64) -> Vec3 {
    let one = f64::from(DIR_ONE);
    #[allow(clippy::cast_possible_truncation)]
    Vec3::new(
        (x * one).round() as i32,
        (y * one).round() as i32,
        (z * one).round() as i32,
    )
}

fn round(v: f64) -> i32 {
    #[allow(clippy::cast_possible_truncation)]
    let r = v.round() as i32;
    r
}

/// The hand's speed over the punch window, as a punch reads it.
fn hand_speed(world: &World) -> i32 {
    let t = world.tunables().props;
    world.hands[RIGHT]
        .tracker
        .velocity(t.punch_window_us)
        .length()
}

/// What turns about a point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pivot {
    /// The prop's centre stays put (for a bat held as these tests hold it, the hand does too: a
    /// wrist flick).
    Centre,
    /// The prop's tip stays put: the hand swings round it.
    Tip,
}

/// A world with the test room's boxes and turret, one prop of `kind` at [`CENTRE`] and a right
/// hand that has just grabbed it from 60 mm above (a gun snaps to its grip; a bat is held 60 mm
/// above its middle, so it turns about its centre with the hand almost still).
fn grabbed(kind: PropKind, mut t: WorldTunables) -> (World, Rig) {
    t.props.bat_grip = Vec3::new(0, -60, 0);
    let level = LevelDesc {
        props: vec![PropSpot {
            kind,
            pos: CENTRE,
            axis: Vec3::new(1, 0, 0),
        }],
        ..LevelDesc::test_room()
    };
    let mut world = World::new(level, t);
    let mut rig = Rig::new();
    rig.pos[RIGHT] = CENTRE + Vec3::new(0, 60, 0);
    rig.hands[RIGHT].grip = true;
    let mut events = World::new_event_buffer();
    rig.step(&mut world, &mut events);
    assert_eq!(world.hand(Hand::Right).held, Some(0), "{events:?}");
    (world, rig)
}

/// The rig at tick `k` of a windmill: the held prop's axis turning in the plane across the
/// turret's line of fire (x-y) at a constant rate, so the point at `pivot` stays at [`CENTRE`]
/// and the far side moves at `mm_s` (the tip for [`Pivot::Centre`], the centre for
/// [`Pivot::Tip`]).
fn windmill(world: &World, rig: &Rig, pivot: Pivot, mm_s: i32, k: usize) -> Rig {
    #[allow(clippy::cast_precision_loss)]
    let theta = f64::from(mm_s) / arm(world) * (k as f64) * f64::from(TICK) / 1e6;
    windmill_at(world, rig, pivot, theta)
}

/// The arm a windmill turns the held prop's far side on, in mm: its half length (a ball, with
/// none, turns about its centre as if it had a 100 mm arm).
fn arm(world: &World) -> f64 {
    let kind = world.props()[0].kind;
    f64::from(world.tunables().props.shape(kind).half_length_mm.max(100))
}

/// [`windmill`] at the angle `theta` (radians) from +x.
fn windmill_at(world: &World, rig: &Rig, pivot: Pivot, theta: f64) -> Rig {
    let p = world.props()[0];
    let PropState::Held { grip, .. } = p.state else {
        panic!("not held: {p:?}")
    };
    let half = world.tunables().props.shape(p.kind).half_length_mm;
    let forward = dir(theta.cos(), theta.sin(), 0.0);
    let up = Vec3::new(0, 0, DIR_ONE);
    let frame = Frame::new(Vec3::ZERO, forward, up);
    let centre = match pivot {
        Pivot::Centre => CENTRE,
        Pivot::Tip => CENTRE - forward.scale(half.into(), DIR_ONE.into()),
    };
    let mut r = *rig;
    r.pos[RIGHT] = centre - frame.rotate(grip);
    r.hands[RIGHT].forward = forward;
    r.hands[RIGHT].up = up;
    r
}

/// Turns the held prop as [`windmill`] does for up to `ticks` ticks, until `stop` says so after
/// a tick. Returns every event and the last tick's.
fn run_mill(
    world: &mut World,
    rig: &Rig,
    pivot: Pivot,
    mm_s: i32,
    ticks: usize,
    stop: impl Fn(&World, &[Event]) -> bool,
) -> (Vec<Event>, Vec<Event>) {
    let mut events = World::new_event_buffer();
    let mut all = Vec::new();
    for k in 0..ticks {
        windmill(world, rig, pivot, mm_s, k).step(world, &mut events);
        all.extend_from_slice(&events);
        if stop(world, &events) {
            break;
        }
    }
    (all, events)
}

fn stops_a_bullet(e: &Event) -> bool {
    matches!(
        e,
        Event::BulletDeflected { .. } | Event::BulletBlocked { .. } | Event::PlayerHit { .. }
    )
}

/// Turns a held `kind` in the turret's line of fire until its first bullet arrives; returns the
/// world, every event and the arrival's.
fn first_arrival(kind: PropKind, pivot: Pivot, mm_s: i32) -> (World, Vec<Event>, Event) {
    let (mut world, rig) = grabbed(kind, real_time());
    let (all, _) = run_mill(&mut world, &rig, pivot, mm_s, 600, |_, ev| {
        ev.iter().any(stops_a_bullet)
    });
    let first = *all
        .iter()
        .find(|e| stops_a_bullet(e))
        .expect("a bullet arrived");
    (world, all, first)
}

#[test]
fn a_fast_bat_deflects_a_turret_bullet_back_and_destroys_the_turret() {
    // A wrist flick: the hand stays put, the bat's tip moves at 6 m/s.
    let (mut world, all, first) = first_arrival(PropKind::Bat, Pivot::Centre, 6_000);
    let Event::BulletDeflected {
        bullet,
        at,
        by_hand,
    } = first
    else {
        panic!("{all:?}")
    };
    assert_eq!(by_hand, Hand::Right);
    assert_eq!(hand_speed(&world), 0, "a still hand");
    assert!(
        world.hand(Hand::Right).swing_mm_s >= 5_000,
        "{}",
        world.hand(Hand::Right).swing_mm_s
    );
    // On the bat's near face: its radius (35) plus the bullet's (15) short of its axis.
    assert!(
        (at - (CENTRE - Vec3::new(0, 0, 50))).length() <= 2,
        "{at:?}"
    );
    // Reflected straight back (the bat lies across the line of fire), at its speed, the player's.
    let b = world.bullets()[bullet];
    assert!(b.alive);
    assert_eq!(b.owner, Team::Player);
    assert!(
        (b.velocity - Vec3::new(0, 0, -4_000)).length() <= 2,
        "{:?}",
        b.velocity
    );
    assert_eq!(count(&all, |e| matches!(e, Event::PlayerHit { .. })), 0);
    // It flies back and destroys the turret.
    let (later, _) = run_mill(&mut world, &holding(), Pivot::Centre, 6_000, 300, |w, _| {
        !w.foe_alive(Foe::Turret)
    });
    let shot = later
        .iter()
        .position(|e| matches!(e, Event::TargetShot { .. }))
        .expect("it hit the turret");
    assert!(
        matches!(later[shot], Event::TargetShot { bullet: b, target: Foe::Turret, .. } if b == bullet),
        "{later:?}"
    );
    assert_eq!(
        later[shot + 1],
        Event::TargetDestroyed {
            target: Foe::Turret
        }
    );
    assert_eq!(
        count(&later, |e| matches!(e, Event::BulletBlocked { .. })),
        0
    );
}

/// A rig whose right hand holds its grip (for going on with a windmill).
fn holding() -> Rig {
    let mut r = Rig::new();
    r.hands[RIGHT].grip = true;
    r
}

#[test]
fn a_slow_bat_blocks() {
    let (mut world, all, first) = first_arrival(PropKind::Bat, Pivot::Centre, 1_000);
    assert!(
        matches!(
            first,
            Event::BulletBlocked {
                hand: Hand::Right,
                prop: 0,
                ..
            }
        ),
        "{all:?}"
    );
    let swing = world.hand(Hand::Right).swing_mm_s;
    assert!((700..=1_300).contains(&swing), "{swing}");
    assert_eq!(
        count(&all, |e| matches!(e, Event::BulletDeflected { .. })),
        0
    );
    // The bullet is gone; the turret lives on.
    let (later, _) = run_mill(&mut world, &holding(), Pivot::Centre, 1_000, 200, |_, _| {
        false
    });
    assert!(world.foe_alive(Foe::Turret));
    assert_eq!(count(&later, |e| matches!(e, Event::TargetShot { .. })), 0);
}

#[test]
fn a_non_melee_prop_never_deflects_it_only_blocks() {
    for kind in [
        PropKind::Bottle,
        PropKind::Pistol,
        PropKind::Mug,
        PropKind::Smg,
    ] {
        let mm_s = 8_000;
        let (world, all, first) = first_arrival(kind, Pivot::Centre, mm_s);
        assert!(
            matches!(
                first,
                Event::BulletBlocked {
                    hand: Hand::Right,
                    prop: 0,
                    ..
                }
            ),
            "{kind:?}: {all:?}"
        );
        assert_eq!(
            count(&all, |e| matches!(e, Event::BulletDeflected { .. })),
            0
        );
        if world.tunables().props.shape(kind).half_length_mm > 0 {
            // Swung well past the deflection speed: the kind is what blocks.
            let swing = world.hand(Hand::Right).swing_mm_s;
            let min = world.tunables().props.deflect_min_speed_mm_s;
            assert!(2 * swing >= 3 * min, "{kind:?}: {swing}");
        }
    }
}

#[test]
fn a_swing_is_judged_by_the_tip_not_the_hand() {
    // The hand swings fast round the bat's tip, which stays in the line of fire: it blocks.
    let (world, all, first) = first_arrival(PropKind::Bat, Pivot::Tip, 6_000);
    assert!(
        matches!(
            first,
            Event::BulletBlocked {
                hand: Hand::Right,
                prop: 0,
                ..
            }
        ),
        "{all:?}"
    );
    assert!(
        hand_speed(&world) >= 5_000,
        "a fast hand: {}",
        hand_speed(&world)
    );
    assert!(
        world.hand(Hand::Right).swing_mm_s <= 100,
        "a still tip: {}",
        world.hand(Hand::Right).swing_mm_s
    );
    // Pure translation moves the tip with the hand: the swing reads the hand's speed.
    let (mut world, mut rig) = grabbed(PropKind::Bat, real_time());
    let mut events = World::new_event_buffer();
    for k in 0..8_i32 {
        rig.pos[RIGHT] = CENTRE + Vec3::new(0, 60, -k * 25);
        rig.step(&mut world, &mut events);
    }
    // 25 mm a tick is 3 m/s.
    let swing = world.hand(Hand::Right).swing_mm_s;
    assert!((swing - 3_000).abs() <= 30, "{swing}");
    assert!((hand_speed(&world) - swing).abs() <= 5);
}

#[test]
fn a_deflected_bullet_flies_on_in_the_same_step_without_tunnelling_or_hitting_the_bat_again() {
    // 1000 m/s: 8.3 m a tick. It reaches the bat and comes all the way back to the turret, 2 m
    // away, in the same tick.
    let mut t = real_time();
    t.turret_bullet_speed_mm_s = 1_000_000;
    let (mut world, rig) = grabbed(PropKind::Bat, t);
    let (all, last) = run_mill(&mut world, &rig, Pivot::Centre, 6_000, 600, |_, ev| {
        ev.iter().any(stops_a_bullet)
    });
    let d = last
        .iter()
        .position(|e| matches!(e, Event::BulletDeflected { .. }))
        .unwrap_or_else(|| panic!("{all:?}"));
    let Event::BulletDeflected { bullet, .. } = last[d] else {
        unreachable!()
    };
    let Event::TargetShot {
        bullet: b,
        target,
        at,
    } = last[d + 1]
    else {
        panic!("{last:?}")
    };
    assert_eq!((b, target), (bullet, Foe::Turret));
    // The turret's capsule (r 150) grown by the bullet's 15, from its top at z = -2500.
    assert!((at - Vec3::new(0, 1_600, -2_335)).length() <= 2, "{at:?}");
    assert_eq!(
        last[d + 2],
        Event::TargetDestroyed {
            target: Foe::Turret
        }
    );
    assert_eq!(count(&all, |e| matches!(e, Event::BulletBlocked { .. })), 0);
    assert_eq!(
        count(&all, |e| matches!(e, Event::BulletDeflected { .. })),
        1
    );
    let s = world.bullets()[bullet];
    assert!(!s.alive);
    assert_eq!(s.pos, at);
    // Deflecting is an action: the next tick gets a burst.
    assert!(world.carried_action);
}

#[test]
fn a_deflection_buys_a_burst_of_world_time() {
    // Slow time (the hand is still, so the swing doesn't speed it up): the tick after the
    // deflection runs longer in world time than the one before.
    let t = WorldTunables {
        turret_period_us: 50_000,
        turret_bullet_speed_mm_s: 400_000,
        ..WorldTunables::default()
    };
    let (mut world, rig) = grabbed(PropKind::Bat, t);
    let mut events = World::new_event_buffer();
    let mut before = None;
    for k in 0..20_000 {
        let r = windmill(&world, &rig, Pivot::Centre, 6_000, k);
        let t0 = world.now_us();
        r.step(&mut world, &mut events);
        let dt = world.now_us() - t0;
        if events
            .iter()
            .any(|e| matches!(e, Event::BulletDeflected { .. }))
        {
            before = Some(dt);
            break;
        }
    }
    let before = before.expect("a deflection");
    assert!(world.carried_action);
    let r = windmill(&world, &rig, Pivot::Centre, 6_000, 20_001);
    let t0 = world.now_us();
    r.step(&mut world, &mut events);
    let after = world.now_us() - t0;
    assert!(after > 2 * before, "{before} then {after}");
}

#[test]
fn the_deflection_velocity_reflects_about_the_contact_normal() {
    let t = WorldTunables::default().props;
    let bat = Shape::Capsule {
        a: Vec3::new(-400, 0, 0),
        b: Vec3::new(400, 0, 0),
        radius: 50,
    };
    // 45° onto the top of the bat: it leaves at 45° the other way, as fast.
    let v = Vec3::new(3_000, -3_000, 0);
    let out = deflect_velocity(v, Vec3::new(100, 50, 0), &bat, &t);
    assert!((out - Vec3::new(3_000, 3_000, 0)).length() <= 2, "{out:?}");
    // Onto the end cap, along the axis: straight back.
    let out = deflect_velocity(Vec3::new(-4_000, 0, 0), Vec3::new(450, 0, 0), &bat, &t);
    assert!((out - Vec3::new(4_000, 0, 0)).length() <= 2, "{out:?}");
    // Already inside, moving out of the surface at a slant (the bat swept onto it): off along
    // the normal, as fast.
    let out = deflect_velocity(Vec3::new(3_000, 4_000, 0), Vec3::new(0, 20, 0), &bat, &t);
    assert!((out - Vec3::new(0, 5_000, 0)).length() <= 2, "{out:?}");
    // On the axis itself: no normal, straight back.
    let out = deflect_velocity(Vec3::new(0, 0, 2_000), Vec3::new(10, 0, 0), &bat, &t);
    assert_eq!(out, Vec3::new(0, 0, -2_000));
    // Scaled by the tunable.
    let half = PropTunables {
        deflect_speed_permille: 500,
        ..t
    };
    let out = deflect_velocity(v, Vec3::new(100, 50, 0), &bat, &half);
    assert!((out - Vec3::new(1_500, 1_500, 0)).length() <= 2, "{out:?}");
}

/// A bat resting at `hand` + `offset`, grabbed by a right hand at `hand` whose forward is `up`
/// (0, 1, 0) and up (0, 0, 1) (pointing up), with the turret moved to `turret`.
fn chop_world(turret: Vec3) -> (World, Rig) {
    let hand = Vec3::new(0, 1_200, -100);
    let mut level = LevelDesc {
        props: vec![PropSpot {
            kind: PropKind::Bat,
            pos: hand + Vec3::new(0, 400, 0),
            axis: Vec3::new(0, 1, 0),
        }],
        ..LevelDesc::test_room()
    };
    level.turret = Some(turret);
    let mut world = World::new(level, WorldTunables::default());
    let mut rig = Rig::new();
    rig.pos[RIGHT] = hand;
    rig.hands[RIGHT].forward = Vec3::new(0, 1, 0);
    rig.hands[RIGHT].up = Vec3::new(0, 0, 1);
    rig.hands[RIGHT].grip = true;
    let mut events = World::new_event_buffer();
    for _ in 0..3 {
        rig.step(&mut world, &mut events);
    }
    assert_eq!(world.hand(Hand::Right).held, Some(0));
    (world, rig)
}

/// Chops the bat from pointing up to pointing forward (-z) by turning the wrist only, its tip
/// (780 mm from the hand) at `mm_s`, then holds it there. Returns every event.
fn chop(world: &mut World, rig: &Rig, mm_s: i32) -> Vec<Event> {
    let omega = f64::from(mm_s) / 780.0;
    let mut events = World::new_event_buffer();
    let mut all = Vec::new();
    for k in 0..400_i32 {
        let theta = (omega * f64::from(k) * f64::from(TICK) / 1e6).min(std::f64::consts::FRAC_PI_2);
        let mut r = *rig;
        r.hands[RIGHT].forward = dir(0.0, theta.cos(), -theta.sin());
        r.hands[RIGHT].up = dir(0.0, theta.sin(), theta.cos());
        r.step(world, &mut events);
        all.extend_from_slice(&events);
    }
    all
}

#[test]
fn a_bat_flicked_into_a_foe_kills_it_above_the_speed_only() {
    // The turret 600 mm in front of the hand: the bat's far half chops into its top. The hand
    // never moves, so only the tip's speed can count.
    let turret = Vec3::new(0, 1_400, -700);
    let (mut world, rig) = chop_world(turret);
    let all = chop(&mut world, &rig, 6_000);
    assert_eq!(hand_speed(&world), 0);
    assert!(
        matches!(
            all[..],
            [
                Event::TargetPunched {
                    hand: Hand::Right,
                    target: Foe::Turret,
                    ..
                },
                Event::TargetDestroyed {
                    target: Foe::Turret
                }
            ]
        ),
        "{all:?}"
    );
    // Slowly (1.5 m/s at the tip), it ends up lying through the turret and nothing happens.
    let (mut world, rig) = chop_world(turret);
    let all = chop(&mut world, &rig, 1_500);
    assert!(all.is_empty(), "{all:?}");
    assert!(world.foe_alive(Foe::Turret));
}

#[test]
fn a_bat_hits_with_its_whole_length_not_just_its_tip() {
    // The turret's top 400 mm in front of the hand and 100 mm below it: the chop brings the bat's
    // middle down onto it, while its tip passes 390 mm or more away.
    let (mut world, rig) = chop_world(Vec3::new(0, 1_100, -500));
    let all = chop(&mut world, &rig, 6_000);
    let Some(Event::TargetPunched { at, .. }) = all.first() else {
        panic!("{all:?}")
    };
    // Where the bat met it: well inside the bat's length, not at its tip.
    let from_hand = (*at - Vec3::new(0, 1_200, -100)).length();
    assert!((250..=600).contains(&from_hand), "{at:?}");
    assert!(!world.foe_alive(Foe::Turret));
}

#[test]
fn every_prop_kind_kills_when_thrown() {
    // Each kind thrown straight down onto the turret from above.
    let above = Vec3::new(0, 2_500, -2_500);
    for kind in PropKind::ALL {
        let level = LevelDesc {
            props: vec![PropSpot {
                kind,
                pos: above,
                axis: Vec3::new(1, 0, 0),
            }],
            ..LevelDesc::test_room()
        };
        let mut world = World::new(level, real_time());
        world.props[0].state = PropState::Thrown(Flight {
            origin: above,
            velocity: Vec3::new(0, -3_000, 0),
            age_us: 0,
            bounced: false,
        });
        let mut events = World::new_event_buffer();
        let mut all = Vec::new();
        for _ in 0..120 {
            Rig::new().step(&mut world, &mut events);
            all.extend_from_slice(&events);
        }
        assert_eq!(
            count(&all, |e| matches!(
                e,
                Event::TargetHitByProp {
                    prop: 0,
                    target: Foe::Turret,
                    ..
                }
            )),
            1,
            "{kind:?}: {all:?}"
        );
        assert!(!world.foe_alive(Foe::Turret), "{kind:?}");
    }
}

#[test]
fn a_thrown_bat_hits_an_enemy_with_its_length() {
    // A bat flying past an enemy's head, its centre 400 mm to the side: farther than the bat's
    // and the head's radii together (155), within its bounding radius plus the head's (535).
    let mut level = LevelDesc {
        start: None,
        enemies: vec![EnemySpawn {
            kind: EnemyKind::Fists,
            wave: 0,
            delay_us: 0,
            doorway: 0,
            path: vec![Vec3::new(0, 0, -2_000)],
        }],
        ..LevelDesc::arena()
    };
    level.props.clear();
    level.props.push(PropSpot {
        kind: PropKind::Bat,
        pos: Vec3::new(400, 1_650, -500),
        axis: Vec3::new(1, 0, 0),
    });
    let mut t = real_time();
    t.flow.first_wave_delay_us = 0;
    let mut world = World::new(level, t);
    let mut events = World::new_event_buffer();
    // Let it walk in.
    for _ in 0..200 {
        Rig::new().step(&mut world, &mut events);
    }
    assert!(world.enemies()[0].is_active());
    let head = match world.enemies()[0].shapes(&world.tunables().enemies)[0] {
        Shape::Sphere { center, .. } => center,
        Shape::Capsule { .. } => unreachable!(),
    };
    // Upright (whichever way it points, it spins: its bounding radius counts), 100 mm short.
    let from = head + Vec3::new(400, 0, 100);
    world.props[0].pos = from;
    world.props[0].axis = Vec3::new(0, DIR_ONE, 0);
    world.props[0].state = PropState::Thrown(Flight {
        origin: from,
        velocity: Vec3::new(0, 0, -20_000),
        age_us: 0,
        bounced: false,
    });
    Rig::new().step(&mut world, &mut events);
    assert!(
        events.iter().any(|e| matches!(
            e,
            Event::EnemyKilled(Kill {
                cause: KillCause::Thrown,
                ..
            })
        )),
        "{events:?}"
    );
}

/// A pistol enemy at its standoff 4 m out. Once it raises its arm, the player holds the bat
/// across its line of fire, the bat's middle on the line 400 mm in front of the eyes, and flicks
/// it round and round with a still hand. Runs until the level ends or `stop` says so after a
/// tick; returns the world and every event.
fn enemy_duel(t: WorldTunables, stop: impl Fn(&World, &[Event]) -> bool) -> (World, Vec<Event>) {
    let enemy = EnemySpawn {
        kind: EnemyKind::Pistol,
        wave: 0,
        delay_us: 0,
        doorway: 0,
        path: vec![Vec3::new(-2_500, 0, -4_300), Vec3::new(-1_000, 0, -4_000)],
    };
    let level = LevelDesc {
        enemies: vec![enemy],
        ..LevelDesc::arena()
    };
    let mut t = t;
    t.flow.first_wave_delay_us = 0;
    let mut world = World::new(level, t);
    let mut events = World::new_event_buffer();
    // Start the level, then take the bat from the table.
    let mut rig = Rig::new();
    rig.pos[RIGHT] = world.start_object().unwrap();
    rig.hands[RIGHT].grip = true;
    rig.step(&mut world, &mut events);
    assert_eq!(world.phase(), Phase::Playing);
    let bat = world
        .props()
        .iter()
        .position(|p| p.kind == PropKind::Bat)
        .unwrap();
    rig.hands[RIGHT].grip = false;
    rig.pos[RIGHT] = world.props()[bat].pos + Vec3::new(0, 60, 0);
    rig.step(&mut world, &mut events);
    rig.hands[RIGHT].grip = true;
    rig.step(&mut world, &mut events);
    assert_eq!(world.hand(Hand::Right).held, Some(bat));
    let PropState::Held { grip, .. } = world.props()[bat].state else {
        unreachable!()
    };
    let mut log = Vec::new();
    let mut line = None;
    let mut k = 0_usize;
    let et = world.tunables().enemies;
    for _ in 0..3_000 {
        let e = world.enemies()[0];
        if line.is_none() && matches!(e.state, EnemyState::Aiming { .. }) {
            let from = e.muzzle(&et);
            let d = EYES - from;
            let len = f64::from(d.length());
            let dn = [
                f64::from(d.x) / len,
                f64::from(d.y) / len,
                f64::from(d.z) / len,
            ];
            // Two directions across the line.
            let ux = [dn[2], 0.0, -dn[0]];
            let ul = (ux[0] * ux[0] + ux[2] * ux[2]).sqrt();
            let u = [ux[0] / ul, 0.0, ux[2] / ul];
            let w = [
                dn[1] * u[2] - dn[2] * u[1],
                dn[2] * u[0] - dn[0] * u[2],
                dn[0] * u[1] - dn[1] * u[0],
            ];
            let centre = EYES
                - Vec3::new(
                    round(dn[0] * 400.0),
                    round(dn[1] * 400.0),
                    round(dn[2] * 400.0),
                );
            line = Some((centre, u, w, dir(dn[0], dn[1], dn[2])));
        }
        if let Some((centre, u, w, up)) = line {
            // 6 m/s at the tip (380 mm from the centre).
            #[allow(clippy::cast_precision_loss)]
            let theta = 6_000.0 / 380.0 * (k as f64) * f64::from(TICK) / 1e6;
            k += 1;
            let (c, s) = (theta.cos(), theta.sin());
            let forward = dir(
                u[0] * c + w[0] * s,
                u[1] * c + w[1] * s,
                u[2] * c + w[2] * s,
            );
            let frame = Frame::new(Vec3::ZERO, forward, up);
            rig.pos[RIGHT] = centre - frame.rotate(grip);
            rig.hands[RIGHT].forward = forward;
            rig.hands[RIGHT].up = up;
        }
        rig.step(&mut world, &mut events);
        log.extend_from_slice(&events);
        if world.phase() != Phase::Playing || stop(&world, &events) {
            break;
        }
    }
    (world, log)
}

#[test]
fn a_fast_bat_deflects_an_enemy_bullet_back_and_kills_the_enemy_that_fired_it() {
    let (world, log) = enemy_duel(real_time(), |_, _| false);
    let deflected: Vec<usize> = log
        .iter()
        .filter_map(|e| match e {
            Event::BulletDeflected { bullet, .. } => Some(*bullet),
            _ => None,
        })
        .collect();
    assert!(!deflected.is_empty(), "{log:?}");
    let shot = log
        .iter()
        .find_map(|e| match e {
            Event::TargetShot {
                bullet,
                target: Foe::Enemy(0),
                ..
            } => Some(*bullet),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{log:?}"));
    assert_eq!(shot, deflected[0], "its own bullet came back");
    let killed = log.iter().find_map(|e| match e {
        Event::EnemyKilled(k) => Some(*k),
        _ => None,
    });
    assert_eq!(
        killed.map(|k| (k.enemy, k.cause)),
        Some((0, KillCause::Shot))
    );
    assert_eq!(count(&log, |e| matches!(e, Event::PlayerKilled { .. })), 0);
    assert_eq!(world.phase(), Phase::Won);
}

#[test]
fn steps_never_grow_the_event_buffer_when_every_bullet_is_deflected() {
    // The whole pool, fast enemy bullets just in front of a spinning bat: in one tick each is
    // deflected and flies back to the turret or the front wall. Two events a bullet.
    let mut t = real_time();
    t.turret_period_us = 100_000_000;
    let (mut world, rig) = grabbed(PropKind::Bat, t);
    let mut events = World::new_event_buffer();
    let capacity = events.capacity();
    for k in 0..10 {
        windmill(&world, &rig, Pivot::Centre, 6_000, k).step(&mut world, &mut events);
    }
    for i in 0..MAX_BULLETS {
        let z = -460 - i32::try_from(i % 64).unwrap() * 20;
        world
            .bullets
            .spawn(
                Vec3::new(0, 1_600, z),
                Vec3::new(0, 0, 1_000_000),
                Team::Enemy,
            )
            .unwrap();
    }
    let last = windmill(&world, &rig, Pivot::Centre, 6_000, 10);
    let ((), allocated) = allocations(|| last.step(&mut world, &mut events));
    assert_eq!(allocated, 0);
    assert_eq!(events.capacity(), capacity);
    assert!(events.len() <= MAX_EVENTS_PER_TICK);
    let deflected = count(&events, |e| matches!(e, Event::BulletDeflected { .. }));
    assert_eq!(deflected, MAX_BULLETS, "{events:?}");
    let ended = count(&events, |e| {
        matches!(e, Event::TargetShot { .. } | Event::BulletHitWall { .. })
    });
    assert_eq!(ended, MAX_BULLETS);
    // The deflections' share of the budget is needed: without it (and with no enemy about, the
    // enemies' share), this tick would not fit.
    let without = MAX_EVENTS_PER_TICK - DEFLECT_EVENTS - ACTIVE_ENEMY_CAPACITY * EVENTS_PER_ENEMY;
    assert!(events.len() > without, "{}", events.len());
}

/// A scripted session: the bat spun in the turret's line of fire at a speed that crosses the
/// deflection speed back and forth, the turret firing often.
fn scripted_mill(speed_step: i32) -> (World, Vec<Event>) {
    let mut t = real_time();
    t.turret_period_us = 150_000;
    let (mut world, rig) = grabbed(PropKind::Bat, t);
    let mut events = World::new_event_buffer();
    let mut all = Vec::new();
    let mut theta = 0.0;
    for k in 0..2_400_i32 {
        let mm_s = 1_000 + speed_step * (k % 400);
        theta += f64::from(mm_s) / arm(&world) * f64::from(TICK) / 1e6;
        windmill_at(&world, &rig, Pivot::Centre, theta).step(&mut world, &mut events);
        all.extend_from_slice(&events);
    }
    (world, all)
}

#[test]
fn the_same_swings_give_bit_identical_state() {
    let (a, ea) = scripted_mill(15);
    let (b, eb) = scripted_mill(15);
    let (c, _) = scripted_mill(14);
    assert!(count(&ea, |e| matches!(e, Event::BulletDeflected { .. })) > 0);
    assert!(count(&ea, |e| matches!(e, Event::BulletBlocked { .. })) > 0);
    assert_eq!(a.digest(), b.digest());
    assert_eq!(a, b);
    assert_eq!(ea, eb);
    assert_ne!(a.digest(), c.digest());
    // The digest covers the swing.
    let base = a.digest();
    let mut w = a.clone();
    w.hands[RIGHT].tip_tracker.push(1, Vec3::ZERO);
    assert_ne!(w.digest(), base, "the tip's track");
    let mut w = a.clone();
    w.hands[RIGHT].swing_mm_s += 1;
    assert_ne!(w.digest(), base, "the swing speed");
    let mut w = a.clone();
    w.hands[RIGHT].swept = None;
    assert_ne!(w.digest(), base, "the held prop's motion");
    let mut w = a;
    w.hands[RIGHT].prev_pose = None;
    assert_ne!(w.digest(), base, "the held prop's last pose");
}

#[test]
fn a_fresh_grab_starts_its_swing_from_rest() {
    // A bottle let go and, a tick later, a bat 500 mm away taken: the bat's swing doesn't read the
    // jump from the bottle's tip to its own.
    let level = LevelDesc {
        props: vec![
            PropSpot {
                kind: PropKind::Bottle,
                pos: CENTRE,
                axis: Vec3::new(1, 0, 0),
            },
            PropSpot {
                kind: PropKind::Bat,
                pos: CENTRE + Vec3::new(500, 0, 0),
                axis: Vec3::new(1, 0, 0),
            },
        ],
        ..LevelDesc::test_room()
    };
    let mut world = World::new(level, real_time());
    let mut rig = Rig::new();
    rig.pos[RIGHT] = CENTRE + Vec3::new(0, 60, 0);
    rig.hands[RIGHT].grip = true;
    let mut events = World::new_event_buffer();
    for _ in 0..5 {
        rig.step(&mut world, &mut events);
    }
    assert_eq!(world.hand(Hand::Right).held, Some(0));
    rig.hands[RIGHT].grip = false;
    rig.step(&mut world, &mut events);
    rig.pos[RIGHT] = CENTRE + Vec3::new(500, 60, 0);
    rig.hands[RIGHT].grip = true;
    for _ in 0..3 {
        rig.step(&mut world, &mut events);
        assert_eq!(world.hand(Hand::Right).held, Some(1));
        assert_eq!(world.hand(Hand::Right).swing_mm_s, 0);
    }
}

#[test]
fn an_enemy_round_deflected_in_the_tick_it_is_fired_lives_on() {
    // Enemy bullets fast enough to reach the bat in the part of a tick left after the shot, at
    // speeds that leave them on the way back at its end: still in the pool, then back home.
    let mut seen = 0;
    for speed in (400_000..3_000_000).step_by(100_000) {
        let mut t = real_time();
        t.enemies.bullet_speed_mm_s = speed;
        let same_tick = std::cell::Cell::new(None);
        let (world, log) = enemy_duel(t, |_, ev| {
            if let [Event::EnemyFired { .. }, Event::BulletDeflected { bullet, .. }] = ev {
                same_tick.set(Some(*bullet));
            }
            ev.iter().any(stops_a_bullet)
        });
        let Some(bullet) = same_tick.get() else {
            continue; // It arrived a tick later, or got home in the same one.
        };
        let b = world.bullets()[bullet];
        assert!(b.alive, "{speed}: {log:?}");
        assert_eq!(b.owner, Team::Player);
        assert_eq!(world.live_bullets(), 1);
        assert!(b.velocity.z < 0 && b.pos.z < -450, "{b:?}");
        seen += 1;
    }
    assert!(seen >= 3, "{seen}");
}

// ---- Swings at bullets: the bat moves far in a tick. ----

/// How a swing moves a held prop through the plane z = -400.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Swing {
    /// The hand stays at x = -400 and turns: the bat's middle, 400 mm out, crosses x = 0.
    Wrist,
    /// The whole prop moves along -z, lying along x with its centre at x = 0.
    Arm,
}

/// Ticks from the start of a swing to the plane z = -400.
const WIND_UP: i32 = 8;

/// The test room with one prop of `kind` in `hand`, posed for the start of `swing`, `phase` of a
/// tick early; and the poser: the rig `k` ticks into the swing at `mm_s` (the tip's speed).
struct Swinger {
    world: World,
    hand: usize,
    swing: Swing,
    mm_s: i32,
    phase: f64,
    grip: Vec3,
}

impl Swinger {
    fn new(kind: PropKind, hand: Hand, swing: Swing, mm_s: i32, phase: f64) -> Self {
        let mut s = Self {
            world: World::new(LevelDesc::test_room(), real_time()),
            hand: hand.index(),
            swing,
            mm_s,
            phase,
            grip: Vec3::ZERO,
        };
        if kind == PropKind::Bat {
            s.grip = Vec3::new(0, 0, 400);
        }
        let start = s.rig(0);
        let frame = Frame::new(
            start.pos[s.hand],
            start.hands[s.hand].forward,
            start.hands[s.hand].up,
        );
        let level = LevelDesc {
            props: vec![PropSpot {
                kind,
                pos: frame.to_world(s.grip),
                axis: frame.forward,
            }],
            ..LevelDesc::test_room()
        };
        s.world = World::new(level, real_time());
        let mut events = World::new_event_buffer();
        start.step(&mut s.world, &mut events);
        assert_eq!(s.world.hand(hand).held, Some(0));
        let PropState::Held { grip, .. } = s.world.props()[0].state else {
            unreachable!()
        };
        s.grip = grip; // A gun snaps to its own.
        for _ in 0..4 {
            s.rig(0).step(&mut s.world, &mut events);
        }
        s
    }

    fn rig(&self, k: i32) -> Rig {
        let u = f64::from(k - WIND_UP) + if k == 0 { 0.0 } else { self.phase };
        let step = f64::from(self.mm_s) * f64::from(TICK) / 1e6;
        let up = Vec3::new(0, DIR_ONE, 0);
        let mut r = Rig::new();
        let (pos, forward) = match self.swing {
            Swing::Wrist => {
                let theta = u * step / 780.0;
                (
                    Vec3::new(-400, 1_600, -400),
                    dir(theta.cos(), 0.0, -theta.sin()),
                )
            }
            Swing::Arm => {
                let forward = Vec3::new(DIR_ONE, 0, 0);
                let frame = Frame::new(Vec3::ZERO, forward, up);
                let centre = Vec3::new(0, 1_600, -400 - round(u * step));
                (centre - frame.rotate(self.grip), forward)
            }
        };
        r.pos[self.hand] = pos;
        r.hands[self.hand] = HandInput {
            eject: false,
            forward,
            up,
            fist: None,
            grip: true,
            trigger: false,
        };
        r
    }

    /// Swings through a bullet flying at `speed` along z towards the player, `off` mm above the
    /// prop's middle, that meets the plane with the prop. Returns every event and the bullet.
    fn strike(mut self, off: i32, speed: i32) -> (Vec<Event>, Bullet) {
        let mut events = World::new_event_buffer();
        let mut all = Vec::new();
        for k in 1..WIND_UP + 6 {
            if k == WIND_UP - 3 {
                let ahead = Vec3::new(0, 0, speed).travel(4 * i64::from(TICK));
                let at = Vec3::new(0, 1_600 + off, -430) - ahead;
                self.world
                    .bullets
                    .spawn(at, Vec3::new(0, 0, speed), Team::Enemy)
                    .unwrap();
            }
            self.rig(k).step(&mut self.world, &mut events);
            all.extend_from_slice(&events);
        }
        (all, self.world.bullets()[0])
    }
}

/// Every swing, 16 phases of a tick, bullets hanging and flying.
fn each_swing(mut f: impl FnMut(Swing, f64, i32)) {
    for swing in [Swing::Wrist, Swing::Arm] {
        for phase in 0..16 {
            for speed in [40, 4_000] {
                f(swing, f64::from(phase) / 16.0, speed);
            }
        }
    }
}

#[test]
fn a_face_on_swing_at_any_speed_sends_the_bullet_back() {
    for mm_s in [5_000, 10_000, 15_000, 20_000] {
        let (mut n, mut back) = (0, 0);
        each_swing(|swing, phase, speed| {
            let s = Swinger::new(PropKind::Bat, Hand::Right, swing, mm_s, phase);
            let (all, b) = s.strike(0, speed);
            n += 1;
            let once = count(&all, stops_a_bullet) == 1
                && count(&all, |e| matches!(e, Event::BulletDeflected { .. })) == 1;
            back += usize::from(once && b.owner == Team::Player && b.velocity.z < 0);
        });
        assert_eq!(back, n, "at {mm_s} mm/s");
    }
}

#[test]
fn an_off_centre_swing_never_misses_the_bullet() {
    for mm_s in [5_000, 10_000, 15_000, 20_000] {
        for off in [-40, 40] {
            let (mut n, mut met) = (0, 0);
            each_swing(|swing, phase, speed| {
                let s = Swinger::new(PropKind::Bat, Hand::Right, swing, mm_s, phase);
                let (all, _) = s.strike(off, speed);
                n += 1;
                met += count(&all, |e| matches!(e, Event::BulletDeflected { .. }));
            });
            assert_eq!(met, n, "at {mm_s} mm/s, {off} mm off");
        }
    }
}

#[test]
fn a_fast_blocking_prop_stops_a_hanging_bullet() {
    for kind in [PropKind::Bottle, PropKind::Mug, PropKind::Pistol] {
        for mm_s in [5_000, 10_000, 20_000] {
            for phase in 0..16 {
                let phase = f64::from(phase) / 16.0;
                let s = Swinger::new(kind, Hand::Right, Swing::Arm, mm_s, phase);
                let (all, b) = s.strike(0, 40);
                assert_eq!(
                    count(&all, |e| matches!(e, Event::BulletBlocked { .. })),
                    1,
                    "{kind:?} at {mm_s} mm/s, phase {phase}: {all:?}"
                );
                assert!(!b.alive);
            }
        }
    }
}

#[test]
fn either_hand_deflects_and_only_the_swinging_bat_does() {
    // Two bats: one swings through z = -400 in front of the face, the other is held still, either
    // well out of the way or across the line of fire in front of the swing.
    for hand in Hand::ALL {
        for guarded in [false, true] {
            let other = match hand {
                Hand::Left => Hand::Right,
                Hand::Right => Hand::Left,
            };
            let mut s = Swinger::new(PropKind::Bat, hand, Swing::Arm, 6_000, 0.0);
            let still = Vec3::new(0, if guarded { 1_600 } else { 900 }, -800);
            let bat_grip = s.world.tunables().props.bat_grip;
            let mut level = s.world.level().clone();
            level.props.push(PropSpot {
                kind: PropKind::Bat,
                pos: still,
                axis: Vec3::new(1, 0, 0),
            });
            s.world = World::new(level, real_time());
            let pose = |s: &Swinger, k: i32| {
                let mut r = s.rig(k);
                r.pos[other.index()] = still - Vec3::new(bat_grip.z, 0, 0);
                r.hands[other.index()] = HandInput {
                    forward: Vec3::new(1, 0, 0),
                    grip: true,
                    ..HandInput::default()
                };
                r
            };
            let mut events = World::new_event_buffer();
            for _ in 0..5 {
                pose(&s, 0).step(&mut s.world, &mut events);
            }
            assert_eq!(s.world.hand(hand).held, Some(0));
            assert_eq!(s.world.hand(other).held, Some(1));
            let mut all = Vec::new();
            for k in 1..WIND_UP + 6 {
                if k == WIND_UP - 3 {
                    // Guarded, it is just short of the still bat; else just short of the swing.
                    let z = if guarded { -880 } else { -580 };
                    s.world
                        .bullets
                        .spawn(Vec3::new(0, 1_600, z), Vec3::new(0, 0, 4_000), Team::Enemy)
                        .unwrap();
                }
                pose(&s, k).step(&mut s.world, &mut events);
                all.extend_from_slice(&events);
            }
            let stopped: Vec<Event> = all.iter().copied().filter(stops_a_bullet).collect();
            if guarded {
                assert!(
                    matches!(stopped[..], [Event::BulletBlocked { hand: h, prop: 1, .. }] if h == other),
                    "{hand:?}: {all:?}"
                );
            } else {
                assert!(
                    matches!(stopped[..], [Event::BulletDeflected { by_hand, .. }] if by_hand == hand),
                    "{hand:?}: {all:?}"
                );
            }
        }
    }
}

/// A sandbox with one brawler, walked in for 200 ticks, and a bat the right hand holds with its
/// centre `ahead` mm along +x (its axis) from the hand.
/// Returns the world and the rig.
fn beside_a_brawler(ahead: i32) -> (World, Rig) {
    let mut level = LevelDesc {
        start: None,
        enemies: vec![EnemySpawn {
            kind: EnemyKind::Fists,
            wave: 0,
            delay_us: 0,
            doorway: 0,
            path: vec![Vec3::new(0, 0, -2_000)],
        }],
        ..LevelDesc::arena()
    };
    let hand = Vec3::new(0, 2_000, 1_000);
    level.props = vec![PropSpot {
        kind: PropKind::Bat,
        pos: hand + Vec3::new(ahead, 0, 0),
        axis: Vec3::new(1, 0, 0),
    }];
    let mut t = WorldTunables::default(); // Slow time: it barely moves while we swing.
    t.flow.first_wave_delay_us = 0;
    t.props.bat_grip = Vec3::new(0, 0, ahead);
    let mut world = World::new(level, t);
    let mut rig = Rig::new();
    rig.pos[RIGHT] = hand;
    rig.hands[RIGHT].forward = Vec3::new(1, 0, 0);
    rig.hands[RIGHT].grip = true;
    let mut events = World::new_event_buffer();
    for _ in 0..200 {
        rig.step(&mut world, &mut events);
    }
    assert_eq!(world.hand(Hand::Right).held, Some(0));
    assert!(world.enemies()[0].is_active());
    (world, rig)
}

/// Where the brawler's chest is now (it walks on, slowly).
fn chest(world: &World) -> Vec3 {
    world.enemies()[0].pos + Vec3::new(0, 1_200, 0)
}

/// Takes the brawler's bat hand to `from` (off its chest), lets the swing settle, then in one tick
/// to `to`; nothing may be touched before that tick. Returns that tick's events.
fn strike_brawler(world: &mut World, rig: &mut Rig, from: Vec3, to: Vec3) -> Vec<Event> {
    let mut events = World::new_event_buffer();
    for _ in 0..20 {
        rig.pos[RIGHT] = chest(world) + from;
        rig.step(world, &mut events);
        assert!(world.foe_alive(Foe::Enemy(0)), "{events:?}");
    }
    rig.pos[RIGHT] = chest(world) + to;
    rig.step(world, &mut events);
    events
}

#[test]
fn a_fast_bat_cannot_tunnel_through_an_enemy() {
    // In one tick the bat goes from 400 mm in front of the brawler to 400 mm behind it, the hand
    // well to the side: it touches nothing at either end.
    let (mut world, mut rig) = beside_a_brawler(400);
    let (from, to) = (Vec3::new(-400, 0, 400), Vec3::new(-400, 0, -400));
    let events = strike_brawler(&mut world, &mut rig, from, to);
    assert!(
        matches!(
            events[0],
            Event::TargetPunched {
                target: Foe::Enemy(0),
                ..
            }
        ),
        "{events:?}"
    );
    assert!(!world.foe_alive(Foe::Enemy(0)));
}

#[test]
fn a_bats_butt_half_hits_too() {
    // Held by its tip, the butt 780 mm from the hand: only the butt end reaches the brawler, the
    // bat's middle stays 380 mm from its axis (215 mm would touch).
    let (mut world, mut rig) = beside_a_brawler(-400);
    let (from, to) = (Vec3::new(780, 0, 400), Vec3::new(780, 0, 0));
    let events = strike_brawler(&mut world, &mut rig, from, to);
    assert!(!world.foe_alive(Foe::Enemy(0)), "{events:?}");
}

#[test]
fn a_held_prop_does_not_kill_when_only_the_hand_is_fast() {
    // The bat's tip rests inside the turret's top; the hand swings over it at 6 m/s.
    let (mut world, rig) = grabbed(PropKind::Bat, real_time());
    let mut events = World::new_event_buffer();
    let at = |k: i32| f64::from(-150 + k).to_radians();
    for _ in 0..20 {
        windmill_at(&world, &rig, Pivot::Tip, at(0)).step(&mut world, &mut events);
    }
    world.level.turret = Some(CENTRE - Vec3::new(0, 40, 0));
    let mut fastest = 0;
    for k in 0..=16 {
        let r = windmill_at(&world, &rig, Pivot::Tip, at(0) + f64::from(k) * 0.13);
        r.step(&mut world, &mut events);
        assert!(events.is_empty(), "{k}: {events:?}");
        fastest = fastest.max(hand_speed(&world));
        assert!(world.hand(Hand::Right).swing_mm_s <= 100);
    }
    assert!(fastest >= 5_000, "{fastest}");
    assert!(world.foe_alive(Foe::Turret));
}

#[test]
fn a_prop_just_taken_has_not_moved_for_the_bullets() {
    // A bat let go, then taken again elsewhere: a bullet hanging between the two spots, which a
    // sweep from the old one would meet, is left alone (and then met by a real swing).
    let (mut world, mut rig) = grabbed(PropKind::Bat, real_time());
    let mut events = World::new_event_buffer();
    rig.hands[RIGHT].forward = Vec3::new(1, 0, 0);
    for _ in 0..3 {
        rig.step(&mut world, &mut events);
    }
    let hanging = CENTRE - Vec3::new(0, 0, 250);
    world
        .bullets
        .spawn(hanging, Vec3::new(0, 0, 1), Team::Enemy)
        .unwrap();
    rig.hands[RIGHT].grip = false;
    rig.step(&mut world, &mut events);
    assert!(world.hands[RIGHT].swept.is_none());
    world.props[0].state = PropState::Resting;
    world.props[0].pos = CENTRE - Vec3::new(0, 0, 500);
    rig.pos[RIGHT].z -= 500;
    rig.hands[RIGHT].grip = true;
    rig.step(&mut world, &mut events);
    assert_eq!(world.hand(Hand::Right).held, Some(0));
    assert_eq!(count(&events, stops_a_bullet), 0, "{events:?}");
    rig.pos[RIGHT].z += 500;
    rig.step(&mut world, &mut events);
    assert_eq!(count(&events, stops_a_bullet), 1, "{events:?}");
}

#[test]
fn a_round_fired_mid_tick_meets_the_bat_where_it_is() {
    // The bat crosses the turret's muzzle in the very tick it fires: the round, fired near the
    // tick's end, starts behind the bat and flies free. Only from the next tick on does the bat's
    // motion count for it.
    let mut t = real_time();
    t.props.punch_min_speed_mm_s = i32::MAX; // The bat mustn't kill the turret first.
    let (mut world, mut rig) = grabbed(PropKind::Bat, t);
    let mut events = World::new_event_buffer();
    rig.hands[RIGHT].forward = Vec3::new(1, 0, 0);
    let muzzle = world.level().turret.unwrap() + Vec3::new(0, 60, 0);
    rig.pos[RIGHT] = muzzle + Vec3::new(0, 0, 100);
    while world.next_shot_us > world.now_us() + i64::from(TICK) {
        rig.step(&mut world, &mut events);
    }
    rig.pos[RIGHT] = muzzle - Vec3::new(0, 0, 100);
    rig.step(&mut world, &mut events);
    let fired = events.iter().find_map(|e| match e {
        Event::TurretFired { bullet } => Some(*bullet),
        _ => None,
    });
    assert!(world.hands[RIGHT].swept.is_some());
    assert!(
        world.bullets()[fired.expect("it fired")].alive,
        "{events:?}"
    );
    assert_eq!(count(&events, stops_a_bullet), 0, "{events:?}");
}
