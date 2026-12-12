//! Terminal process supervision (Stage 2.1c): the classifier, the attempt lifecycle and
//! the close / poll accounting, plus the gate helpers the start uses.

use super::*;

// ---- Stage 2.1c: terminal process supervision ----------------------------------------------

use std::process::ExitStatus;
use std::sync::mpsc::Receiver;
use supervise::{
    UNAVAILABLE_TEXT, classify_terminal, exit_code, poll_pty, poll_verdict, resolve_closing,
    supervised_session, ungated_line, waiting_text,
};
use termigator_core::proc::pty::PtyError;
use termigator_core::proc::supervisor::{EntryState, Observed, SshClass, SupEvent};

/// The `Ungated` rewrite (Stage 2.2c) touches the app-built line only when the
/// text `ControlMaster=auto` occurs exactly once; zero or several occurrences
/// leave the line as it is.
#[test]
fn ungated_line_replaces_a_single_occurrence() {
    assert_eq!(
        ungated_line("sshpass -e ssh -o ControlMaster=auto u@h.invalid"),
        Some("sshpass -e ssh -o ControlMaster=no u@h.invalid".to_owned())
    );
    assert_eq!(
        ungated_line("ssh -o ControlMaster=no u@h.invalid"),
        None,
        "nothing to gate"
    );
    assert_eq!(
        ungated_line("ssh -o ControlMaster=auto -o X=ControlMaster=auto u@h.invalid",),
        None,
        "two occurrences: the rewrite could target the wrong one"
    );
}

/// The waiting overlay text (Stage 2.2d, D3): `user@host` with a user, the
/// bare host without one, and an unnamed login without a connection.
#[test]
fn waiting_text_names_the_destination() {
    assert_eq!(
        waiting_text(Some(&conn_yaml("host: h.example\nuser: adam\n"))),
        "Waiting for another login to adam@h.example…"
    );
    assert_eq!(
        waiting_text(Some(&conn_yaml("host: h.example\n"))),
        "Waiting for another login to h.example…"
    );
    assert_eq!(
        waiting_text(Some(&conn_yaml("user: adam\n"))),
        "Waiting for another login to adam@…",
        "an entry without a host still names its user"
    );
    assert_eq!(
        waiting_text(None),
        "Waiting for another login to …",
        "no connection: an unnamed login"
    );
}

fn conn_yaml(text: &str) -> Value {
    yaml(text)
}

/// The events waiting on a supervisor's receiver.
fn sup_events(rx: &Receiver<SupEvent>) -> Vec<SupEvent> {
    rx.try_iter().collect()
}

/// The one `AttemptExited` status in `events`, if any.
fn exited_of(events: &[SupEvent]) -> Option<i32> {
    events.iter().find_map(|e| match *e {
        SupEvent::AttemptExited { status, .. } => Some(status),
        _ => None,
    })
}

fn has_cancelled(events: &[SupEvent]) -> bool {
    events
        .iter()
        .any(|e| matches!(e, SupEvent::AttemptCancelled { .. }))
}

/// A session spec running a real, controllable process.
fn pty_spec(command: ShellCommand) -> PtySpec {
    PtySpec {
        command,
        extra_env: Vec::new(),
        term: None,
        size: Size { cols: 80, rows: 24 },
        cwd: std::env::temp_dir(),
    }
}

/// A one-line command the way the platform runs it: through `bash -lc` on Unix, through
/// `cmd.exe /c` on Windows (no bash there; the app itself runs programs as `Argv`).
fn shell_line(line: &str) -> ShellCommand {
    if cfg!(windows) {
        ShellCommand::Argv(vec!["cmd.exe".into(), "/c".into(), line.into()])
    } else {
        ShellCommand::BashLc(line.into())
    }
}

/// A child that stays alive (about a minute) until the test kills it.
fn long_running() -> ShellCommand {
    if cfg!(windows) {
        ShellCommand::Argv(["ping", "-n", "61", "127.0.0.1"].map(String::from).to_vec())
    } else {
        ShellCommand::BashLc("exec sleep 60".into())
    }
}

