//! Qt bridge: the terminal view, its session object and the application's QML types.
//!
//! Terminal emulation is Rust (`ghostty-vt`); this crate is the thin
//! C++/Qt layer around it, plus KDE integration. The QML names stay the application's own
//! (`QMLTermWidget`, `ExternalSession`), registered by [`register_ghostty_types`].
//!
//! External ptys (ARCHITECTURE.md §4.1, ADR-3): Rust spawns the process
//! (`termigator_core::proc::pty`), QML creates an `ExternalSession { sessionId: N }` and points one or
//! more `QMLTermWidget.session` at it, and [`attach_ghostty_pty_feed`] puts that session in feed
//! mode: a thread in the app reads the pty and calls [`feed_ghostty_pty`], the session feeds the
//! engine and calls the [`PtyEvents`] handler synchronously with every chunk, every size change
//! and EOF; input comes back through [`PtyEvents::write`].
//!
//! Views are disposable, sessions are not: to move a terminal (split, detach, attach), create the
//! new `QMLTermWidget` with `session` set at creation, then destroy the old view; never reassign
//! `session` on a live view (it stays connected to the old session). Destroy every view of a
//! session before the session. MultiExec: [`set_multiexec_targets`]. The view has no zoom of its
//! own: it draws `font` as set, so a zoom kept by the view's owner survives a new view.
//!
//! The view's QML API: `findNext()` + `searchResult`, `selectedText()`,
//! `hotspotUrlAt()` + `linkActivated` (Ctrl+click, scheme allowlist),
//! `confirmMultilinePaste` + `multilinePasteRequested` + `pasteText()`, `copyOnSelect`,
//! `pasteOnRightClick`, `pasteOnMiddleClick` (the primary selection, or the clipboard where the
//! platform has none; Shift overrides a program's mouse reporting), `hasPrimarySelection()`,
//! `bracketedPasteDisabled`; a program's cursor style (DECSCUSR) is drawn from
//! the snapshot. Sessions: `historySize` (negative: unlimited), `history` (the whole scrollback as
//! text, for "Save terminal output"), `clear()`, `bell`, `activity` + `monitorActivity`, and the
//! built-in colour schemes (Konsole's directories are scanned by `termigator-core`). KDE:
//! [`register_toggle_shortcut`], [`set_activation_token`].

pub mod session;

pub use termigator_term::engine;

use std::cell::RefCell;
use std::collections::VecDeque;

use session::SessionEngine;

