//! Files panel: `FilesCore`, exposed to QML as `Termigator.FilesCore`.
//!
//! `FilesCore` is the remote listing as a list model plus every command of the panel: the
//! browsing decisions live in [`FilesService`] (`termigator_core::remote::files`, no Qt, no
//! processes) and answer with [`FilesEffect`]s, which this adapter applies in order — the
//! `session_state.rs` event→effect pattern. What stays here needs Qt or the machine: the
//! qproperties, the command execution (gate, supervisor, worker threads), the transfer queue
//! and the editor start — the submodules split them by responsibility.
//!
//! Selections cross from QML as JSON arrays of row numbers. Remote names are bytes; QML only
//! ever sees their lossy display form, so everything that acts on a name goes back
//! through the row.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use std::time::{Duration, Instant, SystemTime};

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use serde_json::{Value as J, json};
use termigator_core::config::doc::Value;
use termigator_core::config::model::{section, strip_space};
use termigator_core::credentials::apply_credential;
use termigator_core::proc::runner::{self, CancelHandle, Command, DEFAULT_MAX_OUTPUT};
use termigator_core::proc::supervisor::{AttemptId, Supervisor};
use termigator_core::proto::ssh::{Env, ssh_password_env};
use termigator_core::proto::ssh_master::with_control_master_no;
pub(crate) use termigator_core::remote::files::err_text;
use termigator_core::remote::files::{
    FilesCtx, FilesEffect, FilesService, RowContent, RunPurpose, SideStat, TransferJob,
};
use termigator_core::remote::listing::{
    Argv, RemoteEntry, RemoteOps, display_name, edit_cache_path, host_key, human_size, mode_bits,
    remote_join,
};
use termigator_core::remote::panel::{self, Row, file_fingerprint, local_drop_paths, parse_drag};
use termigator_core::shell::split;

use crate::gate_start::{Begun, begin_gated, injected_supervisor, settle};
use crate::shell_qobj::{self, AppState, AppStateHandle};
use crate::transfers_qobj::{QueueError, ScpRequest, queue_scp, reveal_conn};

