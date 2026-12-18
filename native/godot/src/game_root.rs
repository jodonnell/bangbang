//! The main scene's node: reads the keyboard, steps the core once per physics tick and draws it.

use game_core::game::{Game, ARENA, PLAYER_SIZE};
use godot::classes::{INode2D, Input, Node2D};
use godot::global::Key;
use godot::prelude::*;

#[derive(GodotClass, Debug)]
#[class(base = Node2D)]
struct GameRoot {
    base: Base<Node2D>,
    game: Game,
    /// Off in tests and tools, which call `step` themselves.
    keyboard: bool,
}

#[godot_api]
impl INode2D for GameRoot {
    fn init(base: Base<Node2D>) -> Self {
        Self {
            base,
            game: Game::default(),
            keyboard: true,
        }
    }

    fn ready(&mut self) {
        // The Quest build: the headset shows the scene. M0b replaces this with the player rig.
        if let Some(mut viewport) = self.base().get_viewport() {
            crate::xr::start(&mut viewport);
        }
    }

    fn physics_process(&mut self, _delta: f64) {
        if self.keyboard {
            // Physical keys: WASD by position, on any keyboard layout.
            let input = Input::singleton();
            let axis = |negative: [Key; 2], positive: [Key; 2]| {
                let held = |keys: [Key; 2]| {
                    i32::from(keys.iter().any(|&key| input.is_physical_key_pressed(key)))
                };
                held(positive) - held(negative)
            };
            let dx = axis([Key::A, Key::LEFT], [Key::D, Key::RIGHT]);
            let dy = axis([Key::W, Key::UP], [Key::S, Key::DOWN]);
            self.step(dx, dy);
        }
    }

    fn draw(&mut self) {
        let arena = Rect2::new(Vector2::ZERO, Vector2i::new(ARENA.0, ARENA.1).to_vector2());
        let size = Vector2i::new(PLAYER_SIZE, PLAYER_SIZE).to_vector2();
        let player = Rect2::new(self.player_position().to_vector2() - size / 2.0, size);
        self.base_mut()
            .draw_rect(arena, Color::from_rgb(0.12, 0.14, 0.18));
        self.base_mut()
            .draw_rect(player, Color::from_rgb(0.95, 0.75, 0.3));
    }
}

#[godot_api]
impl GameRoot {
    /// One tick of the game, with the direction held on each axis (-1, 0 or 1).
    #[func]
    fn step(&mut self, dx: i32, dy: i32) {
        self.game.step(dx, dy);
        self.base_mut().queue_redraw();
    }

    /// Whether the node plays itself from the keyboard.
    #[func]
    fn set_keyboard(&mut self, on: bool) {
        self.keyboard = on;
    }

    /// Whether the node's viewport renders to the headset (OpenXR started).
    #[func]
    fn uses_xr(&self) -> bool {
        self.base().get_viewport().is_some_and(|v| v.is_using_xr())
    }

    /// The player's centre.
    #[func]
    fn player_position(&self) -> Vector2i {
        let (x, y) = self.game.player();
        Vector2i::new(x, y)
    }
}
