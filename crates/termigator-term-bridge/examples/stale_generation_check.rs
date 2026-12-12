//! Deterministic regression tests for the generation-gated bridge
//! (`PHASE_1_IMPLEMENTATION_PLAN.md` rev. 8, §9: tests T8–T20, plus the U2 bounding test).
//!
//! The real `GhosttySession` objects come from `stale_generation_check.qml`; the
//! generation-parameterized paths are driven through the test-only `debug*` seams, with one
//! event recorder installed by `set_pty_events`. Everything runs on the one GUI thread under
//! the offscreen platform; queued deliveries are pumped explicitly with `process_events()`,
//! so there are no sleeps and no timing assumptions.
//!
//! Feed-mode tests need no pty at all: the session is attached with `attachFeed` and its
//! output is posted by hand, which makes the event order fully controllable.
//!
//! ```
//! QT_QPA_PLATFORM=offscreen cargo run -p termigator-term-bridge -j 1 \
//!     --example stale_generation_check
//! ```
//!
//! Exit status 0 = all tests passed; the report lists every test and its assertions.
//! `cargo test -p termigator-term-bridge` runs it too (`test = true, harness = false`).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QString, QUrl};
use termigator_term_bridge::{
    PtyEvents, attach_ghostty_pty_feed, debug_attach_epoch, debug_attached, debug_engine_snapshot,
    debug_invoke_eof, debug_invoke_flush, debug_invoke_resize, debug_pending_bytes,
    debug_stale_drops, eof_ghostty_pty, feed_ghostty_pty, ghostty_session_holder,
    register_spike_types, set_pty_events,
};

/// One crossing of the bridge to Rust, in delivery order.
#[derive(Clone, Debug, PartialEq)]
enum Ev {
    Out(u64, u64, Vec<u8>),
    Resized(u64, u64, u16, u16),
    Eof(u64, u64),
    Write(u64, u64, Vec<u8>),
}

impl Ev {
    fn id(&self) -> u64 {
        match self {
            Ev::Out(id, _, _) | Ev::Resized(id, _, _, _) | Ev::Eof(id, _) | Ev::Write(id, _, _) => {
                *id
            }
        }
    }
}

/// Reentrancy arms, consumed on use (`None`/`false` afterwards): the test sets one before
/// the trigger, and the recorder performs the action once, from inside the bridge callback
/// it names — the deterministic stand-in for the QML handlers that can reenter there.
#[derive(Default)]
struct Arms {
    /// The next `on_write` reentrantly attaches this (newer) generation: T14.
    write_reattach: Cell<Option<u64>>,
    /// The next `on_write` reentrantly runs the EOF handler (a C++ detach): T15.
    write_eof: Cell<bool>,
    /// The next `on_output` reentrantly runs the EOF handler: T17.
    output_eof: Cell<bool>,
}

/// Everything the bridge delivered to Rust, plus the arms. Shared by the recorder and the
/// tests over one `Rc`; the `RefCell` is only ever borrowed for one short push or read.
struct EventLog {
    events: RefCell<Vec<Ev>>,
    arms: Arms,
}

impl EventLog {
    fn push(&self, event: Ev) {
        match self.events.try_borrow_mut() {
            Ok(mut events) => events.push(event),
            // Unreachable by construction (no borrow is held across a reentrant call); a
            // diagnostic instead of a lost event if that invariant is ever broken.
            Err(_) => eprintln!("stale_generation_check: event log borrow held; lost an event"),
        }
    }

    /// This id's events, in order — every test asserts its exact slice.
    fn for_id(&self, id: u64) -> Vec<Ev> {
        self.events
            .borrow()
            .iter()
            .filter(|event| event.id() == id)
            .cloned()
            .collect()
    }

    fn count(&self, id: u64, kind: impl Fn(&Ev) -> bool) -> usize {
        self.events
            .borrow()
            .iter()
            .filter(|event| event.id() == id && kind(event))
            .count()
    }

    /// The ids that received an `on_eof` (final check: no live session was finished by a
    /// stray EOF from another test's scenario).
    fn eof_ids(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = self
            .events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                Ev::Eof(id, _) => Some(*id),
                _ => None,
            })
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

struct Recorder(Rc<EventLog>);

