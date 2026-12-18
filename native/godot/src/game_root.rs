//! `GameRoot`: the main scene's root. It ticks the game exactly once per displayed frame.
//!
//! **Ticking** (docs/plan.md *Frame rate*, game_core::display): the step runs in `_process`, once
//! per frame, never in `_physics_process`: Godot's physics ticks follow the wall clock, which gives
//! some frames no tick and some two (pfp FR53, the drops it caused). A late frame is not caught up
//! with a second tick. Instead the one tick covers the real time the display moved on: on the
//! headset, the step in the runtime's predicted display time in whole refresh periods (1/refresh
//! rate, 8333 µs at 120 Hz), so two periods after a late frame, at most four after a stall, and 0
//! when the display time did not move (`game_core::display::tick_length_us`). That keeps speeds
//! measured from pose deltas true on late frames. On the desktop a tick is a fixed 1/120 s. The
//! player's input is sampled once per tick, at its start (`PlayerRig::tick`).
//! `physics_ticks_per_second` is 120 to match, for whatever Godot physics may run, but the game
//! does not use it.
//!
//! While the XR session has no focus (a system menu, Guardian) no tick runs; those frames are
//! counted on their own. A tick samples the input, then steps the game world with it
//! (`GameWorld`, the `World` child: the core's world and its views) and counts. After 10 s of ticks it logs once how the frames went.
//!
//! **The frame stream** (`recorder.rs`, `frame_stream.rs`, `game_core::frame_stream`): one row a
//! frame into `user://device_logs/stream_<unix time>.jsonl`, written by a Rust thread. On by default
//! on the headset; on the desktop with `-- --frame-stream`; off in the tests unless a suite starts it
//! (`start_frame_stream()`). `GameRoot` processes first in every frame (the lowest process
//! priority), so a row's timings bracket the game's tick.
//!
//! **The soak** (`game_core::soak`): a flag file `user://soak.json` (`make quest-soak` pushes it;
//! read and deleted at start, but not in headless runs) or `-- --soak=SECONDS[,SCHEDULE][,KEY=VALUE...]`
//! plays a schedule with the stream on, for that much display time, then writes the stream's end
//! line and quits. The schedules: `bot` (the default: the bot plays the arena through in a loop,
//! the camera at its eyes), `stress` (the stress level at the content caps) and `demo` (the rig's
//! sway, the world at its start). The soak's display switches (MSAA, render scale, foveation)
//! apply to this launch only, before the soak line; a setup line with the display's
//! settings follows it. Each row carries the level's phase (`ph`), so the drops report splits late frames by
//! where the level was.

use std::path::PathBuf;
use std::time::Instant;

use game_core::display::{refreshes_between, tick_length_us, DisplaySteps};
use game_core::frame_stream::{
    Focus, Item, RowTally, SetupValues, SoakSummary, StreamInfo, VrsMode,
};
use game_core::soak::{Schedule, SoakClock, SoakRequest};
use godot::classes::viewport::{self, Msaa};
use godot::classes::{
    DisplayServer, Engine, INode3D, Node3D, Os, ProjectSettings, RenderingServer, Time,
};
use godot::prelude::*;

use crate::game_world::GameWorld;
use crate::player_rig::PlayerRig;
use crate::recorder::{FrameTick, Recorder};

/// The node name of the rig under the root.
const RIG_NAME: &str = "PlayerRig";
/// The node name of the game world under the root.
const WORLD_NAME: &str = "World";
/// The command-line argument (after `--`) that starts the rig on its built-in sway.
const DEMO_ARG: &str = "--demo-poses";
/// Ticks of real time (µs) after which the one-off frame summary is logged.
const SUMMARY_AFTER_US: u64 = 10_000_000;
/// The command-line argument (after `--`) that turns the frame stream on off the headset.
const STREAM_ARG: &str = "--frame-stream";
/// The command-line argument (after `--`) that starts a soak: `--soak=SECONDS[,SCHEDULE]`.
const SOAK_ARG: &str = "--soak=";
/// Where streams go, and the soak's flag file (the app's files folder on the Quest).
const STREAM_DIR: &str = "user://device_logs";
const SOAK_FLAG: &str = "user://soak.json";

