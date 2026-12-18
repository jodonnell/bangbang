//! The game's rules and state. Everything here is plain Rust, so it can be unit-tested without
//! Godot.
//!
//! - `display`: the headset's refresh rate, the tick length it gives, and counting how far the
//!   display moved on between frames.
//! - `frame_stream`: the per-frame stream's rows and lines, and the queue the main thread hands
//!   them to a writer through.
//! - `drops`: the drops report over a stream (`make drops`, `src/bin/drops.rs`).
//! - `soak`: the self-play soak's flag, schedules and clock.
//! - `json`: a small JSON reader and string writer for the files above.

pub mod display;
pub mod drops;
pub mod frame_stream;
pub mod json;
pub mod soak;
