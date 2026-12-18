//! The drops report (`make drops`, `src/bin/drops.rs`): reads a frame stream (`frame_stream`)
//! and counts its frames by the predicted display time's steps, which is how a late frame shows
//! (Godot's frame delta is not display time; pfp `docs/FRAME_DROPS.md`), then lists each late
//! frame with its stage times and the biggest stage.
//!
//! How rows are counted:
//! - Rows in the first [`STARTUP_GRACE_US`] of the stream (by `rd`) are startup: their late frames
//!   are counted apart and not gated (loading, the first draws).
//! - Of the rest, a row whose XR session held the tick (`fo` 2) is **held**; a row without a
//!   display step (`st`), or right after a held row (its step spans the hold), is **untimed**.
//! - Every other row is **on time** (`st` 1), **late** (`st` 2 or more: the frame before it missed
//!   its refresh; `st` − 1 refreshes missed) or **stalled** (`st` 0: the display time did not move).
//!
//! A row's stages are the previous frame's, so a late row's own stages are the late frame's. The
//! biggest stage is the largest of the main thread's own stages, `gt`, `pr` and `dr`. `out` is
//! derived: the frame's whole interval on the steady clock (`rd` to the next row's `rd`) less
//! those three, the time the frame spent outside them (physics, waiting for the display, the OS).
//!
//! **By phase:** rows carry the level's phase after their tick (`ph`: start, wave 1 to 3, won,
//! dead; `frame_stream::phase_code`). A counted row judges the frame before it (its step says
//! whether that frame was late), so it counts in the phase of the row before it; the report splits
//! the timed frames and late frames by phase. Streams without `ph` (no world) have no split.
//!
//! **VrApi:** a headset soak also captures the runtime's once-a-second `VrApi` lines
//! (`stream_<launch>.vrapi.log` beside the stream); `src/bin/drops.rs` summarises them after the
//! report (`vrapi`). **Compare:** [`compare_text`] puts several runs' reports side by side (the
//! renderer A/B, `make renderer-ab`); [`incomparable`] says which streams may not take part.
//!
//! **Rates:** late frames a minute are over the timed frames' own time ([`Report::timed_us`]), so a
//! hold (a Guardian dialog, a menu) never dilutes them; the held time is reported apart.

use std::fmt::Write as _;

use crate::display::foveates_through_vrs;
use crate::frame_stream::{phase_label, RowKind, VrsMode, STAGE_KEYS};
use crate::json::Json;
use crate::vrapi::VrApiSummary;

/// Rows in the stream's first 2 s are startup.
pub const STARTUP_GRACE_US: u64 = 2_000_000;
/// Late frames listed, in stream order; the rest are counted.
pub const MAX_LISTED: usize = 100;
/// The stages a late frame is put down to: the main thread's own, which do not overlap.
const OWN_STAGES: [&str; 3] = ["gt", "pr", "dr"];
/// The derived stage: the frame's interval outside its own stages.
const OUTSIDE: &str = "out";

/// Godot's measured GPU time, which Compatibility leaves at 0.
const GPU_STAGE: &str = "rg";
/// A run held for more than this share of its time is flagged in the comparison.
pub const MAX_HELD_SHARE: f64 = 0.1;

/// A stage's name for the report.
fn stage_label(key: &str) -> &'static str {
    match key {
        "gt" => "game tick",
        "pr" => "rest of process",
        "dr" => "draw (main thread)",
        "rc" => "render CPU (Godot)",
        "rg" => "render GPU (Godot)",
        OUTSIDE => "outside our stages",
        _ => "",
    }
}

/// A stage's spread over the counted frames (µs), by nearest rank.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StageStats {
    pub key: &'static str,
    pub count: usize,
    pub median: i64,
    pub p97: i64,
    pub max: i64,
}

/// A late frame: the row that shows it (its `f`, its time `rd` and its step) and the late frame's
/// stages, which that row carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LateFrame {
    pub frame: i64,
    pub read_us: i64,
    pub step: u64,
    /// Each stage present in the row, in [`STAGE_KEYS`] order, then `out` when known.
    pub stages: Vec<(&'static str, i64)>,
    /// The largest of `gt`, `pr` and `dr`, when the row has them.
    pub biggest: Option<&'static str>,
    /// The late frame's phase (the `ph` of the row before), when known.
    pub phase: Option<i64>,
}

/// The counted frames of one phase of the level (`ph`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PhaseStats {
    /// The `ph` code (`frame_stream::phase_code`).
    pub code: i64,
    /// Timed frames (on time, late or stalled) and late ones, refreshes missed, and the timed
    /// frames' own time on the steady clock (µs).
    pub timed: u64,
    pub late: u64,
    pub missed_refreshes: u64,
    pub span_us: i64,
}

impl PhaseStats {
    /// Late frames a minute over the phase's timed frames, `None` for none.
    #[must_use]
    pub fn late_per_minute(&self) -> Option<f64> {
        #[allow(clippy::cast_precision_loss)] // Counts and µs far below 2^52.
        (self.span_us > 0).then(|| self.late as f64 * 60e6 / self.span_us as f64)
    }
}

