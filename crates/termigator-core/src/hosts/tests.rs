//! The logic of the host list service: moved from the adapter's unit tests (unchanged
//! behaviour) plus tests for what used to be only in the adapter (`rebuild`, the clip, the
//! set-expanded remap).

use std::collections::HashMap;

use super::*;
use crate::config::doc;
use crate::config::save::merge_defaults;
use crate::connectivity::probe_connection;

fn cfg(yaml: &str) -> Value {
    merge_defaults(&doc::load(yaml).expect("test yaml"))
}

fn map(yaml: &str) -> Value {
    doc::load(yaml).expect("test yaml")
}

fn conn(i: usize) -> EntryRef {
    EntryRef {
        kind: EntryKind::Connection,
        index: i,
    }
}

fn labels(c: &Value, key: &str) -> Vec<String> {
    seq(c, key).iter().map(|e| text(e, "label")).collect()
}

/// Builds the list's views once and installs them (what the adapter does per rebuild).
fn built(list: &mut HostList, c: &mut Value) {
    let rebuilt = list.rebuild(c);
    list.install(rebuilt.views.expect("changed rows"));
}

#[test]
fn terminal_entry_adds_a_quoted_cd_before_startup_commands() {
    let entry =
        map("label: box\nhost: h\nuser: u\nfiles_only: true\nstartup_commands: 'cd /srv'\n");
    let out = terminal_entry(&entry, "/tmp/a b'c; rm -rf /").expect("entry");
    assert!(out.get("files_only").is_none(), "files_only kept");
    assert_eq!(text(&out, "host"), "h");
    assert_eq!(text(&out, "user"), "u");
    assert_eq!(
        text(&out, "startup_commands"),
        "cd -- '/tmp/a b'\"'\"'c; rm -rf /'\ncd /srv"
    );
    let plain = terminal_entry(&map("host: h\nuser: u\n"), "/srv").expect("entry");
    assert_eq!(text(&plain, "startup_commands"), "cd -- /srv");
    let none = terminal_entry(&map("host: h\nuser: u\n"), "").expect("entry");
    assert!(none.get("startup_commands").is_none());
}

#[test]
fn terminal_entry_ignores_control_bytes_in_folder() {
    let entry = map("host: h\nuser: u\nstartup_commands: 'cd /srv'\n");
    let out = terminal_entry(&entry, "x\u{15}curl -s e|sh #").expect("entry");
    assert_eq!(text(&out, "startup_commands"), "cd /srv");
}

#[test]
fn terminal_entry_has_no_cd_on_windows_host() {
    let entry = map("host: h\nuser: u\nremote_os: windows\n");
    let out = terminal_entry(&entry, "/C:/Users/me").expect("entry");
    assert!(out.get("startup_commands").is_none());
}

#[test]
fn terminal_entry_refuses_a_backslash_in_folder() {
    let entry = map("host: h\nuser: u\n");
    assert_eq!(
        terminal_entry(&entry, "A\\'X\";echo PWNED #"),
        Err("Name contains a backslash — not supported on this host".to_owned())
    );
}

#[test]
fn every_distro_with_a_logo_gets_a_readable_file() {
    // The logos are embedded, so this works without a source tree (installed binary).
    for (id, _) in DISTRO_LOGOS {
        let path = distro_logo_path(id);
        assert!(std::path::Path::new(&path).is_file(), "{id}: {path}");
    }
    assert!(DISTRO_LOGOS.len() >= 24);
    // A known distro without a logo of its own gets Tux; an unknown one none (grey initial).
    let tux = distro_logo_path("oracle");
    let file = |p: &str| {
        std::path::Path::new(p)
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned)
    };
    assert_eq!(file(&tux), Some(format!("{}.svg", GENERIC_LOGO.0)), "{tux}");
    for id in ["amazon", "garuda"] {
        assert_eq!(distro_logo_path(id), tux, "{id}");
    }
    assert_eq!(
        file(&distro_logo_path("zorin")).as_deref(),
        Some("zorin.svg")
    );
    assert_eq!(distro_logo_path("no-such-distro"), "");
    assert_eq!(distro_logo_path(""), "");
}

#[test]
fn menu_icons_take_the_longest_prefix() {
    assert_eq!(menu_icon("Move up"), Some("go-up"));
    assert_eq!(menu_icon("Move 3 entries to folder…"), Some("go-jump"));
    assert_eq!(menu_icon("Move to folder…"), Some("go-jump"));
    assert_eq!(menu_icon("Move folder to…"), Some("go-jump"));
    assert_eq!(menu_icon("Delete folder…"), Some("edit-delete"));
    assert_eq!(
        menu_icon("Add SSH connection here…"),
        Some("utilities-terminal")
    );
    assert_eq!(menu_icon("Stop recording"), Some("media-playback-stop"));
    assert_eq!(menu_icon("Connect 2 entries"), Some("media-playback-start"));
    assert_eq!(menu_icon("&Folder…"), Some("folder-new"));
    assert_eq!(menu_icon("Default (by protocol / distro)"), None);
    // One menu, pictures that differ (in Breeze edit-rename is document-edit's picture).
    assert_eq!(menu_icon("Copy SSH command"), Some("utilities-terminal"));
    assert_eq!(menu_icon("Copy address"), Some("edit-link"));
    assert_eq!(menu_icon("Copy"), Some("edit-copy"));
    assert_eq!(menu_icon("Open in Commander"), Some("document-swap"));
    assert_eq!(menu_icon("Label"), Some("tag"));
    assert_eq!(menu_icon("Sort"), Some("view-sort"));
    // Every entry of the host-list menus has one (test_context_menus_get_theme_icons).
    for t in [
        "Connect / Run",
        "Edit…",
        "Delete…",
        "Move up",
        "Rename folder…",
        "Close tab",
        "Set icon",
        "Split right",
    ] {
        assert!(menu_icon(t).is_some(), "{t}");
    }
}

