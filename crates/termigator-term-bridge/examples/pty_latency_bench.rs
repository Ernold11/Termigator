//! Benchmark: PTY echo latency on the real session path — the Phase 9 baseline, taken
//! before the reader-thread change touches anything (production code is not modified).
//!
//! Two visible `ExternalSession` + `QMLTermWidget` pairs sit side by side in one window
//! (ids 1 and 2), so the measured path is the production one: the Qt event loop,
//! `GhosttySession::handleOutputGeneration` and the `PtyEvents::output` tap on the GUI
//! thread. Session 1 runs `cat` on a cooked tty — the kernel's line discipline echoes. A
//! Rust driver thread sends one marker at a time (a printable byte cycling a–z) and waits
//! for it: `t0 = Instant::now()` right before the write, `t1` taken in `PtyEvents::output`
//! on the GUI thread when a chunk contains that byte; the sample is `t1 - t0`.
//!
//! - the driver writes through `Writer::send`, the queue `support::attach` serves with its
//!   writer thread — the production input path.
//!
//! Session 2 is the load, only in the `flood` scenario: the bench writes once a
//! deterministic ~8 MiB recording (SGR colours, UTF-8, long and short lines, CR/LF; fixed
//! PRNG seed) to a temp dir and runs `sh -c 'while :; do cat "$1"; done'`. Every byte
//! `PtyEvents::output(2, …)` sees counts as throughput. One run does both scenarios:
//! `idle` (session 2 not started), then `flood`. The attach of the load session has to run
//! on the GUI thread (`ghostty_session_holder`), so the driver thread hands the pty over
//! and the next echo event attaches it — the flood warmup absorbs that.
//!
//! Samples that get no echo within 2 s count as lost and are reported; 15 lost echoes in
//! a row (the echo is gone) stop the scenario early. The gap between samples is ~10 ms.
//!
//! The `close` scenario follows the flood: session 2 is shut down the way the app closes
//! a terminal — on the GUI thread `cancel_feed_ghostty_pty(2, …)` first (stop
//! the reader waiting for this very thread; closing a ConPTY may wait for its output to
//! be drained), then its `Pty` is closed (kill + reap) and dropped right after (ConPTY's
//! `ClosePseudoConsole`), like `TerminalCoreRust::close_pty`. `close_ms` measures exactly
//! that. Then the echo of session 1 is sampled again without load, like in `idle` — a
//! sample lost after the close means the flood broke something the close did not clean
//! up. A close over 5 s or lost post-close echoes are failures, visible in the report.
//!
//! `cargo run --release -p termigator-term-bridge --example pty_latency_bench -- \
//!     [--samples N] [--warmup N] [--json]`
//!
//! `scripts/pty-latency-bench.sh` runs the bench 3× and prints the comparison table
//! (on Windows: `scripts/pty-latency-bench.ps1`).
//! The reviewer records the baseline in `docs/BENCHMARKS.md`.

use std::{
    fs::{self, File},
    io::{self, BufWriter, Write as _},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QString, QUrl};
use termigator_core::proc::pty::{Pty, Size};
use termigator_term_bridge::{PtyEvents, set_pty_events};

#[path = "support/mod.rs"]
mod support;

use support::Writer;

/// Bridge ids of the two sessions (the QML creates exactly these).
const ID_ECHO: u64 = 1;
const ID_LOAD: u64 = 2;
/// The attach epoch of `support::attach` (its own private constant): both sessions of this
/// example live one generation, so `cancel_feed_ghostty_pty` targets the same epoch.
const EPOCH: u64 = 1;
/// A `close` taking longer than this (ms) is a failure (reported, not fatal).
const CLOSE_LIMIT_MS: f64 = 5_000.0;

const COLS: u16 = 80;
const ROWS: u16 = 24;

