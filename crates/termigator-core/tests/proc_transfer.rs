//! Transfer workers with stub scp/sftp and, when available, the real binaries.
// Unix-only for now: uses modes, symlinks, sockets or sh stubs.
#![cfg(unix)]
mod live;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc::Receiver},
    time::{Duration, Instant},
};

use termigator_core::{
    config::doc::Value,
    proc::{
        supervisor::{AttemptId, Observed, SshClass, SupEvent, Supervisor},
        transfer::{
            Event, RESUME_RETRY_TEXT, ResumePlan, Supervised, TransferHandle, cancel_for_shutdown,
            start, start_resume,
        },
    },
    proto::{
        scp::{SftpResume, sftp_resume_argv_with},
        ssh::Env,
    },
    remote::{listing::RemoteOps, transfers::TransferJob},
};

/// Writing an executable and forking in a sibling test can give ETXTBSY; run one test at a time.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("termigator-r3-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).expect("mkdir");
    d
}

fn script(dir: &Path, name: &str, body: &str) {
    let p = dir.join(name);
    live::script(&p, &format!("#!/bin/sh\n{body}"));
}

fn job(argv: &[&str], path_dir: &Path) -> TransferJob {
    TransferJob::new(
        false,
        PathBuf::from("/l"),
        b"/r".to_vec(),
        b"x".to_vec(),
        argv.iter().map(|a| a.as_bytes().to_vec()).collect(),
        vec![(
            "PATH".to_owned(),
            termigator_core::vault::Secret::new(
                format!("{}:/usr/bin:/bin", path_dir.display()).into_bytes(),
            ),
        )],
    )
}

fn collect(h: &TransferHandle) -> Vec<Event> {
    let mut out = Vec::new();
    while let Ok(ev) = h.events().recv_timeout(Duration::from_secs(30)) {
        out.push(ev);
    }
    out
}

fn percents(evs: &[Event]) -> Vec<u8> {
    evs.iter()
        .filter_map(|e| match e {
            Event::Progress { percent, .. } => Some(*percent),
            _ => None,
        })
        .collect()
}

#[test]
fn shutdown_cancels_running_processes_before_returning_and_does_not_wait_when_idle() {
    let _g = serial();
    let d = tmp("shutdown");
    script(
        &d,
        "scp",
        "trap '' TERM\nprintf 'f  20%%  1KB  1KB/s  00:01 ETA\\r'\nexec sleep 5\n",
    );
    let (sup, first, rx) = supervisor_with_attempt();
    let second = sup.begin(SshClass::Helper).expect("second");
    let handles = [
        start(job(&["scp"], &d), Some(supervised(&sup, first))),
        start(job(&["scp"], &d), Some(supervised(&sup, second))),
    ];
    for h in &handles {
        assert!(matches!(
            h.events().recv_timeout(Duration::from_secs(2)),
            Ok(Event::Progress { .. })
        ));
    }
    let since = Instant::now();
    cancel_for_shutdown(handles.iter());
    assert!(since.elapsed() < Duration::from_secs(2));
    let events = sup_events(&rx);
    for id in [first, second] {
        assert!(events.iter().any(|e| matches!(e, SupEvent::AttemptExited { attempt, status, .. } if *attempt == id && *status != 0)), "{events:?}");
    }
    let since = Instant::now();
    cancel_for_shutdown(std::iter::empty());
    assert!(since.elapsed() < Duration::from_millis(100));
}

#[test]
fn shutdown_uses_one_deadline_for_multiple_stubborn_workers() {
    let (release_a, a) = std::sync::mpsc::channel::<()>();
    let (release_b, b) = std::sync::mpsc::channel::<()>();
    let handles = [a, b].map(|release| {
        termigator_core::proc::transfer::start_in_process(move |_, _| {
            let _ = release.recv();
            Ok(())
        })
    });
    let since = Instant::now();
    cancel_for_shutdown(handles.iter());
    let elapsed = since.elapsed();
    drop((release_a, release_b));
    for h in handles {
        assert_eq!(
            h.events()
                .recv_timeout(Duration::from_secs(2))
                .expect("cancelled"),
            Event::Cancelled
        );
    }
    assert!(elapsed < Duration::from_secs(2), "{elapsed:?}");
}