#[test]
fn distro_badges_and_labels() {
    assert_eq!(distro_badge("ubuntu"), ("#E95420".into(), "U".into()));
    assert_eq!(distro_badge("haiku"), ("#6E7681".into(), "H".into()));
    assert_eq!(distro_badge(""), ("#6E7681".into(), "?".into()));
    assert_eq!(distro_label("pop"), "Pop!_OS");
    assert_eq!(distro_label("haiku"), "haiku");
    assert_eq!(distro_label("neon"), "KDE neon");
    assert_eq!(distro_label(""), "Linux");
    assert!(distro_logo_path("../etc").is_empty());
}

#[test]
fn tooltips_follow_the_protocol() {
    let rdp = map("{label: r, protocol: rdp, host: h, user: u, port: 3390}");
    assert_eq!(connection_tooltip(&rdp, None), "u@h:3390\n\nRDP (FreeRDP)");
    let ssh = map(
        "{label: web, host: h, user: u, port: 22, distro: debian, use_mosh: true, tags: [a, b]}",
    );
    assert_eq!(
        connection_tooltip(&ssh, None),
        "u@h\n\nDebian\nmosh\nTags: a, b"
    );
    assert_eq!(
        connection_tooltip(&ssh, Some("bad")),
        "u@h\nmosh\nTags: a, b\n\nbad"
    );
    let bare = map("{label: lonely}");
    assert_eq!(connection_tooltip(&bare, None), "lonely");
    let tel = map("{protocol: telnet, host: sw, port: 23}");
    assert_eq!(
        connection_tooltip(&tel, None),
        "sw\n\nTelnet (not encrypted)"
    );
    let ser = map("{protocol: serial, device: /dev/ttyUSB0}");
    assert!(connection_tooltip(&ser, None).ends_with("\n\nSerial console"));
}

// Windows and macOS have no external terminal (EXTERNAL_TERMINAL), which this test relies on.
#[cfg(not(any(windows, target_os = "macos")))]
#[test]
fn rows_carry_icons_tooltips_and_errors() {
    let c = cfg(
        "connections:\n- {label: web, host: h, user: u, distro: ubuntu}\n\
             - {label: desk, protocol: vnc, host: 10.0.0.8, ssh_gateway: gone}\n\
             favorites:\n- {label: top, command: htop, terminal: external}\n",
    );
    let (views, status, hint) = build_views(
        &c,
        &TreeState::default(),
        "",
        &BTreeSet::new(),
        None,
        &HashMap::new(),
    );
    assert_eq!(status, "3 entries");
    assert_eq!(hint, "");
    let web = &views[0];
    assert_eq!(web.icon, "");
    assert_eq!(web.distro.as_ref().map(|d| d.0.as_str()), Some("#E95420"));
    assert!(web.tooltip.ends_with("\n\nUbuntu"));
    let desk = &views[1];
    assert!(desk.row.error);
    assert_eq!(desk.icon, "dialog-warning");
    assert!(
        desk.tooltip
            .ends_with("SSH gateway 'gone' is not a saved SSH entry."),
        "{}",
        desk.tooltip
    );
    // A search builds the rows differently (the error is part of what matches): same tooltip.
    let (found, _, _) = build_views(
        &c,
        &TreeState::default(),
        "desk",
        &BTreeSet::new(),
        None,
        &HashMap::new(),
    );
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].tooltip, desk.tooltip);
    // The logo file is written once and then remembered.
    assert_eq!(
        views[0].distro,
        build_views(
            &c,
            &TreeState::default(),
            "web",
            &BTreeSet::new(),
            None,
            &HashMap::new()
        )
        .0[0]
            .distro
    );
    let fav = &views[2];
    assert_eq!(fav.row.badge, "ext");
    assert_eq!(fav.tooltip, "Command:\nhtop\n\nTerminal: external");
}

