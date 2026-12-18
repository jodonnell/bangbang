//! The sample game: a player walks around an arena, one `step` per physics tick. Positions are
//! integers, so the same inputs always give the same game.

/// The arena's size in pixels; matches the window size in project.godot.
pub const ARENA: (i32, i32) = (1280, 720);
/// The player is a square this many pixels wide.
pub const PLAYER_SIZE: i32 = 32;
/// Pixels walked per tick along each axis.
pub const SPEED: i32 = 4;

/// Everything that changes while playing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Game {
    /// The player's centre.
    player: (i32, i32),
}

impl Default for Game {
    fn default() -> Self {
        Self {
            player: (ARENA.0 / 2, ARENA.1 / 2),
        }
    }
}

impl Game {
    #[must_use]
    pub fn player(&self) -> (i32, i32) {
        self.player
    }

    /// Advances one tick. Only the signs of `dx` and `dy` count; the arena's walls stop the player.
    pub fn step(&mut self, dx: i32, dy: i32) {
        let half = PLAYER_SIZE / 2;
        let walk =
            |at: i32, dir: i32, size: i32| (at + dir.signum() * SPEED).clamp(half, size - half);
        self.player = (
            walk(self.player.0, dx, ARENA.0),
            walk(self.player.1, dy, ARENA.1),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_by_speed_whatever_the_input_size() {
        let mut game = Game::default();
        let (x, y) = game.player();
        game.step(1, -100);
        assert_eq!(game.player(), (x + SPEED, y - SPEED));
    }

    #[test]
    fn walls_stop_the_player() {
        let mut game = Game::default();
        for _ in 0..1000 {
            game.step(-1, 1);
        }
        assert_eq!(game.player(), (PLAYER_SIZE / 2, ARENA.1 - PLAYER_SIZE / 2));
    }
}
