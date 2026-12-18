//! The Quest runtime's once-a-second performance line (logcat tag `VrApi`), which a headset soak
//! captures beside its stream (`tools/quest_soak.sh`: `stream_<launch>.vrapi.log`) and the drops
//! report summarises: what the frame stream cannot see, the compositor's count of frames the app
//! missed (`Stale`), how busy the GPU was (`GPU%`), the clock levels the runtime chose and the app's
//! GPU time. Ported from pfp's `tools/vrapi_log.gd`. A line looks like (one line; `logcat -v epoch`
//! puts the Unix time first):
//!
//! ```text
//! 1800000000.123  1234  5678 I VrApi   : FPS=120/120,Prd=33ms,Tear=0,Early=0,Stale=0,
//!   Stale2/5/10/max=0/0/0/0,VSnc=1,Lat=-2,Fov=0,CPU4/GPU=4/4,2054/599MHz,OC=FF,...,
//!   Temp=33.0C/0.0C,TW=1.23ms,App=1.85ms,GD=0.00ms,CPU&GPU=3.18ms,LCnt=1,GPU%=0.61,
//!   CPU%=0.22(W0.30),...
//! ```
//!
//! Fields are comma-separated `key=value` (and one bare `CPU/GPU MHz` pair); a field a line lacks
//! is absent, never 0, and fields not read here are ignored, so a runtime that adds or drops fields
//! still parses. The values are for a report, not the simulation: floats are fine here.

use std::fmt::Write as _;

/// One performance line's numbers (each `None` when the line lacks it).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VrApiLine {
    /// The line's Unix time (s), when `logcat -v epoch` put one first.
    pub time: Option<f64>,
    pub fps: Option<f64>,
    pub fps_target: Option<f64>,
    /// Frames the compositor showed again because the app's was late, that second.
    pub stale: Option<f64>,
    pub cpu_level: Option<f64>,
    pub gpu_level: Option<f64>,
    pub cpu_mhz: Option<f64>,
    pub gpu_mhz: Option<f64>,
    /// GPU and CPU use, 0 to 1.
    pub gpu_use: Option<f64>,
    pub cpu_use: Option<f64>,
    /// The app's GPU time (ms) and its CPU and GPU time together (ms).
    pub app_ms: Option<f64>,
    pub cpu_gpu_ms: Option<f64>,
    pub temp_c: Option<f64>,
}

/// The leading number of `text` ("0.22(W0.30)" is 0.22, "33.0C/0.0C" 33.0, "1.85ms" 1.85).
fn leading_number(text: &str) -> Option<f64> {
    let end = text
        .char_indices()
        .find(|&(i, c)| !(c.is_ascii_digit() || c == '.' || (c == '-' && i == 0)))
        .map_or(text.len(), |(i, _)| i);
    text[..end].parse().ok()
}

/// A pair "a/b" of leading numbers.
fn pair(text: &str) -> (Option<f64>, Option<f64>) {
    match text.split_once('/') {
        Some((a, b)) => (leading_number(a), leading_number(b)),
        None => (leading_number(text), None),
    }
}

/// Reads one logcat line: `None` unless it is a `VrApi` performance line (one with `FPS=`).
#[must_use]
pub fn parse_line(line: &str) -> Option<VrApiLine> {
    let tag = line.find("VrApi")?;
    let body = &line[tag..];
    let body = &body[body.find(':')? + 1..];
    let mut out = VrApiLine::default();
    let mut has_fps = false;
    for field in body.trim().split(',') {
        let field = field.trim();
        let Some((key, value)) = field.split_once('=') else {
            if let Some(mhz) = field.strip_suffix("MHz") {
                (out.cpu_mhz, out.gpu_mhz) = pair(mhz);
            }
            continue;
        };
        match key {
            "FPS" => {
                has_fps = true;
                (out.fps, out.fps_target) = pair(value);
            }
            "Stale" => out.stale = leading_number(value),
            "CPU4/GPU" | "CPU/GPU" => (out.cpu_level, out.gpu_level) = pair(value),
            "GPU%" => out.gpu_use = leading_number(value),
            "CPU%" => out.cpu_use = leading_number(value),
            "App" => out.app_ms = leading_number(value),
            "CPU&GPU" => out.cpu_gpu_ms = leading_number(value),
            "Temp" => out.temp_c = leading_number(value),
            _ => {}
        }
    }
    if !has_fps {
        return None;
    }
    out.time = line.split_whitespace().next().and_then(|t| t.parse().ok());
    Some(out)
}

