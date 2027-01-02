//! The Files panel's service over [`PanelState`] and [`FollowBook`]: the state and the
//! logic of every invokable and completion — browsing, edits, uploads and downloads, side
//! stats — without Qt, processes or gates (the `session_state.rs` pattern: decisions in,
//! [`FilesEffect`]s out).
//!
//! The adapter (`termigator/src/files_qobj.rs`) owns everything that needs Qt or the
//! machine: it takes the snapshots this service asks for ([`FilesCtx`], the remembered
//! store) and the observed file-system values (a working copy's mtime/size), applies the
//! effects in order and runs the spawned commands (gate, supervisor, worker threads), the
//! transfer queue and the editor, reporting back with [`FilesService::command_done`] /
//! [`FilesService::side_stat_done`]. Cancellation handles and supervisor attempts stay
//! adapter-side, keyed by the same token.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value as J;

use crate::config::doc::Value;
use crate::config::model::{strip_space, truthy};
use crate::proto::ssh::Env;
use crate::remote::follow::FollowBook;
use crate::remote::listing::{
    Argv, RemoteEntry, RemoteOps, display_name, host_key, human_size, is_auth_failure, is_windows,
    login_key, marked_windows, parse_ls_output, remote_join, remote_parent, with_typed_password,
};
use crate::remote::local_list::{self, DirSizeCancel, LocalDone, LocalWork};
use crate::remote::panel::{
    self, DragPayload, EditSession, EditUpload, Finish, Follow, HostBinding, PanelState, Row,
    SortColumn, Ticket,
};
use crate::vault::{Secret, forget_plain_password};

mod edit;
mod resources;
mod side;
mod transfer;
mod types;

pub use edit::is_executable_name;
pub use resources::{
    LocalResourceSample, RESOURCES_NO_MASTER, ResourceCounters, ResourceStats,
    local_resource_sample, local_resource_stats, parse_proc_net_dev, parse_proc_stat,
    parse_resource_output,
};
pub use transfer::{LOCAL_IGNORES_CASE, base_name, clash_question, upload_clash_names};
pub use types::{FilesEffect, RowContent, RunPurpose, SideStat, TransferJob};

/// The status of a panel without a target.
pub const NO_TARGET_TEXT: &str = "Open an SSH session — its files will show up here.";
/// The status while the server asks for a password Files does not have.
pub const AUTH_REQUIRED_TEXT: &str =
    "Authentication required — Files has no password for this host.";

/// The last line of stderr, else `failed (exit rc)`.
pub fn err_text(stderr: &[u8], rc: i32) -> String {
    let text = String::from_utf8_lossy(stderr);
    match strip_space(&text).lines().next_back() {
        Some(l) => l.to_owned(),
        None => format!("failed (exit {rc})"),
    }
}

/// The status line under a listing; `cwd` in its shown form.
pub fn listing_status(label: &str, cwd: &str, shown: usize, entries: &[RemoteEntry]) -> String {
    let n_dirs = entries.iter().filter(|e| e.is_dir).count();
    format!(
        "{label} · {cwd} — {shown} shown ({} total, {n_dirs} dir(s))",
        entries.len()
    )
}

/// What the machine and the app state give a browsing decision: the binary-lookup
/// environment and the panel's `launch` section. The adapter takes them per call (the
/// `HostList` style: the config is a parameter, never a global).
pub struct FilesCtx<'a> {
    pub env: &'a Env,
    pub launch: &'a Value,
}

impl FilesCtx<'_> {
    fn build(
        &self,
        conn: &Value,
        f: impl FnOnce(&RemoteOps<'_>) -> Result<Argv, String>,
    ) -> Result<Argv, String> {
        f(&RemoteOps {
            conn,
            launch: self.launch,
            env: self.env,
        })
    }
}

/// The browsing state of one Files panel and the logic of its invokables and completions.
pub struct FilesService {
    panel: PanelState,
    /// Which terminal tab the follow state belongs to (R21).
    follow_book: FollowBook,
    /// The display order of the rows (".." first, sorted, hidden filtered).
    rows: Vec<Row>,
    /// The panel's host label (the status texts and the argv error texts name it).
    label: String,
    /// An upload ended while a command ran: list again when it is over.
    refresh_after: bool,
    /// The next command token (panel commands and side commands share the counter).
    next_token: u64,
    /// Passwords typed into Files this session, by [`login_key`] (memory only).
    typed_passwords: HashMap<String, Secret>,
    active_tab: Option<i32>,
    container_dirs: HashMap<i32, Vec<u8>>,
    /// A panel command in flight: what it is for and the ticket it was started with
    /// (its cancel handle and supervisor attempt live in the adapter, same token).
    pending: HashMap<u64, (RunPurpose, Ticket)>,
    /// The folder and the names of `rows` ("" for ".."), and the same before the last change of
    /// the rows: how a selection finds its rows again ([`Self::carried_rows`]).
    named: (Vec<u8>, Vec<Vec<u8>>),
    named_before: (Vec<u8>, Vec<Vec<u8>>),
    /// The pinned ".." row is left out.
    no_up_row: bool,
    /// As `pending`, for a panel that shows this computer.
    local_pending: HashMap<u64, (LocalWork, Ticket)>,
    /// What went wrong with the last local operation: said again after the listings that follow
    /// it on their own, until the user goes on.
    local_error: Option<String>,
    /// The same for a failed host command, said again after the one listing it starts.
    op_error: Option<String>,
    /// Side runs in flight (a remote `stat` or the terminal-user probe), keyed by the
    /// token their [`FilesEffect::SideRun`] carries.
    side_pending: HashMap<u64, SideStat>,
    /// Free bytes of the shown folder; `None` until an answer for the current generation.
    free_space: Option<u64>,
    /// Bumped by every free-space refresh: older answers are dropped.
    free_gen: u64,
    /// Resource metrics of the active target; `None` = no data.
    resources: Option<ResourceStats>,
    /// Bumped when the target changes or resources are reset: older answers are dropped.
    resources_gen: u64,
    /// A resource read (local worker or host side command) is already on its way.
    resources_inflight: bool,
    /// Reads in a row that reached the host and gave nothing; at [`RESOURCE_TRIES`] the footer
    /// stops asking until the target changes (a host without `/proc`).
    resources_failures: u8,
    /// Hosts are read through the footer's own shell: this client has no shared connections.
    footer_shell: bool,
    /// `window.resource_footer`: off, nothing is read and no footer connection is asked for.
    resources_off: bool,
    /// The previous local counters sample: CPU and network are deltas against it.
    local_sample: Option<LocalResourceSample>,
    /// Computed folder sizes of the shown rows, by name, until the list is refreshed.
    dir_sizes: HashMap<Vec<u8>, u64>,
    /// Row names whose folder size is still being computed (local walk or host `du`).
    dir_size_inflight: HashSet<Vec<u8>>,
    /// Local folder walks in flight, by token: their cancellation switches.
    dir_size_local: HashMap<u64, DirSizeCancel>,
    /// Bumped when the rows are rebuilt or the folder changes: stale answers are dropped.
    dir_size_gen: u64,
    /// The server copy (its `stat` output) each working copy started from.
    edit_base: HashMap<PathBuf, String>,
    /// A save held back because the server copy changed; `edit_overwrite` answers it.
    edit_conflicts: HashMap<PathBuf, EditUpload>,
    /// Where each queued save goes: the server copy is stat'ed again after it.
    save_targets: HashMap<PathBuf, (Value, Vec<u8>)>,
    /// `purpose` of an Edit download → (host, remote path).
    /// The `bool`: a copy of this file was open, and its session went with this download.
    edit_pending: HashMap<String, (Value, Vec<u8>, bool)>,
    /// `purpose` of a View download → (host, remote path); opened once, never tracked.
    view_pending: HashMap<String, (Value, Vec<u8>)>,
    /// The open working copies (the debounce + fingerprint state machine).
    edits: HashMap<PathBuf, EditSession>,
    /// The (mtime, size) the adapter last observed for a working copy.
    edit_seen: HashMap<PathBuf, (SystemTime, u64)>,
    /// The next Edit download's purpose counter.
    next_edit: u64,
    /// The next upload job's tag counter.
    next_tag: u64,
    /// The tickets of the uploads in flight (the refresh after one only if the panel
    /// still shows that host and folder).
    upload_tickets: HashMap<u64, Ticket>,
    /// An upload waiting for the user: (folder, local paths, names already there).
    #[allow(clippy::type_complexity)]
    upload_check: Option<(Ticket, Vec<u8>, Vec<String>, Vec<String>)>,
}

