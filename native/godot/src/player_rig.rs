//! `PlayerRig`: the player's body in the scene. An `XROrigin3D` that owns the camera and two
//! hands in gloves (`gloves.rs`), and produces the tick's [`InputSnapshot`] from one of three sources:
//!
//! - **XR**: the headset and controllers through Godot's OpenXR interface, when it initialized
//!   (the Quest build). The head is `XRServer`'s HMD transform; each hand is its controller
//!   tracker's grip pose and its `trigger`, `trigger_click`, `grip`, `grip_click` and `ax_button` actions
//!   (`openxr_action_map.tres`). The camera is an `XRCamera3D`, which Godot moves itself.
//! - **Flat**: mouse and keyboard when it did not (the desktop, the tests, the smoke run); see
//!   `flat.rs` for the bindings. `drive_flat()` replaces the devices with a test's controls.
//! - **Scripted**: poses a test or tool gives (`script_poses()`), played one per tick, the last
//!   one held; or a built-in sway (`script_demo()`), for the smoke run.
//!
//! The rig does not tick itself: `GameRoot` calls [`PlayerRig::tick`] once per frame, so the
//! snapshot is sampled exactly once per tick and the rig needs no `_process` of its own. A tick
//! reads the source, moves the hands (and, without a headset, the camera) to the snapshot, and
//! allocates nothing.
//!
//! While the rig is in the tree it listens to the OpenXR session (connected on entering, cut on
//! leaving, so never twice): it asks for 120 Hz when the session begins, caches the refresh rate
//! when the runtime changes it (so a tick reads no rate from the engine), and tracks whether the
//! session has focus; `GameRoot` holds the ticks while it does not (a system menu, Guardian).

use game_core::display::{tick_us, DESKTOP_TICK_US, TARGET_REFRESH_HZ};
use godot::classes::display_server::VSyncMode;
use godot::classes::input::MouseMode;
use godot::classes::open_xr_interface::SessionState;
use godot::classes::xr_pose::TrackingConfidence;
use godot::classes::{
    DisplayServer, Engine, IXrOrigin3D, Input, InputEvent, InputEventKey, InputEventMouseButton,
    InputEventMouseMotion, OpenXrApiExtension, XrCamera3D, XrOrigin3D, XrPositionalTracker,
    XrServer,
};
use godot::global::{Key, MouseButton};
use godot::prelude::*;
use godot::signal::ConnectHandle;

use crate::flat::{FlatControls, FlatRig, MOUSE_RADIANS_PER_PIXEL};
use crate::gloves::{Glove, Hold, GRIP_TILT};
use crate::input::{HandInput, InputSnapshot, HAND_KEYS, LEFT, RIGHT};

/// The camera's near plane (m): close enough for a hand at the face.
const CAMERA_NEAR: f32 = 0.05;
/// The node names of what the rig builds.
const CAMERA_NAME: &str = "Camera";
const HAND_NAMES: [&str; 2] = ["LeftHand", "RightHand"];

/// Whether the OpenXR session has the input focus, as its signals last said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    /// No session has said (the desktop): ticks run.
    Unknown,
    Focused,
    /// Visible behind a system menu or Guardian, synchronized but not yet shown, or stopping:
    /// ticks are held.
    Unfocused,
}

/// The focus a session in `state` gives: focused, or held.
fn focus_in(state: SessionState) -> Focus {
    if state == SessionState::FOCUSED {
        Focus::Focused
    } else {
        Focus::Unfocused
    }
}

/// The rig's transform that puts a headset at `hmd` (in the rig's space) at `head`'s position (in
/// the world), looking along `head`'s horizontal forward: a turn about the vertical and a shift,
/// so the headset's own pitch and roll stay (`PlayerRig::show_poses`).
pub(crate) fn origin_for(hmd: Transform3D, head: Transform3D) -> Transform3D {
    let flat = |basis: Basis| {
        let forward = -basis.col_c();
        let flat = Vector3::new(forward.x, 0.0, forward.z);
        if flat.length_squared() < 1e-8 {
            Vector3::FORWARD
        } else {
            flat.normalized()
        }
    };
    let yaw = |forward: Vector3| forward.x.atan2(-forward.z);
    // Turn the headset's heading onto the wanted one.
    let turn = Basis::from_axis_angle(Vector3::UP, yaw(flat(hmd.basis)) - yaw(flat(head.basis)));
    let shift = head.origin - turn * hmd.origin;
    Transform3D::new(turn, shift)
}

