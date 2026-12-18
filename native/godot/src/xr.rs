//! Starts the headset view when Godot's OpenXR interface is up, and asks the runtime for 120 Hz
//! once the session begins. `xr/openxr/enabled` is on for Android only (project.godot), so on the
//! desktop and in headless runs the interface never initializes and this does nothing.

use game_core::display::{requestable_refresh_rate, TARGET_REFRESH_HZ};
use godot::classes::display_server::VSyncMode;
use godot::classes::{DisplayServer, OpenXrInterface, Viewport, XrServer};
use godot::prelude::*;

/// Godot's OpenXR interface, when this build has one.
fn openxr() -> Option<Gd<OpenXrInterface>> {
    XrServer::singleton()
        .find_interface("OpenXR")?
        .try_cast::<OpenXrInterface>()
        .ok()
}

/// Switches `viewport` to the headset when OpenXR initialized at startup. Returns whether it did.
pub(crate) fn start(viewport: &mut Gd<Viewport>) -> bool {
    let Some(interface) = openxr() else {
        return false;
    };
    if !interface.is_initialized() {
        return false;
    }
    // The headset's compositor paces frames; the window's vsync would add a second wait.
    DisplayServer::singleton().window_set_vsync_mode(VSyncMode::DISABLED);
    viewport.set_use_xr(true);
    // The closure looks the interface up again rather than holding it: a reference kept in the
    // interface's own signal would be a cycle.
    interface
        .signals()
        .session_begun()
        .connect(on_session_begun);
    interface
        .signals()
        .refresh_rate_changed()
        .connect(on_refresh_rate_changed);
    godot_print!("game_godot: OpenXR initialized, viewport switched to XR");
    true
}

fn on_session_begun() {
    let Some(mut interface) = openxr() else {
        return;
    };
    let available: Vec<f32> = interface
        .get_available_display_refresh_rates()
        .iter_shared()
        .filter_map(|rate| rate.try_to::<f32>().ok())
        .collect();
    // The runtime applies a new rate a moment later, and says so with refresh_rate_changed.
    let asked = requestable_refresh_rate(&available, TARGET_REFRESH_HZ);
    if let Some(rate) = asked {
        interface.set_display_refresh_rate(rate);
    }
    let asked = asked.map_or_else(|| "nothing".to_owned(), |rate| format!("{rate} Hz"));
    godot_print!(
        "game_godot: XR session begun at {} Hz; asked for {asked} (target {TARGET_REFRESH_HZ} Hz, available {available:?})",
        interface.get_display_refresh_rate(),
    );
}

fn on_refresh_rate_changed(rate: f64) {
    godot_print!("game_godot: display refresh rate now {rate} Hz");
}
