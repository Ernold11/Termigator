//! The sink worker (Phase 3 DoD): the same bytes as a directly-fed [`SessionSink`],
//! the channel's ordering, the events, the drain on close, back-pressure by blocking,
//! and the inline fallback.
#![cfg(unix)]
#![allow(clippy::unwrap_used)]

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use termigator_core::proc::pty::{SessionSink, SinkEvent, Size};
use termigator_core::proc::sink_worker::SinkWorker;
use termigator_core::text::session_log::{Clock, LocalTime};

const SIZE: Size = Size { cols: 80, rows: 24 };

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("termigator-sink-worker-{name}",));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

/// A fixed clock: the log's timestamps are the test's, not the wall's.
fn clock() -> Clock {
    Box::new(|| LocalTime {
        year: 2026,
        month: 12,
        day: 9,
        hour: 12,
        minute: 0,
        second: 0,
    })
}

/// Collects the worker's event batches on the caller's side.
fn collector() -> (SinkEvents, Receiver<Vec<SinkEvent>>) {
    let (tx, rx) = mpsc::channel();
    (
        Box::new(move |events| {
            let _ = tx.send(events);
        }),
        rx,
    )
}

type SinkEvents = Box<dyn Fn(Vec<SinkEvent>) + Send>;

/// The log file without its `### Termigator session log start <UTC> ###` line:
/// the header's wall stamp differs by construction (it is not injectable).
fn log_body(bytes: &[u8]) -> &[u8] {
    let Some(start) = bytes.windows(4).position(|w| w == b"### ") else {
        return bytes;
    };
    let after = bytes[start..]
        .windows(5)
        .position(|w| w == b" ###\n")
        .map_or(bytes.len(), |i| start + i + 5);
    &bytes[after..]
}

/// The cast file as lines with every event stamp and the header's wall-clock
/// `timestamp` replaced by `t`: the recording's start mono and its header wall
/// second come from the real `Instant::now()` / `SystemTime::now()` at the
/// `start_recording` message — not injectable — so they cannot be made exactly
/// equal; the decoded content and the order are what the comparison asserts.
fn cast_normalized(path: &Path) -> Vec<String> {
    String::from_utf8_lossy(&fs::read(path).unwrap())
        .lines()
        .map(|l| {
            if let Some(pos) = l.find("\"timestamp\": ")
                && let rest = &l[pos + "\"timestamp\": ".len()..]
            {
                let end = rest.find([',', '}']).unwrap_or(rest.len());
                return format!("{}\"timestamp\": t{}", &l[..pos], &rest[end..]);
            }
            match l.strip_prefix('[').and_then(|s| s.find(',')) {
                Some(comma) => format!("[t{}", &l[comma + 1..]),
                None => l.to_owned(),
            }
        })
        .collect()
}

/// (1) The same chunks and stamps through the worker and through a plain
/// `feed_at` give identical log and cast files.
#[test]
fn worker_and_direct_sinks_write_identical_files() {
    let d = dir("identical");
    // The direct reference, stamped directly with the chosen monotonic values.
    let mut direct = SessionSink::new();
    direct
        .start_log(&d.join("direct.log"), true, false, clock())
        .unwrap();
    direct
        .start_recording(&d.join("direct.cast"), SIZE, "t", &[])
        .unwrap();
    for k in 0..3 {
        let data = format!("chunk {k}\n").into_bytes();
        direct.feed_at(&data, f64::from(k) + 1.0);
    }
    direct.stop_log();

    // The worker, with the very same stamps: the tap's `Instant`s are chosen so
    // `mono_since` lands on the same monotonic values.
    let (on_events, _events) = collector();
    let sink = SessionSink::new();
    let epoch = sink.epoch();
    let mut worker = SinkWorker::spawn(sink, on_events);
    worker
        .start_log(&d.join("worker.log"), true, false, clock())
        .unwrap();
    worker
        .start_recording(&d.join("worker.cast"), SIZE, "t", &[])
        .unwrap();
    for k in 0..3 {
        let data = format!("chunk {k}\n").into_bytes();
        let at = epoch + Duration::from_secs_f64(f64::from(k) + 1.0);
        worker.output(data, at);
    }
    worker.stop_log();
    worker.close();

    assert_eq!(
        log_body(&fs::read(d.join("direct.log")).unwrap()),
        log_body(&fs::read(d.join("worker.log")).unwrap()),
        "the log bytes must be identical"
    );
    assert_eq!(
        cast_normalized(&d.join("direct.cast")),
        cast_normalized(&d.join("worker.cast")),
        "the cast events must be identical in content and order"
    );
}

