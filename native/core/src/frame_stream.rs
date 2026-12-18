//! The per-frame stream (docs/plan.md *Frame rate*, *Measuring*): one compact JSON line per frame,
//! so a late frame on the headset can be counted and put down to a stage afterwards (`drops`,
//! `make drops`).
//!
//! The main thread builds a [`FrameRow`] of plain integers each frame and pushes it into a
//! [`RowSender`], which never allocates and never blocks: rows go into a buffer made at the start,
//! and are handed to the shared [`RowQueue`] only when its lock is free at once. A worker thread
//! (`game_godot`'s `frame_stream.rs`; no threads here) takes the queue's rows in one swap and
//! writes them as JSON Lines ([`write_item`]). Rare lines (the setup, the soak's start and end)
//! travel the same queue as [`Item`]s, so the file keeps their order.
//!
//! **A row, its keys** (all integers; µs unless said):
//!
//! | Key | Value |
//! | --- | --- |
//! | `f` | Godot's frame number (`Engine.get_process_frames()`) |
//! | `rd` | When the frame's processing started, since the stream started (steady clock) |
//! | `pd` | The frame's predicted display time, since the first row that had one; absent without one (the desktop) |
//! | `st` | The refreshes the predicted display time moved on since the row before: 1 on time, 2+ after a late frame, 0 stalled; absent without a display time on both |
//! | `tk` | The game tick's length (0 when the tick was held) |
//! | `fo` | Focus: 0 none known (desktop), 1 focused, 2 held (the XR session lacks focus: no tick ran) |
//! | `ph` | Where the level was after the frame's tick ([`phase_code`]): 0 start, 1–9 playing wave 1–9, 10 won, 11 dead; absent without a world |
//! | `gt` `pr` `dr` `rc` `rg` | The **previous** frame's stages ([`Stages`]); absent in the first row |
//!
//! The stages are the previous frame's, because a frame's own totals close after its row is built:
//! a row whose `st` is 2 follows a late frame, and its own stages are that late frame's.

use std::fmt::Write as _;
use std::sync::{Arc, Mutex, TryLockError};

use crate::json::write_str;
use crate::soak::{DisplayOverride, Schedule};
use crate::world::Phase;

/// The stream format's version, in every setup line.
pub const FORMAT_VERSION: u32 = 1;

/// The stage keys of a row, in the order the setup line names them.
pub const STAGE_KEYS: [&str; 5] = ["gt", "pr", "dr", "rc", "rg"];

/// Whether the XR session let the frame tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Focus {
    /// No session has said (the desktop): ticks run.
    #[default]
    Unknown,
    Focused,
    /// The session lacks focus (a system menu, Guardian): no tick ran.
    Held,
}

impl Focus {
    /// The row's `fo` value.
    #[must_use]
    pub fn code(self) -> u8 {
        match self {
            Focus::Unknown => 0,
            Focus::Focused => 1,
            Focus::Held => 2,
        }
    }
}

/// The row's `ph` for the level's `phase` while in wave `wave` (from 0): 0 start, 1 to 9 playing
/// wave 1 to 9 (later waves count as 9), 10 won, 11 dead. One small integer, so the drops report
/// can split late frames by where the level was.
#[must_use]
pub fn phase_code(phase: Phase, wave: u8) -> u8 {
    match phase {
        Phase::Start => 0,
        Phase::Playing => wave.saturating_add(1).min(9),
        Phase::Won => 10,
        Phase::Dead => 11,
    }
}

/// A `ph` code's name for the report ("start", "wave 2", "won", "dead"; "phase N" for others).
#[must_use]
pub fn phase_label(code: i64) -> String {
    match code {
        0 => "start".into(),
        1..=9 => format!("wave {code}"),
        10 => "won".into(),
        11 => "dead".into(),
        _ => format!("phase {code}"),
    }
}

