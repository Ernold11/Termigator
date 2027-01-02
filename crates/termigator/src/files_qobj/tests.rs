// One case is Unix-only (no external terminal on Windows): its imports are unused there.
#![cfg_attr(windows, allow(unused_imports))]
use super::*;
use crate::files_helper_qobj::scp_plan_json;
use crate::files_sync_qobj::plan_json;
use crate::gate_start::begin_attempt;
use serde_json::{Value as J, json};
use std::collections::BTreeMap;
use std::ffi::OsString;
use termigator_core::config::doc;
use termigator_core::config::doc::Value;
use termigator_core::proc::runner::Command;
use termigator_core::remote::listing::RemoteEntry;
use termigator_core::remote::sync::{SyncAction, SyncOp};

use super::helpers::{
    classify_ssh, delete_question_text, run_blocking_on, set_in, slot, spawn_attempt,
    supervised_spawn,
};

fn entry(name: &str, is_dir: bool) -> RemoteEntry {
    RemoteEntry {
        name: name.as_bytes().to_vec(),
        is_dir,
        is_link: false,
        size: 1,
        mode: "-rw-r--r--".to_owned(),
        mtime: "2026-01-01 00:00".to_owned(),
        link_target: Vec::new(),
        owner: "u:g".to_owned(),
        hidden: name.starts_with('.'),
    }
}

#[test]
fn delete_questions_name_what_goes() {
    let (dir, file) = (entry("d", true), entry("f.txt", false));
    assert_eq!(
        delete_question_text(&[&dir], false),
        "Delete remote directory (recursively!) “d”?\nThis cannot be undone."
    );
    assert_eq!(
        delete_question_text(&[&file], false),
        "Delete remote file “f.txt”?\nThis cannot be undone."
    );
    assert_eq!(
        delete_question_text(&[&dir, &file], false),
        "Delete 2 remote item(s) (1 folder(s), recursively!)?\n  • d/\n  • f.txt\nThis cannot be undone."
    );
    assert_eq!(
        delete_question_text(&[&file, &file], false),
        "Delete 2 remote item(s)?\n  • f.txt\n  • f.txt\nThis cannot be undone."
    );
}

#[test]
fn on_this_computer_nothing_is_called_remote() {
    let (dir, file) = (entry("d", true), entry("f.txt", false));
    assert_eq!(
        delete_question_text(&[&file], true),
        "Delete file “f.txt”?\nThis cannot be undone."
    );
    assert!(delete_question_text(&[&dir, &file], true).starts_with("Delete 2 item(s) (1 folder"));
}

#[test]
fn slot_makes_the_mappings_it_needs() {
    let mut cfg = Value::Map(Vec::new());
    set_in(
        slot(&mut cfg, "launch"),
        "files_local_dir",
        Value::Str("/x".into()),
    );
    set_in(
        slot(&mut cfg, "launch"),
        "files_local_dir",
        Value::Str("/y".into()),
    );
    let dir = cfg.get("launch").and_then(|l| l.get("files_local_dir"));
    assert_eq!(dir, Some(&Value::Str("/y".into())));
    // A value of another type is replaced by a mapping.
    let mut odd = Value::Map(vec![(Value::Str("launch".into()), Value::Int(3))]);
    set_in(slot(&mut odd, "launch"), "k", Value::Bool(true));
    assert_eq!(
        odd.get("launch").and_then(|l| l.get("k")),
        Some(&Value::Bool(true))
    );
}