/// (2) Ordering: chunk A, `start_log`, chunk B, `stop_log`, chunk C — the log
/// holds only B.
#[test]
fn the_log_sees_only_the_chunks_of_its_time_window() {
    let d = dir("ordering");
    let sink = SessionSink::new();
    let epoch = sink.epoch();
    let mut worker = SinkWorker::spawn(sink, collector().0);
    worker.output(b"A\n".to_vec(), epoch + Duration::from_secs_f64(1.0));
    worker
        .start_log(&d.join("w.log"), true, false, clock())
        .unwrap();
    worker.output(b"B\n".to_vec(), epoch + Duration::from_secs_f64(2.0));
    worker.stop_log();
    worker.output(b"C\n".to_vec(), epoch + Duration::from_secs_f64(3.0));
    worker.close();
    let text = fs::read_to_string(d.join("w.log")).unwrap();
    assert!(text.contains("### Termigator session log start"), "{text}");
    assert!(text.contains("B"), "{text}");
    assert!(!text.contains('A') && !text.contains('C'), "{text}");
}

/// (3) The found events (`Distro`, `Cwd`, `ShellPid`) reach the callback in
/// order across chunks.
#[test]
fn found_events_reach_the_callback_in_order() {
    let (on_events, rx) = collector();
    let mut worker = SinkWorker::spawn(SessionSink::new(), on_events);
    worker.output(b"ID=ubuntu\n".to_vec(), Instant::now());
    worker.output(b"\x1b]7;file://host/tmp/dir\x07".to_vec(), Instant::now());
    worker.output(b"\x1b]1337;TermigatorPid=4242\x07".to_vec(), Instant::now());
    worker.close(); // drains: every event was handed back before it returns
    let events: Vec<SinkEvent> = rx.try_iter().flatten().collect();
    assert_eq!(
        events,
        vec![
            SinkEvent::Distro("ubuntu"),
            SinkEvent::Cwd("/tmp/dir".to_owned()),
            SinkEvent::ShellPid(4242),
        ]
    );
}

/// (4) Many chunks then `close()`: every byte is in the log and the thread is
/// joined when `close()` returns.
#[test]
fn close_drains_every_byte() {
    let d = dir("drain");
    let (on_events, _events) = collector();
    let sink = SessionSink::new();
    let mut worker = SinkWorker::spawn(sink, on_events);
    worker
        .start_log(&d.join("w.log"), true, false, clock())
        .unwrap();
    let chunk: Vec<u8> = "x".repeat(4096).into_bytes();
    for _ in 0..64 {
        worker.output(chunk.clone(), Instant::now());
    }
    worker.close();
    let bytes = fs::read(d.join("w.log")).unwrap();
    assert_eq!(
        log_body(&bytes).len(),
        64 * 4096,
        "every queued byte written before close() returned"
    );
}

/// (5) Back-pressure: a log that writes into a fifo nobody reads blocks the
/// sender instead of dropping; draining the fifo unblocks it, and no byte is
/// lost.
#[test]
fn a_full_channel_blocks_instead_of_dropping() {
    const CHUNK: usize = 8 * 1024;
    const CHUNKS: usize = 400; // far beyond the 256-message capacity
    let d = dir("backpressure");
    let fifo = d.join("slow.log");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    // The reader opens its end first (a fifo's open blocks until the other end
    // opens), then holds the file without reading until the drain is asked for.
    let (reader_opened, opened) = mpsc::channel();
    let (drain_tx, drain_rx) = mpsc::channel::<()>();
    let fifo_read = fifo.clone();
    let reader = std::thread::Builder::new()
        .name("test-fifo-reader".to_owned())
        .spawn(move || {
            let mut file = fs::File::open(&fifo_read).unwrap();
            reader_opened.send(()).unwrap();
            drain_rx.recv().unwrap();
            let mut buf = [0u8; 8192];
            let mut total = 0usize;
            loop {
                let n = file.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                total += n;
            }
            total
        })
        .unwrap();
    let (on_events, _events) = collector();
    let worker = std::sync::Arc::new(SinkWorker::spawn(SessionSink::new(), on_events));
    worker.start_log(&fifo, true, false, clock()).unwrap();
    opened.recv().unwrap();

    // The sender: 400 chunks. The worker's writes fill the pipe (nobody reads),
    // the channel fills to its capacity, the sender blocks.
    let (done_tx, done) = mpsc::channel::<()>();
    let chunk: Vec<u8> = "y".repeat(CHUNK).into_bytes();
    let sender = std::thread::Builder::new()
        .name("test-sender".to_owned())
        .spawn({
            let worker = std::sync::Arc::clone(&worker);
            move || {
                for _ in 0..CHUNKS {
                    worker.output(chunk.clone(), Instant::now());
                }
                done_tx.send(()).unwrap();
            }
        })
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        done.try_recv().is_err() && !sender.is_finished(),
        "the sender must be blocked, not dropping bytes"
    );
    // The reader drains: every write unblocks, the sender finishes, nothing was
    // dropped.
    drain_tx.send(()).unwrap();
    done.recv_timeout(Duration::from_secs(60)).unwrap();
    sender.join().unwrap();
    // The sender is gone: the worker is solely ours again, and `close()` drains
    // what is still queued and joins the worker thread.
    let mut worker = match std::sync::Arc::try_unwrap(worker) {
        Ok(worker) => worker,
        Err(_) => panic!("the sender still holds the worker"),
    };
    worker.close();
    let total = reader.join().unwrap();
    // The header is a fixed-width template: `utc_stamp()` is always 20 chars.
    let header_len = 1 + "### Termigator session log start ".len() + 20 + " ###\n".len();
    assert_eq!(
        total,
        header_len + CHUNKS * CHUNK,
        "no byte lost through the full channel"
    );
}

