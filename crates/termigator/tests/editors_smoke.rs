//! The connection editors, offscreen. `qml/editors/EditorsSmoke.qml` opens every editor
//! through `shell.openEditor` and quits by itself (0 = every check held).

mod common;

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

#[test]
fn connection_editors_work_offscreen() {
    // probe_timeout 1: the probe that answers after its dialog is closed is quick.
    let config = "window:\n  width: 800\n  plain_passwords_ok: true\nlaunch:\n  probe_timeout: 1\ncredentials:\n- {name: ops, user: root, password: x}\n\
                  connections:\n- {label: bastion, host: b, user: u}\n";
    // The jump host key the SSH editor shows: one with a passphrase (EditorsSmoke.qml finds it
    // next to its own directory, termigator-u5-editors).
    let keys =
        std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("termigator-u5-editors-keys");
    std::fs::create_dir_all(&keys).expect("keys dir");
    std::fs::write(
        keys.join("jump_key"),
        "-----BEGIN ENCRYPTED PRIVATE KEY-----\nMIIE\n-----END ENCRYPTED PRIVATE KEY-----\n",
    )
    .expect("jump key");
    // Owner only, like a real key (else the field warns that OpenSSH would refuse it).
    termigator_core::platform::set_private_file(&keys.join("jump_key")).expect("chmod");
    let home = keys.to_str().expect("UTF-8 test home");
    let mut run = common::launch_env(
        "u5-editors",
        config,
        &["--smoke-check=editors/EditorsSmoke.qml"],
        &[("HOME", home), ("USERPROFILE", home), ("SSH_AUTH_SOCK", "")],
    );
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(
        log.contains("termigator editors smoke: ok"),
        "stderr:\n{log}"
    );
}

/// 1908 hosts (`termigator-core/tests/fixtures/yaml/session_large.yaml`): no editor holds a combo
/// box of every entry, and the RDP / VNC gateway list creates only the rows it shows.
#[test]
fn editors_open_with_a_large_host_list() {
    let session = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../termigator-core/tests/fixtures/yaml/session_large.yaml"
    ))
    .expect("fixture");
    let mut run = common::launch_files(
        "editors-large",
        &[("config.yaml", "window: {}\n"), ("session.yaml", &session)],
        &["--smoke-check=editors/EditorsLargeCheck.qml"],
        &[],
    );
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(
        status.success() && log.contains("termigator smoke: large editors ok"),
        "exit {status}, stderr:\n{log}"
    );
}
