//! `FileSyncCore`: the Synchronize dialog (the sync dialog), bound to the host it was
//! opened for.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use serde_json::Value as J;
use termigator_core::config::doc::Value;
use termigator_core::config::model::section;
use termigator_core::proc::runner::{CancelHandle, Command};
use termigator_core::proc::supervisor::{AttemptId, Supervisor};
use termigator_core::proto::ssh::Env;
use termigator_core::proto::ssh_master::with_control_master_no;
use termigator_core::remote::listing::{RemoteOps, display_name};
use termigator_core::remote::sync::{
    Direction, RunPlan, SyncAction, SyncOp, compare_roots, expanded_local_root, parse_remote_tree,
    plan_sync, remote_tree_argv, scan_sync,
};

// The pure view of the plan lives in core (`remote::sync`); re-exported so the
// `files_sync_qobj::plan_json` path does not move.
pub use termigator_core::remote::sync::plan_json;

use crate::app::gates::Released;
use crate::files_qobj::{
    SupervisedError, build, classify_ssh, command_env, err_text, int_list, qs, report_exit,
    run_blocking_on, spawn_attempt, stripped,
};
use crate::gate_start::{Begun, begin_gated, settle};
use crate::inject::Injected;
use crate::shell_qobj::AppState;
use crate::transfers_qobj::{QueueError, ScpRequest, queue_scp};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(bool, busy)]
        type FileSyncCore = super::FileSyncCoreRust;

        /// A message for the dialog: `level` is error | info | positive | warning.
        #[qsignal]
        fn message(self: Pin<&mut FileSyncCore>, level: QString, text: QString);

        /// The compared plan: `{rows: [...]}`.
        #[qsignal]
        fn plan_ready(self: Pin<&mut FileSyncCore>, json: QString);

        /// The copies were queued (the dialog clears its table).
        #[qsignal]
        fn queued(self: Pin<&mut FileSyncCore>);

        /// `binding`: `FilesCore.bindingJson()`; `queue`: the name
        /// of the panel's transfer queue.
        #[qinvokable]
        fn bind(self: Pin<&mut FileSyncCore>, binding: &QString, queue: &QString);

        /// Compare (`direction`: upload | download | both).
        #[qinvokable]
        fn compare(
            self: Pin<&mut FileSyncCore>,
            local: &QString,
            remote: &QString,
            direction: &QString,
        );

        /// Synchronize the ticked rows (`checked_json`: row numbers of the plan).
        #[qinvokable]
        fn run(
            self: Pin<&mut FileSyncCore>,
            checked_json: &QString,
            local: &QString,
            remote: &QString,
        );

        /// The text of the compare / synchronize inputs changed: the plan is void.
        #[qinvokable]
        fn invalidate(self: Pin<&mut FileSyncCore>);

        /// The saved passwords were locked: a typed one is forgotten too.
        #[qinvokable]
        fn forget_passwords(self: Pin<&mut FileSyncCore>);

        #[qinvokable]
        fn shutdown(self: Pin<&mut FileSyncCore>);
    }

    impl cxx_qt::Threading for FileSyncCore {}
    impl cxx_qt::Initialize for FileSyncCore {}
}

#[derive(Default)]
pub struct FileSyncCoreRust {
    busy: bool,
    conn: Option<Value>,
    label: String,
    queue: String,
    plan: Vec<SyncAction>,
    /// The compare command in flight: its cancel handle and Supervisor attempt (cancelled
    /// in `shutdown`, with the exit reported later by the worker that holds the outcome).
    cancel: Option<(CancelHandle, AttemptId)>,
    /// A start parked at the gate (Stage 2.1d-a, T2/T3): the compare or the remote
    /// mkdir waits for the terminal's login to the same host; `gate_released` spawns
    /// it. One at a time: the dialog runs its compare and its mkdir one after another.
    gated: Option<ParkedStart>,
    /// The one Supervisor of this app instance (a clone of the state's, injected in
    /// `initialize`): every spawned Files process is reported to it as an attempt; also the
    /// handed-over application state, read for the launch section and credentials and never
    /// sent to a worker thread.
    deps: Injected,
}

