//! The experimental Files shell as another user, against a stand-in for `ssh -tt host 'sudo su -
//! func'`: a script that asks for a password like sudo, then becomes a shell.
#![cfg(unix)]
#![allow(clippy::unwrap_used)]

use std::{collections::BTreeMap, ffi::OsString, fs, path::PathBuf};

use termigator_core::{
    remote::as_user::{Shell, Step, announced},
    vault::Secret,
};

const SUDO: &str = "printf 'motd\\n[sudo] password for alice: '; read p; \
while [ \"$p\" != secret ]; do printf 'Sorry, try again.\\n[sudo] password for alice: '; read p || exit 1; done; \
printf '\\nfunc$ '; exec sh";

fn home(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("termigator-as-user-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

/// `script` behind the line the server prints once the login is over, as `as_user_argv` sends it.
fn after_login(script: &str) -> OsString {
    String::from_utf8(announced(script.as_bytes()))
        .unwrap()
        .into()
}

fn shell(script: &str, home: &std::path::Path) -> Shell {
    login(after_login(script), home)
}

/// `script` is everything the stand-in does, the login included.
fn login(script: OsString, home: &std::path::Path) -> Shell {
    let env: BTreeMap<OsString, OsString> = [
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("HOME".into(), home.as_os_str().to_owned()),
    ]
    .into();
    Shell::spawn(&["sh".into(), "-c".into(), script], env, None).unwrap()
}

fn run(sh: &Shell, script: &str, stdin: Option<&[u8]>) -> termigator_core::remote::as_user::Reply {
    sh.exec(script.as_bytes(), stdin, &|| false, &mut |_| {})
        .unwrap()
}

/// sudo-rs (Ubuntu 25.10+) echoes a `*` per typed character and judges only after a delay: the
/// stars are not the answer, or the setup lines would be taken as more password attempts.
#[test]
fn password_feedback_is_not_an_answer() {
    let h = home("stars");
    let sh = shell(
        "printf 'Password: '; read p; while [ \"$p\" != secret ]; do printf '*****\\n'; sleep 2; \
         printf 'Authentication failed, try again.\\nPassword: '; read p || exit 1; done; \
         printf '******\\n'; sleep 2; printf 'func$ '; exec sh",
        &h,
    );
    assert_eq!(sh.settle(), Step::Password("Password:".into()));
    assert_eq!(
        sh.answer(&Secret::new(b"wrong".to_vec())),
        Step::Password("Authentication failed, try again.\nPassword:".into())
    );
    assert!(matches!(
        sh.answer(&Secret::new(b"secret".to_vec())),
        Step::Ready(_)
    ));
    assert_eq!(run(&sh, "echo ok", None).stdout, b"ok\n");
    sh.stop();
    let _ = fs::remove_dir_all(&h);
}

/// Nothing may be typed before the question, or it counts as a wrong password: not while a slow
/// login follows the server's banner, and not while sudo itself is slow to ask.
#[test]
fn a_late_question_is_still_asked() {
    let sudo = after_login(SUDO).into_string().unwrap();
    let scripts = [
        format!("echo 'Authorized users only.' >&2; sleep 3; {sudo}"),
        format!("sleep 10; {sudo}"),
        after_login(&format!("sleep 10; {SUDO}"))
            .into_string()
            .unwrap(),
    ];
    std::thread::scope(|s| {
        for (i, script) in scripts.into_iter().enumerate() {
            s.spawn(move || {
                let h = home(&format!("late-{i}"));
                let sh = login(script.clone().into(), &h);
                assert_eq!(
                    sh.settle(),
                    Step::Password("motd\n[sudo] password for alice:".into()),
                    "{script}"
                );
                assert!(matches!(
                    sh.answer(&Secret::new(b"secret".to_vec())),
                    Step::Ready(_)
                ));
                sh.stop();
                let _ = fs::remove_dir_all(&h);
            });
        }
    });
}

/// A login that fails says why, in the server's words only.
#[test]
fn an_end_before_or_after_the_login_shows_the_servers_words() {
    let h = home("ended");
    let refused = login("echo 'Permission denied.' >&2; exit 255".into(), &h);
    // `-tt` sends both streams of the command down one pipe, in order; two pipes here would race.
    let gone = shell("echo 'sudo: a terminal is required'; exit 1", &h);
    for (sh, words) in [
        (refused, "Permission denied."),
        (gone, "sudo: a terminal is required"),
    ] {
        assert_eq!(
            sh.settle(),
            Step::Failed(format!("The connection ended: {words}"))
        );
    }
    let _ = fs::remove_dir_all(&h);
}

#[test]
fn password_then_requests() {
    let h = home("pw");
    let sh = shell(SUDO, &h);
    assert_eq!(
        sh.settle(),
        Step::Password("motd\n[sudo] password for alice:".into())
    );
    assert_eq!(
        sh.answer(&Secret::new(b"nope".to_vec())),
        Step::Password("Sorry, try again.\n[sudo] password for alice:".into())
    );
    let me = String::from_utf8(
        std::process::Command::new("id")
            .arg("-un")
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert_eq!(
        sh.answer(&Secret::new(b"secret".to_vec())),
        Step::Ready(me.trim().to_owned())
    );
    assert_eq!(sh.user(), me.trim());

    let r = run(&sh, "pwd; echo err >&2; exit 3", None);
    assert_eq!(r.rc, 3);
    assert_eq!(
        String::from_utf8_lossy(&r.stdout).trim(),
        h.to_string_lossy()
    );
    assert_eq!(r.stderr, b"err\n");

    // Binary stdin and stdout, larger than one line; progress reaches the size.
    let data: Vec<u8> = (0..50_000u32).map(|i| (i % 256) as u8).collect();
    let mut seen = 0;
    let up = sh
        .exec(b"cat > blob", Some(&data), &|| false, &mut |n| seen = n)
        .unwrap();
    assert_eq!((up.rc, seen), (0, data.len() as u64));
    assert_eq!(fs::read(h.join("blob")).unwrap(), data);
    assert_eq!(run(&sh, "cat blob", None).stdout, data);

    // A script longer than one line, with quotes of both kinds.
    let long = format!("printf '%s' \"{}\" 'it'\"'\"'s'", "x".repeat(5000));
    assert_eq!(
        run(&sh, &long, None).stdout,
        format!("{}it's", "x".repeat(5000)).into_bytes()
    );

    // A cancelled upload never runs its command; the shell goes on.
    let gone = sh.exec(b"cat > cancelled", Some(&data), &|| true, &mut |_| {});
    assert_eq!(gone, Err("Cancelled.".to_owned()));
    assert!(!h.join("cancelled").exists());
    assert_eq!(run(&sh, "echo after", None).stdout, b"after\n");

    // Its private directory goes away with it.
    let tmp = String::from_utf8(run(&sh, "dirname \"$0\"", None).stdout).unwrap();
    let tmp = PathBuf::from(tmp.trim());
    assert!(tmp.is_dir(), "{tmp:?}");
    sh.stop();
    assert!(sh.is_dead());
    assert!(sh.exec(b"true", None, &|| false, &mut |_| {}).is_err());
    for _ in 0..50 {
        if !tmp.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(!tmp.exists(), "{tmp:?} left behind");
    let _ = fs::remove_dir_all(&h);
}

#[test]
fn no_password_and_failures() {
    let h = home("nopw");
    let sh = shell("printf 'func$ '; exec sh", &h);
    assert!(matches!(sh.settle(), Step::Ready(_)));
    assert_eq!(run(&sh, "echo ok", None).stdout, b"ok\n");
    drop(sh);

    // sudo gives up after the attempts: the reason is shown.
    let sh = shell(
        "printf '[sudo] password for alice: '; read p; echo 'sudo: 1 incorrect password attempt'; exit 1",
        &h,
    );
    assert!(matches!(sh.settle(), Step::Password(_)));
    let Step::Failed(why) = sh.answer(&Secret::new(b"x".to_vec())) else {
        panic!("not failed")
    };
    assert!(
        why.starts_with("The connection ended: ")
            && why.ends_with("sudo: 1 incorrect password attempt"),
        "{why}"
    );
    let _ = fs::remove_dir_all(&h);
}

/// Through a real terminal (`script` gives the pty `ssh -tt` would): echo is on until the shell
/// turns it off, line ends come back as CR LF, and the new user's shell is an interactive bash
/// with readline and a coloured prompt.
#[test]
#[cfg(target_os = "linux")]
fn through_a_terminal() {
    if std::process::Command::new("script")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("skipped: no `script`");
        return;
    }
    let h = home("pty");
    let inner = "printf 'motd\\n[sudo] password for alice: '; stty -echo; read p; stty echo; echo; \
                 [ \"$p\" = secret ] || exit 1; \
                 PS1='\\[\\e[32m\\]func@box\\[\\e[0m\\]:\\w\\$ ' exec bash --norc --noprofile -i";
    let env: BTreeMap<OsString, OsString> = [
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("HOME".into(), h.clone().into_os_string()),
        ("TERM".into(), "xterm-256color".into()),
    ]
    .into();
    let sh = Shell::spawn(
        &[
            "script".into(),
            "-qfec".into(),
            after_login(inner),
            "/dev/null".into(),
        ],
        env,
        None,
    )
    .unwrap();
    assert_eq!(
        sh.settle(),
        Step::Password("motd\n[sudo] password for alice:".into())
    );
    assert!(matches!(
        sh.answer(&Secret::new(b"secret".to_vec())),
        Step::Ready(_)
    ));
    let data: Vec<u8> = (0..20_000u32).map(|i| (i * 7 % 256) as u8).collect();
    assert_eq!(
        run(&sh, "cat > blob; wc -c < blob", Some(&data)).stdout,
        b"20000\n"
    );
    assert_eq!(run(&sh, "cat blob", None).stdout, data);
    let r = run(&sh, "echo out; echo err >&2; false", None);
    assert_eq!(
        (r.rc, r.stdout.as_slice(), r.stderr.as_slice()),
        (1, &b"out\n"[..], &b"err\n"[..])
    );
    sh.stop();
    let _ = fs::remove_dir_all(&h);
}

/// The transfer queue's path: one file up and down, folders refused, the server's error kept,
/// and a cancelled job ends as cancelled.
#[test]
fn transfers_through_the_shell() {
    use termigator_core::{
        proc::transfer::{Event, start_in_process},
        remote::as_user::transfer,
    };
    let h = home("xfer");
    let sh = std::sync::Arc::new(shell("printf 'func$ '; exec sh", &h));
    assert!(matches!(sh.settle(), Step::Ready(_)));
    let src = h.join("src.bin");
    let data: Vec<u8> = (0..70_000u32).map(|i| (i % 251) as u8).collect();
    fs::write(&src, &data).unwrap();
    let mut events = Vec::new();
    transfer(&sh, true, false, &src, b"up.bin", &|| false, &mut |e| {
        events.push(e)
    })
    .unwrap();
    assert_eq!(fs::read(h.join("up.bin")).unwrap(), data);
    assert!(
        matches!(events.last(), Some(Event::Progress { percent: 100, .. })),
        "{events:?}"
    );
    // Into a folder (`dir/`), and down into a folder: the file keeps its name.
    fs::create_dir_all(h.join("in")).unwrap();
    transfer(&sh, true, false, &src, b"in/", &|| false, &mut |_| {}).unwrap();
    assert_eq!(fs::read(h.join("in/src.bin")).unwrap(), data);
    fs::create_dir_all(h.join("down")).unwrap();
    transfer(
        &sh,
        false,
        false,
        &h.join("down"),
        b"in/src.bin",
        &|| false,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(fs::read(h.join("down/src.bin")).unwrap(), data);
    let back = h.join("back.bin");
    transfer(&sh, false, false, &back, b"up.bin", &|| false, &mut |_| {}).unwrap();
    assert_eq!(fs::read(&back).unwrap(), data);
    let missing = transfer(&sh, false, false, &back, b"nope", &|| false, &mut |_| {});
    assert!(
        missing
            .as_ref()
            .is_err_and(|e| e.contains("nope") && !e.contains("/c: line")),
        "{missing:?}"
    );
    assert!(transfer(&sh, true, false, &h, b"dir", &|| false, &mut |_| {}).is_err());
    assert!(transfer(&sh, false, true, &back, b"x", &|| false, &mut |_| {}).is_err());

    let shell2 = std::sync::Arc::clone(&sh);
    let src2 = src.clone();
    let job = start_in_process(move |cancelled, report| {
        transfer(
            &shell2,
            true,
            false,
            &src2,
            b"cancelled.bin",
            cancelled,
            report,
        )
    });
    job.cancel();
    let last = job.events().iter().last();
    assert_eq!(last, Some(Event::Cancelled));
    let _ = fs::remove_dir_all(&h);
}

/// Over the limit nothing is read or written: the file already there stays.
#[test]
fn a_file_too_large_is_refused_before_anything_is_written() {
    use termigator_core::remote::as_user::transfer;
    let h = home("large");
    let sh = shell("printf 'func$ '; exec sh", &h);
    assert!(matches!(sh.settle(), Step::Ready(_)));
    // Sparse: 513 MiB without the disk space.
    let big = h.join("big");
    fs::File::create(&big)
        .unwrap()
        .set_len(513 * 1024 * 1024)
        .unwrap();
    let kept = h.join("kept");
    fs::write(&kept, "mine").unwrap();
    for (upload, local, remote) in [(true, &big, b"kept".as_slice()), (false, &kept, b"big")] {
        let error = transfer(&sh, upload, false, local, remote, &|| false, &mut |_| {});
        assert_eq!(
            error,
            Err("Too large for the experimental mode (512 MiB).".to_owned())
        );
        assert_eq!(fs::read_to_string(&kept).unwrap(), "mine");
    }
    sh.stop();
    let _ = fs::remove_dir_all(&h);
}

/// su / sudo may kill the shell before its exit trap runs: a new shell removes the user's old
/// directories, and a session whose directory went away makes it again.
#[test]
fn old_directories_are_cleaned_up() {
    let h = home("clean");
    let tmp = h.join("tmp");
    let (old, fresh) = (
        tmp.join("termigator-files.old"),
        tmp.join("termigator-files.new"),
    );
    fs::create_dir_all(&old).unwrap();
    fs::create_dir_all(&fresh).unwrap();
    // Not `touch -d`: BSD touch (macOS) has no relative dates.
    let three_hours_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 3600);
    fs::File::open(&old)
        .unwrap()
        .set_modified(three_hours_ago)
        .unwrap();
    let env: BTreeMap<OsString, OsString> = [
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("HOME".into(), h.as_os_str().to_owned()),
        ("TMPDIR".into(), tmp.as_os_str().to_owned()),
    ]
    .into();
    let sh = Shell::spawn(
        &[
            "sh".into(),
            "-c".into(),
            after_login("printf 'func$ '; exec sh"),
        ],
        env,
        None,
    )
    .unwrap();
    assert!(matches!(sh.settle(), Step::Ready(_)));
    assert!(!old.exists() && fresh.exists());
    let mine = String::from_utf8(run(&sh, "dirname \"$0\"", None).stdout).unwrap();
    let mine = PathBuf::from(mine.trim());
    assert!(mine.starts_with(&tmp) && mine.to_string_lossy().contains("termigator-files."));
    fs::remove_dir_all(&mine).unwrap();
    assert_eq!(run(&sh, "echo still", None).stdout, b"still\n");
    sh.stop();
    let _ = fs::remove_dir_all(&h);
}

// ---- Stage 2.1g: the shell's process under the Supervisor -----------------------------------

use std::sync::mpsc::Receiver;
use termigator_core::{
    config::doc,
    proc::supervisor::{Observed, SshClass, SupEvent, Supervised, Supervisor},
};

fn drain(rx: &Receiver<SupEvent>) -> Vec<SupEvent> {
    rx.try_iter().collect()
}

/// The registry tests share the process-wide registry: `stop_all` in one test must not
/// empty another test's entry.
fn registry_test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A shell whose process is tracked by a fresh [`Supervisor`]; the receiver returns every
/// event the shell reported so far.
fn supervised(script: &str, home: &std::path::Path) -> (Shell, Receiver<SupEvent>) {
    let sup = Supervisor::new();
    let rx = sup.take_receiver().expect("one receiver");
    let attempt = sup
        .begin(SshClass::ControlPersist)
        .expect("not shutting down");
    let env: BTreeMap<OsString, OsString> = [
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("HOME".into(), home.as_os_str().to_owned()),
    ]
    .into();
    let shell = Shell::spawn(
        &["sh".into(), "-c".into(), script.into()],
        env,
        Some(Supervised {
            supervisor: std::sync::Arc::new(sup),
            attempt,
            observed: Observed::ControlPersistForeground,
        }),
    )
    .expect("spawn");
    (shell, rx)
}

/// (1) A spawn reports `AttemptSpawned` with the process's pid; stopping the live shell
/// signals `AttemptCancelled` first and then reports the one real `AttemptExited` from
/// the reap.
#[test]
fn spawn_reports_and_a_live_stop_cancels_then_exits() {
    let h = home("sup-live");
    let (sh, rx) = supervised("printf 'func$ '; exec sh", &h);
    let reported = drain(&rx);
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(
        matches!(
            reported.first(),
            Some(SupEvent::AttemptSpawned {
                observed_process_pid: Some(_),
                ..
            })
        ),
        "{reported:?}"
    );
    sh.stop();
    let reported = drain(&rx);
    let kinds = reported.iter().map(kind_of).collect::<Vec<_>>();
    assert_eq!(
        kinds,
        vec!["cancelled", "exited"],
        "cancel is the signal, the exit comes from the reap: {reported:?}"
    );
    let _ = fs::remove_dir_all(&h);
}

/// (2) A shell that ended on its own, then stopped: the real `AttemptExited` and no
/// `AttemptCancelled` — the process was not alive at entry.
#[test]
fn a_self_ended_shell_reports_only_the_exit() {
    let h = home("sup-gone");
    let (sh, rx) = supervised("exit 0", &h);
    for _ in 0..100 {
        if sh.is_dead() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(sh.is_dead(), "the shell did not end on its own");
    sh.stop();
    let reported = drain(&rx);
    let kinds = reported.iter().map(kind_of).collect::<Vec<_>>();
    assert_eq!(
        kinds,
        vec!["spawned", "exited"],
        "no cancel for a process that was not alive: {reported:?}"
    );
    let _ = fs::remove_dir_all(&h);
}

/// (3) `stop()` twice plus the `Drop` still report exactly one `AttemptExited`.
#[test]
fn repeated_stops_report_one_exit() {
    let h = home("sup-twice");
    let (sh, rx) = supervised("printf 'func$ '; exec sh", &h);
    sh.stop();
    sh.stop();
    drop(sh);
    let reported = drain(&rx);
    let exits = reported
        .iter()
        .filter(|e| matches!(e, SupEvent::AttemptExited { .. }))
        .count();
    assert_eq!(exits, 1, "exactly once: {reported:?}");
    assert!(
        !reported
            .iter()
            .any(|e| matches!(e, SupEvent::AttemptSpawnFailed { .. })),
        "{reported:?}"
    );
    let _ = fs::remove_dir_all(&h);
}

/// (4) A program that cannot start reports `AttemptSpawnFailed`, not a spawn.
#[test]
fn a_failed_start_reports_spawn_failed() {
    let h = home("sup-fail");
    let sup = Supervisor::new();
    let rx = sup.take_receiver().expect("one receiver");
    let attempt = sup
        .begin(SshClass::ControlPersist)
        .expect("not shutting down");
    let e = Shell::spawn(
        &["/nonexistent/termigator-as-user-nope".into()],
        BTreeMap::new(),
        Some(Supervised {
            supervisor: std::sync::Arc::new(sup),
            attempt,
            observed: Observed::ControlPersistForeground,
        }),
    )
    .expect_err("missing binary");
    assert!(e.contains("Could not start"), "{e}");
    let reported = drain(&rx);
    let kinds = reported.iter().map(kind_of).collect::<Vec<_>>();
    assert_eq!(kinds, vec!["spawn_failed"], "{reported:?}");
    let _ = fs::remove_dir_all(&h);
}

/// (5) `stop_all()` empties the registry (a registered shell is no longer active) and
/// synchronously reports the shells' real exits to the Supervisor (U5).
#[test]
fn stop_all_empties_the_registry_and_reports_the_exits() {
    let _registry = registry_test_lock();
    let h = home("sup-all");
    let conn =
        doc::load("{host: h.invalid, files_switch_command: 'sudo su - func'}").expect("yaml");
    let (sh, rx) = supervised("printf 'func$ '; exec sh", &h);
    termigator_core::remote::as_user::register(&conn, std::sync::Arc::new(sh));
    assert!(
        termigator_core::remote::as_user::active(&conn).is_some(),
        "the registered shell is active"
    );
    termigator_core::remote::as_user::stop_all();
    assert!(
        termigator_core::remote::as_user::active(&conn).is_none(),
        "ACTIVE is emptied by stop_all()"
    );
    let reported = drain(&rx);
    let kinds = reported.iter().map(kind_of).collect::<Vec<_>>();
    assert_eq!(
        kinds,
        vec!["spawned", "cancelled", "exited"],
        "stop_all stops the live shells: {reported:?}"
    );
    let _ = fs::remove_dir_all(&h);
}

/// Two users of one shell: releasing one keeps it alive, releasing the last ends it.
#[test]
fn the_last_release_ends_the_shell() {
    let _registry = registry_test_lock();
    let h = home("users-release");
    let conn =
        doc::load("{host: users1.invalid, files_switch_command: 'sudo su - func'}").expect("yaml");
    let (sh, _rx) = supervised("printf 'func$ '; exec sh", &h);
    let sh = std::sync::Arc::new(sh);
    termigator_core::remote::as_user::register(&conn, std::sync::Arc::clone(&sh));
    let a = termigator_core::remote::as_user::acquire(&conn).expect("first");
    let b = termigator_core::remote::as_user::acquire(&conn).expect("second");
    termigator_core::remote::as_user::release(&a);
    assert!(
        termigator_core::remote::as_user::active(&conn).is_some(),
        "one user still holds the shell"
    );
    termigator_core::remote::as_user::release(&b);
    assert!(
        termigator_core::remote::as_user::active(&conn).is_none(),
        "the last release ends the shell"
    );
    for _ in 0..100 {
        if sh.is_dead() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(sh.is_dead(), "the released shell ends in the background");
    let _ = fs::remove_dir_all(&h);
}

/// Explicit Stop ends the shell at once, even with users still holding it.
#[test]
fn stop_ends_the_shell_even_with_users() {
    let _registry = registry_test_lock();
    let h = home("users-stop");
    let conn =
        doc::load("{host: users2.invalid, files_switch_command: 'sudo su - func'}").expect("yaml");
    let (sh, _rx) = supervised("printf 'func$ '; exec sh", &h);
    let sh = std::sync::Arc::new(sh);
    termigator_core::remote::as_user::register(&conn, std::sync::Arc::clone(&sh));
    let a = termigator_core::remote::as_user::acquire(&conn).expect("first");
    let b = termigator_core::remote::as_user::acquire(&conn).expect("second");
    termigator_core::remote::as_user::stop(&conn);
    assert!(termigator_core::remote::as_user::active(&conn).is_none());
    for _ in 0..100 {
        if sh.is_dead() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(sh.is_dead(), "Stop ends the shell with users");
    termigator_core::remote::as_user::release(&a);
    termigator_core::remote::as_user::release(&b);
    assert!(termigator_core::remote::as_user::active(&conn).is_none());
    // A holder of the stopped shell releasing late must not touch a new shell for the host.
    let (sh2, _rx2) = supervised("printf 'func$ '; exec sh", &h);
    let sh2 = std::sync::Arc::new(sh2);
    termigator_core::remote::as_user::register(&conn, std::sync::Arc::clone(&sh2));
    let c = termigator_core::remote::as_user::acquire(&conn).expect("new shell");
    termigator_core::remote::as_user::release(&a);
    assert!(
        termigator_core::remote::as_user::active(&conn).is_some(),
        "a stale release ended the new shell"
    );
    termigator_core::remote::as_user::release(&c);
    assert!(termigator_core::remote::as_user::active(&conn).is_none());
    let _ = fs::remove_dir_all(&h);
}

/// A transfer's hold keeps the shell alive after the panel releases it.
#[test]
fn a_transfer_hold_keeps_the_shell_until_it_ends() {
    let _registry = registry_test_lock();
    let h = home("users-hold");
    let conn =
        doc::load("{host: users3.invalid, files_switch_command: 'sudo su - func'}").expect("yaml");
    let (sh, _rx) = supervised("printf 'func$ '; exec sh", &h);
    let sh = std::sync::Arc::new(sh);
    termigator_core::remote::as_user::register(&conn, std::sync::Arc::clone(&sh));
    let panel = termigator_core::remote::as_user::acquire(&conn).expect("panel");
    let held = termigator_core::remote::as_user::hold(&conn).expect("live shell");
    termigator_core::remote::as_user::release(&panel);
    assert!(
        termigator_core::remote::as_user::active(&conn).is_some(),
        "the transfer still holds the shell"
    );
    drop(held);
    assert!(
        termigator_core::remote::as_user::active(&conn).is_none(),
        "the last user ends the shell"
    );
    for _ in 0..100 {
        if sh.is_dead() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(sh.is_dead(), "the shell ends after the transfer");
    let _ = fs::remove_dir_all(&h);
}

fn kind_of(event: &SupEvent) -> &'static str {
    match event {
        SupEvent::AttemptSpawned { .. } => "spawned",
        SupEvent::AttemptSpawnFailed { .. } => "spawn_failed",
        SupEvent::AttemptCancelled { .. } => "cancelled",
        SupEvent::AttemptWithdrawn { .. } => "withdrawn",
        SupEvent::AttemptExited { .. } => "exited",
        SupEvent::AttemptUnresolved { .. } => "unresolved",
    }
}

/// (6) A shell stopped in the background (`stop`, the panel's Stop) is still ended when the
/// app quits right after: `stop_all()` waits for the stopping thread, so the shell's exit is
/// reported before it returns (E2E found the `ssh -tt` outliving the app otherwise).
#[test]
fn stop_all_waits_for_a_shell_being_stopped() {
    let _registry = registry_test_lock();
    let h = home("sup-stopping");
    let conn =
        doc::load("{host: h2.invalid, files_switch_command: 'sudo su - pfunc'}").expect("yaml");
    // Ignores EOF on stdin (like `ssh -tt`): only the kill after the grace period ends it.
    let (sh, rx) = supervised("trap '' HUP; while :; do sleep 1; done", &h);
    termigator_core::remote::as_user::register(&conn, std::sync::Arc::new(sh));
    termigator_core::remote::as_user::stop(&conn);
    termigator_core::remote::as_user::stop_all();
    let kinds = drain(&rx).iter().map(kind_of).collect::<Vec<_>>();
    assert_eq!(
        kinds,
        vec!["spawned", "cancelled", "exited"],
        "the stop finished before stop_all returned"
    );
    let _ = fs::remove_dir_all(&h);
}

// ---- the resource footer's shell (`remote::footer_shell`)

use termigator_core::remote::footer_shell;

/// Asks for `key`'s footer shell until it is there or `secs` passed; every start appends a line to
/// `<h>/starts` and then runs `script`.
fn footer(
    key: &str,
    h: &std::path::Path,
    script: &str,
    secs: u64,
) -> Option<std::sync::Arc<Shell>> {
    let script = format!("echo x >> '{}'; {script}", h.join("starts").display());
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    while std::time::Instant::now() < end {
        let got = footer_shell::shell(key, || {
            let env = [("PATH".into(), "/usr/bin:/bin".into())].into();
            let argv = ["sh".into(), "-c".into(), after_login(&script)];
            Some(Shell::spawn(&argv, env, None))
        });
        if got.is_some() {
            return got;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    None
}

fn starts(h: &std::path::Path) -> usize {
    fs::read_to_string(h.join("starts")).map_or(0, |s| s.lines().count())
}

/// A stand-in that logs in. `TG_PID` is the connection's own shell (every `exec` keeps it): `$PPID`
/// of a request is a subshell of it with macOS's `sh`.
const READY: &str = "export TG_PID=$$; printf '$ '; exec sh";

fn wait_dead(shell: &Shell) -> bool {
    (0..100).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(50));
        shell.is_dead()
    })
}

/// Nobody logged in: no start. A failed login or a password question: one attempt, then silence
/// until the last session is gone. A dropped connection waits for a new session.
#[test]
fn the_footer_tries_once_per_session() {
    let _registry = registry_test_lock();
    let h = home("footer-once");
    let key = "u@footer-once:22";
    assert!(footer(key, &h, "exec sh", 1).is_none());
    assert_eq!(starts(&h), 0, "no session, no login");

    let first = footer_shell::hold(key.to_owned());
    assert!(footer(key, &h, "echo 'Permission denied' >&2; exit 255", 3).is_none());
    assert_eq!(starts(&h), 1, "a failed login is not repeated");
    let second = footer_shell::hold(key.to_owned());
    assert!(footer(key, &h, "printf 'Password: '; read p", 3).is_none());
    assert_eq!(starts(&h), 1, "nor by the next tab");
    drop((first, second));

    let asked = footer_shell::hold(key.to_owned());
    assert!(footer(key, &h, "printf 'Password: '; read p", 4).is_none());
    assert_eq!(starts(&h), 2, "a password question ends the attempt");
    drop(asked);

    let _again = footer_shell::hold(key.to_owned());
    let shell = footer(key, &h, READY, 10).expect("ready");
    assert_eq!(run(&shell, "echo ok", None).stdout, b"ok\n");
    // Dropped by the host: silence again.
    let _ = shell.exec(b"kill -9 $TG_PID", None, &|| false, &mut |_| {});
    assert!(wait_dead(&shell));
    assert!(footer(key, &h, READY, 4).is_none());
    assert_eq!(starts(&h), 3, "a dropped connection is not opened again");
    let _ = fs::remove_dir_all(&h);
}

/// A session that logs in again while the old connection is not yet seen to be dead still gets its
/// attempt once it is; one, not more.
#[test]
fn a_session_back_before_the_drop_is_seen_gets_its_try() {
    let _registry = registry_test_lock();
    let h = home("footer-back");
    let key = "u@footer-back:22";
    let script = READY;
    let _a = footer_shell::hold(key.to_owned());
    let mut shell = footer(key, &h, script, 10).expect("ready");
    let _b = footer_shell::hold(key.to_owned());
    for again in [true, false] {
        let _ = shell.exec(b"kill -9 $TG_PID", None, &|| false, &mut |_| {});
        assert!(wait_dead(&shell));
        match footer(key, &h, script, if again { 10 } else { 2 }) {
            Some(next) => shell = next,
            None => assert!(!again, "the new session's attempt was lost"),
        }
        assert_eq!(starts(&h), 2, "again: {again}");
    }
    let _ = fs::remove_dir_all(&h);
}

/// A locked vault ("not now") costs no attempt.
#[test]
fn a_footer_start_put_off_is_not_spent() {
    let _registry = registry_test_lock();
    let h = home("footer-locked");
    let key = "u@footer-locked:22";
    let _hold = footer_shell::hold(key.to_owned());
    assert!(footer_shell::shell(key, || None).is_none());
    assert!(footer(key, &h, READY, 10).is_some());
    let _ = fs::remove_dir_all(&h);
}

/// A request that comes before the footer's first read waits for the connection it opens; one with
/// no connection to come does not.
#[test]
fn an_early_request_waits_for_the_footer_to_connect() {
    let _registry = registry_test_lock();
    let h = home("footer-early");
    let key = "u@footer-early:22";
    let secs = std::time::Duration::from_secs;
    let hold = footer_shell::hold(key.to_owned());
    let early = std::thread::Builder::new()
        .spawn(move || footer_shell::wait_for_shell(key, secs(10)).is_some())
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(starts(&h), 0, "waiting starts nothing");
    assert!(footer(key, &h, READY, 10).is_some());
    assert!(early.join().unwrap());
    drop(hold);

    let _hold = footer_shell::hold(key.to_owned());
    assert!(footer(key, &h, "exit 255", 2).is_none());
    let start = std::time::Instant::now();
    assert!(footer_shell::wait_for_shell(key, secs(10)).is_none());
    assert!(
        start.elapsed() < secs(2),
        "a refused login is not waited for"
    );
    let _ = fs::remove_dir_all(&h);
}

/// Two sessions on one machine share one connection; the last one to end closes it, also while it
/// is still connecting, and so does the app's exit.
#[test]
fn sessions_share_the_footer_shell_and_the_last_ends_it() {
    let _registry = registry_test_lock();
    let h = home("footer-share");
    let key = "u@footer-share:22";
    let script = "printf '$ '; exec sh";
    let (a, b) = (
        footer_shell::hold(key.to_owned()),
        footer_shell::hold(key.to_owned()),
    );
    let shell = footer(key, &h, script, 10).expect("ready");
    drop(a);
    let same = footer(key, &h, script, 1).expect("still there");
    assert!(std::sync::Arc::ptr_eq(&shell, &same));
    assert_eq!(starts(&h), 1);
    drop(b);
    assert!(wait_dead(&shell), "the last session took it along");

    // Never answers and ignores the hang-up: only the kill ends it.
    let pid = h.join("pid");
    let stuck = format!(
        "echo $$ > '{}'; trap '' HUP; while :; do sleep 1; done",
        pid.display()
    );
    for quit in [false, true] {
        let _ = fs::remove_file(&pid);
        let hold = footer_shell::hold(key.to_owned());
        assert!(footer(key, &h, &stuck, 1).is_none());
        let running = fs::read_to_string(&pid).expect("started");
        if !quit {
            drop(hold);
        }
        termigator_core::remote::as_user::stop_all();
        let proc = PathBuf::from("/proc").join(running.trim());
        assert!(!proc.exists(), "left running (quit: {quit})");
    }
    let _ = fs::remove_dir_all(&h);
}

/// The footer turned off ends the connection; the session's hold lets it come back when on again.
#[test]
fn a_footer_turned_off_closes_its_connection() {
    let _registry = registry_test_lock();
    let h = home("footer-off");
    let key = "u@footer-off:22";
    let script = "printf '$ '; exec sh";
    let _hold = footer_shell::hold(key.to_owned());
    let shell = footer(key, &h, script, 10).expect("ready");
    footer_shell::close_all();
    assert!(wait_dead(&shell));
    assert_eq!(starts(&h), 1);
    assert!(footer(key, &h, script, 10).is_some(), "on again");
    let _ = fs::remove_dir_all(&h);
}

/// A server whose temporary folder takes no more than a few KiB per file (a full disk): the
/// request arrives short, but what is left of it is still valid base64.
const FULL_TMP: &str = "trap '' XFSZ; ulimit -f 8; printf 'func$ '; exec sh";

fn assert_no_space(r: &termigator_core::remote::as_user::Reply) {
    let err = String::from_utf8_lossy(&r.stderr);
    assert!(r.rc != 0 && err.contains("no space"), "rc {} {err}", r.rc);
}

#[test]
fn an_upload_into_a_full_temporary_folder_leaves_the_target_alone() {
    let h = home("full-upload");
    let sh = shell(FULL_TMP, &h);
    assert!(matches!(sh.settle(), Step::Ready(_)));
    let target = h.join("target");
    fs::write(&target, "old").unwrap();
    let script = format!("cat > {}", target.display());
    let r = run(&sh, &script, Some(&vec![b'x'; 100_000]));
    assert_no_space(&r);
    assert_eq!(fs::read_to_string(&target).unwrap(), "old");
    // The shell lives on, and what fits still works.
    assert_eq!(run(&sh, &script, Some(b"new")).rc, 0);
    assert_eq!(fs::read_to_string(&target).unwrap(), "new");
}

#[test]
fn a_command_that_did_not_fit_is_not_reported_as_done() {
    let h = home("full-script");
    let sh = shell(FULL_TMP, &h);
    assert!(matches!(sh.settle(), Step::Ready(_)));
    let marker = h.join("ran");
    let script = format!("touch {}\n{}", marker.display(), ":\n".repeat(20_000));
    assert_no_space(&run(&sh, &script, None));
    assert!(!marker.exists(), "a cut command ran");
}

/// A decoder that loses the end and says nothing: only the sizes show it.
#[test]
fn a_silently_short_request_is_not_run() {
    let h = home("short");
    let fake = h.join("base64");
    fs::write(
        &fake,
        "#!/bin/sh\nif [ \"$1\" = -d ]; then /usr/bin/base64 -d | head -c 5; else exec /usr/bin/base64 \"$@\"; fi\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let sh = shell(
        &format!(
            "PATH={}:$PATH; export PATH; printf 'func$ '; exec sh",
            h.display()
        ),
        &h,
    );
    assert!(matches!(sh.settle(), Step::Ready(_)));
    assert_no_space(&run(&sh, "echo a long enough command", None));
}