/// Plays the terminal for a test child: drains its output and answers the cursor-position
/// query. ConPTY (portable-pty opens it with `PSEUDOCONSOLE_INHERIT_CURSOR`) asks `ESC[6n`
/// before the child starts and holds it until a reply comes; on Unix no query arrives.
fn answer_like_a_terminal(pty: &mut Pty) {
    use std::io::{Read, Write};
    let (mut reader, mut writer) = pty.take_streams().expect("pty streams");
    // Ends at EOF or when the pty closes under it.
    let answering = std::thread::Builder::new()
        .name("test-terminal".into())
        .spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if buf[..n].windows(4).any(|w| w == b"\x1b[6n") {
                    let _ = writer.write_all(b"\x1b[1;1R");
                }
            }
        });
    answering.expect("the answering thread starts");
}

/// Reaps `pty`'s child once it really exited (with a bound, so a broken test fails
/// instead of hanging).
fn wait_exit(pty: &mut Pty) -> ExitStatus {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(Some(status)) = pty.try_wait() {
            return status;
        }
        assert!(Instant::now() < deadline, "the test process did not exit");
        std::thread::sleep(Duration::from_millis(10));
    }
}

// ---- the classifier -------------------------------------------------------------------------

#[test]
fn unix_bashlc_of_a_managed_ssh_entry_is_a_session_behind_a_wrapper() {
    let conn = conn_yaml("host: h\nuser: u\n");
    for line in ["ssh -p 22 u@h", "sshpass -e ssh -p 2222 u@h"] {
        let cmd = ShellCommand::BashLc(line.to_owned());
        assert_eq!(
            classify_terminal(&cmd, Some(&conn)),
            (SshClass::Session, Observed::ShellWrapper),
            "{line}"
        );
    }
}

#[test]
fn control_persist_options_never_make_the_terminal_a_master() {
    // The app may add ControlMaster/ControlPath/ControlPersist to a session's ssh line;
    // the observed process is still the foreground wrapper, never a ControlMaster
    // foreground process and never a master pid.
    let conn = conn_yaml("host: h\nuser: u\n");
    let line = "ssh -o ControlMaster=auto -o ControlPath=/tmp/t-c -o ControlPersist=60 u@h";
    let cmd = ShellCommand::BashLc(line.to_owned());
    assert_eq!(
        classify_terminal(&cmd, Some(&conn)),
        (SshClass::Session, Observed::ShellWrapper)
    );
}

#[test]
fn direct_ssh_argv_is_foreground() {
    let conn = conn_yaml("host: h\nuser: u\n");
    let cmd = ShellCommand::Argv(vec!["ssh".into(), "-p".into(), "22".into(), "u@h".into()]);
    assert_eq!(
        classify_terminal(&cmd, Some(&conn)),
        (SshClass::Session, Observed::Foreground)
    );
}

#[test]
fn mosh_is_not_a_managed_ssh_attempt() {
    let conn = conn_yaml("host: h\nuser: u\nuse_mosh: true\n");
    for line in [
        "mosh u@h",
        "mosh --ssh=\"ssh -p 2222\" u@h",
        // Even a managed SSH entry whose line is not the built ssh shape stays local:
        // only the app's own built shapes are recognized.
        "echo hello",
    ] {
        let cmd = ShellCommand::BashLc(line.to_owned());
        assert_eq!(
            classify_terminal(&cmd, Some(&conn)),
            (SshClass::Local, Observed::ShellWrapper),
            "{line}"
        );
    }
}

#[test]
fn gateway_scripts_are_local_behind_the_wrapper() {
    // RDP/VNC through an SSH gateway: the terminal runs a tunnel script with the client in
    // the foreground — never a ControlPersist attempt, whatever the script's tunnel line
    // looks like.
    let conn = conn_yaml("protocol: rdp\nhost: h\nuser: u\nssh_gateway: gw\n");
    let line = "ssh -N -L 127.0.0.1:3390:h:3389 gw & trap 'kill $!' EXIT; xfreerdp ...";
    let cmd = ShellCommand::BashLc(line.to_owned());
    assert_eq!(
        classify_terminal(&cmd, Some(&conn)),
        (SshClass::Local, Observed::ShellWrapper)
    );
}

