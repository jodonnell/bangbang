//! game_core as a GDExtension: the node classes. Game rules stay in the core.

mod game_root;

// godot-rust's entry point is an unsafe trait impl; a module of its own so the allow stays local.
#[allow(unsafe_code)]
mod entry {
    use godot::prelude::*;

    struct GameExtension;

    #[gdextension]
    unsafe impl ExtensionLibrary for GameExtension {}
}
