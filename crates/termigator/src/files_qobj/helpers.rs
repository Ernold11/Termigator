//! The pure helpers of the files panel: question texts, the argv builder, the command
//! environment and the blocking runner. Config values reach these as owned snapshots taken
//! on the GUI thread (the injected handle is borrowed only for those snapshots). The status
//! texts and the
//! error-text helper live in the service (`termigator_core::remote::files`) and are
//! re-exported for the modules that shared them.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::time::Duration;

use cxx_qt_lib::QString;
use serde_json::Value as J;
use termigator_core::config::doc::Value;
use termigator_core::config::model::{section, strip_space};
use termigator_core::proc::runner::{
    self, Command, DEFAULT_MAX_OUTPUT, Outcome, RunnerError, Running,
};
use termigator_core::proc::supervisor::{AttemptId, Observed, SshClass, Supervisor};
use termigator_core::proto::ssh::{Env, ssh_password_env};
use termigator_core::remote::files::{FilesCtx, FilesService};
use termigator_core::remote::listing::{Argv, RemoteEntry, RemoteOps, display_name};

use crate::shell_qobj::AppState;
use crate::transfers_qobj::reveal_conn;

use super::FilesCoreRust;

pub(crate) fn qs(s: &str) -> QString {
    QString::from(s)
}

/// `str.strip()` text of a QString.
pub(crate) fn stripped(q: &QString) -> String {
    strip_space(&q.to_string()).to_owned()
}

pub(super) const ROLES: [&str; 10] = [
    "kind", "name", "isDir", "isLink", "iconName", "sizeText", "mtime", "mode", "owner", "tooltip",
];
/// `Qt::UserRole`.
pub(super) const USER_ROLE: i32 = 0x0100;
pub(super) const LIST_TIMEOUT: u64 = 30;

/// A file time (seconds since 1970) as the listing of a host writes it, in local time.
pub(super) fn shown_time(seconds: i64) -> String {
    let n = super::qobject::local_stamp_at(seconds);
    let part = |div: i64| n / div % 100;
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        n / 10_000_000_000,
        part(100_000_000),
        part(1_000_000),
        part(10_000),
        part(100)
    )
}

/// The delete confirmation. `local`: the entries are on this computer.
pub fn delete_question_text(entries: &[&RemoteEntry], local: bool) -> String {
    let remote = if local { "" } else { "remote " };
    if let [e] = entries {
        let what = if e.is_dir {
            "directory (recursively!)"
        } else {
            "file"
        };
        return format!(
            "Delete {remote}{what} “{}”?\nThis cannot be undone.",
            display_name(&e.name)
        );
    }
    let n_dirs = entries.iter().filter(|e| e.is_dir).count();
    let names: Vec<String> = entries
        .iter()
        .take(10)
        .map(|e| {
            format!(
                "  • {}{}",
                display_name(&e.name),
                if e.is_dir { "/" } else { "" }
            )
        })
        .collect();
    let more = if entries.len() > 10 { "\n  …" } else { "" };
    let folders = if n_dirs > 0 {
        format!(" ({n_dirs} folder(s), recursively!)")
    } else {
        String::new()
    };
    format!(
        "Delete {} {remote}item(s){folders}?\n{}{more}\nThis cannot be undone.",
        entries.len(),
        names.join("\n")
    )
}

pub(crate) fn int_list(invokable: &str, json: &QString) -> Vec<usize> {
    let text = json.to_string();
    crate::qml_json::logged(invokable, &text, serde_json::from_str(&text)).unwrap_or_default()
}

pub(crate) fn string_list(invokable: &str, json: &QString) -> Vec<String> {
    let text = json.to_string();
    crate::qml_json::logged(invokable, &text, serde_json::from_str(&text)).unwrap_or_default()
}

pub(crate) fn text_json(v: &J) -> QString {
    qs(&v.to_string())
}

/// The value at `key`, created as an empty mapping when missing or of another type.
pub(super) fn slot<'a>(map: &'a mut Value, key: &str) -> &'a mut Value {
    if !matches!(map, Value::Map(_)) {
        *map = Value::Map(Vec::new());
    }
    match map {
        Value::Map(pairs) => {
            let at = pairs
                .iter()
                .position(|(k, _)| matches!(k, Value::Str(s) if s == key))
                .unwrap_or_else(|| {
                    pairs.push((Value::Str(key.to_owned()), Value::Map(Vec::new())));
                    pairs.len() - 1
                });
            let value = &mut pairs[at].1;
            if !matches!(value, Value::Map(_)) {
                *value = Value::Map(Vec::new());
            }
            value
        }
        other => other, // not reached: a mapping was just put there
    }
}

