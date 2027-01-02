//! scp progress meter parser and transfer queue policy (the pty spawn and cancelling are in
//! `proc::transfer`).
//!
//! scp draws its meter only when stdout is a terminal and it is that terminal's foreground
//! process, so each job runs under a pty. The meter looks like
//! `big.bin    45%  171MB  12.3MB/s   00:05 ETA` and is redrawn with `\r`:
//! [`split_updates`] cuts raw tty output into lines (keeping the unfinished tail) and
//! [`parse_progress`] turns a line into [`Progress`].
//!
//! [`TransferQueue`] is the policy only: FIFO, at most `parallel` jobs running. It never spawns
//! anything; the caller asks [`TransferQueue::startable`], starts those jobs
//! ([`TransferQueue::take_to_start`]) and feeds the workers' events to
//! [`TransferQueue::apply`], which decides how an event changes a job. What a cancel or a
//! shutdown does to each job, what a resume / retry builds and the counters are the queue's
//! decisions too ([`TransferQueue::cancel`], [`TransferQueue::shutdown`],
//! [`interrupted`], [`resumed`], [`retried`], [`TransferQueue::counts`],
//! [`close_question`]); the caller only carries them out (process handles, the gate,
//! signals).
//!
//! Golden fixtures: `compat/golden/transfers_*.json`, tests in
//! `tests/remote_transfers.rs`.
//!
//! Notes:
//! - Job ids come from the queue (1, 2, ...), not a process-wide counter, and queue methods
//!   return ids instead of job objects (the queue owns the jobs).
//! - `TransferJob` has no free-form `meta` dict and `tag` is a `u64`: the caller keeps whatever
//!   else it needs (connection, recursion) in its own map keyed by job id.
//! - The meter percentage accepts ASCII digits only (not other Unicode
//!   digits).
//! - `local` is a `PathBuf`, `remote` and `label` are bytes (ADR-12), `argv` elements are bytes.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::json;

use crate::config::doc::Value;
use crate::config::model::strip_space;
use crate::proc::transfer::Event;
use crate::remote::files::LOCAL_IGNORES_CASE;
use crate::remote::host_move::MoveSource;
use crate::remote::listing::{
    Argv, RemoteOps, display_name, host_copy_command, is_windows, machine_key, remote_basename,
    remote_join, remote_parent,
};
use crate::remote::local_copy;
use crate::vault::Secret;

pub const DEFAULT_PARALLEL: usize = 2;
pub(crate) const UNKNOWN_PERCENT: u8 = u8::MAX;
/// Wide enough that scp never truncates the meter (it sizes the line to the tty).
pub const PTY_COLUMNS: u16 = 200;

/// Whitespace / non-whitespace classes: Unicode whitespace plus `\x1c`-`\x1f`.
const SP: &str = r"[\s\x1c-\x1f]";
const NSP: &str = r"[^\s\x1c-\x1f]";

static METER_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(&format!(
        "([0-9]{{1,3}})%{SP}+({NSP}+){SP}+({NSP}+/s){SP}+({NSP}+)(?:{SP}+ETA)?{SP}*$"
    ))
    .ok()
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

impl JobState {
    pub fn finished(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }

    /// The state's name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [
            Self::Queued,
            Self::Running,
            Self::Done,
            Self::Failed,
            Self::Cancelled,
        ]
        .into_iter()
        .find(|st| st.as_str() == s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub percent: u8,
    pub size: String,
    pub rate: String,
    pub eta: String,
}

/// The second leg and folder of a host-to-host transfer through this computer (Commander C4.2):
/// [`TransferJob`] itself is the download from the source host into `dir`; `upload` sends the
/// downloaded copy from `dir` to the target host. The folder is created when the job starts and
/// removed however the job ends.
#[derive(Clone)]
pub struct RelayPlan {
    pub upload: TransferJob,
    pub dir: PathBuf,
}

pub const HOST_ITEM_LINE: &[u8] = b"@@TERMIGATOR-ITEM@@";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostOperation {
    Copy,
    Move,
    CopyAs,
}

