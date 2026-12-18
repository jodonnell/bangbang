//! Bullets: straight-line flight in world time, swept collision against boxes and round targets,
//! and a fixed-capacity pool that never allocates after it is made.
//!
//! A bullet's position is computed from where and when it was fired (`origin + velocity × age`),
//! not summed step by step, so a slow bullet at a tiny time scale (a fraction of a millimetre a
//! tick) flies exactly as far as it should, with no rounding drift.

use crate::fixed::Vec3;
use crate::shape::{sweep_box, Aabb, Shape, MAX_SWEEP_MM, SWEEP_ONE};

/// How many bullets can be alive at once. The plan's stress case is 300.
pub const MAX_BULLETS: usize = 512;

/// Who fired a bullet, and so whom it can hurt: a bullet never hits a target of its own team.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Team {
    #[default]
    Player,
    Enemy,
}

/// One slot of the pool. Slots keep their index for a bullet's whole life, so a view can map slot
/// `i` to instance `i` of a multimesh.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Bullet {
    /// Where it was fired from, in mm.
    pub origin: Vec3,
    /// In mm/s.
    pub velocity: Vec3,
    /// World µs since it was fired.
    pub age_us: i64,
    /// Where it is now (or where it stopped), in mm.
    pub pos: Vec3,
    pub owner: Team,
    pub alive: bool,
}

/// A round thing a bullet can hit, and which team it belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Target {
    pub shape: Shape,
    pub team: Team,
}

/// What a bullet stopped against.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Struck {
    /// The box at this index of the level's boxes.
    Wall(usize),
    /// The target at this index of the targets passed to the step.
    Target(usize),
}

/// A bullet that hit something this step. It is dead and rests at `at`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BulletHit {
    pub slot: usize,
    pub struck: Struck,
    pub at: Vec3,
    /// The bullet's velocity (mm/s): which way the hit pushes.
    pub velocity: Vec3,
}

/// Spawning failed: every slot is in use. The shot is dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolFull;

/// All the bullets, in a fixed number of slots.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BulletPool {
    slots: Box<[Bullet]>,
    live: usize,
    /// A bullet's radius in mm: round targets are grown by it. Boxes are not (walls stop the
    /// bullet's centre).
    radius: i32,
    /// World µs after which a bullet that hit nothing disappears.
    lifetime_us: i64,
}

impl BulletPool {
    /// A pool of `capacity` slots. The only allocation the pool ever makes.
    #[must_use]
    pub fn new(capacity: usize, radius: i32, lifetime_us: i64) -> Self {
        Self {
            slots: vec![Bullet::default(); capacity].into_boxed_slice(),
            live: 0,
            radius,
            lifetime_us: lifetime_us.max(1),
        }
    }

    /// Every slot, dead ones included (check `alive`).
    #[must_use]
    pub fn slots(&self) -> &[Bullet] {
        &self.slots
    }

    /// How many bullets are alive.
    #[must_use]
    pub fn live(&self) -> usize {
        self.live
    }

    #[must_use]
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    #[must_use]
    pub fn radius(&self) -> i32 {
        self.radius
    }

    /// Kills every bullet.
    pub fn clear(&mut self) {
        self.slots.fill(Bullet::default());
        self.live = 0;
    }

    /// Fires a bullet into the lowest free slot and returns that slot. With every slot in use it
    /// refuses: nothing changes and the caller decides what to report.
    pub fn spawn(&mut self, origin: Vec3, velocity: Vec3, owner: Team) -> Result<usize, PoolFull> {
        let slot = self.slots.iter().position(|b| !b.alive).ok_or(PoolFull)?;
        self.slots[slot] = Bullet {
            origin,
            velocity,
            age_us: 0,
            pos: origin,
            owner,
            alive: true,
        };
        self.live += 1;
        Ok(slot)
    }

    /// Advances every live bullet by `dt_us` of world time. Each one that hits something stops
    /// there, dies and is reported through `on_hit`.
    pub fn step(
        &mut self,
        dt_us: i64,
        boxes: &[Aabb],
        targets: &[Target],
        mut on_hit: impl FnMut(BulletHit),
    ) {
        for slot in 0..self.slots.len() {
            if let Some(hit) = self.advance(slot, dt_us, boxes, targets) {
                on_hit(hit);
            }
        }
    }

