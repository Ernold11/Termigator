//! `termigator_core::vault_config` behaviour the in-crate tests leave open: the unlock state,
//! the legacy-token upgrade on save, the edges of the credential and key lists, and the argv
//! commands of the key dialogs. The production KDF is deliberately slow, so the tests build a
//! vault with a small `n` (`create_vault_with_salt`, as `tests/vault.rs` does).
//!
//! The session key is process-wide: the tests that touch it take `KEY_LOCK` and forget it after.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde_json::{Value as J, json};
use termigator_core::config::doc::{self, Value};
use termigator_core::proto::ssh::ssh_password_env;
use termigator_core::vault::{self, Secret};
use termigator_core::vault_config::{
    PasswordEnv, Seal, add_to_agent_command, combined, copy_id_command, credentials_renames,
    default_comment, default_ssh_dir, keygen_command, keys_json, master_change, master_set,
    needs_unlock, password_env, seal_pending, seq, ssh_entries, store_credentials,
};

/// The session key is process-wide: the tests that touch it run one at a time.
static KEY_LOCK: Mutex<()> = Mutex::new(());

fn key_lock() -> MutexGuard<'static, ()> {
    KEY_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

fn cfg(yaml: &str) -> Value {
    doc::load(yaml).expect("yaml")
}

/// A configured vault with scrypt `n = 2^4`: same format as production, fast enough for tests.
fn fast_vault(master: &str) -> (Value, Secret) {
    vault::create_vault_with_salt(master, &[7; 16], &[9; 12], (16, 8, 1)).expect("vault")
}

/// Replaces (or adds) a top-level key, like the private `set_top` of the module.
fn put(c: &mut Value, key: &str, value: Value) {
    let Value::Map(pairs) = c else {
        panic!("not a map");
    };
    pairs.retain(|(k, _)| !matches!(k, Value::Str(s) if s == key));
    pairs.push((Value::Str(key.to_owned()), value));
}

fn map(pairs: Vec<(&str, Value)>) -> Value {
    Value::Map(
        pairs
            .into_iter()
            .map(|(k, v)| (Value::Str(k.to_owned()), v))
            .collect(),
    )
}

/// What ssh gets for `pw`: `SSHPASS` for sshpass, on Windows and macOS the askpass channel.
fn pw_env(pw: &str) -> PasswordEnv {
    if cfg!(any(windows, target_os = "macos")) {
        let conn = cfg(&format!("{{password: '{pw}'}}"));
        PasswordEnv::Env(ssh_password_env(&conn).expect("askpass env"))
    } else {
        PasswordEnv::Env(vec![(
            "SSHPASS".to_owned(),
            Secret::new(pw.as_bytes().to_vec()),
        )])
    }
}

/// A private directory under the system temp dir, removed by the caller.
fn tmp_dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("termigator-vc-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).expect("mkdir");
    p
}

#[test]
fn a_configured_vault_without_the_key_needs_unlocking() {
    let _guard = key_lock();
    vault::remember_key(None);
    assert!(!needs_unlock(&cfg("connections: []\n")));
    let (params, key) = fast_vault("m");
    let mut c = cfg("connections: []\n");
    put(&mut c, "vault", params);
    assert!(
        needs_unlock(&c),
        "sealed passwords await the master password"
    );
    vault::remember_key(Some(key));
    assert!(!needs_unlock(&c), "the key in memory is enough");
    vault::remember_key(None);
}

/// A save with the key in memory upgrades legacy v1 tokens to v2 even when nothing is plain.
#[test]
fn a_save_upgrades_a_legacy_token_when_the_key_is_known() {
    let _guard = key_lock();
    let (params, key) = fast_vault("m");
    let legacy = vault::seal_with_nonce(&key, "pa", &[1; 12]).expect("legacy token");
    assert!(!vault::is_sealed_v2(&Value::Str(legacy.clone())));
    let conn = map(vec![
        ("host", Value::Str("a".to_owned())),
        ("password", Value::Str(legacy)),
    ]);
    let mut c = map(vec![("connections", Value::Seq(vec![conn]))]);
    put(&mut c, "vault", params);
    vault::remember_key(Some(key.clone()));
    assert_eq!(seal_pending(&mut c), Seal::Nothing);
    let now = seq(&c, "connections")[0].clone();
    let token = match now.get("password") {
        Some(Value::Str(s)) => s.clone(),
        other => panic!("password: {other:?}"),
    };
    assert!(vault::is_sealed_v2(&Value::Str(token.clone())), "{token}");
    assert_eq!(vault::unseal_entry(&key, &token, &now).as_deref(), Ok("pa"));
    vault::remember_key(None);
}

#[test]
fn an_empty_new_master_password_is_refused() {
    let mut list = vec![
        cfg("{host: a, password: pa}"),
        cfg("{host: b, password: pb}"),
    ];
    let before = list.clone();
    assert_eq!(
        master_set(&mut list, "").err().as_deref(),
        Some("The master password must not be empty.")
    );
    assert_eq!(list, before, "nothing is sealed without a vault");
    let (_, key) = fast_vault("old");
    assert!(master_change(&mut list, &key, "").is_err());
    assert_eq!(list, before);
}

#[test]
fn credential_renames_take_only_text_names() {
    assert_eq!(
        credentials_renames(json!({"ops": "prod", "n": 1, "gone": null, "b": true})),
        [("ops".to_owned(), "prod".to_owned())]
    );
    assert!(credentials_renames(json!(["ops"])).is_empty());
    assert!(credentials_renames(J::Null).is_empty());
}

