//! Reloading the pistol: its magazines, the belt they hang on, and how near a hand has to come.
//!
//! It works as a real one does. A pistol holds a magazine and, apart from it, the round in its
//! chamber (`weapon::Gun`). A button drops the magazine, whatever is left in it; the round in the
//! chamber stays and still fires. A magazine taken off the belt and brought up to the handle goes
//! in. After the last round the slide stays back, and a fresh magazine doesn't change that: a hand
//! takes the slide and draws it back, and it runs home with the first round. A pistol reloaded with
//! a round still in its chamber is ready at once, with one more than a magazine holds.
//!
//! Magazines are props like any other (`PropKind::Magazine`): they fall, lie about, are picked up
//! again with what is left in them, and can be thrown. `world/reloading.rs` has the rules.
//!
//! **The belt** hangs under the neck, so it follows a lean, and faces as the body does, not the
//! head: it turns only once the head has turned well away from it, and never while a free hand is
//! at it, so looking down and reaching doesn't move it. Its magazines are on the side away from the
//! hand with the pistol.

use crate::fixed::{Vec3, DIR_ONE};

/// The most magazines a belt holds.
pub const BELT_SLOTS: usize = 4;
/// Where they hang from the belt's middle, in mm: (to the side, ahead), from the front round.
const SLOTS: [(i32, i32); BELT_SLOTS] = [(85, 195), (140, 170), (185, 130), (215, 80)];
/// A hand with nothing better to do this near the belt's magazines (mm) holds the belt still.
const STILL_MM: i32 = 260;
/// The belt lags the head by up to this much: the cosine of 25°, in permille.
const SLACK_PERMILLE: i64 = 906;
/// How long the belt takes to come round (real µs).
const TURN_US: i64 = 250_000;

/// From a magazine's middle to its top, where the next round is, in mm.
pub const MAGAZINE_TOP_MM: i32 = 55;
/// Where a magazine's middle is in the hand's frame when held: the hand has its lower half.
pub const MAGAZINE_GRIP: Vec3 = Vec3::new(0, 0, 25);
/// The mouth of the pistol's handle in its hand's frame (mm; `x` right, `y` up, `z` forward).
pub const WELL: Vec3 = Vec3::new(0, -63, -15);
/// The way up the handle from there, in the same frame, of length [`DIR_ONE`].
pub const WELL_UP: Vec3 = Vec3::new(0, 15_827, 4_211);
/// Where a hand takes the slide, in the same frame.
pub const SLIDE: Vec3 = Vec3::new(0, 60, -10);

/// Every constant of reloading. The bridge fills it from the tunables resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ReloadTunables {
    /// Full magazines on the belt at the start, at most [`BELT_SLOTS`].
    pub belt_magazines: u8,
    /// How far under the neck (`clock::Poses::neck`) the belt's magazines hang, in mm.
    pub belt_below_mm: i32,
    /// A held magazine's top this near the handle's mouth goes in, in mm.
    pub insert_reach_mm: i32,
    /// A hand this near the slide takes it, in mm.
    pub slide_reach_mm: i32,
    /// How far back along the gun the hand draws the slide to let the next round up, in mm.
    pub slide_pull_mm: i32,
    /// How fast a dropped magazine leaves the handle, in mm per world second.
    pub eject_speed_mm_s: i32,
}

impl Default for ReloadTunables {
    /// Starting values, to be tuned on the headset.
    fn default() -> Self {
        Self {
            belt_magazines: 3,
            belt_below_mm: 560,
            insert_reach_mm: 70,
            slide_reach_mm: 120,
            slide_pull_mm: 25,
            eject_speed_mm_s: 1_500,
        }
    }
}

/// Where the belt is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Belt {
    /// Its middle, in mm.
    pub pos: Vec3,
    /// The way it faces: level, of length [`DIR_ONE`].
    pub forward: Vec3,
    /// The side its magazines are on: -1 the left, 1 the right.
    pub side: i32,
    /// Whether it has been placed yet: the first time, it faces as the head does at once.
    worn: bool,
}

impl Belt {
    /// A belt not worn yet, about where someone standing at `spot` would have it.
    #[must_use]
    pub fn new(spot: Vec3) -> Self {
        Self {
            pos: spot + Vec3::new(0, 950, 0),
            forward: Vec3::new(0, 0, -DIR_ONE),
            side: -1,
            worn: false,
        }
    }

    /// The way to its right.
    #[must_use]
    pub fn right(&self) -> Vec3 {
        Vec3::new(-self.forward.z, 0, self.forward.x)
    }

