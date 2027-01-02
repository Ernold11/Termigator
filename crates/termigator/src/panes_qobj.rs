//! Terminal panes and tabs: `PanesController`, exposed to QML as `Termigator.PanesController`.
//!
//! The pane tree, where each tab sits, the active pane and the detached windows are the pane
//! structure ([`Panes`]); `qml/panes/PanesArea.qml` rebuilds its views from
//! [`termigator_core::panes::Panes::layout_json`] after every change. A tab is only an id here: its
//! title, command and session live in QML (`PaneTab.qml`) and come back as records when the
//! `last_session` snapshot is taken.
//!
//! The dialogs (warnings, the vault unlock) are QML's: the plans below say which one to show.

use std::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QMap, QMapPair_QString_QVariant, QString, QVariant};
use serde_json::json;
use termigator_core::config::doc::Value;
use termigator_core::config::model::{PROTOCOL_RDP, PROTOCOL_VNC, connection_protocol, section};
use termigator_core::hosttree::touch_recent;
use termigator_core::panes::actions::{
    self, RunningTab, TabMenuInput, close_pane_question, close_tab_question, close_window_question,
    duplicate_refusal, menu_json, reconnect_question, reconnect_refusal, shell_menu, tab_menu,
};
use termigator_core::panes::{Dock, Location, Panes, hit_zone};
use termigator_core::proc::external::spawn_external_terminal;
use termigator_core::proto::konsole::external_terminal_argv;
use termigator_core::proto::local_shell;
use termigator_core::quick_connect::quick_name;
use termigator_core::quick_history;
use termigator_core::vault;
use termigator_core::window::window_bool;

use crate::inject::Injected;
use crate::shell_qobj::AppState;

