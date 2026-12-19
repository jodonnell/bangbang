//! The game's rules and state. Everything here is plain Rust, so it can be unit-tested without
//! Godot.
//!
//! - `display`: the headset's refresh rate, the tick length it gives, and counting how far the
//!   display moved on between frames.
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
//! - `pose`: the bridge's float boundary: headset poses (metres, floats) to a tick's integer input.
//! - `burst`: the pieces a killed automaton flies apart into, laid out once at load (presentation
//!   data, kept here to be unit-tested).
//! - `bot`: a scripted player that plays the level through, for tests and headset soaks.
//! - `stress`: the stress schedule: the content caps (enemies, bullets, bursts) held at once on
//!   the stress level, for the renderer A/B and soaks.
//! - `vrapi`: reads the Quest runtime's once-a-second `VrApi` log lines a soak captures.
//! - `frame_stream`: the per-frame stream's rows and lines, and the queue the main thread hands
//!   them to a writer through.
//! - `drops`: the drops report over a stream (`make drops`, `src/bin/drops.rs`).
//! - `soak`: the self-play soak's flag, schedules and clock.
//! - `json`: a small JSON reader and string writer for the files above.

#[cfg(test)]
mod alloc_count;
pub mod bot;
pub mod broad;
pub mod bullet;
pub mod burst;
pub mod clock;
pub mod display;
pub mod drops;
pub mod enemy;
pub mod fixed;
pub mod frame_stream;
pub mod json;
pub mod level;
pub mod pose;
pub mod prop;
pub mod reload;
pub mod reloader;
pub mod shape;
pub mod soak;
pub mod stress;
#[cfg(test)]
mod test_rng;
pub mod vrapi;
pub mod weapon;
pub mod world;
