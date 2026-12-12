//! Terminal tab core: `TerminalCore`, exposed to QML as `Termigator.TerminalCore`, one per
//! tab (created by `qml/terminal/TabSession.qml`).
//!
//! It owns the per-tab terminal state: the
//! process on its pty (`termigator_core::proc::pty`), the tapped output's side work
//! ([`SessionSink`]: distro sniff, OSC 7, session log, asciicast) and the session state machine
//! ([`termigator_core::session_state`]: startup commands, "Session stopped", auto-reconnect,
//! attention marks). The bridge's `ExternalSession` (QML) draws the pty's output (a reader
//! thread in `platform.rs` feeds it); its events come back here through a router (one handler
//! for all sessions, keyed by `sessionId`), queued onto the GUI thread.
//!
//! The state machine is clock-free (ARCHITECTURE.md §5): every call passes the time since this
//! object was made; the one deadline it wants next goes to QML as `timerArm(ms)` (a single-shot
//! `Timer` that calls `tick()`), and what it wants done comes as `effects(list)`: a QVariant
//! list of `{"k": kind, …}` maps ([`effects::effect_json`]) that `TabSession.qml` carries out.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::path::PathBuf;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
#[cfg(not(unix))]
use termigator_core::proto::local_shell::windows_local_dir;

use cxx_qt::{CxxQtThread, CxxQtType, Threading};
use cxx_qt_lib::{QList, QString, QStringList, QVariant};
use serde_json::{Value as J, json};
use termigator_core::config::doc::Value;
use termigator_core::config::model::{
    COPY_ON_SELECT, DEFAULT_SCROLLBACK_LINES, launch_embedded_int, section, strip_space, truthy,
    value_int, value_str,
};
use termigator_core::konsole::{
    XdgDirs, choose_color_scheme, default_appearance, effective_font_size, pick_terminal_font,
};
use termigator_core::proc::pty::{
    Pty, SessionSink, SessionSpec as PtySpec, ShellCommand, SinkEvent, Size, save_output,
};
use termigator_core::proc::sink_worker::SinkWorker;
use termigator_core::proc::supervisor::{AttemptId, Supervisor};
use termigator_core::proc::tab_start::{TabStart, tab_start};
use termigator_core::session_state::{Effect, Event, Session, SessionSpec, StopKey};
use termigator_core::text::osc7::OSC7_SHELL_SNIPPET;
use termigator_core::text::session_log::{LocalTime, auto_log_path_with_home};
use termigator_term_bridge::{PtyEvents, set_pty_events};

use crate::app::gates::Released;
use crate::app::sessions;
use crate::platform;
use crate::shell_qobj::{AppState, AppStateHandle, app_state_handle, borrow_app, injected_app};

mod supervise;
use supervise::{
    StartError, UNAVAILABLE_TEXT, begin_session, poll_pty, resolve_closing, spawn_session_on,
    ungated_line, waiting_text,
};

