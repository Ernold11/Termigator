use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::config::doc;
use crate::credentials::{normalize_credentials, set_key};
use crate::hosts::editor::{self, Kind};
use crate::proto::ssh_keys::KEY_TYPES;

use super::*;

/// The session key is process-wide: the tests that touch it run one at a time.
static KEY_LOCK: Mutex<()> = Mutex::new(());

fn key_lock() -> MutexGuard<'static, ()> {
    KEY_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

fn cfg(yaml: &str) -> Value {
    doc::load(yaml).expect("yaml")
}

fn password(c: &Value, i: usize) -> String {
    seq(c, "connections")[i]
        .get("password")
        .map(value_str)
        .unwrap_or_default()
}

/// `test_dialog_set_change_remove`: Set seals, Change re-keys, Remove returns the plain text.
#[test]
fn set_change_remove_like_golden() {
    let _guard = key_lock();
    let mut c = cfg(
        "connections:\n- {host: a, user: u, password: pa}\ncredentials:\n- {name: ops, user: r, password: pc}\n",
    );
    let (mut list, n) = combined(&c);
    let done = master_set(&mut list, "first").expect("set");
    assert_eq!(
        done.message,
        "Master password set — 2 saved password(s) encrypted."
    );
    apply_master(&mut c, list, n, done);
    assert!(vault::is_sealed(
        c.get("connections")
            .and_then(|s| match s {
                Value::Seq(v) => v[0].get("password"),
                _ => None,
            })
            .expect("password")
    ));
    let key = vault::session_key().expect("key remembered");
    let first = c
        .get("connections")
        .and_then(|s| match s {
            Value::Seq(v) => v.first().cloned(),
            _ => None,
        })
        .expect("connection");
    assert_eq!(
        vault::unseal_entry(&key, &password(&c, 0), &first).expect("unseal"),
        "pa"
    );

    let (mut list, n) = combined(&c);
    let done = master_change(&mut list, &key, "second").expect("change");
    assert_eq!(
        done.message,
        "Master password changed — 2 password(s) re-encrypted."
    );
    apply_master(&mut c, list, n, done);
    let params = c.get("vault").expect("vault").clone();
    assert!(vault::unlock(&params, "first").is_err());
    let key2 = vault::unlock(&params, "second").expect("new master");
    let first = c
        .get("connections")
        .and_then(|s| match s {
            Value::Seq(v) => v.first().cloned(),
            _ => None,
        })
        .expect("connection");
    assert_eq!(
        vault::unseal_entry(&key2, &password(&c, 0), &first).expect("unseal"),
        "pa"
    );

    let (mut list, n) = combined(&c);
    let done = master_remove(&mut list, &key2).expect("remove");
    apply_master(&mut c, list, n, done);
    assert!(c.get("vault").is_none());
    assert_eq!(password(&c, 0), "pa");
    assert!(vault::session_key().is_none());
}

/// A password that cannot be decrypted: nothing changes.
#[test]
fn change_and_remove_are_all_or_nothing() {
    let (_, key) = vault::create_vault("m").expect("vault");
    let (_, other) = vault::create_vault("x").expect("vault");
    let mut list = vec![
        cfg(&format!(
            "{{host: a, password: '{}'}}",
            vault::seal(&key, "pa").expect("seal")
        )),
        cfg(&format!(
            "{{host: b, password: '{}'}}",
            vault::seal(&other, "pb").expect("seal")
        )),
    ];
    let before = list.clone();
    let e = master_remove(&mut list, &key).err().expect("fails");
    assert!(
        e.starts_with("Nothing changed — a saved password could not be decrypted:\n"),
        "{e}"
    );
    assert_eq!(list, before);
    assert!(master_change(&mut list, &key, "n").is_err());
    assert_eq!(list, before);
}

