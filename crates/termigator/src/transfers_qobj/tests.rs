use std::collections::HashMap;
use std::ffi::OsString;
use termigator_core::config::doc::Value;
use termigator_core::remote::transfers::{JobState, RelayPlan, TransferJob, TransferQueue};
use termigator_core::vault::Secret;

use super::queue::{
    CHANGED_USER_TEXT, LOCKED_TEXT, Meta, TYPED_GONE_TEXT, forget_ended, forget_job, gate_argv,
    login_again, reveal_with_key, transfer_env,
};

#[test]
fn a_password_that_cannot_open_says_why() {
    let conn =
        termigator_core::config::doc::load("{host: h, password: 'enc:v2:AAAA'}").expect("yaml");
    assert_eq!(
        reveal_with_key(&Value::Null, &conn, None).err().as_deref(),
        Some(LOCKED_TEXT)
    );
    let wrong = Secret::new(vec![7; 32]);
    let e = reveal_with_key(&Value::Null, &conn, Some(&wrong))
        .err()
        .unwrap_or_default();
    assert!(e.starts_with("Cannot decrypt the saved password: "), "{e}");
    let plain = termigator_core::config::doc::load("{host: h, password: pw}").expect("yaml");
    assert!(reveal_with_key(&Value::Null, &plain, None).is_ok());
}

/// A Files panel keeps the user it was opened with: the credential's new password is not for it.
#[test]
fn a_credential_that_changed_user_releases_no_password() {
    let cfg =
        termigator_core::config::doc::load("{credentials: [{name: c1, user: new, password: pw}]}")
            .expect("yaml");
    let conn = |user: &str| {
        let text = format!("{{host: h, user: {user}, credential: c1}}");
        termigator_core::config::doc::load(&text).expect("yaml")
    };
    assert_eq!(
        reveal_with_key(&cfg, &conn("old"), None).err().as_deref(),
        Some(CHANGED_USER_TEXT)
    );
    assert!(reveal_with_key(&cfg, &conn("new"), None).is_ok());
}

/// The gate's environment (T6) is the process env without the secrets
/// (audit C-2): a job's `SSHPASS` never reaches the map, which exists only
/// for `ssh -G` / the probe.
#[test]
fn transfer_env_has_no_secrets() {
    let env = transfer_env(
        [
            (OsString::from("SSHPASS"), OsString::from("hunter2")),
            (
                OsString::from(termigator_core::proto::askpass::TOKEN_ENV),
                OsString::from("tok"),
            ),
            (OsString::from("PATH"), OsString::from("/usr/bin")),
        ]
        .into_iter(),
    );
    assert_eq!(
        env.into_keys().collect::<Vec<_>>(),
        [OsString::from("PATH")]
    );
}

/// The gate identity of a transfer (T6): the ssh command line the Files
/// builder produces for the same `conn`, running `true` on the target.
#[test]
fn gate_argv_names_the_target() {
    let conn = termigator_core::config::doc::load("{host: h.example, user: u}").expect("yaml");
    let launch = Value::Null;
    let argv = gate_argv(&conn, &launch).expect("ssh argv");
    assert!(
        argv.contains(&OsString::from("ssh")),
        "the gate identity is an ssh command line: {argv:?}"
    );
    assert_eq!(
        argv.last(),
        Some(&OsString::from("true")),
        "the remote command is the target: {argv:?}"
    );
    assert!(
        argv.iter()
            .any(|a| a.to_str().is_some_and(|t| t.contains("h.example"))),
        "the connection's host is the target: {argv:?}"
    );
}

/// Cancelling a waiting job withdraws its attempt (T8): the Supervisor
/// hears `AttemptWithdrawn` — the attempt never spawned, so there is no
/// `AttemptCancelled` and no exit.
#[test]
fn a_cancelled_waiting_job_is_withdrawn_not_cancelled() {
    use termigator_core::proc::supervisor::{SshClass, SupEvent, Supervisor};
    let sup = Supervisor::new();
    let rx = sup.take_receiver().expect("receiver");
    let attempt = sup.begin(SshClass::ControlPersist).expect("begins");
    sup.withdrawn(attempt);
    let events: Vec<SupEvent> = rx.try_iter().collect();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, SupEvent::AttemptWithdrawn { .. })),
        "{events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, SupEvent::AttemptCancelled { .. })),
        "cancel ≠ exit, and a withdrawal is not a cancel: {events:?}"
    );
}