const METER: &str = "printf 'big.bin    0%%    0     0.0KB/s   --:-- ETA\\r'\n\
    printf 'big.bin   45%%  171MB  12.3MB/s   00:05 ETA\\r'\n\
    printf 'big.bin  100%%  381MB -2097151.-9KB/s   00:00\\n'\n";

/// scp ends a meter line only with the next one: the bar must not wait for that.
#[test]
fn a_meter_line_is_reported_while_it_is_the_last_one() {
    let _g = serial();
    let d = tmp("lag");
    script(
        &d,
        "scp",
        "printf 'f  41%%   24MB  23.8MB/s   00:01 ETA'\nexec sleep 20\n",
    );
    let h = start(job(&["scp"], &d), None);
    let first = h.events().recv_timeout(Duration::from_secs(5));
    h.cancel();
    assert!(
        matches!(&first, Ok(Event::Progress { percent: 41, .. })),
        "{first:?}"
    );
    assert_eq!(collect(&h), [Event::Cancelled]);
}

#[test]
fn stub_scp_progress_and_done() {
    let _g = serial();
    let d = tmp("ok");
    script(&d, "scp", &format!("{METER}exit 0\n"));
    let evs = collect(&start(job(&["scp", "a", "b"], &d), None));
    assert_eq!(percents(&evs), [0, 45, 100]);
    assert_eq!(evs.last(), Some(&Event::Done));
    assert!(matches!(
        &evs[1],
        Event::Progress { size, speed, eta, .. } if size == "171MB" && speed == "12.3MB/s" && eta == "00:05"
    ));
    assert!(matches!(&evs[2], Event::Progress { speed, .. } if speed.is_empty()));
}

#[test]
fn stub_scp_failure_reports_last_text() {
    let _g = serial();
    let d = tmp("fail");
    script(
        &d,
        "scp",
        "echo 'scp: /x: No such file or directory'\nexit 1\n",
    );
    let evs = collect(&start(job(&["scp", "a", "b"], &d), None));
    assert_eq!(
        evs.last(),
        Some(&Event::Failed {
            message: "scp: /x: No such file or directory".to_owned()
        })
    );
    script(&d, "scp", "exit 3\n");
    let evs = collect(&start(job(&["scp", "a", "b"], &d), None));
    assert_eq!(
        evs.last(),
        Some(&Event::Failed {
            message: "exit 3".to_owned()
        })
    );
}

#[test]
fn missing_program_fails() {
    let _g = serial();
    let d = tmp("missing");
    let evs = collect(&start(job(&["no-such-scp-r3"], &d), None));
    assert!(matches!(evs.as_slice(), [Event::Failed { .. }]));
}

/// Running and not a zombie (`ps` state, so it works without /proc too).
fn alive(pid: &str) -> bool {
    std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .is_ok_and(|o| {
            let state = String::from_utf8_lossy(&o.stdout);
            !state.trim().is_empty() && !state.trim_start().starts_with('Z')
        })
}

