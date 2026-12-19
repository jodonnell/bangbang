//! What a level is made of: its solid boxes (each with a kind, so the view can build the room from
//! the same data), the props and where they start, the player's spot and the floating start
//! object, the doorways enemies come in by, and the enemies themselves: their kind, wave and
//! authored path. Plus the flow's few constants ([`FlowTunables`]).
//!
//! Enemies never path-find: each walks its authored waypoints from its doorway to a standoff point
//! (the last waypoint), as `enemy` describes. Paths are authored clear of the boxes: enemies don't
//! collide with level geometry.

use crate::enemy::EnemyKind;
use crate::fixed::Vec3;
use crate::prop::PropKind;
use crate::shape::Aabb;

/// What a level box is, for drawing. Collision treats them all the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BoxKind {
    Floor,
    Ceiling,
    Wall,
    /// Waist-high cover enemies stand behind.
    Cover,
    /// A table the props lie on.
    Table,
}

/// Where a prop starts, resting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PropSpot {
    pub kind: PropKind,
    /// Its centre, in mm.
    pub pos: Vec3,
    /// The direction its capsule lies along (a gun's barrel), any length.
    pub axis: Vec3,
}

/// One enemy of the level: what it is, when it comes and the way it walks.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EnemySpawn {
    pub kind: EnemyKind,
    /// Its wave, from 0. Wave `n + 1` comes once every enemy of wave `n` is dead.
    pub wave: u8,
    /// World µs after its wave is due that it comes in.
    pub delay_us: u32,
    /// Index into [`LevelDesc::doorways`]: where it appears (its feet), in mm.
    pub doorway: usize,
    /// Waypoints (feet, in mm) it walks through after the doorway; the last is its standoff
    /// point, where a gunman stops to aim and from where a brawler charges. Empty: it stands in
    /// the doorway.
    pub path: Vec<Vec3>,
}

/// The level flow's constants. The bridge fills them from the tunables resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FlowTunables {
    /// World µs from grabbing the start object to the first wave.
    pub first_wave_delay_us: u32,
    /// World µs from the last kill of a wave to the next wave.
    pub wave_delay_us: u32,
    /// The start object's radius: a grip press within reach of its surface starts the level.
    pub start_radius_mm: i32,
}

impl Default for FlowTunables {
    /// Starting values, to be tuned on the headset.
    fn default() -> Self {
        Self {
            first_wave_delay_us: 1_000_000,
            wave_delay_us: 1_500_000,
            start_radius_mm: 100,
        }
    }
}

/// A level's static description, built by the bridge from the level scene at load.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct LevelDesc {
    /// Solid geometry, in mm. Bullets stop at the first one they touch; props bounce off them.
    pub boxes: Vec<Aabb>,
    /// What each box is, by the same index (drawing only). Missing entries draw as walls.
    pub box_kinds: Vec<BoxKind>,
    /// A test fixture from milestone 1: a turret whose muzzle (the top of its body) is here, in
    /// mm, firing at the eyes. The real level has none.
    pub turret: Option<Vec3>,
    /// The props, guns included. The world takes as many as fit beside the enemies' guns (see
    /// `world`).
    pub props: Vec<PropSpot>,
    /// Where the player stands (a floor marker, in mm). Drawing and the bot only.
    pub player_spot: Vec3,
    /// The floating start object's centre, in mm. A level with one starts in the `Start` phase,
    /// and the player can die in it; a level without one (a test sandbox) plays at once, and hits
    /// on the player are reported but don't kill.
    pub start: Option<Vec3>,
    /// Where enemies come in (their feet), in mm.
    pub doorways: Vec<Vec3>,
    /// The enemies, in any order. The world takes the first `enemy::MAX_ENEMIES`.
    pub enemies: Vec<EnemySpawn>,
    /// How many enemies may be alive at once (clamped to 1..=`enemy::ACTIVE_ENEMY_CAPACITY`);
    /// `None` is the game's cap, `enemy::MAX_ACTIVE_ENEMIES`. Only the stress level raises it.
    pub max_active: Option<usize>,
}