#[test]
fn telnet_serial_and_favorite_commands_are_local() {
    let telnet = conn_yaml("protocol: telnet\nhost: h\n");
    let cmd = ShellCommand::BashLc("telnet h 23".to_owned());
    assert_eq!(
        classify_terminal(&cmd, Some(&telnet)),
        (SshClass::Local, Observed::ShellWrapper)
    );
    let serial = conn_yaml("protocol: serial\ndevice: /dev/ttyUSB0\n");
    let cmd = ShellCommand::BashLc("picocom -b 115200 /dev/ttyUSB0".to_owned());
    assert_eq!(
        classify_terminal(&cmd, Some(&serial)),
        (SshClass::Local, Observed::ShellWrapper)
    );
    // A favorite command's text is never scanned for ssh: no connection, no managed
    // attempt, even when the line *is* an ssh command of the user's own making.
    for line in ["ssh u@h", "echo hello"] {
        let cmd = ShellCommand::BashLc(line.to_owned());
        assert_eq!(
            classify_terminal(&cmd, None),
            (SshClass::Local, Observed::ShellWrapper),
            "{line}"
        );
    }
}

#[test]
fn local_shells_are_foreground_or_wrapper() {
    // `<absolute shell> -l` runs as itself.
    let cmd = ShellCommand::LoginShell("/bin/bash".to_owned());
    assert_eq!(
        classify_terminal(&cmd, None),
        (SshClass::Local, Observed::Foreground)
    );
    // Any other local line goes through `bash -lc`.
    let cmd = ShellCommand::BashLc("bash --norc".to_owned());
    assert_eq!(
        classify_terminal(&cmd, None),
        (SshClass::Local, Observed::ShellWrapper)
    );
    // A local program run directly (Windows argv shape): observed as it is.
    let cmd = ShellCommand::Argv(vec!["bash".into(), "--norc".into()]);
    assert_eq!(
        classify_terminal(&cmd, None),
        (SshClass::Local, Observed::Foreground)
    );
}

#[test]
fn exit_codes_follow_the_shell_semantics() {
    let run = |line: &str| {
        let mut c = std::process::Command::new(if cfg!(windows) { "cmd.exe" } else { "sh" });
        c.args([if cfg!(windows) { "/c" } else { "-c" }, line]);
        c.status().expect(line)
    };
    assert_eq!(exit_code(&run("exit 0")), 0);
    assert_eq!(exit_code(&run("exit 7")), 7);
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        let signaled = ExitStatus::from_raw(9); // SIGKILL
        assert_eq!(exit_code(&signaled), 137);
    }
}

// ---- the attempt lifecycle ------------------------------------------------------------------

#[test]
fn begin_spawn_spawned_reports_the_observed_wrapper_pid() {
    let sup = Supervisor::new();
    let rx = sup.take_receiver().expect("receiver taken once");
    let conn = conn_yaml("host: h\nuser: u\n");
    // `ssh -V`: the app-built ssh shape, real process, no connection attempt. Unix wraps it
    // in `bash -lc` (the wrapper is observed); Windows runs ssh itself (it is observed).
    let (command, observed) = if cfg!(windows) {
        (
            ShellCommand::Argv(vec!["ssh".into(), "-V".into()]),
            Observed::Foreground,
        )
    } else {
        (
            ShellCommand::BashLc("ssh -V".into()),
            Observed::ShellWrapper,
        )
    };
    let (mut pty, attempt) = supervised_session(
        Some(&sup),
        &pty_spec(command),
        Some(&conn),
        std::env::vars_os(),
    )
    .expect("spawned");
    let pid = pty.pid();
    let events = sup_events(&rx);
    assert_eq!(events.len(), 1, "spawned only");
    assert!(
        matches!(
            &events[0],
            SupEvent::AttemptSpawned {
                observed_process_pid: Some(p),
                observed: o,
                ..
            } if *p == pid && *o == observed
        ),
        "the observed pid is the process the pty started, of the platform's kind"
    );
    let entry = sup.entry(attempt).expect("entry");
    assert_eq!(entry.state(), EntryState::Running);
    assert_eq!(entry.class(), SshClass::Session, "a managed SSH session");
    assert_eq!(entry.observed_process_pid(), Some(pid));
    // The observed pid (wrapper or ssh itself) is never presented as a master pid.
    assert_eq!(entry.master_pid(), None);
    let _ = pty.close(); // kill + reap the test process
}