pub(crate) fn with_running_tabs<T>(
    invokable: &str,
    running: &QString,
    f: impl FnOnce(&[RunningTab<'_>]) -> T,
) -> T {
    let Some(serde_json::Value::Array(items)) =
        crate::qml_json::value(invokable, &running.to_string())
    else {
        return f(&[]);
    };
    let tabs: Vec<_> = items
        .iter()
        .filter_map(|tab| {
            Some(RunningTab {
                title: tab.get("title")?.as_str()?,
                environment: tab.get("environment")?.as_str()?,
                embedded: tab.get("embedded")?.as_bool()?,
            })
        })
        .collect();
    f(&tabs)
}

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

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        type PanesController = super::PanesControllerRust;

        /// The pane layout as a `QVariant` ([`termigator_core::panes::Panes::layout_json`]):
        /// `{root, active, panes: [{id, main, tabs, current}], detached: [{id, tabs,
        /// current}], tab_loc: [{tab, pane|window, index}], shape_key}`.
        #[qinvokable]
        fn layout(self: &PanesController) -> QVariant;

        /// A new tab in `pane` at `at` (< 0: the end), current, its pane active; 0 if no such pane.
        #[qinvokable]
        fn add_tab(self: Pin<&mut PanesController>, pane: u64, at: i32) -> u64;

        /// A new tab in the detached `window` at `at` (< 0: the end); 0 if no such window.
        #[qinvokable]
        fn add_window_tab(self: Pin<&mut PanesController>, window: u64, at: i32) -> u64;

        #[qinvokable]
        fn set_current(self: Pin<&mut PanesController>, pane: u64, index: i32);

        #[qinvokable]
        fn set_window_current(self: Pin<&mut PanesController>, window: u64, index: i32);

        #[qinvokable]
        fn set_active(self: Pin<&mut PanesController>, pane: u64);

        /// Splits the active pane towards `dock` ("left", "right", "top", "bottom"); `extent` is
        /// its width (for left / right) or height. Returns the new, now active pane, 0 on failure.
        #[qinvokable]
        fn split(self: Pin<&mut PanesController>, dock: &QString, extent: i32) -> u64;

        /// The next side-by-side pane, without moving any tab; 0 on failure.
        #[qinvokable]
        fn split_side_by_side(
            self: Pin<&mut PanesController>,
            first: u64,
            second: u64,
            opened: u32,
            width: i32,
            height: i32,
        ) -> u64;

        /// Moves the active pane's current tab to the pane on `dock`'s side, or splits its own
        /// pane there at the edge of the area; `extent` as in `split`. Returns whether a tab
        /// moved (or the tree was asked to).
        #[qinvokable]
        fn move_tab_toward(self: Pin<&mut PanesController>, dock: &QString, extent: i32) -> bool;

        /// The pane on `dock`'s side of the active pane, or -1 at the edge.
        #[qinvokable]
        fn neighbour(&self, dock: &QString) -> i64;

        /// The sizes of the splitter at `path_json` (child indices from the root, `[]` = root).
        #[qinvokable]
        fn set_sizes(self: Pin<&mut PanesController>, path_json: &QString, sizes_json: &QString);

        /// Takes a tab out; an emptied non-main pane or detached window goes too unless `keep_pane`.
        #[qinvokable]
        fn remove_tab(self: Pin<&mut PanesController>, tab: u64, keep_pane: bool);

        /// Takes out every tab of `pane` and the pane (the main pane is only emptied).
        #[qinvokable]
        fn close_pane(self: Pin<&mut PanesController>, pane: u64);

        /// Moves a tab into a new detached window; returns the window (0 if no such tab).
        #[qinvokable]
        fn detach_tab(self: Pin<&mut PanesController>, tab: u64) -> u64;

        /// Moves a detached tab back into the active pane as its current tab.
        #[qinvokable]
        fn attach_tab(self: Pin<&mut PanesController>, tab: u64);

        /// Drops `tab` on a pane (`to_window` false) or a detached window (`target` is its id).
        /// `dock` is "center" or a side; `at` < 0 means the end; `extent` as in `split`. Returns
        /// whether it moved.
        #[qinvokable]
        fn move_tab(
            self: Pin<&mut PanesController>,
            tab: u64,
            to_window: bool,
            target: u64,
            dock: &QString,
            at: i32,
            extent: i32,
        ) -> bool;

        /// Docks `tab` at an outer edge of the pane area (`dock` a side); returns the new
        /// pane, 0 on failure.
        #[qinvokable]
        fn dock_at_edge(
            self: Pin<&mut PanesController>,
            tab: u64,
            dock: &QString,
            extent: i32,
        ) -> u64;

        /// The dock zone ("center", "left", ... or "") under (`x`, `y`) in a `w` × `h` pane.
        #[qinvokable]
        fn hit_zone(self: &PanesController, w: f64, h: f64, x: f64, y: f64, guide: f64) -> QString;

        /// This process's id, in a dragged tab's MIME data (a drop from another instance is refused).
        #[qinvokable]
        fn pid(self: &PanesController) -> u32;

        /// On exit: `last_session` from the tree and `records_json` (`{"<tab id>": {title,
        /// conn, inner}}` for the embedded terminal tabs) when `window.session_restore`, else
        /// dropped. Not saved here: the window's `saveWindowState` writes the config next.
        #[qinvokable]
        fn save_snapshot(self: &PanesController, records_json: &QString);

        /// At start: rebuilds the tree from `last_session` (when `window.session_restore`)
        /// and returns the tabs to open as a `QVariant` of [`super::restore_json`]: `[{tab,
        /// pane, title, detached, inner}` or `{…, entry, matched}]`; `[]` leaves the tree as
        /// it was.
        #[qinvokable]
        fn restore(self: Pin<&mut PanesController>) -> QVariant;

        /// `_new_local_shell`: `{inner, title, mode}` for `shell_path` ("" = the default shell).
        #[qinvokable]
        fn local_shell(self: &PanesController, shell_path: &QString) -> QVariant;

        /// The "+" menu's shells, `[{id, label, available}]` (Linux: /etc/shells; Windows: cmd,
        /// PowerShell, WSL, the missing ones greyed out).
        #[qinvokable]
        fn local_shells(self: &PanesController) -> QVariant;

        /// Whether a terminal mode (`normalize_terminal_mode`) means the external terminal.
        #[qinvokable]
        fn is_external(self: &PanesController, mode: &QString) -> bool;

        /// Rebuilds the command for a discovered workload from validated identifiers.
        #[qinvokable]
        fn workload_command(
            self: &PanesController,
            kind: &QString,
            id: &QString,
            node: &QString,
            logs: bool,
        ) -> QString;

        /// `spawn_konsole`: starts `inner` in the external terminal (`launch.template`) with
        /// `extra_env_json` ("" or a JSON object of strings); "" or the error to show.
        #[qinvokable]
        fn spawn_external(
            self: &PanesController,
            inner: &QString,
            extra_env_json: &QString,
        ) -> QString;

        /// `openConnection` for a saved connection or favorite ([`super::connection_plan`]) as
        /// a `QVariant` of [`super::plan_json`]: `{files}`, `{stop, locked}`, `{inner, title,
        /// mode, error, env, notice, conn, distro, recent}` or, Windows RDP in a tab, `{rdp,
        /// password, title, recent}`; `recent`: it is now the newest Recent entry (not saved
        /// yet). `screen` / `pane`: `WxH` in device pixels of the display the window is on and
        /// of the active pane (the RDP start size), "" when unknown.
        #[qinvokable]
        fn connection_plan(
            self: &PanesController,
            entry_json: &QString,
            screen: &QString,
            pane: &QString,
            side_by_side: bool,
        ) -> QVariant;

        /// The remote desktop for an RDP tab of `width` x `height` device pixels at `ratio`
        /// ([`termigator_core::proto::rdp::session_geometry`]) as JSON `{width, height,
        /// physicalWidth, physicalHeight, desktopScale, deviceScale}`, or `{}` when the tab shows
        /// nothing (hidden, minimised).
        #[qinvokable]
        fn rdp_geometry(self: &PanesController, width: f64, height: f64, ratio: f64) -> QString;

        /// `_reopen_tab_record` for a restored connection tab: `{inner, env}`, `{}` = drop it.
        #[qinvokable]
        fn reopen_plan(self: &PanesController, entry_json: &QString) -> QVariant;

        /// What logs an open tab in again ([`plans::tab_login`]): `{env, inner, password}`, or
        /// `{stop, locked}`. `screen` / `pane` as for `connection_plan`.
        #[qinvokable]
        fn tab_login(
            self: &PanesController,
            conn_json: &QString,
            screen: &QString,
            pane: &QString,
        ) -> QVariant;

        /// [`tab_login`] for a tab that knows the SSH user its command was built for (`sshUser`
        /// of `connection_plan` / `reopen_plan`).
        #[qinvokable]
        fn tab_login_as(
            self: &PanesController,
            conn_json: &QString,
            ssh_user: &QString,
            screen: &QString,
            pane: &QString,
        ) -> QVariant;

        /// `_quick_connect` ([`super::quick_plan`]): `{entry}`, `{error}` or `{inner, title,
        /// mode, conn}`; an entry or a session puts the target first in `quick_history` (not
        /// saved yet).
        #[qinvokable]
        fn quick_plan(self: &PanesController, text: &QString) -> QVariant;

        /// Whether closing a tab with a live session asks first
        /// ([`actions::close_tab_question`], `window.confirm_close_tab`); "" = no question.
        #[qinvokable]
        fn close_tab_question(
            self: &PanesController,
            live: bool,
            embedded: bool,
            title: &QString,
            environment: &QString,
        ) -> QString;

        /// Whether closing a pane with `live` running sessions asks first
        /// ([`actions::close_pane_question`], `window.confirm_close_tab`); "" = no question.
        #[qinvokable]
        fn close_pane_question(self: &PanesController, live: i32, running: &QString) -> QString;

        /// Whether closing a detached window with `live` running sessions asks first
        /// ([`actions::close_window_question`], `window.confirm_close`); "" = no question.
        #[qinvokable]
        fn close_window_question(self: &PanesController, live: i32, running: &QString) -> QString;

        /// Whether reconnecting a live tab asks first ([`actions::reconnect_question`],
        /// `window.confirm_close_tab`); "" = no question.
        #[qinvokable]
        fn reconnect_question(
            self: &PanesController,
            live: bool,
            title: &QString,
            environment: &QString,
        ) -> QString;

        /// Why a tab cannot be duplicated ([`actions::duplicate_refusal`]); "" = it can.
        #[qinvokable]
        fn duplicate_refusal(self: &PanesController, embedded: bool, inner_empty: bool) -> QString;

        /// Why a tab cannot be reconnected ([`actions::reconnect_refusal`]); "" = it can.
        #[qinvokable]
        fn reconnect_refusal(self: &PanesController, embedded: bool) -> QString;

        /// The tab to make current when cycling (`Ctrl+Tab`, [`actions::cycle_index`]);
        /// -1 = the pane has fewer than two tabs.
        #[qinvokable]
        fn cycle_index(self: &PanesController, current: i32, count: i32, step: i32) -> i64;

        /// The tab `n` selects (`Alt+1..9`, [`actions::goto_index`]); -1 = out of range.
        #[qinvokable]
        fn goto_index(self: &PanesController, n: i32, count: i32) -> i64;

        /// The tab bar's context menu ([`actions::tab_menu`]) as a `QVariant` of
        /// [`actions::menu_json`]: items `{id, text, icon, enabled, checkable, checked}` and
        /// `"-"` separators; `input` is a map of `TabMenuInput`'s camelCase flags. QML wires
        /// each `id` to its action.
        #[qinvokable]
        fn tab_menu(self: &PanesController, input: &QVariant) -> QVariant;

        /// The "+" menu's items ([`actions::shell_menu`]), same shape as `tab_menu`; the theme
        /// icon lookup (`utilities-terminal`) stays a QML call.
        #[qinvokable]
        fn shell_menu(self: &PanesController) -> QVariant;
    }

    impl cxx_qt::Initialize for PanesController {}
}

