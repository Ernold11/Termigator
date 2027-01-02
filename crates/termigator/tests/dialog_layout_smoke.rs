//! R11: dialogs keep their buttons below the content and inside the window, also when the window
//! is as small as it allows and when content grows while it is open
//! (`qml/shell/DialogLayoutCheck.qml`, offscreen): the frame dialogs, the stand-alone windows, the
//! popup dialogs and every settings page; in the light and the dark theme and on a 900×600
//! screen. With TERMIGATOR_LAYOUT_SHOTS=<dir> every state is grabbed to
//! <dir>/<run>-<dialog>-<state>.png for review.

mod common;

use termigator as _;

const CONNECTIONS: &str = "\
connections:
- {label: web, host: 127.0.0.1, port: 1, user: u}
";

fn check(run_name: &str, window: &str, env: &[(&str, &str)]) {
    let config = format!(
        "window: {{confirm_close: false, confirm_close_tab: false{window}}}\n{CONNECTIONS}"
    );
    let shots = std::env::var("TERMIGATOR_LAYOUT_SHOTS")
        .map(|d| format!("--layout-shots={d}/{run_name}"))
        .unwrap_or_default();
    let mut args = vec!["--smoke-check=shell/DialogLayoutCheck.qml"];
    if !shots.is_empty() {
        args.push(&shots);
    }
    let mut run = common::launch_env(run_name, &config, &args, env);
    let status = run.wait(240, |_| {});
    let log = run.log();
    assert!(
        log.contains("termigator layout check: done"),
        "the check did not finish, stderr:\n{log}"
    );
    let problems: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("termigator layout check:") && !l.contains(": done"))
        .collect();
    assert!(
        status.success() && problems.is_empty(),
        "{} problem(s):\n{}\n\nstderr:\n{log}",
        problems.len(),
        problems.join("\n")
    );
}

#[test]
fn dialogs_keep_their_buttons_below_the_content() {
    check("layout-light", "", &[]);
}

#[test]
fn dialogs_keep_their_buttons_below_the_content_in_the_dark_theme() {
    check("layout-dark", ", ui_theme: dark", &[]);
}

#[test]
fn dialogs_fit_a_small_screen() {
    let platform = common::offscreen_config(
        "layout-screen-900x600.json",
        r#"{"screens": [{"name": "small", "x": 0, "y": 0, "width": 900, "height": 600,
            "logicalDpi": 96, "logicalBaseDpi": 96, "dpr": 1}]}"#,
    );
    check("layout-small", "", &[("QT_QPA_PLATFORM", &platform)]);
}

/// The same dialogs in our own style, in both shapes of its controls.
#[test]
fn dialogs_keep_their_buttons_below_the_content_in_the_termigator_style() {
    check(
        "layout-own",
        ", quick_style: Termigator.Style, ui_theme: dark",
        &[],
    );
}

#[test]
fn dialogs_keep_their_buttons_below_the_content_in_the_windows_11_theme() {
    check(
        "layout-own-win",
        ", quick_style: Termigator.Style, theme: windows-11, ui_theme: light",
        &[],
    );
}
