//! Files as another user (experimental, [`termigator_core::remote::as_user`]): starting the
//! shell, the password question, and the panel's commands going through it.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::pin::Pin;
use std::sync::Arc;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use serde_json::{Value as J, json};
use termigator_core::proc::supervisor::{AttemptId, Supervised, Supervisor};
use termigator_core::proto::ssh_master::with_control_master_no;
use termigator_core::remote::as_user::{self, Shell, Step};
use termigator_core::remote::listing::Argv;

use crate::app::gates::Released;
use crate::gate_start::{Begun, begin_gated, settle};

use super::helpers::{build, classify_ssh, command_env, qs};
use super::qobject;

/// The application is closing: no new shell starts (U3).
const CLOSING_TEXT: &str = "The application is closing.";

/// A shell start held back by the gate (Stage 2.1g, U3): the attempt waits for
/// the terminal's login; `as_user_released` spawns it when the gate lets it
/// through. `env` carries the secrets (e.g. `SSHPASS`) — it is wiped whenever
/// the parked start is abandoned (U4).
pub(super) struct AsUserParked {
    round: u64,
    attempt: AttemptId,
    argv: Vec<OsString>,
    env: BTreeMap<OsString, OsString>,
}

/// Whether a parked start's `round` no longer matches the shell's generation (U4):
/// a gen bump — a cancel, a retarget, a new start — abandons it.
pub(super) fn stale_parked(parked_round: u64, round: u64) -> bool {
    parked_round != round
}

/// Ends `shell` in the background; the app's exit waits for it (`as_user::stop_all`).
fn stop_shell(shell: Arc<Shell>) {
    as_user::stop_in_background(shell);
}

impl qobject::FilesCore {
    /// Releases the panel's hold on its as-user shell, if it has one.
    fn release_as_user_hold(mut self: Pin<&mut Self>) {
        if let Some(shell) = self.as_mut().rust_mut().as_user_held.take() {
            as_user::release(&shell);
        }
    }

    /// Stores a hold just taken with `as_user::acquire`, then releases the previous one:
    /// moving to the same shell never drops its count to zero.
    fn hold_as_user_shell(mut self: Pin<&mut Self>, shell: Arc<Shell>) {
        let old = self.as_mut().rust_mut().as_user_held.replace(shell);
        if let Some(old) = old {
            as_user::release(&old);
        }
    }

    /// `asUser` for the panel's connection: "" without a switch command (or on Windows), else
    /// `{"state", "command", …}` with `state` off / starting / password / ready / failed.
    pub(super) fn as_user_show(mut self: Pin<&mut Self>, state: &str, extra: J) {
        let Some(conn) = self.service.conn() else {
            self.as_mut().set_as_user(QString::default());
            return;
        };
        let Some(command) = as_user::switch_command(conn).filter(|_| !self.service.is_windows())
        else {
            self.as_mut().set_as_user(QString::default());
            return;
        };
        let mut j = json!({"state": state, "command": command});
        if let (Some(m), J::Object(e)) = (j.as_object_mut(), extra) {
            m.extend(e);
        }
        self.as_mut().set_as_user(qs(&j.to_string()));
    }

    /// After the target changed: a shell already running for this connection is used at once.
    pub(super) fn as_user_retarget(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().as_user_gen += 1;
        // U4: a start parked at the gate is abandoned when the round moves on.
        self.as_mut().abandon_gated_user_shell();
        if let Some(s) = self.as_mut().rust_mut().as_user_pending.take() {
            stop_shell(s);
        }
        // Acquire before releasing the old hold: a retarget to the same shell never
        // drops its count to zero.
        match self.service.conn().and_then(as_user::acquire) {
            Some(s) => {
                let user = s.user();
                self.as_mut().hold_as_user_shell(s);
                self.as_mut().as_user_show("ready", json!({"user": user}));
            }
            None => {
                self.as_mut().release_as_user_hold();
                self.as_mut().as_user_show("off", json!({}));
            }
        }
    }

