//! Enemies: one kind of body in three variants (pistol, shotgun, fists), walking authored paths in
//! world time, and the state machine that decides when they aim, fire, charge and strike.
//!
//! ```text
//! Waiting ──spawn──▶ Entering ──▶ Advancing ──▶ (standoff) ─┬─ gun, ammo ──▶ Aiming ──▶ Firing ─┐
//!                     (doorway →    (the rest of             │                  ▲  telegraph  recover
//!                      first point)  the path)               │                  └──────────────┘
//!                                                            └─ fists, or empty ─▶ Charging ──▶ WindingUp
//!                                                                (an empty gun is dropped)  ▲         │
//!                                                                                           └─strike─┘
//! any state but Waiting ──killed──▶ Dead
//! ```
//!
//! - **Movement** is along straight legs at a fixed speed in world time, computed from the leg's
//!   start (`from + (to − from) × elapsed × speed / length`), not summed per tick, so it neither
//!   drifts nor stalls in slow time. Paths are authored; nothing path-finds at runtime.
//! - **The telegraph:** a gunman raises its arm on reaching its standoff and fires exactly
//!   `telegraph_us` of world time later; after a shot it recovers for `recover_us`, then raises
//!   its arm again. Every shot is preceded by a full telegraph. An empty gun is dropped and the
//!   enemy charges like a brawler.
//! - **Brawlers** charge at the player (running) until within `melee_range_mm`, wind up for
//!   `windup_us` and strike: the fist hits whatever of the player's head or torso is within reach
//!   at that moment. Then they charge again.
//! - **Cost:** transitions are timer compares, at most [`MAX_ENEMY_STEPS`] a tick (a backlog waits
//!   for the next tick; nothing is dropped). Re-planning (turning to face the player, re-aiming a
//!   charge) runs on a fixed world-time cadence, staggered by slot, not every tick.
//!
//! [`Enemy::next`] reports each transition as an [`Act`] at its exact world time; `world` does
//! what it implies (spawning bullets, dropping the gun, checking the strike).

use crate::fixed::{Frame, Vec3, DIR_ONE, US_PER_S};
use crate::prop::PropKind;
use crate::shape::Shape;
use crate::weapon::WeaponTunables;

/// The most enemies a level can have (the level has 9).
pub const MAX_ENEMIES: usize = 12;
/// The most enemies alive (spawned and not dead) at once in a level that doesn't say
/// (`LevelDesc::max_active`): a spawn waits for a free place.
pub const MAX_ACTIVE_ENEMIES: usize = 4;
/// The most enemies any level may have alive at once (`LevelDesc::max_active`; the stress level,
/// `LevelDesc::stress`, raises the cap to hold every enemy at once). The world's per-tick bounds
/// (bullet targets, the event budget) are sized for it; a level at the default cap only uses
/// [`MAX_ACTIVE_ENEMIES`] of that room.
pub const ACTIVE_ENEMY_CAPACITY: usize = MAX_ENEMIES;
/// The most state transitions one enemy makes in one tick.
pub const MAX_ENEMY_STEPS: usize = 8;

/// The three variants.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EnemyKind {
    /// Aims at the eyes.
    #[default]
    Pistol,
    /// Comes closer, aims at the chest.
    Shotgun,
    /// Runs at you and punches.
    Fists,
}

impl EnemyKind {
    /// The gun it carries, as a prop.
    #[must_use]
    pub fn gun(self) -> Option<PropKind> {
        match self {
            Self::Pistol => Some(PropKind::Pistol),
            Self::Shotgun => Some(PropKind::Shotgun),
            Self::Fists => None,
        }
    }
}