use crate::app::gates::Released;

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
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qproperty(QString, cwd)]
        #[qproperty(QString, status)]
        #[qproperty(bool, busy)]
        #[qproperty(bool, has_target)]
        #[qproperty(QString, label)]
        #[qproperty(bool, show_hidden)]
        #[qproperty(i32, sort_column)]
        #[qproperty(bool, ascending)]
        #[qproperty(bool, editing)]
        /// The server asked for a password Files does not have (typed in the terminal, not saved):
        /// the panel offers to ask for it, and the QML retries while the terminal logs in.
        #[qproperty(bool, auth_required)]
        #[qproperty(QString, transfers_id)]
        /// "Follow terminal folder" is per terminal tab (R21): the active tab's switch (the
        /// button shows off while following is paused).
        #[qproperty(bool, follow_on)]
        /// The active tab's following is paused: the user went to another folder in Files; a
        /// cd in the terminal to another folder, or the button, takes it back up.
        #[qproperty(bool, follow_paused)]
        /// The folder the active tab's terminal last reported (OSC 7); "" until one did.
        #[qproperty(QString, terminal_dir)]
        /// The terminal of the active tab runs as another user than Files (`sudo su func`):
        /// `{"user", "login", "pid", "root", "snippet"}` as JSON (`root`: the probed PID) (`snippet`: a bash/zsh prompt is in front,
        /// typing the folder hook there is safe); "" while it is the login user or unknown.
        #[qproperty(QString, terminal_user)]
        /// The last listing failed while the terminal runs as another user: a sentence for the
        /// user-switch banner (the status bar sits far from it in the side dock); "" otherwise.
        #[qproperty(QString, listing_error)]
        /// Files as another user (experimental): "" when the connection has no switch command,
        /// else `{"state": off|starting|password|ready|failed, "command", "user", "prompt", "error"}`.
        #[qproperty(QString, as_user)]
        type FilesCore = super::FilesCoreRust;
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginResetModel"]
        fn begin_reset_model(self: Pin<&mut FilesCore>);

        #[inherit]
        #[cxx_name = "endResetModel"]
        fn end_reset_model(self: Pin<&mut FilesCore>);
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &FilesCore, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &FilesCore) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &FilesCore, parent: &QModelIndex) -> i32;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        /// A warning box for the user.
        #[qsignal]
        fn warning(self: Pin<&mut FilesCore>, text: QString);

        /// The server copy of an edited file changed since it was opened; answer with
        /// `edit_overwrite(local)` or leave it (the next save asks again).
        #[qsignal]
        fn edit_conflict(self: Pin<&mut FilesCore>, question: QString, local: QString);

        /// An upload into another folder found these names there already; answer with
        /// `upload_checked`.
        #[qsignal]
        fn upload_clashes_found(self: Pin<&mut FilesCore>, question: QString);

        /// The config changed in a way that should be saved now (bookmarks, two panes).
        #[qsignal]
        fn persist_requested(self: Pin<&mut FilesCore>);

        /// A [`FilesCore::probe_terminal_user`] answer arrived (`terminalUser` may be unchanged).
        #[qsignal]
        fn terminal_user_probed(self: Pin<&mut FilesCore>);

        /// The user went to another folder (path bar, up, a folder opened, a bookmark): the
        /// panel pauses "Follow terminal folder" until it is clicked or the terminal cd's.
        #[qsignal]
        fn navigated_by_user(self: Pin<&mut FilesCore>);

        /// Open a local file with the desktop's default application (Edit without `editor`).
        #[qsignal]
        fn open_url(self: Pin<&mut FilesCore>, path: QString);

        /// Binds the panel to an SSH entry (JSON, as stored), `""` = no SSH tab.
        #[qinvokable]
        fn set_target(self: Pin<&mut FilesCore>, entry_json: &QString, label: &QString);

        /// The panel is shown (lists a stale target) or hidden (does not).
        #[qinvokable]
        fn set_active(self: Pin<&mut FilesCore>, on: bool);

        #[qinvokable]
        fn refresh(self: Pin<&mut FilesCore>);

        /// A password typed for the current host (kept in memory for this session); lists again.
        #[qinvokable]
        fn submit_password(self: Pin<&mut FilesCore>, password: &QString);

        /// List `path` (text of the path bar; blank = home).
        #[qinvokable]
        fn navigate(self: Pin<&mut FilesCore>, path: &QString);

        #[qinvokable]
        fn go_up(self: Pin<&mut FilesCore>);

        /// Double click: "" when handled (entered a folder / went up), "download" for a file.
        #[qinvokable]
        fn activate(self: Pin<&mut FilesCore>, row: i32) -> QString;

        /// The active session reported a new directory (OSC 7).
        #[qinvokable]
        fn follow_directory(self: Pin<&mut FilesCore>, path: &QString, enabled: bool);

        /// The Files side panel switched to terminal tab `tab_id` (R21): the panel's folder is
        /// remembered for the tab being left, and the new tab's folder is navigated to
        /// (following on: its terminal's folder; paused or off: what Files showed there).
        #[qinvokable]
        fn activate_tab(self: Pin<&mut FilesCore>, tab_id: i32);

        /// The active tab's terminal reported `path` (every prompt reports it, changed or
        /// not): remembered, a different folder ends a pause, and following navigates there.
        #[qinvokable]
        fn terminal_reported(self: Pin<&mut FilesCore>, path: &QString);

        /// The Follow button (or the local pane's copy of it) clicked: on goes to the
        /// terminal's folder at once, off stops following until clicked again.
        #[qinvokable]
        fn set_follow(self: Pin<&mut FilesCore>, on: bool);

        /// The user went to another folder in the local pane: following pauses (the
        /// navigated_by_user signal stays for this path).
        #[qinvokable]
        fn user_navigated(self: Pin<&mut FilesCore>);

        #[qinvokable]
        fn set_hidden(self: Pin<&mut FilesCore>, on: bool);

        /// Header click: 0 name, 1 size, 2 modified, 3 permissions, 4 owner.
        #[qinvokable]
        fn sort_by(self: Pin<&mut FilesCore>, column: i32);

        /// `{kind: up|entry|none, name, path, isDir, isLink}` of a row.
        #[qinvokable]
        fn row_info(self: &FilesCore, row: i32) -> QString;

        /// Single file → `local` (scp; a link may point at a folder, so it goes with `-r`).
        #[qinvokable]
        fn download_entry(self: Pin<&mut FilesCore>, row: i32, local: &QString);

        /// The question about local names that exist in `target`, "" when none.
        #[qinvokable]
        fn download_clashes(self: &FilesCore, rows_json: &QString, target: &QString) -> QString;

        /// Rows → folder `target`; `skip_clashes`: leave out what exists there.
        #[qinvokable]
        fn download_into(
            self: Pin<&mut FilesCore>,
            rows_json: &QString,
            target: &QString,
            skip_clashes: bool,
        );

        /// The question about remote names that exist in the target folder, "" when none.
        #[qinvokable]
        fn upload_clashes(self: &FilesCore, paths_json: &QString, target_row: i32) -> QString;

        /// Local paths → the folder of `target_row` (-1: the current one).
        #[qinvokable]
        fn upload_paths(
            self: Pin<&mut FilesCore>,
            paths_json: &QString,
            target_row: i32,
            skip_clashes: bool,
        );

        /// After `upload_clashes_found`: start the checked upload, skipping the clashes or not.
        #[qinvokable]
        fn upload_checked(self: Pin<&mut FilesCore>, skip_clashes: bool);

        /// After `edit_conflict`: upload the save anyway.
        #[qinvokable]
        fn edit_overwrite(self: Pin<&mut FilesCore>, local: &QString);

        #[qinvokable]
        fn mkdir(self: Pin<&mut FilesCore>, name: &QString);

        #[qinvokable]
        fn rename(self: Pin<&mut FilesCore>, row: i32, new_name: &QString);

        #[qinvokable]
        fn delete_question(self: &FilesCore, rows_json: &QString) -> QString;

        #[qinvokable]
        fn delete_rows(self: Pin<&mut FilesCore>, rows_json: &QString);

        /// `{what, mode, anyDir}` for the permissions dialog.
        #[qinvokable]
        fn permissions_info(self: &FilesCore, rows_json: &QString) -> QString;

        #[qinvokable]
        fn chmod(self: Pin<&mut FilesCore>, rows_json: &QString, mode: i32, recursive: bool);

        /// Edit (auto-upload on save).
        #[qinvokable]
        fn edit_entry(self: Pin<&mut FilesCore>, row: i32);

        /// Copy remote path.
        #[qinvokable]
        fn copy_path(self: &FilesCore, row: i32) -> QString;

        /// `{marks: [...], canAdd, canRemove}` of the bookmark menu.
        #[qinvokable]
        fn bookmark_state(self: &FilesCore) -> QString;

        #[qinvokable]
        fn add_bookmark(self: Pin<&mut FilesCore>);

        #[qinvokable]
        fn remove_bookmark(self: Pin<&mut FilesCore>);

        /// The payload of rows being dragged out (for the local pane).
        #[qinvokable]
        fn drag_payload(self: &FilesCore, rows_json: &QString) -> QString;

        /// `{error}` or `{rows}` for a payload dropped on the local pane.
        #[qinvokable]
        fn drop_rows(self: &FilesCore, payload: &QString) -> QString;

        /// Local paths of dropped file-manager URLs (JSON array in and out; remote URLs: `[]`).
        #[qinvokable]
        fn local_drop_paths(self: &FilesCore, urls_json: &QString) -> QString;

        /// A transfer of this panel's queue ended (`TransfersCore.jobFinished`).
        #[qinvokable]
        fn transfer_finished(self: Pin<&mut FilesCore>, job_json: &QString);

        /// Looks for saves of the working copies (a timer calls it while `editing`).
        #[qinvokable]
        fn poll_edits(self: Pin<&mut FilesCore>);

        /// Optional columns shown: `["permissions", "owner"]`.
        #[qinvokable]
        fn shown_columns(self: &FilesCore) -> QString;

        #[qinvokable]
        fn set_column(self: Pin<&mut FilesCore>, key: &QString, on: bool);

        /// Remembered column widths: `{"size": 74, ...}` (`launch.files_column_widths`).
        #[qinvokable]
        fn column_widths(self: &FilesCore) -> QString;

        #[qinvokable]
        fn set_column_width(self: Pin<&mut FilesCore>, key: &QString, width: i32);

        /// The longest texts of a column (0 Name, 1 Size, 2 Modified, 3 Permissions, 4 Owner) among
        /// the listed entries, JSON `["…", …]`, longest first (at most 6): the candidates for the
        /// widest cell, which the view measures with its font (double click on a column's grip).
        #[qinvokable]
        fn column_texts(self: &FilesCore, column: i32) -> QString;

        /// "Reset column widths": forgets every remembered width.
        #[qinvokable]
        fn reset_column_widths(self: Pin<&mut FilesCore>);

        /// `launch.<key>` (files_two_pane_side / files_two_pane_tabs).
        #[qinvokable]
        fn two_pane(self: &FilesCore, key: &QString) -> bool;

        #[qinvokable]
        fn set_two_pane(self: Pin<&mut FilesCore>, key: &QString, on: bool);

        /// Lists the host's processes to see who runs the terminal whose folder-tracking start
        /// reported `pid` ([`termigator_core::remote::terminal_user`]), beside the panel's own
        /// commands; the answer lands in `terminalUser`. False when nothing was started.
        #[qinvokable]
        fn probe_terminal_user(self: Pin<&mut FilesCore>, pid: i32) -> bool;

        /// `launch.files_user_switch`: what a terminal user switch does — "ask" (default),
        /// "always" (type the folder hook into the new shell) or "off" (no probing).
        #[qinvokable]
        fn user_switch_mode(self: &FilesCore) -> QString;

        /// Files as another user (experimental): runs the connection's switch command in a
        /// shell of its own; `asUser` follows (a password question, then ready or failed).
        #[qinvokable]
        fn start_as_user(self: Pin<&mut FilesCore>);

        /// Sends the typed answer to the open question once (never kept).
        #[qinvokable]
        fn answer_as_user(self: Pin<&mut FilesCore>, password: &QString);

        /// Cancels the start or ends the shell; Files works as the login user again.
        #[qinvokable]
        fn stop_as_user(self: Pin<&mut FilesCore>);

        #[qinvokable]
        fn local_dir(self: &FilesCore) -> QString;

        #[qinvokable]
        fn set_local_dir(self: &FilesCore, path: &QString);

        /// `{conn, label, cwd}` for a Synchronize dialog, "" without a target.
        #[qinvokable]
        fn binding_json(self: &FilesCore) -> QString;

        /// Window or tab closing: ends the command in flight.
        #[qinvokable]
        fn shutdown(self: Pin<&mut FilesCore>);
    }

    impl cxx_qt::Threading for FilesCore {}
    impl cxx_qt::Initialize for FilesCore {}
}

