//! Application shell: `AppController`, exposed to QML as `Termigator.AppController`.
//!
//! The merged config ([`Value`]) and the layout of the whole UI live in one shared [`AppState`]
//! (GUI thread only; owned by `run()`, which loads it and calls `inject::hand_over` once before
//! QML starts — there is no fallback that would construct a default config implicitly).
//! The controller's typed invokables read and change it and `persist()` writes
//! it; every QObject (the controller and the areas in `<area>_qobj.rs`) holds the state through
//! [`crate::inject::Injected`] and borrows it for one call, and leaves saving
//! to `controller.persist()` in QML, which also emits `configChanged`. It also runs the control socket (`--toggle` / `--show`),
//! registers the KGlobalAccel "Show / hide Termigator" action and hands QML the action table
//! as a QVariant.
//! The other areas add their own `<area>_qobj.rs` rather than growing this object.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use cxx_qt::{CxxQtThread, CxxQtType, Threading};
use cxx_qt_lib::{QList, QSize, QString, QStringList, QUrl, QVariant};
use serde_json::json;
use termigator_core::actions;
use termigator_core::close_action::{self, CloseAction};
use termigator_core::config::doc::{Value, set_in};
use termigator_core::config::environments;
use termigator_core::config::model::section;
use termigator_core::config::save::{self, ConfigError, merge_defaults_owned};
use termigator_core::hosttree::tab_environment;
use termigator_core::paths::{Layout, Paths, ProcessEnv};
use termigator_core::proc::external::follow_window;
use termigator_core::proc::supervisor::{SupEvent, Supervisor};
use termigator_core::proto::ssh::which;
use termigator_core::proto::ssh_master;
use termigator_core::quick_connect::{QuickMatch, quick_completions, quick_label, quick_match};
use termigator_core::quick_history;
use termigator_core::single_instance::{ControlServer, control_socket_path};
use termigator_core::theme;
use termigator_core::update_check;
use termigator_core::vault;
use termigator_core::vault_config::{Seal, seal_pending};
use termigator_core::window::{
    THEME_ICON_NAME, TrayIcon, about_html, about_update_html, actions_json_value, begin_setup,
    choose_tray_icon, close_choice_details, close_question, conflicts_json, dialog_size,
    follow_interval_ms, follow_target, follow_wanted, qt_at_least, save_window_state,
    set_dialog_size, set_window_placement, setup_state, shortcuts_json_value, window_bool,
    window_int,
};

use crate::app::cm_gate::{Budgets, GateKey, ProbeOutcome, ProbeToken};
use crate::app::gates::{GateRegistry, ProbeCmd, Release};

/// Smoke-test mode: when set, the window runs `SmokeCheck.qml`, saves a grab to this path and
/// quits with a status code. Used only by `tests/smoke.rs`.
pub const SMOKE_TEST_ENV: &str = "TERMIGATOR_SMOKE_TEST";

/// Tests only: the update check reads this URL (a `file://` JSON) instead of GitHub, also in
/// smoke-test mode and without the once-a-day limit.
pub const UPDATE_URL_ENV: &str = "TERMIGATOR_UPDATE_URL";

/// How long the gate pump thread waits between supervisor events before it
/// offers the GUI a periodic pump (overdue waiters, due probes) — F4.
const GATE_PUMP_INTERVAL: Duration = Duration::from_millis(100);

