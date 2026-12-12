//! ControlMaster gate, model v2 (`CM_GATE_PLAN.md` §E, decisions G1–G4).
//!
//! One gate per [`GateKey`] — the expanded `ControlPath` of `ssh -G`, i.e. the
//! socket identity the master will own — decides who may *establish* the
//! ControlMaster connection for that destination and who may *reuse* it. The
//! model is pure: no Qt, no I/O, no clock (logical time `now: u64`, monotonic
//! milliseconds, is injected into every call), no processes started and no
//! callbacks — every output is returned as a list of `(AttemptId, Decision)`.
//!
//! Invariants:
//!
//! - **A foreground ssh is never the master.** With `ControlPersist`, ssh forks
//!   the real master away from the observed process, so a supervisor event
//!   (spawn, exit, cancel) says nothing about the master's life or death. The
//!   end of the establishing ssh is not evidence that the master died — it only
//!   moves the gate to [`GateState::Verifying`], where a probe decides.
//! - **A timeout or an `Inconclusive` probe is not death.** Neither ever drops a
//!   proven master. Only [`ProbeOutcome::NoMaster`] — the OS answer "there is no
//!   such socket" — is proof of absence.
//! - **`NoMaster`** is that OS-level proof, not an inference from time or from a
//!   failed login.
//! - **[`Decision::Ungated`] means "start with `ControlMaster=no`"**: ssh uses
//!   the existing master if there is one, otherwise it logs in on its own
//!   without touching (or stealing) the socket and without the
//!   `ControlSocket … already exists` warning. It is the bounded fallback after
//!   [`Budgets::max_wait`] (G4): no path through the gate ever waits forever.
//! - **`version`** grows on every [`GateState`] change, in exactly one private
//!   place ([`MasterGate::transition`]). A probe is issued with the version it
//!   was issued at ([`ProbeToken`]); a result whose token carries another
//!   version is stale and is rejected whole.
//! - The `Establishing` holder is never in the waiting queue; waiting is
//!   strictly FIFO ([`MasterGate::waiting`] mirrors the queue).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

pub use termigator_core::proc::supervisor::AttemptId;

/// Which master a gate guards: the expanded `ControlPath` of the target argv
/// (G2). One gate per key, cached per argv target for the application lifetime.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct GateKey(PathBuf);

impl GateKey {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

/// What the caller should do with the attempt right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Start the attempt with `ControlMaster=auto`: it is the one that
    /// establishes the master.
    Establish,
    /// Start the attempt normally: a proven-live master is there to be reused.
    Client,
    /// Do not start yet: wait in the FIFO queue until the gate lets you through.
    Wait,
    /// Start with `ControlMaster=no` (G4): reuse a master if one exists,
    /// otherwise connect on your own without touching the socket.
    Ungated,
    /// Do not start at all: the application is shutting down.
    Refused,
}

/// The answer of one control-path probe (`ssh -O check`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeOutcome {
    /// The master answered: its real pid.
    Ok { master_pid: u32 },
    /// The OS has no such socket: the master is gone.
    NoMaster,
    /// The probe could not tell (failure, permission, …): no conclusion.
    Inconclusive,
}

/// Issued only by [`MasterGate::probe_due`]; carrying the gate version at issue
/// time, a result from an older token is stale and rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProbeToken {
    version: u64,
}

/// State of the gate for one key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateState {
    /// No attempt is working on a master and nothing is proven.
    Idle,
    /// One attempt (the holder) is starting with `ControlMaster=auto`; others
    /// wait.
    Establishing { holder: AttemptId, since: u64 },
    /// The establishing attempt is over (or a stale proven master was
    /// invalidated); a probe decides whether the master lives.
    Verifying { since: u64 },
    /// A probe proved a live master with this pid at this time.
    Alive { master_pid: u32, proven_at: u64 },
    /// The application is shutting down: nothing new may start.
    ShuttingDown,
}

