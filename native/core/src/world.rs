//! The world: world time, bullets, props and guns, the player's hands, the enemies and the
//! level's flow, stepped once per physics tick from the player's poses.
//!
//! [`World::step`] writes the tick's events into a buffer the caller owns and reuses, and nothing
//! in a step allocates (nor does [`World::restart`]): the 120 Hz no-dropped-frames rule.
//!
//! **The flow.** A level with a start object begins in [`Phase::Start`]: the room runs (the
//! player can pick things up) but no enemy comes. A grip press on the start object starts the
//! level ([`Phase::Playing`]); the first wave comes `first_wave_delay_us` of world time later,
//! and each next wave `wave_delay_us` after the last of the previous one dies. All dead is
//! [`Phase::Won`]; an enemy bullet or punch on the head or torso is [`Phase::Dead`]. Won and Dead
//! freeze the world (nothing advances); a grip press on the start object then restarts the whole
//! level (the default decision) and starts it again at once. A level without a start object (a
//! test sandbox) plays at once and can't be lost: hits on the player are reported, not lethal.
//!
//! A step runs in three phases:
//!
//! 1. **Real time, at the tick's starting world time.** The hands move to their new poses; grips
//!    grab and release (throws) or press the start object; held props follow their hands; the
//!    pistol is reloaded (`reload`);
//!    triggers fire or click; hands and held props punch. Anything that counts as an action (a
//!    shot, a throw, a punch) is noted.
//! 2. **The clock.** World time advances by `tick × scale`, with a burst for this tick's actions.
//! 3. **World time.** Bullets fly (against walls, the player, held props and foes; an enemy
//!    bullet that hits a held melee prop swung fast enough is deflected (bullets are swept
//!    against held props as seen from them, over their move this tick): reflected off it, made
//!    the player's, and flown on from there for the rest of the step); thrown and
//!    falling props fly, bounce, land, hit foes or are caught; the SMG fires the rest of its
//!    burst as it comes due (each round buys a burst on the next tick); the turret fixture fires;
//!    enemies of the current wave come in, walk, aim, fire and strike; then the wave and the level
//!    are checked for their end. Enemies move after the bullets, so a bullet in flight is swept
//!    against where its targets stood at the end of the last tick (a tick's walk, ~12 mm at full
//!    speed, a fraction of a head).
//!
//! Per-tick cost, beyond M1a's bullets (512 slots, each swept against the walls near it, found
//! through the level's grid (`broad`), and up to [`MAX_TARGETS`] targets, each first rejected by
//! its bounds, computed once a step for up to 16 targets, else a sweep): the props (at most [`MAX_PROPS`]) are scanned twice (grab
//! search for a pressing hand, flight for the flying ones); a flying prop sweeps against the walls, two hands
//! and the live foes (two shapes per enemy); punches sweep up to six probes per hand against them
//! (the fist, and the held prop's tip or, for a melee prop, five points along it). A deflected
//! bullet costs one more sweep. The
//! enemies (at most [`MAX_ACTIVE_ENEMIES`] alive, or the level's own cap) each do a few timer compares and one position
//! interpolation a tick, a re-plan (a direction, maybe a new leg) every `replan_us` of world time,
//! staggered, and a shot's spawn when they fire. The wave check walks the [`MAX_ENEMIES`] slots.

use std::hash::{Hash, Hasher};

use crate::broad::BoxGrid;
use crate::bullet::{
    Bullet, BulletHit, BulletPool, Mover, Redirect, Struck, Target, Team, MAX_BULLETS,
};
use crate::clock::{Poses, TimeTunables, WorldClock};
use crate::enemy::{
    aim_frame, Act, Enemy, EnemyState, EnemyTunables, ACTIVE_ENEMY_CAPACITY, MAX_ACTIVE_ENEMIES,
    MAX_ENEMIES, MAX_ENEMY_STEPS,
};
use crate::fixed::{div_round, saturate_i32, Frame, Motion, Vec3, DIR_ONE, US_PER_S};
use crate::level::{FlowTunables, LevelDesc};
use crate::prop::{
    bounce, nearest_in_reach, release_spin, Flight, Hand, Prop, PropKind, PropShape, PropState,
    PropTunables, Reach, MAX_PROPS,
};
use crate::reload::{Belt, ReloadTunables, BELT_SLOTS, MAGAZINE_GRIP};
use crate::shape::{sweep_box, sweep_sphere, Aabb, Shape, MAX_SWEEP_MM, SWEEP_ONE};
use crate::weapon::{
    muzzle, round_velocities, Gun, GunStats, Pull, WeaponTunables, MAX_BURST, MAX_PELLETS,
};

mod reloading;

/// How many points along a held melee prop punch, from its tip to its other end: 5 on the bat's
/// 760 mm axis is one every 190 mm, so a foe's head (r 120) or torso (r 180) can't slip between
/// two of them unless it only grazes the bat's side.
const SWING_POINTS: usize = 5;
/// The most turret shots one tick fires; a backlog past that (from a tiny period) is dropped.
pub const MAX_SHOTS_PER_TICK: usize = 8;
/// How many foes (things the player kills) there can be: the turret fixture and the enemies.
pub const MAX_FOES: usize = 1 + MAX_ENEMIES;
/// The most foes alive at once: the turret and the active enemies (at any level's cap).
const MAX_LIVE_FOES: usize = 1 + ACTIVE_ENEMY_CAPACITY;
/// The most targets bullets are swept against: the player's head and torso, a held prop per hand,
/// the turret, and each active enemy's head and torso (at any level's cap; only the live ones are
/// swept).
pub const MAX_TARGETS: usize = 2 + 2 + 1 + 2 * ACTIVE_ENEMY_CAPACITY;
/// The most events one hand's actions write in a tick: a grab or a release, a shot or a click, its
/// pistol's magazine dropped, one put in, a slide drawn,
/// one refusal per pellet, a punch per live foe, and the late rounds of a burst (each a shot plus,
/// per pellet, a hit or a refusal).
const EVENTS_PER_HAND: usize =
    1 + 1 + 3 + MAX_PELLETS + MAX_LIVE_FOES + (MAX_BURST - 1) * (1 + MAX_PELLETS);
/// The most events one enemy writes in a tick: its spawn, then per transition at most a shot and,
/// per pellet, a hit or a refusal (other transitions write one event or none).
const EVENTS_PER_ENEMY: usize = 1 + MAX_ENEMY_STEPS * (1 + MAX_PELLETS);
/// The flow's events in one tick: a restart, the start, a wave cleared and the win.
const FLOW_EVENTS: usize = 4;
/// A deflected bullet writes one event more than one that stops (the deflection, then the hit
/// that ends its turned flight), and only an enemy bullet can be deflected, once a tick: every
/// bullet in the pool, each turret shot and each enemy pellet fired in the tick.
const DEFLECT_EVENTS: usize =
    MAX_BULLETS + MAX_SHOTS_PER_TICK + ACTIVE_ENEMY_CAPACITY * MAX_ENEMY_STEPS * MAX_PELLETS;
/// The most events one step can write:
///
/// - every live bullet hitting something (bullets fired in phase 1 are among them),
/// - each turret shot fired and hitting, or refused,
/// - both hands' events,
/// - one event per prop (caught, bounced, landed or hitting a foe),
/// - each foe killed, once,
/// - each active enemy's events (spawns are capped by the active cap, at most
///   [`ACTIVE_ENEMY_CAPACITY`] in any level),
/// - the player's death, once, and the flow's events,
/// - one more per deflected bullet.
pub const MAX_EVENTS_PER_TICK: usize = MAX_BULLETS
    + 2 * MAX_SHOTS_PER_TICK
    + 2 * EVENTS_PER_HAND
    + MAX_PROPS
    + MAX_FOES
    + ACTIVE_ENEMY_CAPACITY * EVENTS_PER_ENEMY
    + 1
    + FLOW_EVENTS
    + DEFLECT_EVENTS;

/// The player's hittable body, hung from the eyes. Hands can't be hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PlayerBody {
    /// The head sphere's radius, around the eyes, in mm.
    pub head_radius_mm: i32,
    /// How far below the eyes the torso capsule's axis starts, in mm.
    pub torso_top_mm: i32,
    /// How far below the eyes the torso capsule's axis ends, in mm.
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
    /// The turret's body: a capsule this wide, from its muzzle down this far.
    pub turret_radius_mm: i32,
    pub turret_height_mm: i32,
    pub bullet_radius_mm: i32,
    /// World µs after which a bullet that hit nothing disappears.
    pub bullet_lifetime_us: u32,
    pub body: PlayerBody,
    pub props: PropTunables,
    pub guns: WeaponTunables,
    pub enemies: EnemyTunables,
    pub reload: ReloadTunables,
    pub flow: FlowTunables,
}

impl Default for WorldTunables {
    fn default() -> Self {
        Self {
            time: TimeTunables::default(),
            turret_period_us: 2_000_000,
            turret_bullet_speed_mm_s: 4_000,
            turret_radius_mm: 150,
            turret_height_mm: 500,
            bullet_radius_mm: 15,
            bullet_lifetime_us: 20_000_000,
            body: PlayerBody::default(),
            props: PropTunables::default(),
            guns: WeaponTunables::default(),
            enemies: EnemyTunables::default(),
            reload: ReloadTunables::default(),
            flow: FlowTunables::default(),
        }
    }
}

/// One hand's orientation and buttons this tick. Its position is in [`Poses`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HandInput {
    /// Where the hand points (a gun's barrel), any length; the bridge passes the controller's
    /// aim forward (Godot's -z), quantized. Rescaled to [`crate::fixed::DIR_ONE`].
    pub forward: Vec3,
    /// The hand's up, any length.
    pub up: Vec3,
    /// The line through the closed fist towards the thumb, and the way "up" across it, any length:
    /// what a held thing that isn't a gun lies along (the controller's grip pose, its handle).
    /// `None`: as the hand points.
    pub fist: Option<(Vec3, Vec3)>,
    pub grip: bool,
    pub trigger: bool,
    /// The button that drops a held pistol's magazine.
    pub eject: bool,
}

impl Default for HandInput {
    fn default() -> Self {
        let f = Frame::default();
        Self {
            forward: f.forward,
            up: f.up,
            fist: None,
            grip: false,
            trigger: false,
            eject: false,
        }
    }
}

/// One physics tick's input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TickInput {
    /// Real µs since the last tick (the display's predicted frame time).
    pub tick_us: u32,
    pub poses: Poses,
    /// Indexed by [`Hand::index`]: left, right.
    pub hands: [HandInput; 2],
    /// An extra action from outside the world (the world notices shots, throws and punches
    /// itself): buys a burst of world time.
    pub action: bool,
}

/// The part of the player a bullet or punch hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BodyPart {
    Head,
    Torso,
}

/// Where the level's flow is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Phase {
    /// Waiting for the player to grab the start object. The room runs; no enemy comes.
    #[default]
    Start,
    /// The waves are on.
    Playing,
    /// Every enemy is dead. Frozen until restarted.
    Won,
    /// The player was killed. Frozen until restarted.
    Dead,
}

/// Something the player can kill: the turret fixture or an enemy (by slot).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Foe {
    Turret,
    Enemy(usize),
}

impl Foe {
    #[must_use]
    pub fn index(self) -> usize {
        match self {
            Self::Turret => 0,
            Self::Enemy(i) => 1 + i,
        }
    }

    /// The foe with this [`Foe::index`].
    #[must_use]
    pub fn from_index(i: usize) -> Self {
        match i {
            0 => Self::Turret,
            i => Self::Enemy(i - 1),
        }
    }
}

/// What killed an enemy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KillCause {
    Shot,
    Thrown,
    Punched,
}

/// An enemy's death, with what the view needs to burst it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Kill {
    pub enemy: usize,
    pub cause: KillCause,
    /// Its feet and facing (length [`DIR_ONE`]) when it died.
    pub pos: Vec3,
    pub facing: Vec3,
    /// Where it was hit, and the hit's velocity (mm/s): the burst's push.
    pub at: Vec3,
    pub impulse: Vec3,
    /// The gun it dropped (now falling), if it had one.
    pub gun: Option<usize>,
}

/// What killed the player.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeathCause {
    Shot { bullet: usize, part: BodyPart },
    Struck { enemy: usize, part: BodyPart },
}

/// What a bullet target is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum TargetId {
    Body(BodyPart),
    /// The prop held in this hand.
    Held(Hand, usize),
    Foe(Foe),
}

/// Something that happened during a step, for the bridge to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Event {
    /// The turret fired the bullet in this slot.
    TurretFired { bullet: usize },
    /// A shot found every bullet slot in use; the bullet was dropped.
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
    /// A bullet stopped against the prop held in `hand`.
    BulletBlocked {
        bullet: usize,
        hand: Hand,
        prop: usize,
        at: Vec3,
    },
    /// A bullet hit the melee prop held in `by_hand` while it was swung fast enough: it was
    /// reflected off the prop at `at` and is now the player's, flying on in the same slot. An
    /// action: it buys a burst of world time on the next tick.
    BulletDeflected {
        bullet: usize,
        at: Vec3,
        by_hand: Hand,
    },
    /// A player bullet hit a foe.
    TargetShot {
        bullet: usize,
        target: Foe,
        at: Vec3,
    },
    /// A thrown prop hit a foe.
    TargetHitByProp { prop: usize, target: Foe, at: Vec3 },
    /// A hand, or the prop it holds, hit a foe fast enough.
    TargetPunched { hand: Hand, target: Foe, at: Vec3 },
    /// The turret was destroyed (shot, hit by a thrown prop or punched). Once.
    TargetDestroyed { target: Foe },
    /// A hand took a prop with a grip press.
    Grabbed { hand: Hand, prop: usize },
    /// A hand holding its grip caught a flying prop.
    Caught { hand: Hand, prop: usize },
    /// A hand let go fast enough to throw: the prop is lethal until it touches something.
    Threw { hand: Hand, prop: usize },
    /// A hand let go slowly: the prop falls.
    Dropped { hand: Hand, prop: usize },
    /// A held gun fired a round (all its pellets).
    GunFired { hand: Hand, prop: usize },
    /// A held gun's trigger was pulled with no ammo left.
    GunClicked { hand: Hand, prop: usize },
    /// The pistol in `hand` dropped its magazine, now a falling prop.
    MagazineDropped {
        hand: Hand,
        prop: usize,
        magazine: usize,
    },
    /// `hand` put a magazine into the pistol `prop` in the other hand.
    MagazineInserted {
        hand: Hand,
        prop: usize,
        magazine: usize,
    },
    /// `hand` took hold of the slide of the pistol in the other hand.
    SlideTaken { hand: Hand, prop: usize },
    /// `hand` drew that slide: a round is in the chamber.
    SlideDrawn { hand: Hand, prop: usize },
    /// A flying prop bounced off a level box.
    PropBounced { prop: usize, at: Vec3 },
    /// A flying prop came to rest.
    PropLanded { prop: usize, at: Vec3 },
    /// The start object was grabbed: the level is on.
    LevelStarted,
    /// The whole level was reset (from Won or Dead, by grabbing the start object).
    Restarted,
    /// An enemy came in at its doorway.
    EnemySpawned { enemy: usize },
    /// An enemy raised its arm: it fires at `fire_at_us` (world time). The telegraph.
    EnemyAiming { enemy: usize, fire_at_us: i64 },
    /// An enemy fired its gun (all its pellets).
    EnemyFired { enemy: usize, prop: usize },
    /// An enemy's gun ran dry: it dropped it, and charges.
    EnemyDisarmed { enemy: usize, prop: usize },
    /// A brawler started winding up a punch that lands at `strike_at_us`.
    EnemyWindup { enemy: usize, strike_at_us: i64 },
    /// A brawler's punch landed (on the player or on air).
    EnemyStruck { enemy: usize },
    /// An enemy died. Once per enemy.
    EnemyKilled(Kill),
    /// The player died: the world is frozen until restarted.
    PlayerKilled { cause: DeathCause },
    /// The last enemy of a wave died.
    WaveCleared { wave: u8 },
    /// The last enemy of the level died: the world is frozen until restarted.
    LevelWon,
}