impl PtyEvents for Recorder {
    fn output(&mut self, id: u64, epoch: u64, data: &[u8]) {
        self.0.push(Ev::Out(id, epoch, data.to_vec()));
        // T17: a reentrant detach during on_output. The production shape is the same window
        // D32 guards: whatever reentered (here, the EOF handler) took the activity away
        // before the C++ continuation touches the engine.
        if self.0.arms.output_eof.take() {
            debug_invoke_eof(id, epoch);
        }
    }

    fn resized(&mut self, id: u64, epoch: u64, cols: u16, rows: u16, _pixels: (u16, u16)) {
        self.0.push(Ev::Resized(id, epoch, cols, rows));
    }

    fn eof(&mut self, id: u64, epoch: u64) {
        self.0.push(Ev::Eof(id, epoch));
    }

    fn write(&mut self, id: u64, epoch: u64, data: &[u8]) {
        self.0.push(Ev::Write(id, epoch, data.to_vec()));
        // T14: a reentrant attach during on_write — the handoff (W1) already happened, so
        // the nested attach re-binds the generation and the old continuation must abort.
        if let Some(new_epoch) = self.0.arms.write_reattach.take()
            && let Err(e) = attach_feed(id, new_epoch)
        {
            eprintln!("stale_generation_check: reentrant attach during on_write failed: {e}");
        }
        // T15: a reentrant detach without reattach during on_write (the EOF handler detaches
        // the session; the epoch does not change — the W1–W3 window).
        if self.0.arms.write_eof.take() {
            debug_invoke_eof(id, epoch);
        }
    }
}

type R = Result<(), String>;

fn check(cond: bool, what: impl std::fmt::Display) -> R {
    if cond { Ok(()) } else { Err(what.to_string()) }
}

fn check_eq<T: PartialEq + std::fmt::Debug>(got: T, want: T, what: &str) -> R {
    if got == want {
        Ok(())
    } else {
        Err(format!("{what}: got {got:?}, want {want:?}"))
    }
}

/// Pumps queued deliveries (feed posts, EOF posts, deferred deletes, callLater) explicitly.
fn pump(app: &QGuiApplication, passes: u32) {
    for _ in 0..passes {
        app.process_events();
    }
}

/// Feed-mode attach of the live session object holding `id` (the same holder-token check
/// the app's `platform::attach_feed` performs; the example has no registry of its own).
fn attach_feed(id: u64, epoch: u64) -> Result<(), String> {
    let holder = ghostty_session_holder(id);
    if holder == 0 {
        return Err(format!("no session object holds id {id}"));
    }
    attach_ghostty_pty_feed(id, epoch, holder).map_err(|e| e.what().to_owned())
}

/// The first `on_write` payload of `id` (the engine's reply bytes, captured for later
/// assertions in the same test).
fn first_write_data(log: &EventLog, id: u64) -> Option<Vec<u8>> {
    log.for_id(id).into_iter().find_map(|event| match event {
        Ev::Write(_, _, data) => Some(data),
        _ => None,
    })
}

// Session ids (the QML creates exactly these; one id per test keeps every counter isolated).
// Feed tests (no pty needed); 20: T20's re-created incarnation.
const ID_T8F: u64 = 7;
const ID_T10F: u64 = 8;
const ID_T11F: u64 = 9;
const ID_T12: u64 = 10;
const ID_T13: u64 = 11;
const ID_T14: u64 = 12;
const ID_T15: u64 = 13;
const ID_T16: u64 = 14;
const ID_T17: u64 = 15;
const ID_T18F: u64 = 16;
const ID_T19F: u64 = 17;
const ID_U2: u64 = 18;
const ID_T20: u64 = 20;
const ID_T21: u64 = 21;

const ALL_IDS: &[u64] = &[
    ID_T8F, ID_T10F, ID_T11F, ID_T12, ID_T13, ID_T14, ID_T15, ID_T16, ID_T17, ID_T18F, ID_T19F,
    ID_U2, ID_T20,
];

/// Every id that legitimately receives an `on_eof` over the whole run; the final check
/// asserts no other (still live) session was ever finished.
const LEGITIMATE_EOF_IDS: &[u64] = &[ID_T11F, ID_T15, ID_T17, ID_T18F, ID_T19F, ID_T20];

const DSR: &[u8] = b"\x1b[6n"; // the engine replies with a cursor position report
const COLS: u16 = 80;
const ROWS: u16 = 24;