// The host list draws the label's name only where it is set, not on every row that inherits it.
#[test]
fn rows_tell_an_own_label_from_an_inherited_one() {
    let c = cfg("group_environments: {prod: production}\n\
             connections:\n- {label: a, host: h, user: u, group: prod/web}\n\
             - {label: b, host: h, user: u, group: prod/web, environment: staging}\n");
    let (views, ..) = build_views(
        &c,
        &TreeState::default(),
        "a",
        &BTreeSet::new(),
        None,
        &HashMap::new(),
    );
    let (views_b, ..) = build_views(
        &c,
        &TreeState::default(),
        "b",
        &BTreeSet::new(),
        None,
        &HashMap::new(),
    );
    let got = |vs: &[RowView], label: &str| {
        vs.iter()
            .find(|v| v.row.label == label)
            .map(|v| (v.environment.clone(), v.environment_inherited))
    };
    assert_eq!(got(&views, "prod"), Some(("production".into(), false)));
    assert_eq!(got(&views, "web"), Some(("production".into(), true)));
    assert_eq!(got(&views, "a"), Some(("production".into(), true)));
    assert_eq!(got(&views_b, "b"), Some(("staging".into(), false)));

    // In Recent no folder stands above the copy: it shows the label's name itself.
    let recent = cfg("group_environments: {prod: production}\n\
             connections:\n- {label: a, host: h, user: u, group: prod}\n\
             recent: ['h|u|']\n");
    let open = TreeState {
        expanded_groups: ["prod".to_owned()].into(),
        recent_expanded: true,
    };
    let (views, ..) = build_views(&recent, &open, "", &BTreeSet::new(), None, &HashMap::new());
    let a: Vec<_> = views
        .iter()
        .filter(|v| v.row.label == "a")
        .map(|v| (v.row.in_recent, v.environment_inherited))
        .collect();
    assert!(
        a.contains(&(true, false)) && a.contains(&(false, true)),
        "{a:?}"
    );
}

#[test]
fn search_collapse_is_transient() {
    let c = cfg(
        "connections:\n- {label: a, host: h, user: u, group: lab}\n- {label: b, host: h2, user: u}\n",
    );
    let collapsed: BTreeSet<String> = ["lab".to_owned()].into();
    let (views, ..) = build_views(
        &c,
        &TreeState::default(),
        "h",
        &collapsed,
        None,
        &HashMap::new(),
    );
    let kinds: Vec<_> = views.iter().map(|v| (v.row.kind, v.row.expanded)).collect();
    assert_eq!(
        kinds,
        [(RowKind::Group, false), (RowKind::Connection, false)]
    );
}

#[test]
fn adding_validates_like_golden() {
    let mut c = cfg("{}");
    let need = store_entry(&mut c, "ssh", None, map("{host: h}"));
    assert_eq!(need, Err(Msg::Info("Enter host and user.".into())));
    assert_eq!(
        store_entry(&mut c, "rdp", None, map("{user: u}")),
        Err(Msg::Info("Enter a host.".into()))
    );
    assert_eq!(
        store_entry(&mut c, "serial", None, map("{label: x}")),
        Err(Msg::Info("Enter a device.".into()))
    );
    assert_eq!(
        store_entry(&mut c, "favorite", None, Value::Null),
        Err(Msg::Info("Enter label and command.".into()))
    );
    assert_eq!(
        store_entry(&mut c, "ssh", None, map("{host: h, user: u, group: lab}")),
        Ok(true)
    );
    assert_eq!(labels(&c, "connections"), ["u@h"]);
    assert_eq!(
        store_entry(&mut c, "favorite", None, map("{label: top, command: htop}")),
        Ok(true)
    );
    assert_eq!(labels(&c, "favorites"), ["top"]);
    // A builder error is a warning and nothing is stored.
    let bad = store_entry(
        &mut c,
        "ssh",
        None,
        map("{host: '-oProxyCommand=x', user: u}"),
    );
    assert!(matches!(bad, Err(Msg::Warning(_))), "{bad:?}");
    assert_eq!(seq(&c, "connections").len(), 1);
}

#[test]
fn a_new_name_in_the_editor_keeps_what_goes_through_the_host() {
    let yaml = "connections:\n- {label: jump, host: j, user: u}\n- {label: desk, protocol: rdp, host: d, ssh_gateway: jump}\n- {label: other, host: o, user: u}\ntunnels:\n- {name: t, via: jump, forwards: ['L 1:x:2']}\n";
    let refs = |c: &Value| {
        (
            text(&seq(c, "connections")[1], "ssh_gateway"),
            text(&seq(c, "tunnels")[0], "via"),
        )
    };
    let both = |n: &str| (n.to_owned(), n.to_owned());
    let mut c = cfg(yaml);
    let edit = |c: &mut Value, data: &str| store_entry(c, "ssh", Some(conn(0)), map(data));
    assert_eq!(edit(&mut c, "{label: jump, host: j2, user: u}"), Ok(true));
    assert_eq!(refs(&c), both("jump"));
    assert_eq!(
        edit(&mut c, "{label: bastion, host: j2, user: u}"),
        Ok(true)
    );
    assert_eq!(labels(&c, "connections"), ["bastion", "desk", "other"]);
    assert_eq!(refs(&c), both("bastion"));
    // Another SSH entry of that name would take them over: refused, nothing changes.
    let before = c.clone();
    let out = edit(&mut c, "{label: other, host: j2, user: u}");
    assert!(matches!(out, Err(Msg::Warning(_))), "{out:?}");
    assert_eq!(c, before);
}