pub(crate) fn credentials(cfg: &Value) -> &[Value] {
    match cfg.get("credentials") {
        Some(Value::Seq(items)) => items,
        _ => &[],
    }
}

/// The argv of a remote command for `conn`; `launch` is the panel's owned snapshot of the
/// `launch` config section (taken on the GUI thread, borrow released before this runs).
pub(crate) fn build(
    conn: &Value,
    launch: &Value,
    f: impl FnOnce(&RemoteOps<'_>) -> Result<Argv, String>,
) -> Result<Argv, String> {
    let env = Env::system();
    f(&RemoteOps {
        conn,
        launch,
        env: &env,
    })
}

/// The process environment plus `SSHPASS` for a revealed entry; the error is the status text.
/// `creds` is the owned snapshot of the stored credentials (taken on the GUI thread).
pub(crate) fn command_env(
    conn: &Value,
    creds: &[Value],
    host_label: &str,
) -> Result<BTreeMap<OsString, OsString>, String> {
    let revealed = reveal_conn(conn, creds).map_err(|e| format!("{host_label}: {e}"))?;
    let pw = ssh_password_env(&revealed).map_err(|e| format!("{host_label}: {e}"))?;
    let mut env: BTreeMap<OsString, OsString> = std::env::vars_os().collect();
    env.extend(pw.into_iter().map(|(k, v)| {
        (
            k.into(),
            termigator_core::platform::os_string_from_vec(v.expose().to_vec()),
        )
    }));
    Ok(env)
}

/// What a worker reports.
pub(crate) struct Done {
    pub rc: i32,
    pub err: Vec<u8>,
}

// ---- supervised spawn (Stage 2.1b) ---------------------------------------------------------

/// Why a supervised spawn did not start. Both variants mean: no process is running.
#[derive(Debug)]
pub(crate) enum SupervisedError {
    /// The Supervisor is shutting down: `begin()` was refused, so [`runner::spawn`] was
    /// never called and nothing is tracked.
    Shutdown,
    /// `runner::spawn` failed (missing binary, empty argv); the attempt was reported to
    /// the Supervisor as `spawn_failed()`.
    Runner(RunnerError),
}

impl std::fmt::Display for SupervisedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Shutdown => f.write_str("Shutting down — the command was not started."),
            Self::Runner(e) => write!(f, "{e}"),
        }
    }
}

/// Whether the ssh in `argv` — ssh itself, or its scp / sftp transfer faces
/// (Stage 2.1d-c, T5) — runs with an active, app-managed ControlPersist: the real
/// argv is the source of truth here, never a config default. The app adds its options
/// (`ControlMaster=auto`, `ControlPath=…`, `ControlPersist=60`) only together, only before
/// the target, and never on Windows, without a private runtime directory or when
/// `extra_ssh_args` already hold `ControlMaster` / `ControlPath`. So an argv that does not
/// show all three — with `ControlPersist` actually active (`no` and `0` are not) —
/// classifies as [`SshClass::Helper`]: "no app-managed ControlPersist recognized in
/// argv". That is *not* a claim that OpenSSH will not multiplex on its own (its own user
/// or system configuration is out of scope here).
pub(crate) fn classify_ssh(argv: &[OsString]) -> (SshClass, Observed) {
    // sshpass (`sshpass -e ssh …`) wraps ssh; scp and sftp are the transfer faces of the
    // same ssh configuration and carry the same three options, so the same rule decides.
    // A mosh line has no direct ssh token (mosh runs that ssh only for the handshake): Helper.
    let Some(ssh_at) = argv
        .iter()
        .position(|a| matches!(a.to_str(), Some("ssh" | "scp" | "sftp")))
    else {
        return (SshClass::Helper, Observed::Foreground);
    };
    let (mut master, mut path, mut persist) = (false, false, false);
    let mut tokens = argv[ssh_at + 1..].iter().filter_map(|a| a.to_str());
    while let Some(token) = tokens.next() {
        let option = if token == "-o" {
            tokens.next().unwrap_or_default()
        } else if let Some(o) = token.strip_prefix("-o") {
            o
        } else {
            continue;
        };
        match option {
            "ControlMaster=auto" => master = true,
            o if o.starts_with("ControlPath=") && o.len() > "ControlPath=".len() => {
                path = true;
            }
            o => {
                if let Some(value) = o.strip_prefix("ControlPersist=")
                    && value != "no"
                    && value != "0"
                {
                    persist = true;
                }
            }
        }
    }
    if master && path && persist {
        // ControlPersist may fork the real master away from the foreground process, so
        // the observed pid says nothing about the master.
        (SshClass::ControlPersist, Observed::ControlPersistForeground)
    } else {
        (SshClass::Helper, Observed::Foreground)
    }
}