/// How long one off-thread control-path probe (`ssh -O check`) may take — F5.
const GATE_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/qsize.h");
        type QSize = cxx_qt_lib::QSize;
        include!("cxx-qt-lib/qurl.h");
        type QUrl = cxx_qt_lib::QUrl;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[namespace = "termigator::shell"]
    unsafe extern "C++" {
        include!("termigator/src/shell_native.h");
        #[rust_name = "about_qt_box"]
        fn aboutQt();
        #[rust_name = "about_termigator_box"]
        fn aboutTermigator(title: &QString, html: &QString);
        #[rust_name = "qt_version"]
        fn qtVersion() -> QString;
        #[rust_name = "theme_icon"]
        fn themeIcon(names: &QString) -> QString;
        #[rust_name = "has_theme_icon"]
        fn hasThemeIcon(name: &QString) -> bool;
        #[rust_name = "set_app_icon"]
        fn setAppIcon(assets_dir: &QString);
        #[rust_name = "apply_fixed_look"]
        fn applyFixedLook(mode: &QString, accent: &QString);
        #[rust_name = "desktop_accent"]
        fn desktopAccent() -> QString;
        #[rust_name = "desktop_motion"]
        fn desktopMotion() -> f64;
        #[rust_name = "wants_dark"]
        fn wantsDark(mode: &QString) -> bool;
        #[rust_name = "apply_theme"]
        fn applyTheme(scheme: &QString, dark: bool, automatic: bool, systemFont: bool);
        #[rust_name = "startup_error"]
        fn startupError(text: &QString, folder: &QString);
        #[rust_name = "instance_not_responding"]
        fn instanceNotResponding();
        #[rust_name = "use_english_texts"]
        fn useEnglishTexts();
        #[rust_name = "install_alt_tap_menu"]
        fn installAltTapMenu();
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(QString, version, READ, CONSTANT)]
        #[qproperty(QVariant, actions_table, READ, CONSTANT)]
        #[qproperty(QString, config_dir, READ, CONSTANT)]
        #[qproperty(QString, about_text, READ, CONSTANT)]
        #[qproperty(QUrl, tray_icon_url, READ, CONSTANT)]
        #[qproperty(QString, tray_icon_name, READ, CONSTANT)]
        #[qproperty(QString, smoke_test_shot, READ, CONSTANT)]
        type AppController = super::AppControllerRust;

        /// `--toggle` / `--show` from the control socket or the global shortcut ("toggle"); any
        /// activation token is already handed to the windowing system.
        #[qsignal]
        fn remote_command(self: Pin<&mut AppController>, command: QString);

        /// A message for a warning box titled "Termigator".
        #[qsignal]
        fn warning(self: Pin<&mut AppController>, text: QString);

        /// The config was saved without new plain-text passwords because the vault is locked:
        /// the UI asks for the master password and saves again.
        #[qsignal]
        fn seal_needed(self: Pin<&mut AppController>);

        /// Follow mode: the window of the external terminal moved or resized; the Termigator window
        /// goes to (`x`, `y`).
        #[qsignal]
        fn follow_move(self: Pin<&mut AppController>, x: i32, y: i32);

        /// The config was saved (the list and the quick-connect completer refresh).
        #[qsignal]
        fn config_changed(self: Pin<&mut AppController>);

        /// `window.follow_konsole` is on and `xdotool` is installed (read once at start).
        #[qinvokable]
        fn follow_enabled(self: &AppController) -> bool;

        /// `int(window.follow_poll_ms or 500)` (at least 1).
        #[qinvokable]
        fn follow_poll_ms(self: &AppController) -> i32;

        /// Qt hands the Wayland compositor what a menu window opens beside, so a submenu flips to
        /// the other side at the screen's edge (Qt 6.11.1+); older Qt slides it over its parent.
        #[qinvokable]
        fn wayland_menus_flip(self: &AppController) -> bool;

        /// One poll of follow mode (the timer's tick): looks the terminal window up on a worker
        /// thread (xdotool may block) and emits `followMove`; `frame_width` is this window's
        /// width. A tick while the previous lookup still runs is skipped.
        #[qinvokable]
        fn follow_tick(self: &AppController, frame_width: i32);

        /// This process runs with the Termigator style (its themes, `look::styled`).
        #[qinvokable]
        fn own_style(self: &AppController) -> bool;

        /// The factor of every animation's length, 0 = none (`window.animations` off, or the
        /// desktop's own setting). The smoke tests run without motion unless
        /// `TERMIGATOR_SMOKE_MOTION` gives a factor.
        #[qinvokable]
        fn motion(self: &AppController) -> f64;

        /// Offer the Termigator style (`termigator_core::window::offer_look`).
        #[qinvokable]
        fn offer_look(self: &AppController) -> bool;

        /// The Termigator style from the next start on (not saved; call `persist`).
        #[qinvokable]
        fn use_own_style(self: &AppController);

        /// The desktop changed between light and dark: the Termigator style's Automatic follows.
        #[qinvokable]
        fn follow_desktop(self: &AppController);

        /// The chosen theme has the shape of Windows 11's controls.
        #[qinvokable]
        fn windows_shape(self: &AppController) -> bool;

        /// The chosen theme sets the bars apart from the window, as Plasma does.
        #[qinvokable]
        fn lifted_bar(self: &AppController) -> bool;

        /// `bool(window.get(key, fallback))`.
        #[qinvokable]
        fn window_bool(self: &AppController, key: &QString, fallback: bool) -> bool;

        /// "first", "offer" or "done" (`termigator_core::window::setup_state`).
        #[qinvokable]
        fn setup_state(self: &AppController) -> QString;

        /// `int(window.get(key) or fallback)`.
        #[qinvokable]
        fn window_int(self: &AppController, key: &QString, fallback: i32) -> i32;

        /// `window.sidebar_side` is "right" (`preferences_qobj::sidebar_side`).
        #[qinvokable]
        fn sidebar_on_right(self: &AppController) -> bool;

        /// The terminal background for the windows: `{"opacity": 0.3..1, "blur": bool}`
        /// (`termigator_core::terminal_background`) as a `QVariant`.
        #[qinvokable]
        fn terminal_background(self: &AppController) -> QVariant;

        /// The colour of environment `name` (an id or display name), `""` when unknown.
        #[qinvokable]
        fn environment_color(self: &AppController, name: &QString) -> QString;

        /// The environment id the tab opened from `conn_json` shows now (`tab_environment`).
        #[qinvokable]
        fn tab_environment(self: &AppController, conn_json: &QString) -> QString;

        /// `[name, fill, ink]` of environment `id` on a `dark` or light window, for its tab; fill
        /// and ink are `""` for one without a colour, the list empty for an unknown one.
        #[qinvokable]
        fn tab_label(self: &AppController, id: &QString, dark: bool) -> QStringList;

        /// `window[key] = value` (not saved; call `persist`).
        #[qinvokable]
        fn set_window_bool(self: &AppController, key: &QString, value: bool);

        /// Saves the config; on failure emits `warning` and returns false.
        #[qinvokable]
        fn persist(self: Pin<&mut AppController>) -> bool;

        /// Settings → Configure Keyboard Shortcuts and the live keys, with the user's bindings:
        /// [`shortcuts_json_value`](super::shortcuts_json_value) as a `QVariant`.
        #[qinvokable]
        fn shortcuts(self: &AppController) -> QVariant;

        /// The conflicts of a draft `{id: [keys]}` (`conflicts_json` as a `QVariant`):
        /// `[{key, first, second, firstKey, secondKey, firstText, secondText}]`.
        #[qinvokable]
        fn shortcut_conflicts(self: &AppController, draft: &QString) -> QVariant;

        /// `{error, note}` for one key or gesture: why it cannot be bound, what it takes over,
        /// as a `QVariant`.
        #[qinvokable]
        fn shortcut_problem(self: &AppController, seq: &QString) -> QVariant;

        /// Stores a draft `{id: [keys]}` (the differences from the defaults) and saves the config;
        /// emits `shortcutsChanged` when something changed. False when saving failed.
        #[qinvokable]
        fn save_shortcuts(self: Pin<&mut AppController>, draft: &QString) -> bool;

        /// The user's key and mouse bindings changed.
        #[qsignal]
        fn shortcuts_changed(self: Pin<&mut AppController>);

        /// The URL to ask for the latest release, `""` when not to check now (`window.check_updates`
        /// off, not due yet: `update_check::State::due`, smoke-test mode). Handing one out counts as
        /// a check.
        #[qinvokable]
        fn update_check_url(self: &AppController) -> QString;

        /// The `If-None-Match` for that request (the stored answer's ETag), `""` for none.
        #[qinvokable]
        fn update_check_etag(self: &AppController) -> QString;

        /// The answer to that request (`status` 0 = no connection, `headers` as
        /// `getAllResponseHeaders()`): `{version, url, body}` of a newer, not skipped release
        /// as a `QVariant` (`body`: the answer to read it from, the stored one on a 304), else
        /// nothing (an error page, a rate limit or a 404 while the repository is private
        /// included).
        #[qinvokable]
        fn update_check_result(
            self: &AppController,
            status: i32,
            headers: &QString,
            body: &QString,
        ) -> QVariant;

        /// "Skip this version": the banner does not come back for `version`.
        #[qinvokable]
        fn skip_update(self: &AppController, version: &QString);

        /// The status bar's corner: `{current, latest, url, newer}` from the last successful
        /// check (`latest` "" before any, or with the check turned off), as a `QVariant`.
        #[qinvokable]
        fn update_status(self: &AppController) -> QVariant;

        /// On exit: window size and sidebar width (and `last_session` dropped unless
        /// `session_restore`); a failed write never blocks closing.
        #[qinvokable]
        fn save_window_state(self: &AppController, width: i32, height: i32, list_width: i32);

        /// The next quit starts Termigator again, with the open tabs reopened (a new interface
        /// style needs a new process: Qt picks it before the first QML is loaded).
        #[qinvokable]
        fn request_restart(self: &AppController);

        /// Before [`save_window_state`](Self::save_window_state): whether the window is maximized
        /// and, with `with_position` (Windows), where its normal geometry was.
        #[qinvokable]
        fn set_window_placement(
            self: &AppController,
            x: i32,
            y: i32,
            with_position: bool,
            maximized: bool,
        );

        /// The close-confirmation question, or "" when the window may close at once.
        #[qinvokable]
        fn close_question(
            self: &AppController,
            sessions: i32,
            transfers: i32,
            tunnels: i32,
            running: &QString,
        ) -> QString;

        /// What the close button does (`termigator_core::close_action`): "ask", "tray" or "exit".
        #[qinvokable]
        fn close_action(self: &AppController) -> QString;

        /// Which branch of `requestClose()` runs now
        /// ([`close_action::close_step`](super::close_step), the exact order of the close
        /// request): "ignore" (already closing), "finish" (a session end: close without
        /// asking), "raise" (a close dialog is open: bring the window forward), "tray" (hide in
        /// the tray), "exit" (quit) or "ask" (the close dialog).
        #[qinvokable]
        fn close_step(
            self: &AppController,
            closed_for_good: bool,
            session_ending: bool,
            dialog_open: bool,
            tray_ready: bool,
        ) -> QString;

        /// Stores the close button's choice (not saved; call `persist`); unknown text is ignored.
        #[qinvokable]
        fn set_close_action(self: &AppController, action: &QString);

        /// The details under the close dialog's question: what Exit would end, "" when nothing runs.
        #[qinvokable]
        fn close_choice_details(
            self: &AppController,
            sessions: i32,
            transfers: i32,
            tunnels: i32,
            running: &QString,
        ) -> QString;

        /// Quick-connect history, then entry labels, without duplicates.
        #[qinvokable]
        fn quick_completions(self: &AppController) -> QStringList;

        /// `{name, color}` of the label the tab opened for quick-connect row `text` gets.
        #[qinvokable]
        fn quick_label(self: &AppController, text: &QString) -> QVariant;

        /// The quick-connect target as a Files host (Commander's place picker): `{entry, label}`
        /// (the saved SSH entry, or one built from `user@host[:port]`) or `{error}`.
        #[qinvokable]
        fn quick_entry(self: &AppController, text: &QString) -> QVariant;

        /// The longer names of the different saved entries sharing the name `text` (connecting to
        /// it is an error); empty when it stands for at most one.
        #[qinvokable]
        fn quick_shared_names(self: &AppController, text: &QString) -> QStringList;

        /// The quick-connect history, newest first (`termigator_core::quick_history`).
        #[qinvokable]
        fn quick_history(self: &AppController) -> QStringList;

        /// Removes one quick-connect history entry (not saved; QML calls `persist()`).
        #[qinvokable]
        fn forget_quick_target(self: &AppController, target: &QString);

        /// Empties the quick-connect history (not saved; QML calls `persist()`).
        #[qinvokable]
        fn clear_quick_history(self: &AppController);

        /// `window.dialog_sizes.<name>`; an empty size when none is stored (ADR-13).
        #[qinvokable]
        fn dialog_size(self: &AppController, name: &QString) -> QSize;

        /// The theme icon for `names` (`a|b`, first found) as the menus get it: the `-symbolic`
        /// variant under styles that tint icons one colour (FluentWinUI3), so a coloured app icon
        /// does not turn into a filled square.
        #[qinvokable]
        fn theme_icon_name(self: &AppController, names: &QString) -> QString;

        /// Stores a dialog size; written with the next save of the config.
        #[qinvokable]
        fn set_dialog_size(self: &AppController, name: &QString, width: i32, height: i32);

        /// File → Open config folder: the folder URL, or "" after a `warning` when it is missing.
        #[qinvokable]
        fn config_folder_url(self: Pin<&mut AppController>) -> QUrl;

        /// Answers and delivers the control-socket commands received since the last call.
        #[qinvokable]
        fn poll_control(self: Pin<&mut AppController>);

        /// Help → About Qt.
        #[qinvokable]
        fn about_qt(self: &AppController);

        /// Help → About Termigator (`QMessageBox::about`-style, application icon).
        #[qinvokable]
        fn about_termigator(self: &AppController, title: &QString);
    }

    impl cxx_qt::Threading for AppController {}
    impl cxx_qt::Initialize for AppController {}
}