/// Timing knobs, all in milliseconds of injected logical time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budgets {
    /// How long a proven-alive master is trusted without re-verification.
    pub fresh: u64,
    /// Interval between control-path probes while establishing/verifying.
    pub probe_every: u64,
    /// How long an attempt may sit in the queue before it is released as
    /// [`Decision::Ungated`].
    pub max_wait: u64,
}

impl Default for Budgets {
    fn default() -> Self {
        Self {
            fresh: 30_000,
            probe_every: 300,
            max_wait: 30_000,
        }
    }
}

/// The gate model for one [`GateKey`]. Lives in the GUI thread (G6); nothing
/// here is thread-safe by itself.
pub struct MasterGate {
    key: GateKey,
    state: GateState,
    version: u64,
    waiting: VecDeque<(AttemptId, u64)>,
    budgets: Budgets,
    /// A probe was issued and its result has not arrived yet; at most one is in
    /// flight at a time.
    probe_in_flight: bool,
    /// Injected time of the last probe issue (`None` = none yet); the next one
    /// becomes due `probe_every` after it.
    last_probe_at: Option<u64>,
}

impl MasterGate {
    pub fn new(key: GateKey, budgets: Budgets) -> Self {
        Self {
            key,
            state: GateState::Idle,
            version: 0,
            waiting: VecDeque::new(),
            budgets,
            probe_in_flight: false,
            last_probe_at: None,
        }
    }

    pub fn key(&self) -> &GateKey {
        &self.key
    }

    pub fn state(&self) -> GateState {
        self.state
    }

    /// Attempts waiting to be let through, in FIFO order.
    pub fn waiting(&self) -> Vec<AttemptId> {
        self.waiting.iter().map(|(attempt, _)| *attempt).collect()
    }

    fn transition(&mut self, state: GateState) {
        self.state = state;
        self.version += 1;
    }

    fn enqueue(&mut self, attempt: AttemptId, now: u64) -> Decision {
        if self.waiting.iter().any(|(a, _)| *a == attempt) {
            return Decision::Wait;
        }
        self.waiting.push_back((attempt, now));
        Decision::Wait
    }

    /// An attempt asks to start. Exact transitions per `CM_GATE_PLAN.md` §E.
    pub fn acquire(&mut self, attempt: AttemptId, now: u64) -> Decision {
        match self.state {
            GateState::Idle => {
                self.transition(GateState::Establishing {
                    holder: attempt,
                    since: now,
                });
                self.last_probe_at = None;
                Decision::Establish
            }
            GateState::Establishing { holder, .. } => {
                if holder == attempt {
                    // Already the holder: nothing changes, still establishing.
                    Decision::Establish
                } else {
                    self.enqueue(attempt, now)
                }
            }
            GateState::Verifying { .. } => self.enqueue(attempt, now),
            GateState::Alive { proven_at, .. } => {
                if now.saturating_sub(proven_at) < self.budgets.fresh {
                    Decision::Client
                } else {
                    // Stale proof: verify again before anyone reuses the
                    // master; the acquirer waits with everyone else.
                    self.transition(GateState::Verifying { since: now });
                    self.last_probe_at = None;
                    self.enqueue(attempt, now)
                }
            }
            GateState::ShuttingDown => Decision::Refused,
        }
    }

    /// The supervisor reaped this attempt. Only the `Establishing` holder
    /// matters: its foreground ssh is gone, so a probe must now decide about
    /// the master. Every other event is noise about a foreground process, and
    /// a foreground ssh is never the master.
    pub fn exited(&mut self, attempt: AttemptId, now: u64) -> Vec<(AttemptId, Decision)> {
        if let GateState::Establishing { holder, .. } = self.state
            && holder == attempt
        {
            self.transition(GateState::Verifying { since: now });
            self.last_probe_at = None;
        }
        Vec::new()
    }