use crate::gate_start::{Begun, begin_gated, settle};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[namespace = "termigator"]
    unsafe extern "C++" {
        include!("termigator/src/bell_native.h");
        /// The terminal bell's sound (Plasma's beep, Windows' default beep).
        #[rust_name = "play_bell"]
        fn playBell();
    }

    #[namespace = "termigator::terminal"]
    unsafe extern "C++" {
        include!("termigator/src/terminal_native.h");
        #[rust_name = "local_stamp"]
        fn localStamp() -> i64;
        #[rust_name = "installed_families"]
        fn installedFamilies() -> QStringList;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        type TerminalCore = super::TerminalCoreRust;

        /// What the tab has to do ([`super::effect_json`]): a QVariant list of
        /// `{"k": kind, …}` maps, in order.
        #[qsignal]
        fn effects(self: Pin<&mut TerminalCore>, list: QVariant);

        /// The process exited (before the effects that follow from it).
        #[qsignal]
        fn exited(self: Pin<&mut TerminalCore>);

        /// The remote distro was recognised in the output (once): a canonical id.
        #[qsignal]
        fn distro_detected(self: Pin<&mut TerminalCore>, id: QString);

        /// The shell reported its directory with OSC 7.
        #[qsignal]
        fn directory_changed(self: Pin<&mut TerminalCore>, path: QString);

        /// Arm the single-shot timer that calls `tick()` in `ms`; a negative value stops it.
        #[qsignal]
        fn timer_arm(self: Pin<&mut TerminalCore>, ms: i32);

        /// A start that was parked at the gate (Stage 2.2d) failed after the
        /// gate let it through: the same controlled error a synchronous start
        /// returns; `TabSession.qml` shows it and closes the tab.
        #[qsignal]
        fn start_failed(self: Pin<&mut TerminalCore>, err: QString);

        /// Starts the process on a pty and hands it to the `ExternalSession` whose `sessionId`
        /// is `request.session_id`. `request` (JSON): `session_id`, `inner`, `env` (object of
        /// strings), `conn` (the entry or null), `title`, `attempt` (auto-reconnect attempts so
        /// far), `carry_log` (a running log to keep appending to, or ""), `cols`, `rows`.
        /// Returns "" (started, or parked at the ControlMaster gate — the start continues
        /// through `gate_released` and reports a later failure on `startFailed`) or the error
        /// to show (a critical message box).
        #[qinvokable]
        fn start(self: Pin<&mut TerminalCore>, request: &QString) -> QString;

        /// Reaps the child if it exited (QML calls it every second, and the bridge's EOF does).
        #[qinvokable]
        fn poll(self: Pin<&mut TerminalCore>);

        /// The timer armed by `timerArm` fired.
        #[qinvokable]
        fn tick(self: Pin<&mut TerminalCore>);

        /// A key on the "Session stopped" overlay: `key` is `r`, `enter` or `s`; `modifier` is
        /// Ctrl, Alt or Meta held. True when the overlay took it.
        #[qinvokable]
        fn overlay_key(self: Pin<&mut TerminalCore>, key: &QString, modifier: bool) -> bool;

        /// Restart outside the overlay.
        #[qinvokable]
        fn restart_requested(self: Pin<&mut TerminalCore>);

        /// The tab became the current tab of an active window.
        #[qinvokable]
        fn tab_seen(self: Pin<&mut TerminalCore>);

        /// The terminal rang the bell / reported activity; the tab is current / its window active.
        #[qinvokable]
        fn bell(self: Pin<&mut TerminalCore>, current_tab: bool, window_active: bool);
        #[qinvokable]
        fn activity(self: Pin<&mut TerminalCore>, current_tab: bool, window_active: bool);

        /// Starts (appends to) a session log; "" or the error text.
        #[qinvokable]
        fn start_log(self: Pin<&mut TerminalCore>, path: &QString) -> QString;

        /// Stops the session log (nothing when none runs).
        #[qinvokable]
        fn stop_log(self: Pin<&mut TerminalCore>);

        /// The running log's path, or "".
        #[qinvokable]
        fn log_path(self: &TerminalCore) -> QString;

        /// Starts an asciicast recording; "" or the error text.
        #[qinvokable]
        fn start_recording(
            self: Pin<&mut TerminalCore>,
            path: &QString,
            title: &QString,
        ) -> QString;

        /// Finishes the recording.
        #[qinvokable]
        fn stop_recording(self: Pin<&mut TerminalCore>);

        /// The recording's path, or "".
        #[qinvokable]
        fn recording_path(self: &TerminalCore) -> QString;

        /// "Save terminal output": writes `text`; "" or the error text.
        #[qinvokable]
        fn save_output_text(self: &TerminalCore, path: &QString, text: &QString) -> QString;

        /// Kills a live process, closes the log and the recording and drops the session.
        #[qinvokable]
        fn close(self: Pin<&mut TerminalCore>);

        /// True while the process has not exited.
        #[qinvokable]
        fn is_running(self: &TerminalCore) -> bool;

        /// The working folder of a local shell; "" when it cannot be read. Linux reads
        /// `/proc/<pid>/cwd`; Windows maps `reported`, the folder the shell sent with OSC 7
        /// (cmd, PowerShell: `/C:\\dir`; WSL: a Linux path, under `\\\\wsl.localhost\\<distro>`).
        #[qinvokable]
        fn local_cwd(self: &TerminalCore, reported: &QString) -> QString;

        /// The OSC 7 prompt hook typed by "Enable folder tracking in this shell".
        #[qinvokable]
        fn osc7_snippet(self: &TerminalCore) -> QString;

        /// The PID the folder-tracking bootstrap reported (0 = none yet): the root of the Files
        /// panel's terminal-user probe (`remote::terminal_user`).
        #[qinvokable]
        fn shell_pid(self: &TerminalCore) -> i32;

        /// Output chunks so far (wrapping): the Files panel probes only once the terminal is quiet.
        #[qinvokable]
        fn output_count(self: &TerminalCore) -> i32;

        /// `_terminal_look` + the `launch` options of `_apply_tab_options` as a `QVariant`
        /// (`TabSession.qml` reads the properties, no JSON): `history`, `family`, `size`,
        /// `scheme` and the booleans `blinking_cursor`, `bracketed_paste`, `confirm_multiline`,
        /// `copy_on_select`, `paste_on_right_click`, `paste_on_middle_click`, `clipboard_write`
        /// (OSC 52), `attention`, `notify_on_disconnect`. `available` are the terminal's colour
        /// schemes, `dark` the UI palette.
        #[qinvokable]
        fn look(
            self: &TerminalCore,
            conn_json: &QString,
            available: &QStringList,
            dark: bool,
        ) -> QVariant;

        /// `_on_distro_detected`: stores `distro` in the saved entry equal to `conn_json`
        /// (not saved; call `persist`). True when something changed.
        #[qinvokable]
        fn remember_distro(self: &TerminalCore, conn_json: &QString, distro: &QString) -> bool;

        /// `$HOME/<name>`: the suggested file of a save dialog.
        #[qinvokable]
        fn home_file(self: &TerminalCore, name: &QString) -> QString;

        /// The suggested file of a new recording: `~/termigator-recordings/<title>_<date>_<time>.cast`.
        #[qinvokable]
        fn recording_default_path(self: &TerminalCore, title: &QString) -> QString;
    }

    impl cxx_qt::Threading for TerminalCore {}
    impl cxx_qt::Initialize for TerminalCore {}
}