/// The layout and the merged config: owned by `run()`, which loads it before the QApplication
/// exists and hands it over before the QML engine starts ([`crate::inject::hand_over`], which
/// replaces the stored state), then shared by every QObject through the
/// [`crate::inject::Injected`] taken in its `initialize()` for the rest of the event loop.
pub struct AppState {
    pub paths: Paths,
    pub cfg: Value,
    /// Pid of the last external terminal started for follow mode.
    pub last_konsole_pid: Option<u32>,
    /// The one supervisor of this app instance, born with the state and handed out only as
    /// `Arc` clones (never a global, never a second instance): the Files QObjects inject a
    /// clone at construction and report every SSH helper attempt's lifecycle to it. Workers
    /// receive only the `Arc`, never this handle or any borrow of the state.
    pub supervisor: std::sync::Arc<Supervisor>,
    /// The ControlMaster gate registry (Stage 2.1f, F1): GUI thread only — it
    /// stores `FnOnce` callbacks and is therefore not `Send` — created here
    /// with the default budgets and driven by `AppController`'s gate methods.
    pub gates: GateRegistry,
    /// The terminal lines whose folder-tracking start already failed in this run
    /// (`Effect::RetryPlain`): later tabs of the same line start plainly at once
    /// (`crate::terminal_qobj::needs_plain_shell`). GUI thread only, like the rest.
    pub plain_shell_lines: Vec<String>,
    /// The transfer queues registered by name (`TransfersCore.registerQueue`): the thread-safe
    /// way onto each object, so other QObjects hand a job to a queue
    /// (`crate::transfers_qobj::queue_scp`) without holding a reference to it. An entry is not
    /// removed on close: `queue()` on a dead object only returns `Err`. GUI thread only.
    pub transfer_queues:
        HashMap<String, CxxQtThread<crate::transfers_qobj::qobject::TransfersCore>>,
    /// The connection each Commander side currently shows, by `(queue id, owner)` ("left" /
    /// "right"), so the other side's host-to-host relay can reach both hosts without exposing
    /// the connections (or their passwords) to QML. GUI thread only; never logged.
    /// (queue id, owner) → (the publishing panel's token, its connection).
    pub commander_conns: HashMap<(String, String), (usize, Value)>,
    /// Set by `requestRestart`: `main` starts a new process after the event loop ends (the
    /// session is kept for the new process). GUI thread only.
    pub restart: bool,
    /// The pending update: the installer armed by `prepare_install` and the one the last
    /// signature check passed. GUI thread only.
    pub update: crate::update_qobj::UpdateRun,
}