/// What a stream holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// Frame rows read, and lines that were not JSON objects (a crash mid-line).
    pub rows: u64,
    pub bad_lines: u64,
    /// The first row's `rd` (µs): the stream's start, which the late frames' times count from.
    pub start_us: i64,
    /// The last setup line (the display as the soak ran: a soak's display switches and a refresh
    /// rate change each write a new one), the soak's start line and its end line.
    pub setup: Option<Json>,
    /// Setup lines read.
    pub setups: u64,
    pub soak: Option<Json>,
    pub end: Option<Json>,
    /// Rows in the startup grace, and the late ones among them.
    pub startup: u64,
    pub startup_late: u64,
    pub held: u64,
    pub untimed: u64,
    pub on_time: u64,
    pub late: u64,
    pub stalled: u64,
    pub missed_refreshes: u64,
    /// The counted rows' span on the steady clock (µs).
    pub counted_us: i64,
    /// The timed frames' own time, and the time held without focus (the held rows' and the gap to
    /// the row after each hold), both after the grace (µs).
    pub timed_us: i64,
    pub held_us: i64,
    pub stages: Vec<StageStats>,
    /// The late frames after the grace, in order (all of them; the text lists [`MAX_LISTED`]).
    pub late_frames: Vec<LateFrame>,
    /// The counted frames by phase, in code order (empty when no row has `ph`).
    pub phases: Vec<PhaseStats>,
}

impl Report {
    /// Frames counted after the grace.
    #[must_use]
    pub fn counted(&self) -> u64 {
        self.held + self.untimed + self.on_time + self.late + self.stalled
    }

    /// Frames with a display step after the grace: on time, late or stalled.
    #[must_use]
    pub fn timed(&self) -> u64 {
        self.on_time + self.late + self.stalled
    }

    /// Late frames a minute over the timed frames' own time, `None` for none.
    #[must_use]
    pub fn late_per_minute(&self) -> Option<f64> {
        #[allow(clippy::cast_precision_loss)] // Counts and µs far below 2^52.
        (self.timed_us > 0).then(|| self.late as f64 * 60e6 / self.timed_us as f64)
    }

    /// The share (0 to 1) of the time after the grace spent held without focus.
    #[must_use]
    pub fn held_share(&self) -> f64 {
        #[allow(clippy::cast_precision_loss)] // µs far below 2^52.
        let share = self.held_us as f64 / (self.held_us + self.timed_us).max(1) as f64;
        share
    }

    /// A text field of the last setup line.
    fn setup_str(&self, key: &str) -> Option<&str> {
        self.setup.as_ref()?.get(key)?.as_str()
    }

    /// Whether `rg` was never measured: Compatibility reports 0 for every frame.
    fn gpu_unmeasured(&self) -> bool {
        self.stages.iter().any(|s| s.key == GPU_STAGE && s.max == 0)
    }
}

/// One frame row's fields.
#[derive(Clone, Debug)]
struct Row {
    frame: i64,
    read_us: i64,
    step: Option<i64>,
    held: bool,
    phase: Option<i64>,
    /// Each of [`STAGE_KEYS`], when present.
    stages: [Option<i64>; 5],
}

impl Row {
    fn read(line: &Json) -> Option<Row> {
        let int = |key: &str| line.get(key).and_then(Json::as_i64);
        Some(Row {
            frame: int("f")?,
            read_us: int("rd")?,
            step: int("st"),
            held: int("fo") == Some(2),
            phase: int("ph"),
            stages: STAGE_KEYS.map(int),
        })
    }

    fn stage(&self, key: &str) -> Option<i64> {
        let i = STAGE_KEYS.iter().position(|k| *k == key)?;
        self.stages[i]
    }

    /// The previous frame's time outside its own stages: its interval (from the previous row's
    /// `rd` to this row's) less the stages this row carries for it.
    fn outside(&self, previous: Option<&Row>) -> Option<i64> {
        let previous = previous?;
        let own: i64 = OWN_STAGES
            .iter()
            .map(|key| self.stage(key))
            .sum::<Option<i64>>()?;
        Some(self.read_us - previous.read_us - own)
    }
}

