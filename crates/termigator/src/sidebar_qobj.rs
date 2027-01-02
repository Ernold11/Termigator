//! Host list: `HostListModel`, exposed to QML as `Termigator.HostListModel`.
//!
//! The flattened tree (core `hosttree`) as a list model for `qml/sidebar/HostsPanel.qml`,
//! plus the parts of the sidebar that need the command builders: the
//! entry error shown in the row, add / edit validation, Copy command, Test connection (the probe
//! runs on a worker thread) and the network tools.
//!
//! The list state and the logic of every invokable live in the core service
//! [`termigator_core::hosts`] (`HostList`); this adapter is thin: it converts the QML
//! arguments and results, drives the model protocol (`begin_reset_model` / `end_reset_model`),
//! and keeps only what needs Qt — the role table, the theme icons, the injected
//! [`AppStateHandle`] (injected in `initialize`; the config is the shared one, QML saves
//! it with `controller.persist()`, whose `configChanged` brings the list back here (`refresh`))
//! and the `test_connection` probe thread (its *report building* is core's).
//!
//! Mutations return an outcome as JSON: `changed` (QML persists), `select` (`[kind, index]` to
//! reveal afterwards), `info` / `warning` (a box), `notice` (the status bar), `copy` (clipboard).

use std::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{
    QByteArray, QHash, QHashPair_i32_QByteArray, QList, QModelIndex, QString, QStringList, QUrl,
    QVariant,
};
use termigator_core::config::doc::Value;
use termigator_core::config::model::value_str;
use termigator_core::hosts::{self, HostList, Outcome, RowKind};
use termigator_core::hosttree::{current_entry_index, entry_label, recent_connections};
use termigator_core::proto::ssh;

use crate::inject::Injected;
use crate::shell_qobj::{self, AppState};

