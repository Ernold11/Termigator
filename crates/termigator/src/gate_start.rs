//! Starting a Files or terminal command through the ControlMaster gate
//! (Stage 2.2c/2.2d, decisions C1/C2): the one place that turns a prepared
//! command line into a [`GateStart`] verdict.
//!
//! Runs on the GUI thread. The flow for an app-managed `ControlPersist` argv
//! (C2 — anything else is not gated at all):
//!
//! 1. the cache answers with the expanded ControlPath of `query_argv(argv,
//!    Config)` (C1); on a cache miss `ssh -G` (`control_path`, 3–4 ms measured)
//!    runs **outside** the state borrow and ssh's answer — also "no
//!    ControlPath" — is remembered for the application's lifetime. A query with
//!    no answer at all (timeout, spawn failure, exit ≠ 0) is remembered for 60 s
//!    (D-3), so a target with a slow `Match exec` does not block the GUI thread
//!    at every start; then it is asked again (a fixed config needs no restart).
//! 2. no key (no multiplexing identity, or `controlpath none`): start as
//!    today, no gate;
//! 3. a key: the gate decides. `Establish`/`Client` start the argv as built;
//!    `Ungated` starts it with `ControlMaster=auto` rewritten to `no` (G4 — it
//!    reuses a master if there is one, never claims the socket); `Wait` means
//!    "not yet" (the caller parks the start — a Files command or a terminal
//!    tab — and the answer comes back through its notify); `Refused` means the
//!    application is closing.
//!
//! Invariants: `ssh -G` never runs under the state borrow; the notify of
//! a waiting attempt is fired by the registry's caller after the borrow is
//! released (F2), never here.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use termigator_core::proc::supervisor::{AttemptId, SshClass, Supervisor};
use termigator_core::proto::ssh;
use termigator_core::proto::ssh_master::{self, ControlQuery};

use crate::app::cm_gate::{Decision, GateKey};
use crate::app::gates::{Notify, ProbeCmd, Released};
use crate::files_qobj::classify_ssh;
use crate::shell_qobj::{AppStateHandle, borrow_handle};

/// How long one `ssh -G` key query may take (C1). Measured 3–4 ms; the budget
/// only bounds a pathological `~/.ssh/config` (`Match exec`), and the first
/// start may then wait up to this long — asynchronous lookup is 2.2d.
const CONTROL_PATH_TIMEOUT: Duration = Duration::from_secs(1);

/// What the caller should do with its prepared command right now.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum GateStart {
    /// Start now, with this argv (as built, or with `ControlMaster=no` after an
    /// [`crate::app::cm_gate::Decision::Ungated`] answer).
    Run(Vec<OsString>),
    /// Do not start yet: the gate holds the attempt; the caller parks its
    /// start and continues when the notify fires.
    Wait,
    /// Do not start at all: the application is shutting down.
    Refused,
}

/// What was begun for a gated start (Stage E4): the attempt and the argv for
/// `Run`, the attempt alone for `Wait`, or nothing when the Supervisor refuses
/// (`Failed`) — in which case no process may start and no attempt is open.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Begun {
    /// Start now on `attempt` with `argv` (as built, or the ungated rewrite).
    Run {
        attempt: AttemptId,
        argv: Vec<OsString>,
    },
    /// Do not start yet: `attempt` is held by the gate and the caller parks.
    Wait { attempt: AttemptId },
    /// Nothing was begun (the Supervisor is shutting down) or the gate refused
    /// (`Refused`, already withdrawn): the caller takes its failure path.
    Failed,
}

/// Classifies `argv` and begins the Supervisor attempt for it: `None` when the
/// Supervisor is shutting down — nothing is tracked and nothing may start
/// (Stage 2.2c: the caller holds the Armed attempt while the gate decides).
pub(crate) fn begin_attempt(supervisor: &Supervisor, argv: &[OsString]) -> Option<AttemptId> {
    let (class, _) = classify_ssh(argv);
    supervisor.begin(class)
}