/// Where the tick's input comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    /// The headset when OpenXR runs, else the flat rig.
    Live,
    /// `script_poses()`'s list.
    Scripted,
    /// The built-in sway.
    Demo,
}

/// Not `Debug`: godot-rust's `ConnectHandle` is not.
#[derive(GodotClass)]
#[class(base = XrOrigin3D)]
pub(crate) struct PlayerRig {
    base: Base<XrOrigin3D>,
    source: Source,
    /// The last tick's input.
    snapshot: InputSnapshot,
    /// Set while OpenXR runs this rig's viewport.
    xr: Option<XrInput>,
    /// The OpenXR session's signals, connected while the rig is in the tree.
    connections: Vec<ConnectHandle>,
    focus: Focus,
    /// The display's refresh rate (Hz), from the session's signals; read once when OpenXR starts.
    refresh_hz: f32,
    flat: FlatRig,
    /// A test's controls, used instead of the devices.
    flat_override: Option<FlatControls>,
    /// Mouse motion since the last tick (radians), while the mouse is captured.
    look_pending: Vector2,
    /// After the click that captured the mouse: no trigger until every button is up.
    triggers_held_off: bool,
    script: Vec<InputSnapshot>,
    /// Ticks played from the script.
    script_ticks: usize,
    /// Real time the demo has played (s).
    demo_seconds: f32,
    /// A test's predicted display time (ns), used instead of the headset's (`inject_display_time`).
    injected_display_ns: Option<i64>,
    camera: Option<Gd<XrCamera3D>>,
    hands: [Option<Gd<Node3D>>; 2],
    hands_shown: [bool; 2],
    gloves: [Option<Glove>; 2],
    /// `show_poses` has put the hands at aim poses from the world (the bot, the stress schedule).
    shows_poses: bool,
}

#[godot_api]
impl IXrOrigin3D for PlayerRig {
    fn init(base: Base<XrOrigin3D>) -> Self {
        Self {
            base,
            source: Source::Live,
            snapshot: FlatRig::default().snapshot(&FlatControls::default()),
            xr: None,
            connections: Vec::new(),
            focus: Focus::Unknown,
            refresh_hz: TARGET_REFRESH_HZ,
            flat: FlatRig::default(),
            flat_override: None,
            look_pending: Vector2::ZERO,
            triggers_held_off: false,
            script: Vec::new(),
            script_ticks: 0,
            demo_seconds: 0.0,
            injected_display_ns: None,
            camera: None,
            hands: [None, None],
            hands_shown: [true, true],
            gloves: [None, None],
            shows_poses: false,
        }
    }

    /// Starts the headset view when OpenXR is up and connects its signals. Paired with `exit_tree`,
    /// which disconnects them, so re-entering the tree never connects them twice.
    fn enter_tree(&mut self) {
        if let Some(interface) = crate::xr::openxr() {
            // Connected whether or not the interface initialized, so the headless tests can count
            // them and drive them by emitting the signals.
            self.connections.extend([
                interface
                    .signals()
                    .session_begun()
                    .connect_other(&*self, Self::on_session_begun),
                interface
                    .signals()
                    .refresh_rate_changed()
                    .connect_other(&*self, Self::on_refresh_rate_changed),
                interface
                    .signals()
                    .session_focussed()
                    .connect_other(&*self, Self::on_focused),
                interface
                    .signals()
                    .session_visible()
                    .connect_other(&*self, Self::on_unfocused),
                interface
                    .signals()
                    .session_synchronized()
                    .connect_other(&*self, Self::on_unfocused),
                interface
                    .signals()
                    .session_stopping()
                    .connect_other(&*self, Self::on_unfocused),
                interface
                    .signals()
                    .session_loss_pending()
                    .connect_other(&*self, Self::on_unfocused),
            ]);
        }
        let started = self
            .base()
            .get_viewport()
            .and_then(|mut viewport| crate::xr::start(&mut viewport));
        if let Some(interface) = started {
            if self.xr.is_none() {
                godot_print!("game_godot: OpenXR initialized, viewport switched to XR");
                // As the session stands now (a rig made into a running, focused session gets
                // no new session_focussed), then as its signals say.
                self.focus = focus_in(interface.get_session_state());
                self.refresh_hz = interface.get_display_refresh_rate();
            }
            self.xr = Some(XrInput::new());
        }
    }

