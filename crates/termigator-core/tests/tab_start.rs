//! The pure tab start: the QML request and the launch section mapped to a `PtySpec`, plus the
//! gate decision after the start (`gate_argv`, `after_gate`, `ungate`) and the session state
//! the launch is seeded with.

use std::path::PathBuf;

use serde_json::json;
use termigator_core::config::doc::{self, Value};
use termigator_core::proc::pty::{SessionSpec as PtySpec, ShellCommand, Size};
use termigator_core::proc::tab_start::{
    DEFAULT_TERM, GateAnswer, StartStep, after_gate, gate_argv, osc7_prompt, session_spec,
    tab_start, ungate, ungated_line, waiting_text,
};
use termigator_core::shell::quote;
use termigator_core::text::osc7::tracking_remote_command;

const HOME: &str = "/home/tester";

fn launch(pairs: &[(&str, serde_json::Value)]) -> Value {
    let map = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect::<serde_json::Map<_, _>>();
    Value::from_json(&serde_json::Value::Object(map))
}

fn home() -> PathBuf {
    PathBuf::from(HOME)
}

/// The command line the spec runs, for assertions that hold on every platform.
fn command_text(command: &ShellCommand) -> String {
    match command {
        ShellCommand::BashLc(line) => line.clone(),
        ShellCommand::LoginShell(exe) => exe.clone(),
        ShellCommand::Argv(argv) => argv.join(" "),
    }
}

#[test]
fn default_term_when_the_launch_section_has_none() {
    let out = tab_start(&json!({}), &launch(&[]), "/bin/bash", None, home(), |_| {
        false
    });
    assert_eq!(out.spec.term.as_deref(), Some(DEFAULT_TERM));
    assert_eq!(out.spec.cwd, home());
}

#[test]
fn blank_or_spaced_term_falls_back_to_the_default() {
    for term in ["", "   "] {
        let opts = launch(&[("term", serde_json::Value::String(term.to_owned()))]);
        let out = tab_start(&json!({}), &opts, "/bin/bash", None, home(), |_| false);
        assert_eq!(out.spec.term.as_deref(), Some(DEFAULT_TERM), "{term:?}");
    }
    let opts = launch(&[("term", serde_json::Value::Null)]);
    let out = tab_start(&json!({}), &opts, "/bin/bash", None, home(), |_| false);
    assert_eq!(out.spec.term.as_deref(), Some(DEFAULT_TERM));
    let opts = launch(&[("term", serde_json::json!("  screen-256color  "))]);
    let out = tab_start(&json!({}), &opts, "/bin/bash", None, home(), |_| false);
    assert_eq!(out.spec.term.as_deref(), Some("screen-256color"));
}

#[test]
fn only_text_env_values_become_secrets() {
    // A connection tab: the Windows PROMPT injection (local tabs only) stays out of the list.
    let req = json!({
        "conn": {"host": "h"},
        "env": {"A": "one", "B": 2, "C": true, "D": null, "E": "two"}
    });
    let out = tab_start(&req, &launch(&[]), "/bin/bash", None, home(), |_| false);
    let env: Vec<(String, String)> = out
        .spec
        .extra_env
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                String::from_utf8(v.expose().to_vec()).expect("utf-8"),
            )
        })
        .collect();
    assert_eq!(
        env,
        vec![
            ("A".to_owned(), "one".to_owned()),
            ("E".to_owned(), "two".to_owned())
        ]
    );
}

#[test]
fn size_is_80x24_by_default_and_taken_from_the_request() {
    let out = tab_start(&json!({}), &launch(&[]), "/bin/bash", None, home(), |_| {
        false
    });
    assert_eq!((out.spec.size.cols, out.spec.size.rows), (80, 24));

    let out = tab_start(
        &json!({"cols": 132, "rows": 43}),
        &launch(&[]),
        "/bin/bash",
        None,
        home(),
        |_| false,
    );
    assert_eq!((out.spec.size.cols, out.spec.size.rows), (132, 43));

    // Zero is not a size: it falls back like a missing value.
    let out = tab_start(
        &json!({"cols": 0, "rows": 0}),
        &launch(&[]),
        "/bin/bash",
        None,
        home(),
        |_| false,
    );
    assert_eq!((out.spec.size.cols, out.spec.size.rows), (80, 24));
}

#[test]
fn a_tracked_inner_gets_a_plain_variant() {
    let tracked = format!("ssh host {}", quote(&tracking_remote_command()));
    let out = tab_start(
        &json!({"inner": tracked}),
        &launch(&[]),
        "/bin/bash",
        None,
        home(),
        |_| false,
    );
    let plain = out.plain_inner.as_deref().expect("plain inner");
    assert!(out.inner.contains("base64 -d"));
    assert!(!plain.contains("base64 -d"));
    // Not needed yet: the tracked line runs.
    assert!(command_text(&out.spec.command).contains("base64 -d"));
}

