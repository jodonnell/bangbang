//! The self-play soak (docs/plan.md *Measuring*): a launch flag asks the game to play a scripted
//! schedule for a set time, with the frame stream on, then write an end line and quit
//! (`make quest-soak`, `tools/quest_soak.sh`).
//!
//! The flag is a JSON file the soak tool pushes into the app's files before launching it
//! (`user://soak.json`), or `-- --soak=SECONDS[,SCHEDULE]` on the command line (the desktop):
//! `{"seconds": 60}`, with an optional `"schedule"` naming what plays ([`Schedule`]; the default
//! when it names none). The tools only push seconds (and a schedule when asked), and only wait for
//! the stream's end line, so a new schedule (the bot's playthrough of the level, M3a) is a new
//! [`Schedule`] here and nothing in the tools.
//!
//! The soak's time is display time ([`SoakClock`]): each frame adds the refreshes its display step
//! covered, one period when there is no display time (the desktop, the headless tests), so a soak
//! is deterministic headless and lasts its real length on the headset, held frames included.

use crate::json::Json;

/// The longest soak a flag may ask for (s): a day.
pub const MAX_SECONDS: u32 = 86_400;

/// What a soak plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Schedule {
    /// The player rig's built-in sway (`PlayerRig.script_demo()`): head and hands move, nothing
    /// else does. The only schedule until the game has a world to play.
    #[default]
    Demo,
}

impl Schedule {
    /// Every schedule, by name.
    pub const ALL: [Schedule; 1] = [Schedule::Demo];

    /// The schedule's name, in the flag and the stream.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Schedule::Demo => "demo",
        }
    }

    /// The schedule called `name`, if any.
    #[must_use]
    pub fn named(name: &str) -> Option<Schedule> {
        Schedule::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// A soak to run: its schedule and length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoakRequest {
    pub schedule: Schedule,
    pub seconds: u32,
}

impl SoakRequest {
    /// Reads the flag file's text: `{"seconds": N}` (a whole number, 1 to [`MAX_SECONDS`]) with an
    /// optional `"schedule": NAME`.
    ///
    /// # Errors
    /// Why the flag cannot be played.
    pub fn from_flag(text: &str) -> Result<SoakRequest, String> {
        let flag = Json::parse(text).map_err(|e| format!("the soak flag is not JSON: {e}"))?;
        if !matches!(flag, Json::Obj(_)) {
            return Err("the soak flag is not a JSON object".into());
        }
        let seconds = flag
            .get("seconds")
            .and_then(Json::as_i64)
            .ok_or("the soak flag has no whole number of \"seconds\"")?;
        let schedule = match flag.get("schedule") {
            None => Schedule::default(),
            Some(name) => {
                let name = name
                    .as_str()
                    .ok_or("the soak flag's \"schedule\" is not a string")?;
                Schedule::named(name).ok_or_else(|| unknown_schedule(name))?
            }
        };
        Self::checked(schedule, seconds)
    }

    /// Reads a command-line value, `SECONDS` or `SECONDS,SCHEDULE`.
    ///
    /// # Errors
    /// Why it cannot be played.
    pub fn from_arg(arg: &str) -> Result<SoakRequest, String> {
        let (seconds, schedule) = match arg.split_once(',') {
            Some((seconds, name)) => (
                seconds,
                Schedule::named(name).ok_or_else(|| unknown_schedule(name))?,
            ),
            None => (arg, Schedule::default()),
        };
        let seconds = seconds
            .parse::<i64>()
            .map_err(|_| format!("--soak wants whole seconds, not {seconds:?}"))?;
        Self::checked(schedule, seconds)
    }

    fn checked(schedule: Schedule, seconds: i64) -> Result<SoakRequest, String> {
        match u32::try_from(seconds) {
            Ok(seconds) if (1..=MAX_SECONDS).contains(&seconds) => {
                Ok(SoakRequest { schedule, seconds })
            }
            _ => Err(format!(
                "a soak lasts 1 to {MAX_SECONDS} seconds, not {seconds}"
            )),
        }
    }
}

