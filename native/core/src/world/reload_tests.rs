//! Reloading the pistol, through the world's input.

use super::*;
use crate::clock::SCALE_ONE;
use crate::level::PropSpot;
use crate::reload::{MAGAZINE_TOP_MM, SLIDE, WELL};
use crate::reloader::Reloader;

const EYES: Vec3 = Vec3::new(0, 1_600, 0);
const LEFT: usize = 0;
const RIGHT: usize = 1;
/// The pistol, its magazine and the belt's, by prop.
const PISTOL: usize = 0;
const OLD: usize = 1;
const SPARE: usize = 2;

/// A player with a pistol in the right hand, in real time.
struct Player {
    world: World,
    pos: [Vec3; 2],
    hands: [HandInput; 2],
    seen: Vec<Event>,
}

impl Player {
    fn new() -> Self {
        Self::with(WorldTunables::default())
    }

    fn with(mut t: WorldTunables) -> Self {
        t.time.min_scale = SCALE_ONE;
        let hand = Vec3::new(200, 1_250, -350);
        let level = LevelDesc {
            props: vec![PropSpot {
                kind: PropKind::Pistol,
                pos: hand,
                axis: Vec3::new(0, 0, -1),
            }],
            turret: None,
            ..LevelDesc::test_room()
        };
        let mut p = Self {
            world: World::new(level, t),
            pos: [Vec3::new(-300, 1_100, -350), hand],
            hands: [HandInput::default(); 2],
            seen: Vec::new(),
        };
        // The fist's line up, as one holding a magazine upright.
        p.hands[LEFT].fist = Some((Vec3::new(0, 1, 0), Vec3::new(0, 0, 1)));
        p.hands[RIGHT].grip = true;
        p.step();
        assert_eq!(p.world.hand(Hand::Right).held, Some(PISTOL));
        p
    }

    fn input(&self) -> TickInput {
        TickInput {
            tick_us: 8_333,
            poses: Poses {
                eyes: EYES,
                neck: EYES + Vec3::new(0, -80, 90),
                left_hand: self.pos[LEFT],
                right_hand: self.pos[RIGHT],
            },
            hands: self.hands,
            action: false,
        }
    }

    fn step(&mut self) {
        self.step_with(self.input());
    }

    fn step_with(&mut self, input: TickInput) {
        let mut events = World::new_event_buffer();
        self.world.step(&input, &mut events);
        self.seen.extend(events);
    }

    /// Presses and lets go of the magazine button.
    fn eject(&mut self) {
        self.hands[RIGHT].eject = true;
        self.step();
        self.hands[RIGHT].eject = false;
        self.step();
    }

    /// Pulls the trigger until nothing fires; returns how many rounds did.
    fn empty(&mut self) -> usize {
        let before = self.fired();
        for i in 0..20 * 30 {
            self.hands[RIGHT].trigger = i % 30 == 0;
            self.step();
        }
        self.fired() - before
    }

    fn fired(&self) -> usize {
        let fired = |e: &&Event| matches!(e, Event::GunFired { .. });
        self.seen.iter().filter(fired).count()
    }

    fn gun(&self) -> Gun {
        self.world.props()[PISTOL].gun
    }

    /// Takes a spare magazine off the belt with the left hand.
    fn take_spare(&mut self) {
        self.hands[LEFT].grip = false;
        self.pos[LEFT] = self.world.props()[SPARE].pos;
        self.step();
        self.hands[LEFT].grip = true;
        self.step();
        assert_eq!(self.world.hand(Hand::Left).held, Some(SPARE));
    }

    /// Holds it with its top `off` from the handle's mouth.
    fn offer(&mut self, off: Vec3) {
        let mouth = self.world.hand(Hand::Right).frame.to_world(WELL);
        self.pos[LEFT] = mouth + off - Vec3::new(0, MAGAZINE_TOP_MM + 25, 0);
        self.step();
    }

    /// Takes the slide and moves the hand `back` mm along the pistol.
    fn draw(&mut self, back: i32) {
        self.hands[LEFT].grip = false;
        self.pos[LEFT] = self.world.hand(Hand::Right).frame.to_world(SLIDE);
        self.step();
        self.hands[LEFT].grip = true;
        self.step();
        self.pos[LEFT] = self.pos[LEFT] + Vec3::new(0, 0, back);
        self.step();
    }
}

#[test]
fn the_button_drops_the_magazine_with_what_is_left_in_it() {
    let mut p = Player::new();
    p.hands[RIGHT].trigger = true;
    p.step();
    p.hands[RIGHT].trigger = false;
    assert_eq!(p.gun().shots_left, 7);
    p.eject();
    assert!(p.seen.contains(&Event::MagazineDropped {
        hand: Hand::Right,
        prop: PISTOL,
        magazine: OLD
    }));
    assert_eq!(p.world.props()[OLD].gun.shots_left, 6);
    assert!(matches!(p.world.props()[OLD].state, PropState::Falling(_)));
    // It falls to the floor, and the round in the chamber still fires; only that one.
    assert_eq!(p.empty(), 1);
    let old = p.world.props()[OLD];
    assert_eq!(old.state, PropState::Resting);
    assert!(old.pos.y < 100, "{old:?}");
    // Nothing more to drop.
    let drops = |p: &Player| {
        let dropped = |e: &&Event| matches!(e, Event::MagazineDropped { .. });
        p.seen.iter().filter(dropped).count()
    };
    p.eject();
    assert_eq!(drops(&p), 1);
}

