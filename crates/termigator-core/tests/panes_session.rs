//! `restore` (the `last_session` snapshot → panes) and the snapshot values, for the malformed
//! and defensive cases the golden fixtures (panes_restore.json) do not cover.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use termigator_core::config::doc::Value;
use termigator_core::panes::{Panes, RestoreSource, Restored, TabRecord};

const SHELL: &str = "exec bash --norc -i";

fn s(text: &str) -> Value {
    Value::Str(text.to_owned())
}

fn map(pairs: Vec<(&str, Value)>) -> Value {
    Value::Map(
        pairs
            .into_iter()
            .map(|(k, v)| (Value::Str(k.to_owned()), v))
            .collect(),
    )
}

fn restore(snap: &Value, connections: &[Value]) -> Restored {
    let cfg = map(vec![("connections", Value::Seq(connections.to_vec()))]);
    termigator_core::panes::restore(snap, &cfg)
}

fn record(title: &str) -> Value {
    map(vec![("title", s(title)), ("inner", s(SHELL))])
}

/// A leaf with one tab (or none) and its `current` index.
fn leaf(title: Option<&str>, main: bool) -> Value {
    let tabs = title.map_or_else(Vec::new, |t| vec![record(t)]);
    map(vec![
        ("tabs", Value::Seq(tabs)),
        ("current", Value::Int(0)),
        ("main", Value::Bool(main)),
    ])
}

#[test]
fn restoring_an_empty_snapshot_gives_one_empty_main_pane() {
    let snap = map(vec![
        ("tabs", Value::Seq(Vec::new())),
        ("current", Value::Int(0)),
        ("main", Value::Bool(true)),
    ]);
    let restored = restore(&snap, &[]);
    assert_eq!(restored.panes.list_panes(), vec![0]);
    assert_eq!(restored.panes.main_pane(), 0);
    assert_eq!(restored.panes.current(0), Ok(None));
    assert!(restored.panes.tabs(0).unwrap().is_empty());
    assert!(restored.tabs.is_empty());
}

#[test]
fn a_snapshot_without_a_main_flag_gets_an_empty_main_pane_in_front() {
    let snap = map(vec![
        ("tabs", Value::Seq(vec![record("a")])),
        ("current", Value::Int(0)),
    ]);
    let restored = restore(&snap, &[]);
    assert_eq!(restored.panes.list_panes(), vec![0, 1]);
    assert!(restored.panes.tabs(0).unwrap().is_empty());
    assert_eq!(restored.tabs.len(), 1);
    assert_eq!(restored.tabs[0].pane, 1);
}

#[test]
fn split_sizes_are_truncated_when_the_snapshot_holds_floats() {
    let snap = map(vec![
        ("split", s("h")),
        (
            "sizes",
            Value::Seq(vec![Value::Float(10.9), Value::Float(20.2)]),
        ),
        (
            "children",
            Value::Seq(vec![leaf(Some("a"), true), leaf(Some("b"), false)]),
        ),
    ]);
    let restored = restore(&snap, &[]);
    assert_eq!(
        restored.panes.to_json()["root"]["sizes"],
        serde_json::json!([10, 20])
    );
}

#[test]
fn a_size_list_with_a_non_numeric_entry_is_ignored_as_a_whole() {
    let snap = map(vec![
        ("split", s("h")),
        ("sizes", Value::Seq(vec![Value::Int(10), s("20")])),
        (
            "children",
            Value::Seq(vec![leaf(Some("a"), true), leaf(Some("b"), false)]),
        ),
    ]);
    let restored = restore(&snap, &[]);
    assert_eq!(
        restored.panes.to_json()["root"]["sizes"],
        serde_json::json!([0, 0])
    );
}

#[test]
fn a_current_that_is_not_an_integer_leaves_the_last_tab_current() {
    let snap = map(vec![
        ("tabs", Value::Seq(vec![record("a"), record("b")])),
        ("current", s("0")),
        ("main", Value::Bool(true)),
    ]);
    let restored = restore(&snap, &[]);
    assert_eq!(restored.panes.current(0), Ok(Some(1)));
}

#[test]
fn tabs_and_detached_that_are_not_lists_are_ignored() {
    let snap = map(vec![
        ("tabs", s("not a list")),
        ("current", Value::Int(0)),
        ("main", Value::Bool(true)),
        ("detached", s("not a list")),
    ]);
    let restored = restore(&snap, &[]);
    assert!(restored.tabs.is_empty());
    assert!(restored.panes.windows().is_empty());
    assert_eq!(restored.panes.list_panes(), vec![0]);
}

#[test]
fn a_matching_saved_entry_is_found_past_items_that_are_not_mappings() {
    let conn = map(vec![
        ("host", s("db.lan")),
        ("user", s("root")),
        ("port", Value::Int(22)),
    ]);
    let snap = map(vec![
        (
            "tabs",
            Value::Seq(vec![map(vec![("title", s("db")), ("conn", conn.clone())])]),
        ),
        ("current", Value::Int(0)),
        ("main", Value::Bool(true)),
    ]);
    let connections = vec![s("not an entry"), conn.clone()];
    let restored = restore(&snap, &connections);
    assert_eq!(restored.tabs.len(), 1);
    match &restored.tabs[0].source {
        RestoreSource::Connection { entry, matched } => {
            assert_eq!(*matched, Some(1));
            assert!(entry.loose_eq(&conn), "{entry:?}");
        }
        other => panic!("expected a connection, got {other:?}"),
    }
}

