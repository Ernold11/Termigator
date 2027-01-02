//! The vault's config decisions, Qt-free: the unlock state ([`password_env`], [`status`]), the
//! Set / Change / Remove master password flows on the connection and credential lists
//! ([`master_set`] / [`master_change`] / [`master_remove`]), sealing before a save
//! ([`seal_pending`], called by `AppController.persist`), the credential list edits and the SSH
//! key list and commands. The `VaultBackend` adapter (`termigator::vault_qobj`) runs the slow
//! steps (scrypt, `ssh-keygen -l`, `ssh-add -l`) on a worker thread and applies the results to
//! the shared config; master passwords and keys are never logged or put into a result — the
//! only secrets in a result are sealed tokens.

use std::path::{Path, PathBuf};

use serde_json::{Value as J, json};
use zeroize::Zeroizing;

use crate::config::doc::Value;
use crate::config::model::{PROTOCOL_SSH, connection_protocol, truthy, value_str};
use crate::credentials::{apply_credential, find_credential, set_key, sync_references};
use crate::proto::ssh::ssh_password_env;
use crate::proto::ssh_keys::{
    self, add_to_agent_argv, agent_fingerprints, copy_id_argv, keygen_argv,
};
use crate::proto::vnc::which_in_path;
use crate::shell;
use crate::vault::{self, Secret};
use crate::window::{window_bool, window_int};

/// `~/.ssh` of the current user: the home folder (`.` when unknown) plus `.ssh`.
pub fn default_ssh_dir() -> PathBuf {
    crate::platform::home_var()
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
        .join(".ssh")
}

/// The list under `key`, empty when the key is missing or holds something else.
pub fn seq<'a>(cfg: &'a Value, key: &str) -> &'a [Value] {
    match cfg.get(key) {
        Some(Value::Seq(items)) => items,
        _ => &[],
    }
}

fn set_top(cfg: &mut Value, key: &str, value: Value) {
    if let Value::Map(pairs) = cfg {
        match pairs
            .iter_mut()
            .find(|(k, _)| matches!(k, Value::Str(s) if s == key))
        {
            Some((_, v)) => *v = value,
            None => pairs.push((Value::Str(key.to_owned()), value)),
        }
    }
}

fn remove_top(cfg: &mut Value, key: &str) {
    if let Value::Map(pairs) = cfg {
        pairs.retain(|(k, _)| !matches!(k, Value::Str(s) if s == key));
    }
}

/// The entries, then the named credentials — everything holding a
/// `password` — and how many of them are entries.
pub fn combined(cfg: &Value) -> (Vec<Value>, usize) {
    let conns = seq(cfg, "connections");
    let list = conns
        .iter()
        .chain(seq(cfg, "credentials"))
        .cloned()
        .collect();
    (list, conns.len())
}

/// Puts the (changed) combined list back where it came from.
fn store_combined(cfg: &mut Value, mut list: Vec<Value>, n_conns: usize) {
    let creds = list.split_off(n_conns.min(list.len()));
    if matches!(cfg.get("connections"), Some(Value::Seq(_))) {
        set_top(cfg, "connections", Value::Seq(list));
    }
    if matches!(cfg.get("credentials"), Some(Value::Seq(_))) {
        set_top(cfg, "credentials", Value::Seq(creds));
    }
}

/// The vault section is configured, so the saved passwords are sealed, and the key is not in
/// memory yet.
pub fn needs_unlock(cfg: &Value) -> bool {
    cfg.get("vault").is_some_and(vault::is_configured) && vault::session_key().is_none()
}

/// `window.` key: lock the saved passwords before the computer sleeps (default on).
pub const LOCK_ON_SLEEP_KEY: &str = "vault_lock_on_sleep";
/// `window.` key: lock them after this many minutes without input (default 0 = never).
pub const LOCK_IDLE_KEY: &str = "vault_lock_idle_minutes";
const LOCK_IDLE_CHOICES: [i64; 5] = [0, 5, 15, 30, 60];

/// [`LOCK_IDLE_KEY`], one of the choices in Settings; anything else is 0.
pub fn lock_idle_minutes(cfg: &Value) -> i64 {
    let minutes = window_int(cfg, LOCK_IDLE_KEY, 0);
    if LOCK_IDLE_CHOICES.contains(&minutes) {
        minutes
    } else {
        0
    }
}