/// One hand's state between ticks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct HandState {
    /// Where the hand is this tick, and how what it holds lies: as the hand points with a gun or
    /// nothing, along the fist with anything else ([`HandInput::fist`]).
    pub frame: Frame,
    /// The frame along the fist this tick.
    fist: Frame,
    /// Where it was last tick.
    prev_pos: Vec3,
    tracker: crate::prop::HandTracker,
    /// The buttons as of this tick.
    pub grip: bool,
    pub trigger: bool,
    eject: bool,
    /// The slide this hand has hold of: the pistol's prop, and where along the pistol the hand
    /// took it (mm).
    pub slide: Option<(usize, i32)>,
    /// This grip press has done what it was for (a magazine put in): it catches nothing more.
    spent: bool,
    /// The prop in this hand.
    pub held: Option<usize>,
    /// The held prop, its centre and its axis last tick, for swings with it.
    prev_pose: Option<(usize, Vec3, Vec3)>,
    /// How the held prop moved over this tick, for the bullets that flew meanwhile; none if it
    /// didn't, or was only just taken.
    swept: Option<Motion>,
    /// Recent positions of the held prop's tip in real time (restarted when the hand takes
    /// another prop), for its swing speed.
    tip_tracker: crate::prop::HandTracker,
    /// The held prop's tip speed this tick (mm/s, over `punch_window_us`; 0 with nothing held):
    /// what punches with the prop and deflections are judged by.
    pub swing_mm_s: i32,
}

impl HandState {
    /// Whether its magazine button is down.
    #[must_use]
    pub fn ejecting(&self) -> bool {
        self.eject
    }
}

/// Everything that lives in world time, and the hands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct World {
    tunables: WorldTunables,
    level: LevelDesc,
    /// The level's boxes in a grid, for the bullets (built once, from `level.boxes`).
    walls: BoxGrid,
    clock: WorldClock,
    bullets: BulletPool,
    /// World µs of the turret's next shot.
    next_shot_us: i64,
    /// Real µs since the start (the hands' velocity is measured in real time).
    real_us: i64,
    /// The player's eyes this tick.
    eyes: Vec3,
    props: Box<[Prop]>,
    /// How many of `props` are the level's (the rest are the enemies' guns).
    level_props: usize,
    hands: [HandState; 2],
    turret_alive: bool,
    /// Slot `i` is the level's enemy `i`; the first `enemy_count` are in use.
    enemies: [Enemy; MAX_ENEMIES],
    enemy_count: usize,
    phase: Phase,
    /// The current wave, and the world time its enemies' delays count from.
    wave: u8,
    wave_at_us: i64,
    /// What bullets can hit this tick: the first `target_count` entries.
    targets: [Target; MAX_TARGETS],
    target_ids: [TargetId; MAX_TARGETS],
    target_count: usize,
    /// An action from late in the last tick (an SMG round), for this tick's burst.
    carried_action: bool,
    /// Where the player's belt is, with the spare magazines.
    belt: Belt,
}

/// The most magazines on the belt, as the tunables count them.
#[allow(clippy::cast_possible_truncation)] // A few.
const MAX_BELT: u8 = BELT_SLOTS as u8;

/// A full gun of `kind` as an enemy has it.
fn enemy_gun(kind: PropKind, t: &WorldTunables) -> Gun {
    let stats = kind.gun().map(|g| *t.guns.stats(g));
    stats.map_or(Gun::default(), |stats| {
        let shots = match kind {
            PropKind::Pistol => t.enemies.pistol_shots,
            _ => stats.shots,
        };
        Gun::new(&GunStats { shots, ..stats })
    })
}

/// A placeholder bullet target, for unused slots.
const NO_TARGET: Target = Target {
    shape: Shape::Sphere {
        center: Vec3::ZERO,
        radius: 0,
    },
    team: Team::Player,
};

impl World {
    /// A world for `level`, in its starting state (see [`World::restart`]). It takes the level's
    /// first [`MAX_ENEMIES`] enemies, a gun prop for each armed one, and as many of the level's
    /// props as fit beside those in [`MAX_PROPS`]. The only allocations it ever makes.
    #[must_use]
    pub fn new(level: LevelDesc, tunables: WorldTunables) -> Self {
        let guns = tunables.guns.sanitized();
        let tunables = WorldTunables {
            turret_period_us: tunables.turret_period_us.max(1_000),
            guns,
            enemies: tunables.enemies.sanitized(&guns),
            ..tunables
        };
        let enemy_count = level.enemies.len().min(MAX_ENEMIES);
        let enemy_guns = level.enemies[..enemy_count]
            .iter()
            .filter(|e| e.kind.gun().is_some())
            .count();
        let level_props = level.props.len().min(MAX_PROPS - enemy_guns);
        // A magazine for each pistol and the belt's, as far as they fit.
        let level_pistols = level.props[..level_props]
            .iter()
            .filter(|p| p.kind == PropKind::Pistol)
            .count();
        let enemy_pistols = level.enemies[..enemy_count]
            .iter()
            .filter(|e| e.kind.gun() == Some(PropKind::Pistol))
            .count();
        let tunables = WorldTunables {
            reload: ReloadTunables {
                belt_magazines: tunables.reload.belt_magazines.min(MAX_BELT),
                ..tunables.reload
            },
            ..tunables
        };
        let magazines = level_pistols + enemy_pistols + usize::from(tunables.reload.belt_magazines);
        let magazines = magazines.min(MAX_PROPS - enemy_guns - level_props);
        let placeholder = Prop::resting(PropKind::Mug, Vec3::ZERO, Vec3::ZERO, Gun::default());
        let mut world = Self {
            clock: WorldClock::new(tunables.time),
            bullets: BulletPool::new(
                MAX_BULLETS,
                tunables.bullet_radius_mm,
                tunables.bullet_lifetime_us.into(),
            ),
            next_shot_us: 0,
            real_us: 0,
            eyes: Vec3::ZERO,
            props: vec![placeholder; level_props + enemy_guns + magazines].into_boxed_slice(),
            level_props,
            hands: [HandState::default(); 2],
            turret_alive: false,
            enemies: [Enemy::default(); MAX_ENEMIES],
            enemy_count,
            phase: Phase::Start,
            wave: 0,
            wave_at_us: 0,
            targets: [NO_TARGET; MAX_TARGETS],
            target_ids: [TargetId::Body(BodyPart::Head); MAX_TARGETS],
            target_count: 0,
            carried_action: false,
            belt: Belt::new(level.player_spot),
            tunables,
            walls: BoxGrid::new(&level.boxes),
            level,
        };
        world.restart();
        world
    }

    /// Resets the whole level to its starting state, in place and without allocating: the same
    /// state as a new world for the same level and tunables (`==` and [`World::digest`] agree).
    /// A level with a start object is back in [`Phase::Start`]; a sandbox plays at once.
    pub fn restart(&mut self) {
        let t = self.tunables;
        self.clock = WorldClock::new(t.time);
        self.bullets.clear();
        self.next_shot_us = t.turret_period_us.into();
        self.real_us = 0;
        self.eyes = Vec3::ZERO;
        let full = |kind: PropKind| {
            kind.gun()
                .map_or(Gun::default(), |g| Gun::new(t.guns.stats(g)))
        };
        for (p, spot) in self.props.iter_mut().zip(&self.level.props) {
            *p = Prop::resting(spot.kind, spot.pos, spot.axis, full(spot.kind));
        }
        // Each armed enemy's gun, after the level's props, in its hand.
        let mut next_gun = self.level_props;
        for i in 0..MAX_ENEMIES {
            let Some(spawn) = self.level.enemies.get(i).filter(|_| i < self.enemy_count) else {
                self.enemies[i] = Enemy::default();
                continue;
            };
            let doorway = self.level.doorway_of(spawn);
            let mut gun = None;
            if let Some(kind) = spawn.kind.gun() {
                let full = enemy_gun(kind, &t);
                let mut p = Prop::resting(kind, doorway, Vec3::new(0, 0, 1), full);
                p.state = PropState::Carried { enemy: i };
                self.props[next_gun] = p;
                gun = Some(next_gun);
                next_gun += 1;
            }
            self.enemies[i] = Enemy::waiting(spawn.kind, gun, doorway);
        }
        self.belt = Belt::new(self.level.player_spot);
        self.place_magazines(next_gun);
        self.hands = [HandState::default(); 2];
        self.turret_alive = self.level.turret.is_some();
        self.wave = 0;
        if self.level.start.is_some() {
            self.phase = Phase::Start;
            self.wave_at_us = i64::MAX;
        } else {
            self.phase = Phase::Playing;
            self.wave_at_us = t.flow.first_wave_delay_us.into();
        }
        self.targets = [NO_TARGET; MAX_TARGETS];
        self.target_ids = [TargetId::Body(BodyPart::Head); MAX_TARGETS];
        self.carried_action = false;
        self.rebuild_targets();
    }

