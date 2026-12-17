//! The transfer queue's entry points that other objects use: the job's remembered [`Meta`],
//! the queue lookup by name, [`queue_scp`], the vault unlock of the connection and the gate
//! identity / environment of a transfer. The queue model itself is core's.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use termigator_core::config::doc::Value;
use termigator_core::config::model::section;
use termigator_core::credentials::reveal_with_credential;
use termigator_core::proc::transfer::ResumePlan;
use termigator_core::proto::scp::{ScpTransfer, scp_argv};
use termigator_core::proto::ssh::{self, ssh_password_env};
use termigator_core::remote::transfers::TransferJob;
use termigator_core::vault::{self, Revealed, Secret};

use crate::files_qobj::credentials;
use crate::inject::{AppStateHandle, borrow_handle};

/// What the queue remembers of a job besides what core's [`TransferJob`] holds.
#[derive(Clone)]
pub struct Meta {
    /// The stored entry the job runs against (credential applied, password as stored): resume
    /// rebuilds the command from it.
    pub conn: Value,
    pub recursive: bool,
    /// Who wants to hear about the end: "" nobody, `edit:<n>` the Files object's working copy.
    pub purpose: String,
    /// Resume the download with sftp `reget` instead of running `argv`.
    pub resume: bool,
}

/// Hands a job to the queue registered as `queue` in the shared state; false when there is
/// none (any more). The borrow ends at the `CxxQtThread` clone, before `queue()` runs.
fn enqueue(app: &AppStateHandle, queue: &str, job: TransferJob, meta: Meta) -> bool {
    let thread = borrow_handle(app).transfer_queues.get(queue).cloned();
    thread.is_some_and(|t| t.queue(move |c| c.add_job(job, meta)).is_ok())
}

/// Why a job could not be queued; `Status` goes to the panel's status line, `Warn` to a box.
#[derive(Debug, PartialEq, Eq)]
pub enum QueueError {
    Status(String),
    Warn(String),
}

/// One scp job for [`queue_scp`].
pub struct ScpRequest<'a> {
    pub queue: &'a str,
    /// The panel's label, for the status messages.
    pub host_label: &'a str,
    /// The entry the job runs against: credential applied, password as stored.
    pub conn: &'a Value,
    pub upload: bool,
    pub local: PathBuf,
    pub remote: Vec<u8>,
    pub label: Vec<u8>,
    pub recursive: bool,
    pub preserve: bool,
    pub purpose: String,
}

/// What a saved password says while the vault is locked.
pub const LOCKED_TEXT: &str =
    "The saved password is locked. Enter the master password to continue.";

/// The entry with its credential applied and its password decrypted (the vault's session key).
/// `Err` is the text to show: [`LOCKED_TEXT`] while the vault is locked, else why it failed.
pub fn reveal_conn(conn: &Value, creds: &[Value]) -> Result<Revealed<'static>, String> {
    reveal_with_key(conn, creds, vault::session_key().as_ref())
}

pub(super) fn reveal_with_key(
    conn: &Value,
    creds: &[Value],
    key: Option<&Secret>,
) -> Result<Revealed<'static>, String> {
    reveal_with_credential(conn, creds, key).map_err(|e| match key {
        None => LOCKED_TEXT.to_owned(),
        Some(_) => format!("Cannot decrypt the saved password: {e}"),
    })
}