/// A soak in progress, or finished when its tests keep the app running.
#[derive(Debug)]
struct Soak {
    request: SoakRequest,
    clock: SoakClock,
    tally: RowTally,
    ticks: u64,
    finished: bool,
}

#[derive(GodotClass, Debug)]
#[class(base = Node3D)]
struct GameRoot {
    base: Base<Node3D>,
    rig: Option<Gd<PlayerRig>>,
    world: Option<Gd<GameWorld>>,
    /// Ticks run since the scene started.
    ticks: u64,
    /// The last tick's length (µs).
    last_tick_us: u32,
    /// Real time the ticks covered (µs).
    ticked_us: u64,
    /// Godot's frame count at the first tick, for the summary's independent frame count.
    first_frame: u64,
    /// The Godot frame the last tick ran in, the ticks it has run so far, and its display time and
    /// period (ns): a frame is recorded in `steps` once the next one starts.
    frame: Option<u64>,
    frame_ticks: u32,
    frame_display_ns: i64,
    frame_period_ns: i64,
    steps: DisplaySteps,
    /// The display time of the last tick (ns), 0 for none: the step to the next is its length.
    last_display_ns: i64,
    /// Frames the XR session held the ticks (no focus).
    unfocused_frames: u64,
    summary_logged: bool,
    /// The frame stream, while it runs.
    recorder: Option<Recorder>,
    /// The display time of the last frame (ns, 0 for none), held frames included: the stream's
    /// steps.
    stream_display_ns: i64,
    soak: Option<Soak>,
    /// Whether a finished soak quits the app (the tests keep it running).
    soak_quits: bool,
}

#[godot_api]
impl INode3D for GameRoot {
    fn init(base: Base<Node3D>) -> Self {
        Self {
            base,
            rig: None,
            world: None,
            ticks: 0,
            last_tick_us: 0,
            ticked_us: 0,
            first_frame: 0,
            frame: None,
            frame_ticks: 0,
            frame_display_ns: 0,
            frame_period_ns: 0,
            steps: DisplaySteps::default(),
            last_display_ns: 0,
            unfocused_frames: 0,
            summary_logged: false,
            recorder: None,
            stream_display_ns: 0,
            soak: None,
            soak_quits: true,
        }
    }

    fn ready(&mut self) {
        // First in every frame's processing, so the stream's timings bracket the tick.
        self.base_mut().set_process_priority(i32::MIN);
        self.rig = self.base().try_get_node_as::<PlayerRig>(RIG_NAME);
        self.world = self.base().try_get_node_as::<GameWorld>(WORLD_NAME);
        let Some(rig) = self.rig.as_mut() else {
            godot_error!("GameRoot: no {RIG_NAME} child");
            return;
        };
        if let Some(world) = self.world.as_mut() {
            world.bind_mut().attach_rig(rig.clone());
        }
        let args = Os::singleton().get_cmdline_user_args();
        // The smoke run (make smoke) plays the built-in sway rather than an idle flat rig.
        if args.contains(&GString::from(DEMO_ARG)) {
            rig.bind_mut().script_demo();
            godot_print!("game_godot: {DEMO_ARG}: the rig plays its built-in sway");
        }
        let xr = rig.bind().uses_xr();
        if xr || args.contains(&GString::from(STREAM_ARG)) {
            self.start_frame_stream(GString::from(STREAM_DIR));
        }
        let soak_arg = args
            .as_slice()
            .iter()
            .find_map(|arg| arg.to_string().strip_prefix(SOAK_ARG).map(str::to_owned));
        if let Some(arg) = soak_arg {
            match SoakRequest::from_arg(&arg) {
                Ok(request) => {
                    self.begin_soak(request);
                }
                Err(why) => {
                    godot_warn!("game_godot: no soak: {why}");
                }
            }
        } else if DisplayServer::singleton().get_name() != "headless" {
            // Not in the headless runs (make test, smoke): a stray flag file would start a soak
            // there. The headset never runs headless; the suites call read_soak_flag() themselves.
            self.read_soak_flag(GString::from(SOAK_FLAG));
        }
    }

