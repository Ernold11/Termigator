//! Named credentials against the golden fixtures (compat/golden/credentials.json) and the
//! logic tests.
mod common;

use serde_json::Value as J;
use termigator_core::config::doc::Value;
use termigator_core::credentials::{
    apply_credential, find_credential, normalize_credentials, reveal_current,
    reveal_with_credential, sync_references, usage_count,
};
use termigator_core::vault::{self, Secret};

fn from_golden(v: &J) -> Value {
    if let Some((tag, p)) = common::tagged(v) {
        let s = || p.as_str().unwrap_or_default().to_owned();
        return match tag {
            "$int" => Value::Int(s().parse().expect("i64")),
            "$float" => Value::Float(s().parse().expect("f64")),
            "$map" => Value::Map(
                p.as_array()
                    .into_iter()
                    .flatten()
                    .map(|kv| (from_golden(&kv[0]), from_golden(&kv[1])))
                    .collect(),
            ),
            other => panic!("unknown tag {other}"),
        };
    }
    match v {
        J::Null => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::String(s) => Value::Str(s.clone()),
        J::Array(a) => Value::Seq(a.iter().map(from_golden).collect()),
        other => panic!("not a golden value: {other}"),
    }
}

fn seq(v: &Value) -> Vec<Value> {
    match v {
        Value::Seq(x) => x.clone(),
        _ => Vec::new(),
    }
}

fn s(t: &str) -> Value {
    Value::Str(t.to_owned())
}

fn map(pairs: &[(&str, &str)]) -> Value {
    Value::Map(pairs.iter().map(|(k, v)| (s(k), s(v))).collect())
}

fn renames(v: &Value) -> Vec<(String, String)> {
    match v {
        Value::Map(p) => p
            .iter()
            .map(|(k, v)| match (k, v) {
                (Value::Str(k), Value::Str(v)) => (k.clone(), v.clone()),
                other => panic!("not a rename: {other:?}"),
            })
            .collect(),
        other => panic!("not renames: {other:?}"),
    }
}

