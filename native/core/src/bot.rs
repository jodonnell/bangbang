//! A scripted player: it reads the world each tick and produces that tick's input, so the same
//! deterministic core can be played through unattended (tests here; self-play soaks on the
//! headset later, where the bridge feeds [`Bot::input`] to the world instead of the controllers).
//!
//! It is superhuman on purpose: it aims exactly (leading walkers along their authored paths with
//! [`Enemy::predict`]), its hands jump to where they need to be, and it punches brawlers in the
//! head the moment they come within reach. What it plays like:
//!
//! - It stands still on the player's spot, eyes 1.6 m up, and waves its left hand to keep world
//!   time running near real speed (as a player moving would).
//! - It grabs the start object with the right hand, then the nearest gun with ammo on the table,
//!   and holds it at the table's near edge to shoot: gunmen first (the one about to fire first),
//!   each as soon as there is a clear line to it, one shot each (it waits for a shot to land
//!   before shooting at the same enemy again). Brawlers are left to the fists.
//! - An empty pistol is reloaded while there are magazines on the belt and no brawler is near; any
//!   other empty gun is dropped, and the next one taken.

use crate::clock::Poses;
use crate::enemy::{aim_frame, Enemy, EnemyKind, EnemyState, MAX_ENEMIES};
use crate::fixed::{Vec3, DIR_ONE, US_PER_S};
use crate::level::LevelDesc;
use crate::prop::{Hand, PropState};
use crate::reloader::Reloader;
use crate::shape::sweep_box;
use crate::world::{Event, HandInput, Phase, TickInput, World, WorldTunables};

/// The bot's real tick, in µs (120 Hz).
pub const BOT_TICK_US: u32 = 8_333;
/// Where the right hand holds a gun to shoot, relative to the player's spot: above the table's
/// near edge.
const AIM_HAND: Vec3 = Vec3::new(250, 1_300, -350);
/// A gun's muzzle sits this far above the hand (all three guns).
const MUZZLE_UP: i32 = 60;
/// How far (horizontally, from the eyes) the bot reaches to punch a brawler, and to take a gun.
const PUNCH_REACH_MM: i32 = 1_300;
const GUN_REACH_MM: i32 = 1_500;

/// The scripted player's memory between ticks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bot {
    tick: u64,
    spot: Vec3,
    right: Vec3,
    left: Vec3,
    right_hand: HandInput,
    /// Per enemy: the world time until which a shot is on its way to it.
    pending_until: [i64; MAX_ENEMIES],
    /// The enemy a burst in progress is aimed at.
    burst_target: Option<usize>,
    reloader: Option<Reloader>,
}

impl Bot {
    /// A bot for `level`, standing on its player spot.
    #[must_use]
    pub fn new(level: &LevelDesc) -> Self {
        Self::new_at(level.player_spot)
    }

    fn new_at(spot: Vec3) -> Self {
        Self {
            tick: 0,
            spot,
            right: spot + AIM_HAND,
            left: spot + Vec3::new(-300, 1_100, -300),
            right_hand: HandInput::default(),
            pending_until: [i64::MIN; MAX_ENEMIES],
            burst_target: None,
            reloader: None,
        }
    }

    fn eyes(&self) -> Vec3 {
        self.spot + Vec3::new(0, 1_600, 0)
    }

    /// This tick's input, from the world as it stands.
    ///
    /// Outside play (Start, Won, Dead) it forgets everything about the last run but whether its
    /// right grip is down, so each run after a restart gets the same inputs as a fresh world's
    /// first run: the world, restarted, is a fresh world, and the run is bit-identical.
    pub fn input(&mut self, world: &World) -> TickInput {
        if world.phase() != Phase::Playing {
            let grip = self.right_hand.grip;
            *self = Self {
                spot: self.spot,
                ..Self::new_at(self.spot)
            };
            self.right_hand.grip = grip;
        }
        self.tick += 1;
        self.right_hand.trigger = false;
        match world.phase() {
            Phase::Playing => self.play_right(world),
            _ => self.press_start(world),
        }
        let was = self.left;
        self.left = self.punch_or_wave(world);
        let eyes = self.eyes();
        let mut input = TickInput {
            tick_us: BOT_TICK_US,
            poses: Poses {
                eyes,
                neck: eyes + Vec3::new(0, -80, 90),
                left_hand: self.left,
                right_hand: self.right,
            },
            hands: [HandInput::default(), self.right_hand],
            action: false,
        };
        if let Some(mut reloader) = self.reloader {
            input.poses.left_hand = was;
            match reloader.drive(world, &mut input) {
                Some((_, at)) => {
                    self.left = at;
                    self.reloader = Some(reloader);
                }
                None => {
                    self.reloader = None;
                    input.poses.left_hand = self.left;
                }
            }
        }
        input
    }