    /// Puts the magazines, the props from `first` on, where they start: one in each pistol, then the
    /// spare ones, full, on the belt.
    fn place_magazines(&mut self, first: usize) {
        let mut next = first;
        for gun in 0..first {
            if next < self.props.len() && self.props[gun].kind == PropKind::Pistol {
                self.props[gun].gun.magazine = Some(next);
                self.props[next] = Prop {
                    state: PropState::Loaded { gun },
                    ..Prop::resting(
                        PropKind::Magazine,
                        self.props[gun].pos,
                        Vec3::new(0, 1, 0),
                        Gun::default(),
                    )
                };
                next += 1;
            }
        }
        let rounds = Gun {
            shots_left: self.tunables.guns.pistol.shots,
            ..Gun::default()
        };
        for (slot, p) in self.props[next..].iter_mut().enumerate() {
            let pos = self.belt.slot(slot);
            *p = Prop {
                state: PropState::Belted { slot },
                ..Prop::resting(PropKind::Magazine, pos, Vec3::new(0, 1, 0), rounds)
            };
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
        if matches!(self.phase, Phase::Won | Phase::Dead) {
            if !self.restart_pressed(input) {
                return;
            }
            self.restart();
            events.push(Event::Restarted);
        }
        self.real_us += i64::from(input.tick_us);
        let start = self.clock.now_us();
        self.eyes = input.poses.eyes;

        // Phase 1: real time.
        let mut action = input.action | std::mem::take(&mut self.carried_action);
        for hand in Hand::ALL {
            self.track_hand(hand, &input.poses, &input.hands[hand.index()]);
        }
        self.wear_belt(input.poses.neck, input.tick_us);
        // Held props first, so a release throws from where the hand is now.
        self.place_held_props();
        for hand in Hand::ALL {
            action |= self.grip(hand, input.hands[hand.index()].grip, start, events);
        }
        self.reload(&input.hands, events);
        for hand in Hand::ALL {
            action |= self.trigger(hand, input.hands[hand.index()].trigger, start, events);
        }
        for hand in Hand::ALL {
            action |= self.punch(hand, events);
        }

        // Phase 2: the clock.
        let tick = self.clock.tick(input.tick_us, &input.poses, action);
        let dt = i64::from(tick.world_dt_us);
        let now = self.clock.now_us();

        // Phase 3: world time.
        self.rebuild_targets();
        let mut hits = Hits::default();
        let deflect = self.deflectors();
        let (walls, targets) = (&self.walls, &self.targets[..self.target_count]);
        let (ids, t) = (&self.target_ids, &self.tunables.props);
        // Held props moved in real time over the tick the bullets now fly through.
        let mut movers = [None; 2];
        for (target, id) in ids[..targets.len()].iter().enumerate() {
            if let TargetId::Held(hand, prop) = *id {
                let ball = t.shape(self.props[prop].kind).bounding_radius();
                movers[hand.index()] = self.hands[hand.index()].swept.map(|motion| Mover {
                    target,
                    motion,
                    ball,
                });
            }
        }
        self.bullets
            .step_grid_turning(dt, walls, targets, &movers, |hit| {
                let (event, turn) = bullet_event(hit, targets, ids, deflect, t, &mut hits);
                events.push(event);
                turn
            });
        self.apply_hits(&hits, events);
        self.fly_props(dt, events);
        for hand in Hand::ALL {
            self.fire_due_rounds(hand, now, events);
        }
        self.fire_turret(now, events);
        self.run_enemies(start, now, events);
        self.run_flow(now, events);
    }

    /// World µs since the start.
    #[must_use]
    pub fn now_us(&self) -> i64 {
        self.clock.now_us()
    }

    /// The player's eyes as of the last step (what enemies aim at), in mm.
    #[must_use]
    pub fn eyes(&self) -> Vec3 {
        self.eyes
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

    /// Every prop, by index (the index events use): the level's, then the enemies' guns.
    #[must_use]
    pub fn props(&self) -> &[Prop] {
        &self.props
    }

    /// The player's belt.
    #[must_use]
    pub fn belt(&self) -> &Belt {
        &self.belt
    }

    #[must_use]
    pub fn hand(&self, hand: Hand) -> &HandState {
        &self.hands[hand.index()]
    }

    /// The enemies, by slot (slot `i` is the level's enemy `i`).
    #[must_use]
    pub fn enemies(&self) -> &[Enemy] {
        &self.enemies[..self.enemy_count]
    }

    /// Whether a foe is alive and in the level (an enemy not yet come in is not).
    #[must_use]
    pub fn foe_alive(&self, foe: Foe) -> bool {
        match foe {
            Foe::Turret => self.turret_alive,
            Foe::Enemy(i) => i < self.enemy_count && self.enemies[i].is_active(),
        }
    }

    #[must_use]
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The current wave, and the world time its enemies' delays count from.
    #[must_use]
    pub fn wave(&self) -> (u8, i64) {
        (self.wave, self.wave_at_us)
    }

    /// How many enemies may be alive at once: the level's own cap (`LevelDesc::max_active`,
    /// clamped to 1..=[`ACTIVE_ENEMY_CAPACITY`]) or [`MAX_ACTIVE_ENEMIES`].
    #[must_use]
    pub fn active_cap(&self) -> usize {
        self.level
            .max_active
            .map_or(MAX_ACTIVE_ENEMIES, |n| n.clamp(1, ACTIVE_ENEMY_CAPACITY))
    }

    /// The start object's centre while it can be grabbed (in every phase but Playing).
    #[must_use]
    pub fn start_object(&self) -> Option<Vec3> {
        self.level.start.filter(|_| self.phase != Phase::Playing)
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
        self.real_us.hash(&mut h);
        self.eyes.hash(&mut h);
        self.props.hash(&mut h);
        self.hands.hash(&mut h);
        self.turret_alive.hash(&mut h);
        self.enemies.hash(&mut h);
        self.phase.hash(&mut h);
        self.wave.hash(&mut h);
        self.wave_at_us.hash(&mut h);
        self.targets[..self.target_count].hash(&mut h);
        self.target_ids[..self.target_count].hash(&mut h);
        self.carried_action.hash(&mut h);
        self.belt.hash(&mut h);
        h.finish()
    }

    /// **Stress only** (`game_core::stress`, the renderer A/B's soak): fires a bullet from
    /// `from` at `velocity` (mm/s) for `team`, outside any gun's rules. It flies from the next step
    /// on. Returns its slot, or `None` with every slot in use. Writes no event.
    pub fn stress_fire(&mut self, from: Vec3, velocity: Vec3, team: Team) -> Option<usize> {
        self.bullets.spawn(from, velocity, team).ok()
    }

    /// **Stress only**: kills enemy `i` as a shot to the head would (pushed away from the player
    /// at 10 m/s): one `EnemyKilled` event, its gun tossed. Returns whether it was alive.
    pub fn stress_kill(&mut self, i: usize, events: &mut Vec<Event>) -> bool {
        if !self.foe_alive(Foe::Enemy(i)) {
            return false;
        }
        let e = &self.enemies[i];
        let at = e.pos + Vec3::new(0, self.tunables.enemies.head_height_mm, 0);
        let away = Vec3::new(e.pos.x - self.eyes.x, 0, e.pos.z - self.eyes.z);
        let impulse = match away.with_length(10_000) {
            Vec3::ZERO => Vec3::new(0, 0, -10_000),
            v => v,
        };
        self.kill(Foe::Enemy(i), KillCause::Shot, at, impulse, events);
        true
    }

    /// **Stress only**: brings dead (or waiting) enemy `i` back in at its doorway now, its gun
    /// back in its hand with full ammo (taken from wherever it lies, or from a hand), walking its
    /// path again: `EnemySpawned`. Within the level's active cap and while Playing only. Returns
    /// whether it came back.
    pub fn stress_respawn(&mut self, i: usize, events: &mut Vec<Event>) -> bool {
        let active = self.enemies().iter().filter(|e| e.is_active()).count();
        if i >= self.enemy_count
            || self.enemies[i].is_active()
            || self.phase != Phase::Playing
            || active >= self.active_cap()
        {
            return false;
        }
        let spawn = &self.level.enemies[i];
        let doorway = self.level.doorway_of(spawn);
        let gun = self.enemy_gun_slot(i);
        if let Some(g) = gun {
            let kind = self.props[g].kind;
            let full = Gun {
                magazine: self.props[g].gun.magazine,
                ..enemy_gun(kind, &self.tunables)
            };
            for hand in &mut self.hands {
                if hand.held == Some(g) {
                    hand.held = None;
                    hand.prev_pose = None;
                    hand.swept = None;
                }
            }
            let mut p = Prop::resting(kind, doorway, Vec3::new(0, 0, 1), full);
            p.state = PropState::Carried { enemy: i };
            self.props[g] = p;
        }
        let now = self.clock.now_us();
        let spawn = &self.level.enemies[i];
        self.enemies[i] = Enemy::waiting(spawn.kind, gun, doorway);
        self.enemies[i].spawn(now, &spawn.path, i, &self.tunables.enemies);
        events.push(Event::EnemySpawned { enemy: i });
        self.rebuild_targets();
        true
    }

    /// The prop slot of enemy `i`'s own gun (as [`World::restart`] hands them out), if it is armed.
    fn enemy_gun_slot(&self, i: usize) -> Option<usize> {
        self.level.enemies.get(i)?.kind.gun()?;
        let before = self.level.enemies[..i]
            .iter()
            .filter(|e| e.kind.gun().is_some())
            .count();
        Some(self.level_props + before)
    }

    /// In Won or Dead: notes the grip buttons and says whether a hand just pressed its grip on
    /// the start object.
    fn restart_pressed(&mut self, input: &TickInput) -> bool {
        let mut pressed = false;
        for hand in Hand::ALL {
            let down = input.hands[hand.index()].grip;
            let was = std::mem::replace(&mut self.hands[hand.index()].grip, down);
            let pos = match hand {
                Hand::Left => input.poses.left_hand,
                Hand::Right => input.poses.right_hand,
            };
            pressed |= !was && down && self.start_in_reach(pos);
        }
        pressed
    }

    /// Whether a hand at `pos` can grab the start object.
    fn start_in_reach(&self, pos: Vec3) -> bool {
        let Some(start) = self.start_object() else {
            return false;
        };
        let reach = self.tunables.flow.start_radius_mm + self.tunables.props.reach_mm;
        (pos - start).length() <= reach
    }

    /// The start object was grabbed at world time `now_us`: the level is on.
    fn begin(&mut self, now_us: i64, events: &mut Vec<Event>) {
        self.phase = Phase::Playing;
        self.wave = 0;
        self.wave_at_us = now_us + i64::from(self.tunables.flow.first_wave_delay_us);
        events.push(Event::LevelStarted);
    }

    /// Moves a hand to this tick's pose and records it for its velocity.
    fn track_hand(&mut self, hand: Hand, poses: &Poses, input: &HandInput) {
        let pos = match hand {
            Hand::Left => poses.left_hand,
            Hand::Right => poses.right_hand,
        };
        let real_us = self.real_us;
        let hs = &mut self.hands[hand.index()];
        hs.prev_pos = hs.frame.pos;
        let (along, up) = input.fist.unwrap_or((input.forward, input.up));
        hs.fist = Frame::new(pos, along, up);
        let by_fist = hs
            .held
            .is_some_and(|prop| self.props[prop].kind.gun().is_none());
        hs.frame = if by_fist {
            hs.fist
        } else {
            Frame::new(pos, input.forward, input.up)
        };
        hs.tracker.push(real_us, pos);
    }

    /// Grabs on a grip press (or starts the level, on the start object), releases on a grip
    /// release. Returns whether that was an action (a throw).
    fn grip(&mut self, hand: Hand, down: bool, now_us: i64, events: &mut Vec<Event>) -> bool {
        let hs = &mut self.hands[hand.index()];
        let was = std::mem::replace(&mut hs.grip, down);
        if !down {
            hs.slide = None;
            hs.spent = false;
        }
        match (was, down, hs.held) {
            (false, true, None) => {
                let pos = hs.frame.pos;
                if self.phase == Phase::Start && self.start_in_reach(pos) {
                    self.begin(now_us, events);
                    return false;
                }
                if self.take_slide(hand, events) {
                    return false;
                }
                let reach = Reach {
                    pos,
                    reach_mm: self.tunables.props.reach_mm,
                };
                if let Some(prop) = nearest_in_reach(&self.props, reach, &self.tunables.props) {
                    self.hold(hand, prop);
                    events.push(Event::Grabbed { hand, prop });
                }
                false
            }
            (true, false, Some(prop)) => self.release(hand, prop, events),
            _ => false,
        }
    }

    /// Puts `prop` in `hand`: a gun at its grip, a bat by its handle, anything else by its centre,
    /// wherever along it the hand took it.
    fn hold(&mut self, hand: Hand, prop: usize) {
        let hs = &mut self.hands[hand.index()];
        hs.held = Some(prop);
        let p = &mut self.props[prop];
        if p.kind.gun().is_none() {
            // From this tick on, so it doesn't swing round in the hand on the next.
            hs.frame = hs.fist;
        }
        let frame = hs.frame;
        let grip = match p.kind.gun() {
            Some(g) => self.tunables.guns.stats(g).grip,
            None if p.kind.is_melee() => self.tunables.props.bat_grip,
            None if p.kind == PropKind::Magazine => MAGAZINE_GRIP,
            None => Vec3::ZERO,
        };
        p.state = PropState::Held { hand, grip };
        p.pos = frame.to_world(grip);
        p.axis = frame.forward;
        p.spin_mdeg_s = 0;
    }

    /// Lets go of `prop`: a throw if the hand was fast enough just before, at its peak velocity
    /// (averaged over a window) with a boost; otherwise a drop at the velocity it has now. Returns
    /// whether it was a throw.
    fn release(&mut self, hand: Hand, prop: usize, events: &mut Vec<Event>) -> bool {
        let t = &self.tunables.props;
        let hs = &mut self.hands[hand.index()];
        hs.held = None;
        let peak = hs
            .tracker
            .peak_velocity(t.throw_window_us, t.throw_lookback_us);
        let thrown = peak.length() >= t.throw_min_speed_mm_s;
        if !thrown && self.props[prop].kind == PropKind::Magazine {
            if let Some(slot) = self.empty_slot_at(self.props[prop].pos) {
                self.props[prop].state = PropState::Belted { slot };
                events.push(Event::Dropped { hand, prop });
                return false;
            }
        }
        let hs = &mut self.hands[hand.index()];
        let mut velocity = if thrown {
            let up = Vec3::new(0, peak.y.max(0), 0);
            (peak - up).scale(t.throw_boost_permille.into(), 1_000)
                + up.scale(t.throw_boost_up_permille.into(), 1_000)
        } else {
            hs.tracker.velocity(t.throw_window_us)
        };
        if velocity.length() > t.throw_max_speed_mm_s {
            velocity = velocity.with_length(t.throw_max_speed_mm_s);
        }
        let frame = hs.frame;
        let radius = t.shape(self.props[prop].kind).radius_mm;
        // Hands pass through tables and floors: a prop let go inside one starts from outside it.
        let origin = push_out(&self.level.boxes, self.props[prop].pos, radius);
        let p = &mut self.props[prop];
        p.pos = origin;
        let flight = Flight {
            origin,
            velocity,
            age_us: 0,
            bounced: false,
        };
        p.state = if thrown {
            PropState::Thrown(flight)
        } else {
            PropState::Falling(flight)
        };
        (p.spin_axis, p.spin_mdeg_s) = release_spin(velocity, &frame, t);
        p.gun.stop_burst();
        events.push(if thrown {
            Event::Threw { hand, prop }
        } else {
            Event::Dropped { hand, prop }
        });
        thrown
    }

    /// Moves every held prop to its hand.
    fn place_held_props(&mut self) {
        for hs in &self.hands {
            let Some(prop) = hs.held else { continue };
            let p = &mut self.props[prop];
            if let PropState::Held { grip, .. } = p.state {
                p.pos = hs.frame.to_world(grip);
                p.axis = hs.frame.forward;
            }
        }
    }

    /// A trigger press with a gun in hand fires (if it's ready) or clicks (if it's empty). Returns
    /// whether it fired.
    fn trigger(&mut self, hand: Hand, down: bool, now_us: i64, events: &mut Vec<Event>) -> bool {
        let hs = &mut self.hands[hand.index()];
        let was = std::mem::replace(&mut hs.trigger, down);
        let Some(prop) = hs.held else { return false };
        let Some(kind) = self.props[prop].kind.gun() else {
            return false;
        };
        if was || !down {
            return false;
        }
        let stats = *self.tunables.guns.stats(kind);
        match self.props[prop].gun.pull(&stats, now_us) {
            Pull::Fired => {
                self.fire_round(hand, prop, &stats, 0, events);
                true
            }
            Pull::Click => {
                events.push(Event::GunClicked { hand, prop });
                false
            }
            Pull::Cooling => false,
        }
    }

    /// Fires one round of the gun in `hand` from its muzzle. A round fired `late_us` before now
    /// (a burst round that came due mid-tick) has already flown for that long.
    fn fire_round(
        &mut self,
        hand: Hand,
        prop: usize,
        stats: &GunStats,
        late_us: i64,
        events: &mut Vec<Event>,
    ) {
        let frame = self.hands[hand.index()].frame;
        let from = muzzle(stats, &frame);
        let mut velocities = [Vec3::ZERO; MAX_PELLETS];
        let n = round_velocities(stats, &frame, &mut velocities);
        events.push(Event::GunFired { hand, prop });
        self.spawn_round(from, &velocities[..n], Team::Player, late_us, events);
    }

    /// Spawns one round's bullets from `from`, flown for `late_us` already; reports each one's hit
    /// or refusal, and applies the hits.
    fn spawn_round(
        &mut self,
        from: Vec3,
        velocities: &[Vec3],
        team: Team,
        late_us: i64,
        events: &mut Vec<Event>,
    ) {
        let mut hits = Hits::default();
        let deflect = self.deflectors();
        let (walls, targets) = (&self.walls, &self.targets[..self.target_count]);
        let (ids, t) = (&self.target_ids, &self.tunables.props);
        for v in velocities {
            match self.bullets.spawn(from, *v, team) {
                Ok(slot) => {
                    self.bullets
                        .advance_grid_turning(slot, late_us, walls, targets, |hit| {
                            let (event, turn) =
                                bullet_event(hit, targets, ids, deflect, t, &mut hits);
                            events.push(event);
                            turn
                        });
                }
                Err(_) => events.push(Event::BulletRefused),
            }
        }
        self.apply_hits(&hits, events);
    }

    /// Fires the rounds of an SMG burst that came due by `now_us`.
    fn fire_due_rounds(&mut self, hand: Hand, now_us: i64, events: &mut Vec<Event>) {
        let Some(prop) = self.hands[hand.index()].held else {
            return;
        };
        let Some(kind) = self.props[prop].kind.gun() else {
            return;
        };
        let stats = *self.tunables.guns.stats(kind);
        while let Some(at) = self.props[prop].gun.due_round(&stats, now_us) {
            self.fire_round(hand, prop, &stats, now_us - at, events);
            self.carried_action = true;
        }
    }

    /// Measures the swing of what `hand` holds: its tip's speed over the punch window, restarted
    /// whenever the hand takes another prop (0 with nothing held).
    fn track_swing(&mut self, hand: Hand) {
        let t = self.tunables.props;
        let real_us = self.real_us;
        let held = self.hands[hand.index()].held;
        let tip = held.map(|p| self.props[p].tip(&t));
        let hs = &mut self.hands[hand.index()];
        if held != hs.prev_pose.map(|(p, ..)| p) {
            hs.tip_tracker = crate::prop::HandTracker::default();
        }
        if let Some(tip) = tip {
            hs.tip_tracker.push(real_us, tip);
        }
        hs.swing_mm_s = hs.tip_tracker.velocity(t.punch_window_us).length();
    }

    /// A hand moving at least the punch speed whose fist touched a live foe since last tick, or a
    /// held prop whose tip moves that fast and touched one, kills it. A melee prop hits with its
    /// whole length (points along it, each swept since last tick), anything else with its tip.
    /// Returns whether it hit anything.
    fn punch(&mut self, hand: Hand, events: &mut Vec<Event>) -> bool {
        let t = self.tunables.props;
        self.track_swing(hand);
        let hs = self.hands[hand.index()];
        let pose = hs.held.map(|p| (p, self.props[p].pos, self.props[p].axis));
        // Only the same prop's motion counts: one just taken has none yet.
        let was = match (hs.prev_pose, pose) {
            (Some((q, pos, axis)), Some((p, ..))) if q == p => Some((pos, axis)),
            _ => None,
        };
        let now = pose.map(|(_, pos, axis)| (pos, axis));
        let moved = was.zip(now).filter(|(was, now)| was != now);
        self.hands[hand.index()].prev_pose = pose;
        self.hands[hand.index()].swept = moved.map(|(was, now)| Motion::new(was, now));
        let velocity = hs.tracker.velocity(t.punch_window_us);
        let fist_fast = velocity.length() >= t.punch_min_speed_mm_s;
        let swing_fast = pose.is_some() && hs.swing_mm_s >= t.punch_min_speed_mm_s;
        if !fist_fast && !swing_fast {
            return false;
        }
        // The probes: the fist, then points along the held prop (from its far end), each a path
        // from last tick to now with a radius, and the push it gives.
        let mut probes = [None; 1 + SWING_POINTS];
        if fist_fast {
            probes[0] = Some((hs.prev_pos, hs.frame.pos, t.fist_radius_mm, velocity));
        }
        if let (true, Some((p, pos, axis))) = (swing_fast, pose) {
            let kind = self.props[p].kind;
            let shape = *t.shape(kind);
            let (was_pos, was_axis) = was.unwrap_or((pos, axis));
            let push = hs.tip_tracker.velocity(t.punch_window_us);
            let points = if kind.is_melee() { SWING_POINTS } else { 1 };
            let half = i64::from(shape.half_length_mm);
            for (k, probe) in probes[1..=points].iter_mut().enumerate() {
                // From +half (the tip) down to -half, evenly.
                let k = i64::try_from(k).unwrap_or(0);
                let span = i64::try_from(SWING_POINTS - 1).unwrap_or(1).max(1);
                let off = half - 2 * half * k / span;
                let at = |c: Vec3, a: Vec3| c + a.scale(off, DIR_ONE.into());
                *probe = Some((at(was_pos, was_axis), at(pos, axis), shape.radius_mm, push));
            }
        }
        let mut hit = false;
        for f in 0..MAX_FOES {
            let foe = Foe::from_index(f);
            if !self.foe_alive(foe) {
                continue;
            }
            let contact = self
                .foe_shapes(foe)
                .into_iter()
                .flatten()
                .flat_map(|shape| {
                    probes
                        .into_iter()
                        .flatten()
                        .filter_map(move |(a, b, r, push)| {
                            Some((shape.grown(r).sweep(a, b)?, a, b, push))
                        })
                })
                .min_by_key(|c| c.0);
            if let Some((f, a, b, push)) = contact {
                let at = Vec3::lerp(a, b, f.into(), SWEEP_ONE.into());
                events.push(Event::TargetPunched {
                    hand,
                    target: foe,
                    at,
                });
                self.kill(foe, KillCause::Punched, at, push, events);
                hit = true;
            }
        }
        hit
    }

    /// Flies every thrown or falling prop by `dt_us` of world time.
    fn fly_props(&mut self, dt_us: i64, events: &mut Vec<Event>) {
        if dt_us <= 0 {
            return;
        }
        let t = self.tunables.props;
        for i in 0..self.props.len() {
            let Some((f, lethal)) = self.props[i].flight() else {
                continue;
            };
            let shape = *t.shape(self.props[i].kind);
            let age = (f.age_us + dt_us).min(t.flight_lifetime_us.into());
            let from = self.props[i].pos;
            let to = f.pos_at(age, t.gravity_mm_s2);
            let Some((frac, at, contact)) = self.prop_contact(from, to, &shape, lethal) else {
                let p = &mut self.props[i];
                p.pos = to;
                let next = Flight { age_us: age, ..f };
                p.state = if lethal {
                    PropState::Thrown(next)
                } else {
                    PropState::Falling(next)
                };
                if age >= t.flight_lifetime_us.into() {
                    p.state = PropState::Resting;
                    events.push(Event::PropLanded { prop: i, at: to });
                }
                continue;
            };
            let contact_age = f.age_us + (age - f.age_us) * i64::from(frac) / i64::from(SWEEP_ONE);
            self.props[i].pos = at;
            match contact {
                PropContact::Hand(hand) => {
                    self.hold(hand, i);
                    events.push(Event::Caught { hand, prop: i });
                }
                PropContact::Wall(wall) => {
                    let grown = self.level.boxes[wall].grown(shape.radius_mm);
                    let v = f.velocity_at(contact_age, t.gravity_mm_s2);
                    self.prop_hits_wall(i, &f, v, at, face_normal(&grown, at), events);
                }
                PropContact::Foe(foe) => {
                    events.push(Event::TargetHitByProp {
                        prop: i,
                        target: foe,
                        at,
                    });
                    let v = f.velocity_at(contact_age, t.gravity_mm_s2);
                    self.kill(foe, KillCause::Thrown, at, v, events);
                    // It drops from where it hit, harmless.
                    self.props[i].state = PropState::Falling(Flight {
                        origin: at,
                        velocity: Vec3::ZERO,
                        age_us: 0,
                        bounced: true,
                    });
                }
            }
        }
    }

    /// The first thing a flying prop's path `from`→`to` touches: a hand holding its grip with
    /// nothing in it, a level box, or (if it is thrown) a live foe. Ties go in that order. Long
    /// paths are swept in pieces no longer than [`MAX_SWEEP_MM`].
    fn prop_contact(
        &self,
        from: Vec3,
        to: Vec3,
        shape: &PropShape,
        lethal: bool,
    ) -> Option<(u32, Vec3, PropContact)> {
        let reach = self.tunables.props.reach_mm + shape.radius_mm;
        let len = i64::from((to - from).length());
        let pieces = len / i64::from(MAX_SWEEP_MM) + 1;
        for k in 0..pieces {
            let p0 = Vec3::lerp(from, to, k, pieces);
            let p1 = Vec3::lerp(from, to, k + 1, pieces);
            let hands = Hand::ALL.into_iter().filter_map(|h| {
                let hs = &self.hands[h.index()];
                (hs.grip && hs.held.is_none() && hs.slide.is_none() && !hs.spent)
                    .then(|| sweep_sphere(p0, p1, hs.frame.pos, reach))
                    .flatten()
                    .map(|f| (f, PropContact::Hand(h)))
            });
            // A contact counts only while moving into the face it is on: a prop on a surface
            // (or, by a rounding step, just inside it) moving away from it flies off.
            let walls = self.level.boxes.iter().enumerate().filter_map(|(i, b)| {
                let grown = b.grown(shape.radius_mm);
                let f = sweep_box(p0, p1, &grown)?;
                let at = Vec3::lerp(p0, p1, f.into(), SWEEP_ONE.into());
                ((p1 - p0).dot(face_normal(&grown, at)) < 0).then_some((f, PropContact::Wall(i)))
            });
            let foes = (0..MAX_FOES)
                .map(Foe::from_index)
                .filter(|&f| lethal && self.foe_alive(f))
                .flat_map(|f| {
                    self.foe_shapes(f)
                        .into_iter()
                        .flatten()
                        .filter_map(move |s| {
                            let s = s.grown(shape.bounding_radius());
                            Some((s.sweep(p0, p1)?, PropContact::Foe(f)))
                        })
                });
            let first =
                hands
                    .chain(walls)
                    .chain(foes)
                    .reduce(|best, next| if next.0 < best.0 { next } else { best });
            if let Some((f, contact)) = first {
                let at = Vec3::lerp(p0, p1, f.into(), SWEEP_ONE.into());
                // The fraction along the whole path, for the flight's age at contact.
                let whole = u32::try_from((k * i64::from(SWEEP_ONE) + i64::from(f)) / pieces)
                    .unwrap_or(SWEEP_ONE);
                return Some((whole, at, contact));
            }
        }
        None
    }

    /// A flying prop touched a level box's face `normal` at `at`, moving at `velocity`. The first
    /// touch bounces (or lands, if it is a floor and the bounce is slow); after a bounce, a floor
    /// stops it and a wall drops it straight down.
    fn prop_hits_wall(
        &mut self,
        i: usize,
        f: &Flight,
        velocity: Vec3,
        at: Vec3,
        normal: Vec3,
        events: &mut Vec<Event>,
    ) {
        let t = self.tunables.props;
        let at = at + normal; // A millimetre off the surface, so it doesn't touch it again at once.
        let floor = normal.y > 0;
        let next = if f.bounced {
            Vec3::new(0, velocity.y.min(0), 0)
        } else {
            bounce(velocity, normal, &t)
        };
        let p = &mut self.props[i];
        p.pos = at;
        if floor && (f.bounced || next.y < t.rest_speed_mm_s) {
            p.state = PropState::Resting;
            p.spin_mdeg_s = 0;
            // It lies down, whichever way it pointed in the air.
            p.axis = match Vec3::new(p.axis.x, 0, p.axis.z).with_length(DIR_ONE) {
                Vec3::ZERO => Vec3::new(0, 0, -DIR_ONE),
                flat => flat,
            };
            events.push(Event::PropLanded { prop: i, at });
            return;
        }
        p.state = PropState::Falling(Flight {
            origin: at,
            velocity: next,
            age_us: 0,
            bounced: true,
        });
        events.push(Event::PropBounced { prop: i, at });
    }

    /// Kills each foe a bullet hit, and the player if a bullet hit them.
    fn apply_hits(&mut self, hits: &Hits, events: &mut Vec<Event>) {
        // A deflection is an action, late in the tick (as an SMG round is): the next tick's burst.
        self.carried_action |= hits.deflected;
        for (f, hit) in hits.foes.iter().enumerate() {
            if let Some((at, impulse)) = *hit {
                self.kill(Foe::from_index(f), KillCause::Shot, at, impulse, events);
            }
        }
        if let Some((bullet, part)) = hits.player {
            self.kill_player(DeathCause::Shot { bullet, part }, events);
        }
    }

    /// Which hands hold a melee prop swung fast enough to deflect bullets this tick.
    fn deflectors(&self) -> [bool; 2] {
        let t = &self.tunables.props;
        self.hands.map(|hs| {
            hs.held.is_some_and(|p| self.props[p].kind.is_melee())
                && hs.swing_mm_s >= t.deflect_min_speed_mm_s
        })
    }

    /// Kills a foe if it is alive, and stops bullets and props hitting it. An enemy drops its gun,
    /// which pops up towards the player.
    fn kill(
        &mut self,
        foe: Foe,
        cause: KillCause,
        at: Vec3,
        impulse: Vec3,
        events: &mut Vec<Event>,
    ) {
        if !self.foe_alive(foe) {
            return;
        }
        match foe {
            Foe::Turret => {
                self.turret_alive = false;
                events.push(Event::TargetDestroyed { target: foe });
            }
            Foe::Enemy(i) => {
                let e = &mut self.enemies[i];
                e.state = EnemyState::Dead;
                let gun = e.gun.take();
                let (pos, facing) = (e.pos, e.facing);
                if let Some(g) = gun {
                    self.drop_gun(g, true);
                }
                events.push(Event::EnemyKilled(Kill {
                    enemy: i,
                    cause,
                    pos,
                    facing,
                    at,
                    impulse,
                    gun,
                }));
            }
        }
        self.rebuild_targets();
    }

    /// An enemy's gun leaves its hand: if `toss` (its owner died) it flies to the player's front on
    /// an arc, to be caught; otherwise (dropped empty) it falls straight down.
    fn drop_gun(&mut self, prop: usize, toss: bool) {
        let t = self.tunables;
        let p = self.props[prop];
        let radius = t.props.shape(p.kind).radius_mm;
        let origin = push_out(&self.level.boxes, p.pos, radius);
        let velocity = if toss {
            let time_us = i64::from(t.enemies.drop_flight_us.max(1));
            let away = Vec3::new(origin.x - self.eyes.x, 0, origin.z - self.eyes.z);
            // A gun nearer than that point only goes up and down.
            let ahead = away.with_length(t.enemies.drop_ahead_mm.min(away.length()));
            let catch_at = self.eyes + ahead - Vec3::new(0, t.enemies.drop_below_eyes_mm, 0);
            // The straight way there, plus the rise that gravity takes back: ½·g·t.
            (catch_at - origin).scale(US_PER_S, time_us)
                + Vec3::new(0, t.props.gravity_mm_s2, 0).scale(time_us, 2 * US_PER_S)
        } else {
            Vec3::ZERO
        };
        let frame = Frame::new(origin, p.axis, Vec3::new(0, DIR_ONE, 0));
        let p = &mut self.props[prop];
        p.pos = origin;
        p.state = PropState::Falling(Flight {
            origin,
            velocity,
            age_us: 0,
            bounced: false,
        });
        (p.spin_axis, p.spin_mdeg_s) = release_spin(velocity, &frame, &t.props);
    }

    /// The player was hit: in a level that can be lost and is on, they die and the world freezes.
    fn kill_player(&mut self, cause: DeathCause, events: &mut Vec<Event>) {
        if self.level.start.is_some() && self.phase == Phase::Playing {
            self.phase = Phase::Dead;
            events.push(Event::PlayerKilled { cause });
        }
    }

    /// A foe's hit shapes: the turret's capsule, or an enemy's head and torso.
    fn foe_shapes(&self, foe: Foe) -> [Option<Shape>; 2] {
        match foe {
            Foe::Turret => {
                let Some(top) = self.level.turret else {
                    return [None, None];
                };
                let turret = Shape::Capsule {
                    a: top - Vec3::new(0, self.tunables.turret_height_mm, 0),
                    b: top,
                    radius: self.tunables.turret_radius_mm,
                };
                [Some(turret), None]
            }
            Foe::Enemy(i) => self.enemies[i].shapes(&self.tunables.enemies).map(Some),
        }
    }

    /// Lists what bullets can hit: the player's head and torso, held props and live foes.
    fn rebuild_targets(&mut self) {
        let body = player_targets(&self.tunables.body, self.eyes);
        let mut n = 0;
        let mut push = |w: &mut Self, target: Target, id: TargetId| {
            if n < MAX_TARGETS {
                w.targets[n] = target;
                w.target_ids[n] = id;
                n += 1;
            }
        };
        push(self, body[HEAD], TargetId::Body(BodyPart::Head));
        push(self, body[TORSO], TargetId::Body(BodyPart::Torso));
        for hand in Hand::ALL {
            if let Some(prop) = self.hands[hand.index()].held {
                let shape = self.props[prop].shape(&self.tunables.props);
                let target = Target {
                    shape,
                    team: Team::Player,
                };
                push(self, target, TargetId::Held(hand, prop));
            }
        }
        for f in 0..MAX_FOES {
            let foe = Foe::from_index(f);
            if !self.foe_alive(foe) {
                continue;
            }
            for shape in self.foe_shapes(foe).into_iter().flatten() {
                let target = Target {
                    shape,
                    team: Team::Enemy,
                };
                push(self, target, TargetId::Foe(foe));
            }
        }
        self.target_count = n;
    }

    /// The turret fires every period of world time, at the eyes, while it is alive.
    fn fire_turret(&mut self, now: i64, events: &mut Vec<Event>) {
        let period = i64::from(self.tunables.turret_period_us);
        let Some(from) = self.level.turret else {
            return;
        };
        if !self.turret_alive {
            return;
        }
        let mut shots = 0;
        let mut hits = Hits::default();
        while self.next_shot_us <= now {
            if shots == MAX_SHOTS_PER_TICK {
                // Drop the backlog rather than fire a volley.
                let missed = (now - self.next_shot_us) / period + 1;
                self.next_shot_us += missed * period;
                break;
            }
            shots += 1;
            let fired_at = self.next_shot_us;
            self.next_shot_us += period;
            let speed = self.tunables.turret_bullet_speed_mm_s;
            let aim = match (self.eyes - from).with_length(speed) {
                Vec3::ZERO => Vec3::new(0, 0, speed),
                aim => aim,
            };
            match self.bullets.spawn(from, aim, Team::Enemy) {
                Ok(slot) => {
                    events.push(Event::TurretFired { bullet: slot });
                    // Fly it from the moment it was fired, not from the end of the tick.
                    let late = now - fired_at;
                    let deflect = self.deflectors();
                    let (walls, targets) = (&self.walls, &self.targets[..self.target_count]);
                    let (ids, t) = (&self.target_ids, &self.tunables.props);
                    self.bullets
                        .advance_grid_turning(slot, late, walls, targets, |hit| {
                            let (event, turn) =
                                bullet_event(hit, targets, ids, deflect, t, &mut hits);
                            events.push(event);
                            turn
                        });
                }
                Err(_) => events.push(Event::BulletRefused),
            }
        }
        self.apply_hits(&hits, events);
    }

    /// The enemies' part of a tick from world time `tick_start` to `now`: the current wave's due
    /// enemies come in, then each live one makes its due transitions, re-plans and moves. Enemies
    /// carry their guns along.
    fn run_enemies(&mut self, tick_start: i64, now: i64, events: &mut Vec<Event>) {
        if self.phase != Phase::Playing {
            return;
        }
        self.spawn_due(tick_start, now, events);
        let t = self.tunables.enemies;
        for i in 0..self.enemy_count {
            if !self.enemies[i].is_active() {
                continue;
            }
            for _ in 0..MAX_ENEMY_STEPS {
                if self.phase != Phase::Playing {
                    return;
                }
                let ammo = self.enemies[i]
                    .gun
                    .map_or(0, |g| self.props[g].gun.shots_left);
                let path = &self.level.enemies[i].path;
                let Some(act) = self.enemies[i].next(now, path, self.eyes, ammo, &t) else {
                    break;
                };
                self.enemy_act(i, act, now, events);
            }
            self.enemies[i].replan(now, self.eyes, &t);
            self.enemies[i].place(now);
        }
        for i in 0..self.enemy_count {
            let e = &self.enemies[i];
            if let (true, Some(g)) = (e.is_active(), e.gun) {
                let p = &mut self.props[g];
                p.pos = e.gun_point(&t);
                p.axis = e.facing;
            }
        }
        self.rebuild_targets();
    }

    /// Brings in the current wave's enemies whose time has come, while there is room.
    fn spawn_due(&mut self, tick_start: i64, now: i64, events: &mut Vec<Event>) {
        let mut active = self.enemies().iter().filter(|e| e.is_active()).count();
        let cap = self.active_cap();
        for i in 0..self.enemy_count {
            if active >= cap {
                return;
            }
            let spawn = &self.level.enemies[i];
            if self.enemies[i].state != EnemyState::Waiting || spawn.wave != self.wave {
                continue;
            }
            let due = self.wave_at_us.saturating_add(spawn.delay_us.into());
            if due > now {
                continue;
            }
            // From the moment it came due, or (held back by the cap) from this tick.
            let at = due.max(tick_start);
            self.enemies[i].spawn(at, &spawn.path, i, &self.tunables.enemies);
            active += 1;
            events.push(Event::EnemySpawned { enemy: i });
        }
    }

    /// Does what enemy `i`'s transition implies.
    fn enemy_act(&mut self, i: usize, act: Act, now: i64, events: &mut Vec<Event>) {
        let t = self.tunables.enemies;
        match act {
            Act::Moved => {}
            Act::Telegraph { fire_at_us } => events.push(Event::EnemyAiming {
                enemy: i,
                fire_at_us,
            }),
            Act::Fire { at_us } => self.enemy_fire(i, at_us, now, events),
            Act::OutOfAmmo { .. } => {
                if let Some(g) = self.enemies[i].gun.take() {
                    self.drop_gun(g, false);
                    events.push(Event::EnemyDisarmed { enemy: i, prop: g });
                }
            }
            Act::Windup { strike_at_us } => events.push(Event::EnemyWindup {
                enemy: i,
                strike_at_us,
            }),
            Act::Strike { .. } => {
                events.push(Event::EnemyStruck { enemy: i });
                let fist = self.enemies[i].fist(&t);
                let body = player_targets(&self.tunables.body, self.eyes);
                for (part, k) in [(BodyPart::Head, HEAD), (BodyPart::Torso, TORSO)] {
                    let s = body[k].shape;
                    if s.core_distance(fist) <= s.radius() + t.fist_radius_mm {
                        self.kill_player(DeathCause::Struck { enemy: i, part }, events);
                        break;
                    }
                }
            }
        }
    }

    /// Enemy `i` pulls its trigger at world time `at_us`: a round at the player, by the weapon
    /// rules (ammo, cooldown, pellets), at the enemies' bullet speed, flown since then.
    fn enemy_fire(&mut self, i: usize, at_us: i64, now: i64, events: &mut Vec<Event>) {
        let t = self.tunables.enemies;
        let Some(g) = self.enemies[i].gun else {
            return;
        };
        let Some(kind) = self.props[g].kind.gun() else {
            return;
        };
        let stats = GunStats {
            bullet_speed_mm_s: t.bullet_speed_mm_s,
            ..*self.tunables.guns.stats(kind)
        };
        if self.props[g].gun.pull(&stats, at_us) != Pull::Fired {
            return;
        }
        let e = &self.enemies[i];
        let from = e.muzzle(&t);
        let frame = aim_frame(from, e.aim_point(self.eyes, &t));
        let mut velocities = [Vec3::ZERO; MAX_PELLETS];
        let n = round_velocities(&stats, &frame, &mut velocities);
        events.push(Event::EnemyFired { enemy: i, prop: g });
        self.spawn_round(from, &velocities[..n], Team::Enemy, now - at_us, events);
    }

    /// After the enemies: a wave whose enemies are all dead is cleared, and the next one is due a
    /// delay later; the last one cleared wins the level.
    fn run_flow(&mut self, now: i64, events: &mut Vec<Event>) {
        if self.phase != Phase::Playing || self.enemy_count == 0 {
            return;
        }
        let dead = |w: &Self, wave: Option<u8>| {
            (0..w.enemy_count)
                .filter(|&i| wave.is_none_or(|n| w.level.enemies[i].wave == n))
                .all(|i| w.enemies[i].state == EnemyState::Dead)
        };
        if !dead(self, Some(self.wave)) {
            return;
        }
        events.push(Event::WaveCleared { wave: self.wave });
        if dead(self, None) {
            self.phase = Phase::Won;
            events.push(Event::LevelWon);
            return;
        }
        self.wave = self.wave.saturating_add(1);
        self.wave_at_us = now + i64::from(self.tunables.flow.wave_delay_us);
    }
}

/// What a flying prop touched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PropContact {
    Hand(Hand),
    Wall(usize),
    Foe(Foe),
}

/// What a batch of bullets hit, to act on after reporting: per foe, the first hit's point and the
/// bullet's velocity; the first hit on the player; whether any was deflected.
#[derive(Clone, Copy, Debug, Default)]
struct Hits {
    foes: [Option<(Vec3, Vec3)>; MAX_FOES],
    player: Option<(usize, BodyPart)>,
    deflected: bool,
}

/// Moves a prop's centre `p` out of every level box it is in (grown by its `radius`), along the
/// shortest way out, to a millimetre past the face: one pass over the boxes, in order. Costs one
/// containment test per box.
fn push_out(boxes: &[Aabb], p: Vec3, radius: i32) -> Vec3 {
    let mut p = p;
    for b in boxes {
        let grown = b.grown(radius);
        if grown.contains(p) {
            let (depth, normal) = nearest_face(&grown, p);
            p = p + normal.scale(i64::from(depth) + 1, 1);
        }
    }
    p
}

/// The face of `aabb` that `at` (a point on or just outside it) is on, as a unit axis. Ties go to
/// the top face, so a prop landing on an edge lands.
fn face_normal(aabb: &Aabb, at: Vec3) -> Vec3 {
    nearest_face(aabb, at).1
}

/// The face of `aabb` nearest `at`, and how far inside it `at` is (negative outside), as a unit
/// axis. Ties go to the top face.
fn nearest_face(aabb: &Aabb, at: Vec3) -> (i32, Vec3) {
    let faces = [
        (aabb.max.y - at.y, Vec3::new(0, 1, 0)),
        (at.y - aabb.min.y, Vec3::new(0, -1, 0)),
        (at.x - aabb.min.x, Vec3::new(-1, 0, 0)),
        (aabb.max.x - at.x, Vec3::new(1, 0, 0)),
        (at.z - aabb.min.z, Vec3::new(0, 0, -1)),
        (aabb.max.z - at.z, Vec3::new(0, 0, 1)),
    ];
    faces
        .into_iter()
        .reduce(|best, next| if next.0 < best.0 { next } else { best })
        .unwrap_or((0, Vec3::new(0, 1, 0)))
}

/// Indices into [`player_targets`].
const HEAD: usize = 0;
const TORSO: usize = 1;

/// The player's head sphere and the torso capsule hung below the eyes.
fn player_targets(body: &PlayerBody, eyes: Vec3) -> [Target; 2] {
    let below = |mm: i32| Vec3::new(eyes.x, eyes.y - mm, eyes.z);
    let mut t = [Target {
        shape: Shape::Sphere {
            center: eyes,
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

/// The event for a bullet's hit; notes a hit on a foe or the player in `hits`. A hit on a held
/// prop of a hand in `deflect` (`targets[i]` is its shape) is a deflection: the bullet is turned
/// off the prop's surface and becomes the player's, so it can't hit that prop (or the player)
/// again.
fn bullet_event(
    hit: BulletHit,
    targets: &[Target],
    ids: &[TargetId],
    deflect: [bool; 2],
    t: &PropTunables,
    hits: &mut Hits,
) -> (Event, Option<Redirect>) {
    let (bullet, at) = (hit.slot, hit.at);
    let event = match hit.struck {
        Struck::Wall(wall) => Event::BulletHitWall { bullet, wall, at },
        Struck::Target(i) => match ids[i] {
            TargetId::Body(part) => {
                hits.player.get_or_insert((bullet, part));
                Event::PlayerHit { bullet, part, at }
            }
            TargetId::Held(hand, _) if deflect[hand.index()] => {
                hits.deflected = true;
                let turn = Redirect {
                    velocity: deflect_velocity(hit.velocity, hit.touched, &targets[i].shape, t),
                    owner: Team::Player,
                };
                let event = Event::BulletDeflected {
                    bullet,
                    at,
                    by_hand: hand,
                };
                return (event, Some(turn));
            }
            TargetId::Held(hand, prop) => Event::BulletBlocked {
                bullet,
                hand,
                prop,
                at,
            },
            TargetId::Foe(target) => {
                hits.foes[target.index()].get_or_insert((at, hit.velocity));
                Event::TargetShot { bullet, target, at }
            }
        },
    };
    (event, None)
}

/// A bullet at `velocity` deflected where it touched `shape` (grown by its radius) at `at`, as
/// `shape` stands now (if it was swung there, the side the bullet met it on):
/// reflected about the surface's normal there, at `deflect_speed_permille` of its speed. A bullet
/// not moving into the surface (the prop was swung onto it from behind) leaves along the
/// normal; one on the prop's axis, where there is no normal, goes straight back.
fn deflect_velocity(velocity: Vec3, at: Vec3, shape: &Shape, t: &PropTunables) -> Vec3 {
    let speed = div_round(
        i128::from(velocity.length()) * i128::from(t.deflect_speed_permille),
        1_000,
    );
    let normal = at - shape.nearest_core_point(at);
    let into = velocity.dot(normal); // Negative when moving into the surface.
    let out = if normal == Vec3::ZERO {
        Vec3::ZERO - velocity
    } else if into < 0 {
        let nn = i64::try_from(normal.length_sq()).unwrap_or(i64::MAX);
        velocity - normal.scale(2 * into, nn)
    } else {
        normal
    };
    out.with_length(saturate_i32(speed))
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
mod flow_tests;

#[cfg(test)]
mod melee_tests;
#[cfg(test)]
mod reload_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::SCALE_ONE;

    const TICK: u32 = 8_333;
    /// The test room's back wall (behind the player).
    const BACK_WALL: usize = 3;

    fn poses(eyes: Vec3) -> Poses {
        Poses {
            eyes,
            neck: eyes + Vec3::new(0, -80, 90),
            left_hand: eyes + Vec3::new(-250, -500, -300),
            right_hand: eyes + Vec3::new(250, -500, -300),
        }
    }

    fn standing() -> Vec3 {
        Vec3::new(0, 1_600, 0)
    }

    fn input(head: Vec3) -> TickInput {
        TickInput {
            tick_us: TICK,
            poses: poses(head),
            ..TickInput::default()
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
        let flown = i64::from(b.pos.z - level.turret.unwrap().z);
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
        let gap = (standing() - level.turret.unwrap()).length()
            - t.body.head_radius_mm
            - t.bullet_radius_mm;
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
                    ..TickInput::default()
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
        w.targets[0] = player_targets(&t.body, standing() + Vec3::new(1, 0, 0))[0];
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

    // ---- Milestone 2: hands, props, guns ----

    use crate::level::{PropSpot, TABLE_TOP_MM};
    use crate::prop::PropKind;

    const LEFT: usize = 0;
    const RIGHT: usize = 1;

    /// Full speed: world time runs at real time.
    fn real_time() -> WorldTunables {
        let mut t = WorldTunables::default();
        t.time.min_scale = SCALE_ONE;
        t
    }

    /// The test room's boxes with these props instead of its own.
    fn room_with(props: &[(PropKind, Vec3, Vec3)]) -> LevelDesc {
        LevelDesc {
            props: props
                .iter()
                .map(|&(kind, pos, axis)| PropSpot { kind, pos, axis })
                .collect(),
            ..LevelDesc::test_room()
        }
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
            let p = poses(standing());
            Self {
                eyes: standing(),
                pos: [p.left_hand, p.right_hand],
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

        /// Steps `n` ticks without changing anything; returns every event.
        fn hold(&self, world: &mut World, n: usize) -> Vec<Event> {
            let mut events = World::new_event_buffer();
            let mut all = Vec::new();
            for _ in 0..n {
                self.step(world, &mut events);
                all.extend_from_slice(&events);
            }
            all
        }
    }

    fn count(events: &[Event], f: impl Fn(&Event) -> bool) -> usize {
        events.iter().filter(|e| f(e)).count()
    }

    #[test]
    fn the_test_room_has_its_props_resting_on_the_table() {
        let world = World::new(LevelDesc::test_room(), WorldTunables::default());
        // After them, the pistol's magazine and the belt's.
        let (props, spare) = world.props().split_at(5);
        assert_eq!(spare.len(), 4);
        assert!(spare.iter().all(|p| p.kind == PropKind::Magazine));
        let kinds: Vec<_> = props.iter().map(|p| p.kind).collect();
        assert_eq!(
            kinds,
            [
                PropKind::Pistol,
                PropKind::Shotgun,
                PropKind::Smg,
                PropKind::Bottle,
                PropKind::Bat
            ]
        );
        let t = world.tunables().props;
        for p in props {
            assert_eq!(p.state, PropState::Resting);
            assert_eq!(p.pos.y - t.shape(p.kind).radius_mm, TABLE_TOP_MM, "{p:?}");
            if let Some(g) = p.kind.gun() {
                assert_eq!(p.gun.shots_left, world.tunables().guns.stats(g).shots);
            }
        }
        // Reach over the table and take the SMG from just above it.
        let mut world = world;
        let mut rig = Rig::new();
        rig.pos[RIGHT] = world.props()[2].pos + Vec3::new(0, 100, 0);
        rig.hands[RIGHT].grip = true;
        let mut events = World::new_event_buffer();
        rig.step(&mut world, &mut events);
        assert_eq!(
            events,
            [Event::Grabbed {
                hand: Hand::Right,
                prop: 2
            }]
        );
        assert_eq!(world.hand(Hand::Right).held, Some(2));
    }

    #[test]
    fn a_grip_press_grabs_the_nearest_prop_within_reach_only() {
        let hand = Vec3::new(0, 1_200, -300);
        let x = Vec3::new(1, 0, 0);
        let level = room_with(&[
            (PropKind::Mug, hand + Vec3::new(0, 0, 200), x), // 150 from its surface.
            (PropKind::Mug, hand + Vec3::new(0, 0, -140), x), // 90.
            (PropKind::Mug, hand + Vec3::new(0, 0, 120), x), // 70: the nearest.
        ]);
        let mut world = World::new(level, WorldTunables::default());
        let mut rig = Rig::new();
        let mut events = World::new_event_buffer();
        // Out of reach of everything: a press does nothing.
        rig.pos[RIGHT] = hand + Vec3::new(0, 300, 0);
        rig.hands[RIGHT].grip = true;
        rig.step(&mut world, &mut events);
        assert!(events.is_empty(), "{events:?}");
        // Holding the grip while moving into reach doesn't grab a resting prop: it takes a press.
        rig.pos[RIGHT] = hand;
        rig.step(&mut world, &mut events);
        assert!(events.is_empty(), "{events:?}");
        rig.hands[RIGHT].grip = false;
        rig.step(&mut world, &mut events);
        rig.hands[RIGHT].grip = true;
        rig.step(&mut world, &mut events);
        assert_eq!(
            events,
            [Event::Grabbed {
                hand: Hand::Right,
                prop: 2
            }]
        );
        // The left hand, pressing at the same spot, gets the next nearest; the one 150 mm away is
        // never in reach.
        rig.pos[LEFT] = hand;
        rig.hands[LEFT].grip = true;
        rig.step(&mut world, &mut events);
        assert_eq!(
            events,
            [Event::Grabbed {
                hand: Hand::Left,
                prop: 1
            }]
        );
        assert_eq!(world.props()[0].state, PropState::Resting);
    }

    /// A hand pointing ahead (-z) with its fist straight up.
    fn fist_up() -> HandInput {
        HandInput {
            fist: Some((Vec3::new(0, DIR_ONE, 0), Vec3::new(0, 0, DIR_ONE))),
            ..HandInput::default()
        }
    }

    #[test]
    fn a_gun_points_as_the_hand_does_and_anything_else_lies_along_the_fist() {
        let at = Vec3::new(0, 1_200, -300);
        for kind in PropKind::ALL {
            let level = room_with(&[(kind, at, Vec3::new(0, 0, -1))]);
            let mut world = World::new(level, WorldTunables::default());
            let mut rig = Rig::new();
            let mut events = World::new_event_buffer();
            rig.pos[RIGHT] = at;
            rig.hands[RIGHT] = fist_up();
            rig.step(&mut world, &mut events);
            rig.hands[RIGHT].grip = true;
            rig.step(&mut world, &mut events);
            let want = if kind.gun().is_some() {
                Vec3::new(0, 0, -DIR_ONE)
            } else {
                Vec3::new(0, DIR_ONE, 0)
            };
            // From the tick it is taken, and the same on the next: it doesn't swing in the hand.
            let taken = world.props()[0];
            assert_eq!(taken.axis, want, "{kind:?}");
            rig.step(&mut world, &mut events);
            assert_eq!(world.props()[0].axis, want, "{kind:?}");
            assert_eq!(world.props()[0].pos, taken.pos, "{kind:?}");
            assert_eq!(world.hand(Hand::Right).swing_mm_s, 0, "{kind:?}");
            // Empty again, the hand points as it aims.
            rig.hands[RIGHT].grip = false;
            rig.step(&mut world, &mut events);
            rig.step(&mut world, &mut events);
            let ahead = Vec3::new(0, 0, -DIR_ONE);
            assert_eq!(world.hand(Hand::Right).frame.forward, ahead, "{kind:?}");
        }
    }

    /// Grabs a bottle in the right hand at `from`, holds still for 10 ticks, then moves at
    /// `velocity` (mm/s) for 12 ticks and lets go on the 12th, `jitter` off its path. Returns the
    /// world, the release tick's events and the world time at the start of that tick.
    fn throw(
        tunables: WorldTunables,
        from: Vec3,
        velocity: Vec3,
        jitter: Vec3,
    ) -> (World, Vec<Event>, i64) {
        throw_kind(PropKind::Bottle, tunables, from, velocity, jitter)
    }

    /// [`throw`] with a prop of any kind (lying along -z, so the hand's forward).
    fn throw_kind(
        kind: PropKind,
        tunables: WorldTunables,
        from: Vec3,
        velocity: Vec3,
        jitter: Vec3,
    ) -> (World, Vec<Event>, i64) {
        let level = room_with(&[(kind, from, Vec3::new(0, 0, -1))]);
        let mut world = World::new(level, tunables);
        let mut rig = Rig::new();
        let mut events = World::new_event_buffer();
        rig.pos[RIGHT] = from;
        rig.hands[RIGHT].grip = true;
        rig.hold(&mut world, 11);
        assert_eq!(world.hand(Hand::Right).held, Some(0));
        for k in 1..=12 {
            rig.pos[RIGHT] = from + velocity.travel(i64::from(TICK) * k);
            if k == 12 {
                rig.pos[RIGHT] = rig.pos[RIGHT] + jitter;
                rig.hands[RIGHT].grip = false;
            }
            let start = world.now_us();
            rig.step(&mut world, &mut events);
            if k == 12 {
                return (world, events, start);
            }
        }
        unreachable!()
    }

    fn flight(world: &World, prop: usize) -> (Flight, bool) {
        world.props()[prop].flight().expect("flying")
    }

    #[test]
    fn a_fast_release_throws_with_the_averaged_hand_velocity() {
        let from = Vec3::new(250, 1_100, -300);
        let v = Vec3::new(0, 3_000, -2_000);
        let mut t = real_time();
        t.props.throw_boost_permille = 1_000;
        t.props.throw_boost_up_permille = 1_000;
        let (world, events, _) = throw(t, from, v, Vec3::ZERO);
        assert!(events.contains(&Event::Threw {
            hand: Hand::Right,
            prop: 0
        }));
        let (f, lethal) = flight(&world, 0);
        assert!(lethal, "thrown");
        // From where the hand let go (the bottle was grabbed at the hand's centre).
        assert_eq!(f.origin, from + v.travel(i64::from(TICK) * 12));
        // Positions are whole mm: 1 mm over the 67 ms window is 15 mm/s.
        assert!((f.velocity - v).length() <= 30, "{:?}", f.velocity);
        // A jittery last frame (12 mm off the path) moves the throw by 12 mm / 67 ms = 180 mm/s,
        // not by the 1.4 m/s it would if the throw used the last frame alone.
        let jitter = Vec3::new(12, 0, 0);
        let (world, _, _) = throw(t, from, v, jitter);
        let (g, _) = flight(&world, 0);
        let change = (g.velocity - f.velocity).length();
        assert!(change <= 200, "{change}: {:?}", g.velocity);
    }

    #[test]
    fn a_slow_release_drops_and_buys_no_time() {
        let from = Vec3::new(250, 1_100, -300);
        let (world, events, _) = throw(
            WorldTunables::default(),
            from,
            Vec3::new(0, 0, -800),
            Vec3::ZERO,
        );
        assert!(events.contains(&Event::Dropped {
            hand: Hand::Right,
            prop: 0
        }));
        let (f, lethal) = flight(&world, 0);
        assert!(!lethal, "falling, harmless");
        assert!((f.velocity.z + 800).abs() <= 30, "{:?}", f.velocity);
        assert_eq!(world.clock().model().pending_burst_us(), 0);
    }

    #[test]
    fn thrown_props_fly_a_ballistic_arc_in_world_time() {
        let from = Vec3::new(250, 1_100, -300);
        let v = Vec3::new(0, 3_000, -2_000);
        let g = WorldTunables::default().props.gravity_mm_s2;
        // The same throw at real time and in slow time; then 0.6 s of real time standing still.
        let mut flown = Vec::new();
        for mut tunables in [real_time(), WorldTunables::default()] {
            // No boost: the arc stays clear of the room.
            tunables.props.throw_boost_permille = 1_000;
            tunables.props.throw_boost_up_permille = 1_000;
            let (mut world, _, released_at) = throw(tunables, from, v, Vec3::ZERO);
            let mut rig = Rig::new();
            rig.pos[RIGHT] = from + v.travel(i64::from(TICK) * 12);
            let events = rig.hold(&mut world, 72);
            assert!(events.is_empty(), "nothing touched: {events:?}");
            let (f, _) = flight(&world, 0);
            let age = world.now_us() - released_at;
            assert_eq!(f.age_us, age, "it flies in world time");
            assert_eq!(world.props()[0].pos, f.pos_at(age, g), "on the arc");
            flown.push((age, (world.props()[0].pos - f.origin).length()));
        }
        let ((real_age, real_dist), (slow_age, slow_dist)) = (flown[0], flown[1]);
        assert!(real_age >= 600_000, "{real_age}");
        // In slow time it only gets the throw's burst and the scale's fall: about a third.
        assert!(slow_age * 2 < real_age, "{slow_age} vs {real_age}");
        assert!(slow_dist * 2 < real_dist, "{slow_dist} vs {real_dist}");
    }

    /// A pistol dropped from the right hand about 400 mm above the left (which stays open there,
    /// or holds its grip), `dx` to the side of the pistol's line of fall. Returns the events until
    /// the pistol is caught or lands.
    fn drop_onto_left_hand(left_grip: bool, dx: i32) -> (World, Vec<Event>) {
        let above = Vec3::new(0, 1_500, -300);
        let level = room_with(&[(PropKind::Pistol, above, Vec3::new(0, 0, -1))]);
        let mut world = World::new(level, WorldTunables::default());
        let mut rig = Rig::new();
        // The pistol snaps to its grip, 40 mm ahead of the hand: it falls along z = -340.
        rig.pos = [Vec3::new(dx, 1_100, -340), above];
        rig.hands[LEFT].grip = left_grip;
        rig.hands[RIGHT].grip = true;
        let mut events = World::new_event_buffer();
        // Hold still long enough that the hands' jump into place doesn't read as a throw.
        rig.hold(&mut world, 12);
        assert_eq!(world.hand(Hand::Right).held, Some(0));
        rig.hands[RIGHT].grip = false;
        let mut all = Vec::new();
        for _ in 0..20_000 {
            rig.step(&mut world, &mut events);
            all.extend_from_slice(&events);
            if events
                .iter()
                .any(|e| matches!(e, Event::Caught { .. } | Event::PropLanded { .. }))
            {
                break;
            }
        }
        (world, all)
    }

    #[test]
    fn a_hand_holding_its_grip_catches_a_falling_gun() {
        let (world, events) = drop_onto_left_hand(true, 0);
        assert!(
            events.contains(&Event::Dropped {
                hand: Hand::Right,
                prop: 0
            }),
            "{events:?}"
        );
        assert_eq!(
            events.last(),
            Some(&Event::Caught {
                hand: Hand::Left,
                prop: 0
            })
        );
        assert_eq!(world.hand(Hand::Left).held, Some(0));
        let grip = world.tunables().guns.pistol.grip;
        assert_eq!(
            world.props()[0].state,
            PropState::Held {
                hand: Hand::Left,
                grip
            }
        );
        // An open hand doesn't catch: it falls past, bounces on the floor and lands.
        let (world, events) = drop_onto_left_hand(false, 0);
        assert_eq!(count(&events, |e| matches!(e, Event::Caught { .. })), 0);
        assert_eq!(
            count(&events, |e| matches!(e, Event::PropBounced { .. })),
            1
        );
        let Some(Event::PropLanded { at, .. }) = events.last() else {
            panic!("{events:?}")
        };
        assert_eq!(world.props()[0].state, PropState::Resting);
        let radius = world.tunables().props.shape(PropKind::Pistol).radius_mm;
        assert_eq!(at.y, radius + 1, "on the floor");
    }

    #[test]
    fn a_catch_reaches_to_the_props_surface() {
        // Reach (100) plus the pistol's radius (40): a fall 120 mm to the side is caught, one
        // 150 mm to the side isn't.
        let (world, events) = drop_onto_left_hand(true, 120);
        assert!(matches!(
            events.last(),
            Some(Event::Caught {
                hand: Hand::Left,
                ..
            })
        ));
        assert_eq!(world.hand(Hand::Left).held, Some(0));
        let (_, events) = drop_onto_left_hand(true, 150);
        assert_eq!(count(&events, |e| matches!(e, Event::Caught { .. })), 0);
        assert!(matches!(events.last(), Some(Event::PropLanded { .. })));
    }

    /// A world with one gun of `kind` already in the right hand, aimed at `aim` from `hand`.
    fn armed(kind: PropKind, tunables: WorldTunables, hand: Vec3, aim: Vec3) -> (World, Rig) {
        let level = room_with(&[(kind, hand, Vec3::new(0, 0, -1))]);
        let mut world = World::new(level, tunables);
        let mut rig = Rig::new();
        rig.pos[RIGHT] = hand;
        rig.hands[RIGHT].forward = aim - hand;
        rig.hands[RIGHT].grip = true;
        rig.hold(&mut world, 1);
        assert_eq!(world.hand(Hand::Right).held, Some(0));
        (world, rig)
    }

    /// Presses and releases the trigger every `period` ticks for `ticks` ticks. Returns each
    /// event with the world time at the end of its tick.
    fn pull_repeatedly(
        world: &mut World,
        rig: &mut Rig,
        period: usize,
        ticks: usize,
    ) -> Vec<(i64, Event)> {
        let mut events = World::new_event_buffer();
        let mut log = Vec::new();
        for i in 0..ticks {
            rig.hands[RIGHT].trigger = i % period == 0;
            rig.step(world, &mut events);
            log.extend(events.iter().map(|e| (world.now_us(), *e)));
        }
        log
    }

    fn fired(log: &[(i64, Event)]) -> Vec<i64> {
        log.iter()
            .filter(|(_, e)| matches!(e, Event::GunFired { .. }))
            .map(|(t, _)| *t)
            .collect()
    }

    /// Somewhere ahead to aim at, clear of the turret.
    const AHEAD: Vec3 = Vec3::new(1_200, 1_100, -3_000);

    #[test]
    fn holding_the_trigger_fires_once() {
        let hand = Vec3::new(250, 1_100, -300);
        let (mut world, mut rig) = armed(PropKind::Pistol, real_time(), hand, AHEAD);
        rig.hands[RIGHT].trigger = true;
        let events = rig.hold(&mut world, 200);
        assert_eq!(count(&events, |e| matches!(e, Event::GunFired { .. })), 1);
        assert_eq!(world.props()[0].gun.shots_left, 7);
    }

    #[test]
    fn a_pistol_fires_eight_times_then_clicks() {
        let hand = Vec3::new(250, 1_100, -300);
        let (mut world, mut rig) = armed(PropKind::Pistol, real_time(), hand, AHEAD);
        // A pull every 30 ticks (250 ms at real time): past the 150 ms cooldown.
        let log = pull_repeatedly(&mut world, &mut rig, 30, 30 * 10);
        assert_eq!(fired(&log).len(), 8);
        let clicks = count(&log.iter().map(|(_, e)| *e).collect::<Vec<_>>(), |e| {
            matches!(e, Event::GunClicked { .. })
        });
        assert_eq!(clicks, 2);
        assert_eq!(world.props()[0].gun.shots_left, 0);
    }

    #[test]
    fn the_cooldown_is_in_world_time() {
        let hand = Vec3::new(250, 1_100, -300);
        // A pull every 20 ticks (167 ms of real time): past the 150 ms cooldown at real time,
        // but in slow time a shot's 80 ms burst and the trickle after it take far longer.
        let (mut world, mut rig) = armed(PropKind::Pistol, real_time(), hand, AHEAD);
        assert_eq!(
            fired(&pull_repeatedly(&mut world, &mut rig, 20, 100)).len(),
            5
        );
        let slow = WorldTunables::default();
        let (mut world, mut rig) = armed(PropKind::Pistol, slow, hand, AHEAD);
        // Standing still, the 150 ms cooldown takes about 290 ticks: the pull at tick 300 is the
        // first to fire again.
        let shots = fired(&pull_repeatedly(&mut world, &mut rig, 20, 400));
        assert_eq!(shots.len(), 2, "{shots:?}");
        let cooldown = i64::from(slow.guns.pistol.cooldown_us);
        for pair in shots.windows(2) {
            assert!(pair[1] - pair[0] >= cooldown, "{shots:?}");
        }
    }

    #[test]
    fn an_smg_pull_fires_a_burst_of_three_over_world_time() {
        let hand = Vec3::new(250, 1_100, -300);
        let t = WorldTunables::default();
        let (mut world, mut rig) = armed(PropKind::Smg, t, hand, AHEAD);
        // One pull, standing still in slow time. Each round buys its own burst of world time, so
        // the burst plays out within 20 ticks (a sixth of a second); without that, the third round
        // would wait about 2 s of real time for the world to reach it.
        let log = pull_repeatedly(&mut world, &mut rig, 10_000, 20);
        assert_eq!(fired(&log).len(), 3, "{log:?}");
        assert_eq!(world.props()[0].gun.shots_left, 2, "one burst used");
        // The rounds left 70 ms of world time apart, exactly: compare the bullets' ages.
        let mut ages: Vec<_> = world
            .bullets()
            .iter()
            .filter(|b| b.alive)
            .map(|b| b.age_us)
            .collect();
        ages.sort_unstable();
        let gap = i64::from(t.guns.smg.burst_interval_us);
        assert_eq!(ages.len(), 3);
        assert_eq!((ages[1] - ages[0], ages[2] - ages[1]), (gap, gap));
        // And that's the burst: no more rounds without another pull.
        rig.hands[RIGHT].trigger = false;
        let later = rig.hold(&mut world, 300);
        assert_eq!(count(&later, |e| matches!(e, Event::GunFired { .. })), 0);
    }

    #[test]
    fn a_shotgun_blast_is_six_pellets_in_the_fixed_pattern() {
        let hand = Vec3::new(250, 1_100, -300);
        let t = WorldTunables::default();
        let (mut world, mut rig) = armed(PropKind::Shotgun, t, hand, AHEAD);
        rig.hands[RIGHT].trigger = true;
        let mut events = World::new_event_buffer();
        rig.step(&mut world, &mut events);
        assert_eq!(
            events,
            [Event::GunFired {
                hand: Hand::Right,
                prop: 0
            }]
        );
        assert_eq!(world.live_bullets(), 6);
        let frame = world.hand(Hand::Right).frame;
        let mut want = [Vec3::ZERO; MAX_PELLETS];
        round_velocities(&t.guns.shotgun, &frame, &mut want);
        let got: Vec<_> = world
            .bullets()
            .iter()
            .filter(|b| b.alive)
            .map(|b| (b.owner, b.origin, b.velocity))
            .collect();
        let muzzle = muzzle(&t.guns.shotgun, &frame);
        let want: Vec<_> = want.iter().map(|v| (Team::Player, muzzle, *v)).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn firing_throwing_and_punching_each_buy_a_burst() {
        let burst = WorldTunables::default().time.burst_world_us;
        let after_one_tick = burst - TICK;
        // Firing.
        let hand = Vec3::new(250, 1_100, -300);
        let (mut world, mut rig) = armed(PropKind::Pistol, WorldTunables::default(), hand, AHEAD);
        let before = world.now_us();
        rig.hands[RIGHT].trigger = true;
        rig.hold(&mut world, 1);
        assert_eq!(
            world.now_us() - before,
            i64::from(TICK),
            "a burst at real speed"
        );
        assert_eq!(world.clock().model().pending_burst_us(), after_one_tick);
        // Throwing.
        let (world, _, _) = throw(
            WorldTunables::default(),
            hand,
            Vec3::new(0, 0, -3_000),
            Vec3::ZERO,
        );
        assert_eq!(world.clock().model().pending_burst_us(), after_one_tick);
        // Punching.
        let (world, hit) = punch_at(3_000, None);
        assert!(hit);
        assert_eq!(world.clock().model().pending_burst_us(), after_one_tick);
    }

    /// The turret 70 cm in front at chest height; the right hand starts 10 cm in front of the
    /// body and moves at `mm_s` towards it for up to 60 ticks. With `bat_stop`, it holds a bat
    /// pointing forward and stops at that z. Returns the world as of the tick of the punch (or the
    /// end) and whether it hit.
    fn punch_at(mm_s: i32, bat_stop: Option<i32>) -> (World, bool) {
        punch_from(-100, mm_s, bat_stop)
    }

    /// [`punch_at`] with the hand starting at `start_z`.
    fn punch_from(start_z: i32, mm_s: i32, bat_stop: Option<i32>) -> (World, bool) {
        let start = Vec3::new(0, 1_200, start_z);
        let mut level = room_with(&[(PropKind::Bat, start, Vec3::new(0, 0, -1))]);
        level.turret = Some(Vec3::new(0, 1_400, -700));
        let mut world = World::new(level, WorldTunables::default());
        let mut rig = Rig::new();
        rig.pos[RIGHT] = start;
        rig.hands[RIGHT].grip = bat_stop.is_some();
        rig.hold(&mut world, 10);
        assert_eq!(world.hand(Hand::Right).held.is_some(), bat_stop.is_some());
        let stop_z = bat_stop.unwrap_or(-1_000);
        let mut events = World::new_event_buffer();
        for k in 1..=60 {
            let moved = i64::from(mm_s) * i64::from(TICK) * k / 1_000_000;
            let z = (start.z - i32::try_from(moved).unwrap()).max(stop_z);
            rig.pos[RIGHT] = Vec3::new(start.x, start.y, z);
            rig.step(&mut world, &mut events);
            if events
                .iter()
                .any(|e| matches!(e, Event::TargetPunched { .. }))
            {
                assert!(
                    matches!(
                        events[..],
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
                    "{events:?}"
                );
                assert!(!world.foe_alive(Foe::Turret));
                return (world, true);
            }
        }
        assert!(world.foe_alive(Foe::Turret));
        (world, false)
    }

    #[test]
    fn a_punch_hits_above_the_minimum_speed_only() {
        let (world, hit) = punch_at(3_000, None);
        assert!(hit);
        // Fist range is the turret's 150 mm radius plus the fist's 50.
        let z = world.hand(Hand::Right).frame.pos.z;
        assert!((-525..=-500).contains(&z), "hit on first contact: {z}");
        // 1 m/s: the hand goes right into the turret and nothing happens.
        let (world, hit) = punch_at(1_000, None);
        assert!(!hit);
        assert!(world.hand(Hand::Right).frame.pos.z <= -550, "it went in");
    }

    #[test]
    fn a_swung_bat_hits_with_its_tip() {
        // The hand stops at z = -300, 250 mm short of fist range; the bat's tip reaches.
        let (world, hit) = punch_at(3_000, Some(-300));
        assert!(hit);
        assert_eq!(world.hand(Hand::Right).held, Some(0));
        let (_, slow) = punch_at(1_000, Some(-300));
        assert!(!slow);
    }

    /// Runs until the turret is destroyed or `ticks` pass; returns all events.
    fn until_destroyed(world: &mut World, rig: &Rig, ticks: usize) -> Vec<Event> {
        let mut events = World::new_event_buffer();
        let mut all = Vec::new();
        for _ in 0..ticks {
            rig.step(world, &mut events);
            all.extend_from_slice(&events);
            if !world.foe_alive(Foe::Turret) {
                break;
            }
        }
        all
    }

    #[test]
    fn a_pistol_shot_destroys_the_turret_and_it_stops_firing() {
        let hand = Vec3::new(200, 1_300, -300);
        let level = LevelDesc::test_room();
        let body = level.turret.unwrap() - Vec3::new(0, 250, 0);
        let (mut world, mut rig) = armed(PropKind::Pistol, real_time(), hand, body);
        rig.hands[RIGHT].trigger = true;
        let events = until_destroyed(&mut world, &rig, 120);
        let shot = events
            .iter()
            .position(|e| matches!(e, Event::TargetShot { .. }))
            .expect("hit");
        let Event::TargetShot { bullet, target, .. } = events[shot] else {
            unreachable!()
        };
        assert_eq!(target, Foe::Turret);
        assert_eq!(world.bullets()[bullet].owner, Team::Player);
        assert_eq!(
            events[shot + 1],
            Event::TargetDestroyed {
                target: Foe::Turret
            }
        );
        assert!(world.now_us() < 2_000_000, "before its first shot");
        // Ten seconds on, it has fired nothing.
        let later = rig.hold(&mut world, 1_200);
        assert_eq!(count(&later, |e| matches!(e, Event::TurretFired { .. })), 0);
        // Whereas left alone it fires every 2 s.
        let (mut calm, rig) = armed(PropKind::Pistol, real_time(), hand, body);
        let shots = rig.hold(&mut calm, 1_200);
        assert_eq!(count(&shots, |e| matches!(e, Event::TurretFired { .. })), 5);
    }

    #[test]
    fn a_thrown_gun_destroys_the_turret() {
        // Wind up from behind the shoulder: 6 m/s forward and 2 m/s up, released at z = -300.
        let v = Vec3::new(0, 2_000, -6_000);
        let from = Vec3::new(0, 950, 300);
        let level = room_with(&[(PropKind::Pistol, from, Vec3::new(0, 0, -1))]);
        let mut world = World::new(level, real_time());
        let mut rig = Rig::new();
        rig.pos[RIGHT] = from;
        rig.hands[RIGHT].grip = true;
        rig.hold(&mut world, 11);
        let mut events = World::new_event_buffer();
        for k in 1..=12 {
            rig.pos[RIGHT] = from + v.travel(i64::from(TICK) * k);
            rig.hands[RIGHT].grip = k < 12;
            rig.step(&mut world, &mut events);
        }
        assert!(events.contains(&Event::Threw {
            hand: Hand::Right,
            prop: 0
        }));
        let events = until_destroyed(&mut world, &rig, 120);
        let hit = events
            .iter()
            .position(|e| matches!(e, Event::TargetHitByProp { .. }))
            .expect("hit");
        assert!(matches!(
            events[hit],
            Event::TargetHitByProp {
                prop: 0,
                target: Foe::Turret,
                ..
            }
        ));
        assert_eq!(
            events[hit + 1],
            Event::TargetDestroyed {
                target: Foe::Turret
            }
        );
        // It drops away, harmless.
        assert!(matches!(world.props()[0].state, PropState::Falling(_)));
        let later = rig.hold(&mut world, 1_200);
        assert_eq!(count(&later, |e| matches!(e, Event::TurretFired { .. })), 0);
    }

    #[test]
    fn a_held_prop_blocks_a_bullet() {
        held_prop_blocks(PropKind::Bat, 50);
        // A pistol, held the same way, snaps to its grip: its axis 30 mm above the line of fire,
        // so the bullet meets it sqrt(55² − 30²) = 46 mm short of the axis.
        held_prop_blocks(PropKind::Pistol, 46);
    }

    /// `kind` held crosswise 40 cm in front of the face, in the turret's line of fire, stops a
    /// bullet `short` mm before its axis.
    fn held_prop_blocks(kind: PropKind, short: i32) {
        let guard = Vec3::new(0, 1_600, -400);
        let level = room_with(&[(kind, guard, Vec3::new(1, 0, 0))]);
        let mut world = World::new(level, real_time());
        let mut rig = Rig::new();
        rig.pos[RIGHT] = guard;
        rig.hands[RIGHT].forward = Vec3::new(1, 0, 0);
        rig.hands[RIGHT].grip = true;
        let mut events = World::new_event_buffer();
        let mut log = Vec::new();
        for _ in 0..600 {
            rig.step(&mut world, &mut events);
            log.extend_from_slice(&events);
            if events.iter().any(|e| {
                matches!(
                    e,
                    Event::BulletBlocked { .. }
                        | Event::PlayerHit { .. }
                        | Event::BulletHitWall { .. }
                )
            }) {
                break;
            }
        }
        let Some(Event::BulletBlocked { hand, prop, at, .. }) = log.last() else {
            panic!("{log:?}")
        };
        assert_eq!((*hand, *prop), (Hand::Right, 0));
        // It stopped on the prop's near side (the bat: radius 35 plus the bullet's 15).
        assert!((at.z - (guard.z - short)).abs() <= 2, "{kind:?}: {at:?}");
        assert!(matches!(
            world.props()[0].state,
            PropState::Held {
                hand: Hand::Right,
                ..
            }
        ));
    }

    #[test]
    fn steps_never_grow_the_event_buffer_in_a_worst_case_tick() {
        // A shotgun in each hand; the turret fills the bullet pool with slow bullets.
        let mut t = real_time();
        t.turret_period_us = 2_000;
        t.turret_bullet_speed_mm_s = 200;
        let rig = Rig::new();
        let x = Vec3::new(0, 0, -1);
        let level = room_with(&[
            (PropKind::Shotgun, rig.pos[LEFT], x),
            (PropKind::Shotgun, rig.pos[RIGHT], x),
        ]);
        let mut world = World::new(level, t);
        let mut rig = rig;
        rig.hands[LEFT].grip = true;
        rig.hands[RIGHT].grip = true;
        let mut events = World::new_event_buffer();
        let capacity = events.capacity();
        while world.live_bullets() < MAX_BULLETS {
            rig.step(&mut world, &mut events);
        }
        // Then one long tick: both shotguns fire into the full pool, and every bullet arrives.
        rig.hands[LEFT].trigger = true;
        rig.hands[RIGHT].trigger = true;
        let long = TickInput {
            tick_us: 30_000_000,
            ..rig.input()
        };
        world.step(&long, &mut events);
        assert_eq!(events.capacity(), capacity);
        assert!(events.len() <= MAX_EVENTS_PER_TICK);
        let refused = count(&events, |e| matches!(e, Event::BulletRefused));
        let hits = count(&events, |e| {
            matches!(
                e,
                Event::PlayerHit { .. } | Event::BulletBlocked { .. } | Event::BulletHitWall { .. }
            )
        });
        assert!(refused >= 2 * MAX_PELLETS, "{refused}");
        assert!(hits >= MAX_BULLETS, "{hits}");
        assert!(
            events.len() > MAX_BULLETS + 2 * MAX_PELLETS,
            "{}",
            events.len()
        );
    }

    /// A scripted session with hands: hovering over the table, grabbing, firing and throwing.
    fn scripted_hands(world: &mut World, ticks: usize, seed: u64) -> Vec<Event> {
        let mut rng = seed;
        let mut next = move || {
            rng = rng.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            i32::try_from(rng >> 54).unwrap() // 0..1024
        };
        let mut rig = Rig::new();
        let smg = world.props()[2].pos;
        let mut events = World::new_event_buffer();
        let mut all = Vec::new();
        for i in 0..ticks {
            let phase = i % 240;
            rig.pos[RIGHT] = if phase < 120 {
                smg + Vec3::new(next() % 41 - 20, 90, next() % 41 - 20)
            } else {
                // Swing up and away, fast.
                let k = i32::try_from(phase - 120).unwrap();
                smg + Vec3::new(0, 90 + 25 * k, -20 * k)
            };
            rig.hands[RIGHT].grip = phase < 200;
            rig.hands[RIGHT].trigger = i % 7 < 2;
            rig.eyes = standing() + Vec3::new(next() % 9 - 4, 0, 0);
            rig.step(world, &mut events);
            all.extend_from_slice(&events);
        }
        all
    }

    #[test]
    fn the_same_inputs_with_hands_give_bit_identical_state() {
        let make = || World::new(LevelDesc::test_room(), WorldTunables::default());
        let (mut a, mut b, mut c) = (make(), make(), make());
        let ea = scripted_hands(&mut a, 3_000, 7);
        let eb = scripted_hands(&mut b, 3_000, 7);
        scripted_hands(&mut c, 3_000, 8);
        for kind in [
            |e: &Event| matches!(e, Event::Grabbed { .. }),
            |e: &Event| matches!(e, Event::GunFired { .. }),
            |e: &Event| matches!(e, Event::Threw { .. } | Event::Dropped { .. }),
        ] {
            assert!(count(&ea, kind) > 0, "{ea:?}");
        }
        assert_eq!(a.digest(), b.digest());
        assert_eq!(a, b);
        assert_eq!(ea, eb);
        assert_ne!(a.digest(), c.digest());
    }

    #[test]
    fn the_digest_covers_props_hands_and_foes() {
        let mut world = World::new(LevelDesc::test_room(), WorldTunables::default());
        let rig = Rig::new();
        rig.hold(&mut world, 3);
        let base = world.digest();
        type Change = (&'static str, fn(&mut World));
        let changes: [Change; 9] = [
            ("a prop", |w| w.props[0].pos.x += 1),
            ("a gun's ammo", |w| w.props[0].gun.shots_left -= 1),
            ("a hand's frame", |w| w.hands[RIGHT].frame.pos.x += 1),
            ("a hand's track", |w| {
                w.hands[RIGHT].tracker.push(1, Vec3::ZERO)
            }),
            ("a hand's buttons", |w| w.hands[LEFT].grip = true),
            ("a foe", |w| w.turret_alive = false),
            ("real time", |w| w.real_us += 1),
            ("the eyes", |w| w.eyes.y += 1),
            ("a carried action", |w| w.carried_action = true),
        ];
        for (what, change) in changes {
            let mut w = world.clone();
            change(&mut w);
            assert_ne!(w.digest(), base, "{what}");
        }
        let mut w = world.clone();
        w.target_ids[2] = TargetId::Held(Hand::Left, 0);
        assert_ne!(w.digest(), base, "the targets' ids");
    }

    // ---- Review fixes: props let go inside boxes, and the gaps the review's mutants found ----

    use crate::fixed::DIR_ONE;

    /// Holds a `kind` at `at` in the right hand (real time), moves it at `vel` for 12 ticks and
    /// lets go on the 12th. Returns the world and each tick's events, from the release tick until
    /// the prop rests (at most 600 ticks).
    fn release_at(kind: PropKind, at: Vec3, vel: Vec3) -> (World, Vec<Vec<Event>>) {
        let level = room_with(&[(kind, at, Vec3::new(0, 0, -1))]);
        let mut world = World::new(level, real_time());
        let mut rig = Rig::new();
        rig.pos[RIGHT] = at;
        rig.hands[RIGHT].grip = true;
        rig.hold(&mut world, 12);
        assert_eq!(world.hand(Hand::Right).held, Some(0));
        let mut events = World::new_event_buffer();
        for k in 1..=12 {
            rig.pos[RIGHT] = at + vel.travel(i64::from(TICK) * k);
            rig.hands[RIGHT].grip = k < 12;
            rig.step(&mut world, &mut events);
        }
        let mut log = vec![events.clone()];
        for _ in 0..600 {
            if world.props()[0].state == PropState::Resting {
                break;
            }
            rig.step(&mut world, &mut events);
            log.push(events.clone());
        }
        (world, log)
    }

    /// The prop came to rest after at most one bounce, outside every box, at `rest_y`.
    fn settles_outside(world: &World, log: &[Vec<Event>], rest_y: i32) {
        let all: Vec<Event> = log.concat();
        assert!(
            count(&all, |e| matches!(e, Event::PropBounced { .. })) <= 1,
            "{all:?}"
        );
        assert_eq!(world.props()[0].state, PropState::Resting, "{all:?}");
        assert_eq!(
            count(&all, |e| matches!(e, Event::PropLanded { .. })),
            1,
            "{all:?}"
        );
        let p = world.props()[0];
        let r = world.tunables().props.shape(p.kind).radius_mm;
        for b in &world.level().boxes {
            assert!(!b.grown(r).contains(p.pos), "{:?} inside {b:?}", p.pos);
        }
        assert_eq!(p.pos.y, rest_y, "{:?}", p.pos);
        assert!(log.len() < 200, "settled quickly: {} ticks", log.len());
    }

    #[test]
    fn a_prop_let_go_inside_the_table_near_its_edge_falls_out_of_it() {
        // The mug ends 126 mm inside the table's near face (grown by its radius), below the top:
        // the shortest way out is towards the player. It falls to the floor.
        let at = Vec3::new(0, 600, -476);
        let (world, log) = release_at(PropKind::Mug, at, Vec3::new(0, -100, 0));
        assert!(log[0].contains(&Event::Dropped {
            hand: Hand::Right,
            prop: 0
        }));
        settles_outside(&world, &log, 51);
        assert_eq!(world.props()[0].pos.z, -349);
    }

    #[test]
    fn a_prop_let_go_deep_inside_the_table_falls_out_of_it() {
        let at = Vec3::new(0, 500, -746);
        let (world, log) = release_at(PropKind::Bottle, at, Vec3::new(0, -100, 0));
        settles_outside(&world, &log, 41);
        assert_eq!(
            world.props()[0].pos.z,
            -941,
            "out of the far side, the nearest"
        );
    }

    #[test]
    fn a_throw_from_just_inside_the_table_top_flies_up() {
        // Released 5 mm inside the top (grown by the bottle's radius, 790), moving up at 3 m/s.
        let at = Vec3::new(0, 785 - 300, -650);
        let (world, log) = release_at(PropKind::Bottle, at, Vec3::new(0, 3_000, 0));
        assert_eq!(
            log[0],
            [Event::Threw {
                hand: Hand::Right,
                prop: 0
            }]
        );
        // It goes up, comes down on the table, bounces once and lands on top.
        let top = log
            .iter()
            .flatten()
            .find_map(|e| match e {
                Event::PropBounced { at, .. } => Some(at.y),
                _ => None,
            })
            .expect("a bounce");
        assert_eq!(top, 791);
        settles_outside(&world, &log, 791);
    }

    #[test]
    fn throws_are_capped_at_the_maximum_speed() {
        let from = Vec3::new(250, 1_100, 1_500);
        let (world, events, _) = throw(real_time(), from, Vec3::new(0, 0, -30_000), Vec3::ZERO);
        assert!(events.contains(&Event::Threw {
            hand: Hand::Right,
            prop: 0
        }));
        let (f, _) = flight(&world, 0);
        let max = world.tunables().props.throw_max_speed_mm_s;
        assert!(
            (max - 10..=max).contains(&f.velocity.length()),
            "{:?}",
            f.velocity
        );
        assert!(f.velocity.z < -24_000, "{:?}", f.velocity);
    }

    #[test]
    fn letting_go_of_an_smg_mid_burst_ends_the_burst() {
        let hand = Vec3::new(250, 1_100, -300);
        let (mut world, mut rig) = armed(PropKind::Smg, WorldTunables::default(), hand, AHEAD);
        rig.hands[RIGHT].trigger = true;
        let mut events = World::new_event_buffer();
        rig.step(&mut world, &mut events);
        assert_eq!(world.props()[0].gun.burst_left, 2);
        rig.hands[RIGHT].grip = false;
        rig.step(&mut world, &mut events);
        assert!(events.contains(&Event::Dropped {
            hand: Hand::Right,
            prop: 0
        }));
        // Taken straight back, with the trigger still held: the rest of the burst never comes.
        rig.hands[RIGHT].grip = true;
        let later = rig.hold(&mut world, 300);
        assert_eq!(world.hand(Hand::Right).held, Some(0));
        assert_eq!(count(&later, |e| matches!(e, Event::GunFired { .. })), 0);
        assert_eq!(world.props()[0].gun.burst_left, 0);
    }

    #[test]
    fn only_thrown_props_kill_falling_ones_drop_through() {
        // A mug over the turret, let fall or thrown straight down at it.
        let above = Vec3::new(0, 2_500, -2_500);
        for (thrown, kills) in [(false, false), (true, true)] {
            let level = room_with(&[(PropKind::Mug, above, Vec3::new(1, 0, 0))]);
            let mut world = World::new(level, real_time());
            let flight = Flight {
                origin: above,
                velocity: Vec3::new(0, -1_000, 0),
                age_us: 0,
                bounced: false,
            };
            world.props[0].state = if thrown {
                PropState::Thrown(flight)
            } else {
                PropState::Falling(flight)
            };
            let events = Rig::new().hold(&mut world, 120);
            let hit = count(&events, |e| matches!(e, Event::TargetHitByProp { .. }));
            assert_eq!(hit == 1, kills, "thrown {thrown}: {events:?}");
            assert_eq!(world.foe_alive(Foe::Turret), !kills);
        }
    }

    #[test]
    fn a_thrown_bat_hits_with_its_length_not_just_its_middle() {
        // Thrown point first past the turret, its centre 300 mm to the side of the turret's axis:
        // farther than the bat's radius plus the turret's (185), within its length (565).
        let v = Vec3::new(0, 1_700, -6_000);
        let from = Vec3::new(300, 1_180, 300);
        let (mut world, events, _) = throw_kind(PropKind::Bat, real_time(), from, v, Vec3::ZERO);
        assert!(events.contains(&Event::Threw {
            hand: Hand::Right,
            prop: 0
        }));
        let mut rig = Rig::new();
        rig.pos[RIGHT] = from + v.travel(i64::from(TICK) * 12);
        let events = until_destroyed(&mut world, &rig, 120);
        assert!(
            events.iter().any(|e| matches!(
                e,
                Event::TargetHitByProp {
                    prop: 0,
                    target: Foe::Turret,
                    ..
                }
            )),
            "{events:?}"
        );
    }

    #[test]
    fn a_punch_is_swept_through_a_long_tick() {
        // One tick carries the fist from in front of the turret to behind it: it never ends a
        // tick inside, but its path went through.
        let mut level = room_with(&[]);
        level.turret = Some(Vec3::new(0, 1_400, -700));
        let mut world = World::new(level, WorldTunables::default());
        let mut rig = Rig::new();
        rig.pos[RIGHT] = Vec3::new(0, 1_200, -300);
        rig.hold(&mut world, 10);
        rig.pos[RIGHT].z = -1_100;
        let mut events = World::new_event_buffer();
        rig.step(&mut world, &mut events);
        let Some(Event::TargetPunched { at, .. }) = events.first() else {
            panic!("{events:?}")
        };
        assert!((-500..=-498).contains(&at.z), "first contact: {at:?}");
        assert!(!world.foe_alive(Foe::Turret));
    }

    #[test]
    fn a_hands_up_direction_places_the_muzzle() {
        // A pistol held upside down: the muzzle is 60 mm below the hand instead of above.
        let hand = Vec3::new(250, 1_100, -300);
        let aim = hand + Vec3::new(0, 0, -1_000);
        let (mut world, mut rig) = armed(PropKind::Pistol, real_time(), hand, aim);
        rig.hands[RIGHT].up = Vec3::new(0, -1, 0);
        rig.hands[RIGHT].trigger = true;
        rig.hold(&mut world, 1);
        let b = world.bullets().iter().find(|b| b.alive).expect("fired");
        assert_eq!(b.origin, hand + Vec3::new(0, -60, -160));
        assert_eq!(
            world.hand(Hand::Right).frame.right(),
            Vec3::new(-DIR_ONE, 0, 0)
        );
    }

    #[test]
    fn a_held_prop_sits_in_the_palm_and_turns_with_the_hand() {
        let hand = Vec3::new(0, 1_200, -300);
        let level = room_with(&[(
            PropKind::Bottle,
            hand + Vec3::new(0, 0, -70),
            Vec3::new(0, 0, -1),
        )]);
        let mut world = World::new(level, WorldTunables::default());
        let mut rig = Rig::new();
        rig.pos[RIGHT] = hand;
        rig.hands[RIGHT].grip = true;
        rig.hold(&mut world, 1);
        assert_eq!(world.hand(Hand::Right).held, Some(0));
        // Taken 70 mm off its centre, it moves to the hand and stays there, however the hand
        // moves...
        assert_eq!(world.props()[0].pos, hand);
        rig.pos[RIGHT] = hand + Vec3::new(100, 50, 0);
        rig.hold(&mut world, 1);
        assert_eq!(world.props()[0].pos, rig.pos[RIGHT]);
        // ...and turns: facing +x, it lies along x.
        rig.hands[RIGHT].forward = Vec3::new(1, 0, 0);
        rig.hold(&mut world, 1);
        let p = world.props()[0];
        assert_eq!(p.pos, rig.pos[RIGHT]);
        assert_eq!(p.axis, Vec3::new(DIR_ONE, 0, 0));
        assert_eq!(p.tip(&world.tunables().props), p.pos + Vec3::new(120, 0, 0));
    }

    #[test]
    fn a_landed_prop_lies_flat() {
        // Let go pointing down and ahead, straight down and level: it lands level, still facing
        // the way it did.
        for (axis, flat) in [
            (Vec3::new(3, -4, 0), Vec3::new(DIR_ONE, 0, 0)),
            (Vec3::new(0, -1, 0), Vec3::new(0, 0, -DIR_ONE)),
            (Vec3::new(0, 0, 1), Vec3::new(0, 0, DIR_ONE)),
        ] {
            let at = Vec3::new(1_500, 600, 1_500);
            let level = room_with(&[(PropKind::Pistol, at, axis)]);
            let mut world = World::new(level, real_time());
            world.props[0].state = PropState::Falling(Flight {
                origin: at,
                ..Flight::default()
            });
            Rig::new().hold(&mut world, 200);
            let p = world.props()[0];
            assert_eq!(p.state, PropState::Resting);
            assert!((p.axis - flat).length() <= 2, "{axis:?}: {:?}", p.axis);
        }
    }

    #[test]
    fn a_bat_is_held_by_its_handle_wherever_it_is_taken() {
        // Lying across the table (along x), taken by either end or the middle: it always points
        // ahead out of the hand, never off to one side.
        let hand = Vec3::new(0, 1_200, -300);
        for dx in [-350, 0, 350] {
            let level = room_with(&[(
                PropKind::Bat,
                hand + Vec3::new(dx, 0, 0),
                Vec3::new(1, 0, 0),
            )]);
            let mut world = World::new(level, WorldTunables::default());
            let mut rig = Rig::new();
            rig.pos[RIGHT] = hand;
            rig.hands[RIGHT].grip = true;
            rig.hold(&mut world, 1);
            assert_eq!(world.hand(Hand::Right).held, Some(0), "{dx}");
            let p = world.props()[0];
            assert_eq!(p.pos, hand + Vec3::new(0, 0, -300), "{dx}");
            assert_eq!(p.axis, Vec3::new(0, 0, -DIR_ONE), "{dx}");
        }
    }

    #[test]
    fn a_throw_keeps_the_swings_peak_speed_and_is_boosted() {
        // Let go 5 ticks (42 ms) after the hand stopped: the swing's speed still counts.
        let from = Vec3::new(250, 1_100, 1_000);
        let v = Vec3::new(0, 1_000, -3_000);
        let released = |tunables: WorldTunables, speed: Vec3| {
            let level = room_with(&[(PropKind::Mug, from, Vec3::new(0, 0, -1))]);
            let mut world = World::new(level, tunables);
            let mut rig = Rig::new();
            rig.pos[RIGHT] = from;
            rig.hands[RIGHT].grip = true;
            rig.hold(&mut world, 30);
            for k in 1..=12 {
                rig.pos[RIGHT] = from + speed.travel(i64::from(TICK) * k);
                rig.hold(&mut world, 1);
            }
            rig.hold(&mut world, 4);
            rig.hands[RIGHT].grip = false;
            rig.hold(&mut world, 1);
            flight(&world, 0)
        };
        let (f, lethal) = released(real_time(), v);
        assert!(lethal);
        let boosted = Vec3::new(0, 1_800, -7_500);
        assert!((f.velocity - boosted).length() <= 75, "{:?}", f.velocity);
        let mut t = real_time();
        t.props.throw_boost_permille = 1_000;
        t.props.throw_boost_up_permille = 1_000;
        let (f, _) = released(t, v);
        assert!((f.velocity - v).length() <= 30, "{:?}", f.velocity);
        // The hand's own speed decides, not the boosted one: 1.2 m/s is still a drop.
        let (f, lethal) = released(real_time(), Vec3::new(0, 0, -1_200));
        assert!(!lethal && f.velocity.length() <= 1_200, "{f:?}");
    }

    #[test]
    fn a_bounce_uses_the_velocity_at_contact_not_at_the_end_of_the_tick() {
        // A mug falls 950 mm onto the floor in 100 ms ticks: it hits 37% into the fifth tick.
        let at = Vec3::new(1_500, 1_000, 1_500);
        let level = room_with(&[(PropKind::Mug, at, Vec3::new(1, 0, 0))]);
        let mut world = World::new(level, real_time());
        world.props[0].state = PropState::Falling(Flight {
            origin: at,
            ..Flight::default()
        });
        let input = TickInput {
            tick_us: 100_000,
            ..Rig::new().input()
        };
        let mut events = World::new_event_buffer();
        for _ in 0..6 {
            world.step(&input, &mut events);
            if !events.is_empty() {
                break;
            }
        }
        assert!(
            matches!(events[..], [Event::PropBounced { .. }]),
            "{events:?}"
        );
        let (f, _) = flight(&world, 0);
        // 0.3 × sqrt(2 g h) = 0.3 × 4318 mm/s, to within the chord's error over the tick (the
        // contact time is read off the straight line between tick ends: 8 mm/s here). At the
        // end of the tick it would be 0.3 × 4905.
        assert!((f.velocity.y - 1_295).abs() <= 15, "{:?}", f.velocity);
        assert_eq!((f.velocity.x, f.velocity.z), (0, 0));
    }

    #[test]
    fn a_punch_reads_a_short_window_so_a_quick_jab_counts() {
        // From still, 26 mm short of fist range, at 3 m/s: contact on the third tick. Over 30 ms
        // the hand has covered 74 mm (2.2 m/s); over 60 ms it would read only 1.1 m/s and the
        // punch would land ticks later, deep inside.
        let (world, hit) = punch_from(-430, 3_000, None);
        assert!(hit);
        let z = world.hand(Hand::Right).frame.pos.z;
        assert_eq!(z, -504, "on first contact");
    }

    #[test]
    fn flight_ends_after_its_lifetime() {
        let mut t = real_time();
        t.props.flight_lifetime_us = 100_000;
        let at = Vec3::new(1_500, 2_500, 1_500);
        let level = room_with(&[(PropKind::Mug, at, Vec3::new(1, 0, 0))]);
        let mut world = World::new(level, t);
        world.props[0].state = PropState::Falling(Flight {
            origin: at,
            ..Flight::default()
        });
        let events = Rig::new().hold(&mut world, 14);
        // 100 ms of fall is 49 mm.
        let landed = Vec3::new(1_500, 2_451, 1_500);
        assert_eq!(
            events,
            [Event::PropLanded {
                prop: 0,
                at: landed
            }]
        );
        assert_eq!(world.props()[0].state, PropState::Resting);
        assert_eq!(world.props()[0].pos, landed);
    }

    #[test]
    fn a_destroyed_foe_cannot_be_punched_again() {
        let (mut world, hit) = punch_at(3_000, None);
        assert!(hit);
        // Swing back and forth through where it stood.
        let mut rig = Rig::new();
        let mut events = World::new_event_buffer();
        let mut all = Vec::new();
        for k in 0..64 {
            let phase = k % 32;
            let z = if phase < 16 {
                -500 - 25 * phase
            } else {
                -900 + 25 * (phase - 16)
            };
            rig.pos[RIGHT] = Vec3::new(0, 1_200, z);
            rig.step(&mut world, &mut events);
            all.extend_from_slice(&events);
        }
        assert!(all.is_empty(), "{all:?}");
    }

    #[test]
    fn a_flight_starting_inside_a_box_and_leaving_it_touches_nothing() {
        // Defence in depth behind the push-out on release: a flight that starts 5 mm inside the
        // table top (grown by the bottle's radius) moving up leaves without a contact.
        let inside = Vec3::new(0, 785, -650);
        let level = room_with(&[(PropKind::Bottle, inside, Vec3::new(1, 0, 0))]);
        let mut world = World::new(level, real_time());
        world.props[0].state = PropState::Thrown(Flight {
            origin: inside,
            velocity: Vec3::new(0, 3_000, 0),
            ..Flight::default()
        });
        let events = Rig::new().hold(&mut world, 3);
        assert!(events.is_empty(), "{events:?}");
        let (f, lethal) = flight(&world, 0);
        assert!(lethal && !f.bounced);
        assert!(world.props()[0].pos.y > 800, "{:?}", world.props()[0].pos);
    }
}