/// A move's worker end to end (C2.3), with `cp` standing in for scp and `sh` for ssh: the
/// copy is made and the original goes; with a link inside, the copy is made and it stays.
#[cfg(unix)]
#[test]
fn a_move_copies_then_deletes_the_checked_original() {
    use std::fs;
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use termigator_core::proc::supervisor::Supervisor;
    use termigator_core::proc::transfer::Event;
    use termigator_core::remote::host_move::{MoveSource, check_script};

    let root = std::env::temp_dir().join(format!("tg-move-worker-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let run = |name: &str, remote: bool| -> (Vec<Event>, std::path::PathBuf, std::path::PathBuf) {
        let src = root.join(name);
        let dst = root.join(format!("{name}-copy"));
        fs::create_dir_all(src.join("d")).expect("src");
        fs::write(src.join("d/f"), "data").expect("file");
        if name.contains("link") {
            std::os::unix::fs::symlink("f", src.join("d/l")).expect("link");
        }
        let bytes = |p: &std::path::Path| p.as_os_str().as_encoded_bytes().to_vec();
        let job = TransferJob::new(
            !remote,
            src.clone(),
            bytes(&dst),
            b"x".to_vec(),
            vec![b"cp".to_vec(), b"-a".to_vec(), bytes(&src), bytes(&dst)],
            Vec::new(),
        );
        let source = if remote {
            MoveSource::Remote {
                check: Ok(vec![
                    b"sh".to_vec(),
                    b"-c".to_vec(),
                    check_script(&bytes(&src)).expect("script"),
                ]),
                delete: vec![b"rm".to_vec(), b"-rf".to_vec(), b"--".to_vec(), bytes(&src)],
                path: bytes(&src),
                local: dst.clone(),
            }
        } else {
            MoveSource::Local(src.clone())
        };
        let handle = super::jobs::start_move(job, None, source, Arc::new(Supervisor::new()));
        let mut events = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if let Ok(ev) = handle.events().recv_timeout(Duration::from_millis(100)) {
                let last = matches!(ev, Event::Done | Event::Failed { .. } | Event::Cancelled);
                events.push(ev);
                if last {
                    break;
                }
            }
        }
        (events, src, dst)
    };
    for remote in [false, true] {
        let (events, src, dst) = run(if remote { "r" } else { "l" }, remote);
        assert_eq!(events.last(), Some(&Event::Done), "{events:?}");
        assert!(!src.exists() && dst.join("d/f").exists(), "remote={remote}");
        let (events, src, dst) = run(if remote { "rlink" } else { "llink" }, remote);
        assert!(
            events.iter().any(|e| matches!(e, Event::Note { .. })),
            "{events:?}"
        );
        assert!(src.join("d/f").exists() && dst.join("d/f").exists());
    }
    let _ = fs::remove_dir_all(&root);
}

fn yaml(text: &str) -> Value {
    termigator_core::config::doc::load(text).expect("yaml")
}

/// An ended transfer of `conn` (and of `conn_b`, for host to host) as it was started: with its
/// password in the environment.
fn ended(conn: Value, conn_b: Option<Value>) -> (TransferJob, Meta) {
    let new = || {
        TransferJob::new(
            true,
            "/l".into(),
            b"/r".to_vec(),
            b"x".to_vec(),
            vec![b"true".to_vec()],
            vec![("OLD".to_owned(), Secret::new(b"old".to_vec()))],
        )
    };
    let mut job = new();
    if conn_b.is_some() {
        job.relay = Some(Box::new(RelayPlan {
            upload: new(),
            dir: "/d".into(),
        }));
    }
    let meta = Meta {
        conn,
        conn_b,
        password_gone: [false; 2],
        forget_at_end: false,
        recursive: false,
        purpose: String::new(),
        resume: false,
        owner: String::new(),
    };
    (job, meta)
}

fn upload_env(job: &TransferJob) -> &[(String, Secret)] {
    &job.relay.as_ref().expect("relay").upload.env
}

/// After a lock an ended job has no password; Retry reads both hosts' again, and says so when the
/// master password is needed first.
#[test]
fn retry_after_a_lock_reads_the_password_again() {
    let key = Secret::new(vec![7; 32]);
    let mut a = yaml("{label: a, host: a, user: u}");
    let mut b = yaml("{label: b, host: b, user: u}");
    for conn in [&mut a, &mut b] {
        let token = termigator_core::vault::seal_entry(&key, "pw", conn).expect("seal");
        *conn = termigator_core::remote::listing::with_typed_password(conn, &token);
    }
    let cfg = Value::Null;
    let (mut job, mut meta) = ended(a, Some(b));
    forget_job(&mut job, &mut meta);
    assert!(job.env.is_empty() && upload_env(&job).is_empty());
    assert_eq!(meta.password_gone, [false; 2], "a sealed one is not lost");
    assert_eq!(
        login_again(&cfg, &HashMap::new(), &mut job, &meta, None),
        Err(LOCKED_TEXT.to_owned())
    );
    login_again(&cfg, &HashMap::new(), &mut job, &meta, Some(&key)).expect("unlocked");
    assert!(!job.env.is_empty() && !upload_env(&job).is_empty());
}

