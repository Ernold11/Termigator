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

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value as J;

use crate::config::doc::Value;
use crate::config::model::{strip_space, truthy, value_str};
use crate::proto::ssh::Env;
use crate::remote::follow::FollowBook;
use crate::remote::listing::{
    Argv, RemoteEntry, RemoteOps, display_name, host_key, human_size, is_auth_failure,
    marked_windows, parse_ls_output, remote_join, remote_parent, with_typed_password,
};
use crate::remote::panel::{
    self, DragPayload, EditSession, EditUpload, Fingerprint, Finish, Follow, HostBinding,
    PanelState, Row, SortColumn, Ticket,
};
use crate::remote::terminal_user::{TerminalUser, parse_probe};
use crate::vault::Secret;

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

/// The status line under a listing.
pub fn listing_status(label: &str, cwd: &[u8], shown: usize, entries: &[RemoteEntry]) -> String {
    let n_dirs = entries.iter().filter(|e| e.is_dir).count();
    format!(
        "{label} · {} — {shown} shown ({} total, {n_dirs} dir(s))",
        display_name(cwd),
        entries.len()
    )
}

/// The yes / no / cancel question about names that already exist.
pub fn clash_question(names: &[String], place: &str) -> String {
    let mut shown: Vec<String> = names.iter().take(10).map(|n| format!("  • {n}")).collect();
    if names.len() > 10 {
        shown.push("  …".to_owned());
    }
    format!(
        "{} item(s) already exist in {place}:\n{}\n\nOverwrite them, or skip them?",
        names.len(),
        shown.join("\n")
    )
}

/// The bare name of a local path (`""` when it has none).
pub fn base_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The base names of `paths` that `entries` (a remote folder) already has.
pub fn upload_clash_names(paths: &[String], entries: &[RemoteEntry]) -> Vec<String> {
    paths
        .iter()
        .map(|p| base_name(Path::new(p)))
        .filter(|b| entries.iter().any(|e| display_name(&e.name) == *b))
        .collect()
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

/// What a spawned command is for; the service keeps it under the token and decides on the
/// completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunPurpose {
    /// A listing of this path.
    List(Vec<u8>),
    /// mkdir / rename / delete / chmod: refresh on success, else `"<prefix>: <stderr>"`.
    Op(&'static str),
    /// The first listing of `path` failed (`rc`, `err`): the same listing for a Windows host.
    WinProbe {
        path: Vec<u8>,
        rc: i32,
        err: Vec<u8>,
    },
    /// The listing of `dir` before `paths` are uploaded into it.
    UploadCheck { dir: Vec<u8>, paths: Vec<String> },
}

/// What a side command ([`FilesEffect::SideRun`]) is for: mostly a remote `stat` of an
/// edited file.
#[derive(Debug, Clone, PartialEq)]
pub enum SideStat {
    /// The server copy as the working copy starts from (after the download or a save).
    Base(PathBuf),
    /// A save about to go back: upload it only if the server copy is still the base.
    Check(EditUpload),
    /// Who runs the terminal below `root` on `host` (the terminal-user probe).
    UserProbe { root: u32, host: String },
}

/// One scp job for the adapter's transfer queue (`transfers_qobj::queue_scp`); the
/// `purpose` also keys the job's bookkeeping (`edit:N`, `upload:N`, `save:<path>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferJob {
    pub upload: bool,
    pub local: PathBuf,
    pub remote: Vec<u8>,
    pub label: Vec<u8>,
    pub recursive: bool,
    pub purpose: String,
}