mod availability;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        type QAbstractListModel;
        include!("cxx-qt-lib/qhash.h");
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qmodelindex.h");
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/qlist.h");
        type QList_i32 = cxx_qt_lib::QList<i32>;
    }

    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qproperty(QString, status)]
        #[qproperty(QString, hint)]
        type HostListModel = super::HostListModelRust;
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginResetModel"]
        fn begin_reset_model(self: Pin<&mut HostListModel>);

        #[inherit]
        #[cxx_name = "endResetModel"]
        fn end_reset_model(self: Pin<&mut HostListModel>);
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &HostListModel, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &HostListModel) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &HostListModel, parent: &QModelIndex) -> i32;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        /// Rebuilds the rows from the config.
        #[qinvokable]
        fn refresh(self: Pin<&mut HostListModel>);

        /// Saved connection indices matching the running connection tabs.
        #[qinvokable]
        fn open_host_indices(self: &HostListModel, connections_json: &QString) -> QVariant;

        /// The search text changed.
        #[qinvokable]
        fn set_filter(self: Pin<&mut HostListModel>, text: &QString);

        /// `{"<connection index>": "names"}`: the containers and guests listed under each host,
        /// which the search finds too.
        #[qinvokable]
        fn set_workload_names(self: Pin<&mut HostListModel>, names_json: &QString);

        /// Expands / collapses a folder or Recent; returns the rows of `keep` after the rebuild.
        #[qinvokable]
        fn set_expanded(
            self: Pin<&mut HostListModel>,
            row: i32,
            expanded: bool,
            keep: &QList_i32,
        ) -> QList_i32;

        /// `{kind, index, path, inRecent, expanded, protocol, group, label, depth}` of a row, as
        /// a `QVariant` (null when there is no such row).
        #[qinvokable]
        fn row(self: &HostListModel, row: i32) -> QVariant;

        /// The entry (`connection` / `favorite`, index) as JSON (`Value::to_json`), or "".
        #[qinvokable]
        fn entry_json(self: &HostListModel, kind: &QString, index: i32) -> QString;

        /// "Add to Hosts…" for a tab's connection: `{kind, entry,
        /// existing, existingLabel, merged, mergedKind}`.
        #[qinvokable]
        fn tab_save_plan(self: &HostListModel, conn_json: &QString) -> QVariant;

        /// Config indices of the selected connection rows, each once, in config order.
        #[qinvokable]
        fn selected_connections(self: &HostListModel, rows: &QList_i32) -> QList_i32;

        /// -1 no drop here, 0 above, 1 on, 2 below (`y_fraction` 0 = top of the row).
        #[qinvokable]
        fn drop_zone(self: &HostListModel, row: i32, y_fraction: f64) -> i32;

        /// Drops the dragged rows (`current` plus `selected`) at `target` (-1 = empty space).
        #[qinvokable]
        fn drop_rows(
            self: Pin<&mut HostListModel>,
            current: i32,
            selected: &QList_i32,
            target: i32,
            y_fraction: f64,
        ) -> QVariant;

        /// Expands what hides the entry, rebuilds, and returns its row (-1 when not shown).
        #[qinvokable]
        fn reveal(self: Pin<&mut HostListModel>, kind: &QString, index: i32) -> i32;

        /// Every folder path in play, sorted.
        #[qinvokable]
        fn group_names(self: &HostListModel) -> QStringList;

        /// The folders `path` can move into (not itself, not its subfolders), sorted.
        #[qinvokable]
        fn folder_move_targets(self: &HostListModel, path: &QString) -> QStringList;

        /// `{entries, folders, parent, question}` for the delete-folder dialog; `question` is
        /// null for an empty folder.
        #[qinvokable]
        fn folder_contents(self: &HostListModel, path: &QString) -> QVariant;

        /// Adds (`entry_kind` "") or replaces an entry with the editor's result (`kind`: the
        /// editor, ssh|rdp|vnc|telnet|serial|favorite).
        #[qinvokable]
        fn store_entry(
            self: &HostListModel,
            kind: &QString,
            entry_kind: &QString,
            index: i32,
            data_json: &QString,
        ) -> QVariant;

        #[qinvokable]
        fn duplicate(self: &HostListModel, kind: &QString, index: i32) -> QVariant;

        #[qinvokable]
        fn move_by(self: &HostListModel, kind: &QString, index: i32, delta: i32) -> QVariant;

        #[qinvokable]
        fn move_to_group(
            self: Pin<&mut HostListModel>,
            kind: &QString,
            index: i32,
            name: &QString,
        ) -> QVariant;

        #[qinvokable]
        fn remove_entry(self: &HostListModel, kind: &QString, index: i32) -> QVariant;

        /// Renames the entry in place (F2); a blank or taken name is a `warning`.
        #[qinvokable]
        fn rename_entry(
            self: &HostListModel,
            kind: &QString,
            index: i32,
            name: &QString,
        ) -> QVariant;

        /// Copy (`cut` false) or Cut the entries and folders of `rows` onto the tree's own
        /// clipboard (never the system one); a `notice` says what is on it.
        #[qinvokable]
        fn copy_rows(self: Pin<&mut HostListModel>, rows: &QList_i32, cut: bool) -> QVariant;

        /// Pastes the clipboard into the folder of `row` (the folder itself, an entry's folder;
        /// -1 = top level). A cut is pasted once.
        #[qinvokable]
        fn paste_at(self: Pin<&mut HostListModel>, row: i32) -> QVariant;

        /// Drops a pending cut (Esc); `true` when there was one. A copy stays.
        #[qinvokable]
        fn cancel_cut(self: Pin<&mut HostListModel>) -> bool;

        #[qinvokable]
        fn has_clip(self: &HostListModel) -> bool;

        /// `row` is an entry or folder waiting to be moved by Paste.
        #[qinvokable]
        fn is_cut(self: &HostListModel, row: i32) -> bool;

        /// The row of folder `path`, -1 when it is not shown.
        #[qinvokable]
        fn group_row(self: &HostListModel, path: &QString) -> i32;

        /// `indices`: config indices of connections.
        #[qinvokable]
        fn bulk_delete(self: &HostListModel, indices: &QList_i32) -> QVariant;

        /// `changes_json`: the `apply_bulk` changes (`{"icon": ...}`, `{"group": ...}`).
        #[qinvokable]
        fn bulk_apply(
            self: Pin<&mut HostListModel>,
            indices: &QList_i32,
            changes_json: &QString,
        ) -> QVariant;

        #[qinvokable]
        fn add_group(self: Pin<&mut HostListModel>, parent: &QString, name: &QString) -> QVariant;

        /// Renames the folder in place (`name`: its new last segment).
        #[qinvokable]
        fn rename_folder(self: Pin<&mut HostListModel>, path: &QString, name: &QString)
        -> QVariant;

        /// Moves the folder with its contents into `parent` (`""` / `(top level)` = top).
        #[qinvokable]
        fn move_folder(self: Pin<&mut HostListModel>, path: &QString, parent: &QString)
        -> QVariant;

        /// Moves the folder `delta` places among its siblings (manual order).
        #[qinvokable]
        fn move_folder_by(self: Pin<&mut HostListModel>, path: &QString, delta: i32) -> QVariant;

        /// The tree's sort mode: `manual`, `az` or `za`.
        #[qinvokable]
        fn sort_mode(self: &HostListModel) -> QString;

        /// Stores the sort mode (`manual`, `az`, `za`).
        #[qinvokable]
        fn set_sort_mode(self: &HostListModel, mode: &QString) -> QVariant;

        /// Deletes the folder; its entries and subfolders go into `dest` (`""` = top level).
        #[qinvokable]
        fn delete_folder_into(
            self: Pin<&mut HostListModel>,
            path: &QString,
            dest: &QString,
        ) -> QVariant;

        /// `{own, inherited, from}` — the folder's own environment, the one it shows
        /// (own or a parent's) and the folder that one comes from.
        #[qinvokable]
        fn group_environment(self: &HostListModel, path: &QString) -> QVariant;

        /// `[{id, name, color}, …]` of the configured environment categories.
        #[qinvokable]
        fn environments(self: &HostListModel) -> QVariant;

        /// `{own, inherited, from}` for an entry (its own environment or its folder's).
        #[qinvokable]
        fn entry_environment(self: &HostListModel, kind: &QString, index: i32) -> QVariant;

        /// Sets the entry's own environment ("" clears it and lets the folder's apply).
        #[qinvokable]
        fn set_entry_environment(
            self: Pin<&mut HostListModel>,
            kind: &QString,
            index: i32,
            env: &QString,
        ) -> QVariant;

        /// Marks folder `path` with an environment ("" clears it); everything inside
        /// without its own inherits it.
        #[qinvokable]
        fn set_group_environment(
            self: Pin<&mut HostListModel>,
            path: &QString,
            env: &QString,
        ) -> QVariant;

        /// The entry as `entry_json`, plus the environment it inherits from its folder — what a
        /// session opened from the list carries (its tab and terminal show it).
        #[qinvokable]
        fn open_json(self: &HostListModel, kind: &QString, index: i32) -> QString;

        /// A short, label-only list for the empty pane, in the same order as Recent.
        #[qinvokable]
        fn recent_hosts(self: &HostListModel) -> QVariant;

        #[qinvokable]
        fn is_pinned(self: &HostListModel, index: i32) -> bool;

        #[qinvokable]
        fn set_pinned(self: &HostListModel, index: i32, pinned: bool) -> QVariant;

        #[qinvokable]
        fn watch_availability(self: Pin<&mut HostListModel>, active: bool, open_hosts: &QString);

        #[qsignal]
        fn availability_changed(self: Pin<&mut HostListModel>, statuses: QVariant, enabled: bool);

        #[qinvokable]
        fn delete_group(self: Pin<&mut HostListModel>, path: &QString) -> QVariant;

        /// Copy SSH / RDP / … command of connection `index`: `copy` + `notice`, or `warning`.
        #[qinvokable]
        fn copy_command(self: &HostListModel, index: i32) -> QVariant;

        /// `user@host[:port]` of a connection (the credential's user included), copied.
        #[qinvokable]
        fn copy_address(self: &HostListModel, index: i32) -> QVariant;

        /// `{cmd, title}` of a network tool for connection `index`, or `{warning}`.
        #[qinvokable]
        fn nettool(self: &HostListModel, index: i32, tool: &QString) -> QVariant;

        /// `[[key, label], …]` of the network tools.
        #[qinvokable]
        fn tools(self: &HostListModel) -> QVariant;

        /// `[[label, icon name, resolved theme icon], …]` of the Set icon submenu.
        #[qinvokable]
        fn icon_choices(self: &HostListModel) -> QVariant;

        /// `{"<kind>": "<why it cannot be opened here>"}` for the New connection menus; kinds
        /// that can be opened are left out (Linux: none; Windows: serial, VNC / Telnet without a client).
        #[qinvokable]
        fn kind_support(self: &HostListModel) -> QVariant;

        /// The shell button's menu, `[{id, label, available}]` (Linux: /etc/shells; Windows:
        /// cmd, PowerShell, WSL, the missing ones greyed out).
        #[qinvokable]
        fn shells(self: &HostListModel) -> QVariant;

        /// The theme icon of a context-menu entry, by its text.
        #[qinvokable]
        fn menu_icon(self: &HostListModel, text: &QString) -> QString;
    }

    impl cxx_qt::Threading for HostListModel {}
    impl cxx_qt::Initialize for HostListModel {}
}

