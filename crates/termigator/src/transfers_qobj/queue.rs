//! The transfer queue's entry points that other objects use: the job's remembered [`Meta`],
//! the queue lookup by name, [`queue_scp`], the vault unlock of the connection and the gate
//! identity / environment of a transfer. The queue model itself is core's.

use std::collections::{BTreeMap, HashMap};
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use termigator_core::config::doc::Value;
use termigator_core::config::model::{section, truthy, value_str};
use termigator_core::credentials::{
    apply_credential, find_credential, reveal_current, reveal_with_credential,
};
use termigator_core::platform;
use termigator_core::proto::scp::{ScpTransfer, relay_upload_argv, scp_argv};
use termigator_core::proto::ssh::{self, ssh_password_env};
use termigator_core::remote::host_move::{self, MoveSource};
use termigator_core::remote::listing::{
    Argv, RemoteOps, display_name, login_key, with_typed_password,
};
use termigator_core::remote::relay;
use termigator_core::remote::transfers::{
    RelayPlan, TransferJob, TransferQueue, host_target, local_target, written_path,
};
use termigator_core::vault::{self, Revealed, Secret};

use crate::files_qobj::credentials;
use crate::inject::{AppStateHandle, borrow_handle};

/// What the queue remembers of a job besides what core's [`TransferJob`] holds.
#[derive(Clone)]
pub struct Meta {
    /// The stored entry the job runs against (credential applied, password as stored): resume
    /// rebuilds the command from it.
    pub conn: Value,
    /// The target host of a host-to-host transfer, like `conn`.
    pub conn_b: Option<Value>,
    /// The plain-text passwords of `conn` and `conn_b` that [`forget_job`] removed.
    pub password_gone: [bool; 2],
    /// The saved passwords were locked while it was not over: [`forget_job`] when it ends.
    pub forget_at_end: bool,
    pub recursive: bool,
    /// Who wants to hear about the end: "" nobody, `edit:<n>` the Files object's working copy.
    pub purpose: String,
    /// Resume the download with sftp `reget` instead of running `argv`.
    pub resume: bool,
    /// The Commander side that ordered the job ("left" / "right"); "" for a single Files panel.
    pub owner: String,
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
    /// Move instead of copy: the original is deleted once the copy is checked (`host_move`).
    pub moving: bool,
    /// The Commander side that ordered the job ("left" / "right"); "" for a single Files panel.
    pub owner: &'a str,
}

/// What a saved password says while the vault is locked.
pub const LOCKED_TEXT: &str =
    "The saved password is locked. Enter the master password to continue.";

/// What an open Files panel or a job says once its credential names another user.
pub const CHANGED_USER_TEXT: &str = "The saved credential now uses another user. Open the host in Files again and start the transfer anew.";

/// The entry with its credential applied and its password decrypted (the vault's session key).
/// `Err` is the text to show: [`LOCKED_TEXT`] while the vault is locked, else why it failed.
/// A password typed for this session stays; a saved one is the entry's as it is now.
/// A `conn` whose named credential now has another user is refused ([`CHANGED_USER_TEXT`]).
pub fn reveal_conn(cfg: &Value, conn: &Value) -> Result<Revealed<'static>, String> {
    reveal_with_key(cfg, conn, vault::session_key().as_ref())
}

/// `conn` logging in with a password typed for this session: its credential gives only the user and
/// the domain, and its name goes, or a later reveal would put the credential's password back.
fn typed_login(cfg: &Value, conn: &Value, password: &str) -> Value {
    let mut out = apply_credential(conn, credentials(cfg));
    if let Value::Map(pairs) = &mut out {
        pairs.retain(|(k, _)| !matches!(k, Value::Str(s) if s == "credential"));
    }
    with_typed_password(&out, password)
}

pub(super) fn reveal_with_key(
    cfg: &Value,
    conn: &Value,
    key: Option<&Secret>,
) -> Result<Revealed<'static>, String> {
    // `conn` keeps the user its commands are built with; a password of the credential's new user
    // must not go to it.
    let now = apply_credential(conn, credentials(cfg));
    if now.get("user") != conn.get("user") {
        return Err(CHANGED_USER_TEXT.to_owned());
    }
    let typed = conn
        .get("password")
        .is_some_and(|p| truthy(p) && !vault::is_sealed(p));
    // Plain text next to a sealed shared password can only have been typed; next to a plain one it
    // may be an older copy of it.
    let shared_sealed = conn
        .get("credential")
        .and_then(|name| find_credential(credentials(cfg), name))
        .and_then(|c| c.get("password"))
        .is_some_and(vault::is_sealed);
    let revealed = if typed && shared_sealed {
        let password = conn.get("password").map(value_str).unwrap_or_default();
        reveal_with_credential(&typed_login(cfg, conn, &password), &[], key)
    } else if typed {
        reveal_with_credential(conn, credentials(cfg), key)
    } else {
        reveal_current(cfg, conn, key)
    };
    revealed.map_err(|e| match key {
        None => LOCKED_TEXT.to_owned(),
        Some(_) => format!("Cannot decrypt the saved password: {e}"),
    })
}

