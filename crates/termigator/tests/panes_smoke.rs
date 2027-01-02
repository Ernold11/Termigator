//! `qml/panes/PanesSmoke.qml` offscreen, twice. The first run drives tabs, splits, the active
//! pane, rename, the tab keys and menus, detach / attach and closing, then quits through the
//! close path; this side checks the `last_session` it saved (no password). The second run
//! starts on that config and checks that the layout came back.

mod common;

use std::fs;

use termigator_core::config::doc::{self, Value};
use termigator_core::config::model::value_str;

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

// new_tab_picker: off, as on Linux (Windows defaults to the picker for File → New tab).
const CONFIG: &str = "window:\n  session_restore: true\n  new_tab_picker: false\n  confirm_close: false\n  confirm_close_tab: false\n  width: 1000\n  \
                      height: 700\n\
                      group_environments:\n  Prod: production\n\
                      connections:\n- {label: labelled, host: l, group: Prod}\n";
const STRESS_CONFIG: &str = "window:\n  new_tab_picker: false\n  confirm_close: false\n  confirm_close_tab: false\n  width: 1000\n  height: 700\n\
                             group_environments:\n  Prod: production\n\
                             connections:\n- {label: labelled, host: l, group: Prod}\n";
const CHECK: &str = "--smoke-check=panes/PanesSmoke.qml";

/// On Windows the pane layout needs a wider screen than offscreen's default of 800 px.
fn launch(name: &str, config: &str, args: &[&str]) -> common::Launched {
    let dir =
        std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("panes-{name}-home"));
    fs::create_dir_all(&dir).expect("private home");
    let home = dir.to_str().expect("UTF-8 home");
    let path = common::prepend_path(&[&dir]);
    let mut env = vec![
        ("HOME", home),
        ("PATH", path.to_str().expect("UTF-8 PATH")),
        ("SSH_AUTH_SOCK", ""),
    ];
    let platform;
    if cfg!(windows) {
        common::build_windows_ssh(&dir);
        platform = common::offscreen_config(
            "offscreen-wide.json",
            r#"{"screens": [{"name": "wide", "x": 0, "y": 0, "width": 1920, "height": 1080}]}"#,
        );
        env.extend([
            ("QT_QPA_PLATFORM", platform.as_str()),
            ("USERPROFILE", home),
        ]);
    } else {
        common::write_executable(&dir.join("ssh"), "#!/bin/sh\nexit 255\n");
    }
    common::launch_env(name, config, args, &env)
}

/// The titles of a snapshot's tab list.
fn titles(tabs: Option<&Value>) -> Vec<String> {
    match tabs {
        Some(Value::Seq(tabs)) => tabs
            .iter()
            .map(|t| t.get("title").map(value_str).unwrap_or_default())
            .collect(),
        _ => Vec::new(),
    }
}