// T8 — a stale flush of a genuinely older generation is a pure observer: counted as a
// stale drop, and the pending buffer touches nothing.
fn t08_stale_flush(_app: &QGuiApplication, log: &Rc<EventLog>) -> R {
    attach_feed(ID_T8F, 10)?;
    attach_feed(ID_T8F, 11)?;
    let drops = debug_stale_drops(ID_T8F);
    debug_invoke_flush(ID_T8F, 10);
    check_eq(
        debug_stale_drops(ID_T8F),
        drops + 1,
        "the stale flush is counted as a drop",
    )?;
    check_eq(
        debug_pending_bytes(ID_T8F),
        0,
        "the pending buffer is untouched",
    )?;
    check(
        !log.for_id(ID_T8F)
            .iter()
            .any(|event| !matches!(event, Ev::Resized(..))),
        "no output/write/EOF crossed to Rust (only the attach's own resize)",
    )?;
    Ok(())
}

// T10 — a stale EOF of an older generation is rejected: no detach, no on_eof, the newer
// transport stays live (identity-only entry, D38).
fn t10_stale_eof_feed(_app: &QGuiApplication, log: &Rc<EventLog>) -> R {
    attach_feed(ID_T10F, 10)?;
    attach_feed(ID_T10F, 11)?;
    let (drops, attached) = (debug_stale_drops(ID_T10F), debug_attached(ID_T10F));
    debug_invoke_eof(ID_T10F, 10);
    check_eq(
        debug_stale_drops(ID_T10F),
        drops + 1,
        "the stale EOF is counted as a drop",
    )?;
    check_eq(
        debug_attached(ID_T10F),
        attached,
        "the newer transport was not detached",
    )?;
    check_eq(
        debug_attach_epoch(ID_T10F),
        11,
        "the generation is untouched",
    )?;
    check(
        !log.for_id(ID_T10F)
            .iter()
            .any(|event| matches!(event, Ev::Eof(..))),
        "no EOF crossed to Rust",
    )?;
    Ok(())
}

// T11 — a normal EOF proven end to end (not merely crash-free): the posted EOF detaches the
// session, delivers exactly one `on_eof` and finishes it; a duplicate report is a no-op.
fn t11_normal_eof(app: &QGuiApplication, log: &Rc<EventLog>) -> R {
    // The posted EOF carries the spawn-captured epoch; the C++ m_feed is still true at
    // delivery (invariant 10 — the Rust detach does not touch it), so it finishes normally.
    let holder = ghostty_session_holder(ID_T11F);
    attach_feed(ID_T11F, 10)?;
    eof_ghostty_pty(ID_T11F, 10);
    pump(app, 5);
    check_eq(
        debug_attached(ID_T11F),
        false,
        "the posted EOF finished the session",
    )?;
    check_eq(debug_attach_epoch(ID_T11F), 10, "identity kept after EOF")?;
    check_eq(
        log.for_id(ID_T11F),
        vec![
            Ev::Resized(ID_T11F, 10, COLS, ROWS), // the attach's stored-size re-apply
            Ev::Eof(ID_T11F, 10),
        ],
        "exactly one on_eof was delivered",
    )?;
    // Finishing never releases the claim (plan §8): only the object's destructor does.
    check_eq(
        ghostty_session_holder(ID_T11F),
        holder,
        "the id claim survives the session's own EOF",
    )?;
    // A duplicate posted EOF: identity passes, then the `!attached && finished` no-op.
    eof_ghostty_pty(ID_T11F, 10);
    pump(app, 5);
    check_eq(
        log.for_id(ID_T11F),
        vec![Ev::Resized(ID_T11F, 10, COLS, ROWS), Ev::Eof(ID_T11F, 10)],
        "the duplicate posted EOF is a no-op",
    )?;
    Ok(())
}