/// `test_seal_pending_seals_new_password` and the locked case that asks.
#[test]
fn seal_pending_needs_the_key() {
    let _guard = key_lock();
    let (params, key) = vault::create_vault("m").expect("vault");
    let sealed = vault::seal(&key, "pa").expect("seal");
    let mut c = cfg(&format!(
        "connections:\n- {{host: a, password: '{sealed}'}}\n- {{host: c, password: new}}\n"
    ));
    set_top(&mut c, "vault", params);
    vault::remember_key(None);
    assert_eq!(seal_pending(&mut c), Seal::NeedsUnlock);
    assert_eq!(password(&c, 1), "new");
    vault::remember_key(Some(key.clone()));
    assert_eq!(seal_pending(&mut c), Seal::Sealed);
    let second = c
        .get("connections")
        .and_then(|s| match s {
            Value::Seq(v) => v.get(1).cloned(),
            _ => None,
        })
        .expect("connection");
    assert_eq!(
        vault::unseal_entry(&key, &password(&c, 1), &second).expect("unseal"),
        "new"
    );
    assert_eq!(seal_pending(&mut c), Seal::Nothing);
    vault::remember_key(None);
    let mut plain = cfg("connections:\n- {host: a, password: p}\n");
    assert_eq!(seal_pending(&mut plain), Seal::Nothing);
}

#[test]
fn status_texts_like_golden() {
    let off = cfg("connections:\n- {host: a, password: p}\n");
    let s = status(&off, false);
    assert_eq!(
        s.text,
        "⚠ 1 saved password(s) stored in plain text in session.yaml."
    );
    let creds = "credentials:\n- {name: ops, password: p}\n";
    assert_eq!(
        status(&cfg(creds), false).text,
        "⚠ 1 saved password(s) stored in plain text in config.yaml."
    );
    assert_eq!(
        status(
            &cfg(&format!(
                "connections:\n- {{host: a, password: p}}\n{creds}"
            )),
            false
        )
        .text,
        "⚠ 2 saved password(s) stored in plain text in session.yaml and config.yaml."
    );
    assert_eq!(
        (s.can_set, s.can_change, s.can_remove),
        (true, false, false)
    );
    assert_eq!(
        status(&cfg("connections: []\n"), false).text,
        "No master password — saved passwords are stored in plain text in session.yaml and config.yaml."
    );
    let (params, key) = vault::create_vault("m").expect("vault");
    let mut on = cfg(&format!(
        "connections:\n- {{host: a, password: '{}'}}\n- {{host: b, password: q}}\n",
        vault::seal(&key, "pa").expect("seal")
    ));
    set_top(&mut on, "vault", params);
    let s = status(&on, false);
    assert_eq!(
        s.text,
        "✔ Master password is set — 1 saved password(s) encrypted.\n⚠ 1 new password(s) not \
             encrypted yet (sealed on the next save).\nLocked — the master password is asked when a \
             saved password is needed."
    );
    assert_eq!((s.can_set, s.can_change, s.can_remove), (false, true, true));
    assert!(!status(&on, true).text.contains("Locked"));
}

/// What ssh gets for `pw`: `SSHPASS` for sshpass, on Windows and macOS the askpass channel (one
/// token per password, so asking again gives the same environment).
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

/// `test_plain_entry_never_prompts`, and the locked / unlocked answers of the install flow.
#[test]
fn password_env_states() {
    let _guard = key_lock();
    let plain = cfg("connections: []\n");
    assert_eq!(
        password_env(&plain, &cfg("{host: a}"), None),
        PasswordEnv::None
    );
    assert_eq!(
        password_env(&plain, &cfg("{host: a, password: pw}"), None),
        pw_env("pw")
    );
    let (params, key) = vault::create_vault("m").expect("vault");
    let token = vault::seal(&key, "pa").expect("seal");
    let mut c = cfg("connections: []\ncredentials:\n- {name: ops, user: r, password: x}\n");
    set_top(&mut c, "vault", params);
    let entry = cfg(&format!("{{host: a, password: '{token}'}}"));
    assert_eq!(password_env(&c, &entry, None), PasswordEnv::Locked);
    assert_eq!(password_env(&c, &entry, Some(&key)), pw_env("pa"));
    let (_, wrong) = vault::create_vault("w").expect("vault");
    assert!(
        matches!(password_env(&c, &entry, Some(&wrong)), PasswordEnv::Warning(w)
            if w.starts_with("Cannot decrypt the saved password:\n"))
    );
    // A named credential lends its password.
    let by_cred = cfg("{host: a, credential: ops}");
    assert_eq!(password_env(&c, &by_cred, None), pw_env("x"));
}