    fn exit_tree(&mut self) {
        for connection in self.connections.drain(..) {
            if connection.is_connected() {
                connection.disconnect();
            }
        }
    }

    fn ready(&mut self) {
        self.base_mut().set_current(true);
        self.build_children();
        if self.xr.is_none() && DisplayServer::singleton().get_name() != "headless" {
            // The flat rig ticks 1/120 s a frame, so it plays at real speed only at 120 frames a
            // second: on any monitor, without vsync and capped there.
            DisplayServer::singleton().window_set_vsync_mode(VSyncMode::DISABLED);
            Engine::singleton().set_max_fps(120);
        }
        let mode = if self.xr.is_some() { "XR" } else { "flat" };
        godot_print!("game_godot: player rig ready ({mode})");
        let snapshot = self.snapshot;
        self.show(&snapshot);
    }

    fn unhandled_input(&mut self, event: Gd<InputEvent>) {
        if self.xr.is_some() || self.source != Source::Live || self.flat_override.is_some() {
            return;
        }
        let mut input = Input::singleton();
        let captured = input.get_mouse_mode() == MouseMode::CAPTURED;
        let handled = if let Ok(motion) = event.clone().try_cast::<InputEventMouseMotion>() {
            if captured {
                self.look_pending += motion.get_relative() * MOUSE_RADIANS_PER_PIXEL;
            }
            captured
        } else if let Ok(button) = event.clone().try_cast::<InputEventMouseButton>() {
            if !captured && button.is_pressed() {
                input.set_mouse_mode(MouseMode::CAPTURED);
                self.triggers_held_off = true;
                true
            } else {
                false
            }
        } else if let Ok(key) = event.try_cast::<InputEventKey>() {
            if captured && key.is_pressed() && key.get_keycode() == Key::ESCAPE {
                input.set_mouse_mode(MouseMode::VISIBLE);
                true
            } else {
                false
            }
        } else {
            false
        };
        if handled {
            if let Some(mut viewport) = self.base().get_viewport() {
                viewport.set_input_as_handled();
            }
        }
    }
}

#[godot_api]
impl PlayerRig {
    /// Where the input comes from: "xr", "flat", "scripted" or "demo".
    #[func]
    fn source_name(&self) -> GString {
        GString::from(match self.source {
            Source::Live if self.xr.is_some() => "xr",
            Source::Live => "flat",
            Source::Scripted => "scripted",
            Source::Demo => "demo",
        })
    }

    /// Whether the headset drives the rig (OpenXR initialized and runs the viewport).
    #[func]
    pub(crate) fn uses_xr(&self) -> bool {
        self.xr.is_some()
    }

    /// Plays `frames` (input dictionaries, input.rs) one per tick from the next tick on, holding
    /// the last; an empty list goes back to the live source.
    #[func]
    fn script_poses(&mut self, frames: Array<VarDictionary>) {
        self.script = frames
            .iter_shared()
            .map(|frame| InputSnapshot::from_dictionary(&frame))
            .collect();
        self.script_ticks = 0;
        self.source = if self.script.is_empty() {
            Source::Live
        } else {
            Source::Scripted
        };
    }

    /// Where a soak puts the rig on the headset so the headset at `hmd` (rig space) sees from
    /// `head` (world): `origin_for`, for the tests (no headset runs headless).
    #[func]
    fn xr_origin_for(hmd: Transform3D, head: Transform3D) -> Transform3D {
        origin_for(hmd, head)
    }