#[test]
fn spawn_failure_reports_spawn_failed_and_starts_nothing() {
    let sup = Supervisor::new();
    let rx = sup.take_receiver().expect("receiver taken once");
    let bad = pty_spec(ShellCommand::Argv(Vec::new())); // empty argv: no process can start
    let err = supervised_session(Some(&sup), &bad, None, std::env::vars_os()).unwrap_err();
    assert!(matches!(err, StartError::Spawn(_)));
    let events = sup_events(&rx);
    assert_eq!(events.len(), 1);
    assert!(matches!(events[0], SupEvent::AttemptSpawnFailed { .. }));
    assert!(!has_cancelled(&events));
    assert_eq!(exited_of(&events), None, "nothing ran, nothing exited");
}

#[test]
fn unavailable_or_shutdown_supervisor_never_starts_a_process() {
    let spec = pty_spec(ShellCommand::LoginShell("/bin/sh".to_owned()));
    // No Supervisor injected: a controlled error before the spawn.
    let err = supervised_session(None, &spec, None, std::env::vars_os()).unwrap_err();
    assert!(matches!(err, StartError::Unavailable));
    assert_eq!(err.to_string(), UNAVAILABLE_TEXT);
    // After `shutdown`: `begin()` is refused, so the spawn never happens either.
    let sup = Supervisor::new();
    let _rx = sup.take_receiver().expect("receiver taken once");
    sup.shutdown();
    let err = supervised_session(Some(&sup), &spec, None, std::env::vars_os()).unwrap_err();
    assert!(matches!(err, StartError::Unavailable));
    assert!(sup_events(&_rx).is_empty(), "begin emits nothing anyway");
}

#[test]
fn natural_exit_reports_exited_exactly_once() {
    let sup = Supervisor::new();
    let rx = sup.take_receiver().expect("receiver taken once");
    let (mut pty, attempt) = supervised_session(
        Some(&sup),
        &pty_spec(shell_line("exit 7")),
        None,
        std::env::vars_os(),
    )
    .expect("spawned");
    answer_like_a_terminal(&mut pty);
    let status = wait_exit(&mut pty); // reaped by `try_wait`, as `poll()` would
    assert_eq!(status.code(), Some(7));
    let mut open = Some(attempt);
    let code = poll_pty(Some(&sup), &mut open, &mut pty);
    assert_eq!(code, Some(Some(7)), "the UI exit code is the real one");
    assert!(open.is_none(), "the attempt is consumed by the exit");
    // The UI polls every second: a later poll reports the reaped status again but
    // accounts for nothing.
    let again = poll_pty(Some(&sup), &mut open, &mut pty);
    assert_eq!(again, Some(Some(7)));
    let events = sup_events(&rx);
    assert_eq!(events.len(), 2, "spawned + exactly one exited");
    assert_eq!(exited_of(&events), Some(7));
    assert!(!has_cancelled(&events));
    assert!(sup.entry(attempt).is_none(), "resolved attempt is removed");
}