#[derive(Default)]
pub struct PanesControllerRust {
    panes: Panes,
    /// The handed-over application state, shared with the shell (injected in `initialize`):
    /// exactly the config `AppController` reads and QML saves with `controller.persist()`.
    deps: Injected,
}

impl cxx_qt::Initialize for qobject::PanesController {
    fn initialize(mut self: Pin<&mut Self>) {
        // Injected once, when QML constructs the controller: the same state `AppController`
        // reads and saves. There is no fallback — a missing `hand_over` fails here, loudly.
        self.as_mut().rust_mut().deps = Injected::from_root();
    }
}

impl PanesControllerRust {
    /// Runs `f` with the injected shared state (the config `AppController` persists). The
    /// borrow is held only inside `f` — no Qt call, signal emission or reentrant invokable
    /// happens while it is held (a violation panics on the `try_borrow_mut` guard); Qt work
    /// follows after it ends.
    fn with_state<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> R {
        let mut app = self.deps.state("PanesController");
        f(&mut app)
    }
}

fn index(i: i32) -> Option<usize> {
    usize::try_from(i).ok()
}

impl qobject::PanesController {
    fn layout(&self) -> QVariant {
        crate::qml_variant::from_json(&self.panes.layout_json())
    }

    fn add_tab(self: Pin<&mut Self>, pane: u64, at: i32) -> u64 {
        let p = self.panes_mut();
        let tab = p.new_tab_id();
        p.add_tab(pane, tab, index(at)).map_or(0, |()| tab)
    }

