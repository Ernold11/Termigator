//! The Tools page's QML→Rust payloads (audit 2 D-4): the tunnel dialog's `form()` and the
//! snippet placeholder object, each stringified by QML and read back by key in core.
//!
//! A renamed key on either side compiles and silently turns into `undefined` / an empty
//! string at run time, so the tests below compare the key sets.

use std::path::Path;

use crate::qml_contract::{function_body, literal_keys, qml, quoted_after};

/// The keys `TunnelEditDialog.form()` sends (`tunnelError` / `save_tunnel`) against the keys
/// core's `form_tunnel` reads (`tools.rs`).
#[test]
fn qml_tunnel_form_keys_are_read_by_form_tunnel() {
    let sent = literal_keys(function_body(
        &qml("tools/TunnelEditDialog.qml"),
        "function form()",
    ));

    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../termigator-core/src/tools.rs"),
    )
    .expect("termigator-core/src/tools.rs");
    // `form["name"]` / `text("identityFile")`: everything the form reader touches.
    let read = quoted_after(
        function_body(&source, "fn form_tunnel(form: &J)"),
        &["form[\"", "text(\""],
    );

    assert!(!sent.is_empty() && !read.is_empty(), "no keys parsed");
    let missing: Vec<&String> = sent.difference(&read).collect();
    let extra: Vec<&String> = read.difference(&sent).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "TunnelEditDialog.form(): the dialog sends {missing:?}, which `form_tunnel` does not \
         read, and `form_tunnel` reads {extra:?}, which the dialog does not send — rename one \
         side (sent: {sent:?}, read: {read:?})"
    );
}

/// The keys of the snippet `info` object `ToolsHost.sendSnippet()` builds against the fields
/// `snippet_conn` reads (`tools.rs`).
#[test]
fn qml_snippets_info_keys_are_read_by_snippet_conn() {
    let host = qml("tools/ToolsHost.qml");
    let send = function_body(&host, "function sendSnippet(targets, sn, answers)");
    // `for (const k of ["host", "user", "label", "port"]) info[k] = t.conn[k]` — the keys are
    // an array, not object members, so only the array's own quoted strings count.
    let at = send
        .find("for (const k of [")
        .expect("ToolsHost.sendSnippet: `for (const k of [`");
    let rest = &send[at..];
    let end = at + rest.find(']').expect("ToolsHost.sendSnippet: `]`");
    let sent = quoted_after(&send[at..end], &["[\"", ", \""]);

    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../termigator-core/src/tools.rs"),
    )
    .expect("termigator-core/src/tools.rs");
    // `field("host")` (the placeholder lookup) and `conn.get("label")` (the label fallback).
    let read = quoted_after(
        function_body(&source, "fn snippet_conn(conn: &J, title: &str)"),
        &["field(\"", "conn.get(\""],
    );

    assert!(!sent.is_empty() && !read.is_empty(), "no keys parsed");
    let missing: Vec<&String> = sent.difference(&read).collect();
    let extra: Vec<&String> = read.difference(&sent).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "ToolsHost.sendSnippet(): the dialog sends {missing:?}, which `snippet_conn` does not \
         read, and `snippet_conn` reads {extra:?}, which the dialog does not send — rename one \
         side (sent: {sent:?}, read: {read:?})"
    );
}
