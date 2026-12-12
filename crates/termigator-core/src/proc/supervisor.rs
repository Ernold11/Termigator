//! Supervisor: an explicit registry and lifecycle tracker for SSH process attempts.
//!
//! One [`Supervisor`] owns the whole lifecycle of *attempts* — one terminal session, one
//! transfer, one helper invocation — and reports what happened to a single consumer over
//! one FIFO channel. It is plain core logic: no Qt, no app-layer types, no globals; it is
//! created explicitly and shared as `Arc<Supervisor>`.
//!
//! # State machine
//!
//! A whole supervisor is either open or closed by [`Supervisor::shutdown`]. Each attempt
//! (`begin` → … → final event) walks an explicit, minimal lifecycle:
//!
//! ```text
//! Armed --spawned--> Running --exited--> (removed)
//!   |                   |
//!   +---spawn_failed----+----> (removed)
//!   |
//!   +---withdrawn------------> (removed)
//! ```
//!
//! * [`Supervisor::spawned`] and [`Supervisor::spawn_failed`] are mutually exclusive for
//!   one `Armed` attempt: whichever arrives first resolves the spawn, the other becomes a
//!   no-op.
//! * [`Supervisor::cancelled`] is a one-shot signal, not a state transition: it emits
//!   `AttemptCancelled` at most once and leaves the entry in `Armed`/`Running`. Only
//!   `spawn_failed`, `withdrawn`, `exited` or the shutdown sweep resolve an attempt,
//!   because neither a cancel nor a foreground exit is evidence that a ControlMaster died.
//! * A resolved attempt (`spawn_failed`, `withdrawn`, `exited` or the shutdown sweep) is
//!   removed from the registry; an unknown attempt id is treated as resolved, so every
//!   late call on it is a no-op. Ids are never re-used, so a removed id can never come
//!   back.
//! * [`Supervisor::shutdown`] resolves every still-open entry with at most one
//!   `AttemptUnresolved` each and removes them all; it never waits for, kills or reaps
//!   anything, and produces no death evidence. After the sweep it detaches the event
//!   sender, so the channel is closed from the supervisor's side: the consumer still
//!   receives everything enqueued so far, and then sees `Disconnected` once the queue
//!   drains.
//!
//! # Events
//!
//! Every emitted [`SupEvent`] carries the `attempt` and a per-attempt monotonic
//! `event_seq` starting at 1. Validation, sequence allocation and `Sender::send` all
//! happen inside one critical section guarded by a single mutex, so event order on the
//! channel equals the order of state decisions, and a consumer can never observe a gap:
//! if it sees `event_seq n + 1` it has already seen (or enqueued before) `n`. A consumer
//! that tracks a high-water mark may therefore use a gap (`seq > mark + 1`) purely as a
//! diagnostic violation report; it must never wait for a missing number or guess state
//! from it.
//!
//! `send` succeeding means only that the event was enqueued; an error means the receiver
//! was dropped and the event is lost. Send errors are counted in
//! [`Supervisor::undelivered`] and change nothing else — no panic, no state change, and
//! no conclusion about any process's liveness.
//!
//! # PIDs
//!
//! [`Entry`] keeps two strictly separate pid fields: `observed_process_pid` (the process
//! actually started and observed by the owner's `Child`) and `master_pid` (the real
//! ControlMaster process). In this stage `master_pid` stays `None` always: with
//! ControlPersist, ssh forks the real master out of the foreground process, so no
//! observed pid may ever be treated as the master pid. Nothing in this module copies one
//! into the other.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

/// The supervisor tracking one spawned attempt ([`Supervisor::Supervised`]): the
/// supervisor, the attempt id from its `begin`, and how the caller classifies the
/// observed process. Lives here because both callers — the transfer worker
/// ([`crate::proc::transfer`]) and the as-user shell ([`crate::remote::as_user`]) —
/// report their lifecycle the same way (`spawned`/`spawn_failed`, then one real
/// `exited`), and neither may define its own attempt vocabulary.
pub struct Supervised {
    pub supervisor: Arc<Supervisor>,
    pub attempt: AttemptId,
    pub observed: Observed,
}

/// Neutral identifier of one tracked attempt. A pure registry id: unique per
/// [`Supervisor`], allocated by [`Supervisor::begin`], never re-used, and carrying no
/// meaning beyond this supervisor (in particular none of the app-layer gate semantics).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AttemptId(u64);

impl AttemptId {
    /// Wraps a raw number into an id. Only for interop (logs, external registries);
    /// live attempts get their ids from [`Supervisor::begin`].
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Per-attempt sequence number of a lifecycle event. Starts at 1 and grows by one with
/// every event the supervisor emits for that attempt, under the same lock that performs
/// the state transition, so a consumer can never see a gap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EventSeq(u64);

impl EventSeq {
    const fn first() -> Self {
        Self(1)
    }