#[cxx::bridge(namespace = "termigator::term")]
mod ffi {
    unsafe extern "C++" {
        include!("termigator-term-bridge/src/register.h");
        include!("termigator-term-bridge/src/multiexec.h");
        include!("termigator-term-bridge/src/probe.h");
        include!("termigator-term-bridge/src/kde.h");
        include!("termigator-term-bridge/src/window_effects.h");
        include!("termigator-term-bridge/src/terminal_item.h");
        include!("termigator-term-bridge/src/ghostty_session.h");

        /// Registers the `GhosttySpike` and `GhosttySession` QML types for the spikes.
        #[rust_name = "register_spike_types"]
        fn registerSpikeTypes();

        /// Registers `QMLTermWidget`/`ExternalSession`/`MultiExec` on the Ghostty engine.
        #[rust_name = "register_ghostty_types"]
        fn registerGhosttyTypes();

        /// Registers the `Probe` singleton (synthetic platform key events, RSS) in the QML module
        /// `Termigator.Terminal.Probe` 1.0, for examples and headless checks; the app never does.
        #[rust_name = "register_probe_types"]
        fn registerProbeTypes();

        /// Puts a `GhosttySession` in feed mode: output arrives by [`feed_ghostty_pty`], input leaves
        /// through `PtyEvents::write`, resizes through `PtyEvents::resized`. GUI thread only.
        /// `epoch` is the registry-assigned attach generation, `holderToken` the immutable
        /// object token the registry captured at registration: a mismatch throws (site 1,
        /// attach always targets the initiating object).
        #[rust_name = "attach_ghostty_pty_feed_ffi"]
        fn attachPtyFeed(id: u64, epoch: u64, holderToken: u64) -> Result<()>;

        /// Output of a session's pty; any thread, delivered in order on the GUI thread.
        /// The delivery compares `epoch` against the object's own attach generation (G6).
        #[rust_name = "post_feed_pty"]
        fn postFeedPtyGhostty(id: u64, epoch: u64, data: &[u8]);

        /// End of a session's pty; any thread, delivered after the output posted before.
        /// Identity compare as in `postFeedPtyGhostty` (E2).
        #[rust_name = "post_eof_pty"]
        fn postEofPtyGhostty(id: u64, epoch: u64);

        /// Stops the feed reader of `(id, epoch)` from waiting for the GUI thread (back-pressure)
        /// and discards its later output. Any thread; before the pty is closed.
        #[rust_name = "cancel_feed_pty"]
        fn cancelPtyFeedGhostty(id: u64, epoch: u64);

        /// Which `GhosttySession` object currently holds the bridge id — its immutable object
        /// token, `0` = none. The registry's production holder port. GUI thread only.
        #[rust_name = "ghostty_session_holder"]
        fn ghosttySessionHolder(id: u64) -> u64;

        /// Failure path (plan §6/§8): the caller proved the object cannot own the session (its
        /// start failed after registering), so it releases the C++ id claim — only when the
        /// token matches. Never called by `close()`/`retire()`. GUI thread only.
        #[rust_name = "release_session"]
        fn releaseSession(id: u64, holderToken: u64);

        // Test-only seam for the deterministic offscreen tests (commit 3, plan §9): direct
        // entry into the generation-parameterized paths, plus the proof counter (D39).
        #[doc(hidden)]
        #[rust_name = "debug_invoke_eof"]
        fn debugInvokeEof(id: u64, epoch: u64);
        #[doc(hidden)]
        #[rust_name = "debug_invoke_flush"]
        fn debugInvokeFlush(id: u64, epoch: u64);
        #[doc(hidden)]
        #[rust_name = "debug_invoke_resize"]
        fn debugInvokeResize(
            id: u64,
            epoch: u64,
            cols: i32,
            rows: i32,
            cellWidth: i32,
            cellHeight: i32,
        );
        #[doc(hidden)]
        #[rust_name = "debug_attach_epoch"]
        fn debugAttachEpoch(id: u64) -> u64;
        #[doc(hidden)]
        #[rust_name = "debug_attached"]
        fn debugAttached(id: u64) -> bool;
        #[doc(hidden)]
        #[rust_name = "debug_pending_bytes"]
        fn debugPendingBytes(id: u64) -> u64;
        #[doc(hidden)]
        #[rust_name = "debug_stale_drops"]
        fn debugStaleDrops(id: u64) -> u64;
        #[doc(hidden)]
        #[rust_name = "debug_engine_snapshot"]
        fn debugEngineSnapshot(id: u64) -> String;

        /// Sets the sessions MultiExec types into, by `sessionId`; an empty set turns it off. A
        /// key typed in a view of one of them is replayed into the others, each encoding it with
        /// its own Emulation modes (application cursor keys and the like); keys from sessions
        /// outside the set stay local. A replay never reaches its source again and never loops.
        /// GUI thread only.
        #[rust_name = "set_multiexec_targets"]
        fn setMultiExecTargets(ids: &[u64]);

        #[rust_name = "register_toggle_shortcut_ffi"]
        fn registerToggleShortcut() -> bool;

        /// Hands the Wayland activation token that came with `termigator --toggle`/`--show` to the
        /// windowing system: the next `requestActivate()` raises the window with it (on X11 it
        /// becomes the startup id). An empty token does nothing. GUI thread only.
        #[rust_name = "set_activation_token"]
        fn setActivationToken(token: &str);

        /// Every window gets an alpha channel (a see-through terminal background); call before
        /// the first window is created. GUI thread only.
        #[rust_name = "enable_alpha_windows"]
        fn enableAlphaWindows();
    }

