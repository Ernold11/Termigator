use super::*;

use crate::config::doc;
use crate::config::save::merge_defaults;

fn cfg(yaml: &str) -> Value {
    merge_defaults(&doc::load(yaml).expect("test yaml"))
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
fn a_typed_target_finds_the_saved_ssh_entry() {
    let c = cfg(
        "credentials: [{name: ops, user: admin}]\nconnections:\n- {label: desk, protocol: rdp, host: 10.0.0.5, user: root, port: 22}\n- {label: web, host: 10.0.0.5, user: root}\n- {label: again, host: 10.0.0.5, user: root}\n- {label: db, host: DB.example, user: root, port: 2222}\n- {label: shared, host: s.example, user: old, credential: ops}\n",
    );
    let found = |text: &str| match quick_match(&c, text) {
        QuickMatch::Entry(e) => Some(entry_label(&e)),
        _ => None,
    };
    for (text, label) in [
        ("root@10.0.0.5", "web"),
        ("root@10.0.0.5:22", "web"),
        ("root@db.EXAMPLE:2222", "db"),
        ("admin@s.example", "shared"),
    ] {
        assert_eq!(found(text).as_deref(), Some(label), "{text}");
    }
    for text in [
        "root@db.example",
        "Root@10.0.0.5",
        "old@s.example",
        "10.0.0.5",
    ] {
        assert_eq!(found(text), None, "{text}");
    }
}

/// Entries sharing a name: a row each, which opens its own entry; the bare name opens none.
#[test]
fn entries_sharing_a_name_are_told_apart() {
    let c = cfg(
        "group_environments: {Prod: production, Test: staging}\nquick_history: [web, web — Test, db]\nconnections:\n- {label: web, host: p, user: u, group: Prod}\n- {label: Web, host: t, user: u, group: Test}\n- {label: web, protocol: rdp, host: t, group: Test}\n- {label: web, host: n}\n- {label: db, host: d}\n- {label: db, host: d}\n",
    );
    let names = [
        "web — Prod",
        "Web — Test, ssh u@t:22",
        "web — Test, rdp t:3389",
        "web — ssh n:22",
    ];
    let rows = quick_completions(&c);
    assert_eq!(rows[0], "db"); // two identical entries: one name, the first opens
    assert_eq!(rows[1..], names);
    let conns = seq(&c, "connections");
    for (name, entry) in names.iter().zip(conns) {
        let QuickMatch::Entry(found) = quick_match(&c, &name.to_uppercase()) else {
            panic!("{name}")
        };
        assert_eq!(found.get("host"), entry.get("host"), "{name}");
        assert_eq!(found.get("protocol"), entry.get("protocol"), "{name}");
        assert_eq!(quick_name(&c, &found), *name);
    }
    assert!(matches!(quick_match(&c, "db"), QuickMatch::Entry(_)));
    assert_eq!(
        quick_match(&c, "WEB"),
        QuickMatch::Several(names.map(str::to_owned).to_vec())
    );
    assert_eq!(
        quick_match(&c, "web — test"),
        QuickMatch::Several(names[1..3].iter().map(|n| (*n).to_owned()).collect())
    );
    assert_eq!(
        quick_label(&c, "web — Prod").1,
        environments::color(&c, "production")
    );
    assert_eq!(quick_label(&c, "web").1, "");
}

/// A label may read like another entry's longer name; that name then belongs to the label.
#[test]
fn a_longer_name_never_opens_another_entry() {
    let c = cfg(
        "connections:\n- {label: web, host: one, group: P}\n- {label: web, host: two}\n- {label: web — P, host: three}\n",
    );
    for e in entries(&c) {
        let name = quick_name(&c, e);
        let QuickMatch::Entry(found) = quick_match(&c, &name) else {
            panic!("{name}")
        };
        assert_eq!(found.get("host"), e.get("host"), "{name}");
    }
}

/// The index gives the names that looking through all entries for each one gives.
#[test]
fn the_name_index_agrees_with_a_full_search() {
    let mut yaml = "quick_history: [w0, w1 — g1, nobody]\nconnections:\n".to_owned();
    for i in 0..240 {
        // Shared labels, folders and targets, and labels that look like another entry's longer name.
        let (label, group, host) = match i % 12 {
            0 => ("w1 — g1".to_owned(), String::new(), i % 5),
            1 => (format!("W{}", i % 7), String::new(), i % 3),
            2 => (format!("solo{i}"), "g1".to_owned(), 0),
            _ => (format!("w{}", i % 40), format!("g{}", i % 3), i % 4),
        };
        yaml += &format!("- {{label: {label}, group: '{group}', host: h{host}}}\n");
    }
    let c = cfg(&yaml);
    let names = Names::new(&c);
    let full = |e: &Value| casefold(&name(e, 2));
    for e in entries(&c) {
        let slow = (0..2).map(|k| name(e, k)).find(|n| {
            let hits = hits(&c, &casefold(n));
            same(&hits) && full(hits[0]) == full(e)
        });
        assert_eq!(names.own(e), slow.unwrap_or_else(|| name(e, 2)));
    }
    let kinds = |k| entries(&c).filter(|e| names.own(e) == name(e, k)).count();
    assert!((0..3).all(|k| kinds(k) > 0), "every kind of name is used");
    let rows = quick_completions(&c);
    assert!(!rows.contains(&"w0".to_owned()) && rows[0] == "nobody");
}