impl Default for FilesService {
    fn default() -> Self {
        Self::new()
    }
}

impl FilesService {
    pub fn new() -> Self {
        Self {
            panel: PanelState::new(),
            follow_book: FollowBook::default(),
            rows: Vec::new(),
            label: String::new(),
            refresh_after: false,
            next_token: 0,
            typed_passwords: HashMap::new(),
            active_tab: None,
            container_dirs: HashMap::new(),
            pending: HashMap::new(),
            named: Default::default(),
            named_before: Default::default(),
            no_up_row: false,
            local_pending: HashMap::new(),
            local_error: None,
            op_error: None,
            side_pending: HashMap::new(),
            free_space: None,
            free_gen: 0,
            resources: None,
            resources_gen: 0,
            resources_inflight: false,
            resources_failures: 0,
            footer_shell: false,
            resources_off: false,
            local_sample: None,
            dir_sizes: HashMap::new(),
            dir_size_inflight: HashSet::new(),
            dir_size_local: HashMap::new(),
            dir_size_gen: 0,
            edit_base: HashMap::new(),
            edit_conflicts: HashMap::new(),
            save_targets: HashMap::new(),
            edit_pending: HashMap::new(),
            view_pending: HashMap::new(),
            edits: HashMap::new(),
            edit_seen: HashMap::new(),
            next_edit: 0,
            next_tag: 0,
            upload_tickets: HashMap::new(),
            upload_check: None,
        }
    }

    // ---- reads (the adapter's model) -------------------------------------------------------

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn entries(&self) -> &[RemoteEntry] {
        self.panel.entries()
    }

    pub fn entry_at(&self, row: usize) -> Option<&RemoteEntry> {
        match self.rows.get(row)? {
            Row::Entry(i) => self.panel.entries().get(*i),
            Row::Up => None,
        }
    }

    /// The entries behind `rows` (the ".." row has none).
    pub fn entries_of(&self, rows: &[usize]) -> Vec<RemoteEntry> {
        rows.iter()
            .filter_map(|r| self.entry_at(*r).cloned())
            .collect()
    }

    pub fn cwd(&self) -> &[u8] {
        self.panel.cwd()
    }

    pub fn conn(&self) -> Option<&Value> {
        self.panel.conn()
    }

    pub fn host_key(&self) -> Option<&str> {
        self.panel.host_key()
    }

    pub fn is_container(&self) -> bool {
        self.conn()
            .is_some_and(|c| c.get(super::containers::CONTAINER_KEY).is_some())
    }

    fn operation_error(&self, err: &[u8], rc: i32) -> String {
        if self.is_container()
            && let Some(message) = super::containers::files_error(rc, err)
        {
            return message.to_owned();
        }
        err_text(err, rc)
    }

    pub fn host_label(&self) -> &str {
        &self.label
    }

    pub fn is_busy(&self) -> bool {
        self.panel.is_busy()
    }

    /// The panel shows this computer, not a host.
    pub fn is_local(&self) -> bool {
        self.panel.is_local()
    }

    /// Free bytes available for the shown folder (Commander's status line), if known.
    pub fn free_space(&self) -> Option<u64> {
        self.free_space
    }

    /// A path of the panel for showing (on Windows this computer has its own form).
    fn shown(&self, path: &[u8]) -> String {
        if self.is_local() {
            local_list::shown_path(path)
        } else {
            display_name(path)
        }
    }

    pub fn is_windows(&self) -> bool {
        self.panel.is_windows()
    }

    /// The Follow button's switch of the active tab: off while paused.
    pub fn follow_on(&self) -> bool {
        self.follow_book.follow_on()
    }

    pub fn follow_paused(&self) -> bool {
        self.follow_book.follow_paused()
    }

    /// The folder the active tab's terminal last reported, "" when none did.
    pub fn terminal_dir(&self) -> &str {
        self.follow_book.terminal_dir()
    }

    pub fn show_hidden(&self) -> bool {
        self.panel.show_hidden
    }

    /// The sort column as the QML header index (0 name, 1 size, 2 modified, 3 mode, 4 owner).
    pub fn sort_column_index(&self) -> i32 {
        let col = self.panel.sort_column;
        [
            SortColumn::Name,
            SortColumn::Size,
            SortColumn::Modified,
            SortColumn::Mode,
            SortColumn::Owner,
        ]
        .iter()
        .position(|c| *c == col)
        .unwrap_or(0) as i32
    }

    pub fn ascending(&self) -> bool {
        self.panel.ascending
    }

