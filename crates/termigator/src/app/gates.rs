//! The ControlMaster gate registry on the GUI thread — Stage 2.1f-app
//! (`CM_GATE_PLAN.md` §„Spec 2.1f", decisions F1/F2/F5): one [`MasterGate`]
//! (model v2, `app/cm_gate.rs`) per [`GateKey`], plus the bookkeeping that ties
//! supervisor attempts to their gate and hands waiting attempts their start
//! decision back.
//!
//! Invariants:
//!
//! - **GUI thread only.** The registry stores `Box<dyn FnOnce(Decision)>`
//!   callbacks, so it is not `Send`; like the whole application state it lives
//!   in the handed-over `AppState` and is touched only from the GUI thread.
//! - **No re-entrancy (F2).** A waiting attempt registers a `notify` callback,
//!   but the registry never calls it. Every decision comes back as a
//!   [`Release`]; the caller fires them **after** releasing the state
//!   borrow (a callback that re-enters the borrow panics on the held guard by
//!   design). A `notify` that is dropped (its attempt was withdrawn, or a
//!   duplicate `acquire` kept the first one) simply never fires.
//! - **Owner bookkeeping.** `owners` maps every attempt the registry knows —
//!   the establishing holder and every waiter — to its gate. Real-end events
//!   (`AttemptExited`, `AttemptSpawnFailed`, `AttemptWithdrawn`) remove the
//!   owner and its notify; `AttemptSpawned`/`AttemptCancelled`/
//!   `AttemptUnresolved` are observations, not gate inputs.
//! - **Injected time.** Like the gate model, the registry never reads a clock
//!   of its own: every method takes the logical `now` (`now_ms` supplies it
//!   from a fixed `epoch`, monotonic milliseconds).

use std::collections::{BTreeMap, HashMap, hash_map::Entry};
use std::ffi::OsString;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use termigator_core::proc::supervisor::SupEvent;
use termigator_core::proto::ssh_master::MasterCheck;

use super::cm_gate::{
    AttemptId, Budgets, Decision, GateKey, GateState, MasterGate, ProbeOutcome, ProbeToken,
};

/// How to run one control-path probe for a gate's key: the app-built `ssh`
/// command line (the whole target argv, not yet reduced by `query_argv`) and
/// the environment it runs with. Remembered with the gate at its creation, so
/// later probes use the identity the first acquire went out with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeCmd {
    pub argv: Vec<OsString>,
    pub env: BTreeMap<OsString, OsString>,
}

/// How long a `ssh -G` query that gave no answer (timeout, spawn failure,
/// exit ≠ 0) is kept before the same argv asks again (D-3). Without it a
/// target whose `~/.ssh/config` blocks the query (`Match exec` with a slow
/// command) would block the GUI thread for the whole [`crate::gate_start`]
/// timeout at every start; with it the next minute of starts goes ungated,
/// as a `None` answer does, and then the query comes back (a fixed config
/// needs no restart).
pub const NO_ANSWER_TTL: Duration = Duration::from_secs(60);

/// The callback of a waiting attempt: called with the decision that ends its
/// wait (never from inside the registry — see [`Release`]).
pub type Notify = Box<dyn FnOnce(Decision)>;

/// One decision to hand to a caller, together with the waiting attempt's
/// `notify` if it had one. `fire` runs the callback; the caller does that only
/// after the registry borrow is released (F2).
pub struct Release {
    pub attempt: AttemptId,
    pub decision: Decision,
    pub notify: Option<Notify>,
}

impl Release {
    /// Hands the decision to the waiting attempt's callback, if it registered
    /// one.
    pub fn fire(self) {
        if let Some(notify) = self.notify {
            notify(self.decision);
        }
    }
}

/// What a caller does with its parked start once the gate lets it through
/// (audit C-1): the release half of [`Decision`]. `Establish` and `Client` are
/// one thing here — every adapter starts as built in both cases — and a release
/// never says `Wait`: "not yet" is the gate's answer to an `acquire`, not
/// something it hands back to a waiter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Released {
    /// Start now, exactly as built (a [`Decision::Establish`] holder or a
    /// [`Decision::Client`]).
    Run,
    /// Start now as a client: `ControlMaster=auto` rewritten to `no` (G4).
    Ungated,
    /// Do not start at all: the application is closing.
    Refused,
}

impl From<Decision> for Released {
    /// The one conversion from the gate's five answers to the three a release
    /// can carry. `Wait` here is a broken invariant — a release ends the wait —
    /// so the debug build asserts, and the release build treats it as
    /// [`Released::Refused`]: every adapter's `Refused` arm withdraws the
    /// attempt, so it still ends exactly once.
    fn from(decision: Decision) -> Self {
        match decision {
            Decision::Establish | Decision::Client => Self::Run,
            Decision::Ungated => Self::Ungated,
            Decision::Refused => Self::Refused,
            Decision::Wait => {
                debug_assert!(false, "a release never carries Wait: {decision:?}");
                Self::Refused
            }
        }
    }
}