    fn add_window_tab(self: Pin<&mut Self>, window: u64, at: i32) -> u64 {
        let p = self.panes_mut();
        let tab = p.new_tab_id();
        p.add_window_tab(window, tab, index(at)).map_or(0, |()| tab)
    }

    fn set_current(self: Pin<&mut Self>, pane: u64, i: i32) {
        if let Some(i) = index(i) {
            let _ = self.panes_mut().set_current(pane, i);
        }
    }

    fn set_window_current(self: Pin<&mut Self>, window: u64, i: i32) {
        if let Some(i) = index(i) {
            let _ = self.panes_mut().set_window_current(window, i);
        }
    }

    fn set_active(self: Pin<&mut Self>, pane: u64) {
        let _ = self.panes_mut().set_active(pane);
    }

    fn split(self: Pin<&mut Self>, dock: &QString, extent: i32) -> u64 {
        let Some(dock) = Dock::parse(&dock.to_string()) else {
            return 0;
        };
        let p = self.panes_mut();
        p.split(p.active(), dock, true, extent.into()).unwrap_or(0)
    }

    fn split_side_by_side(
        self: Pin<&mut Self>,
        first: u64,
        second: u64,
        opened: u32,
        width: i32,
        height: i32,
    ) -> u64 {
        self.panes_mut()
            .split_side_by_side(
                first,
                second,
                opened as usize,
                (width.into(), height.into()),
            )
            .unwrap_or(0)
    }