/// A FileSync start held back by the gate (Stage 2.1d-a, T2/T3): everything the
/// continuation needs once the gate lets the attempt through.
enum ParkedStart {
    /// The compare: after the spawn the worker parses the remote tree and plans.
    Compare {
        attempt: AttemptId,
        cmd: Command,
        local_path: PathBuf,
        direction: Direction,
        shown_remote: String,
    },
    /// The remote mkdir before the copies: after the wait the copies are enqueued.
    Mkdir {
        attempt: AttemptId,
        argv: Vec<OsString>,
        env: BTreeMap<OsString, OsString>,
        plan: RunPlan,
    },
}

impl ParkedStart {
    /// The attempt the gate holds; `shutdown` withdraws it (it never spawned).
    fn attempt(&self) -> AttemptId {
        match self {
            ParkedStart::Compare { attempt, .. } | ParkedStart::Mkdir { attempt, .. } => *attempt,
        }
    }
}

fn msg(c: Pin<&mut qobject::FileSyncCore>, level: &str, text: &str) {
    c.message(qs(level), qs(text));
}

impl cxx_qt::Initialize for qobject::FileSyncCore {
    fn initialize(mut self: Pin<&mut Self>) {
        // Injected once, when QML constructs the dialog: the same state `AppController` reads
        // and saves. There is no fallback — a missing `hand_over` fails here, loudly.
        self.as_mut().rust_mut().deps = Injected::from_root();
    }
}

impl FileSyncCoreRust {
    /// Runs `f` with the injected shared state (the config `AppController` persists). Called
    /// only on the GUI thread; the borrow is held only inside `f` — no Qt call, signal
    /// emission or reentrant invokable happens while it is held (a violation panics on the
    /// `try_borrow_mut` guard). Worker threads only ever receive owned data extracted here.
    fn with_state<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> R {
        let mut app = self.deps.state("FileSyncCore");
        f(&mut app)
    }

    /// The launch section as an owned snapshot; the borrow ends at the clone, before any argv
    /// building or worker spawn.
    fn launch_section(&self) -> Value {
        self.with_state(|app| section(&app.cfg, "launch").clone())
    }
}

impl qobject::FileSyncCore {
    fn bind(mut self: Pin<&mut Self>, binding: &QString, queue: &QString) {
        let j: J = crate::qml_json::value("bind", &binding.to_string()).unwrap_or(J::Null);
        let conn = j.get("conn").map(Value::from_json);
        let label = j.get("label").and_then(J::as_str).unwrap_or_default();
        let mut me = self.as_mut().rust_mut();
        me.conn = conn;
        me.label = label.to_owned();
        me.queue = queue.to_string();
    }

    fn invalidate(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().plan.clear();
    }

