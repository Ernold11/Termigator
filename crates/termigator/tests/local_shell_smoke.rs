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

// Local shells (`cmd`, `powershell`) exist only on Windows; the check starts one, runs `cd` into a
// temp folder and verifies the terminal reports the cwd and the Files local pane lists it.
#[cfg(windows)]
fn local_cwd_follows(shell: &str) {
    let dir =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("termigator-local-cwd-{shell}"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("sub")).expect("temp dir");
    fs::write(dir.join("one.txt"), "one").expect("file one");
    fs::write(dir.join("sub/two.txt"), "two").expect("file two");
    let cd = format!("--cd={}", dir.display());
    let mut run = common::launch(
        &format!("local-cwd-{shell}"),
        CONFIG,
        &[
            "--smoke-check=files/LocalCwdCheck.qml",
            &format!("--shell={shell}"),
            &cd,
        ],
    );
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(!log.contains("FAILED"), "stderr:\n{log}");
}

#[cfg(windows)]
#[test]
fn local_cwd_follows_in_cmd() {
    local_cwd_follows("cmd");
}

#[cfg(windows)]
#[test]
fn local_cwd_follows_in_powershell() {
    local_cwd_follows("powershell");
}

/// The AppImage's `AppRun` starts the app with its own `LD_LIBRARY_PATH`: a shell (and so ssh, the
/// viewers …) must get the user's value, not that one.
#[cfg(target_os = "linux")]
#[test]
fn the_appimage_library_path_stays_in_the_app() {
    for (host, want) in [("", "unset"), ("/opt/mine", "/opt/mine")] {
        let name = format!(
            "local-shell-libs-{}",
            want.trim_matches('/').replace('/', "-")
        );
        let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-home"));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).expect("home dir");
        fs::write(
            home.join(".bash_profile"),
            "echo \"${LD_LIBRARY_PATH-unset} ${TERMIGATOR_HOST_LIBRARY_PATH-unset}\" >~/seen\n",
        )
        .expect("profile");
        let env = [
            ("HOME", home.to_str().expect("utf-8 path")),
            ("SHELL", "/bin/bash"),
            ("LD_LIBRARY_PATH", "/nonexistent/bundle"),
            ("TERMIGATOR_HOST_LIBRARY_PATH", host),
        ];
        let mut run = common::launch_env(&name, CONFIG, &[CHECK], &env);
        let status = run.wait(60, |_| {});
        assert!(status.success(), "exit {status}, stderr:\n{}", run.log());
        let seen = fs::read_to_string(home.join("seen")).expect("the shell read its profile");
        assert_eq!(seen.trim(), format!("{want} unset"));
    }
}