    /// Plays the built-in sway from the next tick on: the head drifts and both hands circle, a
    /// trigger now and then. Deterministic.
    #[func]
    pub(crate) fn script_demo(&mut self) {
        self.script.clear();
        self.demo_seconds = 0.0;
        self.source = Source::Demo;
    }

    /// Drives the flat rig with `controls` instead of the mouse and keyboard, every tick until
    /// called again; an empty dictionary goes back to the devices. Keys (all optional): `look`
    /// (Vector2, radians this tick: x turns right, y tilts down), `walk` (Vector2: x right, y
    /// forward), `nudge` (Vector2: x right, y up), and the flags `crouch`, `raise`, `punch_left`,
    /// `punch_right`, `trigger_left`, `trigger_right`, `grip_left`, `grip_right`, `reload`.
    #[func]
    fn drive_flat(&mut self, controls: VarDictionary) {
        self.source = Source::Live;
        if controls.is_empty() {
            self.flat_override = None;
            return;
        }
        let vector = |key: &str| {
            controls
                .get(key)
                .and_then(|value| value.try_to::<Vector2>().ok())
                .unwrap_or(Vector2::ZERO)
        };
        let flag = |key: &str| {
            controls
                .get(key)
                .and_then(|value| value.try_to::<bool>().ok())
                .unwrap_or(false)
        };
        let by_hand = |what: &str| HAND_KEYS.map(|hand| flag(&format!("{what}_{hand}")));
        self.flat_override = Some(FlatControls {
            look: vector("look"),
            walk: vector("walk"),
            crouch: flag("crouch"),
            raise: flag("raise"),
            punch: by_hand("punch"),
            nudge: vector("nudge"),
            trigger: by_hand("trigger"),
            grip: by_hand("grip"),
            reload: flag("reload"),
        });
    }

    /// The last tick's input as a dictionary (input.rs). Allocates: for tests and tools.
    #[func]
    pub(crate) fn snapshot(&self) -> VarDictionary {
        self.snapshot.to_dictionary()
    }

    /// A test seam: the input read once from `XRServer`'s trackers, as a headset's tick reads it, as
    /// a dictionary (input.rs). Leaves the rig as it was. Allocates: for tests.
    #[func]
    fn read_trackers(&self) -> VarDictionary {
        XrInput::new().read(&self.snapshot).to_dictionary()
    }

    /// The glove of hand `side` (0 left, 1 right) as drawn: {hold ("nothing", "gun", "smg",
    /// "bat", "bottle", "mug", "ashtray"), tilt (degrees up from the aim), curl (the thumb, the index finger and the others,
    /// 0 to 1)}; empty without one. Allocates: for tests.
    #[func]
    fn glove_info(&self, side: i64) -> VarDictionary {
        usize::try_from(side)
            .ok()
            .and_then(|side| self.gloves.get(side)?.as_ref())
            .map_or_else(VarDictionary::new, Glove::info)
    }

    /// Puts the flat rig back at the start: standing at the origin, looking ahead, hands at rest.
    #[func]
    fn reset_flat(&mut self) {
        self.flat = FlatRig::default();
    }

    /// A test seam: from the next tick on, the predicted display time (ns, 0 for none) is `ns`
    /// rather than the headset's, so a headless suite can play late and stalled frames.
    #[func]
    fn inject_display_time(&mut self, ns: i64) {
        self.injected_display_ns = Some(ns);
    }

    /// Ends `inject_display_time`: the display time is the headset's again (0 without one).
    #[func]
    fn clear_display_time(&mut self) {
        self.injected_display_ns = None;
    }

    /// Whether ticks are held in OpenXR session state `state` (`OpenXRInterface.SessionState`):
    /// all but focused. How the rig starts when OpenXR is already up.
    #[func]
    fn holds_ticks_in_state(state: i64) -> bool {
        let state = i32::try_from(state)
            .ok()
            .and_then(SessionState::try_from_ord)
            .unwrap_or(SessionState::UNKNOWN);
        focus_in(state) == Focus::Unfocused
    }