// T12 — a feed post of a retired generation is dropped at delivery time (G6): nothing
// reaches the session, the engine, or any counter.
fn t12_stale_feed_post(app: &QGuiApplication, log: &Rc<EventLog>) -> R {
    attach_feed(ID_T12, 10)?;
    attach_feed(ID_T12, 11)?;
    pump(app, 3);
    let snap = debug_engine_snapshot(ID_T12);
    let drops = debug_stale_drops(ID_T12);
    feed_ghostty_pty(ID_T12, 10, b"late"); // a trailing post of the old generation
    eof_ghostty_pty(ID_T12, 10);
    pump(app, 5);
    check_eq(
        debug_engine_snapshot(ID_T12),
        snap,
        "the engine never saw the stale bytes",
    )?;
    check_eq(
        debug_stale_drops(ID_T12),
        drops,
        "dropped at the delivery lambda, not inside the session",
    )?;
    check_eq(
        debug_attached(ID_T12),
        true,
        "still attached as the current generation",
    )?;
    check_eq(
        debug_attach_epoch(ID_T12),
        11,
        "the generation is untouched",
    )?;
    check_eq(
        log.for_id(ID_T12),
        vec![
            Ev::Resized(ID_T12, 10, COLS, ROWS),
            Ev::Resized(ID_T12, 11, COLS, ROWS),
        ],
        "no output or EOF crossed to Rust for the stale posts",
    )?;
    Ok(())
}

// T13 — every crossing carries the source-side epoch of its emission context, in order; a
// late post of an old generation never appears.
fn t13_generation_tracing(app: &QGuiApplication, log: &Rc<EventLog>) -> R {
    attach_feed(ID_T13, 10)?;
    feed_ghostty_pty(ID_T13, 10, DSR);
    pump(app, 5);
    let reply = first_write_data(log, ID_T13).ok_or("the engine produced no pty reply")?;
    check(!reply.is_empty(), "the pty reply is non-empty")?;
    attach_feed(ID_T13, 12)?;
    feed_ghostty_pty(ID_T13, 12, DSR);
    pump(app, 5);
    // A late post of the retired generation must not appear anywhere.
    feed_ghostty_pty(ID_T13, 10, DSR);
    eof_ghostty_pty(ID_T13, 10);
    pump(app, 5);
    check_eq(
        log.for_id(ID_T13),
        vec![
            Ev::Resized(ID_T13, 10, COLS, ROWS),
            Ev::Out(ID_T13, 10, DSR.to_vec()),
            Ev::Write(ID_T13, 10, reply.clone()),
            Ev::Resized(ID_T13, 12, COLS, ROWS),
            Ev::Out(ID_T13, 12, DSR.to_vec()),
            Ev::Write(ID_T13, 12, reply), // the same engine reply, under its own epoch
        ],
        "each crossing is epoch-tagged and ordered; the late post was dropped",
    )?;
    Ok(())
}

// T14 — a reentrant attach during `on_write`: the handoff (W1) already emptied the shared
// buffer, the nested attach re-binds the generation, and both the flush's post-`on_write`
// identity revalidation (D37) and the drainEvents loop-top reject the old context.
fn t14_reentrant_attach_during_on_write(app: &QGuiApplication, log: &Rc<EventLog>) -> R {
    attach_feed(ID_T14, 10)?;
    log.arms.write_reattach.set(Some(90));
    feed_ghostty_pty(ID_T14, 10, DSR);
    pump(app, 5);
    let reply = first_write_data(log, ID_T14).ok_or("no pty reply")?;
    check_eq(
        debug_attach_epoch(ID_T14),
        90,
        "the reentrant attach's generation is current",
    )?;
    check_eq(
        debug_attached(ID_T14),
        true,
        "attached under the nested generation",
    )?;
    check_eq(
        debug_stale_drops(ID_T14),
        1,
        "the flush's post-on_write identity revalidation counted the drop (D37)",
    )?;
    check_eq(
        debug_pending_bytes(ID_T14),
        0,
        "the reentrant detach inside the nested attach cleared an already-empty buffer (W1)",
    )?;
    check_eq(
        log.for_id(ID_T14),
        vec![
            Ev::Resized(ID_T14, 10, COLS, ROWS),
            Ev::Out(ID_T14, 10, DSR.to_vec()),
            Ev::Write(ID_T14, 10, reply), // handed off before the reentrant attach (W1)
            Ev::Resized(ID_T14, 90, COLS, ROWS), // the nested attach's own resize
        ],
        "the old context aborted after the reentrant attach; nothing further was attributed to it",
    )?;
    Ok(())
}