/// What the adapter has to do, in order.
#[derive(Debug, Clone, PartialEq)]
pub enum FilesEffect {
    /// The status line.
    Say(String),
    SetBusy(bool),
    SetAuthRequired(bool),
    SetListingError(String),
    /// The path bar (`""` = cleared).
    SetCwd(String),
    SetHasTarget(bool),
    SetLabel(String),
    /// The rows changed: a model reset; the adapter re-reads [`FilesService::rows`].
    Repopulate,
    /// Start a command for `token`: the adapter does the gate, the supervisor and the spawn
    /// exactly as before and reports back with [`FilesService::command_done`] (or
    /// `abandon` when the process environment could not be built, before anything ran).
    Run {
        token: u64,
        argv: Argv,
        purpose: RunPurpose,
    },
    /// Run a side command for `token` on `conn` (a remote `stat` of an edited file or the
    /// terminal-user probe): the adapter spawns it as the old `side_command` did — through
    /// the panel's as-user shell when it is on (never for a user probe), else the gate,
    /// the supervisor and a runner process — and reports back with
    /// [`FilesService::side_stat_done`].
    SideRun {
        token: u64,
        conn: Value,
        argv: Argv,
        what: SideStat,
    },
    /// Queue one scp job (`conn`: an explicit host for an Edit transfer, else the panel's
    /// host): the adapter calls `transfers_qobj::queue_scp` exactly as before and reports
    /// a failure back with [`FilesService::enqueue_failed`].
    Enqueue {
        conn: Option<Value>,
        job: TransferJob,
    },
    /// The panel is editing a working copy (the QML save-poll timer runs while it is).
    SetEditing(bool),
    /// Open the working copy at `path` in the editor (or the desktop's default
    /// application); `ready` is the status once it opened.
    OpenEditor {
        path: PathBuf,
        ready: String,
    },
    /// The question about remote names that exist in the target folder (the adapter emits
    /// its `uploadClashesFound` signal).
    AskClash {
        question: String,
    },
    /// The server copy of an edited file changed since it was opened (the adapter emits
    /// its `editConflict` signal; `edit_overwrite(local)` answers it).
    EditConflict {
        question: String,
        local: String,
    },
    /// The terminal-user probe answered `json` (the adapter sets `terminalUser` and emits
    /// its `terminalUserProbed` signal).
    UserProbed {
        json: String,
    },
    /// The user went to another folder: the local pane's `navigatedByUser` signal.
    NavigatedByUser,
    /// The follow state changed: the adapter re-reads follow_on / follow_paused /
    /// terminal_dir.
    FollowChanged,
    /// The target changed: the adapter retargets its Files-as-another-user state.
    AsUserRetarget,
}