    fn process(&mut self, _delta: f64) {
        let started = self.recorder.is_some().then(Instant::now);
        let Some(tick) = self.tick() else {
            return;
        };
        if let (Some(started), Some(recorder)) = (started, self.recorder.as_mut()) {
            let tick_end = Instant::now();
            let row = recorder.record(&tick, started, tick_end);
            if let Some(soak) = self.soak.as_mut().filter(|soak| !soak.finished) {
                soak.tally.count(&row);
            }
        }
        self.check_setup();
        if let Some(soak) = self.soak.as_mut().filter(|soak| !soak.finished) {
            soak.ticks += u64::from(tick.focus != Focus::Held);
            if soak.clock.advance(tick.period_us, tick.step) {
                self.end_soak();
            }
        }
    }

    fn exit_tree(&mut self) {
        self.stop_frame_stream();
    }
}

#[godot_api]
impl GameRoot {
    /// The frames counted so far by how many ticks they ran: {frames, ticks, frames_without_tick,
    /// frames_with_extra_ticks}, and the frames the XR session held the ticks (unfocused_frames),
    /// which count as none of the others. The frame running now is not counted yet.
    #[func]
    fn frame_counts(&self) -> VarDictionary {
        let count = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
        vdict! {
            "frames" => count(self.steps.frames),
            "ticks" => count(self.steps.ticks),
            "frames_without_tick" => count(self.steps.frames_without_tick),
            "frames_with_extra_ticks" => count(self.steps.frames_with_extra_ticks),
            "unfocused_frames" => count(self.unfocused_frames),
        }
    }

    /// Ticks run since the scene started.
    #[func]
    fn tick_count(&self) -> i64 {
        i64::try_from(self.ticks).unwrap_or(i64::MAX)
    }

    /// The last tick's length in µs (0 before the first).
    #[func]
    fn tick_usec(&self) -> i64 {
        i64::from(self.last_tick_us)
    }

    /// The last tick's input (input.rs's dictionary). Allocates: for tests and tools.
    #[func]
    fn snapshot(&self) -> VarDictionary {
        self.rig
            .as_ref()
            .map_or_else(VarDictionary::new, |rig| rig.bind().snapshot())
    }

    /// The game world, or null without one.
    #[func]
    fn world(&self) -> Option<Gd<GameWorld>> {
        self.world.clone()
    }

    /// The player rig, or null without one.
    #[func]
    fn rig(&self) -> Option<Gd<PlayerRig>> {
        self.rig.clone()
    }

    /// Whether the node's viewport renders to the headset (OpenXR started).
    #[func]
    fn uses_xr(&self) -> bool {
        self.base().get_viewport().is_some_and(|v| v.is_using_xr())
    }

    /// Starts the frame stream into a new file in `dir` (a `user://` or absolute path) and returns
    /// the file's path; the running stream's path when one runs; "" when it cannot start (an error
    /// is logged).
    #[func]
    fn start_frame_stream(&mut self, dir: GString) -> GString {
        if let Some(recorder) = &self.recorder {
            return GString::from(&recorder.path().to_string_lossy().into_owned());
        }
        let dir = PathBuf::from(
            ProjectSettings::singleton()
                .globalize_path(&dir)
                .to_string(),
        );
        let Some(viewport) = self.base().get_viewport().map(|v| v.get_viewport_rid()) else {
            return GString::new();
        };
        match Recorder::start(&dir, stream_info(), viewport, self.setup_values()) {
            Ok(mut recorder) => {
                let server = RenderingServer::singleton();
                recorder.connections.extend([
                    server
                        .signals()
                        .frame_pre_draw()
                        .connect_other(&*self, Self::on_pre_draw),
                    server
                        .signals()
                        .frame_post_draw()
                        .connect_other(&*self, Self::on_post_draw),
                ]);
                let path = recorder.path().to_string_lossy().into_owned();
                godot_print!("game_godot: frame stream to {path}");
                self.recorder = Some(recorder);
                GString::from(&path)
            }
            Err(why) => {
                godot_error!("game_godot: no frame stream: {why}");
                GString::new()
            }
        }
    }

