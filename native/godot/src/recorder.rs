//! The frame stream's recorder: what `GameRoot` does each frame while the stream runs. It builds
//! the frame's row (`game_core::frame_stream::FrameRow`) from plain integers, with the previous
//! frame's stage times, and pushes it to the writer (`frame_stream.rs`). Per frame it allocates
//! nothing, waits on no lock and touches no file; the cost of a row (its timer reads, two of
//! Godot's render timers and the push) is measured and kept ([`Recorder::stats`]).
//!
//! The stages (`game_core::frame_stream::Stages`): `GameRoot` runs first in each frame's
//! processing (its process priority is the lowest), so the frame's start and the end of its tick
//! bracket the game's tick (`gt`); the end of the tick to `RenderingServer.frame_pre_draw` is the
//! rest of the processing (`pr`); `frame_pre_draw` to `frame_post_draw` is the main thread's draw
//! (`dr`). Godot's measured render times of the main viewport (`rc`, `rg`) are read as they stand.

use std::path::Path;
use std::time::{Duration, Instant};

use game_core::frame_stream::{FrameRow, Item, SetupValues, StageTimer, StreamInfo};
use godot::classes::RenderingServer;
use godot::prelude::*;
use godot::signal::ConnectHandle;

use crate::frame_stream::FrameStream;

/// What a frame's tick did, as the recorder needs it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FrameTick {
    /// Godot's frame number.
    pub(crate) frame: u64,
    /// The display period (µs).
    pub(crate) period_us: u32,
    pub(crate) tick_us: u32,
    pub(crate) focus: game_core::frame_stream::Focus,
    /// The predicted display time (ns, 0 for none).
    pub(crate) display_ns: i64,
    /// The display's refreshes since the last frame's display time (None: no step).
    pub(crate) step: Option<u64>,
    /// The level's phase after the tick (`frame_stream::phase_code`; None without a world).
    pub(crate) phase: Option<u8>,
}

/// A running stream and the timings it needs from frame to frame. Not `Debug`: godot-rust's
/// `ConnectHandle` is not.
pub(crate) struct Recorder {
    stream: FrameStream,
    /// When the stream started: rows' `rd` count from it.
    started: Instant,
    viewport: Rid,
    /// The rendering server's draw signals, connected while the stream runs.
    pub(crate) connections: Vec<ConnectHandle>,
    /// The frames' stage times, handed over a frame late (`game_core::frame_stream::StageTimer`).
    timer: StageTimer,
    first_display_ns: Option<i64>,
    setup: SetupValues,
    rows: u64,
    cost_ns: u64,
    cost_max_ns: u64,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recorder")
            .field("stream", &self.stream)
            .field("rows", &self.rows)
            .finish_non_exhaustive()
    }
}

/// The stream's own cost so far.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RecorderStats {
    pub(crate) rows: u64,
    pub(crate) dropped: u64,
    pub(crate) cost_mean_ns: u64,
    pub(crate) cost_max_ns: u64,
}

impl Recorder {
    /// Opens a stream in `dir` (see `FrameStream::start`), writes its setup line and has Godot
    /// measure `viewport`'s render times.
    pub(crate) fn start(
        dir: &Path,
        info: StreamInfo,
        viewport: Rid,
        setup: SetupValues,
    ) -> Result<Recorder, String> {
        let mut stream = FrameStream::start(dir, info)?;
        stream.push(Item::Setup(setup));
        RenderingServer::singleton().viewport_set_measure_render_time(viewport, true);
        Ok(Recorder {
            stream,
            started: Instant::now(),
            viewport,
            connections: Vec::new(),
            timer: StageTimer::default(),
            first_display_ns: None,
            setup,
            rows: 0,
            cost_ns: 0,
            cost_max_ns: 0,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        self.stream.path()
    }

    /// The setup values the last setup line carries.
    pub(crate) fn setup(&self) -> SetupValues {
        self.setup
    }

    /// Writes a new setup line (a value changed).
    pub(crate) fn push_setup(&mut self, setup: SetupValues) {
        self.setup = setup;
        self.stream.push(Item::Setup(setup));
    }

    /// Queues a rare line (the soak's).
    pub(crate) fn push(&mut self, item: Item) {
        self.stream.push(item);
    }

    pub(crate) fn on_pre_draw(&mut self) {
        let now = self.ns(Instant::now());
        self.timer.pre_draw(now);
    }

    pub(crate) fn on_post_draw(&mut self) {
        let now = self.ns(Instant::now());
        self.timer.post_draw(now);
    }

    /// `at` in ns since the stream started.
    fn ns(&self, at: Instant) -> u64 {
        u64::try_from(at.saturating_duration_since(self.started).as_nanos()).unwrap_or(u64::MAX)
    }

    /// Builds and queues this frame's row: `tick` is what it ran, between `started` and
    /// `tick_end`. Returns the row.
    pub(crate) fn record(
        &mut self,
        tick: &FrameTick,
        started: Instant,
        tick_end: Instant,
    ) -> FrameRow {
        let cost_from = Instant::now();
        let (render_cpu, render_gpu) = self.render_times();
        let stages = self
            .timer
            .frame(self.ns(started), self.ns(tick_end), render_cpu, render_gpu);
        if tick.display_ns > 0 {
            self.first_display_ns.get_or_insert(tick.display_ns);
        }
        let display_us = self
            .first_display_ns
            .filter(|_| tick.display_ns > 0)
            .map(|first| (tick.display_ns - first) / 1_000);
        let row = FrameRow {
            frame: tick.frame,
            read_us: micros(started.saturating_duration_since(self.started)),
            display_us,
            step: tick.step,
            tick_us: tick.tick_us,
            focus: tick.focus,
            phase: tick.phase,
            stages,
        };
        self.stream.push(Item::Row(row));
        let cost = u64::try_from(cost_from.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.rows += 1;
        self.cost_ns = self.cost_ns.saturating_add(cost);
        self.cost_max_ns = self.cost_max_ns.max(cost);
        row
    }

    /// Godot's measured render CPU (frame setup and the viewport) and GPU times now (µs).
    fn render_times(&self) -> (u32, u32) {
        let server = RenderingServer::singleton();
        let ms_to_us = |ms: f64| {
            // A render time in ms, a few thousand µs at most.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let us = (ms * 1_000.0).clamp(0.0, f64::from(u32::MAX)) as u32;
            us
        };
        (
            ms_to_us(
                server.viewport_get_measured_render_time_cpu(self.viewport)
                    + server.get_frame_setup_time_cpu(),
            ),
            ms_to_us(server.viewport_get_measured_render_time_gpu(self.viewport)),
        )
    }

    pub(crate) fn stats(&self) -> RecorderStats {
        RecorderStats {
            rows: self.rows,
            dropped: self.stream.dropped(),
            cost_mean_ns: self.cost_ns.checked_div(self.rows).unwrap_or(0),
            cost_max_ns: self.cost_max_ns,
        }
    }

    /// Stops the stream: disconnects the draw signals, waits for the writer to finish the file and
    /// returns its first write error, if any. Blocks: for the end of a run.
    pub(crate) fn stop(mut self) -> Option<String> {
        for connection in self.connections.drain(..) {
            if connection.is_connected() {
                connection.disconnect();
            }
        }
        RenderingServer::singleton().viewport_set_measure_render_time(self.viewport, false);
        self.stream.stop()
    }
}

fn micros(d: Duration) -> u64 {
    u64::try_from(d.as_micros()).unwrap_or(u64::MAX)
}