// ---- Rows for QML ------------------------------------------------------------------------

const ROLES: [&str; 20] = [
    "depth",
    "kind",
    "label",
    "subtitle",
    "badge",
    "iconName",
    "distroColor",
    "distroGlyph",
    "distroLogo",
    "error",
    "expanded",
    "hasChildren",
    "tooltip",
    "draggable",
    "environment",
    "environmentName",
    "environmentColor",
    "environmentInherited",
    "connectionIndex",
    "pinnedShortcut",
];
/// `Qt::UserRole`.
const USER_ROLE: i32 = 0x0100;

#[derive(Default)]
pub struct HostListModelRust {
    /// The list service: rows, tree state, filter, clipboard, probe tokens.
    list: HostList,
    /// The handed-over application state, shared with the shell (injected in `initialize`):
    /// exactly the config `AppController` reads and QML saves with `controller.persist()`.
    deps: Injected,
    status: QString,
    hint: QString,
    availability: availability::Worker,
}

fn qs(s: &str) -> QString {
    QString::from(s)
}

fn indices(list: &QList<i32>) -> Vec<usize> {
    list.iter()
        .filter_map(|&i| usize::try_from(i).ok())
        .collect()
}

fn to_qlist(rows: impl IntoIterator<Item = usize>) -> QList<i32> {
    rows.into_iter()
        .filter_map(|r| i32::try_from(r).ok())
        .collect()
}