/// Every enemy constant. The bridge fills it from the tunables resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EnemyTunables {
    /// Walking along the path, in mm per world second.
    pub walk_speed_mm_s: i32,
    /// Charging at the player.
    pub run_speed_mm_s: i32,
    /// World µs from raising the arm to the shot: the player's warning.
    pub telegraph_us: u32,
    /// World µs after a shot before the arm goes up again. At least the gun's cooldown.
    pub recover_us: u32,
    /// World µs a brawler winds up before it strikes.
    pub windup_us: u32,
    /// A brawler stops charging this close to the player (horizontally, feet to eyes), in mm.
    pub melee_range_mm: i32,
    /// The fist's reach ahead of the shoulder when it strikes, and its radius, in mm.
    pub fist_reach_mm: i32,
    pub fist_radius_mm: i32,
    /// The body above the feet, in mm: the head sphere's centre and radius, the torso capsule's
    /// axis and radius, and the shoulder (the arm's root).
    pub head_height_mm: i32,
    pub head_radius_mm: i32,
    pub torso_bottom_mm: i32,
    pub torso_top_mm: i32,
    pub torso_radius_mm: i32,
    pub shoulder_mm: i32,
    /// The muzzle's distance ahead of the shoulder when aiming.
    pub arm_mm: i32,
    /// Enemy bullets, in mm/s: slow enough to read and dodge (player bullets are faster).
    pub bullet_speed_mm_s: i32,
    /// A shotgunner aims this far below the eyes (the chest).
    pub chest_drop_mm: i32,
    /// World µs between re-plans (facing the player, re-aiming a charge).
    pub replan_us: u32,
    /// A dead enemy's gun flies to the player in this much world time, however far it is...
    pub drop_flight_us: u32,
    /// ...to a point this far in front of the eyes (towards the gun) and this far below them,
    /// where a hand can catch it (mm).
    pub drop_ahead_mm: i32,
    pub drop_below_eyes_mm: i32,
    /// Rounds in an enemy's pistol: fewer than a full magazine, so it runs dry sooner.
    pub pistol_shots: u8,
}

impl Default for EnemyTunables {
    /// Starting values, to be tuned on the headset.
    fn default() -> Self {
        Self {
            walk_speed_mm_s: 1_400,
            run_speed_mm_s: 3_000,
            telegraph_us: 700_000,
            recover_us: 600_000,
            windup_us: 400_000,
            melee_range_mm: 650,
            fist_reach_mm: 550,
            fist_radius_mm: 120,
            head_height_mm: 1_650,
            head_radius_mm: 120,
            torso_bottom_mm: 900,
            torso_top_mm: 1_400,
            torso_radius_mm: 180,
            shoulder_mm: 1_450,
            arm_mm: 550,
            bullet_speed_mm_s: 4_000,
            chest_drop_mm: 500,
            replan_us: 100_000,
            drop_flight_us: 800_000, // The arc tops out about 0.8 m above the hand.
            drop_ahead_mm: 400,
            drop_below_eyes_mm: 400,
            pistol_shots: 5,
        }
    }
}

impl EnemyTunables {
    /// The same tunables with speeds and periods that would divide by zero or stall raised to
    /// something usable, and `recover_us` at least every gun's cooldown, so an enemy's pull is
    /// never refused for cooling.
    #[must_use]
    pub fn sanitized(self, guns: &WeaponTunables) -> Self {
        let cooldown = [guns.pistol, guns.shotgun, guns.smg]
            .iter()
            .map(|g| g.cooldown_us)
            .max()
            .unwrap_or(0);
        Self {
            walk_speed_mm_s: self.walk_speed_mm_s.max(1),
            run_speed_mm_s: self.run_speed_mm_s.max(1),
            recover_us: self.recover_us.max(cooldown),
            bullet_speed_mm_s: self.bullet_speed_mm_s.max(1),
            replan_us: self.replan_us.max(1),
            ..self
        }
    }
}

/// What an enemy is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EnemyState {
    /// Not in the level yet.
    #[default]
    Waiting,
    /// Walking in from its doorway to the first waypoint.
    Entering,
    /// Walking the rest of its path to its standoff point.
    Advancing,
    /// Arm raised: the shot comes at `fire_at_us` (world time). The telegraph.
    Aiming {
        fire_at_us: i64,
    },
    /// Just fired; recovering until `until_us`.
    Firing {
        until_us: i64,
    },
    /// Running at the player.
    Charging,
    /// Winding up a punch that lands at `strike_at_us`.
    WindingUp {
        strike_at_us: i64,
    },
    Dead,
}

/// A straight walk from `from` to `to`, starting at world time `start_us`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Leg {
    pub from: Vec3,
    pub to: Vec3,
    pub start_us: i64,
    pub speed_mm_s: i32,
}

impl Leg {
    #[must_use]
    pub fn new(from: Vec3, to: Vec3, start_us: i64, speed_mm_s: i32) -> Self {
        Self {
            from,
            to,
            start_us,
            speed_mm_s: speed_mm_s.max(1),
        }
    }