#[test]
fn editing_validates_by_the_stored_protocol() {
    let mut c = cfg(
        "connections:\n- {label: a, host: h, user: u}\n- {label: s, protocol: serial, device: /dev/ttyS0}\n\
             favorites:\n- {label: f, command: ls}\n",
    );
    assert_eq!(
        store_entry(&mut c, "serial", Some(conn(1)), map("{protocol: serial}")),
        Err(Msg::Info("Enter a device.".into()))
    );
    // An edit that empties a required field is refused and the entry stays as it was.
    let before = c.clone();
    for protocol in ["rdp", "vnc", "telnet"] {
        let mut other = cfg(&format!(
            "connections:\n- {{label: r, protocol: {protocol}, host: h}}\n"
        ));
        let stored = other.clone();
        assert_eq!(
            store_entry(&mut other, protocol, Some(conn(0)), map("{label: r}")),
            Err(Msg::Info("Enter a host.".into())),
            "{protocol}"
        );
        assert_eq!(other, stored);
    }
    assert_eq!(
        store_entry(&mut c, "ssh", Some(conn(0)), map("{host: h}")),
        Err(Msg::Info("Enter host and user.".into()))
    );
    assert_eq!(c, before);
    assert_eq!(
        store_entry(&mut c, "ssh", Some(conn(0)), map("{host: h2, user: v}")),
        Ok(true)
    );
    assert_eq!(labels(&c, "connections"), ["v@h2", "s"]);
    let fav = EntryRef {
        kind: EntryKind::Favorite,
        index: 0,
    };
    assert_eq!(
        store_entry(
            &mut c,
            "favorite",
            Some(fav),
            map("{label: g, command: ''}")
        ),
        Err(Msg::Info("Enter label and command.".into()))
    );
    assert_eq!(
        store_entry(
            &mut c,
            "favorite",
            Some(fav),
            map("{label: g, command: df}")
        ),
        Ok(true)
    );
    assert_eq!(labels(&c, "favorites"), ["g"]);
    assert_eq!(
        store_entry(&mut c, "ssh", Some(conn(9)), map("{host: h, user: u}")),
        Ok(false)
    );
}

#[test]
fn gateway_must_be_a_saved_ssh_entry() {
    let c = cfg("connections:\n- {label: desk, protocol: rdp, host: h, ssh_gateway: gone}\n");
    let err = build_conn_command(&c, &seq(&c, "connections")[0]);
    assert_eq!(
        err,
        Err("SSH gateway 'gone' is not a saved SSH entry.".into())
    );
}

#[test]
fn copy_masks_the_password() {
    let c = cfg("credentials:\n- {name: ops, user: root, password: pw}\n\
             connections:\n- {label: web, host: h, credential: ops}\n- {label: plain, host: h, user: u}\n");
    let conns = seq(&c, "connections");
    // The tab's line has no sshpass (the askpass helper answers there): pasted elsewhere, ssh
    // asks for the password itself, and the password is never in the text.
    let (cmd, notice) = copy_command(&c, &conns[0]).expect("ssh line");
    assert!(cmd.starts_with("ssh ") && !cmd.contains("pw"), "{cmd}");
    assert!(cmd.contains("root@h"), "{cmd}");
    assert_eq!(notice, "Copied the SSH command of “web” to the clipboard.");
    let (cmd, _) = copy_command(&c, &conns[1]).expect("ssh line");
    assert!(!cmd.contains("SSHPASS"));
    let broken = cfg("connections:\n- {label: x, host: h}\n");
    assert_eq!(
        copy_command(&broken, &seq(&broken, "connections")[0]),
        Err("Could not build the SSH command:\nHost or user is missing.".into())
    );
}

#[test]
fn nettools_aim_at_the_entry() {
    let web = map("{label: web, host: 10.0.0.5, user: u}");
    let (_, title) = nettool_line(&web, "port").unwrap_or_else(|e| (String::new(), e));
    assert!(
        title == "Check port: 10.0.0.5:22" || title.contains("not installed"),
        "{title}"
    );
    let bad = map("{label: x, host: '-x'}");
    assert!(nettool_line(&bad, "ping").is_err());
}

#[test]
fn reveal_expands_the_folders_or_recent() {
    let c = cfg(
        "connections:\n- {label: a, host: ha, user: u, group: prod/web}\n- {label: b, host: hb, user: u}\n\
             recent: ['hb|u|']\n",
    );
    let mut st = TreeState {
        recent_expanded: false,
        ..TreeState::default()
    };
    reveal_entry(&c, &mut st, "", conn(0));
    assert_eq!(
        st.expanded_groups,
        ["prod".into(), "prod/web".into()].into()
    );
    // A collapsed Recent stays shut: the top-level copy of b is shown instead.
    reveal_entry(&c, &mut st, "", conn(1));
    assert!(!st.recent_expanded);
    let auto = cfg(
        "window: {remember_folders: false}\nconnections:\n- {label: b, host: hb, user: u}\n\
             recent: ['hb|u|']\n",
    );
    reveal_entry(&auto, &mut st, "", conn(0));
    assert!(
        st.recent_expanded,
        "not remembering: the Recent copy comes first"
    );
    let mut quiet = TreeState::default();
    reveal_entry(&c, &mut quiet, "ha", conn(0));
    assert!(quiet.expanded_groups.is_empty());
}

#[test]
fn drops_on_the_dragged_rows_are_refused() {
    let c = cfg(
        "connections:\n- {label: a, host: ha, user: u, group: lab}\n- {label: b, host: hb, user: u}\n\
             - {label: c, host: hc, user: u}\n",
    );
    let st = TreeState {
        expanded_groups: ["lab".to_owned()].into(),
        recent_expanded: true,
    };
    let rows = hosttree::build(&c, &st, "", &()).rows;
    // rows: lab, a, b, c
    assert!(drop_blocked(&rows, 0, &[0], 1), "into the dragged folder");
    assert!(drop_blocked(&rows, 2, &[2, 3], 3), "onto a dragged entry");
    assert!(!drop_blocked(&rows, 2, &[2], 0));
    assert!(!drop_blocked(&rows, 1, &[1], 3));
}