    /// Snapshot of the current host for a dialog; `None` without a target.
    pub fn binding(&self) -> Option<HostBinding> {
        self.panel.binding()
    }

    /// A ticket for work that does not occupy the panel (an upload job).
    pub fn ticket(&self) -> Ticket {
        self.panel.ticket()
    }

    /// Whether a ticket still matches the shown host and folder.
    pub fn accept(&self, t: &Ticket) -> bool {
        self.panel.accept(t)
    }

    /// JSON for rows dragged out of the list (`.` and `..` are never carried).
    pub fn encode_drag(&self, entries: &[&RemoteEntry]) -> Vec<u8> {
        self.panel.encode_drag(entries)
    }

    /// Entries of a dropped payload that still exist in the folder on screen.
    pub fn resolve_drop(&self, payload: &DragPayload) -> Result<Vec<RemoteEntry>, &'static str> {
        self.panel.resolve_drop(payload)
    }

    /// The next command token; the side commands share this counter.
    fn take_token(&mut self) -> u64 {
        self.next_token += 1;
        self.next_token
    }

    /// The window closed while commands ran: their completions are ignored (the tickets
    /// are dropped without freeing the panel, like the old `pending.clear()`).
    pub fn forget_all_commands(&mut self) {
        self.pending.clear();
        self.local_pending.clear();
    }

    /// The content behind one row, for the adapter's `data()`.
    pub fn row_content(&self, row: usize) -> Option<RowContent> {
        match self.rows.get(row)? {
            Row::Up => Some(RowContent::Up),
            Row::Entry(i) => {
                let e = self.panel.entries().get(*i)?;
                let mut tooltip = format!(
                    "{}  {}",
                    e.mode,
                    self.shown(&remote_join(self.panel.cwd(), &e.name))
                );
                if !e.link_target.is_empty() {
                    tooltip.push_str(&format!(" -> {}", display_name(&e.link_target)));
                }
                Some(RowContent::Entry {
                    name: display_name(&e.name),
                    is_dir: e.is_dir,
                    is_link: e.is_link,
                    icon: if e.is_link {
                        "emblem-symbolic-link"
                    } else if e.is_dir {
                        "folder"
                    } else {
                        "text-x-generic"
                    },
                    size_text: if e.is_dir {
                        self.dir_sizes
                            .get(&e.name)
                            .map(|b| human_size(i64::try_from(*b).unwrap_or(i64::MAX)))
                            .unwrap_or_default()
                    } else {
                        human_size(e.size)
                    },
                    mtime: e.mtime.clone(),
                    mode: e.mode.clone(),
                    owner: e.owner.clone(),
                    tooltip,
                })
            }
        }
    }

    /// `{kind: up|entry|none, name, lossyName, path, isDir, isLink, size}` of a row.
    pub fn row_info(&self, row: i32) -> String {
        let idx = usize::try_from(row).ok();
        let none = serde_json::json!({"kind": "none"});
        let v = match idx.and_then(|r| self.rows.get(r).copied()) {
            Some(Row::Up) => serde_json::json!({"kind": "up"}),
            Some(Row::Entry(_)) => match idx.and_then(|r| self.entry_at(r)) {
                Some(e) => {
                    let dir_size = if e.is_dir {
                        self.dir_sizes.get(&e.name).copied()
                    } else {
                        None
                    };
                    let size = if e.is_dir {
                        dir_size.map_or(0, |b| i64::try_from(b).unwrap_or(i64::MAX))
                    } else {
                        e.size
                    };
                    let size_text = if e.is_dir {
                        dir_size
                            .map(|b| human_size(i64::try_from(b).unwrap_or(i64::MAX)))
                            .unwrap_or_default()
                    } else {
                        human_size(e.size)
                    };
                    serde_json::json!({
                        "kind": "entry",
                        "name": display_name(&e.name),
                        "lossyName": std::str::from_utf8(&e.name).is_err(),
                        "path": self.shown(&remote_join(self.panel.cwd(), &e.name)),
                        "isDir": e.is_dir,
                        "isLink": e.is_link,
                        "size": size,
                        "sizeText": size_text,
                    })
                }
                None => none,
            },
            None => none,
        };
        v.to_string()
    }

    // ---- decisions ----------------------------------------------------------------------

    /// Bind the panel to an SSH entry (`None` = no SSH tab). `conn` comes with its stored
    /// credential already applied (the adapter's job); the password typed earlier for this
    /// host is applied here. Returns the effects in today's order.
    pub fn set_target(
        &mut self,
        store: &mut Value,
        conn: Option<&Value>,
        label: &str,
        active: bool,
        ctx: &FilesCtx<'_>,
    ) -> Vec<FilesEffect> {
        let mut fx = vec![FilesEffect::SetListingError(String::new())];
        if self.leave_folder() {
            fx.push(FilesEffect::DirSizeChanged);
        }
        self.op_error = None;
        let Some(conn) = conn else {
            self.panel.set_target(None, b"");
            fx.push(FilesEffect::AsUserRetarget);
            self.refresh_after = false;
            fx.push(FilesEffect::SetHasTarget(false));
            fx.push(FilesEffect::SetLabel(String::new()));
            fx.extend(self.reset_resources());
            fx.extend(self.repopulate_effects());
            fx.push(FilesEffect::SetCwd(String::new()));
            fx.push(FilesEffect::Say(NO_TARGET_TEXT.to_owned()));
            return fx;
        };
        let key = host_key(conn);
        // A password typed for this host earlier in the session (the entry has none saved).
        let conn = match self.typed_passwords.get(&login_key(conn)) {
            Some(pw) if conn.get("password").is_none_or(|v| !truthy(v)) => {
                with_typed_password(conn, &String::from_utf8_lossy(pw.expose()))
            }
            _ => conn.clone(),
        };
        let last = panel::last_folder(store, &key);
        let reset = self.panel.set_target(Some(&conn), &last);
        fx.extend(self.target_set(ctx, label, active, reset));
        fx
    }

    /// Show this computer instead of a host, from the panel path `start` (empty: home).
    pub fn set_local_target(
        &mut self,
        ctx: &FilesCtx<'_>,
        start: &[u8],
        label: &str,
        active: bool,
    ) -> Vec<FilesEffect> {
        let had_sizes = self.leave_folder();
        self.op_error = None;
        let start = if start.is_empty() {
            Vec::new()
        } else {
            local_path(ctx, start)
        };
        let reset = self.panel.set_local(&start);
        let mut fx = vec![
            FilesEffect::SetListingError(String::new()),
            FilesEffect::SetAuthRequired(false),
        ];
        fx.extend(had_sizes.then_some(FilesEffect::DirSizeChanged));
        fx.extend(self.target_set(ctx, label, active, reset));
        fx
    }

    /// The folder Files shows belongs to the tab being left (R21): remember it before the
    /// target is cleared or switched (activate_tab would only see the fresh state).
    fn leave_folder(&mut self) -> bool {
        let shown = self.panel.cwd();
        if !shown.is_empty() {
            if self.is_container() {
                if let Some(tab) = self.active_tab {
                    self.container_dirs.insert(tab, shown.to_vec());
                }
            } else {
                self.follow_book.leaving(&String::from_utf8_lossy(shown));
            }
        }
        self.reset_dir_sizes()
    }

    /// The panel has a target; `reset`: another one than before, nothing listed yet.
    fn target_set(
        &mut self,
        ctx: &FilesCtx<'_>,
        label: &str,
        active: bool,
        reset: bool,
    ) -> Vec<FilesEffect> {
        self.label = label.to_owned();
        let mut fx = vec![
            FilesEffect::SetHasTarget(true),
            FilesEffect::SetLabel(label.to_owned()),
        ];
        if !reset {
            self.resources_failures = 0; // a new session to the same host: ask again
            return fx; // same target — keep the directory the user navigated to
        }
        fx.extend(self.reset_resources());
        fx.push(FilesEffect::AsUserRetarget);
        fx.extend(self.repopulate_effects());
        fx.push(FilesEffect::SetCwd(String::new()));
        fx.push(FilesEffect::Say(format!("{label}: ready.")));
        if active {
            fx.extend(self.refresh(ctx));
        }
        fx
    }

    /// The panel was shown: list a stale target (hidden: nothing).
    pub fn set_active(&mut self, ctx: &FilesCtx<'_>, on: bool) -> Vec<FilesEffect> {
        if on && self.panel.is_stale() && self.panel.has_target() && !self.panel.is_busy() {
            return self.refresh(ctx);
        }
        Vec::new()
    }

    /// The path `refresh` lists: the current folder, else the remembered one, else home.
    pub fn refresh(&mut self, ctx: &FilesCtx<'_>) -> Vec<FilesEffect> {
        let path = self.panel.refresh_path();
        self.navigate_to(ctx, path)
    }

    /// Whether the rows start with the pinned "..".
    pub fn set_up_row(&mut self, on: bool) -> Vec<FilesEffect> {
        self.no_up_row = !on;
        self.repopulate_effects()
    }

    /// Where `rows` of the model before its last reset are now, by the exact name; what is gone
    /// is left out, and everything once another folder is shown.
    pub fn carried_rows(&self, rows: &[usize]) -> Vec<usize> {
        let ((old_dir, old), (dir, names)) = (&self.named_before, &self.named);
        if old_dir != dir {
            return Vec::new();
        }
        let now: HashMap<&[u8], usize> = names
            .iter()
            .enumerate()
            .map(|(row, name)| (name.as_slice(), row))
            .collect();
        let mut out: Vec<usize> = rows
            .iter()
            .filter_map(|r| old.get(*r))
            .filter_map(|name| now.get(name.as_slice()).copied())
            .collect();
        out.sort_unstable();
        out
    }

    /// The folder on this computer changed on the disk: list it again, without a word. A busy
    /// panel does it afterwards.
    pub fn folder_changed(&mut self) -> Vec<FilesEffect> {
        if !self.is_local() || self.panel.cwd().is_empty() {
            return Vec::new();
        }
        if self.panel.is_busy() {
            self.refresh_after = true;
            return Vec::new();
        }
        self.panel.listing_started();
        let had = self.reset_dir_sizes();
        let mut fx = self.start_local(LocalWork::List(self.panel.cwd().to_vec()));
        if had {
            fx.push(FilesEffect::DirSizeChanged);
        }
        fx
    }

    /// A password typed for the current host (kept in memory for this session); lists again.
    pub fn submit_password(
        &mut self,
        store: &mut Value,
        password: &str,
        ctx: &FilesCtx<'_>,
    ) -> Vec<FilesEffect> {
        if password.is_empty() {
            return Vec::new();
        }
        let Some(conn) = self.panel.conn().cloned() else {
            return Vec::new();
        };
        let key = host_key(&conn);
        let typed = with_typed_password(&conn, password);
        let last = if conn.get(super::containers::CONTAINER_KEY).is_some() {
            self.panel.refresh_path()
        } else {
            panel::last_folder(store, &key)
        };
        self.typed_passwords
            .insert(login_key(&conn), Secret::new(password.as_bytes().to_vec()));
        self.panel.set_target(Some(&typed), &last);
        // The files open in an editor save with it too (a lock took theirs).
        let machine = login_key(&conn);
        for conn in self.file_conns().filter(|c| login_key(c) == machine) {
            *conn = with_typed_password(conn, password);
        }
        let mut fx = vec![FilesEffect::SetAuthRequired(false)];
        fx.extend(self.refresh(ctx));
        fx
    }

    /// The saved passwords were locked: those typed into Files go too, from the panel, the open
    /// working copies and what is under way for one.
    pub fn forget_typed_passwords(&mut self) {
        self.typed_passwords.clear();
        self.panel.forget_plain_password();
        for conn in self.file_conns() {
            forget_plain_password(conn);
        }
    }

    /// Every connection kept for a file: the open working copies and what is under way for one.
    fn file_conns(&mut self) -> impl Iterator<Item = &mut Value> {
        let checks = self.side_pending.values_mut().filter_map(|s| match s {
            SideStat::Check(up) => Some(&mut up.conn),
            _ => None,
        });
        checks
            .chain(self.edits.values_mut().map(EditSession::conn_mut))
            .chain(self.edit_conflicts.values_mut().map(|up| &mut up.conn))
            .chain(self.save_targets.values_mut().map(|(conn, _)| conn))
            .chain(self.edit_pending.values_mut().map(|(conn, ..)| conn))
            .chain(self.view_pending.values_mut().map(|(conn, _)| conn))
    }

    /// The path bar (`""` = home): a user navigation — following pauses first.
    pub fn navigate(&mut self, ctx: &FilesCtx<'_>, path: &str) -> Vec<FilesEffect> {
        let p = strip_space(path).to_owned();
        let mut fx = self.pause_follow_effects();
        let path = if p.is_empty() {
            b".".to_vec()
        } else {
            p.into_bytes()
        };
        fx.extend(self.navigate_to(ctx, path));
        fx
    }

    /// `goUp`: nothing at `/` or without a folder.
    pub fn go_up(&mut self, ctx: &FilesCtx<'_>) -> Vec<FilesEffect> {
        let cwd = self.panel.cwd().to_vec();
        if !(!cwd.is_empty() && cwd != b"/") {
            return Vec::new();
        }
        let mut fx = self.pause_follow_effects();
        fx.extend(self.navigate_to(ctx, remote_parent(&cwd)));
        fx
    }

    /// Double click on a row. The bool answers the invokable: `true` = "download" (a file).
    pub fn activate(&mut self, ctx: &FilesCtx<'_>, row: i32) -> (Vec<FilesEffect>, bool) {
        let Ok(r) = usize::try_from(row) else {
            return (Vec::new(), false);
        };
        match self.rows.get(r).copied() {
            Some(Row::Up) => (self.go_up(ctx), false),
            Some(Row::Entry(_)) => {
                let Some(e) = self.entry_at(r) else {
                    return (Vec::new(), false);
                };
                // A local link says itself whether it is a folder.
                if !(e.is_dir || (e.is_link && !self.is_local())) {
                    return (Vec::new(), true);
                }
                // Links: try to enter; if it is a file the cd fails and the status says so.
                let target = remote_join(self.panel.cwd(), &e.name);
                let mut fx = self.pause_follow_effects();
                fx.extend(self.navigate_to(ctx, target));
                (fx, false)
            }
            None => (Vec::new(), false),
        }
    }

    /// The panel's follow verdict for a reported folder, and the navigation it asks for.
    /// Called by the raw report with an explicit switch, and by `terminal_reported`,
    /// `activate_tab` and `set_follow` (the per-tab state decides `enabled`).
    pub fn follow_reported(
        &mut self,
        ctx: &FilesCtx<'_>,
        path: &[u8],
        enabled: bool,
    ) -> Vec<FilesEffect> {
        match self.panel.follow_directory(path, enabled) {
            Follow::Navigate(p) => self.navigate_to(ctx, p),
            _ => Vec::new(),
        }
    }

    /// The Files side panel switched to terminal tab `tab_id` (R21): the panel's folder is
    /// remembered for the tab being left, and the new tab's folder is navigated to.
    pub fn activate_tab(&mut self, ctx: &FilesCtx<'_>, tab_id: i32) -> Vec<FilesEffect> {
        self.active_tab = Some(tab_id);
        if self.is_container() {
            self.follow_book.activate(i64::from(tab_id), None);
            if let Some(path) = self
                .container_dirs
                .get(&tab_id)
                .filter(|p| p.as_slice() != self.panel.cwd())
                .cloned()
            {
                if self.panel.is_busy() {
                    self.panel.defer_follow(path);
                } else {
                    return self.navigate_to(ctx, path);
                }
            }
            return Vec::new();
        }
        let cwd = self.panel.cwd().to_vec();
        let leaving = (!cwd.is_empty()).then(|| String::from_utf8_lossy(&cwd).into_owned());
        let activated = self
            .follow_book
            .activate(i64::from(tab_id), leaving.as_deref());
        // Always a move: with following off or paused, `go_to` is the folder Files showed on
        // this tab (R21 b), which `follow_directory` would ignore if told following is off.
        let mut fx = vec![FilesEffect::FollowChanged];
        if let Some(go) = activated.go_to {
            fx.extend(self.follow_reported(ctx, go.as_bytes(), true));
        }
        fx
    }

    /// The active tab's terminal reported `path` (every prompt reports it, changed or not):
    /// remembered, a different folder ends a pause, and following navigates there.
    pub fn terminal_reported(&mut self, ctx: &FilesCtx<'_>, path: &str) -> Vec<FilesEffect> {
        if path.is_empty() || self.is_container() {
            return Vec::new();
        }
        let go = self.follow_book.terminal_reported(path);
        let mut fx = vec![FilesEffect::FollowChanged];
        if let Some(dir) = go {
            let on = self.follow_book.follow_on();
            fx.extend(self.follow_reported(ctx, dir.as_bytes(), on));
        }
        fx
    }

    /// The Follow button (or the local pane's copy of it) clicked: on goes to the terminal's
    /// folder at once, off stops following until clicked again.
    pub fn set_follow(&mut self, ctx: &FilesCtx<'_>, on: bool) -> Vec<FilesEffect> {
        if self.is_container() {
            return Vec::new();
        }
        let go = self.follow_book.set_follow(on);
        let mut fx = vec![FilesEffect::FollowChanged];
        if let Some(dir) = go {
            fx.extend(self.follow_reported(ctx, dir.as_bytes(), true));
        }
        fx
    }

    /// The user went to another folder in Files: following pauses inside Rust; the adapter
    /// still emits the `navigatedByUser` signal (the local pane case).
    pub fn user_navigated(&mut self) -> Vec<FilesEffect> {
        let mut fx = self.pause_follow_effects();
        fx.push(FilesEffect::NavigatedByUser);
        fx
    }

    /// Hidden files shown: the rows change, the folder does not.
    pub fn set_hidden(&mut self, on: bool) -> Vec<FilesEffect> {
        self.panel.show_hidden = on;
        self.repopulate_effects()
    }

    /// Header click: 0 name, 1 size, 2 modified, 3 permissions, 4 owner (clicking the
    /// current column flips the direction).
    pub fn sort_by(&mut self, column: i32) -> Vec<FilesEffect> {
        self.panel.sort_by(column_of(column));
        self.repopulate_effects()
    }

    /// mkdir: a name with a slash is refused silently.
    pub fn mkdir(&mut self, ctx: &FilesCtx<'_>, name: &str) -> Vec<FilesEffect> {
        let name = strip_space(name);
        if self.panel.cwd().is_empty() || name.is_empty() || name.contains('/') {
            return Vec::new();
        }
        if self.is_local() {
            return self.start_local(LocalWork::Mkdir {
                dir: self.panel.cwd().to_vec(),
                name: name.to_owned(),
            });
        }
        let path = remote_join(self.panel.cwd(), name.as_bytes());
        self.operation(ctx, "Could not create the folder", move |o| {
            o.mkdir_argv(&path)
        })
    }

    /// rename: the same name (raw or only in display form) is refused silently.
    pub fn rename(&mut self, ctx: &FilesCtx<'_>, row: i32, new_name: &str) -> Vec<FilesEffect> {
        let Some(e) = usize::try_from(row)
            .ok()
            .and_then(|r| self.entry_at(r))
            .cloned()
        else {
            return Vec::new();
        };
        let new = strip_space(new_name);
        if new.is_empty()
            || new.as_bytes() == e.name.as_slice()
            || new == display_name(&e.name)
            || new.contains('/')
        {
            return Vec::new();
        }
        let old_path = remote_join(self.panel.cwd(), &e.name);
        if self.is_local() {
            return self.start_local(LocalWork::Rename {
                path: old_path,
                name: new.to_owned(),
            });
        }
        let new_path = remote_join(self.panel.cwd(), new.as_bytes());
        self.operation(ctx, "Could not rename", move |o| {
            o.rename_argv(&old_path, &new_path)
        })
    }

    /// Copy or move full host paths `sources` into the folder `target` on this panel's
    /// host (Commander C4.1): one `cp` / `mv` command; the panel refreshes when it ends.
    pub fn host_transfer(
        &mut self,
        ctx: &FilesCtx<'_>,
        moving: bool,
        sources: Vec<Vec<u8>>,
        target: Vec<u8>,
    ) -> Vec<FilesEffect> {
        if sources.is_empty() {
            return Vec::new();
        }
        let prefix = if moving {
            "Could not move"
        } else {
            "Could not copy"
        };
        self.operation(ctx, prefix, move |o| {
            if moving {
                o.move_many_argv(&sources, &target)
            } else {
                o.copy_many_argv(&sources, &target)
            }
        })
    }

    /// Copy `source` to the full path `target` on this panel's host (Commander Shift+F5):
    /// one `cp -R -p` that refuses an existing target.
    pub fn host_copy_as(
        &mut self,
        ctx: &FilesCtx<'_>,
        source: Vec<u8>,
        target: Vec<u8>,
    ) -> Vec<FilesEffect> {
        if source.is_empty() || target.is_empty() {
            return Vec::new();
        }
        self.operation(ctx, "Could not copy", move |o| {
            o.copy_as_argv(&source, &target)
        })
    }

    /// Delete the entries behind `rows` (nothing selected: nothing runs).
    pub fn delete_rows(&mut self, ctx: &FilesCtx<'_>, rows: &[usize]) -> Vec<FilesEffect> {
        let paths: Vec<Vec<u8>> = self
            .entries_of(rows)
            .iter()
            .map(|e| remote_join(self.panel.cwd(), &e.name))
            .collect();
        if paths.is_empty() {
            return Vec::new();
        }
        if self.is_local() {
            return self.start_local(LocalWork::Delete(paths));
        }
        self.operation(ctx, "Could not delete", move |o| o.delete_many_argv(&paths))
    }

    /// chmod `rows` (`recursive`: through the folders too).
    pub fn chmod(
        &mut self,
        ctx: &FilesCtx<'_>,
        rows: &[usize],
        mode: i32,
        recursive: bool,
    ) -> Vec<FilesEffect> {
        let paths: Vec<Vec<u8>> = self
            .entries_of(rows)
            .iter()
            .map(|e| remote_join(self.panel.cwd(), &e.name))
            .collect();
        if paths.is_empty() {
            return Vec::new();
        }
        self.operation(ctx, "Could not change permissions", move |o| {
            o.chmod_argv(&paths, i64::from(mode), recursive)
        })
    }

    /// An upload ended and its ticket still matches: list again (at once, or when the
    /// command in flight is over).
    pub fn note_upload_done(&mut self, ctx: &FilesCtx<'_>, ticket: &Ticket) -> Vec<FilesEffect> {
        if !self.panel.accept(ticket) {
            return Vec::new();
        }
        if self.panel.is_busy() {
            self.refresh_after = true;
            Vec::new()
        } else {
            self.refresh(ctx)
        }
    }

    /// A command never started (the process environment could not be built): free the slot
    /// and show the text, before any busy property was set — exactly like today.
    pub fn abandon(&mut self, token: u64, text: &str) -> Vec<FilesEffect> {
        if let Some((_, ticket)) = self.pending.remove(&token) {
            self.panel.finish_command(&ticket);
        }
        vec![FilesEffect::Say(text.to_owned())]
    }

    /// A command finished (`rc`, stdout, stderr): the completion decisions of
    /// `command_done`. `active` is the panel's visibility, `terminal_user` / `as_user` the
    /// adapter's JSON properties (as-user stays adapter state).
    #[allow(clippy::too_many_arguments)]
    pub fn command_done(
        &mut self,
        ctx: &FilesCtx<'_>,
        store: &mut Value,
        token: u64,
        rc: i32,
        out: &[u8],
        err: &[u8],
        active: bool,
        terminal_user: &str,
        as_user: &str,
    ) -> Vec<FilesEffect> {
        let Some((purpose, ticket)) = self.pending.remove(&token) else {
            return Vec::new(); // late completion of an unknown token: ignored
        };
        let (mut fx, pending_follow) = match self.command_over(ctx, &ticket, active) {
            Ok(accepted) => accepted,
            Err(fx) => return fx,
        };
        // Said after the last listing: a follow lists once more.
        let held = (rc == 0
            && pending_follow
                .as_deref()
                .is_some_and(|p| p != self.panel.cwd()))
        .then(|| self.op_error.take())
        .flatten();
        match purpose {
            RunPurpose::List(path) => {
                fx.extend(self.listing_done(
                    ctx,
                    store,
                    &ticket,
                    &path,
                    rc,
                    out,
                    err,
                    terminal_user,
                    as_user,
                ));
            }
            RunPurpose::WinProbe {
                path,
                rc: first_rc,
                err: first_err,
            } => {
                if rc == 0 && parse_ls_output(out).is_ok() {
                    self.panel.mark_windows();
                    fx.extend(self.listing_done(
                        ctx,
                        store,
                        &ticket,
                        &path,
                        rc,
                        out,
                        err,
                        terminal_user,
                        as_user,
                    ));
                } else {
                    fx.push(FilesEffect::Say(format!(
                        "Listing failed: {}",
                        err_text(&first_err, first_rc)
                    )));
                }
            }
            RunPurpose::UploadCheck { dir, paths } => {
                fx.extend(self.upload_check_done(&dir, paths, rc, out, err));
            }
            RunPurpose::Op(prefix) => {
                if rc == 0 {
                    fx.extend(self.refresh(ctx));
                } else {
                    // A mv or rm may have got through some of the names: list again too.
                    let text = format!("{prefix}: {}", self.operation_error(err, rc));
                    fx.push(FilesEffect::Say(text.clone()));
                    fx.extend(self.refresh(ctx));
                    self.op_error = Some(text);
                }
            }
        }
        fx.extend(self.after_command(ctx, pending_follow));
        // The follow lists once more: its listing says the error again, at the end.
        if let Some(text) = held {
            if self.panel.is_busy() {
                self.op_error = Some(text);
            } else {
                fx.push(FilesEffect::Say(text));
            }
        }
        fx
    }

    /// A [`FilesEffect::RunLocal`] is done: the counterpart of [`Self::command_done`].
    pub fn local_done(
        &mut self,
        ctx: &FilesCtx<'_>,
        token: u64,
        done: LocalDone,
        active: bool,
    ) -> Vec<FilesEffect> {
        let Some((work, ticket)) = self.local_pending.remove(&token) else {
            return Vec::new();
        };
        let (mut fx, pending_follow) = match self.command_over(ctx, &ticket, active) {
            Ok(accepted) => accepted,
            Err(fx) => {
                self.local_error = None;
                return fx;
            }
        };
        match (done, work) {
            (LocalDone::Listed(listed), LocalWork::List(path)) => match listed {
                Ok(entries) => {
                    let same = self.panel.cwd() == path && self.panel.entries() == entries;
                    if self.panel.apply_listing(&ticket, path, entries) {
                        let mut shown = self.repopulate_effects();
                        if same {
                            // Only the watcher's touch: the list on screen is left in peace.
                            shown.retain(|e| *e != FilesEffect::Repopulate);
                        }
                        fx.extend(shown);
                    }
                    fx.extend(self.local_error.clone().map(FilesEffect::Say));
                }
                Err(text) => match self.panel.listing_failed(&ticket, &path) {
                    Some(home) => fx.extend(self.navigate_to(ctx, home)),
                    None => fx.push(FilesEffect::Say(text)),
                },
            },
            // Also after a failure: a delete may have got through half of the names.
            (LocalDone::Changed(result), _) => {
                let error = result.err();
                if let Some(text) = &error {
                    fx.push(FilesEffect::LocalOpFailed(text.clone()));
                }
                fx.extend(self.refresh(ctx));
                self.local_error = error;
            }
            (LocalDone::Listed(_), _) => {}
        }
        fx.extend(self.after_command(ctx, pending_follow));
        fx
    }

    /// Frees the panel after a command. `Err`: the panel has another target now, the result is
    /// dropped (and the new target listed if it waits). `Ok`: the folder a follow asked for
    /// meanwhile.
    #[allow(clippy::type_complexity)]
    fn command_over(
        &mut self,
        ctx: &FilesCtx<'_>,
        ticket: &Ticket,
        active: bool,
    ) -> Result<(Vec<FilesEffect>, Option<Vec<u8>>), Vec<FilesEffect>> {
        let mut fx = vec![FilesEffect::SetBusy(false)];
        match self.panel.finish_command(ticket) {
            Finish::Stale { relist } => {
                if relist && active {
                    fx.extend(self.refresh(ctx));
                }
                Err(fx)
            }
            Finish::Accepted { pending_follow } => Ok((fx, pending_follow)),
        }
    }

    /// What waited for the command: a follow, a refresh after an upload.
    fn after_command(
        &mut self,
        ctx: &FilesCtx<'_>,
        pending_follow: Option<Vec<u8>>,
    ) -> Vec<FilesEffect> {
        let mut fx = Vec::new();
        if let Some(p) = pending_follow {
            if self.panel.is_busy() {
                self.panel.defer_follow(p);
            } else if let Some(path) = self.panel.follow_after(p) {
                fx.extend(self.navigate_to(ctx, path));
            }
        }
        if self.refresh_after && !self.panel.is_busy() {
            self.refresh_after = false;
            fx.extend(if self.is_local() {
                self.folder_changed()
            } else {
                self.refresh(ctx)
            });
        }
        fx
    }

    /// Whether the panel's host takes names differing only by case for one file.
    fn ignores_case(&self) -> bool {
        self.panel.conn().is_some_and(is_windows)
    }

    // ---- internals ------------------------------------------------------------------------

    /// The rows are rebuilt and the path bar / status line follow — the effects of today's
    /// `repopulate()` (the adapter's `Repopulate` handler only resets the model).
    fn repopulate_effects(&mut self) -> Vec<FilesEffect> {
        let had_sizes = self.reset_dir_sizes();
        self.rows = self.panel.rows();
        if self.no_up_row {
            self.rows.retain(|r| *r != Row::Up);
        }
        let cwd = self.panel.cwd().to_vec();
        let names = self.rows.iter().map(|r| match r {
            Row::Up => Vec::new(),
            Row::Entry(i) => self.panel.entries()[*i].name.clone(),
        });
        let named = (cwd.clone(), names.collect());
        self.named_before = std::mem::replace(&mut self.named, named);
        let mut fx = vec![
            FilesEffect::Repopulate,
            FilesEffect::SetCwd(self.shown(&cwd)),
        ];
        if !cwd.is_empty() {
            let shown = self
                .rows
                .iter()
                .filter(|r| matches!(r, Row::Entry(_)))
                .count();
            fx.push(FilesEffect::Say(listing_status(
                &self.label,
                &self.shown(&cwd),
                shown,
                self.panel.entries(),
            )));
        }
        if had_sizes {
            fx.push(FilesEffect::DirSizeChanged);
        }
        fx
    }

    /// `user_navigated` without the signal: the pause plus the follow properties.
    fn pause_follow_effects(&mut self) -> Vec<FilesEffect> {
        self.follow_book.user_navigated();
        vec![FilesEffect::FollowChanged]
    }

    /// List `path` (the raw report and every navigation land here).
    pub fn navigate_to(&mut self, ctx: &FilesCtx<'_>, path: Vec<u8>) -> Vec<FilesEffect> {
        if self.is_local() {
            if self.panel.is_busy() {
                return Vec::new();
            }
            let path = local_path(ctx, &path);
            self.local_error = None;
            let had_sizes = self.reset_dir_sizes();
            self.panel.listing_started();
            let mut fx = vec![FilesEffect::Say(format!("Listing {}…", self.shown(&path)))];
            if had_sizes {
                fx.push(FilesEffect::DirSizeChanged);
            }
            fx.extend(self.start_local(LocalWork::List(path)));
            return fx;
        }
        if self.panel.conn().is_none() || self.panel.is_busy() {
            return Vec::new();
        }
        let had_sizes = self.reset_dir_sizes();
        let Some(conn) = self.panel.conn().cloned() else {
            return Vec::new();
        };
        let argv = match ctx.build(&conn, |o| o.list_dir_argv(&path)) {
            Ok(a) => a,
            Err(e) => {
                let text = if e.is_empty() {
                    "Could not build the ssh command.".to_owned()
                } else {
                    e
                };
                let mut fx = vec![FilesEffect::Say(text)];
                fx.extend(had_sizes.then_some(FilesEffect::DirSizeChanged));
                return fx;
            }
        };
        self.panel.listing_started();
        let shown = if path == b"." {
            "home".to_owned()
        } else {
            display_name(&path)
        };
        let mut fx = vec![FilesEffect::Say(format!("Listing {shown}…"))];
        if had_sizes {
            fx.push(FilesEffect::DirSizeChanged);
        }
        fx.extend(self.start_command(argv, RunPurpose::List(path)));
        fx
    }

    /// Starts `work` on this computer: the busy slot, the token and the `RunLocal` effect.
    fn start_local(&mut self, work: LocalWork) -> Vec<FilesEffect> {
        let Some(ticket) = self.panel.begin_command() else {
            return Vec::new();
        };
        let token = self.take_token();
        self.local_pending.insert(token, (work.clone(), ticket));
        vec![
            FilesEffect::SetBusy(true),
            FilesEffect::RunLocal { token, work },
        ]
    }

    /// Starts `argv`: the busy slot, the token, the pending entry and the `Run` effect.
    fn start_command(&mut self, argv: Argv, purpose: RunPurpose) -> Vec<FilesEffect> {
        let Some(ticket) = self.panel.begin_command() else {
            return Vec::new();
        };
        self.next_token += 1;
        let token = self.next_token;
        self.pending.insert(token, (purpose.clone(), ticket));
        vec![FilesEffect::Run {
            token,
            argv,
            purpose,
        }]
    }

    /// Runs a file operation. `Err` from the builder is shown as `"<prefix>: <text>"`.
    fn operation(
        &mut self,
        ctx: &FilesCtx<'_>,
        prefix: &'static str,
        build_argv: impl FnOnce(&RemoteOps<'_>) -> Result<Argv, String>,
    ) -> Vec<FilesEffect> {
        let Some(conn) = self.panel.conn().cloned() else {
            return Vec::new();
        };
        if self.panel.is_busy() {
            return vec![FilesEffect::Say("Busy — try again in a moment.".to_owned())];
        }
        match ctx.build(&conn, build_argv) {
            Ok(argv) => self.start_command(argv, RunPurpose::Op(prefix)),
            Err(e) => {
                let text = if e.is_empty() {
                    "Could not build the ssh command.".to_owned()
                } else {
                    e
                };
                vec![FilesEffect::Say(format!("{prefix}: {text}"))] // not silent
            }
        }
    }

    /// The completion of a listing ([`RunPurpose::List`]).
    #[allow(clippy::too_many_arguments)]
    fn listing_done(
        &mut self,
        ctx: &FilesCtx<'_>,
        store: &mut Value,
        ticket: &Ticket,
        path: &[u8],
        rc: i32,
        out: &[u8],
        err: &[u8],
        terminal_user: &str,
        as_user: &str,
    ) -> Vec<FilesEffect> {
        // Said after this listing only, and dropped when the listing fails itself.
        let op_error = self.op_error.take();
        if rc != 0 {
            if let Some(home) = self.panel.listing_failed(ticket, path) {
                // the remembered folder is gone — start at home
                return self.navigate_to(ctx, home);
            }
            if is_auth_failure(rc, err) {
                // Typed in the terminal, not saved: Files cannot log in by itself (yet).
                return vec![
                    FilesEffect::SetAuthRequired(true),
                    FilesEffect::Say(AUTH_REQUIRED_TEXT.to_owned()),
                ];
            }
            if !self.is_container() && !self.panel.is_windows() && self.panel.cwd().is_empty() {
                // Nothing listed yet: `sh` may be missing because the host is Windows (cmd
                // or PowerShell as the SSH shell); try its listing before giving up.
                return self.probe_windows(ctx, path.to_vec(), rc, err.to_vec());
            }
            let mut text = format!("Listing failed: {}", self.operation_error(err, rc));
            // After `sudo su func` the terminal can go where the login user cannot.
            if let Ok(u) = serde_json::from_str::<J>(terminal_user) {
                let login = u["login"].as_str().unwrap_or("the login user");
                text.push_str(&format!(
                    " — Files works as {login}, not as {}.",
                    u["user"].as_str().unwrap_or("the terminal's user")
                ));
                let note = format!(
                    "Files (as {login}) cannot open {} — it stays in {}.",
                    display_name(path),
                    display_name(self.panel.cwd())
                );
                return vec![FilesEffect::SetListingError(note), FilesEffect::Say(text)];
            }
            return vec![FilesEffect::Say(text)];
        }
        let mut fx = vec![
            FilesEffect::SetAuthRequired(false),
            FilesEffect::SetListingError(String::new()),
        ];
        match parse_ls_output(out) {
            Err(text) => fx.push(FilesEffect::Say(text)),
            Ok((cwd, entries)) => {
                if self.panel.apply_listing(ticket, cwd.clone(), entries) {
                    fx.extend(self.repopulate_effects());
                    // The other user's folders mean nothing to the login user's next visit.
                    let as_other = as_user.contains("\"state\":\"ready\"");
                    if let Some(key) = self
                        .panel
                        .host_key()
                        .map(str::to_owned)
                        .filter(|_| !as_other)
                    {
                        panel::remember_last(store, &key, &cwd);
                    }
                }
            }
        }
        fx.extend(op_error.map(FilesEffect::Say));
        fx
    }

    /// The first listing failed on a host that is not marked Windows (yet): the same
    /// listing through the Windows commands.
    fn probe_windows(
        &mut self,
        ctx: &FilesCtx<'_>,
        path: Vec<u8>,
        rc: i32,
        err: Vec<u8>,
    ) -> Vec<FilesEffect> {
        let Some(conn) = self.panel.conn().map(marked_windows) else {
            return Vec::new();
        };
        match ctx.build(&conn, |o| o.list_dir_argv(&path)) {
            Ok(argv) => self.start_command(argv, RunPurpose::WinProbe { path, rc, err }),
            Err(_) => vec![FilesEffect::Say(format!(
                "Listing failed: {}",
                err_text(&err, rc)
            ))],
        }
    }
}

/// `path` as a full panel path on this computer.
fn local_path(ctx: &FilesCtx<'_>, path: &[u8]) -> Vec<u8> {
    let home = ctx.env.home.as_deref().unwrap_or("/");
    local_list::full_path(path, Path::new(home))
}

/// The QML header index as the sort column.
fn column_of(i: i32) -> SortColumn {
    match i {
        1 => SortColumn::Size,
        2 => SortColumn::Modified,
        3 => SortColumn::Mode,
        4 => SortColumn::Owner,
        _ => SortColumn::Name,
    }
}

#[cfg(test)]
mod tests;