#[test]
fn sync_plan_rows_and_messages_follow_golden() {
    let act = |op, rel: &str, size| SyncAction {
        op,
        rel: rel.as_bytes().to_vec(),
        reason: "why",
        size,
        destination: None,
    };
    let (rows, level, text) = plan_json(&[], &[]);
    assert_eq!(
        (level, text.as_str()),
        ("positive", "Both folders are already in sync.")
    );
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(0));

    let plan = [
        act(SyncOp::Upload, "a.txt", 2048),
        act(SyncOp::MkdirRemote, "sub", 0),
        act(SyncOp::Conflict, "c.txt", 5),
    ];
    let (rows, level, text) = plan_json(&plan, &[]);
    assert_eq!(level, "warning");
    assert_eq!(
        text,
        "1 file(s) to copy, 1 conflict(s) left alone — untick what should not be copied."
    );
    let rows = rows["rows"].as_array().cloned().unwrap_or_default();
    assert_eq!(rows[0]["opLabel"], "↑ Upload");
    assert_eq!(rows[0]["size"], "2.0 K");
    assert_eq!(rows[1]["size"], "");
    assert_eq!(rows[2]["checkable"], false);

    // A copy over a newer file starts unticked and is counted in the message.
    let older = [SyncAction {
        reason: termigator_core::remote::sync::OLDER_HERE,
        ..act(SyncOp::Upload, "old.txt", 1)
    }];
    let (rows, level, text) = plan_json(&older, &[]);
    assert_eq!(level, "warning");
    assert_eq!(
        text,
        "1 file(s) to copy, 1 would replace a newer file (unticked) — untick what should not be copied."
    );
    let row = &rows["rows"][0];
    assert_eq!(
        (&row["checked"], &row["risky"], &row["replaces"]),
        (&J::Bool(false), &J::Bool(true), &J::Bool(true))
    );

    // Paths that leave the folder are reported, not silently dropped.
    let (_, level, text) = plan_json(&plan[..1], &[b"../x".to_vec()]);
    assert_eq!(level, "error");
    assert_eq!(
        text,
        "The server listed 1 path(s) that point outside the folder (e.g. '../x') — left out."
    );
}

// Windows and macOS have no external terminal (EXTERNAL_TERMINAL), which this test relies on.
#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn scp_plan_runs_in_the_terminal_and_pauses_an_external_one() {
    let cfg = Value::Map(Vec::new());
    let ssh = |extra: &str| {
        let text = format!("{{label: box, host: h, user: u{extra}}}");
        doc::load(&text).expect("yaml")
    };
    // An upload needs its file to exist.
    let file = std::env::temp_dir().join(format!("termigator-u9-scp {}", std::process::id()));
    std::fs::write(&file, "x").expect("write");
    let name = file.to_string_lossy().into_owned();
    let p = scp_plan_json(&cfg, &ssh(""), &name, " /srv/x ", true);
    let cmd = p["cmd"].as_str().unwrap_or_default();
    assert!(cmd.starts_with("scp "), "{p}");
    assert!(
        cmd.contains(&format!("'{name}'")) && cmd.ends_with("u@h:/srv/x"),
        "{cmd}"
    );
    assert_eq!(p["title"], "scp → box");
    assert_eq!(p["mode"], "embedded");

    let external = scp_plan_json(&cfg, &ssh(", terminal: external"), &name, "/srv/x", false);
    let cmd = external["cmd"].as_str().unwrap_or_default();
    assert!(
        cmd.ends_with("; printf '\\n[scp finished — press Enter to close]'; read -r _"),
        "{cmd}"
    );
    assert_eq!(external["title"], "scp ← box");

    // The builder's refusals are shown as they are.
    let bad = scp_plan_json(&cfg, &ssh(""), &name, "-x", true);
    assert_eq!(bad["error"], "Remote path must not start with '-'.");
    // Only SSH entries.
    let rdp = doc::load("{label: d, protocol: rdp, host: h}").expect("yaml");
    assert_eq!(scp_plan_json(&cfg, &rdp, &name, "/x", true), json!({}));
}

// ---- Stage 2.1b: supervised spawn -----------------------------------------------------------

fn os_argv(items: &[&str]) -> Vec<OsString> {
    items.iter().map(OsString::from).collect()
}