    /// The attempt gave up before ever starting. A waiter leaves the queue; the
    /// holder is treated like in [`MasterGate::exited`].
    pub fn withdrawn(&mut self, attempt: AttemptId, now: u64) -> Vec<(AttemptId, Decision)> {
        if let Some(index) = self.waiting.iter().position(|(a, _)| *a == attempt) {
            self.waiting.remove(index);
        } else if let GateState::Establishing { holder, .. } = self.state
            && holder == attempt
        {
            self.transition(GateState::Verifying { since: now });
            self.last_probe_at = None;
        }
        Vec::new()
    }

    /// A control-path probe is due — but only while establishing or verifying,
    /// at most one in flight, and no sooner than `probe_every` after the last
    /// issue. The token must come back through [`MasterGate::probe_result`].
    pub fn probe_due(&mut self, now: u64) -> Option<ProbeToken> {
        if !matches!(
            self.state,
            GateState::Establishing { .. } | GateState::Verifying { .. }
        ) || self.probe_in_flight
            || self
                .last_probe_at
                .is_some_and(|last| now.saturating_sub(last) < self.budgets.probe_every)
        {
            return None;
        }
        self.probe_in_flight = true;
        self.last_probe_at = Some(now);
        Some(ProbeToken {
            version: self.version,
        })
    }

    /// The result of a probe. A stale token (the gate moved on since the probe
    /// was issued) is rejected whole; every result — valid or not, whatever the
    /// outcome — frees the "in flight" slot.
    pub fn probe_result(
        &mut self,
        token: ProbeToken,
        outcome: ProbeOutcome,
        now: u64,
    ) -> Vec<(AttemptId, Decision)> {
        self.probe_in_flight = false;
        if token.version != self.version {
            return Vec::new();
        }
        match outcome {
            ProbeOutcome::Ok { master_pid } => match self.state {
                GateState::Establishing { .. }
                | GateState::Verifying { .. }
                | GateState::Alive { .. } => {
                    self.transition(GateState::Alive {
                        master_pid,
                        proven_at: now,
                    });
                    self.waiting
                        .drain(..)
                        .map(|(attempt, _)| (attempt, Decision::Client))
                        .collect()
                }
                GateState::Idle | GateState::ShuttingDown => Vec::new(),
            },
            ProbeOutcome::NoMaster => match self.state {
                // The holder is still logging in; nothing to conclude yet, the
                // probe will simply repeat.
                GateState::Establishing { .. } => Vec::new(),
                // No socket: the master is gone. Back to idle, and the first
                // waiter may establish while the rest keep waiting.
                GateState::Verifying { .. } | GateState::Alive { .. } => self.promote_first(now),
                GateState::Idle | GateState::ShuttingDown => Vec::new(),
            },
            ProbeOutcome::Inconclusive => Vec::new(),
        }
    }

    /// Waiters that had to wait `max_wait` or longer are released as
    /// [`Decision::Ungated`] (G4) and leave the queue; younger ones stay. The
    /// gate state itself does not change: a timeout is not evidence about the
    /// master.
    ///
    /// One exception (C3, closing the gap noted in `CM_GATE_PLAN.md` §G): a
    /// [`GateState::Verifying`] that never resolves — a persistently
    /// `Inconclusive` probe — must not hold the gate past `max_wait` either.
    /// There it falls back exactly like a [`ProbeOutcome::NoMaster`] proof:
    /// without any evidence of death, but safe, because the started
    /// `ControlMaster=auto` reuses a live socket if there is one — the worst
    /// case is today's `ControlSocket … already exists` warning.
    pub fn tick(&mut self, now: u64) -> Vec<(AttemptId, Decision)> {
        let mut released = Vec::new();
        if let GateState::Verifying { since } = self.state
            && now.saturating_sub(since) >= self.budgets.max_wait
        {
            released.extend(self.promote_first(now));
        }
        while let Some(&(attempt, since)) = self.waiting.front() {
            if now.saturating_sub(since) < self.budgets.max_wait {
                break;
            }
            self.waiting.pop_front();
            released.push((attempt, Decision::Ungated));
        }
        released
    }

