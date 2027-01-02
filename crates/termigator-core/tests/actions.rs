//! The action table against the golden table (compat/golden/actions.json).

mod common;

use serde_json::{Value as J, json};
use termigator_core::actions::{
    ACTIONS, Action, Bindings, Context, MENUS, binding_conflicts, bindings, by_id, conflicts,
    conflicts_in, editable, is_mouse, keys_of, menu_actions, mouse_gesture, problem, set_bindings,
    shortcut_rows, side_effect, strip_mnemonics, terminal_claims,
};
use termigator_core::config::doc::{dump, load};

fn case(name: &str) -> J {
    common::golden("actions")
        .into_iter()
        .find(|c| common::name(c) == name)
        .unwrap_or_else(|| panic!("no golden case {name}"))["expect"]
        .clone()
}

fn item(a: &Action, items: J) -> J {
    let mut v = json!({
        "text": a.text,
        "keys": a.keys,
        "checkable": a.checkable,
        "tip": a.tip,
        "display_only": !a.keys.is_empty() && a.context == Context::DisplayOnly,
        "kind": if a.submenu { "submenu" } else { "action" },
    });
    if a.submenu {
        v["items"] = items;
    }
    v
}

fn items(path: &str) -> J {
    let mut out = Vec::new();
    for a in menu_actions(path) {
        if a.sep_before {
            out.push(json!({"kind": "separator"}));
        }
        let sub = if a.submenu {
            items(&format!("{path}/{}", strip_mnemonics(a.text)))
        } else {
            J::Null
        };
        out.push(item(a, sub));
    }
    J::Array(out)
}

#[test]
fn menu_layout_equals_golden() {
    let rust: Vec<J> = MENUS
        .iter()
        .map(|m| json!({"text": m, "items": items(&strip_mnemonics(m))}))
        .collect();
    assert_eq!(J::Array(rust), case("menus"));
}

#[test]
fn window_actions_outside_menus_equal_golden() {
    let rust: Vec<J> = ACTIONS
        .iter()
        .filter(|a| a.menu.is_empty() && a.context == Context::Window)
        .map(|a| item(a, J::Null))
        .collect();
    assert_eq!(J::Array(rust), case("window_actions_outside_menus"));
}

#[test]
fn shortcut_rows_equal_golden() {
    // The golden table lists bound keys only; the editor adds the unbound actions and the
    // detached-window keys.
    let rust: Vec<J> = shortcut_rows(&Bindings::new())
        .into_iter()
        .filter(|r| !r.keys.is_empty() && r.menu != "Detached window")
        .map(|r| json!([r.menu, r.text, r.keys.join(", ")]))
        .collect();
    assert_eq!(J::Array(rust), case("shortcut_rows"));
}

// The shortcuts dialog groups consecutive rows: every menu must be one run of rows.
#[test]
fn shortcut_rows_keep_each_menu_together() {
    let rows = shortcut_rows(&Bindings::new());
    let mut seen: Vec<&str> = Vec::new();
    for menu in rows.iter().map(|r| &r.menu) {
        if seen.last() != Some(&menu.as_str()) {
            assert!(
                !seen.contains(&menu.as_str()),
                "{menu} split into two sections"
            );
            seen.push(menu);
        }
    }
}

#[test]
fn ids_unique_and_lookup_works() {
    for (i, a) in ACTIONS.iter().enumerate() {
        assert!(
            ACTIONS[..i].iter().all(|b| b.id != a.id),
            "duplicate id {}",
            a.id
        );
        assert_eq!(by_id(a.id).map(|b| b.id), Some(a.id));
    }
    assert!(by_id("no.such").is_none());
    assert_eq!(
        by_id("file.quit").map(|a| a.keys),
        Some(&["Ctrl+Shift+Q"][..])
    );
}

const DUP_MNEMONICS: [&str; 4] = [
    "file.quit",
    "edit.copy_conn_command",
    "view.split_right",
    "session.close_tab",
];