#[test]
fn a_line_whose_tracking_failed_starts_plainly() {
    let tracked = format!("ssh host {}", quote(&tracking_remote_command()));
    let seen = tracked.clone();
    let out = tab_start(
        &json!({"inner": tracked}),
        &launch(&[]),
        "/bin/bash",
        None,
        home(),
        |inner| inner == seen,
    );
    let plain = out.plain_inner.as_deref().expect("plain inner");
    assert!(!command_text(&out.spec.command).contains("base64 -d"));
    // Windows runs an argv, so the command text is not the line itself there.
    if cfg!(not(windows)) {
        assert_eq!(command_text(&out.spec.command), plain);
    }
}

#[test]
fn request_cwd_is_the_tabs_working_folder() {
    let out = tab_start(
        &json!({"cwd": "/tmp/some folder"}),
        &launch(&[]),
        "/bin/bash",
        None,
        home(),
        |_| false,
    );
    assert_eq!(out.spec.cwd, PathBuf::from("/tmp/some folder"));
    let out = tab_start(
        &json!({"cwd": ""}),
        &launch(&[]),
        "/bin/bash",
        None,
        home(),
        |_| false,
    );
    assert_eq!(out.spec.cwd, home());
}

#[test]
fn empty_inner_is_the_default_login_shell() {
    let out = tab_start(&json!({}), &launch(&[]), "/bin/bash", None, home(), |_| {
        false
    });
    assert!(out.inner.is_empty());
    assert!(out.plain_inner.is_none());
    assert_eq!(
        out.spec.command,
        ShellCommand::LoginShell("/bin/bash".to_owned())
    );
}

/// Windows: a local tab puts an OSC 7 report in front of cmd's prompt so Files can follow it; a
/// prompt that already reports (`]7;`) and a connection tab are left alone.
#[cfg(windows)]
#[test]
fn a_local_windows_tab_reports_its_folder_through_prompt() {
    let prompt_of = |req: serde_json::Value, prompt: Option<&str>| {
        tab_start(&req, &launch(&[]), "cmd.exe", prompt, home(), |_| false)
            .spec
            .extra_env
            .iter()
            .find(|(k, _)| k == "PROMPT")
            .map(|(_, v)| String::from_utf8(v.expose().to_vec()).expect("utf-8"))
    };
    assert_eq!(
        prompt_of(json!({}), None).as_deref(),
        Some("$E]7;file://localhost/$P$E\\$P$G")
    );
    assert_eq!(
        prompt_of(json!({}), Some("[$T] $P$G")).as_deref(),
        Some("$E]7;file://localhost/$P$E\\[$T] $P$G")
    );
    assert_eq!(prompt_of(json!({}), Some("$E]7;x$E\\$G")), None);
    assert_eq!(prompt_of(json!({"conn": {"host": "h"}}), None), None);
}

// ---- the gate's start decisions -------------------------------------------------------------

fn spec(command: ShellCommand) -> PtySpec {
    PtySpec {
        command,
        extra_env: Vec::new(),
        term: None,
        size: Size { cols: 80, rows: 24 },
        cwd: PathBuf::from("/"),
    }
}

fn conn(text: &str) -> Value {
    doc::load(text).expect("test yaml")
}

const GATED: &str = "sshpass -e ssh -o ControlMaster=auto u@h.invalid";

#[test]
fn gate_argv_only_for_a_splittable_bash_lc() {
    assert_eq!(
        gate_argv(&spec(ShellCommand::LoginShell("/bin/bash".into()))),
        None,
        "a login shell is not a gated line"
    );
    assert_eq!(
        gate_argv(&spec(ShellCommand::Argv(vec![
            "ssh".into(),
            "u@h.invalid".into()
        ]))),
        None,
        "a Windows argv is not a gated line"
    );
    assert_eq!(
        gate_argv(&spec(ShellCommand::BashLc(
            "ssh -o 'unbalanced u@h.invalid".into()
        ))),
        None,
        "an unsplittable line is never gated"
    );
    assert_eq!(
        gate_argv(&spec(ShellCommand::BashLc(GATED.into()))),
        Some(vec![
            "sshpass".into(),
            "-e".into(),
            "ssh".into(),
            "-o".into(),
            "ControlMaster=auto".into(),
            "u@h.invalid".into(),
        ])
    );
}

#[test]
fn after_gate_run_launches_the_spec_unchanged() {
    match after_gate(
        spec(ShellCommand::BashLc(GATED.into())),
        None,
        GateAnswer::Run,
    ) {
        StartStep::Launch(spec) => {
            assert_eq!(spec.command, ShellCommand::BashLc(GATED.into()));
        }
        StartStep::Park { .. } => panic!("Run must launch"),
    }
}

#[test]
fn after_gate_ungated_rewrites_the_single_control_master() {
    match after_gate(
        spec(ShellCommand::BashLc(GATED.into())),
        None,
        GateAnswer::Ungated,
    ) {
        StartStep::Launch(spec) => assert_eq!(
            spec.command,
            ShellCommand::BashLc("sshpass -e ssh -o ControlMaster=no u@h.invalid".to_owned())
        ),
        StartStep::Park { .. } => panic!("Ungated must launch"),
    }
}

