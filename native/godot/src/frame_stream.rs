//! The frame stream's writer (`game_core::frame_stream`): a Rust thread that takes the main
//! thread's queued lines every [`DRAIN_EVERY`] and appends them to the stream's file as JSON Lines.
//! No Godot calls here, so the thread never touches the engine.
//!
//! The main thread opens the file when the stream starts (at load, not in play) and from then on
//! only pushes plain-integer items into a queue made at the start ([`FrameStream::push`]: no
//! allocation, no lock wait, no file I/O). Stopping (or dropping) the stream hands over what is
//! left, then waits for the thread to write it and close the file.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use game_core::frame_stream::{
    streams_to_delete, write_item, Item, RowQueue, RowSender, StreamInfo,
};

/// How often the writer takes the queue.
const DRAIN_EVERY: Duration = Duration::from_millis(50);
/// Items the queue holds (8.5 s at 120 Hz: the writer would have to stall that long to lose any),
/// and the main thread's own buffer for when the writer holds the lock.
const QUEUE_ITEMS: usize = 1024;
const PENDING_ITEMS: usize = 256;
/// Streams kept in the folder, this one included (a stream is about 40 MB an hour): the writer
/// deletes older ones when it starts.
pub(crate) const KEEP_STREAMS: usize = 10;
/// How long stopping waits to hand the last items to a writer that stopped taking them.
const STOP_WAIT: Duration = Duration::from_secs(2);

/// A running stream.
#[derive(Debug)]
pub(crate) struct FrameStream {
    path: PathBuf,
    sender: RowSender<Item>,
    stop: Arc<AtomicBool>,
    /// The first write error the writer met, if any.
    error: Arc<Mutex<Option<String>>>,
    worker: Option<JoinHandle<()>>,
}

impl FrameStream {
    /// Creates `dir` if needed and a new stream file in it, `stream_<launch>.jsonl` (with `_2`,
    /// `_3`, ... when that name is taken), and starts the writer.
    ///
    /// # Errors
    /// Why the file or the thread could not be made.
    pub(crate) fn start(dir: &Path, info: StreamInfo) -> Result<FrameStream, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
        let (path, file) = (1..100)
            .map(|n| {
                let name = if n == 1 {
                    format!("stream_{}.jsonl", info.launch_unix)
                } else {
                    format!("stream_{}_{n}.jsonl", info.launch_unix)
                };
                dir.join(name)
            })
            .find_map(|path| {
                File::create_new(&path)
                    .ok()
                    .map(|file| (path.clone(), file))
            })
            .ok_or_else(|| format!("cannot create a stream file in {}", dir.display()))?;
        let (queue, sender) = RowQueue::new(QUEUE_ITEMS, PENDING_ITEMS);
        let stop = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));
        let worker = {
            let stop = Arc::clone(&stop);
            let error = Arc::clone(&error);
            let dir = dir.to_path_buf();
            let own = path.file_name().map(|n| n.to_string_lossy().into_owned());
            std::thread::Builder::new()
                .name("frame-stream".into())
                .spawn(move || {
                    delete_old_streams(&dir, own.as_deref());
                    write_lines(&queue, &stop, &error, &info, file);
                })
                .map_err(|e| format!("cannot start the stream's writer: {e}"))?
        };
        Ok(FrameStream {
            path,
            sender,
            stop,
            error,
            worker: Some(worker),
        })
    }

    /// Queues one line. Never allocates or waits; an item that finds both buffers full is dropped
    /// and counted ([`FrameStream::dropped`]).
    pub(crate) fn push(&mut self, item: Item) -> bool {
        self.sender.push(item)
    }

    /// Items dropped so far.
    pub(crate) fn dropped(&self) -> u64 {
        self.sender.dropped()
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Hands over what is queued, waits for the writer to write it and close the file, and
    /// returns its first write error, if any. Blocks: for the end of a run, not for play.
    pub(crate) fn stop(mut self) -> Option<String> {
        self.finish()
    }

    fn finish(&mut self) -> Option<String> {
        let worker = self.worker.take()?;
        // The writer holds the lock only for a swap and empties the queue every DRAIN_EVERY, so
        // this hands everything over soon; a writer that died would never take it, so the wait is
        // bounded.
        let deadline = std::time::Instant::now() + STOP_WAIT;
        while self.sender.waiting() > 0
            && !worker.is_finished()
            && std::time::Instant::now() < deadline
        {
            self.sender.flush();
            if self.sender.waiting() > 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        let lost = self.sender.waiting();
        self.stop.store(true, Ordering::Release);
        worker.thread().unpark();
        if worker.join().is_err() {
            return Some("the stream's writer panicked".into());
        }
        let error = self.error.lock().ok().and_then(|mut e| e.take());
        error.or_else(|| (lost > 0).then(|| format!("{lost} lines never reached the writer")))
    }
}

impl Drop for FrameStream {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

/// Deletes the oldest streams in `dir` so [`KEEP_STREAMS`] remain with `own` (never deleted).
/// Best effort: a folder or file it cannot read or delete is left.
fn delete_old_streams(dir: &Path, own: Option<&str>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let names: Vec<String> = entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| Some(name.as_str()) != own)
        .collect();
    for name in streams_to_delete(&names, KEEP_STREAMS) {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

/// The writer: every [`DRAIN_EVERY`] (or when woken to stop) it takes the queue and appends its
/// lines; after the stop flag, one last take, then the file is flushed and closed.
fn write_lines(
    queue: &RowQueue<Item>,
    stop: &AtomicBool,
    error: &Mutex<Option<String>>,
    info: &StreamInfo,
    file: File,
) {
    let mut out = BufWriter::new(file);
    let mut items = Vec::with_capacity(QUEUE_ITEMS);
    let mut text = String::with_capacity(256 * QUEUE_ITEMS);
    let mut failed = false;
    loop {
        let stopping = stop.load(Ordering::Acquire);
        queue.take(&mut items);
        if !failed && !items.is_empty() {
            text.clear();
            for item in &items {
                write_item(info, item, &mut text);
            }
            if let Err(e) = out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
                failed = true;
                if let Ok(mut slot) = error.lock() {
                    *slot = Some(format!("cannot write the stream: {e}"));
                }
            }
        }
        items.clear();
        if stopping {
            break;
        }
        std::thread::park_timeout(DRAIN_EVERY);
    }
    if let Err(e) = out.flush() {
        if let Ok(mut slot) = error.lock() {
            slot.get_or_insert(format!("cannot write the stream: {e}"));
        }
    }
}