    /// Withdraws a start parked at the gate, if there is one (U4): the attempt
    /// never spawned, so `withdrawn` resolves it — and the env (which carries
    /// the secrets, e.g. `SSHPASS`) is wiped.
    pub(super) fn abandon_gated_user_shell(mut self: Pin<&mut Self>) {
        if let Some(parked) = self.as_mut().rust_mut().as_user_gated.take() {
            self.deps.supervisor("FilesCore").withdrawn(parked.attempt);
            let mut env = parked.env;
            termigator_core::vault::wipe_env(&mut env);
        }
    }

    /// The shell the panel's commands go through, when it is on. A shell that died turns the
    /// mode off (the frame says so) and the command runs as the login user.
    pub(super) fn as_user_shell(mut self: Pin<&mut Self>) -> Option<Arc<Shell>> {
        let ready = self.as_user.to_string().contains("\"state\":\"ready\"");
        if !ready {
            return None;
        }
        let shell = self.service.conn().and_then(as_user::active);
        if shell.is_none() {
            self.as_mut().release_as_user_hold();
            self.as_mut().as_user_show(
                "failed",
                json!({"error": "The shell as the other user has ended."}),
            );
        }
        shell
    }

    /// Runs the remote command of `argv` (its last element) in `shell` on a worker thread and
    /// hands the result to `done` on the Qt thread.
    pub(super) fn as_user_exec(
        &self,
        shell: Arc<Shell>,
        argv: &Argv,
        done: impl FnOnce(Pin<&mut qobject::FilesCore>, i32, Vec<u8>, Vec<u8>) + Send + 'static,
    ) {
        let script = argv.last().cloned().unwrap_or_default();
        let thread = self.qt_thread();
        // `done` is shared: the worker takes it, or — when the thread cannot start (U6) —
        // the error path does, so the caller always hears back exactly once.
        let done = Arc::new(std::sync::Mutex::new(Some(done)));
        let take = |d: &std::sync::Mutex<Option<_>>| {
            d.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
        };
        let spawned = std::thread::Builder::new()
            .name("termigator-as-user-exec".to_owned())
            .spawn({
                let (done, thread) = (Arc::clone(&done), thread.clone());
                move || {
                    let (rc, out, err) = match shell.exec(&script, None, &|| false, &mut |_| {}) {
                        Ok(r) => (r.rc, r.stdout, r.stderr),
                        Err(e) => (1, Vec::new(), e.into_bytes()),
                    };
                    if let Some(done) = take(&done) {
                        let _ = thread
                            .queue(move |c: Pin<&mut qobject::FilesCore>| done(c, rc, out, err));
                    }
                }
            });
        if let Err(e) = spawned
            && let Some(done) = take(&done)
        {
            let err = format!("Could not start a thread: {e}").into_bytes();
            let _ =
                thread.queue(move |c: Pin<&mut qobject::FilesCore>| done(c, 1, Vec::new(), err));
        }
    }