#[test]
fn cancel_kills_the_whole_group() {
    let _g = serial();
    let d = tmp("cancel");
    let pidfile = d.join("bg.pid");
    script(
        &d,
        "scp",
        &format!(
            "printf 'big.bin    1%%  1MB  1MB/s   00:50 ETA\\r'\nsleep 30 &\necho $! > {}\nwait\n",
            pidfile.display()
        ),
    );
    let h = start(job(&["scp", "a", "b"], &d), None);
    // first progress event: the stub is running, the pid file follows immediately
    assert!(matches!(
        h.events().recv_timeout(Duration::from_secs(10)),
        Ok(Event::Progress { .. })
    ));
    let t = Instant::now();
    while !pidfile.exists() || fs::read_to_string(&pidfile).unwrap_or_default().is_empty() {
        assert!(t.elapsed() < Duration::from_secs(10), "no pid file");
        std::thread::sleep(Duration::from_millis(20));
    }
    let bg = fs::read_to_string(&pidfile).expect("pid").trim().to_owned();
    assert!(alive(&bg));
    h.cancel();
    let evs = collect(&h);
    assert_eq!(evs.last(), Some(&Event::Cancelled));
    let t = Instant::now();
    while alive(&bg) {
        assert!(
            t.elapsed() < Duration::from_secs(5),
            "background child survived"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn cancel_escalates_to_kill_when_term_is_ignored() {
    let _g = serial();
    let d = tmp("kill");
    script(
        &d,
        "scp",
        "trap '' TERM\nprintf 'a    1%%  1MB  1MB/s   00:50 ETA\\r'\nwhile :; do sleep 1; done\n",
    );
    let h = start(job(&["scp", "a", "b"], &d), None);
    assert!(matches!(
        h.events().recv_timeout(Duration::from_secs(10)),
        Ok(Event::Progress { .. })
    ));
    std::thread::sleep(Duration::from_millis(200)); // let the trap be installed
    h.cancel();
    assert_eq!(collect(&h).last(), Some(&Event::Cancelled));
}

#[test]
fn cancel_before_start_still_cancels() {
    let _g = serial();
    let d = tmp("early");
    script(&d, "scp", "sleep 30\n");
    let h = start(job(&["scp", "a", "b"], &d), None);
    h.cancel();
    assert_eq!(collect(&h).last(), Some(&Event::Cancelled));
}

fn env_none() -> Env {
    Env {
        which: Box::new(|_| None),
        control_dir: None,
        home: Some("/nonexistent-home".to_owned()),
    }
}

fn launch_no_control() -> Value {
    Value::Map(vec![(
        Value::Str("ssh_control_master".to_owned()),
        Value::Bool(false),
    )])
}

fn conn() -> Value {
    Value::Map(vec![
        (Value::Str("host".to_owned()), Value::Str("h".to_owned())),
        (Value::Str("user".to_owned()), Value::Str("u".to_owned())),
    ])
}

/// Builds the sftp plan for `local` <- `remote`, inserting `-S <fake_ssh>` after `sftp`.
fn plan(
    local: &Path,
    remote: &Path,
    batch: &str,
    len: u64,
    fake_ssh: Option<&Path>,
) -> Result<ResumePlan, String> {
    let (mut argv, text) = sftp_resume_argv_with(
        &conn(),
        &launch_no_control(),
        &SftpResume {
            local_path: &local.to_string_lossy(),
            remote_path: &remote.to_string_lossy(),
            batch_path: batch,
            recursive: false,
        },
        &env_none(),
    )?;
    if let Some(s) = fake_ssh {
        let i = argv.iter().position(|a| a == "sftp").ok_or("no sftp")?;
        argv.splice(
            i + 1..i + 1,
            ["-S".to_owned(), s.to_string_lossy().into_owned()],
        );
    }
    let prefix = RemoteOps {
        conn: &conn(),
        launch: &launch_no_control(),
        env: &env_none(),
    }
    .resume_prefix_argv(remote.to_str().expect("path").as_bytes(), len)?;
    Ok((argv, text, prefix))
}

#[test]
fn resume_writes_private_batch_and_removes_it() {
    let _g = serial();
    let d = tmp("resume");
    let rec = d.join("rec");
    script(
        &d,
        "sftp",
        &format!(
            "for a; do prev=$last; last=$a; if [ \"$prev\" = -b ]; then b=$a; fi; done\n\
             cp \"$b\" {rec}.batch\n{{ stat -c %a \"$b\" 2>/dev/null || stat -f %Lp \"$b\"; }} > {rec}.mode\necho \"$b\" > {rec}.path\nexit 0\n",
            rec = rec.display()
        ),
    );
    let (local, remote) = (d.join("local"), d.join("remote"));
    fs::write(&local, b"").expect("empty partial");
    fs::write(&remote, b"new").expect("remote");
    script(&d, "ssh", "for last do :; done\nexec sh -c \"$last\"\n");
    // macOS and the BSDs refuse to print no bytes.
    script(
        &d,
        "head",
        "[ \"$2\" != 0 ] || exit 1\nexec /usr/bin/head \"$@\"\n",
    );
    let mut resume = job(&[], &d);
    resume.local.clone_from(&local);
    let h = start_resume(resume, None, move |batch, len| {
        plan(&local, &remote, batch, len, None)
    });
    assert_eq!(collect(&h).last(), Some(&Event::Done));
    let text = fs::read_to_string(d.join("rec.batch")).expect("batch");
    assert!(text.starts_with("progress\nreget -p \""), "{text}");
    assert_eq!(
        fs::read_to_string(d.join("rec.mode")).expect("mode").trim(),
        "600"
    );
    let path = fs::read_to_string(d.join("rec.path")).expect("path");
    assert!(!Path::new(path.trim()).exists(), "batch file left behind");
}

#[test]
fn resume_build_error_fails_without_spawning() {
    let _g = serial();
    let d = tmp("resume-err");
    let h = start_resume(job(&[], &d), None, |_, _| {
        Err("Could not build the sftp command.".to_owned())
    });
    assert_eq!(
        collect(&h),
        [Event::Failed {
            message: "Could not build the sftp command.".to_owned()
        }]
    );
}

#[test]
fn resume_of_a_hostile_name_never_starts_sftp_k15() {
    // The server-sent name "x\n!touch pwned" would be a second line (a local command) in the batch.
    let _g = serial();
    let d = tmp("resume-k15");
    script(&d, "sftp", &format!("touch {}/sftp-ran\n", d.display()));
    let h = start_resume(job(&[], &d), None, {
        let (local, remote) = (d.join("local"), d.join("x\n!touch pwned"));
        move |batch, len| plan(&local, &remote, batch, len, None)
    });
    assert_eq!(
        collect(&h),
        [Event::Failed {
            message: termigator_core::proto::scp::LINE_BREAK_MSG.to_owned()
        }]
    );
    assert!(!d.join("sftp-ran").exists(), "sftp was started");
    assert!(!d.join("pwned").exists());
}

// ---- supervised attempts (Stage 2.1d-b) ----

fn supervisor_with_attempt() -> (Arc<Supervisor>, AttemptId, Receiver<SupEvent>) {
    let supervisor = Arc::new(Supervisor::new());
    let attempt = supervisor.begin(SshClass::Helper).expect("begin");
    let rx = supervisor.take_receiver().expect("receiver");
    (supervisor, attempt, rx)
}

fn supervised(supervisor: &Arc<Supervisor>, attempt: AttemptId) -> Supervised {
    Supervised {
        supervisor: Arc::clone(supervisor),
        attempt,
        observed: Observed::Foreground,
    }
}

/// Everything already in the channel; the short timeout means "nothing more is coming".
fn sup_events(rx: &Receiver<SupEvent>) -> Vec<SupEvent> {
    let mut out = Vec::new();
    while let Ok(ev) = rx.recv_timeout(Duration::from_millis(500)) {
        out.push(ev);
    }
    out
}

fn kinds(events: &[SupEvent]) -> Vec<&'static str> {
    events
        .iter()
        .map(|e| match e {
            SupEvent::AttemptSpawned { .. } => "spawned",
            SupEvent::AttemptSpawnFailed { .. } => "spawn_failed",
            SupEvent::AttemptCancelled { .. } => "cancelled",
            SupEvent::AttemptWithdrawn { .. } => "withdrawn",
            SupEvent::AttemptExited { .. } => "exited",
            SupEvent::AttemptUnresolved { .. } => "unresolved",
        })
        .collect()
}

#[test]
fn supervised_exit_zero_reports_spawned_then_exited() {
    let _g = serial();
    let d = tmp("sup-ok");
    script(&d, "scp", "exit 0\n");
    let (supervisor, attempt, rx) = supervisor_with_attempt();
    let h = start(
        job(&["scp", "a", "b"], &d),
        Some(supervised(&supervisor, attempt)),
    );
    assert_eq!(collect(&h).last(), Some(&Event::Done));
    let events = sup_events(&rx);
    assert_eq!(kinds(&events), ["spawned", "exited"], "{events:?}");
    assert!(matches!(
        events[0],
        SupEvent::AttemptSpawned {
            attempt: a,
            observed_process_pid: Some(_),
            ..
        } if a == attempt
    ));
    assert!(matches!(
        events[1],
        SupEvent::AttemptExited {
            attempt: a,
            status: 0,
            ..
        } if a == attempt
    ));
}

#[test]
fn supervised_missing_program_reports_spawn_failed() {
    let _g = serial();
    let d = tmp("sup-missing");
    let (supervisor, attempt, rx) = supervisor_with_attempt();
    let h = start(
        job(&["no-such-scp-r3"], &d),
        Some(supervised(&supervisor, attempt)),
    );
    assert!(matches!(collect(&h).as_slice(), [Event::Failed { .. }]));
    let events = sup_events(&rx);
    assert_eq!(kinds(&events), ["spawn_failed"], "{events:?}");
    assert!(matches!(
        events[0],
        SupEvent::AttemptSpawnFailed { attempt: a, .. } if a == attempt
    ));
}

#[test]
fn supervised_cancel_reports_cancelled_before_exited() {
    let _g = serial();
    let d = tmp("sup-cancel");
    script(
        &d,
        "scp",
        "printf 'a    1%%  1MB  1MB/s   00:50 ETA\\r'\nsleep 30\n",
    );
    let (supervisor, attempt, rx) = supervisor_with_attempt();
    let h = start(
        job(&["scp", "a", "b"], &d),
        Some(supervised(&supervisor, attempt)),
    );
    // The first progress event proves the worker is past the spawn report.
    assert!(matches!(
        h.events().recv_timeout(Duration::from_secs(10)),
        Ok(Event::Progress { .. })
    ));
    h.cancel();
    assert_eq!(collect(&h).last(), Some(&Event::Cancelled));
    let events = sup_events(&rx);
    assert_eq!(
        kinds(&events),
        ["spawned", "cancelled", "exited"],
        "{events:?}"
    );
}

#[test]
fn supervised_resume_build_error_reports_withdrawn() {
    let _g = serial();
    let d = tmp("sup-resume-err");
    let (supervisor, attempt, rx) = supervisor_with_attempt();
    let h = start_resume(
        job(&[], &d),
        Some(supervised(&supervisor, attempt)),
        |_, _| Err("Could not build the sftp command.".to_owned()),
    );
    assert_eq!(
        collect(&h),
        [Event::Failed {
            message: "Could not build the sftp command.".to_owned()
        }]
    );
    let events = sup_events(&rx);
    assert_eq!(kinds(&events), ["withdrawn"], "{events:?}");
    assert!(matches!(
        events[0],
        SupEvent::AttemptWithdrawn { attempt: a, .. } if a == attempt
    ));
}

// ---- real binaries ----

fn which(bin: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|p| {
        std::env::split_paths(&p)
            .map(|d| d.join(bin))
            .find(|p| p.is_file())
    })
}

fn sftp_server() -> Option<PathBuf> {
    std::env::var_os("TERMIGATOR_TEST_SFTP_SERVER")
        .map(PathBuf::from)
        .into_iter()
        .chain(
            [
                "/usr/lib/ssh/sftp-server",
                "/usr/lib/openssh/sftp-server",
                "/usr/libexec/openssh/sftp-server",
                "/usr/libexec/sftp-server",
            ]
            .map(PathBuf::from),
        )
        .find(|p| p.is_file())
}

fn pseudo_random(n: usize) -> Vec<u8> {
    let mut x: u32 = 0x1234_5678;
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            x.to_be_bytes()[0]
        })
        .collect()
}