/// What `AppController.persist` found before saving.
#[derive(Debug, PartialEq, Eq)]
pub enum Seal {
    /// No vault or no plain-text password left: nothing to write (with the key in memory, legacy
    /// tokens may still have been upgraded).
    Nothing,
    /// New plain-text passwords were encrypted in the config.
    Sealed,
    /// They need the master password, which was not entered this run: the file is written
    /// without them and the UI asks.
    NeedsUnlock,
    /// They could not be encrypted: they stay in memory, the file is written without them.
    Failed,
}

/// Encrypts new plain-text passwords, without any prompt.
pub fn seal_pending(cfg: &mut Value) -> Seal {
    if !cfg.get("vault").is_some_and(vault::is_configured) {
        return Seal::Nothing;
    }
    // With the key in memory, upgrade legacy v1 tokens to v2 (bound to their entry). A
    // token that cannot be opened stays v1 (it still opens the old way).
    if let Some(key) = vault::session_key() {
        let (mut list, n_conns) = combined(cfg);
        if vault::migrate_connections(&mut list, &key).is_ok_and(|n| n > 0) {
            store_combined(cfg, list, n_conns);
        }
    }
    let (mut list, n_conns) = combined(cfg);
    if vault::plaintext_password_count(&list) == 0 {
        return Seal::Nothing;
    }
    let Some(key) = vault::session_key() else {
        return Seal::NeedsUnlock;
    };
    // A password that cannot be sealed stays plain in memory and is not written (save strips it).
    if vault::seal_connections(&mut list, &key).is_err() {
        return Seal::Failed;
    }
    store_combined(cfg, list, n_conns);
    Seal::Sealed
}

/// `window.plain_passwords_ok`: the user chose to save passwords without a master password.
const PLAIN_OK: &str = "plain_passwords_ok";

/// Whether an editor or the Credentials dialog can store its passwords as they are.
#[derive(Debug, PartialEq, Eq)]
pub enum PasswordCheck {
    /// Store it (tokens that had to follow a changed target are sealed again).
    Ready,
    /// A new plain-text password, no vault and no consent yet: ask first.
    Ask,
    /// A saved password has to be sealed for its new target, which needs the master password;
    /// the text says so.
    Locked(String),
    /// The saved password cannot be opened, so it cannot follow the new target; the text says so.
    Failed(String),
}

/// Checks `new`, about to replace `stored` (None: a new entry). `stored` must be the saved entry
/// itself: its token opens only as that one, and one that does not open there (copied from
/// another entry) is refused. `new` changes only on `Ready`.
pub fn check_entry(
    cfg: &Value,
    stored: Option<&Value>,
    new: &mut Value,
    key: Option<&Secret>,
) -> PasswordCheck {
    let Some(password) = new.get("password").filter(|p| truthy(p)).cloned() else {
        return PasswordCheck::Ready;
    };
    let vault_on = cfg.get("vault").is_some_and(vault::is_configured);
    let old = stored.and_then(|s| s.get("password"));
    if !vault::is_sealed(&password) {
        let same = old.is_some_and(|p| value_str(p) == value_str(&password));
        return if same || vault_on || window_bool(cfg, PLAIN_OK, false) {
            PasswordCheck::Ready
        } else {
            PasswordCheck::Ask
        };
    }
    // A v1 token is not bound to its entry.
    let Some(stored) = stored.filter(|s| {
        old == Some(&password) && vault::is_sealed_v2(&password) && !vault::same_target(s, new)
    }) else {
        return PasswordCheck::Ready;
    };
    if vault_on && key.is_none() {
        return PasswordCheck::Locked(
            "The saved password is tied to the connection details it was saved with. Enter the \
             master password to keep it, or type the password again."
                .to_owned(),
        );
    }
    let token = value_str(&password);
    let sealed = key.and_then(|key| {
        // Sealed for the new target already: an older version kept the token when the target
        // changed, and this edit changes it back.
        if vault::unseal_entry(key, &token, new).is_ok() {
            return Some(token.clone());
        }
        let plain = Zeroizing::new(vault::unseal_entry(key, &token, stored).ok()?);
        vault::seal_entry(key, &plain, new).ok()
    });
    match sealed {
        Some(token) => {
            set_key(new, "password", Value::Str(token));
            PasswordCheck::Ready
        }
        None => PasswordCheck::Failed(
            "The saved password cannot be decrypted, so it cannot be kept after this change. Type \
             it again or remove it."
                .to_owned(),
        ),
    }
}