/// Every [`MasterGate`] of this application instance, on the GUI thread (F1).
pub struct GateRegistry {
    /// Budgets of the lazily created gates.
    budgets: Budgets,
    /// The origin of `now_ms`: fixed at construction, so logical time is
    /// monotonic across calls.
    epoch: Instant,
    /// One gate per expanded ControlPath, with the probe command remembered at
    /// the gate's creation (F5). A hash map: the key carries only its bytes,
    /// and the iteration order of independent gates is irrelevant.
    gates: HashMap<GateKey, (MasterGate, ProbeCmd)>,
    /// Holder and waiters: which attempt works on which gate.
    owners: BTreeMap<AttemptId, GateKey>,
    /// `notify` of the attempts currently waiting; the holder never has one.
    notifies: BTreeMap<AttemptId, Notify>,
    /// The key cache (C1): the expanded ControlPath of a `query_argv(argv,
    /// Config)` query, `None` when the query has no gate (`controlpath none`).
    /// Remembered for the application's lifetime, so `ssh -G` runs once per
    /// argv target, never per start.
    key_cache: HashMap<Vec<OsString>, Option<GateKey>>,
    /// Queries that gave **no** answer (timeout, spawn failure, exit ≠ 0) and
    /// the moment the same argv may be asked again (D-3, [`NO_ANSWER_TTL`]):
    /// the starts in between go ungated, as they do today, but a blocked
    /// `ssh -G` no longer blocks the GUI thread at every start.
    no_answer: HashMap<Vec<OsString>, Instant>,
    /// The published [`GateRegistry::busy`] answer (C4): the GUI thread sets it
    /// at the end of every state-changing method and the pump thread reads the
    /// clone from [`GateRegistry::busy_flag`], so an `acquire` from Files or a terminal tab wakes
    /// the pump without the pump thread holding a registry reference.
    busy: Arc<AtomicBool>,
}