#[test]
fn a_detached_record_with_nothing_to_open_is_skipped() {
    let snap = map(vec![
        ("tabs", Value::Seq(vec![record("a")])),
        ("current", Value::Int(0)),
        ("main", Value::Bool(true)),
        (
            "detached",
            Value::Seq(vec![map(vec![("title", s("empty"))]), record("window")]),
        ),
    ]);
    let restored = restore(&snap, &[]);
    let titles: Vec<&str> = restored.tabs.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["a", "window"]);
    assert!(!restored.tabs[0].detached);
    assert!(restored.tabs[1].detached);
    assert_eq!(restored.panes.tabs(0).unwrap(), &[restored.tabs[0].tab][..]);
    let windows = restored.panes.windows();
    assert_eq!(windows.len(), 1);
    assert_eq!(
        restored.panes.window_tabs(windows[0]).unwrap(),
        &[restored.tabs[1].tab][..]
    );
}

#[test]
fn snapshot_writes_an_empty_title_as_session_and_a_non_mapping_conn_as_inner() {
    let mut panes = Panes::new();
    let tab = panes.new_tab_id();
    panes.add_tab(0, tab, None).expect("main pane");
    let snap = panes.snapshot(&|_| {
        Some(TabRecord {
            title: String::new(),
            conn: Some(s("not a mapping")),
            inner: SHELL.to_owned(),
            workload: None,
        })
    });
    let Some(Value::Seq(tabs)) = snap.get("tabs") else {
        panic!("no tabs in {snap:?}");
    };
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0].get("title"), Some(&s("Session")));
    assert_eq!(tabs[0].get("inner"), Some(&s(SHELL)));
    assert_eq!(tabs[0].get("conn"), None);
}

#[test]
fn restores_only_the_same_protocol_target_and_route() {
    let load = |yaml: &str| termigator_core::config::doc::load(yaml).expect("yaml");
    let conn =
        load("{label: box, host: H, user: u, proxy_jump: jump, ssh_gateway: gw, gateway: g}");
    let workload = load("{name: web, runtime: docker, id: web}");
    let snap = map(vec![
        (
            "tabs",
            Value::Seq(vec![
                map(vec![("conn", conn.clone())]),
                map(vec![("conn", conn.clone()), ("workload", workload.clone())]),
            ]),
        ),
        ("main", Value::Bool(true)),
    ]);
    let mut connections = vec![
        load(
            "{label: box, host: H, user: u, protocol: telnet, port: 22, proxy_jump: jump, ssh_gateway: gw, gateway: g}",
        ),
        load("{label: box, host: H, user: u, proxy_jump: other, ssh_gateway: gw, gateway: g}"),
        load("{label: box, host: H, user: u, proxy_jump: jump, ssh_gateway: other, gateway: g}"),
        load("{label: box, host: H, user: u, proxy_jump: jump, ssh_gateway: gw, gateway: other}"),
        load("{label: other, host: H, user: u, proxy_jump: jump, ssh_gateway: gw, gateway: g}"),
    ];
    let check = |restored: termigator_core::panes::Restored, expected| {
        assert_eq!(restored.tabs.len(), 2);
        for tab in &restored.tabs {
            assert_eq!(tab.source, expected);
        }
        assert_eq!(restored.tabs[1].workload.as_ref(), Some(&workload));
    };
    check(
        restore(&snap, &connections),
        RestoreSource::Connection {
            entry: conn,
            matched: None,
        },
    );
    let exact = load(
        "{label: box, host: h, credential: login, port: 22, proxy_jump: jump, ssh_gateway: gw, gateway: g}",
    );
    connections.push(exact.clone());
    check(
        termigator_core::panes::restore(
            &snap,
            &map(vec![
                ("connections", Value::Seq(connections)),
                ("credentials", load("[{name: login, user: u}]")),
            ]),
        ),
        RestoreSource::Connection {
            entry: exact,
            matched: Some(5),
        },
    );
}

/// A container's tab comes back in its container, by name, on the saved host; one that cannot be
/// opened is left out, never the host's own shell under the container's title.
#[test]
fn a_container_tab_is_restored_with_its_container() {
    let load = |yaml: &str| termigator_core::config::doc::load(yaml).expect("yaml");
    let connections = [load("{label: box, host: h, user: u}")];
    let snap = load(
        "{main: true, current: 0, tabs: [
          {title: web, conn: {label: box, host: h, user: u, remote_command: old},
           workload: {name: web, runtime: docker, id: 0123456789ab}},
          {title: bad, conn: {label: box, host: h, user: u},
           workload: {name: 'x y', runtime: docker, id: '$(x)'}},
          {title: alone, inner: zsh, workload: {name: web, runtime: docker, id: web}},
          {title: host, conn: {label: box, host: h, user: u}}]}",
    );
    let restored = restore(&snap, &connections);
    let titles: Vec<_> = restored.tabs.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["web", "host"]);
    let workload = restored.tabs[0].workload.as_ref().expect("container");
    assert_eq!(workload.get("id"), Some(&s("web")));
    assert_eq!(restored.tabs[1].workload, None);

    let mut panes = Panes::new();
    let tab = panes.new_tab_id();
    panes.add_tab(0, tab, None).expect("main pane");
    let again = panes.snapshot(&|_| {
        Some(TabRecord {
            title: "web".to_owned(),
            conn: Some(connections[0].clone()),
            inner: String::new(),
            workload: Some(workload.clone()),
        })
    });
    assert_eq!(
        restore(&again, &connections).tabs[0].workload.as_ref(),
        Some(workload)
    );
}