fn parse_json(invokable: &str, text: &QString) -> Value {
    crate::qml_json::value(invokable, &text.to_string())
        .map(|j| Value::from_json(&j))
        .unwrap_or(Value::Null)
}

/// The mutation's outcome as a `QVariant` for QML.
fn outcome_variant(out: &Outcome) -> QVariant {
    crate::qml_variant::from_json(&out.to_json())
}

/// The distro logo's embedded SVG path as a `file:` URL (Qt needs one); "" when there is none.
fn file_url(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    QUrl::from_local_file(&qs(path)).to_qstring().to_string()
}

/// The first icon of `a|b` the theme has.
fn theme_icon(names: &str) -> String {
    shell_qobj::qobject::theme_icon(&qs(names)).to_string()
}

impl cxx_qt::Initialize for qobject::HostListModel {
    fn initialize(mut self: Pin<&mut Self>) {
        // Injected once, when QML constructs the model: the same state `AppController` reads
        // and saves. There is no fallback — a missing `hand_over` fails here, loudly.
        self.as_mut().rust_mut().deps = Injected::from_root();
    }
}

impl HostListModelRust {
    /// Runs `f` with the list and the handed-over shared state (the config `AppController`
    /// persists). The borrow is held only inside `f` — no Qt call, signal emission or
    /// reentrant invokable happens while it is held (a violation panics on the
    /// `try_borrow_mut` guard); Qt work follows after it ends.
    fn with_list<R>(&self, f: impl FnOnce(&HostList, &mut AppState) -> R) -> R {
        let mut app = self.deps.state("HostListModel");
        f(&self.list, &mut app)
    }

    /// [`Self::with_list`] for the invokables that change the list state.
    fn with_list_mut<R>(&mut self, f: impl FnOnce(&mut HostList, &mut AppState) -> R) -> R {
        let mut app = self.deps.state("HostListModel");
        f(&mut self.list, &mut app)
    }
}

