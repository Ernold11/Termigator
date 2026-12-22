//! `qml/terminal/PasteSmoke.qml` offscreen on every platform: each paste gesture (keys, mouse,
//! menus, the multiline question, MultiExec, a detached window) reaches the pty exactly once.
//! No `cfg(unix)`: double pastes showed up on Windows, so it runs on ConPTY too.

mod common;

use std::fs;
use std::path::PathBuf;

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

const CONFIG: &str =
    "window:\n  confirm_close: false\n  confirm_close_tab: false\n  width: 1000\n  height: 700\n";
const CHECK: &str = "--smoke-check=terminal/PasteSmoke.qml";

#[test]
fn every_paste_gesture_pastes_once() {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("termigator-paste-home");
    fs::create_dir_all(&home).expect("home dir");
    let home = home.to_str().expect("utf-8 path").to_owned();
    let mut env: Vec<(&str, &str)> = Vec::new();
    // A plain `sh` echoes what it gets and nothing else; on Windows `cmd` is set below.
    if cfg!(unix) {
        env.push(("HOME", &home));
        env.push(("SHELL", "/bin/sh"));
    }
    // The check's markers are comments of the shell: `cmd` on Windows, whatever WSL is installed.
    let shell = if cfg!(windows) {
        "launch:\n  shell: cmd\n"
    } else {
        ""
    };
    let config = format!("{CONFIG}{shell}");
    let mut run = common::launch_env("paste", &config, &[CHECK], &env);
    let status = run.wait(180, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(log.contains("gestures, each once"), "stderr:\n{log}");
}
