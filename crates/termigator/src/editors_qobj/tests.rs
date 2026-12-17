//! The connection editors' QML→Rust contract (pilot for the `qml_contract` helpers).
//!
//! Every dialog's `collect()` builds a JSON object, `EditorHost.qml` stringifies it into
//! `EditorBackend.build`, and `editor::build` reads it back by key through `fs` / `fb` / `fi`
//! and `form.get`. The other direction is `editor::prepare`, whose `form` the dialog fills from.
//! A renamed key on either side compiles and silently yields `undefined` / an empty string, so
//! the tests below compare the three key sets: what `prepare` sends (`P`), what `collect()`
//! sends (`Q`) and what `build` reads (`R`).

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::json;
use termigator_core::config::doc::Value;
use termigator_core::hosts::editor::{self, Kind};

use crate::qml_contract::{
    fields_read, function_body, literal_keys, object_keys, qml, quoted_after,
};

/// One dialog, the `Kind` it builds, and the keys that legitimately differ between its
/// `collect()` and the prepared form. Each entry carries its reason; a stale entry fails too,
/// so the lists cannot drift from the dialogs.
struct Dialog {
    kind: Kind,
    /// The kind's name (`prepare("ssh", …)`), used in the failure messages.
    name: &'static str,
    /// The dialog under `qml/`.
    file: &'static str,
    /// `prepare`'s form keys that `collect()` never sends.
    rust_only: &'static [(&'static str, &'static str)],
    /// `collect()`'s keys missing from the prepared form of a **new** entry.
    qml_only: &'static [(&'static str, &'static str)],
}

/// `QuickSshDialog.qml` is not here on purpose: its `collect()` does not reach
/// `EditorBackend.build` (`EditorHost.qml` builds only the saved kinds, and Quick SSH reads
/// `target` / `terminal` off the dialog instead).
const DIALOGS: &[Dialog] = &[
    Dialog {
        kind: Kind::Ssh,
        name: "ssh",
        file: "editors/SshDialog.qml",
        rust_only: &[
            (
                "passwordSealed",
                "tells the dialog that the stored password is encrypted (the field shows \
                 dots / the remove checkbox); it is state, never part of the form",
            ),
            (
                "vaultOn",
                "whether a master password is configured, so the dialog can warn that a typed \
                 password will be stored in clear text; not a field",
            ),
        ],
        qml_only: &[
            (
                "forgetPassword",
                "the dialog's \"Remove the saved password\" checkbox; `build` reads it to drop \
                 the sealed password, but it is not part of what the entry shows",
            ),
            (
                "environment",
                "`prepare` merges it only for an existing entry (the entry's own environment); \
                 a new entry has no key and the dialog sends its (empty) combo value",
            ),
        ],
    },
    Dialog {
        kind: Kind::Rdp,
        name: "rdp",
        file: "editors/RdpDialog.qml",
        rust_only: &[
            (
                "passwordSealed",
                "the stored password is encrypted: the dialog shows the saved-password state",
            ),
            (
                "vaultOn",
                "a master password is configured: the dialog warns about clear-text storage",
            ),
        ],
        qml_only: &[(
            "forgetPassword",
            "the dialog's \"Remove the saved password\" checkbox, read by `build` but not shown \
             from the prepared form",
        )],
    },
    Dialog {
        kind: Kind::Vnc,
        name: "vnc",
        file: "editors/VncDialog.qml",
        rust_only: &[
            (
                "user",
                "`common()` fills it from the entry, but the VNC viewer does not take a user \
                 and the dialog has no field for it",
            ),
            (
                "settingsViewer",
                "the Settings default viewer, used to preselect a detected viewer; the \
                 dialog sends only the viewer it ends up with",
            ),
        ],
        qml_only: &[],
    },
    Dialog {
        kind: Kind::Telnet,
        name: "telnet",
        file: "editors/TelnetDialog.qml",
        rust_only: &[],
        qml_only: &[],
    },
    Dialog {
        kind: Kind::Serial,
        name: "serial",
        file: "editors/SerialDialog.qml",
        rust_only: &[],
        qml_only: &[],
    },
    Dialog {
        kind: Kind::Favorite,
        name: "favorite",
        file: "editors/FavoriteDialog.qml",
        rust_only: &[],
        qml_only: &[],
    },
];

/// The config the editor is prepared with: no connections, no vault — the dialogs must work
/// with an empty one, and the form keys do not depend on connections the kind does not offer.
fn cfg() -> Value {
    Value::from_json(&json!({}))
}

/// `P`: the keys of `prepare(kind, a new entry)["form"]`.
fn prepared_form(kind: Kind) -> BTreeSet<String> {
    object_keys(&editor::prepare(&cfg(), kind, None, "", &[])["form"])
}

