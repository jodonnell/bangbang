//! game_core as a GDExtension: the node classes. Game rules stay in the core.

mod flat;
mod frame_stream;
mod game_root;
mod input;
mod player_rig;
mod recorder;
mod xr;

// godot-rust's entry point is an unsafe trait impl; a module of its own so the allow stays local.
#[allow(unsafe_code)]
mod entry {
    use godot::prelude::*;

    struct GameExtension;

    #[gdextension]
    unsafe impl ExtensionLibrary for GameExtension {
        fn on_stage_init(stage: InitStage) {
            if stage == InitStage::MainLoop {
                // One line per start, so a device log shows the extension loaded (make quest-log).
                godot_print!(
                    "game_godot {} loaded ({} {})",
                    env!("CARGO_PKG_VERSION"),
                    std::env::consts::OS,
                    std::env::consts::ARCH
                );
            }
        }
    }
}