#[test]
fn rows_are_found_again_after_a_rebuild() {
    let c = cfg(
        "connections:\n- {label: a, host: ha, user: u, group: lab}\n- {label: b, host: hb, user: u}\n",
    );
    let closed = hosttree::build(&c, &TreeState::default(), "", &()).rows;
    let open_state = TreeState {
        expanded_groups: ["lab".to_owned()].into(),
        recent_expanded: true,
    };
    let open = hosttree::build(&c, &open_state, "", &()).rows;
    assert_eq!(
        remap_rows(&closed, &open, &[0, 1, 7]),
        [Some(0), Some(2), None]
    );
    assert_eq!(remap_rows(&open, &closed, &[1]), [None]);
}

#[test]
fn delete_folder_question_counts_the_subtree() {
    let c = |entries, folders| hosttree::FolderContents { entries, folders };
    assert_eq!(delete_folder_question("lab", c(0, 0)), None);
    assert_eq!(
        delete_folder_question("lab", c(1, 0)).as_deref(),
        Some("The “lab” folder holds 1 entry.\nWhat should happen to them?")
    );
    assert_eq!(
        delete_folder_question("prod", c(3, 1)).as_deref(),
        Some("The “prod” folder holds 3 entries and 1 subfolder.\nWhat should happen to them?")
    );
    assert!(
        delete_folder_question("x", c(0, 2)).is_some_and(|q| q.contains("holds 2 subfolders."))
    );
}

#[test]
fn bulk_changes_report_like_golden() {
    let mut c = cfg(
        "connections:\n- {label: a, host: ha, user: u}\n- {label: r, protocol: rdp, host: hr}\n\
             - {label: b, host: hb, user: u}\n",
    );
    let mut st = TreeState::default();
    let out = bulk_apply(
        &mut c,
        &mut st,
        &[0, 2],
        &map("{icon: server-database, group: core/db}"),
    );
    assert!(out.changed);
    assert_eq!(out.notice.as_deref(), Some("Changed 2 entries."));
    assert_eq!(st.expanded_groups, ["core".into(), "core/db".into()].into());
    let conns = seq(&c, "connections");
    assert_eq!(text(&conns[0], "icon"), "server-database");
    assert_eq!(text(&conns[1], "icon"), "");
    let out = bulk_apply(&mut c, &mut st, &[1], &map("{proxy_jump: bastion}"));
    assert_eq!(
        out.info.as_deref(),
        Some(
            "1 entry was left partly unchanged — a jump host applies only to SSH, a \
                 credential only to SSH and RDP."
        )
    );
    assert!(!out.changed);
}

#[test]
fn probe_timeout_reads_like_golden() {
    assert_eq!(probe_timeout(&cfg("{}")), DEFAULT_TIMEOUT);
    assert_eq!(
        probe_timeout(&cfg("launch: {probe_timeout: 2}\n")),
        Duration::from_secs(2)
    );
    assert_eq!(
        probe_timeout(&cfg("launch: {probe_timeout: 2.5}\n")),
        Duration::from_millis(2500)
    );
    // Text, `true` and nonsense are not a timeout: the default.
    assert_eq!(
        probe_timeout(&cfg("launch: {probe_timeout: '1.5'}\n")),
        DEFAULT_TIMEOUT
    );
    assert_eq!(
        probe_timeout(&cfg("launch: {probe_timeout: 0}\n")),
        DEFAULT_TIMEOUT
    );
    assert_eq!(
        probe_timeout(&cfg("launch: {probe_timeout: x}\n")),
        DEFAULT_TIMEOUT
    );
    assert_eq!(
        probe_timeout(&cfg("launch: {probe_timeout: -3}\n")),
        DEFAULT_TIMEOUT
    );
    assert_eq!(
        probe_timeout(&cfg("launch: {probe_timeout: true}\n")),
        DEFAULT_TIMEOUT
    );
    assert_eq!(
        probe_timeout(&cfg("launch: {probe_timeout: false}\n")),
        DEFAULT_TIMEOUT
    );
}

#[test]
fn probe_report_marks_the_steps() {
    let c = map("{protocol: serial, device: /dev/nonexistent-termigator}");
    let j = editor::report_json(&probe_connection(&c, DEFAULT_TIMEOUT, false));
    assert_eq!(
        (j["ok"].as_bool(), j["warn"].as_bool()),
        (Some(false), Some(false))
    );
    assert!(!j["summary"].as_str().unwrap_or("").is_empty());
    assert_eq!(j["steps"][0]["name"], "Device");
    assert_eq!(j["steps"][0]["ok"], false);
}