    fn compare(mut self: Pin<&mut Self>, local: &QString, remote: &QString, direction: &QString) {
        // The roots (local folder exists, remote not empty) are checked in core.
        let home = termigator_core::platform::home_text();
        let (local_path, remote) =
            match compare_roots(&stripped(local), &stripped(remote), home.as_deref()) {
                Ok(roots) => roots,
                Err(e) => {
                    msg(self, "error", &e);
                    return;
                }
            };
        let Some(conn) = self.conn.clone() else {
            return;
        };
        let launch = self.launch_section();
        let argv = match build(&conn, &launch, |o| remote_tree_argv(o, &remote)) {
            Ok(a) => a,
            Err(e) => {
                let t = if e.is_empty() {
                    "Cannot list the remote folder.".to_owned()
                } else {
                    e
                };
                msg(self, "error", &t);
                return;
            }
        };
        let env = match self.with_state(|app| command_env(&app.cfg, &conn, &self.label)) {
            Ok(e) => e,
            Err(e) => {
                msg(self, "error", &e);
                return;
            }
        };
        msg(self.as_mut(), "info", "Comparing…");
        self.as_mut().set_busy(true);
        let direction = Direction::parse(&direction.to_string()).unwrap_or(Direction::Upload);
        let shown_remote = display_name(&remote);
        let mut cmd = Command::new(
            argv.iter()
                .map(|a| termigator_core::platform::os_string_from_vec(a.clone())),
        );
        cmd.env = env;
        cmd.timeout = Some(Duration::from_secs(300));
        // The worker gets owned data plus this `Arc` clone — never a borrow of the state.
        let supervisor = self.deps.supervisor("FileSyncCore").clone();
        // T2: a compare may wait for the terminal's login; the answer comes back
        // through `gate_released` (a decision for a dead object never holds the
        // gate's queue — `begin_gated` withdraws it, C5).
        let thread = self.qt_thread();
        let deliver = move |released: Released| {
            thread
                .queue(move |c: Pin<&mut qobject::FileSyncCore>| c.gate_released(released))
                .is_ok()
        };
        let app = self.deps.handle("FileSyncCore").clone();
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
                self.spawn_compare(
                    supervisor,
                    attempt,
                    cmd,
                    local_path,
                    direction,
                    shown_remote,
                );
            }
            Begun::Wait { attempt } => {
                if self.as_mut().rust_mut().gated.is_some() {
                    // Not reachable through the dialog (the compare and the mkdir
                    // run one after another, and `busy` holds a second compare
                    // back): a second parked start would leak its attempt, so it
                    // is withdrawn instead.
                    supervisor.withdrawn(attempt);
                    self.failed_compare(&shown_remote, &SupervisedError::Shutdown.to_string());
                    return;
                }
                self.as_mut().rust_mut().gated = Some(ParkedStart::Compare {
                    attempt,
                    cmd,
                    local_path,
                    direction,
                    shown_remote,
                });
                msg(self.as_mut(), "info", "Waiting for the terminal's login…");
            }
            Begun::Failed => {
                self.failed_compare(&shown_remote, &SupervisedError::Shutdown.to_string());
            }
        }
    }

    /// The compare failed before any process ran (a refused `begin()`, a runner
    /// refusal or a `Refused` gate): exactly the message a failed supervised
    /// spawn always produced.
    fn failed_compare(mut self: Pin<&mut Self>, shown_remote: &str, message: &str) {
        self.as_mut().set_busy(false);
        msg(
            self,
            "error",
            &format!(
                "Listing {shown_remote} failed: {}",
                err_text(message.as_bytes(), 127)
            ),
        );
    }

    /// Spawns the prepared compare command on the attempt the gate already let
    /// through (T2) and continues exactly like `compare()` always did: the
    /// cancel handle, the worker thread, `report_exit` and the queued plan.
    fn spawn_compare(
        mut self: Pin<&mut Self>,
        supervisor: Arc<Supervisor>,
        attempt: AttemptId,
        cmd: Command,
        local_path: PathBuf,
        direction: Direction,
        shown_remote: String,
    ) {
        let running = match spawn_attempt(&supervisor, attempt, cmd) {
            Ok(running) => running,
            Err(e) => {
                self.failed_compare(&shown_remote, &e.to_string());
                return;
            }
        };
        self.as_mut().rust_mut().cancel = Some((running.cancel_handle(), attempt));
        let thread = self.qt_thread();
        let reply = thread.clone();
        let sup = Arc::clone(&supervisor);
        // `running` reaches the thread through a channel, so a thread that cannot start leaves
        // it here: its real outcome is still waited for and reported (Phase 4).
        let (running_tx, running_rx) =
            std::sync::mpsc::channel::<termigator_core::proc::runner::Running>();
        if let Err(e) = std::thread::Builder::new()
            .name("termigator-sync-compare".to_owned())
            .spawn(move || {
                let Ok(running) = running_rx.recv() else {
                    return;
                };
                let Some(out) = running.wait() else { return };
                // The real exit — also after a cancel or a timeout — exactly once, only when
                // the runner reaped the process. `wait() == None` reports nothing.
                report_exit(&supervisor, attempt, &out);
                if out.cancelled {
                    return;
                }
                // The runner caps the output: what a cut list leaves out would look missing.
                let (rc, stdout, stderr) = if out.stdout_truncated {
                    (
                        1,
                        Vec::new(),
                        b"the folder is too large to compare.".to_vec(),
                    )
                } else if out.timed_out {
                    (124, Vec::new(), b"Timed out after 300s.".to_vec())
                } else {
                    (out.code(), out.stdout, out.stderr)
                };
                let result = if rc != 0 {
                    Err(format!(
                        "Listing {shown_remote} failed: {}",
                        err_text(&stderr, rc)
                    ))
                } else {
                    let (tree, rejected) = parse_remote_tree(&stdout);
                    let plan = plan_sync(&scan_sync(&local_path), &tree, direction);
                    Ok((plan, rejected))
                };
                let _ = thread.queue(move |mut c: Pin<&mut qobject::FileSyncCore>| {
                    c.as_mut().set_busy(false);
                    match result {
                        Err(text) => msg(c, "error", &text),
                        Ok((plan, rejected)) => {
                            let (rows, level, text) = plan_json(&plan, &rejected);
                            c.as_mut().rust_mut().plan = plan;
                            c.as_mut().plan_ready(qs(&rows.to_string()));
                            msg(c, level, &text);
                        }
                    }
                });
            })
        {
            // The compare command is already running: cancel it and wait here (GUI thread,
            // bounded by the runner's kill grace) for the real reap, so `exited` is never
            // reported for a process that may still run (P4-5).
            running.cancel_handle().cancel();
            if let Some(out) = running.wait() {
                report_exit(&sup, attempt, &out);
            }
            let text = format!("Could not start a thread: {e}");
            let _ = reply.queue(move |mut c: Pin<&mut qobject::FileSyncCore>| {
                c.as_mut().set_busy(false);
                msg(c, "error", &text);
            });
        } else {
            // The receiver is the thread just started, blocked on this send.
            let _ = running_tx.send(running);
        }
    }

    /// The gate let a parked start through (Stage 2.1d-a, T2/T3): spawn it on
    /// its attempt and continue on the ordinary path. Without a parked start
    /// this is a no-op — the start was withdrawn (the dialog closed or a new
    /// start replaced it) and its notify with it.
    fn gate_released(mut self: Pin<&mut Self>, released: Released) {
        let Some(parked) = self.as_mut().rust_mut().gated.take() else {
            return;
        };
        let supervisor = self.deps.supervisor("FileSyncCore").clone();
        match parked {
            ParkedStart::Compare {
                attempt,
                cmd,
                local_path,
                direction,
                shown_remote,
            } => {
                let Some(cmd) = settle(
                    released,
                    cmd,
                    |mut cmd| {
                        // The gate fell back after `max_wait` (G4): start with
                        // `ControlMaster=no`, like everywhere else (2.2c).
                        cmd.argv = with_control_master_no(&cmd.argv);
                        cmd
                    },
                    &supervisor,
                    attempt,
                ) else {
                    self.failed_compare(&shown_remote, &SupervisedError::Shutdown.to_string());
                    return;
                };
                self.spawn_compare(
                    supervisor,
                    attempt,
                    cmd,
                    local_path,
                    direction,
                    shown_remote,
                );
            }
            ParkedStart::Mkdir {
                attempt,
                argv,
                env,
                plan,
            } => {
                let Some(argv) = settle(
                    released,
                    argv,
                    |argv| with_control_master_no(&argv),
                    &supervisor,
                    attempt,
                ) else {
                    // Today's Shutdown path of the mkdir: no message, no copies (T3).
                    return;
                };
                self.spawn_mkdir(supervisor, attempt, argv, env, plan);
            }
        }
    }

    fn run(mut self: Pin<&mut Self>, checked_json: &QString, local: &QString, remote: &QString) {
        let todo: Vec<SyncAction> = int_list("run", checked_json)
            .iter()
            .filter_map(|i| self.plan.get(*i))
            .filter(|a| a.op != SyncOp::Conflict)
            .cloned()
            .collect();
        if todo.is_empty() {
            return;
        }
        let home = termigator_core::platform::home_text();
        let local_root = expanded_local_root(&stripped(local), home.as_deref());
        let remote_root = stripped(remote).into_bytes();
        // Defence in depth: every local path must stay inside the chosen folder.
        let plan = match RunPlan::prepare(&local_root, &remote_root, &todo) {
            Ok(p) => p,
            Err(text) => {
                msg(self, "error", &text);
                return;
            }
        };
        for d in &plan.local_dirs {
            if let Err(e) = std::fs::create_dir_all(d) {
                msg(
                    self,
                    "error",
                    &format!("Cannot create {}: {e}", d.display()),
                );
                return;
            }
        }
        let Some(conn) = self.conn.clone() else {
            return;
        };
        let launch = self.launch_section();
        let sys_env = Env::system();
        let ops = RemoteOps {
            conn: &conn,
            launch: &launch,
            env: &sys_env,
        };
        let mkdir = match plan.mkdir_argv(&ops).transpose() {
            Ok(m) => m,
            Err(e) => {
                let t = if e.is_empty() {
                    "Cannot create the remote folders.".to_owned()
                } else {
                    e
                };
                msg(self, "error", &t);
                return;
            }
        };
        let Some(argv) = mkdir else {
            self.enqueue_copies(&plan);
            return;
        };
        let env = match self.with_state(|app| command_env(&app.cfg, &conn, &self.label)) {
            Ok(e) => e,
            Err(e) => {
                msg(self, "error", &e);
                return;
            }
        };
        let thread = self.qt_thread();
        // T3 (Stage 2.1d-a): the attempt is begun and the gate decides on the GUI
        // thread — only then does the worker thread run `run_blocking_on` on the
        // begun attempt, which reports the spawn, the cancel and the real exit to
        // the Supervisor itself — one lifecycle for all its users.
        let supervisor = self.deps.supervisor("FileSyncCore").clone();
        let argv_os: Vec<OsString> = argv
            .iter()
            .map(|a| termigator_core::platform::os_string_from_vec(a.clone()))
            .collect();
        let deliver = move |released: Released| {
            thread
                .queue(move |c: Pin<&mut qobject::FileSyncCore>| c.gate_released(released))
                .is_ok()
        };
        let app = self.deps.handle("FileSyncCore").clone();
        match begin_gated(
            &app,
            &supervisor,
            classify_ssh(&argv_os).0,
            &argv_os,
            &env,
            deliver,
        ) {
            Begun::Run {
                attempt,
                argv: run_argv,
            } => {
                self.spawn_mkdir(supervisor, attempt, run_argv, env, plan);
            }
            Begun::Wait { attempt } => {
                if self.as_mut().rust_mut().gated.is_some() {
                    // Not reachable through the dialog; see the compare's Wait arm.
                    supervisor.withdrawn(attempt);
                    return;
                }
                self.as_mut().rust_mut().gated = Some(ParkedStart::Mkdir {
                    attempt,
                    argv: argv_os,
                    env,
                    plan,
                });
            }
            Begun::Failed => {
                // Today's Shutdown path: no message, no copies.
            }
        }
    }

    /// Spawns the prepared remote mkdir on the attempt the gate already let
    /// through (T3) and continues exactly like `run()` always did: the worker
    /// thread runs [`run_blocking_on`], the result queues the copies or shows
    /// the error.
    fn spawn_mkdir(
        self: Pin<&mut Self>,
        supervisor: Arc<Supervisor>,
        attempt: AttemptId,
        argv: Vec<OsString>,
        env: BTreeMap<OsString, OsString>,
        plan: RunPlan,
    ) {
        let thread = self.qt_thread();
        let reply = thread.clone();
        let sup = Arc::clone(&supervisor);
        if let Err(e) = std::thread::Builder::new()
            .name("termigator-sync-mkdir".to_owned())
            .spawn(move || {
                let done = run_blocking_on(&supervisor, attempt, &argv, env, 120);
                let _ = thread.queue(move |c: Pin<&mut qobject::FileSyncCore>| match done {
                    None => {}
                    Some(d) if d.rc != 0 => msg(
                        c,
                        "error",
                        &format!("Creating remote folders failed: {}", err_text(&d.err, d.rc)),
                    ),
                    Some(_) => c.enqueue_copies(&plan),
                });
            })
        {
            // Nothing was started — the runner runs inside the thread: the begun attempt
            // is resolved exactly like a refused runner spawn, and the dialog still gets
            // the error (P4-5).
            sup.spawn_failed(attempt);
            let text = format!("Could not start a thread: {e}");
            let _ = reply.queue(move |c: Pin<&mut qobject::FileSyncCore>| msg(c, "error", &text));
        }
    }

    /// The copies go to the panel's queue with the mtime kept (`-p`).
    fn enqueue_copies(mut self: Pin<&mut Self>, plan: &RunPlan) {
        let Some(conn) = self.conn.clone() else {
            return;
        };
        let (queue, label) = (self.queue.clone(), self.label.clone());
        let app = self.deps.handle("FileSyncCore").clone();
        for c in &plan.copies {
            if !c.upload
                && let Some(dir) = c.local.parent()
            {
                let _ = std::fs::create_dir_all(dir);
            }
            let result = queue_scp(
                ScpRequest {
                    queue: &queue,
                    host_label: &label,
                    conn: &conn,
                    upload: c.upload,
                    local: c.local.clone(),
                    remote: c.remote.clone(),
                    label: c.label.clone(),
                    recursive: false,
                    preserve: true,
                    moving: false,
                    purpose: "sync".to_owned(),
                    owner: "",
                },
                &app,
            );
            if let Err(QueueError::Status(t) | QueueError::Warn(t)) = result {
                msg(self.as_mut(), "error", &t);
                return;
            }
        }
        msg(
            self.as_mut(),
            "positive",
            &format!(
                "{} copy job(s) queued — see the transfer list.",
                plan.copies.len()
            ),
        );
        self.as_mut().rust_mut().plan.clear();
        self.queued();
    }

    fn forget_passwords(mut self: Pin<&mut Self>) {
        if let Some(conn) = &mut self.as_mut().rust_mut().conn {
            termigator_core::vault::forget_plain_password(conn);
        }
    }

    fn shutdown(mut self: Pin<&mut Self>) {
        // Cancellation order: the Supervisor hears about the cancel first, then the process
        // group is signalled. `exited()` comes later, from the worker, once it holds the
        // real outcome — a cancel alone is never reported as an exit.
        if let Some((cancel, attempt)) = self.as_mut().rust_mut().cancel.take() {
            self.deps.supervisor("FileSyncCore").cancelled(attempt);
            cancel.cancel();
        }
        // Stage 2.1d-a (T2/T3): parked starts never spawned — their attempts are
        // withdrawn, so the gate lets the queue go; a later `gate_released`
        // finds no parked start (its notify went with the owner entry).
        if let Some(parked) = self.as_mut().rust_mut().gated.take() {
            self.deps
                .supervisor("FileSyncCore")
                .withdrawn(parked.attempt());
        }
    }
}