impl qobject::HostListModel {
    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Some(v) = self.list.view(index.row()) else {
            return QVariant::default();
        };
        let (color, glyph, logo) = v.distro.clone().unwrap_or_default();
        let text = |s: &str| QVariant::from(&qs(s));
        match role - USER_ROLE {
            0 => QVariant::from(&i32::try_from(v.row.depth).unwrap_or(0)),
            1 => text(hosts::kind_name(v.row.kind)),
            2 => text(&v.row.label),
            3 => text(&v.row.subtitle),
            4 => text(&v.row.badge),
            5 => text(&v.icon),
            6 => text(&color),
            7 => text(&glyph),
            8 => text(&file_url(&logo)),
            9 => QVariant::from(&v.row.error),
            10 => QVariant::from(&v.row.expanded),
            11 => QVariant::from(&v.row.has_children),
            12 => text(&v.tooltip),
            13 => QVariant::from(&(!v.row.is_shortcut() && v.row.kind != RowKind::Recent)),
            14 => text(&v.environment),
            15 => text(&v.environment_name),
            16 => text(&v.environment_color),
            17 => QVariant::from(&v.environment_inherited),
            18 => {
                let index = if v.row.kind == RowKind::Connection {
                    i32::try_from(v.row.index).unwrap_or(-1)
                } else {
                    -1
                };
                QVariant::from(&index)
            }
            19 => QVariant::from(&v.row.in_pinned),
            _ => QVariant::default(),
        }
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (i, name) in (USER_ROLE..).zip(ROLES) {
            roles.insert(i, QByteArray::from(name));
        }
        roles
    }

    fn row_count(&self, _parent: &QModelIndex) -> i32 {
        i32::try_from(self.list.row_count()).unwrap_or(i32::MAX)
    }

    fn open_host_indices(&self, connections_json: &QString) -> QVariant {
        let Value::Seq(connections) = parse_json("openHostIndices", connections_json) else {
            return crate::qml_variant::from_json(&serde_json::json!([]));
        };
        let indices: Vec<_> = self.with_list(|_, app| {
            connections
                .iter()
                .filter_map(|conn| current_entry_index(&app.cfg, conn))
                .collect()
        });
        crate::qml_variant::from_json(&serde_json::json!(indices))
    }

    fn refresh(mut self: Pin<&mut Self>) {
        let rebuilt = self
            .as_mut()
            .rust_mut()
            .with_list_mut(|list, app| list.rebuild(&mut app.cfg));
        // The same rows again (a config change that touched nothing shown, a repeated search):
        // keep the delegates, the scroll position and the selection instead of rebuilding them.
        if let Some(views) = rebuilt.views {
            self.as_mut().begin_reset_model();
            self.as_mut().rust_mut().list.install(views);
            self.as_mut().end_reset_model();
        }
        self.as_mut().set_status(qs(&rebuilt.status));
        self.as_mut().set_hint(qs(&rebuilt.hint));
    }

    fn set_filter(mut self: Pin<&mut Self>, text: &QString) {
        let changed = self.as_mut().rust_mut().list.set_filter(&text.to_string());
        if changed {
            self.as_mut().refresh();
        }
    }

    fn set_workload_names(mut self: Pin<&mut Self>, names_json: &QString) {
        let names = match parse_json("setWorkloadNames", names_json) {
            Value::Map(pairs) => pairs
                .iter()
                .filter_map(|(index, names)| {
                    Some((value_str(index).parse().ok()?, value_str(names)))
                })
                .collect(),
            _ => std::collections::HashMap::new(),
        };
        if self.as_mut().rust_mut().list.set_workload_names(names) {
            self.as_mut().refresh();
        }
    }

    fn set_expanded(
        mut self: Pin<&mut Self>,
        row: i32,
        expanded: bool,
        keep: &QList<i32>,
    ) -> QList<i32> {
        let old = self.as_mut().rust_mut().list.set_expanded(row, expanded);
        let Some(old) = old else {
            return keep.clone();
        };
        self.as_mut().refresh();
        let mapped = self
            .as_mut()
            .rust_mut()
            .list
            .remap_kept(&old, &keep.iter().copied().collect::<Vec<i32>>());
        mapped.into_iter().collect()
    }

    fn row(&self, row: i32) -> QVariant {
        let json = self.with_list(|list, app| list.row_json(&app.cfg, row));
        json.map(|j| crate::qml_variant::from_json(&j))
            .unwrap_or_default()
    }

    fn entry_json(&self, kind: &QString, index: i32) -> QString {
        self.with_list(|list, app| list.entry_json(&app.cfg, &kind.to_string(), index))
            .map(|s| qs(&s))
            .unwrap_or_default()
    }

    fn tab_save_plan(&self, conn_json: &QString) -> QVariant {
        let tab = parse_json("tab_save_plan", conn_json);
        crate::qml_variant::from_json(
            &self.with_list(|list, app| list.tab_save_plan(&app.cfg, &tab)),
        )
    }

    fn selected_connections(&self, rows: &QList<i32>) -> QList<i32> {
        let selected = indices(rows);
        to_qlist(self.with_list(|list, _| list.selected_connections(&selected)))
    }

    fn drop_zone(&self, row: i32, y_fraction: f64) -> i32 {
        self.list.drop_zone(row, y_fraction)
    }

    fn drop_rows(
        mut self: Pin<&mut Self>,
        current: i32,
        selected: &QList<i32>,
        target: i32,
        y_fraction: f64,
    ) -> QVariant {
        let selected = indices(selected);
        let out = self.as_mut().rust_mut().with_list_mut(|list, app| {
            list.drop_rows(&mut app.cfg, current, &selected, target, y_fraction)
        });
        outcome_variant(&out)
    }

    fn reveal(mut self: Pin<&mut Self>, kind: &QString, index: i32) -> i32 {
        let entry = self
            .as_mut()
            .rust_mut()
            .with_list_mut(|list, app| list.reveal(&app.cfg, &kind.to_string(), index));
        let Some((entry, expanded)) = entry else {
            return -1;
        };
        // A saved change has already refreshed the rows (`configChanged`): only an expanded
        // folder, or an entry that is not among them, needs another rebuild.
        let row = self.list.row_of_entry(&entry);
        if !expanded && row >= 0 {
            return row;
        }
        self.as_mut().refresh();
        self.list.row_of_entry(&entry)
    }

    fn group_names(&self) -> QStringList {
        self.with_list(|list, app| list.group_names(&app.cfg))
            .iter()
            .map(|s| qs(s))
            .collect()
    }

    fn folder_move_targets(&self, path: &QString) -> QStringList {
        self.with_list(|list, app| list.folder_move_targets(&app.cfg, &path.to_string()))
            .iter()
            .map(|s| qs(s))
            .collect()
    }

    fn folder_contents(&self, path: &QString) -> QVariant {
        let json = self.with_list(|list, app| list.folder_contents(&app.cfg, &path.to_string()));
        crate::qml_variant::from_json(&json)
    }

    fn store_entry(
        &self,
        kind: &QString,
        entry_kind: &QString,
        index: i32,
        data_json: &QString,
    ) -> QVariant {
        let data = parse_json("store_entry", data_json);
        let out = self.with_list(|list, app| {
            list.store_entry(
                &mut app.cfg,
                &kind.to_string(),
                &entry_kind.to_string(),
                index,
                data,
            )
        });
        outcome_variant(&out)
    }

    fn duplicate(&self, kind: &QString, index: i32) -> QVariant {
        let out =
            self.with_list(|list, app| list.duplicate(&mut app.cfg, &kind.to_string(), index));
        outcome_variant(&out)
    }

    fn move_by(&self, kind: &QString, index: i32, delta: i32) -> QVariant {
        let out =
            self.with_list(|list, app| list.move_by(&mut app.cfg, &kind.to_string(), index, delta));
        outcome_variant(&out)
    }

    fn move_to_group(
        mut self: Pin<&mut Self>,
        kind: &QString,
        index: i32,
        name: &QString,
    ) -> QVariant {
        let out = self.as_mut().rust_mut().with_list_mut(|list, app| {
            list.move_to_group(&mut app.cfg, &kind.to_string(), index, &name.to_string())
        });
        outcome_variant(&out)
    }

    fn remove_entry(&self, kind: &QString, index: i32) -> QVariant {
        let out =
            self.with_list(|list, app| list.remove_entry(&mut app.cfg, &kind.to_string(), index));
        outcome_variant(&out)
    }

    fn rename_entry(&self, kind: &QString, index: i32, name: &QString) -> QVariant {
        let out = self.with_list(|list, app| {
            list.rename_entry(&mut app.cfg, &kind.to_string(), index, &name.to_string())
        });
        outcome_variant(&out)
    }

    fn copy_rows(mut self: Pin<&mut Self>, rows: &QList<i32>, cut: bool) -> QVariant {
        let rows = indices(rows);
        let out = self
            .as_mut()
            .rust_mut()
            .with_list_mut(|list, app| list.copy_rows(&mut app.cfg, &rows, cut));
        outcome_variant(&out)
    }

    fn paste_at(mut self: Pin<&mut Self>, row: i32) -> QVariant {
        let out = self
            .as_mut()
            .rust_mut()
            .with_list_mut(|list, app| list.paste_at(&mut app.cfg, row));
        outcome_variant(&out)
    }

    fn cancel_cut(mut self: Pin<&mut Self>) -> bool {
        self.as_mut().rust_mut().list.cancel_cut()
    }

    fn has_clip(&self) -> bool {
        self.list.has_clip()
    }

    fn is_cut(&self, row: i32) -> bool {
        self.with_list(|list, app| list.is_cut(&app.cfg, row))
    }

    fn group_row(&self, path: &QString) -> i32 {
        self.list.group_row(&path.to_string())
    }

    fn bulk_delete(&self, list: &QList<i32>) -> QVariant {
        let indices = indices(list);
        let out = self.with_list(|list, app| list.bulk_delete(&mut app.cfg, &indices));
        outcome_variant(&out)
    }

    fn bulk_apply(mut self: Pin<&mut Self>, list: &QList<i32>, changes_json: &QString) -> QVariant {
        let changes = parse_json("bulk_apply", changes_json);
        let picked: Vec<i64> = list.iter().map(|&i| i64::from(i)).collect();
        let out = self
            .as_mut()
            .rust_mut()
            .with_list_mut(|list, app| list.bulk_apply(&mut app.cfg, &picked, &changes));
        outcome_variant(&out)
    }

    fn add_group(mut self: Pin<&mut Self>, parent: &QString, name: &QString) -> QVariant {
        let out = self.as_mut().rust_mut().with_list_mut(|list, app| {
            list.add_group(&mut app.cfg, &parent.to_string(), &name.to_string())
        });
        outcome_variant(&out)
    }

    fn rename_folder(mut self: Pin<&mut Self>, path: &QString, name: &QString) -> QVariant {
        let out = self.as_mut().rust_mut().with_list_mut(|list, app| {
            list.rename_folder(&mut app.cfg, &path.to_string(), &name.to_string())
        });
        outcome_variant(&out)
    }

    fn move_folder(mut self: Pin<&mut Self>, path: &QString, parent: &QString) -> QVariant {
        let out = self.as_mut().rust_mut().with_list_mut(|list, app| {
            list.move_folder(&mut app.cfg, &path.to_string(), &parent.to_string())
        });
        outcome_variant(&out)
    }

    fn move_folder_by(mut self: Pin<&mut Self>, path: &QString, delta: i32) -> QVariant {
        let out = self
            .as_mut()
            .rust_mut()
            .with_list_mut(|list, app| list.move_folder_by(&mut app.cfg, &path.to_string(), delta));
        outcome_variant(&out)
    }

    fn sort_mode(&self) -> QString {
        qs(&self.with_list(|list, app| list.sort_mode(&app.cfg)))
    }

    fn set_sort_mode(&self, mode: &QString) -> QVariant {
        let out = self.with_list(|list, app| list.set_sort_mode(&mut app.cfg, &mode.to_string()));
        outcome_variant(&out)
    }

    fn delete_folder_into(mut self: Pin<&mut Self>, path: &QString, dest: &QString) -> QVariant {
        let out = self.as_mut().rust_mut().with_list_mut(|list, app| {
            list.delete_folder_into(&mut app.cfg, &path.to_string(), &dest.to_string())
        });
        outcome_variant(&out)
    }

    fn group_environment(&self, path: &QString) -> QVariant {
        let json = self.with_list(|list, app| list.group_environment(&app.cfg, &path.to_string()));
        crate::qml_variant::from_json(&json)
    }

    fn environments(&self) -> QVariant {
        let json = self.with_list(|list, app| list.environments_value(&app.cfg));
        crate::qml_variant::from_json(&json)
    }

    fn entry_environment(&self, kind: &QString, index: i32) -> QVariant {
        self.with_list(|list, app| list.entry_environment(&app.cfg, &kind.to_string(), index))
            .map(|j| crate::qml_variant::from_json(&j))
            .unwrap_or_default()
    }

    fn set_entry_environment(
        self: Pin<&mut Self>,
        kind: &QString,
        index: i32,
        env: &QString,
    ) -> QVariant {
        let out = self.with_list(|list, app| {
            list.set_entry_environment(&mut app.cfg, &kind.to_string(), index, &env.to_string())
        });
        outcome_variant(&out)
    }

    fn set_group_environment(self: Pin<&mut Self>, path: &QString, env: &QString) -> QVariant {
        let out = self.with_list(|list, app| {
            list.set_group_environment(&mut app.cfg, &path.to_string(), &env.to_string())
        });
        outcome_variant(&out)
    }

    fn open_json(&self, kind: &QString, index: i32) -> QString {
        self.with_list(|list, app| list.open_json(&app.cfg, &kind.to_string(), index))
            .map(|s| qs(&s))
            .unwrap_or_default()
    }

    fn recent_hosts(&self) -> QVariant {
        self.with_list(|_, app| {
            let rows: Vec<_> = recent_connections(&app.cfg)
                .into_iter()
                .take(3)
                .map(
                    |(index, conn)| serde_json::json!({"index": index, "label": entry_label(conn)}),
                )
                .collect();
            crate::qml_variant::from_json(&serde_json::json!(rows))
        })
    }

    fn is_pinned(&self, index: i32) -> bool {
        self.with_list(|list, app| list.is_pinned(&app.cfg, index))
    }

    fn set_pinned(&self, index: i32, pinned: bool) -> QVariant {
        let out = self.with_list(|list, app| list.set_pinned(&mut app.cfg, index, pinned));
        outcome_variant(&out)
    }

    fn delete_group(mut self: Pin<&mut Self>, path: &QString) -> QVariant {
        let out = self
            .as_mut()
            .rust_mut()
            .with_list_mut(|list, app| list.delete_group(&mut app.cfg, &path.to_string()));
        outcome_variant(&out)
    }

    fn copy_command(&self, index: i32) -> QVariant {
        self.with_list(|list, app| list.copy_command(&app.cfg, index))
            .map(|out| outcome_variant(&out))
            .unwrap_or_default()
    }

    fn copy_address(&self, index: i32) -> QVariant {
        self.with_list(|list, app| list.copy_address(&app.cfg, index))
            .map(|out| outcome_variant(&out))
            .unwrap_or_default()
    }

    fn nettool(&self, index: i32, tool: &QString) -> QVariant {
        let out = self.with_list(|list, app| list.nettool(&app.cfg, index, &tool.to_string()));
        match out {
            Some(Ok((cmd, title))) => {
                crate::qml_variant::from_json(&serde_json::json!({ "cmd": cmd, "title": title }))
            }
            Some(Err(w)) => outcome_variant(&Outcome::warning(w)),
            None => outcome_variant(&Outcome::default()),
        }
    }

    fn tools(&self) -> QVariant {
        crate::qml_variant::from_json(&self.list.tools_value())
    }

    fn icon_choices(&self) -> QVariant {
        crate::qml_variant::from_json(&self.list.icon_choices_value(theme_icon))
    }

    fn kind_support(&self) -> QVariant {
        crate::qml_variant::from_json(
            &self.with_list(|list, app| list.kind_support_value(&app.cfg)),
        )
    }

    fn shells(&self) -> QVariant {
        let which = |n: &str| ssh::which(n, std::env::var("PATH").ok().as_deref());
        crate::qml_variant::from_json(&crate::panes_qobj::local_shells_json_value(
            &termigator_core::proto::local_shell::detect(&which),
        ))
    }

    fn menu_icon(&self, text: &QString) -> QString {
        qs(&hosts::menu_icon(&text.to_string())
            .map(theme_icon)
            .unwrap_or_default())
    }
}

#[cfg(test)]
mod tests;