/// One marker echo must come back within this time, or the sample counts as lost.
const ECHO_TIMEOUT: Duration = Duration::from_secs(2);
/// Gap between two samples.
const SAMPLE_GAP: Duration = Duration::from_millis(10);
/// This many lost echoes in a row mean the echo is gone: stop the scenario early. Small on
/// purpose: in feed mode the posted-event queue is unbounded, and every lost sample is 2 s
/// more of backlog growth (a full feed+flood run would otherwise never end and eat RAM).
const DEAD_ECHO_LIMIT: usize = 5;
/// Size of the deterministic flood recording, written once to a temp dir.
const FLOOD_BYTES: usize = 8 * 1024 * 1024;
/// Name of the flood recording in the temp dir.
const FLOOD_FILE: &str = "termigator-pty-latency-flood.txt";
/// UTF-8 snippets the flood recording mixes into its lines.
const UTF8_POOL: &[&str] = &["żółć", "αβγδε", "日本語", "€£¥", "данные"];
/// If the Qt event loop has not exited this long after the children died, force the exit.
const SHUTDOWN_WATCHDOG: Duration = Duration::from_secs(15);

fn arg(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    let i = args.iter().position(|arg| arg == name)?;
    args.get(i + 1).cloned()
}

fn flag(name: &str) -> bool {
    std::env::args().any(|arg| arg == name)
}

/// What the GUI-thread handler runs as its pending command: the driver thread cannot call
/// `ghostty_session_holder` / close on the GUI thread itself, so it hands the pty over.
enum GuiCommand {
    /// Attach the load session (the `flood` warmup).
    Attach(Pty),
    /// Shut the load session down the way the app does (the `close` scenario).
    Close(Pty),
}

/// What the GUI-thread handler and the driver thread share.
#[derive(Default)]
struct Bench {
    /// The marker byte the next output chunk of session 1 must contain (armed per sample).
    pending: Mutex<Option<u8>>,
    /// Where the handler reports the echo time (armed per sample, taken on the match).
    echo_tx: Mutex<Option<mpsc::Sender<Instant>>>,
    /// GUI-thread command: the load pty to attach or to close (set by the driver, run by
    /// the handler).
    command: Mutex<Option<GuiCommand>>,
    /// The load pty back from the GUI thread, so the driver can hand it over again.
    load_back: Mutex<Option<Pty>>,
    /// Set once the load session is attached; `flood_start` is set with it.
    flood_started: AtomicBool,
    flood_start: Mutex<Option<Instant>>,
    /// Bytes `PtyEvents::output(2, …)` has seen since the load attach.
    flood_bytes: AtomicU64,
    /// Milliseconds the GUI thread took to cancel the feed and close the load pty
    /// (`close` scenario); `None` until the close command ran.
    close_ms: Mutex<Option<f64>>,
}

struct Handler {
    bench: Arc<Bench>,
    writer1: Writer,
    writer2: Writer,
}

impl Handler {
    /// Runs the pending GUI-thread command. Attach: the load session starts (the next
    /// flood echo runs the samples under it) and the pty goes back to the driver, which
    /// hands it over once more for the close. Close: the app's shutdown path — feed mode
    /// first stops the reader from waiting for this (GUI) thread, then the pty is closed
    /// and dropped here, like `TerminalCoreRust::close_pty`; the driver reads `close_ms`.
    fn drain_command(&mut self) {
        let Some(command) = self.bench.command.lock().expect("command").take() else {
            return;
        };
        match command {
            GuiCommand::Attach(mut pty) => {
                match support::attach(ID_LOAD, &mut pty, &self.writer2) {
                    Ok(()) => {
                        *self.bench.flood_start.lock().expect("flood start") = Some(Instant::now());
                        self.bench.flood_started.store(true, Ordering::Release);
                        *self.bench.load_back.lock().expect("load pty") = Some(pty);
                    }
                    Err(error) => {
                        eprintln!("pty_latency_bench: cannot attach the load session: {error}");
                    }
                }
            }
            GuiCommand::Close(mut pty) => {
                let t0 = Instant::now();
                termigator_term_bridge::cancel_feed_ghostty_pty(ID_LOAD, EPOCH);
                let _ = pty.close();
                // ConPTY: `ClosePseudoConsole` (the master's drop) may wait for the output
                // pipe to drain — part of what the app's close pays, so it is measured.
                drop(pty);
                let ms = t0.elapsed().as_secs_f64() * 1e3;
                if ms > CLOSE_LIMIT_MS {
                    eprintln!(
                        "pty_latency_bench: close took {ms:.0} ms (limit {CLOSE_LIMIT_MS:.0})"
                    );
                }
                *self.bench.close_ms.lock().expect("close ms") = Some(ms);
            }
        }
    }
}