    /// Advances one bullet by `dt_us` of world time (a no-op for a dead slot). Returns its hit, if
    /// it hit something.
    pub fn advance(
        &mut self,
        slot: usize,
        dt_us: i64,
        boxes: &[Aabb],
        targets: &[Target],
    ) -> Option<BulletHit> {
        let b = self.slots[slot];
        if !b.alive || dt_us <= 0 {
            return None;
        }
        let age = (b.age_us + dt_us).min(self.lifetime_us);
        let end = b.origin + b.velocity.travel(age);
        if let Some((struck, at)) = self.first_contact(b.pos, end, b.owner, boxes, targets) {
            let b = &mut self.slots[slot];
            b.pos = at;
            b.age_us = age;
            b.alive = false;
            self.live -= 1;
            return Some(BulletHit {
                slot,
                struck,
                at,
                velocity: b.velocity,
            });
        }
        let b = &mut self.slots[slot];
        b.pos = end;
        b.age_us = age;
        if age >= self.lifetime_us {
            b.alive = false;
            self.live -= 1;
        }
        None
    }

    /// The first thing the path `from`→`to` touches, and where. Long paths are swept in pieces no
    /// longer than [`MAX_SWEEP_MM`], so a step of any length is checked along its whole length.
    fn first_contact(
        &self,
        from: Vec3,
        to: Vec3,
        owner: Team,
        boxes: &[Aabb],
        targets: &[Target],
    ) -> Option<(Struck, Vec3)> {
        let len = i64::from((to - from).length());
        let pieces = (len / i64::from(MAX_SWEEP_MM) + 1).max(1);
        for k in 0..pieces {
            let p0 = Vec3::lerp(from, to, k, pieces);
            let p1 = Vec3::lerp(from, to, k + 1, pieces);
            let walls = boxes
                .iter()
                .enumerate()
                .filter_map(|(i, aabb)| Some((sweep_box(p0, p1, aabb)?, Struck::Wall(i))));
            let hittable = targets
                .iter()
                .enumerate()
                .filter(|(_, t)| t.team != owner)
                .filter_map(|(i, t)| {
                    Some((t.shape.grown(self.radius).sweep(p0, p1)?, Struck::Target(i)))
                });
            // The earliest contact; on a tie the first listed (walls before targets).
            let first = walls
                .chain(hittable)
                .reduce(|best, next| if next.0 < best.0 { next } else { best });
            if let Some((t, struck)) = first {
                let at = Vec3::lerp(p0, p1, t.into(), SWEEP_ONE.into());
                return Some((struck, at));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: i32, y: i32, z: i32) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn wall_at_x(x: i32) -> Aabb {
        Aabb::new(v(x, -5_000, -5_000), v(x + 10, 5_000, 5_000))
    }

    fn collect(
        pool: &mut BulletPool,
        dt: i64,
        boxes: &[Aabb],
        targets: &[Target],
    ) -> Vec<BulletHit> {
        let mut hits = Vec::new();
        pool.step(dt, boxes, targets, |h| hits.push(h));
        hits
    }

    #[test]
    fn flies_straight_without_drift_at_tiny_steps() {
        let mut pool = BulletPool::new(4, 10, 60_000_000);
        let slot = pool
            .spawn(v(0, 0, 0), v(4_000, 0, -3_000), Team::Enemy)
            .unwrap();
        // 1 s of world time in steps of 250 µs: each step moves only 1 mm or so.
        for _ in 0..4_000 {
            assert!(collect(&mut pool, 250, &[], &[]).is_empty());
        }
        let b = pool.slots()[slot];
        assert_eq!(b.pos, v(4_000, 0, -3_000));
        assert_eq!(b.age_us, 1_000_000);
    }

    #[test]
    fn hits_a_wall_even_when_one_step_jumps_far_past_it() {
        let boxes = [wall_at_x(1_000)];
        let mut pool = BulletPool::new(4, 10, 60_000_000);
        // 400 m/s for 0.1 s: one step of 40 m, the wall 1 m in.
        let slot = pool
            .spawn(v(0, 0, 0), v(400_000, 0, 0), Team::Enemy)
            .unwrap();
        let hits = collect(&mut pool, 100_000, &boxes, &[]);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].slot, slot);
        assert_eq!(hits[0].struck, Struck::Wall(0));
        assert!((999..=1_000).contains(&hits[0].at.x), "{:?}", hits[0].at);
        assert!(!pool.slots()[slot].alive);
        assert_eq!(pool.live(), 0);
    }

