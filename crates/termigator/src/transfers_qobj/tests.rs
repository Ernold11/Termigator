use std::ffi::OsString;
use termigator_core::config::doc::Value;
use termigator_core::vault::Secret;

use super::queue::{LOCKED_TEXT, gate_argv, reveal_with_key, transfer_env};

#[test]
fn a_password_that_cannot_open_says_why() {
    let conn =
        termigator_core::config::doc::load("{host: h, password: 'enc:v2:AAAA'}").expect("yaml");
    assert_eq!(
        reveal_with_key(&conn, &[], None).err().as_deref(),
        Some(LOCKED_TEXT)
    );
    let wrong = Secret::new(vec![7; 32]);
    let e = reveal_with_key(&conn, &[], Some(&wrong))
        .err()
        .unwrap_or_default();
    assert!(e.starts_with("Cannot decrypt the saved password: "), "{e}");
    let plain = termigator_core::config::doc::load("{host: h, password: pw}").expect("yaml");
    assert!(reveal_with_key(&plain, &[], None).is_ok());
}

/// The gate's environment (T6) is the process env without the secrets
/// (audit C-2): a job's `SSHPASS` never reaches the map, which exists only
/// for `ssh -G` / the probe.
#[test]
fn transfer_env_has_no_secrets() {
    let env = transfer_env(
        [
            (OsString::from("SSHPASS"), OsString::from("hunter2")),
            (
                OsString::from(termigator_core::proto::askpass::TOKEN_ENV),
                OsString::from("tok"),
            ),
            (OsString::from("PATH"), OsString::from("/usr/bin")),
        ]
        .into_iter(),
    );
    assert_eq!(
        env.into_keys().collect::<Vec<_>>(),
        [OsString::from("PATH")]
    );
}

/// The gate identity of a transfer (T6): the ssh command line the Files
/// builder produces for the same `conn`, running `true` on the target.
#[test]
fn gate_argv_names_the_target() {
    let conn = termigator_core::config::doc::load("{host: h.example, user: u}").expect("yaml");
    let launch = Value::Null;
    let argv = gate_argv(&conn, &launch).expect("ssh argv");
    assert!(
        argv.contains(&OsString::from("ssh")),
        "the gate identity is an ssh command line: {argv:?}"
    );
    assert_eq!(
        argv.last(),
        Some(&OsString::from("true")),
        "the remote command is the target: {argv:?}"
    );
    assert!(
        argv.iter()
            .any(|a| a.to_str().is_some_and(|t| t.contains("h.example"))),
        "the connection's host is the target: {argv:?}"
    );
}

/// Cancelling a waiting job withdraws its attempt (T8): the Supervisor
/// hears `AttemptWithdrawn` — the attempt never spawned, so there is no
/// `AttemptCancelled` and no exit.
#[test]
fn a_cancelled_waiting_job_is_withdrawn_not_cancelled() {
    use termigator_core::proc::supervisor::{SshClass, SupEvent, Supervisor};
    let sup = Supervisor::new();
    let rx = sup.take_receiver().expect("receiver");
    let attempt = sup.begin(SshClass::ControlPersist).expect("begins");
    sup.withdrawn(attempt);
    let events: Vec<SupEvent> = rx.try_iter().collect();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, SupEvent::AttemptWithdrawn { .. })),
        "{events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, SupEvent::AttemptCancelled { .. })),
        "cancel ≠ exit, and a withdrawal is not a cancel: {events:?}"
    );
}
