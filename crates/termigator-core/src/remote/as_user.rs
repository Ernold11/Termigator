//! Files as another user (experimental): the panel's commands run in a shell that a
//! user-supplied switch command opened (`sudo su - func`), for accounts nobody logs in to.
//!
//! SFTP and the panel's own ssh commands cannot change user after login, and sudo's credential
//! cache is per terminal. So one `ssh -tt <host> '<switch command>'` stays open. A line sent just
//! before the command says the login is over ([`announced`]); only then may sudo ask for
//! a password ([`Step::Password`]; the text is the server's own prompt, nothing else is sent while
//! it is open), then the new user's shell becomes a non-interactive `sh` with echo off (no prompt,
//! no line editor, no `ENV` file). Each request is a script (and optional stdin) sent in base64
//! lines that stay below the terminal's 4096-byte line limit; the reply comes back as base64
//! between `<key>_<n>_O`, `_E` and `_R_<rc>` markers (`_` is not in the base64 alphabet, the key
//! is random per shell). One shell serves one request at a time.
//!
//! Needs `sh`, `base64`, `mktemp` and `id` on the host; data lives in a private `mktemp -d`
//! directory of the new user (`termigator-files.*`), emptied after each request. su / sudo may
//! kill the shell before its exit trap removes it, so a new shell removes that user's old ones
//! (empty after an hour, any after a day).
//!
//! On Windows `ssh.exe` runs on a ConPTY: Win32-OpenSSH (9.5) through std pipes blocks its loop
//! on reading stdin and hands output on only after the next input, so a sudo prompt would never
//! show. The ConPTY's escape sequences are dropped from the output ([`Vt`]).

use std::{
    collections::BTreeMap,
    ffi::OsString,
    io::{Read, Write},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};

use crate::{
    config::{doc::Value, model::value_str},
    proc::supervisor::Supervised,
    remote::listing::machine_key,
    vault::Secret,
};

/// The connection field holding the switch command; empty or missing = off.
pub const FIELD: &str = "files_switch_command";
/// Silence that ends a burst of output (motd, prompt) before it is judged.
const QUIET: Duration = Duration::from_millis(1200);
/// How long the login may take; nothing is typed before it is over.
const LOGIN_TIMEOUT: Duration = Duration::from_secs(60);
/// How long the switch command may take to say something before the shell is taken as silent: a
/// wrong guess costs a password attempt, a silent shell only the wait.
const FIRST_OUTPUT: Duration = Duration::from_secs(30);
/// How long sudo may take to answer a password (`pam_faildelay` and slow PAM stacks).
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);
const READY_TIMEOUT: Duration = Duration::from_secs(15);
/// A request with no output for this long has hung: the shell is given up.
const IDLE_TIMEOUT: Duration = Duration::from_secs(120);
/// The reply when a request did not arrive whole. No `'` in it: the shell quotes it.
const NO_SPACE: &str = "Not done: there may be no space in the temporary folder on the server.";
/// Base64 characters per line: canonical mode cuts lines at 4096 bytes.
const LINE: usize = 3000;
/// Largest stdin / stdout of one request (whole files go through memory).
pub const MAX_DATA: usize = 512 << 20;

/// What [`announced`] makes the server say once the login is over.
const STARTED: &str = "TG-STARTED";

/// `switch` as the server runs it: a line that says the login is over, then the command. Until
/// that line nothing is typed, as it would be taken for the answer to a question still to come.
/// The quotes keep the word itself out of the command line, which `ssh -v` prints.
pub fn announced(switch: &[u8]) -> Vec<u8> {
    [b"echo TG-''STARTED; ", switch].concat()
}

/// Where starting the shell stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// The server asks something (its last line or two, as shown): answer with [`Shell::answer`].
    Password(String),
    /// The shell is ready; the user it runs as.
    Ready(String),
    /// It ended or never answered; the reason with the server's last words.
    Failed(String),
}

/// One request's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub rc: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Default)]
struct Buf {
    data: Vec<u8>,
    /// Readers (stdout, stderr) that reached the end.
    ended: u8,
    last: Option<Instant>,
}

#[derive(Default)]
struct Io {
    buf: Mutex<Buf>,
    cv: Condvar,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

type Input = Arc<Mutex<Option<Box<dyn Write + Send>>>>;
#[cfg(not(windows))]
type Proc = std::process::Child;
#[cfg(windows)]
type Proc = crate::proc::pty::Pty;

/// The shell as the other user.
pub struct Shell {
    io: Arc<Io>,
    stdin: Input,
    child: Arc<Mutex<Proc>>,
    key: String,
    next: AtomicU64,
    one_at_a_time: Mutex<()>,
    dead: AtomicBool,
    user: Mutex<String>,
    /// The supervisor attempt of the shell's process (U2), consumed by the one real
    /// `exited` report: a cancel is a signal and never consumes it, and a repeated
    /// `stop()` (it runs again through `Drop`) finds nothing to report.
    sup: Mutex<Option<Supervised>>,
}

impl std::fmt::Debug for Shell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shell").finish_non_exhaustive()
    }
}

/// The spawned process's pid: a Unix `Child::id()`, a Windows `Pty::pid()`.
fn pid_of(child: &Proc) -> u32 {
    #[cfg(unix)]
    {
        child.id()
    }
    #[cfg(windows)]
    {
        child.pid()
    }
}

