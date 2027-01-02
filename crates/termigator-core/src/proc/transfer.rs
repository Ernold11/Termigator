//! scp under a PTY with live progress, and sftp `reget` resume.
//!
//! [`start`] runs one [`TransferJob`] on a worker thread and reports through the channel of the
//! returned [`TransferHandle`]: any number of [`Event::Progress`], then exactly one of
//! [`Event::Done`], [`Event::Failed`] or [`Event::Cancelled`]. scp draws its meter only when it
//! is the foreground process of a controlling terminal, so the job runs on a [`Pty`] of
//! 24 x [`PTY_COLUMNS`] cells (the pty child is a session leader, so its pid is the process
//! group id). The worker blocks in `read` on the master; it wakes when the output ends (the
//! kernel's EIO once every holder of the slave is gone).
//!
//! The job's environment is this process's environment plus `job.env`.
//!
//! [`start_resume`] is the sftp path for an interrupted download (scp cannot resume): the caller
//! builds the sftp argv and batch text from a path chosen here (see
//! [`crate::proto::scp::sftp_resume_argv_with`]); the worker writes the batch text with mode 0600
//! into [`private_runtime_dir`] and removes the file when the job ends, however it ends.
//! A path with a line break never reaches the batch text: `sftp_resume_argv_with` refuses it.
//!
//! Final status: cancelled -> `Cancelled` (even if the process managed to exit 0);
//! exit 0 -> `Done`; otherwise `Failed` with the last non-meter line scp printed, or `exit <rc>`
//! (`-<signal>` when killed). A program that cannot be started fails with the OS error.
//!
//! Cancelling sends `SIGTERM` to the whole process group (scp and the ssh it spawned), then
//! `SIGKILL` follows after [`KILL_GRACE`], the same policy as [`crate::proc::runner`]. The
//! group is only signalled while the leader is unreaped, so the pid cannot belong to anyone else
//!
//!
//! The sftp batch file is made with `O_EXCL` in the private runtime dir, not in `$TMPDIR`; the
//! worker reaps the child itself, so a cancelled job reports `Cancelled`, not `-15`.
//!
//! When the caller passes a [`Supervised`], the worker reports its lifecycle to the
//! [`crate::proc::supervisor::Supervisor`]: an early give-up before the process exists becomes
//! `withdrawn`, the [`Pty`] spawn outcome becomes `spawned` / `spawn_failed`, and the real
//! `wait` outcome becomes `exited` — reported in every case, exit 0 and a cancelled job alike;
//! a failed `wait` reports nothing. [`TransferHandle::cancel`] only reports `cancelled`, a
//! signal rather than an exit, and never `exited`. `start_in_process` is never reported.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[cfg(windows)]
use crate::remote::as_user::Vt;
use crate::{
    config::model::strip_space,
    paths::private_runtime_dir,
    platform,
    proc::{
        pty::{Pty, Size, Spawn},
        runner::{KILL_GRACE, notify_spawn},
        supervisor::{AttemptId, Supervisor},
    },
    remote::{
        listing::Argv,
        transfers::{PTY_COLUMNS, Progress, TransferJob, parse_progress, split_updates},
    },
};

const PTY_ROWS: u16 = 24;

/// What a worker reports. `Done`, `Failed` and `Cancelled` are final.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Progress {
        percent: u8,
        size: String,
        speed: String,
        eta: String,
    },
    Done,
    Failed {
        message: String,
    },
    Cancelled,
    /// Not final: something the job's state should say once it ends (a move kept its original).
    Note {
        message: String,
    },
    /// Not final: the failure that follows leaves the partial download worth resuming (no
    /// connection for the check, or more of the file arrived).
    PartKept,
}

/// SFTP argv, batch text, and SSH checksum argv for [`start_resume`].
pub type ResumePlan = (Vec<String>, String, Argv);

pub const RESUME_RETRY_TEXT: &str = "Could not verify the partial download. Choose Retry.";
pub const RESUME_OFFLINE_TEXT: &str =
    "Could not connect to check the partial download. Choose Resume to try again.";

#[derive(Default)]
struct State {
    /// The leader's pid while it is unreaped.
    pid: Option<u32>,
    cancelled: bool,
    shutdown: bool,
}

