//! The panes workflow's decisions ([`termigator_core::panes::actions`]): the question and
//! refusal texts exactly as the UI showed them, tab navigation and both menus (attached and
//! detached, with and without a connection, embedded or not).

use termigator_core::config::doc::{Value, load};
use termigator_core::panes::actions::{
    self, MenuItem, RunningTab, TabMenuInput, menu_json, tab_menu,
};
use termigator_core::proto::local_shell::LocalShell;

fn input(detached: bool) -> TabMenuInput {
    TabMenuInput {
        embedded: true,
        has_conn: true,
        detached,
        log_active: false,
        recording_active: false,
        multiexec_excluded: false,
        can_detach: true,
        test_connection_available: true,
        save_to_hosts_available: true,
    }
}

fn id_of(item: &MenuItem) -> &str {
    match item {
        MenuItem::Separator => "-",
        MenuItem::Action { id, .. } => id,
    }
}

fn ids(items: &[MenuItem]) -> Vec<&str> {
    items.iter().map(id_of).collect()
}

#[test]
fn close_tab_asks_about_a_live_session_only() {
    let c = Value::Null;
    let close = |live, confirm| actions::close_tab_question(&c, live, confirm, "web-1", "");
    assert_eq!(
        close(true, true).as_deref(),
        Some("This session is still running. Close the tab?")
    );
    assert_eq!(close(false, true), None);
    assert_eq!(close(true, false), None);
}

#[test]
fn close_pane_and_window_count_the_running_sessions() {
    let c = Value::Null;
    assert_eq!(
        actions::close_pane_question(&c, 2, true, &[]).as_deref(),
        Some("2 session(s) in this pane are still running. Close the pane?")
    );
    assert_eq!(actions::close_pane_question(&c, 0, true, &[]), None);
    assert_eq!(actions::close_pane_question(&c, 2, false, &[]), None);
    assert_eq!(
        actions::close_window_question(&c, 1, true, &[]).as_deref(),
        Some("1 session(s) in this window are still running. Close them?")
    );
    assert_eq!(actions::close_window_question(&c, 0, true, &[]), None);
    assert_eq!(actions::close_window_question(&c, 3, false, &[]), None);
}

#[test]
fn reconnect_asks_while_a_session_runs() {
    let c = Value::Null;
    let reconnect = |live, confirm| actions::reconnect_question(&c, live, confirm, "web-1", "");
    assert_eq!(
        reconnect(true, true).as_deref(),
        Some("This session is still running. Reconnect anyway (the running session ends)?")
    );
    assert_eq!(reconnect(false, true), None);
    assert_eq!(reconnect(true, false), None);
}

#[test]
fn a_protected_label_names_the_running_tab_even_without_general_questions() {
    let c = Value::Null;
    let close = |cfg: &Value, live, label: &str| {
        actions::close_tab_question(cfg, live, false, "web-1", label)
    };
    let reconnect = |live| actions::reconnect_question(&c, live, false, "web-1", "production");
    assert_eq!(
        close(&c, true, "PRODUCTION").as_deref(),
        Some("“web-1” is labelled Production and its session is still running. Close the tab?")
    );
    assert_eq!(
        reconnect(true).as_deref(),
        Some(
            "“web-1” is labelled Production and its session is still running. Reconnect anyway (the running session ends)?"
        )
    );
    assert_eq!(close(&c, false, "production"), None);
    assert_eq!(reconnect(false), None);
    assert_eq!(close(&c, true, "development"), None);
    for yaml in [
        "environments: []",
        "environments: [{id: production, ask_close: false}]",
    ] {
        assert_eq!(close(&load(yaml).unwrap(), true, "production"), None);
    }
}