    /// Presses the right grip on the start object (opening the hand for a tick first if its grip
    /// is still down from holding a gun: a press is a change).
    fn press_start(&mut self, world: &World) {
        let Some(start) = world.start_object() else {
            return;
        };
        self.right = start;
        self.right_hand.grip = !self.right_hand.grip;
    }

    fn play_right(&mut self, world: &World) {
        let held = world.hand(Hand::Right).held;
        match held {
            Some(p) => {
                let gun = world.props()[p].gun;
                if self.brawler(world).is_some() {
                    self.reloader = None;
                } else if !gun.chambered && gun.burst_left == 0 && self.reloader.is_none() {
                    self.reloader = Reloader::start(world);
                }
                if self.reloader.is_some() {
                    return;
                }
                if world.props()[p].kind.gun().is_none() || (!gun.chambered && gun.burst_left == 0)
                {
                    // Empty (or not a gun): let go, still, so it drops.
                    self.right_hand.grip = false;
                    self.burst_target = None;
                    return;
                }
                self.right = self.spot + AIM_HAND;
                self.shoot(world, p);
            }
            None => self.fetch_gun(world),
        }
    }

    /// Takes the nearest free gun with ammo within reach of the spot.
    fn fetch_gun(&mut self, world: &World) {
        let eyes = self.eyes();
        let gun = world
            .props()
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                p.kind.gun().is_some()
                    && p.state == PropState::Resting
                    && p.gun.shots_left > 0
                    && flat(p.pos - eyes) <= GUN_REACH_MM
            })
            .min_by_key(|(i, p)| ((p.pos - self.right).length(), *i))
            .map(|(i, p)| (i, p.pos));
        let Some((_, at)) = gun else {
            self.right_hand.grip = false;
            return;
        };
        if self.right == at && !self.right_hand.grip {
            self.right_hand.grip = true;
        } else {
            self.right = at;
            self.right_hand.grip = false;
        }
    }

    /// Aims the held gun `prop` at the best target and pulls when it is ready.
    fn shoot(&mut self, world: &World, prop: usize) {
        let now = world.now_us();
        let t = world.tunables();
        let p = &world.props()[prop];
        let Some(kind) = p.kind.gun() else { return };
        let speed = t.guns.stats(kind).bullet_speed_mm_s;
        let bursting = p.gun.burst_left > 0;
        let target = if bursting {
            self.burst_target
                .filter(|&i| world.enemies()[i].is_active())
                .and_then(|i| self.aim_point(world, i, speed).map(|a| (i, a.0, a.1)))
        } else {
            self.choose(world, speed)
        };
        let Some((enemy, aim, tof)) = target else {
            return;
        };
        let hand = self.right;
        let first = aim_frame(hand, aim);
        let muzzle = hand + first.up.scale(MUZZLE_UP.into(), DIR_ONE.into());
        let frame = aim_frame(muzzle, aim);
        self.right_hand.forward = frame.forward;
        self.right_hand.up = frame.up;
        let ready = p.gun.chambered && now >= p.gun.ready_at_us && !bursting;
        if ready && !world.hand(Hand::Right).trigger {
            self.right_hand.trigger = true;
            self.burst_target = Some(enemy);
            let burst = i64::from(t.guns.stats(kind).burst_interval_us)
                * i64::from(t.guns.stats(kind).burst);
            self.pending_until[enemy] = now + tof + burst + 30_000;
        }
    }

    /// The gunman to shoot next, where to aim and the bullet's time of flight: among those with
    /// a clear line and no shot already on its way, the one that fires soonest.
    fn choose(&self, world: &World, speed: i32) -> Option<(usize, Vec3, i64)> {
        let now = world.now_us();
        world
            .enemies()
            .iter()
            .enumerate()
            .filter(|(i, e)| {
                e.is_active() && e.kind != EnemyKind::Fists && self.pending_until[*i] < now
            })
            .filter_map(|(i, e)| {
                let (aim, tof) = self.aim_point(world, i, speed)?;
                let urgency = match e.state {
                    EnemyState::Aiming { fire_at_us } => fire_at_us,
                    EnemyState::Charging | EnemyState::WindingUp { .. } => now,
                    _ => now + 60 * US_PER_S + i64::from(flat(e.pos - self.eyes())),
                };
                Some((urgency, i, aim, tof))
            })
            .min_by_key(|c| (c.0, c.1))
            .map(|(_, i, aim, tof)| (i, aim, tof))
    }

    /// Where to aim at enemy `i` (its chest, or its head if the chest is covered), led for a
    /// bullet at `speed`, with the time of flight; `None` without a clear line.
    fn aim_point(&self, world: &World, i: usize, speed: i32) -> Option<(Vec3, i64)> {
        let t = &world.tunables().enemies;
        let e = &world.enemies()[i];
        let path = &world.level().enemies[i].path;
        let muzzle = self.right + Vec3::new(0, MUZZLE_UP, 0);
        let chest = (t.torso_bottom_mm + t.torso_top_mm) / 2;
        [chest, t.head_height_mm].into_iter().find_map(|height| {
            let mut at = e.pos + Vec3::new(0, height, 0);
            let mut tof = 0;
            for _ in 0..4 {
                tof = i64::from((at - muzzle).length()) * US_PER_S / i64::from(speed.max(1));
                at = e.predict(world.now_us() + tof, path) + Vec3::new(0, height, 0);
            }
            let clear = world
                .level()
                .boxes
                .iter()
                .all(|b| sweep_box(muzzle, at, b).is_none());
            clear.then_some((at, tof))
        })
    }

    /// A brawler within the left hand's reach.
    fn brawler<'a>(&self, world: &'a World) -> Option<&'a Enemy> {
        let eyes = self.eyes();
        world
            .enemies()
            .iter()
            .find(|e| e.is_active() && e.gun.is_none() && flat(e.pos - eyes) <= PUNCH_REACH_MM)
    }

    /// The left hand: into a brawler's head if one is within reach, else waving (3 m/s, ±150 mm)
    /// to keep world time running.
    fn punch_or_wave(&self, world: &World) -> Vec3 {
        let t = &world.tunables().enemies;
        if world.phase() == Phase::Playing {
            if let Some(e) = self.brawler(world) {
                return e.pos + Vec3::new(0, t.head_height_mm, 0);
            }
        }
        // A triangle wave: 25 mm a tick, 12 ticks each way.
        let phase = i32::try_from(self.tick % 24).unwrap_or(0);
        let x = if phase < 12 { phase } else { 24 - phase } * 25 - 150;
        self.spot + Vec3::new(-300 + x, 1_100, -300)
    }
}

