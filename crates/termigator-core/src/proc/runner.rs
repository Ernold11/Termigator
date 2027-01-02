//! Killable command with timeout and byte output.
//!
//! One argv runs on worker threads, the
//! GUI thread never blocks, and exactly one [`Outcome`] arrives on a channel.
//!
//! * The child gets exactly [`Command::env`] (the environment is cleared first) and runs in its
//!   own process group, so cancel and timeout reach grandchildren too (`ssh` helpers, `sleep`).
//! * Cancel/timeout send `SIGTERM` to the group, then `SIGKILL` after [`KILL_GRACE`]. The leader
//!   is only reaped after the last signal, so a recycled pid can never be signalled.
//! * stdout/stderr are raw bytes (ADR-12). Each stream keeps at most
//!   [`Command::max_output`] bytes (default [`DEFAULT_MAX_OUTPUT`], 32 MiB); the rest is read
//!   and discarded so the child never blocks on a full pipe, and the matching `*_truncated`
//!   flag is set. The cap only protects against runaway output.
//! * Empty [`Command::stdin`] means `/dev/null`; otherwise the bytes are written
//!   and the pipe closed unless [`Command::keep_stdin`] is set.
//! * A grandchild that keeps stdout/stderr open after the leader
//!   exits delays completion until it closes them; set a timeout to bound that.
//! * A spawn failure (missing binary) is an `Err` from [`spawn`], not an outcome.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    io::{Read, Write},
    process::{Child, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::platform;

/// Default per-stream capture cap: 32 MiB.
pub const DEFAULT_MAX_OUTPUT: usize = 32 * 1024 * 1024;
/// Time between `SIGTERM` and `SIGKILL`.
pub const KILL_GRACE: Duration = Duration::from_millis(500);
const TICK: Duration = Duration::from_millis(5);

#[derive(Debug, thiserror::Error)]
pub enum RunnerError {
    #[error("empty argv")]
    EmptyArgv,
    #[error("cannot start {program:?}: {source}")]
    Spawn {
        program: OsString,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot start a thread: {0}")]
    Thread(std::io::Error),
}

/// What to run. Nothing is inherited: the caller supplies the whole environment.
#[derive(Debug, Clone)]
pub struct Command {
    pub argv: Vec<OsString>,
    pub env: BTreeMap<OsString, OsString>,
    pub stdin: Vec<u8>,
    pub keep_stdin: bool,
    /// Live stdout chunks, in addition to the bounded capture. Ignored on Windows.
    pub stdout_chunks: Option<mpsc::Sender<Vec<u8>>>,
    pub timeout: Option<Duration>,
    pub max_output: usize,
}

impl Command {
    pub fn new<I, S>(argv: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        Self {
            argv: argv.into_iter().map(Into::into).collect(),
            env: BTreeMap::new(),
            stdin: Vec::new(),
            keep_stdin: false,
            stdout_chunks: None,
            timeout: None,
            max_output: DEFAULT_MAX_OUTPUT,
        }
    }
}

/// Final result, delivered once.
#[derive(Debug)]
pub struct Outcome {
    /// Exit code / terminating signal of the process-group leader; `None` when the leader
    /// could not be reaped (`wait()` failed): its real end is unknown, never a success.
    pub status: Option<ExitStatus>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    /// The timeout fired first and the group was killed.
    pub timed_out: bool,
    /// [`CancelHandle::cancel`] came first and the group was killed.
    pub cancelled: bool,
}

impl Outcome {
    /// Exit code, or `128 + signal` like a shell; `-1` when unknown (not reaped).
    pub fn code(&self) -> i32 {
        self.status
            .and_then(|s| {
                s.code()
                    .or_else(|| platform::exit_signal(&s).map(|sig| 128 + sig))
            })
            .unwrap_or(-1)
    }
}

/// Cloneable, thread-safe; cancelling a finished command is a no-op.
#[derive(Debug, Clone, Default)]
pub struct CancelHandle(Arc<AtomicBool>);

impl CancelHandle {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// A started command.
#[derive(Debug)]
pub struct Running {
    cancel: CancelHandle,
    rx: Receiver<Outcome>,
    stdin_open: Option<mpsc::Sender<()>>,
    /// PID of the process [`Command`] started (the process-group leader), read from the
    /// `Child` right after a successful spawn, before it moves into the supervise thread.
    /// The direct child only: with `sshpass` this is the sshpass wrapper, not the ssh
    /// inside it, and never a grandchild or an ssh ControlMaster.
    pid: u32,
}

impl Running {
    pub fn cancel_handle(&self) -> CancelHandle {
        self.cancel.clone()
    }

    /// PID of the process [`Command`] started, as [`Child::id`] reported it right after
    /// the spawn. The direct child only — never a grandchild or an ssh ControlMaster.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// The channel that receives the single [`Outcome`].
    pub fn receiver(&self) -> &Receiver<Outcome> {
        &self.rx
    }

    /// Delivers EOF after the initial input. Dropping `Running` does the same.
    pub fn close_stdin(&mut self) {
        self.stdin_open = None;
    }

    /// Block until done (tests, non-GUI callers). `None` only if the supervisor thread died.
    pub fn wait(self) -> Option<Outcome> {
        self.rx.recv().ok()
    }
}

/// Start `cmd`; the spawn itself happens here so a missing binary is reported immediately.
static SPAWN_HOOK: std::sync::OnceLock<fn(&std::process::Child)> = std::sync::OnceLock::new();

/// Called with every process [`spawn`] starts, right after it started. The app uses it on Windows
/// to put tunnels and transfers into a kill-on-close Job Object, which needs the
/// WinAPI this crate does not call. Set once; later calls are ignored.
pub fn set_spawn_hook(hook: fn(&std::process::Child)) {
    let _ = SPAWN_HOOK.set(hook);
}

pub(crate) fn notify_spawn(child: &Child) {
    if let Some(hook) = SPAWN_HOOK.get() {
        hook(child);
    }
}

/// The temporary files a child writes to instead of pipes (Windows only).
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
struct OutFiles {
    out: std::path::PathBuf,
    err: std::path::PathBuf,
}

#[cfg(any(windows, test))]
impl OutFiles {
    fn attach(c: &mut std::process::Command, dir: &std::path::Path) -> std::io::Result<Self> {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = |stream: &str| {
            dir.join(format!(
                "termigator-{stream}-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ))
        };
        let files = Self {
            out: path("out"),
            err: path("err"),
        };
        c.stdout(std::fs::File::create(&files.out)?)
            .stderr(std::fs::File::create(&files.err)?);
        Ok(files)
    }
}

impl Drop for OutFiles {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.out);
        let _ = std::fs::remove_file(&self.err);
    }
}

pub fn spawn(mut cmd: Command) -> Result<Running, RunnerError> {
    let program = cmd.argv.first().ok_or(RunnerError::EmptyArgv)?.clone();
    let mut c = std::process::Command::new(&program);
    c.args(&cmd.argv[1..])
        .env_clear()
        .envs(&cmd.env)
        .stdin(if cmd.stdin.is_empty() && !cmd.keep_stdin {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    platform::background_process(&mut c);
    // Win32-OpenSSH never exits while its stdout is a pipe made by std, nor while its stderr is
    // one after a refused login, so on Windows both go to private temp files read after the
    // child exits.
    // Removed when dropped, so on every way out.
    #[cfg(windows)]
    let out_files = match OutFiles::attach(&mut c, &std::env::temp_dir()) {
        Ok(files) => Some(files),
        Err(source) => return Err(RunnerError::Spawn { program, source }),
    };
    #[cfg(not(windows))]
    let out_files: Option<OutFiles> = None;
    let spawned = c.spawn();
    // shortcut: std::process::Command frees its own copy of the env unwiped, upgrade if std ever
    // offers a zeroizing env.
    drop(c);
    crate::vault::wipe_env(&mut cmd.env);
    let mut child = spawned.map_err(|source| RunnerError::Spawn { program, source })?;
    notify_spawn(&child);
    // The PID is read while the Child is still here, before the supervise thread takes it.
    let pid = child.id();

    let cap = cmd.max_output;
    let out = match child
        .stdout
        .take()
        .map(|r| capture(r, cap, cmd.stdout_chunks))
    {
        Some(Ok(handle)) => Some(handle),
        Some(Err(e)) => return Err(thread_failed(child, e)),
        None => None,
    };
    let err = match child.stderr.take().map(|r| capture(r, cap, None)) {
        Some(Ok(handle)) => Some(handle),
        Some(Err(e)) => return Err(thread_failed(child, e)),
        None => None,
    };
    let mut stdin_open = None;
    if let Some(mut w) = child.stdin.take() {
        let keep = cmd.keep_stdin.then(|| {
            let (tx, rx) = mpsc::channel();
            stdin_open = Some(tx);
            rx
        });
        let data = cmd.stdin;
        // A child that exits without reading gives EPIPE; that is not an error here.
        if let Err(e) = thread::Builder::new()
            .name("termigator-stdin".to_owned())
            .spawn(move || {
                if w.write_all(&data).is_ok()
                    && let Some(keep) = keep
                {
                    let _ = keep.recv();
                }
            })
        {
            return Err(thread_failed(child, e));
        }
    }

    let cancel = CancelHandle::default();
    let (tx, rx) = mpsc::channel();
    let flag = cancel.clone();
    let timeout = cmd.timeout;
    // The child moves into the supervisor thread only after that thread started: if the
    // thread cannot start, the child is still here to be killed and reaped (Phase 4) —
    // `Builder::spawn` would otherwise drop it un-reaped with the failed closure.
    let (child_tx, child_rx) = mpsc::channel();
    if let Err(e) = thread::Builder::new()
        .name("termigator-supervise".to_owned())
        .spawn(move || {
            // recv fails only if the starter died before sending; then nothing runs.
            if let Ok(child) = child_rx.recv() {
                let _ = tx.send(supervise(child, out, out_files, cap, err, &flag, timeout));
            }
        })
    {
        return Err(thread_failed(child, e));
    }
    // The receiver is the thread just started, blocked on this send: it cannot fail.
    let _ = child_tx.send(child);
    Ok(Running {
        cancel,
        rx,
        pid,
        stdin_open,
    })
}

/// A child that already started must not outlive a failed thread: kill its group and reap
/// it, so nothing is left running and no zombie stays (Phase 4).
fn thread_failed(mut child: Child, e: std::io::Error) -> RunnerError {
    platform::group_kill(child.id());
    let _ = child.wait();
    RunnerError::Thread(e)
}

type Captured = (Vec<u8>, bool);

fn capture<R: Read + Send + 'static>(
    mut r: R,
    cap: usize,
    mut chunks: Option<mpsc::Sender<Vec<u8>>>,
) -> std::io::Result<JoinHandle<Captured>> {
    thread::Builder::new()
        .name("termigator-capture".to_owned())
        .spawn(move || {
            let (mut data, mut truncated) = (Vec::new(), false);
            let mut buf = [0u8; 8192];
            while let Ok(n) = r.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let room = cap.saturating_sub(data.len());
                data.extend_from_slice(&buf[..n.min(room)]);
                truncated |= n > room;
                if let Some(tx) = &chunks
                    && tx.send(buf[..n].to_vec()).is_err()
                {
                    chunks = None;
                }
            }
            (data, truncated)
        })
}

fn supervise(
    mut child: Child,
    out: Option<JoinHandle<Captured>>,
    out_files: Option<OutFiles>,
    cap: usize,
    err: Option<JoinHandle<Captured>>,
    cancel: &CancelHandle,
    timeout: Option<Duration>,
) -> Outcome {
    let pid = child.id();
    let deadline = timeout.map(|t| Instant::now() + t);
    let (mut timed_out, mut cancelled) = (false, false);
    let mut term_at: Option<Instant> = None;
    let mut killed = false;
    let finished =
        |h: &Option<JoinHandle<Captured>>| h.as_ref().is_none_or(JoinHandle::is_finished);

    // The leader stays unreaped until the loop ends, so signalling its group is always safe.
    while !(platform::has_exited(&mut child) && finished(&out) && finished(&err)) {
        if let Some(t) = term_at {
            if !killed && t.elapsed() >= KILL_GRACE {
                platform::group_kill(pid);
                killed = true;
            }
        } else {
            let by_cancel = cancel.0.load(Ordering::SeqCst);
            let by_time = deadline.is_some_and(|d| Instant::now() >= d);
            if by_cancel || by_time {
                cancelled = by_cancel;
                timed_out = !by_cancel;
                platform::group_terminate(pid);
                term_at = Some(Instant::now());
            }
        }
        thread::sleep(TICK);
    }
    // A failed wait is an unknown end, never a fabricated success.
    let status = child.wait().ok();
    let join = |h: Option<JoinHandle<Captured>>| h.and_then(|h| h.join().ok()).unwrap_or_default();
    let read = |path: &std::path::Path| {
        let data = std::fs::read(path).unwrap_or_default();
        let truncated = data.len() > cap;
        (data.into_iter().take(cap).collect::<Vec<u8>>(), truncated)
    };
    let ((stdout, stdout_truncated), (stderr, stderr_truncated)) = match out_files {
        Some(files) => (read(&files.out), read(&files.err)),
        None => (join(out), join(err)),
    };
    Outcome {
        status,
        stdout,
        stderr,
        stdout_truncated,
        stderr_truncated,
        timed_out,
        cancelled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_files_go_when_the_program_does_not_start() {
        let dir = std::env::temp_dir().join(format!("tg-runner-out-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut c = std::process::Command::new(dir.join("no-such-program"));
        {
            let _files = OutFiles::attach(&mut c, &dir).unwrap();
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
            assert!(c.spawn().is_err());
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir(&dir);
    }
}