    #[test]
    fn hits_a_wall_far_down_a_long_step() {
        // The wall is past the first sweep piece: the whole path is still checked.
        let boxes = [wall_at_x(30_000)];
        let mut pool = BulletPool::new(1, 10, 60_000_000);
        pool.spawn(v(0, 0, 0), v(400_000, 0, 0), Team::Enemy)
            .unwrap();
        let hits = collect(&mut pool, 100_000, &boxes, &[]);
        assert_eq!(hits.len(), 1);
        assert!(
            (29_999..=30_000).contains(&hits[0].at.x),
            "{:?}",
            hits[0].at
        );
    }

    #[test]
    fn hits_a_capsule_even_when_one_step_jumps_far_past_it() {
        let capsule = Target {
            shape: Shape::Capsule {
                a: v(2_000, -500, 0),
                b: v(2_000, 500, 0),
                radius: 50,
            },
            team: Team::Player,
        };
        let mut pool = BulletPool::new(4, 10, 60_000_000);
        pool.spawn(v(0, 0, 0), v(300_000, 0, 0), Team::Enemy)
            .unwrap();
        let hits = collect(&mut pool, 50_000, &[], &[capsule]);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].struck, Struck::Target(0));
        // Grown by the bullet's radius: contact at x = 2000 - 60.
        assert!((1_939..=1_940).contains(&hits[0].at.x), "{:?}", hits[0].at);
    }

    #[test]
    fn a_step_of_kilometres_is_still_exact() {
        // 500 m/s for 20 s in one step: 10 km, far past what one sweep handles exactly. The path is
        // swept in pieces, so the capsule 9 km out is still hit in the right place.
        let capsule = Target {
            shape: Shape::Capsule {
                a: v(9_000_000, -500, 0),
                b: v(9_000_000, 500, 0),
                radius: 50,
            },
            team: Team::Player,
        };
        let mut pool = BulletPool::new(1, 10, 60_000_000);
        pool.spawn(v(0, 0, 0), v(500_000, 0, 0), Team::Enemy)
            .unwrap();
        let hits = collect(&mut pool, 20_000_000, &[], &[capsule]);
        assert_eq!(hits.len(), 1);
        assert!(
            (8_999_939..=8_999_940).contains(&hits[0].at.x),
            "{:?}",
            hits[0].at
        );
    }

    #[test]
    fn earliest_contact_wins_and_own_team_is_ignored() {
        let near = Target {
            shape: Shape::Sphere {
                center: v(1_000, 0, 0),
                radius: 100,
            },
            team: Team::Enemy,
        };
        let far = Target {
            shape: Shape::Sphere {
                center: v(3_000, 0, 0),
                radius: 100,
            },
            team: Team::Player,
        };
        let boxes = [wall_at_x(5_000)];
        let mut pool = BulletPool::new(4, 0, 60_000_000);
        // Listed far-first: order doesn't matter, distance does.
        pool.spawn(v(0, 0, 0), v(10_000, 0, 0), Team::Player)
            .unwrap();
        pool.spawn(v(0, 0, 0), v(10_000, 0, 0), Team::Enemy)
            .unwrap();
        let hits = collect(&mut pool, 1_000_000, &boxes, &[far, near]);
        // The player's bullet passes the far (player) sphere and hits the near enemy one; the enemy's
        // bullet passes through the near (enemy) one and hits the far player one.
        assert_eq!(hits[0].struck, Struck::Target(1));
        assert_eq!(hits[1].struck, Struck::Target(0));
    }

    #[test]
    fn a_wall_and_a_target_touched_at_once_stop_it_at_the_wall() {
        // The wall's face and the sphere's surface are both at x = 1000.
        let boxes = [wall_at_x(1_000)];
        let target = Target {
            shape: Shape::Sphere {
                center: v(1_100, 0, 0),
                radius: 100,
            },
            team: Team::Player,
        };
        let mut pool = BulletPool::new(1, 0, 60_000_000);
        pool.spawn(v(0, 0, 0), v(10_000, 0, 0), Team::Enemy)
            .unwrap();
        let hits = collect(&mut pool, 500_000, &boxes, &[target]);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].struck, Struck::Wall(0));
        assert_eq!(hits[0].at, v(1_000, 0, 0));
    }

    #[test]
    fn misses_what_it_passes_beside() {
        let boxes = [Aabb::new(v(1_000, 100, -50), v(1_100, 200, 50))];
        let target = Target {
            shape: Shape::Sphere {
                center: v(2_000, 0, 300),
                radius: 100,
            },
            team: Team::Player,
        };
        let mut pool = BulletPool::new(1, 10, 60_000_000);
        let slot = pool
            .spawn(v(0, 0, 0), v(10_000, 0, 0), Team::Enemy)
            .unwrap();
        assert!(collect(&mut pool, 500_000, &boxes, &[target]).is_empty());
        assert_eq!(pool.slots()[slot].pos, v(5_000, 0, 0));
        assert!(pool.slots()[slot].alive);
    }

    #[test]
    fn expires_after_its_lifetime_without_a_hit() {
        let mut pool = BulletPool::new(1, 10, 1_000_000);
        let slot = pool.spawn(v(0, 0, 0), v(1_000, 0, 0), Team::Enemy).unwrap();
        assert!(collect(&mut pool, 999_999, &[], &[]).is_empty());
        assert!(pool.slots()[slot].alive);
        assert!(collect(&mut pool, 5_000, &[], &[]).is_empty());
        assert!(!pool.slots()[slot].alive);
        assert_eq!(
            pool.slots()[slot].pos,
            v(1_000, 0, 0),
            "stops at its lifetime"
        );
        assert_eq!(pool.live(), 0);
    }

    #[test]
    fn a_full_pool_refuses_and_reuses_freed_slots() {
        let mut pool = BulletPool::new(3, 10, 1_000_000);
        for expect in 0..3 {
            assert_eq!(pool.spawn(v(0, 0, 0), v(1, 0, 0), Team::Enemy), Ok(expect));
        }
        let before = pool.clone();
        assert_eq!(
            pool.spawn(v(9, 9, 9), v(1, 0, 0), Team::Enemy),
            Err(PoolFull)
        );
        assert_eq!(pool, before, "a refused spawn changes nothing");
        // Kill slot 1 by hitting a wall; the next spawn takes slot 1.
        pool.slots[1].velocity = v(-10_000, 0, 0);
        let hits = collect(&mut pool, 100_000, &[wall_at_x(-500)], &[]);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].slot, 1);
        assert_eq!(pool.live(), 2);
        assert_eq!(pool.spawn(v(0, 0, 0), v(1, 0, 0), Team::Enemy), Ok(1));
        assert_eq!(pool.capacity(), 3);
        pool.clear();
        assert_eq!(pool.live(), 0);
        assert!(pool.slots().iter().all(|b| !b.alive));
    }

    #[test]
    fn default_pool_holds_the_cap() {
        let mut pool = BulletPool::new(MAX_BULLETS, 10, 1_000_000);
        for _ in 0..MAX_BULLETS {
            pool.spawn(v(0, 0, 0), v(1, 0, 0), Team::Enemy).unwrap();
        }
        assert_eq!(pool.live(), MAX_BULLETS);
        assert_eq!(
            pool.spawn(v(0, 0, 0), v(1, 0, 0), Team::Enemy),
            Err(PoolFull)
        );
    }
}