#[test]
fn real_scp_draws_its_meter_under_the_pty() {
    let _g = serial();
    let Some(scp) = which("scp") else {
        live::skip("real_scp_draws_its_meter_under_the_pty", "needs scp");
        return;
    };
    let d = tmp("real-scp");
    script(&d, "ssh", "for last; do :; done\nexec sh -c \"$last\"\n");
    let src = d.join("src.bin");
    fs::write(&src, vec![0u8; 5_000_000]).expect("src");
    let dst = d.join("dst.bin");
    let j = job(
        &[
            scp.to_str().expect("utf8"),
            "-O",
            "-S",
            d.join("ssh").to_str().expect("utf8"),
            src.to_str().expect("utf8"),
            &format!("u@h:{}", dst.display()),
        ],
        &d,
    );
    let evs = collect(&start(j, None));
    assert_eq!(evs.last(), Some(&Event::Done), "{evs:?}");
    assert_eq!(percents(&evs).last(), Some(&100));
    assert_eq!(fs::metadata(&dst).expect("dst").len(), 5_000_000);
}

#[test]
fn resume_refuses_a_part_from_a_different_version_without_starting_sftp() {
    let _g = serial();
    let d = tmp("resume-versions");
    let local = d.join("partial");
    let remote = d.join("remote");
    let marker = d.join("sftp-ran");
    fs::write(&local, b"old prefix").expect("partial");
    fs::write(&remote, b"new prefix and tail").expect("remote");
    script(&d, "ssh", "for last do :; done\nexec sh -c \"$last\"\n");
    script(&d, "sftp", &format!("touch '{}'\n", marker.display()));
    let mut resume = job(&[], &d);
    resume.local.clone_from(&local);
    resume.remote = remote.to_str().expect("remote path").as_bytes().to_vec();
    let h = start_resume(resume, None, {
        let (local, remote) = (local.clone(), remote.clone());
        move |batch, len| plan(&local, &remote, batch, len, None)
    });
    let outcome = collect(&h);
    assert_eq!(
        outcome,
        [Event::Failed {
            message: RESUME_RETRY_TEXT.to_owned()
        }]
    );
    assert!(!marker.exists(), "sftp was started");
    assert_eq!(fs::read(&local).expect("partial"), b"old prefix");
}

