//! Terminal process supervision (Stage 2.1c): the classification of the real command a
//! terminal tab starts, and the Supervisor attempt carried through the session's
//! lifecycle.
//!
//! The `Pty` stays the only owner of the child; the [`Supervisor`] stays the attempt
//! ledger and the event authority. What is added here is the *reporting*: every terminal
//! session's process is registered as one attempt — classified from the real
//! [`ShellCommand`] that goes into [`Pty::spawn_session`] (never from raw `inner` text
//! shown in the UI) — and resolved only by real spawn outcomes, real reaps (`try_wait`
//! with a confirmed `Ok(Some)`, or a `wait()` inside `Pty::close`) and real cancellations.
//! A tab's UI close is a cancellation signal at most; it is never itself an exit.
//!
//! # Classification
//!
//! A terminal's command reaches `Pty::spawn_session` as one of three [`ShellCommand`]
//! shapes:
//!
//! * `LoginShell(exe)` — the shell itself is the observed process: [`SshClass::Local`] +
//!   [`Observed::Foreground`].
//! * `Argv(argv)` (Windows) — the program runs directly, no shell wrapper. Only a
//!   connection the app itself built an ssh command for (an SSH entry without an SSH
//!   gateway) and whose program is ssh counts as a managed session:
//!   [`SshClass::Session`] + [`Observed::Foreground`]. `ControlMaster` / `ControlPath` /
//!   `ControlPersist` options in that argv never change the observation — the observed
//!   process is exactly what was spawned, never a ControlMaster and never
//!   `ControlPersistForeground`.
//! * `BashLc(cmd)` (Unix) — `bash -lc <cmd>` wraps everything, so the observed process is
//!   a [`Observed::ShellWrapper`] whose pid identifies only the wrapper: whether bash
//!   eventually `exec`s the command away is not predicted. The controlled command counts
//!   as a managed SSH session ([`SshClass::Session`] + `ShellWrapper`) only when the
//!   connection is an SSH entry without a gateway *and* the line is the app-built shape
//!   (`ssh …` / `sshpass -e ssh …`, exactly what `build_ssh_command` produces). Everything
//!   else — mosh (whose ssh runs only for the handshake inside mosh), an RDP/VNC gateway
//!   tunnel script, telnet/serial, an arbitrary favorite command, an unrecognized line —
//!   is [`SshClass::Local`] + [`Observed::ShellWrapper`]. User text is never scanned for
//!   the word "ssh": only the app's own built shapes are recognized.

use std::{ffi::OsString, process::ExitStatus};

use termigator_core::{
    config::{
        doc::Value,
        model::{PROTOCOL_SSH, connection_protocol, truthy, value_str},
    },
    proc::pty::{Pty, PtyError, SessionSpec as PtySpec, ShellCommand},
    proc::supervisor::{AttemptId, Observed, SshClass, Supervisor},
    shell,
};

/// The `start()` error for a session that cannot be tracked: no process was started.
#[derive(Debug)]
pub(crate) enum StartError {
    /// The Supervisor is unavailable (never injected) or already shut down: `begin()` was
    /// refused, so [`Pty::spawn_session`] was never called and nothing is tracked.
    Unavailable,
    /// The spawn failed; the attempt was reported as `spawn_failed()`. No process runs.
    Spawn(PtyError),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable => f.write_str(UNAVAILABLE_TEXT),
            Self::Spawn(e) => write!(f, "{e}"),
        }
    }
}

/// The controlled error shown (a critical box, the tab closes) when the Supervisor cannot
/// take a new attempt: no process is started, untracked.
pub(crate) const UNAVAILABLE_TEXT: &str =
    "Termigator is shutting down — the session was not started.";

/// The exit code with the platform's shell semantics: the exit code, `128 + signal` for a
/// signal death, or `-1` when unknown — the same rule `runner::Outcome::code` uses.
pub(crate) fn exit_code(status: &ExitStatus) -> i32 {
    status
        .code()
        .or_else(|| termigator_core::platform::exit_signal(status).map(|s| 128 + s))
        .unwrap_or(-1)
}

/// Whether the tab's connection is an SSH entry the app itself built the command for: an
/// SSH entry without an SSH gateway (a gateway tab runs a tunnel script with the client in
/// the foreground, not a managed ssh session; a favorite command has no connection at
/// all).
fn managed_ssh_entry(conn: &Value) -> bool {
    connection_protocol(conn) == PROTOCOL_SSH && !conn.get("ssh_gateway").is_some_and(truthy)
}