/// A new master password: the job's own copy of the token does not open any more, its entry does.
#[test]
fn retry_after_a_new_master_password_uses_the_current_entry() {
    let conn = yaml("{label: a, host: a, user: u}");
    let sealed = |key: &Secret| {
        let token = termigator_core::vault::seal_entry(key, "pw", &conn).expect("seal");
        termigator_core::remote::listing::with_typed_password(&conn, &token)
    };
    let (old, new) = (Secret::new(vec![7; 32]), Secret::new(vec![8; 32]));
    let mut cfg = yaml("{connections: []}");
    if let Value::Map(pairs) = &mut cfg {
        pairs[0].1 = Value::Seq(vec![sealed(&new)]);
    }
    let (mut job, meta) = ended(sealed(&old), None);
    login_again(&cfg, &HashMap::new(), &mut job, &meta, Some(&new)).expect("the current entry");
    assert!(job.env.iter().all(|(name, _)| name != "OLD") && !job.env.is_empty());
}

/// A password typed into Files is gone from an ended job after a lock; Retry asks for it there
/// instead of starting without one. A host that logs in with a key goes on.
#[test]
fn a_typed_password_does_not_survive_in_a_finished_job() {
    let cfg = Value::Null;
    let (mut job, mut meta) = ended(yaml("{host: h, user: u, password: typed}"), None);
    login_again(&cfg, &HashMap::new(), &mut job, &meta, None).expect("before a lock");
    forget_job(&mut job, &mut meta);
    assert!(job.env.is_empty());
    assert!(!format!("{:?}", meta.conn).contains("typed"));
    assert_eq!(
        login_again(&cfg, &HashMap::new(), &mut job, &meta, None),
        Err(TYPED_GONE_TEXT.to_owned())
    );
    // Typed into Files again: it goes before a saved one, which may be wrong.
    let mut wrong = yaml("{connections: []}");
    if let Value::Map(pairs) = &mut wrong {
        pairs[0].1 = Value::Seq(vec![yaml("{host: h, user: u, password: wrong}")]);
    }
    let machine = termigator_core::remote::listing::machine_key(&meta.conn);
    let again = HashMap::from([(machine, Secret::new(b"again".to_vec()))]);
    login_again(&wrong, &again, &mut job, &meta, None).expect("typed again");
    #[cfg(target_os = "linux")]
    assert!(
        job.env.iter().any(|(_, v)| v.expose() == b"again"),
        "SSHPASS of the typed password"
    );
    let (mut job, mut meta) = ended(yaml("{host: h, user: u}"), None);
    forget_job(&mut job, &mut meta);
    assert_eq!(
        login_again(&cfg, &HashMap::new(), &mut job, &meta, None),
        Ok(())
    );
}

/// A lock takes the passwords of the ended jobs only; one that waits or runs keeps its login and
/// loses it when it ends.
#[test]
fn a_locked_vault_leaves_no_password_in_finished_jobs() {
    let mut queue = TransferQueue::default();
    let mut metas = HashMap::new();
    let mut add = |state| {
        let (job, meta) = ended(yaml("{host: h, user: u, password: typed}"), None);
        let id = queue.add(job);
        queue.get_mut(id).expect("job").state = state;
        metas.insert(id, meta);
        id
    };
    let [failed, queued, running] =
        [JobState::Failed, JobState::Queued, JobState::Running].map(&mut add);
    forget_ended(&mut queue, &mut metas);
    let has = |queue: &TransferQueue, id| !queue.get(id).expect("job").env.is_empty();
    assert!(!has(&queue, failed) && !metas[&failed].forget_at_end);
    assert!(has(&queue, queued) && has(&queue, running) && metas[&running].forget_at_end);
    assert!(metas[&running].conn.get("password").is_some());
    queue.get_mut(running).expect("job").state = JobState::Done;
    forget_ended(&mut queue, &mut metas);
    assert!(!has(&queue, running) && metas[&running].conn.get("password").is_none());
}