#[test]
fn a_dry_pistol_needs_a_magazine_and_then_its_slide_drawn() {
    let mut p = Player::new();
    assert_eq!(p.empty(), 8);
    p.eject();
    p.take_spare();
    // Too far off, then near enough.
    p.offer(Vec3::new(0, -120, 0));
    assert_eq!(p.gun().magazine, None);
    p.offer(Vec3::new(20, -30, 10));
    assert_eq!(p.gun().magazine, Some(SPARE));
    assert_eq!(
        p.world.props()[SPARE].state,
        PropState::Loaded { gun: PISTOL }
    );
    assert_eq!(p.world.hand(Hand::Left).held, None);
    assert_eq!(p.empty(), 0, "nothing in the chamber yet");
    p.draw(15);
    assert!(p.gun().needs_slide(), "not far enough");
    p.draw(30);
    assert!(p.seen.contains(&Event::SlideDrawn {
        hand: Hand::Left,
        prop: PISTOL
    }));
    assert_eq!(p.empty(), 8);
}

#[test]
fn a_round_in_the_chamber_saves_drawing_the_slide() {
    let mut p = Player::new();
    p.eject();
    p.take_spare();
    p.offer(Vec3::ZERO);
    assert_eq!(p.gun().shots_left, 9);
    p.draw(40);
    let taken = |e: &Event| matches!(e, Event::SlideTaken { .. });
    assert!(!p.seen.iter().any(taken), "nothing to draw it for");
    assert_eq!(p.empty(), 9);
}

#[test]
fn a_full_handle_or_an_upside_down_magazine_takes_nothing() {
    let mut p = Player::new();
    p.take_spare();
    p.offer(Vec3::ZERO);
    assert_eq!(p.gun().magazine, Some(OLD));
    p.eject();
    p.offer(Vec3::ZERO);
    assert_eq!(p.gun().magazine, Some(SPARE));
    // Another, its top where the first one's was but pointing down.
    p.eject();
    p.hands[LEFT].grip = false;
    p.step();
    p.pos[LEFT] = p.world.props()[SPARE + 1].pos;
    p.hands[LEFT].fist = Some((Vec3::new(0, -1, 0), Vec3::new(0, 0, 1)));
    p.step();
    p.hands[LEFT].grip = true;
    p.step();
    assert_eq!(p.world.hand(Hand::Left).held, Some(SPARE + 1));
    let mouth = p.world.hand(Hand::Right).frame.to_world(WELL);
    p.pos[LEFT] = mouth + Vec3::new(0, MAGAZINE_TOP_MM + 25, 0);
    p.step();
    assert_eq!(p.gun().magazine, None);
}

#[test]
fn a_magazine_let_go_at_the_belt_goes_back() {
    let mut p = Player::new();
    p.take_spare();
    p.pos[LEFT] = p.pos[LEFT] + Vec3::new(0, 40, 0);
    for _ in 0..30 {
        p.step();
    }
    p.hands[LEFT].grip = false;
    p.step();
    assert_eq!(p.world.props()[SPARE].state, PropState::Belted { slot: 0 });
    // Elsewhere it falls.
    p.take_spare();
    p.pos[LEFT] = Vec3::new(-500, 1_400, -500);
    for _ in 0..30 {
        p.step();
    }
    p.hands[LEFT].grip = false;
    p.step();
    assert!(matches!(
        p.world.props()[SPARE].state,
        PropState::Falling(_)
    ));
}

#[test]
fn the_reloader_reloads_with_every_spare_magazine() {
    let mut p = Player::new();
    for reload in 0..3 {
        assert_eq!(p.empty(), 8, "before reload {reload}");
        let mut reloader = Reloader::start(&p.world).expect("a spare magazine");
        let mut ticks = 0;
        loop {
            let mut input = p.input();
            let Some((hand, pos)) = reloader.drive(&p.world, &mut input) else {
                break;
            };
            assert_eq!(hand, Hand::Left);
            p.pos[LEFT] = pos;
            p.step_with(input);
            ticks += 1;
        }
        assert!(ticks < 200, "{ticks} ticks");
        assert!(p.gun().chambered, "ready, reload {reload}");
        p.step();
    }
    assert_eq!(p.empty(), 8);
    assert_eq!(Reloader::start(&p.world), None, "none left");
}

#[test]
fn enemies_pistols_are_short_of_rounds_and_take_magazines() {
    let mut world = World::new(LevelDesc::arena(), WorldTunables::default());
    let belt = usize::from(world.tunables().reload.belt_magazines);
    for p in world.props() {
        if let (PropKind::Pistol, PropState::Carried { .. }) = (p.kind, p.state) {
            assert_eq!(p.gun.shots_left, 5);
            let magazine = p.gun.magazine.expect("one each");
            assert_eq!(world.props()[magazine].kind, PropKind::Magazine);
        }
    }
    let belted = |w: &World| {
        let on = |p: &&Prop| matches!(p.state, PropState::Belted { .. });
        w.props().iter().filter(on).count()
    };
    assert_eq!(belted(&world), belt);
    let fresh = world.digest();
    world.restart();
    assert_eq!(world.digest(), fresh);
    assert!(world.props().len() <= MAX_PROPS);
    let stress = World::new(LevelDesc::stress(), WorldTunables::default());
    assert_eq!(belted(&stress), belt, "there is room for them all");
}

#[test]
fn a_belt_of_none_has_no_magazines() {
    let mut t = WorldTunables::default();
    t.reload.belt_magazines = 0;
    let p = Player::with(t);
    assert_eq!(p.world.props().len(), 2);
    assert_eq!(Reloader::start(&p.world), None);
}