impl PtyEvents for Handler {
    /// Session 1: complete the armed sample when its echo arrives (`t1` is taken here, on
    /// the GUI thread, where the production tap runs). Session 2: count flood bytes. Both
    /// run the pending GUI-thread command: during a flood the echo can be starved, so the
    /// load session's own chunks must be able to execute the close too.
    fn output(&mut self, id: u64, _epoch: u64, data: &[u8]) {
        if id == ID_ECHO {
            self.drain_command();
            let matched = {
                let mut pending = self.bench.pending.lock().expect("pending marker");
                match *pending {
                    Some(marker) if data.contains(&marker) => {
                        *pending = None;
                        true
                    }
                    _ => false,
                }
            };
            if matched && let Some(tx) = self.bench.echo_tx.lock().expect("echo tx").take() {
                let _ = tx.send(Instant::now());
            }
        } else if id == ID_LOAD {
            self.drain_command();
            self.bench
                .flood_bytes
                .fetch_add(data.len() as u64, Ordering::Relaxed);
        }
    }

    /// The engine wants bytes written back to a pty (e.g. a cursor report): route them to
    /// that session's feed-mode writer, like the app's router does.
    fn write(&mut self, id: u64, _epoch: u64, data: &[u8]) {
        match id {
            ID_ECHO => self.writer1.send(data),
            ID_LOAD => self.writer2.send(data),
            _ => {}
        }
    }

    fn eof(&mut self, id: u64, _epoch: u64) {
        eprintln!("pty_latency_bench: session {id} ended");
    }
}

/// How the driver thread writes a marker into session 1's pty: the queue the writer thread
/// of `support::attach` serves.
struct Echo {
    writer: Writer,
}

impl Echo {
    /// Writes one marker byte; this is where `t0` is taken around.
    fn send(&mut self, marker: u8) -> io::Result<()> {
        self.writer.send(&[marker]);
        Ok(())
    }
}

/// One scenario's samples and how they were collected.
struct Scenario {
    samples: Vec<Duration>,
    lost: usize,
    /// `false` when the scenario stopped early (lost echoes or a disconnected channel).
    alive: bool,
}

/// Runs `warmup + samples` echo samples, one marker byte at a time (cycling a–z). The
/// warmup's latencies are discarded, but its lost echoes still count toward `lost`: the
/// echo going away during the warmup (the feed-mode flood starves it within seconds) is
/// part of the result, not noise.
fn run_scenario(
    bench: &Bench,
    echo: &mut Echo,
    tx: &mpsc::Sender<Instant>,
    rx: &mpsc::Receiver<Instant>,
    warmup: usize,
    samples: usize,
) -> Scenario {
    let mut scenario = Scenario {
        samples: Vec::with_capacity(samples),
        lost: 0,
        alive: true,
    };
    let mut consecutive_lost = 0usize;
    for i in 0..(warmup + samples) {
        let marker = b'a' + (i % 26) as u8;
        {
            let mut pending = bench.pending.lock().expect("pending marker");
            *pending = Some(marker);
            *bench.echo_tx.lock().expect("echo tx") = Some(tx.clone());
        }
        let t0 = Instant::now();
        if echo.send(marker).is_err() {
            eprintln!("pty_latency_bench: cannot write into the echo pty; stopping");
            scenario.alive = false;
            break;
        }
        // The echo may arrive after the timeout of an earlier sample of the same byte
        // (markers repeat every 26 samples): such a stale `t1` predates this `t0`, so the
        // zero/negative-elapsed filter below drops it and the wait continues.
        let deadline = t0 + ECHO_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                scenario.lost += 1;
                consecutive_lost += 1;
                break;
            }
            match rx.recv_timeout(remaining) {
                Ok(t1) => match t1.checked_duration_since(t0) {
                    Some(elapsed) if elapsed > Duration::ZERO => {
                        consecutive_lost = 0;
                        if i >= warmup {
                            scenario.samples.push(elapsed);
                        }
                        break;
                    }
                    _ => continue, // a stale echo of an earlier marker; keep waiting
                },
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    scenario.lost += 1;
                    consecutive_lost += 1;
                    break;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    scenario.alive = false;
                    break;
                }
            }
        }
        if consecutive_lost >= DEAD_ECHO_LIMIT {
            eprintln!(
                "pty_latency_bench: {consecutive_lost} echoes lost in a row; stopping the scenario early"
            );
            scenario.alive = false;
            break;
        }
        thread::sleep(SAMPLE_GAP);
    }
    scenario
}

