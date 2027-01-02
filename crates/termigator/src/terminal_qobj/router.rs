//! The session router: one registry per GUI thread and the bridge's event handler that
//! delivers every `(sessionId, epoch)` event to the owning core, queued onto the GUI thread
//! (plan §3, §7). Copies the delivery handle under a short borrow and acts after it.

use std::cell::RefCell;
use std::pin::Pin;
use std::rc::Rc;

use cxx_qt::{CxxQtThread, CxxQtType};
use termigator_term_bridge::{PtyEvents, set_pty_events};

use crate::app::sessions;
use crate::platform;

use super::qobject;

type Handle = CxxQtThread<qobject::TerminalCore>;

thread_local! {
    /// The sharing cell (plan §3): one registry per GUI thread, over the production holder
    /// port and with the owning core's thread handle as the delivery address. The outer
    /// `RefCell` guard is what makes a reentrant [`with_router`] fail loudly; the installed
    /// `Router` shares the same `Rc` and only ever `try_borrow`s it for one route-time
    /// lookup. Registry borrows never span `queue()`, callbacks or other reentrant operations.
    static ROUTER: RefCell<Option<Rc<RefCell<sessions::SessionRegistry<Handle>>>>> =
        const { RefCell::new(None) };
}

/// The production holder port: which C++ `GhosttySession` object currently holds the bridge
/// id (its immutable object token), `0` = none. A plain C++ registry lookup on the GUI
/// thread — it never queues, dispatches or reenters Rust, but runtime call sites still copy
/// the token *before* taking a registry borrow (copy-then-act), so the port call never runs
/// inside one.
fn bridge_holder(id: u64) -> u64 {
    termigator_term_bridge::ghostty_session_holder(id)
}

/// A clone of the installed registry's shared handle (plan §3). The runtime `Router` keeps
/// this clone and only `try_borrow`s it for route-time lookups, so routing never needs the
/// thread-local again. Returns `None` before [`install_router`]; this accessor never
/// constructs or initializes a second registry.
pub(super) fn router_handle() -> Option<Rc<RefCell<sessions::SessionRegistry<Handle>>>> {
    ROUTER.with(|r| r.borrow().as_ref().map(Rc::clone))
}

/// Runs `f` with the registry. `f` must not queue work, call an invokable, dispatch or
/// otherwise reenter: the borrow guard would make a reentrant [`with_router`] panic with the
/// diagnostic instead of misattributing events. Pattern: copy `(id, epoch, handle)` under
/// the borrow, drop it, then act.
pub(super) fn with_router<R>(f: impl FnOnce(&mut sessions::SessionRegistry<Handle>) -> R) -> R {
    ROUTER.with(|r| {
        let cell = r
            .try_borrow_mut()
            .expect("SessionRegistry borrow held across a callback");
        let registry = cell
            .as_ref()
            .expect("session router not installed (install_router must run first)");
        f(&mut registry.borrow_mut())
    })
}

/// The `gen` check of the sink events (P3-4): only a batch of the current sink
/// generation is applied — the worker replaced or closed by the core has no
/// voice in this one.
pub(super) fn sink_batch_is_current(batch_gen: u64, worker_gen: u64) -> bool {
    batch_gen == worker_gen
}

/// Delivers the bridge's synchronous events to the owning core, queued on the GUI thread.
///
/// Copy-then-act: one route-time lookup ([`sessions::SessionRegistry::route`]) under a short
/// `try_borrow` returns the delivery handle of the current `(id, epoch)`; the handle is
/// cloned, the borrow released, and only then does `queue()` run. No registry borrow is ever
/// held across a queue operation or any other reentrant boundary.
struct Router {
    /// The one shared registry (cloned from [`router_handle`] at install): route-time
    /// lookups through a `try_borrow`, never a mutable one.
    registry: Rc<RefCell<sessions::SessionRegistry<Handle>>>,
}

impl Router {
    /// Plan §7 site 4: `(id, epoch)` must be the current registration before anything is
    /// queued, so a retired registration rejects its late events. One check against the
    /// registry yields both the decision and the delivery address. A borrow already held
    /// (a reentrant registry use) also rejects: fail-closed, no fallback.
    fn route(
        &self,
        id: u64,
        epoch: u64,
        f: impl FnOnce(Pin<&mut qobject::TerminalCore>) + Send + 'static,
    ) {
        let handle = match self.registry.try_borrow() {
            Ok(registry) => registry.route(id, epoch).cloned(),
            Err(_) => None,
        };
        let Some(handle) = handle else {
            return; // stale, retired or rejected: dropped, never routed on
        };
        let _ = handle.queue(move |mut c| {
            // Execution-time check (plan §7 site 5): the target core's own identity must match
            // exactly. close() zeroes the core's epoch, so a delivery queued before it drops
            // here.
            let ok = {
                let r = c.as_mut().rust_mut().get_mut();
                sessions::delivery_is_current(r.id, r.epoch, id, epoch)
            };
            if !ok {
                return;
            }
            f(c);
        });
    }
}

impl PtyEvents for Router {
    fn output(&mut self, id: u64, epoch: u64, data: &[u8]) {
        let bytes = data.to_vec();
        self.route(id, epoch, move |c| c.on_output(&bytes));
    }

    fn resized(&mut self, id: u64, epoch: u64, cols: u16, rows: u16, pixels: (u16, u16)) {
        self.route(id, epoch, move |c| c.on_resized(cols, rows, pixels));
    }

    fn eof(&mut self, id: u64, epoch: u64) {
        self.route(id, epoch, |c| c.poll());
    }

    fn write(&mut self, id: u64, epoch: u64, data: &[u8]) {
        // The bridge has no pty writer of its own. Synchronous (the caller is the C++ flush),
        // never queued: the `(id, epoch)` keying in `platform::write` is the staleness check
        // (plan §7 site 6, W3).
        if let platform::Pushed::Rejected { first: true } = platform::write(id, epoch, data) {
            // Once per overload episode (Phase 4): the lane stays closed to input until it
            // has fully drained, so a full queue warns without spamming.
            self.route(id, epoch, |c| {
                c.warn("The session is not reading its input; typed text is being dropped.")
            });
        }
        if data.iter().any(|b| matches!(b, b'\r' | b'\n')) {
            // Queued like the output, so it stays behind what was printed before it.
            self.route(id, epoch, |c| c.sink.entered());
        }
    }
}

/// Makes the bridge's events reach the cores; `run()` calls it once the application exists.
///
/// Exactly one router (review finding 2): this creates the one registry (idempotent; an
/// existing router is kept, never replaced) and installs the bridge's handler exactly once
/// (`set_pty_events` refuses to replace an active one).
pub fn install_router() {
    ROUTER.with(|r| {
        if r.borrow().is_none() {
            *r.borrow_mut() = Some(Rc::new(RefCell::new(
                sessions::SessionRegistry::with_holder_query(Box::new(bridge_holder)),
            )));
        }
    });
    let registry = router_handle().expect("session router not installed");
    // The bridge refuses a second handler (single-install, plan §3). Reaching the refusal
    // means `install_router` ran twice or a second Router was constructed — no session event
    // would ever reach the registry — so the unexpected refusal must be observable. The
    // single-install behavior itself is unchanged.
    if !set_pty_events(Box::new(Router { registry })) {
        eprintln!(
            "termigator: set_pty_events refused the session router (a handler is already installed)"
        );
    }
}