// T15 — a reentrant detach WITHOUT reattach during `on_write` is safe for three independent
// reasons (W1–W3): the bytes were already handed off (W1), the continuation after the
// identity revalidation touches nothing (W2), and the epoch-keyed writer lane keeps the old
// bytes out of any new writer (W3 — here the recorder itself is the epoch-addressed writer).
// A second engine event (the title) proves the drainEvents loop-top rejects the detached
// context before the next event is attributed to it.
fn t15_reentrant_detach_during_on_write(app: &QGuiApplication, log: &Rc<EventLog>) -> R {
    attach_feed(ID_T15, 10)?;
    log.arms.write_eof.set(true);
    // A DSR first (its reply's flush reentrantly detaches), then a title event (whose
    // iteration must never run).
    feed_ghostty_pty(ID_T15, 10, b"\x1b[6n\x1b]0;TT\x07");
    pump(app, 5);
    let reply = first_write_data(log, ID_T15).ok_or("no pty reply")?;
    check_eq(
        debug_attach_epoch(ID_T15),
        10,
        "identity survives a bare detach (D23: the epoch is never zeroed)",
    )?;
    check_eq(
        debug_attached(ID_T15),
        false,
        "the reentrant EOF detached the session",
    )?;
    check_eq(
        debug_stale_drops(ID_T15),
        1,
        "the drainEvents loop-top rejected the detached context before the title event",
    )?;
    check_eq(
        debug_pending_bytes(ID_T15),
        0,
        "the reentrant detach cleared an already-empty buffer (W1)",
    )?;
    check_eq(
        log.for_id(ID_T15),
        vec![
            Ev::Resized(ID_T15, 10, COLS, ROWS),
            Ev::Out(ID_T15, 10, b"\x1b[6n\x1b]0;TT\x07".to_vec()),
            Ev::Write(ID_T15, 10, reply), // handed off before the reentrant detach (W1)
            Ev::Eof(ID_T15, 10),
        ],
        "the handed-off bytes were delivered once, then the EOF; the title event never ran",
    )?;
    Ok(())
}

// T16 — a reentrant attach during drainEvents (here: during a signal emitted between its
// iterations): the per-iteration activity/identity check rejects the old context before the
// next event is attributed to it, so the pending reply is never flushed for it (G7).
fn t16_reattach_during_drain_events(app: &QGuiApplication, log: &Rc<EventLog>) -> R {
    attach_feed(ID_T16, 10)?;
    // A title event first (the QML handler reentrantly attaches), then the DSR reply event.
    feed_ghostty_pty(ID_T16, 10, b"\x1b]0;New Title\x07\x1b[6n");
    pump(app, 5);
    check_eq(
        debug_attach_epoch(ID_T16),
        90,
        "the reentrant attach's generation is current",
    )?;
    check_eq(
        debug_attached(ID_T16),
        true,
        "attached under the nested generation",
    )?;
    check_eq(
        debug_stale_drops(ID_T16),
        1,
        "the drainEvents loop-top rejected the old context before the next event",
    )?;
    check_eq(
        log.for_id(ID_T16),
        vec![
            Ev::Resized(ID_T16, 10, COLS, ROWS),
            Ev::Out(ID_T16, 10, b"\x1b]0;New Title\x07\x1b[6n".to_vec()),
            Ev::Resized(ID_T16, 90, COLS, ROWS),
        ],
        "the pending reply was never flushed for the old generation",
    )?;
    Ok(())
}

// T17 — a reentrant detach during `on_output` (the D32 window): activity loss aborts before
// the engine feed and drainEvents, while the identity revalidation still passes.
fn t17_reentrant_detach_during_on_output(app: &QGuiApplication, log: &Rc<EventLog>) -> R {
    attach_feed(ID_T17, 10)?;
    let snap = debug_engine_snapshot(ID_T17);
    log.arms.output_eof.set(true);
    feed_ghostty_pty(ID_T17, 10, b"payload");
    pump(app, 5);
    check_eq(
        debug_engine_snapshot(ID_T17),
        snap,
        "the engine never saw the payload (D32: the activity loss aborts first)",
    )?;
    check_eq(
        debug_attach_epoch(ID_T17),
        10,
        "identity unchanged (a bare detach, not a reattach)",
    )?;
    check_eq(
        debug_attached(ID_T17),
        false,
        "the reentrant EOF detached the session",
    )?;
    check_eq(
        debug_stale_drops(ID_T17),
        1,
        "the post-on_output activity check counted the drop",
    )?;
    check_eq(
        log.for_id(ID_T17),
        vec![
            Ev::Resized(ID_T17, 10, COLS, ROWS),
            Ev::Out(ID_T17, 10, b"payload".to_vec()),
            Ev::Eof(ID_T17, 10),
        ],
        "the output was tapped, then the queued EOF delivered",
    )?;
    Ok(())
}