/// The classification follows the real argv: the app's three ControlMaster options count
/// only when they are all there and `ControlPersist` is actually active.
#[test]
fn classify_ssh_follows_the_real_argv() {
    use termigator_core::proc::supervisor::{Observed, SshClass};
    let helper = (SshClass::Helper, Observed::Foreground);
    let persist = (SshClass::ControlPersist, Observed::ControlPersistForeground);
    // Plain helper ssh: no ControlMaster options at all.
    let plain = os_argv(&["ssh", "-o", "ConnectTimeout=10", "u@h", "exec sh -c 'ls'"]);
    assert_eq!(classify_ssh(&plain), helper);
    // The shape `ssh_control_opts` adds: all three options as separate `-o` pairs.
    let app_opts = os_argv(&[
        "ssh",
        "-o",
        "ControlMaster=auto",
        "-o",
        "ControlPath=/run/user/1/cm-%C",
        "-o",
        "ControlPersist=60",
        "u@h",
        "stat -c '%s %Y' -- '/x'",
    ]);
    assert_eq!(classify_ssh(&app_opts), persist);
    // `ControlPersist=no` is not active persistence; a lone `ControlPersist` is not either
    // (`ControlMaster` and `ControlPath` must be there too).
    let off = os_argv(&[
        "ssh",
        "-o",
        "ControlMaster=auto",
        "-o",
        "ControlPath=/run/user/1/cm-%C",
        "-o",
        "ControlPersist=no",
        "u@h",
        "ls",
    ]);
    assert_eq!(classify_ssh(&off), helper);
    let lone = os_argv(&["ssh", "-o", "ControlPersist=60", "u@h", "ls"]);
    assert_eq!(classify_ssh(&lone), helper);
    // sshpass wraps ssh (`sshpass -e ssh …`): the options follow the `ssh` token. (The
    // observed pid will be sshpass's, never the ssh inside it.)
    let sshpass = os_argv(&[
        "sshpass",
        "-e",
        "ssh",
        "-o",
        "ControlMaster=auto",
        "-o",
        "ControlPath=/run/user/1/cm-%C",
        "-o",
        "ControlPersist=60",
        "u@h",
        "ls",
    ]);
    assert_eq!(classify_ssh(&sshpass), persist);
    // The combined `-oX=v` spelling means the same.
    let joined = os_argv(&[
        "ssh",
        "-oControlMaster=auto",
        "-oControlPath=/run/user/1/cm-%C",
        "-oControlPersist=60",
        "u@h",
    ]);
    assert_eq!(classify_ssh(&joined), persist);
    // A mosh line has no direct ssh token (mosh runs that ssh only for the handshake).
    let mosh = os_argv(&["mosh", "--ssh=ssh -o ControlMaster=auto", "u@h"]);
    assert_eq!(classify_ssh(&mosh), helper);
    // scp and sftp are the transfer faces of the same ssh configuration (T5): the same
    // three options classify them as ControlPersist.
    let scp = os_argv(&[
        "scp",
        "-o",
        "ControlMaster=auto",
        "-o",
        "ControlPath=/run/user/1/cm-%C",
        "-o",
        "ControlPersist=60",
        "-P",
        "2222",
        "/tmp/f",
        "u@h.invalid:/r/f",
    ]);
    assert_eq!(classify_ssh(&scp), persist);
    let sftp = os_argv(&[
        "sftp",
        "-o",
        "ControlMaster=auto",
        "-o",
        "ControlPath=/run/user/1/cm-%C",
        "-o",
        "ControlPersist=60",
        "-b",
        "/tmp/batch",
        "u@h.invalid",
    ]);
    assert_eq!(classify_ssh(&sftp), persist);
    let plain_scp = os_argv(&["scp", "/tmp/f", "u@h.invalid:/r/f"]);
    assert_eq!(classify_ssh(&plain_scp), helper);
}

/// A supervised spawn reports `spawned()` with the pid `Running` exposes, and `exited()`
/// only once the caller holds the real outcome.
#[cfg(unix)]
#[test]
fn supervised_spawn_tracks_the_attempt() {
    use termigator_core::proc::supervisor::{EntryState, Supervisor};
    let sup = Supervisor::new();
    let mut cmd = Command::new(["/bin/sh", "-c", "echo ok"]);
    cmd.env.insert("PATH".into(), "/usr/bin:/bin".into());
    let (running, attempt) = supervised_spawn(&sup, cmd).expect("spawn");
    let entry = sup.entry(attempt).expect("attempt is tracked");
    assert_eq!(entry.state(), EntryState::Running);
    assert_eq!(entry.observed_process_pid(), Some(running.pid()));
    assert_eq!(entry.master_pid(), None, "no master discovery in 2.1b");
    let out = running.wait().expect("outcome");
    report_exit(&sup, attempt, &out);
    assert!(sup.entry(attempt).is_none(), "resolved attempt is removed");
}

