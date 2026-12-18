//! The setup window (`qml/shell/SetupDialog.qml`): opens on the first start and until it is
//! answered, never by itself afterwards; what Skip, Finish and the banner store.

mod common;

use std::fs;
use std::path::PathBuf;

/// One start with `config` as config.yaml (None: a first start); returns the config.yaml and
/// session.yaml it left ("" = none).
fn run(check: &str, config: Option<&str>) -> (String, String) {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("setup-home-{check}"));
    fs::create_dir_all(home.join(".ssh")).expect("home");
    fs::write(
        home.join(".ssh/config"),
        "Host a\n  HostName 10.0.0.1\nHost b\n  HostName 10.0.0.2\n",
    )
    .expect("ssh config");
    let home = home.to_string_lossy().into_owned();
    let files: Vec<_> = config.map(|c| ("config.yaml", c)).into_iter().collect();
    let mut run = common::launch_files(
        &format!("setup-{check}"),
        &files,
        &[
            "--smoke-check=shell/SetupSmoke.qml",
            &format!("--setup-run={check}"),
        ],
        &[
            ("HOME", &home),
            ("USERPROFILE", &home),
            ("XDG_DATA_HOME", &home),
        ],
    );
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(
        status.success() && log.contains("termigator setup smoke: done"),
        "{check}: exit {status}, stderr:\n{log}"
    );
    let read = |f: &str| fs::read_to_string(run.config.join(f)).unwrap_or_default();
    (read("config.yaml"), read("session.yaml"))
}

#[test]
fn opens_until_answered_then_only_from_the_menu() {
    let (config, _) = run("quit", None);
    assert!(config.contains("setup_done: false"), "{config}");
    let (config, session) = run("skip", Some(&config));
    assert!(config.contains("setup_done: true"), "{config}");
    assert!(config.contains("check_updates: false"), "{config}");
    assert_eq!(session, "", "Skip imported something");
    let (config, session) = run("menu", Some(&config));
    for set in [
        "ui_theme: dark",
        "accent_color: '#b875dc'",
        "sidebar_side: right",
        "paste_on_right_click: true",
        "session_restore: true",
    ] {
        assert!(config.contains(set), "{set}:\n{config}");
    }
    assert!(config.contains("check_updates: false"), "{config}");
    assert!(
        session.contains("10.0.0.1") && session.contains("10.0.0.2"),
        "{session}"
    );
}

#[test]
fn choosing_colors_keeps_the_window_height() {
    run("hint", None);
}

#[test]
fn finish_with_the_defaults_stores_only_the_answer() {
    let (config, session) = run("finish", None);
    assert!(config.contains("setup_done: true"), "{config}");
    for key in ["single_instance", "bell_sound", "ui_theme", "accent_color"] {
        assert!(!config.contains(key), "{key} frozen:\n{config}");
    }
    assert_eq!(session, "");
}

#[test]
fn an_older_config_is_offered_the_setup_once() {
    let (config, _) = run("offer", Some("window: {confirm_close: false}\n"));
    assert!(config.contains("setup_done: true"), "{config}");
}

#[test]
fn reading_other_programs_asks_first() {
    // The check itself fails when anything is imported before the answer or after Skip Import.
    let (config, _) = run("ask", None);
    assert!(config.contains("setup_done: true"), "{config}");
}