    /// The world time it reaches `to` (rounded up to a whole µs).
    #[must_use]
    pub fn arrival_us(&self) -> i64 {
        let len = i64::from((self.to - self.from).length());
        let speed = i64::from(self.speed_mm_s);
        self.start_us + (len * US_PER_S + speed - 1) / speed
    }

    /// Where it is at world time `at_us`: `from` before the start, `to` from the arrival on.
    #[must_use]
    pub fn pos_at(&self, at_us: i64) -> Vec3 {
        let elapsed = at_us - self.start_us;
        if elapsed <= 0 {
            return self.from;
        }
        if at_us >= self.arrival_us() {
            return self.to;
        }
        let len = i64::from((self.to - self.from).length());
        Vec3::lerp(
            self.from,
            self.to,
            elapsed * i64::from(self.speed_mm_s),
            len * US_PER_S,
        )
    }
}

/// A transition [`Enemy::next`] made, at its exact world time, for `world` to act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Act {
    /// It started a new leg (no event).
    Moved,
    /// It raised its arm: it fires at `fire_at_us`.
    Telegraph { fire_at_us: i64 },
    /// It fires now (at `at_us`): pull its gun's trigger.
    Fire { at_us: i64 },
    /// Its gun is empty: drop it. It charges from `at_us`.
    OutOfAmmo { at_us: i64 },
    /// It started winding up a punch that lands at `strike_at_us`.
    Windup { strike_at_us: i64 },
    /// Its punch lands now (at `at_us`): check what the fist reaches.
    Strike { at_us: i64 },
}

/// One enemy. Slot `i` of the world's enemies is the level's enemy `i`, for its whole life.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Enemy {
    pub kind: EnemyKind,
    pub state: EnemyState,
    /// Its feet, in mm.
    pub pos: Vec3,
    /// Which way it faces: horizontal, of length [`DIR_ONE`].
    pub facing: Vec3,
    /// The prop index of the gun it carries, if any.
    pub gun: Option<usize>,
    /// The leg it is walking or running (or last walked).
    pub leg: Leg,
    /// The index in its path of the leg's end.
    pub waypoint: usize,
    /// World µs of its next re-plan.
    pub next_plan_us: i64,
}

impl Enemy {
    /// An enemy not yet in the level, standing (hidden) in its doorway, carrying `gun`.
    #[must_use]
    pub fn waiting(kind: EnemyKind, gun: Option<usize>, doorway: Vec3) -> Self {
        Self {
            kind,
            state: EnemyState::Waiting,
            pos: doorway,
            facing: Vec3::new(0, 0, DIR_ONE),
            gun,
            leg: Leg::new(doorway, doorway, 0, 1),
            waypoint: 0,
            next_plan_us: 0,
        }
    }

    /// Comes in at its doorway at world time `at_us` and starts walking its path. `slot` staggers
    /// its re-plans against the others'.
    pub fn spawn(&mut self, at_us: i64, path: &[Vec3], slot: usize, t: &EnemyTunables) {
        let first = path.first().copied().unwrap_or(self.pos);
        self.state = EnemyState::Entering;
        self.waypoint = 0;
        self.leg = Leg::new(self.pos, first, at_us, t.walk_speed_mm_s);
        self.face_toward(first);
        let slot = i64::try_from(slot % MAX_ENEMIES).unwrap_or(0);
        let max = i64::try_from(MAX_ENEMIES).unwrap_or(1);
        self.next_plan_us = at_us + i64::from(t.replan_us) * slot / max;
    }

    /// In the level and alive: a target, and moving or attacking.
    #[must_use]
    pub fn is_active(&self) -> bool {
        !matches!(self.state, EnemyState::Waiting | EnemyState::Dead)
    }

