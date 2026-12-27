//! Named credentials and their references from connections.
//!
//! One login shared by many entries: `config.yaml` → `credentials` holds
//! `{name, user, password?, domain?}` and an entry points at one with `credential: <name>`.
//! The entry keeps a copy of the credential's user (and RDP domain); the password is only
//! lent to a copy at reveal time ([`apply_credential`], decrypted by [`reveal_with_credential`]).
//!
//! Everything works on [`Value`] maps and keeps insertion key order (an existing
//! key is overwritten in place, a new one is appended). Text conversion follows
//! [`value_str`], so containers used where text is expected are outside its limits.
//! Golden fixtures: `compat/golden/credentials.json`.

use std::borrow::Cow;

use crate::config::doc::Value;
use crate::config::model::{strip_space, truthy, value_str};
use crate::hosttree::current_entry;
use crate::vault::{self, Revealed, Secret, VaultError};

/// `dict[key] = val`: overwrite in place or append.
pub(crate) fn set_key(map: &mut Value, key: &str, val: Value) {
    if let Value::Map(pairs) = map {
        match pairs
            .iter_mut()
            .find(|(k, _)| matches!(k, Value::Str(s) if s == key))
        {
            Some((_, v)) => *v = val,
            None => pairs.push((Value::Str(key.to_owned()), val)),
        }
    }
}

/// `dict.pop(key, None)`.
pub(crate) fn remove_key(map: &mut Value, key: &str) {
    if let Value::Map(pairs) = map {
        pairs.retain(|(k, _)| !matches!(k, Value::Str(s) if s == key));
    }
}

/// `str(v or "").strip()`.
fn stripped(v: Option<&Value>) -> String {
    match v {
        Some(v) if truthy(v) => strip_space(&value_str(v)).to_owned(),
        _ => String::new(),
    }
}

fn row(pairs: Vec<(&str, String)>) -> Value {
    Value::Map(
        pairs
            .into_iter()
            .map(|(k, v)| (Value::Str(k.to_owned()), Value::Str(v)))
            .collect(),
    )
}

/// Credentials from YAML, tolerant of hand edits: named, unique by name (first wins).
pub fn normalize_credentials(raw: &Value) -> Vec<Value> {
    let Value::Seq(items) = raw else {
        return Vec::new();
    };
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for c in items {
        if !matches!(c, Value::Map(_)) {
            continue;
        }
        let name = stripped(c.get("name"));
        if name.is_empty() || seen.contains(&name) {
            continue;
        }
        let mut pairs = vec![("name", name.clone()), ("user", stripped(c.get("user")))];
        seen.push(name);
        if let Some(p) = c.get("password").filter(|p| truthy(p)) {
            pairs.push(("password", value_str(p)));
        }
        let domain = stripped(c.get("domain"));
        if !domain.is_empty() {
            pairs.push(("domain", domain));
        }
        out.push(row(pairs));
    }
    out
}

/// The credential called `name` (`str(name or "").strip()`), if any.
pub fn find_credential<'a>(creds: &'a [Value], name: &Value) -> Option<&'a Value> {
    let name = stripped(Some(name));
    if name.is_empty() {
        return None;
    }
    let name = Value::Str(name);
    creds
        .iter()
        .find(|c| matches!(c, Value::Map(_)) && c.get("name").is_some_and(|n| n.loose_eq(&name)))
}

/// `conn` with the user / domain / password of its named credential (a copy), or a
/// plain copy when it has none. A dangling name leaves the entry as it is.
pub fn apply_credential(conn: &Value, creds: &[Value]) -> Value {
    let cred = conn
        .get("credential")
        .and_then(|name| find_credential(creds, name));
    let Some(cred) = cred else {
        return conn.clone();
    };
    let mut out = conn.clone();
    remove_key(&mut out, "password");
    for key in ["user", "domain", "password"] {
        if let Some(v) = cred.get(key).filter(|v| truthy(v)) {
            set_key(&mut out, key, v.clone());
        }
    }
    out
}