mod effects;
mod helpers;
mod log;
mod look;
mod router;
mod session;
mod start;

use start::ParkedStart;

pub use router::install_router;

pub struct TerminalCoreRust {
    id: u64,
    /// The registration epoch the registry assigned at `start()`; 0 = not started. Every
    /// routed event must carry exactly this epoch (plan §7 sites 4–5); `close()` zeroes it.
    epoch: u64,
    /// Per-instance value proving that a re-registration comes from the same tab object
    /// (registry decision-table case D).
    core_token: u64,
    pty: Option<Pty>,
    /// The tap processing of the session, off the GUI thread (Phase 3): the
    /// worker owns the [`SessionSink`] on its own thread, fed through one
    /// ordered channel; `output_count` and the state machine stay here.
    /// Created with a no-op event callback at construction (nothing flows
    /// before `initialize`) and replaced by the real one there.
    sink: SinkWorker,
    /// The sink worker's generation (P3-4): bumped when the core replaces the
    /// worker (in `initialize`) or closes it; `on_sink_events` drops a batch
    /// whose gen is not current — a late `Cwd` must not reach the next session.
    sink_gen: u64,
    state: Option<Session>,
    base: Instant,
    size: Size,
    armed: Option<Duration>,
    has_exited: bool,
    /// The command line of the session, for [`windows_local_dir`] (which WSL distribution).
    inner: String,
    shell_pid: u32,
    output_count: i32,
    /// The handed-over application state (injected in `initialize`): the config every launch,
    /// log and terminal look reads, borrowed for one call at a time. The `supervisor` above is
    /// a clone of the same state's.
    app: Option<AppStateHandle>,
    /// The one Supervisor of this app instance (a clone of the state's, injected when QML
    /// constructs the object, like FilesCore's — only the `Arc`, never the
    /// `AppStateHandle`; the config is still read through the injected handle). Every terminal
    /// process is one attempt reported to it. `None` before injection: `start()` then
    /// refuses with a controlled error instead of spawning untracked.
    supervisor: Option<Arc<Supervisor>>,
    /// The Supervisor attempt of this terminal's process, while it is still open. Consumed
    /// (set to `None`) the moment it is resolved — an `exited()` from a real reap, or a
    /// `cancelled()` + `exited()` around a real close — so no path can account for it
    /// twice. `cancelled` alone never consumes it: the real outcome still has to arrive
    /// (or the shutdown sweep resolves the attempt).
    attempt: Option<AttemptId>,
    /// A start parked at the ControlMaster gate (Stage 2.2d, D1): the attempt
    /// waits for another login to the same host; `gate_released` launches it
    /// when the gate lets it through. `close()` and a repeated `start()`
    /// withdraw it (D5) — a parked attempt never spawned, so `withdrawn` is
    /// the only resolution it can get.
    parked: Option<ParkedStart>,
}