mod as_user;
mod commands;
mod effects;
mod follow;
mod helpers;
mod listing;
mod ops;

pub use helpers::*;

pub struct FilesCoreRust {
    cwd: QString,
    terminal_user: QString,
    listing_error: QString,
    as_user: QString,
    /// Bumped on every start / stop / retarget: a late answer of an older start is dropped.
    as_user_gen: u64,
    /// The shell waiting for a password.
    as_user_pending: Option<std::sync::Arc<termigator_core::remote::as_user::Shell>>,
    /// A shell start parked at the gate (Stage 2.1g, U3): the attempt waits for
    /// the terminal's login; `as_user_released` spawns it. A gen bump withdraws
    /// it (U4) — the attempt never spawned, and the env goes wiped.
    as_user_gated: Option<as_user::AsUserParked>,
    status: QString,
    busy: bool,
    has_target: bool,
    label: QString,
    show_hidden: bool,
    sort_column: i32,
    ascending: bool,
    editing: bool,
    auth_required: bool,
    transfers_id: QString,
    follow_on: bool,
    follow_paused: bool,
    terminal_dir: QString,
    active: bool,
    /// The browsing service (no Qt, no processes): the panel state, the follow book, the
    /// rows, the command tokens, the edit sessions and the uploads' bookkeeping. Its
    /// decisions answer with [`FilesEffect`]s, applied by this adapter.
    service: FilesService,
    /// The cancel handle and supervisor attempt of each panel command in flight, keyed by
    /// the service's token (the purpose and ticket live in the service).
    pending: HashMap<u64, (CancelHandle, Option<AttemptId>)>,
    /// Commands the gate holds back (Stage 2.2c), by token: the attempt waits
    /// for the terminal's login; `gate_released` spawns the command when the
    /// gate lets it through.
    gated: HashMap<u64, commands::GatedStart>,
    /// Monotonic start of the panel: the `now` (ms since) the service's debounce and
    /// retry decisions get with every call.
    clock: Instant,
    /// The handed-over application state, shared with the shell (injected in `initialize`):
    /// read for the launch section and credentials, written for the panel's remembered
    /// settings; never sent to a worker thread.
    app: Option<AppStateHandle>,
    /// The one Supervisor of this app instance (a clone of the state's, injected in
    /// `initialize`): every spawned Files process is reported to it as an attempt.
    supervisor: Option<Arc<Supervisor>>,
}

