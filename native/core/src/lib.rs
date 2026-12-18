//! The game's rules and state. Everything here is plain Rust, so it can be unit-tested without
//! Godot.
//!
//! - `display`: the headset's refresh rate, the tick length it gives, and counting how far the
//!   display moved on between frames.

pub mod display;