/// A running (or finished) transfer.
pub struct TransferHandle {
    shared: Arc<Mutex<State>>,
    events: Receiver<Event>,
    /// The supervisor tracking this attempt, if the caller passed one ([`Supervised`]).
    supervised: Option<(Arc<Supervisor>, AttemptId)>,
}

impl TransferHandle {
    /// The events of this job; disconnects after the final one.
    pub fn events(&self) -> &Receiver<Event> {
        &self.events
    }

    /// Stops the job: `SIGTERM` to its process group, `SIGKILL` after [`KILL_GRACE`]. Safe to
    /// call at any time, also before the process exists and after it ended.
    pub fn cancel(&self) {
        self.stop(false);
    }

    fn stop(&self, shutdown: bool) {
        // Report first, then signal: `cancelled` is a signal, not an exit. `exited` is
        // reported by the worker from its real `wait`, never from here.
        if let Some((supervisor, attempt)) = &self.supervised {
            supervisor.cancelled(*attempt);
        }
        let mut st = lock(&self.shared);
        st.shutdown |= shutdown;
        if !st.cancelled {
            st.cancelled = true;
            terminate(&self.shared, &st);
        }
    }
}

/// Cancel all running jobs before waiting, with one deadline for the whole queue.
pub fn cancel_for_shutdown<'a>(handles: impl Iterator<Item = &'a TransferHandle> + Clone) {
    let deadline = Instant::now() + Duration::from_millis(1200);
    for handle in handles.clone() {
        handle.stop(true);
    }
    for handle in handles {
        while let Ok(event) = handle
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            if matches!(event, Event::Done | Event::Failed { .. } | Event::Cancelled)
                || Instant::now() >= deadline
            {
                break;
            }
        }
        if Instant::now() >= deadline {
            break;
        }
    }
}

/// The supervisor tracking one started attempt ([`crate::proc::supervisor::Supervised`]):
/// shared with the as-user shell ([`crate::remote::as_user`]), which reports its
/// lifecycle the same way.
pub use crate::proc::supervisor::Supervised;

fn lock(shared: &Mutex<State>) -> MutexGuard<'_, State> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// TERM now, KILL later, only while the leader is unreaped (`pid` is `Some`).
fn terminate(shared: &Arc<Mutex<State>>, st: &State) {
    let Some(pid) = st.pid else { return };
    platform::group_terminate(pid);
    let shared = Arc::clone(shared);
    if let Err(e) = thread::Builder::new()
        .name("termigator-kill-timer".to_owned())
        .spawn(move || {
            thread::sleep(KILL_GRACE);
            if let Some(pid) = lock(&shared).pid {
                platform::group_kill(pid);
            }
        })
    {
        // A thread that cannot start must not leave a TERM un-escalated: kill now (P4-5).
        eprintln!("termigator: cannot start the kill timer thread: {e}");
        platform::group_kill(pid);
    }
}

/// Runs `job` (its `argv` and `env`) on a worker thread. `sup`, when given, tracks the attempt
/// with the caller's [`Supervisor`].
pub fn start(job: TransferJob, sup: Option<Supervised>) -> TransferHandle {
    spawn_worker(job, None, sup)
}

/// Resumes an interrupted download with sftp. `build` gets the path of the (not yet existing)
/// batch file and the length of the local part. The worker verifies it over SSH before starting
/// SFTP. `job` supplies the environment; its `argv` is ignored. `sup` tracks the attempt with
/// the caller's [`Supervisor`].
pub fn start_resume<F>(job: TransferJob, sup: Option<Supervised>, build: F) -> TransferHandle
where
    F: FnOnce(&str, u64) -> Result<ResumePlan, String> + Send + 'static,
{
    spawn_worker(job, Some(Box::new(build)), sup)
}

/// Runs `work` on a worker thread instead of a process (the experimental Files shell as another
/// user, [`crate::remote::as_user::transfer`]): it reports with the callback and polls the
/// cancel check. The final event follows the same rules as [`start`]: cancelled wins.
pub fn start_in_process<F>(work: F) -> TransferHandle
where
    F: FnOnce(&dyn Fn() -> bool, &mut dyn FnMut(Event)) -> Result<(), String> + Send + 'static,
{
    start_in_process_supervised(None, move |_, cancelled, report| work(cancelled, report))
}