/// An outcome whose leader could not be reaped (`status == None`) is no exit: the
/// Supervisor hears nothing and the attempt stays open for the shutdown sweep.
#[cfg(unix)]
#[test]
fn report_exit_ignores_an_unreaped_outcome() {
    use termigator_core::proc::runner::Outcome;
    use termigator_core::proc::supervisor::{EntryState, Supervisor};
    let sup = Supervisor::new();
    let rx = sup.take_receiver().expect("receiver");
    let mut cmd = Command::new(["/bin/sh", "-c", "true"]);
    cmd.env.insert("PATH".into(), "/usr/bin:/bin".into());
    let (running, attempt) = supervised_spawn(&sup, cmd).expect("spawn");
    running.wait().expect("outcome");
    let unreaped = Outcome {
        status: None,
        stdout: Vec::new(),
        stderr: Vec::new(),
        stdout_truncated: false,
        stderr_truncated: false,
        timed_out: false,
        cancelled: false,
    };
    assert_eq!(unreaped.code(), -1, "unknown end, never a success");
    report_exit(&sup, attempt, &unreaped);
    assert_eq!(
        sup.entry(attempt).map(|e| e.state()),
        Some(EntryState::Running),
        "no exited() without a reap"
    );
    assert_eq!(rx.try_iter().count(), 1, "only AttemptSpawned");
}

/// A runner error is `spawn_failed()` — the process never came to be.
#[test]
fn supervised_spawn_reports_a_failed_spawn() {
    use termigator_core::proc::supervisor::Supervisor;
    let sup = Supervisor::new();
    let e = supervised_spawn(&sup, Command::new(["/nonexistent/termigator-nope"]))
        .expect_err("missing binary");
    assert!(e.to_string().contains("cannot start"), "{e}");
    let attempt = termigator_core::proc::supervisor::AttemptId::new(1);
    assert!(sup.entry(attempt).is_none(), "resolved attempt is removed");
}

/// `begin()` refused (Supervisor shutting down): nothing runs, nothing is tracked.
#[test]
fn supervised_spawn_refuses_when_the_supervisor_shuts_down() {
    use termigator_core::proc::supervisor::Supervisor;
    let sup = Supervisor::new();
    sup.shutdown();
    let e = supervised_spawn(&sup, Command::new(["/bin/true"])).expect_err("shutdown");
    assert!(e.to_string().contains("not started"), "{e}");
}

// ---- Stage 2.2c: gate-ready begin/spawn split -----------------------------------------------

/// `spawn_attempt` reports `spawned()` with the pid, and the exit stays with
/// the caller: only `report_exit` (after a real `wait()`) resolves the attempt.
#[cfg(unix)]
#[test]
fn spawn_attempt_reports_the_spawn_and_the_exit_stays_with_the_caller() {
    use termigator_core::proc::supervisor::{EntryState, Supervisor};
    let sup = Supervisor::new();
    let argv = os_argv(&["/bin/sh", "-c", "echo ok"]);
    let attempt = begin_attempt(&sup, classify_ssh(&argv).0).expect("begins");
    let mut cmd = Command::new(argv.iter().cloned());
    cmd.env.insert("PATH".into(), "/usr/bin:/bin".into());
    let running = spawn_attempt(&sup, attempt, cmd).expect("spawn");
    let entry = sup.entry(attempt).expect("tracked");
    assert_eq!(entry.state(), EntryState::Running);
    assert_eq!(entry.observed_process_pid(), Some(running.pid()));
    let out = running.wait().expect("outcome");
    assert!(sup.entry(attempt).is_some(), "nothing resolved yet");
    report_exit(&sup, attempt, &out);
    assert!(sup.entry(attempt).is_none(), "resolved by the caller");
}

/// A runner refusal in `spawn_attempt` is `spawn_failed()` — the process never
/// came to be, and the attempt is resolved (removed).
#[test]
fn spawn_attempt_reports_a_failed_spawn() {
    use termigator_core::proc::supervisor::Supervisor;
    let sup = Supervisor::new();
    let argv = os_argv(&["/nonexistent/termigator-nope"]);
    let attempt = begin_attempt(&sup, classify_ssh(&argv).0).expect("begins");
    let e = spawn_attempt(&sup, attempt, Command::new(argv.iter().cloned()))
        .expect_err("missing binary");
    assert!(e.to_string().contains("cannot start"), "{e}");
    assert!(sup.entry(attempt).is_none(), "resolved attempt is removed");
}