    extern "Rust" {
        fn on_output(id: u64, epoch: u64, data: &[u8]);
        fn on_resize(id: u64, epoch: u64, cols: u16, rows: u16, px_width: u16, px_height: u16);
        fn on_write(id: u64, epoch: u64, data: &[u8]);
        fn on_eof(id: u64, epoch: u64);
        fn on_toggle_shortcut();

        // One engine per terminal session.
        type SessionEngine;
        fn new_session_engine(cols: u16, rows: u16, scrollback: i64) -> Box<SessionEngine>;
        fn feed(self: &mut SessionEngine, data: &[u8]);
        fn resize(
            self: &mut SessionEngine,
            cols: u16,
            rows: u16,
            cell_width: u16,
            cell_height: u16,
        );
        fn scroll(self: &mut SessionEngine, delta: i32);
        fn history_text(self: &SessionEngine) -> String;
        fn snapshot_json(self: &mut SessionEngine) -> String;
        fn snapshot_binary(self: &mut SessionEngine) -> Vec<u8>;
        fn events_json(self: &mut SessionEngine) -> String;
        fn scrollbar_json(self: &SessionEngine) -> String;
        fn set_history(self: &mut SessionEngine, lines: i64);
        fn clear(self: &mut SessionEngine);
        fn apply_konsole_default_scheme(self: &mut SessionEngine) -> String;
        fn set_scheme(self: &mut SessionEngine, name: &str) -> bool;
        fn set_scheme_text(self: &mut SessionEngine, text: &str) -> bool;
        fn select(
            self: &mut SessionEngine,
            start_col: u16,
            start_row: u16,
            end_col: u16,
            end_row: u16,
            rectangle: bool,
        );
        fn select_screen(
            self: &mut SessionEngine,
            start_col: u16,
            start_row: u32,
            end_col: u16,
            end_row: u32,
            rectangle: bool,
        );
        fn select_word(self: &mut SessionEngine, col: u16, row: u16);
        fn select_line(self: &mut SessionEngine, col: u16, row: u16);
        fn clear_selection(self: &mut SessionEngine);
        fn selected_text(self: &SessionEngine) -> String;
        fn paste(self: &mut SessionEngine, text: &str) -> Vec<u8>;
        fn paste_mode(self: &mut SessionEngine, text: &str, bracketed: bool) -> Vec<u8>;
        fn bracketed_paste(self: &SessionEngine) -> bool;
        fn paste_is_safe(text: &str) -> bool;
        fn find_next(
            self: &mut SessionEngine,
            needle: &str,
            case_sensitive: bool,
            regex: bool,
            forward: bool,
            current: bool,
        ) -> bool;
        fn url_at(self: &mut SessionEngine, col: u16, row: u16) -> String;
        fn available_schemes() -> Vec<String>;
        fn scrollbar_total(self: &SessionEngine) -> u32;
        fn scrollbar_offset(self: &SessionEngine) -> u32;
        fn scrollbar_len(self: &SessionEngine) -> u32;
        fn scroll_to_row(self: &mut SessionEngine, row: i32);
        fn encode_mouse(
            self: &mut SessionEngine,
            x: u16,
            y: u16,
            button: i32,
            action: i32,
            modifiers: u32,
            cell_size: u32,
        ) -> Vec<u8>;
        fn wheel_target(self: &SessionEngine, modifiers: u32) -> u8;
        fn encode_wheel(
            self: &mut SessionEngine,
            x: u16,
            y: u16,
            steps: i32,
            modifiers: u32,
            cell_size: u32,
        ) -> Vec<u8>;
        fn encode_qt_key(self: &mut SessionEngine, key: i32, modifiers: u32, text: &str)
        -> Vec<u8>;
    }
}

pub use ffi::{
    enable_alpha_windows, register_ghostty_types, register_probe_types, register_spike_types,
    set_activation_token, set_multiexec_targets,
};

/// Test-only seam (plan §9): direct entry into the bridge's generation-parameterized paths
/// and the proof counter, for the deterministic offscreen tests (commit 3).
#[doc(hidden)]
pub use ffi::{
    debug_attach_epoch, debug_attached, debug_engine_snapshot, debug_invoke_eof,
    debug_invoke_flush, debug_invoke_resize, debug_pending_bytes, debug_stale_drops,
};

fn paste_is_safe(text: &str) -> bool {
    SessionEngine::paste_is_safe(text)
}

fn available_schemes() -> Vec<String> {
    SessionEngine::available_schemes()
}

fn new_session_engine(cols: u16, rows: u16, scrollback: i64) -> Box<SessionEngine> {
    let scrollback = usize::try_from(scrollback).ok();
    let build = |cols, rows, scrollback| SessionEngine::new(cols, rows, scrollback);
    // A 1x1 terminal only fails on allocation failure; there is nothing sensible to draw then.
    let engine = build(cols.max(1), rows.max(1), scrollback)
        .or_else(|_| build(1, 1, None))
        .expect("session engine: terminal allocation failed");
    Box::new(engine)
}