    /// The application is shutting down: nobody new gets in, and everyone
    /// still waiting is refused.
    pub fn shutdown(&mut self) -> Vec<(AttemptId, Decision)> {
        self.transition(GateState::ShuttingDown);
        self.probe_in_flight = false;
        self.waiting
            .drain(..)
            .map(|(attempt, _)| (attempt, Decision::Refused))
            .collect()
    }

    /// `NoMaster` proof path: drop to [`GateState::Idle`] and hand the first
    /// waiter the establishing role, in queue order.
    fn promote_first(&mut self, now: u64) -> Vec<(AttemptId, Decision)> {
        self.transition(GateState::Idle);
        match self.waiting.pop_front() {
            Some((attempt, _)) => {
                self.transition(GateState::Establishing {
                    holder: attempt,
                    since: now,
                });
                self.last_probe_at = None;
                vec![(attempt, Decision::Establish)]
            }
            None => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_000;

    fn gate() -> MasterGate {
        MasterGate::new(GateKey::new("/tmp/cm-test"), Budgets::default())
    }

    fn attempt(id: u64) -> AttemptId {
        AttemptId::new(id)
    }

    /// §E `acquire`: `Idle` → `Establish` (holder).
    #[test]
    fn acquire_idle_gives_establish_and_sets_holder() {
        let mut gate = gate();
        assert_eq!(gate.acquire(attempt(1), T0), Decision::Establish);
        assert_eq!(
            gate.state(),
            GateState::Establishing {
                holder: attempt(1),
                since: T0
            }
        );
    }

    /// §E `acquire`: `Establishing` → `Wait` (and no duplicate on re-`Wait`;
    /// the holder re-acquiring stays `Establish` with no state change).
    #[test]
    fn acquire_while_establishing_waits_fifo() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        assert_eq!(gate.acquire(attempt(2), T0 + 1), Decision::Wait);
        assert_eq!(gate.acquire(attempt(2), T0 + 2), Decision::Wait);
        assert_eq!(gate.acquire(attempt(3), T0 + 3), Decision::Wait);
        assert_eq!(gate.waiting(), vec![attempt(2), attempt(3)]);
        // The holder is never enqueued.
        assert_eq!(gate.acquire(attempt(1), T0 + 4), Decision::Establish);
        assert_eq!(gate.waiting(), vec![attempt(2), attempt(3)]);
        assert_eq!(
            gate.state(),
            GateState::Establishing {
                holder: attempt(1),
                since: T0
            }
        );
    }

    /// §E `acquire`: `Verifying` → `Wait`.
    #[test]
    fn acquire_while_verifying_waits() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        gate.exited(attempt(1), T0 + 10);
        assert!(matches!(gate.state(), GateState::Verifying { .. }));
        assert_eq!(gate.acquire(attempt(2), T0 + 11), Decision::Wait);
        assert_eq!(gate.waiting(), vec![attempt(2)]);
    }