    /// Whether `GameRoot` holds the ticks: the OpenXR session said it lost the input focus.
    #[func]
    pub(crate) fn holds_ticks(&self) -> bool {
        self.focus == Focus::Unfocused
    }

    /// The display's refresh rate (Hz) as last reported by the session (the target until then).
    #[func]
    pub(crate) fn refresh_rate(&self) -> f32 {
        self.refresh_hz
    }
}

/// The OpenXR session's signals.
impl PlayerRig {
    fn on_session_begun(&mut self) {
        if let Some(rate) = crate::xr::ask_for_target_rate() {
            self.refresh_hz = rate;
        }
    }

    fn on_refresh_rate_changed(&mut self, rate: f64) {
        godot_print!("game_godot: display refresh rate now {rate} Hz");
        #[allow(clippy::cast_possible_truncation)] // A refresh rate.
        let rate = rate as f32;
        self.refresh_hz = rate;
    }

    fn on_focused(&mut self) {
        if self.focus != Focus::Focused {
            godot_print!("game_godot: XR session focused, ticks run");
        }
        self.focus = Focus::Focused;
    }

    fn on_unfocused(&mut self) {
        if self.focus == Focus::Focused {
            godot_print!("game_godot: XR session lost focus, ticks held");
        }
        self.focus = Focus::Unfocused;
    }
}

impl PlayerRig {
    /// The session's focus as the frame stream records it: unknown (no session has said), focused
    /// or held.
    pub(crate) fn stream_focus(&self) -> game_core::frame_stream::Focus {
        use game_core::frame_stream::Focus as Row;
        match self.focus {
            Focus::Unknown => Row::Unknown,
            Focus::Focused => Row::Focused,
            Focus::Unfocused => Row::Held,
        }
    }

    /// The display period (µs): the headset's at its cached refresh rate, or 1/120 s without one.
    pub(crate) fn period_us(&self) -> u32 {
        if self.xr.is_some() {
            tick_us(self.refresh_hz)
        } else {
            DESKTOP_TICK_US
        }
    }

    /// The predicted display time of the frame being made (ns, OpenXR's clock), 0 without a
    /// headset session.
    pub(crate) fn display_time_ns(&self) -> i64 {
        self.injected_display_ns
            .unwrap_or_else(|| self.xr.as_ref().map_or(0, XrInput::display_time_ns))
    }

    /// Samples the input for one tick of `tick_us` and shows it. Called once per frame by
    /// `GameRoot`.
    pub(crate) fn tick(&mut self, tick_us: u32) -> &InputSnapshot {
        #[allow(clippy::cast_precision_loss)] // A tick is a few thousand µs.
        let dt = tick_us as f32 / 1e6;
        let snapshot = match self.source {
            Source::Live => match self.xr.as_mut() {
                Some(xr) => xr.read(&self.snapshot),
                None => {
                    let controls = self.flat_controls();
                    self.flat.advance(&controls, dt);
                    self.flat.snapshot(&controls)
                }
            },
            Source::Scripted => {
                let at = self.script_ticks.min(self.script.len().saturating_sub(1));
                self.script_ticks += 1;
                self.script.get(at).copied().unwrap_or(self.snapshot)
            }
            Source::Demo => {
                self.demo_seconds += dt;
                demo_snapshot(self.demo_seconds)
            }
        };
        let snapshot = snapshot.released_when_untracked(&self.snapshot);
        self.snapshot = snapshot;
        self.show(&snapshot);
        for (glove, hand) in self.gloves.iter_mut().zip(&snapshot.hands) {
            if let Some(glove) = glove.as_mut().filter(|_| hand.tracked || self.shows_poses) {
                // A hand with an aim of its own is in the controller's grip pose; without one (or
                // in poses shown from the world) its basis is the aim's.
                let in_grip = hand.aim.is_some() && !self.shows_poses;
                let tilt = if in_grip { GRIP_TILT } else { 0.0 };
                glove.tick(dt, hand.trigger, hand.grip, tilt);
            }
        }
        &self.snapshot
    }

