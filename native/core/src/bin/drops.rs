//! `make drops`: the drops report over a frame stream (`game_core::drops`).
//!
//! Usage: `drops PATH [--vrapi=LOG] [--max-late=N] [--max-stalled=N] [--min-frames=N]`. Prints the
//! report, then the summary of the runtime's `VrApi` lines (`game_core::vrapi`) from LOG, by
//! default the soak's capture beside the stream (`PATH` with `.jsonl` replaced by `.vrapi.log`)
//! when there is one. With any of the limits it also gates the stream (`game_core::drops::gate`):
//! exit status 1 when more than N frames after the startup grace were late (or stalled), or fewer
//! than `--min-frames` (default `DEFAULT_MIN_FRAMES`) were timed. Exit status 1 too when a file
//! cannot be read or the stream holds no frame rows, and 2 for bad arguments.
//!
//! `drops --compare [--min-frames=N] LABEL=PATH...` puts several streams side by side instead
//! (`make renderer-ab`: `game_core::drops::compare_text`), each with its own VrApi capture when there
//! is one. A stream that may not take part (`game_core::drops::incomparable`: no end line, fewer than
//! N timed frames, a Mobile run without foveation) or can't be read is left out with the reason; the
//! rest are still compared, and the exit status is 1. `drops --comparable [--min-frames=N] PATH` only
//! says whether one stream may: status 0, or 1 and why.

use std::process::ExitCode;

use game_core::drops::{
    analyze, compare_text, gate, incomparable, report_text, Limits, Report, Run, DEFAULT_MIN_FRAMES,
};
use game_core::vrapi::{summarize, summary_text};

const USAGE: &str = "usage: drops PATH [--vrapi=LOG] [--max-late=N] [--max-stalled=N] [--min-frames=N]\n       drops --compare [--min-frames=N] LABEL=PATH...\n       drops --comparable [--min-frames=N] PATH";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--compare") {
        return compare(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("--comparable") {
        return check_comparable(&args[1..]);
    }
    let mut path: Option<String> = None;
    let mut vrapi: Option<String> = None;
    let mut limits = Limits::default();
    let mut gated = false;
    for arg in args {
        let limit = |prefix: &str| -> Option<Result<u64, String>> {
            let n = arg.strip_prefix(prefix)?;
            Some(
                n.parse::<u64>()
                    .map_err(|_| format!("{prefix} wants a whole number, not {n:?}")),
            )
        };
        let parsed = [
            ("--max-late=", 0),
            ("--max-stalled=", 1),
            ("--min-frames=", 2),
        ]
        .into_iter()
        .find_map(|(prefix, which)| Some((which, limit(prefix)?)));
        match parsed {
            Some((_, Err(why))) => return usage(&why),
            Some((which, Ok(n))) => {
                gated = true;
                match which {
                    0 => limits.max_late = Some(n),
                    1 => limits.max_stalled = Some(n),
                    _ => limits.min_frames = n,
                }
            }
            None => match arg.strip_prefix("--vrapi=") {
                Some("") => return usage("--vrapi= wants a path"),
                Some(log) if vrapi.is_none() => vrapi = Some(log.to_owned()),
                _ if arg.starts_with("--") || path.is_some() => {
                    return usage(&format!("unexpected argument {arg:?}"));
                }
                _ => path = Some(arg),
            },
        }
    }
    let Some(path) = path else {
        return usage("no stream named");
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => {
            println!("drops: cannot read {path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let report = analyze(&text);
    println!("stream: {path}");
    print!("{}", report_text(&report));
    let named = vrapi.is_some();
    let log = vrapi.unwrap_or_else(|| sibling_log(&path));
    match std::fs::read_to_string(&log) {
        Ok(text) => {
            println!("vrapi: {log}");
            print!("{}", summary_text(&summarize(&text)));
        }
        Err(e) if named => {
            println!("drops: cannot read {log}: {e}");
            return ExitCode::FAILURE;
        }
        Err(_) => {}
    }
    if report.rows == 0 {
        println!("drops: no frame rows in {path}");
        return ExitCode::FAILURE;
    }
    if gated {
        let (passed, lines) = gate(&report, &limits);
        for line in lines {
            println!("{line}");
        }
        if !passed {
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

/// The soak's VrApi capture beside a stream: `stream_1.jsonl` → `stream_1.vrapi.log`.
fn sibling_log(path: &str) -> String {
    format!("{}.vrapi.log", path.strip_suffix(".jsonl").unwrap_or(path))
}

/// Takes a leading `--min-frames=N` off `args`: N (or the default) and the rest.
fn min_frames(args: &[String]) -> Result<(u64, &[String]), String> {
    let Some(n) = args.first().and_then(|a| a.strip_prefix("--min-frames=")) else {
        return Ok((DEFAULT_MIN_FRAMES, args));
    };
    let min = n
        .parse()
        .map_err(|_| format!("--min-frames= wants a whole number, not {n:?}"))?;
    Ok((min, &args[1..]))
}

/// The stream at `path`, or why it can't be compared.
fn load_comparable(path: &str, min: u64) -> Result<Report, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read it: {e}"))?;
    let report = analyze(&text);
    match incomparable(&report, min) {
        Some(why) => Err(why),
        None => Ok(report),
    }
}

fn check_comparable(args: &[String]) -> ExitCode {
    let (min, rest) = match min_frames(args) {
        Ok(parsed) => parsed,
        Err(why) => return usage(&why),
    };
    let [path] = rest else {
        return usage("--comparable wants one PATH");
    };
    match load_comparable(path, min) {
        Ok(_) => ExitCode::SUCCESS,
        Err(why) => {
            println!("drops: {path}: {why}");
            ExitCode::FAILURE
        }
    }
}

fn compare(args: &[String]) -> ExitCode {
    let (min, args) = match min_frames(args) {
        Ok(parsed) => parsed,
        Err(why) => return usage(&why),
    };
    if args.is_empty() {
        return usage("--compare wants LABEL=PATH arguments");
    }
    let mut named = Vec::with_capacity(args.len());
    for arg in args {
        match arg.split_once('=') {
            Some((l, p)) if !l.is_empty() && !l.starts_with("--") && !p.is_empty() => {
                named.push((l, p));
            }
            _ => return usage(&format!("--compare wants LABEL=PATH, not {arg:?}")),
        }
    }
    let mut runs = Vec::with_capacity(named.len());
    for &(label, path) in &named {
        match load_comparable(path, min) {
            Ok(report) => {
                println!("run {}: {label} = {path}", runs.len() + 1);
                runs.push(Run {
                    label: label.to_owned(),
                    report,
                    vrapi: std::fs::read_to_string(sibling_log(path))
                        .ok()
                        .map(|text| summarize(&text)),
                });
            }
            Err(why) => println!("drops: left out {label} = {path}: {why}"),
        }
    }
    if runs.is_empty() {
        println!("drops: nothing to compare");
        return ExitCode::FAILURE;
    }
    print!("{}", compare_text(&runs));
    if runs.len() == named.len() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn usage(why: &str) -> ExitCode {
    println!("drops: {why}\n{USAGE}");
    ExitCode::from(2)
}