    /// Makes the next transition that is due by world time `now_us`, if any, and says what it was.
    /// `eyes` is the player's eyes, `ammo` the trigger pulls left in its gun. Call until `None`
    /// (at most [`MAX_ENEMY_STEPS`] times a tick).
    pub fn next(
        &mut self,
        now_us: i64,
        path: &[Vec3],
        eyes: Vec3,
        ammo: u8,
        t: &EnemyTunables,
    ) -> Option<Act> {
        match self.state {
            EnemyState::Waiting | EnemyState::Dead => None,
            EnemyState::Entering | EnemyState::Advancing => {
                let arrive = self.leg.arrival_us();
                if arrive > now_us {
                    return None;
                }
                self.pos = self.leg.to;
                let next = self.waypoint + 1;
                if let Some(&to) = path.get(next) {
                    self.waypoint = next;
                    self.leg = Leg::new(self.pos, to, arrive, t.walk_speed_mm_s);
                    self.state = EnemyState::Advancing;
                    self.face_toward(to);
                    return Some(Act::Moved);
                }
                Some(self.attack(arrive, eyes, ammo, t))
            }
            EnemyState::Aiming { fire_at_us } => {
                if fire_at_us > now_us {
                    return None;
                }
                self.face_toward(eyes);
                self.state = EnemyState::Firing {
                    until_us: fire_at_us + i64::from(t.recover_us),
                };
                Some(Act::Fire { at_us: fire_at_us })
            }
            EnemyState::Firing { until_us } => {
                if until_us > now_us {
                    return None;
                }
                Some(self.attack(until_us, eyes, ammo, t))
            }
            EnemyState::Charging => {
                let arrive = self.leg.arrival_us();
                if arrive > now_us {
                    return None;
                }
                self.pos = self.leg.to;
                self.face_toward(eyes);
                let strike_at_us = arrive + i64::from(t.windup_us);
                self.state = EnemyState::WindingUp { strike_at_us };
                Some(Act::Windup { strike_at_us })
            }
            EnemyState::WindingUp { strike_at_us } => {
                if strike_at_us > now_us {
                    return None;
                }
                self.charge(strike_at_us, eyes, t);
                Some(Act::Strike {
                    at_us: strike_at_us,
                })
            }
        }
    }

    /// At its standoff (or done recovering) at world time `at_us`: aim if it has a loaded gun,
    /// drop an empty one and charge, or (fists) charge.
    fn attack(&mut self, at_us: i64, eyes: Vec3, ammo: u8, t: &EnemyTunables) -> Act {
        if self.gun.is_some() && ammo > 0 {
            self.face_toward(eyes);
            let fire_at_us = at_us + i64::from(t.telegraph_us);
            self.state = EnemyState::Aiming { fire_at_us };
            return Act::Telegraph { fire_at_us };
        }
        self.charge(at_us, eyes, t);
        if self.gun.is_some() {
            Act::OutOfAmmo { at_us }
        } else {
            Act::Moved
        }
    }

    /// Starts running at world time `at_us` from where it stands to melee range of `eyes`.
    fn charge(&mut self, at_us: i64, eyes: Vec3, t: &EnemyTunables) {
        self.state = EnemyState::Charging;
        let to = approach(self.pos, eyes, t.melee_range_mm);
        self.leg = Leg::new(self.pos, to, at_us, t.run_speed_mm_s);
        self.face_toward(eyes);
    }

    /// Turns to face `at` (horizontally); a point straight above or below keeps the facing.
    fn face_toward(&mut self, at: Vec3) {
        let flat = Vec3::new(at.x - self.pos.x, 0, at.z - self.pos.z);
        let v = flat.with_length(DIR_ONE);
        if v != Vec3::ZERO {
            self.facing = v;
        }
    }

    /// The fixed-cadence decisions, if one is due by `now_us`: face the player while aiming or
    /// recovering (not while winding up: a punch is committed, so leaning away dodges it), and
    /// re-aim a charge at where the player is now.
    pub fn replan(&mut self, now_us: i64, eyes: Vec3, t: &EnemyTunables) {
        if now_us < self.next_plan_us || !self.is_active() {
            return;
        }
        let period = i64::from(t.replan_us);
        self.next_plan_us += ((now_us - self.next_plan_us) / period + 1) * period;
        match self.state {
            EnemyState::Aiming { .. } | EnemyState::Firing { .. } => self.face_toward(eyes),
            EnemyState::Charging => {
                self.pos = self.leg.pos_at(now_us);
                self.charge(now_us, eyes, t);
            }
            _ => {}
        }
    }

    /// Moves it to where it is at world time `now_us`.
    pub fn place(&mut self, now_us: i64) {
        if matches!(
            self.state,
            EnemyState::Entering | EnemyState::Advancing | EnemyState::Charging
        ) {
            self.pos = self.leg.pos_at(now_us);
        }
    }