/// Reads a stream's text and counts it (see the module notes).
#[must_use]
pub fn analyze(text: &str) -> Report {
    let mut report = Report::default();
    let mut rows: Vec<Row> = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let Ok(json) = Json::parse(line) else {
            report.bad_lines += 1;
            continue;
        };
        match json.get("kind").and_then(Json::as_str) {
            Some("setup") => {
                report.setups += 1;
                report.setup = Some(json);
            }
            Some("soak") => {
                report.soak.get_or_insert(json);
            }
            Some("end") => report.end = Some(json),
            Some(_) => {}
            None => match Row::read(&json) {
                Some(row) => rows.push(row),
                None => report.bad_lines += 1,
            },
        }
    }
    report.rows = rows.len() as u64;
    let Some(first) = rows.first() else {
        return report;
    };
    let start = first.read_us;
    report.start_us = start;
    let grace_end = start.saturating_add(i64::try_from(STARTUP_GRACE_US).unwrap_or(i64::MAX));
    let mut samples: Vec<Vec<i64>> = vec![Vec::new(); STAGE_KEYS.len() + 1];
    let mut first_counted: Option<i64> = None;
    let mut last_counted = 0;
    let mut phases: Vec<PhaseStats> = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let previous = i.checked_sub(1).map(|p| &rows[p]);
        // The stream never writes a negative step; one would read as stalled.
        let step = row.step.map(|s| u64::try_from(s).unwrap_or(0));
        let kind = RowKind::of(step, row.held, previous.is_some_and(|p| p.held));
        if row.read_us < grace_end {
            report.startup += 1;
            report.startup_late += u64::from(matches!(kind, RowKind::Late(_)));
            continue;
        }
        first_counted.get_or_insert(row.read_us);
        last_counted = row.read_us;
        // A row's stages are the frame before it's: sampled when that frame was not held (a held
        // row's own stages are the last focused frame's; the row after a hold carries the held
        // frame's, which are not).
        let outside = row.outside(previous);
        if !previous.is_some_and(|p| p.held) {
            for (k, value) in row.stages.iter().chain([&outside]).enumerate() {
                if let Some(value) = value {
                    samples[k].push(*value);
                }
            }
        }
        let interval = previous.map_or(0, |p| row.read_us - p.read_us);
        let timed = matches!(kind, RowKind::OnTime | RowKind::Late(_) | RowKind::Stalled);
        if timed {
            report.timed_us += interval;
        } else if row.held || previous.is_some_and(|p| p.held) {
            report.held_us += interval;
        }
        // The frame this row judges ran its tick in the row before's phase.
        let phase = previous.and_then(|p| p.phase).or(row.phase);
        if let Some(code) = phase {
            let at = match phases.iter().position(|p| p.code == code) {
                Some(at) => at,
                None => {
                    phases.push(PhaseStats {
                        code,
                        ..PhaseStats::default()
                    });
                    phases.len() - 1
                }
            };
            let stats = &mut phases[at];
            stats.span_us += if timed { interval } else { 0 };
            match kind {
                RowKind::OnTime | RowKind::Stalled => stats.timed += 1,
                RowKind::Late(missed) => {
                    stats.timed += 1;
                    stats.late += 1;
                    stats.missed_refreshes += missed;
                }
                RowKind::Held | RowKind::Untimed => {}
            }
        }
        match kind {
            RowKind::Held => report.held += 1,
            RowKind::Untimed => report.untimed += 1,
            RowKind::Stalled => report.stalled += 1,
            RowKind::OnTime => report.on_time += 1,
            RowKind::Late(missed) => {
                report.late += 1;
                report.missed_refreshes += missed;
                report
                    .late_frames
                    .push(late_frame(row, missed + 1, outside, phase));
            }
        }
    }
    phases.sort_by_key(|p| p.code);
    report.phases = phases;
    report.counted_us = first_counted.map_or(0, |first| last_counted - first);
    let keys = STAGE_KEYS.iter().copied().chain([OUTSIDE]);
    report.stages = keys
        .zip(samples)
        .filter(|(_, values)| !values.is_empty())
        .map(|(key, values)| stats(key, values))
        .collect();
    report
}

