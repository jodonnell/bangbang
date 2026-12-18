//! The game's rules and state. Everything here is plain Rust, so it can be unit-tested without
//! Godot.
//!
//! - `fixed`: integer vectors and the units (mm, mm/s, µs).
//! - `shape`: boxes, spheres and capsules, and swept collision against them.
//! - `broad`: a grid over the level's boxes, so a bullet is swept only against the boxes near it.
//! - `clock`: the time model (time scale from the player's motion, bursts) and world time.
//! - `level`: a level's static description: boxes, props, the start object, doorways, enemies.
//! - `bullet`: bullets and their fixed-capacity pool.
//! - `weapon`: guns: ammo, cooldowns in world time, bursts and the shotgun's pattern.
//! - `prop`: grabbable things (guns included): held, thrown, falling, resting; hand tracking.
//! - `enemy`: enemies: authored paths in world time, the telegraph, firing, charging, striking.
//! - `world`: ties it together, one `step` per physics tick, and the level's flow (start, waves,
//!   win, death, restart).
//! - `bot`: a scripted player that plays the level through, for tests and headset soaks.
//! - `game`: the template's 2D sample, still used by the Godot side until it moves to `world`.

#[cfg(test)]
mod alloc_count;
pub mod bot;
pub mod broad;
pub mod bullet;
pub mod clock;
pub mod enemy;
pub mod fixed;
pub mod game;
pub mod level;
pub mod prop;
pub mod shape;
#[cfg(test)]
mod test_rng;
pub mod weapon;
pub mod world;