    fn move_tab_toward(self: Pin<&mut Self>, dock: &QString, extent: i32) -> bool {
        let Some(dock) = Dock::parse(&dock.to_string()) else {
            return false;
        };
        let p = self.panes_mut();
        let pane = p.active();
        let Some(tab) = p
            .current(pane)
            .ok()
            .flatten()
            .and_then(|i| p.tabs(pane).ok().and_then(|t| t.get(i).copied()))
        else {
            return false;
        };
        p.move_tab_toward(tab, dock, extent.into()).is_ok()
    }

    fn neighbour(&self, dock: &QString) -> i64 {
        Dock::parse(&dock.to_string())
            .and_then(|dock| self.panes.neighbour(self.panes.active(), dock))
            .map_or(-1, |pane| pane as i64)
    }

    fn set_sizes(self: Pin<&mut Self>, path_json: &QString, sizes_json: &QString) {
        let (path_json, sizes_json) = (path_json.to_string(), sizes_json.to_string());
        let path: Option<Vec<usize>> =
            crate::qml_json::logged("set_sizes", &path_json, serde_json::from_str(&path_json));
        let sizes: Option<Vec<i64>> =
            crate::qml_json::logged("set_sizes", &sizes_json, serde_json::from_str(&sizes_json));
        if let (Some(path), Some(sizes)) = (path, sizes) {
            let _ = self.panes_mut().set_sizes(&path, sizes);
        }
    }

    fn remove_tab(self: Pin<&mut Self>, tab: u64, keep_pane: bool) {
        let _ = self.panes_mut().close_tab(tab, keep_pane);
    }

    fn close_pane(self: Pin<&mut Self>, pane: u64) {
        let _ = self.panes_mut().close_pane(pane);
    }

    fn detach_tab(self: Pin<&mut Self>, tab: u64) -> u64 {
        self.panes_mut().detach_tab(tab).unwrap_or(0)
    }

    fn attach_tab(self: Pin<&mut Self>, tab: u64) {
        let _ = self.panes_mut().attach_tab(tab);
    }

    fn move_tab(
        self: Pin<&mut Self>,
        tab: u64,
        to_window: bool,
        target: u64,
        dock: &QString,
        at: i32,
        extent: i32,
    ) -> bool {
        let Some(dock) = Dock::parse(&dock.to_string()) else {
            return false;
        };
        let to = if to_window {
            Location::Window(target)
        } else {
            Location::Pane(target)
        };
        self.panes_mut()
            .move_tab(tab, to, dock, index(at), extent.into())
            .is_ok()
    }

    fn dock_at_edge(self: Pin<&mut Self>, tab: u64, dock: &QString, extent: i32) -> u64 {
        let Some(dock) = Dock::parse(&dock.to_string()) else {
            return 0;
        };
        self.panes_mut()
            .dock_at_edge(tab, dock, extent.into())
            .unwrap_or(0)
    }