/// The one gated start pipeline (Stage E4): begin the attempt, then let the
/// gate decide ([`gated_start`]). `Failed` covers both the refused `begin()`
/// and the gate's `Refused` (which [`gated_start`] already withdrew) — either
/// way nothing may start and no attempt stays open.
pub(crate) fn begin_gated(
    app: &AppStateHandle,
    supervisor: &Arc<Supervisor>,
    argv: &[OsString],
    env: &BTreeMap<OsString, OsString>,
    deliver: impl FnOnce(Released) -> bool + 'static,
) -> Begun {
    let Some(attempt) = begin_attempt(supervisor, argv) else {
        return Begun::Failed;
    };
    match gated_start(app, supervisor, attempt, argv, env, deliver) {
        GateStart::Run(argv) => Begun::Run { attempt, argv },
        GateStart::Wait => Begun::Wait { attempt },
        // `gated_start` withdrew the attempt on `Refused`.
        GateStart::Refused => Begun::Failed,
    }
}

/// One gated start (audit H-3): the notify queues the decision into the caller's
/// QObject through `deliver`, and withdraws the attempt when `deliver` fails
/// (the object is gone, C5); a `Refused` answer withdraws the attempt here. The
/// caller handles `Run` / `Released::Ungated` / `Refused` as before, minus the
/// withdraw — and never a `Wait`: a release ends the wait (audit C-1).
pub(crate) fn gated_start(
    app: &AppStateHandle,
    supervisor: &Arc<Supervisor>,
    attempt: AttemptId,
    argv: &[OsString],
    env: &BTreeMap<OsString, OsString>,
    deliver: impl FnOnce(Released) -> bool + 'static,
) -> GateStart {
    // The notify is how a parked start continues (D4): it runs after the gate's
    // borrow is released (F2), so it only delivers the release; when the object
    // is gone the attempt is withdrawn instead — a decision for a dead object
    // must not hold the gate's queue (C5). The one place a gate answer becomes
    // a [`Released`]: the caller's callback never sees `Wait` (C-1).
    let notify: Notify = {
        let supervisor = Arc::clone(supervisor);
        Box::new(move |decision: Decision| {
            if !deliver(Released::from(decision)) {
                supervisor.withdrawn(attempt);
            }
        })
    };
    let start = acquire(app, argv, env, attempt, notify);
    // `Refused` means the application is closing: the attempt never spawns, so
    // it is withdrawn here — every attempt ends exactly once.
    if matches!(start, GateStart::Refused) {
        supervisor.withdrawn(attempt);
    }
    start
}

/// Applies a gate release to a parked start (Stage E4): `Run` starts the
/// command as it was built, `Ungated` starts the `ungate`-rewritten one, and
/// `Refused` withdraws the attempt (still Armed — a parked start never spawned)
/// and returns `None`, so the caller takes its failure path without starting.
/// The `ungate` closure is the adapter's rewrite (`ControlMaster=no`, or the
/// terminal's `BashLc` line); the return value is the caller's own parked type.
pub(crate) fn settle<C>(
    released: Released,
    cmd: C,
    ungate: impl FnOnce(C) -> C,
    supervisor: &Supervisor,
    attempt: AttemptId,
) -> Option<C> {
    match released {
        Released::Run => Some(cmd),
        Released::Ungated => Some(ungate(cmd)),
        Released::Refused => {
            supervisor.withdrawn(attempt);
            None
        }
    }
}

/// The injected Supervisor of a QObject (Stage E4), by the same rule as
/// [`crate::shell_qobj::injected_app`]: fails loudly when `initialize()` did
/// not inject the handed-over state.
pub(crate) fn injected_supervisor<'a>(
    supervisor: &'a Option<Arc<Supervisor>>,
    owner: &str,
) -> &'a Arc<Supervisor> {
    supervisor.as_ref().unwrap_or_else(|| {
        panic!(
            "{owner} has no Supervisor: initialize() must inject the handed-over state's \
             supervisor"
        )
    })
}