#[test]
fn every_menu_path_exists_and_mnemonics_are_unique() {
    let mut paths: Vec<String> = MENUS.iter().map(|m| strip_mnemonics(m)).collect();
    for a in ACTIONS.iter().filter(|a| a.submenu) {
        paths.push(format!("{}/{}", a.menu, strip_mnemonics(a.text)));
    }
    for a in ACTIONS.iter().filter(|a| !a.menu.is_empty()) {
        assert!(
            paths.iter().any(|p| p == a.menu),
            "{}: no menu {}",
            a.id,
            a.menu
        );
    }
    // Qt cycles through entries sharing a mnemonic; these repeats are kept as in the golden table.
    let mut dups = Vec::new();
    for p in &paths {
        let mut seen = Vec::new();
        for a in menu_actions(p) {
            let t = a.text.replace("&&", "");
            if let Some(i) = t.find('&') {
                let c = t[i + 1..].chars().next().map(|c| c.to_ascii_lowercase());
                if seen.contains(&c) {
                    dups.push(a.id);
                }
                seen.push(c);
            }
        }
    }
    assert_eq!(dups, DUP_MNEMONICS);
    let tops: Vec<_> = MENUS
        .iter()
        .map(|m| m.replace('&', "").to_lowercase())
        .collect();
    assert_eq!(tops.len(), 7);
}

#[test]
fn no_shortcut_conflicts() {
    assert_eq!(conflicts(), vec![]);
}