/// The horizontal length of `v`.
fn flat(v: Vec3) -> i32 {
    Vec3::new(v.x, 0, v.z).length()
}

/// How a scripted run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunReport {
    /// Won, Dead, or (out of ticks) Start or Playing.
    pub phase: Phase,
    pub ticks: u32,
    pub kills: u32,
    /// Trigger pulls that fired.
    pub shots: u32,
    /// World µs at the end.
    pub world_us: i64,
    /// The world's digest at the end.
    pub digest: u64,
}

/// Plays `level` with the [`Bot`] from one world `runs` times over, restarting it (by grabbing
/// the start object, as a player would) after each win or death; at most `max_ticks` a run. One
/// report a run; a run's ticks count from the tick that (re)started the world, so a restarted
/// run's report equals a fresh world's.
#[must_use]
pub fn scripted_loop(
    level: LevelDesc,
    tunables: WorldTunables,
    runs: usize,
    max_ticks: u32,
) -> Vec<RunReport> {
    let mut world = World::new(level, tunables);
    let mut bot = Bot::new(world.level());
    let mut events = World::new_event_buffer();
    let mut reports = Vec::with_capacity(runs);
    let blank = RunReport {
        phase: Phase::Start,
        ticks: 0,
        kills: 0,
        shots: 0,
        world_us: 0,
        digest: 0,
    };
    let mut report = blank;
    let mut counting = true;
    let mut spare = max_ticks;
    while reports.len() < runs && spare > 0 {
        let input = bot.input(&world);
        world.step(&input, &mut events);
        if events.first() == Some(&Event::Restarted) {
            counting = true;
            report = blank;
        }
        if !counting {
            spare -= 1; // The ticks between a run's end and the restart.
            continue;
        }
        report.ticks += 1;
        for e in &events {
            match e {
                Event::EnemyKilled(_) => report.kills += 1,
                Event::GunFired { .. } => report.shots += 1,
                _ => {}
            }
        }
        let over = matches!(world.phase(), Phase::Won | Phase::Dead);
        if over || report.ticks >= max_ticks {
            report.phase = world.phase();
            report.world_us = world.now_us();
            report.digest = world.digest();
            reports.push(report);
            counting = false;
            spare = max_ticks;
            if !over {
                break;
            }
        }
    }
    reports
}

/// Plays `level` with the [`Bot`] from a fresh world until it is won or lost, or `max_ticks`
/// pass.
#[must_use]
pub fn scripted_run(level: LevelDesc, tunables: WorldTunables, max_ticks: u32) -> RunReport {
    let mut world = World::new(level, tunables);
    let mut bot = Bot::new(world.level());
    let mut events = World::new_event_buffer();
    let mut report = RunReport {
        phase: world.phase(),
        ticks: 0,
        kills: 0,
        shots: 0,
        world_us: 0,
        digest: 0,
    };
    for _ in 0..max_ticks {
        let input = bot.input(&world);
        world.step(&input, &mut events);
        report.ticks += 1;
        for e in &events {
            match e {
                Event::EnemyKilled(_) => report.kills += 1,
                Event::GunFired { .. } => report.shots += 1,
                _ => {}
            }
        }
        if matches!(world.phase(), Phase::Won | Phase::Dead) {
            break;
        }
    }
    report.phase = world.phase();
    report.world_us = world.now_us();
    report.digest = world.digest();
    report
}