impl HostOperation {
    fn as_str(self) -> &'static str {
        match self {
            Self::Copy | Self::CopyAs => "copy",
            Self::Move => "move",
        }
    }
}

#[derive(Clone)]
pub struct HostCopy {
    pub operation: HostOperation,
    pub sources: Vec<Vec<u8>>,
    pub target: Vec<u8>,
    pub retry: bool,
    host: String,
}

/// One transfer. `argv`/`env` are ready to spawn; `env` may carry a decrypted password
/// for sshpass (in memory only, never shown by `Debug`).
#[derive(Clone)]
pub struct TransferJob {
    /// Assigned by [`TransferQueue::add`].
    pub id: u64,
    pub upload: bool,
    pub local: PathBuf,
    pub remote: Vec<u8>,
    pub label: Vec<u8>,
    pub argv: Argv,
    pub env: Vec<(String, Secret)>,
    pub state: JobState,
    pub progress: Option<Progress>,
    pub error: String,
    /// Copy or move on this computer instead of a command: no host, `argv`, `env` nor gate.
    pub on_computer: Option<local_copy::Job>,
    pub on_host: Option<HostCopy>,
    pub container: bool,
    /// Keep a cancelling streamed job's slot and destination reserved until ssh actually exits.
    stopping: bool,
    /// A move between this computer and a host: the original to check and delete after the
    /// copy (`host_move`). Never carried over by [`retried`] / [`resumed`] (rule 5).
    pub moving: Option<MoveSource>,
    /// Host-to-host transfer through this computer: the upload to the target host and the
    /// private relay folder (the download itself is this job). `None` for every other job.
    pub relay: Option<Box<RelayPlan>>,
    /// Exact destination that did not exist when the download started.
    resume_part: Option<PathBuf>,
    /// A folder upload to a host: the command listing the links it must not write through
    /// ([`super::upload_links`]).
    pub links: Option<Argv>,
    /// A resume that failed without [`Event::PartKept`]: only Retry, which starts over.
    resume_refused: bool,
    /// Folder downloads and Windows hosts only support Retry.
    pub resume_disabled: bool,
    /// What the job writes ([`host_target`] / [`local_target`]), for
    /// [`TransferQueue::refuse_taken`]; empty = not known.
    pub writes: Vec<Vec<u8>>,
    /// Said next to the final state (e.g. why a move kept its original).
    pub note: String,
    /// Opaque tag set by the caller (e.g. the panel's target generation), so a finished upload
    /// only refreshes the listing it belongs to.
    pub tag: u64,
}

impl TransferJob {
    /// Drops the passwords the job was started with, the relay's upload too.
    pub fn forget_env(&mut self) {
        self.env.clear();
        if let Some(relay) = &mut self.relay {
            relay.upload.env.clear();
        }
    }

    pub fn new(
        upload: bool,
        local: PathBuf,
        remote: Vec<u8>,
        label: Vec<u8>,
        argv: Argv,
        env: Vec<(String, Secret)>,
    ) -> Self {
        Self {
            id: 0,
            upload,
            local,
            remote,
            label,
            argv,
            env,
            state: JobState::Queued,
            progress: None,
            error: String::new(),
            on_computer: None,
            on_host: None,
            container: false,
            stopping: false,
            moving: None,
            relay: None,
            resume_part: None,
            links: None,
            resume_refused: false,
            resume_disabled: false,
            writes: Vec::new(),
            note: String::new(),
            tag: 0,
        }
    }

    pub fn limit_scp_resume(&mut self, conn: &Value, recursive: bool) {
        self.resume_disabled |= recursive || is_windows(conn);
    }

    fn supports_resume(&self) -> bool {
        !self.upload
            && !self.container
            && !self.resume_disabled
            && self.relay.is_none()
            && self.on_host.is_none()
    }