/// A value's spread over the lines that have it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spread {
    pub min: f64,
    pub median: f64,
    pub p95: f64,
    pub max: f64,
}

/// A capture's summary.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VrApiSummary {
    /// Performance lines read (one a second).
    pub lines: usize,
    /// Stale frames summed (`None` if no line says), and the seconds that had any.
    pub stale_frames: Option<f64>,
    pub stale_seconds: usize,
    pub fps: Option<Spread>,
    pub gpu_use: Option<Spread>,
    pub cpu_use: Option<Spread>,
    pub app_ms: Option<Spread>,
    pub cpu_gpu_ms: Option<Spread>,
    pub cpu_level: Option<Spread>,
    pub gpu_level: Option<Spread>,
    pub cpu_mhz: Option<Spread>,
    pub gpu_mhz: Option<Spread>,
    pub temp_c: Option<Spread>,
}

fn spread(lines: &[VrApiLine], get: impl Fn(&VrApiLine) -> Option<f64>) -> Option<Spread> {
    let mut values: Vec<f64> = lines.iter().filter_map(get).collect();
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    // Nearest rank, as the drops report's stages.
    let at = |p: usize| values[(p * values.len()).div_ceil(100).max(1) - 1];
    Some(Spread {
        min: values[0],
        median: at(50),
        p95: at(95),
        max: values[values.len() - 1],
    })
}

/// Reads every performance line in `text` and summarises them.
#[must_use]
pub fn summarize(text: &str) -> VrApiSummary {
    let lines: Vec<VrApiLine> = text.lines().filter_map(parse_line).collect();
    let stale: Vec<f64> = lines.iter().filter_map(|l| l.stale).collect();
    VrApiSummary {
        lines: lines.len(),
        stale_frames: (!stale.is_empty()).then(|| stale.iter().sum()),
        stale_seconds: stale.iter().filter(|&&s| s > 0.0).count(),
        fps: spread(&lines, |l| l.fps),
        gpu_use: spread(&lines, |l| l.gpu_use),
        cpu_use: spread(&lines, |l| l.cpu_use),
        app_ms: spread(&lines, |l| l.app_ms),
        cpu_gpu_ms: spread(&lines, |l| l.cpu_gpu_ms),
        cpu_level: spread(&lines, |l| l.cpu_level),
        gpu_level: spread(&lines, |l| l.gpu_level),
        cpu_mhz: spread(&lines, |l| l.cpu_mhz),
        gpu_mhz: spread(&lines, |l| l.gpu_mhz),
        temp_c: spread(&lines, |l| l.temp_c),
    }
}