/// Whether `argv` is the app-built ssh command run directly (Windows): `ssh …` or
/// `sshpass -e ssh …`, as `build_ssh_command` produces it. Anything else is not recognized.
fn built_ssh_argv(argv: &[String]) -> bool {
    matches!(argv.first().map(String::as_str), Some("ssh" | "sshpass"))
}

/// Whether the controlled line of a `BashLc` is the app-built ssh command: `ssh …` or
/// `sshpass -e ssh …`, exactly what `build_ssh_command` produces (a mosh line starts with
/// `mosh`, not with ssh). Only this app shape is recognized — never arbitrary user text.
fn built_ssh_line(cmd: &str) -> bool {
    shell::split(cmd)
        .map(|argv| built_ssh_argv(&argv))
        .unwrap_or(false)
}

/// Classifies the terminal's real spawn: the [`ShellCommand`] that
/// [`Pty::spawn_session`] will run, plus the tab's connection entry (`None` for a local
/// shell or a favorite command). See the module docs for the rules.
pub(crate) fn classify_terminal(
    command: &ShellCommand,
    conn: Option<&Value>,
) -> (SshClass, Observed) {
    let managed = conn.is_some_and(managed_ssh_entry);
    match command {
        // The login shell itself is the observed process.
        ShellCommand::LoginShell(_) => (SshClass::Local, Observed::Foreground),
        // Windows: no shell wrapper — the program runs directly.
        ShellCommand::Argv(argv) => {
            let ssh = managed && built_ssh_argv(argv);
            if ssh {
                (SshClass::Session, Observed::Foreground)
            } else {
                (SshClass::Local, Observed::Foreground)
            }
        }
        // Unix: `bash -lc <cmd>` wraps everything; the observed process is the wrapper,
        // whatever the line runs — and never a ControlMaster, whatever ssh options it
        // carries.
        ShellCommand::BashLc(cmd) => {
            let ssh = managed && built_ssh_line(cmd);
            if ssh {
                (SshClass::Session, Observed::ShellWrapper)
            } else {
                (SshClass::Local, Observed::ShellWrapper)
            }
        }
    }
}

/// Begins the attempt for `spec` without spawning anything (Stage 2.2c): the
/// real command is classified, [`Supervisor::begin`] takes the attempt (Armed)
/// — and the gate may now decide about it while nothing runs. `Err`
/// ([`StartError::Unavailable`]) when there is no Supervisor or it is shutting
/// down: no process was started at all, the caller shows a controlled error.
pub(crate) fn begin_session(
    supervisor: Option<&Supervisor>,
    spec: &PtySpec,
    conn: Option<&Value>,
) -> Result<AttemptId, StartError> {
    let Some(supervisor) = supervisor else {
        return Err(StartError::Unavailable);
    };
    let (class, _) = classify_terminal(&spec.command, conn);
    supervisor.begin(class).ok_or(StartError::Unavailable)
}

/// Spawns the session on the already begun `attempt` (the gate has decided):
/// [`Pty::spawn_session`], then [`Supervisor::spawned`] with the observed pid,
/// or [`Supervisor::spawn_failed`] when the spawn fails. The classification is
/// recomputed from the same `spec`/`conn` the attempt was begun with, so the
/// reported pid keeps its observation (`Foreground` / `ShellWrapper`).
pub(crate) fn spawn_session_on(
    supervisor: &Supervisor,
    attempt: AttemptId,
    spec: &PtySpec,
    conn: Option<&Value>,
    process_env: impl IntoIterator<Item = (OsString, OsString)>,
) -> Result<Pty, StartError> {
    let (_, observed) = classify_terminal(&spec.command, conn);
    match Pty::spawn_session(spec, process_env) {
        Ok(pty) => {
            supervisor.spawned(attempt, Some(pty.pid()), observed);
            Ok(pty)
        }
        // A spawn failure means no process runs: nothing to cancel, nothing to wait for.
        Err(e) => {
            supervisor.spawn_failed(attempt);
            Err(StartError::Spawn(e))
        }
    }
}

/// The whole supervised start (Stage 2.1c): [`begin_session`] +
/// [`spawn_session_on`] — the attempt is begun before anything spawns, so the
/// gate (Stage 2.2c) can sit between the two. Only the tests still go through
/// this composition; the real `start()` holds the gate between the two steps.
///
/// When `begin()` is refused (no Supervisor, or it is shutting down) the process is not
/// started at all: the caller shows a controlled error.
#[cfg(test)]
pub(crate) fn supervised_session(
    supervisor: Option<&Supervisor>,
    spec: &PtySpec,
    conn: Option<&Value>,
    process_env: impl IntoIterator<Item = (OsString, OsString)>,
) -> Result<(Pty, AttemptId), StartError> {
    let attempt = begin_session(supervisor, spec, conn)?;
    let pty = spawn_session_on(
        supervisor.ok_or(StartError::Unavailable)?,
        attempt,
        spec,
        conn,
        process_env,
    )?;
    Ok((pty, attempt))
}

