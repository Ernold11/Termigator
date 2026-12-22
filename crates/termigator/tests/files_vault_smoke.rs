//! Files with a sealed saved password and a locked vault (`qml/files/FilesVaultCheck.qml`): the
//! listing cannot start, the panel offers a vault banner with Unlock…, and Unlock asks for the
//! master password.

mod common;

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

const CONFIG: &str = "\
window: {width: 1100}
vault: {salt: c2FsdA==, check: 'enc:v1:Y2hr', n: 1024, r: 8, p: 1}
connections:
- {label: box, host: h, user: u, password: 'enc:v2:AAAA'}
";

#[test]
fn a_locked_vault_offers_unlock_in_files() {
    let log = common::run_check("e4e-files-vault", CONFIG, "files/FilesVaultCheck.qml");
    assert!(
        log.contains("files vault check: done"),
        "check did not finish:\n{log}"
    );
}