    fn hit_zone(&self, w: f64, h: f64, x: f64, y: f64, guide: f64) -> QString {
        QString::from(hit_zone(w, h, x, y, guide).map_or("", Dock::name))
    }

    fn pid(&self) -> u32 {
        std::process::id()
    }

    fn save_snapshot(&self, records_json: &QString) {
        let records = parse_records("save_snapshot", &records_json.to_string());
        self.with_state(|app| save_snapshot(&mut app.cfg, app.restart, &self.panes, &records));
    }

    fn restore(self: Pin<&mut Self>) -> QVariant {
        let Some(restored) = self.with_state(|app| {
            let forced = std::env::args().any(|a| a == termigator_core::window::RESTORE_ARG);
            restore_session(&app.cfg, forced)
        }) else {
            return crate::qml_variant::from_json(&json!([]));
        };
        *self.panes_mut() = restored.panes;
        crate::qml_variant::from_json(&restore_json(&restored.tabs))
    }

    fn panes_mut(self: Pin<&mut Self>) -> &mut Panes {
        &mut self.rust_mut().get_mut().panes
    }

    fn local_shell(&self, shell_path: &QString) -> QVariant {
        let shell_env = std::env::var("SHELL").unwrap_or_default();
        let (inner, title, mode) = self.with_state(|app| {
            let shells = local_shell::detect(&path_which);
            local_shell(
                &app.cfg,
                &shell_path.to_string(),
                &shell_env,
                &path_which,
                &shells,
            )
        });
        crate::qml_variant::from_json(&local_shell_json(&inner, &title, mode))
    }

    fn local_shells(&self) -> QVariant {
        crate::qml_variant::from_json(&local_shells_json_value(&local_shell::detect(&path_which)))
    }

    fn is_external(&self, mode: &QString) -> bool {
        is_external(&mode.to_string())
    }

    fn workload_command(
        &self,
        kind: &QString,
        id: &QString,
        node: &QString,
        logs: bool,
    ) -> QString {
        let kind = kind.to_string();
        let id = id.to_string();
        let command = if let Some(container) =
            termigator_core::remote::containers::Container::from_parts(&kind, &id)
        {
            Some(if logs {
                container.logs_command()
            } else {
                container.shell_command()
            })
        } else if logs {
            None
        } else {
            id.parse().ok().and_then(|vmid| {
                termigator_core::remote::proxmox::console_command(&kind, &node.to_string(), vmid)
            })
        };
        QString::from(command.as_deref().unwrap_or(""))
    }

    fn spawn_external(&self, inner: &QString, extra_env_json: &QString) -> QString {
        let argv = self.with_state(|app| {
            external_terminal_argv(
                section(&app.cfg, "launch"),
                inner.to_string().trim(),
                &path_which,
            )
        });
        let mut env = env_map("spawn_external", &extra_env_json.to_string());
        let spawned = argv.and_then(|a| spawn_external_terminal(&a, &env));
        vault::wipe_env(&mut env);
        let err = match spawned {
            Ok(pid) => {
                // Follow mode targets this exact window.
                self.with_state(|app| app.last_konsole_pid = Some(pid));
                String::new()
            }
            Err(e) if e.is_empty() => "Could not start external terminal.".to_owned(),
            Err(e) => e,
        };
        QString::from(err.as_str())
    }

