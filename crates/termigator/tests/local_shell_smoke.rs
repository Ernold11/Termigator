//! `qml/shell/LocalShellCheck.qml` offscreen on every platform: the default local shell starts,
//! `echo TG_LOCAL_OK` sent to its pty comes back in the session's history, and the window's grab
//! is written. No `cfg(unix)`: on Windows this is the ConPTY path, where the app answers the
//! child's `ESC[6n` itself and the check only has to see the text arrive.

mod common;

use std::fs;
use std::path::PathBuf;

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

const CONFIG: &str =
    "window:\n  confirm_close: false\n  confirm_close_tab: false\n  width: 1000\n  height: 700\n";
const CHECK: &str = "--smoke-check=shell/LocalShellCheck.qml";

#[test]
fn local_shell_answers_offscreen() {
    // A private HOME: the developer's login-shell profile must not change the test's shell.
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("termigator-local-shell-home");
    fs::create_dir_all(&home).expect("home dir");
    let home = home.to_str().expect("utf-8 path").to_owned();
    let mut env: Vec<(&str, &str)> = Vec::new();
    if cfg!(unix) {
        env.push(("HOME", &home));
    }
    let mut run = common::launch_env("local-shell", CONFIG, &[CHECK], &env);
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(
        log.contains("local shell check: TG_LOCAL_OK seen"),
        "the shell never printed the marker, stderr:\n{log}"
    );
    let shot = fs::metadata(&run.shot).map(|m| m.len()).unwrap_or(0);
    assert!(shot > 0, "no grab at {}", run.shot.display());
}