#[test]
fn panes_tabs_detach_and_restore_offscreen() {
    let mut run = launch("u3-panes", CONFIG, &[CHECK]);
    // The scenario moves ~20 tabs between two windows; on a loaded machine it can pass 60 s
    // (the check itself has a 10 s per-step watchdog), so give the process room.
    let status = run.wait(120, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(
        !log.contains("RangeError"),
        "a JS stack overflow, stderr:\n{log}"
    );
    assert!(
        !log.lines()
            .any(|l| l.contains("PaneView.qml") && l.contains("Binding loop")),
        "the tab width loops through the bar's width, stderr:\n{log}"
    );
    assert!(
        log.contains("termigator u3: closed detached"),
        "quitting did not end the detached tab, stderr:\n{log}"
    );
    let shot = fs::metadata(&run.shot).map(|m| m.len()).unwrap_or(0);
    assert!(shot > 0, "no grab at {}", run.shot.display());

    let saved = fs::read_to_string(run.config.join("config.yaml")).expect("config.yaml");
    assert!(
        !saved.contains("secret"),
        "a password in the snapshot:\n{saved}"
    );
    let cfg = doc::load(&saved).expect("saved yaml");
    let snap = cfg.get("last_session").expect("last_session saved");
    assert_eq!(
        snap.get("split").map(value_str).as_deref(),
        Some("h"),
        "{saved}"
    );
    let Some(Value::Seq(kids)) = snap.get("children") else {
        panic!("no split children:\n{saved}");
    };
    assert_eq!(kids.len(), 2, "{saved}");
    assert_eq!(titles(kids[0].get("tabs")), ["Local shell", "gamma", "web"]);
    assert_eq!(kids[0].get("main"), Some(&Value::Bool(true)));
    let Some(Value::Seq(left)) = kids[0].get("tabs") else {
        panic!("no tabs");
    };
    let conn = left[2]
        .get("conn")
        .expect("the connection tab keeps its entry");
    assert!(conn.get("host").is_some() && conn.get("password").is_none());
    assert_eq!(
        titles(kids[1].get("tabs")),
        ["beta and a title longer than thirty-two characters"]
    );
    assert_eq!(titles(snap.get("detached")), ["gamma"]);
    let Some(Value::Seq(sizes)) = snap.get("sizes") else {
        panic!("no sizes");
    };
    assert_eq!(sizes.len(), 2);

    let mut again = launch("u3-restore", &saved, &[CHECK, "--u3-restore"]);
    let status = again.wait(120, |_| {});
    assert!(status.success(), "exit {status}, stderr:\n{}", again.log());
}

/// Container and guest tabs come back in the container, by name, not in the host's own shell.
#[test]
fn container_tabs_are_offered_saved_and_restored() {
    let config = "window: {session_restore: true, confirm_close: false, confirm_close_tab: false, width: 1000, height: 700}\n\
         launch: {ssh_control_master: false}\n\
         connections:\n\
         - {label: box, host: box.invalid, user: u, remote_command: own-command, local_forwards: ['8080:localhost:80']}\n";
    let mut run = launch("containers", config, &[CHECK, "--containers"]);
    let status = run.wait(60, |_| {});
    assert!(status.success(), "exit {status}, stderr:\n{}", run.log());
    let saved = fs::read_to_string(run.config.join("config.yaml")).expect("config.yaml");
    let cfg = doc::load(&saved).expect("saved yaml");
    let snap = cfg.get("last_session").expect("last_session saved");
    let titles = titles(snap.get("tabs")).join("|");
    assert_eq!(titles.split('|').count(), 3, "{saved}");
    assert!(!saved.contains("id: 0123456789ab"), "saved by ID:\n{saved}");
    assert!(
        !saved.contains("unsaved"),
        "a log window was saved:\n{saved}"
    );

    let mut again = launch(
        "containers-again",
        &saved,
        &[CHECK, "--containers-again", &titles],
    );
    let status = again.wait(60, |_| {});
    assert!(status.success(), "exit {status}, stderr:\n{}", again.log());
}

#[test]
fn directional_pane_focus_offscreen() {
    let mut run = launch(
        "pane-focus",
        "window:\n  width: 1000\n  height: 700\n",
        &["--smoke-check=panes/PaneFocusCheck.qml"],
    );
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
}

#[cfg(any(target_os = "linux", windows))]
#[test]
fn connect_side_by_side_skips_an_external_terminal_and_waits_for_one_vault_unlock() {
    use std::path::PathBuf;
    use termigator_core::vault::{create_vault, seal_connections};

    let tools = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("side-by-side-tools");
    fs::create_dir_all(&tools).unwrap();
    let marker = tools.join("external-opened");
    if marker.exists() {
        fs::remove_file(&marker).unwrap();
    }
    let platform;
    let mut env = vec![("SIDE_BY_SIDE_EXTERNAL", marker.to_str().unwrap())];
    if cfg!(windows) {
        // One stand-in for all: it records its arguments and stays up. Windows has no
        // external terminal: the entry that asks for one opens in a pane.
        for dir in [&tools.join("args"), &tools.join("pids")] {
            let _ = fs::remove_dir_all(dir);
            fs::create_dir_all(dir).unwrap();
        }
        common::build_windows_ssh(&tools);
        fs::copy(tools.join("ssh.exe"), tools.join("test-viewer.exe")).unwrap();
        platform = common::offscreen_config(
            "offscreen-side-by-side.json",
            r#"{"screens": [{"name": "wide", "x": 0, "y": 0, "width": 1920, "height": 1080}]}"#,
        );
        env.extend([
            ("QT_QPA_PLATFORM", platform.as_str()),
            ("TERMIGATOR_TEST_SSH_LOG_DIR", tools.to_str().unwrap()),
        ]);
    } else {
        for (name, script) in [
            ("ssh", "#!/bin/sh\nexec sleep 300\n"),
            ("test-viewer", "#!/bin/sh\nexec sleep 300\n"),
            (
                "test-terminal",
                "#!/bin/sh\nprintf '%s\\n' \"$1\" > \"$SIDE_BY_SIDE_EXTERNAL\"\n",
            ),
        ] {
            common::write_executable(&tools.join(name), script);
        }
    }
    let path = common::prepend_path(&[&tools]);
    env.push(("PATH", path.to_str().unwrap()));
    let mut cfg = doc::load(
        "window: {confirm_close: false, confirm_close_tab: false, width: 1200, height: 700, host_sort: az}\n\
         launch: {template: 'test-terminal {cmd_quoted}', ssh_control_master: false, rdp_client: test-viewer, vnc_client: test-viewer}\n\
         connections:\n\
         - {label: C db, user: test, host: db, password: password-c}\n\
         - {label: B external, user: test, host: ext, terminal: external}\n\
         - {label: A web, user: test, host: web, password: password-a}\n\
         - {label: D plain, user: test, host: d}\n\
         - {label: E plain, user: test, host: e}\n",
    )
    .unwrap();
    let (vault, key) = create_vault("test-master").unwrap();
    let Some(Value::Seq(entries)) = cfg.get_mut("connections") else {
        panic!("no connections");
    };
    assert_eq!(seal_connections(entries, &key).unwrap(), 2);
    doc::set_in(&mut cfg, &["vault"], vault);
    let mut run = common::launch_env(
        "side-by-side",
        &doc::dump(&cfg),
        &[CHECK, "--side-by-side"],
        &env,
    );
    let status = run.wait(30, |_| {});
    assert!(status.success(), "exit {status}, stderr:\n{}", run.log());
    if cfg!(windows) {
        return;
    }
    let command = fs::read_to_string(marker).expect("external terminal ran");
    assert!(command.contains("ext"), "{command}");
}

/// Splitting and detaching never tell a running program a size of a few cells on the way to the
/// new layout: ConPTY rewraps the screen for it and the text stays broken.
#[test]
fn a_running_terminal_gets_no_passing_sizes() {
    let mut run = launch(
        "pane-sizes",
        "window: {confirm_close: false, confirm_close_tab: false, width: 1200, height: 700}\n",
        &["--smoke-check=panes/PaneResizeCheck.qml"],
    );
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    let cast = fs::read_to_string(run.shot.with_file_name("sizes.cast")).expect("the recording");
    let sizes: Vec<(u32, u32)> = cast
        .lines()
        .filter_map(|l| {
            l.split_once("\"r\", \"")?
                .1
                .strip_suffix("\"]")?
                .split_once('x')
        })
        .map(|(c, r)| (c.parse().unwrap(), r.parse().unwrap()))
        .collect();
    assert!(sizes.len() >= 3, "too few resizes:\n{cast}");
    assert!(
        sizes.iter().all(|&(cols, rows)| cols >= 15 && rows >= 8),
        "passing sizes: {sizes:?}"
    );
}

/// Hiding the side panel or resizing the window scales the panes; the last one alone used to take
/// all of the room.
#[test]
fn split_panes_keep_their_proportions() {
    let mut run = launch(
        "pane-shares",
        "window: {confirm_close: false, confirm_close_tab: false, width: 1200, height: 700}\n",
        &["--smoke-check=panes/PaneSharesCheck.qml"],
    );
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
}

/// Docking tabs onto every side of random panes, 150 times: the app must not crash, and no
/// rebuild re-enters itself (a pane taking focus while the splitters were rebuilt re-ran the
/// rebuild until the JS stack overflowed, which the run survived).
#[test]
fn many_docks_do_not_crash() {
    let mut run = launch("u3-stress", STRESS_CONFIG, &[CHECK, "--u3-stress"]);
    let status = run.wait(120, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(
        !log.contains("RangeError"),
        "a JS stack overflow, stderr:\n{log}"
    );
}