#[test]
fn credentials_follow_renames_and_deletes() {
    let mut c = cfg(
        "connections:\n- {host: a, credential: ops, user: old}\n- {host: b, credential: gone}\ncredentials:\n- {name: ops, user: r}\n- {name: gone, user: g}\n",
    );
    let creds = normalize_credentials(&cfg("[{name: prod, user: root, password: p}]"));
    store_credentials(&mut c, &[("ops".to_owned(), "prod".to_owned())], creds);
    let conns = seq(&c, "connections");
    assert_eq!(
        conns[0].get("credential"),
        Some(&Value::Str("prod".to_owned()))
    );
    assert_eq!(conns[0].get("user"), Some(&Value::Str("root".to_owned())));
    assert!(conns[1].get("credential").is_none());
    store_credentials(&mut c, &[], Vec::new());
    assert!(c.get("credentials").is_none());
}

#[test]
fn key_paths_and_commands() {
    let dir = std::env::temp_dir().join(format!("termigator-u7-keys-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    assert_eq!(
        free_key_path(&dir, "ed25519"),
        dir.join("id_ed25519").to_string_lossy()
    );
    std::fs::write(dir.join("id_ed25519.pub"), "x").expect("pub");
    std::fs::write(dir.join("id_ed25519_2"), "x").expect("key");
    assert_eq!(
        free_key_path(&dir, "ed25519"),
        dir.join("id_ed25519_3").to_string_lossy()
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(file_name("/home/u/.ssh/id_rsa"), "id_rsa");
    assert_eq!(
        command_json(&["ssh-add".to_owned(), "/k y".to_owned()], "ssh-add: k y")["inner"],
        "ssh-add '/k y'"
    );
    assert_eq!(KEY_TYPES[0].0, "ed25519");
}

#[test]
fn ssh_entry_list_has_hosts_only() {
    let c = cfg(
        "connections:\n- {label: web, host: h}\n- {host: ''}\n- {protocol: rdp, host: w}\n- {host: bare}\n",
    );
    let rows = ssh_entries(&c);
    let labels: Vec<_> = rows
        .iter()
        .map(|r| r["label"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(labels, ["web", "bare"]);
}

/// `start_unlock` on the wrong master answers a retry, a missing vault is fatal, the right
/// master returns a key that works.
#[test]
fn unlock_outcome_maps_errors() {
    let (params, key) = vault::create_vault("m").expect("vault");
    match unlock_outcome(&params, "wrong") {
        Err((error, fatal)) => {
            assert_eq!(error, "Wrong master password — try again.");
            assert!(!fatal);
        }
        Ok(_) => panic!("the wrong master must not open the vault"),
    }
    assert!(
        unlock_outcome(&cfg("{}"), "m")
            .err()
            .is_some_and(|(_, fatal)| fatal)
    );
    let key2 = unlock_outcome(&params, "m").expect("unlock");
    assert_eq!(
        vault::unseal(&key2, &vault::seal(&key, "x").expect("seal")).expect("unseal"),
        "x"
    );
}

/// The worker's outcome is applied only when the connection and credential lists are what it
/// started from; a change meanwhile leaves the config untouched.
#[test]
fn apply_master_if_unchanged_guards_the_lists() {
    let _guard = key_lock();
    let mut c = cfg("connections:\n- {host: a, password: pa}\n");
    let (mut list, n) = combined(&c);
    let before = list.clone();
    let done = master_set(&mut list, "m").expect("set");
    assert!(apply_master_if_unchanged(&mut c, &before, n, list, done));
    assert!(c.get("vault").is_some());
    assert!(vault::session_key().is_some());
    assert!(vault::is_sealed(
        c.get("connections")
            .and_then(|s| match s {
                Value::Seq(v) => v[0].get("password"),
                _ => None,
            })
            .expect("password")
    ));

    let mut c2 = cfg("connections:\n- {host: a, password: pa}\n");
    let (before2, n2) = combined(&c2);
    let mut list2 = before2.clone();
    let done2 = master_set(&mut list2, "m").expect("set");
    let mut changed = before2.clone();
    changed.push(cfg("{host: z}"));
    set_top(&mut c2, "connections", Value::Seq(changed));
    assert!(!apply_master_if_unchanged(
        &mut c2, &before2, n2, list2, done2
    ));
    assert!(c2.get("vault").is_none());
    assert_eq!(password(&c2, 0), "pa");
    vault::remember_key(None);
}

/// The entry the SSH editor stores for `stored` after `edit` of its form.
fn edited(c: &Value, stored: &Value, edit: impl FnOnce(&mut J)) -> Value {
    let ui = editor::prepare(c, Kind::Ssh, Some(stored), "", &[]);
    let mut form = ui["form"].clone();
    edit(&mut form);
    editor::build(Kind::Ssh, Some(stored), &form).expect("entry")
}

/// A config with a vault and its key, and one entry sealed for its target.
fn sealed_entry(fields: &str) -> (Value, Secret, Value) {
    let (params, key) = vault::create_vault("m").expect("vault");
    let mut c = cfg("connections: []\n");
    set_top(&mut c, "vault", params);
    let mut list = [cfg(&format!("{{{fields}, password: pa}}"))];
    vault::seal_connections(&mut list, &key).expect("seal");
    let [entry] = list;
    (c, key, entry)
}

fn token(entry: &Value) -> String {
    entry.get("password").map(value_str).unwrap_or_default()
}

/// The editor keeps the token when the target changes; it is bound to the old one, so it has to
/// be sealed again.
#[test]
fn a_changed_target_takes_its_saved_password_along() {
    let explicit = "label: x, host: a, user: u, port: 22";
    let edits = [
        ("label: x, host: a, user: u", "host", json!("b")),
        ("label: x, host: a, user: u", "port", json!(2222)),
        ("label: x, host: a, user: u", "user", json!("v")),
        // The dialog stores no default port: a changed label is enough.
        (explicit, "label", json!("y")),
    ];
    for (fields, field, value) in edits {
        let (c, key, stored) = sealed_entry(fields);
        let new = edited(&c, &stored, |f| f[field] = value);
        // The bug: the kept token does not open for the entry it is stored in.
        assert!(vault::unseal_entry(&key, &token(&new), &new).is_err());

        let mut locked = new.clone();
        assert!(matches!(
            check_entry(&c, Some(&stored), &mut locked, None),
            PasswordCheck::Locked(_)
        ));
        assert_eq!(locked, new, "the token is kept while locked");

        let mut entry = new.clone();
        assert_eq!(
            check_entry(&c, Some(&stored), &mut entry, Some(&key)),
            PasswordCheck::Ready
        );
        assert_eq!(
            vault::unseal_entry(&key, &token(&entry), &entry).as_deref(),
            Ok("pa")
        );
    }
}

#[test]
fn an_unchanged_target_keeps_the_token_and_a_foreign_one_is_refused() {
    let (c, key, stored) = sealed_entry("label: x, host: a, user: u");
    let new = edited(&c, &stored, |f| f["label"] = json!("y"));
    let mut entry = new.clone();
    assert_eq!(
        check_entry(&c, Some(&stored), &mut entry, None),
        PasswordCheck::Ready
    );
    assert_eq!(entry, new);

    // A token copied from another entry never opened here: editing must not make it valid.
    let mut copied = cfg("{label: z, host: evil, user: u}");
    set_key(&mut copied, "password", Value::Str(token(&stored)));
    let new = edited(&c, &copied, |f| f["host"] = json!("evil2"));
    let mut entry = new.clone();
    assert!(matches!(
        check_entry(&c, Some(&copied), &mut entry, Some(&key)),
        PasswordCheck::Failed(_)
    ));
    assert_eq!(entry, new);

    // An entry that lost its password to a changed host gets it back with the old host.
    let back = edited(&c, &copied, |f| f["host"] = json!("a"));
    let mut entry = back.clone();
    assert_eq!(
        check_entry(&c, Some(&copied), &mut entry, Some(&key)),
        PasswordCheck::Ready
    );
    assert_eq!(entry, back);

    // No vault section to unlock: said, not asked forever.
    let bare = cfg("connections: []\n");
    let mut moved = edited(&bare, &stored, |f| f["host"] = json!("b"));
    assert!(matches!(
        check_entry(&bare, Some(&stored), &mut moved, None),
        PasswordCheck::Failed(_)
    ));
}

#[test]
fn a_credential_keeps_its_password_when_its_user_changes() {
    let (mut c, key, ops) = sealed_entry("name: ops, user: root");
    set_top(&mut c, "credentials", Value::Seq(vec![ops.clone()]));
    let renames = [("ops".to_owned(), "prod".to_owned())];
    let mut creds = vec![ops.clone()];
    set_key(&mut creds[0], "name", Value::Str("prod".into()));
    let renamed = creds.clone();
    assert_eq!(
        check_credentials(&c, &renames, &mut creds, None),
        PasswordCheck::Ready
    );
    assert_eq!(creds, renamed, "a new name needs no key");
    set_key(&mut creds[0], "user", Value::Str("admin".into()));
    assert!(matches!(
        check_credentials(&c, &renames, &mut creds, None),
        PasswordCheck::Locked(_)
    ));
    assert_eq!(
        check_credentials(&c, &renames, &mut creds, Some(&key)),
        PasswordCheck::Ready
    );
    assert_eq!(
        vault::unseal_entry(&key, &token(&creds[0]), &creds[0]).as_deref(),
        Ok("pa")
    );
}

#[test]
fn only_a_new_plain_password_asks_and_only_without_vault_and_consent() {
    let stored = cfg("{label: x, host: a, user: u, password: 1234}");
    let ask =
        |c: &Value, stored: Option<&Value>, new: &str| check_entry(c, stored, &mut cfg(new), None);
    let c = cfg("connections: []\n");
    let same = "{label: y, host: b, user: u, password: '1234'}";
    assert_eq!(ask(&c, Some(&stored), same), PasswordCheck::Ready);
    assert_eq!(ask(&c, None, "{host: b}"), PasswordCheck::Ready);
    assert_eq!(ask(&c, None, same), PasswordCheck::Ask);
    let new = "{label: x, host: a, user: u, password: other}";
    assert_eq!(ask(&c, Some(&stored), new), PasswordCheck::Ask);
    let ok = cfg("window: {plain_passwords_ok: true}\n");
    assert_eq!(ask(&ok, Some(&stored), new), PasswordCheck::Ready);
    let (on, _, _) = sealed_entry("host: a");
    assert_eq!(ask(&on, Some(&stored), new), PasswordCheck::Ready);

    // Credentials: compared with the one they were, by name.
    let c = cfg("credentials:\n- {name: a, user: u, password: pa}\n- {name: b, password: pb}\n");
    let renames = [("a".to_owned(), "z".to_owned())];
    let check = |yaml: &str| {
        let mut creds = normalize_credentials(&cfg(yaml));
        check_credentials(&c, &renames, &mut creds, None)
    };
    assert_eq!(
        check("[{name: z, user: v, password: pa}, {name: b, password: pb}]"),
        PasswordCheck::Ready
    );
    assert_eq!(
        check("[{name: z, password: pa}, {name: b, password: new}]"),
        PasswordCheck::Ask
    );
    assert_eq!(check("[{name: c, password: pb}]"), PasswordCheck::Ask);
}

/// A password that cannot be sealed is reported, not silently dropped by the save.
#[test]
fn seal_pending_reports_a_password_it_cannot_seal() {
    let _guard = key_lock();
    let (params, key) = vault::create_vault("m").expect("vault");
    let mut c = cfg("connections:\n- {host: a, password: [x]}\n");
    set_top(&mut c, "vault", params);
    vault::remember_key(Some(key));
    let seal = seal_pending(&mut c);
    vault::remember_key(None);
    assert_eq!(seal, Seal::Failed);
    assert!(
        seq(&c, "connections")[0].get("password").is_some(),
        "the password stays in memory"
    );
}
