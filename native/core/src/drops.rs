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

use std::fmt::Write as _;

use crate::frame_stream::{RowKind, STAGE_KEYS};
use crate::json::Json;

/// Rows in the stream's first 2 s are startup.
pub const STARTUP_GRACE_US: u64 = 2_000_000;
/// Late frames listed, in stream order; the rest are counted.
pub const MAX_LISTED: usize = 100;
/// The stages a late frame is put down to: the main thread's own, which do not overlap.
const OWN_STAGES: [&str; 3] = ["gt", "pr", "dr"];
/// The derived stage: the frame's interval outside its own stages.
const OUTSIDE: &str = "out";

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
}

/// What a stream holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// Frame rows read, and lines that were not JSON objects (a crash mid-line).
    pub rows: u64,
    pub bad_lines: u64,
    /// The first row's `rd` (µs): the stream's start, which the late frames' times count from.
    pub start_us: i64,
    /// The first setup line, the soak's start line and its end line.
    pub setup: Option<Json>,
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
    pub stages: Vec<StageStats>,
    /// The late frames after the grace, in order (all of them; the text lists [`MAX_LISTED`]).
    pub late_frames: Vec<LateFrame>,
}

impl Report {
    /// Frames counted after the grace.
    #[must_use]
    pub fn counted(&self) -> u64 {
        self.held + self.untimed + self.on_time + self.late + self.stalled
    }

    /// Late frames a minute over the counted span, `None` for no span.
    #[must_use]
    pub fn late_per_minute(&self) -> Option<f64> {
        #[allow(clippy::cast_precision_loss)] // Counts and µs far below 2^52.
        (self.counted_us > 0).then(|| self.late as f64 * 60e6 / self.counted_us as f64)
    }
}

/// One frame row's fields.
#[derive(Clone, Debug)]
struct Row {
    frame: i64,
    read_us: i64,
    step: Option<i64>,
    held: bool,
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
                report.setup.get_or_insert(json);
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
                    .push(late_frame(row, missed + 1, outside));
            }
        }
    }
    report.counted_us = first_counted.map_or(0, |first| last_counted - first);
    let keys = STAGE_KEYS.iter().copied().chain([OUTSIDE]);
    report.stages = keys
        .zip(samples)
        .filter(|(_, values)| !values.is_empty())
        .map(|(key, values)| stats(key, values))
        .collect();
    report
}

fn late_frame(row: &Row, step: u64, outside: Option<i64>) -> LateFrame {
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
        let _ = writeln!(
            out,
            "setup: {} on {}, {}; {} Hz, xr {}, msaa {}, render scale {}, foveation {}{}",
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
            }
        );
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
            let _ = writeln!(out, "  late frames a minute: {rate:.2}");
        }
        None => out.push_str("  late frames a minute: no counted time\n"),
    }
    if !report.stages.is_empty() {
        out.push_str("stages (µs; a row carries the frame before it): median / p97 / max over the counted frames that were not held\n");
        for s in &report.stages {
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
            let _ = write!(out, "  t {t:.3} f {} st {}:", frame.frame, frame.step);
            for (key, value) in &frame.stages {
                let _ = write!(out, " {key} {value}");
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
    let timed = report.on_time + report.late + report.stalled;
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
    /// stages (sampled); the row after it the held frame's (not sampled).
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
        assert!((rate - 1440.046).abs() < 0.001, "{rate}");
        assert!(r.setup.is_some() && r.soak.is_some() && r.end.is_some());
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
        assert!(report_text(&r).contains("no counted time"));
    }

    #[test]
    fn the_text_lists_counts_stages_and_late_frames() {
        let text = report_text(&analyze(FIXTURE));
        for want in [
            "setup: game_godot 0.1.0 debug on Quest 3 (Android), gl_compatibility (opengl3); 120 Hz, xr true, msaa 2, render scale 1, foveation 2 (dynamic)\n",
            "soak: demo for 60 s; its end line (the app's counts, the startup grace included): 15 frames, 4 late, 1 held;",
            "on time 5, late 3 (4 refreshes missed), stalled 1, held 1 (no focus), untimed 2\n",
            "late frames a minute: 1440.05\n",
            "  dr  draw (main thread)      1000 /    9000 /    9000\n",
            "  t 2.025 f 105 st 2: gt 15 pr 120 dr 9000 rc 8000 rg 60 out 7531; biggest dr\n",
        ] {
            assert!(text.contains(want), "missing {want:?} in:\n{text}");
        }
    }
}