/// A config without a `connections` list still takes the credentials; an empty list drops them.
#[test]
fn credentials_are_stored_even_without_a_connection_list() {
    let mut c = cfg("{}");
    let cred = map(vec![("name", Value::Str("ops".to_owned()))]);
    store_credentials(&mut c, &[], vec![cred]);
    assert_eq!(seq(&c, "credentials").len(), 1);
    assert!(c.get("connections").is_none(), "no list is invented");
    store_credentials(&mut c, &[("ops".to_owned(), "prod".to_owned())], Vec::new());
    assert!(c.get("credentials").is_none());
    assert!(c.get("connections").is_none());
}

/// A credential's sealed password is opened as the credential, so it works for every entry using it.
#[test]
fn a_credential_password_is_locked_until_the_master_is_known() {
    let (params, key) = fast_vault("m");
    let mut cred = map(vec![
        ("name", Value::Str("ops".to_owned())),
        ("user", Value::Str("root".to_owned())),
    ]);
    let token = vault::seal_entry(&key, "pa", &cred).expect("seal");
    if let Value::Map(pairs) = &mut cred {
        pairs.push((Value::Str("password".to_owned()), Value::Str(token)));
    }
    let mut c = map(vec![
        ("connections", Value::Seq(Vec::new())),
        ("credentials", Value::Seq(vec![cred])),
    ]);
    put(&mut c, "vault", params);
    let entry = cfg("{host: a, credential: ops}");
    assert_eq!(password_env(&c, &entry, None), PasswordEnv::Locked);
    assert_eq!(password_env(&c, &entry, Some(&key)), pw_env("pa"));
}

/// The credential's password wins; a dangling name leaves the entry's own password alone.
#[test]
fn an_unknown_credential_leaves_the_entry_password_in_place() {
    let c = cfg("connections: []\ncredentials:\n- {name: ops}\n");
    let dangling = cfg("{host: a, credential: gone, password: pw}");
    assert_eq!(password_env(&c, &dangling, None), pw_env("pw"));
    let applied = cfg("{host: b, credential: ops, password: pw}");
    assert_eq!(
        password_env(&c, &applied, None),
        PasswordEnv::None,
        "the named credential replaces the entry's password with nothing"
    );
}

#[test]
fn a_false_or_empty_password_is_no_password() {
    let c = cfg("connections: []\n");
    assert_eq!(
        password_env(&c, &cfg("{host: a, password: ''}"), None),
        PasswordEnv::None
    );
    assert_eq!(
        password_env(&c, &cfg("{host: a, password: 0}"), None),
        PasswordEnv::None
    );
    assert_eq!(
        password_env(&c, &cfg("{host: a, password: 1234}"), None),
        pw_env("1234"),
        "an integer password is used as its text"
    );
}

#[test]
fn keygen_command_names_the_file_and_reports_every_refusal() {
    let dir = tmp_dir("keys");
    let home = dir.to_string_lossy().into_owned();
    let path = dir.join("id_ed25519").to_string_lossy().into_owned();
    let ok = keygen_command("ed25519", &path, "me@box", Some(&home));
    assert_eq!(ok["title"], "ssh-keygen: id_ed25519");
    assert!(
        ok["inner"]
            .as_str()
            .unwrap_or_default()
            .starts_with("ssh-keygen -t ed25519 -f "),
        "{ok}"
    );
    assert_eq!(
        keygen_command("dsa2", &path, "c", Some(&home))["error"],
        "Unknown key type: dsa2"
    );
    std::fs::write(&path, "x").expect("key");
    let taken = keygen_command("ed25519", &path, "c", Some(&home))["error"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(taken.contains("already exists"), "{taken}");
    assert_eq!(
        keygen_command("ed25519", "", "c", Some(&home))["error"],
        "Choose a file name for the key."
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn add_to_agent_command_names_the_key() {
    let cmd = add_to_agent_command("/home/u/.ssh/id_ed25519");
    assert_eq!(cmd["inner"], "ssh-add /home/u/.ssh/id_ed25519");
    assert_eq!(cmd["title"], "ssh-add: id_ed25519");
}

#[test]
fn copy_id_command_reports_an_entry_without_a_host() {
    assert_eq!(
        copy_id_command("/home/u/.ssh/id_ed25519.pub", &cfg("{}"), false)["error"],
        "The entry has no host."
    );
    let bad = copy_id_command("/k.pub", &cfg("{host: 'bad host', user: u}"), false)["error"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(bad.contains("must not contain spaces"), "{bad}");
}

#[test]
fn an_empty_ssh_directory_has_no_keys() {
    let dir = tmp_dir("empty-keys");
    let out = keys_json(&dir);
    assert_eq!(out["keys"], json!([]));
    assert!(out["agent"].is_boolean());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_defaults_name_the_user_and_the_machine() {
    assert!(
        default_ssh_dir().ends_with(Path::new(".ssh")),
        "{:?}",
        default_ssh_dir()
    );
    if let Some(home) = std::env::var_os("HOME") {
        assert_eq!(default_ssh_dir(), PathBuf::from(home).join(".ssh"));
    }
    let comment = default_comment();
    assert!(
        comment.split('@').count() == 2 && !comment.starts_with('@'),
        "{comment}"
    );
}

#[test]
fn combined_lists_connections_then_credentials() {
    let c = cfg("connections:\n- {host: a}\n- {host: b}\ncredentials:\n- {name: ops}\n");
    let (list, n) = combined(&c);
    assert_eq!((list.len(), n), (3, 2));
    assert_eq!(list[2].get("name"), Some(&Value::Str("ops".to_owned())));
    assert!(seq(&c, "nothing").is_empty());
    assert!(seq(&cfg("connections: x\n"), "connections").is_empty());
}

#[test]
fn the_host_list_skips_entries_without_a_host() {
    let rows = ssh_entries(&cfg("connections:\n- {host: h}\n- {label: l}\n"));
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["label"], "h");
}