/// Where scp puts what `job` uploads: into a folder when its target ends with `/`.
fn written_on_host(job: &TransferJob) -> Vec<u8> {
    let mut path = job.remote.clone();
    if path.ends_with(b"/") {
        path.extend_from_slice(&platform::os_str_bytes(
            job.local.file_name().unwrap_or_default(),
        ));
    }
    path
}

/// [`TransferJob::links`] of an upload to the folder `target` on the host of `conn`.
fn links_argv(conn: &Value, launch: &Value, target: &[u8]) -> Result<Argv, String> {
    let ops = RemoteOps {
        conn,
        launch,
        env: &ssh::Env::system(),
    };
    termigator_core::remote::upload_links::list_argv(&ops, target)
}

/// Builds the scp command now (the credentials are resolved now, so the job runs fine even when
/// the panel moves on) and queues the job. Returns the tag-less outcome.
pub fn queue_scp(r: ScpRequest<'_>, app: &AppStateHandle) -> Result<(), QueueError> {
    // The launch config comes from the caller's injected AppState (the registry
    // `registerQueue` filled); the borrow is held only for the two clones — no Qt call, argv
    // builder or reentrant `queue_scp` happens while it is held. Without a registered queue
    // there is nothing to hand the job to (nor to read the config from): the same failure
    // `enqueue` would report.
    let (launch, revealed) = {
        let state = borrow_handle(app);
        if !state.transfer_queues.contains_key(r.queue) {
            return Err(QueueError::Status(
                "The transfer queue is not available.".to_owned(),
            ));
        }
        (
            section(&state.cfg, "launch").clone(),
            reveal_conn(&state.cfg, r.conn),
        )
    };
    let revealed = revealed.map_err(|e| QueueError::Status(format!("{}: {e}", r.host_label)))?;
    let container = termigator_core::remote::containers::container_of(r.conn)
        .map_err(QueueError::Warn)?
        .is_some();
    let mut local_path = r.local;
    let mut remote_path = r.remote;
    let argv = if container {
        if r.moving {
            return Err(QueueError::Warn(
                "Cannot move files between this computer and a container. Copy it instead."
                    .to_owned(),
            ));
        }
        if r.upload && remote_path.ends_with(b"/") {
            let name = local_path
                .file_name()
                .ok_or_else(|| QueueError::Warn("Select a file or folder to upload.".to_owned()))?;
            remote_path.extend_from_slice(&platform::os_str_bytes(name));
        } else if !r.upload {
            local_path = written_path(&local_path, &remote_path);
        }
        RemoteOps {
            conn: r.conn,
            launch: &launch,
            env: &ssh::Env::system(),
        }
        .exec_argv(b"true")
        .map_err(QueueError::Warn)?
    } else {
        let (Some(local), Ok(remote)) = (local_path.to_str(), std::str::from_utf8(&remote_path))
        else {
            return Err(QueueError::Warn(NON_UTF8_MSG.to_owned()));
        };
        scp_argv(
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
        })?
        .into_iter()
        .map(String::into_bytes)
        .collect()
    };
    let env = ssh_password_env(&revealed)
        .map_err(|e| QueueError::Status(format!("{}: {e}", r.host_label)))?;
    if r.moving && !host_move::movable(&local_path, &remote_path, r.upload) {
        return Err(QueueError::Warn(
            "This name cannot be moved safely (spaces at its ends, a backslash or ~). Copy it instead."
                .to_owned(),
        ));
    }
    if r.moving && termigator_core::remote::as_user::active(r.conn).is_some() {
        return Err(QueueError::Warn(
            "Files as another user cannot move files between this computer and a host.".to_owned(),
        ));
    }
    let moving = match (r.moving, r.upload) {
        (false, _) => None,
        (true, true) => Some(MoveSource::Local(local_path.clone())),
        (true, false) => Some(
            host_move::remote_source(
                &RemoteOps {
                    conn: r.conn,
                    launch: &launch,
                    env: &ssh::Env::system(),
                },
                &remote_path,
                &local_path,
            )
            .map_err(QueueError::Warn)?,
        ),
    };
    let mut job = TransferJob::new(r.upload, local_path, remote_path, r.label, argv, env);
    job.moving = moving;
    if job.upload && !container && job.local.is_dir() {
        job.links =
            Some(links_argv(r.conn, &launch, &written_on_host(&job)).map_err(QueueError::Warn)?);
    }
    job.container = container;
    job.limit_scp_resume(r.conn, r.recursive);
    job.writes = vec![if job.upload {
        host_target(r.conn, &written_on_host(&job))
    } else if container {
        local_target(&job.local)
    } else {
        local_target(&written_path(&job.local, &job.remote))
    }];
    let meta = Meta {
        conn: r.conn.clone(),
        conn_b: None,
        password_gone: [false; 2],
        forget_at_end: false,
        recursive: r.recursive,
        purpose: r.purpose,
        resume: false,
        owner: r.owner.to_owned(),
    };
    if enqueue(app, r.queue, job, meta) {
        Ok(())
    } else {
        Err(QueueError::Status(
            "The transfer queue is not available.".to_owned(),
        ))
    }
}

