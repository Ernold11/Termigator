//! The bulk edit's QML→Rust payload (audit 2 D-4): `BulkEditDialog.changes()` and the row
//! menu's `{"icon": …}` / `{"group": …}` objects, stringified into
//! `HostsModel.bulkApply` (`bulk_apply` → core's `apply_bulk`). A renamed key on either side
//! is silently ignored at run time; the test compares the key sets.

use std::collections::BTreeSet;
use std::path::Path;

use crate::qml_contract::{fields_read, function_body, literal_keys, qml, quoted_after};

/// The keys of `BulkEditDialog.changes()`. Most are member writes (`out.group`, …), but the
/// tag change uses an alias as the key: `out[tagModeCombo.currentValue]`, where the value
/// comes from the dialog's `tagModes` table — so those keys are taken from that table, not
/// from `changes()`.
fn bulk_edit_keys() -> BTreeSet<String> {
    let source = qml("tools/BulkEditDialog.qml");
    let mut keys = fields_read(function_body(&source, "function changes()"), "out");
    let at = source
        .find("property var tagModes")
        .expect("BulkEditDialog: `tagModes`");
    let end = at
        + source[at..]
            .find("function on(key)")
            .expect("BulkEditDialog: `function on(key)` after `tagModes`");
    keys.extend(quoted_after(&source[at..end], &["\"value\": \""]));
    keys
}

#[test]
fn qml_bulk_changes_keys_are_read_by_apply_bulk() {
    // Everything that hands `apply_bulk` a changes object: the edit dialog and the two row
    // menu items that reuse the same call.
    let mut sent = bulk_edit_keys();
    let menus = qml("sidebar/HostsMenus.qml");
    sent.extend(literal_keys(function_body(
        &menus,
        "function iconMenu(menu, indices)",
    )));
    let panel = qml("sidebar/HostsPanel.qml");
    sent.extend(literal_keys(function_body(
        &panel,
        "function bulkMove(indices)",
    )));

    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../termigator-core/src/bulk.rs"),
    )
    .expect("termigator-core/src/bulk.rs");
    // `changes.get("group")` and the list lookups (`list_of(changes, "tags_add")`).
    let read = quoted_after(
        function_body(&source, "pub fn apply_bulk("),
        &["changes.get(\"", "list_of(changes, \""],
    );

    assert!(!sent.is_empty() && !read.is_empty(), "no keys parsed");
    let missing: Vec<&String> = sent.difference(&read).collect();
    let extra: Vec<&String> = read.difference(&sent).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "bulk changes: QML sends {missing:?}, which `apply_bulk` does not read, and \
         `apply_bulk` reads {extra:?}, which no QML producer sends — rename one side \
         (sent: {sent:?}, read: {read:?})"
    );
}
