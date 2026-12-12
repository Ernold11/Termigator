//! The session registry (`PHASE_1_IMPLEMENTATION_PLAN.md` rev. 8, §6/§8): one registration
//! per live terminal session incarnation, keyed by `sessionId`, guarded by a monotonic
//! `epoch` so stale events (late output chunks, EOFs, worker results) are rejected at one
//! defined point instead of per layer.
//!
//! Identity model (plan §4):
//!
//! - **`id`** — the `sessionId` the QML tab took from its host's counter.
//! - **`epoch`** — Rust-assigned per registration, monotonic from 1; `0` = "no session",
//!   never matches. A fresh epoch for every `start()`; none for view detach/attach, poll,
//!   tick, bell or log/recording start-stop.
//! - **`holder_token`** — the C++ `GhosttySession` object token (`m_objectToken`,
//!   immutable per object) captured at `register()` through the holder-query port; the
//!   attach identity anchor on the bridge side.
//! - **`core_token`** — a per-`TerminalCore`-instance value; lets the registry prove that a
//!   re-registration comes from the same tab object.
//!
//! Hard rules (plan §8): never two active sessions with one id; attach always targets the
//! initiating object; **no silent fallback** — every ambiguity resolves to a visible error
//! or a dropped event.
//!
//! The registry is plain Rust and generic over the delivery address `D`: the address (the
//! owning core's thread handle in production) is stored with the active [`SessionHandle`],
//! so a route-time lookup is one `(id, epoch)` check instead of two structures. The one
//! installed registry lives in `terminal_qobj.rs` (its `ROUTER` thread-local) with the
//! production holder port; this module only owns the decision logic.

use std::collections::{HashMap, VecDeque};
use std::fmt;

/// One registered session incarnation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionHandle {
    pub id: u64,
    /// Monotonic per registration; `0` is never assigned.
    pub epoch: u64,
    /// The C++ object token captured at registration (0 = none, never stored).
    pub holder_token: u64,
    /// Per-`TerminalCore`-instance value proving same-tab re-registration (case D).
    pub core_token: u64,
}

/// The holder-query port: which C++ `GhosttySession` object (its immutable object token)
/// currently holds the bridge id, `0` = none. The production implementation is the bridge
/// call (`ghosttySessionHolder`, commit 2); unit tests inject a table so the registry
/// decision logic is tested without Qt.
type HolderQuery = dyn Fn(u64) -> u64;

/// Why a registration was refused. Every variant is a visible `start()` error (commit 2
/// surfaces it through the existing tab-close-with-message path); there is no fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegisterError {
    /// Case A: two active sessions with one id are impossible.
    DuplicateActive,
    /// Case B: the caller's `ext` never bound the id — its claim failed and the previous
    /// holder died, or no holder ever; its attach would miss.
    NoHolder,
    /// Case E: a foreign tab is registering an id whose C++ object belongs to another tab
    /// (live or deferred-destroyed).
    ForeignHolder,
}

impl fmt::Display for RegisterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::DuplicateActive => "another live session already uses this session id",
            Self::NoHolder => {
                "no terminal object holds this session id (its claim failed or its holder is gone)"
            }
            Self::ForeignHolder => "this session id belongs to another tab's terminal object",
        })
    }
}

impl std::error::Error for RegisterError {}

/// A retired registration, kept so the decision table can tell a same-tab
/// re-registration (case D) from a foreign takeover (case E) and a fresh claim (case F).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tombstone {
    id: u64,
    epoch: u64,
    holder_token: u64,
    core_token: u64,
}

/// How many retired registrations are remembered (plan §9: bounded ring, cap ~64).
const TOMBSTONE_CAP: usize = 64;

/// One active registration: the handle and the delivery address `D` that goes with it.
struct Registration<D> {
    handle: SessionHandle,
    delivery: D,
}

/// The registry: `id` → the one active registration ([`SessionHandle`] + delivery address),
/// plus the bounded tombstone ring and the monotonic epoch counter. `D` is the delivery
/// address (a `CxxQtThread<…>` in production, `()` or a number in tests).
pub struct SessionRegistry<D = ()> {
    /// Next epoch to assign; starts at 1 and only grows, so an epoch is never reused and
    /// a stale event can never collide with a fresh registration of the same id.
    next_epoch: u64,
    active: HashMap<u64, Registration<D>>,
    tombstones: VecDeque<Tombstone>,
    holder: Box<HolderQuery>,
}