impl AppState {
    /// `merge_defaults(load_config())` for the active layout (ADR-13).
    pub fn load() -> Result<AppState, ConfigError> {
        let paths = app_paths();
        save::tighten_modes(&paths);
        termigator_core::remote::listing::clear_edit_cache();
        let mut cfg = merge_defaults_owned(save::load(&paths)?);
        begin_setup(&mut cfg, &paths);
        Ok(AppState {
            paths,
            cfg,
            last_konsole_pid: None,
            supervisor: std::sync::Arc::new(Supervisor::new()),
            gates: GateRegistry::new(Budgets::default()),
            plain_shell_lines: Vec::new(),
            transfer_queues: HashMap::new(),
            commander_conns: HashMap::new(),
            restart: false,
            update: Default::default(),
        })
    }
}

pub(crate) fn app_paths() -> Paths {
    Paths::resolve(
        Layout::ACTIVE,
        &ProcessEnv,
        &source_root().unwrap_or_default(),
    )
}

thread_local! {
    static CONTROL: RefCell<Option<ControlServer>> = const { RefCell::new(None) };
}

/// `window.single_instance` (on by default), read without [`AppState::load`]: a start that only
/// hands over to the running Termigator must not touch what that one uses (file modes, edit cache).
pub fn single_instance_wanted() -> bool {
    save::load(&app_paths()).map_or(true, |cfg| window_bool(&cfg, "single_instance", true))
}

/// The control server [`run`](crate::run) claimed before Qt existed, for `AppController`.
pub fn hand_over_control(server: ControlServer) {
    CONTROL.with(|c| *c.borrow_mut() = Some(server));
}

/// Drops a handed-over server nobody took (the window never came up), freeing the place.
pub fn release_control() {
    drop(CONTROL.with(|c| c.borrow_mut().take()));
}

const BUNDLED_TRAY_ICON: &str = "qrc:/qt/qml/Termigator/qml/assets/icons/termigator-64.png";

/// The source tree of a development build, the base of `assets/` there. A release build has
/// none: the building machine's path must not end up in the binary.
#[cfg(debug_assertions)]
fn source_root() -> Option<PathBuf> {
    Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."))
}

#[cfg(not(debug_assertions))]
fn source_root() -> Option<PathBuf> {
    None
}

pub struct AppControllerRust {
    /// The handed-over application state, taken in `initialize` (audit L-2): the one state
    /// every invokable reads and `persist()` saves.
    deps: crate::inject::Injected,
    control: Option<ControlServer>,
    version: QString,
    actions_table: QVariant,
    config_dir: QString,
    about_text: QString,
    tray_icon_url: QUrl,
    tray_icon_name: QString,
    smoke_test_shot: QString,
    seal_warned: bool,
}

/// Whether to warn about passwords that could not be encrypted: once, not at every save, until
/// a save succeeds in encrypting them.
fn warn_unsealed(seal: Seal, warned: &mut bool) -> bool {
    let first = seal == Seal::Failed && !*warned;
    match seal {
        Seal::Failed => *warned = true,
        Seal::Nothing | Seal::Sealed => *warned = false,
        Seal::NeedsUnlock => {}
    }
    first
}

impl Default for AppControllerRust {
    fn default() -> Self {
        let version = env!("CARGO_PKG_VERSION");
        let tray = choose_tray_icon(
            qobject::has_theme_icon(&QString::from(THEME_ICON_NAME)),
            &source_root()
                .map(|r| r.join("assets/termigator-icon.png"))
                .unwrap_or_default(),
        );
        let shot = std::env::var_os(SMOKE_TEST_ENV).unwrap_or_default();
        let resolve_icon = |names: &str| qobject::theme_icon(&QString::from(names)).to_string();
        Self {
            deps: crate::inject::Injected::default(),
            seal_warned: false,
            config_dir: QString::from(app_paths().config_dir.to_string_lossy().as_ref()),
            control: None,
            version: QString::from(version),
            actions_table: crate::qml_variant::from_json(&actions_json_value(&resolve_icon)),
            about_text: QString::from(
                about_html(version, &qobject::qt_version().to_string()).as_str(),
            ),
            tray_icon_url: match &tray {
                TrayIcon::File(icon) => {
                    QUrl::from_local_file(&QString::from(icon.to_string_lossy().as_ref()))
                }
                TrayIcon::Bundled => QUrl::from(BUNDLED_TRAY_ICON),
                TrayIcon::Theme(_) => QUrl::default(),
            },
            tray_icon_name: match tray {
                TrayIcon::Theme(name) => QString::from(name),
                _ => QString::default(),
            },
            smoke_test_shot: QString::from(shot.to_string_lossy().as_ref()),
        }
    }
}

