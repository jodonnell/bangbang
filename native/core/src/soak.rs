//! The self-play soak (docs/plan.md *Measuring*): a launch flag asks the game to play a scripted
//! schedule for a set time, with the frame stream on, then write an end line and quit
//! (`make quest-soak`, `tools/quest_soak.sh`).
//!
//! The flag is a JSON file the soak tool pushes into the app's files before launching it
//! (`user://soak.json`), or `-- --soak=SECONDS[,SCHEDULE][,KEY=VALUE...]` on the command line
//! (the desktop): `{"seconds": 60}`, with an optional `"schedule"` naming what plays
//! ([`Schedule`]; the bot's playthrough when it names none) and optional display switches for that
//! launch only ([`DisplayOverride`]: `"msaa"`, `"render_scale"`, `"foveation"`,
//! `"foveation_dynamic"`; the same keys on the command line, the flag `0` or `1`). The tools only
//! push these and wait for the stream's end line, so a new schedule is a new [`Schedule`] here and
//! nothing in the tools.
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
    /// The player rig's built-in sway (`PlayerRig.script_demo()`): head and hands move, the
    /// world waits at its start.
    Demo,
    /// The scripted bot (`game_core::bot`) plays the arena through, again and again: it restarts
    /// in place by grabbing the start object after each win (or death), and the camera follows its
    /// eyes. Every phase of the level, the worst wave included, comes round about every 12 s.
    #[default]
    Bot,
    /// The stress level held at the content caps for the whole soak (`game_core::stress`): about
    /// ten enemies, 300 bullets and three bursts at once, props flying. The renderer A/B's.
    Stress,
}

impl Schedule {
    /// Every schedule, by name.
    pub const ALL: [Schedule; 3] = [Schedule::Demo, Schedule::Bot, Schedule::Stress];

    /// The schedule's name, in the flag and the stream.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Schedule::Demo => "demo",
            Schedule::Bot => "bot",
            Schedule::Stress => "stress",
        }
    }

    /// The schedule called `name`, if any.
    #[must_use]
    pub fn named(name: &str) -> Option<Schedule> {
        Schedule::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// The display switches a soak may set for its launch only (pfp's `MSAA`, `RES` and foveation
/// switches): each `None` leaves the project's setting. The app applies them as the soak starts and
/// writes a new setup line with what the display then reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DisplayOverride {
    /// MSAA samples of the 3D view: 0 (off), 2 or 4.
    pub msaa: Option<u8>,
    /// The render target's scale in thousandths (OpenXR's size multiplier on the headset, the
    /// viewport's 3D scale on the desktop): 500 to 2000.
    pub render_scale_permille: Option<u16>,
    /// Fixed foveation level, 0 (off) to 3 (high).
    pub foveation: Option<u8>,
    /// Whether the runtime may lower the foveation with the load.
    pub foveation_dynamic: Option<bool>,
}

/// The display switches' keys, in the flag, on the command line and in the stream's soak line.
pub const DISPLAY_KEYS: [&str; 4] = ["msaa", "render_scale", "foveation", "foveation_dynamic"];

impl DisplayOverride {
    /// Whether it sets nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == DisplayOverride::default()
    }

    /// Sets the switch `key` from `value` (a number, or for `foveation_dynamic` a flag).
    fn set(&mut self, key: &str, value: f64) -> Result<(), String> {
        let whole = |range: std::ops::RangeInclusive<u8>| -> Result<u8, String> {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Checked whole.
            let n = value as u8;
            if value.fract() == 0.0 && (0.0..=255.0).contains(&value) && range.contains(&n) {
                Ok(n)
            } else {
                Err(format!(
                    "the soak's {key:?} must be a whole number from {} to {}, not {value}",
                    range.start(),
                    range.end()
                ))
            }
        };
        match key {
            "msaa" => {
                let n = whole(0..=4)?;
                if n == 1 || n == 3 {
                    return Err(format!("the soak's \"msaa\" must be 0, 2 or 4, not {n}"));
                }
                self.msaa = Some(n);
            }
            "render_scale" => {
                if !(0.5..=2.0).contains(&value) {
                    return Err(format!(
                        "the soak's \"render_scale\" must be from 0.5 to 2, not {value}"
                    ));
                }
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 500 to 2000.
                let permille = (value * 1_000.0).round() as u16;
                self.render_scale_permille = Some(permille);
            }
            "foveation" => self.foveation = Some(whole(0..=3)?),
            "foveation_dynamic" => self.foveation_dynamic = Some(whole(0..=1)? == 1),
            _ => return Err(format!("no soak display switch {key:?}")),
        }
        Ok(())
    }

    /// The render scale as a factor.
    #[must_use]
    pub fn render_scale(&self) -> Option<f32> {
        self.render_scale_permille.map(|p| f32::from(p) / 1_000.0)
    }
}