    fn next(self) -> Self {
        Self(self.0 + 1)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

/// The intended class of an SSH-based attempt, chosen by the caller at `begin`. Pure
/// bookkeeping for diagnostics; it never changes the transition rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SshClass {
    /// An interactive ssh session (a terminal).
    Session,
    /// An ssh invocation running with ControlPersist: ssh may fork the real master out
    /// of the foreground process, so the observed process is not the master.
    ControlPersist,
    /// A one-shot helper over ssh (a remote command, `scp`, `sftp`, …).
    Helper,
    /// A terminal process that is not a managed SSH attempt: a local shell, mosh (its ssh
    /// runs only for the handshake, inside mosh), an RDP/VNC-over-SSH-gateway script,
    /// telnet/serial, or an arbitrary favorite command. Bookkeeping only; the transition
    /// rules never depend on the class.
    Local,
}

/// What the owner's `Child` actually points at, as reported at `spawned`. An observation
/// about the foreground process only; it is never a statement about a ControlMaster pid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observed {
    /// The observed process is the plain foreground ssh itself.
    Foreground,
    /// The observed process runs with ControlPersist: the real master may be a forked
    /// child, so this pid says nothing about the master.
    ControlPersistForeground,
    /// The observed process is a shell wrapper (`bash -lc <cmd>`): the interesting work
    /// (an ssh, a client, a tunnel) may be a child of it, but this pid identifies only the
    /// wrapper — never an ssh, and never a ControlMaster. Whether bash eventually `exec`s
    /// the command away is its own business and is not predicted here.
    ShellWrapper,
}

/// Lifecycle state of one open attempt. A resolved attempt (`spawn_failed`, `exited`,
/// the shutdown sweep) is removed from the registry instead of moving to a final state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryState {
    /// Registered by `begin`, waiting for the spawn outcome.
    Armed,
    /// The observed process was started and is tracked.
    Running,
}

/// One tracked attempt. Created and mutated only by the supervisor; read accessors are
/// for diagnostics and tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    class: SshClass,
    state: EntryState,
    /// PID of the process actually started and observed by the owner's `Child`.
    observed_process_pid: Option<u32>,
    /// PID of the real ControlMaster process. Always `None` in this stage: no observed
    /// pid is ever promoted to it, because ControlPersist forks the real master away
    /// from the observed foreground process.
    master_pid: Option<u32>,
    /// Set by the first `cancelled`; cancel is a signal, not a resolution.
    cancelled: bool,
    /// Sequence the next event of this attempt gets.
    next_seq: EventSeq,
}

impl Entry {
    /// The class chosen at `begin`.
    pub fn class(&self) -> SshClass {
        self.class
    }

    /// Current lifecycle state.
    pub fn state(&self) -> EntryState {
        self.state
    }

    /// PID of the observed process, if one was reported by `spawned`.
    pub fn observed_process_pid(&self) -> Option<u32> {
        self.observed_process_pid
    }

    /// PID of the real ControlMaster process; always `None` in this stage.
    pub fn master_pid(&self) -> Option<u32> {
        self.master_pid
    }

    /// Whether `cancelled` was signalled for this attempt.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled
    }
}

/// A lifecycle event. Emitted in FIFO order under the supervisor's single lock; order on
/// the channel equals the order of the state decisions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupEvent {
    /// The attempt's observed process was started (`Armed → Running`).
    AttemptSpawned {
        attempt: AttemptId,
        event_seq: EventSeq,
        observed_process_pid: Option<u32>,
        observed: Observed,
    },
    /// The attempt failed to spawn; the entry is removed.
    AttemptSpawnFailed {
        attempt: AttemptId,
        event_seq: EventSeq,
    },
    /// Cancellation was signalled; the attempt stays open until its real outcome.
    AttemptCancelled {
        attempt: AttemptId,
        event_seq: EventSeq,
    },
    /// The attempt gave up before its process was started (`Armed` only); the entry is
    /// removed. Nothing was spawned, so this says nothing about any process or master.
    AttemptWithdrawn {
        attempt: AttemptId,
        event_seq: EventSeq,
    },
    /// The observed process exited; the entry is removed.
    AttemptExited {
        attempt: AttemptId,
        event_seq: EventSeq,
        /// Exit code as reported by the observer: the exit code, `128 + signal` for a
        /// signal death, or `-1` when unknown. The supervisor never interprets it.
        status: i32,
    },
    /// The supervisor stopped tracking the attempt in the shutdown sweep. This is *not*
    /// evidence that the process or a ControlMaster died: nothing was waited for,
    /// killed or reaped. No further events follow for this attempt.
    AttemptUnresolved {
        attempt: AttemptId,
        event_seq: EventSeq,
    },
}

/// The supervisor's guarded state: everything the single mutex protects.
struct SupState {
    /// Next raw attempt id; ids start at 1 and are never re-used.
    next_attempt: u64,
    entries: BTreeMap<AttemptId, Entry>,
    /// `send` errors only: the receiver was gone and the event was lost.
    undelivered: u64,
    /// Set once by `shutdown`; rejects new attempts for good.
    shutting_down: bool,
    /// The one shared sender, never cloned. Detached (`None`) by `shutdown` after the
    /// final sweep, which closes the channel: en-queued events stay receivable, and the
    /// consumer sees `Disconnected` after the last one. While it is `None` an emit is a
    /// plain no-op — never a panic, never a lost-event count.
    sender: Option<Sender<SupEvent>>,
    /// The single consumer's receiver, handed out exactly once.
    receiver: Option<Receiver<SupEvent>>,
}

impl SupState {
    fn new(sender: Sender<SupEvent>, receiver: Receiver<SupEvent>) -> Self {
        Self {
            next_attempt: 1,
            entries: BTreeMap::new(),
            undelivered: 0,
            shutting_down: false,
            sender: Some(sender),
            receiver: Some(receiver),
        }
    }

    /// Allocates nothing itself: `event` already carries its sequence. Enqueues `event`
    /// and counts a lost event. Must run under the lock, so enqueue order equals the
    /// order of the state decisions. With a detached sender (after `shutdown`) this is
    /// a no-op: the channel is closed by design then, so the detached sender must not
    /// count as a lost event.
    fn emit(&mut self, event: SupEvent) {
        if let Some(sender) = &self.sender
            && sender.send(event).is_err()
        {
            self.undelivered += 1;
        }
    }
}