// T18 — a late resize after a detach without reattach proves: (a) the engine grid is
// byte-identical and (b) no `on_resize` is delivered (D39).
fn t18_late_resize_after_detach(app: &QGuiApplication, log: &Rc<EventLog>) -> R {
    attach_feed(ID_T18F, 10)?;
    pump(app, 3);
    let snap = debug_engine_snapshot(ID_T18F);
    let resizes = log.count(ID_T18F, |event| matches!(event, Ev::Resized(..)));
    let drops = debug_stale_drops(ID_T18F);
    debug_invoke_eof(ID_T18F, 10); // detach without reattach
    pump(app, 3);
    debug_invoke_resize(ID_T18F, 10, 10, 5, 8, 16);
    check_eq(
        debug_engine_snapshot(ID_T18F),
        snap,
        "the engine grid is byte-identical after the late resize",
    )?;
    check_eq(
        log.count(ID_T18F, |event| matches!(event, Ev::Resized(..))),
        resizes,
        "no on_resize was delivered",
    )?;
    check_eq(
        debug_stale_drops(ID_T18F),
        drops + 1,
        "the late resize is counted as a drop",
    )?;
    Ok(())
}

// T19 — a flush for a detached (but still current-generation) session is a defined no-op
// (D36): nothing sent to Rust, the pending buffer byte-identical, and the stale-drop counter
// NOT incremented (the epoch is current — this is not a stale drop).
//
// The flush gate is driven through `debugInvokeFlush` (direct `flushPending` entry): every
// production caller activity-checks *before* the call, so only this seam reaches the
// detached-flush branch.
//
// Deviation note (plan rev. 8 vs. the implemented guard): `sendText` has always refused to
// append while detached (a pre-existing `attached()` guard), and `detach()` clears the
// pending buffer, so at flush time a detached session's pending is always empty. The test
// drives the plan's exact sequence (attach → detach → enqueue via the QML handler → flush)
// and asserts byte-identity against the actual buffer; the "bytes appended while detached"
// case therefore cannot arise, and the no-op-ness is proven by the other counters.
fn t19_flush_on_detached(app: &QGuiApplication, log: &Rc<EventLog>) -> R {
    // The attached sendText crossed once; the detached flush must not send anything.
    attach_feed(ID_T19F, 10)?;
    pump(app, 3);
    let writes = log.count(ID_T19F, |event| matches!(event, Ev::Write(..)));
    check_eq(writes, 1, "the attached sendText flushed once (baseline)")?;
    debug_invoke_eof(ID_T19F, 10); // detach; the attachedChanged handler's sendText is refused
    pump(app, 3);
    let (drops, pending) = (debug_stale_drops(ID_T19F), debug_pending_bytes(ID_T19F));
    debug_invoke_flush(ID_T19F, 10);
    check_eq(
        log.count(ID_T19F, |event| matches!(event, Ev::Write(..))),
        writes,
        "nothing sent to Rust for the detached flush",
    )?;
    check_eq(
        debug_pending_bytes(ID_T19F),
        pending,
        "the pending buffer is byte-identical",
    )?;
    check_eq(
        debug_stale_drops(ID_T19F),
        drops,
        "a detached flush is a defined no-op, not a stale drop",
    )?;
    // Reattach (the generation switch): nothing from the detached session survives it, and
    // the only writes ever recorded belong to the attached generations.
    attach_feed(ID_T19F, 11)?;
    check_eq(
        debug_pending_bytes(ID_T19F),
        0,
        "the generation switch left nothing pending",
    )?;
    check_eq(
        debug_attach_epoch(ID_T19F),
        11,
        "the new generation is current",
    )?;
    check_eq(
        log.for_id(ID_T19F),
        vec![
            Ev::Resized(ID_T19F, 10, COLS, ROWS),
            Ev::Write(ID_T19F, 10, b"T19".to_vec()),
            Ev::Eof(ID_T19F, 10),
            Ev::Resized(ID_T19F, 11, COLS, ROWS),
            Ev::Write(ID_T19F, 11, b"T19".to_vec()),
        ],
        "only attached generations' flushes ever crossed to Rust",
    )?;
    Ok(())
}