/// [`apply_credential`] with the password decrypted. A sealed credential password is bound to the
/// credential, not to the entries using it, so it is opened as the credential and only then lent
/// to the copy; the entry's own password is opened as the entry. `conn` may already have its
/// credential applied (it keeps the `credential` name).
pub fn reveal_with_credential(
    conn: &Value,
    creds: &[Value],
    key: Option<&Secret>,
) -> Result<Revealed<'static>, VaultError> {
    let applied = apply_credential(conn, creds);
    let lender = conn
        .get("credential")
        .and_then(|name| find_credential(creds, name))
        .filter(|c| c.get("password").is_some_and(truthy));
    let Some(cred) = lender else {
        return vault::reveal_connection(&applied, key).map(Revealed::into_static);
    };
    let opened = vault::reveal_connection(cred, key)?;
    let mut out = applied;
    if let Some(password) = opened.get("password") {
        set_key(&mut out, "password", password.clone());
    }
    Ok(Revealed(Cow::Owned(out)))
}

/// `conn` (a copy a tab, a panel or a transfer keeps) as it logs in now: its own settings with the
/// password its saved entry has now. The copy's may be sealed with an older master password; one
/// in plain text (typed for this session) stays when the entry has none.
pub fn reveal_current(
    cfg: &Value,
    conn: &Value,
    key: Option<&Secret>,
) -> Result<Revealed<'static>, VaultError> {
    let creds = match cfg.get("credentials") {
        Some(Value::Seq(s)) => s.as_slice(),
        _ => &[],
    };
    let current = current_entry(cfg, conn);
    let entry = current.unwrap_or(conn);
    let password = reveal_with_credential(entry, creds, key)?
        .get("password")
        .filter(|p| truthy(p))
        .or_else(|| {
            conn.get("password")
                .filter(|p| truthy(p) && !vault::is_sealed(p))
        })
        .cloned();
    let mut out = apply_credential(conn, creds);
    if let Value::Map(pairs) = &mut out {
        // The credential is applied: opened again later, it would replace the password.
        pairs.retain(|(k, _)| !matches!(k, Value::Str(s) if s == "password" || s == "credential"));
        pairs.extend(password.map(|p| (Value::Str("password".to_owned()), p)));
        // The domain goes with the password: the tab's old one must not log in with the new one.
        if let Some(found) = current {
            let domain = apply_credential(found, creds).get("domain").cloned();
            pairs.retain(|(k, _)| !matches!(k, Value::Str(s) if s == "domain"));
            pairs.extend(domain.map(|d| (Value::Str("domain".to_owned()), d)));
        }
    }
    Ok(Revealed(Cow::Owned(out)))
}

/// How many entries use the credential `name`.
pub fn usage_count(conns: &[Value], name: &str) -> usize {
    let name = Value::Str(name.to_owned());
    conns
        .iter()
        .filter(|c| {
            matches!(c, Value::Map(_)) && c.get("credential").is_some_and(|v| v.loose_eq(&name))
        })
        .count()
}

/// After the credentials were edited: follow `renames` (old → new name), refresh the user /
/// domain copies, and detach entries whose credential was deleted (they keep the user, lose
/// the shared password). Returns how many entries changed.
pub fn sync_references(
    conns: &mut [Value],
    renames: &[(String, String)],
    creds: &[Value],
) -> usize {
    let mut changed = 0;
    for c in conns {
        let Some(current) = c.get("credential").filter(|v| truthy(v)).cloned() else {
            continue;
        };
        let before = c.clone();
        let name = match &current {
            Value::Str(s) => renames
                .iter()
                .find(|(old, _)| old == s)
                .map_or(current, |(_, new)| Value::Str(new.clone())),
            _ => current,
        };
        match find_credential(creds, &name) {
            None => remove_key(c, "credential"),
            Some(cred) => {
                set_key(c, "credential", name);
                remove_key(c, "password");
                if let Some(u) = cred.get("user").filter(|v| truthy(v)) {
                    set_key(c, "user", u.clone());
                }
                if matches!(c.get("protocol"), Some(Value::Str(p)) if p == "rdp") {
                    match cred.get("domain").filter(|v| truthy(v)) {
                        Some(d) => set_key(c, "domain", d.clone()),
                        None => remove_key(c, "domain"),
                    }
                }
            }
        }
        if !c.loose_eq(&before) {
            changed += 1;
        }
    }
    changed
}