/// The test room's (and the arena's) table: its top's height and the line its props lie along.
pub const TABLE_TOP_MM: i32 = 750;
pub const TABLE_Z_MM: i32 = -650;

/// A box from its centre and half-size, as tuples of mm.
fn cuboid(c: (i32, i32, i32), h: (i32, i32, i32)) -> Aabb {
    Aabb::from_center(Vec3::new(c.0, c.1, c.2), Vec3::new(h.0, h.1, h.2))
}

/// A prop resting on the table at `x`, pointing away from the player.
fn on_table(kind: PropKind, x: i32, radius: i32) -> PropSpot {
    PropSpot {
        kind,
        pos: Vec3::new(x, TABLE_TOP_MM + radius, TABLE_Z_MM),
        axis: Vec3::new(0, 0, -1),
    }
}

/// The table: 1.6 × 0.5 m, 75 cm high, from z = -400 to -900, centred on x.
fn table() -> Aabb {
    cuboid(
        (0, TABLE_TOP_MM / 2, TABLE_Z_MM),
        (800, TABLE_TOP_MM / 2, 250),
    )
}

impl LevelDesc {
    /// The kind of box `i` (a wall if the level doesn't say).
    #[must_use]
    pub fn box_kind(&self, i: usize) -> BoxKind {
        self.box_kinds.get(i).copied().unwrap_or(BoxKind::Wall)
    }

    /// The doorway `spawn` comes in by (its first waypoint, or the origin, if the index is bad).
    #[must_use]
    pub fn doorway_of(&self, spawn: &EnemySpawn) -> Vec3 {
        self.doorways
            .get(spawn.doorway)
            .or(spawn.path.first())
            .copied()
            .unwrap_or(Vec3::ZERO)
    }

    /// A test room: a 6 × 3 × 6 m box of walls around the origin (floor at y = 0), the turret
    /// 2.5 m in front of the player (towards -z) at head height, and a table just in front of the
    /// player (its near edge 40 cm away) with a pistol, a shotgun, an SMG, a bottle and a bat on
    /// it, from left to right. Guns lie pointing away from the player, as does the bat. No start
    /// object and no enemies: a sandbox for the milestone 1 and 2 tests.
    #[must_use]
    pub fn test_room() -> Self {
        const T: i32 = 100; // Wall thickness.
        Self {
            boxes: vec![
                cuboid((0, -T, 0), (3_000, T, 3_000)),             // Floor.
                cuboid((0, 3_000 + T, 0), (3_000, T, 3_000)),      // Ceiling.
                cuboid((0, 1_500, -3_000 - T), (3_000, 1_500, T)), // Front.
                cuboid((0, 1_500, 3_000 + T), (3_000, 1_500, T)),  // Back.
                cuboid((-3_000 - T, 1_500, 0), (T, 1_500, 3_000)), // Left.
                cuboid((3_000 + T, 1_500, 0), (T, 1_500, 3_000)),  // Right.
                table(),
            ],
            box_kinds: vec![
                BoxKind::Floor,
                BoxKind::Ceiling,
                BoxKind::Wall,
                BoxKind::Wall,
                BoxKind::Wall,
                BoxKind::Wall,
                BoxKind::Table,
            ],
            turret: Some(Vec3::new(0, 1_600, -2_500)),
            // Radii match `PropTunables::default`, so each rests on the table top.
            props: vec![
                on_table(PropKind::Pistol, -500, 40),
                on_table(PropKind::Shotgun, -250, 40),
                on_table(PropKind::Smg, 0, 45),
                on_table(PropKind::Bottle, 250, 40),
                on_table(PropKind::Bat, 500, 35),
            ],
            player_spot: Vec3::ZERO,
            start: None,
            doorways: Vec::new(),
            enemies: Vec::new(),
            max_active: None,
        }
    }