#[test]
fn golden() {
    let cases = common::golden("credentials");
    assert!(cases.len() >= 200);
    for c in &cases {
        let name = common::name(c);
        let a: Vec<Value> = c["input"]
            .as_array()
            .unwrap()
            .iter()
            .map(from_golden)
            .collect();
        let want = from_golden(&c["expect"]);
        let got = match c["fn"].as_str().unwrap() {
            "normalize" => Value::Seq(normalize_credentials(&a[0])),
            "find" => find_credential(&seq(&a[0]), &a[1])
                .cloned()
                .unwrap_or(Value::Null),
            "apply" => {
                let out = apply_credential(&a[0], &seq(&a[1]));
                assert_eq!(a[0], from_golden(&c["input"][0]), "{name}: input changed");
                out
            }
            "usage" => {
                let Value::Str(n) = &a[1] else {
                    panic!("{name}: name")
                };
                Value::Int(usage_count(&seq(&a[0]), n) as i64)
            }
            "sync" => {
                let mut conns = seq(&a[0]);
                let n = sync_references(&mut conns, &renames(&a[1]), &seq(&a[2]));
                let conns = if matches!(a[0], Value::Null) {
                    Value::Null
                } else {
                    Value::Seq(conns)
                };
                Value::Map(vec![
                    (s("changed"), Value::Int(n as i64)),
                    (s("conns"), conns),
                ])
            }
            other => panic!("{name}: unknown fn {other}"),
        };
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn normalize_unique_named() {
    let raw = Value::Seq(vec![
        map(&[("name", "ops"), ("user", "root"), ("password", "x")]),
        map(&[("name", "ops")]),
        map(&[("user", "nameless")]),
        s("junk"),
        map(&[("name", "win"), ("user", "adm"), ("domain", "CORP")]),
    ]);
    assert_eq!(
        normalize_credentials(&raw),
        vec![
            map(&[("name", "ops"), ("user", "root"), ("password", "x")]),
            map(&[("name", "win"), ("user", "adm"), ("domain", "CORP")]),
        ]
    );
}

#[test]
fn apply_lends_user_and_password_only_to_a_copy() {
    let creds = [map(&[
        ("name", "ops"),
        ("user", "root"),
        ("password", "s3cret"),
    ])];
    let conn = map(&[
        ("host", "h"),
        ("user", "old"),
        ("password", "own"),
        ("credential", "ops"),
    ]);
    let out = apply_credential(&conn, &creds);
    assert_eq!(out.get("user"), Some(&s("root")));
    assert_eq!(out.get("password"), Some(&s("s3cret")));
    assert_eq!(conn.get("password"), Some(&s("own")));
    let plain = map(&[("host", "h"), ("user", "u")]);
    assert_eq!(apply_credential(&plain, &creds), plain);
    let dangling = map(&[("host", "h"), ("user", "u"), ("credential", "gone")]);
    assert_eq!(apply_credential(&dangling, &creds), dangling);
}

#[test]
fn sync_rename_user_change_and_delete() {
    let mut conns = vec![
        map(&[("host", "a"), ("user", "old"), ("credential", "ops")]),
        map(&[
            ("host", "b"),
            ("user", "x"),
            ("credential", "win"),
            ("protocol", "rdp"),
            ("domain", "OLD"),
        ]),
        map(&[("host", "c"), ("user", "y"), ("credential", "dropped")]),
        map(&[("host", "d"), ("user", "z")]),
    ];
    let creds = [
        map(&[("name", "admins"), ("user", "root")]),
        map(&[("name", "win"), ("user", "adm"), ("domain", "CORP")]),
    ];
    let n = sync_references(&mut conns, &[("ops".into(), "admins".into())], &creds);
    assert_eq!(n, 3);
    assert_eq!(
        conns[0],
        map(&[("host", "a"), ("user", "root"), ("credential", "admins")])
    );
    assert_eq!(conns[1].get("user"), Some(&s("adm")));
    assert_eq!(conns[1].get("domain"), Some(&s("CORP")));
    assert_eq!(conns[2], map(&[("host", "c"), ("user", "y")]));
    assert_eq!(conns[3], map(&[("host", "d"), ("user", "z")]));
}

/// A quick vault key (scrypt n = 2^10) for the reveal tests.
fn test_key() -> Secret {
    vault::create_vault_with_salt("master", &[1; 16], &[2; 12], (1 << 10, 8, 1))
        .expect("vault")
        .1
}

fn password(v: &Value) -> Option<&Value> {
    v.get("password")
}

/// Sealing a named credential binds its password to the credential, so an entry using it must
/// open it as the credential (it used to fail with "does not match this entry").
#[test]
fn a_sealed_credential_password_opens_through_its_entries() {
    let key = test_key();
    let mut creds = vec![map(&[
        ("name", "ops"),
        ("user", "root"),
        ("password", "pc"),
    ])];
    vault::seal_connections(&mut creds, &key).expect("seal");
    assert!(vault::is_sealed_v2(password(&creds[0]).expect("token")));
    let entry = map(&[("host", "web-01"), ("user", "old"), ("credential", "ops")]);

    for conn in [entry.clone(), apply_credential(&entry, &creds)] {
        let revealed = reveal_with_credential(&conn, &creds, Some(&key)).expect("opens");
        assert_eq!(password(&revealed), Some(&s("pc")));
        assert_eq!(revealed.get("user"), Some(&s("root")));
        assert_eq!(revealed.get("host"), Some(&s("web-01")));
    }
    // An RDP entry borrows the same login.
    let rdp = map(&[("protocol", "rdp"), ("host", "win"), ("credential", "ops")]);
    let revealed = reveal_with_credential(&rdp, &creds, Some(&key)).expect("rdp");
    assert_eq!(password(&revealed), Some(&s("pc")));

    assert!(
        reveal_with_credential(&entry, &creds, None).is_err(),
        "locked"
    );
}

/// Old vaults: a v1 credential token is re-sealed to v2 on unlock and must keep working.
#[test]
fn a_credential_migrated_from_v1_still_opens() {
    let key = test_key();
    let token = vault::seal(&key, "pc").expect("v1");
    let mut creds = vec![map(&[
        ("name", "ops"),
        ("user", "root"),
        ("password", &token),
    ])];
    let entry = map(&[("host", "web-01"), ("credential", "ops")]);
    assert_eq!(
        password(&reveal_with_credential(&entry, &creds, Some(&key)).expect("v1")),
        Some(&s("pc"))
    );
    assert_eq!(vault::migrate_connections(&mut creds, &key), Ok(1));
    assert_eq!(
        password(&reveal_with_credential(&entry, &creds, Some(&key)).expect("v2")),
        Some(&s("pc"))
    );
}

/// An entry without a credential opens its own sealed password (as the entry); a credential
/// without a password lends none (as [`apply_credential`] does); a dangling name leaves the entry.
#[test]
fn an_entry_without_a_lent_password_keeps_the_usual_rules() {
    let key = test_key();
    let mut conns = vec![map(&[("host", "a"), ("user", "u"), ("password", "own")])];
    vault::seal_connections(&mut conns, &key).expect("seal");
    let creds = vec![map(&[("name", "nopw"), ("user", "r")])];
    let revealed = reveal_with_credential(&conns[0], &creds, Some(&key)).expect("own");
    assert_eq!(password(&revealed), Some(&s("own")));

    let mut borrowing = conns[0].clone();
    if let Value::Map(pairs) = &mut borrowing {
        pairs.push((s("credential"), s("nopw")));
    }
    let revealed = reveal_with_credential(&borrowing, &creds, Some(&key)).expect("no password");
    assert_eq!(password(&revealed), None);
    assert_eq!(revealed.get("user"), Some(&s("r")));

    let dangling = map(&[("host", "b"), ("password", "plain"), ("credential", "gone")]);
    let revealed = reveal_with_credential(&dangling, &creds, None).expect("plain text");
    assert_eq!(password(&revealed), Some(&s("plain")));
}

/// The tab's copy keeps an old domain: the current password goes with the current domain, from
/// the credential or the entry, or with none.
#[test]
fn the_current_password_comes_with_the_current_domain() {
    let tab = map(&[
        ("host", "h"),
        ("user", "u"),
        ("domain", "CORP"),
        ("protocol", "rdp"),
    ]);
    let cfg = |entry: Value| Value::Map(vec![(s("connections"), Value::Seq(vec![entry]))]);
    let moved = map(&[
        ("host", "h"),
        ("user", "u"),
        ("domain", "NEW"),
        ("protocol", "rdp"),
    ]);
    let got = reveal_current(&cfg(moved), &tab, None).expect("plain");
    assert_eq!(got.get("domain"), Some(&s("NEW")));
    let local = map(&[("host", "h"), ("user", "u"), ("protocol", "rdp")]);
    let got = reveal_current(&cfg(local), &tab, None).expect("plain");
    assert_eq!(got.get("domain"), None);
}
