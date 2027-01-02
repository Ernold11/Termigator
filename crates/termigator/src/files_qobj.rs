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

use std::collections::HashMap;
use std::pin::Pin;
use std::time::Instant;

use cxx_qt::CxxQtType;
use cxx_qt_lib::QString;
use termigator_core::proc::runner::CancelHandle;
use termigator_core::proc::supervisor::AttemptId;
use termigator_core::remote::files::FilesService;
pub(crate) use termigator_core::remote::files::err_text;

use crate::inject::Injected;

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

    #[namespace = "termigator::terminal"]
    unsafe extern "C++" {
        include!("termigator/src/terminal_native.h");
        #[rust_name = "local_stamp_at"]
        fn localStampAt(seconds: i64) -> i64;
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
        /// Free bytes available for the shown folder (Commander's status line); -1 = unknown.
        #[qproperty(i64, free_space)]
        /// Resource metrics of the active target as JSON
        /// `{cpu, ramUsed, ramTotal, diskFree, diskTotal, netRx, netTx}` (CPU %, GiB,
        /// bytes/s); "" when there is no data (start / Windows local).
        #[qproperty(QString, resource_stats)]
        /// Bumped when a folder's computed size arrives or the size cache is cleared: the
        /// QML bindings for the Size column and the status line re-read the rows.
        #[qproperty(i32, dir_size_version)]
        /// The server asked for a password Files does not have (typed in the terminal, not saved):
        /// the panel offers to ask for it, and the QML retries while the terminal logs in.
        #[qproperty(bool, auth_required)]
        /// The host has a saved password but the vault is locked: the last command could not be
        /// started until the master password is entered (CommanderSide offers Unlock…).
        #[qproperty(bool, vault_locked)]
        #[qproperty(QString, transfers_id)]
        /// The Commander side that ordered transfers from this panel ("left" / "right");
        /// "" for a single Files panel.
        #[qproperty(QString, transfers_owner)]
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

        /// The answer to [`FilesCore::list_names`]: `json` is `{"names":[{"name","isDir"}]}`
        /// or `{"error":"Cannot list <dir>"}`.
        #[qsignal]
        fn names_listed(self: Pin<&mut FilesCore>, request: i32, json: QString);

        /// A local operation (New folder, Rename, Delete) failed; `text` is the reason.
        #[qsignal]
        fn local_op_failed(self: Pin<&mut FilesCore>, text: QString);

        /// Open a local file with the desktop's default application (Edit without `editor`).
        #[qsignal]
        fn open_url(self: Pin<&mut FilesCore>, path: QString);

        /// Binds the panel to an SSH entry (JSON, as stored), `""` = no SSH tab.
        #[qinvokable]
        fn set_target(self: Pin<&mut FilesCore>, entry_json: &QString, label: &QString);

        /// Shows this computer instead of a host, from the folder `start` ("": home).
        #[qinvokable]
        fn set_local_target(self: Pin<&mut FilesCore>, start: &QString, label: &QString);

        /// The shown folder of this computer changed on the disk: lists it again, quietly.
        #[qinvokable]
        fn folder_changed(self: Pin<&mut FilesCore>);

        /// Whether the rows start with the pinned ".." (they do at first).
        #[qinvokable]
        fn set_up_row(self: Pin<&mut FilesCore>, on: bool);

        /// Where these rows (JSON) are after the last model reset, found by name; nothing once
        /// another folder is shown.
        #[qinvokable]
        fn carried_rows(self: &FilesCore, rows_json: &QString) -> QString;

        /// The panel is shown (lists a stale target) or hidden (does not).
        #[qinvokable]
        fn set_active(self: Pin<&mut FilesCore>, on: bool);

        #[qinvokable]
        fn refresh(self: Pin<&mut FilesCore>);

        /// Refresh the free space of the shown folder (Commander's status line): local
        /// `statvfs` off the window thread or `df -Pk` on the host in the background.
        #[qinvokable]
        fn refresh_free_space(self: Pin<&mut FilesCore>);

        /// Refresh the active target's resource metrics (CPU %, memory, disk, network):
        /// Linux `/proc` + `statvfs(cwd)` off the window thread, `/proc`/`df` on the host
        /// through one side command; Windows local reports no data ("—").
        #[qinvokable]
        fn refresh_resource_stats(self: Pin<&mut FilesCore>);

        /// List the immediate names (hidden included) of `dir` on this panel's side for
        /// Commander's collision check; the answer emits `namesListed(request, json)`.
        #[qinvokable]
        fn list_names(self: Pin<&mut FilesCore>, request: i32, dir: &QString);

        /// Space on a folder row: compute its recursive size in the background (local tree
        /// walk off the window thread or `du -sk --` on the host) and cache it until refresh.
        #[qinvokable]
        fn request_dir_size(self: Pin<&mut FilesCore>, row: i32);

        /// A password typed for the current host (kept in memory for this session); lists again.
        #[qinvokable]
        fn submit_password(self: Pin<&mut FilesCore>, password: &QString);

        /// The saved passwords were locked: the typed ones are forgotten too.
        #[qinvokable]
        fn forget_passwords(self: Pin<&mut FilesCore>);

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

        /// `{kind: up|entry|none, name, lossyName, path, isDir, isLink, size}` of a row.
        #[qinvokable]
        fn row_info(self: &FilesCore, row: i32) -> QString;

        #[qinvokable]
        fn cwd_lossy(self: &FilesCore) -> bool;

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

        /// Queues the steps of a Commander transfer (JSON `[{source, target, isDir}]`):
        /// uploads destination folders, downloads full local paths; `moving` deletes the
        /// checked original after each copy.
        #[qinvokable]
        fn queue_steps(self: Pin<&mut FilesCore>, upload: bool, steps_json: &QString, moving: bool);

        /// Queues steps between this side's host (source) and the other Commander side's host
        /// (target), each through a private folder on this computer; `moving` deletes the
        /// checked original on the source host after both legs succeeded.
        #[qinvokable]
        fn queue_relay(self: Pin<&mut FilesCore>, steps_json: &QString, moving: bool);

        #[qinvokable]
        fn has_as_user_shell(self: &FilesCore) -> bool;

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

        /// Copy (`moving` false) or move remote paths (JSON array of full paths) into
        /// `target` on this panel's host; the panel refreshes when the command ends.
        #[qinvokable]
        fn copy_on_host(
            self: Pin<&mut FilesCore>,
            moving: bool,
            sources_json: &QString,
            target: &QString,
        );

        /// Copy `source` to the full remote path `target` in the same folder under a new name
        /// (Commander Shift+F5); an existing target is refused.
        #[qinvokable]
        fn copy_on_host_as(self: Pin<&mut FilesCore>, source: &QString, target: &QString);

        /// `{what, mode, anyDir}` for the permissions dialog.
        #[qinvokable]
        fn permissions_info(self: &FilesCore, rows_json: &QString) -> QString;

        #[qinvokable]
        fn chmod(self: Pin<&mut FilesCore>, rows_json: &QString, mode: i32, recursive: bool);

        /// Edit (auto-upload on save).
        #[qinvokable]
        fn edit_entry(self: Pin<&mut FilesCore>, row: i32);

        /// View (read-only temporary copy, opened locally; never uploaded back).
        #[qinvokable]
        fn view_entry(self: Pin<&mut FilesCore>, row: i32);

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

        /// `["name (host)"]` of the open copies with changes not uploaded (or never saved), for the question
        /// before closing.
        #[qinvokable]
        fn edit_names(self: &FilesCore) -> QString;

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

/// Set in a check run: the footer reads hosts the way it does on Windows.
pub(crate) const FOOTER_SHELL_ENV: &str = "TERMIGATOR_FOOTER_SHELL";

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
    /// The as-user shell this panel holds in the registry (one `acquire` per `release`;
    /// the last holder ends it). Released on stop, retarget, failure, and panel
    /// destruction (tab closed).
    as_user_held: Option<std::sync::Arc<termigator_core::remote::as_user::Shell>>,
    /// This panel listed a folder of its host, so its footer may connect there too
    /// ([`termigator_core::remote::footer_shell`]).
    footer_hold: Option<termigator_core::remote::footer_shell::Hold>,
    status: QString,
    busy: bool,
    has_target: bool,
    label: QString,
    show_hidden: bool,
    sort_column: i32,
    ascending: bool,
    editing: bool,
    free_space: i64,
    resource_stats: QString,
    dir_size_version: i32,
    auth_required: bool,
    vault_locked: bool,
    transfers_id: QString,
    transfers_owner: QString,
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
    /// settings; never sent to a worker thread. Also carries the one Supervisor of this app
    /// instance, to which every spawned Files process is reported as an attempt.
    deps: Injected,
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
            free_space: -1,
            resource_stats: QString::default(),
            dir_size_version: 0,
            auth_required: false,
            vault_locked: false,
            transfers_id: QString::default(),
            transfers_owner: QString::default(),
            terminal_user: QString::default(),
            listing_error: QString::default(),
            as_user: QString::default(),
            as_user_gen: 0,
            as_user_pending: None,
            as_user_gated: None,
            as_user_held: None,
            footer_hold: None,
            follow_on: true,
            follow_paused: false,
            terminal_dir: QString::default(),
            active: false,
            service: FilesService::new(),
            pending: HashMap::new(),
            gated: HashMap::new(),
            clock: Instant::now(),
            deps: Injected::default(),
        }
    }
}

impl cxx_qt::Initialize for qobject::FilesCore {
    fn initialize(mut self: Pin<&mut Self>) {
        // Injected once, when QML constructs the panel: the same state `AppController` reads
        // and saves. There is no fallback — a missing `hand_over` fails here, loudly.
        self.as_mut().rust_mut().deps = Injected::from_root();
        // Windows' OpenSSH has no ControlMaster; the checks take that way elsewhere too.
        let own_shell = cfg!(windows)
            || (std::env::var_os(crate::shell_qobj::SMOKE_TEST_ENV).is_some()
                && std::env::var_os(FOOTER_SHELL_ENV).is_some());
        self.as_mut().rust_mut().service.set_footer_shell(own_shell);
    }
}

#[cfg(test)]
mod tests;
