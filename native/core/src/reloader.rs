//! Reloading by itself: moves the free hand, and presses what it has to, through a whole reload of
//! the pistol in the other one: the old magazine out, a new one off the belt and in, the slide
//! drawn. It plays by the player's own rules, through the same input, and reads where it is from
//! the world each tick. The desktop game's reload key uses it (no mouse can reach a belt), and the
//! bot does.

use crate::fixed::{Vec3, DIR_ONE, US_PER_S};
use crate::prop::{Hand, PropKind, PropState};
use crate::reload::{MAGAZINE_GRIP, MAGAZINE_TOP_MM, SLIDE, WELL, WELL_UP};
use crate::weapon::GunKind;
use crate::world::{HandInput, TickInput, World};

/// How fast the hand moves, in mm per real second.
const SPEED_MM_S: i64 = 2_500;
/// How far past the slide's pull the hand goes (mm).
const PULL_MARGIN_MM: i32 = 15;
/// A reload still not done after this long (real µs) is given up.
const GIVE_UP_US: i64 = 4_000_000;

/// A reload under way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reloader {
    /// The hand with the pistol, and the pistol.
    gun: (Hand, usize),
    /// Where the other hand is, once it has set out.
    pos: Option<Vec3>,
    /// The old magazine is still to come out.
    eject: bool,
    left_us: i64,
}

impl Reloader {
    /// A reload of the pistol the player holds, if there is a loaded magazine to put in (on the
    /// belt or in the other hand), that hand has room, and the pistol isn't full.
    #[must_use]
    pub fn start(world: &World) -> Option<Self> {
        let gun = Hand::ALL.into_iter().rev().find_map(|h| {
            let prop = world.hand(h).held?;
            let kind = world.props()[prop].kind.gun()?;
            kind.takes_magazines().then_some((h, prop))
        })?;
        let pistol = world.props()[gun.1].gun;
        let held = world.hand(gun.0.other()).held;
        let ready = match held {
            Some(m) => loaded_magazine(world, m),
            None => next_on_belt(world, Vec3::ZERO).is_some(),
        };
        let only_slide = pistol.needs_slide() && held.is_none();
        let full = world.tunables().guns.stats(GunKind::Pistol).shots;
        let wants = only_slide || (ready && pistol.shots_left < full);
        wants.then_some(Self {
            gun,
            pos: None,
            eject: !only_slide && pistol.magazine.is_some(),
            left_us: GIVE_UP_US,
        })
    }

    /// Writes this tick's part of the reload over `input`. Returns the free hand and where it is,
    /// or `None` once the reload is over (done, or no longer possible), with `input` as it was.
    pub fn drive(&mut self, world: &World, input: &mut TickInput) -> Option<(Hand, Vec3)> {
        let (hand, prop) = self.gun;
        let other = hand.other();
        self.left_us -= i64::from(input.tick_us);
        if world.hand(hand).held != Some(prop) || self.left_us <= 0 {
            return None;
        }
        let pistol = world.props()[prop].gun;
        let frame = world.hand(hand).frame;
        let (up, forward) = (frame.rotate(WELL_UP), frame.forward);
        let one = i64::from(DIR_ONE);
        let home = match other {
            Hand::Left => input.poses.left_hand,
            Hand::Right => input.poses.right_hand,
        };
        let at = self.pos.unwrap_or(home);
        if pistol.magazine.is_none() {
            self.eject = false;
        }
        input.hands[hand.index()].eject = self.eject && !world.hand(hand).ejecting();
        // Where the hand goes, and whether it is closed: as it goes, or once there.
        let (to, closed) = if let Some(held) = world.hand(other).held {
            if !loaded_magazine(world, held) {
                return None;
            }
            // The magazine's top into the handle's mouth.
            let below = MAGAZINE_TOP_MM + MAGAZINE_GRIP.z;
            (frame.to_world(WELL) - up.scale(below.into(), one), true)
        } else if pistol.magazine.is_none() || self.eject {
            (next_on_belt(world, at)?, false)
        } else if let Some((_, from)) = world.hand(other).slide {
            let pull = world.tunables().reload.slide_pull_mm + PULL_MARGIN_MM;
            let mut back = frame.to_local(at);
            back.z = from - pull;
            (frame.to_world(back), true)
        } else if pistol.needs_slide() {
            // Over the top of it.
            (frame.to_world(SLIDE + Vec3::new(0, 30, 0)), false)
        } else {
            // Done: back to where the player has it.
            (home, false)
        };
        let done = !self.eject
            && pistol.magazine.is_some()
            && !pistol.needs_slide()
            && world.hand(other).held.is_none();
        let step = SPEED_MM_S * i64::from(input.tick_us) / US_PER_S;
        let way = to - at;
        let there = i64::from(way.length()) <= step;
        if done && there {
            return None;
        }
        let pos = if there {
            to
        } else {
            at + way.with_length(i32::try_from(step).unwrap_or(i32::MAX))
        };
        self.pos = Some(pos);
        match other {
            Hand::Left => input.poses.left_hand = pos,
            Hand::Right => input.poses.right_hand = pos,
        }
        input.hands[other.index()] = HandInput {
            forward,
            up: frame.up,
            // The thumb up the handle, the knuckles ahead.
            fist: Some((up, Vec3::ZERO - forward)),
            grip: closed || there,
            trigger: false,
            eject: false,
        };
        Some((other, pos))
    }
}

/// Whether prop `i` is a magazine with rounds in it.
fn loaded_magazine(world: &World, i: usize) -> bool {
    let p = &world.props()[i];
    p.kind == PropKind::Magazine && p.gun.shots_left > 0
}

/// Where the loaded magazine on the belt nearest `at` is.
fn next_on_belt(world: &World, at: Vec3) -> Option<Vec3> {
    let props = world.props().iter().enumerate();
    props
        .filter(|(i, p)| matches!(p.state, PropState::Belted { .. }) && loaded_magazine(world, *i))
        .min_by_key(|(i, p)| ((p.pos - at).length(), *i))
        .map(|(_, p)| p.pos)
}