    fn connection_plan(
        &self,
        entry_json: &QString,
        screen: &QString,
        pane: &QString,
        side_by_side: bool,
    ) -> QVariant {
        let Some(entry) = parse_entry("connection_plan", entry_json) else {
            return crate::qml_variant::from_json(&json!({}));
        };
        let display = std::env::var("DISPLAY").ok();
        let (screen, pane) = (screen.to_string(), pane.to_string());
        let sizes = StartSizes::of(&screen, &pane);
        let key = vault::session_key();
        let out = self.with_state(|app| {
            let plan = connection_plan(&app.cfg, &entry, key.as_ref(), display.as_deref(), sizes);
            let recent = matches!(&plan, Plan::Rdp { .. })
                || matches!(&plan, Plan::Open { conn: true, error, inner, .. }
                if error.is_empty() && !inner.is_empty());
            if recent {
                touch_recent(&mut app.cfg, &entry);
            }
            // The user the command was just built for (same entry, same borrow of the config).
            let user = matches!(&plan, Plan::Open { conn: true, .. })
                .then(|| ssh_user_of_entry(&app.cfg, &entry))
                .flatten();
            let mut out = plan_json(&plan, recent);
            if side_by_side {
                if matches!(plan, Plan::Files) && reopen_locked(&app.cfg, &entry, key.as_ref()) {
                    out["locked"] = true.into();
                }
                // A desktop viewer can be launched by a command in a tab too. Keep that
                // launch unchanged, but give its tab no split in the terminal group.
                if matches!(connection_protocol(&entry), PROTOCOL_RDP | PROTOCOL_VNC) {
                    out["viewer"] = true.into();
                }
            }
            with_ssh_user(out, user)
        });
        crate::qml_variant::from_json(&out)
    }

    fn rdp_geometry(&self, width: f64, height: f64, ratio: f64) -> QString {
        let out = termigator_core::proto::rdp::session_geometry(width, height, ratio).map_or_else(
            || json!({}),
            |g| {
                json!({"width": g.width, "height": g.height, "physicalWidth": g.physical_width,
                       "physicalHeight": g.physical_height, "desktopScale": g.desktop_scale,
                       "deviceScale": g.device_scale})
            },
        );
        QString::from(out.to_string().as_str())
    }

    fn reopen_plan(&self, entry_json: &QString) -> QVariant {
        let key = vault::session_key();
        let entry = parse_entry("reopen_plan", entry_json);
        // `locked`: the password is sealed and the master was not entered yet — the restore asks
        // for it and plans again.
        let locked = entry
            .as_ref()
            .is_some_and(|e| self.with_state(|app| reopen_locked(&app.cfg, e, key.as_ref())));
        let out = entry
            .and_then(|e| {
                self.with_state(|app| {
                    let plan = reopen_plan(&app.cfg, &e, key.as_ref())?;
                    Some((plan, ssh_user_of_entry(&app.cfg, &e)))
                })
            })
            .map_or_else(
                || json!({}),
                |((inner, env), user)| with_ssh_user(reopen_json(&inner, &env, locked), user),
            );
        crate::qml_variant::from_json(&out)
    }

    fn tab_login(&self, conn_json: &QString, screen: &QString, pane: &QString) -> QVariant {
        let key = vault::session_key();
        let (screen, pane) = (screen.to_string(), pane.to_string());
        let conn = parse_entry("tab_login", conn_json).unwrap_or(Value::Null);
        let login = self.with_state(|app| {
            let sizes = StartSizes::of(&screen, &pane);
            tab_login(&app.cfg, &conn, key.as_ref(), sizes)
        });
        crate::qml_variant::from_json(&tab_login_json(&login))
    }

    fn tab_login_as(
        &self,
        conn_json: &QString,
        ssh_user: &QString,
        screen: &QString,
        pane: &QString,
    ) -> QVariant {
        let key = vault::session_key();
        let (screen, pane) = (screen.to_string(), pane.to_string());
        let origin = ssh_user.to_string();
        let conn = parse_entry("tab_login_as", conn_json).unwrap_or(Value::Null);
        let login = self.with_state(|app| {
            let sizes = StartSizes::of(&screen, &pane);
            tab_login_as(&app.cfg, &conn, Some(&origin), key.as_ref(), sizes)
        });
        crate::qml_variant::from_json(&tab_login_json(&login))
    }

    fn quick_plan(&self, text: &QString) -> QVariant {
        let target = text.to_string();
        let out = self.with_state(|app| {
            let q = quick_plan(&app.cfg, &target);
            match &q {
                Quick::Entry(e) => {
                    let name = quick_name(&app.cfg, e);
                    quick_history::remember(&mut app.cfg, &name);
                }
                Quick::Open { .. } => quick_history::remember(&mut app.cfg, &target),
                Quick::Error(_) => {}
            }
            quick_json(&q)
        });
        crate::qml_variant::from_json(&out)
    }