/// [`check_entry`] for the Credentials dialog's list, each compared with the saved credential it
/// was before `renames` (old → new name). `creds` changes only on `Ready`.
pub fn check_credentials(
    cfg: &Value,
    renames: &[(String, String)],
    creds: &mut Vec<Value>,
    key: Option<&Secret>,
) -> PasswordCheck {
    let mut out = creds.clone();
    for cred in &mut out {
        let name = cred.get("name").map(value_str).unwrap_or_default();
        let old = match renames.iter().find(|(_, new)| *new == name) {
            Some((old, _)) => Some(old.clone()),
            // Renamed away: this one is new and only took the free name.
            None if renames.iter().any(|(old, _)| *old == name) => None,
            None => Some(name),
        };
        let stored = old.and_then(|n| find_credential(seq(cfg, "credentials"), &Value::Str(n)));
        let check = check_entry(cfg, stored, cred, key);
        if check != PasswordCheck::Ready {
            return check;
        }
    }
    *creds = out;
    PasswordCheck::Ready
}

/// The Master password dialog's text and buttons (the "cryptography package
/// is missing" state does not exist here: the crypto is compiled in).
pub struct Status {
    /// The dialog's explanation of the state and what is still plain text.
    pub text: String,
    /// Set is offered: no vault yet.
    pub can_set: bool,
    /// Change is offered: a vault exists.
    pub can_change: bool,
    /// Remove is offered: a vault exists.
    pub can_remove: bool,
}

/// What the Master password dialog shows for `cfg`: the state text and which buttons are enabled.
pub fn status(cfg: &Value, unlocked: bool) -> Status {
    let (list, n_conns) = combined(cfg);
    let plain = vault::plaintext_password_count(&list);
    let (conns, creds) = list.split_at(n_conns);
    // Entries are in session.yaml, named credentials in config.yaml.
    let files = match (
        vault::plaintext_password_count(conns),
        vault::plaintext_password_count(creds),
    ) {
        (1.., 0) => "session.yaml",
        (0, 1..) => "config.yaml",
        _ => "session.yaml and config.yaml",
    };
    let sealed = vault::sealed_password_count(&list);
    let on = cfg.get("vault").is_some_and(vault::is_configured);
    let text = if on {
        let mut text = format!("✔ Master password is set — {sealed} saved password(s) encrypted.");
        if plain > 0 {
            text += &format!(
                "\n⚠ {plain} new password(s) not encrypted yet (sealed on the next save)."
            );
        }
        if !unlocked {
            text += "\nLocked — the master password is asked when a saved password is needed.";
        }
        text
    } else if plain > 0 {
        format!("⚠ {plain} saved password(s) stored in plain text in {files}.")
    } else {
        format!("No master password — saved passwords are stored in plain text in {files}.")
    };
    Status {
        text,
        can_set: !on,
        can_change: on,
        can_remove: on,
    }
}

/// What a master password action changes besides the list.
pub enum VaultChange {
    /// `vault` section and session key replaced (Set, Change).
    Replace(Value, Secret),
    /// `vault` section dropped, session key forgotten (Remove).
    Drop,
}

/// What a finished Set / Change / Remove run changes in the config, plus its message.
pub struct MasterDone {
    /// The `vault` section and key to apply, or the key to forget.
    pub change: VaultChange,
    /// The dialog's summary of what was done.
    pub message: String,
}

fn err_text(e: &vault::VaultError) -> String {
    e.to_string()
}

/// Set: create the vault and seal every plain password.
pub fn master_set(list: &mut [Value], master: &str) -> Result<MasterDone, String> {
    let (params, key) = vault::create_vault(master).map_err(|e| err_text(&e))?;
    let n = vault::seal_connections(list, &key).map_err(|e| err_text(&e))?;
    Ok(MasterDone {
        change: VaultChange::Replace(params, key),
        message: format!("Master password set — {n} saved password(s) encrypted."),
    })
}

/// Change: re-encrypt under a new master, then seal the passwords that were still plain.
pub fn master_change(list: &mut [Value], old: &Secret, master: &str) -> Result<MasterDone, String> {
    let (params, new_key) = vault::create_vault(master).map_err(|e| err_text(&e))?;
    let n = vault::rekey_connections(list, old, &new_key)
        .map_err(|e| format!("Nothing changed — a saved password could not be decrypted:\n{e}"))?;
    vault::seal_connections(list, &new_key).map_err(|e| err_text(&e))?;
    Ok(MasterDone {
        change: VaultChange::Replace(params, new_key),
        message: format!("Master password changed — {n} password(s) re-encrypted."),
    })
}

/// Remove: decrypt every password.
pub fn master_remove(list: &mut [Value], key: &Secret) -> Result<MasterDone, String> {
    vault::unseal_connections(list, key)
        .map_err(|e| format!("Nothing changed — a saved password could not be decrypted:\n{e}"))?;
    Ok(MasterDone {
        change: VaultChange::Drop,
        message: "Master password removed — saved passwords are plain text again.".to_owned(),
    })
}