    /// Where it will be at world time `at_us` if nothing changes its plan: exact along its path,
    /// along its current leg while charging, where it stands otherwise. For aim-bots.
    #[must_use]
    pub fn predict(&self, at_us: i64, path: &[Vec3]) -> Vec3 {
        match self.state {
            EnemyState::Entering | EnemyState::Advancing => {
                let mut leg = self.leg;
                let mut wp = self.waypoint;
                loop {
                    let arrive = leg.arrival_us();
                    if at_us <= arrive {
                        return leg.pos_at(at_us);
                    }
                    let Some(&to) = path.get(wp + 1) else {
                        return leg.to;
                    };
                    wp += 1;
                    leg = Leg::new(leg.to, to, arrive, leg.speed_mm_s);
                }
            }
            EnemyState::Charging => self.leg.pos_at(at_us),
            _ => self.pos,
        }
    }

    /// Its head sphere and torso capsule.
    #[must_use]
    pub fn shapes(&self, t: &EnemyTunables) -> [Shape; 2] {
        let up = |mm: i32| self.pos + Vec3::new(0, mm, 0);
        [
            Shape::Sphere {
                center: up(t.head_height_mm),
                radius: t.head_radius_mm,
            },
            Shape::Capsule {
                a: up(t.torso_bottom_mm),
                b: up(t.torso_top_mm),
                radius: t.torso_radius_mm,
            },
        ]
    }

    /// The point `ahead` mm in front of its shoulder.
    fn ahead_of_shoulder(&self, ahead: i32, t: &EnemyTunables) -> Vec3 {
        self.pos + Vec3::new(0, t.shoulder_mm, 0) + self.facing.scale(ahead.into(), DIR_ONE.into())
    }

    /// Its muzzle when aiming: the arm's length ahead of the shoulder.
    #[must_use]
    pub fn muzzle(&self, t: &EnemyTunables) -> Vec3 {
        self.ahead_of_shoulder(t.arm_mm, t)
    }

    /// Where its fist lands when it strikes.
    #[must_use]
    pub fn fist(&self, t: &EnemyTunables) -> Vec3 {
        self.ahead_of_shoulder(t.fist_reach_mm, t)
    }

    /// Where it holds its gun: at the muzzle while aiming or firing, at the hip otherwise.
    #[must_use]
    pub fn gun_point(&self, t: &EnemyTunables) -> Vec3 {
        match self.state {
            EnemyState::Aiming { .. } | EnemyState::Firing { .. } => self.muzzle(t),
            _ => self.pos + Vec3::new(0, 1_000, 0) + self.facing.scale(250, DIR_ONE.into()),
        }
    }

    /// What it aims at: the eyes, or the chest for a shotgun.
    #[must_use]
    pub fn aim_point(&self, eyes: Vec3, t: &EnemyTunables) -> Vec3 {
        match self.kind {
            EnemyKind::Shotgun => eyes - Vec3::new(0, t.chest_drop_mm, 0),
            EnemyKind::Pistol | EnemyKind::Fists => eyes,
        }
    }
}

/// A frame at `from` whose forward points at `to` and whose up is as near world up as a frame
/// perpendicular to it can be: how an enemy holds its gun to fire at `to`.
#[must_use]
pub fn aim_frame(from: Vec3, to: Vec3) -> Frame {
    let forward = (to - from).with_length(DIR_ONE);
    // World up, less its part along forward (Gram-Schmidt), rescaled.
    let up = Vec3::new(0, DIR_ONE, 0) - forward.scale(forward.y.into(), DIR_ONE.into());
    Frame::new(from, forward, up)
}

