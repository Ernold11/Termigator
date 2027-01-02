//! The main window's logic: the adapter's unit tests, moved unchanged.

use super::*;

use crate::config::doc;
use crate::config::model::value_str;
use crate::config::save::{self, merge_defaults};
use crate::paths::{Layout, Paths};

fn cfg(yaml: &str) -> Value {
    merge_defaults(&doc::load(yaml).expect("test yaml"))
}

#[test]
fn tray_icon_prefers_theme_then_file_then_bundled() {
    let dir = std::env::temp_dir().join(format!("termigator-icon-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let file = dir.join("termigator-icon.png");
    std::fs::write(&file, b"png").expect("temp file");
    let missing = dir.join("missing.png");
    assert_eq!(choose_tray_icon(true, &file), TrayIcon::Theme("termigator"));
    assert_eq!(choose_tray_icon(false, &file), TrayIcon::File(file.clone()));
    assert_eq!(
        choose_tray_icon(true, &missing),
        TrayIcon::Theme("termigator")
    );
    assert_eq!(choose_tray_icon(false, &missing), TrayIcon::Bundled);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn follow_mode_reads_config_like_golden() {
    let on = cfg("window: {follow_konsole: true, follow_poll_ms: 250}\n");
    assert!(follow_wanted(&on, true));
    assert!(!follow_wanted(&on, false)); // no xdotool
    assert!(!follow_wanted(&cfg(""), true)); // off by default
    assert_eq!(follow_interval_ms(&on), 250);
    assert_eq!(follow_interval_ms(&cfg("")), 500);
    assert_eq!(
        follow_interval_ms(&cfg("window: {follow_poll_ms: 0}\n")),
        500
    );
    assert_eq!(
        follow_interval_ms(&cfg("window: {follow_poll_ms: -5}\n")),
        1
    );
}

#[test]
fn follow_target_sits_under_the_terminal() {
    // Terminal 700x400 at (5, 6); our frame 300 wide: centred, 2 px below.
    assert_eq!(follow_target((5, 6, 700, 400), 300), Some((205, 408)));
    // Wider than the terminal: never left of its edge.
    assert_eq!(follow_target((5, 6, 200, 100), 300), Some((5, 108)));
    assert_eq!(follow_target((-30, 0, 201, 50), 100), Some((20, 52)));
    assert_eq!(follow_target((0, 0, i64::MAX, 1), 1), None);
}

#[test]
fn window_values_read_like_golden() {
    let c = cfg("window: {width: 0, toolbar: false, height: '700'}\n");
    assert_eq!(window_int(&c, "width", 900), 900); // `or` default for a falsy 0
    assert_eq!(window_int(&c, "height", 560), 700);
    assert!(!window_bool(&c, "toolbar", true));
    assert!(window_bool(&c, "tray_icon", false)); // from the defaults
    assert!(window_bool(&c, "missing", true));
}

#[test]
fn close_question_lists_what_runs() {
    let c = cfg("{}");
    assert_eq!(close_question(&c, 0, 0, 0, &[]), None);
    assert_eq!(
        close_question(&c, 2, 1, 3, &[]).as_deref(),
        Some(
            "2 embedded session(s) are still running\n1 file transfer(s) are still in \
                 progress\n3 tunnel(s) will be stopped.\nClose the window and end them?"
        )
    );
    assert_eq!(
        close_question(&c, 0, 0, 1, &[]).as_deref(),
        Some("1 tunnel(s) will be stopped.\nClose the window and end them?")
    );
    let quiet = cfg("window: {confirm_close: false}\n");
    assert_eq!(close_question(&quiet, 5, 0, 0, &[]), None);
}

#[test]
fn close_choice_details_tell_what_exit_ends() {
    let c = cfg("{}");
    assert_eq!(close_choice_details(&c, 0, 0, 0, &[]), "");
    assert_eq!(
        close_choice_details(&c, 1, 0, 2, &[]),
        "1 embedded session(s) are still running\n2 tunnel(s) will be stopped.\nExit ends them; \
         in the tray they keep running."
    );
}

#[test]
fn protected_sessions_are_named_on_exit_and_in_the_tray_choice() {
    let c = cfg("window: {confirm_close: false}");
    let tabs = [crate::panes::actions::RunningTab {
        title: "web-1",
        environment: "production",
        embedded: true,
    }];
    assert_eq!(
        close_question(&c, 1, 0, 0, &tabs).as_deref(),
        Some(
            "1 embedded session(s) are still running.\nClose the window and end them?\nLabelled Production: web-1"
        )
    );
    assert_eq!(
        close_choice_details(&c, 1, 0, 0, &tabs),
        "1 embedded session(s) are still running.\nExit ends them; in the tray they keep running.\nLabelled Production: web-1"
    );
}

#[test]
fn window_state_is_saved_and_last_session_follows_session_restore() {
    let mut c = cfg("last_session: {tabs: []}\n");
    save_window_state(&mut c, false, 1000, 700, 0);
    assert_eq!(window_int(&c, "width", 0), 1000);
    assert_eq!(window_int(&c, "height", 0), 700);
    assert_eq!(window_int(&c, "list_width", 0), 0); // a hidden sidebar keeps the old width
    assert!(c.get("last_session").is_none());
    let mut keep = cfg("window: {session_restore: true}\nlast_session: {tabs: []}\n");
    save_window_state(&mut keep, false, 900, 600, 250);
    assert!(keep.get("last_session").is_some());
    assert_eq!(window_int(&keep, "list_width", 0), 250);
}

#[test]
fn window_placement_position_only_when_asked() {
    let mut c = cfg("window: {}\n");
    set_window_placement(&mut c, None, true);
    assert!(window_bool(&c, "maximized", false));
    assert_eq!(window_int(&c, "x", -1), -1);
    set_window_placement(&mut c, Some((-1200, 40)), false);
    assert!(!window_bool(&c, "maximized", true));
    assert_eq!(
        (window_int(&c, "x", 0), window_int(&c, "y", 0)),
        (-1200, 40)
    );
}

#[test]
fn dialog_sizes_round_trip_outside_window_dialogs() {
    let mut c = cfg("window: {dialogs: {SnippetsDialog: abc}}\n");
    assert_eq!(dialog_size(&c, "SnippetsDialog"), None);
    set_dialog_size(&mut c, "SnippetsDialog", 700, 455);
    assert_eq!(dialog_size(&c, "SnippetsDialog"), Some((700, 455)));
    // A base64 geometry saved earlier stays untouched (ARCHITECTURE §8).
    let dialogs = section(&c, "window").get("dialogs").expect("kept");
    assert_eq!(
        value_str(dialogs.get("SnippetsDialog").expect("kept")),
        "abc"
    );
}

#[test]
fn setup_is_first_until_answered_and_only_offered_to_older_configs() {
    let dir = std::env::temp_dir().join(format!("termigator-u1-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = Paths::resolve(
        Layout::ACTIVE,
        &|k: &str| (k == "TERMIGATOR_CONFIG_DIR").then(|| dir.clone().into_os_string()),
        Path::new("/nonexistent-root"),
    );
    let start = || {
        let mut cfg = save::load(&paths).expect("load");
        begin_setup(&mut cfg, &paths);
        cfg
    };
    // Quit without an answer: the window size is saved, the next start is still the first run.
    let mut cfg = start();
    assert_eq!(setup_state(&cfg), "first");
    save_window_state(&mut cfg, false, 1000, 700, 0);
    save::save(&paths, &cfg, false).expect("save");
    let mut cfg = start();
    assert_eq!(setup_state(&cfg), "first");
    // Answered with every default kept: remembered.
    set_in(&mut cfg, &["window", SETUP_DONE_KEY], Value::Bool(true));
    save::save(&paths, &cfg, false).expect("save");
    assert_eq!(setup_state(&start()), "done");
    // A config from before the key.
    std::fs::write(&paths.config_path, "window: {width: 1000}\n").expect("old config");
    assert_eq!(setup_state(&start()), "offer");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_new_install_gets_the_termigator_style_and_an_older_config_keeps_its_own() {
    let dir = std::env::temp_dir().join(format!("termigator-look-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = Paths::resolve(
        Layout::ACTIVE,
        &|k: &str| (k == "TERMIGATOR_CONFIG_DIR").then(|| dir.clone().into_os_string()),
        Path::new("/nonexistent-root"),
    );
    let start = || {
        let mut cfg = save::load(&paths).expect("load");
        begin_setup(&mut cfg, &paths);
        cfg
    };
    let style = |c: &Value| section(c, "window").get("quick_style").map(value_str);
    let mut first = start();
    assert_eq!(style(&first).as_deref(), Some(OWN_STYLE));
    // Kept by a save; nothing to offer.
    set_in(&mut first, &["window", SETUP_DONE_KEY], Value::Bool(true));
    save::save(&paths, &first, false).expect("save");
    assert_eq!(style(&start()).as_deref(), Some(OWN_STYLE));
    assert!(!offer_look(&start()));
    // An older config, with or without a style of its own.
    for text in ["window: {width: 1000}\n", "window: {quick_style: Fusion}\n"] {
        std::fs::write(&paths.config_path, text).expect("old config");
        let mut old = start();
        assert_ne!(style(&old).as_deref(), Some(OWN_STYLE), "{text}");
        assert!(!offer_look(&old), "two banners at once");
        set_in(&mut old, &["window", SETUP_DONE_KEY], Value::Bool(true));
        assert!(offer_look(&old));
        set_in(&mut old, &["window", LOOK_OFFERED_KEY], Value::Bool(true));
        assert!(!offer_look(&old), "offered twice");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_stray_config_in_the_source_tree_is_never_read_or_migrated() {
    let base = std::env::temp_dir().join(format!("termigator-legacy-{}", std::process::id()));
    let (root, cfg) = (base.join("root"), base.join("cfg"));
    std::fs::create_dir_all(&root).expect("root dir");
    std::fs::write(
        root.join("config.yaml"),
        "connections:\n- {label: private, host: 10.9.8.7}\n",
    )
    .expect("legacy file");
    let env = |k: &str| (k == "TERMIGATOR_CONFIG_DIR").then(|| cfg.clone().into_os_string());
    let paths = Paths::resolve(Layout::ACTIVE, &env, &root);
    let doc = save::load(&paths).expect("load");
    assert!(!format!("{doc:?}").contains("10.9.8.7"), "{doc:?}");
    assert!(!cfg.join("config.yaml").exists() && !cfg.join("session.yaml").exists());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn about_names_version_and_toolkit() {
    let html = about_html("0.2.0", "6.12.0");
    assert!(html.starts_with("<h3>Termigator 0.2.0</h3>"));
    assert!(html.contains("Qt 6.12.0 · Ghostty terminal engine"));
    assert!(html.contains("<a href=\"https://github.com/Ernold11/Termigator\">"));
}

#[test]
fn about_tells_whether_a_newer_release_exists() {
    let release = |v: &str| update_check::Release {
        version: v.into(),
        url: "https://github.com/x/y".into(),
    };
    assert_eq!(about_update_html("0.5.0", None), "");
    assert!(
        about_update_html("0.5.0", Some(&release("0.6.0")))
            .contains("Termigator 0.6.0 is available")
    );
    assert!(about_update_html("0.5.0", Some(&release("0.5.0"))).contains("latest release"));
}

#[test]
fn action_json_carries_the_whole_table() {
    let v = actions_json_value(&|names| names.split('|').next().unwrap_or("").to_owned());
    assert_eq!(v["menus"][0], "&File");
    // The ☰'s submenu icons, `a|b` resolved like the actions'.
    assert_eq!(v["menuIcons"]["&Help"], "help-contents");
    assert_eq!(v["menuIcons"]["&Tools"], "tools");
    let list = v["actions"].as_array().expect("actions");
    assert_eq!(list.len(), actions::ACTIONS.len());
    let search = list
        .iter()
        .find(|a| a["id"] == "edit.search_hosts")
        .expect("row");
    assert_eq!(search["icon"], "search");
    assert_eq!(search["keys"][0], "Ctrl+Shift+H");
}

#[test]
fn shortcuts_json_lists_the_alt_letters_of_each_window() {
    let mut b = actions::Bindings::new();
    b.insert(
        "view.next_tab".into(),
        ["Alt+b", "Alt+Shift+ł", "Ctrl+Alt+D", "Alt+F5", "Alt+Up"]
            .map(String::from)
            .into(),
    );
    b.insert("detached.attach".into(), vec!["Alt+A".into()]);
    let v = shortcuts_json_value(&b);
    let alt = v["altLetters"].as_object().expect("map");
    assert_eq!(alt.len(), 11, "{alt:?}"); // Alt+1..9 and the two below
    assert_eq!(alt["Alt+9"], "tabs.goto_last");
    assert_eq!(alt["Alt+B"], "view.next_tab");
    assert_eq!(alt["Shift+Alt+Ł"], "view.next_tab");
    assert_eq!(
        v["detachedAltLetters"],
        serde_json::json!({"Alt+A": "detached.attach"})
    );
}

#[test]
fn shortcuts_json_splits_keys_and_gestures() {
    let mut b = actions::Bindings::new();
    b.insert(
        "view.next_tab".into(),
        vec!["Alt+Tab".into(), "ForwardButton".into()],
    );
    b.insert("detached.attach".into(), vec!["Ctrl+WheelUp".into()]);
    let v = shortcuts_json_value(&b);
    let quit = v["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["text"] == "Quit")
        .expect("quit row");
    assert_eq!(
        (quit["id"].clone(), quit["defaults"][0].clone()),
        ("file.quit".into(), "Ctrl+Shift+Q".into())
    );
    assert_eq!(v["keys"]["view.next_tab"], serde_json::json!(["Alt+Tab"]));
    assert_eq!(v["keys"]["view.zoom_in"], serde_json::json!(["Ctrl++"]));
    assert_eq!(v["mouse"]["ForwardButton"], "view.next_tab");
    assert_eq!(v["mouse"]["Ctrl+WheelUp"], "view.zoom_in");
    // The detached window's own action wins there; the main window keeps zoom.
    assert_eq!(v["detachedMouse"]["Ctrl+WheelUp"], "detached.attach");
    assert_eq!(v["detachedMouse"]["Ctrl+WheelDown"], "view.zoom_out");
    assert!(v["detachedMouse"].get("ForwardButton").is_none());
    let c = conflicts_json(&b);
    assert_eq!(c[0]["firstText"], "Zoom in");
    assert_eq!(c[0]["secondText"], "Attach to the main window");
    // The fixed keys have no menu text: named by their list.
    let mut f = actions::Bindings::new();
    f.insert("view.next_tab".into(), vec!["F5".into()]);
    f.insert("view.prev_tab".into(), vec!["F2".into()]);
    let names: Vec<_> = conflicts_json(&f)
        .as_array()
        .expect("list")
        .iter()
        .map(|c| c["secondText"].as_str().unwrap_or("").to_owned())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.contains(&"Files (fixed key)".to_owned()), "{names:?}");
    assert!(
        names.contains(&"Host list (fixed key)".to_owned()),
        "{names:?}"
    );
}

#[test]
fn qt_at_least_compares_numerically() {
    assert!(qt_at_least("6.12.1", [6, 11, 1]));
    assert!(qt_at_least("6.11.1", [6, 11, 1]));
    assert!(!qt_at_least("6.11.0", [6, 11, 1]));
    assert!(!qt_at_least("6.10.2", [6, 11, 1]));
    assert!(qt_at_least("6.100", [6, 11, 1]));
}