/// `Q`: the keys of the default object of the dialog's `collect()`.
fn collect_keys(file: &str) -> BTreeSet<String> {
    literal_keys(function_body(&qml(file), "function collect()"))
}

/// The declared exceptions as a set, checking that each one is really an exception on `side`
/// (the side that has the key; the other must not have it either).
fn declared(
    what: &str,
    entries: &[(&'static str, &'static str)],
    side: &BTreeSet<String>,
    other: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for (key, _) in entries {
        assert!(
            out.insert((*key).to_owned()),
            "{what}: `{key}` is declared twice"
        );
        assert!(
            side.contains(*key),
            "{what}: `{key}` is declared as an exception but is not there (keys: {side:?})"
        );
        assert!(
            !other.contains(*key),
            "{what}: `{key}` is declared as an exception but both sides have it — drop the entry"
        );
    }
    out
}

#[test]
fn qml_editor_collect_sends_the_prepared_form() {
    for dialog in DIALOGS {
        let prepared = prepared_form(dialog.kind);
        let sent = collect_keys(dialog.file);
        let rust_only = declared(
            &format!("{}: rust_only", dialog.name),
            dialog.rust_only,
            &prepared,
            &sent,
        );
        let qml_only = declared(
            &format!("{}: qml_only", dialog.name),
            dialog.qml_only,
            &sent,
            &prepared,
        );

        // Q == (P − rust_only) ∪ qml_only.
        let mut expected: BTreeSet<String> = prepared.difference(&rust_only).cloned().collect();
        expected.extend(qml_only);

        let missing: Vec<&String> = expected.difference(&sent).collect();
        let extra: Vec<&String> = sent.difference(&expected).collect();
        assert!(
            missing.is_empty() && extra.is_empty(),
            "{} ({}): `collect()` does not send {missing:?} of the prepared form and sends \
             {extra:?} that `prepare` does not — rename one side, or declare the key in \
             rust_only / qml_only (prepared: {prepared:?}, sent: {sent:?})",
            dialog.name,
            dialog.file,
        );
    }
}

#[test]
fn qml_editor_collect_keys_are_read_by_build() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../termigator-core/src/hosts/editor.rs");
    let source =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));

    // `R`: the literals next to a form read in `editor.rs`. Only the reader half counts —
    // `fs` / `fb` / `fi` and everything after them (`build` and its helpers). `prepare` above
    // has key literals of its own, and keeping them in would make a renamed read in `build`
    // invisible. The needles cover `fs(form, "key")`, `form.get("key")` and the fields of the
    // `for (key, field) in […]` tables (`("data_bits", "dataBits")`,
    // `("quality", "vnc_quality")`). R is an over-approximation: the `, "` and `("` needles
    // also pick up array entries and `format!` patterns, and the whole reader half is summed
    // over every kind.
    let at = source
        .find("fn fs(form: &J, key: &str)")
        .unwrap_or_else(|| panic!("{}: no `fn fs(`", path.display()));
    let reads = quoted_after(&source[at..], &["(form, \"", "form.get(\"", ", \"", "(\""]);

    let sent: BTreeSet<String> = DIALOGS
        .iter()
        .flat_map(|dialog| collect_keys(dialog.file))
        .collect();
    let unread: Vec<&String> = sent.difference(&reads).collect();
    assert!(
        unread.is_empty(),
        "`collect()` sends {unread:?}, which no `fs` / `fb` / `fi` / `form.get` in `build` \
         reads — a renamed read on the Rust side"
    );
}

#[test]
fn qml_editor_dialogs_read_only_prepared_fields() {
    for dialog in DIALOGS {
        let source = qml(dialog.file);
        // Each dialog loads the prepared form in `load()` (`Component.onCompleted: load()`),
        // through `const f = ctx.form` — the variable the fields are read from.
        let body = function_body(&source, "function load()");
        let read = fields_read(body, "f");
        assert!(
            !read.is_empty(),
            "{}: `load()` reads no `f.<field>` — the parser or the dialog changed",
            dialog.file
        );
        // The prepared form of a new entry, plus the keys `collect()` adds itself (the
        // environment of an existing entry): `load()` uses `f.environment || ""`.
        let qml_only: BTreeSet<String> = dialog
            .qml_only
            .iter()
            .map(|(k, _)| (*k).to_owned())
            .collect();
        let visible: BTreeSet<String> = prepared_form(dialog.kind)
            .into_iter()
            .chain(qml_only)
            .collect();
        let missing: Vec<&String> = read.difference(&visible).collect();
        assert!(
            missing.is_empty(),
            "{}: `load()` reads f.{missing:?}, which `prepare` does not send (keys: {visible:?})",
            dialog.file
        );
    }
}