/// Spawns `cmd` on the already begun `attempt`: [`runner::spawn`], then
/// `spawned()` with the observed pid, or `spawn_failed()` when the runner
/// refuses. Returns the running command — the caller reports `cancelled()` and
/// `exited()` later, only once it actually holds the outcome (`wait()`), never
/// for a bare cancel.
///
/// The pid is the process [`Command`] directly started. With sshpass that is the sshpass
/// wrapper, not the ssh inside it — and never an ssh ControlMaster, whatever the class.
pub(crate) fn spawn_attempt(
    supervisor: &Supervisor,
    attempt: AttemptId,
    cmd: Command,
) -> Result<Running, SupervisedError> {
    let observed = classify_ssh(&cmd.argv).1;
    match runner::spawn(cmd) {
        Ok(running) => {
            supervisor.spawned(attempt, Some(running.pid()), observed);
            Ok(running)
        }
        Err(e) => {
            supervisor.spawn_failed(attempt);
            Err(SupervisedError::Runner(e))
        }
    }
}

/// The whole supervised spawn (Stage 2.1b): [`begin_attempt`] + [`spawn_attempt`]. Only
/// the tests still go through this composition: since Stage 2.1d-a every caller holds the
/// gate between the two steps ([`run_blocking_on`] spawns on a begun attempt the same way).
#[cfg(test)]
pub(crate) fn supervised_spawn(
    supervisor: &Supervisor,
    cmd: Command,
) -> Result<(Running, AttemptId), SupervisedError> {
    let (class, _) = classify_ssh(&cmd.argv);
    let Some(attempt) = supervisor.begin(class) else {
        return Err(SupervisedError::Shutdown);
    };
    spawn_attempt(supervisor, attempt, cmd).map(|running| (running, attempt))
}

/// Reports the real end of a supervised runner process: `exited()` only when the runner
/// actually reaped it (also after a cancel or a timeout). An unreaped outcome
/// (`status == None`) is not an exit: the Supervisor hears nothing and the attempt stays
/// open for the shutdown sweep.
pub(crate) fn report_exit(supervisor: &Supervisor, attempt: AttemptId, out: &Outcome) {
    if out.status.is_some() {
        supervisor.exited(attempt, out.code());
    }
}

/// Spawns `argv` on the already begun `attempt` and waits for the result; `None`
/// when it was cancelled — or when the Supervisor shuts down (nothing was started,
/// like a cancel nothing to report). Blocks (worker threads). Stage 2.1d-a (T3): the
/// attempt is begun and the gate has decided before this runs — the spawn reports
/// `spawned()` / `spawn_failed()` on the begun attempt, the exit comes from the
/// caller-held outcome like everywhere else.
pub(crate) fn run_blocking_on(
    supervisor: &Supervisor,
    attempt: AttemptId,
    argv: &[OsString],
    env: BTreeMap<OsString, OsString>,
    timeout: u64,
) -> Option<Done> {
    let mut cmd = Command::new(argv.iter().cloned());
    cmd.env = env;
    cmd.timeout = Some(Duration::from_secs(timeout));
    cmd.max_output = DEFAULT_MAX_OUTPUT;
    let running = match spawn_attempt(supervisor, attempt, cmd) {
        Ok(running) => running,
        Err(SupervisedError::Runner(e)) => {
            return Some(Done {
                rc: 127,
                err: e.to_string().into_bytes(),
            });
        }
        // A begun attempt cannot shut the Supervisor down; nothing was started
        // either way, so like a cancel there is nothing to report.
        Err(SupervisedError::Shutdown) => return None,
    };
    let out = running.wait()?;
    // The real exit — only once the runner reaped the process. A `None` from `wait()`
    // (supervise thread died) or an unreaped outcome reports nothing.
    report_exit(supervisor, attempt, &out);
    if out.cancelled {
        return None;
    }
    if out.timed_out {
        return Some(Done {
            rc: 124,
            err: format!("Timed out after {timeout}s.").into_bytes(),
        });
    }
    Some(Done {
        rc: out.code(),
        err: out.stderr,
    })
}

/// `map[key] = value` in a mapping.
pub(super) fn set_in(map: &mut Value, key: &str, value: Value) {
    let Value::Map(pairs) = map else { return };
    match pairs
        .iter_mut()
        .find(|(k, _)| matches!(k, Value::Str(s) if s == key))
    {
        Some(p) => p.1 = value,
        None => pairs.push((Value::Str(key.to_owned()), value)),
    }
}