/// The summary as report text (`make drops` prints it after the stream's report).
#[must_use]
pub fn summary_text(s: &VrApiSummary) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "VrApi (the runtime's line a second): {} lines, {} stale frames in {} s",
        s.lines,
        s.stale_frames
            .map_or("unknown".to_owned(), |n| n.to_string()),
        s.stale_seconds
    );
    let rows: [(&str, &str, Option<Spread>); 10] = [
        ("FPS", "", s.fps),
        ("GPU%", "GPU busy (0-1)", s.gpu_use),
        ("CPU%", "CPU busy (0-1)", s.cpu_use),
        ("App", "app GPU ms", s.app_ms),
        ("CPU&GPU", "ms", s.cpu_gpu_ms),
        ("CPU lvl", "", s.cpu_level),
        ("GPU lvl", "", s.gpu_level),
        ("CPU MHz", "", s.cpu_mhz),
        ("GPU MHz", "", s.gpu_mhz),
        ("Temp", "C", s.temp_c),
    ];
    for (key, unit, d) in rows {
        let _ = match d {
            Some(d) => writeln!(
                out,
                "  {key:<8} {unit:<15} median {:.2}, p95 {:.2}, min {:.2}, max {:.2}",
                d.median, d.p95, d.min, d.max
            ),
            None => writeln!(out, "  {key:<8} {unit:<15} n/a"),
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = "1800000001.500  1234  5678 I VrApi   : FPS=120/120,Prd=33ms,Tear=0,Early=0,Stale=2,Stale2/5/10/max=0/0/0/0,VSnc=1,Lat=-2,Fov=0,CPU4/GPU=4/5,2054/599MHz,OC=FF,TA=0/0/0,SP=N/N/N,Mem=2092MHz,Free=3612MB,PLS=0,Temp=33.5C/0.0C,TW=1.23ms,App=1.85ms,GD=0.00ms,CPU&GPU=3.18ms,LCnt=1(DR120,LM0),GPU%=0.61,CPU%=0.22(W0.30),DSF=1.00";

    #[test]
    fn reads_a_performance_line() {
        let l = parse_line(LINE).unwrap();
        assert_eq!(l.time, Some(1_800_000_001.5));
        assert_eq!((l.fps, l.fps_target), (Some(120.0), Some(120.0)));
        assert_eq!(l.stale, Some(2.0));
        assert_eq!((l.cpu_level, l.gpu_level), (Some(4.0), Some(5.0)));
        assert_eq!((l.cpu_mhz, l.gpu_mhz), (Some(2054.0), Some(599.0)));
        assert_eq!(l.gpu_use, Some(0.61));
        assert_eq!(l.cpu_use, Some(0.22));
        assert_eq!(l.app_ms, Some(1.85));
        assert_eq!(l.cpu_gpu_ms, Some(3.18));
        assert_eq!(l.temp_c, Some(33.5));
    }

    #[test]
    fn other_lines_and_missing_fields() {
        assert_eq!(parse_line("1800000001.5 1 2 I godot : hello"), None);
        assert_eq!(parse_line("I VrApi : something=1,else=2"), None, "no FPS");
        let l = parse_line("I VrApi : FPS=72/90,GPU%=x").unwrap();
        assert_eq!(
            (l.time, l.fps, l.fps_target),
            (None, Some(72.0), Some(90.0))
        );
        assert_eq!(
            (l.gpu_use, l.stale, l.app_ms),
            (None, None, None),
            "absent, not 0"
        );
    }

    #[test]
    fn stale_frames_nobody_reported_are_unknown() {
        let s = summarize("I VrApi : FPS=120/120,GPU%=0.50");
        assert_eq!((s.lines, s.stale_frames), (1, None), "absent, not 0");
        assert!(summary_text(&s).contains("1 lines, unknown stale frames"));
    }

    #[test]
    fn summarises_a_capture() {
        let text = format!(
            "--------- beginning of main\n{LINE}\n{}\n{}\nnot a line\n",
            LINE.replace("Stale=2", "Stale=0")
                .replace("GPU%=0.61", "GPU%=0.50"),
            LINE.replace("Stale=2", "Stale=5")
                .replace("GPU%=0.61", "GPU%=0.90")
        );
        let s = summarize(&text);
        assert_eq!(s.lines, 3);
        assert_eq!((s.stale_frames, s.stale_seconds), (Some(7.0), 2));
        let gpu = s.gpu_use.unwrap();
        assert_eq!(
            (gpu.min, gpu.median, gpu.p95, gpu.max),
            (0.5, 0.61, 0.9, 0.9)
        );
        let text = summary_text(&s);
        assert!(
            text.starts_with(
                "VrApi (the runtime's line a second): 3 lines, 7 stale frames in 2 s\n"
            ),
            "{text}"
        );
        assert!(
            text.contains("  GPU%     GPU busy (0-1)  median 0.61, p95 0.90, min 0.50, max 0.90\n"),
            "{text}"
        );
        let empty = summarize("");
        assert_eq!((empty.lines, empty.gpu_use), (0, None));
        assert!(summary_text(&empty).contains("  GPU%     GPU busy (0-1)  n/a\n"));
    }
}
