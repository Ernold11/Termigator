//! `FilesCore` methods that are not invokables: state helpers, the execution of the
//! service's `Run` / `SideRun` / `Enqueue` / `OpenEditor` effects and the command
//! completion. The transfer, edit and side-stat decisions live in the service
//! (`termigator_core::remote::files`); what stays here is the machine: the process
//! environment, the gate / supervisor / spawn plumbing, the transfer queue and the editor
//! start.

use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use cxx_qt::{CxxQtType, Threading};
use termigator_core::config::doc::Value;
use termigator_core::config::model::strip_space;
use termigator_core::proc::runner::{CancelHandle, Command};
use termigator_core::proc::supervisor::{AttemptId, Supervisor};
use termigator_core::proto::ssh_master::with_control_master_no;
use termigator_core::remote::files::{RunPurpose, SideStat, TransferJob};
use termigator_core::remote::listing::{Argv, RemoteEntry};
use termigator_core::shell::split;

use crate::app::gates::Released;
use crate::gate_start::{Begun, begin_gated, settle};
use crate::transfers_qobj::{QueueError, ScpRequest, queue_scp};

use super::helpers::{
    LIST_TIMEOUT, SupervisedError, classify_ssh, command_env, credentials, qs, report_exit,
    spawn_attempt,
};
use super::qobject;

/// Where a gate-held command goes once the gate lets it through (Stage 2.2c): the panel's
/// own command (its purpose and ticket live in the [`FilesService`], under the same token)
/// or a side command (its [`SideStat`] lives in the service, same token).
pub(super) enum GatedTarget {
    Panel,
    Side,
}

/// A Files command held back by the gate (Stage 2.2c): the attempt waits for
/// the terminal's login to the same host; [`FilesCore::gate_released`] spawns
/// it when the gate lets it through. The window close withdraws the attempt.
pub(super) struct GatedStart {
    pub(super) attempt: AttemptId,
    pub(super) cmd: Command,
    pub(super) target: GatedTarget,
}

impl qobject::FilesCore {
    // ---- state helpers

    pub(super) fn entry_at(&self, row: usize) -> Option<&RemoteEntry> {
        self.service.entry_at(row)
    }

    /// The entries behind `rows` (the ".." row has none).
    pub(super) fn entries_of(&self, rows: &[usize]) -> Vec<RemoteEntry> {
        self.service.entries_of(rows)
    }

    pub(super) fn host_label(&self) -> String {
        self.label.to_string()
    }

    pub(super) fn say(mut self: Pin<&mut Self>, text: &str) {
        self.as_mut().set_status(qs(text));
    }

    pub(super) fn warn(mut self: Pin<&mut Self>, text: &str) {
        self.as_mut().warning(qs(text));
    }