/// What Retry says after a lock when the password was typed into Files.
pub const TYPED_GONE_TEXT: &str = "Enter the password for this host in Files, then retry.";

/// Gives `job`, a copy of an ended one, its login again: the ended one's may be out of date (a
/// new master password) or forgotten ([`forget_job`]). `typed`: the passwords typed into Files
/// since the last lock, by machine; one of these replaces a forgotten one before the saved one does.
pub(super) fn login_again(
    cfg: &Value,
    typed: &HashMap<String, Secret>,
    job: &mut TransferJob,
    meta: &Meta,
    key: Option<&Secret>,
) -> Result<(), String> {
    if job.on_computer.is_some() {
        return Ok(());
    }
    let env = |conn: &Value, gone: bool| {
        let again = typed.get(&login_key(conn)).filter(|_| gone);
        let conn = &match again {
            Some(pw) => typed_login(cfg, conn, &String::from_utf8_lossy(pw.expose())),
            None => conn.clone(),
        };
        let revealed = reveal_with_key(cfg, conn, key)?;
        if gone && !revealed.get("password").is_some_and(truthy) {
            return Err(TYPED_GONE_TEXT.to_owned());
        }
        ssh_password_env(&revealed).map_err(|e| e.to_string())
    };
    job.env = env(&meta.conn, meta.password_gone[0])?;
    if let (Some(relay), Some(conn)) = (&mut job.relay, &meta.conn_b) {
        relay.upload.env = env(conn, meta.password_gone[1])?;
    }
    Ok(())
}

/// The saved passwords are locked: ended jobs keep none, the others lose theirs when they end.
pub(super) fn forget_ended(queue: &mut TransferQueue, metas: &mut HashMap<u64, Meta>) {
    for (id, meta) in metas {
        match queue.get_mut(*id) {
            Some(job) if job.state.finished() => forget_job(job, meta),
            _ => meta.forget_at_end = true,
        }
    }
}

/// An ended job without its passwords ([`login_again`] reads them again).
pub(super) fn forget_job(job: &mut TransferJob, meta: &mut Meta) {
    job.forget_env();
    meta.password_gone[0] |= vault::forget_plain_password(&mut meta.conn);
    if let Some(conn) = &mut meta.conn_b {
        meta.password_gone[1] |= vault::forget_plain_password(conn);
    }
}

/// One item of a host-to-host relay (Commander C4.2): download `source` from host A into a
/// fresh private folder on this computer, then upload the copy from there into the target
/// folder on host B. Both connections stay in Rust (the second side's comes from the shared
/// registry), so no password or connection reaches QML or the job JSON.
pub struct RelayRequest<'a> {
    pub queue: &'a str,
    pub label_a: &'a str,
    pub label_b: &'a str,
    pub conn_a: &'a Value,
    pub conn_b: &'a Value,
    pub source: Vec<u8>,
    pub target_folder: Vec<u8>,
    pub name: Vec<u8>,
    pub is_dir: bool,
    pub moving: bool,
    pub owner: &'a str,
}