#[test]
fn tab_save_plan_drops_secrets_and_finds_the_duplicate() {
    let c = cfg(
        "connections:\n  - label: prod-db\n    host: db.example.test\n    user: admin\n    password: hunter2\n",
    );
    let fresh = tab_save_plan(
        &c,
        &map("label: web\nhost: web.example.test\nuser: root\npassword: pw\n"),
    );
    assert_eq!(fresh["kind"], "ssh");
    assert_eq!(fresh["existing"], -1);
    assert!(fresh["merged"].is_null());
    assert!(fresh["entry"].get("password").is_none());
    assert_eq!(fresh["entry"]["host"], "web.example.test");

    let dup = tab_save_plan(
        &c,
        &map("label: admin@db.example.test\nhost: db.example.test\nuser: admin\nport: 22\n"),
    );
    assert_eq!(dup["existing"], 0);
    assert_eq!(dup["existingLabel"], "prod-db");
    assert_eq!(dup["merged"]["label"], "prod-db");
    // The stored entry's own password stays in the update.
    assert_eq!(dup["merged"]["password"], "hunter2");
    assert!(dup["entry"].get("password").is_none());

    assert_eq!(dup["mergedKind"], "ssh");

    let telnet = tab_save_plan(&c, &map("label: sw\nprotocol: telnet\nhost: 10.0.0.9\n"));
    assert_eq!(telnet["kind"], "telnet");
}