    /// A copy or move on this computer. `upload`, so an interrupted one offers Retry.
    pub fn on_computer(job: local_copy::Job) -> Self {
        let label = match job.sources.as_slice() {
            [one] => one.file_name().unwrap_or_default().to_string_lossy().into(),
            many => format!("{} items", many.len()),
        };
        let from = match job.sources.as_slice() {
            [one] => one.clone(),
            many => many
                .first()
                .and_then(|s| s.parent())
                .map(PathBuf::from)
                .unwrap_or_default(),
        };
        let to = job.target.to_string_lossy().into_owned().into_bytes();
        let writes = job
            .sources
            .iter()
            .filter_map(|s| job.rename.as_deref().or(s.file_name()))
            .map(|name| local_target(&job.target.join(name)))
            .collect();
        Self {
            writes,
            on_computer: Some(job),
            ..Self::new(true, from, to, label.into_bytes(), Vec::new(), Vec::new())
        }
    }

    pub fn on_host(
        ops: &RemoteOps<'_>,
        operation: HostOperation,
        sources: Vec<Vec<u8>>,
        target: Vec<u8>,
        env: Vec<(String, Secret)>,
    ) -> Result<Self, String> {
        let copy = HostCopy {
            operation,
            sources,
            target,
            retry: false,
            host: machine_key(ops.conn),
        };
        let argv = ops.host_copy_argv(operation, &copy.sources, &copy.target, false)?;
        let label = match copy.sources.as_slice() {
            [one] => remote_basename(one).to_vec(),
            many => format!("{} items", many.len()).into_bytes(),
        };
        let writes = if operation == HostOperation::CopyAs {
            vec![host_target(ops.conn, &copy.target)]
        } else {
            copy.sources
                .iter()
                .map(|s| host_target(ops.conn, &remote_join(&copy.target, remote_basename(s))))
                .collect()
        };
        Ok(Self {
            writes,
            on_host: Some(copy),
            ..Self::new(false, PathBuf::new(), Vec::new(), label, argv, env)
        })
    }

    /// The arrow shown next to the job.
    pub fn direction(&self) -> &'static str {
        if self.on_computer.is_some() || self.on_host.is_some() {
            "→"
        } else if self.upload {
            "↑"
        } else {
            "↓"
        }
    }
}

impl fmt::Debug for TransferJob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TransferJob")
            .field("id", &self.id)
            .field("upload", &self.upload)
            .field("local", &self.local)
            .field("remote", &String::from_utf8_lossy(&self.remote))
            .field("state", &self.state)
            .field("progress", &self.progress)
            .field("error", &self.error)
            .field("relay", &self.relay.is_some())
            .field("env", &format_args!("<{} vars redacted>", self.env.len()))
            .finish_non_exhaustive()
    }
}

/// The [`TransferJob::writes`] key of `path` on the host of `conn`.
pub fn host_target(conn: &Value, path: &[u8]) -> Vec<u8> {
    let path = path.strip_suffix(b"/").unwrap_or(path);
    let path = if is_windows(conn) {
        display_name(path).to_lowercase().into_bytes()
    } else {
        path.to_vec()
    };
    [machine_key(conn).as_bytes(), b"\n", &path].concat()
}

/// The [`TransferJob::writes`] key of `path` on this computer.
pub fn local_target(path: &Path) -> Vec<u8> {
    let path = path.to_string_lossy();
    let path = if LOCAL_IGNORES_CASE {
        path.to_lowercase()
    } else {
        path.into_owned()
    };
    format!("\n{path}").into_bytes()
}

/// Where a download of `remote` to `local` really writes: scp puts it into an existing folder.
/// Ask before the copy starts (afterwards a new folder would look like an existing one).
pub fn written_path(local: &Path, remote: &[u8]) -> PathBuf {
    let name = remote.strip_suffix(b"/").unwrap_or(remote);
    let name = name.rsplit(|b| *b == b'/').next().unwrap_or(name);
    if local.is_dir() {
        local.join(crate::platform::os_str_from_bytes(name))
    } else {
        local.to_path_buf()
    }
}

/// Strips trailing Unicode whitespace.
fn rstrip_space(s: &str) -> &str {
    s.trim_end_matches(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c))
}