// ---- Stage 2.1d-a: run_blocking_on ----------------------------------------------------------

/// `run_blocking_on` spawns on the begun attempt and reports the whole
/// lifecycle itself: `spawned` on the way in, `exited` (status 0) once the
/// runner reaped.
#[cfg(unix)]
#[test]
fn run_blocking_on_reports_spawn_and_exit() {
    use termigator_core::proc::supervisor::{SupEvent, Supervisor};
    let sup = Supervisor::new();
    let rx = sup.take_receiver().expect("receiver");
    let argv = os_argv(&["/bin/sh", "-c", "echo ok"]);
    let attempt = begin_attempt(&sup, classify_ssh(&argv).0).expect("begins");
    let done = run_blocking_on(&sup, attempt, &argv, BTreeMap::new(), 10).expect("done");
    assert_eq!(done.rc, 0);
    let events: Vec<SupEvent> = rx.try_iter().collect();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, SupEvent::AttemptSpawned { .. })),
        "{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, SupEvent::AttemptExited { status: 0, .. })),
        "{events:?}"
    );
    assert!(sup.entry(attempt).is_none(), "resolved attempt is removed");
}

/// A runner refusal in `run_blocking_on` is the 127 `Done` with the error text,
/// reported as `spawn_failed()` — the attempt is resolved (removed).
#[test]
fn run_blocking_on_reports_a_failed_spawn() {
    use termigator_core::proc::supervisor::Supervisor;
    let sup = Supervisor::new();
    let argv = os_argv(&["/nonexistent/termigator-nope"]);
    let attempt = begin_attempt(&sup, classify_ssh(&argv).0).expect("begins");
    let done = run_blocking_on(&sup, attempt, &argv, BTreeMap::new(), 10).expect("done");
    assert_eq!(done.rc, 127);
    assert!(
        String::from_utf8_lossy(&done.err).contains("cannot start"),
        "{}",
        String::from_utf8_lossy(&done.err)
    );
    assert!(sup.entry(attempt).is_none(), "resolved attempt is removed");
}

// ---- Stage 2.1g: the as-user shell start parked at the gate ----------------------------------

/// The release rule for a shell start parked at the gate (U3/U4): a release whose
/// round no longer matches the parked one is stale — the start was cancelled or
/// replaced, so it is abandoned (the attempt withdrawn, the env wiped) instead of
/// being spawned.
#[test]
fn a_parked_shell_start_of_another_round_is_stale() {
    use super::as_user::stale_parked;
    assert!(
        !stale_parked(3, 3),
        "the current round is still the parked one"
    );
    assert!(stale_parked(3, 4), "a gen bump abandons the parked start");
    assert!(
        stale_parked(4, 3),
        "a release behind the current round is stale too"
    );
}

/// The field half of the terminal-user contract (audit 2 D-4): every `u.<field>` the Files
/// banners read from `terminalUser` is a key of the JSON `user_probe_done`
/// (termigator-core/src/remote/files/side.rs) puts into `FilesEffect::UserProbed`. A renamed key
/// would hide the "runs as another user" notice instead of failing anywhere.
#[test]
fn qml_terminal_user_fields_are_sent_by_user_probed() {
    use crate::qml_contract::{fields_read, function_body, literal_keys, qml};

    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../termigator-core/src/remote/files/side.rs"),
    )
    .expect("termigator-core/src/remote/files/side.rs");
    let sent = literal_keys(function_body(&source, "fn user_probe_done("));

    let read: std::collections::BTreeSet<String> =
        ["files/FilesBanners.qml", "files/FilesSidePanel.qml"]
            .iter()
            .flat_map(|file| fields_read(&qml(file), "u"))
            .collect();

    assert!(!sent.is_empty() && !read.is_empty(), "no keys parsed");
    let missing: Vec<&String> = read.difference(&sent).collect();
    assert!(
        missing.is_empty(),
        "terminalUser: the Files banners read u.{missing:?}, which `user_probe_done` does not \
         send (keys: {sent:?})"
    );
}
