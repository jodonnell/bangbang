//! The game's rules and state. Everything here is plain Rust, so it can be unit-tested without
//! Godot.
//!
//! - `display`: the headset's refresh rate, the tick length it gives, and counting how far the
//!   display moved on between frames.
//! - `fixed`: integer vectors and the units (mm, mm/s, µs).
//! - `shape`: boxes, spheres and capsules, and swept collision against them.
//! - `clock`: the time model (time scale from the player's motion, bursts) and world time.
//! - `level`: a level's static description: boxes, props, the start object, doorways, enemies.
//! - `bullet`: bullets and their fixed-capacity pool.
//! - `weapon`: guns: ammo, cooldowns in world time, bursts and the shotgun's pattern.
//! - `prop`: grabbable things (guns included): held, thrown, falling, resting; hand tracking.
//! - `enemy`: enemies: authored paths in world time, the telegraph, firing, charging, striking.
//! - `world`: ties it together, one `step` per physics tick, and the level's flow (start, waves,
//!   win, death, restart).
//! - `pose`: the bridge's float boundary: headset poses (metres, floats) to a tick's integer input.
//! - `bot`: a scripted player that plays the level through, for tests and headset soaks.

#[cfg(test)]
mod alloc_count;
pub mod bot;
pub mod bullet;
pub mod clock;
pub mod display;
pub mod enemy;
pub mod fixed;
pub mod level;
pub mod pose;
pub mod prop;
pub mod shape;
pub mod weapon;
pub mod world;