/// Receives what `ExternalSession`s see, on the GUI thread, synchronously.
///
/// Every method carries the **source-side epoch** of the emission context (plan §5): the
/// C++ side captured it at attach/emission time and never derives it from a mutable current
/// epoch, so an old event can never pose as a fresh one.
pub trait PtyEvents {
    /// Raw bytes as read from the pty, before the emulation decodes them.
    fn output(&mut self, id: u64, epoch: u64, data: &[u8]);
    /// The emulation changed the window size (the pty is resized by the Rust side); `pixels`
    /// is the text area in pixels (width, height), for TIOCSWINSZ.
    fn resized(&mut self, _id: u64, _epoch: u64, _cols: u16, _rows: u16, _pixels: (u16, u16)) {}
    /// Read returned EOF or EIO: the child side is closed. Reap the child with `try_wait`.
    fn eof(&mut self, id: u64, epoch: u64);
    /// The session wants these bytes written to the pty (queue them, never block).
    fn write(&mut self, _id: u64, _epoch: u64, _data: &[u8]) {}
}

thread_local! {
    static HANDLER: RefCell<Option<Box<dyn PtyEvents>>> = const { RefCell::new(None) };
    static TOGGLE: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
}

/// Installs the handler for all `ExternalSession`s; call on the GUI thread.
///
/// Exactly one handler: a second call is **refused** (`false`) and the active handler is
/// kept, so no router can silently replace another one's view of the sessions (plan §3).
/// Events raised while the handler itself runs (it re-entered the event loop) are delivered,
/// in order, right after it returns.
pub fn set_pty_events(handler: Box<dyn PtyEvents>) -> bool {
    HANDLER.with(|h| {
        let mut guard = h.borrow_mut();
        if guard.is_some() {
            return false;
        }
        *guard = Some(handler);
        true
    })
}

/// An event that came while the handler was running, kept for after it.
enum Pending {
    Output(u64, u64, Vec<u8>),
    Resized(u64, u64, u16, u16, (u16, u16)),
    Eof(u64, u64),
    Write(u64, u64, Vec<u8>),
}

impl Pending {
    fn deliver(self, h: &mut dyn PtyEvents) {
        match self {
            Pending::Output(id, epoch, data) => h.output(id, epoch, &data),
            Pending::Resized(id, epoch, cols, rows, px) => h.resized(id, epoch, cols, rows, px),
            Pending::Eof(id, epoch) => h.eof(id, epoch),
            Pending::Write(id, epoch, data) => h.write(id, epoch, &data),
        }
    }
}

thread_local! {
    static PENDING: RefCell<VecDeque<Pending>> = const { RefCell::new(VecDeque::new()) };
}

/// Runs `f` on the handler; when the handler is busy (this event comes from inside it), `later`
/// makes a copy that is delivered once it returns. Copies only in that case.
fn with_handler(f: impl FnOnce(&mut dyn PtyEvents), later: impl FnOnce() -> Pending) {
    HANDLER.with(|h| {
        let Ok(mut guard) = h.try_borrow_mut() else {
            PENDING.with(|p| p.borrow_mut().push_back(later()));
            return;
        };
        let Some(handler) = guard.as_mut() else {
            return;
        };
        f(handler.as_mut());
        while let Some(ev) = PENDING.with(|p| p.borrow_mut().pop_front()) {
            ev.deliver(handler.as_mut());
        }
    });
}

fn on_output(id: u64, epoch: u64, data: &[u8]) {
    with_handler(
        |h| h.output(id, epoch, data),
        || Pending::Output(id, epoch, data.to_vec()),
    );
}

fn on_resize(id: u64, epoch: u64, cols: u16, rows: u16, px_width: u16, px_height: u16) {
    let px = (px_width, px_height);
    with_handler(
        |h| h.resized(id, epoch, cols, rows, px),
        || Pending::Resized(id, epoch, cols, rows, px),
    );
}

fn on_eof(id: u64, epoch: u64) {
    with_handler(|h| h.eof(id, epoch), || Pending::Eof(id, epoch));
}