#[test]
fn resume_refuses_missing_and_shorter_remote_files_and_can_cancel_the_check() {
    let _g = serial();
    let d = tmp("resume-uncheckable");
    let local = d.join("partial");
    let remote = d.join("remote");
    fs::write(&local, b"matching prefix").expect("partial");
    script(&d, "sftp", &format!("touch '{}/sftp-ran'\n", d.display()));
    script(&d, "ssh", "for last do :; done\nexec sh -c \"$last\"\n");
    let resume = || {
        let (local, remote) = (local.clone(), remote.clone());
        let mut j = job(&[], &d);
        j.local.clone_from(&local);
        start_resume(j, None, move |batch, len| {
            plan(&local, &remote, batch, len, None)
        })
    };
    for bytes in [None, Some(b"matching".as_slice())] {
        if let Some(bytes) = bytes {
            fs::write(&remote, bytes).expect("short remote");
        }
        assert_eq!(
            collect(&resume()),
            [Event::Failed {
                message: RESUME_RETRY_TEXT.to_owned()
            }]
        );
    }
    let marker = d.join("check-started");
    script(
        &d,
        "ssh",
        &format!("touch '{}'\nexec sleep 4\n", marker.display()),
    );
    let h = resume();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !marker.exists() {
        assert!(Instant::now() < deadline, "checksum did not start");
        std::thread::sleep(Duration::from_millis(5));
    }
    h.cancel();
    assert_eq!(
        h.events()
            .recv_timeout(Duration::from_secs(2))
            .expect("cancelled checksum"),
        Event::Cancelled
    );
    assert!(!d.join("sftp-ran").exists());
    assert_eq!(fs::read(&local).expect("partial"), b"matching prefix");
}