/// (6) The inline fallback gives the same files and events as the threaded mode.
#[test]
fn the_inline_mode_matches_the_direct_sink() {
    let d = dir("inline");
    let (on_events, rx) = collector();
    let mut worker = SinkWorker::spawn_inline(SessionSink::new(), on_events);
    worker
        .start_log(&d.join("worker.log"), true, false, clock())
        .unwrap();
    worker.output(b"ID=ubuntu\n".to_vec(), Instant::now());
    worker.stop_log();
    worker.close();
    let events: Vec<SinkEvent> = rx.try_iter().flatten().collect();
    assert_eq!(events, vec![SinkEvent::Distro("ubuntu")]);

    let mut direct = SessionSink::new();
    direct
        .start_log(&d.join("direct.log"), true, false, clock())
        .unwrap();
    direct.feed_at(b"ID=ubuntu\n", 0.0);
    direct.stop_log();
    assert_eq!(
        log_body(&fs::read(d.join("direct.log")).unwrap()),
        log_body(&fs::read(d.join("worker.log")).unwrap()),
        "the inline mode writes the same log bytes"
    );
}

#[test]
fn recording_stop_flushes_output_and_resize_but_excludes_later_output() {
    let dir = tempfile::tempdir().unwrap();
    for (name, mut worker) in [
        (
            "threaded",
            SinkWorker::spawn(SessionSink::new(), collector().0),
        ),
        (
            "inline",
            SinkWorker::spawn_inline(SessionSink::new(), collector().0),
        ),
    ] {
        let path = dir.path().join(format!("{name}.cast"));
        worker.output(b"before".to_vec(), Instant::now());
        worker.start_recording(&path, SIZE, "test", &[]).unwrap();
        assert_eq!(worker.recording_path().as_deref(), Some(path.as_path()));
        worker.output(b"recorded".to_vec(), Instant::now());
        worker.resized(Size {
            cols: 120,
            rows: 35,
        });
        worker.stop_recording();
        assert_eq!(worker.recording_path(), None);
        worker.output(b"after".to_vec(), Instant::now());
        worker.close();

        let text = fs::read_to_string(&path).unwrap();
        let events: Vec<serde_json::Value> = text
            .lines()
            .skip(1)
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(events.len(), 2, "{name}: {text}");
        assert_eq!(events[0][1], "o");
        assert_eq!(events[0][2], "recorded");
        assert_eq!(events[1][1], "r");
        assert_eq!(events[1][2], "120x35");
        assert!(worker.start_recording(&path, SIZE, "closed", &[]).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }
}

/// The path getters answer "stopped" as soon as a stop is sent, not when the worker gets to it
/// (a `logPath` right after Stop in the UI).
#[test]
fn a_stop_clears_the_path_getters_at_once() {
    let dir = std::env::temp_dir().join(format!("tg-sink-stop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let w = termigator_core::proc::sink_worker::SinkWorker::spawn(
        termigator_core::proc::pty::SessionSink::new(),
        Box::new(|_| {}),
    );
    let log = dir.join("s.log");
    w.start_log(
        &log,
        true,
        false,
        Box::new(|| LocalTime {
            year: 2026,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
        }),
    )
    .expect("log");
    assert_eq!(w.log_path(), Some(log));
    w.stop_log();
    assert_eq!(w.log_path(), None);
    let _ = std::fs::remove_dir_all(&dir);
}
