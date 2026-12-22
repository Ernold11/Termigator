use std::ffi::OsString;
use termigator_core::config::doc::Value;
use termigator_core::vault::Secret;

use super::queue::{LOCKED_TEXT, gate_argv, reveal_with_key, transfer_env};

#[test]
fn a_password_that_cannot_open_says_why() {
    let conn =
        termigator_core::config::doc::load("{host: h, password: 'enc:v2:AAAA'}").expect("yaml");
    assert_eq!(
        reveal_with_key(&conn, &[], None).err().as_deref(),
        Some(LOCKED_TEXT)
    );
    let wrong = Secret::new(vec![7; 32]);
    let e = reveal_with_key(&conn, &[], Some(&wrong))
        .err()
        .unwrap_or_default();
    assert!(e.starts_with("Cannot decrypt the saved password: "), "{e}");
    let plain = termigator_core::config::doc::load("{host: h, password: pw}").expect("yaml");
    assert!(reveal_with_key(&plain, &[], None).is_ok());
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
    use termigator_core::remote::transfers::TransferJob;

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
