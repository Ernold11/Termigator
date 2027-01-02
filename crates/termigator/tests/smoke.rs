//! Launches the real binary offscreen in smoke-test mode (`TERMIGATOR_SMOKE_TEST`, see
//! `src/shell_qobj.rs` and `qml/shell/SmokeCheck.qml`) with a private config dir and control
//! socket. The QML side checks menus, toolbar, keys, the shortcut list, the status bar, dialog
//! sizes and the close question; this side sends `toggle` over the socket (control-socket protocol) and checks
//! that the window quit through the close path and saved its geometry.

mod common;

use std::fs;

use termigator_core::single_instance;

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

#[test]
fn qml_errors_finds_our_errors_only() {
    let log = "\
qrc:/qt/qml/Termigator/qml/sidebar/Sidebar.qml:42: TypeError: Cannot read property 'x' of null
qrc:/qt/qml/org/kde/desktop/TabBar.qml:33: TypeError: Cannot read property 'height' of null
qrc:/qt/qml/Termigator/qml/panes/PaneView.qml:228:29: QML TabButton: Binding loop detected for property \"width\"
This plugin does not support propagateSizeHints()
qt.qml.propertyCache.append: Member fillColor overrides a member of the base object
qrc:/qt/qml/Termigator/qml/panes/PanesArea.qml:181: RangeError: Maximum call stack size exceeded
qrc:/qt/qml/Termigator/qml/panes/PaneView.qml:300: ReferenceError: foo is not defined
qrc:/qt/qml/Termigator/qml/panes/PaneView.qml:12: Unable to assign [undefined] to int
qrc:/qt/qml/org/kde/desktop/PaneView.qml:12: Unable to assign [undefined] to int
qrc:/qt/qml/Termigator/qml/shell/ShellWindow.qml:12: Error: Cannot assign to non-existent property \"bar\"
qml: termigator layout: checking MasterPassword
qrc:/qt/qml/org/kde/desktop/SplitView.qml:1551385120: RangeError: Maximum call stack size exceeded.
";
    let errors = common::qml_errors(log);
    assert_eq!(
        errors,
        [
            "qrc:/qt/qml/Termigator/qml/sidebar/Sidebar.qml:42: TypeError: Cannot read property 'x' of null",
            "qrc:/qt/qml/Termigator/qml/panes/PanesArea.qml:181: RangeError: Maximum call stack size exceeded",
            "qrc:/qt/qml/Termigator/qml/panes/PaneView.qml:300: ReferenceError: foo is not defined",
            "qrc:/qt/qml/Termigator/qml/panes/PaneView.qml:12: Unable to assign [undefined] to int",
            "qrc:/qt/qml/Termigator/qml/shell/ShellWindow.qml:12: Error: Cannot assign to non-existent property \"bar\"",
            "qrc:/qt/qml/org/kde/desktop/SplitView.qml:1551385120: RangeError: Maximum call stack size exceeded.",
        ]
    );
}

#[test]
fn shell_window_runs_offscreen() {
    // A config file exists, so no first-run notice.
    // TERMIGATOR_ALT_MENU: the Windows lone-Alt menu, so the check can press it here.
    let mut run = common::launch_env(
        "u1-smoke",
        "window:\n  width: 800\n",
        &[],
        &[("TERMIGATOR_ALT_MENU", "1")],
    );
    let socket = run.socket.clone();
    let mut sent = false;
    let status = run.wait(60, |log| {
        if !sent && log.contains("termigator smoke: ready") {
            let ok = single_instance::send(&socket, "toggle", "").expect("valid command");
            assert!(ok, "the running window did not answer ok");
            sent = true;
        }
    });
    let (config, shot) = (&run.config, &run.shot);
    let log = run.log();

    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(sent, "never ready, stderr:\n{log}");
    assert!(
        log.contains("termigator smoke: remote=toggle"),
        "stderr:\n{log}"
    );
    let size = fs::metadata(shot).map(|m| m.len()).unwrap_or(0);
    assert!(size > 0, "no window grab at {}", shot.display());
    let saved = fs::read_to_string(config.join("config.yaml")).expect("config.yaml");
    assert!(saved.contains("height:"), "geometry not saved:\n{saved}");
    // SmokeCheck.qml rebinds Previous tab in the shortcuts dialog.
    assert!(
        saved.contains("shortcuts:")
            && saved.contains("view.prev_tab:")
            && saved.contains("Ctrl+Shift+F7"),
        "shortcuts not saved:\n{saved}"
    );
    assert!(
        saved.contains("SmokeDialog"),
        "dialog size not saved:\n{saved}"
    );
    assert!(!socket.exists(), "control socket left behind");
}

/// The app is English only; Qt's and KDE's libraries load their own translations, so a Polish
/// system showed "Tak / Nie" under an English question.
#[cfg(target_os = "linux")]
#[test]
fn standard_texts_stay_english_on_a_polish_system() {
    let mut run = common::launch_env(
        "english",
        "{}\n",
        &["--smoke-check=shell/EnglishCheck.qml"],
        &[
            ("LANG", "pl_PL.UTF-8"),
            ("LC_ALL", "pl_PL.UTF-8"),
            ("LANGUAGE", "pl"),
        ],
    );
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(
        log.contains("texts Yes, Cancel, Restore Defaults, Ctrl+Shift+Left"),
        "{log}"
    );
}