    pub(super) fn start_as_user(mut self: Pin<&mut Self>) {
        let Some(conn) = self.service.conn().cloned() else {
            return;
        };
        if let Err(text) =
            termigator_core::remote::containers::host_only(&conn, "Files as another user")
        {
            self.say(&text);
            return;
        }
        let Some(command) = as_user::switch_command(&conn) else {
            return;
        };
        if let Some(s) = as_user::acquire(&conn) {
            let user = s.user();
            self.as_mut().hold_as_user_shell(s);
            self.as_mut().as_user_show("ready", json!({"user": user}));
            self.navigate_bytes(Vec::new());
            return;
        };
        // Leaving ready/starting: no hold while the new shell starts.
        self.as_mut().release_as_user_hold();
        let round = self.as_user_gen + 1;
        // U4: a new start abandons the previous one parked at the gate.
        self.as_mut().abandon_gated_user_shell();
        self.as_mut().rust_mut().as_user_gen = round;
        self.as_mut().as_user_show("starting", json!({}));
        // The launch section as an owned snapshot: the borrow ends before the shell is spawned (a `Shell` must never carry one into its thread).
        let launch = self.launch_section();
        let label = self.host_label();
        // U3: the argv and the env first (as always), then the attempt is begun and the
        // gate decides — a start may wait for the terminal's login.
        let env = match self.with_state(|app| command_env(&app.cfg, &conn, &label)) {
            Ok(env) => env,
            Err(text) => {
                self.as_user_show("failed", json!({"error": text}));
                return;
            }
        };
        let argv = match build(&conn, &launch, |o| o.as_user_argv(command.as_bytes())) {
            Ok(argv) => argv
                .into_iter()
                .map(termigator_core::platform::os_string_from_vec)
                .collect::<Vec<_>>(),
            Err(e) => {
                let text = if e.is_empty() {
                    "Could not build the ssh command.".to_owned()
                } else {
                    e
                };
                self.as_user_show("failed", json!({"error": text}));
                return;
            }
        };
        // Untracked would be worse than refused: the shell lives for minutes.
        let supervisor = self.deps.supervisor("FilesCore").clone();
        let thread = self.qt_thread();
        let deliver = move |released: Released| {
            thread
                .queue(move |c: Pin<&mut qobject::FilesCore>| c.as_user_released(round, released))
                .is_ok()
        };
        let app = self.deps.handle("FilesCore").clone();
        match begin_gated(
            &app,
            &supervisor,
            classify_ssh(&argv).0,
            &argv,
            &env,
            deliver,
        ) {
            Begun::Run {
                attempt,
                argv: run_argv,
            } => {
                // `Ungated` is the one answer whose argv differs (G4's rewrite).
                let ungated = run_argv != argv;
                self.as_user_spawn(round, supervisor, attempt, argv, env, ungated);
            }
            Begun::Wait { attempt } => {
                // U3: the frame stays `starting` (as while the shell starts); the
                // notify continues the start.
                self.as_mut().rust_mut().as_user_gated = Some(AsUserParked {
                    round,
                    attempt,
                    argv,
                    env,
                });
            }
            Begun::Failed => {
                // U4: the start is abandoned — the env (the secrets) is wiped.
                let mut env = env;
                termigator_core::vault::wipe_env(&mut env);
                self.as_user_show("failed", json!({"error": CLOSING_TEXT}));
            }
        }
    }

    /// Spawns the shell on the attempt the gate let through and settles it on a worker
    /// thread (U3) — the common tail of `start_as_user`'s `Run` and `as_user_released`.
    /// `ungated` rewrites the argv to `ControlMaster=no` (G4). `env` is consumed:
    /// `Shell::spawn` wipes it, so the secrets never survive the start.
    fn as_user_spawn(
        self: Pin<&mut Self>,
        round: u64,
        supervisor: Arc<Supervisor>,
        attempt: AttemptId,
        argv: Vec<OsString>,
        env: BTreeMap<OsString, OsString>,
        ungated: bool,
    ) {
        let argv = if ungated {
            with_control_master_no(&argv)
        } else {
            argv
        };
        // The observed process follows the command actually run (the ungated argv
        // is a foreground ssh, not a ControlPersist client).
        let observed = classify_ssh(&argv).1;
        let sup = Supervised {
            supervisor,
            attempt,
            observed,
        };
        let shell = match Shell::spawn(&argv, env, Some(sup)) {
            Ok(s) => Arc::new(s),
            Err(e) => {
                // The start failed before any process ran (`spawn_failed` was
                // reported by `Shell::spawn`).
                self.as_user_show("failed", json!({"error": e}));
                return;
            }
        };
        let thread = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("termigator-as-user-settle".to_owned())
            .spawn({
                let thread = thread.clone();
                let shell = Arc::clone(&shell);
                move || {
                    let step = shell.settle();
                    let _ = thread.queue(move |c: Pin<&mut qobject::FilesCore>| {
                        c.as_user_step(round, shell, step)
                    });
                }
            });
        if let Err(e) = spawned {
            // U6: nobody will settle the shell — the ordinary step path ends it.
            self.as_user_step(
                round,
                shell,
                Step::Failed(format!("Could not start a thread: {e}")),
            );
        }
    }