#[test]
fn after_gate_ungated_keeps_a_line_with_two_control_masters() {
    let line = "ssh -o ControlMaster=auto -o X=ControlMaster=auto u@h.invalid";
    match after_gate(
        spec(ShellCommand::BashLc(line.into())),
        None,
        GateAnswer::Ungated,
    ) {
        StartStep::Launch(spec) => {
            assert_eq!(
                spec.command,
                ShellCommand::BashLc(line.into()),
                "two occurrences: the rewrite could target the wrong one"
            );
        }
        StartStep::Park { .. } => panic!("Ungated must launch"),
    }
}

#[test]
fn after_gate_wait_parks_the_unchanged_spec_with_user_at_host() {
    let conn = conn("host: h.example\nuser: adam\n");
    match after_gate(
        spec(ShellCommand::BashLc(GATED.into())),
        Some(&conn),
        GateAnswer::Wait,
    ) {
        StartStep::Park { spec, overlay } => {
            assert_eq!(spec.command, ShellCommand::BashLc(GATED.into()));
            assert_eq!(overlay, "Waiting for another login to adam@h.example…");
        }
        StartStep::Launch(_) => panic!("Wait must park"),
    }
}

#[test]
fn ungate_leaves_argv_and_login_shell_alone() {
    let login = ShellCommand::LoginShell("/bin/bash".into());
    assert_eq!(ungate(spec(login.clone())).command, login);
    let argv = ShellCommand::Argv(vec!["ssh".into(), "-oControlMaster=auto".into()]);
    assert_eq!(ungate(spec(argv.clone())).command, argv);
}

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
        waiting_text(Some(&conn("host: h.example\nuser: adam\n"))),
        "Waiting for another login to adam@h.example…"
    );
    assert_eq!(
        waiting_text(Some(&conn("host: h.example\n"))),
        "Waiting for another login to h.example…"
    );
    assert_eq!(
        waiting_text(Some(&conn("user: adam\n"))),
        "Waiting for another login to adam@…",
        "an entry without a host still names its user"
    );
    assert_eq!(
        waiting_text(None),
        "Waiting for another login to …",
        "no connection: an unnamed login"
    );
}

#[test]
fn session_spec_reads_title_attempt_and_has_connection() {
    let conn = conn("host: h\n");
    let spec = session_spec(
        &json!({"title": "web", "attempt": 2}),
        Some(&conn),
        None,
        false,
    );
    assert_eq!(spec.title, "web");
    assert_eq!(spec.reconnect_attempt, 2);
    assert!(spec.has_connection);
    assert!(spec.log_path.is_none());

    let local = session_spec(&json!({}), None, None, false);
    assert_eq!(local.title, "");
    assert_eq!(local.reconnect_attempt, 0);
    assert!(!local.has_connection);
}

#[test]
fn session_spec_attempt_out_of_u32_range_is_zero() {
    let req = json!({"attempt": u64::from(u32::MAX) + 1});
    assert_eq!(session_spec(&req, None, None, false).reconnect_attempt, 0);
}

#[test]
fn session_spec_auto_reconnect_only_for_true() {
    for text in ["auto_reconnect: 'yes'\n", "auto_reconnect: 1\n"] {
        assert!(
            !session_spec(&json!({}), Some(&conn(text)), None, false).auto_reconnect,
            "{text:?} is not a literal true"
        );
    }
    assert!(
        session_spec(
            &json!({}),
            Some(&conn("auto_reconnect: true\n")),
            None,
            false
        )
        .auto_reconnect
    );
}

#[test]
fn session_spec_startup_only_when_truthy() {
    let empty = conn("startup_commands: ''\n");
    assert_eq!(
        session_spec(&json!({}), Some(&empty), None, false).startup_commands,
        None
    );
    let set = conn("startup_commands: 'cd /srv'\n");
    assert_eq!(
        session_spec(&json!({}), Some(&set), None, false)
            .startup_commands
            .as_deref(),
        Some("cd /srv")
    );
}

#[test]
fn session_spec_drops_plain_inner_when_already_plain() {
    assert_eq!(
        session_spec(&json!({}), None, Some("plain".into()), true).plain_inner,
        None
    );
    assert_eq!(
        session_spec(&json!({}), None, Some("plain".into()), false)
            .plain_inner
            .as_deref(),
        Some("plain")
    );
}

#[test]
fn osc7_prompt_defaults_and_skips_an_existing_osc7() {
    assert_eq!(
        osc7_prompt(None),
        Some("$E]7;file://localhost/$P$E\\$P$G".to_owned())
    );
    assert_eq!(
        osc7_prompt(Some("[$P$G]")),
        Some("$E]7;file://localhost/$P$E\\[$P$G]".to_owned())
    );
    assert_eq!(
        osc7_prompt(Some("$E]7;file://localhost/$P$E\\$P$G")),
        None,
        "a prompt that already reports OSC 7 is left alone"
    );
}