/// The scp meter line gives a [`Progress`]; anything else (errors, banners) gives `None`.
pub fn parse_progress(line: &str) -> Option<Progress> {
    let caps = METER_RE.as_ref()?.captures(rstrip_space(line))?;
    let percent = caps[1].parse::<u8>().unwrap_or(100).min(100);
    let mut rate = caps[3].to_owned();
    if rate.starts_with('-') {
        // scp prints garbage rates for near-instant transfers
        rate.clear();
    }
    Some(Progress {
        percent,
        size: caps[2].to_owned(),
        rate,
        eta: caps[4].to_owned(),
    })
}

/// Feed raw tty output: the complete lines (`\r` or `\n` ended, blank ones dropped) and the
/// unfinished tail to keep for the next chunk.
pub fn split_updates(pending: &str, chunk: &str) -> (Vec<String>, String) {
    const MAX_TAIL: usize = 4096;
    let mut parts = chunk.split(['\r', '\n']);
    let first = parts.next().unwrap_or_default();
    fn cap_tail(s: &str) -> &str {
        &s[s.ceil_char_boundary(s.len().saturating_sub(MAX_TAIL))..]
    }
    let Some(mut tail) = parts.next() else {
        let room = MAX_TAIL.saturating_sub(first.len());
        let start = pending.ceil_char_boundary(pending.len().saturating_sub(room));
        return (Vec::new(), [&pending[start..], cap_tail(first)].concat());
    };
    let mut lines = Vec::new();
    if !strip_space(pending).is_empty() || !strip_space(first).is_empty() {
        lines.push([pending, first].concat());
    }
    for next in parts {
        if !strip_space(tail).is_empty() {
            lines.push(tail.to_owned());
        }
        tail = next;
    }
    (lines, cap_tail(tail).to_owned())
}

/// Text of the state column.
pub fn state_text(job: &TransferJob) -> String {
    match job.state {
        JobState::Queued => "queued".to_owned(),
        JobState::Running if job.stopping => "cancelling…".to_owned(),
        JobState::Running => match &job.progress {
            None if job.on_host.is_some() => "running".to_owned(),
            None => "starting…".to_owned(),
            Some(p) if !p.eta.is_empty() && p.eta != "--:--" => format!("{} · {}", p.size, p.eta),
            Some(p) => p.size.clone(),
        },
        JobState::Done if !job.note.is_empty() => format!("done — {}", job.note),
        JobState::Done => "done".to_owned(),
        JobState::Cancelled if !job.note.is_empty() => format!("cancelled — {}", job.note),
        JobState::Cancelled => "cancelled".to_owned(),
        JobState::Failed => format!("failed: {}", job.error),
    }
}

/// The JSON QML shows and `jobFinished` reports.
pub fn job_json(job: &TransferJob, purpose: &str, owner: &str) -> String {
    let percent = match (&job.progress, job.state) {
        (_, JobState::Done) => 100,
        (
            Some(Progress {
                percent: UNKNOWN_PERCENT,
                ..
            }),
            _,
        ) => -1,
        (Some(Progress { percent, .. }), _) => i32::from(*percent),
        _ => 0,
    };
    let speed = if job.state == JobState::Running {
        job.progress.as_ref().map(|p| p.rate.clone())
    } else {
        None
    };
    let label = display_name(&job.label);
    let tooltip = if let Some(copy) = &job.on_host {
        let from = match copy.sources.as_slice() {
            [one] => display_name(one),
            [first, ..] => display_name(&remote_parent(first)),
            [] => String::new(),
        };
        format!("{from}  →  {}", display_name(&copy.target))
    } else {
        format!(
            "{}  {}  {}",
            job.local.display(),
            if job.upload { "→" } else { "←" },
            display_name(&job.remote)
        )
    };
    json!({
        "id": job.id,
        "upload": job.upload,
        "onComputer": job.on_computer.as_ref().map(|j| match j.operation {
            local_copy::Operation::Copy => "copy",
            local_copy::Operation::Move => "move",
        }),
        "onHost": job.on_host.as_ref().map(|j| j.operation.as_str()),
        "onHostKey": job.on_host.as_ref().map(|j| &j.host),
        "label": format!("{} {}", job.direction(), label),
        "plainLabel": label,
        "tooltip": tooltip,
        "local": job.local.display().to_string(),
        "state": job.state.as_str(),
        "percent": percent,
        "speed": speed.unwrap_or_default(),
        "stateText": state_text(job),
        "error": job.error,
        "note": job.note,
        "moving": job.moving.is_some(),
        "relay": job.relay.is_some(),
        "resumable": resumable(job),
        "purpose": purpose,
        "owner": owner,
    })
    .to_string()
}

