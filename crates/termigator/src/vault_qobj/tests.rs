//! The credentials dialog's QML→Rust payload (audit 2 D-4): `CredentialsDialog.credentials()`
//! hands `VaultBackend.apply_credentials` a copy of the dialog's rows, which core's
//! `normalize_credentials` reads back by key. A renamed key on either side is silently lost,
//! so the test compares the key sets.

use std::collections::BTreeSet;
use std::path::Path;

use crate::qml_contract::{fields_read, function_body, qml, quoted_after};

#[test]
fn qml_credentials_rows_are_the_fields_normalize_credentials_reads() {
    let source = qml("vault/CredentialsDialog.qml");
    // The row fields the dialog reads in `load()` / `renames()` and writes in `store()` /
    // `add()`; the row is a copy of what Rust sent (`Object.assign`), so these are also the
    // keys it hands back — minus `_orig`.
    let read_fields = fields_read(&source, "c");
    assert!(!read_fields.is_empty(), "no `c.<field>` parsed");
    // `_orig` is the dialog's own rename tracking (`VaultDialog` shows it nowhere): the
    // exception is real only while `credentials()` strips it from the copy it sends.
    assert!(
        read_fields.contains("_orig"),
        "the `_orig` exception is stale: the dialog no longer tracks it"
    );
    let credentials = function_body(&source, "function credentials()");
    assert!(
        credentials.contains("delete out._orig"),
        "the `_orig` exception is stale: `credentials()` no longer strips it before sending"
    );
    let sent: BTreeSet<String> = read_fields
        .difference(&BTreeSet::from(["_orig".to_owned()]))
        .cloned()
        .collect();

    let core = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../termigator-core/src/credentials.rs"),
    )
    .expect("termigator-core/src/credentials.rs");
    let body = function_body(&core, "pub fn normalize_credentials(raw: &Value)");
    // `normalize_credentials` both reads the rows (`c.get("name")`) and rebuilds them
    // (`("name", …)`) for `store_credentials`; the two sets must stay the dialog's.
    let read = quoted_after(body, &["c.get(\""]);
    let written = quoted_after(body, &["(\""]);

    assert!(!read.is_empty() && !written.is_empty(), "no keys parsed");
    let missing: Vec<&String> = sent.difference(&read).collect();
    let extra: Vec<&String> = read.difference(&sent).collect();
    let unshown: Vec<&String> = written.difference(&sent).collect();
    assert!(
        missing.is_empty() && extra.is_empty() && unshown.is_empty(),
        "credentials: the dialog sends {missing:?}, which `normalize_credentials` does not \
         read; it reads {extra:?}, which the dialog does not send; and it stores {unshown:?}, \
         which the dialog would not show — rename one side (sent: {sent:?}, read: {read:?}, \
         stored: {written:?})"
    );
}
