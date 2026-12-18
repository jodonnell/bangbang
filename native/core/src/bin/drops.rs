//! `make drops`: the drops report over a frame stream (`game_core::drops`).
//!
//! Usage: `drops PATH [--max-late=N] [--max-stalled=N] [--min-frames=N]`. Prints the report. With
//! any of the limits it also gates the stream (`game_core::drops::gate`): exit status 1 when more
//! than N frames after the startup grace were late (or stalled), or fewer than `--min-frames`
//! (default `DEFAULT_MIN_FRAMES`) were timed. Exit status 1 too when the file cannot be read or
//! holds no frame rows, and 2 for bad arguments.

use std::process::ExitCode;

use game_core::drops::{analyze, gate, report_text, Limits};

const USAGE: &str = "usage: drops PATH [--max-late=N] [--max-stalled=N] [--min-frames=N]";

fn main() -> ExitCode {
    let mut path: Option<String> = None;
    let mut limits = Limits::default();
    let mut gated = false;
    for arg in std::env::args().skip(1) {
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
            None if arg.starts_with("--") || path.is_some() => {
                return usage(&format!("unexpected argument {arg:?}"));
            }
            None => path = Some(arg),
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

fn usage(why: &str) -> ExitCode {
    println!("drops: {why}\n{USAGE}");
    ExitCode::from(2)
}