/// What the adapter's `data()` maps onto the model roles: the content, not the Qt mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowContent {
    /// The ".." row.
    Up,
    Entry {
        name: String,
        is_dir: bool,
        is_link: bool,
        icon: &'static str,
        size_text: String,
        mtime: String,
        mode: String,
        owner: String,
        tooltip: String,
    },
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
    /// Passwords typed into Files this session, by `user@host:port` (memory only).
    typed_passwords: HashMap<String, Secret>,
    /// A panel command in flight: what it is for and the ticket it was started with
    /// (its cancel handle and supervisor attempt live in the adapter, same token).
    pending: HashMap<u64, (RunPurpose, Ticket)>,
    /// Side runs in flight (a remote `stat` or the terminal-user probe), keyed by the
    /// token their [`FilesEffect::SideRun`] carries.
    side_pending: HashMap<u64, SideStat>,
    /// The server copy (its `stat` output) each working copy started from.
    edit_base: HashMap<PathBuf, String>,
    /// A save held back because the server copy changed; `edit_overwrite` answers it.
    edit_conflicts: HashMap<PathBuf, EditUpload>,
    /// Where each queued save goes: the server copy is stat'ed again after it.
    save_targets: HashMap<PathBuf, (Value, Vec<u8>)>,
    /// `purpose` of an Edit download → (host, remote path).
    edit_pending: HashMap<String, (Value, Vec<u8>)>,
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
    upload_check: Option<(Vec<u8>, Vec<String>, Vec<String>)>,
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
            pending: HashMap::new(),
            side_pending: HashMap::new(),
            edit_base: HashMap::new(),
            edit_conflicts: HashMap::new(),
            save_targets: HashMap::new(),
            edit_pending: HashMap::new(),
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

    pub fn host_label(&self) -> &str {
        &self.label
    }

    pub fn is_busy(&self) -> bool {
        self.panel.is_busy()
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
                    display_name(&remote_join(self.panel.cwd(), &e.name))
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
                        String::new()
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

    /// `{kind: up|entry|none, name, path, isDir, isLink}` of a row.
    pub fn row_info(&self, row: i32) -> String {
        let idx = usize::try_from(row).ok();
        let none = serde_json::json!({"kind": "none"});
        let v = match idx.and_then(|r| self.rows.get(r).copied()) {
            Some(Row::Up) => serde_json::json!({"kind": "up"}),
            Some(Row::Entry(_)) => match idx.and_then(|r| self.entry_at(r)) {
                Some(e) => serde_json::json!({
                    "kind": "entry",
                    "name": display_name(&e.name),
                    "path": display_name(&remote_join(self.panel.cwd(), &e.name)),
                    "isDir": e.is_dir,
                    "isLink": e.is_link,
                }),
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
        // The folder Files shows belongs to the tab being left (R21): remember it before the
        // target is cleared or switched (activate_tab would only see the fresh state).
        let shown = self.panel.cwd().to_vec();
        if !shown.is_empty() {
            let shown = String::from_utf8_lossy(&shown).into_owned();
            self.follow_book.leaving(&shown);
        }
        let Some(conn) = conn else {
            self.panel.set_target(None, b"");
            fx.push(FilesEffect::AsUserRetarget);
            self.refresh_after = false;
            fx.push(FilesEffect::SetHasTarget(false));
            fx.push(FilesEffect::SetLabel(String::new()));
            fx.extend(self.repopulate_effects());
            fx.push(FilesEffect::SetCwd(String::new()));
            fx.push(FilesEffect::Say(NO_TARGET_TEXT.to_owned()));
            return fx;
        };
        let key = host_key(conn);
        // A password typed for this host earlier in the session (the entry has none saved).
        let conn = match self.typed_passwords.get(&key) {
            Some(pw) if conn.get("password").is_none_or(|v| !truthy(v)) => {
                with_typed_password(conn, &String::from_utf8_lossy(pw.expose()))
            }
            _ => conn.clone(),
        };
        let last = panel::last_folder(store, &key);
        let reset = self.panel.set_target(Some(&conn), &last);
        self.label = label.to_owned();
        fx.push(FilesEffect::SetHasTarget(true));
        fx.push(FilesEffect::SetLabel(label.to_owned()));
        if reset {
            fx.push(FilesEffect::AsUserRetarget);
        }
        if !reset {
            return fx; // same host — keep the directory the user navigated to
        }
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
        if on && self.panel.is_stale() && self.panel.host_key().is_some() && !self.panel.is_busy() {
            return self.refresh(ctx);
        }
        Vec::new()
    }

    /// The path `refresh` lists: the current folder, else the remembered one, else home.
    pub fn refresh(&mut self, ctx: &FilesCtx<'_>) -> Vec<FilesEffect> {
        let path = self.panel.refresh_path();
        self.navigate_to(ctx, path)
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
        let last = panel::last_folder(store, &key);
        self.typed_passwords
            .insert(key, Secret::new(password.as_bytes().to_vec()));
        self.panel.set_target(Some(&typed), &last);
        let mut fx = vec![FilesEffect::SetAuthRequired(false)];
        fx.extend(self.refresh(ctx));
        fx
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
                if !(e.is_dir || e.is_link) {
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
        if path.is_empty() {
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
        let new_path = remote_join(self.panel.cwd(), new.as_bytes());
        self.operation(ctx, "Could not rename", move |o| {
            o.rename_argv(&old_path, &new_path)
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
        let mut fx = vec![FilesEffect::SetBusy(false)];
        let pending_follow = match self.panel.finish_command(&ticket) {
            Finish::Stale { relist } => {
                // Host A's result, panel on host B now: drop it, list B if it waits.
                if relist && active {
                    fx.extend(self.refresh(ctx));
                }
                return fx;
            }
            Finish::Accepted { pending_follow } => pending_follow,
        };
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
                    fx.push(FilesEffect::Say(format!("{prefix}: {}", err_text(err, rc))));
                }
            }
        }
        if let Some(p) = pending_follow
            && let Some(path) = self.panel.follow_after(p)
        {
            fx.extend(self.navigate_to(ctx, path));
        }
        if self.refresh_after && !self.panel.is_busy() {
            self.refresh_after = false;
            fx.extend(self.refresh(ctx));
        }
        fx
    }

    // ---- transfers ------------------------------------------------------------------------

    /// Single file → `local` (scp; a link may point at a folder, so it goes with `-r`).
    pub fn download_entry(&mut self, row: i32, local: &str) -> Vec<FilesEffect> {
        let Some(e) = usize::try_from(row)
            .ok()
            .and_then(|r| self.entry_at(r))
            .cloned()
        else {
            return Vec::new();
        };
        if self.panel.conn().is_none() || local.is_empty() {
            return Vec::new();
        }
        let remote = remote_join(self.panel.cwd(), &e.name);
        vec![FilesEffect::Enqueue {
            conn: None,
            job: TransferJob {
                upload: false,
                local: PathBuf::from(local),
                remote,
                label: display_name(&e.name).into_bytes(),
                recursive: e.is_link,
                purpose: String::new(),
            },
        }]
    }

    /// The question about local names that exist in `target`, "" when none. `present` is
    /// the file-system check the adapter performs (the local pane's folder, not ours).
    pub fn download_clashes(
        &self,
        rows: &[usize],
        target: &str,
        present: impl Fn(&Path) -> bool,
    ) -> String {
        let names: Vec<String> = self
            .entries_of(rows)
            .iter()
            .map(|e| display_name(&e.name))
            .filter(|n| present(Path::new(target).join(n).as_path()))
            .collect();
        if names.is_empty() {
            String::new()
        } else {
            clash_question(&names, target)
        }
    }

    /// Rows → folder `target`; `skip_clashes` leaves out what exists there (`present` is
    /// the adapter's file-system check).
    pub fn download_into(
        &mut self,
        rows: &[usize],
        target: &str,
        skip_clashes: bool,
        present: impl Fn(&Path) -> bool,
    ) -> Vec<FilesEffect> {
        if self.panel.conn().is_none() {
            return Vec::new();
        }
        let target_dir = PathBuf::from(target);
        let mut fx = Vec::new();
        for e in self.entries_of(rows) {
            let name = display_name(&e.name);
            if skip_clashes && present(target_dir.join(&name).as_path()) {
                continue;
            }
            let remote = remote_join(self.panel.cwd(), &e.name);
            let label = format!("{name}{}", if e.is_dir { "/" } else { "" });
            fx.push(FilesEffect::Enqueue {
                conn: None,
                job: TransferJob {
                    upload: false,
                    local: target_dir.clone(),
                    remote,
                    label: label.into_bytes(),
                    recursive: e.is_dir || e.is_link,
                    purpose: String::new(),
                },
            });
        }
        fx
    }

    /// The question about remote names that exist in the target folder, "" when none.
    pub fn upload_clashes(&self, paths: &[String], target_row: i32) -> String {
        let target = self.upload_dir(target_row);
        if target != self.panel.cwd() {
            return String::new(); // only the listed folder is known (no extra round-trip)
        }
        let names: Vec<String> = paths
            .iter()
            .map(|p| base_name(Path::new(p)))
            .filter(|b| {
                self.panel
                    .entries()
                    .iter()
                    .any(|e| display_name(&e.name) == *b)
            })
            .collect();
        if names.is_empty() {
            String::new()
        } else {
            clash_question(&names, &display_name(&target))
        }
    }

    /// Local paths → the folder of `target_row` (-1: the current one). Another folder is
    /// not listed here: it is looked at first, then the user is asked about clashes.
    /// `is_dir` is the adapter's file-system check for a local path's label.
    pub fn upload_paths(
        &mut self,
        ctx: &FilesCtx<'_>,
        paths: Vec<String>,
        target_row: i32,
        skip_clashes: bool,
        is_dir: impl Fn(&Path) -> bool,
    ) -> Vec<FilesEffect> {
        if self.panel.conn().is_none() || self.panel.cwd().is_empty() {
            return Vec::new();
        }
        let target = self.upload_dir(target_row);
        if target != self.panel.cwd() {
            return self.check_upload(ctx, target, paths);
        }
        let skip: Vec<String> = if skip_clashes {
            paths
                .iter()
                .map(|p| base_name(Path::new(p)))
                .filter(|b| {
                    self.panel
                        .entries()
                        .iter()
                        .any(|e| display_name(&e.name) == *b)
                })
                .collect()
        } else {
            Vec::new()
        };
        self.enqueue_uploads(&target, &paths, &skip, is_dir)
    }

    /// After an `AskClash` question: start the checked upload, skipping the clashes or not.
    pub fn upload_checked(
        &mut self,
        skip_clashes: bool,
        is_dir: impl Fn(&Path) -> bool,
    ) -> Vec<FilesEffect> {
        let Some((dir, paths, clashes)) = self.upload_check.take() else {
            return Vec::new();
        };
        let skip = if skip_clashes { clashes } else { Vec::new() };
        self.enqueue_uploads(&dir, &paths, &skip, is_dir)
    }

    /// Lists `dir` (not the folder shown) before uploading `paths` into it.
    pub fn check_upload(
        &mut self,
        ctx: &FilesCtx<'_>,
        dir: Vec<u8>,
        paths: Vec<String>,
    ) -> Vec<FilesEffect> {
        let Some(conn) = self.panel.conn().cloned() else {
            return Vec::new();
        };
        if self.panel.is_busy() {
            return vec![FilesEffect::Say(
                "Busy — drop the files again in a moment.".to_owned(),
            )];
        }
        match ctx.build(&conn, |o| o.list_dir_argv(&dir)) {
            Ok(argv) => self.start_command(argv, RunPurpose::UploadCheck { dir, paths }),
            Err(e) => vec![FilesEffect::Say(format!("Upload: {e}"))],
        }
    }

    /// The completion of an upload-check listing: no clash uploads at once, else the user
    /// is asked ([`FilesEffect::AskClash`]). A failed listing uploads nothing (an unknown
    /// folder could hold anything).
    fn upload_check_done(
        &mut self,
        dir: &[u8],
        paths: Vec<String>,
        rc: i32,
        out: &[u8],
        err: &[u8],
    ) -> Vec<FilesEffect> {
        let listed = if rc == 0 {
            parse_ls_output(out)
        } else {
            Err(err_text(err, rc))
        };
        let entries = match listed {
            Ok((_, entries)) => entries,
            Err(text) => {
                return vec![FilesEffect::Say(format!(
                    "Upload stopped: cannot list {}: {text}",
                    display_name(dir)
                ))];
            }
        };
        let clashes = upload_clash_names(&paths, &entries);
        if clashes.is_empty() {
            return self.enqueue_uploads(dir, &paths, &[], |_| false);
        }
        let question = clash_question(&clashes, &display_name(dir));
        self.upload_check = Some((dir.to_vec(), paths, clashes));
        vec![FilesEffect::AskClash { question }]
    }

    /// Queues `paths` for upload into `dir`, leaving out the base names in `skip`
    /// (`is_dir` is the adapter's file-system check for a local path's label).
    pub fn enqueue_uploads(
        &mut self,
        dir: &[u8],
        paths: &[String],
        skip: &[String],
        is_dir: impl Fn(&Path) -> bool,
    ) -> Vec<FilesEffect> {
        let mut fx = Vec::new();
        for p in paths {
            let base = base_name(Path::new(p));
            if skip.contains(&base) {
                continue;
            }
            let mut remote = dir.to_vec();
            while remote.len() > 1 && remote.ends_with(b"/") {
                remote.pop();
            }
            if !remote.ends_with(b"/") {
                remote.push(b'/');
            }
            self.next_tag += 1;
            let tag = self.next_tag;
            let dir_flag = is_dir(Path::new(p));
            fx.push(FilesEffect::Enqueue {
                conn: None,
                job: TransferJob {
                    upload: true,
                    local: PathBuf::from(p),
                    remote,
                    label: format!("{base}{}", if dir_flag { "/" } else { "" }).into_bytes(),
                    recursive: false,
                    purpose: format!("upload:{tag}"),
                },
            });
            let ticket = self.ticket();
            self.upload_tickets.insert(tag, ticket);
        }
        fx
    }

    /// The folder an upload goes to: the folder of `row` if that is one, else the current one.
    fn upload_dir(&self, row: i32) -> Vec<u8> {
        usize::try_from(row)
            .ok()
            .and_then(|r| self.entry_at(r))
            .filter(|e| e.is_dir)
            .map_or_else(
                || self.panel.cwd().to_vec(),
                |e| remote_join(self.panel.cwd(), &e.name),
            )
    }

    /// A transfer job of this panel's queue ended (`TransfersCore.jobFinished`): an Edit
    /// download opens its working copy, a save is stat'ed against the server copy (or
    /// retried), an upload refreshes the shown folder, failures and downloads are said.
    /// `fingerprint` / `metadata` are the adapter's file-system reads for the opened copy.
    #[allow(clippy::too_many_arguments)]
    pub fn transfer_finished(
        &mut self,
        ctx: &FilesCtx<'_>,
        job: &J,
        now: u64,
        fingerprint: impl Fn(&Path) -> Option<Fingerprint>,
        metadata: impl Fn(&Path) -> Option<(SystemTime, u64)>,
    ) -> Vec<FilesEffect> {
        let text = |k: &str| {
            job.get(k)
                .and_then(J::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let upload = job.get("upload").and_then(J::as_bool).unwrap_or(false);
        let (state, label, purpose) = (text("state"), text("plainLabel"), text("purpose"));
        let mut fx = Vec::new();
        if let Some((conn, remote)) = self.edit_pending.remove(&purpose)
            && state == "done"
        {
            fx.extend(self.open_for_edit(
                ctx,
                PathBuf::from(text("local")),
                conn,
                remote,
                &fingerprint,
                &metadata,
            ));
        }
        let ticket = purpose
            .strip_prefix("upload:")
            .and_then(|t| t.parse::<u64>().ok())
            .and_then(|t| self.upload_tickets.remove(&t));
        if state == "failed"
            && let Some(local) = purpose.strip_prefix("save:")
        {
            self.edit_upload_failed(Path::new(local), now);
        }
        // Our own save is the server copy's new base.
        if state == "done"
            && let Some(local) = purpose.strip_prefix("save:").map(PathBuf::from)
            && let Some((conn, remote)) = self.save_targets.remove(&local)
        {
            fx.extend(self.side_stat(ctx, &conn, &remote, SideStat::Base(local)));
        }
        if state == "failed" {
            let what = if upload { "Upload" } else { "Download" };
            fx.push(FilesEffect::Say(format!(
                "{what} of {label} failed: {}",
                text("error")
            )));
        } else if state == "done" && !upload {
            fx.push(FilesEffect::Say(format!(
                "Downloaded {label} → {}",
                text("local")
            )));
        }
        // Refresh after an upload only if the panel still shows that host + directory.
        if upload
            && state == "done"
            && let Some(t) = ticket
        {
            fx.extend(self.note_upload_done(ctx, &t));
        }
        fx
    }

    /// A queued job never made it into the transfer queue: its bookkeeping goes, and a
    /// failed save is retried by the next poll.
    pub fn enqueue_failed(&mut self, purpose: &str, now: u64) -> Vec<FilesEffect> {
        if let Some(edit) = purpose.strip_prefix("edit:") {
            self.edit_pending.remove(edit);
        } else if let Some(local) = purpose.strip_prefix("save:").map(PathBuf::from) {
            self.save_targets.remove(&local);
            self.edit_upload_failed(&local, now);
        }
        Vec::new()
    }

    // ---- edits ----------------------------------------------------------------------------

    /// The local paths of the open working copies (the adapter observes them for
    /// [`Self::poll_edits`]).
    pub fn edit_paths(&self) -> Vec<PathBuf> {
        self.edits.keys().cloned().collect()
    }

    /// Edit (auto-upload on save): the working copy of `row` is downloaded into `local` —
    /// the adapter prepared it (the private cache directory is its I/O) — and opened.
    pub fn edit_entry(&mut self, row: i32, local: PathBuf) -> Vec<FilesEffect> {
        let Some(e) = usize::try_from(row)
            .ok()
            .and_then(|r| self.entry_at(r))
            .cloned()
        else {
            return Vec::new();
        };
        let Some(conn) = self.panel.conn().cloned() else {
            return Vec::new();
        };
        if e.is_dir {
            return Vec::new();
        }
        let remote = remote_join(self.panel.cwd(), &e.name);
        // Re-download; don't upload the download.
        self.edits.remove(&local);
        self.next_edit += 1;
        let purpose = format!("edit:{}", self.next_edit);
        self.edit_pending
            .insert(purpose.clone(), (conn.clone(), remote.clone()));
        let label = format!("✎ {}", display_name(&e.name));
        vec![FilesEffect::Enqueue {
            conn: Some(conn),
            job: TransferJob {
                upload: false,
                local,
                remote,
                label: label.into_bytes(),
                recursive: false,
                purpose,
            },
        }]
    }

    /// After an edit conflict question: upload the save anyway.
    pub fn edit_overwrite(&mut self, local: PathBuf) -> Vec<FilesEffect> {
        match self.edit_conflicts.remove(&local) {
            Some(up) => self.enqueue_save(up),
            None => Vec::new(),
        }
    }

    /// A save of a working copy was not uploaded: let the next poll send it again.
    fn edit_upload_failed(&mut self, local: &Path, now: u64) {
        if let Some(s) = self.edits.get_mut(local) {
            s.upload_failed(now);
        }
    }

    /// Looks for saves of the working copies: `observed` is the (mtime, size) the adapter
    /// read for every open copy (in [`Self::edit_paths`] order); a change restarts the
    /// debounce, a due one is fingerprinted (the injected read) and its save is stat'ed
    /// against the server copy.
    pub fn poll_edits(
        &mut self,
        ctx: &FilesCtx<'_>,
        now: u64,
        observed: &[(PathBuf, Option<(SystemTime, u64)>)],
        fingerprint: impl Fn(&Path) -> Option<Fingerprint>,
    ) -> Vec<FilesEffect> {
        let mut uploads = Vec::new();
        for (path, meta) in observed {
            let seen = self.edit_seen.get(path).copied();
            if *meta != seen
                && let Some(m) = *meta
            {
                self.edit_seen.insert(path.clone(), m);
                // The first look only records the state the download left.
                if seen.is_some()
                    && let Some(s) = self.edits.get_mut(path)
                {
                    s.changed(now);
                }
            }
            if let Some(s) = self.edits.get_mut(path)
                && let Some(up) = s.poll(now, &fingerprint)
            {
                uploads.push(up);
            }
        }
        let mut fx = Vec::new();
        for up in uploads {
            let (conn, remote) = (up.conn.clone(), up.remote.clone());
            fx.extend(self.side_stat(ctx, &conn, &remote, SideStat::Check(up)));
        }
        fx
    }

    /// The working copy `local` of `conn`'s `remote` opened for editing: the server copy
    /// is stat'ed as the base ([`FilesEffect::SideRun`]), the session is registered and
    /// the editor opened ([`FilesEffect::OpenEditor`], the adapter starts it). `fingerprint`
    /// and `metadata` are the adapter's file-system reads for the fresh download.
    #[allow(clippy::too_many_arguments)]
    pub fn open_for_edit(
        &mut self,
        ctx: &FilesCtx<'_>,
        local: PathBuf,
        conn: Value,
        remote: Vec<u8>,
        fingerprint: impl FnOnce(&Path) -> Option<Fingerprint>,
        metadata: impl FnOnce(&Path) -> Option<(SystemTime, u64)>,
    ) -> Vec<FilesEffect> {
        let fp = fingerprint(&local);
        let host = conn.get("host").map(value_str).unwrap_or_default();
        self.edit_conflicts.remove(&local);
        let mut fx = self.side_start(ctx, &conn, SideStat::Base(local.clone()), |o| {
            o.stat_argv(&remote)
        });
        self.edits.insert(
            local.clone(),
            EditSession::new(local.clone(), conn, remote.clone(), fp),
        );
        let seen = metadata(&local);
        match seen {
            Some(m) => {
                self.edit_seen.insert(local.clone(), m);
            }
            None => {
                self.edit_seen.remove(&local);
            }
        }
        fx.push(FilesEffect::SetEditing(true));
        let base = remote.rsplit(|b| *b == b'/').next().unwrap_or_default();
        let ready = format!(
            "Editing {} — every save is uploaded back to {host}:{}",
            display_name(base),
            display_name(&remote)
        );
        fx.push(FilesEffect::OpenEditor { path: local, ready });
        fx
    }

    /// Queues the upload of a saved working copy.
    fn enqueue_save(&mut self, up: EditUpload) -> Vec<FilesEffect> {
        let label = format!(
            "✎ {} (save)",
            display_name(up.remote.rsplit(|b| *b == b'/').next().unwrap_or_default())
        );
        let local = up.local.clone();
        self.save_targets
            .insert(local.clone(), (up.conn.clone(), up.remote.clone()));
        vec![FilesEffect::Enqueue {
            conn: Some(up.conn.clone()),
            job: TransferJob {
                upload: true,
                local: up.local,
                remote: up.remote,
                label: label.into_bytes(),
                recursive: false,
                purpose: format!("save:{}", local.display()),
            },
        }]
    }

    // ---- side commands --------------------------------------------------------------------

    /// `stat`s `remote` on `conn` in the background (not the panel's command: the edit may
    /// belong to another host); the answer goes to [`Self::side_stat_done`]. Anything that
    /// keeps the stat from running counts as "unknown", which never blocks a save.
    pub fn side_stat(
        &mut self,
        ctx: &FilesCtx<'_>,
        conn: &Value,
        remote: &[u8],
        what: SideStat,
    ) -> Vec<FilesEffect> {
        self.side_start(ctx, conn, what, |o| o.stat_argv(remote))
    }

    /// Lists the host's processes to see who runs the terminal whose folder-tracking start
    /// reported `pid`; the answer lands as [`FilesEffect::UserProbed`].
    pub fn probe_terminal_user(
        &mut self,
        ctx: &FilesCtx<'_>,
        conn: &Value,
        root: u32,
        host: &str,
    ) -> Vec<FilesEffect> {
        self.side_start(
            ctx,
            conn,
            SideStat::UserProbe {
                root,
                host: host.to_owned(),
            },
            |o| o.user_probe_argv(),
        )
    }

    /// Registers a side run and emits its [`FilesEffect::SideRun`]; an argv build failure
    /// answers as a failed stat, exactly like a side command that never ran.
    fn side_start(
        &mut self,
        ctx: &FilesCtx<'_>,
        conn: &Value,
        what: SideStat,
        build_argv: impl FnOnce(&RemoteOps<'_>) -> Result<Argv, String>,
    ) -> Vec<FilesEffect> {
        let token = self.take_token();
        self.side_pending.insert(token, what.clone());
        match ctx.build(conn, build_argv) {
            Ok(argv) => vec![FilesEffect::SideRun {
                token,
                conn: conn.clone(),
                argv,
                what,
            }],
            Err(_) => self.side_stat_done(token, 1, &[]),
        }
    }

    /// A side command finished (`rc`, stdout) — the answer the adapter reports for its
    /// [`FilesEffect::SideRun`]: the user probe becomes `terminalUser`, a base stat is
    /// remembered, a save check is uploaded over an unchanged server copy or turned into
    /// an edit conflict question. Unknown tokens (a cancelled run) are ignored.
    pub fn side_stat_done(&mut self, token: u64, rc: i32, out: &[u8]) -> Vec<FilesEffect> {
        let Some(what) = self.side_pending.remove(&token) else {
            return Vec::new();
        };
        let now = Some(String::from_utf8_lossy(out).trim().to_owned())
            .filter(|t| rc == 0 && !t.is_empty());
        match what {
            SideStat::UserProbe { root, host } => self.user_probe_done(root, &host, rc, out),
            SideStat::Base(local) => match now {
                Some(n) => {
                    self.edit_base.insert(local, n);
                    Vec::new()
                }
                None => {
                    self.edit_base.remove(&local);
                    Vec::new()
                }
            },
            SideStat::Check(up) => {
                let base = self.edit_base.get(&up.local);
                if base.is_some() && now.is_some() && base != now.as_ref() {
                    let name =
                        display_name(up.remote.rsplit(|b| *b == b'/').next().unwrap_or_default());
                    let question = format!(
                        "{name} changed on the server since you opened it. Upload your save over it?\n\nCancel keeps the server copy; your next save asks again."
                    );
                    let local = up.local.to_string_lossy().into_owned();
                    self.edit_conflicts.insert(up.local.clone(), up);
                    vec![
                        FilesEffect::Say(format!(
                            "Not uploaded yet: {name} changed on the server."
                        )),
                        FilesEffect::EditConflict { question, local },
                    ]
                } else {
                    self.enqueue_save(up)
                }
            }
        }
    }

    /// The answer to a terminal-user probe; one for a host the panel left is dropped.
    fn user_probe_done(&mut self, root: u32, host: &str, rc: i32, out: &[u8]) -> Vec<FilesEffect> {
        if self.panel.conn().map(host_key).as_deref() != Some(host) {
            return Vec::new();
        }
        let found = (rc == 0)
            .then(|| parse_probe(out, root))
            .flatten()
            .filter(TerminalUser::switched);
        let json = found.map_or_else(String::new, |t| {
            serde_json::json!({
                "user": t.user,
                "login": t.login,
                "pid": t.pid,
                "root": root,
                "snippet": t.takes_snippet(),
            })
            .to_string()
        });
        let mut fx = Vec::new();
        if json.is_empty() {
            fx.push(FilesEffect::SetListingError(String::new())); // back to the login user
        }
        fx.push(FilesEffect::UserProbed { json });
        fx
    }

    // ---- internals ------------------------------------------------------------------------

    /// The rows are rebuilt and the path bar / status line follow — the effects of today's
    /// `repopulate()` (the adapter's `Repopulate` handler only resets the model).
    fn repopulate_effects(&mut self) -> Vec<FilesEffect> {
        self.rows = self.panel.rows();
        let cwd = self.panel.cwd().to_vec();
        let mut fx = vec![
            FilesEffect::Repopulate,
            FilesEffect::SetCwd(display_name(&cwd)),
        ];
        if !cwd.is_empty() {
            let shown = self
                .rows
                .iter()
                .filter(|r| matches!(r, Row::Entry(_)))
                .count();
            fx.push(FilesEffect::Say(listing_status(
                &self.label,
                &cwd,
                shown,
                self.panel.entries(),
            )));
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
        if self.panel.conn().is_none() || self.panel.is_busy() {
            return Vec::new();
        }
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
                return vec![FilesEffect::Say(text)];
            }
        };
        self.panel.listing_started();
        let shown = if path == b"." {
            "home".to_owned()
        } else {
            display_name(&path)
        };
        let mut fx = vec![FilesEffect::Say(format!("Listing {shown}…"))];
        fx.extend(self.start_command(argv, RunPurpose::List(path)));
        fx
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

    /// A listing finished. `Err` from the builder is shown as `"<prefix>: <text>"`.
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
            return Vec::new();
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
            if !self.panel.is_windows() && self.panel.cwd().is_empty() {
                // Nothing listed yet: `sh` may be missing because the host is Windows (cmd
                // or PowerShell as the SSH shell); try its listing before giving up.
                return self.probe_windows(ctx, path.to_vec(), rc, err.to_vec());
            }
            let mut text = format!("Listing failed: {}", err_text(err, rc));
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