/// Where a brawler at `from` runs to: `range` mm short of `eyes`, horizontally, on its own floor.
/// Already that close, it stays.
fn approach(from: Vec3, eyes: Vec3, range: i32) -> Vec3 {
    let flat = Vec3::new(eyes.x - from.x, 0, eyes.z - from.z);
    let dist = flat.length();
    if dist <= range {
        return from;
    }
    from + flat.with_length(dist - range)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t() -> EnemyTunables {
        EnemyTunables::default()
    }

    /// An enemy of `kind` spawned at world time 0 in a doorway at (0, 0, -6000), walking 2 m
    /// towards the player then 1 m to the side, to a standoff at (1000, 0, -4000).
    fn walker(kind: EnemyKind) -> (Enemy, Vec<Vec3>) {
        let path = vec![Vec3::new(0, 0, -4_000), Vec3::new(1_000, 0, -4_000)];
        let mut e = Enemy::waiting(kind, kind.gun().map(|_| 0), Vec3::new(0, 0, -6_000));
        e.spawn(0, &path, 0, &t());
        (e, path)
    }

    const EYES: Vec3 = Vec3::new(0, 1_600, 0);

    /// Steps `e` to `now`: every due transition, a re-plan, then placing. Returns the acts.
    fn advance(e: &mut Enemy, path: &[Vec3], now: i64, ammo: u8) -> Vec<Act> {
        let mut acts = Vec::new();
        for _ in 0..MAX_ENEMY_STEPS {
            match e.next(now, path, EYES, ammo, &t()) {
                Some(a) => acts.push(a),
                None => break,
            }
        }
        e.replan(now, EYES, &t());
        e.place(now);
        acts
    }

    #[test]
    fn kinds_carry_their_guns() {
        assert_eq!(EnemyKind::Pistol.gun(), Some(PropKind::Pistol));
        assert_eq!(EnemyKind::Shotgun.gun(), Some(PropKind::Shotgun));
        assert_eq!(EnemyKind::Fists.gun(), None);
    }

    #[test]
    fn a_leg_is_exact_in_world_time() {
        let leg = Leg::new(Vec3::new(0, 0, 0), Vec3::new(3_000, 0, 4_000), 1_000, 1_000);
        // 5 m at 1 m/s: 5 s.
        assert_eq!(leg.arrival_us(), 1_000 + 5_000_000);
        assert_eq!(leg.pos_at(0), leg.from, "before it starts");
        assert_eq!(leg.pos_at(1_000 + 2_500_000), Vec3::new(1_500, 0, 2_000));
        assert_eq!(leg.pos_at(1_000 + 5_000_000), leg.to);
        assert_eq!(leg.pos_at(i64::MAX / 2), leg.to, "and stays");
        // A tiny step of world time moves it a tiny, exact amount: 250 µs at 1 m/s is 0.25 mm,
        // and 4000 of them add up to exactly 1 m.
        assert_eq!(leg.pos_at(1_000 + 250), leg.from);
        assert_eq!(leg.pos_at(1_000 + 1_000_000), Vec3::new(600, 0, 800));
        // A zero-length leg has arrived when it starts.
        let still = Leg::new(leg.to, leg.to, 7, 1_000);
        assert_eq!(still.arrival_us(), 7);
    }

    #[test]
    fn an_enemy_walks_its_path_in_world_time() {
        let (mut e, path) = walker(EnemyKind::Pistol);
        assert_eq!(e.state, EnemyState::Entering);
        assert!(e.is_active());
        let speed = i64::from(t().walk_speed_mm_s);
        // Half way along the first leg.
        let half = 1_000 * US_PER_S / speed;
        advance(&mut e, &path, half, 5);
        assert_eq!(e.pos, Vec3::new(0, 0, -5_000));
        assert_eq!(e.facing, Vec3::new(0, 0, DIR_ONE), "facing along the leg");
        // Then round the corner, 500 mm along the second leg.
        let corner = 2_000 * US_PER_S / speed + 1;
        let acts = advance(&mut e, &path, corner + 500 * US_PER_S / speed, 5);
        assert_eq!(acts, [Act::Moved]);
        assert_eq!(e.state, EnemyState::Advancing);
        assert!(
            (e.pos - Vec3::new(500, 0, -4_000)).length() <= 1,
            "{:?}",
            e.pos
        );
        assert_eq!(e.facing, Vec3::new(DIR_ONE, 0, 0));
        // `predict` agrees with where it goes.
        let (mut f, _) = walker(EnemyKind::Pistol);
        for at in [0, half, corner, corner + 400_000, 10 * US_PER_S] {
            let want = f.predict(at, &path);
            let mut g = f;
            advance(&mut g, &path, at, 5);
            assert_eq!(g.pos, want, "at {at}");
        }
        // In slow time (a few hundred µs of world time a tick) it barely moves.
        advance(&mut f, &path, 250, 5);
        assert_eq!(f.pos, Vec3::new(0, 0, -6_000));
    }

    #[test]
    fn the_telegraph_precedes_every_shot_by_its_full_length() {
        let (mut e, path) = walker(EnemyKind::Pistol);
        let tun = t();
        let arrive = e.predict(0, &path); // Placeholder use; the arrival time comes from walking.
        let _ = arrive;
        // Walk to the standoff a world µs at a time near the end, to find the exact arrival.
        let mut log = Vec::new();
        let mut now = 0;
        while log.len() < 6 && now < 30 * US_PER_S {
            now += 10_000;
            for a in advance(&mut e, &path, now, 3) {
                log.push((now, a));
            }
        }
        let telegraphs: Vec<i64> = log
            .iter()
            .filter_map(|(_, a)| match a {
                Act::Telegraph { fire_at_us } => Some(*fire_at_us),
                _ => None,
            })
            .collect();
        let fires: Vec<i64> = log
            .iter()
            .filter_map(|(_, a)| match a {
                Act::Fire { at_us } => Some(*at_us),
                _ => None,
            })
            .collect();
        assert!(fires.len() >= 2, "{log:?}");
        // Each shot fires exactly at the time its telegraph announced, and the telegraph came at
        // least `telegraph_us` earlier (in the tick the arm went up).
        for (k, &at) in fires.iter().enumerate() {
            assert_eq!(telegraphs[k], at);
            let raised = log
                .iter()
                .find(|(_, a)| *a == Act::Telegraph { fire_at_us: at })
                .unwrap()
                .0;
            assert!(
                at - raised + 10_000 >= i64::from(tun.telegraph_us),
                "{log:?}"
            );
        }
        // Between shots: recover, then a full telegraph.
        let gap = fires[1] - fires[0];
        assert_eq!(gap, i64::from(tun.recover_us + tun.telegraph_us));
        // While aiming it faces the player.
        assert!(matches!(
            e.state,
            EnemyState::Aiming { .. } | EnemyState::Firing { .. }
        ));
        let to_player = Vec3::new(-1_000, 0, 4_000).with_length(DIR_ONE);
        assert!((e.facing - to_player).length() <= 2, "{:?}", e.facing);
    }

    #[test]
    fn an_empty_gun_is_dropped_and_the_enemy_charges() {
        let (mut e, path) = walker(EnemyKind::Shotgun);
        // At its standoff (3 m in at 1.4 m/s: 2.14 s) with no ammo left.
        let acts = advance(&mut e, &path, 2_200_000, 0);
        assert!(
            matches!(acts[..], [Act::Moved, Act::OutOfAmmo { .. }]),
            "{acts:?}"
        );
        assert_eq!(e.state, EnemyState::Charging);
    }

    #[test]
    fn a_brawler_charges_winds_up_and_strikes() {
        let (mut e, path) = walker(EnemyKind::Fists);
        let tun = t();
        let mut log = Vec::new();
        let mut now = 0;
        while now < 20 * US_PER_S {
            now += 8_333;
            for a in advance(&mut e, &path, now, 0) {
                log.push((now, a));
            }
            if log.iter().any(|(_, a)| matches!(a, Act::Strike { .. })) {
                break;
            }
        }
        let windup = log
            .iter()
            .find_map(|(_, a)| match a {
                Act::Windup { strike_at_us } => Some(*strike_at_us),
                _ => None,
            })
            .expect("a windup");
        let strike = log
            .iter()
            .find_map(|(_, a)| match a {
                Act::Strike { at_us } => Some(*at_us),
                _ => None,
            })
            .expect("a strike");
        assert_eq!(windup, strike);
        // It stopped within melee range of the player, facing them, and its fist reaches the eyes'
        // column.
        let flat = Vec3::new(e.pos.x - EYES.x, 0, e.pos.z - EYES.z).length();
        assert!((flat - tun.melee_range_mm).abs() <= 2, "{flat}");
        let fist = e.fist(&tun);
        assert_eq!(fist.y, tun.shoulder_mm);
        let reach = Vec3::new(fist.x, 0, fist.z).length();
        assert!(
            (reach - (tun.melee_range_mm - tun.fist_reach_mm)).abs() <= 2,
            "{reach}"
        );
        // It ran: from the standoff (1000, -4000) to 650 mm short of the player is about 3.47 m
        // at 3 m/s.
        assert!(matches!(
            e.state,
            EnemyState::Charging | EnemyState::WindingUp { .. }
        ));
    }

    #[test]
    fn a_charge_follows_the_player_on_the_replan_cadence() {
        let (mut e, path) = walker(EnemyKind::Fists);
        let tun = t();
        // Reach the standoff and start charging at the player at the origin.
        let mut now = 0;
        while e.state != EnemyState::Charging {
            assert!(now < 30 * US_PER_S, "never charged");
            now += 10_000;
            advance(&mut e, &path, now, 0);
        }
        let aimed = e.leg.to;
        // The player steps 1 m to the right; the next re-plan (within `replan_us`) re-aims.
        let moved = Vec3::new(1_000, 1_600, 0);
        e.replan(now + 1, moved, &tun);
        let later = now + i64::from(tun.replan_us) + 1;
        e.replan(later, moved, &tun);
        assert_ne!(e.leg.to, aimed);
        let flat = Vec3::new(e.leg.to.x - moved.x, 0, e.leg.to.z - moved.z).length();
        assert!((flat - tun.melee_range_mm).abs() <= 2, "{flat}");
    }

    #[test]
    fn a_windup_is_committed_to_where_the_player_was() {
        let (mut e, path) = walker(EnemyKind::Fists);
        let mut now = 0;
        while !matches!(e.state, EnemyState::WindingUp { .. }) {
            assert!(now < 30 * US_PER_S, "never wound up");
            now += 10_000;
            advance(&mut e, &path, now, 0);
        }
        let facing = e.facing;
        // The player sidesteps a metre; re-plans during the windup don't turn it.
        let aside = EYES + Vec3::new(1_000, 0, 0);
        for k in 1..4 {
            e.replan(now + k * i64::from(t().replan_us), aside, &t());
        }
        assert_eq!(e.facing, facing);
    }

    #[test]
    fn replans_are_staggered_by_slot() {
        let path = [Vec3::new(0, 0, -4_000)];
        let tun = t();
        let plans: Vec<i64> = (0..4)
            .map(|slot| {
                let mut e = Enemy::waiting(EnemyKind::Pistol, Some(0), Vec3::ZERO);
                e.spawn(0, &path, slot, &tun);
                e.next_plan_us
            })
            .collect();
        for w in plans.windows(2) {
            assert!(w[0] < w[1], "{plans:?}");
        }
        assert!(plans[3] < i64::from(tun.replan_us));
    }

    #[test]
    fn sanitizing_keeps_recovery_past_every_cooldown() {
        let guns = WeaponTunables::default();
        let s = EnemyTunables {
            recover_us: 1,
            walk_speed_mm_s: 0,
            replan_us: 0,
            ..t()
        }
        .sanitized(&guns);
        assert!(s.recover_us >= guns.shotgun.cooldown_us);
        assert!(s.recover_us >= guns.pistol.cooldown_us);
        assert!(s.walk_speed_mm_s >= 1 && s.replan_us >= 1);
        assert_eq!(t().sanitized(&guns), t(), "the defaults are already sane");
    }

    #[test]
    fn an_aim_frame_points_at_its_target_with_up_perpendicular() {
        let from = Vec3::new(500, 1_450, -4_000);
        let to = Vec3::new(0, 1_600, 0);
        let f = aim_frame(from, to);
        assert_eq!(f.pos, from);
        let want = (to - from).with_length(DIR_ONE);
        assert!((f.forward - want).length() <= 1, "{:?}", f.forward);
        assert!(
            f.forward.dot(f.up).abs() < i64::from(DIR_ONE) * 4,
            "perpendicular"
        );
        assert!(f.up.y > DIR_ONE * 9 / 10, "nearly world up: {:?}", f.up);
    }

    #[test]
    fn the_body_hangs_from_the_feet() {
        let (e, _) = walker(EnemyKind::Pistol);
        let tun = t();
        let [head, torso] = e.shapes(&tun);
        assert_eq!(
            head,
            Shape::Sphere {
                center: e.pos + Vec3::new(0, tun.head_height_mm, 0),
                radius: tun.head_radius_mm
            }
        );
        assert_eq!(
            torso,
            Shape::Capsule {
                a: e.pos + Vec3::new(0, tun.torso_bottom_mm, 0),
                b: e.pos + Vec3::new(0, tun.torso_top_mm, 0),
                radius: tun.torso_radius_mm
            }
        );
        // Facing +z (out of the doorway): the muzzle is an arm ahead of the shoulder.
        assert_eq!(
            e.muzzle(&tun),
            e.pos + Vec3::new(0, tun.shoulder_mm, tun.arm_mm)
        );
        assert_eq!(e.aim_point(EYES, &tun), EYES);
        let shotgun = Enemy {
            kind: EnemyKind::Shotgun,
            ..e
        };
        assert_eq!(
            shotgun.aim_point(EYES, &tun),
            EYES - Vec3::new(0, tun.chest_drop_mm, 0)
        );
    }
}
