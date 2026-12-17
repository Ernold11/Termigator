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
    assert_eq!(close_question(&c, 0, 0, 0), None);
    assert_eq!(
        close_question(&c, 2, 1, 3).as_deref(),
        Some(
            "2 embedded session(s) are still running\n1 file transfer(s) are still in \
                 progress\n3 tunnel(s) will be stopped.\nClose the window and end them?"
        )
    );
    assert_eq!(
        close_question(&c, 0, 0, 1).as_deref(),
        Some("1 tunnel(s) will be stopped.\nClose the window and end them?")
    );
    let quiet = cfg("window: {confirm_close: false}\n");
    assert_eq!(close_question(&quiet, 5, 0, 0), None);
}

#[test]
fn close_choice_details_tell_what_exit_ends() {
    assert_eq!(close_choice_details(0, 0, 0), "");
    assert_eq!(
        close_choice_details(1, 0, 2),
        "1 embedded session(s) are still running\n2 tunnel(s) will be stopped.\nExit ends them; \
         in the tray they keep running."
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
fn quick_completer_has_history_then_labels_once() {
    let c = cfg(
        "quick_history: [root@a, 7, db]\nconnections:\n- {label: db}\n- {user: u, host: h}\n- x\n",
    );
    assert_eq!(quick_completions(&c), ["root@a", "db", "u@h"]);
}

#[test]
fn quick_rows_have_the_label_of_the_tab_they_open() {
    let c = cfg(
        "group_environments: {Prod: production}\nconnections:\n- {label: web, host: w, group: Prod}\n- {label: db, host: d, group: Prod, environment: staging}\n- {label: plain, host: p}\n",
    );
    let label = |id: &str| (environments::name(&c, id), environments::color(&c, id));
    assert!(!label("production").1.is_empty());
    assert_eq!(quick_label(&c, " WEB "), label("production")); // its folder's
    assert_eq!(quick_label(&c, "db"), label("staging")); // its own
    for none in ["plain", "u@unsaved", ""] {
        assert_eq!(
            quick_label(&c, none),
            (String::new(), String::new()),
            "{none}"
        );
    }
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
fn first_run_message_names_the_files() {
    let dir = std::env::temp_dir().join(format!("termigator-u1-{}", std::process::id()));
    let paths = Paths::resolve(
        Layout::ACTIVE,
        &|k: &str| (k == "TERMIGATOR_CONFIG_DIR").then(|| dir.clone().into_os_string()),
        Path::new("/nonexistent-root"),
    );
    let msg = first_run_message(&paths).expect("no config yet");
    assert!(msg.starts_with("Welcome to Termigator."));
    assert!(msg.contains(&format!("will be saved in {}.", dir.display())));
    assert!(msg.contains("File → Import"));
    assert!(!msg.contains("repository"));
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
    assert!(first_run_message(&paths).is_some());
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
