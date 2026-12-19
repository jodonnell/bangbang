//! The world's part of reloading (`crate::reload`): the belt follows the player, a button drops the
//! pistol's magazine, one held to the handle goes in, and a hand draws the slide. All in the
//! player's real time, as everything hands do; a dropped magazine then falls in world time.

use super::{push_out, Event, HandInput, World};
use crate::fixed::{Vec3, DIR_ONE};
use crate::prop::{Flight, Hand, PropKind, PropState};
use crate::reload::{MAGAZINE_TOP_MM, SLIDE, WELL, WELL_UP};
use crate::weapon::GunKind;

impl World {
    /// The pistol in `hand`, if it holds one.
    pub(super) fn pistol_in(&self, hand: Hand) -> Option<usize> {
        self.hands[hand.index()].held.filter(|&p| {
            self.props[p]
                .kind
                .gun()
                .is_some_and(GunKind::takes_magazines)
        })
    }

    /// The magazine in `hand`, if it holds one.
    fn magazine_in(&self, hand: Hand) -> Option<usize> {
        self.hands[hand.index()]
            .held
            .filter(|&p| self.props[p].kind == PropKind::Magazine)
    }

    /// Moves the belt and what hangs on it with the player.
    pub(super) fn wear_belt(&mut self, neck: Vec3, tick_us: u32) {
        let free = Hand::ALL.map(|h| {
            let hs = &self.hands[h.index()];
            (hs.held.is_none() || self.magazine_in(h).is_some()).then_some(hs.frame.pos)
        });
        let side = match Hand::ALL.map(|h| self.pistol_in(h).is_some()) {
            [true, false] => 1,
            [false, true] => -1,
            _ => self.belt.side,
        };
        let t = self.tunables.reload;
        self.belt.follow((self.eyes, neck), free, side, tick_us, &t);
        for p in &mut self.props {
            if let PropState::Belted { slot } = p.state {
                p.pos = self.belt.slot(slot);
                p.axis = Vec3::new(0, DIR_ONE, 0);
            }
        }
    }

    /// The empty place on the belt a magazine let go of at `pos` goes back to, if it is near one.
    pub(super) fn empty_slot_at(&self, pos: Vec3) -> Option<usize> {
        (0..usize::from(self.tunables.reload.belt_magazines))
            .filter(|&slot| {
                let taken = PropState::Belted { slot };
                self.props.iter().all(|p| p.state != taken)
            })
            .map(|slot| ((self.belt.slot(slot) - pos).length(), slot))
            .filter(|(gap, _)| *gap <= self.tunables.props.reach_mm)
            .min()
            .map(|(_, slot)| slot)
    }

    /// Whether `hand`, pressing its grip, takes the slide of the pistol in the other one: only
    /// while the pistol waits for that.
    pub(super) fn take_slide(&mut self, hand: Hand, events: &mut Vec<Event>) -> bool {
        let other = hand.other();
        let Some(prop) = self.pistol_in(other) else {
            return false;
        };
        let frame = self.hands[other.index()].frame;
        let pos = self.hands[hand.index()].frame.pos;
        let near = (frame.to_world(SLIDE) - pos).length() <= self.tunables.reload.slide_reach_mm;
        if !near || !self.props[prop].gun.needs_slide() {
            return false;
        }
        self.hands[hand.index()].slide = Some((prop, frame.to_local(pos).z));
        events.push(Event::SlideTaken { hand, prop });
        true
    }

    /// After the hands have moved and gripped: the magazine button of each, then what the other
    /// hand does to the pistol.
    pub(super) fn reload(&mut self, inputs: &[HandInput; 2], events: &mut Vec<Event>) {
        for hand in Hand::ALL {
            let down = inputs[hand.index()].eject;
            let was = std::mem::replace(&mut self.hands[hand.index()].eject, down);
            if let (false, true, Some(prop)) = (was, down, self.pistol_in(hand)) {
                self.drop_magazine(hand, prop, events);
            }
        }
        for hand in Hand::ALL {
            self.insert_magazine(hand, events);
            self.draw_slide(hand, events);
        }
    }

    /// The magazine in the pistol `prop` falls out of its handle, with what is left in it.
    fn drop_magazine(&mut self, hand: Hand, prop: usize, events: &mut Vec<Event>) {
        let Some((magazine, rounds)) = self.props[prop].gun.take_magazine() else {
            return;
        };
        let t = self.tunables;
        let hs = &self.hands[hand.index()];
        let up = hs.frame.rotate(WELL_UP);
        let one = i64::from(DIR_ONE);
        // Most of the way out, falling along the handle and with the hand.
        let at = hs.frame.to_world(WELL) - up.scale(i64::from(MAGAZINE_TOP_MM) / 3, one);
        let velocity = hs.tracker.velocity(t.props.throw_window_us)
            - up.scale(t.reload.eject_speed_mm_s.into(), one);
        let radius = t.props.shape(PropKind::Magazine).radius_mm;
        let origin = push_out(&self.level.boxes, at, radius);
        let spin_axis = hs.frame.right();
        let p = &mut self.props[magazine];
        p.gun.shots_left = rounds;
        p.pos = origin;
        p.axis = up;
        p.spin_axis = spin_axis;
        p.spin_mdeg_s = 60_000;
        p.state = PropState::Falling(Flight {
            origin,
            velocity,
            age_us: 0,
            bounced: false,
        });
        events.push(Event::MagazineDropped {
            hand,
            prop,
            magazine,
        });
    }

    /// A magazine in `hand` whose top is at the handle of the other hand's empty-handled pistol,
    /// the right way up, goes in.
    fn insert_magazine(&mut self, hand: Hand, events: &mut Vec<Event>) {
        let other = hand.other();
        let (Some(magazine), Some(prop)) = (self.magazine_in(hand), self.pistol_in(other)) else {
            return;
        };
        if self.props[prop].gun.magazine.is_some() {
            return;
        }
        let frame = self.hands[other.index()].frame;
        let (up, m) = (frame.rotate(WELL_UP), self.props[magazine]);
        let one = i64::from(DIR_ONE);
        let top = m.pos + m.axis.scale(MAGAZINE_TOP_MM.into(), one);
        let near = (top - frame.to_world(WELL)).length() <= self.tunables.reload.insert_reach_mm;
        // Within 60° of the handle's line.
        if !near || m.axis.dot(up) < one * one / 2 {
            return;
        }
        self.props[prop].gun.insert(magazine, m.gun.shots_left);
        self.props[magazine].state = PropState::Loaded { gun: prop };
        let hs = &mut self.hands[hand.index()];
        hs.held = None;
        hs.prev_pose = None;
        hs.swept = None;
        hs.spent = true;
        events.push(Event::MagazineInserted {
            hand,
            prop,
            magazine,
        });
    }

    /// The hand on a slide: drawn far enough back along the pistol, it lets the first round up.
    fn draw_slide(&mut self, hand: Hand, events: &mut Vec<Event>) {
        let other = hand.other();
        let Some((prop, from)) = self.hands[hand.index()].slide else {
            return;
        };
        if self.pistol_in(other) != Some(prop) || !self.props[prop].gun.needs_slide() {
            self.hands[hand.index()].slide = None;
            return;
        }
        let pos = self.hands[hand.index()].frame.pos;
        let along = self.hands[other.index()].frame.to_local(pos).z;
        if from - along >= self.tunables.reload.slide_pull_mm {
            self.props[prop].gun.draw_slide();
            self.hands[hand.index()].slide = None;
            events.push(Event::SlideDrawn { hand, prop });
        }
    }
}