/// Builds the two legs of one relay item through the same scp path as [`queue_scp`] and hands
/// the download (with the upload and its folder in [`RelayPlan`]) to the queue as ONE job.
pub fn queue_relay(r: RelayRequest<'_>, app: &AppStateHandle) -> Result<(), QueueError> {
    for conn in [r.conn_a, r.conn_b] {
        termigator_core::remote::containers::host_only(conn, "Host-to-host relay")
            .map_err(QueueError::Warn)?;
    }
    check_relay_users(r.conn_a, r.conn_b).map_err(|e| QueueError::Warn(e.to_owned()))?;
    let (launch, revealed_a, revealed_b) = {
        let state = borrow_handle(app);
        if !state.transfer_queues.contains_key(r.queue) {
            return Err(QueueError::Status(
                "The transfer queue is not available.".to_owned(),
            ));
        }
        (
            section(&state.cfg, "launch").clone(),
            reveal_conn(&state.cfg, r.conn_a),
            reveal_conn(&state.cfg, r.conn_b),
        )
    };
    if !termigator_core::remote::commander::valid_name(&r.name) {
        return Err(QueueError::Warn(format!(
            "\"{}\" cannot be copied.",
            display_name(&r.name)
        )));
    }
    let revealed_a = revealed_a.map_err(|e| QueueError::Status(format!("{}: {e}", r.label_a)))?;
    let revealed_b = revealed_b.map_err(|e| QueueError::Status(format!("{}: {e}", r.label_b)))?;
    let dir = relay::new_relay_dir(&relay::relay_base());
    let local = dir.join(termigator_core::platform::os_str_from_bytes(&r.name));
    let (Some(local_str), Ok(source), Ok(folder)) = (
        local.to_str(),
        std::str::from_utf8(&r.source),
        std::str::from_utf8(&r.target_folder),
    ) else {
        return Err(QueueError::Warn(NON_UTF8_MSG.to_owned()));
    };
    let dl_argv = scp_argv(
        r.conn_a,
        &launch,
        &ScpTransfer {
            local_path: local_str,
            remote_path: source,
            upload: false,
            recursive: r.is_dir,
            preserve: false,
        },
    )
    .map_err(|e| {
        QueueError::Warn(if e.is_empty() {
            "Could not build the scp command.".to_owned()
        } else {
            e
        })
    })?;
    let dl_env = ssh_password_env(&revealed_a)
        .map_err(|e| QueueError::Status(format!("{}: {e}", r.label_a)))?;
    let up_argv = relay_upload_argv(
        r.conn_b,
        &launch,
        &ScpTransfer {
            local_path: local_str,
            remote_path: folder,
            upload: true,
            recursive: r.is_dir,
            preserve: false,
        },
    )
    .map_err(|e| {
        QueueError::Warn(if e.is_empty() {
            "Could not build the scp command.".to_owned()
        } else {
            e
        })
    })?;
    let up_env = ssh_password_env(&revealed_b)
        .map_err(|e| QueueError::Status(format!("{}: {e}", r.label_b)))?;
    if r.moving && !host_move::movable(&local, &r.source, false) {
        return Err(QueueError::Warn(
            "This name cannot be moved safely (spaces at its ends, a backslash or ~). Copy it instead."
                .to_owned(),
        ));
    }
    let moving = if r.moving {
        Some(
            host_move::remote_source(
                &RemoteOps {
                    conn: r.conn_a,
                    launch: &launch,
                    env: &ssh::Env::system(),
                },
                &r.source,
                &local,
            )
            .map_err(QueueError::Warn)?,
        )
    } else {
        None
    };
    let label = format!("{}: {} → {}", display_name(&r.name), r.label_a, r.label_b).into_bytes();
    let mut download = TransferJob::new(
        false,
        local.clone(),
        r.source.clone(),
        label.clone(),
        dl_argv.into_iter().map(String::into_bytes).collect(),
        dl_env,
    );
    download.moving = moving;
    let target = [r.target_folder.as_slice(), &r.name].concat();
    let mut upload = TransferJob::new(
        true,
        local,
        r.target_folder.clone(),
        label,
        up_argv.into_iter().map(String::into_bytes).collect(),
        up_env,
    );
    if r.is_dir {
        upload.links = Some(links_argv(r.conn_b, &launch, &target).map_err(QueueError::Warn)?);
    }
    download.relay = Some(Box::new(RelayPlan { upload, dir }));
    download.writes = vec![host_target(r.conn_b, &target)];
    let meta = Meta {
        conn: r.conn_a.clone(),
        conn_b: Some(r.conn_b.clone()),
        password_gone: [false; 2],
        forget_at_end: false,
        recursive: r.is_dir,
        purpose: String::new(),
        resume: false,
        owner: r.owner.to_owned(),
    };
    if enqueue(app, r.queue, download, meta) {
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

pub(super) fn check_relay_users(a: &Value, b: &Value) -> Result<(), &'static str> {
    if [a, b]
        .into_iter()
        .any(|conn| termigator_core::remote::as_user::active(conn).is_some())
    {
        Err("Files as another user cannot copy or move files between hosts.")
    } else {
        Ok(())
    }
}
