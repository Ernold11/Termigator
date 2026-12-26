//! The types of the service: effects, jobs, command purposes and row content.

use std::path::PathBuf;

use crate::config::doc::Value;
use crate::remote::listing::Argv;
use crate::remote::local_list::{DirSizeCancel, LocalWork};
use crate::remote::panel::EditUpload;

use super::ResourceStats;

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
    /// Free space of the shown folder (`df -Pk`, Commander's status line); `generation` drops
    /// stale answers after a newer folder or side.
    FreeSpace { generation: u64 },
    /// Recursive size of the folder row `name` (`du -sk --`); `generation` drops answers
    /// from before the list was refreshed or the folder changed.
    DirSize { generation: u64, name: Vec<u8> },
    /// The names (hidden included) of `dir` for Commander's collision check, answered as
    /// [`FilesEffect::NamesListed`] with `request`.
    Names { request: u64, dir: Vec<u8> },
    /// Resource metrics of the active target (`/proc/stat`, `/proc/net/dev`, `/proc/meminfo`,
    /// `df -Pk .`); `generation` drops stale answers after the target changed.
    Resources { generation: u64 },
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
    /// Move instead of copy: the original is deleted once the copy is checked (`host_move`).
    pub moving: bool,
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
    /// The rows changed: a model reset; the adapter re-reads [`FilesService::rows`](super::FilesService::rows).
    Repopulate,
    /// Start a command for `token`: the adapter does the gate, the supervisor and the spawn
    /// exactly as before and reports back with [`FilesService::command_done`](super::FilesService::command_done) (or
    /// `abandon` when the process environment could not be built, before anything ran).
    Run {
        token: u64,
        argv: Argv,
        purpose: RunPurpose,
    },
    /// Do `work` on this computer off the window's thread ([`LocalWork::run`]) and report back
    /// with [`FilesService::local_done`](super::FilesService::local_done).
    RunLocal {
        token: u64,
        work: LocalWork,
    },
    /// Run a side command for `token` on `conn` (a remote `stat` of an edited file or the
    /// terminal-user probe): the adapter spawns it as the old `side_command` did — through
    /// the panel's as-user shell when it is on (never for a user probe), else the gate,
    /// the supervisor and a runner process — and reports back with
    /// [`FilesService::side_stat_done`](super::FilesService::side_stat_done).
    SideRun {
        token: u64,
        conn: Value,
        argv: Argv,
        what: SideStat,
    },
    /// Queue one scp job (`conn`: an explicit host for an Edit transfer, else the panel's
    /// host): the adapter calls `transfers_qobj::queue_scp` exactly as before and reports
    /// a failure back with [`FilesService::enqueue_failed`](super::FilesService::enqueue_failed).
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
    /// A local operation (New folder, Rename, Delete) failed; the text is the reason, also
    /// kept for the listing that follows it (the local pane's `localOpFailed` signal).
    LocalOpFailed(String),
    /// The follow state changed: the adapter re-reads follow_on / follow_paused /
    /// terminal_dir.
    FollowChanged,
    /// Free bytes available on the shown side's filesystem (`None` = unknown).
    SetFreeSpace(Option<u64>),
    /// Ask the adapter to stat the local folder's filesystem off the window thread.
    LocalFreeSpace {
        generation: u64,
        path: Vec<u8>,
    },
    /// The active target's resource metrics (`None` = no data, the footer shows "—").
    SetResources(Option<ResourceStats>),
    /// Ask the adapter to read this computer's resource metrics off the window thread.
    LocalResources {
        generation: u64,
        path: Vec<u8>,
    },
    /// Read the host's resources (`script`) through the footer's own shell there
    /// ([`super::footer_shell`]; `shell` opens it), answered like a side command.
    FooterRead {
        token: u64,
        conn: Value,
        shell: Argv,
        script: Argv,
    },
    /// Ask the adapter to walk a local folder's tree off the window thread; [`DirSizeCancel`]
    /// stops the walk when the folder changes or the list refreshes.
    LocalDirSize {
        token: u64,
        path: Vec<u8>,
        name: Vec<u8>,
        generation: u64,
        cancel: DirSizeCancel,
    },
    /// A folder's computed size was stored or dropped: the adapter bumps `dirSizeVersion` so
    /// the Size column and the status line re-read the rows.
    DirSizeChanged,
    /// The target changed: the adapter retargets its Files-as-another-user state.
    AsUserRetarget,
    /// The names of a folder asked for with [`FilesService::list_names`](super::FilesService::list_names): `{"names":[{"name",
    /// "isDir"}]}` or `{"error":"Cannot list <dir>"}` (the adapter emits its `namesListed`).
    NamesListed {
        request: u64,
        json: String,
    },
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