/// The flood scenario: writes the recording, spawns the load session (a `sh` loop
/// replaying it) and runs the echo samples under that load. Returns the samples, the lost
/// count and the flood throughput in bytes per second (`None` when the load could not
/// start at all).
fn run_flood(
    bench: &Bench,
    echo: &mut Echo,
    tx: &mpsc::Sender<Instant>,
    rx: &mpsc::Receiver<Instant>,
    warmup: usize,
    samples: usize,
    file: &Path,
) -> Option<(Vec<Duration>, usize, f64)> {
    if let Err(error) = write_flood_file(file, FLOOD_BYTES) {
        eprintln!(
            "pty_latency_bench: cannot write the flood recording to {}: {error}",
            file.display()
        );
        return None;
    }
    #[cfg(windows)]
    // `type` in an endless `for /l` loop replays the recording; ConPTY delivers no EOF when
    // the child exits, so the loop never runs out. `support::command` runs in the temp dir,
    // and the recording's name has no spaces — no quoting inside cmd's fragile `for` body.
    let load = support::command(
        vec![
            "cmd.exe",
            "/q",
            "/c",
            "for /l %i in () do @type termigator-pty-latency-flood.txt",
        ],
        Size {
            cols: COLS,
            rows: ROWS,
        },
    );
    #[cfg(not(windows))]
    let load = {
        let Some(path) = file.to_str() else {
            eprintln!("pty_latency_bench: the flood file path is not valid UTF-8");
            return None;
        };
        support::command(
            vec!["sh", "-c", "while :; do cat \"$1\"; done", "sh", path],
            Size {
                cols: COLS,
                rows: ROWS,
            },
        )
    };
    // The attach must run on the GUI thread; the next echo of the warmup executes it.
    *bench.command.lock().expect("command") = Some(GuiCommand::Attach(load));
    bench.flood_bytes.store(0, Ordering::Relaxed);

    let scenario = run_scenario(bench, echo, tx, rx, warmup, samples);
    let bytes_per_s = if bench.flood_started.load(Ordering::Acquire) {
        let start = bench
            .flood_start
            .lock()
            .expect("flood start")
            .expect("flood start is set when flood_started");
        let secs = start.elapsed().as_secs_f64().max(1e-9);
        bench.flood_bytes.load(Ordering::Relaxed) as f64 / secs
    } else {
        0.0
    };
    Some((scenario.samples, scenario.lost, bytes_per_s))
}

/// The close scenario: hands the load pty over to the GUI thread as a close command —
/// the next output event (echo, or a flood chunk while the echo is starved) closes
/// session 2 like the app does, and the echo of session 1 is sampled again without load.
/// Returns the measured `close_ms` (`None` when there was no load session to close or the
/// close never ran) and the post-close samples.
fn run_close(
    bench: &Bench,
    echo: &mut Echo,
    tx: &mpsc::Sender<Instant>,
    rx: &mpsc::Receiver<Instant>,
    warmup: usize,
    samples: usize,
) -> (Option<f64>, Scenario) {
    let load = bench
        .load_back
        .lock()
        .expect("load pty")
        .take()
        .or_else(|| {
            match bench.command.lock().expect("command").take() {
                // The attach never drained (the echo died first): close the fresh pty anyway.
                Some(GuiCommand::Attach(pty)) | Some(GuiCommand::Close(pty)) => Some(pty),
                None => None,
            }
        });
    if let Some(pty) = load {
        *bench.command.lock().expect("command") = Some(GuiCommand::Close(pty));
    } else {
        eprintln!("pty_latency_bench: the load session was never attached; no close to measure");
    }
    let scenario = run_scenario(bench, echo, tx, rx, warmup, samples);
    (bench.close_ms.lock().expect("close ms").take(), scenario)
}

