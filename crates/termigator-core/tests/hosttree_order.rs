//! Manual folder order (`group_order:`) and the sort modes (`window.host_sort`).

use termigator_core::config::doc::{Value, load as yaml_load};
use termigator_core::hosttree::{
    DropAction, EntryKind, EntryRef, SortMode, TreeState, Zone, all_group_names, apply_drop,
    apply_group_rename, build, delete_group, folder_moved, folder_placed, group_order,
    move_folder_by, resolve_drop_sorted, set_group_order, set_sort_mode, sort_mode,
};

fn cfg(text: &str) -> Value {
    yaml_load(text).expect("yaml")
}

fn sample() -> Value {
    cfg(r#"
connections:
  - {label: zeta, host: z.lan, group: beta}
  - {label: Alpha, host: a.lan, group: beta}
  - {label: mid, host: m.lan, group: alpha/inner}
  - {label: top, host: t.lan}
groups: [gamma]
"#)
}

fn open(c: &Value) -> TreeState {
    TreeState {
        expanded_groups: all_group_names(c).into_iter().collect(),
        recent_expanded: false,
    }
}

/// `depth:label` of every visible row.
fn rows(c: &Value) -> Vec<String> {
    build(c, &open(c), "", &())
        .rows
        .iter()
        .map(|r| format!("{}:{}", r.depth, r.label))
        .collect()
}

fn folder_row(c: &Value, path: &str) -> usize {
    build(c, &open(c), "", &())
        .rows
        .iter()
        .position(|r| r.path == path)
        .expect("folder row")
}

#[test]
fn old_config_keeps_alphabetical_folders_and_config_order_entries() {
    let c = sample();
    assert_eq!(sort_mode(&c), SortMode::Manual);
    assert_eq!(
        rows(&c),
        [
            "0:alpha", "1:inner", "2:mid", "0:beta", "1:zeta", "1:Alpha", "0:gamma", "0:top"
        ]
    );
}

#[test]
fn group_order_puts_listed_folders_first_rest_alphabetical() {
    let mut c = sample();
    set_group_order(&mut c, &["gamma", "beta"].map(String::from));
    assert_eq!(group_order(&c), ["gamma", "beta"]);
    assert_eq!(
        rows(&c),
        [
            "0:gamma", "0:beta", "1:zeta", "1:Alpha", "0:alpha", "1:inner", "2:mid", "0:top"
        ]
    );
}

#[test]
fn az_and_za_sort_folders_and_entries() {
    let mut c = sample();
    set_group_order(&mut c, &["gamma", "beta"].map(String::from));
    set_sort_mode(&mut c, SortMode::Az);
    assert_eq!(sort_mode(&c), SortMode::Az);
    assert_eq!(
        rows(&c),
        [
            "0:alpha", "1:inner", "2:mid", "0:beta", "1:Alpha", "1:zeta", "0:gamma", "0:top"
        ]
    );
    set_sort_mode(&mut c, SortMode::Za);
    assert_eq!(
        rows(&c),
        [
            "0:gamma", "0:beta", "1:zeta", "1:Alpha", "0:alpha", "1:inner", "2:mid", "0:top"
        ]
    );
    // The manual order is still there when switching back.
    set_sort_mode(&mut c, SortMode::Manual);
    assert_eq!(group_order(&c), ["gamma", "beta"]);
}

#[test]
fn unknown_sort_mode_is_manual() {
    let c = cfg("window: {host_sort: sideways}\nconnections: []\n");
    assert_eq!(sort_mode(&c), SortMode::Manual);
}

#[test]
fn rename_and_delete_follow_group_order() {
    let mut c = sample();
    set_group_order(&mut c, &["gamma", "alpha/inner", "alpha"].map(String::from));
    let mut st = TreeState::default();
    apply_group_rename(&mut c, &mut st, "alpha", "omega").expect("rename");
    assert_eq!(group_order(&c), ["gamma", "omega/inner", "omega"]);
    delete_group(&mut c, &mut st, "omega");
    assert_eq!(group_order(&c), ["gamma"]);
    delete_group(&mut c, &mut st, "gamma");
    assert!(
        c.get("group_order").is_none(),
        "an empty order leaves no key"
    );
}

#[test]
fn drop_folder_above_folder_reorders() {
    let mut c = sample();
    let t = build(&c, &open(&c), "", &());
    let cur = folder_row(&c, "gamma");
    let tgt = folder_row(&c, "alpha");
    let action = resolve_drop_sorted(
        &t.rows,
        cur,
        &[],
        Some((tgt, Zone::Above)),
        SortMode::Manual,
    );
    assert_eq!(
        action,
        DropAction::FolderPlaced {
            path: "gamma".into(),
            anchor: "alpha".into(),
            after: false
        }
    );
    apply_drop(&mut c, &mut TreeState::default(), &action).expect("drop");
    assert_eq!(group_order(&c), ["gamma", "alpha", "beta"]);
    assert_eq!(rows(&c)[0], "0:gamma");
}

#[test]
fn drop_folder_below_folder_in_other_parent_moves_and_places() {
    let mut c = sample();
    let mut st = TreeState::default();
    folder_placed(&mut c, &mut st, "gamma", "alpha/inner", true).expect("place");
    assert_eq!(group_order(&c), ["alpha/inner", "alpha/gamma"]);
    assert_eq!(
        rows(&c),
        [
            "0:alpha", "1:inner", "2:mid", "1:gamma", "0:beta", "1:zeta", "1:Alpha", "0:top"
        ]
    );
    // A folder into its own subtree is refused, nothing changes.
    let before = c.clone();
    assert!(folder_placed(&mut c, &mut st, "alpha", "alpha/inner", false).is_err());
    assert_eq!(c, before);
}

#[test]
fn placing_onto_a_same_named_folder_keeps_every_entry() {
    let mut c = cfg(r#"
connections:
  - {label: a, host: a, group: x/web}
  - {label: b, host: b, group: web}
"#);
    folder_placed(&mut c, &mut TreeState::default(), "web", "x/web", true).expect("place");
    let all = rows(&c);
    assert!(
        all.contains(&"2:a".to_owned()) && all.contains(&"2:b".to_owned()),
        "{all:?}"
    );
}

#[test]
fn move_folder_by_swaps_siblings_and_stops_at_edges() {
    let mut c = sample();
    assert!(move_folder_by(&mut c, "beta", -1));
    assert_eq!(group_order(&c), ["beta", "alpha", "gamma"]);
    assert!(!move_folder_by(&mut c, "beta", -1), "already first");
    assert!(!move_folder_by(&mut c, "alpha/inner", 1), "only child");
}

#[test]
fn sorted_mode_between_drop_only_changes_folder() {
    let c = sample();
    let t = build(&c, &open(&c), "", &());
    let pos = |l: &str| t.rows.iter().position(|r| r.label == l).expect("row");
    let top = pos("top");
    let zeta = pos("zeta");
    let manual = resolve_drop_sorted(
        &t.rows,
        top,
        &[],
        Some((zeta, Zone::Above)),
        SortMode::Manual,
    );
    assert!(matches!(manual, DropAction::EntriesPlaced { .. }));
    let sorted = resolve_drop_sorted(&t.rows, top, &[], Some((zeta, Zone::Above)), SortMode::Az);
    assert_eq!(
        sorted,
        DropAction::EntryMoves {
            moving: vec![EntryRef {
                kind: EntryKind::Connection,
                index: 3
            }],
            group: "beta".into()
        }
    );
    // Folders between folders in a sorted mode: the old reparenting move.
    let cur = t
        .rows
        .iter()
        .position(|r| r.path == "gamma")
        .expect("gamma");
    let tgt = t
        .rows
        .iter()
        .position(|r| r.path == "alpha/inner")
        .expect("inner");
    assert_eq!(
        resolve_drop_sorted(&t.rows, cur, &[], Some((tgt, Zone::Below)), SortMode::Za),
        DropAction::FolderMoved {
            path: "gamma".into(),
            parent: "alpha".into()
        }
    );
}

#[test]
fn placing_onto_a_same_named_folder_keeps_its_place() {
    let mut c = cfg(r#"
connections:
  - {label: a, host: a, group: x/web}
  - {label: b, host: b, group: web}
  - {label: d, host: d, group: x/db}
group_order: [x/web, x/db]
"#);
    folder_placed(&mut c, &mut TreeState::default(), "web", "x/web", true).expect("place");
    assert_eq!(group_order(&c), ["x/web", "x/db"]);
}

#[test]
fn za_keeps_config_order_for_equal_names() {
    let mut c = cfg(r#"
connections:
  - {label: same, host: first}
  - {label: same, host: second}
  - {label: other, host: o}
"#);
    set_sort_mode(&mut c, SortMode::Za);
    let hosts: Vec<usize> = build(&c, &open(&c), "", &())
        .rows
        .iter()
        .map(|r| r.index)
        .collect();
    assert_eq!(hosts, [0, 1, 2]);
}

#[test]
fn choosing_the_current_mode_writes_nothing() {
    let mut c = cfg("connections: []\n");
    assert!(!set_sort_mode(&mut c, SortMode::Manual));
    assert!(c.get("window").is_none());
    assert!(set_sort_mode(&mut c, SortMode::Az));
}

#[test]
fn a_folder_moved_to_another_parent_takes_its_alphabetical_place() {
    let mut c = sample();
    set_group_order(&mut c, &["gamma", "beta", "alpha/inner"].map(String::from));
    folder_moved(&mut c, &mut TreeState::default(), "gamma", "alpha").expect("move");
    assert_eq!(group_order(&c), ["beta", "alpha/inner"]);
    // A rename in place keeps the position.
    apply_group_rename(&mut c, &mut TreeState::default(), "beta", "bravo").expect("rename");
    assert_eq!(group_order(&c), ["bravo", "alpha/inner"]);
}