fn late_frame(row: &Row, step: u64, outside: Option<i64>, phase: Option<i64>) -> LateFrame {
    let mut stages: Vec<(&'static str, i64)> = STAGE_KEYS
        .iter()
        .zip(row.stages)
        .filter_map(|(key, value)| Some((*key, value?)))
        .collect();
    if let Some(outside) = outside {
        stages.push((OUTSIDE, outside));
    }
    // The first of the largest, in OWN_STAGES order.
    let biggest = OWN_STAGES
        .iter()
        .filter_map(|key| Some((*key, row.stage(key)?)))
        .fold(
            None,
            |best: Option<(&'static str, i64)>, (key, value)| match best {
                Some((_, top)) if top >= value => best,
                _ => Some((key, value)),
            },
        )
        .map(|(key, _)| key);
    LateFrame {
        frame: row.frame,
        read_us: row.read_us,
        step,
        stages,
        biggest,
        phase,
    }
}

/// The value at percentile `p` (0 to 100) of `sorted` by nearest rank: the smallest value with at
/// least `p`% of the values at or below it.
fn nearest_rank(sorted: &[i64], p: usize) -> i64 {
    let rank = (p * sorted.len()).div_ceil(100).max(1);
    sorted[rank - 1]
}

fn stats(key: &'static str, mut values: Vec<i64>) -> StageStats {
    values.sort_unstable();
    StageStats {
        key,
        count: values.len(),
        median: nearest_rank(&values, 50),
        p97: nearest_rank(&values, 97),
        max: values[values.len() - 1],
    }
}

/// The report as text (`make drops` prints it).
#[must_use]
pub fn report_text(report: &Report) -> String {
    let mut out = String::new();
    let field = |json: &Option<Json>, key: &str| -> String {
        match json.as_ref().and_then(|j| j.get(key)) {
            Some(Json::Str(s)) => s.clone(),
            Some(Json::Num(n)) => format!("{n}"),
            Some(Json::Bool(b)) => format!("{b}"),
            _ => "?".to_owned(),
        }
    };
    if report.setup.is_some() {
        let s = &report.setup;
        let _ = write!(
            out,
            "setup: {} on {}, {}; {} Hz, xr {}, msaa {}, render scale {}, foveation {}{}{}",
            field(s, "build"),
            field(s, "device"),
            field(s, "renderer"),
            field(s, "refresh_hz"),
            field(s, "xr"),
            field(s, "msaa"),
            field(s, "render_scale"),
            field(s, "foveation"),
            if field(s, "foveation_dynamic") == "true" {
                " (dynamic)"
            } else {
                ""
            },
            report
                .setup_str("vrs_mode")
                .map_or_else(String::new, |m| format!(", vrs mode {m}"))
        );
        if report.setups > 1 {
            let _ = write!(out, " (the last of {} setup lines)", report.setups);
        }
        out.push('\n');
    } else {
        out.push_str("setup: none in the stream\n");
    }
    if report.soak.is_some() {
        let _ = write!(
            out,
            "soak: {} for {} s",
            field(&report.soak, "schedule"),
            field(&report.soak, "seconds")
        );
        let switches: Vec<String> = crate::soak::DISPLAY_KEYS
            .iter()
            .filter(|key| report.soak.as_ref().and_then(|j| j.get(key)).is_some())
            .map(|key| format!("{key} {}", field(&report.soak, key)))
            .collect();
        if !switches.is_empty() {
            let _ = write!(out, " (display switches: {})", switches.join(", "));
        }
        if report.end.is_some() {
            let e = &report.end;
            let _ = writeln!(
                out,
                "; its end line (the app's counts, the startup grace included): {} frames, {} late, {} held; stream cost {} ns a frame on average, {} ns at most; {} rows dropped",
                field(e, "frames"),
                field(e, "late"),
                field(e, "held"),
                field(e, "stream_cost_mean_ns"),
                field(e, "stream_cost_max_ns"),
                field(e, "dropped_rows")
            );
        } else {
            out.push_str("; no end line (the run did not finish)\n");
        }
    }
    let _ = writeln!(
        out,
        "frames: {} rows, {} unreadable lines skipped; {} in the {} s startup grace ({} late); {} counted after it over {:.2} min",
        report.rows,
        report.bad_lines,
        report.startup,
        STARTUP_GRACE_US / 1_000_000,
        report.startup_late,
        report.counted(),
        micros_to_minutes(report.counted_us)
    );
    let _ = writeln!(
        out,
        "  on time {}, late {} ({} refreshes missed), stalled {}, held {} (no focus), untimed {}",
        report.on_time,
        report.late,
        report.missed_refreshes,
        report.stalled,
        report.held,
        report.untimed
    );
    match report.late_per_minute() {
        Some(rate) => {
            let _ = writeln!(
                out,
                "  late frames a minute: {rate:.2} (over the timed frames' own time)"
            );
        }
        None => out.push_str("  late frames a minute: no timed frames\n"),
    }
    if report.held_us > 0 {
        let _ = writeln!(
            out,
            "  held without focus for {:.1} s, {:.0}% of the time after the grace",
            micros_to_minutes(report.held_us) * 60.0,
            report.held_share() * 100.0
        );
    }
    if !report.phases.is_empty() {
        out.push_str("by phase (each frame in the phase its tick ran in):\n");
        for p in &report.phases {
            let rate = p.late_per_minute().map_or_else(
                || "no counted time".to_owned(),
                |r| format!("{r:.2} a minute"),
            );
            let _ = writeln!(
                out,
                "  {:<8} {:>7} timed frames, {:>5} late ({} refreshes missed; {rate})",
                phase_label(p.code),
                p.timed,
                p.late,
                p.missed_refreshes
            );
        }
    }
    if !report.stages.is_empty() {
        out.push_str("stages (µs; a row carries the frame before it): median / p97 / max over the counted frames that were not held\n");
        for s in &report.stages {
            if s.key == GPU_STAGE && report.gpu_unmeasured() {
                let _ = writeln!(
                    out,
                    "  {:<3} {:<20} n/a (Godot measures none on this renderer; see GPU% and App)",
                    s.key,
                    stage_label(s.key)
                );
                continue;
            }
            let _ = writeln!(
                out,
                "  {:<3} {:<20} {:>7} / {:>7} / {:>7}",
                s.key,
                stage_label(s.key),
                s.median,
                s.p97,
                s.max
            );
        }
    }
    if !report.late_frames.is_empty() {
        out.push_str(
            "late frames (t: s into the stream; f: the row after the late frame; st: refreshes; the late frame's stages in µs):\n",
        );
        for frame in report.late_frames.iter().take(MAX_LISTED) {
            #[allow(clippy::cast_precision_loss)] // µs far below 2^52.
            let t = (frame.read_us - report.start_us) as f64 / 1e6;
            let _ = write!(out, "  t {t:.3} f {} st {}", frame.frame, frame.step);
            if let Some(code) = frame.phase {
                let _ = write!(out, " ({})", phase_label(code));
            }
            out.push(':');
            for (key, value) in &frame.stages {
                if *key == GPU_STAGE && report.gpu_unmeasured() {
                    let _ = write!(out, " {key} n/a");
                } else {
                    let _ = write!(out, " {key} {value}");
                }
            }
            match frame.biggest {
                Some(key) => {
                    let _ = writeln!(out, "; biggest {key}");
                }
                None => out.push_str("; no stages\n"),
            }
        }
        if report.late_frames.len() > MAX_LISTED {
            let _ = writeln!(
                out,
                "  ... and {} more",
                report.late_frames.len() - MAX_LISTED
            );
        }
    }
    out
}

/// One soak for [`compare_text`]: its side's label (a renderer, a branch), its report and its
/// VrApi summary, if captured.
#[derive(Clone, Debug)]
pub struct Run {
    pub label: String,
    pub report: Report,
    pub vrapi: Option<VrApiSummary>,
}

/// The stages the comparison shows, median and p97 each.
const COMPARED: [&str; 6] = ["gt", "pr", "dr", "rc", "rg", "out"];

/// Why a stream may not take part in a comparison, if it may not: no end line (the soak did not
/// finish), fewer than `min_frames` timed frames after the grace, or a Mobile run whose viewport
/// was not in the XR VRS mode (Godot's Mobile renderer then applies no foveation, whatever level
/// the stream says, so it would be compared with a foveated one).
#[must_use]
pub fn incomparable(report: &Report, min_frames: u64) -> Option<String> {
    if report.end.is_none() {
        return Some("no end line: the soak did not finish".to_owned());
    }
    let timed = report.timed();
    if timed < min_frames {
        return Some(format!(
            "{timed} timed frames after the grace, at least {min_frames} needed"
        ));
    }
    let renderer = report.setup_str("renderer").unwrap_or("");
    let vrs = report.setup_str("vrs_mode").unwrap_or("not recorded");
    if foveates_through_vrs(renderer) && vrs != VrsMode::Xr.name() {
        return Some(format!(
            "ran on Mobile with the viewport's vrs mode {vrs}, not xr: no foveation"
        ));
    }
    None
}

/// The VrApi figures the comparison shows beside each other: a lower GPU% at a higher GPU level
/// and clock is not less work.
type VrApiColumn = (&'static str, usize, fn(&VrApiSummary) -> Option<f64>);
const VRAPI_COLUMNS: [VrApiColumn; 5] = [
    ("GPU%", 2, |v| v.gpu_use.map(|s| s.median)),
    ("GPU lvl", 1, |v| v.gpu_level.map(|s| s.median)),
    ("GPU MHz", 0, |v| v.gpu_mhz.map(|s| s.median)),
    ("App ms", 2, |v| v.app_ms.map(|s| s.median)),
    ("stale", 0, |v| v.stale_frames),
];

/// The median: the middle value, or the mean of the middle two.
fn median(sorted: &[f64]) -> f64 {
    let mid = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        f64::midpoint(sorted[mid - 1], sorted[mid])
    } else {
        sorted[mid]
    }
}

/// Several runs side by side (`drops --compare`, `make renderer-ab`): a row a run (its renderer
/// from the setup line, timed and late frames after the grace, late frames a minute, the share of
/// its time held, each stage's median/p97 in µs, the `VrApi` medians and stale frames), a warning
/// for each run held for more than [`MAX_HELD_SHARE`], then each label's medians over its runs.
#[must_use]
pub fn compare_text(runs: &[Run]) -> String {
    let mut out = String::new();
    let _ = write!(
        out,
        "{:<4} {:<14} {:<28} {:>6} {:>5} {:>8} {:>5}",
        "run", "label", "renderer", "timed", "late", "late/min", "held"
    );
    for key in COMPARED {
        let _ = write!(out, " {:>11}", format!("{key} med/p97"));
    }
    for (name, _, _) in VRAPI_COLUMNS {
        let _ = write!(out, " {name:>7}");
    }
    out.push('\n');
    let stage = |r: &Report, key: &str| {
        let unmeasured = key == GPU_STAGE && r.gpu_unmeasured();
        r.stages
            .iter()
            .find(|s| s.key == key && !unmeasured)
            .cloned()
    };
    for (i, run) in runs.iter().enumerate() {
        let r = &run.report;
        let rate = r
            .late_per_minute()
            .map_or_else(|| "-".to_owned(), |v| format!("{v:.2}"));
        let _ = write!(
            out,
            "{:<4} {:<14} {:<28} {:>6} {:>5} {:>8} {:>5}",
            i + 1,
            run.label,
            r.setup_str("renderer").unwrap_or("?"),
            r.timed(),
            r.late,
            rate,
            format!("{:.0}%", r.held_share() * 100.0)
        );
        for key in COMPARED {
            let cell = stage(r, key)
                .map_or_else(|| "n/a".to_owned(), |s| format!("{}/{}", s.median, s.p97));
            let _ = write!(out, " {cell:>11}");
        }
        for (_, digits, get) in VRAPI_COLUMNS {
            let cell = run
                .vrapi
                .as_ref()
                .and_then(get)
                .map_or_else(|| "-".to_owned(), |v| format!("{v:.digits$}"));
            let _ = write!(out, " {cell:>7}");
        }
        out.push('\n');
    }
    for (i, run) in runs.iter().enumerate() {
        if run.report.held_share() > MAX_HELD_SHARE {
            let _ = writeln!(
                out,
                "WARNING: run {} ({}) was held without focus for {:.0}% of its time: run it again",
                i + 1,
                run.label,
                run.report.held_share() * 100.0
            );
        }
    }
    let mut labels: Vec<&str> = Vec::new();
    for run in runs {
        if !labels.contains(&run.label.as_str()) {
            labels.push(&run.label);
        }
    }
    out.push_str("by label (the median over its runs, min-max in brackets):\n");
    for label in labels {
        let mine: Vec<&Run> = runs.iter().filter(|r| r.label == label).collect();
        let summary = |get: &dyn Fn(&Run) -> Option<f64>, digits: usize, none: &str| -> String {
            let mut v: Vec<f64> = mine.iter().filter_map(|r| get(r)).collect();
            v.sort_by(f64::total_cmp);
            let (Some(min), Some(max)) = (v.first(), v.last()) else {
                return none.to_owned();
            };
            format!("{:.digits$} [{min:.digits$}-{max:.digits$}]", median(&v))
        };
        let _ = write!(
            out,
            "  {label}: {} runs; late/min {}",
            mine.len(),
            summary(&|r| r.report.late_per_minute(), 2, "-")
        );
        for key in ["rc", "dr", GPU_STAGE] {
            #[allow(clippy::cast_precision_loss)] // µs far below 2^52.
            let get = |r: &Run| stage(&r.report, key).map(|s| s.median as f64);
            let _ = write!(out, "; {key} median µs {}", summary(&get, 0, "n/a"));
        }
        for (name, digits, get) in VRAPI_COLUMNS {
            let get = |r: &Run| r.vrapi.as_ref().and_then(get);
            let _ = write!(out, "; {name} {}", summary(&get, digits, "-"));
        }
        out.push('\n');
    }
    out
}

fn micros_to_minutes(us: i64) -> f64 {
    #[allow(clippy::cast_precision_loss)] // µs far below 2^52.
    let minutes = us as f64 / 60e6;
    minutes
}

/// A gate needs at least this many timed frames (on time, late or stalled) after the grace by
/// default (5 s at 120 Hz): a stream with few or none proves nothing.
pub const DEFAULT_MIN_FRAMES: u64 = 600;

/// The gate's limits (`drops --max-late=N --max-stalled=N --min-frames=N`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_late: Option<u64>,
    pub max_stalled: Option<u64>,
    pub min_frames: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            max_late: None,
            max_stalled: None,
            min_frames: DEFAULT_MIN_FRAMES,
        }
    }
}