    /// The one level: a plain, neutral room (the default setting, a placeholder for a real one).
    ///
    /// Layout, in mm, y up, the player standing at the origin facing -z:
    ///
    /// ```text
    ///  z = -5500  +---D0-------------------D1---+   front wall, doorways D0 (x -2500), D1 (+2500)
    ///             |   .                     .   |
    ///  z = -4300  |   e3 . . [ C2 ] . . e5  .   |   C2: low wall, x ±700, z -4000..-3600, 0.9 m
    ///             |  e0,e8                 e1   |   standoffs behind C0 / C1 at z -3400
    ///  z = -2800  |  [ C0 ]              [ C1 ] |   C0, C1: cover, x ±(1200..2400), 1 m high
    ///  z = -2500  D2                           D3   side doorways (x ∓3800)
    ///             |    e2 (-1200,-1600)   e6    |   shotgun standoffs, nearer
    ///  z = -650   | e7  [====table====]   e4    |   table x ±800, z -900..-400, top 750
    ///  z = 0      |            (P)              |   player spot; start object at (0, 1300, -550)
    ///  z = 2500   +-----------------------------+   back wall
    ///          x = -4000                    x = 4000
    /// ```
    ///
    /// The room is 8 m wide (x -4000..4000), 8 m deep (z -5500..2500) and 3 m high. The table holds
    /// a pistol, a shotgun, an SMG, a bottle, a mug, an ashtray and a bat, left to right. Nine
    /// enemies in three waves: 2 pistols; then a shotgun, a pistol and a brawler; then a pistol, a
    /// shotgun, a brawler and a pistol, the last two a little later. Gunmen walk to a standoff and
    /// aim; brawlers walk round the side of the table to a point level with it (x ±1500, z -300),
    /// then charge from the side, clear of the table.
    #[must_use]
    pub fn arena() -> Self {
        const T: i32 = 100; // Wall thickness.
        const W: i32 = 4_000; // Half the width.
        const FRONT: i32 = -5_500;
        const BACK: i32 = 2_500;
        const MID_Z: i32 = (FRONT + BACK) / 2;
        const HALF_D: i32 = (BACK - FRONT) / 2;
        let wall = BoxKind::Wall;
        let boxes = [
            (cuboid((0, -T, MID_Z), (W, T, HALF_D)), BoxKind::Floor),
            (
                cuboid((0, 3_000 + T, MID_Z), (W, T, HALF_D)),
                BoxKind::Ceiling,
            ),
            (cuboid((0, 1_500, FRONT - T), (W, 1_500, T)), wall),
            (cuboid((0, 1_500, BACK + T), (W, 1_500, T)), wall),
            (cuboid((-W - T, 1_500, MID_Z), (T, 1_500, HALF_D)), wall),
            (cuboid((W + T, 1_500, MID_Z), (T, 1_500, HALF_D)), wall),
            // C0 and C1: waist-high cover, 1.2 m wide, 1 m high.
            (
                cuboid((-1_800, 500, -2_800), (600, 500, 200)),
                BoxKind::Cover,
            ),
            (
                cuboid((1_800, 500, -2_800), (600, 500, 200)),
                BoxKind::Cover,
            ),
            // C2: a low wall in the middle, 1.4 m wide, 90 cm high.
            (cuboid((0, 450, -3_800), (700, 450, 200)), BoxKind::Cover),
            (table(), BoxKind::Table),
        ];
        let doorways = vec![
            Vec3::new(-2_500, 0, FRONT + 200), // D0: front left.
            Vec3::new(2_500, 0, FRONT + 200),  // D1: front right.
            Vec3::new(-W + 200, 0, -2_500),    // D2: left.
            Vec3::new(W - 200, 0, -2_500),     // D3: right.
        ];
        let at = |x: i32, z: i32| Vec3::new(x, 0, z);
        let enemy = |kind, wave, delay_us, doorway, path: &[Vec3]| EnemySpawn {
            kind,
            wave,
            delay_us,
            doorway,
            path: path.to_vec(),
        };
        let (pistol, shotgun, fists) = (EnemyKind::Pistol, EnemyKind::Shotgun, EnemyKind::Fists);
        let enemies = vec![
            // Wave 0: two pistols, behind C0 and C1.
            enemy(pistol, 0, 0, 0, &[at(-2_500, -4_300), at(-1_800, -3_400)]),
            enemy(pistol, 0, 0, 1, &[at(2_500, -4_300), at(1_800, -3_400)]),
            // Wave 1: a shotgun from the left comes close; a pistol behind C2; a brawler right.
            enemy(shotgun, 1, 0, 2, &[at(-2_500, -2_000), at(-1_200, -1_600)]),
            enemy(pistol, 1, 0, 0, &[at(-2_500, -4_300), at(-600, -4_300)]),
            enemy(fists, 1, 0, 3, &[at(3_000, -1_500), at(1_500, -300)]),
            // Wave 2: four at once, the last two a little later.
            enemy(pistol, 2, 0, 1, &[at(2_500, -4_300), at(600, -4_300)]),
            enemy(shotgun, 2, 0, 3, &[at(2_500, -2_000), at(1_200, -1_600)]),
            enemy(
                fists,
                2,
                600_000,
                2,
                &[at(-3_000, -1_500), at(-1_500, -300)],
            ),
            enemy(
                pistol,
                2,
                1_200_000,
                0,
                &[at(-2_500, -4_300), at(-1_800, -3_400)],
            ),
        ];
        Self {
            boxes: boxes.iter().map(|b| b.0).collect(),
            box_kinds: boxes.iter().map(|b| b.1).collect(),
            turret: None,
            // Radii match `PropTunables::default`, so each rests on the table top.
            props: vec![
                on_table(PropKind::Pistol, -600, 40),
                on_table(PropKind::Shotgun, -400, 40),
                on_table(PropKind::Smg, -200, 45),
                on_table(PropKind::Bottle, 50, 40),
                on_table(PropKind::Mug, 250, 50),
                on_table(PropKind::Ashtray, 450, 60),
                on_table(PropKind::Bat, 650, 35),
            ],
            player_spot: Vec3::ZERO,
            start: Some(Vec3::new(0, 1_300, -550)),
            doorways,
            enemies,
            max_active: None,
        }
    }