    /// Shows poses that did not come from the rig's own source (the bot or the stress schedule
    /// playing a soak): the hands at `hands` (left, right) and the camera at `head`'s position, in
    /// the world. Without a headset the camera takes `head` as it is. With one the camera follows
    /// the headset, so the rig itself (the `XROrigin3D`) moves instead: turned about the vertical
    /// so the headset looks along `head`'s horizontal forward, and shifted so the headset's eyes
    /// sit at `head`'s position; the headset's own pitch and roll stay (a soak's headset lies on a
    /// table). The next tick's own snapshot moves the hands back; the rig stays where it was put.
    pub(crate) fn show_poses(&mut self, head: Transform3D, hands: [Transform3D; 2]) {
        self.shows_poses = true;
        let origin = match self.xr {
            None => {
                if let Some(camera) = self.camera.as_mut() {
                    camera.set_transform(head);
                }
                Transform3D::IDENTITY
            }
            Some(_) => {
                let origin = origin_for(self.snapshot.head, head);
                self.base_mut().set_transform(origin);
                origin
            }
        };
        let to_rig = origin.affine_inverse();
        for (side, (node, transform)) in self.hands.iter_mut().zip(hands).enumerate() {
            if let Some(node) = node.as_mut() {
                node.set_transform(to_rig * transform);
                // Controllers lying untracked must not hide them: a soak draws what a player sees.
                if !self.hands_shown[side] {
                    self.hands_shown[side] = true;
                    node.set_visible(true);
                }
            }
        }
    }

    /// Shows hand `side` at `at` for this frame, wherever the input has it (a reload the game does).
    pub(crate) fn place_hand(&mut self, side: usize, at: Transform3D) {
        if let Some(Some(hand)) = self.hands.get_mut(side) {
            hand.set_transform(at);
        }
    }

    /// What hand `side` holds, for its glove (shown from the next tick on).
    pub(crate) fn set_hold(&mut self, side: usize, hold: Hold) {
        if let Some(glove) = self.gloves.get_mut(side).and_then(Option::as_mut) {
            glove.set_hold(hold);
        }
    }

    /// The node on the cuff of hand `side`, where a watch is read (the hand's own without a glove),
    /// once the rig is ready.
    pub(crate) fn wrist_node(&self, side: usize) -> Option<Gd<Node3D>> {
        match self.gloves.get(side) {
            Some(Some(glove)) => Some(glove.wrist()),
            _ => self.hands.get(side).cloned().flatten(),
        }
    }

    /// The camera's node, once the rig is ready (the death flash hangs on it).
    pub(crate) fn camera_node(&self) -> Option<Gd<Node3D>> {
        self.camera.as_ref().map(|c| c.clone().upcast())
    }

    /// The camera's transform in the rig's space (the headset's, or the flat rig's head).
    pub(crate) fn camera_transform(&self) -> Transform3D {
        self.camera
            .as_ref()
            .map_or(Transform3D::IDENTITY, |camera| camera.get_transform())
    }

    /// The tick's flat controls: a test's, or the mouse and keyboard's (flat.rs's bindings).
    fn flat_controls(&mut self) -> FlatControls {
        if let Some(controls) = self.flat_override {
            return controls;
        }
        let input = Input::singleton();
        let key = |key: Key| input.is_physical_key_pressed(key);
        let axis = |negative: Key, positive: Key| {
            f32::from(u8::from(key(positive))) - f32::from(u8::from(key(negative)))
        };
        let captured = input.get_mouse_mode() == MouseMode::CAPTURED;
        let left_button = input.is_mouse_button_pressed(MouseButton::LEFT);
        let right_button = input.is_mouse_button_pressed(MouseButton::RIGHT);
        if !left_button && !right_button {
            self.triggers_held_off = false;
        }
        let triggers = captured && !self.triggers_held_off;
        let look = std::mem::take(&mut self.look_pending);
        FlatControls {
            look,
            walk: Vector2::new(axis(Key::A, Key::D), axis(Key::S, Key::W)),
            crouch: key(Key::C),
            raise: key(Key::SPACE),
            punch: [key(Key::Z), key(Key::X)],
            nudge: Vector2::new(axis(Key::LEFT, Key::RIGHT), axis(Key::DOWN, Key::UP)),
            // The left button is the right hand's trigger, as a right-handed mouse fires.
            trigger: [triggers && right_button, triggers && left_button],
            grip: [key(Key::Q), key(Key::E)],
            reload: key(Key::R),
        }
    }