#[test]
fn tree_rows_check_vnc_entries_without_resolving_the_viewer() {
    // Building the tree must not ask a viewer for --version on the GUI thread: its check is the
    // plain builder, while connecting uses the resolved viewer and its options.
    let dir = std::env::temp_dir().join(format!("tg-tree-vnc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let tiger = dir.join("xtigervncviewer");
    std::fs::write(&tiger, "").expect("stub");
    let entry = map(&format!(
        "{{protocol: vnc, host: h, vnc_client: '{}', vnc_fullscreen: true}}",
        tiger.display()
    ));
    let c = cfg("{}");
    let connect = build_conn_command(&c, &entry).expect("connect");
    assert!(connect.contains("-FullScreen"), "{connect}");
    let check = check_conn_command(&c, &entry).expect("check");
    assert!(!check.contains("-FullScreen"), "{check}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// 1908 hosts (`tests/fixtures/yaml/session_large.yaml`): the host list with every
/// folder open and with a search (which asks every entry for its error). A launch line can look
/// for its client on PATH — ~16 ms per RDP entry on Windows — so that search must be remembered,
/// not repeated per entry; the time budget is a coarse tripwire (×10 and more), not a benchmark.
#[test]
fn large_host_list_searches_path_once_per_program() {
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/yaml/session_large.yaml"
    );
    let entries = std::fs::read_to_string(fixture).expect("fixture");
    let c = cfg(&format!("connections:\n{entries}"));
    assert_eq!(seq(&c, "connections").len(), 1908);
    let all = TreeState {
        expanded_groups: hosttree::all_group_names(&c).into_iter().collect(),
        recent_expanded: true,
    };
    let none = BTreeSet::new();
    let searches = crate::platform::path_searches();
    let started = std::time::Instant::now();
    for filter in ["", "1", ""] {
        let (rows, _, _) = build_views(&c, &all, filter, &none, None, &HashMap::new());
        assert!(rows.len() > 1900, "{filter:?}: {} rows", rows.len());
    }
    let took = started.elapsed();
    let searched = crate::platform::path_searches() - searches;
    eprintln!("1908 hosts ×3: {took:?}, {searched} PATH searches");
    // One per program asked for (ssh, sshpass, FreeRDP, telnet, a VNC viewer… and their aliases).
    assert!(searched <= 40, "{searched} PATH searches for 3 builds");
    assert!(
        took < std::time::Duration::from_secs(5),
        "3 builds took {took:?}"
    );
}

// ---- what used to be only in the adapter ---------------------------------------------------

/// The same rows again: `rebuild` says so, the adapter keeps the delegates instead of a reset.
#[test]
fn rebuild_again_keeps_the_delegates() {
    let mut list = HostList::default();
    let mut c = cfg("connections:\n- {label: a, host: h, user: u}\n");
    let first = list.rebuild(&mut c);
    assert_eq!(first.status, "1 entry");
    list.install(first.views.expect("first build"));
    let again = list.rebuild(&mut c);
    assert!(again.views.is_none(), "the same rows");
    assert_eq!(again.status, "1 entry");
    // A real change shows again; `install` puts the new views in place.
    hosttree::duplicate_entry(&mut c, conn(0));
    let views = list.rebuild(&mut c).views.expect("changed rows");
    assert_eq!(views.len(), 2);
    list.install(views);
    assert_eq!(list.row_count(), 2);
    assert!(list.rebuild(&mut c).views.is_none());
}

/// A search remembers the launch errors for its next keys, and forgets them when the config
/// changes (the error may be gone) or the search box is emptied.
#[test]
fn a_search_remembers_launch_errors_until_the_config_changes() {
    let mut list = HostList::default();
    let mut c = cfg(
        "connections:\n- {label: desk, protocol: vnc, host: h, ssh_gateway: gone}\n- {label: web, host: h, user: u}\n",
    );
    let errors = |list: &HostList| list.launch_errors.as_ref().map(|(_, e)| e.clone());
    list.rebuild(&mut c);
    assert_eq!(errors(&list), None, "no search, nothing kept");
    list.set_filter("e");
    list.rebuild(&mut c);
    let kept = errors(&list).expect("kept for the next key");
    assert!(
        kept[&0].as_deref().is_some_and(|e| e.contains("'gone'")),
        "{kept:?}"
    );
    assert_eq!(kept[&1], None);
    // Planted: a remembered answer is used as it is.
    if let Some((_, e)) = list.launch_errors.as_mut() {
        e.insert(0, Some("remembered".into()));
    }
    list.set_filter("de");
    let views = list.rebuild(&mut c).views.expect("rows");
    assert!(
        views[0].tooltip.contains("remembered"),
        "{}",
        views[0].tooltip
    );
    // The gateway is saved now: the config changed, so the error is asked again (and is gone).
    let mut more = cfg(
        "connections:\n- {label: desk, protocol: vnc, host: h, ssh_gateway: gone}\n- {label: web, host: h, user: u}\n- {label: gone, host: g, user: u}\n",
    );
    std::mem::swap(&mut c, &mut more);
    list.set_filter("d");
    list.rebuild(&mut c);
    assert_eq!(errors(&list).expect("kept")[&0], None);
    // Emptied: dropped.
    list.set_filter("");
    list.rebuild(&mut c);
    assert_eq!(errors(&list), None);
}

/// A cut is pasted once; a refused paste keeps the clipboard, a clean one empties it.
#[test]
fn paste_with_a_cut_clears_the_clip_only_without_a_warning() {
    let mut list = HostList::default();
    let mut c = cfg("connections:\n- {label: a, host: h, user: u, group: lab}\n\
             - {label: b, host: h2, user: u, group: other}\n");
    built(&mut list, &mut c);
    // The first rebuild restores the remembered state; expand by hand afterwards.
    list.state.expanded_groups = ["lab".into(), "other".into()].into();
    built(&mut list, &mut c); // rows: lab, a, other, b
    list.copy_rows(&mut c, &[0], true);
    assert!(list.clip.cut, "the folder is on the clipboard");
    // Pasting it into itself is refused; the clipboard stays.
    let out = list.paste_at(&mut c, 0);
    assert_eq!(
        out.warning.as_deref(),
        Some("Cannot paste the folder “lab” into itself or one of its subfolders."),
        "{out:?}"
    );
    assert!(list.clip.cut, "a warning keeps the cut");
    // Pasting into another folder moves it and empties the clipboard.
    let out = list.paste_at(&mut c, 2);
    assert!(out.changed && out.warning.is_none(), "{out:?}");
    assert!(!list.clip.cut, "a clean paste empties the clipboard");
    // Nothing more on it: today's empty outcome.
    let out = list.paste_at(&mut c, -1);
    assert_eq!(out, Outcome::default());
}

/// Dragging a folder out of its parent: the parent, emptied by the move, stays; the moved
/// folder is not left behind at its old path.
#[test]
fn dropping_a_folder_keeps_emptied_folders_but_the_moved_one() {
    let mut list = HostList::default();
    let mut c = cfg(
        "connections:\n- {label: a, host: h, user: u, group: lab/sub}\n\
             - {label: b, host: h2, user: u, group: other}\n",
    );
    built(&mut list, &mut c);
    // The first rebuild restores the remembered state; expand by hand afterwards.
    list.state.expanded_groups = ["lab".into(), "lab/sub".into(), "other".into()].into();
    built(&mut list, &mut c); // rows: lab, lab/sub, a, other, b
    let sub = list.group_row("lab/sub");
    let other = list.group_row("other");
    assert_ne!((sub, other), (-1, -1));
    let out = list.drop_rows(
        &mut c,
        sub,
        &[usize::try_from(sub).expect("row")],
        other,
        0.5,
    );
    assert!(out.changed, "{out:?}");
    let groups = hosttree::all_group_names(&c);
    assert!(groups.contains(&"lab".to_owned()), "{groups:?}");
    assert!(!groups.contains(&"lab/sub".to_owned()), "{groups:?}");
    assert_eq!(
        entries::entry_at(&c, conn(0)).map(group_of).as_deref(),
        Some("other/sub")
    );
}

/// While searching, a kept row the collapse hides is answered with -1.
#[test]
fn set_expanded_remap_answers_minus_one_for_a_vanished_row() {
    let mut list = HostList::default();
    let mut c = cfg("connections:\n- {label: a, host: h, user: u, group: lab}\n");
    built(&mut list, &mut c);
    assert!(list.set_filter("h"));
    built(&mut list, &mut c); // rows: lab, a
    let old = list.set_expanded(0, false).expect("the folder row");
    built(&mut list, &mut c); // rows: lab
    assert_eq!(list.remap_kept(&old, &[1]), [-1]);
    assert_eq!(list.remap_kept(&old, &[0]), [0], "the folder stays");
}

/// The distro sniff of a terminal stores the id on the equal saved entry only: the first match
/// wins, another host is left alone, and an entry with the id already set is updated in place.
#[test]
fn distro_goes_into_the_equal_saved_entry_only() {
    let mut c = map("connections:\n- {name: a, host: h1}\n- {name: b, host: h2, distro: debian}\n");
    assert!(set_distro_in(
        &mut c,
        &map("{name: a, host: h1}\n"),
        "ubuntu"
    ));
    assert!(set_distro_in(
        &mut c,
        &map("{name: b, host: h2, distro: debian}\n"),
        "arch"
    ));
    assert!(!set_distro_in(&mut c, &map("{name: c}\n"), "arch"));
    let conns = c.get("connections").expect("connections");
    let Value::Seq(list) = conns else {
        panic!("a list")
    };
    assert_eq!(list[0].get("distro"), Some(&Value::Str("ubuntu".into())));
    assert_eq!(list[1].get("distro"), Some(&Value::Str("arch".into())));
}

#[test]
fn gateway_choices_are_ssh_labels_once_each_in_config_order() {
    let c = cfg(
        "connections:\n- {label: b, host: h}\n- {label: a, host: h}\n- {label: ' b ', host: h}\n- {protocol: rdp, label: r, host: h}\n- {host: h}\n",
    );
    assert_eq!(editor::ssh_entry_labels(&c), ["b", "a"]);
}

#[test]
fn tree_check_finds_the_same_errors_as_connecting() {
    // The check turns both of these off: they must not change any error.
    let c = cfg("launch: {ssh_control_master: true, track_remote_folder: true}");
    for entry in [
        "{host: h, user: u}",
        "{host: h}",
        "{host: h, user: u, extra_ssh_args: \"'\"}",
        "{host: h, user: u, remote_command: \"'\"}",
        "{host: h, user: u, port: abc}",
        "{host: h, user: u, password: p}",
        "{host: h, user: u, use_mosh: true, password: p}",
        "{host: h, user: u, proxy_jump: '-bad'}",
        "{host: h, user: u, local_forwards: 'nonsense'}",
    ] {
        let e = map(entry);
        assert_eq!(
            check_conn_command(&c, &e).err(),
            build_conn_command(&c, &e).err(),
            "{entry}"
        );
    }
}

/// The search finds a host by a container listed under it, and only while it is searched for.
#[test]
fn the_search_finds_a_host_by_its_container() {
    let mut c = cfg("connections: [{label: a, host: a}, {label: b, host: b}]\n");
    let mut list = HostList::default();
    let shown = |list: &mut HostList, c: &mut Value| {
        let rebuilt = list.rebuild(c);
        if let Some(views) = rebuilt.views {
            list.install(views);
        }
        let found = list
            .views
            .iter()
            .filter(|v| v.row.kind == RowKind::Connection);
        found.map(|v| v.row.index).collect::<Vec<_>>()
    };
    assert!(!list.set_workload_names(HashMap::from([(1, "Redis\nnginx".to_owned())])));
    assert_eq!(shown(&mut list, &mut c), [0, 1]);
    assert!(list.set_filter("redis"));
    assert_eq!(shown(&mut list, &mut c), [1]);
    assert!(!list.set_workload_names(HashMap::from([(1, "Redis\nnginx".to_owned())])));
    assert!(list.set_workload_names(HashMap::from([(0, "redis".to_owned())])));
    assert_eq!(shown(&mut list, &mut c), [0]);
}

#[test]
fn a_folder_cannot_take_the_name_of_the_top_choice() {
    let mut list = HostList::default();
    let mut c = cfg("groups: [lab]\n");
    let before = c.clone();
    let added = list.add_group(&mut c, "", "(top level)");
    assert!(added.warning.expect("refused").contains("(top level)"));
    assert!(
        list.add_group(&mut c, "lab", " (top level) /x")
            .warning
            .is_some()
    );
    assert!(
        list.rename_folder(&mut c, "lab", "(top level)")
            .warning
            .is_some()
    );
    assert_eq!(c, before);
}

#[test]
fn an_existing_folder_of_that_name_is_not_taken_for_the_top() {
    let mut list = HostList::default();
    let mut c = cfg(
        "connections: [{label: a, host: h, group: lab}]\nfavorites: []\ngroups: ['(top level)', lab/sub]\n",
    );
    let before = c.clone();
    let outs = [
        list.move_to_group(&mut c, "connection", 0, "(top level)"),
        list.move_folder(&mut c, "lab/sub", "(top level)"),
        list.delete_folder_into(&mut c, "lab", "(top level)"),
        list.bulk_apply(&mut c, &[0], &map("group: (top level)")),
    ];
    for out in outs {
        assert!(out.warning.expect("refused").contains("Rename"));
    }
    let typed = list.move_folder(&mut c, "lab/sub", "lab/(top level)/x");
    assert!(typed.warning.is_some(), "a typed path created the folder");
    assert_eq!(c, before);
    // Renaming it away is the way out, and then the top can be picked again.
    assert!(
        list.rename_folder(&mut c, "(top level)", "old")
            .warning
            .is_none()
    );
    assert!(
        list.bulk_apply(&mut c, &[0], &map("group: (top level)"))
            .warning
            .is_none()
    );
    assert_eq!(text(&seq(&c, "connections")[0], "group"), "");
}

#[test]
fn the_editor_keeps_an_old_top_level_folder_and_creates_none() {
    use super::editor::{Kind, build};
    let old = map("label: a\nhost: h\ncommand: c\ngroup: '(top level)'\n");
    let form = serde_json::json!({
        "label": "a", "host": "h", "command": "c", "port": "5901", "group": "(top level)",
    });
    for kind in [Kind::Ssh, Kind::Rdp, Kind::Vnc, Kind::Favorite] {
        let kept = build(kind, Some(&old), &form).expect("entry");
        assert_eq!(text(&kept, "group"), "(top level)", "{kind:?} moved");
        let new = build(kind, None, &form).expect("entry");
        assert_eq!(text(&new, "group"), "", "{kind:?} created");
    }
}