/// A frame's main-thread stage times (µs), as the next frame's row carries them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stages {
    /// `gt`: the game's tick in `GameRoot` (the rig's input and, later, the world's step).
    pub tick: u32,
    /// `pr`: the rest of the frame's processing, from the end of the tick to the start of drawing
    /// (`RenderingServer.frame_pre_draw`): the other nodes' `_process`, deferred calls.
    pub process: u32,
    /// `dr`: drawing on the main thread, `frame_pre_draw` to `frame_post_draw`.
    pub draw: u32,
    /// `rc`: Godot's measured render CPU time of the main viewport (it reads its timers back some
    /// frames late, so this is not always this frame's).
    pub render_cpu: u32,
    /// `rg`: Godot's measured render GPU time of the main viewport (0 where the driver gives none).
    pub render_gpu: u32,
}

impl Stages {
    /// The values in [`STAGE_KEYS`] order.
    #[must_use]
    pub fn values(&self) -> [u32; 5] {
        [
            self.tick,
            self.process,
            self.draw,
            self.render_cpu,
            self.render_gpu,
        ]
    }
}

/// One frame's row (see the module notes for its keys).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameRow {
    pub frame: u64,
    pub read_us: u64,
    pub display_us: Option<i64>,
    pub step: Option<u64>,
    pub tick_us: u32,
    pub focus: Focus,
    /// The level's [`phase_code`] after the frame's tick, without a world `None`.
    pub phase: Option<u8>,
    pub stages: Option<Stages>,
}

/// How a row counts (`drops` and the soak's end line count alike).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// The XR session held the tick (no focus).
    Held,
    /// No display step, or a step that spans a held frame before it.
    Untimed,
    /// The display moved on one refresh.
    OnTime,
    /// The display moved on two or more refreshes: the frame before was late, by this many
    /// missed refreshes.
    Late(u64),
    /// The display time did not move.
    Stalled,
}

impl RowKind {
    /// How a row with display step `step` counts, `held` or not, after a row that was
    /// `previous_held` or not.
    #[must_use]
    pub fn of(step: Option<u64>, held: bool, previous_held: bool) -> RowKind {
        if held {
            return RowKind::Held;
        }
        match step {
            _ if previous_held => RowKind::Untimed,
            None => RowKind::Untimed,
            Some(0) => RowKind::Stalled,
            Some(1) => RowKind::OnTime,
            Some(n) => RowKind::Late(n - 1),
        }
    }
}

/// Rows counted by [`RowKind`], in the order they come.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowTally {
    pub frames: u64,
    pub held: u64,
    pub untimed: u64,
    pub on_time: u64,
    pub late: u64,
    pub stalled: u64,
    pub missed_refreshes: u64,
    last_held: bool,
}

impl RowTally {
    /// Counts `row` and returns how it counted.
    pub fn count(&mut self, row: &FrameRow) -> RowKind {
        let held = row.focus == Focus::Held;
        let kind = RowKind::of(row.step, held, self.last_held);
        self.last_held = held;
        self.frames += 1;
        match kind {
            RowKind::Held => self.held += 1,
            RowKind::Untimed => self.untimed += 1,
            RowKind::OnTime => self.on_time += 1,
            RowKind::Late(missed) => {
                self.late += 1;
                self.missed_refreshes += missed;
            }
            RowKind::Stalled => self.stalled += 1,
        }
        kind
    }
}

/// The setup values that can change during a session (a new setup line follows each change).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SetupValues {
    /// Whether the frames go to the headset (OpenXR runs the viewport).
    pub xr: bool,
    /// The display's refresh rate (Hz) as last reported.
    pub refresh_hz: f32,
    /// MSAA samples of the 3D view (0 for off).
    pub msaa: u8,
    /// The render target's scale (OpenXR's size multiplier, or the viewport's 3D scale).
    pub render_scale: f32,
    /// Fixed foveation level (0 to 3) and whether it is dynamic.
    pub foveation: i32,
    pub foveation_dynamic: bool,
    /// The viewport's variable rate shading mode: the Mobile renderer applies OpenXR's foveation
    /// only in [`VrsMode::Xr`] (`display::foveates_through_vrs`), while the level above reads as
    /// set either way.
    pub vrs_mode: VrsMode,
}