impl Shell {
    /// Starts `argv` (the `ssh -tt … '<switch command>'` of [`crate::remote::listing::RemoteOps::as_user_argv`];
    /// tests pass a stand-in) with exactly `env`. When `sup` is given, the process is tracked
    /// by the [`Supervisor`]: a failed start reports `spawn_failed`, a started one
    /// `spawned` (the process's real pid), and `stop()` reports `cancelled` for a process
    /// still alive at entry and the one real `exited` from its reap. Then call
    /// [`Shell::settle`].
    pub fn spawn(
        argv: &[OsString],
        mut env: BTreeMap<OsString, OsString>,
        sup: Option<Supervised>,
    ) -> Result<Self, String> {
        // The key is drawn before the process exists: the only reportable failure is the
        // start itself, and nothing is ever left running without a Shell over it.
        let mut raw = [0u8; 8];
        getrandom::fill(&mut raw).map_err(|e| format!("No system randomness: {e}"))?;
        let io = Arc::new(Io::default());
        let started = start(argv, &env, &io);
        crate::vault::wipe_env(&mut env);
        let (child, stdin) = match started {
            Ok(started) => {
                if let Some(sup) = &sup {
                    sup.supervisor.spawned(
                        sup.attempt,
                        Some(pid_of(&lock(&started.0))),
                        sup.observed,
                    );
                }
                started
            }
            Err(e) => {
                if let Some(sup) = &sup {
                    sup.supervisor.spawn_failed(sup.attempt);
                }
                return Err(e);
            }
        };
        let key = format!(
            "TG{}",
            raw.iter().map(|b| format!("{b:02x}")).collect::<String>()
        );
        Ok(Self {
            io,
            stdin,
            child,
            key,
            next: AtomicU64::new(1),
            one_at_a_time: Mutex::new(()),
            dead: AtomicBool::new(false),
            user: Mutex::new(String::new()),
            sup: Mutex::new(sup),
        })
    }

    /// After [`Shell::spawn`]: waits for the login to be over ([`announced`]), then for the switch
    /// command's first words, and either reports a question or, when the new shell is there (or
    /// silent), sets it up.
    pub fn settle(&self) -> Step {
        if let Err(text) = self.logged_in() {
            return Step::Failed(text);
        }
        match self.quiet_after(0, FIRST_OUTPUT) {
            Err(text) => Step::Failed(text),
            Ok(None) => self.setup(), // nothing said: a silent shell
            Ok(Some(text)) => prompt_in(&text).map_or_else(|| self.setup(), Step::Password),
        }
    }