impl cxx_qt::Initialize for qobject::AppController {
    fn initialize(mut self: Pin<&mut Self>) {
        // Injected once, when QML constructs the controller: the one state every invokable
        // reads and `persist()` saves. There is no fallback — a missing `hand_over` fails here,
        // loudly.
        self.as_mut().rust_mut().deps = crate::inject::Injected::from_root();
        // The source tree's assets in a development build, else the copy compiled into the app
        // (an installed build without the hicolor theme icon, e.g. on Windows).
        let assets = match source_root().map(|r| r.join("assets")) {
            Some(dir) if dir.is_dir() => dir.to_string_lossy().into_owned(),
            _ => ":/qt/qml/Termigator/qml/assets".to_owned(),
        };
        qobject::set_app_icon(&QString::from(assets.as_str()));
        // Claimed at start in single-instance mode. Otherwise: no private runtime directory, no
        // socket; a second Termigator leaves it to the first; a failure to listen only costs
        // `--toggle` (ignored the same way).
        let control = CONTROL.with(|c| c.borrow_mut().take()).or_else(|| {
            control_socket_path(&ProcessEnv)
                .and_then(|path| ControlServer::start(&path).ok().flatten())
        });
        self.as_mut().rust_mut().control = control;
        // The smoke test must not register a component in the user's KGlobalAccel.
        if self.smoke_test_shot.is_empty() {
            let thread = self.qt_thread();
            termigator_term_bridge::register_toggle_shortcut(Box::new(move || {
                let _ = thread.queue(|c| c.remote_command(QString::from("toggle")));
            }));
        }
        // Stage 2.1f (F3): the supervisor's event receiver goes to exactly one
        // consumer — this controller, through `queue` into the GUI thread. The
        // old drain thread is gone; `gate_event` now drives the ControlMaster
        // gate. Without this object (a smoke run without `ShellWindow`) nobody
        // takes the receiver: the events wait in the channel until the process
        // ends, which is short and acceptable.
        let receiver = self.deps.state("AppController").supervisor.take_receiver();
        if let Some(rx) = receiver {
            // The busy flag lives in the registry (C4): published at the end of
            // every state-changing method, so an `acquire` from Files wakes
            // this pump too.
            let busy = self.deps.state("AppController").gates.busy_flag();
            let thread = self.qt_thread();
            let started = std::thread::Builder::new()
                .name("termigator-gate-pump".to_owned())
                .spawn(move || {
                    loop {
                        match rx.recv_timeout(GATE_PUMP_INTERVAL) {
                            Ok(event) => {
                                if thread.queue(move |c| c.gate_event(event)).is_err() {
                                    break; // the object is gone: nothing to feed
                                }
                            }
                            Err(RecvTimeoutError::Timeout) => {
                                // Only wake the GUI when the registry has work:
                                // otherwise the thread just waits again (F4).
                                if busy.load(Ordering::Acquire)
                                    && thread.queue(|c| c.gate_pump()).is_err()
                                {
                                    break;
                                }
                            }
                            Err(RecvTimeoutError::Disconnected) => break,
                        }
                    }
                });
            if let Err(e) = started {
                // The receiver is gone with the closure: later events count as
                // undelivered.
                eprintln!("termigator: cannot start the gate pump thread: {e}");
            }
        }
    }
}

impl AppControllerRust {
    /// Runs `f` with the injected shared state (the config every invokable reads and
    /// `persist()` saves). The borrow is held only inside `f` — no Qt call, signal emission or
    /// reentrant invokable happens while it is held (a violation panics on the
    /// `try_borrow_mut` guard); Qt work follows after it ends.
    fn with_state<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> R {
        let mut app = self.deps.state("AppController");
        f(&mut app)
    }
}

impl qobject::AppController {
    fn wayland_menus_flip(&self) -> bool {
        qt_at_least(&qobject::qt_version().to_string(), [6, 11, 1])
    }

    fn follow_enabled(&self) -> bool {
        let found = which("xdotool", std::env::var("PATH").ok().as_deref()).is_some();
        self.with_state(|app| follow_wanted(&app.cfg, found))
    }

    fn follow_poll_ms(&self) -> i32 {
        self.with_state(|app| follow_interval_ms(&app.cfg))
    }

    fn follow_tick(&self, frame_width: i32) {
        use std::sync::atomic::{AtomicBool, Ordering};
        static BUSY: AtomicBool = AtomicBool::new(false);
        if BUSY.swap(true, Ordering::AcqRel) {
            return;
        }
        let pid = self.with_state(|app| app.last_konsole_pid).unwrap_or(0);
        let thread = self.qt_thread();
        if let Err(e) = std::thread::Builder::new()
            .name("termigator-follow".to_owned())
            .spawn(move || {
                let target = follow_window(pid).and_then(|geo| follow_target(geo, frame_width));
                if let Some((x, y)) = target {
                    let _ = thread.queue(move |c| c.follow_move(x, y));
                }
                BUSY.store(false, Ordering::Release);
            })
        {
            // The tick must not stay busy forever: release and go on (P4-5).
            BUSY.store(false, Ordering::Release);
            eprintln!("termigator: cannot start the follow thread: {e}");
        }
    }

    // ---- ControlMaster gate (Stage 2.1f) ------------------------------------------------
    //
    // Ordinary Rust methods (not invokables, not in the bridge): the pump thread
    // reaches them through `qt_thread().queue`. Each runs its registry operation
    // under one `with_state` borrow, publishes `busy` for the pump thread, and only
    // then — outside the borrow (F2) — fires the releases and starts the probe
    // threads. A probe result re-enters here through `gate_probe_result`.

    /// One supervisor event reached the GUI thread: hand it to the registry,
    /// then run the pump logic (due probes go out at once, not after 100 ms).
    fn gate_event(self: Pin<&mut Self>, event: SupEvent) {
        self.gate_step(move |registry, now| registry.on_event(&event, now));
    }