    /// Stops the frame stream, waits for its file to be written and returns its path ("" when
    /// none ran). Blocks until the writer is done: for the end of a run and tests.
    #[func]
    fn stop_frame_stream(&mut self) -> GString {
        let Some(recorder) = self.recorder.take() else {
            return GString::new();
        };
        let path = recorder.path().to_string_lossy().into_owned();
        if let Some(why) = recorder.stop() {
            godot_error!("game_godot: frame stream {path}: {why}");
        }
        GString::from(&path)
    }

    /// The running stream's file ("" when none runs).
    #[func]
    fn frame_stream_path(&self) -> GString {
        self.recorder
            .as_ref()
            .map_or_else(GString::new, |recorder| {
                GString::from(&recorder.path().to_string_lossy().into_owned())
            })
    }

    /// The running stream's counts: {rows, dropped, cost_mean_ns, cost_max_ns} (the main thread's
    /// cost of a row: building it and queueing it). Empty when none runs.
    #[func]
    fn frame_stream_stats(&self) -> VarDictionary {
        let Some(recorder) = &self.recorder else {
            return VarDictionary::new();
        };
        let stats = recorder.stats();
        let count = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
        vdict! {
            "rows" => count(stats.rows),
            "dropped" => count(stats.dropped),
            "cost_mean_ns" => count(stats.cost_mean_ns),
            "cost_max_ns" => count(stats.cost_max_ns),
        }
    }

    /// Starts a soak of `seconds` playing `schedule` ("" for the default), with the stream on
    /// (started into user://device_logs when none runs). Returns whether it started.
    #[func]
    fn start_soak(&mut self, seconds: i64, schedule: GString) -> bool {
        let arg = if schedule.is_empty() {
            seconds.to_string()
        } else {
            format!("{seconds},{schedule}")
        };
        match SoakRequest::from_arg(&arg) {
            Ok(request) => self.begin_soak(request),
            Err(why) => {
                godot_warn!("game_godot: no soak: {why}");
                false
            }
        }
    }

    /// Reads the soak flag file at `path` if there is one, deletes it (so the next launch plays
    /// normally) and starts the soak it asks for. Returns whether a soak started.
    #[func]
    fn read_soak_flag(&mut self, path: GString) -> bool {
        let path = PathBuf::from(
            ProjectSettings::singleton()
                .globalize_path(&path)
                .to_string(),
        );
        let Ok(text) = std::fs::read_to_string(&path) else {
            return false;
        };
        if let Err(why) = std::fs::remove_file(&path) {
            godot_warn!(
                "game_godot: cannot delete the soak flag {}: {why}",
                path.display()
            );
        }
        match SoakRequest::from_flag(&text) {
            Ok(request) => self.begin_soak(request),
            Err(why) => {
                godot_warn!("game_godot: no soak: {why}");
                false
            }
        }
    }

    /// Whether a soak runs now, and whether one has finished (the app quits then, unless
    /// `set_soak_quits(false)`).
    #[func]
    fn soak_running(&self) -> bool {
        self.soak.as_ref().is_some_and(|soak| !soak.finished)
    }

    #[func]
    fn soak_finished(&self) -> bool {
        self.soak.as_ref().is_some_and(|soak| soak.finished)
    }

    /// Whether a finished soak quits the app (true by default; tests turn it off).
    #[func]
    fn set_soak_quits(&mut self, quits: bool) {
        self.soak_quits = quits;
    }

    fn on_pre_draw(&mut self) {
        if let Some(recorder) = self.recorder.as_mut() {
            recorder.on_pre_draw();
        }
    }

    fn on_post_draw(&mut self) {
        if let Some(recorder) = self.recorder.as_mut() {
            recorder.on_post_draw();
        }
    }
}