#[test]
fn conflicts_are_detected_only_in_overlapping_contexts() {
    const fn a(id: &'static str, keys: &'static [&'static str], context: Context) -> Action {
        Action {
            id,
            menu: "",
            text: "",
            icon: "",
            keys,
            context,
            sep_before: false,
            checkable: false,
            submenu: false,
            terminal_consumes: false,
            tip: "",
        }
    }
    let t = [
        a("w", &["Ctrl+Shift+W"], Context::Window),
        a("d", &["Ctrl+Shift+W"], Context::DetachedWindow),
        a("h", &["Shift+Ctrl+W", "F2"], Context::HostList),
        a("x", &["F2"], Context::DisplayOnly),
    ];
    let got = conflicts_in(&t);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!((got[0].first, got[0].second), ("w", "h"));
}

#[test]
fn no_action_takes_a_bare_ctrl_letter_from_the_shell() {
    for a in ACTIONS {
        for k in a.keys {
            if a.context == Context::HostList {
                continue; // live only while the host list has focus, never in a terminal
            }
            assert!(!terminal_claims(k), "{}: {k} belongs to the terminal", a.id);
        }
    }
    // The host-list exceptions: Enter, the search, Esc, Ctrl+R and the editing keys of a file manager.
    let claimed: Vec<_> = ACTIONS
        .iter()
        .filter(|a| a.context == Context::HostList)
        .flat_map(|a| a.keys.iter().copied())
        .filter(|k| terminal_claims(k))
        .collect();
    assert_eq!(
        claimed,
        [
            "Return", "Enter", "Ctrl+F", "Ctrl+L", "Esc", "Ctrl+A", "Ctrl+C", "Ctrl+X", "Ctrl+V",
            "Ctrl+N", "Ctrl+R"
        ]
    );
}

#[test]
fn terminal_routing_table() {
    for k in [
        "Ctrl+A",
        "Ctrl+L",
        "Ctrl+C",
        "Ctrl+Z",
        "Ctrl+Space",
        "Ctrl+@",
        "Ctrl+[",
        "Ctrl+\\",
        "Ctrl+]",
        "Ctrl+^",
        "Ctrl+_",
        "Ctrl+Shift+_",
        "Ctrl+Shift+@",
        "Ctrl+Shift+^",
        "Tab",
        "Return",
        "Enter",
        "Backspace",
        "Esc",
    ] {
        assert!(terminal_claims(k), "{k} must go to the terminal");
    }
    for k in [
        "Ctrl+Shift+A",
        "Ctrl+Shift+L",
        "Ctrl+Shift+Space",
        "Ctrl+Alt+S",
        "Ctrl+Alt+A",
        "Alt+1",
        "Alt+Up",
        "Ctrl+Tab",
        "Ctrl+Shift+Tab",
        "Ctrl+PgUp",
        "Ctrl+F4",
        "F11",
        "F2",
        "Delete",
        "Ctrl+0",
        "Ctrl+-",
        "Ctrl++",
        "Ctrl+=",
        "Ctrl+(",
        "Ctrl+)",
        "Ctrl+,",
        "Ctrl+Shift+,",
        "Shift+Ins",
        "Shift+F10",
        "Meta+A",
        "Shift+A",
        "Ctrl+Shift+F11",
    ] {
        assert!(!terminal_claims(k), "{k} must reach the application");
    }
}

#[test]
fn spec_alternatives_are_present() {
    let keys = |id: &str| by_id(id).map(|a| a.keys.to_vec());
    assert_eq!(
        keys("view.split_right"),
        Some(vec!["Ctrl+(", "Ctrl+Shift+E"])
    );
    assert_eq!(
        keys("view.split_down"),
        Some(vec!["Ctrl+)", "Ctrl+Shift+D"])
    );
    assert_eq!(keys("view.split_left"), Some(vec![]));
    assert_eq!(keys("view.split_up"), Some(vec![]));
    assert_eq!(keys("view.focus_pane_left"), Some(vec!["Alt+Shift+Left"]));
    assert_eq!(keys("view.focus_pane_right"), Some(vec!["Alt+Shift+Right"]));
    assert_eq!(keys("view.focus_pane_up"), Some(vec!["Alt+Shift+Up"]));
    assert_eq!(keys("view.focus_pane_down"), Some(vec!["Alt+Shift+Down"]));
    assert_eq!(keys("view.move_tab_left"), Some(vec!["Ctrl+Shift+Left"]));
    assert_eq!(keys("view.move_tab_right"), Some(vec!["Ctrl+Shift+Right"]));
    assert_eq!(keys("view.move_tab_up"), Some(vec!["Ctrl+Shift+Up"]));
    assert_eq!(keys("view.move_tab_down"), Some(vec!["Ctrl+Shift+Down"]));
    assert_eq!(keys("view.next_tab"), Some(vec!["Ctrl+Tab", "Ctrl+PgDown"]));
    assert_eq!(
        keys("session.close_tab"),
        Some(vec!["Ctrl+Shift+W", "Ctrl+F4"])
    );
    assert_eq!(
        keys("settings.configure"),
        Some(vec!["Ctrl+Shift+,", "Ctrl+,"])
    );
    assert_eq!(keys("tabs.goto_last"), Some(vec!["Alt+9"]));
}

/// Every action that appears in a menu or on the toolbar has a theme icon.
#[test]
fn every_menu_action_has_an_icon() {
    let bare: Vec<_> = ACTIONS
        .iter()
        .filter(|a| !a.menu.is_empty() && !a.text.is_empty() && a.icon.is_empty())
        .map(|a| a.id)
        .collect();
    assert!(bare.is_empty(), "menu actions without an icon: {bare:?}");
}

/// KDE's Show Menubar key; MultiExec moved off it to Ctrl+Alt+M (also in detached windows).
#[test]
fn menubar_takes_ctrl_shift_m_multiexec_moves_to_ctrl_alt_m() {
    let m = by_id("view.menubar").expect("menubar");
    assert_eq!(
        (m.menu, m.keys, m.checkable),
        ("View", &["Ctrl+Shift+M"][..], true)
    );
    assert_eq!(
        by_id("session.multiexec").map(|a| a.keys),
        Some(&["Ctrl+Alt+M"][..])
    );
    assert_eq!(
        by_id("detached.multiexec").map(|a| a.keys),
        Some(&["Ctrl+Alt+M"][..])
    );
    assert!(!terminal_claims("Ctrl+Alt+M") && !terminal_claims("Ctrl+Shift+M"));
}

/// The ☰ shows the top-level menus as submenus with an icon each, as Konsole's does.
#[test]
fn every_top_level_menu_has_an_icon() {
    use termigator_core::actions::menu_icon;
    for title in MENUS {
        assert!(!menu_icon(title).is_empty(), "no icon for {title}");
    }
    assert_eq!(menu_icon("&Help"), "help-contents");
    assert_eq!(menu_icon("&Nope"), "");
}

fn cfg(text: &str) -> termigator_core::config::doc::Value {
    load(text).expect("yaml")
}

#[test]
fn every_editable_action_is_a_row_and_fixed_rows_have_no_id() {
    let rows = shortcut_rows(&Bindings::new());
    for a in ACTIONS.iter().filter(|a| editable(a)) {
        assert!(rows.iter().any(|r| r.id == a.id), "{} not listed", a.id);
    }
    let fixed: Vec<_> = rows.iter().filter(|r| r.id.is_empty()).collect();
    assert!(
        fixed
            .iter()
            .all(|r| r.menu == "Host list" || r.menu == "Files" || r.menu == "Commander")
    );
    assert!(!editable(by_id("hostlist.rename").expect("row")));
    assert!(!editable(by_id("file.import").expect("submenu")));
    assert!(editable(by_id("detached.attach").expect("row")));
}

#[test]
fn bindings_round_trip_only_the_changes() {
    let mut c = cfg("window: {menubar: false}\n");
    let mut b = Bindings::new();
    b.insert("view.next_tab".into(), vec!["Alt+Tab".into()]);
    b.insert("view.prev_tab".into(), vec![]); // unbound
    b.insert("file.quit".into(), vec!["Ctrl+Shift+Q".into()]); // the default: not stored
    b.insert(
        "tabs.goto_1".into(),
        vec!["Ctrl+1".into(), "BackButton".into()],
    );
    assert!(set_bindings(&mut c, &b));
    assert!(!set_bindings(&mut c, &b), "unchanged second time");
    let text = dump(&c);
    assert!(!text.contains("file.quit"), "{text}");
    let back = bindings(&cfg(&text));
    assert_eq!(back.get("view.next_tab"), Some(&vec!["Alt+Tab".to_owned()]));
    assert_eq!(back.get("view.prev_tab"), Some(&vec![]));
    assert_eq!(back.get("file.quit"), None);
    let quit = by_id("file.quit").expect("quit");
    assert_eq!(keys_of(quit, &back), ["Ctrl+Shift+Q"]);
    // Back to the defaults: the section goes away.
    assert!(set_bindings(&mut c, &Bindings::new()));
    assert!(c.get("shortcuts").is_none());
}

#[test]
fn hand_edited_bindings_are_checked() {
    let b = bindings(&cfg(
        "shortcuts:\n  view.next_tab: Alt+Tab\n  hostlist.rename: [F3]\n  no.such: [F4]\n  \
         session.rename: [Ctrl+C, F6]\n  view.sidebar: ~\n",
    ));
    assert_eq!(b.get("view.next_tab"), Some(&vec!["Alt+Tab".to_owned()]));
    assert_eq!(b.get("session.rename"), Some(&vec!["F6".to_owned()]));
    assert_eq!(b.get("view.sidebar"), Some(&vec![]));
    assert!(!b.contains_key("hostlist.rename") && !b.contains_key("no.such"));
}

#[test]
fn problems_and_side_effects() {
    assert!(problem("Ctrl+C").is_some(), "the shell's ^C");
    assert!(problem("Tab").is_some());
    assert!(problem("Ctrl+").is_some() && problem("Ctrl+Shift").is_some());
    for ok in [
        "Alt+Tab",
        "Ctrl+1",
        "F6",
        "Ctrl+WheelUp",
        "WheelDown",
        "MiddleButton",
    ] {
        assert_eq!(problem(ok), None, "{ok}");
    }
    // A bare key (or Shift+key) would stop typing in terminals and lists: refused, except F-keys,
    // gestures and the table's own keys.
    for bare in [
        "A",
        "Shift+A",
        "1",
        "Space",
        "Up",
        "Delete",
        "Home",
        "PgDown",
        "Shift+Ins",
    ] {
        let refused = problem(bare).is_some();
        assert_eq!(refused, bare != "Shift+Ins", "{bare}");
    }
    for ok in [
        "F5",
        "Shift+F5",
        "Alt+B",
        "Meta+Up",
        "Ctrl+Shift+A",
        "BackButton",
    ] {
        assert_eq!(problem(ok), None, "{ok}");
    }
    for a in ACTIONS.iter().filter(|a| editable(a)) {
        for k in a.keys {
            assert_eq!(problem(k), None, "{}: default {k}", a.id);
        }
    }
    assert!(!side_effect("WheelUp").is_empty());
    assert!(!side_effect("MiddleButton").is_empty());
    assert_eq!(side_effect("Ctrl+WheelUp"), "");
    assert_eq!(side_effect("F6"), "");
}

#[test]
fn mouse_gestures_are_normalised_like_the_input_filter() {
    assert!(is_mouse("Ctrl+WheelUp") && is_mouse("forwardbutton") && !is_mouse("Ctrl+W"));
    assert_eq!(
        mouse_gesture("Alt+Ctrl+wheeldown").as_deref(),
        Some("Ctrl+Alt+WheelDown")
    );
    assert_eq!(
        mouse_gesture("Shift+Ctrl+MiddleButton").as_deref(),
        Some("Ctrl+Shift+MiddleButton")
    );
    assert_eq!(mouse_gesture("F5"), None);
    // Ctrl+wheel zooms the terminal, as in Konsole.
    assert!(
        by_id("view.zoom_in")
            .expect("zoom")
            .keys
            .contains(&"Ctrl+WheelUp")
    );
    assert!(
        by_id("view.zoom_out")
            .expect("zoom")
            .keys
            .contains(&"Ctrl+WheelDown")
    );
}

#[test]
fn pane_focus_defaults_yield_to_existing_main_window_bindings() {
    for key in ["Alt+Shift+Left", "Shift+Alt+Left"] {
        let config = cfg(&format!(
            "shortcuts:\n  view.next_tab: {key}\n  detached.attach: Alt+Shift+Right\n  edit.copy: Shift+Alt+Up\n"
        ));
        let b = bindings(&config);
        let shortcuts = termigator_core::window::shortcuts_json_value(&b);
        let keys = &shortcuts["keys"];
        assert_eq!(keys["view.next_tab"], json!([key]));
        assert_eq!(keys["view.focus_pane_left"], json!([]));
        assert_eq!(keys["view.focus_pane_up"], json!([]));
        assert_eq!(keys["view.focus_pane_right"], json!(["Alt+Shift+Right"]));
        assert_eq!(keys["view.focus_pane_down"], json!(["Alt+Shift+Down"]));
        assert!(binding_conflicts(&b).is_empty());
    }
}

#[test]
fn user_bindings_conflict_like_the_table() {
    assert_eq!(binding_conflicts(&Bindings::new()), vec![]);
    let mut b = Bindings::new();
    b.insert("view.next_tab".into(), vec!["F2".into()]); // the host list's rename
    b.insert("session.duplicate".into(), vec!["Ctrl+Shift+T".into()]); // New tab
    b.insert("detached.attach".into(), vec!["Ctrl+WheelUp".into()]); // zoom, also in detached windows
    b.insert("detached.new_tab".into(), vec!["F2".into()]); // other window: no conflict
    b.insert("view.prev_tab".into(), vec!["F5".into()]); // the Files lists' Refresh
    let got: Vec<_> = binding_conflicts(&b)
        .into_iter()
        .map(|c| (c.first, c.second))
        .collect();
    assert_eq!(
        got,
        [
            ("file.new_tab", "session.duplicate"),
            ("view.zoom_in", "detached.attach"),
            ("view.next_tab", "hostlist.rename"),
            ("view.prev_tab", "files.refresh"),
        ]
    );
}

#[test]
fn a_doubled_ampersand_is_text_and_ctrl_space_is_the_terminals() {
    assert_eq!(strip_mnemonics("Save && &close"), "Save & close");
    for k in ["Ctrl+Space", "Ctrl+@", "Ctrl+_"] {
        assert!(terminal_claims(k), "{k}");
    }
    assert!(!terminal_claims("Ctrl+Alt+Space"));
}