/// The terminal's line for an `Ungated` gate answer (Stage 2.2c): the single
/// occurrence of the text `ControlMaster=auto` becomes `ControlMaster=no` —
/// only when the text occurs exactly once. `None` = leave the line unchanged
/// (zero occurrences: nothing to gate; two or more: the rewrite could target
/// the wrong one, so the start keeps today's semantics).
pub(crate) fn ungated_line(line: &str) -> Option<String> {
    (line.matches("ControlMaster=auto").count() == 1)
        .then(|| line.replacen("ControlMaster=auto", "ControlMaster=no", 1))
}

/// The overlay text of a tab waiting at the gate (Stage 2.2d, D3 — G5
/// generalized): the holder may be any login to the same host — another
/// terminal tab or a Files listing — so the text names the destination, not
/// the other side. `user@` only when the entry has a user; the host from
/// `conn` (a start without one waits for an unnamed login).
pub(crate) fn waiting_text(conn: Option<&Value>) -> String {
    let field = |k: &str| {
        conn.and_then(|c| c.get(k))
            .map(value_str)
            .filter(|t| !t.is_empty())
    };
    let host = field("host").unwrap_or_default();
    match field("user") {
        Some(user) => format!("Waiting for another login to {user}@{host}…"),
        None => format!("Waiting for another login to {host}…"),
    }
}

/// One `try_wait` of `pty` with the attempt accounting (the `poll()` decision, Stage 2.1c
/// §7 B): a confirmed `Ok(Some(status))` settles the open attempt exactly once with the
/// platform exit code and returns the UI's exit code (`None`: killed by a signal); EOF and
/// a `try_wait` error are not exits — the Supervisor hears nothing there, and the attempt
/// stays open for a real outcome (a later close's `wait()`, or the shutdown sweep).
pub(crate) fn poll_pty(
    supervisor: Option<&Supervisor>,
    attempt: &mut Option<AttemptId>,
    pty: &mut Pty,
) -> Option<Option<i32>> {
    poll_verdict(supervisor, attempt, pty.try_wait())
}

/// [`poll_pty`] over an already produced `try_wait` verdict (the decision itself, so the
/// not-an-exit cases are checkable without a real failing pty).
pub(crate) fn poll_verdict(
    supervisor: Option<&Supervisor>,
    attempt: &mut Option<AttemptId>,
    verdict: Result<Option<ExitStatus>, PtyError>,
) -> Option<Option<i32>> {
    match verdict {
        // Still running.
        Ok(None) => None,
        // A confirmed, reaped exit: the one real resolution point of a natural exit.
        Ok(Some(status)) => {
            let ui_code = status.code();
            let code = exit_code(&status);
            if let (Some(supervisor), Some(attempt)) = (supervisor, attempt.take()) {
                supervisor.exited(attempt, code);
            }
            Some(ui_code)
        }
        // The child cannot be asked about: not a confirmed, reaped exit. The UI ends the
        // session (code unknown); the Supervisor is told nothing — never a fictitious exit
        // code, never an exit without a reap.
        Err(_) => Some(None),
    }
}

/// The close-time accounting for `pty` and its open attempt (the `close()` decision, §7
/// C): when the attempt is still open and the process is alive, [`Supervisor::cancelled`]
/// is signalled first; then the existing [`Pty::close`] runs (kill only if alive, then
/// wait) and — only when it really reaps the process — [`Supervisor::exited`] resolves the
/// attempt. A process that already exited (even one `try_wait` has reaped without
/// `poll_pty` having seen it) is never cancelled, only exited. A close that cannot reap
/// (its own `try_wait` failed) leaves the attempt open for the shutdown sweep. Returns the
/// still-open attempt, if any.
pub(crate) fn resolve_closing(
    supervisor: &Supervisor,
    attempt: Option<AttemptId>,
    pty: &mut Pty,
) -> Option<AttemptId> {
    let Some(attempt) = attempt else {
        let _ = pty.close(); // already settled: the owner still closes its pty
        return None;
    };
    if matches!(pty.try_wait(), Ok(None)) {
        // Alive and ours: the tab close signals the cancellation, and the exit (if any)
        // still comes from the real wait below. A cancel is a signal, never a resolution.
        supervisor.cancelled(attempt);
    }
    match pty.close() {
        Ok(status) => {
            supervisor.exited(attempt, exit_code(&status));
            None
        }
        Err(_) => Some(attempt), // no real outcome: the shutdown sweep resolves it
    }
}