/// The worker owns a begun attempt and reports its spawn and exit. The handle reports
/// cancellation before making it visible to the worker.
pub fn start_in_process_supervised<F>(sup: Option<Supervised>, work: F) -> TransferHandle
where
    F: FnOnce(
            Option<Supervised>,
            &(dyn Fn() -> bool + Sync),
            &mut dyn FnMut(Event),
        ) -> Result<(), String>
        + Send
        + 'static,
{
    start_in_process_with_shutdown(sup, move |sup, cancelled, _, report| {
        work(sup, cancelled, report)
    })
}

/// Like `start_in_process_supervised`, with a separate application-close signal for workers
/// that normally wait longer for the remote operation to stop cleanly.
pub fn start_in_process_with_shutdown<F>(sup: Option<Supervised>, work: F) -> TransferHandle
where
    F: FnOnce(
            Option<Supervised>,
            &(dyn Fn() -> bool + Sync),
            &dyn Fn() -> bool,
            &mut dyn FnMut(Event),
        ) -> Result<(), String>
        + Send
        + 'static,
{
    let supervised = sup.as_ref().map(|s| (Arc::clone(&s.supervisor), s.attempt));
    let shared = Arc::new(Mutex::new(State::default()));
    let (tx, rx) = mpsc::channel();
    let flag = Arc::clone(&shared);
    let spawned = thread::Builder::new()
        .name("transfer-worker".to_owned())
        .spawn(move || {
            let cancelled = || lock(&flag).cancelled;
            let result = work(sup, &cancelled, &|| lock(&flag).shutdown, &mut |e| {
                let _ = tx.send(e);
            });
            let _ = tx.send(match result {
                _ if cancelled() => Event::Cancelled,
                Ok(()) => Event::Done,
                Err(message) => Event::Failed { message },
            });
        });
    if let Err(e) = spawned {
        if let Some((supervisor, attempt)) = &supervised {
            supervisor.withdrawn(*attempt);
        }
        let (tx, rx) = mpsc::channel();
        let _ = tx.send(failed(e.to_string()));
        return TransferHandle {
            shared,
            events: rx,
            supervised: None,
        };
    }
    TransferHandle {
        shared,
        events: rx,
        supervised,
    }
}

type Build = Box<dyn FnOnce(&str, u64) -> Result<ResumePlan, String> + Send>;

fn spawn_worker(job: TransferJob, build: Option<Build>, sup: Option<Supervised>) -> TransferHandle {
    let shared = Arc::new(Mutex::new(State::default()));
    let (tx, rx) = mpsc::channel();
    let worker_shared = Arc::clone(&shared);
    let worker_tx = tx.clone();
    let tracked = sup.as_ref().map(|s| (Arc::clone(&s.supervisor), s.attempt));
    let name = format!("transfer-{}", job.id);
    let spawned = thread::Builder::new().name(name).spawn(move || {
        let last = run(job, build, sup, &worker_shared, &worker_tx);
        let _ = worker_tx.send(last);
    });
    if let Err(e) = spawned {
        // The worker (and its `sup`) never ran: the attempt gave up before any process.
        if let Some((supervisor, attempt)) = &tracked {
            supervisor.withdrawn(*attempt);
        }
        let _ = tx.send(Event::Failed {
            message: e.to_string(),
        });
    }
    TransferHandle {
        shared,
        events: rx,
        supervised: tracked,
    }
}

/// Removes the batch file when dropped.
struct BatchFile(PathBuf);

impl Drop for BatchFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn failed(message: impl Into<String>) -> Event {
    Event::Failed {
        message: message.into(),
    }
}

fn progress(p: Progress) -> Event {
    Event::Progress {
        percent: p.percent,
        size: p.size,
        speed: p.rate,
        eta: p.eta,
    }
}

/// Reports a give-up before the process exists: the attempt gave up while still `Armed`.
fn report_withdrawn(sup: &Option<Supervised>) {
    if let Some(sup) = sup {
        sup.supervisor.withdrawn(sup.attempt);
    }
}