impl GameRoot {
    /// One tick: the rig samples the input and the world steps with it. Runs once per frame, unless the XR session has no
    /// focus. Returns what the frame did, for the stream and the soak (`None` without a rig).
    fn tick(&mut self) -> Option<FrameTick> {
        let rig = self.rig.as_mut()?;
        let mut rig = rig.bind_mut();
        let period_us = rig.period_us();
        let period_ns = i64::from(period_us) * 1_000;
        let display_ns = rig.display_time_ns();
        // The stream's step, from frame to frame whether or not they ticked.
        let step = refreshes_between(self.stream_display_ns, display_ns, period_ns);
        if display_ns > 0 {
            self.stream_display_ns = display_ns;
        }
        let frame = Engine::singleton().get_process_frames();
        let focus = rig.stream_focus();
        if rig.holds_ticks() {
            drop(rig);
            self.hold(period_us);
            return Some(FrameTick {
                frame,
                period_us,
                tick_us: 0,
                focus,
                display_ns,
                step,
                phase: self.phase_code(),
            });
        }
        let tick_us = tick_length_us(
            period_us,
            refreshes_between(self.last_display_ns, display_ns, period_ns),
        );
        let snapshot = *rig.tick(tick_us);
        drop(rig);
        if let Some(world) = self.world.as_mut() {
            world.bind_mut().tick(&snapshot, tick_us);
        }
        self.last_display_ns = display_ns;
        if self.ticks == 0 {
            self.first_frame = frame;
        }
        self.ticks += 1;
        self.last_tick_us = tick_us;
        self.ticked_us += u64::from(tick_us);
        self.count_frame(frame, display_ns, period_ns);
        if !self.summary_logged && self.ticked_us >= SUMMARY_AFTER_US {
            self.summary_logged = true;
            self.log_summary();
        }
        Some(FrameTick {
            frame,
            period_us,
            tick_us,
            focus,
            display_ns,
            step,
            phase: self.phase_code(),
        })
    }

    /// The world's phase for the stream's row (a bind and two reads; `None` without a world).
    fn phase_code(&self) -> Option<u8> {
        self.world.as_ref().and_then(|w| w.bind().phase_code())
    }

    /// Starts a soak: the stream on, the rig on the schedule, the stream's soak line. Returns
    /// whether it started (not without a rig or a stream, nor while one runs).
    fn begin_soak(&mut self, request: SoakRequest) -> bool {
        if self.soak_running() {
            godot_warn!("game_godot: a soak runs already");
            return false;
        }
        if self
            .start_frame_stream(GString::from(STREAM_DIR))
            .is_empty()
        {
            return false;
        }
        let Some(rig) = self.rig.as_mut() else {
            return false;
        };
        let mut world = self.world.clone();
        match (request.schedule, world.as_mut()) {
            (Schedule::Demo, _) => rig.bind_mut().script_demo(),
            (Schedule::Bot, Some(world)) => world.bind_mut().set_bot(true),
            (Schedule::Stress, Some(world)) => world.bind_mut().set_stress(true),
            (_, None) => {
                godot_warn!(
                    "game_godot: no soak: the {} schedule needs the game world",
                    request.schedule.name()
                );
                return false;
            }
        }
        self.apply_display(&request.display);
        if let Some(recorder) = self.recorder.as_mut() {
            recorder.push(Item::SoakStart {
                schedule: request.schedule,
                seconds: request.seconds,
                display: request.display,
            });
        }
        if !request.display.is_empty() {
            let setup = self.setup_values();
            if let Some(recorder) = self.recorder.as_mut() {
                recorder.push_setup(setup);
            }
        }
        godot_print!(
            "game_godot: soak: {} for {} s{}",
            request.schedule.name(),
            request.seconds,
            if request.display.is_empty() {
                String::new()
            } else {
                format!(", display switches {:?}", request.display)
            }
        );
        self.soak = Some(Soak {
            request,
            clock: SoakClock::new(request.seconds),
            tally: RowTally::default(),
            ticks: 0,
            finished: false,
        });
        true
    }