/// A soak to run: its schedule, length and display switches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoakRequest {
    pub schedule: Schedule,
    pub seconds: u32,
    pub display: DisplayOverride,
}

impl SoakRequest {
    /// Reads the flag file's text: `{"seconds": N}` (a whole number, 1 to [`MAX_SECONDS`]) with an
    /// optional `"schedule": NAME` and the optional display switches ([`DISPLAY_KEYS`];
    /// `"foveation_dynamic"` true or false).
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
        let mut display = DisplayOverride::default();
        for key in DISPLAY_KEYS {
            let Some(value) = flag.get(key) else {
                continue;
            };
            let number = match (key, value) {
                ("foveation_dynamic", Json::Bool(b)) => Some(f64::from(u8::from(*b))),
                ("foveation_dynamic", _) => None,
                (_, v) => v.as_f64(),
            };
            let number = number.ok_or_else(|| {
                format!(
                    "the soak flag's {key:?} is not a {}",
                    if key == "foveation_dynamic" {
                        "true or false"
                    } else {
                        "number"
                    }
                )
            })?;
            display.set(key, number)?;
        }
        Self::checked(schedule, seconds, display)
    }

    /// Reads a command-line value, `SECONDS[,SCHEDULE][,KEY=VALUE...]` (the display switches,
    /// `foveation_dynamic=0` or `1`).
    ///
    /// # Errors
    /// Why it cannot be played.
    pub fn from_arg(arg: &str) -> Result<SoakRequest, String> {
        let mut parts = arg.split(',');
        let seconds = parts.next().unwrap_or_default();
        let mut schedule = None;
        let mut display = DisplayOverride::default();
        for part in parts {
            match part.split_once('=') {
                Some((key, value)) => {
                    let number = value
                        .parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite())
                        .ok_or_else(|| format!("--soak's {key} wants a number, not {value:?}"))?;
                    display.set(key, number)?;
                }
                None if schedule.is_none() => {
                    schedule = Some(Schedule::named(part).ok_or_else(|| unknown_schedule(part))?);
                }
                None => return Err(format!("--soak names a second schedule, {part:?}")),
            }
        }
        let seconds = seconds
            .parse::<i64>()
            .map_err(|_| format!("--soak wants whole seconds, not {seconds:?}"))?;
        Self::checked(schedule.unwrap_or_default(), seconds, display)
    }

    fn checked(
        schedule: Schedule,
        seconds: i64,
        display: DisplayOverride,
    ) -> Result<SoakRequest, String> {
        match u32::try_from(seconds) {
            Ok(seconds) if (1..=MAX_SECONDS).contains(&seconds) => Ok(SoakRequest {
                schedule,
                seconds,
                display,
            }),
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

    fn request(schedule: Schedule, seconds: u32) -> SoakRequest {
        SoakRequest {
            schedule,
            seconds,
            display: DisplayOverride::default(),
        }
    }

    #[test]
    fn reads_the_flag_file() {
        assert_eq!(
            SoakRequest::from_flag(r#"{"seconds": 60}"#),
            Ok(request(Schedule::Bot, 60)),
            "the bot by default"
        );
        assert_eq!(
            SoakRequest::from_flag("{\"seconds\":5,\"schedule\":\"demo\"}\n"),
            Ok(request(Schedule::Demo, 5))
        );
        assert_eq!(
            SoakRequest::from_flag(r#"{"seconds": 9, "schedule": "stress"}"#),
            Ok(request(Schedule::Stress, 9))
        );
    }

    #[test]
    fn reads_the_display_switches() {
        let got = SoakRequest::from_flag(
            r#"{"seconds": 60, "schedule": "stress", "msaa": 4, "render_scale": 1.2, "foveation": 2, "foveation_dynamic": false}"#,
        )
        .unwrap();
        assert_eq!(
            got.display,
            DisplayOverride {
                msaa: Some(4),
                render_scale_permille: Some(1_200),
                foveation: Some(2),
                foveation_dynamic: Some(false),
            }
        );
        assert_eq!(got.display.render_scale(), Some(1.2));
        let arg = SoakRequest::from_arg(
            "30,stress,msaa=0,render_scale=1,foveation=3,foveation_dynamic=1",
        )
        .unwrap();
        assert_eq!(arg.schedule, Schedule::Stress);
        assert_eq!(
            arg.display,
            DisplayOverride {
                msaa: Some(0),
                render_scale_permille: Some(1_000),
                foveation: Some(3),
                foveation_dynamic: Some(true),
            }
        );
        // The switches without a schedule: the default schedule.
        let arg = SoakRequest::from_arg("30,foveation=0").unwrap();
        assert_eq!(
            (arg.schedule, arg.display.foveation),
            (Schedule::Bot, Some(0))
        );
        assert!(SoakRequest::from_arg("30").unwrap().display.is_empty());
        for bad in [
            r#"{"seconds": 60, "msaa": 3}"#,
            r#"{"seconds": 60, "msaa": 8}"#,
            r#"{"seconds": 60, "msaa": 2.5}"#,
            r#"{"seconds": 60, "msaa": "2"}"#,
            r#"{"seconds": 60, "render_scale": 0.4}"#,
            r#"{"seconds": 60, "render_scale": 2.1}"#,
            r#"{"seconds": 60, "foveation": 4}"#,
            r#"{"seconds": 60, "foveation": -1}"#,
            r#"{"seconds": 60, "foveation_dynamic": 1}"#,
        ] {
            assert!(SoakRequest::from_flag(bad).is_err(), "accepted {bad:?}");
        }
        for bad in [
            "30,msaa=1",
            "30,msaa=x",
            "30,render_scale=nan",
            "30,fov=2",
            "30,foveation_dynamic=2",
            "30,stress,demo",
            "30,=2",
        ] {
            assert!(SoakRequest::from_arg(bad).is_err(), "accepted {bad:?}");
        }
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
            r#"{"seconds": 60, "schedule": "bots"}"#,
            r#"{"seconds": 60, "schedule": 1}"#,
        ] {
            assert!(SoakRequest::from_flag(bad).is_err(), "accepted {bad:?}");
        }
        let unknown = SoakRequest::from_flag(r#"{"seconds": 60, "schedule": "bots"}"#);
        assert_eq!(
            unknown,
            Err("no soak schedule \"bots\" (known: demo, bot, stress)".to_owned())
        );
    }

    #[test]
    fn reads_the_command_line() {
        assert_eq!(SoakRequest::from_arg("30"), Ok(request(Schedule::Bot, 30)));
        assert_eq!(
            SoakRequest::from_arg("2,demo"),
            Ok(request(Schedule::Demo, 2))
        );
        assert_eq!(
            SoakRequest::from_arg("2,bot"),
            Ok(request(Schedule::Bot, 2))
        );
        assert_eq!(
            SoakRequest::from_arg("2,stress"),
            Ok(request(Schedule::Stress, 2))
        );
        for bad in ["", "x", "0", "3,bots", "1.5", "-1"] {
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