/// The G4 rewrite of a transfer's byte argv: the tokens `ControlMaster=auto` and
/// `-oControlMaster=auto` become `no` — a gate fallback reuses a master if there
/// is one and never claims the socket.
pub fn ungated_argv(argv: &[Vec<u8>]) -> Vec<Vec<u8>> {
    argv.iter()
        .map(|t| match t.as_slice() {
            b"ControlMaster=auto" => b"ControlMaster=no".to_vec(),
            b"-oControlMaster=auto" => b"-oControlMaster=no".to_vec(),
            t => t.to_vec(),
        })
        .collect()
}

/// What closing a running job does: a start parked at the gate has no
/// handle — its attempt is withdrawn (it never spawned) and the job is
/// reported finished like a cancelled queued one; a started one is cancelled
/// through its handle (the exit still comes from the real wait, cancel ≠ exit).
#[derive(Debug, PartialEq, Eq)]
pub enum StopRunning {
    Withdraw,
    CancelHandle,
}

/// The stopping rule for a running job: parked at the gate → withdraw the
/// attempt; started → the usual handle cancel.
pub fn stop_of_running(parked: bool) -> StopRunning {
    if parked {
        StopRunning::Withdraw
    } else {
        StopRunning::CancelHandle
    }
}

/// "Transfers" or "Transfers — N active" (the tab title).
pub fn title_text(active: i32) -> String {
    if active > 0 {
        format!("Transfers — {active} active")
    } else {
        "Transfers".to_owned()
    }
}

/// Why a job that will not start fails (the gate refused the start, or the
/// Supervisor refused to begin the attempt): the application is closing, no
/// process was started.
pub const CLOSING_TEXT: &str = "The application is closing.";

/// Why [`TransferQueue::refuse_taken`] failed a job.
pub const TAKEN_TEXT: &str = "Not started: another unfinished transfer writes to the same place. \
     Retry, once that one ends, replaces its file.";

/// The close question of a tab with `active` transfers running, else "".
pub fn close_question(active: i32) -> String {
    if active > 0 {
        format!(
            "{active} file transfer(s) are still in progress in this tab. Stop them and close it?"
        )
    } else {
        String::new()
    }
}

/// What [`TransferQueue::apply`] did with a worker event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// The event changed nothing (an unknown id, or progress on a job that
    /// already finished): nothing to report.
    Ignored,
    /// The job's progress changed, it is not final yet.
    Updated,
    /// The job reached a final state.
    Finished,
}

/// What the adapter carries out for a job [`TransferQueue::cancel`] or
/// [`TransferQueue::shutdown`] decided about: the queue only sets the state,
/// the step says how the caller finishes the stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelStep {
    /// A queued job became Cancelled: report it finished (jobUpdated +
    /// jobFinished).
    Report,
    /// A start parked at the gate: withdraw the attempt (it never spawned)
    /// and report the job like a cancelled queued one.
    Withdraw,
    /// A started job: cancel it through its handle — the exit still comes
    /// from the real wait (cancel ≠ exit).
    Stop,
}

/// A new job that resumes an interrupted download (sftp `reget`, scp cannot):
/// a download again, with the original argv kept in case the user needs Retry.
pub fn resumed(job: &TransferJob) -> TransferJob {
    let mut label = job.label.clone();
    label.extend_from_slice(" (resume)".as_bytes());
    let mut out = TransferJob::new(
        false,
        job.resume_part.clone().unwrap_or_else(|| job.local.clone()),
        job.remote.clone(),
        label,
        job.argv.clone(),
        job.env.clone(),
    );
    out.resume_part.clone_from(&job.resume_part);
    out.resume_refused = true; // until the worker says the part is good
    out.writes = job.writes.clone();
    out
}

