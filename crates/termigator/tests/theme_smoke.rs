//! Light and dark look (Preferences → Appearance → Interface theme): the window comes up in both,
//! and the icon theme it asks for exists. On Windows KDE Craft ships only the light Breeze, and
//! asking for "breeze-dark" left every themed icon blank (tool buttons fell back to cut-off text).

mod common;

fn look(theme: &str) {
    let log = common::run_check(
        &format!("theme-{theme}"),
        &format!("window: {{ui_theme: {theme}}}\n"),
        "shell/LookCheck.qml",
    );
    assert!(
        !log.lines()
            .any(|l| l.contains("Icon theme") && l.contains("not found")),
        "{theme}: missing icon theme\n{log}"
    );
}

#[test]
fn light_theme_finds_its_icons() {
    look("light");
}

#[test]
fn dark_theme_finds_its_icons() {
    look("dark");
}

/// Preferences → Colours switches the theme of a running window without a restart; `from` is the
/// theme it starts with, `to` the one chosen (the grab in `shot.bar.png` shows the result).
fn switch(from: &str, to: &str) {
    let mut run = common::launch(
        &format!("theme-switch-{from}-{to}"),
        &format!("window: {{ui_theme: {from}}}\n"),
        &[
            "--smoke-check=shell/ThemeSwitchCheck.qml",
            &format!("--switch-theme={to}"),
        ],
    );
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(
        !log.lines()
            .any(|l| l.contains("Icon theme") && l.contains("not found")),
        "missing icon theme\n{log}"
    );
    let saved = std::fs::read_to_string(run.config.join("config.yaml")).expect("config");
    assert!(saved.contains(&format!("ui_theme: {to}")), "{saved}");
}

#[test]
fn light_switches_to_dark_without_a_restart() {
    switch("light", "dark");
}

#[test]
fn dark_switches_to_light_without_a_restart() {
    switch("dark", "light");
}

/// An accent chosen in Preferences is applied as Plasma applies one: the selection is the accent at
/// 70 % over Breeze Dark's view background (#b875dc over 20,22,24 → 134,88,161, the value Plasma
/// writes to kdeglobals for that accent), at once and stored.
#[test]
fn a_chosen_accent_colours_the_selection_like_plasma() {
    let mut run = common::launch(
        "theme-accent",
        "window: {ui_theme: dark}\n",
        &[
            "--smoke-check=shell/ThemeSwitchCheck.qml",
            "--switch-theme=dark",
            "--accent=#B875DC",
        ],
    );
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(log.contains("highlight #8658a1"), "{log}");
    let saved = std::fs::read_to_string(run.config.join("config.yaml")).expect("config");
    assert!(saved.contains("accent_color: '#b875dc'"), "{saved}");
}

/// In the ☰ menu a submenu's entry (Session, Tools, Settings, Help, More) asks for a small icon,
/// in every style (it used to ask for the theme icon's natural size, larger in some sessions).
#[test]
fn hamburger_submenu_entries_ask_for_small_icons() {
    for style in ["Fusion", "FluentWinUI3", "org.kde.desktop"] {
        let log = common::run_check(
            &format!("menu-icons-{style}"),
            &format!("window: {{quick_style: {style}}}\n"),
            "shell/MenuIconsCheck.qml",
        );
        assert!(log.contains("menu icons checked: "), "{style}: {log}");
    }
}

/// Windows 11's widget style painted a chosen radio button and a ticked checkbox in the colour of
/// the window, without a frame: the choice could not be seen in either theme.
#[cfg(windows)]
#[test]
fn windows_shows_a_chosen_radio_and_checkbox() {
    for theme in ["light", "dark"] {
        let mut run = common::launch_env(
            &format!("choice-{theme}"),
            &format!("window: {{ui_theme: {theme}}}\n"),
            &["--smoke-check=shell/ChoiceCheck.qml"],
            &[("QT_STYLE_OVERRIDE", "windows11")],
        );
        let status = run.wait(60, |_| {});
        let log = run.log();
        assert!(status.success(), "exit {status}, stderr:\n{log}");
        for control in ["radio", "checkbox"] {
            let filled: u32 = log
                .split_once(&format!("smoke: {control} filled "))
                .and_then(|(_, rest)| rest.split('%').next())
                .and_then(|n| n.parse().ok())
                .unwrap_or_else(|| panic!("no {control} result:\n{log}"));
            assert!(filled >= 15, "{theme} {control}: {filled}%\n{log}");
        }
    }
}