    /// Moves the hands (and, without a headset, the camera) to `snapshot`. A hand shows only
    /// while tracked; its visibility is set only when that changes.
    fn show(&mut self, snapshot: &InputSnapshot) {
        if self.xr.is_none() {
            if let Some(camera) = self.camera.as_mut() {
                camera.set_transform(snapshot.head);
            }
        }
        for side in [LEFT, RIGHT] {
            let hand = &snapshot.hands[side];
            let Some(node) = self.hands[side].as_mut() else {
                continue;
            };
            if hand.tracked {
                node.set_transform(hand.transform);
            }
            if self.hands_shown[side] != hand.tracked && !self.shows_poses {
                self.hands_shown[side] = hand.tracked;
                node.set_visible(hand.tracked);
            }
        }
    }

    /// The camera and the two gloves, built once (kept when the scene already has them).
    fn build_children(&mut self) {
        let mut camera = self
            .base()
            .try_get_node_as::<XrCamera3D>(CAMERA_NAME)
            .unwrap_or_else(|| {
                let mut camera = XrCamera3D::new_alloc();
                camera.set_name(CAMERA_NAME);
                self.base_mut().add_child(&camera);
                camera
            });
        camera.set_near(CAMERA_NEAR);
        camera.set_current(true);
        self.camera = Some(camera);
        for side in [LEFT, RIGHT] {
            let hand = self
                .base()
                .try_get_node_as::<Node3D>(HAND_NAMES[side])
                .unwrap_or_else(|| {
                    let mut hand = Node3D::new_alloc();
                    hand.set_name(HAND_NAMES[side]);
                    self.gloves[side] = Glove::new(side, &mut hand);
                    self.base_mut().add_child(&hand);
                    hand
                });
            self.hands[side] = Some(hand);
        }
    }
}

/// The built-in sway `t` seconds in: the head drifts side to side, the hands circle in front of
/// it, each trigger pulled for a quarter of every second.
fn demo_snapshot(t: f32) -> InputSnapshot {
    let head = Vector3::new(0.1 * (t * 1.3).sin(), 1.6, 0.0);
    let hand = |side: usize| {
        let sign = if side == LEFT { -1.0 } else { 1.0 };
        let phase = t * 3.0 + if side == LEFT { 0.0 } else { 1.5 };
        let at = head
            + Vector3::new(
                sign * 0.2 + 0.08 * phase.cos(),
                -0.3 + 0.08 * phase.sin(),
                -0.4,
            );
        let pulled = (t + 0.5 * sign).rem_euclid(1.0) < 0.25;
        HandInput {
            tracked: true,
            transform: Transform3D::new(Basis::IDENTITY, at),
            aim: None,
            trigger: if pulled { 1.0 } else { 0.0 },
            trigger_pressed: pulled,
            grip: 0.0,
            grip_pressed: false,
            eject: false,
        }
    };
    InputSnapshot {
        head: Transform3D::new(Basis::IDENTITY, head),
        head_tracked: true,
        hands: [hand(LEFT), hand(RIGHT)],
        reload: false,
    }
}

/// Reading the headset: the OpenXR API (for the display time), the names it is read by (made once, so a tick allocates
/// nothing) and which hands have been seen, for the headset log.
#[derive(Debug)]
struct XrInput {
    api: Gd<OpenXrApiExtension>,
    head_tracker: StringName,
    head_pose: StringName,
    hand_trackers: [StringName; 2],
    /// The controller pose a hand is read by: Godot's OpenXR module names the action
    /// map's `grip_pose` action `grip` on the tracker, and `aim_pose` `aim`.
    grip_pose: StringName,
    /// The pose the hand points by (`aim`): its basis is the hand frame's (a gun's barrel).
    aim_pose: StringName,
    trigger: StringName,
    trigger_click: StringName,
    grip: StringName,
    grip_click: StringName,
    /// A on the right controller, X on the left.
    ax_button: StringName,
    head_seen: bool,
    hands_seen: [bool; 2],
}