/// Builds the scp command now (the credentials are resolved now, so the job runs fine even when
/// the panel moves on) and queues the job. Returns the tag-less outcome.
pub fn queue_scp(r: ScpRequest<'_>, app: &AppStateHandle) -> Result<(), QueueError> {
    // The launch config comes from the caller's injected AppState (the registry
    // `registerQueue` filled); the borrow is held only for the two clones — no Qt call, argv
    // builder or reentrant `queue_scp` happens while it is held. Without a registered queue
    // there is nothing to hand the job to (nor to read the config from): the same failure
    // `enqueue` would report.
    let (launch, creds) = {
        let state = borrow_handle(app);
        if !state.transfer_queues.contains_key(r.queue) {
            return Err(QueueError::Status(
                "The transfer queue is not available.".to_owned(),
            ));
        }
        (
            section(&state.cfg, "launch").clone(),
            credentials(&state.cfg).to_vec(),
        )
    };
    let revealed = reveal_conn(r.conn, &creds)
        .map_err(|e| QueueError::Status(format!("{}: {e}", r.host_label)))?;
    let (Some(local), Ok(remote)) = (r.local.to_str(), std::str::from_utf8(&r.remote)) else {
        return Err(QueueError::Warn(NON_UTF8_MSG.to_owned()));
    };
    let argv = scp_argv(
        r.conn,
        &launch,
        &ScpTransfer {
            local_path: local,
            remote_path: remote,
            upload: r.upload,
            recursive: r.recursive,
            preserve: r.preserve,
        },
    )
    .map_err(|e| {
        QueueError::Warn(if e.is_empty() {
            "Could not build the scp command.".to_owned()
        } else {
            e
        })
    })?;
    let env = ssh_password_env(&revealed)
        .map_err(|e| QueueError::Status(format!("{}: {e}", r.host_label)))?;
    let job = TransferJob::new(
        r.upload,
        r.local.clone(),
        r.remote.clone(),
        r.label,
        argv.into_iter().map(String::into_bytes).collect(),
        env,
    );
    let meta = Meta {
        conn: r.conn.clone(),
        recursive: r.recursive,
        purpose: r.purpose,
        resume: false,
    };
    if enqueue(app, r.queue, job, meta) {
        Ok(())
    } else {
        Err(QueueError::Status(
            "The transfer queue is not available.".to_owned(),
        ))
    }
}

/// Core's scp / sftp builders take text; a name that is not UTF-8 cannot be handed to them yet.
pub(super) const NON_UTF8_MSG: &str = "This path is not valid UTF-8 and cannot be transferred.";

/// The ssh command line for `conn` as the Files builder builds it
/// (`exec_argv(b"true")`): the transfer's gate identity (Stage 2.1d-c, T6) —
/// the expanded ControlPath of this argv keys the gate, and the `ssh -O check`
/// probe asks it. `None` when the builder refuses: the transfer then starts
/// without the gate (today's behavior).
///
/// shortcut: the scp / sftp builders and this ssh builder must produce the
/// same host / port / user / jump, because they read the same `conn` and
/// `launch`. A divergence would key the transfer's gate differently from the
/// terminal's and the socket race would come back for transfers; the upgrade
/// is a real scp argv parser in `ssh_master`. Until then a divergence means
/// the transfer runs without the gate — the classification of the transfer's
/// own argv (T5) decides whether the gate is consulted at all.
pub(super) fn gate_argv(conn: &Value, launch: &Value) -> Option<Vec<OsString>> {
    let argv = crate::files_qobj::build(conn, launch, |o| o.exec_argv(b"true")).ok()?;
    Some(
        argv.iter()
            .map(|a| termigator_core::platform::os_string_from_vec(a.clone()))
            .collect(),
    )
}

/// The environment for the gate's key query and probe (T6): the process env,
/// minus the variables that carry a secret ([`ssh::SECRET_ENV`], audit C-2).
/// The job's own secrets are never added — `ssh -G` and `ssh -O check` do not
/// authenticate, and `gated_start` filters them anyway; this map is no second
/// home for them. The map lives only for one call, but a secret should not be
/// in it at all.
pub(super) fn transfer_env(
    vars: impl Iterator<Item = (OsString, OsString)>,
) -> BTreeMap<OsString, OsString> {
    vars.filter(|(k, _)| {
        !ssh::SECRET_ENV
            .iter()
            .any(|secret| k.as_os_str() == OsStr::new(secret))
    })
    .collect()
}

/// What a resume start builds in its worker (T7): the sftp argv from the batch
/// file; owned data only, no borrows (the worker runs it off-thread).
pub(super) type ResumeBuild = Box<dyn FnOnce(&str) -> Result<ResumePlan, String> + Send + 'static>;