fn on_write(id: u64, epoch: u64, data: &[u8]) {
    with_handler(
        |h| h.write(id, epoch, data),
        || Pending::Write(id, epoch, data.to_vec()),
    );
}

/// Which `GhosttySession` object (its immutable object token) currently holds the bridge id;
/// `0` = none. The registry's production holder port. GUI thread only.
pub fn ghostty_session_holder(id: u64) -> u64 {
    ffi::ghostty_session_holder(id)
}

/// Failure path (plan §6/§8): releases the C++ id claim of the object whose start failed
/// after registering (token-checked; a mismatch changes nothing). GUI thread only.
pub fn release_session(id: u64, holder_token: u64) {
    ffi::release_session(id, holder_token);
}

/// Puts the live `GhosttySession` whose `sessionId` is `id` in feed mode (a thread reads the
/// pty and calls [`feed_ghostty_pty`]; input and resizes come back through [`PtyEvents`]).
/// `epoch` is the registry-assigned attach generation, `holder_token` the object token
/// captured at registration; a holder mismatch throws. Fails when no such session exists.
/// GUI thread only.
pub fn attach_ghostty_pty_feed(
    id: u64,
    epoch: u64,
    holder_token: u64,
) -> Result<(), cxx::Exception> {
    ffi::attach_ghostty_pty_feed_ffi(id, epoch, holder_token)
}

/// Delivers pty output to a session; callable from any thread, in order. `epoch` is
/// the generation the reader captured at spawn. Blocks while 8 earlier chunks of the session still
/// wait for the GUI thread (back-pressure, as a full pty gives); never blocks on
/// the GUI thread itself.
pub fn feed_ghostty_pty(id: u64, epoch: u64, data: &[u8]) {
    ffi::post_feed_pty(id, epoch, data);
}

/// Stops the feed reader of `(id, epoch)` from waiting for the GUI thread and discards its later
/// output: call it before closing a pty on the GUI thread (closing a ConPTY may wait
/// for its output to be read).
pub fn cancel_feed_ghostty_pty(id: u64, epoch: u64) {
    ffi::cancel_feed_pty(id, epoch);
}

/// Tells a session its pty is closed; callable from any thread, after the output.
/// `epoch` as in [`feed_ghostty_pty`].
pub fn eof_ghostty_pty(id: u64, epoch: u64) {
    ffi::post_eof_pty(id, epoch);
}

/// Registers the global "Show / hide Termigator" action with KGlobalAccel, with no default key (the
/// user assigns one in System Settings → Shortcuts), and calls `on_toggle` on every press. Call
/// once on the GUI thread after the `QGuiApplication` exists; a later call only replaces the
/// handler. Returns false when KGlobalAccel is unavailable (no kglobalaccel on the session bus).
pub fn register_toggle_shortcut(on_toggle: Box<dyn FnMut()>) -> bool {
    TOGGLE.with(|t| *t.borrow_mut() = Some(on_toggle));
    ffi::register_toggle_shortcut_ffi()
}

fn on_toggle_shortcut() {
    TOGGLE.with(|t| {
        if let Ok(mut guard) = t.try_borrow_mut()
            && let Some(handler) = guard.as_mut()
        {
            handler();
        }
    });
}

#[cfg(test)]
mod reentry_tests {
    use super::*;
    use std::rc::Rc;

    /// Records the events; its first output re-enters, as a nested event loop would.
    struct Nested(Rc<RefCell<Vec<String>>>);

    impl PtyEvents for Nested {
        fn output(&mut self, id: u64, epoch: u64, data: &[u8]) {
            self.0.borrow_mut().push(format!(
                "out {id}/{epoch} {}",
                String::from_utf8_lossy(data)
            ));
            if id == 1 {
                on_output(2, 5, b"inner");
                on_eof(2, 5);
            }
        }
        fn eof(&mut self, id: u64, epoch: u64) {
            self.0.borrow_mut().push(format!("eof {id}/{epoch}"));
        }
    }