    /// A debug level for measuring (docs/plan.md *Milestones* 0, the renderer A/B; `game_core::
    /// stress` drives it): the arena's room, cover, table and props (level-like geometry and
    /// materials), with every enemy slot filled and all of them allowed alive at once
    /// ([`LevelDesc::max_active`] at `enemy::MAX_ENEMIES`, against the game's 4). No start object,
    /// so it plays at once and the player can't die (a sandbox): enemies' hits are reported, not
    /// lethal. Twelve enemies in wave 0, each walking a short way from a doorway to a standoff in
    /// front of the player (z -1.6 to -4.9 m, within 45° of straight ahead), so all of them are in view: eight
    /// pistols, three shotguns and a brawler.
    #[must_use]
    pub fn stress() -> Self {
        let arena = Self::arena();
        let at = |x: i32, z: i32| Vec3::new(x, 0, z);
        let (pistol, shotgun, fists) = (EnemyKind::Pistol, EnemyKind::Shotgun, EnemyKind::Fists);
        // (kind, doorway, standoff): D0 front left, D1 front right, D2 left, D3 right.
        let layout = [
            (pistol, 0, at(-3_200, -4_900)),
            (pistol, 0, at(-1_500, -4_700)),
            (pistol, 0, at(-2_600, -3_400)),
            (pistol, 1, at(3_200, -4_900)),
            (pistol, 1, at(1_500, -4_700)),
            (pistol, 1, at(2_600, -3_400)),
            (pistol, 0, at(-300, -4_900)),
            (pistol, 1, at(300, -4_400)),
            (shotgun, 2, at(-1_800, -2_200)),
            (shotgun, 3, at(1_800, -2_200)),
            (shotgun, 2, at(-1_000, -1_600)),
            (fists, 3, at(1_200, -1_600)),
        ];
        let enemies = layout
            .iter()
            .map(|&(kind, doorway, standoff)| EnemySpawn {
                kind,
                wave: 0,
                delay_us: 0,
                doorway,
                path: vec![standoff],
            })
            .collect();
        Self {
            start: None,
            enemies,
            max_active: Some(crate::enemy::MAX_ENEMIES),
            ..arena
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arena_is_self_describing_and_consistent() {
        let level = LevelDesc::arena();
        assert_eq!(level.boxes.len(), level.box_kinds.len());
        assert_eq!(level.box_kind(0), BoxKind::Floor);
        assert_eq!(
            level.box_kind(99),
            BoxKind::Wall,
            "missing kinds draw as walls"
        );
        let count = |k: BoxKind| level.box_kinds.iter().filter(|&&b| b == k).count();
        assert_eq!(count(BoxKind::Cover), 3);
        assert_eq!(count(BoxKind::Table), 1);
        assert_eq!(level.enemies.len(), 9);
        let per_wave: Vec<usize> = (0..3)
            .map(|w| level.enemies.iter().filter(|e| e.wave == w).count())
            .collect();
        assert_eq!(per_wave, [2, 3, 4]);
        for kind in [EnemyKind::Pistol, EnemyKind::Shotgun, EnemyKind::Fists] {
            assert!(level.enemies.iter().any(|e| e.kind == kind), "{kind:?}");
        }
        let kinds: Vec<_> = level.props.iter().map(|p| p.kind).collect();
        // Every kind but magazines: those are in the pistols and on the belt.
        for k in PropKind::ALL
            .into_iter()
            .filter(|k| *k != PropKind::Magazine)
        {
            assert!(kinds.contains(&k), "{k:?} on the table");
        }
        // Every doorway, waypoint and the start object are inside the room and outside every box.
        let room = Aabb::new(Vec3::new(-4_000, 0, -5_500), Vec3::new(4_000, 3_000, 2_500));
        let points = level
            .doorways
            .iter()
            .chain(level.enemies.iter().flat_map(|e| e.path.iter()))
            .map(|&p| p + Vec3::new(0, 1, 0))
            .chain(level.start);
        for p in points {
            assert!(room.contains(p), "{p:?}");
            for b in &level.boxes {
                assert!(!b.contains(p), "{p:?} in {b:?}");
            }
        }
        assert!(level
            .enemies
            .iter()
            .all(|e| e.doorway < level.doorways.len()));
    }

    #[test]
    fn the_stress_level_fills_every_slot_in_view() {
        let level = LevelDesc::stress();
        let arena = LevelDesc::arena();
        assert_eq!(level.boxes, arena.boxes, "the arena's room");
        assert_eq!(level.box_kinds, arena.box_kinds);
        assert_eq!(level.props, arena.props);
        assert_eq!(level.start, None, "a sandbox: nothing ends it");
        assert_eq!(level.enemies.len(), crate::enemy::MAX_ENEMIES);
        assert_eq!(level.max_active, Some(crate::enemy::MAX_ENEMIES));
        assert_eq!(arena.max_active, None);
        assert!(level.enemies.iter().all(|e| e.wave == 0 && e.delay_us == 0));
        for kind in [EnemyKind::Pistol, EnemyKind::Shotgun, EnemyKind::Fists] {
            assert!(level.enemies.iter().any(|e| e.kind == kind), "{kind:?}");
        }
        let room = Aabb::new(Vec3::new(-4_000, 0, -5_500), Vec3::new(4_000, 3_000, 2_500));
        for e in &level.enemies {
            let standoff = *e.path.last().unwrap();
            let p = standoff + Vec3::new(0, 1, 0);
            assert!(room.contains(p), "{p:?}");
            assert!(level.boxes.iter().all(|b| !b.contains(p)), "{p:?} in a box");
            // In front of the player, within 45° either side of straight ahead (-z).
            assert!(
                standoff.z < -1_000 && standoff.x.abs() <= -standoff.z,
                "{standoff:?}"
            );
            assert!(e.doorway < level.doorways.len());
        }
    }
}