impl<D> SessionRegistry<D> {
    /// The registry is built by `terminal_qobj.rs`'s `install_router` with the bridge-backed
    /// holder port; `new()` keeps the fail-closed port (an unwired registry refuses every
    /// registration, case B) for tests and as the safe default.
    pub fn new() -> Self {
        Self::with_holder_query(Box::new(|_| 0))
    }

    /// Builds a registry over an injected holder query (`0` = none). Unit tests inject a
    /// table so the decision logic is tested without Qt.
    pub fn with_holder_query(holder: Box<HolderQuery>) -> Self {
        Self {
            next_epoch: 1,
            active: HashMap::new(),
            tombstones: VecDeque::new(),
            holder,
        }
    }

    /// Registers a session incarnation (plan §6 decision table, verbatim): the holder token
    /// is queried through the port first. For the injected-port (test) style; runtime call
    /// sites use [`register_verified`](Self::register_verified) so the C++ holder query never
    /// runs inside a registry borrow. `H` = the holder query for `id` (`0` = none).
    ///
    /// | Case | Condition | Result |
    /// |---|---|---|
    /// | A | `id` active | reject |
    /// | B | `H == 0` | reject |
    /// | C | no history, `H != 0` | allow — normal first start |
    /// | D | history, `H` = last record's holder, same core | allow — same tab, same object |
    /// | E | history, `H` matches a recorded holder, different core | reject — foreign tab |
    /// | F | history, `H` is a new token | allow — fresh claim after the old holder left |
    pub fn register(
        &mut self,
        id: u64,
        core_token: u64,
        delivery: D,
    ) -> Result<SessionHandle, RegisterError> {
        let holder_token = (self.holder)(id);
        self.register_verified(id, core_token, holder_token, delivery)
    }

    /// The decision table over a **pre-copied** holder token (borrow-discipline rule): the
    /// runtime queries the bridge's C++ holder registry *before* taking a registry borrow,
    /// then registers the known `(id, holder)` pair under a short, pure-Rust borrow. Same
    /// table as [`register`](Self::register); `holder_token == 0` is case B (visible
    /// [`RegisterError::NoHolder`], never a silent fallback).
    pub fn register_verified(
        &mut self,
        id: u64,
        core_token: u64,
        holder_token: u64,
        delivery: D,
    ) -> Result<SessionHandle, RegisterError> {
        // Case A — hard rule: never two active sessions with one id.
        if self.active.contains_key(&id) {
            return Err(RegisterError::DuplicateActive);
        }
        // Case B — the caller never bound the id; its attach would miss. Visible error.
        if holder_token == 0 {
            return Err(RegisterError::NoHolder);
        }
        let history: Vec<&Tombstone> = self.tombstones.iter().filter(|t| t.id == id).collect();
        let allowed = match history.as_slice() {
            // Case C — normal first start.
            [] => true,
            // Case D — same tab re-registering its own object: the newest record's holder
            // with that record's core.
            [.., last] => {
                last.holder_token == holder_token && last.core_token == core_token
                    // Cases E/F split: a token matching any record for this id but not in
                    // the case-D shape is case E (reject); only a never-seen token is the
                    // fresh claim of case F. A token matching an *older* record (not the
                    // last one) is conservatively case E — the newest incarnation owns the
                    // id, and rev. 8 forbids weakening a rejection rule.
                    || !history.iter().any(|t| t.holder_token == holder_token)
            }
        };
        if !allowed {
            return Err(RegisterError::ForeignHolder);
        }
        let epoch = self.next_epoch;
        self.next_epoch += 1;
        let handle = SessionHandle {
            id,
            epoch,
            holder_token,
            core_token,
        };
        self.active.insert(id, Registration { handle, delivery });
        Ok(handle)
    }