    /// The panel lists `path` (the raw entry point the as-user paths use: no pause).
    pub(super) fn navigate_bytes(mut self: Pin<&mut Self>, path: Vec<u8>) {
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, ctx| svc.navigate_to(ctx, path));
        self.as_mut().apply(fx);
    }

    // ---- the Run effects (gate, supervisor, spawn exactly as before)

    /// Executes a `Run` effect: the process environment, the busy property, the as-user
    /// detour or the gate / supervisor / spawn — the tail of the old `run()`. The service
    /// already took the busy slot, allocated `token` and registered its purpose and ticket.
    pub(super) fn run_effect(
        mut self: Pin<&mut Self>,
        token: u64,
        argv: Argv,
        _purpose: RunPurpose,
    ) {
        let Some(conn) = self.service.conn().cloned() else {
            return;
        };
        let creds = self.with_state(|app| credentials(&app.cfg).to_vec());
        let env = match command_env(&conn, &creds, &self.host_label()) {
            Ok(env) => env,
            Err(text) => {
                // Nothing ran: free the slot and say why, before any busy property was set.
                let fx = self.as_mut().rust_mut().service.abandon(token, &text);
                self.as_mut().apply(fx);
                return;
            }
        };
        self.as_mut().set_busy(true);
        if let Some(shell) = self.as_mut().as_user_shell() {
            let cancel = CancelHandle::default();
            self.as_mut()
                .rust_mut()
                .pending
                .insert(token, (cancel, None));
            self.as_user_exec(shell, &argv, move |c, rc, o, e| {
                c.command_done(token, rc, o, e)
            });
            return;
        }
        let mut cmd = Command::new(
            argv.iter()
                .map(|a| termigator_core::platform::os_string_from_vec(a.clone())),
        );
        cmd.env = env;
        cmd.timeout = Some(Duration::from_secs(LIST_TIMEOUT));
        // Worker threads get owned data plus this `Arc` clone — never a borrow of the state.
        let supervisor = self.deps.supervisor("FilesCore").clone();
        // The gate decides: a listing waits for the terminal's login (G5), and the
        // answer comes back through `gate_released` (C5 lives in `begin_gated`).
        let thread = self.qt_thread();
        let deliver = move |released: Released| {
            thread
                .queue(move |c: Pin<&mut qobject::FilesCore>| c.gate_released(token, released))
                .is_ok()
        };
        let app = self.deps.handle("FilesCore").clone();
        match begin_gated(
            &app,
            &supervisor,
            classify_ssh(&cmd.argv).0,
            &cmd.argv,
            &cmd.env,
            deliver,
        ) {
            Begun::Run {
                attempt,
                argv: run_argv,
            } => {
                cmd.argv = run_argv;
                self.as_mut()
                    .spawn_panel_command(supervisor, token, attempt, cmd);
            }
            Begun::Wait { attempt } => {
                self.as_mut().rust_mut().gated.insert(
                    token,
                    GatedStart {
                        attempt,
                        cmd,
                        target: GatedTarget::Panel,
                    },
                );
                self.as_mut().say("Waiting for the terminal's login…");
            }
            Begun::Failed => {
                self.as_mut()
                    .spawn_failed(token, SupervisedError::Shutdown.to_string());
            }
        }
    }

    /// The start failed before any process ran (`Shutdown`, a runner refusal or
    /// a `Refused` gate): the panel's command slot is closed with the failure,
    /// exactly like a failed supervised spawn always reported it.
    pub(super) fn spawn_failed(mut self: Pin<&mut Self>, token: u64, message: String) {
        let active = self.active;
        let terminal_user = self.terminal_user.to_string();
        let as_user = self.as_user.to_string();
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service_store(|svc, store, ctx| {
                svc.command_done(
                    ctx,
                    store,
                    token,
                    127,
                    &[],
                    message.as_bytes(),
                    active,
                    &terminal_user,
                    &as_user,
                )
            });
        self.as_mut().apply(fx);
    }

    /// Spawns the prepared `cmd` on the attempt the gate already let through
    /// (Stage 2.2c) and continues exactly like the old `run()` always did: the
    /// adapter's handle entry, the watcher thread, `report_exit` once the runner
    /// reaped the process.
    fn spawn_panel_command(
        mut self: Pin<&mut Self>,
        supervisor: Arc<Supervisor>,
        token: u64,
        attempt: AttemptId,
        cmd: Command,
    ) {
        let running = match spawn_attempt(&supervisor, attempt, cmd) {
            Ok(running) => running,
            Err(e) => {
                self.as_mut().spawn_failed(token, e.to_string());
                return;
            }
        };
        let cancel = running.cancel_handle();
        let stop = cancel.clone();
        self.as_mut()
            .rust_mut()
            .pending
            .insert(token, (cancel, Some(attempt)));
        let thread = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("termigator-files-cmd".to_owned())
            .spawn(move || {
                let Some(out) = running.wait() else { return };
                // The real exit — also after a cancel or a timeout — exactly once, only
                // when the runner reaped the process. `wait() == None` reports nothing.
                report_exit(&supervisor, attempt, &out);
                if out.cancelled {
                    return;
                }
                let (rc, o, e) = if out.timed_out {
                    (
                        124,
                        Vec::new(),
                        format!("Timed out after {LIST_TIMEOUT}s.").into_bytes(),
                    )
                } else {
                    (out.code(), out.stdout, out.stderr)
                };
                let _ = thread.queue(move |c: Pin<&mut qobject::FilesCore>| {
                    c.command_done(token, rc, o, e);
                });
            });
        if spawned.is_err() {
            self.stop_unwatched(attempt, &stop);
            self.as_mut()
                .command_done(token, 1, Vec::new(), b"Could not start a thread.".to_vec());
        }
    }

    /// The gate let a held-back command through (Stage 2.2c): spawn it on its
    /// attempt and continue on the ordinary path. `Establish`/`Client` start
    /// the command as it was built, `Ungated` with `ControlMaster=no`;
    /// `Refused` (the application is closing) ends the attempt without a
    /// process. A release never says `Wait` (audit C-1): a gated command is
    /// spawned exactly once.
    fn gate_released(mut self: Pin<&mut Self>, token: u64, released: Released) {
        let Some(gated) = self.as_mut().rust_mut().gated.remove(&token) else {
            return;
        };
        let supervisor = self.deps.supervisor("FilesCore").clone();
        let GatedStart {
            attempt,
            cmd,
            target,
        } = gated;
        let Some(cmd) = settle(
            released,
            cmd,
            |mut cmd| {
                cmd.argv = with_control_master_no(&cmd.argv);
                cmd
            },
            &supervisor,
            attempt,
        ) else {
            match target {
                GatedTarget::Panel => self
                    .as_mut()
                    .spawn_failed(token, SupervisedError::Shutdown.to_string()),
                GatedTarget::Side => self.as_mut().side_stat_done(token, 1, Vec::new()),
            }
            return;
        };
        match target {
            GatedTarget::Panel => self
                .as_mut()
                .spawn_panel_command(supervisor, token, attempt, cmd),
            GatedTarget::Side => self
                .as_mut()
                .spawn_side_command(supervisor, token, attempt, cmd),
        }
    }

    /// A command finished (`TransfersCore.jobFinished`-like tokens, the as-user shell, the
    /// watcher threads): the handles entry goes, the completion decisions are the service's.
    pub(super) fn command_done(
        mut self: Pin<&mut Self>,
        token: u64,
        rc: i32,
        out: Vec<u8>,
        err: Vec<u8>,
    ) {
        self.as_mut().rust_mut().pending.remove(&token);
        let active = self.active;
        let terminal_user = self.terminal_user.to_string();
        let as_user = self.as_user.to_string();
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service_store(|svc, store, ctx| {
                svc.command_done(
                    ctx,
                    store,
                    token,
                    rc,
                    &out,
                    &err,
                    active,
                    &terminal_user,
                    &as_user,
                )
            });
        self.as_mut().apply(fx);
    }

    // ---- the Enqueue effects (the transfer queue, exactly as before)

    /// Executes an `Enqueue` effect: queues one scp job against `conn` (default: the
    /// panel's host). A failure is said / warned as the old `enqueue` always did and
    /// reported to the service (the job's bookkeeping, e.g. a retried save).
    pub(super) fn run_enqueue(mut self: Pin<&mut Self>, conn: Option<Value>, job: TransferJob) {
        let now = u64::try_from(self.clock.elapsed().as_millis()).unwrap_or(u64::MAX);
        let Some(conn) = conn.or_else(|| self.service.conn().cloned()) else {
            self.report_enqueue_failed(&job.purpose, now);
            return;
        };
        let TransferJob {
            upload,
            local,
            remote,
            label,
            recursive,
            purpose,
        } = job;
        let queue = self.transfers_id.to_string();
        let host_label = self.host_label();
        let app = self.deps.handle("FilesCore").clone();
        let result = queue_scp(
            ScpRequest {
                queue: &queue,
                host_label: &host_label,
                conn: &conn,
                upload,
                local,
                remote,
                label,
                recursive,
                preserve: false,
                purpose: purpose.clone(),
            },
            &app,
        );
        match result {
            Ok(()) => {}
            Err(QueueError::Status(t)) => {
                self.as_mut().say(&t);
                self.report_enqueue_failed(&purpose, now);
            }
            Err(QueueError::Warn(t)) => {
                self.as_mut().warn(&t);
                self.report_enqueue_failed(&purpose, now);
            }
        }
    }

    /// A queued job never made it into the transfer queue: the service drops its
    /// bookkeeping (`edit_pending` of an Edit download, `save_targets` of a save).
    fn report_enqueue_failed(mut self: Pin<&mut Self>, purpose: &str, now: u64) {
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, _| svc.enqueue_failed(purpose, now));
        self.as_mut().apply(fx);
    }

    // ---- the SideRun effects (gate, supervisor, spawn exactly as before)

    /// Executes a `SideRun` effect: the terminal-user probe always runs as a runner
    /// process beside the panel; the other side commands go through the panel's as-user
    /// shell when it is on, else through the same gate / supervisor / spawn as the old
    /// `side_command`. The service already took `token` and registered the purpose.
    pub(super) fn run_side_effect(
        mut self: Pin<&mut Self>,
        token: u64,
        conn: Value,
        argv: Argv,
        what: SideStat,
    ) {
        // The terminal-user probe asks as the login user over the terminal's own connection.
        let shell = if matches!(what, SideStat::UserProbe { .. }) {
            None
        } else {
            self.as_mut().as_user_shell()
        };
        if let Some(shell) = shell {
            self.as_user_exec(shell, &argv, move |c, rc, o, _| {
                c.side_stat_done(token, rc, o);
            });
            return;
        }
        // The credentials as an owned snapshot: the borrow ends here, before any worker
        // or Qt work (the environment reads the stored credential).
        let creds = self.with_state(|app| credentials(&app.cfg).to_vec());
        let cmd = command_env(&conn, &creds, &self.host_label()).map(|env| {
            let mut cmd = Command::new(
                argv.iter()
                    .map(|a| termigator_core::platform::os_string_from_vec(a.clone())),
            );
            cmd.env = env;
            cmd.timeout = Some(Duration::from_secs(LIST_TIMEOUT));
            cmd
        });
        let Ok(cmd) = cmd else {
            self.as_mut().side_stat_done(token, 1, Vec::new());
            return;
        };
        // Worker threads get owned data plus this `Arc` clone — never a borrow of the state.
        let supervisor = self.deps.supervisor("FilesCore").clone();
        // A side command waits at the gate like a listing, but says nothing: it
        // is a background stat, not a panel action (C6 is only for `run()`).
        let thread = self.qt_thread();
        let deliver = move |released: Released| {
            thread
                .queue(move |c: Pin<&mut qobject::FilesCore>| c.gate_released(token, released))
                .is_ok()
        };
        let app = self.deps.handle("FilesCore").clone();
        match begin_gated(
            &app,
            &supervisor,
            classify_ssh(&cmd.argv).0,
            &cmd.argv,
            &cmd.env,
            deliver,
        ) {
            Begun::Run {
                attempt,
                argv: run_argv,
            } => {
                let mut cmd = cmd;
                cmd.argv = run_argv;
                self.as_mut()
                    .spawn_side_command(supervisor, token, attempt, cmd);
            }
            Begun::Wait { attempt } => {
                self.as_mut().rust_mut().gated.insert(
                    token,
                    GatedStart {
                        attempt,
                        cmd,
                        target: GatedTarget::Side,
                    },
                );
            }
            Begun::Failed => {
                self.as_mut().side_stat_done(token, 1, Vec::new());
            }
        }
    }

    /// Spawns the prepared side command on the attempt the gate already let
    /// through (Stage 2.2c) and continues exactly like `side_command()` always
    /// did: the watcher thread, `report_exit` once the runner reaped the process.
    fn spawn_side_command(
        mut self: Pin<&mut Self>,
        supervisor: Arc<Supervisor>,
        token: u64,
        attempt: AttemptId,
        cmd: Command,
    ) {
        let running = match spawn_attempt(&supervisor, attempt, cmd) {
            Ok(running) => running,
            Err(_) => {
                self.as_mut().side_stat_done(token, 1, Vec::new());
                return;
            }
        };
        let stop = running.cancel_handle();
        let thread = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("termigator-files-stat".to_owned())
            .spawn(move || {
                let (rc, out) = match running.wait() {
                    Some(o) => {
                        // The real exit — also after a timeout — exactly once, only when
                        // the runner reaped the process. `wait() == None` reports nothing.
                        report_exit(&supervisor, attempt, &o);
                        if !o.cancelled && !o.timed_out {
                            (o.code(), o.stdout)
                        } else {
                            (1, Vec::new())
                        }
                    }
                    None => (1, Vec::new()),
                };
                let _ = thread.queue(move |c: Pin<&mut qobject::FilesCore>| {
                    c.side_stat_done(token, rc, out);
                });
            });
        if spawned.is_err() {
            self.stop_unwatched(attempt, &stop);
            self.as_mut().side_stat_done(token, 1, Vec::new());
        }
    }

    /// A runner process whose watcher thread could not start: nobody will hold its outcome.
    /// The Supervisor hears the cancel, then the group is stopped (the runner's own thread
    /// still reaps it). No `exited()` — the real end is unknown here; the attempt stays open
    /// for the shutdown sweep.
    fn stop_unwatched(&self, attempt: AttemptId, stop: &CancelHandle) {
        self.deps.supervisor("FilesCore").cancelled(attempt);
        stop.cancel();
    }

    /// A side command finished: the completion decisions are the service's (the user
    /// probe, the base stat, the save check).
    pub(super) fn side_stat_done(mut self: Pin<&mut Self>, token: u64, rc: i32, out: Vec<u8>) {
        let fx = self
            .as_mut()
            .rust_mut()
            .with_service(|svc, _| svc.side_stat_done(token, rc, &out));
        self.as_mut().apply(fx);
    }

    // ---- the OpenEditor effect (the editor start stays adapter-side: a process)

    /// Executes an `OpenEditor` effect: the desktop's default application (`editor`
    /// empty) or the configured editor command; the status becomes `ready` — or the
    /// editor error, exactly like the old `open_for_edit`.
    pub(super) fn open_editor(mut self: Pin<&mut Self>, path: PathBuf, ready: String) {
        let launch = self.launch_section();
        let editor = launch
            .get("editor")
            .map(termigator_core::config::model::value_str)
            .map(|e| strip_space(&e).to_owned())
            .unwrap_or_default();
        if editor.is_empty() {
            self.as_mut().open_url(qs(&path.to_string_lossy()));
        } else {
            let started = split(&editor)
                .map_err(|e| e.to_string())
                .and_then(|mut argv| {
                    if argv.is_empty() {
                        return Err("empty command".to_owned());
                    }
                    let prog = argv.remove(0);
                    let mut cmd = std::process::Command::new(prog);
                    cmd.args(argv).arg(&path);
                    termigator_core::platform::new_process_group(&mut cmd)
                        .spawn()
                        .map_err(|e| e.to_string())
                });
            match started {
                Ok(mut child) => {
                    if let Err(e) = std::thread::Builder::new()
                        .name("termigator-editor-reap".to_owned())
                        .spawn(move || {
                            let _ = child.wait(); // reaped, not waited for
                        })
                    {
                        // shortcut: a zombie until the app exits if the reaper thread cannot
                        // start; upgrade to a shared reaper if it ever happens.
                        eprintln!("termigator: cannot start the editor reaper thread: {e}");
                    }
                }
                Err(err) => {
                    self.as_mut()
                        .say(&format!("Could not open an editor: {err}"));
                    return;
                }
            }
        }
        self.as_mut().say(&ready);
    }
}