    /// §E `acquire`: `Alive` and fresh → `Client`, no queueing, no state
    /// change.
    #[test]
    fn acquire_alive_fresh_is_client() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        let token = gate.probe_due(T0).expect("probe due in establishing");
        let decisions = gate.probe_result(token, ProbeOutcome::Ok { master_pid: 42 }, T0 + 5);
        assert!(decisions.is_empty());
        assert_eq!(
            gate.state(),
            GateState::Alive {
                master_pid: 42,
                proven_at: T0 + 5
            }
        );
        assert_eq!(gate.acquire(attempt(2), T0 + 10), Decision::Client);
        assert!(gate.waiting().is_empty());
    }

    /// §E `acquire`: stale `Alive` → `Verifying` + `Wait` + probe request.
    #[test]
    fn acquire_alive_stale_verifies_and_waits() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        let token = gate.probe_due(T0).expect("probe due");
        gate.probe_result(token, ProbeOutcome::Ok { master_pid: 42 }, T0 + 5);
        // `fresh` = 30_000: at proven_at + 30_000 the proof is stale.
        assert_eq!(gate.acquire(attempt(2), T0 + 5 + 30_000), Decision::Wait);
        assert!(matches!(gate.state(), GateState::Verifying { .. }));
        assert_eq!(gate.waiting(), vec![attempt(2)]);
        assert!(gate.probe_due(T0 + 5 + 30_000).is_some());
    }

    /// §E `acquire`: `ShuttingDown` → `Refused`.
    #[test]
    fn acquire_after_shutdown_is_refused() {
        let mut gate = gate();
        gate.shutdown();
        assert_eq!(gate.acquire(attempt(1), T0), Decision::Refused);
    }

    /// §E `exited`: the `Establishing` holder → `Verifying` + probe request.
    #[test]
    fn exited_holder_moves_to_verifying_and_requests_probe() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        let decisions = gate.exited(attempt(1), T0 + 10);
        assert!(decisions.is_empty());
        assert_eq!(gate.state(), GateState::Verifying { since: T0 + 10 });
        assert!(gate.probe_due(T0 + 10).is_some());
    }

    /// §E `exited`: anything else changes nothing — a foreground ssh is never
    /// the master.
    #[test]
    fn exited_non_holder_is_a_no_op() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        let before = gate.state();
        assert!(gate.exited(attempt(2), T0 + 1).is_empty());
        assert_eq!(gate.state(), before);

        gate.exited(attempt(1), T0 + 2); // now Verifying
        let before = gate.state();
        assert!(gate.exited(attempt(1), T0 + 3).is_empty());
        assert_eq!(gate.state(), before);

        // In Alive, the exit of any foreground attempt never drops the master.
        let token = gate.probe_due(T0 + 3).expect("probe due");
        gate.probe_result(token, ProbeOutcome::Ok { master_pid: 7 }, T0 + 4);
        assert!(matches!(gate.state(), GateState::Alive { .. }));
        assert!(gate.exited(attempt(1), T0 + 5).is_empty());
        assert!(matches!(gate.state(), GateState::Alive { .. }));
    }

    /// §E `withdrawn`: a waiter leaves the queue; the holder goes to
    /// `Verifying` like in `exited`.
    #[test]
    fn withdrawn_removes_waiter_and_holder_verifies() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        gate.acquire(attempt(2), T0 + 1);
        gate.acquire(attempt(3), T0 + 2);
        assert!(gate.withdrawn(attempt(2), T0 + 3).is_empty());
        assert_eq!(gate.waiting(), vec![attempt(3)]);

        // The holder withdrawing is not "it died as master": verify instead.
        assert!(gate.withdrawn(attempt(1), T0 + 4).is_empty());
        assert!(matches!(gate.state(), GateState::Verifying { .. }));
    }

    /// §E `probe` `Ok` in `Establishing` → `Alive`, all waiters → `Client` in
    /// FIFO order.
    #[test]
    fn probe_ok_in_establishing_proves_master_and_promotes_everyone() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        gate.acquire(attempt(2), T0 + 1);
        gate.acquire(attempt(3), T0 + 2);
        let token = gate.probe_due(T0).expect("probe due");
        let decisions = gate.probe_result(token, ProbeOutcome::Ok { master_pid: 99 }, T0 + 3);
        assert_eq!(
            decisions,
            vec![
                (attempt(2), Decision::Client),
                (attempt(3), Decision::Client)
            ]
        );
        assert_eq!(
            gate.state(),
            GateState::Alive {
                master_pid: 99,
                proven_at: T0 + 3
            }
        );
        assert!(gate.waiting().is_empty());
    }

    /// §E `probe` `Ok` in `Verifying` → `Alive`, waiters → `Client`.
    #[test]
    fn probe_ok_in_verifying_proves_master() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        gate.exited(attempt(1), T0 + 10);
        gate.acquire(attempt(2), T0 + 11);
        let token = gate.probe_due(T0 + 10).expect("probe due");
        let decisions = gate.probe_result(token, ProbeOutcome::Ok { master_pid: 5 }, T0 + 12);
        assert_eq!(decisions, vec![(attempt(2), Decision::Client)]);
        assert_eq!(
            gate.state(),
            GateState::Alive {
                master_pid: 5,
                proven_at: T0 + 12
            }
        );
    }

    /// §E `probe` `NoMaster` in `Verifying` → `Idle`, first waiter →
    /// `Establish`, the rest keep waiting (in order).
    #[test]
    fn probe_no_master_in_verifying_promotes_first_waiter() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        gate.exited(attempt(1), T0 + 10);
        gate.acquire(attempt(2), T0 + 11);
        gate.acquire(attempt(3), T0 + 12);
        let token = gate.probe_due(T0 + 10).expect("probe due");
        let decisions = gate.probe_result(token, ProbeOutcome::NoMaster, T0 + 13);
        assert_eq!(decisions, vec![(attempt(2), Decision::Establish)]);
        assert_eq!(
            gate.state(),
            GateState::Establishing {
                holder: attempt(2),
                since: T0 + 13
            }
        );
        assert_eq!(gate.waiting(), vec![attempt(3)]);
    }

    /// §E `probe` `NoMaster` in `Establishing`: the holder is still logging
    /// in — no change, and the probe repeats after `probe_every`.
    #[test]
    fn probe_no_master_in_establishing_keeps_waiting_and_reprobes() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        gate.acquire(attempt(2), T0 + 1);
        let token = gate.probe_due(T0).expect("probe due");
        assert!(
            gate.probe_result(token, ProbeOutcome::NoMaster, T0 + 1)
                .is_empty()
        );
        assert_eq!(
            gate.state(),
            GateState::Establishing {
                holder: attempt(1),
                since: T0
            }
        );
        assert_eq!(gate.waiting(), vec![attempt(2)]);
        // No second probe before `probe_every` has passed…
        assert!(gate.probe_due(T0 + 100).is_none());
        // …but exactly one when it has.
        assert!(gate.probe_due(T0 + 300).is_some());
    }

    /// §E `probe` `NoMaster` in `Alive`: the socket is gone (OS proof) →
    /// `Idle`, first waiter → `Establish`, the rest wait.
    #[test]
    fn probe_no_master_in_alive_drops_to_idle() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        let token = gate.probe_due(T0).expect("probe due");
        gate.probe_result(token, ProbeOutcome::Ok { master_pid: 8 }, T0 + 1);
        // Re-verify a stale proof, then report that the socket vanished.
        gate.acquire(attempt(2), T0 + 1 + 30_000);
        let token = gate
            .probe_due(T0 + 1 + 30_000)
            .expect("probe due after staleness");
        let decisions = gate.probe_result(token, ProbeOutcome::NoMaster, T0 + 1 + 30_100);
        assert_eq!(decisions, vec![(attempt(2), Decision::Establish)]);
        assert_eq!(
            gate.state(),
            GateState::Establishing {
                holder: attempt(2),
                since: T0 + 1 + 30_100
            }
        );
    }

    /// §E `probe` `Inconclusive`: no conclusion, no change; a new probe may be
    /// issued later.
    #[test]
    fn probe_inconclusive_changes_nothing() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        gate.exited(attempt(1), T0 + 10);
        let before = gate.state();
        let token = gate.probe_due(T0 + 10).expect("probe due");
        assert!(
            gate.probe_result(token, ProbeOutcome::Inconclusive, T0 + 11)
                .is_empty()
        );
        assert_eq!(gate.state(), before);
        // The in-flight slot was freed, so a probe is possible again once
        // `probe_every` passed.
        assert!(gate.probe_due(T0 + 10 + 300).is_some());
    }

    /// Versioning: a token issued before a state change is stale and its
    /// result is rejected whole (but it still frees the in-flight slot).
    #[test]
    fn stale_token_is_rejected_after_state_change() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        let token = gate.probe_due(T0).expect("probe due");
        // The holder exits in the meantime: version moves on.
        gate.exited(attempt(1), T0 + 10);
        assert!(
            gate.probe_result(token, ProbeOutcome::Ok { master_pid: 3 }, T0 + 11)
                .is_empty()
        );
        assert!(matches!(gate.state(), GateState::Verifying { .. }));
        // The slot is free again; a fresh probe (new version) works.
        let token = gate.probe_due(T0 + 310).expect("probe due again");
        let decisions = gate.probe_result(token, ProbeOutcome::Ok { master_pid: 3 }, T0 + 320);
        assert!(decisions.is_empty());
        assert!(matches!(gate.state(), GateState::Alive { .. }));
    }

    /// At most one probe in flight; none outside `Establishing`/`Verifying`;
    /// none before `probe_every` has passed since the last issue.
    #[test]
    fn probe_due_respects_in_flight_interval_and_states() {
        let mut gate = gate();
        assert!(gate.probe_due(T0).is_none()); // Idle
        gate.acquire(attempt(1), T0);
        let token = gate.probe_due(T0).expect("probe due in establishing");
        assert!(gate.probe_due(T0 + 1).is_none()); // in flight
        gate.probe_result(token, ProbeOutcome::Ok { master_pid: 2 }, T0 + 2);
        assert!(gate.probe_due(T0 + 3).is_none()); // Alive
        gate.shutdown();
        assert!(gate.probe_due(T0 + 4).is_none()); // ShuttingDown
    }

    /// §E `tick`: waiters older than `max_wait` → `Ungated`, removed from the
    /// queue; nobody remains once `now >= since + max_wait`.
    #[test]
    fn tick_releases_overdue_waiters_as_ungated() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        gate.acquire(attempt(2), T0 + 100);
        gate.acquire(attempt(3), T0 + 200);
        // Just before the limit: the first waiter is `max_wait - 1` ms old.
        let decisions = gate.tick(T0 + 100 + 30_000 - 1);
        assert!(decisions.is_empty());
        assert_eq!(gate.waiting(), vec![attempt(2), attempt(3)]);
        // At `since + max_wait` the oldest is released…
        let decisions = gate.tick(T0 + 100 + 30_000);
        assert_eq!(decisions, vec![(attempt(2), Decision::Ungated)]);
        assert_eq!(gate.waiting(), vec![attempt(3)]);
        // …and nobody waits past their own deadline.
        let decisions = gate.tick(T0 + 200 + 30_000);
        assert_eq!(decisions, vec![(attempt(3), Decision::Ungated)]);
        assert!(gate.waiting().is_empty());
        // The state itself is untouched: a timeout is not evidence of death.
        assert!(matches!(gate.state(), GateState::Establishing { .. }));
    }

    /// C3: a `Verifying` with a persistently `Inconclusive` probe does not
    /// hold the gate past `max_wait`: the first waiter is promoted to
    /// `Establish`, the rest keep waiting (FIFO); before the limit nothing
    /// changes.
    #[test]
    fn tick_verifying_past_max_wait_promotes_the_first_waiter() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        gate.exited(attempt(1), T0 + 10);
        gate.acquire(attempt(2), T0 + 11);
        gate.acquire(attempt(3), T0 + 12);
        // An inconclusive probe is no evidence either way; the gate stays
        // verifying, and before `max_wait` no waiter is promoted.
        let token = gate.probe_due(T0 + 11).expect("probe due");
        assert!(
            gate.probe_result(token, ProbeOutcome::Inconclusive, T0 + 12)
                .is_empty()
        );
        let decisions = gate.tick(T0 + 10 + 30_000 - 1);
        assert!(decisions.is_empty(), "before the limit nothing changes");
        assert!(matches!(gate.state(), GateState::Verifying { .. }));
        // At the limit: like `NoMaster` — the first waiter establishes, the
        // rest keep waiting in queue order.
        let decisions = gate.tick(T0 + 10 + 30_000);
        assert_eq!(decisions, vec![(attempt(2), Decision::Establish)]);
        assert_eq!(
            gate.state(),
            GateState::Establishing {
                holder: attempt(2),
                since: T0 + 10 + 30_000
            }
        );
        assert_eq!(gate.waiting(), vec![attempt(3)]);
    }

    /// C3 without waiters: the exhausted `Verifying` falls back to `Idle`, and
    /// the next acquire establishes again — the gate never stays blocked.
    #[test]
    fn tick_verifying_past_max_wait_without_waiters_goes_back_to_idle() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        gate.exited(attempt(1), T0 + 10);
        assert!(matches!(gate.state(), GateState::Verifying { .. }));
        let decisions = gate.tick(T0 + 10 + 30_000);
        assert!(decisions.is_empty());
        assert_eq!(gate.state(), GateState::Idle);
        assert_eq!(
            gate.acquire(attempt(2), T0 + 10 + 30_001),
            Decision::Establish
        );
    }

    /// §E `shutdown`: waiting attempts → `Refused` in FIFO order; afterwards
    /// every `acquire` is refused too.
    #[test]
    fn shutdown_refuses_waiters_and_later_starts() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        gate.acquire(attempt(2), T0 + 1);
        gate.acquire(attempt(3), T0 + 2);
        let decisions = gate.shutdown();
        assert_eq!(
            decisions,
            vec![
                (attempt(2), Decision::Refused),
                (attempt(3), Decision::Refused)
            ]
        );
        assert_eq!(gate.state(), GateState::ShuttingDown);
        assert!(gate.waiting().is_empty());
        assert_eq!(gate.acquire(attempt(4), T0 + 3), Decision::Refused);
    }

    /// FIFO across repeated cycles: with three waiters, promotions happen in
    /// strict queue order, one establisher at a time.
    #[test]
    fn fifo_order_is_kept_across_cycles() {
        let mut gate = gate();
        gate.acquire(attempt(1), T0);
        gate.acquire(attempt(2), T0 + 1);
        gate.acquire(attempt(3), T0 + 2);
        gate.acquire(attempt(4), T0 + 3);
        assert_eq!(gate.waiting(), vec![attempt(2), attempt(3), attempt(4)]);

        // The holder finishes logging in; the probe proves the master and the
        // whole queue is let through in order.
        gate.exited(attempt(1), T0 + 10);
        let token = gate.probe_due(T0 + 10).expect("probe due");
        let decisions = gate.probe_result(token, ProbeOutcome::Ok { master_pid: 11 }, T0 + 11);
        assert_eq!(
            decisions,
            vec![
                (attempt(2), Decision::Client),
                (attempt(3), Decision::Client),
                (attempt(4), Decision::Client)
            ]
        );

        // A new race: the proof goes stale and then turns out empty. The only
        // waiter becomes the establishing holder, in queue order.
        gate.acquire(attempt(5), T0 + 11 + 30_000);
        let token = gate
            .probe_due(T0 + 11 + 30_000)
            .expect("probe due after staleness");
        gate.probe_result(token, ProbeOutcome::NoMaster, T0 + 11 + 30_100);
        assert_eq!(
            gate.state(),
            GateState::Establishing {
                holder: attempt(5),
                since: T0 + 11 + 30_100
            }
        );
        assert!(gate.waiting().is_empty());
    }
}