    /// Retires the registration whose epoch is exactly `epoch` (the caller's own
    /// generation, checked at `close()`); a stale retirement attempt — unknown id or a
    /// different epoch — changes nothing. Records the tombstone for the decision table;
    /// the C++ claim is **not** released here (deferred destroy must not be raced).
    pub fn retire(&mut self, id: u64, epoch: u64) -> bool {
        let Some(registration) = self.active.get(&id) else {
            return false;
        };
        if registration.handle.epoch != epoch {
            return false;
        }
        let registration = self.active.remove(&id).expect("just checked");
        let handle = registration.handle;
        self.tombstones.push_back(Tombstone {
            id,
            epoch,
            holder_token: handle.holder_token,
            core_token: handle.core_token,
        });
        while self.tombstones.len() > TOMBSTONE_CAP {
            self.tombstones.pop_front();
        }
        true
    }

    /// Route-time check (plan §7 site 3): is `(id, epoch)` the current registration?
    /// `epoch == 0` never matches — no registration carries it.
    pub fn is_current(&self, id: u64, epoch: u64) -> bool {
        self.active
            .get(&id)
            .is_some_and(|r| r.handle.epoch == epoch)
    }

    /// Route-time lookup (plan §7 site 3): the delivery address of the current
    /// `(id, epoch)` registration, or `None` when it is stale, retired or unknown. One check
    /// against the active table instead of consulting a second address book.
    pub fn route(&self, id: u64, epoch: u64) -> Option<&D> {
        self.active
            .get(&id)
            .filter(|r| r.handle.epoch == epoch)
            .map(|r| &r.delivery)
    }

    /// The active registration of `id`, for callers that need the full handle (commit 2
    /// copies `(id, epoch, handle)` under a short borrow, then acts outside it).
    pub fn handle(&self, id: u64) -> Option<SessionHandle> {
        self.active.get(&id).map(|r| r.handle)
    }

    /// How many tombstones are remembered right now (test seam for the ring bound).
    pub fn tombstone_count(&self) -> usize {
        self.tombstones.len()
    }
}

impl<D> Default for SessionRegistry<D> {
    fn default() -> Self {
        Self::new()
    }
}