    /// The pump thread's periodic tick: overdue waiters are released and due
    /// probes are asked for.
    fn gate_pump(self: Pin<&mut Self>) {
        self.gate_step(|_, _| Vec::new());
    }

    /// A control-path probe answered off-thread: hand the outcome to its gate,
    /// then run the pump logic.
    fn gate_probe_result(
        self: Pin<&mut Self>,
        key: GateKey,
        token: ProbeToken,
        outcome: ProbeOutcome,
    ) {
        self.gate_step(move |registry, now| registry.probe_result(&key, token, outcome, now));
    }

    /// The shared body of the gate methods: one registry operation plus the
    /// pump, `busy` published for the pump thread, releases fired outside the
    /// `with_state` borrow, every probe run on its own short thread (F5).
    fn gate_step(
        mut self: Pin<&mut Self>,
        op: impl FnOnce(&mut GateRegistry, u64) -> Vec<Release>,
    ) {
        let (releases, probes) = self.with_state(|app| {
            let now = app.gates.now_ms();
            let mut releases = op(&mut app.gates, now);
            // Every step pumps: a state change (holder exited, probe answered) sends its
            // probe now, not on the next 100 ms tick. `pump` publishes `busy` (C4).
            let (overdue, probes) = app.gates.pump(now);
            releases.extend(overdue);
            (releases, probes)
        });
        for release in releases {
            release.fire();
        }
        for (key, token, cmd) in probes {
            self.as_mut().gate_probe(key, token, cmd);
        }
    }

    /// Runs one control-path probe off-thread and queues its answer back into
    /// `gate_probe_result`. A probe thread that cannot even start is answered
    /// at once with `Inconclusive`: it frees the gate's "in flight" slot
    /// without claiming anything about the master.
    fn gate_probe(mut self: Pin<&mut Self>, key: GateKey, token: ProbeToken, cmd: ProbeCmd) {
        let thread = self.qt_thread();
        let fallback_key = key.clone();
        let run = move || {
            let outcome = GateRegistry::probe_outcome(ssh_master::master_check(
                &cmd.argv,
                &cmd.env,
                GATE_PROBE_TIMEOUT,
            ));
            let _ = thread.queue(move |c| c.gate_probe_result(key, token, outcome));
        };
        if let Err(e) = std::thread::Builder::new()
            .name("termigator-gate-probe".to_owned())
            .spawn(run)
        {
            eprintln!("termigator: cannot start the gate probe thread: {e}");
            self.as_mut()
                .gate_probe_result(fallback_key, token, ProbeOutcome::Inconclusive);
        }
    }

    fn window_bool(&self, key: &QString, fallback: bool) -> bool {
        self.with_state(|app| window_bool(&app.cfg, &key.to_string(), fallback))
    }

    fn own_style(&self) -> bool {
        crate::look::styled()
    }