/// Kills both children (the flood first, so the load stops) and lets the app exit: the
/// EOFs of the dead children finish both sessions, and the QML quits on both `finished`.
/// If the event loop never exits, the watchdog forces the process down. Only the leftovers
/// land here — the close scenario closes the load pty on the GUI thread first.
fn shutdown(bench: &Bench, pty1_slot: Arc<Mutex<Option<Pty>>>, file: &Path) {
    let load = bench
        .load_back
        .lock()
        .expect("load pty")
        .take()
        .or_else(|| match bench.command.lock().expect("command").take() {
            Some(GuiCommand::Attach(pty)) | Some(GuiCommand::Close(pty)) => Some(pty),
            None => None,
        });
    if let Some(mut pty) = load {
        // A close from a non-GUI thread: stop the feed reader waiting for the GUI thread
        // first, as on the GUI thread (the pool's flag is just an atomic; thread-safe).
        termigator_term_bridge::cancel_feed_ghostty_pty(ID_LOAD, EPOCH);
        let _ = pty.close();
    }
    if let Some(mut pty) = pty1_slot.lock().expect("echo pty").take() {
        let _ = pty.close();
    }
    let _ = fs::remove_file(file);
    thread::sleep(SHUTDOWN_WATCHDOG);
    eprintln!("pty_latency_bench: the Qt event loop did not exit; forcing");
    std::process::exit(0);
}

fn percentile(samples: &[Duration], p: usize) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sorted: Vec<Duration> = samples.to_vec();
    sorted.sort_unstable();
    sorted[(sorted.len() - 1) * p / 100].as_secs_f64() * 1e6
}

/// One JSON object per scenario with `--json`, a human line otherwise. `close_ms` is
/// measured only in the `close` scenario.
fn report(
    mode: &str,
    scenario: &str,
    samples: &[Duration],
    lost: usize,
    bytes_per_s: f64,
    close_ms: Option<f64>,
    json: bool,
) {
    if json {
        let object = serde_json::json!({
            "mode": mode,
            "scenario": scenario,
            "samples": samples.len(),
            "lost": lost,
            "p50_us": percentile(samples, 50),
            "p95_us": percentile(samples, 95),
            "p99_us": percentile(samples, 99),
            "max_us": percentile(samples, 100),
            "bytes_per_s": bytes_per_s,
            "close_ms": close_ms,
        });
        println!("{object}");
    } else {
        let close = close_ms.map_or_else(|| "     —".to_owned(), |ms| format!("{ms:6.1}"));
        println!(
            "{mode:10} {scenario:8} samples={:4} lost={lost} p50={:8.0}µs p95={:8.0}µs \
             p99={:8.0}µs max={:8.0}µs bytes/s={:12.0} close_ms={close}",
            samples.len(),
            percentile(samples, 50),
            percentile(samples, 95),
            percentile(samples, 99),
            percentile(samples, 100),
            bytes_per_s,
        );
    }
}

fn drive(
    bench: Arc<Bench>,
    mut echo: Echo,
    pty1_slot: Arc<Mutex<Option<Pty>>>,
    samples: usize,
    warmup: usize,
    json: bool,
) {
    let mode = "feed";
    let (tx, rx) = mpsc::channel::<Instant>();

    // idle: session 2 does not exist yet.
    let idle = run_scenario(&bench, &mut echo, &tx, &rx, warmup, samples);
    report(mode, "idle", &idle.samples, idle.lost, 0.0, None, json);

    // flood: the load session replays a deterministic recording in a loop.
    let file = std::env::temp_dir().join(FLOOD_FILE);
    let (flood, flood_lost, bytes_per_s) = if idle.alive {
        run_flood(&bench, &mut echo, &tx, &rx, warmup, samples, &file)
            .unwrap_or_else(|| (Vec::new(), 0, 0.0))
    } else {
        (Vec::new(), 0, 0.0)
    };
    report(mode, "flood", &flood, flood_lost, bytes_per_s, None, json);

    // close: shut session 2 down the way the app does, then echo without load again. Echo
    // samples lost after the close are failures (the flood must not have broken session 1).
    let (close_ms, close) = if idle.alive {
        run_close(&bench, &mut echo, &tx, &rx, warmup, samples)
    } else {
        (
            None,
            Scenario {
                samples: Vec::new(),
                lost: 0,
                alive: false,
            },
        )
    };
    if idle.alive && close_ms.is_none() {
        eprintln!("pty_latency_bench: the close command never ran on the GUI thread");
    }
    if let Some(ms) = close_ms
        && ms > CLOSE_LIMIT_MS
    {
        eprintln!("pty_latency_bench: close_ms={ms:.0} exceeds the {CLOSE_LIMIT_MS:.0} ms limit");
    }
    report(
        mode,
        "close",
        &close.samples,
        close.lost,
        0.0,
        close_ms,
        json,
    );

    shutdown(&bench, pty1_slot, &file);
}

