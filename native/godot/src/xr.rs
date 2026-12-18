//! Godot's OpenXR interface: starting the headset view and asking the runtime for 120 Hz once the
//! session begins (`PlayerRig` listens to the session's signals). `xr/openxr/enabled` is on for Android
//! only (project.godot), so on the desktop and in headless runs the interface exists but never
//! initializes, and `start` does nothing.

use game_core::display::{foveates_through_vrs, requestable_refresh_rate, TARGET_REFRESH_HZ};
use godot::classes::display_server::VSyncMode;
use godot::classes::viewport::VrsMode;
use godot::classes::{DisplayServer, OpenXrInterface, RenderingServer, Viewport, XrServer};
use godot::prelude::*;

/// Godot's OpenXR interface, when this build has one (initialized or not).
pub(crate) fn openxr() -> Option<Gd<OpenXrInterface>> {
    XrServer::singleton()
        .find_interface("OpenXR")?
        .try_cast::<OpenXrInterface>()
        .ok()
}

/// Switches `viewport` to the headset when OpenXR initialized at startup, and returns the
/// interface; `None` (and nothing changed) without one. Under the Mobile renderer the viewport also
/// takes the XR VRS mode, without which it applies no foveation (`foveates_through_vrs`).
pub(crate) fn start(viewport: &mut Gd<Viewport>) -> Option<Gd<OpenXrInterface>> {
    let interface = openxr()?;
    if !interface.is_initialized() {
        return None;
    }
    // The headset's compositor paces frames; the window's vsync would add a second wait.
    DisplayServer::singleton().window_set_vsync_mode(VSyncMode::DISABLED);
    viewport.set_use_xr(true);
    let renderer = RenderingServer::singleton().get_current_rendering_method();
    if foveates_through_vrs(&renderer.to_string()) {
        viewport.set_vrs_mode(VrsMode::XR);
    }
    Some(interface)
}

/// Asks the runtime for the target rate (120 Hz) if it offers it, and logs what it offered. Called
/// by `PlayerRig` when the session begins. Returns the rate the display runs at now; the runtime
/// applies a new one a moment later, and says so with `refresh_rate_changed`.
pub(crate) fn ask_for_target_rate() -> Option<f32> {
    let mut interface = openxr()?;
    let available: Vec<f32> = interface
        .get_available_display_refresh_rates()
        .iter_shared()
        .filter_map(|rate| rate.try_to::<f32>().ok())
        .collect();
    let asked = requestable_refresh_rate(&available, TARGET_REFRESH_HZ);
    if let Some(rate) = asked {
        interface.set_display_refresh_rate(rate);
    }
    let now = interface.get_display_refresh_rate();
    let asked = asked.map_or_else(|| "nothing".to_owned(), |rate| format!("{rate} Hz"));
    godot_print!(
        "game_godot: XR session begun at {now} Hz; asked for {asked} (target {TARGET_REFRESH_HZ} Hz, available {available:?})",
    );
    Some(now)
}