    #[test]
    fn events_from_inside_the_handler_come_after_it_in_order() {
        let log = Rc::new(RefCell::new(Vec::new()));
        // Installs only on a fresh handler slot; a previous test's handler on this thread is
        // kept (single-install), which this test tolerates by not asserting the result.
        set_pty_events(Box::new(Nested(Rc::clone(&log))));
        on_output(1, 4, b"outer");
        // The source-side epochs survive the queue: the handler sees the exact epoch each
        // emission context carried (never a derived current one).
        assert_eq!(*log.borrow(), ["out 1/4 outer", "out 2/5 inner", "eof 2/5"]);
    }

    #[test]
    fn repeated_install_never_replaces_the_handler() {
        // Whatever handler is active on this thread (possibly another test's), a second
        // install must be refused, not silently replace it.
        let refused_log = Rc::new(RefCell::new(Vec::new()));
        struct Replacer(Rc<RefCell<Vec<String>>>);
        impl PtyEvents for Replacer {
            fn output(&mut self, _id: u64, _epoch: u64, _data: &[u8]) {
                self.0.borrow_mut().push("replaced".to_owned());
            }
            fn eof(&mut self, _id: u64, _epoch: u64) {
                self.0.borrow_mut().push("replaced".to_owned());
            }
        }
        // May become active (fresh thread) or be refused (a test before this one installed
        // one); either way the next install must not take over.
        set_pty_events(Box::new(Replacer(Rc::new(RefCell::new(Vec::new())))));
        assert!(
            !set_pty_events(Box::new(Replacer(Rc::clone(&refused_log)))),
            "a repeated install must be refused, not silently replace the active handler"
        );
        // The refused handler never receives events.
        on_output(1, 4, b"whatever");
        on_eof(1, 4);
        assert!(refused_log.borrow().is_empty());
    }

    #[test]
    fn resizes_and_writes_from_inside_the_handler_wait_for_it_too() {
        struct Full(Rc<RefCell<Vec<String>>>);
        impl PtyEvents for Full {
            fn output(&mut self, id: u64, _epoch: u64, _data: &[u8]) {
                self.0.borrow_mut().push("out".to_owned());
                on_resize(id, 7, 80, 24, 640, 384);
                on_write(id, 7, b"reply");
            }
            fn eof(&mut self, _id: u64, _epoch: u64) {}
            fn resized(&mut self, id: u64, epoch: u64, cols: u16, rows: u16, px: (u16, u16)) {
                self.0
                    .borrow_mut()
                    .push(format!("size {id}/{epoch} {cols}x{rows} {px:?}"));
            }
            fn write(&mut self, id: u64, epoch: u64, data: &[u8]) {
                let text = String::from_utf8_lossy(data);
                self.0
                    .borrow_mut()
                    .push(format!("write {id}/{epoch} {text}"));
            }
        }
        let log = Rc::new(RefCell::new(Vec::new()));
        // Its own thread: the handler slot of a thread is installed once.
        let installed = set_pty_events(Box::new(Full(Rc::clone(&log))));
        assert!(installed);
        on_output(3, 7, b"x");
        assert_eq!(
            *log.borrow(),
            ["out", "size 3/7 80x24 (640, 384)", "write 3/7 reply"]
        );
    }

    #[test]
    fn a_negative_history_size_means_unlimited_and_zero_cells_become_one() {
        let lines = |scrollback: i64| {
            let mut engine = new_session_engine(10, 3, scrollback);
            for _ in 0..20_000 {
                engine.feed(b"x\r\n");
            }
            engine.scrollbar_total()
        };
        assert!(lines(-1) > 20_000);
        // The emulator trims whole pages, so a limit is approximate.
        assert!(lines(100) < 5_000);
        assert_eq!(new_session_engine(0, 0, -1).scrollbar_len(), 1);
    }

    /// What the view asks before a paste without confirmation.
    #[test]
    fn the_view_is_told_that_a_multiline_paste_is_not_safe() {
        assert!(paste_is_safe("ls -l"));
        assert!(!paste_is_safe("ls\nrm -rf /"));
    }

    #[test]
    fn the_toggle_shortcut_runs_the_registered_handler() {
        let pressed = Rc::new(RefCell::new(0));
        let seen = Rc::clone(&pressed);
        TOGGLE.with(|t| *t.borrow_mut() = Some(Box::new(move || *seen.borrow_mut() += 1)));
        on_toggle_shortcut();
        on_toggle_shortcut();
        assert_eq!(*pressed.borrow(), 2);
        TOGGLE.with(|t| *t.borrow_mut() = None);
    }
}
