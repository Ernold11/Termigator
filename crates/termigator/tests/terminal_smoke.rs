//! `qml/terminal/TerminalSmoke.qml` offscreen. Real sessions (a `cat` or a short script behind
//! each tab): output, keys, zoom, find, paste, the context menu, OSC 7, the distro, startup
//! commands, the session log and the recording, the "Session stopped" overlay with R and Enter,
//! auto-reconnect, bell / activity marks, MultiExec, settings applied to open tabs. This side reads
//! what the check wrote to disk and what the config became.
mod common;

use std::fs;
use std::path::PathBuf;

use termigator_core::config::doc::{self, Value};
use termigator_core::config::model::value_str;

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

const CONFIG: &str = "window:\n  confirm_close: false\n  confirm_close_tab: false\n  width: 1000\n  height: 700\n\
                      connections:\n- {label: dist, host: dh}\n";
const CHECK: &str = "--smoke-check=terminal/TerminalSmoke.qml";

/// Runs the check; the app's one pty wiring (a reader thread feeds the session, input and
/// resizes go back through Rust).
fn check(name: &str, env: &[(&str, &str)]) {
    let git_bash = if cfg!(windows) {
        let Some(bash) = common::git_bash() else {
            return;
        };
        Some(bash)
    } else {
        None
    };
    // An empty HOME: the developer's ~/.local/share/konsole schemes would set the background opacity.
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("termigator-{name}-home"));
    fs::create_dir_all(&home).expect("home dir");
    let home = home.to_str().expect("utf-8 path");
    let shell_env = PathBuf::from(home).join("terminal-smoke.sh");
    fs::write(
        &shell_env,
        r#"
ssh() {
    case "$*" in
        *'logs --tail 500 -f 0123456789ab') printf 'CONTAINER_LOG_SAMPLE\n'; sleep 1; return 1;; # podman after Ctrl+C
        *'logs --tail 500 -f 0123456789ac') printf 'CONTAINER_LOG_FAILED\n'; return 255;;
        *'logs --tail 500 -f 0123456789ad') seq 200; echo LOG_FIRST; sleep 4; echo LOG_LATER; exec sleep 300;;
        *'logs --tail 500 -f 0123456789ae') docker() { exec sleep 300; }; eval "${@: -1}";; # has logged nothing
        *footer-test.invalid*) printf '\033]7;file://footer-test.invalid/tmp\007'; exec cat;;
        *) return 1;;
    esac
}
"#,
    )
    .expect("stub SSH shell function");
    let shell_env = shell_env.to_str().expect("UTF-8 path");
    let bash_env = if cfg!(windows) {
        std::borrow::Cow::Owned(shell_env.replace('\\', "/"))
    } else {
        std::borrow::Cow::Borrowed(shell_env)
    };
    let mut env: Vec<_> = [
        ("HOME", home),
        ("BASH_ENV", bash_env.as_ref()),
        ("TERMIGATOR_FOOTER_SHELL", "1"),
    ]
    .into_iter()
    .chain(env.iter().copied())
    .collect();
    // The default offscreen screen is too narrow for flood markers after a split at 15 pt, and
    // the last step widens the window.
    let platform = common::offscreen_config(
        "terminal-smoke-screen.json",
        r#"{"screens": [{"name": "wide", "x": 0, "y": 0, "width": 1920, "height": 1080}]}"#,
    );
    env.push(("QT_QPA_PLATFORM", platform.as_str()));
    let mut config = CONFIG.replace("width: 1000", "width: 1400");
    let mut argv = vec![CHECK];
    let (bash_arg, path);
    if let Some(bash_exe) = &git_bash {
        let bash = bash_exe.to_str().expect("UTF-8 Git bash path");
        // Windows normally copies on selection; the middle-click check needs the original clipboard.
        config.push_str(&format!(
            "\nlaunch: {{shell_executable: '{}', copy_on_select: false}}\n",
            bash.replace('\'', "''")
        ));
        let command = termigator_core::shell::join(&[bash, "-c"]);
        bash_arg = format!("--smoke-bash={command}");
        argv.push(&bash_arg);
        let bin = PathBuf::from(home).join("bin");
        common::build_windows_ssh(&bin);
        path = common::git_bash_path(bash_exe, Some(&bin));
        env.extend([
            ("PATH", path.to_str().expect("UTF-8 test PATH")),
            ("TERMIGATOR_TEST_SSH_BASH", bash),
            ("USERPROFILE", home),
        ]);
    }

    let mut run = common::launch_env(name, &config, &argv, &env);
    let status = run.wait(90, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(
        log.contains("U4_DONE"),
        "the check did not finish, stderr:\n{log}"
    );

    let dir: PathBuf = run.shot.parent().expect("test dir").to_owned();
    let text = fs::read_to_string(dir.join("u4.log")).expect("the session log");
    assert!(text.contains("### Termigator session log start "), "{text}");
    assert!(text.contains("LOGGED_TEXT"), "{text}");
    assert!(!text.contains("AFTER_SINKS_STOPPED"), "{text}");

    let cast = fs::read_to_string(dir.join("u4.cast")).expect("the recording");
    let first = cast.lines().next().expect("a header line");
    assert!(
        first.contains("\"version\": 2") && first.contains("\"width\""),
        "{first}"
    );
    assert!(cast.contains("REC_TEXT"), "{cast}");
    assert!(!cast.contains("AFTER_SINKS_STOPPED"), "{cast}");

    let output = fs::read_to_string(dir.join("live-log.log")).expect("saved log window output");
    assert!(
        output.contains("LOG_FIRST") && !output.contains("LOG_LATER"),
        "{output}"
    );

    // The distro went into the saved entry (the connections live in session.yaml).
    let session = fs::read_to_string(run.config.join("session.yaml")).expect("session.yaml");
    let Ok(Value::Seq(conns)) = doc::load(&session) else {
        panic!("no connections:\n{session}");
    };
    assert_eq!(
        conns[0].get("distro").map(value_str).as_deref(),
        Some("ubuntu"),
        "{session}"
    );
    // Settings → Apply was saved.
    let saved = fs::read_to_string(run.config.join("config.yaml")).expect("config.yaml");
    let cfg = doc::load(&saved).expect("saved yaml");
    assert_eq!(
        cfg.get("launch")
            .and_then(|l| l.get("font_size"))
            .map(value_str)
            .as_deref(),
        Some("15"),
        "{saved}"
    );
}

#[test]
fn terminal_tabs_offscreen() {
    check("u4-terminal", &[]);
}
