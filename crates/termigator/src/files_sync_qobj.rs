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
    Direction, RunPlan, SYNC_MARKER, SyncAction, SyncOp, compare_roots, parse_remote_tree,
    plan_sync, remote_tree_argv, review_selection, scan_sync,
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
    compared: Option<(SyncRoots, Vec<SyncAction>)>,
    revision: u64,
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

#[derive(PartialEq, Eq)]
struct SyncRoots {
    local: PathBuf,
    remote: Vec<u8>,
    direction: Direction,
}

struct Comparison {
    roots: SyncRoots,
    checked: Option<Vec<usize>>,
    revision: u64,
}

/// A FileSync start held back by the gate (Stage 2.1d-a, T2/T3): everything the
/// continuation needs once the gate lets the attempt through.
enum ParkedStart {
    /// The compare: after the spawn the worker parses the remote tree and plans.
    Compare {
        attempt: AttemptId,
        cmd: Command,
        comparison: Comparison,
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
        self.as_mut().invalidate();
        let j: J = crate::qml_json::value("bind", &binding.to_string()).unwrap_or(J::Null);
        let conn = j.get("conn").map(Value::from_json);
        let label = j.get("label").and_then(J::as_str).unwrap_or_default();
        let mut me = self.as_mut().rust_mut();
        me.conn = conn;
        me.label = label.to_owned();
        me.queue = queue.to_string();
    }

    fn invalidate(mut self: Pin<&mut Self>) {
        let mut me = self.as_mut().rust_mut();
        me.compared = None;
        me.revision = me.revision.wrapping_add(1);
    }

    fn compare(mut self: Pin<&mut Self>, local: &QString, remote: &QString, direction: &QString) {
        if *self.busy() {
            return;
        }
        self.as_mut().invalidate();
        let direction = Direction::parse(&direction.to_string()).unwrap_or(Direction::Upload);
        match sync_roots(local, remote, direction) {
            Ok(roots) => self.start_compare(roots, None),
            Err(e) => msg(self, "error", &e),
        }
    }