/// Whether an interrupted job offers Resume (sftp `reget`): downloads only, never a relay job
/// (a relay downloads into a temporary folder and uploads again, so there is nothing to resume),
/// and only into a target that was not there before: `reget` takes any older file for a part of
/// the new one and corrupts it. Not after a resume whose part did not fit. Everything else
/// offers Retry.
pub fn resumable(job: &TransferJob) -> bool {
    job.supports_resume()
        && job.resume_part.is_some()
        && !(job.resume_refused && job.state == JobState::Failed)
}

/// A new job that retries an interrupted transfer: the same command, label and
/// environment as the job it replaces. A relay retry stays a relay, as a COPY (rule 5) in the
/// same relay folder.
pub fn retried(job: &TransferJob) -> TransferJob {
    if let Some(copy) = &job.on_computer {
        let mut copy = copy.clone();
        if copy.operation == local_copy::Operation::Move {
            // Those already moved are gone here; with none left the job says so.
            let left: Vec<_> = copy
                .sources
                .iter()
                .filter(|s| s.symlink_metadata().is_ok())
                .cloned()
                .collect();
            if !left.is_empty() {
                copy.sources = left;
            }
        }
        return TransferJob::on_computer(copy);
    }
    if let Some(relay) = &job.relay {
        // The same folder: the ended job removed it, and `relay::prepare` refuses one still there.
        let fresh = |j: &TransferJob| {
            let mut out = TransferJob::new(
                j.upload,
                j.local.clone(),
                j.remote.clone(),
                j.label.clone(),
                j.argv.clone(),
                j.env.clone(),
            );
            out.links.clone_from(&j.links);
            out
        };
        let mut out = fresh(job); // no `moving`: a retried move is a copy (host_move rule 5)
        out.writes = job.writes.clone();
        out.relay = Some(Box::new(RelayPlan {
            upload: fresh(&relay.upload),
            dir: relay.dir.clone(),
        }));
        return out;
    }
    let mut out = TransferJob::new(
        job.upload,
        job.local.clone(),
        job.remote.clone(),
        job.label.clone(),
        job.argv.clone(),
        job.env.clone(),
    );
    out.writes = job.writes.clone();
    out.links.clone_from(&job.links);
    out.container = job.container;
    out.resume_part.clone_from(&job.resume_part); // still the transfer's own file
    out.resume_disabled = job.resume_disabled;
    out.on_host = job.on_host.clone().map(|mut copy| {
        copy.retry = true;
        if copy.operation == HostOperation::Move
            && let Some(command) = out.argv.last_mut()
        {
            *command = host_copy_command(copy.operation, &copy.sources, &copy.target, copy.retry);
        }
        copy
    });
    out
}

/// Job list and the "what to start next" policy (FIFO, at most `parallel` running).
#[derive(Debug)]
pub struct TransferQueue {
    parallel: usize,
    jobs: Vec<TransferJob>,
    next_id: u64,
}

impl Default for TransferQueue {
    fn default() -> Self {
        Self::new(DEFAULT_PARALLEL)
    }
}

impl TransferQueue {
    /// `parallel` below 1 is raised to 1.
    pub fn new(parallel: usize) -> Self {
        Self {
            parallel: parallel.max(1),
            jobs: Vec::new(),
            next_id: 1,
        }
    }

    pub fn parallel(&self) -> usize {
        self.parallel
    }

    pub fn jobs(&self) -> &[TransferJob] {
        &self.jobs
    }