/// Registry and lifecycle tracker for SSH process attempts. Thread-safe
/// (`Send + Sync`); shared as `Arc<Supervisor>` by its users. Created explicitly; there
/// are no globals or singletons here.
pub struct Supervisor {
    inner: Mutex<SupState>,
}

impl Supervisor {
    /// Creates an empty supervisor with its event channel.
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            inner: Mutex::new(SupState::new(sender, receiver)),
        }
    }

    /// Hands the event receiver to its single consumer, exactly once. The first call
    /// returns `Some`; every later call returns `None` — there is no second consumer and
    /// no re-clone. Receiving then needs no lock and runs at the consumer's own pace.
    pub fn take_receiver(&self) -> Option<Receiver<SupEvent>> {
        self.locked().receiver.take()
    }

    /// Registers a new attempt in `Armed` state and returns its id. Rejected (`None`)
    /// after [`shutdown`](Self::shutdown) has started. Emits nothing: events start with
    /// the spawn outcome or an explicit cancel.
    pub fn begin(&self, class: SshClass) -> Option<AttemptId> {
        let mut state = self.locked();
        if state.shutting_down {
            return None;
        }
        let attempt = AttemptId(state.next_attempt);
        state.next_attempt += 1;
        state.entries.insert(
            attempt,
            Entry {
                class,
                state: EntryState::Armed,
                observed_process_pid: None,
                master_pid: None,
                cancelled: false,
                next_seq: EventSeq::first(),
            },
        );
        Some(attempt)
    }

    /// The observed process was started (`Armed → Running`). Records the observed pid
    /// (never as a master pid) and emits one `AttemptSpawned`. Mutually exclusive with
    /// [`spawn_failed`](Self::spawn_failed); a duplicate or a late call on a
    /// non-`Armed` entry is a no-op and emits nothing.
    pub fn spawned(
        &self,
        attempt: AttemptId,
        observed_process_pid: Option<u32>,
        observed: Observed,
    ) {
        let mut state = self.locked();
        if let Some(entry) = state.entries.get_mut(&attempt)
            && entry.state == EntryState::Armed
        {
            entry.state = EntryState::Running;
            entry.observed_process_pid = observed_process_pid;
            let event_seq = entry.next_seq;
            entry.next_seq = event_seq.next();
            state.emit(SupEvent::AttemptSpawned {
                attempt,
                event_seq,
                observed_process_pid,
                observed,
            });
        }
    }

    /// The spawn failed: the attempt is resolved, the entry is removed. Mutually
    /// exclusive with [`spawned`](Self::spawned); a duplicate or a call on a non-`Armed`
    /// entry is a no-op and emits nothing.
    pub fn spawn_failed(&self, attempt: AttemptId) {
        let mut state = self.locked();
        if let Some(entry) = state.entries.get_mut(&attempt)
            && entry.state == EntryState::Armed
        {
            let event_seq = entry.next_seq;
            entry.next_seq = event_seq.next();
            state.emit(SupEvent::AttemptSpawnFailed { attempt, event_seq });
            state.entries.remove(&attempt);
        }
    }

    /// Signals cancellation. A one-shot notification, not a resolution: the first call
    /// on an open (`Armed` or `Running`) entry emits one `AttemptCancelled` and marks it
    /// cancelled; the entry stays open for its real outcome, because neither a cancel
    /// nor anything derived from it is evidence that a process or ControlMaster died.
    /// Repeated calls, calls after the real outcome and calls on unknown attempts are
    /// no-ops.
    pub fn cancelled(&self, attempt: AttemptId) {
        let mut state = self.locked();
        if let Some(entry) = state.entries.get_mut(&attempt)
            && !entry.cancelled
        {
            entry.cancelled = true;
            let event_seq = entry.next_seq;
            entry.next_seq = event_seq.next();
            state.emit(SupEvent::AttemptCancelled { attempt, event_seq });
        }
    }

    /// The attempt gave up before spawning (`Armed` only): the entry is removed and one
    /// `AttemptWithdrawn` is emitted. A call on a spawned, resolved or unknown attempt is
    /// a no-op and emits nothing.
    pub fn withdrawn(&self, attempt: AttemptId) {
        let mut state = self.locked();
        if let Some(entry) = state.entries.get_mut(&attempt)
            && entry.state == EntryState::Armed
        {
            let event_seq = entry.next_seq;
            entry.next_seq = event_seq.next();
            state.emit(SupEvent::AttemptWithdrawn { attempt, event_seq });
            state.entries.remove(&attempt);
        }
    }

    /// The observed process exited: the attempt is resolved and the entry removed, and
    /// one `AttemptExited` is emitted. The status is carried verbatim and never
    /// interpreted. A duplicate is a no-op; a call on an `Armed` entry (nothing was
    /// spawned, so nothing can have exited) is a no-op and emits nothing.
    pub fn exited(&self, attempt: AttemptId, status: i32) {
        let mut state = self.locked();
        if let Some(entry) = state.entries.get_mut(&attempt)
            && entry.state == EntryState::Running
        {
            let event_seq = entry.next_seq;
            entry.next_seq = event_seq.next();
            state.emit(SupEvent::AttemptExited {
                attempt,
                event_seq,
                status,
            });
            state.entries.remove(&attempt);
        }
    }

    /// Closes the supervisor and then its event channel. Atomically — in one critical
    /// section — rejects new [`begin`](Self::begin) calls and sweeps the still-open
    /// entries (`Armed` and `Running`, including cancelled ones whose real outcome never
    /// arrived): each gets at most one `AttemptUnresolved` and is removed from the
    /// registry. This only ends *tracking*: it never waits for, kills or reaps a process,
    /// never inspects one, and is no evidence of any process's death. No further events
    /// follow for a swept attempt.
    ///
    /// Only after the sweep is the sender detached (`Sender::take`), so every
    /// `AttemptUnresolved` is enqueued before the channel closes — the strict order is
    /// *unresolved events first, disconnect second*. The consumer keeps receiving
    /// everything enqueued so far; once the queue drains, it sees `Disconnected`. This
    /// call never waits for the receiver or for any process.
    ///
    /// The detached sender itself is not a send error: it never counts in
    /// [`undelivered`](Self::undelivered), which only counts real `send() == Err` results.
    /// Calling `shutdown` again is a no-op and emits no further events; after the detach,
    /// every emit path is a silent no-op instead of a panic or a lost event.
    pub fn shutdown(&self) {
        let mut state = self.locked();
        if state.shutting_down {
            return;
        }
        state.shutting_down = true;

        // Sweep first: take every open entry (only these remain — resolved ones are
        // removed as they resolve) and build its final event, in id order, without
        // sending anything yet.
        let open = std::mem::take(&mut state.entries);
        let unresolved: Vec<(AttemptId, EventSeq)> = open
            .iter()
            .map(|(attempt, entry)| (*attempt, entry.next_seq))
            .collect();
        // Then enqueue the final events, still under the same lock, in the same order.
        for (attempt, event_seq) in unresolved {
            state.emit(SupEvent::AttemptUnresolved { attempt, event_seq });
        }
        // Last: detach the sender, which closes the channel for everything emitted
        // after this point. The queued events above stay receivable until drained.
        state.sender.take();
    }

    /// Snapshot of one entry, for diagnostics; `None` for unknown or already resolved
    /// attempts (a resolved entry is removed, and ids are never re-used).
    pub fn entry(&self, attempt: AttemptId) -> Option<Entry> {
        self.locked().entries.get(&attempt).cloned()
    }

    /// How many events were lost because the receiver was already dropped. Send errors
    /// only — never a statement about any process.
    pub fn undelivered(&self) -> u64 {
        self.locked().undelivered
    }

    /// Locks the state, recovering from a poisoned lock by taking the (still
    /// consistent, as every critical section leaves it) inner state.
    fn locked(&self) -> std::sync::MutexGuard<'_, SupState> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Default for Supervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for Supervisor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.locked();
        f.debug_struct("Supervisor")
            .field("shutting_down", &state.shutting_down)
            .field("channel_open", &state.sender.is_some())
            .field("attempts", &state.entries.len())
            .field("undelivered", &state.undelivered)
            .field("receiver_taken", &state.receiver.is_none())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::mpsc::TryRecvError;

    fn attempt(id: u64) -> AttemptId {
        AttemptId::new(id)
    }

    fn drain(rx: &Receiver<SupEvent>) -> Vec<SupEvent> {
        rx.try_iter().collect()
    }

    fn seq(event: &SupEvent) -> u64 {
        match *event {
            SupEvent::AttemptSpawned { event_seq, .. }
            | SupEvent::AttemptSpawnFailed { event_seq, .. }
            | SupEvent::AttemptCancelled { event_seq, .. }
            | SupEvent::AttemptWithdrawn { event_seq, .. }
            | SupEvent::AttemptExited { event_seq, .. }
            | SupEvent::AttemptUnresolved { event_seq, .. } => event_seq.get(),
        }
    }

    fn attempt_of(event: &SupEvent) -> AttemptId {
        match *event {
            SupEvent::AttemptSpawned { attempt, .. }
            | SupEvent::AttemptSpawnFailed { attempt, .. }
            | SupEvent::AttemptCancelled { attempt, .. }
            | SupEvent::AttemptWithdrawn { attempt, .. }
            | SupEvent::AttemptExited { attempt, .. }
            | SupEvent::AttemptUnresolved { attempt, .. } => attempt,
        }
    }

    fn spawned_pid(event: &SupEvent) -> Option<u32> {
        match *event {
            SupEvent::AttemptSpawned {
                observed_process_pid,
                ..
            } => observed_process_pid,
            _ => None,
        }
    }

    fn exit_status(event: &SupEvent) -> Option<i32> {
        match *event {
            SupEvent::AttemptExited { status, .. } => Some(status),
            _ => None,
        }
    }

    #[test]
    fn begin_creates_armed_and_unique_ids() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("first begin");
        let b = sup.begin(SshClass::Helper).expect("second begin");
        assert_ne!(a, b);
        assert_eq!(a, attempt(1));
        assert_eq!(b, attempt(2));
        assert_eq!(sup.entry(a).map(|e| e.state()), Some(EntryState::Armed));
        assert_eq!(sup.entry(b).map(|e| e.class()), Some(SshClass::Helper));
        assert!(drain(&rx).is_empty(), "begin emits nothing");
    }

    #[test]
    fn spawned_emits_once_with_observed_pid() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.spawned(a, Some(4242), Observed::Foreground);
        let events = drain(&rx);
        assert_eq!(events.len(), 1);
        assert_eq!(attempt_of(&events[0]), a);
        assert_eq!(spawned_pid(&events[0]), Some(4242));
        assert_eq!(seq(&events[0]), 1);
        let entry = sup.entry(a).expect("entry");
        assert_eq!(entry.state(), EntryState::Running);
        assert_eq!(entry.observed_process_pid(), Some(4242));
    }

    #[test]
    fn spawn_failed_emits_and_terminals() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::ControlPersist).expect("begin");
        sup.spawn_failed(a);
        let events = drain(&rx);
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], SupEvent::AttemptSpawnFailed { .. }));
        assert_eq!(seq(&events[0]), 1);
        assert!(sup.entry(a).is_none(), "resolved attempt is removed");
    }

    #[test]
    fn spawned_and_spawn_failed_are_mutually_exclusive() {
        // `spawned` first: the later `spawn_failed` must be ignored.
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.spawned(a, Some(7), Observed::Foreground);
        sup.spawn_failed(a);
        sup.spawn_failed(a);
        let events = drain(&rx);
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], SupEvent::AttemptSpawned { .. }));
        assert_eq!(sup.entry(a).map(|e| e.state()), Some(EntryState::Running));

        // `spawn_failed` first: the later `spawned` must be ignored.
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.spawn_failed(a);
        sup.spawned(a, Some(7), Observed::Foreground);
        sup.spawned(a, Some(7), Observed::Foreground);
        let events = drain(&rx);
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], SupEvent::AttemptSpawnFailed { .. }));
        assert!(sup.entry(a).is_none(), "resolved attempt is removed");
    }

    #[test]
    fn duplicate_spawned_emits_nothing_more() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.spawned(a, Some(1), Observed::Foreground);
        sup.spawned(a, Some(1), Observed::Foreground);
        sup.spawned(a, Some(2), Observed::ControlPersistForeground);
        let events = drain(&rx);
        assert_eq!(events.len(), 1);
        assert_eq!(spawned_pid(&events[0]), Some(1));
        assert_eq!(
            sup.entry(a).map(|e| e.observed_process_pid()),
            Some(Some(1))
        );
    }

    #[test]
    fn duplicate_spawn_failed_emits_nothing_more() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.spawn_failed(a);
        sup.spawn_failed(a);
        sup.spawn_failed(a);
        assert_eq!(drain(&rx).len(), 1);
    }

    #[test]
    fn cancelled_emits_at_most_once() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.cancelled(a);
        sup.cancelled(a);
        sup.cancelled(a);
        let events = drain(&rx);
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], SupEvent::AttemptCancelled { .. }));
        assert!(sup.entry(a).expect("entry").is_cancelled());
        // A repeated cancel after the real outcome is a no-op too.
        sup.spawned(a, Some(9), Observed::Foreground);
        sup.exited(a, 0);
        sup.cancelled(a);
        assert_eq!(drain(&rx).len(), 2, "spawned + exited, no second cancel");
        assert!(sup.entry(a).is_none(), "resolved attempt is removed");
    }

    #[test]
    fn withdrawn_removes_an_armed_attempt() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.withdrawn(a);
        let events = drain(&rx);
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], SupEvent::AttemptWithdrawn { .. }));
        assert_eq!(attempt_of(&events[0]), a);
        assert_eq!(seq(&events[0]), EventSeq::first().get());
        assert!(sup.entry(a).is_none(), "withdrawn attempt is removed");
        // A second withdraw, and any later lifecycle call, emit nothing.
        sup.withdrawn(a);
        sup.spawned(a, Some(7), Observed::Foreground);
        sup.exited(a, 0);
        assert!(drain(&rx).is_empty(), "late calls emit nothing");
    }

    #[test]
    fn withdrawn_after_cancel_keeps_sequence() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.cancelled(a);
        sup.withdrawn(a);
        let events = drain(&rx);
        assert_eq!(events.len(), 2, "cancelled + withdrawn");
        assert!(matches!(events[0], SupEvent::AttemptCancelled { .. }));
        assert!(matches!(events[1], SupEvent::AttemptWithdrawn { .. }));
        assert_eq!(seq(&events[1]), seq(&events[0]) + 1, "sequence continues");
        assert!(sup.entry(a).is_none(), "withdrawn attempt is removed");
    }

    #[test]
    fn withdrawn_is_a_no_op_on_a_running_attempt() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.spawned(a, Some(7), Observed::Foreground);
        sup.withdrawn(a);
        let events = drain(&rx);
        assert_eq!(events.len(), 1, "only the spawned event");
        assert!(matches!(events[0], SupEvent::AttemptSpawned { .. }));
        let entry = sup.entry(a).expect("entry still present");
        assert_eq!(entry.state(), EntryState::Running);
    }

    #[test]
    fn withdrawn_unknown_attempt_is_a_no_op() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.withdrawn(a);
        sup.withdrawn(a); // removed by the first call: unknown now
        let events = drain(&rx);
        assert_eq!(events.len(), 1, "only the first withdrawn");
        assert!(matches!(events[0], SupEvent::AttemptWithdrawn { .. }));
    }

    #[test]
    fn exited_resolves_running() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Helper).expect("begin");
        sup.spawned(a, Some(31), Observed::Foreground);
        sup.exited(a, 0);
        let events = drain(&rx);
        assert_eq!(events.len(), 2);
        assert_eq!(exit_status(&events[1]), Some(0));
        assert!(sup.entry(a).is_none(), "resolved attempt is removed");
    }

    #[test]
    fn duplicate_exited_emits_nothing_more() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.spawned(a, Some(5), Observed::Foreground);
        sup.exited(a, 3);
        sup.exited(a, 3);
        sup.exited(a, -1);
        let events = drain(&rx);
        assert_eq!(events.len(), 2, "spawned + one exited");
        assert_eq!(exit_status(&events[1]), Some(3));
    }

    #[test]
    fn cancel_exited_race_follows_mutex_order() {
        // Cancel wins the lock: it signals first, and the real exit still resolves.
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.spawned(a, Some(11), Observed::Foreground);
        sup.cancelled(a);
        sup.exited(a, 1);
        let events = drain(&rx);
        assert_eq!(events.len(), 3, "spawned, cancelled, exited");
        assert!(matches!(events[1], SupEvent::AttemptCancelled { .. }));
        assert!(matches!(events[2], SupEvent::AttemptExited { .. }));
        assert!(sup.entry(a).is_none(), "resolved attempt is removed");

        // Exit wins the lock: the entry is gone, the late cancel is a no-op.
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.spawned(a, Some(11), Observed::Foreground);
        sup.exited(a, 1);
        sup.cancelled(a);
        let events = drain(&rx);
        assert_eq!(events.len(), 2, "spawned, exited, no cancel");
        assert!(matches!(events[1], SupEvent::AttemptExited { .. }));
    }

    #[test]
    fn late_events_after_terminal_change_nothing() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.spawn_failed(a);
        sup.exited(a, 0);
        sup.spawned(a, Some(2), Observed::Foreground);
        sup.cancelled(a);
        sup.spawn_failed(a);
        let events = drain(&rx);
        assert_eq!(events.len(), 1, "only the spawn failure");
        assert!(matches!(events[0], SupEvent::AttemptSpawnFailed { .. }));
        assert!(sup.entry(a).is_none(), "resolved attempt is removed");
    }

    #[test]
    fn shutdown_resolves_each_open_entry_once() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let running = sup.begin(SshClass::Session).expect("begin");
        sup.spawned(running, Some(1), Observed::Foreground);
        let armed = sup.begin(SshClass::Helper).expect("begin");
        let exited = sup.begin(SshClass::Helper).expect("begin");
        sup.spawned(exited, Some(2), Observed::Foreground);
        sup.exited(exited, 0);
        assert_eq!(drain(&rx).len(), 3, "spawned, spawned, exited");

        sup.shutdown();
        let events = drain(&rx);
        assert_eq!(events.len(), 2, "one unresolved per open entry");
        for event in &events {
            assert!(matches!(event, SupEvent::AttemptUnresolved { .. }));
            assert_ne!(attempt_of(event), exited, "resolved entry stays silent");
        }
        for attempt in [running, armed, exited] {
            assert!(sup.entry(attempt).is_none(), "{attempt:?} is removed");
        }
    }

    #[test]
    fn shutdown_is_idempotent() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.shutdown();
        sup.shutdown();
        sup.shutdown();
        let events = drain(&rx);
        assert_eq!(events.len(), 1, "exactly one unresolved");
        assert!(matches!(events[0], SupEvent::AttemptUnresolved { .. }));
        assert!(sup.entry(a).is_none(), "swept attempt is removed");
    }

    #[test]
    fn begin_after_shutdown_is_rejected() {
        let sup = Supervisor::new();
        sup.shutdown();
        assert!(sup.begin(SshClass::Session).is_none());
        assert!(sup.begin(SshClass::ControlPersist).is_none());
    }

    #[test]
    fn master_pid_stays_none() {
        let sup = Supervisor::new();
        let a = sup.begin(SshClass::ControlPersist).expect("begin");
        sup.spawned(a, Some(999), Observed::ControlPersistForeground);
        let entry = sup.entry(a).expect("entry");
        assert_eq!(entry.observed_process_pid(), Some(999));
        assert_eq!(entry.master_pid(), None);
        sup.exited(a, 0);
    }

    #[test]
    fn local_class_tracks_like_any_other() {
        // `SshClass::Local` (a terminal that is not a managed SSH attempt) is pure
        // bookkeeping: the same lifecycle, the same transition rules.
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Local).expect("begin");
        sup.spawned(a, Some(88), Observed::ShellWrapper);
        let entry = sup.entry(a).expect("entry");
        assert_eq!(entry.class(), SshClass::Local);
        sup.exited(a, 3);
        let events = drain(&rx);
        assert_eq!(events.len(), 2, "spawned + exited");
        assert_eq!(spawned_pid(&events[0]), Some(88));
        assert_eq!(exit_status(&events[1]), Some(3));
        assert!(sup.entry(a).is_none(), "resolved attempt is removed");
    }

    #[test]
    fn shell_wrapper_observation_is_never_a_master_pid() {
        // A wrapper's pid identifies the wrapper only: recorded as the observed pid, never
        // promoted to `master_pid`, no matter the class.
        let sup = Supervisor::new();
        for class in [
            SshClass::Session,
            SshClass::ControlPersist,
            SshClass::Helper,
            SshClass::Local,
        ] {
            let a = sup.begin(class).expect("begin");
            sup.spawned(a, Some(77), Observed::ShellWrapper);
            let entry = sup.entry(a).expect("entry");
            assert_eq!(entry.observed_process_pid(), Some(77), "{class:?}");
            assert_eq!(entry.master_pid(), None, "{class:?}");
        }
    }

    #[test]
    fn observed_pid_is_never_copied_into_master_pid() {
        let sup = Supervisor::new();
        for class in [
            SshClass::Session,
            SshClass::ControlPersist,
            SshClass::Helper,
        ] {
            let a = sup.begin(class).expect("begin");
            sup.spawned(a, Some(1234), Observed::ControlPersistForeground);
            let entry = sup.entry(a).expect("entry");
            assert_eq!(entry.master_pid(), None, "class {class:?}");
            assert_eq!(entry.observed_process_pid(), Some(1234));
        }
    }

    #[test]
    fn dropped_receiver_counts_undelivered_without_state_damage() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        drop(rx);

        let a = sup.begin(SshClass::Session).expect("begin");
        sup.spawned(a, Some(4), Observed::Foreground);
        assert_eq!(sup.undelivered(), 1, "the spawned event was lost");
        // The transition still happened; the send error changed nothing else.
        assert_eq!(sup.entry(a).map(|e| e.state()), Some(EntryState::Running));
        assert_eq!(
            sup.entry(a).map(|e| e.observed_process_pid()),
            Some(Some(4))
        );

        sup.exited(a, 0);
        sup.spawned(a, Some(4), Observed::Foreground);
        assert_eq!(sup.undelivered(), 2);
        assert!(sup.entry(a).is_none(), "resolved attempt is removed");
    }

    #[test]
    fn event_seq_starts_at_one_and_is_monotonic_per_attempt() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        let b = sup.begin(SshClass::Session).expect("begin");
        sup.cancelled(a);
        sup.spawned(a, Some(1), Observed::Foreground);
        sup.spawned(b, Some(2), Observed::Foreground);
        sup.exited(a, 0);
        sup.cancelled(b);

        let mut per_attempt = BTreeMap::new();
        for event in drain(&rx) {
            let attempt = attempt_of(&event);
            let last = per_attempt.insert(attempt, seq(&event));
            if let Some(previous) = last {
                assert_eq!(seq(&event), previous + 1, "attempt {attempt:?}");
            }
        }
        assert_eq!(
            per_attempt,
            BTreeMap::from([(a, 3), (b, 2)]),
            "each attempt counts from 1"
        );
    }

    #[test]
    fn receive_order_matches_enqueue_order() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.spawned(a, Some(1), Observed::Foreground);
        sup.cancelled(a);
        sup.exited(a, 2);
        let events = drain(&rx);
        assert_eq!(
            events,
            vec![
                SupEvent::AttemptSpawned {
                    attempt: a,
                    event_seq: EventSeq(1),
                    observed_process_pid: Some(1),
                    observed: Observed::Foreground,
                },
                SupEvent::AttemptCancelled {
                    attempt: a,
                    event_seq: EventSeq(2),
                },
                SupEvent::AttemptExited {
                    attempt: a,
                    event_seq: EventSeq(3),
                    status: 2,
                },
            ]
        );
        assert!(matches!(
            rx.try_recv(),
            Err(TryRecvError::Empty | TryRecvError::Disconnected)
        ));
    }

    #[test]
    fn supervisor_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Supervisor>();
    }

    #[test]
    fn receiver_is_handed_out_once() {
        let sup = Supervisor::new();
        assert!(sup.take_receiver().is_some());
        assert!(sup.take_receiver().is_none());
    }

    #[test]
    fn shutdown_emits_unresolved_then_closes_channel() {
        // Requirement 1: unresolved events for open attempts, then a closed channel.
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        let b = sup.begin(SshClass::Helper).expect("begin");
        sup.spawned(a, Some(1), Observed::Foreground);

        sup.shutdown();
        // The channel is detached, not the receiver: the queued events still arrive.
        let events = drain(&rx);
        assert_eq!(
            events.len(),
            3,
            "spawned(a) + unresolved(a) + unresolved(b)"
        );
        assert!(matches!(events[0], SupEvent::AttemptSpawned { .. }));
        assert_eq!(attempt_of(&events[0]), a);
        for event in &events[1..] {
            assert!(matches!(event, SupEvent::AttemptUnresolved { .. }));
        }
        assert_eq!(
            events.iter().map(attempt_of).collect::<Vec<_>>(),
            vec![a, a, b],
            "per-attempt order: spawn first, unresolved last"
        );
        assert!(
            matches!(rx.try_recv(), Err(TryRecvError::Disconnected)),
            "queue drained, channel closed"
        );
    }

    #[test]
    fn receiver_gets_everything_queued_before_disconnected() {
        // Requirement 2: all previously enqueued events arrive before `Disconnected`.
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.spawned(a, Some(10), Observed::Foreground);
        sup.cancelled(a);
        sup.shutdown();

        let mut got = Vec::new();
        while let Ok(event) = rx.recv() {
            got.push(event);
        }
        assert_eq!(
            got,
            vec![
                SupEvent::AttemptSpawned {
                    attempt: a,
                    event_seq: EventSeq(1),
                    observed_process_pid: Some(10),
                    observed: Observed::Foreground,
                },
                SupEvent::AttemptCancelled {
                    attempt: a,
                    event_seq: EventSeq(2),
                },
                SupEvent::AttemptUnresolved {
                    attempt: a,
                    event_seq: EventSeq(3),
                },
            ]
        );
    }

    #[test]
    fn try_recv_reports_disconnected_after_shutdown_with_empty_queue() {
        // Requirement 3: empty queue + shutdown → `Disconnected` (never `Empty`).
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.spawn_failed(a);
        assert_eq!(drain(&rx).len(), 1);
        sup.shutdown();
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Disconnected)));
        // And it stays disconnected.
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Disconnected)));
    }

    #[test]
    fn repeated_shutdown_emits_no_duplicate_unresolved() {
        // Requirement 4.
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        sup.begin(SshClass::Session).expect("begin");
        sup.shutdown();
        sup.shutdown();
        sup.shutdown();
        let events = drain(&rx);
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], SupEvent::AttemptUnresolved { .. }));
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Disconnected)));
    }

    #[test]
    fn begin_after_shutdown_returns_none_even_with_detached_sender() {
        // Requirement 5.
        let sup = Supervisor::new();
        let _rx = sup.take_receiver().expect("receiver taken once");
        sup.shutdown();
        assert!(sup.begin(SshClass::Session).is_none());
        assert!(sup.begin(SshClass::Helper).is_none());
        assert!(drain(&_rx).is_empty(), "begin emits nothing anyway");
    }

    #[test]
    fn shutdown_without_attempts_closes_channel() {
        // Requirement 6: no attempts, still a closed channel, no events.
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        sup.shutdown();
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Disconnected)));
        assert_eq!(sup.undelivered(), 0, "nothing was ever sent, nothing lost");
    }

    #[test]
    fn detached_receiver_does_not_panic_on_shutdown() {
        // Requirement 7: receiver dropped before shutdown; the final events are
        // counted as lost, the sweep still runs, no panic.
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        drop(rx);
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.spawned(a, Some(2), Observed::Foreground);
        sup.shutdown();
        // Both the spawned event and the unresolved event were lost: real send errors.
        assert_eq!(sup.undelivered(), 2);
        assert!(sup.entry(a).is_none(), "swept attempt is removed");
        // A second shutdown stays a no-op even with the channel gone.
        sup.shutdown();
        assert_eq!(sup.undelivered(), 2);
    }

    #[test]
    fn normal_shutdown_detach_does_not_count_as_undelivered() {
        // Requirement 8: only real send errors count; the shutdown detach itself never
        // bumps `undelivered`, no matter in which order receiver and events meet.
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        sup.cancelled(a);
        sup.shutdown();
        // Events were enqueued (receiver alive); the sender detach is not a send.
        assert_eq!(sup.undelivered(), 0);
        assert_eq!(drain(&rx).len(), 2, "cancelled + unresolved");
        assert_eq!(sup.undelivered(), 0, "draining changes nothing");
        // Even post-shutdown lifecycle no-ops cannot turn into lost events.
        sup.cancelled(a);
        sup.exited(a, 0);
        sup.spawned(a, Some(1), Observed::Foreground);
        sup.spawn_failed(a);
        assert_eq!(sup.undelivered(), 0);
    }

    #[test]
    fn lifecycle_methods_after_shutdown_are_silent_no_ops() {
        // Requirement 9: no panic, no re-activation, no new events after shutdown.
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        let b = sup.begin(SshClass::Helper).expect("begin");
        sup.spawn_failed(b); // resolved before shutdown, stays silent in the sweep.
        let entry_a = sup.entry(a).expect("entry");
        assert_eq!(entry_a.observed_process_pid(), None);
        assert!(!entry_a.is_cancelled());
        sup.shutdown();
        let pre_shutdown = drain(&rx);
        assert_eq!(pre_shutdown.len(), 2, "spawn_failed(b) + unresolved(a)");
        assert_eq!(attempt_of(&pre_shutdown[1]), a);

        // All entries are gone now; every lifecycle call is a no-op and nothing
        // re-activates an entry or enqueues a new event.
        sup.spawned(a, Some(99), Observed::Foreground);
        sup.spawned(b, Some(99), Observed::Foreground);
        sup.cancelled(a);
        sup.cancelled(b);
        sup.exited(a, 0);
        sup.exited(b, 7);
        sup.spawn_failed(a);
        assert_eq!(
            drain(&rx).len(),
            0,
            "closed channel, removed entries: nothing arrives"
        );
        for attempt in [a, b] {
            assert!(sup.entry(attempt).is_none(), "{attempt:?} is removed");
        }
        assert!(matches!(rx.try_recv(), Err(TryRecvError::Disconnected)));
    }

    #[test]
    fn resolved_attempts_are_removed() {
        let sup = Supervisor::new();
        let rx = sup.take_receiver().expect("receiver taken once");
        let a = sup.begin(SshClass::Session).expect("begin");
        let b = sup.begin(SshClass::Session).expect("begin");
        let c = sup.begin(SshClass::Session).expect("begin");

        sup.spawned(a, Some(1), Observed::Foreground);
        sup.exited(a, 0);
        assert!(sup.entry(a).is_none(), "exited removes the entry");

        sup.spawn_failed(b);
        assert!(sup.entry(b).is_none(), "spawn_failed removes the entry");

        // Late calls on removed attempts are silent no-ops — checked while the channel is
        // still open, so silence means "nothing emitted", not "channel closed".
        assert_eq!(
            drain(&rx).len(),
            3,
            "spawned(a), exited(a), spawn_failed(b)"
        );
        sup.exited(a, 1);
        sup.spawned(b, Some(2), Observed::Foreground);
        sup.cancelled(b);
        assert!(drain(&rx).is_empty(), "late calls emit nothing");

        sup.spawned(c, Some(3), Observed::Foreground);
        sup.shutdown();
        assert!(sup.entry(c).is_none(), "the sweep removes the entry");

        let events = drain(&rx);
        assert_eq!(events.len(), 2, "spawned(c), unresolved(c)");
        assert!(matches!(events[1], SupEvent::AttemptUnresolved { .. }));
        assert_eq!(attempt_of(&events[1]), c);

        assert!(
            sup.begin(SshClass::Session).is_none(),
            "shutdown rejects begin"
        );
    }
}
