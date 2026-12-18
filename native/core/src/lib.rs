//! The game's rules and state. Everything here is plain Rust, so it can be unit-tested without
//! Godot.
//!
//! - `fixed`: integer vectors and the units (mm, mm/s, µs).
//! - `shape`: boxes, spheres and capsules, and swept collision against them.
//! - `clock`: the time model (time scale from the player's motion, bursts) and world time.
//! - `level`: a level's static description.
//! - `bullet`: bullets and their fixed-capacity pool.
//! - `weapon`: guns: ammo, cooldowns in world time, bursts and the shotgun's pattern.
//! - `prop`: grabbable things (guns included): held, thrown, falling, resting; hand tracking.
//! - `world`: ties it together, one `step` per physics tick.
//! - `game`: the template's 2D sample, still used by the Godot side until it moves to `world`.

pub mod bullet;
pub mod clock;
pub mod fixed;
pub mod game;
pub mod level;
pub mod prop;
pub mod shape;
pub mod weapon;
pub mod world;