    fn motion(&self) -> f64 {
        if !self.with_state(|app| window_bool(&app.cfg, "animations", true)) {
            return 0.0;
        }
        if self.smoke_test_shot.is_empty() {
            return qobject::desktop_motion();
        }
        std::env::var("TERMIGATOR_SMOKE_MOTION")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0)
    }

    fn offer_look(&self) -> bool {
        self.with_state(|app| termigator_core::window::offer_look(&app.cfg))
    }

    fn use_own_style(&self) {
        self.with_state(|app| termigator_core::window::use_own_style(&mut app.cfg));
    }

    fn follow_desktop(&self) {
        let choice = self.with_state(|app| crate::look::choice(&app.cfg));
        if choice.0 == "auto" && crate::look::styled() {
            crate::look::apply(&choice);
        }
    }

    fn windows_shape(&self) -> bool {
        self.with_state(|app| termigator_core::theme::configured(&app.cfg).windows)
    }

    fn lifted_bar(&self) -> bool {
        self.with_state(|app| termigator_core::theme::configured(&app.cfg).lifted_bar())
    }

    fn setup_state(&self) -> QString {
        QString::from(self.with_state(|app| setup_state(&app.cfg)))
    }

    fn window_int(&self, key: &QString, fallback: i32) -> i32 {
        let v = self.with_state(|app| window_int(&app.cfg, &key.to_string(), i64::from(fallback)));
        i32::try_from(v).unwrap_or(fallback)
    }

    fn sidebar_on_right(&self) -> bool {
        self.with_state(|app| crate::preferences_qobj::sidebar_side(&app.cfg) == "right")
    }

    fn terminal_background(&self) -> QVariant {
        let bg = self.with_state(|app| {
            termigator_core::terminal_background::configured(
                &crate::look::launch(&app.cfg),
                &termigator_core::konsole::XdgDirs::from_env(),
            )
        });
        crate::qml_variant::from_json(
            &json!({ "opacity": bg.opacity as f64 / 100.0, "blur": bg.blur }),
        )
    }

    fn environment_color(&self, name: &QString) -> QString {
        QString::from(
            self.with_state(|app| environments::color(&app.cfg, &name.to_string()))
                .as_str(),
        )
    }

    fn tab_environment(&self, conn_json: &QString) -> QString {
        let conn = crate::qml_json::value("tab_environment", &conn_json.to_string())
            .map(|j| Value::from_json(&j));
        QString::from(
            conn.map_or_else(String::new, |conn| {
                self.with_state(|app| tab_environment(&app.cfg, &conn))
            })
            .as_str(),
        )
    }

    fn tab_label(&self, id: &QString, dark: bool) -> QStringList {
        let id = id.to_string();
        let list: Vec<String> = self.with_state(|app| {
            let name = environments::name(&app.cfg, &id);
            if name.is_empty() {
                return Vec::new();
            }
            let hex = |c: theme::Rgb| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
            let (fill, ink) = theme::parse_rgb(&environments::color(&app.cfg, &id))
                .map(|c| theme::label_paint(theme::configured(&app.cfg), dark, c))
                .map_or_else(Default::default, |(f, i)| (hex(f), hex(i)));
            vec![name, fill, ink]
        });
        QStringList::from(
            &list
                .iter()
                .map(|s| QString::from(s.as_str()))
                .collect::<QList<_>>(),
        )
    }

    fn set_window_bool(&self, key: &QString, value: bool) {
        let key = key.to_string();
        self.with_state(|app| set_in(&mut app.cfg, &["window", &key], Value::Bool(value)));
    }

    fn update_check_url(&self) -> QString {
        // Tests point this at a local file; it also lifts the smoke-test and once-a-day limits.
        let forced = std::env::var(UPDATE_URL_ENV).ok().filter(|u| !u.is_empty());
        if forced.is_none() && std::env::var_os(SMOKE_TEST_ENV).is_some() {
            return QString::default();
        }
        let url = self.with_state(|app| {
            if !window_bool(&app.cfg, "check_updates", true) {
                return None;
            }
            let dir = &app.paths.config_dir;
            let mut state = update_check::State::load(dir);
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            if forced.is_none() && !state.due(now) {
                return None;
            }
            state.begin(now);
            if let Err(e) = state.save(dir) {
                eprintln!(
                    "termigator: update check: cannot save {}: {e}",
                    update_check::STATE_FILE
                );
            }
            forced.clone().or_else(update_check::latest_release_url)
        });
        QString::from(url.unwrap_or_default().as_str())
    }

    fn update_check_etag(&self) -> QString {
        let etag = self.with_state(|app| {
            update_check::State::load(&app.paths.config_dir)
                .etag()
                .to_owned()
        });
        QString::from(etag.as_str())
    }

    fn update_check_result(&self, status: i32, headers: &QString, body: &QString) -> QVariant {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let found = self.with_state(|app| {
            let dir = &app.paths.config_dir;
            let mut state = update_check::State::load(dir);
            let used = state.answer(now, status, &headers.to_string(), &body.to_string());
            if let Err(e) = state.save(dir) {
                eprintln!(
                    "termigator: update check: cannot save {}: {e}",
                    update_check::STATE_FILE
                );
            }
            let body = used?;
            update_check::newer_release(&body, env!("CARGO_PKG_VERSION"), &state.skipped)
                .map(|r| json!({"version": r.version, "url": r.url, "body": body}))
        });
        crate::qml_variant::from_json(&found.unwrap_or(serde_json::Value::Null))
    }

    fn update_status(&self) -> QVariant {
        let current = env!("CARGO_PKG_VERSION");
        let latest = self.with_state(|app| {
            window_bool(&app.cfg, "check_updates", true)
                .then(|| update_check::State::load(&app.paths.config_dir).latest)
                .flatten()
        });
        let (version, url) = latest.map_or((String::new(), String::new()), |r| (r.version, r.url));
        let newer = update_check::is_newer(&version, current);
        crate::qml_variant::from_json(
            &json!({"current": current, "latest": version, "url": url, "newer": newer}),
        )
    }

    fn skip_update(&self, version: &QString) {
        self.with_state(|app| {
            let dir = &app.paths.config_dir;
            let mut state = update_check::State::load(dir);
            state.skipped = version.to_string();
            if let Err(e) = state.save(dir) {
                eprintln!(
                    "termigator: update check: cannot save {}: {e}",
                    update_check::STATE_FILE
                );
            }
        });
    }

    fn persist(mut self: Pin<&mut Self>) -> bool {
        // New plain-text passwords are encrypted first. Without
        // the key in memory they stay out of the file and `seal_needed` makes the UI ask.
        let seal = self.with_state(|app| seal_pending(&mut app.cfg));
        // Turned off: the footer's own connections end now, not with their sessions.
        if !self.with_state(|app| window_bool(&app.cfg, "resource_footer", true)) {
            termigator_core::remote::footer_shell::close_all();
        }
        match self.with_state(|app| save_config(&app.paths, &app.cfg)) {
            Ok(()) => {
                self.as_mut().config_changed();
                if seal == Seal::NeedsUnlock {
                    self.as_mut().seal_needed();
                }
                if warn_unsealed(seal, &mut self.as_mut().rust_mut().seal_warned) {
                    self.as_mut().warning(QString::from(
                        "One or more passwords could not be encrypted, so the new passwords were not saved. They are kept until you quit.",
                    ));
                }
                true
            }
            Err(e) => {
                let text = format!("Could not save config.yaml: {e}");
                self.as_mut().warning(QString::from(text.as_str()));
                false
            }
        }
    }

    fn shortcuts(&self) -> QVariant {
        let b = self.with_state(|app| actions::bindings(&app.cfg));
        crate::qml_variant::from_json(&shortcuts_json_value(&b))
    }

    fn shortcut_conflicts(&self, draft: &QString) -> QVariant {
        let b = draft_bindings("shortcutConflicts", draft);
        crate::qml_variant::from_json(&conflicts_json(&b))
    }

    fn shortcut_problem(&self, seq: &QString) -> QVariant {
        let seq = seq.to_string();
        let error = actions::problem(&seq).unwrap_or("");
        crate::qml_variant::from_json(&json!({"error": error, "note": actions::side_effect(&seq)}))
    }

    fn save_shortcuts(mut self: Pin<&mut Self>, draft: &QString) -> bool {
        let b = draft_bindings("saveShortcuts", draft);
        if !self.with_state(|app| actions::set_bindings(&mut app.cfg, &b)) {
            return true;
        }
        let saved = self.as_mut().persist();
        self.as_mut().shortcuts_changed();
        saved
    }

    fn save_window_state(&self, width: i32, height: i32, list_width: i32) {
        self.with_state(|app| {
            save_window_state(&mut app.cfg, app.restart, width, height, list_width);
            let _ = save_config(&app.paths, &app.cfg); // closing anyway — never block exit
        });
    }

    fn request_restart(&self) {
        self.with_state(|app| app.restart = true);
    }

    fn set_window_placement(&self, x: i32, y: i32, with_position: bool, maximized: bool) {
        self.with_state(|app| {
            set_window_placement(&mut app.cfg, with_position.then_some((x, y)), maximized);
        });
    }

    fn close_question(
        &self,
        sessions: i32,
        transfers: i32,
        tunnels: i32,
        running: &QString,
    ) -> QString {
        let q = crate::panes_qobj::with_running_tabs("close_question", running, |running| {
            self.with_state(|app| close_question(&app.cfg, sessions, transfers, tunnels, running))
        });
        QString::from(q.as_deref().unwrap_or(""))
    }

    fn close_action(&self) -> QString {
        QString::from(
            self.with_state(|app| close_action::configured(&app.cfg))
                .as_str(),
        )
    }

    fn close_step(
        &self,
        closed_for_good: bool,
        session_ending: bool,
        dialog_open: bool,
        tray_ready: bool,
    ) -> QString {
        let action = self.with_state(|app| close_action::configured(&app.cfg));
        let state = close_action::CloseState {
            closed_for_good,
            session_ending,
            dialog_open,
            tray_ready,
            action,
        };
        QString::from(close_action::close_step(&state).as_str())
    }

    fn set_close_action(&self, action: &QString) {
        if let Some(action) = CloseAction::parse(&action.to_string()) {
            self.with_state(|app| close_action::set(&mut app.cfg, action));
        }
    }

    fn close_choice_details(
        &self,
        sessions: i32,
        transfers: i32,
        tunnels: i32,
        running: &QString,
    ) -> QString {
        let details =
            crate::panes_qobj::with_running_tabs("close_choice_details", running, |running| {
                self.with_state(|app| {
                    close_choice_details(&app.cfg, sessions, transfers, tunnels, running)
                })
            });
        QString::from(details.as_str())
    }

    fn quick_completions(&self) -> QStringList {
        string_list(&self.with_state(|app| quick_completions(&app.cfg)))
    }

    fn quick_label(&self, text: &QString) -> QVariant {
        let (name, color) = self.with_state(|app| quick_label(&app.cfg, &text.to_string()));
        crate::qml_variant::from_json(&json!({ "name": name, "color": color }))
    }

    fn quick_entry(&self, text: &QString) -> QVariant {
        let result = self.with_state(|app| quick_entry_json(&app.cfg, &text.to_string()));
        crate::qml_variant::from_json(&result)
    }

    fn quick_shared_names(&self, text: &QString) -> QStringList {
        match self.with_state(|app| quick_match(&app.cfg, &text.to_string())) {
            QuickMatch::Several(names) => string_list(&names),
            _ => QStringList::default(),
        }
    }

    fn quick_history(&self) -> QStringList {
        string_list(&self.with_state(|app| quick_history::entries(&app.cfg)))
    }

    fn forget_quick_target(&self, target: &QString) {
        self.with_state(|app| quick_history::forget(&mut app.cfg, &target.to_string()));
    }

    fn clear_quick_history(&self) {
        self.with_state(|app| quick_history::clear(&mut app.cfg));
    }

    fn theme_icon_name(&self, names: &QString) -> QString {
        qobject::theme_icon(names)
    }

    fn dialog_size(&self, name: &QString) -> QSize {
        let (w, h) = self
            .with_state(|app| dialog_size(&app.cfg, &name.to_string()))
            .unwrap_or((-1, -1));
        QSize::new(w, h)
    }

    fn set_dialog_size(&self, name: &QString, width: i32, height: i32) {
        let name = name.to_string();
        self.with_state(|app| set_dialog_size(&mut app.cfg, &name, width, height));
    }

    fn config_folder_url(mut self: Pin<&mut Self>) -> QUrl {
        let dir = self.with_state(|app| {
            std::path::absolute(&app.paths.config_dir)
                .unwrap_or_else(|_| app.paths.config_dir.clone())
        });
        if !dir.is_dir() {
            let text = format!("Config folder does not exist:\n{}", dir.display());
            self.as_mut().warning(QString::from(text.as_str()));
            return QUrl::default();
        }
        QUrl::from_local_file(&QString::from(dir.to_string_lossy().as_ref()))
    }

    fn poll_control(mut self: Pin<&mut Self>) {
        let requests: Vec<_> = match &self.control {
            Some(server) => server.requests().try_iter().collect(),
            None => return,
        };
        for req in requests {
            let command = QString::from(req.command.as_str());
            // Before the window's requestActivate() (`XDG_ACTIVATION_TOKEN`).
            termigator_term_bridge::set_activation_token(&req.token);
            req.respond(true);
            self.as_mut().remote_command(command);
        }
    }

    fn about_qt(&self) {
        qobject::about_qt_box();
    }

    fn about_termigator(&self, title: &QString) {
        let latest = self.with_state(|app| update_check::State::load(&app.paths.config_dir).latest);
        let html = format!(
            "{}{}",
            self.about_text(),
            about_update_html(env!("CARGO_PKG_VERSION"), latest.as_ref())
        );
        qobject::about_termigator_box(title, &QString::from(html.as_str()));
    }
}