    /// The soak's time is up: its end line, then (unless the tests keep the app running) the
    /// stream stopped and written, and the app quit.
    fn end_soak(&mut self) {
        let Some(soak) = self.soak.as_mut() else {
            return;
        };
        soak.finished = true;
        let stats = self
            .recorder
            .as_ref()
            .map(Recorder::stats)
            .unwrap_or_default();
        let t = soak.tally;
        let summary = SoakSummary {
            frames: t.frames,
            ticks: soak.ticks,
            on_time: t.on_time,
            late: t.late,
            stalled: t.stalled,
            held: t.held,
            untimed: t.untimed,
            missed_refreshes: t.missed_refreshes,
            elapsed_us: soak.clock.elapsed_us,
            dropped_rows: stats.dropped,
            cost_mean_ns: stats.cost_mean_ns,
            cost_max_ns: stats.cost_max_ns,
        };
        godot_print!(
            "game_godot: soak over: {} ({} s): {} frames, {} on time, {} late ({} refreshes missed), {} stalled, {} held, {} untimed; stream cost {} ns a frame on average, {} ns at most, {} rows dropped",
            soak.request.schedule.name(),
            soak.request.seconds,
            t.frames,
            t.on_time,
            t.late,
            t.missed_refreshes,
            t.stalled,
            t.held,
            t.untimed,
            stats.cost_mean_ns,
            stats.cost_max_ns,
            stats.dropped
        );
        if let Some(recorder) = self.recorder.as_mut() {
            recorder.push(Item::SoakEnd(summary));
        }
        if self.soak_quits {
            self.stop_frame_stream();
            self.base().get_tree().quit();
        }
    }

    /// Applies a soak's display switches for this launch (nothing is saved): MSAA on the viewport;
    /// the render scale on OpenXR's size multiplier with a headset (Godot makes new
    /// swapchains when the size changes; its getter only returns what was set, so the setup line
    /// can't confirm it: look for the effect, GPU% and App ms), else on the viewport's 3D scale;
    /// the foveation level and dynamic flag on OpenXR (none on the
    /// desktop).
    fn apply_display(&mut self, display: &game_core::soak::DisplayOverride) {
        let xr = self.rig.as_ref().is_some_and(|rig| rig.bind().uses_xr());
        let openxr = crate::xr::openxr().filter(|_| xr);
        let mut viewport = self.base().get_viewport();
        if let (Some(samples), Some(viewport)) = (display.msaa, viewport.as_mut()) {
            viewport.set_msaa_3d(match samples {
                2 => Msaa::MSAA_2X,
                4 => Msaa::MSAA_4X,
                _ => Msaa::DISABLED,
            });
        }
        if let Some(scale) = display.render_scale() {
            match (openxr.clone(), viewport.as_mut()) {
                (Some(mut interface), _) => {
                    interface.set_render_target_size_multiplier(f64::from(scale));
                }
                (None, Some(viewport)) => viewport.set_scaling_3d_scale(scale),
                (None, None) => {}
            }
        }
        if let Some(mut interface) = openxr {
            if let Some(level) = display.foveation {
                interface.set_foveation_level(i32::from(level));
            }
            if let Some(dynamic) = display.foveation_dynamic {
                interface.set_foveation_dynamic(dynamic);
            }
        }
    }

    /// Writes a new setup line when the display's refresh rate changed.
    fn check_setup(&mut self) {
        if self.recorder.is_none() {
            return;
        }
        let Some(rate) = self.rig.as_ref().map(|rig| rig.bind().refresh_rate()) else {
            return;
        };
        let changed = self
            .recorder
            .as_ref()
            .is_some_and(|recorder| recorder.setup().refresh_hz.to_bits() != rate.to_bits());
        if changed {
            let setup = self.setup_values();
            if let Some(recorder) = self.recorder.as_mut() {
                recorder.push_setup(setup);
            }
        }
    }

