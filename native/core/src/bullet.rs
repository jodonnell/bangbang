//! Bullets: straight-line flight in world time, swept collision against boxes and round targets,
//! and a fixed-capacity pool that never allocates after it is made.
//!
//! A bullet's position is computed from where and when it was fired (`origin + velocity × age`),
//! not summed step by step, so a slow bullet at a tiny time scale (a fraction of a millimetre a
//! tick) flies exactly as far as it should, with no rounding drift.

use crate::broad::{first_box_hit_linear, BoxGrid};
use crate::fixed::Vec3;
use crate::shape::{Aabb, Shape, MAX_SWEEP_MM, SWEEP_ONE};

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

/// The most targets whose bounds a step computes once, up front. With more, each sweep makes the
/// same reject itself (slower, the same answer).
const BOUNDS_CAP: usize = 16;
const NO_BOUNDS: Aabb = Aabb {
    min: Vec3::ZERO,
    max: Vec3::ZERO,
};

/// The walls a step sweeps against: a plain list (every box tested), or the level's grid (only
/// the boxes near the path). Both give exactly the same hits.
#[derive(Clone, Copy, Debug)]
enum Walls<'a> {
    List(&'a [Aabb]),
    Grid(&'a BoxGrid),
}

impl Walls<'_> {
    fn first_hit(self, p0: Vec3, p1: Vec3) -> Option<(u32, usize)> {
        match self {
            Self::List(boxes) => first_box_hit_linear(boxes, p0, p1),
            Self::Grid(grid) => grid.first_hit(p0, p1),
        }
    }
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
        on_hit: impl FnMut(BulletHit),
    ) {
        self.step_walls(dt_us, Walls::List(boxes), targets, on_hit);
    }

    /// [`BulletPool::step`] against the level's grid of boxes: the same hits, faster.
    pub fn step_grid(
        &mut self,
        dt_us: i64,
        grid: &BoxGrid,
        targets: &[Target],
        on_hit: impl FnMut(BulletHit),
    ) {
        self.step_walls(dt_us, Walls::Grid(grid), targets, on_hit);
    }

    fn step_walls(
        &mut self,
        dt_us: i64,
        walls: Walls<'_>,
        targets: &[Target],
        mut on_hit: impl FnMut(BulletHit),
    ) {
        // Each target's grown bounds, once for the whole pool rather than per bullet.
        let mut bounds = [NO_BOUNDS; BOUNDS_CAP];
        let reach = if targets.len() <= BOUNDS_CAP {
            for (b, t) in bounds.iter_mut().zip(targets) {
                *b = t.shape.grown(self.radius).bounds();
            }
            Some(&bounds[..targets.len()])
        } else {
            None
        };
        for slot in 0..self.slots.len() {
            if let Some(hit) = self.advance_walls(slot, dt_us, walls, targets, reach) {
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
        self.advance_walls(slot, dt_us, Walls::List(boxes), targets, None)
    }

    /// [`BulletPool::advance`] against the level's grid of boxes: the same hit, faster.
    pub fn advance_grid(
        &mut self,
        slot: usize,
        dt_us: i64,
        grid: &BoxGrid,
        targets: &[Target],
    ) -> Option<BulletHit> {
        self.advance_walls(slot, dt_us, Walls::Grid(grid), targets, None)
    }

    fn advance_walls(
        &mut self,
        slot: usize,
        dt_us: i64,
        walls: Walls<'_>,
        targets: &[Target],
        reach: Option<&[Aabb]>,
    ) -> Option<BulletHit> {
        let b = self.slots[slot];
        if !b.alive || dt_us <= 0 {
            return None;
        }
        let age = (b.age_us + dt_us).min(self.lifetime_us);
        let end = b.origin + b.velocity.travel(age);
        if let Some((struck, at)) = self.first_contact(b.pos, end, b.owner, walls, targets, reach) {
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
        walls: Walls<'_>,
        targets: &[Target],
        reach: Option<&[Aabb]>,
    ) -> Option<(Struck, Vec3)> {
        // One piece (the usual case, a tick's flight) when the length is under a piece: its ends
        // are then exactly `from` and `to`, so the lerps and the square root are skipped.
        let max = u64::from(MAX_SWEEP_MM.unsigned_abs());
        let pieces = if (to - from).length_sq() < max * max {
            1
        } else {
            let len = i64::from((to - from).length());
            (len / i64::from(MAX_SWEEP_MM) + 1).max(1)
        };
        for k in 0..pieces {
            let (p0, p1) = if pieces == 1 {
                (from, to)
            } else {
                (
                    Vec3::lerp(from, to, k, pieces),
                    Vec3::lerp(from, to, k + 1, pieces),
                )
            };
            let seg = Aabb::new(p0, p1);
            let wall = walls.first_hit(p0, p1).map(|(t, i)| (t, Struck::Wall(i)));
            let hittable = targets
                .iter()
                .enumerate()
                .filter(|(_, t)| t.team != owner)
                // The sweep's own first reject, with the bounds computed once per step.
                .filter(|(i, _)| reach.is_none_or(|r| r[*i].overlaps(&seg)))
                .filter_map(|(i, t)| {
                    Some((t.shape.grown(self.radius).sweep(p0, p1)?, Struck::Target(i)))
                });
            // The earliest contact; on a tie the first listed (walls before targets).
            let first =
                wall.into_iter()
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

    /// `Vec3::lerp` with every division in 128 bits, as before M3c.
    fn lerp_wide(a: Vec3, b: Vec3, num: i64, den: i64) -> Vec3 {
        use crate::fixed::{div_round_wide, saturate_i32};
        let f = |p: i32, q: i32| {
            let d = i128::from(q) - i128::from(p);
            saturate_i32(i128::from(p) + div_round_wide(d * i128::from(num), i128::from(den)))
        };
        Vec3::new(f(a.x, b.x), f(a.y, b.y), f(a.z, b.z))
    }

    /// One step of the pool exactly as it was before M3c: 128-bit divisions, the path always cut
    /// by lerps after a square root, every box slab-tested with no reject, every target swept with
    /// no bounds computed up front. The reference the fast paths are tested against.
    fn reference_step(
        pool: &mut BulletPool,
        dt_us: i64,
        boxes: &[Aabb],
        targets: &[Target],
    ) -> Vec<BulletHit> {
        use crate::fixed::{div_round_wide, saturate_i32, US_PER_S};
        use crate::shape::sweep_box_slab;
        let mut hits = Vec::new();
        for slot in 0..pool.slots.len() {
            let b = pool.slots[slot];
            if !b.alive || dt_us <= 0 {
                continue;
            }
            let age = (b.age_us + dt_us).min(pool.lifetime_us);
            let travel = |c: i32| {
                saturate_i32(div_round_wide(
                    i128::from(c) * i128::from(age),
                    US_PER_S.into(),
                ))
            };
            let v = b.velocity;
            let end = b.origin + Vec3::new(travel(v.x), travel(v.y), travel(v.z));
            let (from, to) = (b.pos, end);
            let len = i64::from((to - from).length());
            let pieces = (len / i64::from(MAX_SWEEP_MM) + 1).max(1);
            let mut contact = None;
            for k in 0..pieces {
                let p0 = lerp_wide(from, to, k, pieces);
                let p1 = lerp_wide(from, to, k + 1, pieces);
                let walls = boxes
                    .iter()
                    .enumerate()
                    .filter_map(|(i, aabb)| Some((sweep_box_slab(p0, p1, aabb)?, Struck::Wall(i))));
                let hittable = targets
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t.team != b.owner)
                    .filter_map(|(i, t)| {
                        Some((t.shape.grown(pool.radius).sweep(p0, p1)?, Struck::Target(i)))
                    });
                let first = walls
                    .chain(hittable)
                    .reduce(|best, next| if next.0 < best.0 { next } else { best });
                if let Some((t, struck)) = first {
                    contact = Some((struck, lerp_wide(p0, p1, t.into(), SWEEP_ONE.into())));
                    break;
                }
            }
            let s = &mut pool.slots[slot];
            s.age_us = age;
            if let Some((struck, at)) = contact {
                s.pos = at;
                s.alive = false;
                pool.live -= 1;
                hits.push(BulletHit {
                    slot,
                    struck,
                    at,
                    velocity: s.velocity,
                });
                continue;
            }
            s.pos = end;
            if age >= pool.lifetime_us {
                s.alive = false;
                pool.live -= 1;
            }
        }
        hits
    }

    #[test]
    fn the_fast_step_is_exactly_the_old_one() {
        // Differential: seeded random rooms of boxes, targets of both teams (fewer and more than
        // the step computes bounds for up front), and bullets every way at every speed, some on
        // steps long enough to be cut into pieces. The list step, the grid step and the grid's
        // single-bullet advance all match the pre-M3c reference, hit for hit and slot for slot.
        use crate::broad::BoxGrid;
        use crate::test_rng::Lcg;
        let mut rng = Lcg(0xd1ff);
        let span =
            |rng: &mut Lcg, s: i32| Vec3::new(rng.range(-s, s), rng.range(-s, s), rng.range(-s, s));
        let (mut wall_hits, mut target_hits) = (0, 0);
        for round in 0..200 {
            let room = rng.pick(&[3_000, 6_000, 20_000]);
            let mut boxes = crate::level::LevelDesc::arena().boxes;
            if round % 2 == 1 {
                boxes = (0..rng.pick(&[1, 5, 12, 70]))
                    .map(|_| {
                        let c = span(&mut rng, room);
                        let h = span(&mut rng, 800);
                        Aabb::from_center(c, Vec3::new(h.x.abs(), h.y.abs(), h.z.abs()))
                    })
                    .collect();
            }
            let grid = BoxGrid::new(&boxes);
            let targets: Vec<Target> = (0..rng.pick(&[0, 3, 13, 16, 17, 24]))
                .map(|i| {
                    let c = span(&mut rng, room / 2);
                    let radius = rng.range(0, 300);
                    let shape = if i % 2 == 0 {
                        Shape::Sphere { center: c, radius }
                    } else {
                        Shape::Capsule {
                            a: c,
                            b: c + span(&mut rng, 600),
                            radius,
                        }
                    };
                    let team = if rng.coin() {
                        Team::Player
                    } else {
                        Team::Enemy
                    };
                    Target { shape, team }
                })
                .collect();
            let mut pool = BulletPool::new(64, rng.pick(&[0, 3, 15, 120, 400]), 3_000_000);
            for _ in 0..64 {
                let speed = rng.pick(&[0, 200, 4_000, 12_000, 400_000]);
                let team = if rng.coin() {
                    Team::Player
                } else {
                    Team::Enemy
                };
                // Half of them aimed near a target from close by, so hits and near misses are
                // common; the rest anywhere, any way.
                let (from, dir) = if targets.is_empty() || rng.coin() {
                    (span(&mut rng, room), span(&mut rng, 1_000))
                } else {
                    let at = match rng.pick(&targets).shape {
                        Shape::Sphere { center, .. } => center,
                        Shape::Capsule { a, .. } => a,
                    } + span(&mut rng, 300);
                    let from = at + span(&mut rng, 1_500);
                    (from, at - from)
                };
                pool.spawn(from, dir.with_length(speed), team).unwrap();
            }
            let (mut list, mut grid_pool, mut single) = (pool.clone(), pool.clone(), pool.clone());
            for _ in 0..6 {
                let dt = rng.pick(&[1, 8_333, 50_000, 1_000_000]);
                let expect = reference_step(&mut pool, dt, &boxes, &targets);
                assert_eq!(collect(&mut list, dt, &boxes, &targets), expect, "list");
                let mut got = Vec::new();
                grid_pool.step_grid(dt, &grid, &targets, |h| got.push(h));
                assert_eq!(got, expect, "grid");
                let one: Vec<BulletHit> = (0..single.capacity())
                    .filter_map(|s| single.advance_grid(s, dt, &grid, &targets))
                    .collect();
                assert_eq!(one, expect, "advance");
                assert_eq!(list, pool);
                assert_eq!(grid_pool, pool);
                assert_eq!(single, pool);
                for h in &expect {
                    match h.struck {
                        Struck::Wall(_) => wall_hits += 1,
                        Struck::Target(_) => target_hits += 1,
                    }
                }
            }
        }
        assert!(
            wall_hits > 1_000 && target_hits > 300,
            "{wall_hits} {target_hits}"
        );
        // A step exactly one piece long (only an axis-aligned one can be), and either side of
        // it, against spheres off its line: still cut into the old number of pieces.
        let mut hits = 0;
        for i in 0..4_000 {
            let len = MAX_SWEEP_MM + rng.pick(&[-1, 0, 0, 1]);
            let target = Target {
                shape: Shape::Sphere {
                    center: v(
                        rng.range(0, len),
                        rng.range(-200, 200),
                        rng.range(-200, 200),
                    ),
                    radius: rng.range(1, 250),
                },
                team: Team::Player,
            };
            let mut pool = BulletPool::new(1, i % 3, 3_000_000);
            pool.spawn(v(0, 0, 0), v(len, 0, 0), Team::Enemy).unwrap();
            let mut fast = pool.clone();
            let expect = reference_step(&mut pool, 1_000_000, &[], &[target]);
            assert_eq!(collect(&mut fast, 1_000_000, &[], &[target]), expect);
            assert_eq!(fast, pool);
            hits += expect.len();
        }
        assert!(hits > 1_000, "{hits}");
    }

    #[test]
    fn a_step_exactly_one_piece_long_is_cut_in_two() {
        // 16 384 mm in one step is two pieces, which resolve contacts twice as finely as one:
        // contacts at x ≈ 900.125 (target 0) and x = 900 (target 1) share a quarter millimetre
        // but not an eighth, so only the two-piece cut sees that target 1 comes first.
        let sphere = |x: i32, y: i32| Target {
            shape: Shape::Sphere {
                center: v(x, y, 0),
                radius: 100,
            },
            team: Team::Player,
        };
        let targets = [sphere(1_000, 5), sphere(1_000, 0)];
        let mut pool = BulletPool::new(1, 0, 3_000_000);
        pool.spawn(v(0, 0, 0), v(MAX_SWEEP_MM, 0, 0), Team::Enemy)
            .unwrap();
        let mut reference = pool.clone();
        let hits = collect(&mut pool, 1_000_000, &[], &targets);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].struck, Struck::Target(1));
        assert_eq!(
            hits,
            reference_step(&mut reference, 1_000_000, &[], &targets)
        );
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