// T20 — a late EOF after retirement can finish no other incarnation: the trailing posts
// reach only their own (already retired) incarnation, whose finishing is benign (E3); after
// the old object's destruction a legitimate new incarnation of the same id takes the claim,
// and the late posts of the old generation are dropped by the delivery-lambda identity
// compare (E2) — never reaching the new handler. (The route-time rejection E1 itself lives
// in the app's Router; the example proves the bridge-level halves.)
// T21: a view resize that arrives before the first attach (Stage 2.2d: a tab parked at the
// ControlMaster gate) is kept, and the attach's stored-size re-apply reports it.
fn t21_resize_before_first_attach(app: &QGuiApplication, log: &Rc<EventLog>) -> R {
    attach_feed(ID_T21, 10)?;
    pump(app, 3);
    check_eq(
        log.for_id(ID_T21),
        vec![Ev::Resized(ID_T21, 10, 100, 30)],
        "the attach applied the grid laid out before it",
    )
}

fn t20_late_eof_after_retire(app: &QGuiApplication, log: &Rc<EventLog>) -> R {
    let token_a = ghostty_session_holder(ID_T20);
    check(token_a != 0, "the first incarnation holds the id")?;
    attach_feed(ID_T20, 10)?;
    // The retirement race: posts that were already in flight when the tab closed.
    feed_ghostty_pty(ID_T20, 10, b"tail");
    eof_ghostty_pty(ID_T20, 10);
    pump(app, 5);
    check_eq(
        log.for_id(ID_T20),
        vec![
            Ev::Resized(ID_T20, 10, COLS, ROWS),
            Ev::Out(ID_T20, 10, b"tail".to_vec()),
            Ev::Eof(ID_T20, 10),
        ],
        "the trailing posts reached their own incarnation (E3: benign finishing)",
    )?;
    // The QML handler (finishedChanged → callLater) may already have destroyed this
    // incarnation during the pump and re-claimed the id — the restart path's "legitimate
    // new registration after the old object's destruction". Bounded pump until the claim
    // moved. (The claim-retention-until-destruction witness lives in T11, where no swap
    // handler exists.) The log above already proves the EOF was delivered to the OLD
    // incarnation: the delivery-lambda identity compare (`attachEpoch == 10`) had to pass,
    // and no new incarnation existed at delivery time — E3's own-incarnation finishing.
    let token_b = (0..200).find_map(|_| {
        app.process_events();
        let holder = ghostty_session_holder(ID_T20);
        (holder != token_a && holder != 0).then_some(holder)
    });
    let Some(token_b) = token_b else {
        return Err("the id claim never moved to a new incarnation".to_owned());
    };
    check(token_b != token_a, "a new incarnation took the id")?;
    attach_feed(ID_T20, 11)?;
    // The late posts of the OLD incarnation, delivered after the new registration:
    feed_ghostty_pty(ID_T20, 10, b"late");
    eof_ghostty_pty(ID_T20, 10);
    pump(app, 5);
    let events = log.for_id(ID_T20);
    check(
        !events
            .iter()
            .any(|event| matches!(event, Ev::Out(_, _, data) if data.len() == 4 && data.starts_with(b"late"))),
        "the late output post was dropped (E2)",
    )?;
    check_eq(
        events
            .iter()
            .filter(|event| matches!(event, Ev::Eof(..)))
            .count(),
        1,
        "the late EOF never reached the new incarnation (E2)",
    )?;
    check_eq(
        debug_attach_epoch(ID_T20),
        11,
        "the new incarnation's generation is untouched",
    )?;
    check_eq(
        debug_attached(ID_T20),
        true,
        "the new incarnation stayed attached",
    )?;
    // Sanity: the new incarnation still finishes normally on its own EOF.
    eof_ghostty_pty(ID_T20, 11);
    pump(app, 5);
    check_eq(
        debug_attached(ID_T20),
        false,
        "the new incarnation's own EOF works",
    )?;
    Ok(())
}