#[test]
fn pane_and_detached_window_group_the_protected_sessions_and_limit_each_line() {
    let c = load(
        "environments: [
        {id: production, name: Production},
        {id: lab, name: Lab, ask_close: true},
        {id: staging, name: Staging}
    ]",
    )
    .unwrap();
    let names: Vec<_> = (1..=7).map(|i| format!("web-{i}")).collect();
    let mut running: Vec<_> = names
        .iter()
        .map(|title| RunningTab {
            title,
            environment: "production",
            embedded: true,
        })
        .collect();
    for (title, environment, embedded) in [
        ("db-1", "lab", false),
        ("ordinary", "staging", true),
        ("removed", "deleted", true),
    ] {
        running.push(RunningTab {
            title,
            environment,
            embedded,
        });
    }
    let labels =
        "\nLabelled Production: web-1, web-2, web-3, web-4, web-5 and 2 more\nLabelled Lab: db-1";
    assert_eq!(
        actions::close_pane_question(&c, 9, false, &running).unwrap(),
        format!("10 session(s) in this pane are still running. Close the pane?{labels}")
    );
    assert_eq!(
        actions::close_window_question(&c, 9, false, &running).unwrap(),
        format!("10 session(s) in this window are still running. Close them?{labels}")
    );
}

#[test]
fn duplicate_and_reconnect_refusals_name_the_reason() {
    assert_eq!(
        actions::duplicate_refusal(false, false),
        Some("Duplicate is only available for embedded terminal tabs.")
    );
    assert_eq!(
        actions::duplicate_refusal(false, true),
        Some("Duplicate is only available for embedded terminal tabs.")
    );
    assert_eq!(
        actions::duplicate_refusal(true, true),
        Some("This tab has no stored command to duplicate.")
    );
    assert_eq!(actions::duplicate_refusal(true, false), None);
    assert_eq!(
        actions::reconnect_refusal(false),
        Some("Reconnect is only available for embedded terminal tabs.")
    );
    assert_eq!(actions::reconnect_refusal(true), None);
}

#[test]
fn cycle_index_wraps_in_both_directions() {
    assert_eq!(actions::cycle_index(0, 2, 1), Some(1));
    assert_eq!(actions::cycle_index(1, 2, 1), Some(0));
    assert_eq!(actions::cycle_index(1, 2, -1), Some(0));
    assert_eq!(actions::cycle_index(0, 2, -1), Some(1));
    assert_eq!(actions::cycle_index(5, 3, 1), Some(0));
    assert_eq!(actions::cycle_index(0, 3, -1), Some(2));
    // Fewer than two tabs never cycles.
    assert_eq!(actions::cycle_index(0, 1, 1), None);
    assert_eq!(actions::cycle_index(0, 0, 1), None);
}

#[test]
fn goto_index_takes_the_last_tab_for_nine() {
    assert_eq!(actions::goto_index(1, 4), Some(0));
    assert_eq!(actions::goto_index(4, 4), Some(3));
    assert_eq!(actions::goto_index(9, 4), Some(3));
    assert_eq!(actions::goto_index(5, 4), None);
    assert_eq!(actions::goto_index(3, 2), None);
    assert_eq!(actions::goto_index(9, 0), None);
    assert_eq!(actions::goto_index(1, 0), None);
}