fn apply_master(cfg: &mut Value, list: Vec<Value>, n_conns: usize, done: MasterDone) {
    store_combined(cfg, list, n_conns);
    match done.change {
        VaultChange::Replace(params, key) => {
            set_top(cfg, "vault", params);
            vault::remember_key(Some(key));
        }
        VaultChange::Drop => {
            remove_top(cfg, "vault");
            vault::remember_key(None);
        }
    }
}

/// Stores the worker's outcome unless the connection and credential lists changed meanwhile
/// (its result would overwrite that change): answers whether it was applied.
pub fn apply_master_if_unchanged(
    cfg: &mut Value,
    before: &[Value],
    n_conns: usize,
    list: Vec<Value>,
    done: MasterDone,
) -> bool {
    let same = combined(cfg) == (before.to_vec(), n_conns);
    if same {
        apply_master(cfg, list, n_conns, done);
    }
    same
}

/// The result of asking for the saved password of an entry.
#[derive(Debug, PartialEq, Eq)]
pub enum PasswordEnv {
    /// The entry has no saved password: it is typed in the terminal.
    None,
    /// The ssh environment with the revealed password in it.
    Env(Vec<(String, Secret)>),
    /// Sealed and the master password was not entered yet.
    Locked,
    /// The saved password could not be decrypted; the text says why.
    Warning(String),
}

/// The password environment of the SSH command for `entry`: its own password, or the one its
/// named credential lends (opened as that credential), revealed with `key`. No password is
/// [`PasswordEnv::None`]; a sealed one without `key` is [`PasswordEnv::Locked`], one that cannot
/// be opened [`PasswordEnv::Warning`].
pub fn password_env(cfg: &Value, entry: &Value, key: Option<&Secret>) -> PasswordEnv {
    let creds = seq(cfg, "credentials");
    // A token was sealed on the entry that carries it: the credential's own entry when the
    // connection only references one (a v2 token is bound to that entry's fields).
    let owner = entry
        .get("credential")
        .and_then(|name| find_credential(creds, name))
        .unwrap_or(entry)
        .clone();
    let mut c = apply_credential(entry, creds);
    let Some(password) = owner.get("password").filter(|p| truthy(p)) else {
        return PasswordEnv::None;
    };
    if vault::is_sealed(password)
        && key.is_none()
        && cfg.get("vault").is_some_and(vault::is_configured)
    {
        return PasswordEnv::Locked;
    }
    // Not sealed: borrowed as is, never fails.
    let revealed = match vault::reveal_connection(&owner, key) {
        Ok(v) => v,
        Err(e) => return PasswordEnv::Warning(format!("Cannot decrypt the saved password:\n{e}")),
    };
    let plain = revealed.get("password").map(value_str).unwrap_or_default();
    if let Value::Map(pairs) = &mut c {
        for (k, v) in pairs {
            if matches!(k, Value::Str(k) if k == "password") {
                *v = Value::Str(plain.clone());
            }
        }
    }
    match ssh_password_env(&c) {
        Ok(env) if env.is_empty() => PasswordEnv::None,
        Ok(env) => PasswordEnv::Env(env),
        Err(e) => PasswordEnv::Warning(e.to_string()),
    }
}

/// OK in the Credentials dialog: follow renames / user changes / deletes into the entries, then
/// store the list (dropped when empty).
pub fn store_credentials(cfg: &mut Value, renames: &[(String, String)], creds: Vec<Value>) {
    if let Some(Value::Seq(conns)) = cfg.get("connections").cloned().as_mut() {
        sync_references(conns, renames, &creds);
        set_top(cfg, "connections", Value::Seq(std::mem::take(conns)));
    }
    if creds.is_empty() {
        remove_top(cfg, "credentials");
    } else {
        set_top(cfg, "credentials", Value::Seq(creds));
    }
}

/// `{old: new}` of the Credentials dialog: the pairs whose value is a string.
pub fn credentials_renames(renames: J) -> Vec<(String, String)> {
    match renames {
        J::Object(map) => map
            .into_iter()
            .filter_map(|(old, new)| Some((old, new.as_str()?.to_owned())))
            .collect(),
        _ => Vec::new(),
    }
}

fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `{inner, title}`: the command line for `openInner` (the argv shell-joined).
fn command_json(argv: &[String], title: &str) -> J {
    json!({"inner": shell::join(argv), "title": title})
}