    fn start_compare(mut self: Pin<&mut Self>, roots: SyncRoots, checked: Option<Vec<usize>>) {
        let Some(conn) = self.conn.clone() else {
            return;
        };
        let launch = self.launch_section();
        let argv = match build(&conn, &launch, |o| remote_tree_argv(o, &roots.remote)) {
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
        self.as_mut().set_busy(true);
        msg(self.as_mut(), "info", "Comparing…");
        let comparison = Comparison {
            roots,
            checked,
            revision: self.revision,
        };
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
                self.spawn_compare(supervisor, attempt, cmd, comparison);
            }
            Begun::Wait { attempt } => {
                if self.as_mut().rust_mut().gated.is_some() {
                    // Not reachable through the dialog (the compare and the mkdir
                    // run one after another, and `busy` holds a second compare
                    // back): a second parked start would leak its attempt, so it
                    // is withdrawn instead.
                    supervisor.withdrawn(attempt);
                    self.failed_compare(
                        &comparison.roots.remote,
                        &SupervisedError::Shutdown.to_string(),
                    );
                    return;
                }
                self.as_mut().rust_mut().gated = Some(ParkedStart::Compare {
                    attempt,
                    cmd,
                    comparison,
                });
                msg(self.as_mut(), "info", "Waiting for the terminal's login…");
            }
            Begun::Failed => {
                self.failed_compare(
                    &comparison.roots.remote,
                    &SupervisedError::Shutdown.to_string(),
                );
            }
        }
    }

    /// The compare failed before any process ran (a refused `begin()`, a runner
    /// refusal or a `Refused` gate): exactly the message a failed supervised
    /// spawn always produced.
    fn failed_compare(mut self: Pin<&mut Self>, remote: &[u8], message: &str) {
        let shown_remote = display_name(remote);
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
        comparison: Comparison,
    ) {
        let running = match spawn_attempt(&supervisor, attempt, cmd) {
            Ok(running) => running,
            Err(e) => {
                self.failed_compare(&comparison.roots.remote, &e.to_string());
                return;
            }
        };
        self.as_mut().rust_mut().cancel = Some((running.cancel_handle(), attempt));
        let thread = self.qt_thread();
        let sup = Arc::clone(&supervisor);
        let revision = comparison.revision;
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
                let roots = &comparison.roots;
                let marker = [SYNC_MARKER.as_bytes(), b"\n"].concat();
                let result = if rc != 0 {
                    Err(format!(
                        "Listing {} failed: {}",
                        display_name(&roots.remote),
                        err_text(&stderr, rc)
                    ))
                } else if !stdout.windows(marker.len()).any(|line| line == marker) {
                    Err(format!(
                        "Listing {} failed: No file list was received.",
                        display_name(&roots.remote)
                    ))
                } else {
                    let (tree, rejected) = parse_remote_tree(&stdout);
                    let plan = plan_sync(&scan_sync(&roots.local), &tree, roots.direction);
                    Ok((plan, rejected))
                };
                let _ = thread.queue(move |c: Pin<&mut qobject::FileSyncCore>| {
                    c.comparison_finished(comparison, result);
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
            self.as_mut().rust_mut().cancel = None;
            self.as_mut().set_busy(false);
            if self.revision == revision {
                msg(self, "error", &text);
            }
        } else {
            // The receiver is the thread just started, blocked on this send.
            let _ = running_tx.send(running);
        }
    }

    fn comparison_finished(
        mut self: Pin<&mut Self>,
        comparison: Comparison,
        result: Result<(Vec<SyncAction>, Vec<Vec<u8>>), String>,
    ) {
        self.as_mut().rust_mut().cancel = None;
        self.as_mut().set_busy(false);
        if comparison.revision != self.revision {
            return;
        }
        let (plan, rejected) = match result {
            Ok(result) => result,
            Err(text) => {
                msg(self, "error", &text);
                return;
            }
        };
        let Comparison { roots, checked, .. } = comparison;
        let ticks = if let Some(checked) = checked {
            let Some((_, old)) = &self.compared else {
                return;
            };
            match review_selection(old, &checked, &plan) {
                Some(ticks) => Some(ticks),
                None => {
                    let todo = checked
                        .into_iter()
                        .map(|i| old[i].clone())
                        .collect::<Vec<_>>();
                    self.execute(&roots, &todo);
                    return;
                }
            }
        } else {
            None
        };
        let (mut rows, mut level, mut text) = plan_json(&plan, &rejected);
        if let Some(ticks) = ticks {
            if let Some(rows) = rows["rows"].as_array_mut() {
                for (row, checked) in rows.iter_mut().zip(ticks) {
                    row["checked"] = J::Bool(checked);
                }
            }
            level = "warning";
            text = "Files changed since the comparison. Review the new plan.".to_owned();
        }
        self.as_mut().rust_mut().compared = Some((roots, plan));
        self.as_mut().plan_ready(qs(&rows.to_string()));
        msg(self, level, &text);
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
                comparison,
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
                    self.failed_compare(
                        &comparison.roots.remote,
                        &SupervisedError::Shutdown.to_string(),
                    );
                    return;
                };
                self.spawn_compare(supervisor, attempt, cmd, comparison);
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
                    self.set_busy(false);
                    return;
                };
                self.spawn_mkdir(supervisor, attempt, argv, env, plan);
            }
        }
    }

    fn run(self: Pin<&mut Self>, checked_json: &QString, local: &QString, remote: &QString) {
        if *self.busy() {
            return;
        }
        let Some((compared, plan)) = &self.compared else {
            return;
        };
        let roots = match sync_roots(local, remote, compared.direction) {
            Ok(roots) if &roots == compared => roots,
            Ok(_) => {
                msg(self, "error", "Compare these folders before synchronizing.");
                return;
            }
            Err(e) => {
                msg(self, "error", &e);
                return;
            }
        };
        let checked: Vec<usize> = int_list("run", checked_json)
            .into_iter()
            .filter(|&i| {
                plan.get(i)
                    .is_some_and(|action| action.op != SyncOp::Conflict)
            })
            .collect();
        if !checked.is_empty() {
            self.start_compare(roots, Some(checked));
        }
    }

    fn execute(mut self: Pin<&mut Self>, roots: &SyncRoots, todo: &[SyncAction]) {
        let Some(conn) = self.conn.clone() else {
            return;
        };
        // Defence in depth: every local path must stay inside the chosen folder.
        let plan = match RunPlan::prepare(&roots.local, &roots.remote, todo) {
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
        self.as_mut().set_busy(true);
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
                    supervisor.withdrawn(attempt);
                    self.set_busy(false);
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
                self.set_busy(false);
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
        let revision = self.revision;
        if let Err(e) = std::thread::Builder::new()
            .name("termigator-sync-mkdir".to_owned())
            .spawn(move || {
                let done = run_blocking_on(&supervisor, attempt, &argv, env, 120);
                let _ = thread.queue(move |mut c: Pin<&mut qobject::FileSyncCore>| {
                    c.as_mut().set_busy(false);
                    if c.revision != revision {
                        return;
                    }
                    match done {
                        None => {}
                        Some(d) if d.rc != 0 => msg(
                            c,
                            "error",
                            &format!("Creating remote folders failed: {}", err_text(&d.err, d.rc)),
                        ),
                        Some(_) => c.enqueue_copies(&plan),
                    }
                });
            })
        {
            // Nothing was started — the runner runs inside the thread: the begun attempt
            // is resolved exactly like a refused runner spawn, and the dialog still gets
            // the error (P4-5).
            sup.spawn_failed(attempt);
            let text = format!("Could not start a thread: {e}");
            let _ = reply.queue(move |mut c: Pin<&mut qobject::FileSyncCore>| {
                c.as_mut().set_busy(false);
                msg(c, "error", &text);
            });
        }
    }

    /// The copies go to the panel's queue with the mtime kept (`-p`).
    fn enqueue_copies(mut self: Pin<&mut Self>, plan: &RunPlan) {
        let Some(conn) = self.conn.clone() else {
            return;
        };
        let (queue, label) = (self.queue.clone(), self.label.clone());
        let app = self.deps.handle("FileSyncCore").clone();
        // shortcut: the destination can change while a copy waits in the queue; recheck at job start
        // when the queue can pause for a changed destination.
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
        self.as_mut().invalidate();
        self.queued();
    }

    fn forget_passwords(mut self: Pin<&mut Self>) {
        if let Some(conn) = &mut self.as_mut().rust_mut().conn {
            termigator_core::vault::forget_plain_password(conn);
        }
    }

    fn shutdown(mut self: Pin<&mut Self>) {
        self.as_mut().invalidate();
        self.as_mut().set_busy(false);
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

fn sync_roots(
    local: &QString,
    remote: &QString,
    direction: Direction,
) -> Result<SyncRoots, String> {
    let home = termigator_core::platform::home_text();
    let (local, remote) = compare_roots(&stripped(local), &stripped(remote), home.as_deref())?;
    Ok(SyncRoots {
        local,
        remote,
        direction,
    })
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) fn check_sync_refusal() {
    use std::sync::Mutex;
    use termigator_core::proc::supervisor::{SshClass, SupEvent};

    crate::qobject_tests::with_core(
        "FileSyncCore",
        |mut core: Pin<&mut qobject::FileSyncCore>, app| {
            let sup = app.borrow().supervisor.clone();
            let events = sup.take_receiver().expect("supervisor events");
            let attempt = sup
                .begin(SshClass::ControlPersist)
                .expect("comparison attempt");
            let messages = Arc::new(Mutex::new(Vec::new()));
            let _message = core.as_mut().on_message({
                let messages = Arc::clone(&messages);
                move |_, level, text| {
                    messages
                        .lock()
                        .expect("messages")
                        .push((level.to_string(), text.to_string()))
                }
            });

            core.as_mut().set_busy(true);
            core.as_mut().rust_mut().gated = Some(ParkedStart::Compare {
                attempt,
                cmd: Command::new(["/bin/false"]),
                comparison: Comparison {
                    roots: SyncRoots {
                        local: PathBuf::from(env!("CARGO_MANIFEST_DIR")),
                        remote: b"/checked".to_vec(),
                        direction: Direction::Upload,
                    },
                    checked: None,
                    revision: 0,
                },
            });
            core.as_mut().gate_released(Released::Refused);
            assert!(!*core.busy());
            assert_eq!(
                *messages.lock().expect("messages"),
                [(
                    "error".to_owned(),
                    "Listing /checked failed: Shutting down — the command was not started."
                        .to_owned()
                )]
            );
            assert!(
                matches!(events.try_recv(), Ok(SupEvent::AttemptWithdrawn { attempt: id, .. }) if id == attempt)
            );
            assert!(
                events.try_recv().is_err(),
                "a refused comparison must not spawn"
            );

            let mkdir = sup.begin(SshClass::ControlPersist).expect("mkdir attempt");
            core.as_mut().rust_mut().gated = Some(ParkedStart::Mkdir {
                attempt: mkdir,
                argv: vec![OsString::from("/bin/false")],
                env: BTreeMap::new(),
                plan: RunPlan {
                    local_dirs: Vec::new(),
                    remote_dirs: vec![b"/checked/sub".to_vec()],
                    copies: Vec::new(),
                },
            });
            core.as_mut().gate_released(Released::Refused);
            assert!(
                matches!(events.try_recv(), Ok(SupEvent::AttemptWithdrawn { attempt, .. }) if attempt == mkdir)
            );
            assert!(events.try_recv().is_err(), "a refused mkdir must not spawn");
            assert_eq!(
                messages.lock().expect("messages").len(),
                1,
                "closing does not show a mkdir error"
            );

            sup.shutdown();
            core.as_mut().bind(
                &qs(r#"{"conn":{"host":"test.invalid","user":"u"}}"#),
                &qs("none"),
            );
            core.as_mut().compare(
                &qs(env!("CARGO_MANIFEST_DIR")),
                &qs("/closed"),
                &qs("upload"),
            );
            assert!(!*core.busy());
            let messages = messages.lock().expect("messages");
            assert_eq!(
                messages
                    .last()
                    .map(|(level, text)| (level.as_str(), text.as_str())),
                Some((
                    "error",
                    "Listing /closed failed: Shutting down — the command was not started."
                ))
            );
        },
    );
}