/// Resume stays on offer after a lost connection, never after a part that does not fit or an sftp
/// that brings nothing (a server without it would otherwise leave no way to start over).
#[test]
fn a_failed_resume_says_whether_the_part_is_still_good() {
    use termigator_core::proc::transfer::RESUME_OFFLINE_TEXT;
    let _g = serial();
    let d = tmp("resume-kept");
    let (local, remote) = (d.join("partial"), d.join("remote"));
    fs::write(&remote, b"matching prefix and tail").expect("remote");
    let check = "for last do :; done\nexec sh -c \"$last\"\n";
    let grows = format!("printf ' and' >> '{}'\nexit 255\n", local.display());
    for (name, ssh, sftp, part, kept, message) in [
        (
            "offline",
            "exit 255\n",
            "",
            "matching prefix",
            true,
            Some(RESUME_OFFLINE_TEXT),
        ),
        (
            "no cksum",
            "exit 127\n",
            "",
            "matching prefix",
            false,
            Some(RESUME_RETRY_TEXT),
        ),
        (
            "mismatch",
            check,
            "",
            "other prefix",
            false,
            Some(RESUME_RETRY_TEXT),
        ),
        (
            "lost again",
            check,
            grows.as_str(),
            "matching prefix",
            true,
            None,
        ),
        (
            "no sftp",
            check,
            "exit 255\n",
            "matching prefix",
            false,
            None,
        ),
    ] {
        fs::write(&local, part).expect("partial");
        script(&d, "ssh", ssh);
        script(&d, "sftp", sftp);
        let mut j = job(&[], &d);
        j.local.clone_from(&local);
        let (l, r) = (local.clone(), remote.clone());
        let events = collect(&start_resume(j, None, move |batch, len| {
            plan(&l, &r, batch, len, None)
        }));
        assert_eq!(
            events.contains(&Event::PartKept),
            kept,
            "{name}: {events:?}"
        );
        let Some(Event::Failed { message: said }) = events.last() else {
            panic!("{name}: {events:?}");
        };
        if let Some(message) = message {
            assert_eq!(said, message, "{name}");
        }
    }
}