#[test]
fn a_try_wait_error_is_not_an_exit() {
    let sup = Supervisor::new();
    let rx = sup.take_receiver().expect("receiver taken once");
    let attempt = sup.begin(SshClass::Local).expect("begin");
    let mut open = Some(attempt);
    // Still running: nothing at all.
    let none = poll_verdict(Some(&sup), &mut open, Ok(None));
    assert_eq!(none, None);
    assert!(open.is_some());
    // The child cannot be asked about: the UI ends the session with an unknown code,
    // but the Supervisor is told nothing — no exit without a real reap.
    let broken = Err(PtyError::Io(std::io::Error::other("cannot ask the child")));
    let code = poll_verdict(Some(&sup), &mut open, broken);
    assert_eq!(code, Some(None));
    assert!(open.is_some(), "the attempt stays open for a real outcome");
    assert!(sup_events(&rx).is_empty(), "no fictitious exit code");
}

#[test]
fn closing_a_live_process_cancels_then_exits_from_the_real_wait() {
    let sup = Supervisor::new();
    let rx = sup.take_receiver().expect("receiver taken once");
    let (mut pty, attempt) = supervised_session(
        Some(&sup),
        &pty_spec(long_running()),
        None,
        std::env::vars_os(),
    )
    .expect("spawned");
    answer_like_a_terminal(&mut pty);
    assert!(matches!(pty.try_wait(), Ok(None)), "still alive");
    let left = resolve_closing(&sup, Some(attempt), &mut pty);
    assert!(left.is_none(), "the close reaped the process");
    let events = sup_events(&rx);
    assert_eq!(events.len(), 3, "spawned, cancelled, exited");
    assert!(
        has_cancelled(&events),
        "the close cancelled the live process"
    );
    assert!(sup.entry(attempt).is_none(), "resolved attempt is removed");
    // The exit is the kill's real outcome (Unix: SIGKILL → 128 + 9).
    #[cfg(unix)]
    assert_eq!(exited_of(&events), Some(137));
    #[cfg(not(unix))]
    assert!(exited_of(&events).is_some());
    // Resolving again (the attempt is gone) accounts for nothing more — the receiver was
    // drained above, so anything new would show up here.
    let left = resolve_closing(&sup, None, &mut pty);
    assert!(left.is_none());
    assert_eq!(sup_events(&rx).len(), 0, "nothing more arrived");
}

#[test]
fn closing_an_unpolled_exit_reports_exited_without_cancel() {
    // The child exited on its own and one `try_wait` reaped it, but `poll()` never saw
    // that (no UI tick between): a close still reports only the exit, never a cancel.
    let sup = Supervisor::new();
    let rx = sup.take_receiver().expect("receiver taken once");
    let (mut pty, attempt) = supervised_session(
        Some(&sup),
        &pty_spec(shell_line("exit 7")),
        None,
        std::env::vars_os(),
    )
    .expect("spawned");
    answer_like_a_terminal(&mut pty);
    let status = wait_exit(&mut pty);
    assert_eq!(status.code(), Some(7));
    let left = resolve_closing(&sup, Some(attempt), &mut pty);
    assert!(left.is_none());
    let events = sup_events(&rx);
    assert_eq!(events.len(), 2, "spawned + exited");
    assert!(!has_cancelled(&events));
    assert_eq!(exited_of(&events), Some(7));
}

#[test]
fn closing_after_a_settled_natural_exit_accounts_for_nothing_more() {
    // `poll()` already resolved the attempt (exactly one exited); the tab's close then
    // adds no cancelled and no second exited.
    let sup = Supervisor::new();
    let rx = sup.take_receiver().expect("receiver taken once");
    let (mut pty, attempt) = supervised_session(
        Some(&sup),
        &pty_spec(shell_line("exit 7")),
        None,
        std::env::vars_os(),
    )
    .expect("spawned");
    answer_like_a_terminal(&mut pty);
    let _ = wait_exit(&mut pty);
    let mut open = Some(attempt);
    assert_eq!(poll_pty(Some(&sup), &mut open, &mut pty), Some(Some(7)));
    assert!(open.is_none());
    let left = resolve_closing(&sup, open, &mut pty);
    assert!(left.is_none());
    let events = sup_events(&rx);
    assert_eq!(events.len(), 2, "spawned + exited, nothing more");
    assert!(!has_cancelled(&events));
    assert_eq!(exited_of(&events), Some(7));
}