#[test]
fn the_attached_menu_of_an_embedded_connection_tab() {
    let items = tab_menu(&input(false));
    assert_eq!(
        ids(&items),
        [
            "rename",
            "duplicate",
            "reconnect",
            "test_connection",
            "add_to_hosts",
            "-",
            "multiexec_exclude",
            "log",
            "record",
            "-",
            "detach",
            "split_left",
            "split_right",
            "split_up",
            "split_down",
            "close_pane",
            "-",
            "close"
        ]
    );
    let text = |id: &str| {
        items
            .iter()
            .find_map(|i| match i {
                MenuItem::Action { id: a, text, .. } if a == id => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_default()
    };
    assert_eq!(text("rename"), "Rename tab…");
    assert_eq!(text("duplicate"), "Duplicate tab");
    assert_eq!(text("reconnect"), "Reconnect");
    assert_eq!(text("test_connection"), "Test connection…");
    assert_eq!(text("add_to_hosts"), "Add to Hosts…");
    assert_eq!(text("multiexec_exclude"), "Exclude from MultiExec");
    assert_eq!(text("log"), "Log output to file…");
    assert_eq!(text("record"), "Record (asciinema)…");
    assert_eq!(text("detach"), "Detach to window");
    assert_eq!(text("split_left"), "Split left");
    assert_eq!(text("split_right"), "Split right");
    assert_eq!(text("split_up"), "Split up");
    assert_eq!(text("split_down"), "Split down");
    assert_eq!(text("close_pane"), "Close pane");
    assert_eq!(text("close"), "Close tab");
    let icon = |id: &str| {
        items
            .iter()
            .find_map(|i| match i {
                MenuItem::Action { id: a, icon, .. } if a == id => Some(icon.clone()),
                _ => None,
            })
            .unwrap_or_default()
    };
    assert_eq!(icon("rename"), "edit-rename");
    assert_eq!(icon("duplicate"), "tab-duplicate");
    assert_eq!(icon("reconnect"), "view-refresh");
    assert_eq!(icon("test_connection"), "network-connect");
    assert_eq!(icon("add_to_hosts"), "list-add");
    assert_eq!(icon("multiexec_exclude"), "system-run");
    assert_eq!(icon("log"), "document-save");
    assert_eq!(icon("record"), "media-record");
    assert_eq!(icon("detach"), "window-new");
    assert_eq!(icon("split_left"), "view-split-left-right");
    assert_eq!(icon("split_right"), "view-split-left-right");
    assert_eq!(icon("split_up"), "view-split-top-bottom");
    assert_eq!(icon("split_down"), "view-split-top-bottom");
    assert_eq!(icon("close_pane"), "view-close");
    assert_eq!(icon("close"), "tab-close");
}

#[test]
fn the_detached_menu_of_an_embedded_connection_tab() {
    let items = tab_menu(&input(true));
    assert_eq!(
        ids(&items),
        [
            "attach",
            "rename",
            "duplicate",
            "reconnect",
            "add_to_hosts",
            "-",
            "log",
            "record",
            "-",
            "close"
        ]
    );
    assert_eq!(
        items
            .iter()
            .find_map(|i| match i {
                MenuItem::Action { id: a, text, .. } if a == "attach" => Some(text.clone()),
                _ => None,
            })
            .unwrap_or_default(),
        "Attach to main window"
    );
}

#[test]
fn the_attached_menu_greys_and_toggles_by_the_input() {
    let mut i = input(false);
    i.embedded = false;
    i.has_conn = false;
    i.can_detach = false;
    i.test_connection_available = false;
    i.save_to_hosts_available = false;
    let items = tab_menu(&i);
    // No connection: no test connection and no MultiExec toggle; not embedded: no log or
    // record. The doubled "-" collapses in the popup, as today's entries list does.
    assert_eq!(
        ids(&items),
        [
            "rename",
            "duplicate",
            "reconnect",
            "-",
            "-",
            "detach",
            "split_left",
            "split_right",
            "split_up",
            "split_down",
            "close_pane",
            "-",
            "close"
        ]
    );
    let disabled = |id: &str| {
        items.iter().all(|item| match item {
            MenuItem::Action { id: a, enabled, .. } if a == id => !enabled,
            _ => true,
        })
    };
    assert!(disabled("duplicate"));
    assert!(disabled("reconnect"));
    assert!(disabled("detach"));
}

#[test]
fn the_detached_menu_of_an_external_tab_without_a_connection() {
    let mut i = input(true);
    i.embedded = false;
    i.has_conn = false;
    let items = tab_menu(&i);
    assert_eq!(ids(&items), ["attach", "rename", "-", "close"]);
}

#[test]
fn the_detached_menu_greys_the_disabled_add_to_hosts() {
    let mut i = input(true);
    i.save_to_hosts_available = false;
    let items = tab_menu(&i);
    assert!(items.iter().any(|item| matches!(item,
        MenuItem::Action { id, enabled: false, .. } if id == "add_to_hosts")));
}

#[test]
fn the_multiexec_toggle_reflects_the_tab() {
    let mut i = input(false);
    i.multiexec_excluded = true;
    let items = tab_menu(&i);
    assert!(items.iter().any(|item| matches!(item,
        MenuItem::Action { id, checkable: true, checked: true, .. } if id == "multiexec_exclude")));

    let mut i = input(false);
    i.multiexec_excluded = false;
    let items = tab_menu(&i);
    assert!(
        items.iter().any(|item| matches!(item,
        MenuItem::Action { id, checkable: true, checked: false, .. } if id == "multiexec_exclude"))
    );

    // Not embedded: no toggle at all.
    let mut i = input(false);
    i.embedded = false;
    assert!(!ids(&tab_menu(&i)).contains(&"multiexec_exclude"));
}

#[test]
fn log_and_record_follow_the_active_flags() {
    let mut i = input(false);
    i.log_active = true;
    i.recording_active = true;
    let items = tab_menu(&i);
    assert!(items.iter().any(|item| matches!(item,
        MenuItem::Action { id, text, icon, .. }
        if id == "log" && text == "Stop session log" && icon == "process-stop")));
    assert!(items.iter().any(|item| matches!(item,
        MenuItem::Action { id, text, icon, .. }
        if id == "record" && text == "Stop recording" && icon == "media-playback-stop")));

    i.log_active = false;
    i.recording_active = false;
    let items = tab_menu(&i);
    assert!(items.iter().any(|item| matches!(item,
        MenuItem::Action { id, text, icon, .. }
        if id == "log" && text == "Log output to file…" && icon == "document-save")));
    assert!(items.iter().any(|item| matches!(item,
        MenuItem::Action { id, text, icon, .. }
        if id == "record" && text == "Record (asciinema)…" && icon == "media-record")));
}

#[test]
fn the_shell_menu_lists_the_choice_only_when_there_is_one() {
    let one = actions::shell_menu(&[LocalShell {
        id: "/bin/bash".into(),
        label: "bash".into(),
        inner: Some("bash".into()),
    }]);
    assert_eq!(ids(&one), ["local_shell"]);
    let items = actions::shell_menu(&[
        LocalShell {
            id: "/bin/bash".into(),
            label: "bash".into(),
            inner: Some("bash".into()),
        },
        LocalShell {
            id: "/bin/zsh".into(),
            label: "zsh".into(),
            inner: None,
        },
    ]);
    assert_eq!(
        ids(&items),
        ["local_shell", "-", "shell:/bin/bash", "shell:/bin/zsh"]
    );
    assert!(items.iter().any(|item| matches!(item,
        MenuItem::Action { id, text, enabled: true, .. } if id == "shell:/bin/bash" && text == "bash")));
    assert!(items.iter().any(|item| matches!(item,
        MenuItem::Action { id, enabled: false, .. } if id == "shell:/bin/zsh")));
    assert!(items.iter().all(|item| match item {
        // Only the base name for the default shell; the rest have no icon.
        MenuItem::Action { id, icon, .. } => id == "local_shell" || icon.is_empty(),
        MenuItem::Separator => true,
    }));
    assert!(items.iter().any(|item| matches!(item,
        MenuItem::Action { id, icon, .. } if id == "local_shell" && icon == "utilities-terminal")));
    // One shell, but not installed: the menu still lists it, greyed out.
    let missing = actions::shell_menu(&[LocalShell {
        id: "cmd".into(),
        label: "Command Prompt".into(),
        inner: None,
    }]);
    assert_eq!(ids(&missing), ["local_shell", "-", "shell:cmd"]);
}

#[test]
fn the_single_shell_menu_keeps_the_theme_icon_base_name() {
    let one = actions::shell_menu(&[LocalShell {
        id: "/bin/bash".into(),
        label: "bash".into(),
        inner: Some("bash".into()),
    }]);
    assert_eq!(ids(&one), ["local_shell"]);
    assert!(matches!(&one[0],
        MenuItem::Action { id, text, icon, .. }
        if id == "local_shell" && text == "Local shell" && icon == "utilities-terminal"));
}

#[test]
fn the_menu_json_is_entries_and_dashes() {
    let j = menu_json(&tab_menu(&input(false)));
    let list = j.as_array().expect("a list");
    assert!(list[0].is_object());
    let first = &list[0];
    assert_eq!(first["id"], "rename");
    assert_eq!(first["text"], "Rename tab…");
    assert_eq!(first["icon"], "edit-rename");
    assert_eq!(first["enabled"], true);
    assert_eq!(first["checkable"], false);
    assert_eq!(first["checked"], false);
    assert_eq!(list[5], serde_json::json!("-"));
    let multiexec = list
        .iter()
        .find(|e| e.get("id").and_then(serde_json::Value::as_str) == Some("multiexec_exclude"))
        .expect("multiexec entry");
    assert_eq!(multiexec["checkable"], true);
    assert_eq!(multiexec["checked"], false);
}