/// The entry's label, else its host.
fn entry_name(entry: &Value) -> String {
    ["label", "host"]
        .iter()
        .filter_map(|k| entry.get(k).filter(|v| truthy(v)))
        .map(value_str)
        .next()
        .unwrap_or_default()
}

/// The SSH connections with a host, as `{label, entry}` rows of the key dialogs (label is the
/// entry's label, else its host).
pub fn ssh_entries(cfg: &Value) -> Vec<J> {
    seq(cfg, "connections")
        .iter()
        .filter(|c| matches!(c, Value::Map(_)) && connection_protocol(c) == PROTOCOL_SSH)
        .filter(|c| c.get("host").is_some_and(truthy))
        .map(|c| json!({"label": entry_name(c), "entry": c.to_json()}))
        .collect()
}

/// The first free `id_<key_type>` (then `id_<key_type>_2`, `_3`, …) in `ssh_dir`, as a path.
pub fn free_key_path(ssh_dir: &Path, key_type: &str) -> String {
    let taken = |p: &Path| p.exists() || PathBuf::from(format!("{}.pub", p.display())).exists();
    let mut p = ssh_dir.join(format!("id_{key_type}"));
    let mut n = 2;
    while taken(&p) {
        p = ssh_dir.join(format!("id_{key_type}_{n}"));
        n += 1;
    }
    p.to_string_lossy().into_owned()
}

/// `user@hostname` of the current user and machine.
pub fn default_comment() -> String {
    let user = ["LOGNAME", "USER", "LNAME", "USERNAME"]
        .iter()
        .find_map(|k| crate::platform::env_var(k).filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "user".to_owned());
    let host = crate::platform::hostname().unwrap_or_else(|| "localhost".to_owned());
    format!("{user}@{host}")
}

/// `{agent, keys: [{name, path, pub, type, fingerprint, comment, inAgent}]}` for the Keys
/// dialog; `agent` is false when `ssh-add` is not running.
pub fn keys_json(dir: &Path) -> J {
    let keys = ssh_keys::list_keys(dir);
    let loaded = agent_fingerprints();
    let rows: Vec<J> = keys
        .iter()
        .map(|k| {
            let in_agent = match &loaded {
                None => "—",
                Some(set) if set.contains(&k.fingerprint) => "✔",
                Some(_) => "",
            };
            json!({
                "name": k.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                "path": k.path.to_string_lossy(),
                "pub": k.pub_path.to_string_lossy(),
                "type": format!("{} {}", k.key_type, k.bits),
                "fingerprint": k.fingerprint,
                "comment": k.comment,
                "inAgent": in_agent,
            })
        })
        .collect();
    json!({"agent": loaded.is_some(), "keys": rows})
}

/// The unlock outcome of `start_unlock`: the wrong master password is a retry, everything
/// else leaves the vault unusable (`fatal`).
pub fn unlock_outcome(params: &Value, master: &str) -> Result<Secret, (String, bool)> {
    match vault::unlock(params, master) {
        Ok(key) => Ok(key),
        Err(vault::VaultError::WrongMasterPassword) => {
            Err(("Wrong master password — try again.".to_owned(), false))
        }
        Err(e) => Err((e.to_string(), true)),
    }
}

/// `ssh-keygen` for the Generate dialog: `{inner, title}` or `{error}`.
pub fn keygen_command(key_type: &str, path: &str, comment: &str, home: Option<&str>) -> J {
    keygen_argv(key_type, path, comment, home)
        .map(|argv| {
            let name = argv
                .iter()
                .position(|a| a == "-f")
                .and_then(|i| argv.get(i + 1))
                .map(|p| file_name(p))
                .unwrap_or_default();
            command_json(&argv, &format!("ssh-keygen: {name}"))
        })
        .unwrap_or_else(|e| json!({"error": e}))
}

/// `ssh-add KEY` as `{inner, title}`.
pub fn add_to_agent_command(key: &str) -> J {
    let argv = add_to_agent_argv(Path::new(key));
    command_json(&argv, &format!("ssh-add: {}", file_name(key)))
}

/// `ssh-copy-id` for an entry: `{inner, title}` or `{error}`.
pub fn copy_id_command(pub_path: &str, entry: &Value, with_password: bool) -> J {
    copy_id_argv(Path::new(pub_path), entry, with_password, &which_in_path)
        .map(|argv| command_json(&argv, &format!("ssh-copy-id: {}", entry_name(entry))))
        .unwrap_or_else(|e| json!({"error": e}))
}

#[cfg(test)]
mod tests;