/// The next per-instance `core_token` (monotonic; a value is never reused).
static NEXT_CORE_TOKEN: AtomicU64 = AtomicU64::new(1);

impl Default for TerminalCoreRust {
    fn default() -> Self {
        Self {
            id: 0,
            epoch: 0,
            core_token: NEXT_CORE_TOKEN.fetch_add(1, Ordering::Relaxed),
            pty: None,
            // A placeholder without a thread: `initialize` replaces it (nothing flows before).
            sink: SinkWorker::spawn_inline(SessionSink::new(), Box::new(|_| {})),
            sink_gen: 0,
            state: None,
            base: Instant::now(),
            size: Size { cols: 80, rows: 24 },
            armed: None,
            has_exited: false,
            inner: String::new(),
            shell_pid: 0,
            output_count: 0,
            app: None,
            supervisor: None,
            attempt: None,
            parked: None,
        }
    }
}

impl TerminalCoreRust {
    /// Runs `f` with the injected shared state (the config every launch reads). The borrow is
    /// held only inside `f` — no Qt call, signal emission or reentrant invokable happens while
    /// it is held (a violation panics on the `try_borrow_mut` guard); Qt work follows after it.
    fn with_state<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> R {
        let mut app = borrow_app(&self.app, "TerminalCore");
        f(&mut app)
    }
}

/// The one Supervisor of this app instance, injected when QML constructs the terminal (the
/// same pattern as FilesCore's): every terminal process becomes one attempt reported to
/// it. The state handle is injected too, so the config and the `Arc` come from the same
/// state, and is borrowed only for one call at a time.
impl cxx_qt::Initialize for qobject::TerminalCore {
    fn initialize(mut self: Pin<&mut Self>) {
        let app = app_state_handle();
        self.as_mut().rust_mut().app = Some(Rc::clone(&app));
        self.as_mut().rust_mut().supervisor = Some(Arc::clone(&app.borrow().supervisor));
        // Phase 3 (P3-4): the worker created at construction had no Qt thread to
        // hand its events to (nothing flows before this); it is replaced by the
        // real one, whose callback queues into this core. The generation is
        // bumped, so a late batch of the old worker is dropped whole.
        let thread = self.qt_thread();
        let mut me = self.as_mut().rust_mut();
        me.sink_gen += 1;
        let worker_gen = me.sink_gen;
        let worker = SinkWorker::spawn(
            SessionSink::new(),
            Box::new(move |events| {
                let _ = thread.queue(move |c: Pin<&mut qobject::TerminalCore>| {
                    c.on_sink_events(worker_gen, events)
                });
            }),
        );
        let mut old = std::mem::replace(&mut me.sink, worker);
        old.close();
    }
}

#[cfg(test)]
mod tests;