// ---- Adapter helpers ---------------------------------------------------------------------

fn save_config(paths: &Paths, cfg: &Value) -> Result<(), ConfigError> {
    save::save(paths, cfg, vault::is_configured(section(cfg, "vault")))
}

fn string_list(items: &[String]) -> QStringList {
    items.iter().map(|s| QString::from(s.as_str())).collect()
}

/// A quick-connect target as a Files host entry (Commander's place picker): `{entry, label}`
/// for a saved SSH entry or an unsaved `user@host[:port]`, else `{error}`.
fn quick_entry_json(cfg: &Value, text: &str) -> serde_json::Value {
    use termigator_core::config::model::{PROTOCOL_SSH, connection_protocol};
    use termigator_core::hosttree::entry_label;

    let (entry, label) = match crate::panes_qobj::quick_plan(cfg, text) {
        crate::panes_qobj::Quick::Entry(entry) => {
            if connection_protocol(&entry) != PROTOCOL_SSH {
                return json!({ "error": "Files need an SSH host." });
            }
            let label = entry_label(&entry);
            (entry, label)
        }
        crate::panes_qobj::Quick::Open { conn, .. } => {
            let label = entry_label(&conn);
            (conn, label)
        }
        crate::panes_qobj::Quick::Error(e) => return json!({ "error": e }),
    };
    json!({ "entry": entry.to_json(), "label": label })
}

/// A draft `{id: [keys]}` from the shortcuts dialog; a bad one is logged and counts as empty.
fn draft_bindings(invokable: &str, draft: &QString) -> actions::Bindings {
    let text = draft.to_string();
    crate::qml_json::logged(invokable, &text, serde_json::from_str(&text)).unwrap_or_default()
}

#[cfg(test)]
mod tests;