impl XrInput {
    fn new() -> Self {
        Self {
            api: OpenXrApiExtension::new_gd(),
            head_tracker: StringName::from("head"),
            head_pose: StringName::from("default"),
            hand_trackers: [
                StringName::from("left_hand"),
                StringName::from("right_hand"),
            ],
            grip_pose: StringName::from("grip"),
            aim_pose: StringName::from("aim"),
            trigger: StringName::from("trigger"),
            trigger_click: StringName::from("trigger_click"),
            grip: StringName::from("grip"),
            grip_click: StringName::from("grip_click"),
            ax_button: StringName::from("ax_button"),
            head_seen: false,
            hands_seen: [false, false],
        }
    }

    fn display_time_ns(&self) -> i64 {
        self.api.get_predicted_display_time()
    }

    /// This frame's input. A hand the runtime does not track keeps `last`'s transform.
    fn read(&mut self, last: &InputSnapshot) -> InputSnapshot {
        let server = XrServer::singleton();
        let head_tracked = server
            .get_tracker(&self.head_tracker)
            .and_then(|tracker| tracker.try_cast::<XrPositionalTracker>().ok())
            .and_then(|tracker| tracker.get_pose(&self.head_pose))
            .is_some_and(|pose| pose.get_has_tracking_data());
        let head = server.get_hmd_transform();
        if head_tracked && !self.head_seen {
            self.head_seen = true;
            godot_print!("game_godot: head tracked at {}", head.origin);
        }
        let mut hands = last.hands;
        for side in [LEFT, RIGHT] {
            hands[side] = self.read_hand(&server, side, &last.hands[side]);
        }
        InputSnapshot {
            head,
            head_tracked,
            hands,
            reload: false,
        }
    }

    fn read_hand(&mut self, server: &Gd<XrServer>, side: usize, last: &HandInput) -> HandInput {
        let mut hand = HandInput {
            tracked: false,
            ..*last
        };
        let Some(tracker) = server
            .get_tracker(&self.hand_trackers[side])
            .and_then(|tracker| tracker.try_cast::<XrPositionalTracker>().ok())
        else {
            return hand;
        };
        if let Some(pose) = tracker.get_pose(&self.grip_pose) {
            if pose.get_has_tracking_data()
                && pose.get_tracking_confidence() != TrackingConfidence::NONE
            {
                hand.tracked = true;
                hand.transform = pose.get_adjusted_transform();
                // Without aim data this frame the hand keeps its last aim, so a held gun doesn't
                // snap to the grip pose's basis.
                if let Some(aim) = tracker
                    .get_pose(&self.aim_pose)
                    .filter(|aim| aim.get_has_tracking_data())
                {
                    hand.aim = Some(aim.get_adjusted_transform().basis);
                }
                if !self.hands_seen[side] {
                    self.hands_seen[side] = true;
                    godot_print!(
                        "game_godot: {} hand tracked (pose {}) at {}",
                        HAND_KEYS[side],
                        pose.get_name(),
                        hand.transform.origin
                    );
                }
            }
        }
        let value = |name: &StringName| {
            let input = tracker.get_input(name);
            #[allow(clippy::cast_possible_truncation)] // 0 to 1.
            let value = input.try_to::<f64>().ok().map_or(0.0, |value| value as f32);
            value
        };
        let pressed = |name: &StringName| tracker.get_input(name).try_to::<bool>().unwrap_or(false);
        hand.trigger = value(&self.trigger);
        hand.trigger_pressed = pressed(&self.trigger_click);
        hand.grip = value(&self.grip);
        hand.grip_pressed = pressed(&self.grip_click);
        hand.eject = pressed(&self.ax_button);
        hand
    }
}
