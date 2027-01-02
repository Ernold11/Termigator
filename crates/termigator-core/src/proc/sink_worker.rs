//! The tap processing of one session, off the GUI thread (Phase 3, P3-1…P3-8).
//!
//! One [`SinkWorker`] owns a [`SessionSink`] and does its work on its own thread
//! (`termigator-sink`), fed through a bounded channel. Every tap side effect — output
//! chunks, resize, log and recording control, close — is a message on that one channel
//! (P3-2), so a log started after a chunk never contains it and a stop takes effect
//! after the chunks sent before it. Events the sink finds (`Distro`, `Cwd`, `ShellPid`)
//! come back through the caller's callback, in order (P3-4); the app queues them into
//! its core, which drops batches of another sink generation.
//!
//! Invariants:
//!
//! - **No byte is lost.** A full channel blocks the sender (`send`, not `try_send`):
//!   log and asciicast bytes are never dropped, the worst case is the caller waiting
//!   for the disk — exactly the pre-worker behaviour (P3-6).
//! - **Inline fallback.** When the thread cannot start, the worker keeps the
//!   [`SessionSink`] and processes every message synchronously on the caller's thread —
//!   exactly today's behaviour, one API for both modes (P3-1), no panic, no lost
//!   output.
//! - **Close drains and joins** (P3-7): queued output is written, the recording's
//!   final flush done, the thread joined. After `close()` (or a `Drop` doing the same)
//!   every further call is a no-op.
//! - **The paths mirror** (P3-5): the worker keeps a `Mutex<SinkPaths>` updated after
//!   every message — also when a failed write ends a log or recording — so the
//!   getters never block on the worker thread.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::Instant;

use crate::proc::pty::{SessionSink, SinkEvent, Size};
use crate::text::session_log::Clock;

/// Channel capacity (P3-6): a chunk is at most the bridge's read buffer, so 256
/// messages hold seconds of output — beyond that the sender blocks instead of
/// dropping.
const CAPACITY: usize = 256;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One tap side effect, in queue order (P3-2). The two starting messages answer
/// through a one-shot channel: the GUI waits for the result, which the worker
/// sends after every message queued before it (P3-5).
enum Message {
    Output {
        data: Vec<u8>,
        at: Instant,
    },
    Entered,
    Resized(Size, Instant),
    StartLog {
        path: PathBuf,
        strip_ansi: bool,
        timestamps: bool,
        clock: Clock,
        reply: mpsc::Sender<io::Result<()>>,
    },
    StopLog,
    StartRecording {
        path: PathBuf,
        size: Size,
        title: String,
        env: Vec<(String, String)>,
        reply: mpsc::Sender<io::Result<()>>,
    },
    StopRecording,
    Close,
}

/// The mirror of the sink's running log and recording paths (P3-5).
#[derive(Default, Clone, Debug, PartialEq, Eq)]
struct SinkPaths {
    log: Option<PathBuf>,
    cast: Option<PathBuf>,
}

/// Re-reads the sink's running paths into the mirror: start, stop and a failed
/// write that ended a log or recording all show up here.
fn sync_paths(sink: &SessionSink, paths: &Mutex<SinkPaths>) {
    let mut paths = lock(paths);
    paths.log = sink.log_path().map(Path::to_owned);
    paths.cast = sink.recording_path().map(Path::to_owned);
}

/// The event callback (P3-4), as the worker stores it: owned by the thread in
/// the threaded mode, kept for the inline mode.
type Events = Option<Box<dyn Fn(Vec<SinkEvent>) + Send>>;

/// The two modes behind one API (P3-1), plus the closed state (P3-7).
#[allow(clippy::large_enum_variant)] // the inline mode owns the sink by design
enum Inner {
    /// The sink's thread: messages flow through the bounded channel.
    Threaded {
        tx: mpsc::SyncSender<Message>,
        thread: JoinHandle<()>,
    },
    /// The thread could not start: the sink is processed inline, synchronously,
    /// exactly today's behaviour.
    Inline(SessionSink),
    /// `close()` ran: every further call is a no-op.
    Closed,
}

/// The tap processing of one session, off the GUI thread.
pub struct SinkWorker {
    inner: Mutex<Inner>,
    /// The mirror of the running paths, shared with the worker thread (P3-5).
    paths: Arc<Mutex<SinkPaths>>,
    /// The event callback (P3-4). The thread owns it in the threaded mode; the
    /// inline mode keeps it here.
    on_events: Mutex<Events>,
}