    pub(super) fn answer_as_user(mut self: Pin<&mut Self>, password: &QString) {
        let Some(shell) = self.as_user_pending.clone() else {
            return;
        };
        let round = self.as_user_gen;
        let mut typed = password.to_string();
        let secret = termigator_core::vault::Secret::new(std::mem::take(&mut typed).into_bytes());
        self.as_mut().as_user_show("starting", json!({}));
        let thread = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("termigator-as-user-answer".to_owned())
            .spawn({
                let thread = thread.clone();
                let shell = Arc::clone(&shell);
                move || {
                    let step = shell.answer(&secret);
                    drop(secret);
                    let _ = thread.queue(move |c: Pin<&mut qobject::FilesCore>| {
                        c.as_user_step(round, shell, step)
                    });
                }
            });
        if let Err(e) = spawned {
            // U6: nobody will read the answer — the ordinary step path ends the shell.
            self.as_user_step(
                round,
                shell,
                Step::Failed(format!("Could not start a thread: {e}")),
            );
        }
    }

    fn as_user_step(mut self: Pin<&mut Self>, round: u64, shell: Arc<Shell>, step: Step) {
        if round != self.as_user_gen {
            stop_shell(shell); // cancelled, or another tab by now
            return;
        }
        match step {
            Step::Password(prompt) => {
                self.as_mut().rust_mut().as_user_pending = Some(shell);
                self.as_user_show("password", json!({"prompt": prompt}));
            }
            Step::Ready(user) => {
                self.as_mut().rust_mut().as_user_pending = None;
                if let Some(conn) = self.service.conn().cloned() {
                    as_user::register(&conn, shell);
                    match as_user::acquire(&conn) {
                        Some(s) => self.as_mut().hold_as_user_shell(s),
                        None => self.as_mut().release_as_user_hold(),
                    }
                }
                self.as_mut().as_user_show("ready", json!({"user": user}));
                self.navigate_bytes(Vec::new()); // the new user's home
            }
            Step::Failed(error) => {
                self.as_mut().rust_mut().as_user_pending = None;
                self.as_mut().release_as_user_hold();
                stop_shell(shell);
                self.as_user_show("failed", json!({"error": error}));
            }
        }
    }

    /// The gate let the parked shell through (U3): spawn it and settle as always.
    /// Without a parked entry — the start was cancelled or replaced and its attempt
    /// withdrawn — this is a no-op.
    fn as_user_released(mut self: Pin<&mut Self>, round: u64, released: Released) {
        let Some(parked) = self.as_mut().rust_mut().as_user_gated.take() else {
            return;
        };
        let supervisor = self.deps.supervisor("FilesCore").clone();
        if stale_parked(parked.round, round) {
            // Unreachable through the flow (a gen bump withdraws and clears the
            // parked start): still leave nothing behind — withdraw and wipe.
            supervisor.withdrawn(parked.attempt);
            let mut env = parked.env;
            termigator_core::vault::wipe_env(&mut env);
            return;
        }
        // A release never says `Wait` (audit C-1): the parked start is spawned
        // exactly once. `Ungated` keeps the rewrite for `as_user_spawn` (G4).
        let ungated = released == Released::Ungated;
        let Some(argv) = settle(
            released,
            parked.argv,
            |argv| argv,
            &supervisor,
            parked.attempt,
        ) else {
            let mut env = parked.env;
            termigator_core::vault::wipe_env(&mut env);
            self.as_user_show("failed", json!({"error": CLOSING_TEXT}));
            return;
        };
        self.as_user_spawn(
            parked.round,
            supervisor,
            parked.attempt,
            argv,
            parked.env,
            ungated,
        );
    }

    /// Cancels a start or ends the shell; Files goes back to the login user's home.
    pub(super) fn stop_as_user(mut self: Pin<&mut Self>) {
        let was_ready = self.as_user.to_string().contains("\"state\":\"ready\"");
        self.as_mut().rust_mut().as_user_gen += 1;
        // U4: the round moved on — a parked start is withdrawn, its env wiped.
        self.as_mut().abandon_gated_user_shell();
        if let Some(s) = self.as_mut().rust_mut().as_user_pending.take() {
            stop_shell(s);
        }
        self.as_mut().release_as_user_hold();
        if let Some(conn) = self.service.conn().cloned() {
            as_user::stop(&conn);
        }
        self.as_mut().as_user_show("off", json!({}));
        if was_ready {
            self.navigate_bytes(Vec::new());
        }
    }
}