// ---- injected state access (GUI thread, one short borrow per call) -----------------------

impl FilesCoreRust {
    /// Keeps the shared registry of Commander sides' connections in step with this panel:
    /// with a Commander owner (`left` / `right`) and a host target it stores the current
    /// connection (the same one `queue_scp` gets, including a typed password); a local
    /// target or no target removes the entry. Never logged.
    pub(super) fn publish_commander_conn(&self) {
        let owner = self.transfers_owner.to_string();
        if owner.is_empty() {
            return;
        }
        let Some(handle) = self.deps.handle_opt() else {
            return;
        };
        let key = (self.transfers_id.to_string(), owner);
        let Ok(mut app) = handle.try_borrow_mut() else {
            return;
        };
        match self.service.conn() {
            Some(conn) => {
                app.commander_conns
                    .insert(key, (self.registry_token(), conn.clone()));
            }
            None => {
                if app.commander_conns.get(&key).map(|(t, _)| *t) == Some(self.registry_token()) {
                    app.commander_conns.remove(&key);
                }
            }
        }
    }

    /// Removes this panel's Commander connection entry (local target, no target, destruction).
    pub(super) fn forget_commander_conn(&mut self) {
        let owner = self.transfers_owner.to_string();
        if owner.is_empty() {
            return;
        }
        let Some(handle) = self.deps.handle_opt() else {
            return;
        };
        let key = (self.transfers_id.to_string(), owner);
        if let Ok(mut app) = handle.try_borrow_mut()
            && app.commander_conns.get(&key).map(|(t, _)| *t) == Some(self.registry_token())
        {
            // Only our own entry: a newer panel of the same side may have published since.
            app.commander_conns.remove(&key);
        }
    }

    /// This panel's identity in the registry: its address, fixed while the QObject lives.
    fn registry_token(&self) -> usize {
        std::ptr::from_ref(self) as usize
    }
}

impl Drop for FilesCoreRust {
    /// The panel is gone (tab closed): its Commander connection entry and its hold on an
    /// as-user shell (the last holder ends that shell) go with it.
    fn drop(&mut self) {
        self.forget_commander_conn();
        if let Some(shell) = self.as_user_held.take() {
            termigator_core::remote::as_user::release(&shell);
        }
    }
}

impl FilesCoreRust {
    /// Runs `f` with the injected shared state (the config `AppController` persists). Called
    /// only on the GUI thread; the borrow is held only inside `f` — no Qt call, signal
    /// emission or reentrant invokable happens while it is held (a violation panics on the
    /// `try_borrow_mut` guard). Worker threads only ever receive owned data extracted here.
    pub(super) fn with_state<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> R {
        let mut app = self.deps.state("FilesCore");
        f(&mut app)
    }

    /// The `launch` section as an owned value: the borrow ends at the clone, so argv
    /// builders and workers work on a snapshot, never on a borrow.
    pub(super) fn launch_section(&self) -> Value {
        self.with_state(|app| section(&app.cfg, "launch").clone())
    }

    /// `cfg["files_bookmarks"]` (created on first use).
    pub(super) fn with_store<R>(&self, f: impl FnOnce(&mut Value) -> R) -> R {
        self.with_state(|app| f(slot(&mut app.cfg, "files_bookmarks")))
    }

    /// Runs `f` with the service and a [`FilesCtx`] snapshot (the binary-lookup environment
    /// and the `launch` section, as the browsing decisions ask for). The borrow of the state
    /// is held only inside `f`.
    pub(super) fn with_service<R>(
        &mut self,
        f: impl FnOnce(&mut FilesService, &FilesCtx<'_>) -> R,
    ) -> R {
        let app = self.deps.state("FilesCore");
        let env = Env::system();
        let launch = section(&app.cfg, "launch").clone();
        let ctx = FilesCtx {
            env: &env,
            launch: &launch,
        };
        f(&mut self.service, &ctx)
    }

    /// [`Self::with_service`] with the remembered store too (`cfg["files_bookmarks"]`,
    /// created on first use).
    pub(super) fn with_service_store<R>(
        &mut self,
        f: impl FnOnce(&mut FilesService, &mut Value, &FilesCtx<'_>) -> R,
    ) -> R {
        let mut app = self.deps.state("FilesCore");
        let env = Env::system();
        let launch = section(&app.cfg, "launch").clone();
        let ctx = FilesCtx {
            env: &env,
            launch: &launch,
        };
        f(
            &mut self.service,
            slot(&mut app.cfg, "files_bookmarks"),
            &ctx,
        )
    }
}
