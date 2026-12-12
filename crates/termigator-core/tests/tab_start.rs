//! The pure tab start: the QML request and the launch section mapped to a `PtySpec`.

use std::path::PathBuf;

use serde_json::json;
use termigator_core::config::doc::Value;
use termigator_core::proc::pty::ShellCommand;
use termigator_core::proc::tab_start::{DEFAULT_TERM, tab_start};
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