    fn close_tab_question(
        &self,
        live: bool,
        embedded: bool,
        title: &QString,
        environment: &QString,
    ) -> QString {
        let q = self.with_state(|app| {
            let confirm = embedded && window_bool(&app.cfg, "confirm_close_tab", true);
            close_tab_question(
                &app.cfg,
                live,
                confirm,
                &title.to_string(),
                &environment.to_string(),
            )
        });
        QString::from(q.as_deref().unwrap_or(""))
    }

    fn close_pane_question(&self, live: i32, running: &QString) -> QString {
        let q = with_running_tabs("close_pane_question", running, |running| {
            self.with_state(|app| {
                let confirm = window_bool(&app.cfg, "confirm_close_tab", true);
                close_pane_question(&app.cfg, index(live).unwrap_or(0), confirm, running)
            })
        });
        QString::from(q.as_deref().unwrap_or(""))
    }

    fn close_window_question(&self, live: i32, running: &QString) -> QString {
        let q = with_running_tabs("close_window_question", running, |running| {
            self.with_state(|app| {
                let confirm = window_bool(&app.cfg, "confirm_close", true);
                close_window_question(&app.cfg, index(live).unwrap_or(0), confirm, running)
            })
        });
        QString::from(q.as_deref().unwrap_or(""))
    }

    fn reconnect_question(&self, live: bool, title: &QString, environment: &QString) -> QString {
        let q = self.with_state(|app| {
            let confirm = window_bool(&app.cfg, "confirm_close_tab", true);
            reconnect_question(
                &app.cfg,
                live,
                confirm,
                &title.to_string(),
                &environment.to_string(),
            )
        });
        QString::from(q.as_deref().unwrap_or(""))
    }

    fn duplicate_refusal(&self, embedded: bool, inner_empty: bool) -> QString {
        QString::from(duplicate_refusal(embedded, inner_empty).unwrap_or(""))
    }

    fn reconnect_refusal(&self, embedded: bool) -> QString {
        QString::from(reconnect_refusal(embedded).unwrap_or(""))
    }

    fn cycle_index(&self, current: i32, count: i32, step: i32) -> i64 {
        let (Some(current), Some(count)) = (index(current), index(count)) else {
            return -1;
        };
        actions::cycle_index(current, count, step).map_or(-1, |i| i as i64)
    }

    fn goto_index(&self, n: i32, count: i32) -> i64 {
        let (Some(n), Some(count)) = (index(n), index(count)) else {
            return -1;
        };
        actions::goto_index(n, count).map_or(-1, |i| i as i64)
    }

    fn tab_menu(&self, input: &QVariant) -> QVariant {
        let map = input.value::<QMap<QMapPair_QString_QVariant>>();
        let flag = |key: &str| {
            map.as_ref()
                .and_then(|m| m.get(&QString::from(key)))
                .and_then(|v| v.value::<bool>())
                .unwrap_or(false)
        };
        let input = TabMenuInput {
            embedded: flag("embedded"),
            has_conn: flag("hasConn"),
            detached: flag("detached"),
            log_active: flag("logActive"),
            recording_active: flag("recordingActive"),
            multiexec_excluded: flag("multiexecExcluded"),
            can_detach: flag("canDetach"),
            test_connection_available: flag("testConnectionAvailable"),
            save_to_hosts_available: flag("saveToHostsAvailable"),
        };
        crate::qml_variant::from_json(&menu_json(&tab_menu(&input)))
    }

    fn shell_menu(&self) -> QVariant {
        let shells = local_shell::detect(&path_which);
        crate::qml_variant::from_json(&menu_json(&shell_menu(&shells)))
    }
}

// ---- Pure logic (unit-tested in `tests`) ----------------------------------------------------

mod plans;

pub use plans::*;

#[cfg(test)]
mod tests;