impl SinkWorker {
    /// Takes over `sink` on its own thread (P3-1); `on_events` is called with every
    /// non-empty batch of found events, in order (P3-4). When the thread cannot
    /// start, the worker falls back to the inline mode — same files, same events,
    /// no panic, no lost output.
    pub fn spawn(sink: SessionSink, on_events: Box<dyn Fn(Vec<SinkEvent>) + Send>) -> Self {
        let paths = Arc::new(Mutex::new(SinkPaths::default()));
        let (tx, rx) = mpsc::sync_channel(CAPACITY);
        // The sink and the callback travel in a cell so a failed start can hand
        // them back: the spawn error consumes the closure, and they must not be
        // lost with it.
        let cell = Arc::new(Mutex::new(Some((sink, on_events))));
        let worker_cell = Arc::clone(&cell);
        let worker_paths = Arc::clone(&paths);
        let started = std::thread::Builder::new()
            .name("termigator-sink".to_owned())
            .spawn(move || {
                let Some((sink, on_events)) = lock(&worker_cell).take() else {
                    return;
                };
                run(sink, rx, worker_paths, on_events);
            });
        match started {
            Ok(thread) => Self {
                inner: Mutex::new(Inner::Threaded { tx, thread }),
                paths,
                // The thread owns the callback from here.
                on_events: Mutex::new(None),
            },
            Err(_) => match lock(&cell).take() {
                Some((sink, on_events)) => Self {
                    inner: Mutex::new(Inner::Inline(sink)),
                    paths,
                    on_events: Mutex::new(Some(on_events)),
                },
                // Unreachable: the thread takes the pair only after a successful
                // start. Without a sink there is nothing to process — closed.
                None => Self {
                    inner: Mutex::new(Inner::Closed),
                    paths,
                    on_events: Mutex::new(None),
                },
            },
        }
    }

    /// The inline fallback, as an explicit constructor (the test seam of P3-1's
    /// fallback): the sink is processed synchronously on the caller's thread.
    pub fn spawn_inline(sink: SessionSink, on_events: Box<dyn Fn(Vec<SinkEvent>) + Send>) -> Self {
        Self {
            inner: Mutex::new(Inner::Inline(sink)),
            paths: Arc::new(Mutex::new(SinkPaths::default())),
            on_events: Mutex::new(Some(on_events)),
        }
    }

    /// Queues one output chunk, stamped `at` at the tap (P3-3). A full channel
    /// blocks the sender (P3-6): no log or cast byte is ever dropped.
    pub fn output(&self, data: Vec<u8>, at: Instant) {
        let mut inner = lock(&self.inner);
        match &mut *inner {
            Inner::Threaded { tx, .. } => {
                // A send error means the worker thread is gone (a panic): there is
                // nowhere to put the chunk. `close()` no-ops instead of sending.
                let _ = tx.send(Message::Output { data, at });
            }
            Inner::Inline(sink) => {
                let events = sink.feed_at(&data, sink.mono_since(at));
                sync_paths(sink, &self.paths);
                drop(inner);
                if !events.is_empty()
                    && let Some(on_events) = lock(&self.on_events).as_ref()
                {
                    on_events(events);
                }
            }
            Inner::Closed => {}
        }
    }

    /// Queues that Enter was sent ([`SessionSink::entered`]).
    pub fn entered(&self) {
        match &mut *lock(&self.inner) {
            Inner::Threaded { tx, .. } => {
                let _ = tx.send(Message::Entered);
            }
            Inner::Inline(sink) => sink.entered(),
            Inner::Closed => {}
        }
    }

    /// Queues a terminal size change (P3-2).
    pub fn resized(&self, size: Size) {
        let mut inner = lock(&self.inner);
        match &mut *inner {
            Inner::Threaded { tx, .. } => {
                let _ = tx.send(Message::Resized(size, Instant::now()));
            }
            Inner::Inline(sink) => {
                let at = std::time::Instant::now();
                sink.resized_at(size, sink.mono_since(at));
                sync_paths(sink, &self.paths);
            }
            Inner::Closed => {}
        }
    }

    /// Starts (or restarts) the log. The GUI waits for the answer, which the
    /// worker sends after the chunks queued before it (P3-2/P3-5) — the UI keeps
    /// showing the error, as today.
    pub fn start_log(
        &self,
        path: &Path,
        strip_ansi: bool,
        timestamps: bool,
        clock: Clock,
    ) -> io::Result<()> {
        let mut inner = lock(&self.inner);
        match &mut *inner {
            Inner::Threaded { tx, .. } => {
                let (reply_tx, reply_rx) = mpsc::channel();
                let _ = tx.send(Message::StartLog {
                    path: path.to_owned(),
                    strip_ansi,
                    timestamps,
                    clock,
                    reply: reply_tx,
                });
                // The worker always answers; a gone worker (panic) answers nothing —
                // the caller sees the failure, never a silently lost log.
                reply_rx.recv().unwrap_or_else(|_| Err(worker_gone()))
            }
            Inner::Inline(sink) => {
                let started = sink.start_log(path, strip_ansi, timestamps, clock);
                sync_paths(sink, &self.paths);
                started
            }
            Inner::Closed => Err(worker_gone()),
        }
    }

    /// Stops the log; it takes effect after the chunks queued before it (P3-2).
    pub fn stop_log(&self) {
        let mut inner = lock(&self.inner);
        match &mut *inner {
            Inner::Threaded { tx, .. } => {
                // The getter answers "stopped" at once, not when the worker gets there.
                lock(&self.paths).log = None;
                let _ = tx.send(Message::StopLog);
            }
            Inner::Inline(sink) => {
                sink.stop_log();
                sync_paths(sink, &self.paths);
            }
            Inner::Closed => {}
        }
    }