/// Whether the server's file starts with the local part, or why that cannot be told.
fn verify_prefix(
    argv: Argv,
    env: &BTreeMap<OsString, OsString>,
    local: &Path,
    len: u64,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), &'static str> {
    let (sum, size) = local_checksum(local, len, cancelled).ok_or(RESUME_RETRY_TEXT)?;
    if cancelled() {
        return Err(RESUME_RETRY_TEXT);
    }
    let text = remote_checksum(argv, env, cancelled)?;
    let mut fields = text.split_ascii_whitespace();
    let same = fields.next().and_then(|s| s.parse().ok()) == Some(sum)
        && fields.next().and_then(|s| s.parse().ok()) == Some(size)
        && fields.next().is_none();
    same.then_some(()).ok_or(RESUME_RETRY_TEXT)
}

fn remote_checksum(
    argv: Argv,
    env: &BTreeMap<OsString, OsString>,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, &'static str> {
    let no = RESUME_RETRY_TEXT;
    let output = tempfile::NamedTempFile::new().map_err(|_| no)?;
    let mut argv = argv.into_iter().map(platform::os_string_from_vec);
    let mut cmd = Command::new(argv.next().ok_or(no)?);
    cmd.args(argv)
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .stdout(output.reopen().map_err(|_| no)?)
        .stderr(Stdio::null());
    platform::background_process(&mut cmd);
    let mut child = cmd.spawn().map_err(|_| no)?;
    drop(cmd);
    notify_spawn(&child);
    loop {
        if cancelled() {
            platform::group_kill(child.id());
            let _ = child.kill();
            let _ = child.wait();
            return Err(no);
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            // ssh itself failed, not the command on the server (5 and 6: sshpass).
            Ok(Some(status)) if matches!(status.code(), Some(255 | 5 | 6) | None) => {
                return Err(RESUME_OFFLINE_TEXT);
            }
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            _ => return Err(no),
        }
    }
    let mut text = String::new();
    let read = output.as_file().take(1025).read_to_string(&mut text);
    match read {
        Ok(n) if n <= 1024 => Ok(text),
        _ => Err(no),
    }
}

// POSIX cksum includes the byte count in the CRC. The extra byte proves that head succeeded.
fn local_checksum(local: &Path, len: u64, cancelled: &dyn Fn() -> bool) -> Option<(u32, u64)> {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let mut crc = (i as u32) << 24;
            let mut bit = 0;
            while bit < 8 {
                crc = (crc << 1) ^ if crc >> 31 == 0 { 0 } else { 0x04c11db7 };
                bit += 1;
            }
            table[i] = crc;
            i += 1;
        }
        table
    };
    let update = |crc: u32, byte: u8| (crc << 8) ^ TABLE[((crc >> 24) as u8 ^ byte) as usize];
    let size = len.checked_add(1)?;
    let mut file = File::open(local).ok()?.take(size);
    let mut buf = [0; 64 * 1024];
    let mut crc = 0;
    while !cancelled() {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            if file.limit() != 1 {
                return None;
            }
            crc = update(crc, b'x');
            let mut count = size;
            while count != 0 {
                crc = update(crc, count as u8);
                count >>= 8;
            }
            return Some((!crc, size));
        }
        for &byte in &buf[..n] {
            crc = update(crc, byte);
        }
    }
    None
}