/// The gate: whether the report is within `limits`, and a line for each limit.
#[must_use]
pub fn gate(report: &Report, limits: &Limits) -> (bool, Vec<String>) {
    let timed = report.timed();
    let mut checks = vec![(
        timed >= limits.min_frames,
        format!(
            "{timed} timed frames after the grace, at least {} needed (--min-frames)",
            limits.min_frames
        ),
    )];
    if let Some(max) = limits.max_late {
        checks.push((
            report.late <= max,
            format!(
                "{} late frames after the grace, at most {max} allowed (--max-late)",
                report.late
            ),
        ));
    }
    if let Some(max) = limits.max_stalled {
        checks.push((
            report.stalled <= max,
            format!(
                "{} stalled frames after the grace, at most {max} allowed (--max-stalled)",
                report.stalled
            ),
        ));
    }
    let passed = checks.iter().all(|(ok, _)| *ok);
    let lines = checks
        .into_iter()
        .map(|(ok, line)| format!("gate {}: {line}", if ok { "passed" } else { "FAILED" }))
        .collect();
    (passed, lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stream with known frames (tests/fixtures/drops_stream.jsonl): 3 rows in the grace (one
    /// late), then 12 counted: 5 on time, 3 late (1, 2 and 1 refreshes missed; biggest `dr`, `gt`
    /// and `pr`), 1 stalled, 1 held, 2 untimed (one right after the held row, one without a
    /// display time), and a truncated last line. The held row carries the last focused frame's
    /// stages (sampled); the row after it the held frame's (not sampled). Its rows are in wave 1
    /// (f100 to f106), wave 2 (f107 to f110) and won (f111 on), so a row counts in the phase of
    /// the row before it: wave 1 has 5 timed frames (f103 to f107), 1 late; wave 2 1 timed (f108,
    /// late by 2) and the held and untimed rows; won 3 timed (f112 to f114), 1 late. Two setup
    /// lines: the soak's display switches (MSAA 4, foveation 3 fixed) wrote the second.
    const FIXTURE: &str = include_str!("../../../tests/fixtures/drops_stream.jsonl");

    #[test]
    fn counts_the_fixtures_frames_by_display_step() {
        let r = analyze(FIXTURE);
        assert_eq!(r.rows, 15);
        assert_eq!(r.bad_lines, 1, "the truncated last line");
        assert_eq!((r.startup, r.startup_late), (3, 1));
        assert_eq!(r.on_time, 5);
        assert_eq!(r.late, 3);
        assert_eq!(r.missed_refreshes, 4);
        assert_eq!(r.stalled, 1);
        assert_eq!(r.held, 1);
        assert_eq!(r.untimed, 2);
        assert_eq!(r.counted(), 12);
        assert_eq!(r.start_us, 0);
        assert_eq!(r.counted_us, 124_996);
        let rate = r.late_per_minute().unwrap();
        // Over the timed rows' 108 330 µs: the hold and the untimed rows don't dilute it.
        assert_eq!((r.timed_us, r.held_us), (108_330, 16_666));
        assert!((rate - 1661.590).abs() < 0.001, "{rate}");
        assert!(r.setup.is_some() && r.soak.is_some() && r.end.is_some());
        assert_eq!(r.setups, 2);
        let msaa = r
            .setup
            .as_ref()
            .and_then(|s| s.get("msaa"))
            .and_then(Json::as_i64);
        assert_eq!(msaa, Some(4), "the last setup line");
    }

    #[test]
    fn splits_the_counted_frames_by_phase() {
        let r = analyze(FIXTURE);
        let got: Vec<(i64, u64, u64, u64, i64)> = r
            .phases
            .iter()
            .map(|p| (p.code, p.timed, p.late, p.missed_refreshes, p.span_us))
            .collect();
        assert_eq!(
            got,
            [
                (1, 5, 1, 1, 49_998),
                (2, 1, 1, 2, 25_000),
                (10, 3, 1, 1, 33_332)
            ]
        );
        let timed: u64 = r.phases.iter().map(|p| p.timed).sum();
        assert_eq!(timed, r.on_time + r.late + r.stalled);
        let phases: Vec<Option<i64>> = r.late_frames.iter().map(|f| f.phase).collect();
        assert_eq!(
            phases,
            [Some(1), Some(2), Some(10)],
            "the late frame's own phase"
        );
        let rate = r.phases[0].late_per_minute().unwrap();
        assert!((rate - 1200.048).abs() < 0.001, "{rate}");
        // Without `ph`, no split.
        let plain: String = FIXTURE.replace(",\"ph\":", ",\"xx\":");
        assert!(analyze(&plain).phases.is_empty());
        assert!(!report_text(&analyze(&plain)).contains("by phase"));
    }

    #[test]
    fn compares_runs_side_by_side() {
        let vrapi = crate::vrapi::summarize(include_str!(
            "../../../tests/fixtures/drops_stream.vrapi.log"
        ));
        let run = |label: &str, text: &str, vrapi: Option<VrApiSummary>| Run {
            label: label.into(),
            report: analyze(text),
            vrapi,
        };
        let mobile = FIXTURE.replace("gl_compatibility (opengl3)", "mobile (vulkan)");
        let mut calm = FIXTURE
            .replace("\"st\":2", "\"st\":1")
            .replace("\"st\":3", "\"st\":1")
            .replace("\"fo\":2", "\"fo\":1");
        for rg in ["40", "50", "60"] {
            calm = calm.replace(&format!("\"rg\":{rg}}}"), "\"rg\":0}");
        }
        let text = compare_text(&[
            run("compatibility", FIXTURE, Some(vrapi.clone())),
            run("mobile", &mobile, None),
            run("compatibility", &calm, Some(vrapi)),
        ]);
        let lines: Vec<&str> = text.lines().collect();
        let cells = |i: usize| lines[i].split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            lines[0].ends_with("   GPU% GPU lvl GPU MHz  App ms   stale"),
            "{text}"
        );
        assert_eq!(
            cells(1),
            "1 compatibility gl_compatibility (opengl3) 9 3 1661.59 13% 11/5000 100/7000 1000/9000 900/8000 50/60 7223/18900 0.70 5.0 690 2.10 2"
        );
        assert!(
            cells(2).starts_with("2 mobile mobile (vulkan) 9 3 1661.59 13% ")
                && cells(2).ends_with(" 50/60 7223/18900 - - - - -"),
            "no VrApi: {text}"
        );
        assert!(
            cells(3).contains(" 0 0.00 0% ") && cells(3).contains(" 900/8000 n/a "),
            "no late frames, nothing held, no GPU times: {text}"
        );
        assert_eq!(
            lines[4..7],
            [
                "WARNING: run 1 (compatibility) was held without focus for 13% of its time: run it again",
                "WARNING: run 2 (mobile) was held without focus for 13% of its time: run it again",
                "by label (the median over its runs, min-max in brackets):"
            ]
        );
        // Two runs: the mean of the two.
        assert_eq!(
            lines[7],
            "  compatibility: 2 runs; late/min 830.79 [0.00-1661.59]; rc median µs 900 [900-900]; dr median µs 1000 [1000-1000]; rg median µs 50 [50-50]; GPU% 0.70 [0.70-0.70]; GPU lvl 5.0 [5.0-5.0]; GPU MHz 690 [690-690]; App ms 2.10 [2.10-2.10]; stale 2 [2-2]"
        );
        assert!(
            lines[8].starts_with("  mobile: 1 runs; late/min 1661.59 [1661.59-1661.59];")
                && lines[8].ends_with("; GPU% -; GPU lvl -; GPU MHz -; App ms -; stale -"),
            "{text}"
        );
        // Every run without GPU times: n/a, never a 0.
        let text = compare_text(&[run("a", &calm, None)]);
        assert!(text.contains("; rg median µs n/a;"), "{text}");
        let text = report_text(&analyze(&calm.replacen("\"st\":1", "\"st\":2", 5)));
        assert!(
            text.contains("  rg  render GPU (Godot)   n/a (") && text.contains(" rg n/a out "),
            "{text}"
        );
    }

    #[test]
    fn medians_over_runs() {
        assert_eq!(median(&[3.0]), 3.0);
        assert_eq!(median(&[1.0, 4.0]), 2.5);
        assert_eq!(median(&[1.0, 2.0, 9.0]), 2.0);
        assert_eq!(median(&[1.0, 2.0, 4.0, 9.0]), 3.0);
    }

    #[test]
    fn unfinished_short_and_unfoveated_runs_are_not_comparable() {
        let why = |text: &str, min| incomparable(&analyze(text), min).unwrap_or_default();
        assert_eq!(why(FIXTURE, 9), "");
        assert_eq!(
            why(FIXTURE, 10),
            "9 timed frames after the grace, at least 10 needed"
        );
        let cut = &FIXTURE[..FIXTURE.find("{\"kind\":\"end\"").unwrap()];
        assert_eq!(why(cut, 1), "no end line: the soak did not finish");
        let mobile = |vrs: &str| {
            FIXTURE
                .replace("gl_compatibility (opengl3)", "mobile (vulkan)")
                .replace("\"vrs_mode\":\"disabled\",", vrs)
        };
        assert!(why(&mobile(""), 9).contains("vrs mode not recorded, not xr"));
        assert!(why(&mobile("\"vrs_mode\":\"disabled\","), 9).contains("vrs mode disabled"));
        assert_eq!(why(&mobile("\"vrs_mode\":\"xr\","), 9), "");
    }

    #[test]
    fn a_long_hold_does_not_dilute_the_late_rate() {
        // 1 s timed with one late frame, a 60 s hold, then 1 s more timed.
        let mut text = String::from("{\"f\":0,\"rd\":0,\"pd\":0,\"tk\":0,\"fo\":1}\n");
        let mut rd = 2_000_000;
        for i in 1..=200 {
            let (st, fo) = match i {
                50 => (2, 1),
                100 => (1, 2),
                _ => (1, 1),
            };
            rd += if i == 101 { 60_000_000 } else { 10_000 * st };
            text.push_str(&format!(
                "{{\"f\":{i},\"rd\":{rd},\"pd\":{rd},\"st\":{st},\"tk\":0,\"fo\":{fo}}}\n"
            ));
        }
        let r = analyze(&text);
        assert_eq!((r.timed(), r.late, r.held_us), (198, 1, 60_010_000));
        // The first row's interval spans the fixture's jump over the grace.
        assert_eq!(r.timed_us, 2_010_000 + 197 * 10_000 + 10_000);
        assert!(r.held_share() > 0.9);
    }

    #[test]
    fn stage_spreads_over_the_counted_frames() {
        let r = analyze(FIXTURE);
        let got: Vec<(&str, usize, i64, i64, i64)> = r
            .stages
            .iter()
            .map(|s| (s.key, s.count, s.median, s.p97, s.max))
            .collect();
        assert_eq!(
            got,
            [
                ("gt", 10, 11, 5000, 5000),
                ("pr", 10, 100, 7000, 7000),
                ("dr", 10, 1000, 9000, 9000),
                ("rc", 10, 900, 8000, 8000),
                ("rg", 10, 50, 60, 60),
                ("out", 10, 7223, 18900, 18900),
            ]
        );
    }

    #[test]
    fn lists_each_late_frame_with_its_biggest_stage() {
        let r = analyze(FIXTURE);
        let got: Vec<(i64, u64, Option<&str>)> = r
            .late_frames
            .iter()
            .map(|f| (f.frame, f.step, f.biggest))
            .collect();
        assert_eq!(
            got,
            [
                (105, 2, Some("dr")),
                (108, 3, Some("gt")),
                (113, 2, Some("pr"))
            ]
        );
        assert_eq!(
            r.late_frames[0].stages,
            [
                ("gt", 15),
                ("pr", 120),
                ("dr", 9000),
                ("rc", 8000),
                ("rg", 60),
                ("out", 7531)
            ]
        );
    }

    #[test]
    fn the_gate_counts_late_frames_after_the_grace() {
        let r = analyze(FIXTURE);
        let limits = |max_late, min_frames| Limits {
            max_late: Some(max_late),
            min_frames,
            ..Limits::default()
        };
        assert!(gate(&r, &limits(3, 9)).0, "9 timed frames, 3 late");
        assert!(!gate(&r, &limits(2, 9)).0);
        assert_eq!(
            gate(&r, &limits(2, 9)).1,
            [
                "gate passed: 9 timed frames after the grace, at least 9 needed (--min-frames)",
                "gate FAILED: 3 late frames after the grace, at most 2 allowed (--max-late)"
            ]
        );
        assert!(!gate(&r, &limits(3, 10)).0, "too few frames");
        assert!(!gate(&r, &Limits::default()).0, "below the default minimum");
        let stalled = Limits {
            max_stalled: Some(0),
            min_frames: 1,
            ..Limits::default()
        };
        assert!(!gate(&r, &stalled).0, "one stalled frame");
        let empty = Limits {
            min_frames: 1,
            ..Limits::default()
        };
        assert!(!gate(&analyze(""), &empty).0, "no frames fails");
    }

    #[test]
    fn the_grace_is_two_seconds_whatever_the_rows() {
        let mut text = String::new();
        for (i, rd) in [
            0, 400_000, 800_000, 1_200_000, 1_999_999, 2_000_000, 2_008_333,
        ]
        .into_iter()
        .enumerate()
        {
            text.push_str(&format!(
                "{{\"f\":{i},\"rd\":{rd},\"pd\":{},\"st\":2,\"tk\":0,\"fo\":1}}\n",
                i * 16_666
            ));
        }
        let r = analyze(&text);
        assert_eq!((r.startup, r.startup_late), (5, 5));
        assert_eq!((r.late, r.counted()), (2, 2));
    }

    #[test]
    fn percentiles_by_nearest_rank() {
        let v: Vec<i64> = (1..=100).collect();
        assert_eq!(nearest_rank(&v, 50), 50);
        assert_eq!(nearest_rank(&v, 97), 97);
        assert_eq!(nearest_rank(&[7], 50), 7);
        assert_eq!(nearest_rank(&[1, 2], 50), 1);
        assert_eq!(nearest_rank(&[1, 2, 3], 50), 2);
        assert_eq!(nearest_rank(&[1, 2, 3], 97), 3);
    }

    #[test]
    fn a_stream_without_rows() {
        let r = analyze("{\"kind\":\"setup\"}\nnot json\n");
        assert_eq!((r.rows, r.bad_lines), (0, 1));
        assert_eq!(r.late_per_minute(), None);
        assert!(report_text(&r).contains("no timed frames"));
    }

    #[test]
    fn the_text_lists_counts_stages_and_late_frames() {
        let text = report_text(&analyze(FIXTURE));
        for want in [
            "setup: game_godot 0.1.0 debug on Quest 3 (Android), gl_compatibility (opengl3); 120 Hz, xr true, msaa 4, render scale 1, foveation 3, vrs mode disabled (the last of 2 setup lines)\n",
            "soak: stress for 60 s (display switches: msaa 4, foveation 3, foveation_dynamic false); its end line (the app's counts, the startup grace included): 15 frames, 4 late, 1 held;",
            "by phase (each frame in the phase its tick ran in):\n  wave 1         5 timed frames,     1 late (1 refreshes missed; 1200.05 a minute)\n",
            "  won            3 timed frames,     1 late (1 refreshes missed; 1800.07 a minute)\n",
            "on time 5, late 3 (4 refreshes missed), stalled 1, held 1 (no focus), untimed 2\n",
            "late frames a minute: 1661.59 (over the timed frames' own time)\n",
            "  held without focus for 0.0 s, 13% of the time after the grace\n",
            "  dr  draw (main thread)      1000 /    9000 /    9000\n",
            "  t 2.025 f 105 st 2 (wave 1): gt 15 pr 120 dr 9000 rc 8000 rg 60 out 7531; biggest dr\n",
        ] {
            assert!(text.contains(want), "missing {want:?} in:\n{text}");
        }
    }
}