    /// The running log's path, from the mirror (P3-5) — never blocks on the worker.
    pub fn log_path(&self) -> Option<PathBuf> {
        lock(&self.paths).log.clone()
    }

    /// Starts the asciicast recording; the GUI waits for the answer (P3-5).
    pub fn start_recording(
        &self,
        path: &Path,
        size: Size,
        title: &str,
        env: &[(String, String)],
    ) -> io::Result<()> {
        let mut inner = lock(&self.inner);
        match &mut *inner {
            Inner::Threaded { tx, .. } => {
                let (reply_tx, reply_rx) = mpsc::channel();
                let _ = tx.send(Message::StartRecording {
                    path: path.to_owned(),
                    size,
                    title: title.to_owned(),
                    env: env.to_vec(),
                    reply: reply_tx,
                });
                reply_rx.recv().unwrap_or_else(|_| Err(worker_gone()))
            }
            Inner::Inline(sink) => {
                let started = sink.start_recording(path, size, title, env);
                sync_paths(sink, &self.paths);
                started
            }
            Inner::Closed => Err(worker_gone()),
        }
    }

    /// Finishes the recording (P3-2: after the chunks queued before it).
    pub fn stop_recording(&self) {
        let mut inner = lock(&self.inner);
        match &mut *inner {
            Inner::Threaded { tx, .. } => {
                lock(&self.paths).cast = None;
                let _ = tx.send(Message::StopRecording);
            }
            Inner::Inline(sink) => {
                let _ = sink.stop_recording();
                sync_paths(sink, &self.paths);
            }
            Inner::Closed => {}
        }
    }

    /// The running recording's path, from the mirror (P3-5) — never blocks.
    pub fn recording_path(&self) -> Option<PathBuf> {
        lock(&self.paths).cast.clone()
    }

    /// Closes the sink (P3-7): every queued output is written, the recording's
    /// final flush done, the thread joined — the same total work the caller did
    /// before, once. Further calls are no-ops. `Drop` runs the same.
    /// Closes log and recording (session close, P3-7).
    pub fn close(&mut self) {
        let mut inner = lock(&self.inner);
        match std::mem::replace(&mut *inner, Inner::Closed) {
            Inner::Threaded { tx, thread } => {
                let _ = tx.send(Message::Close);
                drop(tx);
                // A join error is a worker panic: everything queued before it was
                // written, nothing can be recovered — reported, not masked.
                if thread.join().is_err() {
                    eprintln!("termigator: the sink worker thread ended unexpectedly");
                }
            }
            Inner::Inline(mut sink) => {
                sink.close();
                sync_paths(&sink, &self.paths);
            }
            Inner::Closed => {}
        }
    }
}

impl Drop for SinkWorker {
    fn drop(&mut self) {
        self.close();
    }
}

/// Why a sink call failed without a worker: the thread is gone or the sink is
/// closed. Never a silent success.
fn worker_gone() -> io::Error {
    io::Error::other("The session's log recorder is not available.")
}

/// The worker's loop (P3-1): one message at a time, in order (P3-2), the paths
/// mirror synced after every one (P3-5), events handed back in batches (P3-4).
fn run(
    mut sink: SessionSink,
    rx: mpsc::Receiver<Message>,
    paths: Arc<Mutex<SinkPaths>>,
    on_events: Box<dyn Fn(Vec<SinkEvent>) + Send>,
) {
    while let Ok(msg) = rx.recv() {
        match msg {
            Message::Output { data, at } => {
                let had = (sink.log_path().is_some(), sink.recording_path().is_some());
                let events = sink.feed_at(&data, sink.mono_since(at));
                // A failed write ends the log / recording: the getters must see it.
                if had != (sink.log_path().is_some(), sink.recording_path().is_some()) {
                    sync_paths(&sink, &paths);
                }
                if !events.is_empty() {
                    on_events(events);
                }
            }
            Message::Entered => sink.entered(),
            Message::Resized(size, at) => {
                sink.resized_at(size, sink.mono_since(at));
            }
            Message::StartLog {
                path,
                strip_ansi,
                timestamps,
                clock,
                reply,
            } => {
                let started = sink.start_log(&path, strip_ansi, timestamps, clock);
                sync_paths(&sink, &paths);
                let _ = reply.send(started);
            }
            Message::StopLog => {
                sink.stop_log();
                sync_paths(&sink, &paths);
            }
            Message::StartRecording {
                path,
                size,
                title,
                env,
                reply,
            } => {
                let started = sink.start_recording(&path, size, &title, &env);
                sync_paths(&sink, &paths);
                let _ = reply.send(started);
            }
            Message::StopRecording => {
                let _ = sink.stop_recording();
                sync_paths(&sink, &paths);
            }
            Message::Close => {
                sink.close();
                sync_paths(&sink, &paths);
                break;
            }
        }
    }
}