/// The shared body: classify, resolve the key (cache first), then the gate.
fn acquire(
    app: &AppStateHandle,
    argv: &[OsString],
    env: &BTreeMap<OsString, OsString>,
    attempt: AttemptId,
    notify: Notify,
) -> GateStart {
    // C2: only an argv with an active, app-managed ControlPersist goes through
    // the gate; everything else starts exactly as it is.
    if classify_ssh(argv).0 != SshClass::ControlPersist {
        return GateStart::Run(argv.to_vec());
    }
    let Some(query) = ssh_master::query_argv(argv, ControlQuery::Config) else {
        return GateStart::Run(argv.to_vec());
    };
    // The key query and the gate's probes never authenticate: they run, and the gate
    // remembers them for the application's lifetime, without the password (audit H-1).
    let env = probe_env(env);
    // C1: the key query never runs under the state borrow (D-3: `now` injects the
    // clock for the no-answer window).
    let key = gate_key(
        app,
        &query,
        argv,
        &env,
        Instant::now(),
        ssh_master::control_path,
    );
    let Some(key) = key else {
        // No multiplexing identity: there is no master to race for.
        return GateStart::Run(argv.to_vec());
    };
    let probe = ProbeCmd {
        argv: argv.to_vec(),
        env,
    };
    let decision = {
        let mut borrowed = borrow_handle(app);
        let now = borrowed.gates.now_ms();
        borrowed.gates.acquire(key, probe, attempt, now, notify)
    };
    match decision {
        Decision::Establish | Decision::Client => GateStart::Run(argv.to_vec()),
        Decision::Ungated => GateStart::Run(ssh_master::with_control_master_no(argv)),
        Decision::Wait => GateStart::Wait,
        Decision::Refused => GateStart::Refused,
    }
}

/// The gate key of one `query_argv(argv, Config)` query (C1): the remembered
/// answer, or the one `ssh -G` gives now. A query with no answer (timeout,
/// spawn failure, exit ≠ 0) is remembered for
/// [`crate::app::gates::NO_ANSWER_TTL`] only (D-3): the starts in between go
/// ungated exactly as a `None` answer does, but a target with a slow
/// `Match exec` does not block the GUI thread for the whole timeout at every
/// start. The query runs outside the state borrow; `now` is injected so the
/// no-answer window is testable without a clock.
fn gate_key(
    app: &AppStateHandle,
    query: &[OsString],
    argv: &[OsString],
    env: &BTreeMap<OsString, OsString>,
    now: Instant,
    query_control_path: impl FnOnce(
        &[OsString],
        &BTreeMap<OsString, OsString>,
        Duration,
    ) -> Option<Option<PathBuf>>,
) -> Option<GateKey> {
    if let Some(cached) = borrow_handle(app).gates.cached_key(query, now) {
        return cached;
    }
    match query_control_path(argv, env, CONTROL_PATH_TIMEOUT) {
        Some(path) => {
            let key = path.map(GateKey::new);
            borrow_handle(app)
                .gates
                .remember_key(query.to_vec(), key.clone());
            key
        }
        // No answer (timeout, spawn failure): not a "no gate", so the next start
        // inside `NO_ANSWER_TTL` does not ask again; this one starts as before the
        // gate existed (audit M-1).
        None => {
            borrow_handle(app)
                .gates
                .remember_no_answer(query.to_vec(), now);
            None
        }
    }
}