    /// The display's settings now, for the stream's setup line.
    fn setup_values(&self) -> SetupValues {
        let (xr, refresh_hz) = self.rig.as_ref().map_or((false, 0.0), |rig| {
            let rig = rig.bind();
            (rig.uses_xr(), rig.refresh_rate())
        });
        let viewport = self.base().get_viewport();
        let msaa = match viewport.as_ref().map(|v| v.get_msaa_3d()) {
            Some(Msaa::MSAA_2X) => 2,
            Some(Msaa::MSAA_4X) => 4,
            Some(Msaa::MSAA_8X) => 8,
            _ => 0,
        };
        let vrs_mode = match viewport.as_ref().map(|v| v.get_vrs_mode()) {
            Some(viewport::VrsMode::XR) => VrsMode::Xr,
            Some(viewport::VrsMode::TEXTURE) => VrsMode::Texture,
            _ => VrsMode::Disabled,
        };
        let openxr = crate::xr::openxr().filter(|_| xr);
        let render_scale = match &openxr {
            #[allow(clippy::cast_possible_truncation)] // A scale near 1.
            Some(interface) => interface.get_render_target_size_multiplier() as f32,
            None => viewport.as_ref().map_or(1.0, |v| v.get_scaling_3d_scale()),
        };
        SetupValues {
            xr,
            refresh_hz,
            msaa,
            render_scale,
            foveation: openxr.as_ref().map_or(0, |i| i.get_foveation_level()),
            foveation_dynamic: openxr.as_ref().is_some_and(|i| i.get_foveation_dynamic()),
            vrs_mode,
        }
    }

    /// A frame without focus: counted apart, and the frame before it closed, so neither it nor the
    /// gap it leaves counts as a frame without a tick. The next tick starts afresh, one period long.
    /// The world only lets its death flash fade on.
    fn hold(&mut self, period_us: u32) {
        if let Some(world) = self.world.as_mut() {
            world.bind_mut().hold(period_us);
        }
        self.unfocused_frames += 1;
        self.close_frame();
        self.frame = None;
        self.last_display_ns = 0;
    }

    /// Records the frame the last tick ran in.
    fn close_frame(&mut self) {
        if self.frame.is_some() {
            self.steps.record(
                self.frame_display_ns,
                self.frame_period_ns,
                self.frame_ticks,
            );
        }
    }

    /// Counts this tick against Godot's frame `frame`, by the frame counter rather than by the
    /// calls, so the summary would catch a frame that ran no tick (a gap in the frame numbers) or
    /// two (two ticks in one frame), however they came about.
    fn count_frame(&mut self, frame: u64, display_ns: i64, period_ns: i64) {
        if self.frame != Some(frame) {
            self.close_frame();
            if let Some(last) = self.frame {
                for _ in last + 1..frame {
                    self.steps.record(0, period_ns, 0);
                }
            }
            self.frame = Some(frame);
            self.frame_ticks = 0;
            self.frame_display_ns = display_ns;
            self.frame_period_ns = period_ns;
        }
        self.frame_ticks += 1;
    }

    /// The one-off frame summary (headset evidence for docs/plan.md *Frame rate*).
    fn log_summary(&self) {
        let frames = Engine::singleton().get_process_frames() - self.first_frame + 1;
        let s = &self.steps;
        godot_print!(
            "game_godot: frame summary after {} s of ticks: {frames} frames, {} unfocused (no tick); of the rest {} ticks in {} frames, frames with 0 ticks {}, with 2+ ticks {}; display steps: {} on time, {} late ({} refreshes missed), {} stalled, {} untimed",
            self.ticked_us / 1_000_000,
            self.unfocused_frames,
            s.ticks,
            s.frames,
            s.frames_without_tick,
            s.frames_with_extra_ticks,
            s.on_time,
            s.late,
            s.missed_refreshes,
            s.stalled,
            s.untimed,
        );
    }
}

/// What the stream says about this build and device (once per stream).
fn stream_info() -> StreamInfo {
    let os = Os::singleton();
    let server = RenderingServer::singleton();
    let engine = Engine::singleton()
        .get_version_info()
        .get("string")
        .map_or_else(String::new, |v| v.to_string());
    #[allow(clippy::cast_possible_truncation)] // Seconds since 1970.
    let launch_unix = Time::singleton().get_unix_time_from_system() as i64;
    StreamInfo {
        build: format!(
            "game_godot {} {}",
            env!("CARGO_PKG_VERSION"),
            if os.is_debug_build() {
                "debug"
            } else {
                "release"
            }
        ),
        engine,
        renderer: format!(
            "{} ({})",
            server.get_current_rendering_method(),
            server.get_current_rendering_driver_name()
        ),
        device: format!("{} ({})", os.get_model_name(), os.get_name()),
        launch_unix,
    }
}