impl GateRegistry {
    pub fn new(budgets: Budgets) -> Self {
        Self {
            budgets,
            epoch: Instant::now(),
            gates: HashMap::new(),
            owners: BTreeMap::new(),
            notifies: BTreeMap::new(),
            key_cache: HashMap::new(),
            no_answer: HashMap::new(),
            busy: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Logical milliseconds since the registry was created.
    pub fn now_ms(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// An attempt asks to start on `key`. The gate is created on the first use,
    /// with this acquire's [`ProbeCmd`] remembered for its probes (F5).
    ///
    /// `Wait` stores the owner and the notify (an already-waiting attempt keeps
    /// its first notify; a duplicate acquire's notify is dropped without
    /// firing). `Establish` stores the owner — the attempt becomes the holder —
    /// and drops the notify: the decision is returned directly. `Client`,
    /// `Ungated` and `Refused` store nothing; their notify is dropped too, the
    /// decision itself is the answer.
    pub fn acquire(
        &mut self,
        key: GateKey,
        probe: ProbeCmd,
        attempt: AttemptId,
        now: u64,
        notify: Notify,
    ) -> Decision {
        let gate = match self.gates.entry(key.clone()) {
            Entry::Occupied(entry) => &mut entry.into_mut().0,
            Entry::Vacant(entry) => {
                let (gate, _) = entry.insert((MasterGate::new(key.clone(), self.budgets), probe));
                gate
            }
        };
        let decision = gate.acquire(attempt, now);
        match decision {
            Decision::Establish | Decision::Wait => {
                self.owners.insert(attempt, key);
                if decision == Decision::Wait {
                    self.notifies.entry(attempt).or_insert(notify);
                }
            }
            Decision::Client | Decision::Ungated | Decision::Refused => {}
        }
        self.publish();
        decision
    }

    /// The remembered answer of [`GateRegistry::remember_key`] (C1):
    /// `Some(None)` = this argv has no gate (a real "no ControlPath" answer,
    /// or a query that gave none less than [`NO_ANSWER_TTL`] before `now` —
    /// the start goes ungated as today), `Some(Some(key))` = the gate key
    /// remembered for this query, `None` = ask `ssh -G` now: never queried, or
    /// a remembered no-answer has expired.
    pub fn cached_key(&self, query: &[OsString], now: Instant) -> Option<Option<GateKey>> {
        if let Some(cached) = self.key_cache.get(query) {
            return Some(cached.clone());
        }
        let until = self.no_answer.get(query)?;
        (*until > now).then_some(None)
    }

    /// Stores the key of one `query_argv(argv, Config)` query (C1) — also a
    /// `None`, which is a real answer too: no gate for this argv again. An
    /// answer supersedes a remembered no-answer.
    pub fn remember_key(&mut self, query: Vec<OsString>, key: Option<GateKey>) {
        self.no_answer.remove(&query);
        self.key_cache.insert(query, key);
    }

    /// Stores that one query gave no answer at `now` (D-3: timeout, spawn
    /// failure, exit ≠ 0): the same argv is not asked again until
    /// [`NO_ANSWER_TTL`] has passed, and the starts in between go ungated,
    /// exactly as a `None` answer does.
    pub fn remember_no_answer(&mut self, query: Vec<OsString>, now: Instant) {
        self.no_answer.insert(query, now + NO_ANSWER_TTL);
    }

    /// One lifecycle event from the supervisor. Only real ends reach the gate:
    /// the holder's `AttemptExited` moves it to verifying, and
    /// `AttemptSpawnFailed`/`AttemptWithdrawn` end the attempt without a
    /// process ever having run. Everything else is an observation about a
    /// foreground process and a no-op. The attempt's own owner entry and
    /// notify (it cannot be notified about its own end) are removed either
    /// way; an attempt outside the registry changes nothing.
    pub fn on_event(&mut self, event: &SupEvent, now: u64) -> Vec<Release> {
        let attempt = match event {
            SupEvent::AttemptSpawned { attempt, .. }
            | SupEvent::AttemptSpawnFailed { attempt, .. }
            | SupEvent::AttemptCancelled { attempt, .. }
            | SupEvent::AttemptWithdrawn { attempt, .. }
            | SupEvent::AttemptExited { attempt, .. }
            | SupEvent::AttemptUnresolved { attempt, .. } => *attempt,
        };
        let ended = matches!(
            event,
            SupEvent::AttemptExited { .. }
                | SupEvent::AttemptSpawnFailed { .. }
                | SupEvent::AttemptWithdrawn { .. }
        );
        if !ended {
            return Vec::new();
        }
        let Some(key) = self.owners.get(&attempt).cloned() else {
            return Vec::new();
        };
        let Some((gate, _)) = self.gates.get_mut(&key) else {
            return Vec::new();
        };
        let decisions = match event {
            SupEvent::AttemptExited { .. } => gate.exited(attempt, now),
            // No process ever ran: the gate treats this like a withdrawal, and
            // if it was the holder, the master must now be verified.
            SupEvent::AttemptSpawnFailed { .. } | SupEvent::AttemptWithdrawn { .. } => {
                gate.withdrawn(attempt, now)
            }
            SupEvent::AttemptSpawned { .. }
            | SupEvent::AttemptCancelled { .. }
            | SupEvent::AttemptUnresolved { .. } => Vec::new(),
        };
        self.owners.remove(&attempt);
        self.notifies.remove(&attempt);
        let releases = decisions
            .into_iter()
            .map(|(attempt, decision)| self.release(attempt, decision))
            .collect();
        self.publish();
        releases
    }

    /// The periodic step (F4): every gate releases its overdue waiters and
    /// asks for a control-path probe when one is due. The caller runs each
    /// returned probe off-thread (`master_check`) and comes back through
    /// [`GateRegistry::probe_result`].
    pub fn pump(&mut self, now: u64) -> (Vec<Release>, Vec<(GateKey, ProbeToken, ProbeCmd)>) {
        let mut decisions = Vec::new();
        let mut probes = Vec::new();
        for (key, (gate, cmd)) in self.gates.iter_mut() {
            decisions.extend(gate.tick(now));
            if let Some(token) = gate.probe_due(now) {
                probes.push((key.clone(), token, cmd.clone()));
            }
        }
        let releases = decisions
            .into_iter()
            .map(|(attempt, decision)| self.release(attempt, decision))
            .collect();
        self.publish();
        (releases, probes)
    }

    /// The answer of one off-thread probe (F5): handed to its gate; stale
    /// tokens are rejected by the gate itself.
    pub fn probe_result(
        &mut self,
        key: &GateKey,
        token: ProbeToken,
        outcome: ProbeOutcome,
        now: u64,
    ) -> Vec<Release> {
        let Some((gate, _)) = self.gates.get_mut(key) else {
            return Vec::new();
        };
        let releases = gate
            .probe_result(token, outcome, now)
            .into_iter()
            .map(|(attempt, decision)| self.release(attempt, decision))
            .collect();
        self.publish();
        releases
    }

    /// The application is closing: every gate refuses its waiters (F6), the
    /// caller fires the releases while the QObjects are still alive.
    pub fn shutdown(&mut self) -> Vec<Release> {
        let mut decisions = Vec::new();
        for (gate, _) in self.gates.values_mut() {
            decisions.extend(gate.shutdown());
        }
        let releases = decisions
            .into_iter()
            .map(|(attempt, decision)| self.release(attempt, decision))
            .collect();
        self.publish();
        releases
    }

    /// Whether any gate is working: establishing, verifying or holding
    /// waiters. The GUI publishes this flag for the pump thread (F4).
    pub fn busy(&self) -> bool {
        self.gates.values().any(|(gate, _)| {
            matches!(
                gate.state(),
                GateState::Establishing { .. } | GateState::Verifying { .. }
            ) || !gate.waiting().is_empty()
        })
    }

    /// A clone of the published [`GateRegistry::busy`] answer for the pump
    /// thread (C4): the registry sets it at the end of every state-changing
    /// method, so the pump thread never needs a borrow of the registry itself.
    pub fn busy_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.busy)
    }

    /// Publishes the current [`GateRegistry::busy`] answer into the flag (C4).
    /// Called at the end of every method that can change a gate's state —
    /// including an `acquire` straight from Files or a terminal tab, which must wake the pump.
    fn publish(&self) {
        self.busy.store(self.busy(), Ordering::Release);
    }

    /// [`MasterCheck`] → [`ProbeOutcome`]: the probe layer's answer in the
    /// gate model's vocabulary.
    pub fn probe_outcome(check: MasterCheck) -> ProbeOutcome {
        match check {
            MasterCheck::Running { pid } => ProbeOutcome::Ok { master_pid: pid },
            MasterCheck::NoMaster => ProbeOutcome::NoMaster,
            MasterCheck::Inconclusive => ProbeOutcome::Inconclusive,
        }
    }

    /// The one conversion of a gate's `(attempt, decision)` list into
    /// [`Release`]s: the notify comes off the map, `Establish` keeps the owner
    /// (it is the holder now), every other decision ends the attempt's stay in
    /// the registry.
    fn release(&mut self, attempt: AttemptId, decision: Decision) -> Release {
        let notify = self.notifies.remove(&attempt);
        match decision {
            Decision::Establish | Decision::Wait => {}
            Decision::Client | Decision::Ungated | Decision::Refused => {
                self.owners.remove(&attempt);
            }
        }
        Release {
            attempt,
            decision,
            notify,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use termigator_core::proc::supervisor::{AttemptId as SupAttemptId, Observed, Supervisor};

    use super::*;

    const T0: u64 = 1_000;

    fn registry() -> GateRegistry {
        GateRegistry::new(Budgets::default())
    }

    fn attempt(id: u64) -> AttemptId {
        AttemptId::new(id)
    }

    fn key(text: &str) -> GateKey {
        GateKey::new(text)
    }

    fn probe_cmd(marker: &str) -> ProbeCmd {
        ProbeCmd {
            argv: vec![OsString::from("ssh"), OsString::from(marker)],
            env: BTreeMap::new(),
        }
    }

    type Log = Rc<RefCell<Vec<Decision>>>;

    fn recorder(log: &Log) -> Notify {
        let log = Rc::clone(log);
        Box::new(move |decision| log.borrow_mut().push(decision))
    }

    fn silent() -> Notify {
        Box::new(|_| panic!("this notify must never fire"))
    }

    fn event_attempt(event: &SupEvent) -> SupAttemptId {
        match event {
            SupEvent::AttemptSpawned { attempt, .. }
            | SupEvent::AttemptSpawnFailed { attempt, .. }
            | SupEvent::AttemptCancelled { attempt, .. }
            | SupEvent::AttemptWithdrawn { attempt, .. }
            | SupEvent::AttemptExited { attempt, .. }
            | SupEvent::AttemptUnresolved { attempt, .. } => *attempt,
        }
    }

    /// The real `SupEvent` of the `nth` attempt of a fresh supervisor, resolved
    /// with `end`. `EventSeq` is private to core, so the tests build the events
    /// the app actually receives: earlier attempts are spawned and exited, the
    /// target one goes through `end`, and its event is picked from the channel.
    fn end_event(end: End, nth: u64) -> SupEvent {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("one receiver");
        let mut target = None;
        for i in 1..=nth {
            let sup_attempt = sup
                .begin(termigator_core::proc::supervisor::SshClass::Helper)
                .expect("not shutting down");
            if i == nth {
                target = Some(sup_attempt);
            } else {
                sup.spawned(sup_attempt, None, Observed::Foreground);
                sup.exited(sup_attempt, 0);
            }
        }
        let sup_attempt = target.expect("nth >= 1");
        match end {
            End::Exited => {
                sup.spawned(sup_attempt, None, Observed::Foreground);
                sup.exited(sup_attempt, 0);
            }
            End::SpawnFailed => sup.spawn_failed(sup_attempt),
            End::Withdrawn => sup.withdrawn(sup_attempt),
        }
        // The last of the target attempt's events is its resolution: `Exited`
        // follows the `Spawned` observation, the other ends emit nothing else.
        let events: Vec<SupEvent> = rx.try_iter().collect();
        events
            .into_iter()
            .rev()
            .find(|event| event_attempt(event) == sup_attempt)
            .expect("the target attempt's event")
    }

    /// Which resolution the target attempt gets in [`end_event`].
    enum End {
        Exited,
        SpawnFailed,
        Withdrawn,
    }

    /// The observation-only events: emitted for an attempt the registry knows,
    /// but never a gate input.
    fn spawned_event() -> SupEvent {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("one receiver");
        let sup_attempt = sup
            .begin(termigator_core::proc::supervisor::SshClass::Helper)
            .expect("not shutting down");
        sup.spawned(sup_attempt, Some(123), Observed::Foreground);
        rx.try_iter().next().expect("the spawned event")
    }

    fn cancelled_event() -> SupEvent {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("one receiver");
        let sup_attempt = sup
            .begin(termigator_core::proc::supervisor::SshClass::Helper)
            .expect("not shutting down");
        sup.cancelled(sup_attempt);
        rx.try_iter().next().expect("the cancelled event")
    }

    fn unresolved_event() -> SupEvent {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("one receiver");
        sup.begin(termigator_core::proc::supervisor::SshClass::Helper)
            .expect("not shutting down");
        sup.shutdown();
        rx.try_iter()
            .find(|event| matches!(event, SupEvent::AttemptUnresolved { .. }))
            .expect("the unresolved event")
    }

    /// Runs one pump and returns its probes.
    fn pump_probes(registry: &mut GateRegistry, now: u64) -> Vec<(GateKey, ProbeToken, ProbeCmd)> {
        let (releases, probes) = registry.pump(now);
        assert!(releases.is_empty(), "this pump must not release anything");
        probes
    }

    /// The single expected probe of one pump.
    fn one_probe(registry: &mut GateRegistry, now: u64) -> (GateKey, ProbeToken) {
        let probes = pump_probes(registry, now);
        assert_eq!(probes.len(), 1, "exactly one probe");
        let (key, token, _) = probes.into_iter().next().expect("one probe");
        (key, token)
    }

    /// The holder established: the owner is stored (the gate is busy) and the
    /// notify is dropped without firing — the decision came back directly.
    #[test]
    fn acquire_establish_stores_the_holder() {
        let mut registry = registry();
        let log: Log = Rc::default();
        let decision =
            registry.acquire(key("/cm-a"), probe_cmd("a"), attempt(1), T0, recorder(&log));
        assert_eq!(decision, Decision::Establish);
        assert!(registry.busy());
        assert!(log.borrow().is_empty());
    }

    /// A second attempt on the same key waits: the owner and the notify are
    /// stored, the notify does not fire yet.
    #[test]
    fn acquire_wait_stores_owner_and_notify() {
        let mut registry = registry();
        let log: Log = Rc::default();
        registry.acquire(key("/cm-a"), probe_cmd("a"), attempt(1), T0, silent());
        let decision = registry.acquire(
            key("/cm-a"),
            probe_cmd("a2"),
            attempt(2),
            T0 + 1,
            recorder(&log),
        );
        assert_eq!(decision, Decision::Wait);
        assert!(log.borrow().is_empty());
        assert!(registry.busy());
    }

    /// With a fresh proven master, an acquire is answered `Client` directly
    /// and stores nothing: the registry goes quiet once nobody holds or waits.
    #[test]
    fn acquire_client_stores_nothing() {
        let mut registry = registry();
        registry.acquire(key("/cm-a"), probe_cmd("a"), attempt(1), T0, silent());
        let (gate_key, token) = one_probe(&mut registry, T0 + 1);
        let releases =
            registry.probe_result(&gate_key, token, ProbeOutcome::Ok { master_pid: 7 }, T0 + 1);
        assert!(releases.is_empty());
        assert!(!registry.busy(), "alive with no waiters is quiet");
        let log: Log = Rc::default();
        let decision = registry.acquire(
            key("/cm-a"),
            probe_cmd("a"),
            attempt(2),
            T0 + 2,
            recorder(&log),
        );
        assert_eq!(decision, Decision::Client);
        assert!(!registry.busy());
        assert!(log.borrow().is_empty());
    }

    /// The holder's process ended: the gate moves to verifying and the next
    /// pump asks for a probe with the `ProbeCmd` remembered at creation.
    #[test]
    fn exited_holder_then_pump_returns_the_probe() {
        let mut registry = registry();
        registry.acquire(key("/cm-a"), probe_cmd("first"), attempt(1), T0, silent());
        registry.on_event(&end_event(End::Exited, 1), T0 + 1);
        let (releases, probes) = registry.pump(T0 + 2);
        assert!(releases.is_empty());
        assert_eq!(probes.len(), 1);
        let (gate_key, _, cmd) = probes.into_iter().next().expect("one probe");
        assert_eq!(gate_key, key("/cm-a"));
        assert_eq!(cmd, probe_cmd("first"), "the first acquire's ProbeCmd wins");
    }

    /// The probe proves the master: every waiter is released as `Client` in
    /// FIFO order and `fire` runs its notify.
    #[test]
    fn probe_ok_releases_waiters_and_fires_notify() {
        let mut registry = registry();
        registry.acquire(key("/cm-a"), probe_cmd("a"), attempt(1), T0, silent());
        let log2: Log = Rc::default();
        let log3: Log = Rc::default();
        registry.acquire(
            key("/cm-a"),
            probe_cmd("a"),
            attempt(2),
            T0 + 1,
            recorder(&log2),
        );
        registry.acquire(
            key("/cm-a"),
            probe_cmd("a"),
            attempt(3),
            T0 + 2,
            recorder(&log3),
        );
        registry.on_event(&end_event(End::Exited, 1), T0 + 3);
        let (key, token) = one_probe(&mut registry, T0 + 4);
        let releases =
            registry.probe_result(&key, token, ProbeOutcome::Ok { master_pid: 9 }, T0 + 5);
        assert_eq!(
            releases.iter().map(|r| r.attempt).collect::<Vec<_>>(),
            vec![attempt(2), attempt(3)]
        );
        for release in releases {
            assert_eq!(release.decision, Decision::Client);
            release.fire();
        }
        assert_eq!(*log2.borrow(), vec![Decision::Client]);
        assert_eq!(*log3.borrow(), vec![Decision::Client]);
        assert!(!registry.busy(), "alive, nobody holds or waits");
    }

    /// No master: the first waiter is promoted to holder (`Establish` release,
    /// owner kept), the rest keep waiting — and keep their notifies.
    #[test]
    fn no_master_promotes_the_first_waiter() {
        let mut registry = registry();
        registry.acquire(key("/cm-a"), probe_cmd("a"), attempt(1), T0, silent());
        let log2: Log = Rc::default();
        let log3: Log = Rc::default();
        registry.acquire(
            key("/cm-a"),
            probe_cmd("a"),
            attempt(2),
            T0 + 1,
            recorder(&log2),
        );
        registry.acquire(
            key("/cm-a"),
            probe_cmd("a"),
            attempt(3),
            T0 + 2,
            recorder(&log3),
        );
        registry.on_event(&end_event(End::Exited, 1), T0 + 3);
        let (key, token) = one_probe(&mut registry, T0 + 4);
        let releases = registry.probe_result(&key, token, ProbeOutcome::NoMaster, T0 + 5);
        assert_eq!(releases.len(), 1);
        let release = releases.into_iter().next().expect("one release");
        assert_eq!(release.attempt, attempt(2));
        assert_eq!(release.decision, Decision::Establish);
        release.fire();
        assert_eq!(*log2.borrow(), vec![Decision::Establish]);
        // Attempt 3 still waits: its notify is intact and nobody else was
        // promoted.
        assert!(registry.busy(), "the new holder is establishing");
        assert!(log3.borrow().is_empty());
        // The promoted holder's end moves the gate on; its release list stays
        // empty.
        let releases = registry.on_event(&end_event(End::Exited, 2), T0 + 6);
        assert!(releases.is_empty());
        let probes = pump_probes(&mut registry, T0 + 7);
        assert_eq!(probes.len(), 1, "verifying again");
    }

    /// A withdrawn waiter disappears: no release, its notify never fires, and
    /// it is not released by the next probe result.
    #[test]
    fn withdrawn_waiter_goes_without_notify() {
        let mut registry = registry();
        registry.acquire(key("/cm-a"), probe_cmd("a"), attempt(1), T0, silent());
        let log: Log = Rc::default();
        registry.acquire(
            key("/cm-a"),
            probe_cmd("a"),
            attempt(2),
            T0 + 1,
            recorder(&log),
        );
        let releases = registry.on_event(&end_event(End::Withdrawn, 2), T0 + 2);
        assert!(releases.is_empty());
        // The probe proves the master; the withdrawn waiter is not in it.
        let (key, token) = one_probe(&mut registry, T0 + 3);
        let releases =
            registry.probe_result(&key, token, ProbeOutcome::Ok { master_pid: 4 }, T0 + 3);
        assert!(releases.is_empty(), "the withdrawn waiter is gone");
        assert!(log.borrow().is_empty(), "never notified");
    }

    /// A failed spawn of the holder ends its attempt without a process: the
    /// gate still verifies (nothing was proven about the master either way).
    #[test]
    fn spawn_failed_holder_goes_to_verifying() {
        let mut registry = registry();
        registry.acquire(key("/cm-a"), probe_cmd("a"), attempt(1), T0, silent());
        registry.on_event(&end_event(End::SpawnFailed, 1), T0 + 1);
        let (releases, probes) = registry.pump(T0 + 2);
        assert!(releases.is_empty());
        assert_eq!(probes.len(), 1, "verifying after the failed spawn");
    }

    /// Events about attempts the registry does not know, and observation-only
    /// events, change nothing.
    #[test]
    fn foreign_and_observation_events_are_ignored() {
        let mut registry = registry();
        registry.acquire(key("/cm-a"), probe_cmd("a"), attempt(1), T0, silent());
        for event in [
            end_event(End::Exited, 7),
            end_event(End::SpawnFailed, 7),
            end_event(End::Withdrawn, 7),
            spawned_event(),
            cancelled_event(),
            unresolved_event(),
        ] {
            assert!(registry.on_event(&event, T0 + 1).is_empty());
        }
        let (releases, probes) = registry.pump(T0 + 2);
        assert!(releases.is_empty());
        assert_eq!(probes.len(), 1, "still establishing: its probe cycle runs");
        assert!(registry.busy());
    }

    /// A waiter older than `max_wait` is released as `Ungated` by the pump and
    /// its notify fires; nobody who left keeps an owner entry.
    #[test]
    fn pump_releases_overdue_waiters_as_ungated() {
        let mut registry = registry();
        registry.acquire(key("/cm-a"), probe_cmd("a"), attempt(1), T0, silent());
        let log: Log = Rc::default();
        registry.acquire(
            key("/cm-a"),
            probe_cmd("a"),
            attempt(2),
            T0 + 100,
            recorder(&log),
        );
        // One ms before the deadline: the first probe cycle starts, nothing is
        // released; its answer comes back inconclusive — no evidence either
        // way, and the in-flight slot is free again.
        let (releases, probes) = registry.pump(T0 + 100 + 30_000 - 1);
        assert!(releases.is_empty());
        assert_eq!(probes.len(), 1);
        let (key, token, _) = probes.into_iter().next().expect("one probe");
        let releases = registry.probe_result(
            &key,
            token,
            ProbeOutcome::Inconclusive,
            T0 + 100 + 30_000 - 1,
        );
        assert!(releases.is_empty());
        // At the deadline the waiter is let through ungated.
        let (releases, probes) = registry.pump(T0 + 100 + 30_000);
        assert!(probes.is_empty(), "the previous probe is still fresh");
        assert_eq!(releases.len(), 1);
        let release = releases.into_iter().next().expect("one release");
        assert_eq!(release.attempt, attempt(2));
        assert_eq!(release.decision, Decision::Ungated);
        release.fire();
        assert_eq!(*log.borrow(), vec![Decision::Ungated]);
        // The holder's end and an empty answer leave a quiet registry.
        registry.on_event(&end_event(End::Exited, 1), T0 + 100 + 30_001);
        let (key, token) = one_probe(&mut registry, T0 + 100 + 30_002);
        let releases =
            registry.probe_result(&key, token, ProbeOutcome::NoMaster, T0 + 100 + 30_002);
        assert!(releases.is_empty());
        assert!(!registry.busy());
    }

    /// Shutdown refuses every waiter with its notify fired, and later acquires
    /// are refused too.
    #[test]
    fn shutdown_refuses_waiters() {
        let mut registry = registry();
        registry.acquire(key("/cm-a"), probe_cmd("a"), attempt(1), T0, silent());
        let log: Log = Rc::default();
        registry.acquire(
            key("/cm-a"),
            probe_cmd("a"),
            attempt(2),
            T0 + 1,
            recorder(&log),
        );
        let releases = registry.shutdown();
        assert_eq!(
            releases.iter().map(|r| r.attempt).collect::<Vec<_>>(),
            vec![attempt(2)]
        );
        for release in releases {
            assert_eq!(release.decision, Decision::Refused);
            release.fire();
        }
        assert_eq!(*log.borrow(), vec![Decision::Refused]);
        assert!(!registry.busy());
        let log: Log = Rc::default();
        let decision = registry.acquire(
            key("/cm-a"),
            probe_cmd("a"),
            attempt(3),
            T0 + 2,
            recorder(&log),
        );
        assert_eq!(decision, Decision::Refused);
        assert!(log.borrow().is_empty());
    }

    /// `busy` reflects the registry's work: false when nothing is held or
    /// waited, true while establishing, false again once the answer is in.
    #[test]
    fn busy_tracks_the_gates_work() {
        let mut registry = registry();
        assert!(!registry.busy());
        registry.acquire(key("/cm-a"), probe_cmd("a"), attempt(1), T0, silent());
        assert!(registry.busy(), "establishing");
        registry.on_event(&end_event(End::Exited, 1), T0 + 1);
        assert!(registry.busy(), "verifying");
        let (key, token) = one_probe(&mut registry, T0 + 2);
        registry.probe_result(&key, token, ProbeOutcome::Ok { master_pid: 3 }, T0 + 2);
        assert!(!registry.busy(), "alive, no waiters");
    }

    /// Two gates are independent: a busy key does not stop a fresh key from
    /// establishing, and each keeps its own probe command.
    #[test]
    fn two_keys_are_independent() {
        let mut registry = registry();
        registry.acquire(key("/cm-a"), probe_cmd("a"), attempt(1), T0, silent());
        registry.acquire(key("/cm-a"), probe_cmd("a"), attempt(2), T0 + 1, silent());
        let log: Log = Rc::default();
        let decision = registry.acquire(
            key("/cm-b"),
            probe_cmd("b"),
            attempt(3),
            T0 + 2,
            recorder(&log),
        );
        assert_eq!(
            decision,
            Decision::Establish,
            "the other key is not blocked"
        );
        assert!(log.borrow().is_empty());
        // Each key verifies with its own command.
        registry.on_event(&end_event(End::Exited, 1), T0 + 3);
        registry.on_event(&end_event(End::Exited, 3), T0 + 4);
        let (_, probes) = registry.pump(T0 + 5);
        let cmds: BTreeMap<String, ProbeCmd> = probes
            .into_iter()
            .map(|(key, _, cmd)| (key.as_path().to_string_lossy().into_owned(), cmd))
            .collect();
        assert_eq!(cmds.get("/cm-a").expect("a"), &probe_cmd("a"));
        assert_eq!(cmds.get("/cm-b").expect("b"), &probe_cmd("b"));
    }

    /// The `ProbeCmd` of the gate's *first* acquire is the one kept; later
    /// acquires of the same key do not overwrite it.
    #[test]
    fn probe_cmd_of_the_first_acquire_is_kept() {
        let mut registry = registry();
        registry.acquire(key("/cm-a"), probe_cmd("first"), attempt(1), T0, silent());
        registry.acquire(
            key("/cm-a"),
            probe_cmd("second"),
            attempt(2),
            T0 + 1,
            silent(),
        );
        registry.on_event(&end_event(End::Exited, 1), T0 + 2);
        let (_, probes) = registry.pump(T0 + 3);
        assert_eq!(probes.len(), 1);
        let (gate_key, _, cmd) = probes.into_iter().next().expect("one probe");
        assert_eq!(gate_key, key("/cm-a"));
        assert_eq!(cmd, probe_cmd("first"));
    }

    /// `probe_outcome` maps the three `MasterCheck` answers one to one.
    #[test]
    fn probe_outcome_maps_all_variants() {
        assert_eq!(
            GateRegistry::probe_outcome(MasterCheck::Running { pid: 77 }),
            ProbeOutcome::Ok { master_pid: 77 }
        );
        assert_eq!(
            GateRegistry::probe_outcome(MasterCheck::NoMaster),
            ProbeOutcome::NoMaster
        );
        assert_eq!(
            GateRegistry::probe_outcome(MasterCheck::Inconclusive),
            ProbeOutcome::Inconclusive
        );
    }

    /// The key cache (C1) remembers both answers: a key and the "no gate"
    /// `None`, each exactly once per query.
    #[test]
    fn key_cache_remembers_some_and_none() {
        let mut registry = registry();
        let query = vec![OsString::from("ssh"), OsString::from("u@h.invalid")];
        assert_eq!(
            registry.cached_key(&query, Instant::now()),
            None,
            "never queried"
        );
        registry.remember_key(query.clone(), Some(key("/cm-a")));
        assert_eq!(
            registry.cached_key(&query, Instant::now()),
            Some(Some(key("/cm-a")))
        );
        let other = vec![OsString::from("ssh"), OsString::from("u@other.invalid")];
        registry.remember_key(other.clone(), None);
        assert_eq!(
            registry.cached_key(&other, Instant::now()),
            Some(None),
            "the no-gate answer is remembered too"
        );
        // The two queries are independent.
        assert_eq!(
            registry.cached_key(&query, Instant::now()),
            Some(Some(key("/cm-a")))
        );
    }

    /// A query with no answer (D-3) is remembered for [`NO_ANSWER_TTL`] only:
    /// during that window the argv counts as "no gate" (the start goes ungated,
    /// as a `None` answer does), afterwards `ssh -G` is asked again. A real
    /// answer — a key or "no ControlPath" — replaces the no-answer and stays.
    #[test]
    fn no_answer_is_remembered_for_a_minute_only() {
        let mut registry = registry();
        let query = vec![OsString::from("ssh"), OsString::from("u@slow.invalid")];
        let t0 = Instant::now();
        assert_eq!(registry.cached_key(&query, t0), None, "never queried");
        registry.remember_no_answer(query.clone(), t0);
        assert_eq!(
            registry.cached_key(&query, t0 + Duration::from_secs(59)),
            Some(None),
            "still no answer: the start goes ungated"
        );
        assert_eq!(
            registry.cached_key(&query, t0 + NO_ANSWER_TTL),
            None,
            "a minute later the query comes back"
        );
        // A real answer supersedes the remembered failure.
        registry.remember_no_answer(query.clone(), t0);
        registry.remember_key(query.clone(), Some(key("/cm-a")));
        assert_eq!(
            registry.cached_key(&query, t0 + Duration::from_secs(600)),
            Some(Some(key("/cm-a"))),
            "a real answer is the lifetime answer"
        );
        let none = vec![OsString::from("ssh"), OsString::from("u@none.invalid")];
        registry.remember_no_answer(none.clone(), t0);
        registry.remember_key(none.clone(), None);
        assert_eq!(
            registry.cached_key(&none, t0 + Duration::from_secs(600)),
            Some(None),
            "a real 'no ControlPath' answer is kept too"
        );
    }

    /// The release type (C-1) is the gate's answers minus `Wait`: `Establish`
    /// and `Client` both start as built, `Ungated` rewrites, `Refused`
    /// refuses.
    #[test]
    fn released_maps_every_answer_but_wait() {
        assert_eq!(Released::from(Decision::Establish), Released::Run);
        assert_eq!(Released::from(Decision::Client), Released::Run);
        assert_eq!(Released::from(Decision::Ungated), Released::Ungated);
        assert_eq!(Released::from(Decision::Refused), Released::Refused);
    }

    /// `Wait` is never a release: the debug build asserts (the release build
    /// refuses the start, so the adapter withdraws the attempt and it still
    /// ends exactly once).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "never carries Wait")]
    fn released_from_wait_panics_in_debug() {
        let _ = Released::from(Decision::Wait);
    }

    #[cfg(not(debug_assertions))]
    #[test]
    fn released_from_wait_refuses_in_release() {
        assert_eq!(Released::from(Decision::Wait), Released::Refused);
    }

    /// The busy flag (C4) follows the registry's work — set by `acquire` and
    /// cleared by the probe result that proves the master — so the pump thread
    /// sees an `acquire` from Files or a terminal tab without a registry borrow.
    #[test]
    fn busy_flag_publishes_the_registry_state() {
        let mut registry = registry();
        let flag = registry.busy_flag();
        assert!(!flag.load(Ordering::Acquire), "nothing works yet");
        registry.acquire(key("/cm-a"), probe_cmd("a"), attempt(1), T0, silent());
        assert!(flag.load(Ordering::Acquire), "establishing");
        registry.on_event(&end_event(End::Exited, 1), T0 + 1);
        assert!(flag.load(Ordering::Acquire), "verifying");
        let (gate_key, token) = one_probe(&mut registry, T0 + 2);
        registry.probe_result(&gate_key, token, ProbeOutcome::Ok { master_pid: 3 }, T0 + 2);
        assert!(!flag.load(Ordering::Acquire), "alive, no waiters");
    }
}