/// Execution-time check (plan §7 site 5): a queued closure may act only when its
/// `(id, epoch)` matches the target core's own identity exactly. The same-core restart
/// case (old epoch), a closed core, a cross-id delivery and epoch `0` all fail.
pub fn delivery_is_current(core_id: u64, core_epoch: u64, event_id: u64, event_epoch: u64) -> bool {
    core_epoch != 0 && event_id == core_id && event_epoch == core_epoch
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A registry whose holder query answers from a table; ids not in it have no holder.
    /// The delivery address is `()` here: the decision logic does not depend on it.
    fn registry(holder: &[(u64, u64)]) -> SessionRegistry<()> {
        let table: HashMap<u64, u64> = holder.iter().copied().collect();
        SessionRegistry::with_holder_query(Box::new(move |id| table.get(&id).copied().unwrap_or(0)))
    }

    #[test]
    fn register_assigns_monotonic_epochs() {
        let mut reg = registry(&[(1, 100), (2, 200), (3, 300)]);
        let h1 = reg.register(1, 1, ()).unwrap();
        let h2 = reg.register(2, 2, ()).unwrap();
        let h3 = reg.register(3, 3, ()).unwrap();
        assert_eq!(h1.epoch, 1);
        assert_eq!(h2.epoch, 2);
        assert_eq!(h3.epoch, 3);
        assert_eq!(h1.holder_token, 100);
        assert_eq!(h1.core_token, 1);
        // Epoch 0 = "no session" and never matches, even for a registered id.
        assert!(!reg.is_current(1, 0));
        assert!(!reg.is_current(2, 0));
    }

    #[test]
    fn register_decision_table() {
        // Case A: a duplicate active id is refused, even with the same tab's tokens.
        let mut reg = registry(&[(5, 500)]);
        let first = reg.register(5, 1, ()).unwrap();
        assert_eq!(reg.register(5, 1, ()), Err(RegisterError::DuplicateActive));
        assert_eq!(reg.register(5, 2, ()), Err(RegisterError::DuplicateActive));
        assert!(reg.is_current(5, first.epoch));

        // Case B: no C++ holder holds the id — its claim failed or the holder died.
        let mut reg = registry(&[]);
        assert_eq!(reg.register(6, 1, ()), Err(RegisterError::NoHolder));

        // Case C: normal first start — no history, holder present.
        let mut reg = registry(&[(7, 700)]);
        assert!(reg.register(7, 1, ()).is_ok());

        // Case D: same tab re-registering its own object (same holder, same core).
        let mut reg = registry(&[(8, 800)]);
        let h = reg.register(8, 9, ()).unwrap();
        assert!(reg.retire(8, h.epoch));
        let again = reg.register(8, 9, ()).unwrap();
        assert_eq!(again.holder_token, 800);
        assert_eq!(again.core_token, 9);
        assert!(again.epoch > h.epoch);

        // Case E: the id's C++ object belongs to another tab (same holder, other core).
        let mut reg = registry(&[(10, 1000)]);
        let h = reg.register(10, 1, ()).unwrap();
        assert!(reg.retire(10, h.epoch));
        assert_eq!(reg.register(10, 2, ()), Err(RegisterError::ForeignHolder));

        // Case E (conservative): a token matching an *older* record, not the last one,
        // is a foreign takeover of a superseded incarnation — rejected, not weakened.
        let mut reg = registry(&[]);
        reg.holder = Box::new(|id| if id == 11 { 1100 } else { 0 });
        let h1 = reg.register(11, 1, ()).unwrap();
        assert!(reg.retire(11, h1.epoch));
        // Fresh holder takes over (case F) and retires: the last record is now holder 1101.
        reg.holder = Box::new(|id| if id == 11 { 1101 } else { 0 });
        let h2 = reg.register(11, 2, ()).unwrap();
        assert!(reg.retire(11, h2.epoch));
        // The first object re-registers while the second incarnation owns the history.
        reg.holder = Box::new(|id| if id == 11 { 1100 } else { 0 });
        assert_eq!(reg.register(11, 1, ()), Err(RegisterError::ForeignHolder));

        // Case F: the previous holder left the C++ registry, so a new token is a fresh claim.
        let mut reg = registry(&[(12, 1200)]);
        let h = reg.register(12, 1, ()).unwrap();
        assert!(reg.retire(12, h.epoch));
        reg.holder = Box::new(|id| if id == 12 { 1201 } else { 0 });
        let fresh = reg.register(12, 2, ()).unwrap();
        assert_eq!(fresh.holder_token, 1201);
    }

    #[test]
    fn route_rejects_stale_epoch_before_queue() {
        let mut reg = registry(&[(1, 100), (2, 200)]);
        let h1 = reg.register(1, 1, ()).unwrap();
        assert!(reg.is_current(1, h1.epoch));
        // Re-register (restart, new holder → case F): the old epoch is stale everywhere.
        assert!(reg.retire(1, h1.epoch));
        reg.holder = Box::new(|id| if id == 1 { 101 } else { 0 });
        let h2 = reg.register(1, 1, ()).unwrap();
        assert!(!reg.is_current(1, h1.epoch));
        assert!(reg.is_current(1, h2.epoch));
        // Cross-id epochs never match either.
        assert!(!reg.is_current(2, h2.epoch));
        // After retirement nothing is current.
        assert!(reg.retire(1, h2.epoch));
        assert!(!reg.is_current(1, h2.epoch));
        assert!(reg.handle(1).is_none());
    }

    /// `route` is the one route-time lookup: it returns the stored address for the current
    /// epoch, and nothing for a retired registration or an epoch from before a restart.
    #[test]
    fn route_returns_the_delivery_only_for_the_current_epoch() {
        let mut reg: SessionRegistry<u64> =
            SessionRegistry::with_holder_query(Box::new(|id| if id == 1 { 100 } else { 0 }));
        let h1 = reg.register(1, 1, 11).unwrap();
        assert_eq!(reg.route(1, h1.epoch), Some(&11));
        assert!(reg.retire(1, h1.epoch));
        assert_eq!(reg.route(1, h1.epoch), None, "retired");
        reg.holder = Box::new(|id| if id == 1 { 101 } else { 0 });
        let h2 = reg.register(1, 1, 22).unwrap();
        assert_eq!(reg.route(1, h1.epoch), None, "old epoch after re-register");
        assert_eq!(reg.route(1, h2.epoch), Some(&22));
        assert_eq!(reg.route(1, 0), None, "epoch 0 never matches");
        assert_eq!(reg.route(2, h2.epoch), None, "unknown id");
    }

    #[test]
    fn checked_delivery_rule() {
        let cases = [
            // (core id, core epoch, event id, event epoch, accepted)
            ("current delivery", (7, 2, 7, 2), true),
            (
                "same-core restart: the old epoch is stale",
                (7, 2, 7, 1),
                false,
            ),
            ("closed session: the core is gone", (0, 0, 7, 2), false),
            ("cross-id delivery", (7, 2, 8, 2), false),
            ("epoch 0 never matches", (7, 2, 7, 0), false),
        ];
        for (name, (core_id, core_epoch, event_id, event_epoch), expected) in cases {
            assert_eq!(
                delivery_is_current(core_id, core_epoch, event_id, event_epoch),
                expected,
                "{name}"
            );
        }
    }

    #[test]
    fn tombstone_ring_is_bounded() {
        let holders: Vec<(u64, u64)> = (1..=200).map(|i| (i, i * 10)).collect();
        let mut reg = registry(&holders);
        for i in 1..=200u64 {
            let h = reg.register(i, 1, ()).unwrap();
            assert!(reg.retire(i, h.epoch));
        }
        assert_eq!(reg.tombstone_count(), TOMBSTONE_CAP);
        // The ring keeps the newest records: a recent id's history is still consultable
        // (same tab, same object → case D), while an evicted id is treated as fresh (case C).
        let h = reg.register(200, 1, ()).unwrap();
        assert_eq!(h.holder_token, 2000);
        assert!(reg.retire(200, h.epoch));
        assert_eq!(reg.tombstone_count(), TOMBSTONE_CAP);
        assert!(reg.register(1, 1, ()).is_ok());
    }

    /// The runtime registration path: the holder token is copied out (a C++ call) before the
    /// borrow, so the decision table must accept exactly the same shapes with it.
    #[test]
    fn register_verified_matches_the_decision_table() {
        // Case B: the copied token is 0 — visible error, no silent fallback.
        let mut reg = registry(&[(1, 100)]);
        assert_eq!(
            reg.register_verified(1, 1, 0, ()),
            Err(RegisterError::NoHolder)
        );
        // Case A: duplicate active id, even with the right copied tokens.
        let first = reg.register_verified(1, 1, 100, ()).unwrap();
        assert_eq!(
            reg.register_verified(1, 1, 100, ()),
            Err(RegisterError::DuplicateActive)
        );
        assert!(reg.is_current(1, first.epoch));
        // Case D: same tab (same core token), same object, after retirement.
        assert!(reg.retire(1, first.epoch));
        let again = reg.register_verified(1, 1, 100, ()).unwrap();
        assert_eq!(again.holder_token, 100);
        assert!(again.epoch > first.epoch);
        // Case E: the copied token belongs to another tab's object.
        assert!(reg.retire(1, again.epoch));
        assert_eq!(
            reg.register_verified(1, 2, 100, ()),
            Err(RegisterError::ForeignHolder)
        );
        // Case F: a fresh token after the old holder left.
        assert_eq!(
            reg.register_verified(1, 2, 101, ()).map(|h| h.holder_token),
            Ok(101)
        );
    }

    #[test]
    fn retire_is_epoch_validated() {
        let mut reg = registry(&[(1, 100)]);
        let h = reg.register(1, 1, ()).unwrap();
        // A stale retirement attempt (wrong epoch, unknown id, double retire) is a no-op:
        // it must never tombstone a different generation's registration.
        assert!(!reg.retire(1, h.epoch + 1));
        assert!(!reg.retire(2, h.epoch));
        assert!(reg.is_current(1, h.epoch));
        assert_eq!(reg.tombstone_count(), 0);
        // The right epoch retires and records the tombstone; a second attempt is a no-op.
        assert!(reg.retire(1, h.epoch));
        assert!(!reg.is_current(1, h.epoch));
        assert!(!reg.retire(1, h.epoch));
        assert_eq!(reg.tombstone_count(), 1);
    }
}