/// xorshift64* with a fixed seed: the flood recording is byte-identical on every run.
struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A value below `n` (`n` > 0).
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// Writes `target` bytes of deterministic terminal output: SGR colours, UTF-8, long and
/// short lines, and a bare CR once in a while (a progress line the next line overwrites).
fn write_flood_file(path: &Path, target: usize) -> io::Result<()> {
    let mut prng = XorShift::new(0x9E37_79B9_7F4A_7C15);
    let mut out = BufWriter::new(File::create(path)?);
    let mut written = 0usize;
    while written < target {
        let mut line = String::new();
        let coloured = match prng.below(4) {
            0 => false,
            1 => {
                line.push_str(&format!("\x1b[38;5;{}m", prng.below(256)));
                true
            }
            2 => {
                line.push_str(&format!("\x1b[48;5;{}m", prng.below(256)));
                true
            }
            _ => {
                line.push_str("\x1b[1m");
                true
            }
        };
        let len = 1 + prng.below(200);
        for _ in 0..len {
            match prng.below(8) {
                0..=5 => line.push((b'a' + prng.below(26) as u8) as char),
                6 => line.push(' '),
                _ => line.push_str(UTF8_POOL[prng.below(UTF8_POOL.len() as u64) as usize]),
            }
        }
        if coloured {
            line.push_str("\x1b[0m");
        }
        line.push(if prng.below(11) == 0 { '\r' } else { '\n' });
        out.write_all(line.as_bytes())?;
        written += line.len();
    }
    out.flush()
}

pub fn main() {
    let samples: usize = arg("--samples")
        .and_then(|value| value.parse().ok())
        .unwrap_or(500);
    let warmup: usize = arg("--warmup")
        .and_then(|value| value.parse().ok())
        .unwrap_or(50);
    let json = flag("--json");

    termigator_term_bridge::register_ghostty_types();
    let mut app = QGuiApplication::new();
    let mut engine = QQmlApplicationEngine::new();
    let (Some(app), Some(mut engine)) = (app.as_mut(), engine.as_mut()) else {
        eprintln!("cannot create the Qt application");
        std::process::exit(1);
    };
    engine
        .as_mut()
        .on_object_creation_failed(|_, _| std::process::exit(1))
        .release();
    engine.load(&QUrl::from_local_file(&QString::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/pty_latency_bench.qml"
    ))));

    let bench = Arc::new(Bench::default());
    let writer1 = Writer::default();
    let writer2 = Writer::default();
    if !set_pty_events(Box::new(Handler {
        bench: Arc::clone(&bench),
        writer1: writer1.clone(),
        writer2: writer2.clone(),
    })) {
        eprintln!("set_pty_events refused the handler (one is already installed)");
        std::process::exit(1);
    }

    // Session 1: the echo source, on a cooked tty — on Unix the kernel's line discipline
    // echoes what we write, on Windows conhost's cooked input echoes it; `/q` only silences
    // cmd's own command echo, `/k` keeps the console alive.
    #[cfg(windows)]
    let echo_argv: Vec<&str> = vec!["cmd.exe", "/q", "/k"];
    #[cfg(not(windows))]
    let echo_argv: Vec<&str> = vec!["cat"];
    let mut pty1 = support::command(
        echo_argv,
        Size {
            cols: COLS,
            rows: ROWS,
        },
    );
    if let Err(error) = support::attach(ID_ECHO, &mut pty1, &writer1) {
        eprintln!("cannot attach the echo session: {error}");
        std::process::exit(1);
    }
    // The driver thread kills and reaps both children at the end.
    let pty1_slot = Arc::new(Mutex::new(Some(pty1)));

    thread::Builder::new()
        .name("pty-bench".into())
        .spawn(move || {
            drive(
                bench,
                Echo { writer: writer1 },
                pty1_slot,
                samples,
                warmup,
                json,
            )
        })
        .expect("spawn the bench driver thread");

    let code = app.exec();
    if code != 0 {
        eprintln!("pty latency bench: Qt exited with {code}");
    }
}