fn run(
    job: TransferJob,
    build: Option<Build>,
    sup: Option<Supervised>,
    shared: &Arc<Mutex<State>>,
    tx: &Sender<Event>,
) -> Event {
    let cancelled = || lock(shared).cancelled;
    let mut env: BTreeMap<OsString, OsString> = platform::process_env();
    env.extend(job.env.into_iter().map(|(k, v)| {
        (
            OsString::from(k),
            platform::os_string_from_vec(v.expose().to_vec()),
        )
    }));
    let mut batch_guard = None;
    let mut resumed_from = None;
    let resumed_argv = build.map(|build| -> Result<Vec<OsString>, String> {
        if cancelled() {
            return Err(RESUME_RETRY_TEXT.to_owned());
        }
        let dir = private_runtime_dir(&[])
            .ok_or("Cannot create a private directory for the sftp batch file.")?;
        let path = batch_path(&dir, job.id);
        let path_str = path
            .to_str()
            .ok_or("The sftp batch file path is not valid UTF-8.")?;
        let meta = job.local.symlink_metadata();
        let (plan_argv, text, prefix) =
            build(path_str, meta.as_ref().map_or(0, std::fs::Metadata::len))?;
        let meta = meta
            .ok()
            .filter(std::fs::Metadata::is_file)
            .ok_or(RESUME_RETRY_TEXT)?;
        let len = meta.len();
        verify_prefix(prefix, &env, &job.local, len, &cancelled)?;
        if !job.local.symlink_metadata().is_ok_and(|after| {
            after.is_file() && after.len() == len && after.modified().ok() == meta.modified().ok()
        }) {
            return Err(RESUME_RETRY_TEXT.to_owned());
        }
        resumed_from = Some(len);
        // shortcut: the source can change between the check and reget; use a remote snapshot
        // if the transfer must be atomic with the check.
        batch_guard = Some(write_private(path, &text).map_err(|e| e.to_string())?);
        Ok(plan_argv.into_iter().map(OsString::from).collect())
    });
    let argv = match resumed_argv {
        None => job
            .argv
            .into_iter()
            .map(platform::os_string_from_vec)
            .collect(),
        Some(Ok(argv)) if !cancelled() => argv,
        Some(result) => {
            report_withdrawn(&sup);
            crate::vault::wipe_env(&mut env);
            if cancelled() {
                return Event::Cancelled;
            }
            let why = result.err().unwrap_or_else(|| RESUME_RETRY_TEXT.to_owned());
            if why == RESUME_OFFLINE_TEXT {
                let _ = tx.send(Event::PartKept);
            }
            return failed(why);
        }
    };
    let mut spec = Spawn {
        argv,
        env,
        cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")),
        size: Size {
            cols: PTY_COLUMNS,
            rows: PTY_ROWS,
        },
    };
    let spawned = Pty::spawn(&spec);
    crate::vault::wipe_env(&mut spec.env);
    let mut pty = match spawned {
        Ok(p) => {
            if let Some(sup) = &sup {
                sup.supervisor
                    .spawned(sup.attempt, Some(p.pid()), sup.observed);
            }
            p
        }
        Err(e) => {
            if let Some(sup) = &sup {
                sup.supervisor.spawn_failed(sup.attempt);
            }
            return failed(e.to_string());
        }
    };
    {
        let mut st = lock(shared);
        st.pid = Some(pty.pid());
        if st.cancelled {
            terminate(shared, &st); // cancelled before the process existed
        }
    }

    let mut out = match Output::new(&mut pty) {
        Ok(o) => o,
        Err(e) => return failed(e.to_string()),
    };
    let mut pending = String::new();
    let mut last_text = String::new();
    let mut shown = String::new();
    loop {
        let data = out.read(&mut pty);
        if data.is_empty() {
            break; // the pty closed: the job is over
        }
        let chunk = String::from_utf8_lossy(&data);
        let (lines, rest) = split_updates(&pending, &chunk);
        pending = rest;
        for line in lines {
            if line == shown {
                continue;
            }
            match parse_progress(&line) {
                Some(p) => {
                    let _ = tx.send(progress(p));
                }
                None => last_text = strip_space(&line).to_owned(),
            }
        }
        // scp ends a meter line only when it draws the next one, a second later: show it now.
        if pending.trim_end().ends_with("ETA")
            && let Some(p) = parse_progress(&pending)
        {
            let _ = tx.send(progress(p));
            shown.clone_from(&pending);
        }
    }
    // From here no signal may reach the pid: it is reaped next.
    let cancelled = {
        let mut st = lock(shared);
        st.pid = None;
        st.cancelled
    };
    let status = pty.wait();
    drop(batch_guard);
    // Report the real end to the supervisor: only from this wait, and in every case —
    // exit 0, a failure and a cancelled job alike. A failed wait reports nothing.
    if let Some(sup) = &sup
        && let Ok(s) = &status
    {
        let rc = s
            .code()
            .or_else(|| platform::exit_signal(s).map(|n| -n))
            .unwrap_or(-1);
        sup.supervisor.exited(sup.attempt, rc);
    }
    if cancelled {
        return Event::Cancelled;
    }
    if !strip_space(&pending).is_empty() && parse_progress(&pending).is_none() {
        last_text = strip_space(&pending).to_owned();
    }
    match status {
        Ok(s) if s.success() => Event::Done,
        Ok(s) => {
            // shortcut: a connection lost before the first new byte offers Retry, like a server
            // without sftp; offer both buttons if that turns out to happen.
            if resumed_from.is_some_and(|len| job.local.metadata().is_ok_and(|m| m.len() > len)) {
                let _ = tx.send(Event::PartKept);
            }
            let rc = s
                .code()
                .or_else(|| platform::exit_signal(&s).map(|n| -n))
                .unwrap_or(-1);
            failed(if last_text.is_empty() {
                format!("exit {rc}")
            } else {
                last_text
            })
        }
        Err(e) => failed(e.to_string()),
    }
}