    /// Where the magazine in `slot` hangs.
    #[must_use]
    pub fn slot(&self, slot: usize) -> Vec3 {
        let (aside, ahead) = SLOTS[slot.min(BELT_SLOTS - 1)];
        let one = i64::from(DIR_ONE);
        self.pos
            + self.right().scale(i64::from(aside * self.side), one)
            + self.forward.scale(ahead.into(), one)
    }

    /// Moves it with the player for a tick of `tick_us`: `free` are the hands that may be reaching
    /// for it, `side` where its magazines belong.
    pub fn follow(
        &mut self,
        (eyes, neck): (Vec3, Vec3),
        free: [Option<Vec3>; 2],
        side: i32,
        tick_us: u32,
        t: &ReloadTunables,
    ) {
        self.pos = neck - Vec3::new(0, t.belt_below_mm, 0);
        let reached = |b: &Self| {
            let at = b.slot(1);
            free.iter()
                .flatten()
                .any(|h| (*h - at).length() <= STILL_MM)
        };
        if self.worn && reached(self) {
            return;
        }
        self.side = side;
        // The eyes are ahead of the neck however the head is tilted.
        let ahead = Vec3::new(eyes.x - neck.x, 0, eyes.z - neck.z).with_length(DIR_ONE);
        if ahead == Vec3::ZERO {
            return;
        }
        if !self.worn {
            self.worn = true;
            self.forward = ahead;
            return;
        }
        let one = i64::from(DIR_ONE);
        if self.forward.dot(ahead) >= SLACK_PERMILLE * one * one / 1_000 {
            return;
        }
        // Round by the side, not through the middle, when the head is right behind it.
        let ahead = if self.forward.dot(ahead) >= 0 {
            ahead
        } else if self.right().dot(ahead) >= 0 {
            self.right()
        } else {
            Vec3::ZERO - self.right()
        };
        let part = i64::from(tick_us).min(TURN_US);
        self.forward = match Vec3::lerp(self.forward, ahead, part, TURN_US).with_length(DIR_ONE) {
            Vec3::ZERO => ahead,
            turned => turned,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EYES: Vec3 = Vec3::new(0, 1_600, 0);

    /// Eyes looking along `x`, `z` (any length) from the neck.
    fn head(x: i32, z: i32) -> (Vec3, Vec3) {
        let ahead = Vec3::new(x, 0, z).with_length(90);
        (EYES, EYES - Vec3::new(0, 80, 0) - ahead)
    }

    fn worn(facing: (Vec3, Vec3)) -> Belt {
        let mut belt = Belt::new(Vec3::ZERO);
        belt.follow(facing, [None; 2], -1, 8_333, &ReloadTunables::default());
        belt
    }

    #[test]
    fn the_magazines_hang_at_the_left_hip_in_front() {
        let belt = worn(head(0, -1));
        for slot in 0..BELT_SLOTS {
            let at = belt.slot(slot);
            assert!(at.x < -50 && at.z < 60, "{at:?}");
            assert!((900..1_000).contains(&at.y), "{at:?}");
        }
        // And round the body with it: facing +x, the left is -z.
        let at = worn(head(1, 0)).slot(1);
        assert!(at.z < -100 && at.x > 0, "{at:?}");
    }

    #[test]
    fn a_glance_leaves_the_belt_and_a_turn_brings_it_round() {
        let t = ReloadTunables::default();
        let mut belt = worn(head(0, -1));
        for _ in 0..240 {
            belt.follow(head(35, -100), [None; 2], -1, 8_333, &t);
        }
        assert_eq!(belt.forward, Vec3::new(0, 0, -DIR_ONE), "19° is a glance");
        for _ in 0..240 {
            belt.follow(head(1, 0), [None; 2], -1, 8_333, &t);
        }
        let turned = f64::from(belt.forward.x) / f64::from(DIR_ONE);
        assert!(turned > 0.9, "{belt:?}");
        // Right round passes through nothing.
        belt = worn(head(0, -1));
        for _ in 0..240 {
            belt.follow(head(0, 1), [None; 2], -1, 8_333, &t);
        }
        assert!(belt.forward.z > 0, "{belt:?}");
    }

    #[test]
    fn a_reaching_hand_holds_the_belt_still() {
        let t = ReloadTunables::default();
        let mut belt = worn(head(0, -1));
        let hand = Some(belt.slot(1));
        for _ in 0..240 {
            belt.follow(head(1, 0), [hand, None], 1, 8_333, &t);
        }
        assert_eq!((belt.forward.x, belt.side), (0, -1));
        belt.follow(head(0, -1), [None; 2], 1, 8_333, &t);
        assert_eq!(belt.side, 1, "then it changes sides");
    }
}