/// A viewport's variable rate shading mode (Godot's `Viewport.VRSMode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VrsMode {
    #[default]
    Disabled,
    Texture,
    Xr,
}

impl VrsMode {
    /// Its name in the setup line.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            VrsMode::Disabled => "disabled",
            VrsMode::Texture => "texture",
            VrsMode::Xr => "xr",
        }
    }
}

/// What the stream says about the build and the device, once per stream (the worker keeps it).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamInfo {
    /// The extension's name and version, and debug or release.
    pub build: String,
    pub engine: String,
    /// The rendering method and driver.
    pub renderer: String,
    /// The device's model and OS.
    pub device: String,
    /// The launch's Unix time (s), also in the file's name.
    pub launch_unix: i64,
}

/// What a finished soak counted, for its end line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SoakSummary {
    pub frames: u64,
    pub ticks: u64,
    pub on_time: u64,
    pub late: u64,
    pub stalled: u64,
    pub held: u64,
    pub untimed: u64,
    pub missed_refreshes: u64,
    /// The soak's length in display time (µs).
    pub elapsed_us: u64,
    /// Rows the stream could not queue (the worker fell behind).
    pub dropped_rows: u64,
    /// The stream's own cost on the main thread (ns a frame): mean and max.
    pub cost_mean_ns: u64,
    pub cost_max_ns: u64,
}

/// One line of the stream.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item {
    Row(FrameRow),
    Setup(SetupValues),
    /// A soak started: its schedule, length (s) and display switches.
    SoakStart {
        schedule: Schedule,
        seconds: u32,
        display: DisplayOverride,
    },
    /// The soak ended; the app quits after it.
    SoakEnd(SoakSummary),
}