// U2 — a nested attach during the attach signals themselves (attachFeed runs inside the
// outer attachFeed's attachedChanged emission) is bounded: the nested attach's generation
// wins, the outer continuation only emits, and no rejection is needed.
fn u2_nested_attach_during_attach_signals(_app: &QGuiApplication, log: &Rc<EventLog>) -> R {
    attach_feed(ID_U2, 10)?;
    check_eq(
        debug_attach_epoch(ID_U2),
        88,
        "the nested attach's generation wins",
    )?;
    check_eq(
        debug_attached(ID_U2),
        true,
        "attached under the nested generation",
    )?;
    check_eq(debug_stale_drops(ID_U2), 0, "no rejection was needed")?;
    check_eq(
        log.for_id(ID_U2),
        vec![
            Ev::Resized(ID_U2, 10, COLS, ROWS),
            Ev::Resized(ID_U2, 88, COLS, ROWS),
        ],
        "the outer attach completed its work, then the nested one ran; no corruption",
    )?;
    Ok(())
}

type Test = fn(&QGuiApplication, &Rc<EventLog>) -> R;

const TESTS: &[(&str, Test)] = &[
    ("T8 stale-writable", t08_stale_flush),
    ("T10 stale-EOF/detach", t10_stale_eof_feed),
    ("T11 normal EOF", t11_normal_eof),
    ("T12 stale feed post", t12_stale_feed_post),
    ("T13 generation tracing", t13_generation_tracing),
    (
        "T14 reentrant attach during on_write",
        t14_reentrant_attach_during_on_write,
    ),
    (
        "T15 reentrant detach without reattach during on_write",
        t15_reentrant_detach_during_on_write,
    ),
    (
        "T16 reattach during drainEvents",
        t16_reattach_during_drain_events,
    ),
    (
        "T17 reentrant detach during on_output",
        t17_reentrant_detach_during_on_output,
    ),
    ("T18 late resize after detach", t18_late_resize_after_detach),
    ("T19 flush on detached", t19_flush_on_detached),
    ("T20 late EOF after retire", t20_late_eof_after_retire),
    (
        "T21 grid laid out before the first attach",
        t21_resize_before_first_attach,
    ),
    (
        "U2 nested attach during attach signals",
        u2_nested_attach_during_attach_signals,
    ),
];

pub fn main() {
    register_spike_types();
    let mut app = QGuiApplication::new();
    let mut engine = QQmlApplicationEngine::new();
    let (Some(app), Some(mut engine)) = (app.as_mut(), engine.as_mut()) else {
        eprintln!("cannot create the Qt application");
        std::process::exit(1);
    };
    engine
        .as_mut()
        .on_object_creation_failed(|_, _| {
            eprintln!("cannot load stale_generation_check.qml");
            std::process::exit(1);
        })
        .release();
    engine.load(&QUrl::from_local_file(&QString::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/stale_generation_check.qml"
    ))));
    // The tests only pump the loop; the `Pin<&mut QGuiApplication>` becomes a plain
    // reference (no more Pin-requiring calls in this process).
    let app_ref: &QGuiApplication = &app;

    let log = Rc::new(EventLog {
        events: RefCell::new(Vec::new()),
        arms: Arms::default(),
    });
    if !set_pty_events(Box::new(Recorder(Rc::clone(&log)))) {
        eprintln!("set_pty_events refused the recorder (a handler is already installed)");
        std::process::exit(1);
    }
    // Every session object the QML created must hold its id (its claim succeeded).
    for id in ALL_IDS {
        if ghostty_session_holder(*id) == 0 {
            eprintln!("session object {id} is missing from the bridge registry");
            std::process::exit(1);
        }
    }
    pump(app_ref, 3); // settle the QML scene (deferred creations, bindings)

    let mut failures = 0;
    for (name, test) in TESTS {
        match test(app_ref, &log) {
            Ok(()) => println!("PASS {name}"),
            Err(detail) => {
                failures += 1;
                println!("FAIL {name}: {detail}");
            }
        }
    }
    // No live session may ever have been finished by a stray EOF from another scenario.
    if let Err(detail) = check(
        log.eof_ids()
            .iter()
            .all(|id| LEGITIMATE_EOF_IDS.contains(id)),
        format!("unexpected on_eof receivers: {:?}", log.eof_ids()),
    ) {
        failures += 1;
        println!("FAIL no stray EOF across the whole run: {detail}");
    } else {
        println!("PASS no stray EOF across the whole run");
    }
    if failures > 0 {
        eprintln!("{failures} test(s) failed");
        std::process::exit(1);
    }
    println!("all tests passed");
}