/// `env` without the secrets a start may carry ([`ssh::SECRET_ENV`]: `SSHPASS`
/// for sshpass, the askpass token): what `ssh -G` and `ssh -O check` run with.
fn probe_env(env: &BTreeMap<OsString, OsString>) -> BTreeMap<OsString, OsString> {
    env.iter()
        .filter(|(k, _)| {
            !ssh::SECRET_ENV
                .iter()
                .any(|secret| k.as_os_str() == OsStr::new(secret))
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::Arc;

    use termigator_core::config::doc;
    use termigator_core::config::save::merge_defaults;
    use termigator_core::proc::supervisor::Supervisor;

    use super::*;
    use crate::app::cm_gate::Budgets;
    use crate::app::gates::GateRegistry;
    use crate::shell_qobj::AppState;

    fn os_argv(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    /// A minimal `AppState` for the test thread: the gate start only touches
    /// `gates`, the config is irrelevant.
    fn state() -> AppState {
        AppState {
            paths: crate::shell_qobj::app_paths(),
            cfg: merge_defaults(&doc::load("").expect("empty yaml")),
            last_konsole_pid: None,
            supervisor: Arc::new(Supervisor::new()),
            gates: GateRegistry::new(Budgets::default()),
            plain_shell_lines: Vec::new(),
            transfer_queues: std::collections::HashMap::new(),
        }
    }

    fn run_of(start: GateStart, what: &str) -> Vec<OsString> {
        let GateStart::Run(run) = start else {
            panic!("{what} must run, got {start:?}");
        };
        run
    }

    /// The gate keeps its probe command for the application's lifetime, so the
    /// secrets of a start never reach it (audit H-1); everything else stays.
    #[test]
    fn probe_env_drops_the_secrets() {
        let env = BTreeMap::from([
            (OsString::from("SSHPASS"), OsString::from("hunter2")),
            (
                OsString::from(termigator_core::proto::askpass::TOKEN_ENV),
                OsString::from("tok"),
            ),
            (
                OsString::from("SSH_AUTH_SOCK"),
                OsString::from("/run/agent"),
            ),
            (OsString::from("PATH"), OsString::from("/usr/bin")),
        ]);
        let kept: Vec<_> = probe_env(&env).into_keys().collect();
        assert_eq!(
            kept,
            [OsString::from("PATH"), OsString::from("SSH_AUTH_SOCK")]
        );
    }

    /// `probe_env` drops exactly the variables core lists as secrets (C-2):
    /// a name added to [`ssh::SECRET_ENV`] needs no change here.
    #[test]
    fn probe_env_drops_every_secret_env_name() {
        let env: BTreeMap<OsString, OsString> = ssh::SECRET_ENV
            .iter()
            .map(|name| (OsString::from(name), OsString::from("secret")))
            .chain([(OsString::from("PATH"), OsString::from("/usr/bin"))])
            .collect();
        assert_eq!(
            probe_env(&env).into_keys().collect::<Vec<_>>(),
            [OsString::from("PATH")]
        );
    }

    /// A fake `ssh -G` (D-3): counts its calls and answers as told.
    /// `None` = no answer, `Some(None)` = no ControlPath, `Some(Some(path))` =
    /// the expanded path.
    fn counting_query<'a>(
        calls: &'a Cell<usize>,
        answer: Option<Option<&'a str>>,
    ) -> impl FnOnce(&[OsString], &BTreeMap<OsString, OsString>, Duration) -> Option<Option<PathBuf>> + 'a
    {
        move |_, _, _| {
            calls.set(calls.get() + 1);
            answer.map(|path| path.map(PathBuf::from))
        }
    }

    /// D-3: a query with no answer is remembered for a minute — the starts in
    /// between go ungated without running `ssh -G` — and after that minute the
    /// query comes back.
    #[test]
    fn no_answer_is_not_asked_again_for_a_minute() {
        crate::shell_qobj::hand_over(state());
        let app = crate::shell_qobj::app_state_handle();
        let query = os_argv(&["ssh", "u@slow.invalid"]);
        let argv = os_argv(&[
            "ssh",
            "-oControlMaster=auto",
            "-oControlPath=/run/cm-%C",
            "u@slow.invalid",
            "true",
        ]);
        let env = BTreeMap::new();
        let t0 = Instant::now();
        let calls = Cell::new(0);
        assert_eq!(
            gate_key(&app, &query, &argv, &env, t0, counting_query(&calls, None)),
            None
        );
        assert_eq!(calls.get(), 1, "the first start asks ssh -G");
        assert_eq!(
            gate_key(
                &app,
                &query,
                &argv,
                &env,
                t0 + Duration::from_secs(59),
                counting_query(&calls, None),
            ),
            None
        );
        assert_eq!(calls.get(), 1, "inside the minute it is not asked again");
        assert_eq!(
            gate_key(
                &app,
                &query,
                &argv,
                &env,
                t0 + crate::app::gates::NO_ANSWER_TTL,
                counting_query(&calls, Some(Some("/cm-a"))),
            ),
            Some(GateKey::new("/cm-a"))
        );
        assert_eq!(calls.get(), 2, "after the minute the query comes back");
        // The answer it got is the lifetime answer now.
        assert_eq!(
            gate_key(
                &app,
                &query,
                &argv,
                &env,
                t0 + Duration::from_secs(600),
                counting_query(&calls, None),
            ),
            Some(GateKey::new("/cm-a"))
        );
        assert_eq!(calls.get(), 2, "a real answer is not asked again");
    }

    /// A real answer — a key or "no ControlPath" — is remembered for the
    /// application's lifetime: a later start never runs `ssh -G` again, not
    /// even after the no-answer window.
    #[test]
    fn a_real_answer_is_not_asked_again() {
        crate::shell_qobj::hand_over(state());
        let app = crate::shell_qobj::app_state_handle();
        let query = os_argv(&["ssh", "u@none.invalid"]);
        let argv = os_argv(&["ssh", "-oControlMaster=auto", "u@none.invalid", "true"]);
        let env = BTreeMap::new();
        let t0 = Instant::now();
        let calls = Cell::new(0);
        assert_eq!(
            gate_key(
                &app,
                &query,
                &argv,
                &env,
                t0,
                counting_query(&calls, Some(None)),
            ),
            None,
            "no ControlPath: no gate"
        );
        assert_eq!(
            gate_key(
                &app,
                &query,
                &argv,
                &env,
                t0 + Duration::from_secs(600),
                counting_query(&calls, Some(Some("/cm-late"))),
            ),
            None
        );
        assert_eq!(
            calls.get(),
            1,
            "'no ControlPath' is an answer, not a failure"
        );
    }

    /// A plain helper ssh (no app-managed ControlPersist) is not gated: it
    /// starts unchanged.
    #[test]
    fn argv_without_control_master_runs_unchanged() {
        crate::shell_qobj::hand_over(state());
        let app = crate::shell_qobj::app_state_handle();
        let sup = Arc::new(Supervisor::new());
        let argv = os_argv(&["ssh", "-o", "ConnectTimeout=10", "u@h.invalid", "ls"]);
        let run = run_of(
            gated_start(
                &app,
                &sup,
                AttemptId::new(1),
                &argv,
                &BTreeMap::new(),
                |_| true,
            ),
            "gated_start",
        );
        assert_eq!(run, argv);
    }

    /// A ControlPersist argv without an `ssh` element with a target (here: no
    /// target after the options) cannot be keyed: it starts unchanged.
    #[test]
    fn argv_without_a_query_is_not_gated() {
        crate::shell_qobj::hand_over(state());
        // Classifies as ControlPersist by options, but `query_argv` finds no
        // target — the gate cannot key it, so it starts as built.
        let argv = os_argv(&[
            "ssh",
            "-oControlMaster=auto",
            "-oControlPath=/run/user/1/cm-%C",
            "-oControlPersist=60",
        ]);
        assert_eq!(classify_ssh(&argv).0, SshClass::ControlPersist);
        let app = crate::shell_qobj::app_state_handle();
        let sup = Arc::new(Supervisor::new());
        let run = run_of(
            gated_start(
                &app,
                &sup,
                AttemptId::new(1),
                &argv,
                &BTreeMap::new(),
                |_| true,
            ),
            "gated_start",
        );
        assert_eq!(run, argv);
    }

    /// `begin_attempt` only begins: the attempt is Armed (nothing spawned, nothing
    /// reported yet) and refused while the Supervisor shuts down.
    #[test]
    fn begin_attempt_begins_armed_and_refuses_shutdown() {
        use termigator_core::proc::supervisor::EntryState;
        let sup = Supervisor::new();
        let argv = os_argv(&[
            "ssh",
            "-o",
            "ControlMaster=auto",
            "-o",
            "ControlPath=/run/user/1/cm-%C",
            "-o",
            "ControlPersist=60",
            "u@h",
            "ls",
        ]);
        let attempt = begin_attempt(&sup, &argv).expect("begins");
        assert_eq!(
            sup.entry(attempt).map(|e| e.state()),
            Some(EntryState::Armed)
        );
        sup.shutdown();
        assert_eq!(begin_attempt(&sup, &argv), None, "shutting down refuses");
    }

    /// The start pipeline on a target with no gate: the attempt is begun Armed
    /// and the argv runs unchanged.
    #[test]
    fn begin_gated_runs_a_target_without_a_gate() {
        use termigator_core::proc::supervisor::EntryState;
        crate::shell_qobj::hand_over(state());
        let app = crate::shell_qobj::app_state_handle();
        let sup = Arc::new(Supervisor::new());
        let argv = os_argv(&["ssh", "-o", "ConnectTimeout=10", "u@h.invalid", "ls"]);
        let Begun::Run {
            attempt,
            argv: run_argv,
        } = begin_gated(&app, &sup, &argv, &BTreeMap::new(), |_| true)
        else {
            panic!("a target without a gate must run");
        };
        assert_eq!(run_argv, argv);
        assert_eq!(
            sup.entry(attempt).map(|e| e.state()),
            Some(EntryState::Armed),
            "the attempt is begun before the gate decides"
        );
    }

    /// A shut-down Supervisor refuses the begin: `Failed`, no attempt, no process.
    #[test]
    fn begin_gated_fails_after_the_supervisor_shutdown() {
        crate::shell_qobj::hand_over(state());
        let app = crate::shell_qobj::app_state_handle();
        let sup = Arc::new(Supervisor::new());
        let argv = os_argv(&["ssh", "u@h.invalid", "ls"]);
        sup.shutdown();
        assert_eq!(
            begin_gated(&app, &sup, &argv, &BTreeMap::new(), |_| true),
            Begun::Failed
        );
    }

    /// The real race through the shared pipeline: the first acquire establishes
    /// and runs as built, the second waits on its begun attempt.
    #[cfg(unix)]
    #[test]
    fn begin_gated_establish_then_wait() {
        if termigator_core::platform::find_in_path("ssh").is_none() {
            return;
        }
        crate::shell_qobj::hand_over(state());
        let app = crate::shell_qobj::app_state_handle();
        let sup = Arc::new(Supervisor::new());
        let path = std::env::temp_dir().join("termigator-gate-begun-test/cm-%C");
        let argv = vec![
            OsString::from("ssh"),
            OsString::from("-o"),
            OsString::from("ControlMaster=auto"),
            OsString::from("-o"),
            OsString::from(format!("ControlPath={}", path.display())),
            OsString::from("-o"),
            OsString::from("ControlPersist=60"),
            OsString::from("u@h.invalid"),
            OsString::from("true"),
        ];
        let env: BTreeMap<OsString, OsString> = std::env::vars_os().collect();
        let Begun::Run { argv: run_argv, .. } = begin_gated(&app, &sup, &argv, &env, |_| true)
        else {
            panic!("the first acquire must run");
        };
        assert_eq!(run_argv, argv);
        let Begun::Wait { attempt } = begin_gated(&app, &sup, &argv, &env, |_| true) else {
            panic!("the second acquire must wait");
        };
        assert!(sup.entry(attempt).is_some(), "the waiter's attempt is held");
    }

    /// `settle` maps the three releases: `Run` keeps the command, `Ungated`
    /// rewrites it, and `Refused` withdraws the still-Armed attempt and returns
    /// nothing, so the caller takes its failure path.
    #[test]
    fn settle_maps_the_releases_and_withdraws_on_refused() {
        use termigator_core::proc::supervisor::EntryState;
        let sup = Supervisor::new();
        let argv = os_argv(&["ssh", "u@h", "ls"]);
        let attempt = begin_attempt(&sup, &argv).expect("begins");
        assert_eq!(
            settle(
                Released::Run,
                argv.clone(),
                |_| unreachable!(),
                &sup,
                attempt
            ),
            Some(argv.clone())
        );
        assert_eq!(
            settle(
                Released::Ungated,
                argv.clone(),
                |mut a| {
                    a.push(OsString::from("ungated"));
                    a
                },
                &sup,
                attempt,
            ),
            Some(os_argv(&["ssh", "u@h", "ls", "ungated"]))
        );
        assert_eq!(
            sup.entry(attempt).map(|e| e.state()),
            Some(EntryState::Armed),
            "Run and Ungated leave the attempt to the spawn"
        );
        assert_eq!(
            settle(Released::Refused, argv, |_| unreachable!(), &sup, attempt),
            None
        );
        assert!(
            sup.entry(attempt).is_none(),
            "Refused withdraws the attempt (it never spawned)"
        );
    }

    /// The real race, resolved the way the gate promises: the first acquire
    /// establishes and runs as built, the second (Files or another tab) waits
    /// instead of piling onto the socket.
    #[cfg(unix)]
    #[test]
    fn establish_then_wait() {
        if termigator_core::platform::find_in_path("ssh").is_none() {
            return;
        }
        crate::shell_qobj::hand_over(state());
        let app = crate::shell_qobj::app_state_handle();
        let sup = Arc::new(Supervisor::new());
        let path = std::env::temp_dir().join("termigator-gate-start-test/cm-%C");
        let argv = vec![
            OsString::from("ssh"),
            OsString::from("-o"),
            OsString::from("ControlMaster=auto"),
            OsString::from("-o"),
            OsString::from(format!("ControlPath={}", path.display())),
            OsString::from("-o"),
            OsString::from("ControlPersist=60"),
            OsString::from("u@h.invalid"),
            OsString::from("true"),
        ];
        let env: BTreeMap<OsString, OsString> = std::env::vars_os().collect();
        // First attempt: the gate is fresh — establish, run as built.
        let run = run_of(
            gated_start(&app, &sup, AttemptId::new(1), &argv, &env, |_| true),
            "first acquire",
        );
        assert_eq!(run, argv);
        // Second attempt: the holder is still establishing — it waits.
        assert_eq!(
            gated_start(&app, &sup, AttemptId::new(2), &argv, &env, |_| true),
            GateStart::Wait
        );
    }
}