/// Appends `item` as one JSON line (with its newline) to `out`.
pub fn write_item(info: &StreamInfo, item: &Item, out: &mut String) {
    match item {
        Item::Row(row) => write_row(row, out),
        Item::Setup(values) => write_setup(info, values, out),
        Item::SoakStart {
            schedule,
            seconds,
            display,
        } => {
            out.push_str(r#"{"kind":"soak","schedule":"#);
            write_str(out, schedule.name());
            let _ = write!(out, r#","seconds":{seconds}"#);
            if let Some(msaa) = display.msaa {
                let _ = write!(out, r#","msaa":{msaa}"#);
            }
            if let Some(scale) = display.render_scale() {
                out.push_str(r#","render_scale":"#);
                write_f32(out, scale);
            }
            if let Some(level) = display.foveation {
                let _ = write!(out, r#","foveation":{level}"#);
            }
            if let Some(dynamic) = display.foveation_dynamic {
                let _ = write!(out, r#","foveation_dynamic":{dynamic}"#);
            }
            out.push('}');
        }
        Item::SoakEnd(s) => {
            let _ = write!(
                out,
                r#"{{"kind":"end","frames":{},"ticks":{},"on_time":{},"late":{},"stalled":{},"held":{},"untimed":{},"missed_refreshes":{},"elapsed_us":{},"dropped_rows":{},"stream_cost_mean_ns":{},"stream_cost_max_ns":{}}}"#,
                s.frames,
                s.ticks,
                s.on_time,
                s.late,
                s.stalled,
                s.held,
                s.untimed,
                s.missed_refreshes,
                s.elapsed_us,
                s.dropped_rows,
                s.cost_mean_ns,
                s.cost_max_ns
            );
        }
    }
    out.push('\n');
}

fn write_row(row: &FrameRow, out: &mut String) {
    let _ = write!(out, r#"{{"f":{},"rd":{}"#, row.frame, row.read_us);
    if let Some(pd) = row.display_us {
        let _ = write!(out, r#","pd":{pd}"#);
    }
    if let Some(step) = row.step {
        let _ = write!(out, r#","st":{step}"#);
    }
    let _ = write!(out, r#","tk":{},"fo":{}"#, row.tick_us, row.focus.code());
    if let Some(phase) = row.phase {
        let _ = write!(out, r#","ph":{phase}"#);
    }
    if let Some(stages) = row.stages {
        for (key, value) in STAGE_KEYS.iter().zip(stages.values()) {
            let _ = write!(out, r#","{key}":{value}"#);
        }
    }
    out.push('}');
}

fn write_setup(info: &StreamInfo, v: &SetupValues, out: &mut String) {
    let _ = write!(
        out,
        r#"{{"kind":"setup","format":{FORMAT_VERSION},"build":"#
    );
    write_str(out, &info.build);
    out.push_str(r#","engine":"#);
    write_str(out, &info.engine);
    out.push_str(r#","renderer":"#);
    write_str(out, &info.renderer);
    out.push_str(r#","device":"#);
    write_str(out, &info.device);
    let _ = write!(
        out,
        r#","launch":{},"xr":{},"refresh_hz":"#,
        info.launch_unix, v.xr
    );
    write_f32(out, v.refresh_hz);
    let _ = write!(out, r#","msaa":{},"render_scale":"#, v.msaa);
    write_f32(out, v.render_scale);
    let _ = write!(
        out,
        r#","foveation":{},"foveation_dynamic":{},"vrs_mode":"{}","stages":["#,
        v.foveation,
        v.foveation_dynamic,
        v.vrs_mode.name()
    );
    for (i, key) in STAGE_KEYS.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_str(out, key);
    }
    out.push_str("]}");
}

/// A float as JSON: its shortest form, `null` when not finite.
fn write_f32(out: &mut String, x: f32) {
    if x.is_finite() {
        let _ = write!(out, "{x}");
    } else {
        out.push_str("null");
    }
}

/// Times a frame's stages from timestamps (ns, any one clock), and hands them over with the next
/// frame, whose row carries them: [`StageTimer::frame`] at each frame's start (with the end of its
/// tick), [`StageTimer::pre_draw`] and [`StageTimer::post_draw`] when the frame starts and ends
/// drawing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StageTimer {
    /// The previous frame's start and the end of its tick.
    previous: Option<(u64, u64)>,
    pre_draw: Option<u64>,
    post_draw: Option<u64>,
}

impl StageTimer {
    pub fn pre_draw(&mut self, at_ns: u64) {
        self.pre_draw = Some(at_ns);
    }

    pub fn post_draw(&mut self, at_ns: u64) {
        self.post_draw = Some(at_ns);
    }

    /// A frame started at `start_ns` and its tick ended at `tick_end_ns`. Returns the previous
    /// frame's stages (`None` for the first frame), with the render times read now (µs), and
    /// starts timing this one.
    pub fn frame(
        &mut self,
        start_ns: u64,
        tick_end_ns: u64,
        render_cpu_us: u32,
        render_gpu_us: u32,
    ) -> Option<Stages> {
        let span = |from: Option<u64>, to: Option<u64>| match (from, to) {
            (Some(from), Some(to)) => micros(to.saturating_sub(from)),
            _ => 0,
        };
        let stages = self.previous.map(|(start, end)| Stages {
            tick: micros(end.saturating_sub(start)),
            process: span(Some(end), self.pre_draw),
            draw: span(self.pre_draw, self.post_draw),
            render_cpu: render_cpu_us,
            render_gpu: render_gpu_us,
        });
        self.previous = Some((start_ns, tick_end_ns));
        self.pre_draw = None;
        self.post_draw = None;
        stages
    }
}

fn micros(ns: u64) -> u32 {
    u32::try_from(ns / 1_000).unwrap_or(u32::MAX)
}

/// The streams in a folder to delete so that `keep` remain with the one about to be written:
/// `names` are the folder's file names; those named `stream_<launch>[_n].jsonl` are kept newest
/// first (by launch time, then `n`), and the oldest past `keep - 1` are returned. Other files are
/// never returned.
#[must_use]
pub fn streams_to_delete(names: &[String], keep: usize) -> Vec<String> {
    let mut streams: Vec<((u64, u64), &String)> = names
        .iter()
        .filter_map(|name| Some((stream_order(name)?, name)))
        .collect();
    streams.sort_unstable();
    let delete = streams.len().saturating_sub(keep.saturating_sub(1));
    streams[..delete]
        .iter()
        .map(|(_, name)| (*name).clone())
        .collect()
}

/// `(launch, n)` of a stream's file name, `n` 1 when absent; `None` for any other name.
fn stream_order(name: &str) -> Option<(u64, u64)> {
    let stem = name.strip_prefix("stream_")?.strip_suffix(".jsonl")?;
    let (launch, n) = match stem.split_once('_') {
        Some((launch, n)) => (launch, n.parse().ok()?),
        None => (stem, 1),
    };
    if launch.is_empty() || !launch.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((launch.parse().ok()?, n))
}

/// The queue between the main thread and the stream's worker: one buffer behind a lock, made at
/// the start with room for `capacity` items and never grown.
#[derive(Debug)]
pub struct RowQueue<T> {
    shared: Mutex<Vec<T>>,
}

impl<T: Copy> RowQueue<T> {
    /// A queue with room for `capacity` items, and the main thread's sender for it, whose own
    /// buffer (for when the lock is busy) holds `pending` more.
    #[must_use]
    pub fn new(capacity: usize, pending: usize) -> (Arc<RowQueue<T>>, RowSender<T>) {
        let queue = Arc::new(RowQueue {
            shared: Mutex::new(Vec::with_capacity(capacity)),
        });
        let sender = RowSender {
            queue: Arc::clone(&queue),
            pending: Vec::with_capacity(pending),
            dropped: 0,
        };
        (queue, sender)
    }

    /// The worker's side: swaps the queued items into `into` (which must be empty; the worker
    /// keeps a buffer as large as the queue's for it, so the queue gets an empty one of the same
    /// size back and never grows). Holds the lock only for the swap.
    pub fn take(&self, into: &mut Vec<T>) {
        into.clear();
        let mut shared = match self.shared.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        std::mem::swap(&mut *shared, into);
    }
}

/// The main thread's side of a [`RowQueue`]. Never allocates (both buffers are made at the start)
/// and never waits for the lock.
#[derive(Debug)]
pub struct RowSender<T> {
    queue: Arc<RowQueue<T>>,
    pending: Vec<T>,
    dropped: u64,
}

impl<T: Copy> RowSender<T> {
    /// Queues `item`. When the worker holds the lock, the item waits in the sender's own buffer
    /// and goes with the next push that finds the lock free; when both buffers are full (the
    /// worker stopped keeping up), it is dropped and counted. Returns whether it was kept.
    pub fn push(&mut self, item: T) -> bool {
        // Hand over what waits first, so a queue that has room again takes this item too.
        self.flush();
        let kept = if self.pending.len() < self.pending.capacity() {
            self.pending.push(item);
            true
        } else {
            self.dropped += 1;
            false
        };
        self.flush();
        kept
    }

    /// Hands the waiting items to the queue, as many as it has room for, if its lock is free now.
    pub fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let mut shared = match self.queue.shared.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        let room = shared.capacity() - shared.len();
        let n = room.min(self.pending.len());
        shared.extend_from_slice(&self.pending[..n]);
        drop(shared);
        self.pending.drain(..n);
    }

    /// Items dropped so far because both buffers were full.
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Items waiting in the sender's own buffer.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.pending.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Json;

    fn row(frame: u64) -> FrameRow {
        FrameRow {
            frame,
            read_us: 1_000 * frame,
            display_us: Some(8_333 * i64::try_from(frame).unwrap()),
            step: Some(1),
            tick_us: 8_333,
            focus: Focus::Focused,
            phase: Some(2),
            stages: Some(Stages {
                tick: 11,
                process: 22,
                draw: 33,
                render_cpu: 44,
                render_gpu: 55,
            }),
        }
    }

    fn line(item: &Item) -> String {
        let mut out = String::new();
        write_item(&StreamInfo::default(), item, &mut out);
        out
    }

    #[test]
    fn a_row_is_one_compact_line() {
        assert_eq!(
            line(&Item::Row(row(3))),
            "{\"f\":3,\"rd\":3000,\"pd\":24999,\"st\":1,\"tk\":8333,\"fo\":1,\"ph\":2,\"gt\":11,\"pr\":22,\"dr\":33,\"rc\":44,\"rg\":55}\n"
        );
    }

    #[test]
    fn phase_codes_and_labels() {
        assert_eq!(phase_code(Phase::Start, 0), 0);
        assert_eq!(phase_code(Phase::Playing, 0), 1);
        assert_eq!(phase_code(Phase::Playing, 2), 3);
        assert_eq!(phase_code(Phase::Playing, 30), 9, "late waves share 9");
        assert_eq!(phase_code(Phase::Playing, 255), 9);
        assert_eq!(phase_code(Phase::Won, 2), 10);
        assert_eq!(phase_code(Phase::Dead, 1), 11);
        let labels: Vec<String> = [0, 1, 3, 10, 11, 12].map(phase_label).to_vec();
        assert_eq!(
            labels,
            ["start", "wave 1", "wave 3", "won", "dead", "phase 12"]
        );
    }

    #[test]
    fn a_row_leaves_out_what_it_lacks() {
        let first = FrameRow {
            frame: 7,
            read_us: 0,
            tick_us: 0,
            focus: Focus::Held,
            ..FrameRow::default()
        };
        assert_eq!(
            line(&Item::Row(first)),
            "{\"f\":7,\"rd\":0,\"tk\":0,\"fo\":2}\n"
        );
        let desktop = FrameRow {
            focus: Focus::Unknown,
            ..first
        };
        assert!(line(&Item::Row(desktop)).contains("\"fo\":0"));
    }

    #[test]
    fn the_setup_line_names_the_build_the_display_and_the_stages() {
        let info = StreamInfo {
            build: "game_godot 0.1.0 debug".into(),
            engine: "4.7.2".into(),
            renderer: "gl_compatibility (opengl3)".into(),
            device: "Quest \"3\"".into(),
            launch_unix: 1_800_000_000,
        };
        let values = SetupValues {
            xr: true,
            refresh_hz: 120.0,
            msaa: 2,
            render_scale: 1.0,
            foveation: 2,
            foveation_dynamic: true,
            vrs_mode: VrsMode::Xr,
        };
        let mut out = String::new();
        write_item(&info, &Item::Setup(values), &mut out);
        assert_eq!(
            out,
            "{\"kind\":\"setup\",\"format\":1,\"build\":\"game_godot 0.1.0 debug\",\"engine\":\"4.7.2\",\"renderer\":\"gl_compatibility (opengl3)\",\"device\":\"Quest \\\"3\\\"\",\"launch\":1800000000,\"xr\":true,\"refresh_hz\":120,\"msaa\":2,\"render_scale\":1,\"foveation\":2,\"foveation_dynamic\":true,\"vrs_mode\":\"xr\",\"stages\":[\"gt\",\"pr\",\"dr\",\"rc\",\"rg\"]}\n"
        );
        let parsed = Json::parse(out.trim_end()).unwrap();
        assert_eq!(
            parsed.get("device").and_then(Json::as_str),
            Some("Quest \"3\"")
        );
        let odd = SetupValues {
            refresh_hz: f32::NAN,
            render_scale: 1.25,
            ..values
        };
        let odd = line(&Item::Setup(odd));
        assert!(odd.contains("\"refresh_hz\":null,"), "{odd}");
        assert!(odd.contains("\"render_scale\":1.25,"), "{odd}");
    }

    #[test]
    fn soak_lines() {
        assert_eq!(
            line(&Item::SoakStart {
                schedule: Schedule::Demo,
                seconds: 60,
                display: DisplayOverride::default(),
            }),
            "{\"kind\":\"soak\",\"schedule\":\"demo\",\"seconds\":60}\n"
        );
        let display = DisplayOverride {
            msaa: Some(4),
            render_scale_permille: Some(1_200),
            foveation: Some(2),
            foveation_dynamic: Some(false),
        };
        assert_eq!(
            line(&Item::SoakStart {
                schedule: Schedule::Stress,
                seconds: 90,
                display,
            }),
            "{\"kind\":\"soak\",\"schedule\":\"stress\",\"seconds\":90,\"msaa\":4,\"render_scale\":1.2,\"foveation\":2,\"foveation_dynamic\":false}\n"
        );
        let only = DisplayOverride {
            foveation: Some(0),
            ..DisplayOverride::default()
        };
        assert_eq!(
            line(&Item::SoakStart {
                schedule: Schedule::Bot,
                seconds: 5,
                display: only,
            }),
            "{\"kind\":\"soak\",\"schedule\":\"bot\",\"seconds\":5,\"foveation\":0}\n"
        );
        let end = line(&Item::SoakEnd(SoakSummary {
            frames: 7200,
            late: 3,
            cost_max_ns: 4_000,
            ..SoakSummary::default()
        }));
        let parsed = Json::parse(end.trim_end()).unwrap();
        assert_eq!(parsed.get("kind").and_then(Json::as_str), Some("end"));
        assert_eq!(parsed.get("frames").and_then(Json::as_i64), Some(7200));
        assert_eq!(parsed.get("late").and_then(Json::as_i64), Some(3));
        assert_eq!(
            parsed.get("stream_cost_max_ns").and_then(Json::as_i64),
            Some(4_000)
        );
    }

    #[test]
    fn every_line_reads_back_as_json() {
        let items = [
            Item::Row(row(1)),
            Item::Row(FrameRow::default()),
            Item::Setup(SetupValues::default()),
            Item::SoakStart {
                schedule: Schedule::Demo,
                seconds: 1,
                display: DisplayOverride {
                    render_scale_permille: Some(1_000),
                    ..DisplayOverride::default()
                },
            },
            Item::SoakEnd(SoakSummary::default()),
        ];
        for item in items {
            let text = line(&item);
            assert!(text.ends_with('\n') && text.matches('\n').count() == 1);
            assert!(Json::parse(&text).is_ok(), "{text}");
        }
    }

    #[test]
    fn the_queue_keeps_order_and_never_grows() {
        let (queue, mut sender) = RowQueue::new(8, 4);
        let mut taken = Vec::with_capacity(8);
        let mut all = Vec::new();
        for frame in 0..20 {
            assert!(sender.push(row(frame)));
            if frame % 5 == 4 {
                queue.take(&mut taken);
                all.extend(taken.iter().map(|r| r.frame));
                assert!(taken.capacity() >= 8 && taken.capacity() < 16);
            }
        }
        assert_eq!(all, (0..20).collect::<Vec<_>>());
        assert_eq!(sender.dropped(), 0);
        let capacity = queue.shared.lock().unwrap().capacity();
        assert!((8..16).contains(&capacity), "capacity {capacity}");
    }

    #[test]
    fn a_busy_lock_holds_rows_back_until_it_is_free() {
        let (queue, mut sender) = RowQueue::new(8, 4);
        let guard = queue.shared.lock().unwrap();
        assert!(sender.push(row(0)));
        assert!(sender.push(row(1)));
        assert_eq!(sender.waiting(), 2, "kept while the worker holds the lock");
        drop(guard);
        assert!(sender.push(row(2)));
        assert_eq!(sender.waiting(), 0);
        let mut taken = Vec::with_capacity(8);
        queue.take(&mut taken);
        assert_eq!(taken.iter().map(|r| r.frame).collect::<Vec<_>>(), [0, 1, 2]);
    }

    #[test]
    fn rows_past_both_buffers_are_dropped_and_counted() {
        let (queue, mut sender) = RowQueue::new(3, 2);
        for frame in 0..5 {
            assert!(sender.push(row(frame)), "frame {frame} fits");
        }
        assert_eq!(sender.waiting(), 2);
        assert!(!sender.push(row(5)), "both full");
        assert!(!sender.push(row(6)));
        assert_eq!(sender.dropped(), 2);
        let mut taken = Vec::with_capacity(3);
        queue.take(&mut taken);
        assert_eq!(taken.iter().map(|r| r.frame).collect::<Vec<_>>(), [0, 1, 2]);
        sender.flush();
        queue.take(&mut taken);
        assert_eq!(taken.iter().map(|r| r.frame).collect::<Vec<_>>(), [3, 4]);
    }

    #[test]
    fn rows_count_by_their_display_step() {
        assert_eq!(RowKind::of(Some(1), false, false), RowKind::OnTime);
        assert_eq!(RowKind::of(Some(2), false, false), RowKind::Late(1));
        assert_eq!(RowKind::of(Some(4), false, false), RowKind::Late(3));
        assert_eq!(RowKind::of(Some(0), false, false), RowKind::Stalled);
        assert_eq!(RowKind::of(None, false, false), RowKind::Untimed);
        assert_eq!(RowKind::of(Some(3), true, false), RowKind::Held);
        assert_eq!(
            RowKind::of(Some(3), false, true),
            RowKind::Untimed,
            "a step spanning a hold"
        );
        let mut tally = RowTally::default();
        let mut row = row(1);
        for (step, focus) in [
            (Some(1), Focus::Focused),
            (Some(3), Focus::Focused),
            (Some(0), Focus::Focused),
            (Some(1), Focus::Held),
            (Some(2), Focus::Focused),
            (None, Focus::Unknown),
            (Some(2), Focus::Unknown),
        ] {
            row.step = step;
            row.focus = focus;
            tally.count(&row);
        }
        assert_eq!(
            (
                tally.frames,
                tally.on_time,
                tally.late,
                tally.missed_refreshes
            ),
            (7, 1, 2, 3)
        );
        assert_eq!((tally.stalled, tally.held, tally.untimed), (1, 1, 2));
    }

    #[test]
    fn a_row_carries_the_previous_frames_stages() {
        let mut timer = StageTimer::default();
        // Frame 1: starts at 1 ms, ticks 30 µs, then 200 µs of processing, draws 700 µs.
        assert_eq!(
            timer.frame(1_000_000, 1_030_000, 5, 6),
            None,
            "the first frame"
        );
        timer.pre_draw(1_230_000);
        timer.post_draw(1_930_000);
        // Frame 2 ticks 90 µs, and draws nothing that its row would see.
        assert_eq!(
            timer.frame(9_333_000, 9_423_000, 400, 300),
            Some(Stages {
                tick: 30,
                process: 200,
                draw: 700,
                render_cpu: 400,
                render_gpu: 300
            })
        );
        // Frame 3: frame 2's tick, and no draw seen.
        let third = timer.frame(17_666_000, 17_667_000, 0, 0).unwrap();
        assert_eq!((third.tick, third.process, third.draw), (90, 0, 0));
    }

    #[test]
    fn old_streams_are_deleted_down_to_keep() {
        let names: Vec<String> = [
            "stream_300.jsonl",
            "stream_100.jsonl",
            "stream_100_2.jsonl",
            "stream_200.jsonl",
            "stream_100_10.jsonl",
            "notes.txt",
            "stream_x.jsonl",
            "stream_400.json",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            streams_to_delete(&names, 3),
            [
                "stream_100.jsonl",
                "stream_100_2.jsonl",
                "stream_100_10.jsonl"
            ]
        );
        assert_eq!(streams_to_delete(&names, 6), Vec::<String>::new());
        assert_eq!(
            streams_to_delete(&names, 1).len(),
            5,
            "only the new one stays"
        );
    }

    #[test]
    fn a_queue_with_room_again_takes_the_next_row() {
        let (queue, mut sender) = RowQueue::new(2, 1);
        assert!(sender.push(row(0)) && sender.push(row(1)) && sender.push(row(2)));
        assert!(!sender.push(row(3)), "both full");
        let mut taken = Vec::with_capacity(2);
        queue.take(&mut taken);
        assert!(sender.push(row(4)), "kept once the queue has room");
        assert_eq!(sender.dropped(), 1);
        queue.take(&mut taken);
        assert_eq!(taken.iter().map(|r| r.frame).collect::<Vec<_>>(), [2, 4]);
    }
}