impl Default for FilesCoreRust {
    fn default() -> Self {
        Self {
            cwd: QString::default(),
            status: qs(termigator_core::remote::files::NO_TARGET_TEXT),
            busy: false,
            has_target: false,
            label: QString::default(),
            show_hidden: true,
            sort_column: 0,
            ascending: true,
            editing: false,
            auth_required: false,
            transfers_id: QString::default(),
            terminal_user: QString::default(),
            listing_error: QString::default(),
            as_user: QString::default(),
            as_user_gen: 0,
            as_user_pending: None,
            as_user_gated: None,
            follow_on: true,
            follow_paused: false,
            terminal_dir: QString::default(),
            active: false,
            service: FilesService::new(),
            pending: HashMap::new(),
            gated: HashMap::new(),
            clock: Instant::now(),
            app: None,
            supervisor: None,
        }
    }
}

impl cxx_qt::Initialize for qobject::FilesCore {
    fn initialize(mut self: Pin<&mut Self>) {
        // Injected once, when QML constructs the panel: the same state `AppController` reads
        // and saves. There is no fallback — a missing `hand_over` fails here, loudly.
        let app = shell_qobj::app_state_handle();
        self.as_mut().rust_mut().supervisor = Some(Arc::clone(&app.borrow().supervisor));
        self.as_mut().rust_mut().app = Some(app);
    }
}

#[cfg(test)]
mod tests;