#[test]
fn real_sftp_resume_continues_a_partial_download() {
    let _g = serial();
    let (Some(srv), Some(sftp)) = (sftp_server(), which("sftp")) else {
        live::skip(
            "real_sftp_resume_continues_a_partial_download",
            "needs sftp and an sftp-server binary",
        );
        return;
    };
    let d = tmp("real-sftp");
    let remote_dir = d.join("remote dir [1]");
    fs::create_dir_all(&remote_dir).expect("mkdir");
    let src = remote_dir.join("big [x].bin");
    let data = pseudo_random(6_000_000);
    fs::write(&src, &data).expect("src");
    let local = d.join("big [x].bin");
    fs::write(&local, &data[..2_500_000]).expect("partial"); // an interrupted download
    script(&d, "ssh", "for last do :; done\nexec sh -c \"$last\"\n");
    script(&d, "sftp-ssh", &format!("exec {}\n", srv.display()));
    let mut resume = job(&[], &d);
    resume.local.clone_from(&local);
    let h = start_resume(resume, None, {
        let (local, src, ssh, sftp) = (local.clone(), src, d.join("sftp-ssh"), sftp);
        move |batch, len| {
            let (mut argv, text, prefix) = plan(&local, &src, batch, len, Some(&ssh))?;
            argv[0] = sftp.to_string_lossy().into_owned();
            Ok((argv, text, prefix))
        }
    });
    let evs = collect(&h);
    assert_eq!(evs.last(), Some(&Event::Done), "{evs:?}");
    assert_eq!(fs::read(&local).expect("local"), data);
    let first = percents(&evs).first().copied();
    assert!(
        first.is_some_and(|p| p >= 40),
        "restarted, not resumed: {first:?}"
    );
}