    /// Waits for the line of [`announced`] and drops everything up to it (a banner, ssh's warnings).
    fn logged_in(&self) -> Result<(), String> {
        let deadline = Instant::now() + LOGIN_TIMEOUT;
        let mut b = lock(&self.io.buf);
        loop {
            if let Some(i) = find(&b.data, STARTED.as_bytes()) {
                b.data.drain(..i + STARTED.len());
                return Ok(());
            }
            if b.ended == 2 {
                return Err(ended_text(&b.data));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(format!(
                    "The login did not finish. Last output: {}",
                    last_lines(&plain(&b.data), 2)
                ));
            }
            b = self
                .io
                .cv
                .wait_timeout(b, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Types `secret` and a line end at the open question, then judges only what came after it:
    /// sudo may take seconds, and a setup line sent before its verdict would be read as the next
    /// password attempt.
    pub fn answer(&self, secret: &Secret) -> Step {
        let from = lock(&self.io.buf).data.len();
        let mut line = secret.expose().to_vec();
        line.push(b'\n');
        let sent = self.write(&line);
        zeroize::Zeroize::zeroize(&mut line);
        if let Err(e) = sent {
            return Step::Failed(e);
        }
        match self.quiet_after(from, ANSWER_TIMEOUT) {
            Err(text) => Step::Failed(text),
            Ok(None) => Step::Failed("No answer after the password.".to_owned()),
            Ok(Some(text)) => prompt_in(&text).map_or_else(|| self.setup(), Step::Password),
        }
    }

    /// Waits until something other than white space (or password feedback) arrived after byte `from` and the output then
    /// paused for [`QUIET`]; returns the visible text after `from`. `None` when nothing came within
    /// `first`; `Err` when the process ended.
    fn quiet_after(&self, from: usize, first: Duration) -> Result<Option<String>, String> {
        let start = Instant::now();
        let mut b = lock(&self.io.buf);
        loop {
            let new = b.data.get(from..).unwrap_or_default();
            // sudo-rs echoes a `*` per typed character and judges seconds later.
            let said = plain(new).chars().any(|c| !c.is_whitespace() && c != '*');
            if b.ended == 2 {
                return Err(ended_text(&b.data));
            }
            let since = b.last.map_or(Duration::ZERO, |t| t.elapsed());
            if said && since >= QUIET {
                return Ok(Some(plain(new)));
            }
            if !said && start.elapsed() >= first {
                return Ok(None);
            }
            let wait = if said { QUIET - since } else { QUIET };
            b = self
                .io
                .cv
                .wait_timeout(b, wait)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Replaces the new user's shell with the request loop and waits for its first answer.
    fn setup(&self) -> Step {
        // Whatever the login shell is (bash, zsh, fish, csh), this one line starts `sh` without
        // echo; stderr away from the terminal makes it non-interactive (no prompt, no readline).
        // The leading space and the unset keep it out of the user's history file.
        if let Err(e) = self
            .write(b" unset HISTFILE; exec sh -c 'stty -echo 2>/dev/null; exec sh 2>/dev/null'\n")
        {
            return Step::Failed(e);
        }
        // A line editor still reading may drop typeahead: let the exec happen first.
        thread::sleep(QUIET);
        let k = &self.key;
        let script = format!(
            "umask 077; K={k}; D=\"${{TMPDIR:-/tmp}}\"; \
             find \"$D\" -maxdepth 1 -name 'termigator-files.*' -user \"$(id -u)\" -mmin +60 -empty -exec rmdir {{}} + 2>/dev/null; \
             find \"$D\" -maxdepth 1 -name 'termigator-files.*' -user \"$(id -u)\" -mmin +1440 -exec rm -rf {{}} + 2>/dev/null; \
             T=$(mktemp -d \"$D/termigator-files.XXXXXX\") || exit 1; trap 'rm -rf \"$T\"' EXIT; trap 'exit 1' HUP TERM INT\n\
             __tg() {{ if [ -f \"$T/i\" ]; then base64 -d <\"$T/i\" >\"$T/d\"; else true >\"$T/d\"; fi && \
             base64 -d <\"$T/s\" >\"$T/c\" && [ -z \"$F\" ] && [ \"$(wc -c <\"$T/c\")\" -eq \"$2\" ] && \
             [ \"$(wc -c <\"$T/d\")\" -eq \"$3\" ] || {{ rm -f \"$T/s\" \"$T/i\" \"$T/d\" \"$T/c\"; \
             printf '%s_%s_O\\n%s_%s_E\\n' \"$K\" \"$1\" \"$K\" \"$1\"; \
             printf %s '{NO_SPACE}' | base64; printf '%s_%s_R_1\\n' \"$K\" \"$1\"; return; }}; \
             (cd 2>/dev/null; sh \"$T/c\") <\"$T/d\" >\"$T/o\" 2>\"$T/e\"; r=$?; \
             rm -f \"$T/s\" \"$T/i\" \"$T/d\" \"$T/c\"; printf '%s_%s_O\\n' \"$K\" \"$1\"; base64 <\"$T/o\"; \
             printf '%s_%s_E\\n' \"$K\" \"$1\"; base64 <\"$T/e\"; rm -f \"$T/o\" \"$T/e\"; \
             printf '%s_%s_R_%s\\n' \"$K\" \"$1\" \"$r\"; }}\n\
             command -v base64 >/dev/null 2>&1 || {{ printf '%s_NOBASE64\\n' \"$K\"; exit 1; }}; \
             printf '%s_READY_%s\\n' \"$K\" \"$(id -un)\"\n"
        );
        let from = lock(&self.io.buf).data.len();
        if let Err(e) = self.write(script.as_bytes()) {
            return Step::Failed(e);
        }
        let ready = format!("{k}_READY_");
        let nobase64 = format!("{k}_NOBASE64");
        let deadline = Instant::now() + READY_TIMEOUT;
        let mut b = lock(&self.io.buf);
        loop {
            let new = b.data.get(from..).unwrap_or_default();
            if let Some(i) = find(new, ready.as_bytes()) {
                let rest = &new[i + ready.len()..];
                if let Some(end) = rest.iter().position(|c| *c == b'\n') {
                    let user = String::from_utf8_lossy(&rest[..end]).trim().to_owned();
                    b.data.clear();
                    lock(&self.user).clone_from(&user);
                    return Step::Ready(user);
                }
            }
            if find(new, nobase64.as_bytes()).is_some() {
                return Step::Failed("The host has no base64 command.".to_owned());
            }
            if b.ended == 2 {
                return Step::Failed(ended_text(&b.data));
            }
            let now = Instant::now();
            if now >= deadline {
                return Step::Failed(format!(
                    "The shell did not answer. Last output: {}",
                    last_lines(&plain(new), 2)
                ));
            }
            b = self
                .io
                .cv
                .wait_timeout(b, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn write(&self, bytes: &[u8]) -> Result<(), String> {
        let mut w = lock(&self.stdin);
        let w = w.as_mut().ok_or("The shell has ended.")?;
        w.write_all(bytes)
            .and_then(|()| w.flush())
            .map_err(|e| format!("The shell has ended ({e})."))
    }

    /// The user it runs as, once [`Step::Ready`].
    pub fn user(&self) -> String {
        lock(&self.user).clone()
    }

    /// The shell ended or was given up.
    pub fn is_dead(&self) -> bool {
        self.dead.load(Ordering::SeqCst) || lock(&self.io.buf).ended == 2
    }

    /// Runs `script` with `sh` (from the user's home, stdin from `stdin` or empty) and returns its
    /// exit code and output. `progress` gets the bytes of stdin sent (with `stdin`) or of stdout
    /// received (without) so far;
    /// `cancelled` is polled: a cancelled upload never runs its command, a running one is left to
    /// finish and its reply skipped.
    pub fn exec(
        &self,
        script: &[u8],
        stdin: Option<&[u8]>,
        cancelled: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(u64),
    ) -> Result<Reply, String> {
        let _one = lock(&self.one_at_a_time);
        if self.is_dead() {
            return Err("The shell as the other user has ended.".to_owned());
        }
        if stdin.is_some_and(|s| s.len() > MAX_DATA) {
            return Err("Too large for the experimental mode (512 MiB).".to_owned());
        }
        let n = self.next.fetch_add(1, Ordering::SeqCst);
        // Recreated if another session's cleanup took it while this one sat idle.
        // F: an append failed. The sizes sent with `__tg` catch a short write that did not say so.
        let mut out = b"F=; mkdir -p \"$T\"; rm -f \"$T/s\" \"$T/i\"\n".to_vec();
        push_lines(&mut out, "s", script);
        self.write(&out)?;
        if let Some(data) = stdin {
            let encoded = STANDARD.encode(data);
            let mut sent = 0u64;
            for chunk in encoded.as_bytes().chunks(LINE) {
                if cancelled() {
                    self.write(b"rm -f \"$T/s\" \"$T/i\"\n")?;
                    return Err("Cancelled.".to_owned());
                }
                let mut line = b"printf %s '".to_vec();
                line.extend_from_slice(chunk);
                line.extend_from_slice(b"' >>\"$T/i\" || F=1\n");
                self.write(&line)?;
                sent += (chunk.len() as u64) * 3 / 4;
                progress(sent.min(data.len() as u64));
            }
        }
        let sizes = (script.len(), stdin.map_or(0, <[u8]>::len));
        self.write(format!("__tg {n} {} {}\n", sizes.0, sizes.1).as_bytes())?;
        // An upload's progress is its stdin; a download's is the stdout coming back.
        let mut quiet = |_| {};
        self.wait_reply(
            n,
            cancelled,
            if stdin.is_some() {
                &mut quiet
            } else {
                progress
            },
        )
    }

    fn wait_reply(
        &self,
        n: u64,
        cancelled: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(u64),
    ) -> Result<Reply, String> {
        let k = &self.key;
        let (o, e, r) = (
            format!("{k}_{n}_O"),
            format!("{k}_{n}_E"),
            format!("{k}_{n}_R_"),
        );
        let asked = Instant::now();
        let mut b = lock(&self.io.buf);
        loop {
            if let Some(ri) = find(&b.data, r.as_bytes())
                && let Some(len) = b.data[ri..].iter().position(|c| *c == b'\n')
            {
                let rc_text = String::from_utf8_lossy(&b.data[ri + r.len()..ri + len]);
                let rc = rc_text.trim().parse::<i32>().unwrap_or(-1);
                let section = |start: &str, end: usize| -> Result<Vec<u8>, String> {
                    let s = find(&b.data[..end], start.as_bytes())
                        .ok_or("The reply is incomplete.")?
                        + start.len();
                    let body: Vec<u8> = b.data[s..end]
                        .iter()
                        .copied()
                        .filter(|c| !c.is_ascii_whitespace())
                        .collect();
                    STANDARD
                        .decode(body)
                        .map_err(|_| "The reply is damaged.".to_owned())
                };
                let reply = (|| {
                    let ei = find(&b.data[..ri], e.as_bytes()).ok_or("The reply is incomplete.")?;
                    Ok(Reply {
                        rc,
                        stdout: section(&o, ei)?,
                        stderr: section(&e, ri)?,
                    })
                })();
                b.data.drain(..ri + len + 1);
                return reply;
            }
            if b.ended == 2 {
                return Err(ended_text(&b.data));
            }
            if cancelled() {
                return Err("Cancelled.".to_owned());
            }
            if let Some(oi) = find(&b.data, o.as_bytes()) {
                progress((b.data.len() - oi) as u64 * 3 / 4);
            }
            let heard = b.last.filter(|t| *t > asked).unwrap_or(asked);
            if heard.elapsed() >= IDLE_TIMEOUT {
                self.dead.store(true, Ordering::SeqCst);
                return Err("The shell as the other user stopped answering.".to_owned());
            }
            b = self
                .io
                .cv
                .wait_timeout(b, Duration::from_millis(200))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// The process is still alive at `stop()`'s entry: a cancel is a signal, never an
    /// exit (cancel ≠ exit). [`Supervisor::cancelled`] is one-shot, so a repeated
    /// `stop()` (it runs again through `Drop`) does not double-report.
    fn cancelled(&self) {
        if let Some(sup) = lock(&self.sup).as_ref() {
            sup.supervisor.cancelled(sup.attempt);
        }
    }

    /// The real reap — [`Shell::stop`]'s `try_wait` or `wait` outcome — resolves the
    /// attempt exactly once: the tracked [`Supervised`] is consumed by the first
    /// report, and the exit code follows the runner's rule (`code()`, else
    /// `-exit_signal`, else `-1`). A failed wait reports nothing (the attempt stays
    /// open for the shutdown sweep).
    fn exited(&self, status: &std::process::ExitStatus) {
        let Some(sup) = lock(&self.sup).take() else {
            return;
        };
        let rc = status
            .code()
            .or_else(|| crate::platform::exit_signal(status).map(|n| -n))
            .unwrap_or(-1);
        sup.supervisor.exited(sup.attempt, rc);
    }

    /// Ends the shell (its temporary directory goes with it).
    pub fn stop(&self) {
        self.dead.store(true, Ordering::SeqCst);
        // The first reap decides what the entry sees: a process still alive is a
        // cancel — a signal, reported before stdin closes and before the kill
        // (cancel ≠ exit) — while an already-reaped one is the real end, exactly
        // once (a repeated `stop()` finds no child to ask and reports nothing).
        match lock(&self.child).try_wait() {
            Ok(None) => self.cancelled(),
            Ok(Some(status)) => {
                self.exited(&status);
                return;
            }
            // Not askable: nothing to report (the sweep resolves it), but the shell is
            // still ended below as before — never leave an `ssh -tt` running.
            Err(_) => {}
        }
        // EOF: sh exits and its EXIT trap cleans up. A ConPTY passes no EOF on, so a ready shell
        // is told to exit (never while a password is asked: it would be the answer).
        if cfg!(windows) && !lock(&self.user).is_empty() {
            let _ = self.write(b"exit\n");
        }
        drop(lock(&self.stdin).take());
        let mut child = lock(&self.child);
        for _ in 0..20 {
            match child.try_wait() {
                Ok(None) => thread::sleep(Duration::from_millis(50)),
                // Reaped here: the one real exit report.
                Ok(Some(status)) => {
                    self.exited(&status);
                    return;
                }
                // The child cannot be asked about: not a confirmed reap, nothing to
                // report — the attempt stays open for the shutdown sweep.
                Err(_) => return,
            }
        }
        let _ = child.kill();
        // The kill's reap is the real end, exactly once. A failed wait reports
        // nothing: the attempt stays open for the shutdown sweep.
        if let Ok(status) = child.wait() {
            self.exited(&status);
        }
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Starts `argv` with stdout and stderr read into `io`; returns the process and its input.
#[cfg(not(windows))]
fn start(
    argv: &[OsString],
    env: &BTreeMap<OsString, OsString>,
    io: &Arc<Io>,
) -> Result<(Arc<Mutex<Proc>>, Input), String> {
    use std::process::Stdio;
    let program = argv.first().ok_or("Nothing to start.")?;
    let mut c = std::process::Command::new(program);
    c.args(&argv[1..])
        .env_clear()
        .envs(env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::platform::background_process(&mut c);
    let spawned = c.spawn();
    drop(c);
    let mut child = spawned.map_err(|e| format!("Could not start {program:?}: {e}"))?;
    if let Some(r) = child.stdout.take()
        && let Err(e) = pump(r, Arc::clone(io), None)
    {
        // Nothing may keep running after a failed start (P4-5); Shell::spawn turns
        // the Err into the supervisor's `spawn_failed`.
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }
    if let Some(r) = child.stderr.take()
        && let Err(e) = pump(r, Arc::clone(io), None)
    {
        // Nothing may keep running after a failed start (P4-5); Shell::spawn turns
        // the Err into the supervisor's `spawn_failed`.
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }
    let stdin: Input = Arc::new(Mutex::new(
        child
            .stdin
            .take()
            .map(|w| Box::new(w) as Box<dyn Write + Send>),
    ));
    Ok((Arc::new(Mutex::new(child)), stdin))
}

/// Windows: on a ConPTY (see the module docs). It never reports the child's exit as EOF, so a
/// thread watches the process and marks both "readers" ended.
#[cfg(windows)]
fn start(
    argv: &[OsString],
    env: &BTreeMap<OsString, OsString>,
    io: &Arc<Io>,
) -> Result<(Arc<Mutex<Proc>>, Input), String> {
    use crate::proc::pty::{Pty, Size, Spawn};
    let mut spec = Spawn {
        argv: argv.to_vec(),
        env: env.clone(),
        cwd: std::env::temp_dir(),
        // Wide: the reply's lines (76 base64 characters, markers) must never wrap.
        size: Size {
            cols: 512,
            rows: 50,
        },
    };
    let spawned = Pty::spawn(&spec);
    crate::vault::wipe_env(&mut spec.env);
    let mut pty = spawned.map_err(|e| e.to_string())?;
    let (reader, writer) = pty.take_streams().map_err(|e| e.to_string())?;
    let stdin: Input = Arc::new(Mutex::new(Some(writer)));
    if let Err(e) = pump(reader, Arc::clone(io), Some(Arc::clone(&stdin))) {
        // Nothing may keep running after a failed start (P4-5); Shell::spawn turns the
        // Err into the supervisor's `spawn_failed`.
        let _ = pty.kill();
        let _ = pty.wait();
        return Err(e);
    }
    let child = Arc::new(Mutex::new(pty));
    let (watched, io) = (Arc::clone(&child), Arc::clone(io));
    if let Err(e) = thread::Builder::new()
        .name("termigator-shell-watch".to_owned())
        .spawn(move || {
            while matches!(lock(&watched).try_wait(), Ok(None)) {
                thread::sleep(Duration::from_millis(200));
            }
            thread::sleep(Duration::from_millis(300)); // output still in flight
            let mut b = lock(&io.buf);
            b.ended = 2;
            io.cv.notify_all();
        })
    {
        // The ConPTY child would never be reported as ended without this thread: stop it
        // (the pump thread then sees EOF) and fail the start (P4-5); Shell::spawn turns
        // the Err into the supervisor's `spawn_failed`.
        let mut pty = lock(&child);
        let _ = pty.kill();
        let _ = pty.wait();
        return Err(format!("Could not start a thread: {e}"));
    }
    Ok((child, stdin))
}

/// Reads `r` into `io`. With `terminal` (a ConPTY's output) escape sequences are dropped and
/// cursor position queries answered there. `Err` when the pump thread cannot start: the
/// caller stops what was started and fails the start (P4-5).
fn pump<R: Read + Send + 'static>(
    mut r: R,
    io: Arc<Io>,
    terminal: Option<Input>,
) -> Result<(), String> {
    thread::Builder::new()
        .name("termigator-shell-pump".to_owned())
        .spawn(move || {
            let mut buf = [0u8; 16384];
            let mut vt = Vt::default();
            loop {
                let n = r.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    let mut b = lock(&io.buf);
                    b.ended += 1;
                    io.cv.notify_all();
                    return;
                }
                let text = match &terminal {
                    None => buf[..n].to_vec(),
                    Some(input) => {
                        let (text, queries) = vt.feed(&buf[..n]);
                        if queries > 0
                            && let Some(w) = lock(input).as_mut()
                        {
                            // "row 1, column 1": the ConPTY stops the child until a host answers.
                            let _ = w.write_all(&b"\x1b[1;1R".repeat(queries));
                            let _ = w.flush();
                        }
                        text
                    }
                };
                let mut b = lock(&io.buf);
                b.data.extend_from_slice(&text);
                b.last = Some(Instant::now());
                io.cv.notify_all();
            }
        })
        .map(|_| ())
        .map_err(|e| format!("Could not start a thread: {e}"))
}

/// Terminal output → plain text, across chunks: CSI, OSC and other escape sequences are
/// dropped, a cursor move to a position (`H`, `f`) becomes a line end (ConPTY draws line breaks
/// that way at times), a move to the right (`C`) becomes spaces (it skips blanks that way), and
/// cursor position queries (`ESC[6n`) are counted for an answer.
#[derive(Default)]
pub(crate) struct Vt {
    state: VtState,
    csi: Vec<u8>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum VtState {
    #[default]
    Text,
    Esc,
    Csi,
    Osc,
    OscEsc,
}

impl Vt {
    pub(crate) fn feed(&mut self, data: &[u8]) -> (Vec<u8>, usize) {
        let mut out = Vec::with_capacity(data.len());
        let mut queries = 0;
        for &c in data {
            self.state = match (self.state, c) {
                (VtState::Text, 0x1b) => VtState::Esc,
                (VtState::Text, c) => {
                    out.push(c);
                    VtState::Text
                }
                (VtState::Esc, b'[') => {
                    self.csi.clear();
                    VtState::Csi
                }
                (VtState::Esc, b']') => VtState::Osc,
                (VtState::Esc, _) => VtState::Text,
                (VtState::Csi, 0x40..=0x7e) => {
                    match (c, self.csi.as_slice()) {
                        (b'n', b"6") => queries += 1,
                        (b'H' | b'f', _) => out.push(b'\n'),
                        (b'C', n) => {
                            let n = std::str::from_utf8(n).ok().and_then(|n| n.parse().ok());
                            out.resize(out.len() + n.unwrap_or(1usize).clamp(1, 1000), b' ');
                        }
                        _ => {}
                    }
                    VtState::Text
                }
                (VtState::Csi, c) => {
                    self.csi.push(c);
                    VtState::Csi
                }
                (VtState::Osc | VtState::OscEsc, 0x07) | (VtState::OscEsc, b'\\') => VtState::Text,
                (VtState::Osc | VtState::OscEsc, 0x1b) => VtState::OscEsc,
                (VtState::Osc | VtState::OscEsc, _) => VtState::Osc,
            };
        }
        (out, queries)
    }
}

/// `printf` lines appending `data` in base64 to `$T/<file>`.
fn push_lines(out: &mut Vec<u8>, file: &str, data: &[u8]) {
    let encoded = STANDARD.encode(data);
    for chunk in encoded.as_bytes().chunks(LINE) {
        out.extend_from_slice(b"printf %s '");
        out.extend_from_slice(chunk);
        out.extend_from_slice(format!("' >>\"$T/{file}\" || F=1\n").as_bytes());
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Terminal output as text: escape sequences (colours, titles, bracketed paste) and carriage
/// returns removed.
pub fn plain(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                Some('[') => {
                    // CSI: parameters, then one final byte in @..~
                    while let Some(&d) = chars.peek() {
                        chars.next();
                        if ('@'..='~').contains(&d) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    // OSC: up to BEL or ST
                    while let Some(d) = chars.next() {
                        if d == '\x07' || (d == '\x1b' && chars.peek() == Some(&'\\')) {
                            if d == '\x1b' {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' => {}
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

/// A question waiting for an answer: the text after the last line end, ending in `:` (sudo,
/// su and PAM prompts in any language). Returns it with the line before (sudo's "Sorry, try
/// again."), for the dialog.
pub fn prompt_in(text: &str) -> Option<String> {
    let tail = text.rsplit('\n').next().unwrap_or_default().trim();
    let question = tail.ends_with(':') || tail.ends_with('：');
    (question && tail.chars().count() <= 200).then(|| last_lines(text, 2))
}

fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

fn ended_text(data: &[u8]) -> String {
    let last = last_lines(&plain(data), 2);
    if last.is_empty() {
        "The connection ended.".to_owned()
    } else {
        format!("The connection ended: {last}")
    }
}

/// One file up (`upload`, `local` → `remote`) or down through `shell`, whole in memory, as the
/// transfer queue runs it ([`crate::proc::transfer::start_in_process`]). Folders are refused.
pub fn transfer(
    shell: &Shell,
    upload: bool,
    recursive: bool,
    local: &std::path::Path,
    remote: &[u8],
    cancelled: &dyn Fn() -> bool,
    report: &mut dyn FnMut(crate::proc::transfer::Event),
) -> Result<(), String> {
    if recursive || (upload && local.is_dir()) {
        return Err("Folders cannot be transferred as another user yet (experimental).".to_owned());
    }
    // Like scp: a target ending in `/` (upload) or an existing folder (download) gets the name.
    let mut remote = remote.to_vec();
    if upload && remote.ends_with(b"/") {
        let name = local.file_name().map(|n| n.to_string_lossy().into_owned());
        remote.extend_from_slice(name.unwrap_or_default().as_bytes());
    }
    let local = if !upload && local.is_dir() {
        let name = remote.rsplit(|c| *c == b'/').next().unwrap_or_default();
        let name = String::from_utf8_lossy(name);
        if cfg!(windows) && name.contains(['\\', ':']) {
            return Err(format!("{name} is no file name on this computer."));
        }
        local.join(name.as_ref())
    } else {
        local.to_path_buf()
    };
    let local = local.as_path();
    let quoted = crate::remote::listing::quote_bytes(&remote);
    let started = Instant::now();
    let mut last = None;
    let mut meter = |done: u64, total: u64| {
        let percent = (done.min(total) * 100).checked_div(total).unwrap_or(100) as u8;
        if last == Some(percent) {
            return;
        }
        last = Some(percent);
        let secs = started.elapsed().as_secs_f64().max(0.001);
        let speed = done as f64 / secs;
        let left = if speed > 0.0 {
            (total.saturating_sub(done) as f64 / speed) as u64
        } else {
            0
        };
        report(crate::proc::transfer::Event::Progress {
            percent,
            size: crate::remote::listing::human_size(total as i64),
            speed: format!("{}/s", crate::remote::listing::human_size(speed as i64)),
            eta: format!("{:02}:{:02}", left / 60, left % 60),
        });
    };
    let failure = |r: &Reply| {
        let text = last_lines(&String::from_utf8_lossy(&r.stderr), 1);
        let text = script_prefix_stripped(&text).to_owned();
        if text.is_empty() {
            format!("exit {}", r.rc)
        } else {
            text
        }
    };
    if upload {
        let meta = std::fs::metadata(local).map_err(|e| e.to_string())?;
        if meta.len() > MAX_DATA as u64 {
            return Err("Too large for the experimental mode (512 MiB).".to_owned());
        }
        let data = std::fs::read(local).map_err(|e| e.to_string())?;
        let total = data.len() as u64;
        let script = [b"cat > ".as_slice(), &quoted].concat();
        let r = shell.exec(&script, Some(&data), cancelled, &mut |n| meter(n, total))?;
        return if r.rc == 0 { Ok(()) } else { Err(failure(&r)) };
    }
    let size = shell.exec(
        &[b"wc -c < ".as_slice(), &quoted].concat(),
        None,
        cancelled,
        &mut |_| {},
    )?;
    if size.rc != 0 {
        return Err(failure(&size));
    }
    let total: u64 = String::from_utf8_lossy(&size.stdout)
        .trim()
        .parse()
        .unwrap_or(0);
    if total > MAX_DATA as u64 {
        return Err("Too large for the experimental mode (512 MiB).".to_owned());
    }
    let r = shell.exec(
        &[b"cat -- ".as_slice(), &quoted].concat(),
        None,
        cancelled,
        &mut |n| meter(n, total),
    )?;
    if r.rc != 0 {
        return Err(failure(&r));
    }
    meter(total, total);
    std::fs::write(local, &r.stdout).map_err(|e| format!("{}: {e}", local.display()))
}

/// An error without the name of the request's script file sh puts first: bash says
/// `/tmp/tmp.X/c: line 1: …`, dash `/tmp/tmp.X/c: 1: …`.
fn script_prefix_stripped(text: &str) -> &str {
    let Some((_, rest)) = text.split_once("/c: ") else {
        return text;
    };
    let rest = rest.strip_prefix("line ").unwrap_or(rest);
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    match rest[digits..].strip_prefix(": ") {
        Some(error) if digits > 0 => error,
        _ => text,
    }
}

/// The switch command of `conn`, when the experimental mode is set for it.
pub fn switch_command(conn: &Value) -> Option<String> {
    if conn.get(super::containers::CONTAINER_KEY).is_some() {
        return None;
    }
    conn.get(FIELD)
        .map(value_str)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

struct Entry {
    key: String,
    shell: Arc<Shell>,
    /// Panels and transfers currently using this shell; the entry ends when it reaches 0.
    users: usize,
}

/// Shells by connection and switch command, shared by the Files panels and the transfer queue,
/// and the threads still ending stopped ones ([`stop_all`] waits for those at exit: a thread
/// cut off by the process end would leave its `ssh -tt` running).
struct Registry {
    active: Vec<Entry>,
    stopping: Vec<thread::JoinHandle<()>>,
}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry {
    active: Vec::new(),
    stopping: Vec::new(),
});

fn key_of(conn: &Value) -> Option<String> {
    switch_command(conn).map(|c| format!("{}\n{c}", machine_key(conn)))
}

/// The running shell for `conn`, if one is set up and alive.
pub fn active(conn: &Value) -> Option<Arc<Shell>> {
    let key = key_of(conn)?;
    let mut reg = lock(&REGISTRY);
    reg.active.retain(|e| !e.shell.is_dead());
    reg.active
        .iter()
        .find(|e| e.key == key)
        .map(|e| Arc::clone(&e.shell))
}

/// Makes `shell` the one for `conn` (replacing an older one). Holds are per shell: the
/// holders of a replaced shell no longer count, and their releases do not touch this one.
pub fn register(conn: &Value, shell: Arc<Shell>) {
    let Some(key) = key_of(conn) else { return };
    let mut reg = lock(&REGISTRY);
    reg.active.retain(|e| e.key != key);
    reg.active.push(Entry {
        key,
        shell,
        users: 0,
    });
}

/// Starts using the live shell for `conn`: it stays registered until every holder has
/// called [`release`] with it (or [`stop`] ends it). `None` when no live shell is there.
pub fn acquire(conn: &Value) -> Option<Arc<Shell>> {
    let key = key_of(conn)?;
    let mut reg = lock(&REGISTRY);
    reg.active.retain(|e| !e.shell.is_dead());
    let entry = reg.active.iter_mut().find(|e| e.key == key)?;
    entry.users = entry.users.saturating_add(1);
    Some(Arc::clone(&entry.shell))
}

/// Stops using `shell` (from [`acquire`]); the last holder ends it in the background. A
/// shell already stopped or replaced is not in the registry any more: nothing happens.
pub fn release(shell: &Arc<Shell>) {
    let gone = {
        let mut reg = lock(&REGISTRY);
        let i = reg
            .active
            .iter()
            .position(|e| Arc::ptr_eq(&e.shell, shell) && e.users > 0);
        match i {
            Some(i) => {
                reg.active[i].users -= 1;
                (reg.active[i].users == 0).then(|| reg.active.remove(i).shell)
            }
            None => None,
        }
    };
    if let Some(shell) = gone {
        stop_in_background(shell);
    }
}

/// A transfer's hold on `conn`'s shell: counts as a user while it lives and releases on
/// drop, so closing the last panel does not end a transfer in flight. Derefs to the shell.
pub struct ShellUse(Arc<Shell>);

impl std::ops::Deref for ShellUse {
    type Target = Shell;

    fn deref(&self) -> &Shell {
        &self.0
    }
}

impl Drop for ShellUse {
    fn drop(&mut self) {
        release(&self.0);
    }
}

/// [`acquire`] for work outliving a panel's hold, such as a transfer; released on drop.
pub fn hold(conn: &Value) -> Option<ShellUse> {
    acquire(conn).map(ShellUse)
}

/// Ends `shell` on a thread of its own (that may take a moment); [`stop_all`] waits for it.
/// Inline when no thread can start: the shell must end either way.
pub fn stop_in_background(shell: Arc<Shell>) {
    let spawned = thread::Builder::new()
        .name("termigator-as-user-stop".to_owned())
        .spawn({
            let shell = Arc::clone(&shell);
            move || shell.stop()
        });
    match spawned {
        Ok(handle) => {
            let mut reg = lock(&REGISTRY);
            reg.stopping.retain(|h| !h.is_finished());
            reg.stopping.push(handle);
        }
        Err(_) => shell.stop(),
    }
}

/// Forgets the shell for `conn` now and ends it in the background.
pub fn stop(conn: &Value) {
    let Some(key) = key_of(conn) else { return };
    let gone: Vec<_> = {
        let mut reg = lock(&REGISTRY);
        let (gone, kept) = std::mem::take(&mut reg.active)
            .into_iter()
            .partition(|e| e.key == key);
        reg.active = kept;
        gone
    };
    for entry in gone {
        stop_in_background(entry.shell);
    }
}

/// Ends every active shell, synchronously, and waits for the ones still being stopped
/// (U5): the application is closing, so each shell reports its real `exited` to the
/// Supervisor here instead of the shutdown sweep's `AttemptUnresolved`, and no `ssh -tt`
/// outlives the app. Called after the gate registry's shutdown and before
/// [`crate::proc::supervisor::Supervisor::shutdown`]. The cost is at most ~1 s per shell
/// that does not react to EOF. The resource footer's shells end here too.
pub fn stop_all() {
    super::footer_shell::stop_all();
    let (active, stopping) = {
        let mut reg = lock(&REGISTRY);
        (
            std::mem::take(&mut reg.active),
            std::mem::take(&mut reg.stopping),
        )
    };
    for entry in active {
        entry.shell.stop();
    }
    for h in stopping {
        let _ = h.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vt_drops_sequences_across_chunks_and_counts_queries() {
        let mut vt = Vt::default();
        let (a, qa) = vt.feed(b"\x1b[?25l\x1b]0;tit");
        let (b, qb) = vt.feed(b"le\x07[sudo] pass\x1b[");
        let (c, qc) = vt.feed(b"6nword:\x1b[3;1HTG_1_O\r\n\x1b]9;x\x1b\\ok");
        assert_eq!((qa, qb, qc), (0, 0, 1));
        let text = [a, b, c].concat();
        assert_eq!(text, b"[sudo] password:\nTG_1_O\r\nok");
    }

    /// The scp meter as a console host that repaints the line may draw it.
    #[test]
    fn vt_leaves_a_meter_that_parses() {
        use crate::remote::transfers::{parse_progress, split_updates};
        let raw = b"\x1b[?25l\rfile2\x1b[9X\x1b[9C13% 4096KB   3.7MB/s   00:07 ETA\x1b[?25h\
                    \x1b[?25l\x1b[2;1Hfile2\x1b[9C 28% 8672KB   3.7MB/s   00:05 ETA\x1b[K\x1b[?25h\r";
        let parse = |text: &[u8]| {
            let (lines, _) = split_updates("", &String::from_utf8_lossy(text));
            let meters = lines.iter().filter_map(|l| parse_progress(l));
            meters.map(|p| p.percent).collect::<Vec<_>>()
        };
        assert_eq!(parse(raw), Vec::<u8>::new(), "the sequences hide the meter");
        assert_eq!(parse(&Vt::default().feed(raw).0), [13, 28]);
        // Seen on Windows: Git's scp under the console host of Windows Terminal 1.18.
        let seen = b"f  0%    0     0.0KB/s   --:-- ETA\x1b[?25l\x1b[Hf 17% 3570KB   3.4MB/s   00:04 ETA\x1b[?25h\
                     \x1b[?25l\x1b[Hf 32% 6630KB   3.3MB/s   00:04 ETA\x1b[?25h\
                     \x1b[?25l\x1b[Hf100%   20MB   2.9MB/s   00:07    \r\n\x1b[?25h";
        assert_eq!(parse(seen), [100], "0.12.2 showed only the end");
        assert_eq!(parse(&Vt::default().feed(seen).0), [0, 17, 32, 100]);
    }

    #[test]
    fn prompts_are_lines_ending_in_a_colon() {
        assert_eq!(
            prompt_in("motd\n[sudo] password for alice: ").as_deref(),
            Some("motd\n[sudo] password for alice:")
        );
        assert_eq!(
            prompt_in("Sorry, try again.\n[sudo] hasło użytkownika alice:").as_deref(),
            Some("Sorry, try again.\n[sudo] hasło użytkownika alice:")
        );
        assert_eq!(prompt_in("func@box:~$ "), None);
        assert_eq!(prompt_in("[root@box ~]# "), None);
        assert_eq!(
            prompt_in("Password:\n"),
            None,
            "answered: a line end follows"
        );
        assert_eq!(prompt_in(""), None);
    }

    #[test]
    fn plain_drops_escapes_and_carriage_returns() {
        assert_eq!(
            plain(b"\x1b]0;func@box\x07\x1b[?2004h\x1b[01;32mfunc@box\x1b[00m:~$ \r\nx"),
            "func@box:~$ \nx"
        );
        assert_eq!(plain(b"a\x1b]7;file://h/\x1b\\b"), "ab");
    }

    #[test]
    fn requests_stay_below_the_line_limit() {
        let mut out = Vec::new();
        push_lines(&mut out, "s", &vec![b'x'; 10_000]);
        let lines: Vec<&[u8]> = out
            .split(|c| *c == b'\n')
            .filter(|l| !l.is_empty())
            .collect();
        assert_eq!(lines.len(), 5);
        assert!(lines.iter().all(|l| l.len() < 4096));
        assert!(lines.iter().all(|l| l.starts_with(b"printf %s '")));
    }

    #[test]
    fn script_names_are_dropped_from_errors() {
        let bash = "/tmp/tmp.X/c: line 1: up/: Is a directory";
        let dash = "/tmp/tmp.X/c: 1: cannot open nope: No such file";
        assert_eq!(script_prefix_stripped(bash), "up/: Is a directory");
        assert_eq!(
            script_prefix_stripped(dash),
            "cannot open nope: No such file"
        );
        assert_eq!(
            script_prefix_stripped("cat: x: No such file"),
            "cat: x: No such file"
        );
        assert_eq!(script_prefix_stripped("a/c: b"), "a/c: b");
    }

    #[test]
    fn switch_command_is_trimmed_and_optional() {
        let conn = |v: &str| {
            Value::Map(vec![(
                Value::Str(FIELD.to_owned()),
                Value::Str(v.to_owned()),
            )])
        };
        assert_eq!(
            switch_command(&conn("  sudo su - func ")).as_deref(),
            Some("sudo su - func")
        );
        assert_eq!(switch_command(&conn("  ")), None);
        assert_eq!(switch_command(&Value::Map(Vec::new())), None);
    }
}