    /// Appends the job and returns its new id.
    pub fn add(&mut self, mut job: TransferJob) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        job.id = id;
        self.jobs.push(job);
        id
    }

    /// Fails the queued job `id` when an earlier unfinished job writes to the same place: that one's
    /// file was not there yet when the user was asked about existing names, so this one would
    /// replace it silently. A copy on this computer checks by itself (`local_copy`).
    pub fn refuse_taken(&mut self, id: u64) -> bool {
        let taken = self
            .get(id)
            .is_some_and(|job| job.on_computer.is_none() && self.target_taken(job));
        if taken && let Some(job) = self.get_mut(id) {
            job.state = JobState::Failed;
            job.error = TAKEN_TEXT.to_owned();
        }
        taken
    }

    pub fn get(&self, id: u64) -> Option<&TransferJob> {
        self.jobs.iter().find(|j| j.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut TransferJob> {
        self.jobs.iter_mut().find(|j| j.id == id)
    }

    /// Ids of the running jobs.
    pub fn running(&self) -> Vec<u64> {
        self.jobs
            .iter()
            .filter(|j| j.state == JobState::Running)
            .map(|j| j.id)
            .collect()
    }

    /// Ids of the queued jobs to start now: FIFO, as many as there are free slots. One that writes
    /// where an earlier unfinished job does waits for it: of two saves of a file the last one stays.
    pub fn startable(&self) -> Vec<u64> {
        let free = self.parallel.saturating_sub(self.running().len());
        self.jobs
            .iter()
            .filter(|j| j.state == JobState::Queued && !self.target_taken(j))
            .take(free)
            .map(|j| j.id)
            .collect()
    }

    /// An earlier unfinished job writes to the same place.
    fn target_taken(&self, job: &TransferJob) -> bool {
        self.jobs
            .iter()
            .filter(|j| j.id < job.id && !j.state.finished())
            .any(|j| j.writes.iter().any(|w| job.writes.contains(w)))
    }

    /// "Remove from list" a finished job leaves the queue;
    /// a running or queued one stays (`None`).
    pub fn remove_finished(&mut self, id: u64) -> Option<TransferJob> {
        let i = self.jobs.iter().position(|j| j.id == id)?;
        self.jobs[i].state.finished().then(|| self.jobs.remove(i))
    }

    /// A failed or cancelled job (the resume / retry source).
    pub fn interrupted(&self, id: u64) -> Option<&TransferJob> {
        self.get(id)
            .filter(|j| matches!(j.state, JobState::Failed | JobState::Cancelled))
    }

    /// Removes and returns the finished jobs.
    pub fn clear_finished(&mut self) -> Vec<TransferJob> {
        let (gone, kept) = std::mem::take(&mut self.jobs)
            .into_iter()
            .partition(|j| j.state.finished());
        self.jobs = kept;
        gone
    }

    /// Any job not finished yet.
    pub fn active(&self) -> bool {
        self.jobs.iter().any(|j| !j.state.finished())
    }

    /// `(active, total)`: the unfinished jobs and all jobs.
    pub fn counts(&self) -> (usize, usize) {
        let active = self.jobs.iter().filter(|j| !j.state.finished()).count();
        (active, self.jobs.len())
    }

    /// Marks the queued job Running and returns its clone to spawn; `None`
    /// when the job is not queued any more — a nested [`TransferQueue::apply`]
    /// (through the caller's pump) may already have finished an id the caller
    /// still holds.
    pub fn take_to_start(&mut self, id: u64) -> Option<TransferJob> {
        let job = self.get_mut(id).filter(|j| j.state == JobState::Queued)?;
        job.state = JobState::Running;
        if job.resume_part.is_none() && job.supports_resume() {
            let path = written_path(&job.local, &job.remote);
            if path
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                job.resume_part = Some(path);
            }
        }
        Some(job.clone())
    }

    /// Feeds a worker event to the job: how it changed, if at all.
    ///
    /// Progress on an unfinished job replaces its progress; a finished job
    /// (or an unknown id) ignores it. A final event sets the final state —
    /// except that a job the user cancelled stays cancelled whatever the
    /// process did last — and [`Event::Failed`] stores its message as the
    /// job's `error`.
    pub fn apply(&mut self, id: u64, ev: &Event) -> Applied {
        match ev {
            Event::Progress {
                percent,
                size,
                speed,
                eta,
            } => {
                let Some(job) = self.get_mut(id).filter(|j| !j.state.finished()) else {
                    return Applied::Ignored;
                };
                job.progress = Some(Progress {
                    percent: *percent,
                    size: size.clone(),
                    rate: speed.clone(),
                    eta: eta.clone(),
                });
                Applied::Updated
            }
            Event::Note { message } => {
                let Some(job) = self.get_mut(id).filter(|j| !j.state.finished()) else {
                    return Applied::Ignored;
                };
                if job.on_host.is_some() && !job.note.is_empty() {
                    job.note.push(' ');
                    job.note.push_str(message);
                } else {
                    job.note.clone_from(message);
                }
                Applied::Updated
            }
            Event::PartKept => {
                if let Some(job) = self.get_mut(id) {
                    job.resume_refused = false;
                }
                Applied::Ignored
            }
            Event::Done => self.finalize(id, JobState::Done),
            Event::Failed { message } => {
                if let Some(job) = self.get_mut(id) {
                    job.error = message.clone();
                }
                self.finalize(id, JobState::Failed)
            }
            Event::Cancelled => self.finalize(id, JobState::Cancelled),
        }
    }

    /// The final state of a final event (`None` when the id is unknown).
    fn finalize(&mut self, id: u64, state: JobState) -> Applied {
        let Some(job) = self.get_mut(id) else {
            return Applied::Ignored;
        };
        if job.stopping {
            job.stopping = false;
            job.state = JobState::Cancelled;
        } else if job.state != JobState::Cancelled {
            job.state = state;
        }
        Applied::Finished
    }

    /// A job that will not start (the gate refused, the Supervisor refused to
    /// begin the attempt): nothing was spawned, it fails with
    /// [`CLOSING_TEXT`].
    pub fn fail_closing(&mut self, id: u64) {
        if let Some(job) = self.get_mut(id) {
            job.state = JobState::Failed;
            job.error = CLOSING_TEXT.to_owned();
        }
    }

    /// Cancels the jobs in `ids` — every job when `ids` is empty — and
    /// returns what the caller has to carry out, in the order of `ids` (or of
    /// the job list). A queued job becomes Cancelled and is reported finished
    /// ([`CancelStep::Report`]); a running one becomes Cancelled and is
    /// stopped through its handle, withdrawn instead when its start is parked
    /// at the gate (`parked`); finished jobs and unknown ids are left alone.
    pub fn cancel(&mut self, ids: &[u64], parked: impl Fn(u64) -> bool) -> Vec<(u64, CancelStep)> {
        let targets: Vec<u64> = if ids.is_empty() {
            self.jobs.iter().map(|j| j.id).collect()
        } else {
            ids.to_vec()
        };
        let mut steps = Vec::new();
        for id in targets {
            let Some(job) = self.get_mut(id) else {
                continue;
            };
            match job.state {
                JobState::Queued => {
                    job.state = JobState::Cancelled;
                    steps.push((id, CancelStep::Report));
                }
                JobState::Running if !job.stopping => {
                    let step = match stop_of_running(parked(id)) {
                        StopRunning::Withdraw => CancelStep::Withdraw,
                        StopRunning::CancelHandle => CancelStep::Stop,
                    };
                    if (job.on_host.is_some() || job.container) && step == CancelStep::Stop {
                        job.stopping = true;
                    } else {
                        job.state = JobState::Cancelled;
                    }
                    steps.push((id, step));
                }
                _ => {}
            }
        }
        steps
    }

    /// Closing a window or tab: every unfinished job becomes Cancelled, and
    /// the caller withdraws a parked start ([`CancelStep::Withdraw`]) or
    /// removes the handle and cancels it ([`CancelStep::Stop`], also for a
    /// queued job — it never had a handle and is not reported finished here).
    pub fn shutdown(&mut self, parked: impl Fn(u64) -> bool) -> Vec<(u64, CancelStep)> {
        let ids: Vec<u64> = self
            .jobs
            .iter()
            .filter(|j| !j.state.finished())
            .map(|j| j.id)
            .collect();
        let mut steps = Vec::new();
        for id in ids {
            if let Some(job) = self.get_mut(id) {
                job.state = JobState::Cancelled;
            }
            let step = match stop_of_running(parked(id)) {
                StopRunning::Withdraw => CancelStep::Withdraw,
                StopRunning::CancelHandle => CancelStep::Stop,
            };
            steps.push((id, step));
        }
        steps
    }
}