/// The job's output. Unix reads the pty itself (EIO once the child is gone). A ConPTY never reports
/// the child's exit as EOF, so on Windows a thread reads and the exit is noticed through `try_wait`.
#[cfg(unix)]
struct Output;

#[cfg(unix)]
impl Output {
    fn new(_pty: &mut Pty) -> std::io::Result<Self> {
        Ok(Self)
    }

    fn read(&mut self, pty: &mut Pty) -> Vec<u8> {
        let mut buf = [0u8; 4096];
        let n = pty.read(&mut buf).unwrap_or(0);
        buf[..n].to_vec()
    }
}

#[cfg(windows)]
struct Output {
    rx: Receiver<Vec<u8>>,
    vt: Vt,
    input: Box<dyn Write + Send>, // dropping the writer would close the child's input early
}

#[cfg(windows)]
impl Output {
    fn new(pty: &mut Pty) -> std::io::Result<Self> {
        use std::io::Read;
        let (mut reader, input) = pty.take_streams().map_err(std::io::Error::other)?;
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("termigator-transfer-output".to_owned())
            .spawn(move || {
                let mut b = [0u8; 4096];
                while let Ok(n) = reader.read(&mut b) {
                    if n == 0 || tx.send(b[..n].to_vec()).is_err() {
                        break;
                    }
                }
            })
            .map_err(std::io::Error::other)?;
        Ok(Self {
            rx,
            vt: Vt::default(),
            input,
        })
    }

    fn read(&mut self, pty: &mut Pty) -> Vec<u8> {
        use std::{sync::mpsc::RecvTimeoutError, time::Duration};
        let mut wait = Duration::from_millis(100);
        loop {
            match self.rx.recv_timeout(wait) {
                Ok(v) => {
                    // The console host may put cursor sequences around the meter, which then would
                    // not parse. It also asks where the cursor is (`ESC[6n`) and stops the child
                    // until a host answers; there is no terminal here, so say "row 1, column 1".
                    let (text, queries) = self.vt.feed(&v);
                    if queries > 0 {
                        let _ = self.input.write_all(&b"\x1b[1;1R".repeat(queries));
                        let _ = self.input.flush();
                    }
                    if text.is_empty() {
                        continue;
                    }
                    return text;
                }
                Err(RecvTimeoutError::Disconnected) => return Vec::new(),
                // Exited: one last short wait for output still in flight, then the job is over.
                Err(RecvTimeoutError::Timeout) if matches!(pty.try_wait(), Ok(Some(_))) => {
                    if wait == Duration::from_millis(100) {
                        wait = Duration::from_millis(300);
                    } else {
                        return Vec::new();
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

fn batch_path(dir: &Path, job_id: u64) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    dir.join(format!(
        "termigator-resume-{}-{job_id}-{nanos}.sftp",
        std::process::id()
    ))
}

fn write_private(path: PathBuf, text: &str) -> std::io::Result<BatchFile> {
    let mut f =
        platform::private_file(OpenOptions::new().write(true).create_new(true)).open(&path)?;
    let guard = BatchFile(path);
    f.write_all(text.as_bytes())?;
    Ok(guard)
}