fn unknown_schedule(name: &str) -> String {
    let known: Vec<&str> = Schedule::ALL.iter().map(|s| s.name()).collect();
    format!("no soak schedule {name:?} (known: {})", known.join(", "))
}

/// A soak's clock, in display time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoakClock {
    /// Display time the soak has covered (µs).
    pub elapsed_us: u64,
    limit_us: u64,
}

impl SoakClock {
    #[must_use]
    pub fn new(seconds: u32) -> SoakClock {
        SoakClock {
            elapsed_us: 0,
            limit_us: u64::from(seconds) * 1_000_000,
        }
    }

    /// Counts a frame whose display moved on `step` refreshes of `period_us` (one period for
    /// `None`: no display time). Returns whether the soak's time is up.
    pub fn advance(&mut self, period_us: u32, step: Option<u64>) -> bool {
        let covered = u64::from(period_us).saturating_mul(step.unwrap_or(1));
        self.elapsed_us = self.elapsed_us.saturating_add(covered);
        self.done()
    }

    /// Whether the soak's time is up.
    #[must_use]
    pub fn done(&self) -> bool {
        self.elapsed_us >= self.limit_us
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_flag_file() {
        assert_eq!(
            SoakRequest::from_flag(r#"{"seconds": 60}"#),
            Ok(SoakRequest {
                schedule: Schedule::Demo,
                seconds: 60
            })
        );
        assert_eq!(
            SoakRequest::from_flag("{\"seconds\":5,\"schedule\":\"demo\"}\n"),
            Ok(SoakRequest {
                schedule: Schedule::Demo,
                seconds: 5
            })
        );
    }

    #[test]
    fn refuses_a_bad_flag() {
        for bad in [
            "",
            "60",
            "{}",
            r#"{"seconds": "60"}"#,
            r#"{"seconds": 1.5}"#,
            r#"{"seconds": 0}"#,
            r#"{"seconds": -3}"#,
            r#"{"seconds": 86401}"#,
            r#"{"seconds": 60, "schedule": "bot"}"#,
            r#"{"seconds": 60, "schedule": 1}"#,
        ] {
            assert!(SoakRequest::from_flag(bad).is_err(), "accepted {bad:?}");
        }
        let unknown = SoakRequest::from_flag(r#"{"seconds": 60, "schedule": "bot"}"#);
        assert_eq!(
            unknown,
            Err("no soak schedule \"bot\" (known: demo)".to_owned())
        );
    }

    #[test]
    fn reads_the_command_line() {
        assert_eq!(
            SoakRequest::from_arg("30"),
            Ok(SoakRequest {
                schedule: Schedule::Demo,
                seconds: 30
            })
        );
        assert_eq!(SoakRequest::from_arg("2,demo").map(|r| r.seconds), Ok(2));
        for bad in ["", "x", "0", "3,bot", "1.5", "-1"] {
            assert!(SoakRequest::from_arg(bad).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn names_round_trip() {
        for schedule in Schedule::ALL {
            assert_eq!(Schedule::named(schedule.name()), Some(schedule));
        }
    }

    #[test]
    fn the_clock_counts_display_time() {
        let mut clock = SoakClock::new(1);
        // 119 frames on time at 120 Hz: 991_627 µs.
        for _ in 0..119 {
            assert!(!clock.advance(8_333, Some(1)));
        }
        assert_eq!(clock.elapsed_us, 991_627);
        // A late frame counts both refreshes; a stalled one none.
        assert!(!clock.advance(8_333, Some(0)));
        assert!(clock.advance(8_333, Some(2)), "past a second");
        assert_eq!(clock.elapsed_us, 1_008_293);
    }

    #[test]
    fn without_display_time_a_frame_is_one_period() {
        let mut clock = SoakClock::new(1);
        let frames = (1..).find(|_| clock.advance(8_333, None)).unwrap();
        assert_eq!(frames, 121, "1 s at 8333 µs a frame");
        assert!(clock.done());
    }
}
