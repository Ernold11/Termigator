//! Vault, named credentials and SSH keys: `VaultBackend`, exposed to QML as
//! `Termigator.VaultBackend`; the dialogs are in `qml/vault/`.
//!
//! The decisions live in [`termigator_core::vault_config`]; this adapter is the QObject around
//! them: it reads the shared state, runs the slow steps (scrypt, the `ssh-keygen -l` per key,
//! `ssh-add -l`) on a worker thread and answers with a signal, then applies the results to the
//! shared config on the GUI thread. Master passwords and keys are never logged or put into a
//! result; the only secrets in a result are sealed tokens.
//! The shared state reaches the backend through the [`AppStateHandle`] injected in `initialize`
//! (borrowed only for one call).

use std::fmt::Write as _;
use std::path::PathBuf;
use std::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use serde_json::{Value as J, json};
use termigator_core::config::doc::Value;
use termigator_core::credentials::{normalize_credentials, usage_count};
use termigator_core::vault;
use termigator_core::vault_config;
use termigator_core::window::window_bool;
use zeroize::Zeroizing;

use crate::inject::Injected;
use crate::shell_qobj::AppState;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(QString, ssh_dir)]
        // `locked`: sealed passwords cannot be used, the vault's key is not in memory.
        // `unlocked`: the key is in memory, there is something to lock.
        #[qproperty(bool, locked)]
        #[qproperty(bool, unlocked)]
        type VaultBackend = super::VaultBackendRust;

        /// `start_unlock` finished: `{ok, error, fatal}` (`fatal`: the vault is unusable, not a
        /// wrong password).
        #[qsignal]
        fn unlock_finished(self: Pin<&mut VaultBackend>, token: i32, result_json: QString);

        /// `start_set` / `start_change` / `start_remove` finished: `{ok, message, warning}`. The
        /// config is already changed when `ok`; saving it is the caller's (`controller.persist()`).
        #[qsignal]
        fn master_finished(self: Pin<&mut VaultBackend>, token: i32, result_json: QString);

        /// `start_list_keys` finished: `{agent, keys: [{name, path, pub, type, fingerprint,
        /// comment, inAgent}]}`.
        #[qsignal]
        fn keys_listed(self: Pin<&mut VaultBackend>, token: i32, result_json: QString);

        /// True when sealed passwords exist but the master password was not entered this run.
        #[qinvokable]
        fn needs_unlock(self: &VaultBackend) -> bool;

        /// `window.vault_lock_on_sleep`.
        #[qinvokable]
        fn lock_on_sleep(self: &VaultBackend) -> bool;

        /// `window.vault_lock_idle_minutes`, 0 = never.
        #[qinvokable]
        fn lock_idle_minutes(self: &VaultBackend) -> i32;

        /// Forgets the key and the passwords lent to ssh; an unlock in progress is refused.
        /// (Change / Remove re-confirm the current master this way too.)
        #[qinvokable]
        fn lock(self: Pin<&mut VaultBackend>);

        /// Checks `master` against the vault off the GUI thread; answers with `unlock_finished`.
        #[qinvokable]
        fn start_unlock(self: &VaultBackend, token: i32, master: &QString);

        /// The Master password dialog's state: `{text, canSet, canChange, canRemove}`.
        #[qinvokable]
        fn status_json(self: &VaultBackend) -> QString;

        /// Creates the vault and seals every password; answers with `master_finished`.
        #[qinvokable]
        fn start_set(self: &VaultBackend, token: i32, master: &QString);

        /// Re-keys under a new master (the current one must be unlocked); `master_finished`.
        #[qinvokable]
        fn start_change(self: &VaultBackend, token: i32, master: &QString);

        /// Decrypts every password and drops the vault (unlocked first); `master_finished`.
        #[qinvokable]
        fn start_remove(self: &VaultBackend, token: i32);

        /// The environment for a command that needs the entry's saved password:
        /// `{state: "none"|"env"|"locked"|"error", env, warning}`.
        #[qinvokable]
        fn password_env(self: &VaultBackend, entry_json: &QString) -> QString;

        /// The named credentials (normalized) as a JSON array.
        #[qinvokable]
        fn credentials_json(self: &VaultBackend) -> QString;

        /// Whether `password` is an encrypted token (`enc:v2:`, or legacy `enc:v1:`) — never shown in a field.
        #[qinvokable]
        fn is_sealed(self: &VaultBackend, password: &QString) -> bool;

        /// Before an editor stores `entry_json` in place of `stored_json` ("" = a new entry):
        /// `{state: "ready"|"ask"|"locked"|"error", text, data}`. `ask`: a new plain-text password
        /// needs the user's consent; `locked` / `error`: the saved password has to follow a changed
        /// target and cannot yet / at all (`text`); `data` is the JSON to store.
        #[qinvokable]
        fn check_entry(self: &VaultBackend, stored_json: &QString, entry_json: &QString)
        -> QString;

        /// The same for the Credentials dialog, before `apply_credentials`.
        #[qinvokable]
        fn check_credentials(
            self: &VaultBackend,
            creds_json: &QString,
            renames_json: &QString,
        ) -> QString;

        /// How many entries use the credential `name`.
        #[qinvokable]
        fn credential_usage(self: &VaultBackend, name: &QString) -> i32;

        /// OK in the Credentials dialog: normalizes `creds_json`, follows `renames_json`
        /// (`{old: new}`) into the entries and stores the list. Not saved; call `persist`.
        #[qinvokable]
        fn apply_credentials(self: &VaultBackend, creds_json: &QString, renames_json: &QString);

        /// Lists the key pairs and the agent off the GUI thread; answers with `keys_listed`.
        #[qinvokable]
        fn start_list_keys(self: &VaultBackend, token: i32);

        /// The first unused `id_<type>` path in the SSH directory.
        #[qinvokable]
        fn free_key_path(self: &VaultBackend, key_type: &QString) -> QString;

        /// `user@host` for the new key's comment.
        #[qinvokable]
        fn default_comment(self: &VaultBackend) -> QString;

        /// `ssh-keygen` for the Generate dialog: `{inner, title}` or `{error}`.
        #[qinvokable]
        fn keygen_command(
            self: &VaultBackend,
            key_type: &QString,
            path: &QString,
            comment: &QString,
        ) -> QString;

        /// `ssh-add KEY` as `{inner, title}`.
        #[qinvokable]
        fn add_to_agent_command(self: &VaultBackend, key: &QString) -> QString;

        /// The SSH entries with a host: `[{label, entry}]`.
        #[qinvokable]
        fn ssh_entries_json(self: &VaultBackend) -> QString;

        /// `ssh-copy-id` for an entry: `{inner, title}` or `{error}`.
        #[qinvokable]
        fn copy_id_command(
            self: &VaultBackend,
            pub_path: &QString,
            entry_json: &QString,
            with_password: bool,
        ) -> QString;

        /// The text of a public key file: `{text}` or `{error}`.
        #[qinvokable]
        fn read_public_key(self: &VaultBackend, pub_path: &QString) -> QString;
    }

    impl cxx_qt::Threading for VaultBackend {}

    impl cxx_qt::Initialize for VaultBackend {}
}

pub struct VaultBackendRust {
    /// The handed-over application state, shared with the shell (injected in `initialize`).
    deps: Injected,
    ssh_dir: QString,
    locked: bool,
    unlocked: bool,
}

impl Default for VaultBackendRust {
    fn default() -> Self {
        Self {
            deps: Injected::default(),
            ssh_dir: QString::from(vault_config::default_ssh_dir().to_string_lossy().as_ref()),
            locked: false,
            unlocked: false,
        }
    }
}

impl cxx_qt::Initialize for qobject::VaultBackend {
    fn initialize(mut self: Pin<&mut Self>) {
        // Injected once, when QML constructs the backend: the same state `AppController` reads
        // and saves. There is no fallback — a missing `hand_over` fails here, loudly.
        self.as_mut().rust_mut().deps = Injected::from_root();
        self.lock_changed();
    }
}

impl VaultBackendRust {
    fn with_state<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> R {
        let mut app = self.deps.state("VaultBackend");
        f(&mut app)
    }
}

const LOCKED_MEANWHILE: &str =
    "The saved passwords were locked meanwhile. Enter the master password again.";

fn qs(text: &str) -> QString {
    QString::from(text)
}

/// The typed master password, wiped on drop. The room is reserved first (a UTF-16 unit takes at
/// most 3 bytes): a growing string would leave pieces of it behind.
fn master_text(master: &QString) -> Zeroizing<String> {
    let mut text = Zeroizing::new(String::with_capacity(master.as_slice().len() * 3));
    let _ = write!(text, "{master}"); // writing to a String cannot fail
    text
}

fn parse(invokable: &str, text: &QString) -> J {
    crate::qml_json::value(invokable, &text.to_string()).unwrap_or(J::Null)
}

impl qobject::VaultBackend {
    fn ssh_dir_path(&self) -> PathBuf {
        PathBuf::from(self.ssh_dir().to_string())
    }

    fn lock_on_sleep(&self) -> bool {
        self.with_state(|app| window_bool(&app.cfg, vault_config::LOCK_ON_SLEEP_KEY, true))
    }

    fn lock_idle_minutes(&self) -> i32 {
        self.with_state(|app| vault_config::lock_idle_minutes(&app.cfg) as i32)
    }

    fn needs_unlock(&self) -> bool {
        self.with_state(|app| vault_config::needs_unlock(&app.cfg))
    }

    fn lock(self: Pin<&mut Self>) {
        vault::lock();
        self.lock_changed();
    }

    /// `locked` / `unlocked` follow the key and the config.
    fn lock_changed(mut self: Pin<&mut Self>) {
        let locked = self.needs_unlock();
        self.as_mut().set_locked(locked);
        self.set_unlocked(vault::session_key().is_some());
    }

    fn start_unlock(&self, token: i32, master: &QString) {
        let params = self.with_state(|app| app.cfg.get("vault").cloned().unwrap_or(Value::Null));
        let master = master_text(master);
        let thread = self.qt_thread();
        let generation = vault::lock_generation();
        run_worker("termigator-unlock", move || {
            let result = vault_config::unlock_outcome(&params, &master);
            let _ = thread.queue(move |mut m| {
                let json = match result {
                    Ok(key) if vault::remember_key_if(generation, key.clone()) => {
                        json!({"ok": true, "error": "", "fatal": false})
                    }
                    Ok(_) => json!({"ok": false, "error": LOCKED_MEANWHILE, "fatal": false}),
                    Err((error, fatal)) => json!({"ok": false, "error": error, "fatal": fatal}),
                };
                m.as_mut().lock_changed();
                m.as_mut().unlock_finished(token, qs(&json.to_string()));
            });
        });
    }

    fn status_json(&self) -> QString {
        let s =
            self.with_state(|app| vault_config::status(&app.cfg, vault::session_key().is_some()));
        qs(
            &json!({"text": s.text, "canSet": s.can_set, "canChange": s.can_change,
            "canRemove": s.can_remove})
            .to_string(),
        )
    }

    fn start_set(&self, token: i32, master: &QString) {
        let master = master_text(master);
        self.start_master(token, move |list| vault_config::master_set(list, &master));
    }

    fn start_change(&self, token: i32, master: &QString) {
        let master = master_text(master);
        // Taken before the worker runs: a lock right after this does not stop it halfway.
        let key = vault::session_key();
        self.start_master(token, move |list| match key {
            Some(old) => vault_config::master_change(list, &old, &master),
            None => Err("The vault is locked.".to_owned()),
        });
    }

    fn start_remove(&self, token: i32) {
        let key = vault::session_key();
        self.start_master(token, move |list| match key {
            Some(key) => vault_config::master_remove(list, &key),
            None => Err("The vault is locked.".to_owned()),
        });
    }

    /// Runs `work` on the connection and credential lists (a copy) off the GUI thread, then
    /// stores the outcome in the config on the GUI thread.
    fn start_master(
        &self,
        token: i32,
        work: impl FnOnce(&mut Vec<Value>) -> Result<vault_config::MasterDone, String> + Send + 'static,
    ) {
        let (mut list, n_conns) = self.with_state(|app| vault_config::combined(&app.cfg));
        let before = list.clone();
        let thread = self.qt_thread();
        let generation = vault::lock_generation();
        run_worker("termigator-vault", move || {
            let done = work(&mut list).map(|d| (d, list));
            let _ = thread.queue(move |mut m| {
                let json = match done {
                    Ok((done, list)) => {
                        let message = done.message.clone();
                        // The lists must be what the worker started from, or its result would
                        // overwrite a change made meanwhile.
                        let stored = m.as_mut().rust_mut().with_state(|app| {
                            vault_config::apply_master_if_unchanged(
                                &mut app.cfg,
                                &before,
                                n_conns,
                                list,
                                done,
                            )
                        });
                        // Locked while the worker ran: the new vault is kept, its key is not.
                        if vault::lock_generation() != generation {
                            vault::lock();
                        }
                        if stored {
                            json!({"ok": true, "message": message, "warning": ""})
                        } else {
                            json!({"ok": false, "message": "", "warning": "The connection list changed meanwhile — nothing was changed, try again."})
                        }
                    }
                    Err(warning) => json!({"ok": false, "message": "", "warning": warning}),
                };
                m.as_mut().lock_changed();
                m.as_mut().master_finished(token, qs(&json.to_string()));
            });
        });
    }

    fn password_env(&self, entry_json: &QString) -> QString {
        let entry = Value::from_json(&parse("password_env", entry_json));
        let key = vault::session_key();
        let out = self.with_state(|app| vault_config::password_env(&app.cfg, &entry, key.as_ref()));
        qs(&password_env_json(out).to_string())
    }

    fn credentials_json(&self) -> QString {
        let list = self.with_state(|app| {
            normalize_credentials(app.cfg.get("credentials").unwrap_or(&Value::Null))
        });
        qs(&J::Array(list.iter().map(Value::to_json).collect()).to_string())
    }

    fn is_sealed(&self, password: &QString) -> bool {
        vault::is_sealed(&Value::Str(password.to_string()))
    }

    fn check_entry(&self, stored_json: &QString, entry_json: &QString) -> QString {
        let stored =
            (!stored_json.is_empty()).then(|| Value::from_json(&parse("check_entry", stored_json)));
        let mut entry = Value::from_json(&parse("check_entry", entry_json));
        let key = vault::session_key();
        let check = self.with_state(|app| {
            vault_config::check_entry(&app.cfg, stored.as_ref(), &mut entry, key.as_ref())
        });
        check_json(check, &entry)
    }

    fn check_credentials(&self, creds_json: &QString, renames_json: &QString) -> QString {
        let mut creds =
            normalize_credentials(&Value::from_json(&parse("check_credentials", creds_json)));
        let renames = vault_config::credentials_renames(parse("check_credentials", renames_json));
        let key = vault::session_key();
        let check = self.with_state(|app| {
            vault_config::check_credentials(&app.cfg, &renames, &mut creds, key.as_ref())
        });
        check_json(check, &Value::Seq(creds))
    }

    fn credential_usage(&self, name: &QString) -> i32 {
        let name = name.to_string();
        let n =
            self.with_state(|app| usage_count(vault_config::seq(&app.cfg, "connections"), &name));
        i32::try_from(n).unwrap_or(i32::MAX)
    }

    fn apply_credentials(&self, creds_json: &QString, renames_json: &QString) {
        let creds =
            normalize_credentials(&Value::from_json(&parse("apply_credentials", creds_json)));
        let renames = vault_config::credentials_renames(parse("apply_credentials", renames_json));
        self.with_state(|app| vault_config::store_credentials(&mut app.cfg, &renames, creds));
    }

    fn start_list_keys(&self, token: i32) {
        let dir = self.ssh_dir_path();
        let thread = self.qt_thread();
        run_worker("termigator-keys", move || {
            let out = vault_config::keys_json(&dir);
            let _ = thread.queue(move |mut m| m.as_mut().keys_listed(token, qs(&out.to_string())));
        });
    }

    fn free_key_path(&self, key_type: &QString) -> QString {
        qs(&vault_config::free_key_path(
            &self.ssh_dir_path(),
            &key_type.to_string(),
        ))
    }

    fn default_comment(&self) -> QString {
        qs(&vault_config::default_comment())
    }

    fn keygen_command(&self, key_type: &QString, path: &QString, comment: &QString) -> QString {
        let home = termigator_core::platform::home_text();
        qs(&vault_config::keygen_command(
            &key_type.to_string(),
            &path.to_string(),
            &comment.to_string(),
            home.as_deref(),
        )
        .to_string())
    }

    fn add_to_agent_command(&self, key: &QString) -> QString {
        qs(&vault_config::add_to_agent_command(&key.to_string()).to_string())
    }

    fn ssh_entries_json(&self) -> QString {
        let rows = self.with_state(|app| vault_config::ssh_entries(&app.cfg));
        qs(&J::Array(rows).to_string())
    }

    fn copy_id_command(
        &self,
        pub_path: &QString,
        entry_json: &QString,
        with_password: bool,
    ) -> QString {
        let entry = Value::from_json(&parse("copy_id_command", entry_json));
        qs(
            &vault_config::copy_id_command(&pub_path.to_string(), &entry, with_password)
                .to_string(),
        )
    }

    fn read_public_key(&self, pub_path: &QString) -> QString {
        let path = pub_path.to_string();
        let out = match std::fs::read_to_string(&path) {
            Ok(text) => json!({"text": text.trim()}),
            Err(e) => json!({"error": format!("Could not read {path}: {e}")}),
        };
        qs(&out.to_string())
    }
}

/// `{state, text, data}` of a [`vault_config::PasswordCheck`]; `data` is `value` as JSON text (the
/// key order and numbers of an entry do not pass through QML objects).
fn check_json(check: vault_config::PasswordCheck, value: &Value) -> QString {
    let (state, text) = match check {
        vault_config::PasswordCheck::Ready => ("ready", String::new()),
        vault_config::PasswordCheck::Ask => ("ask", String::new()),
        vault_config::PasswordCheck::Locked(text) => ("locked", text),
        vault_config::PasswordCheck::Failed(text) => ("error", text),
    };
    qs(&json!({"state": state, "text": text, "data": value.to_json().to_string()}).to_string())
}

/// `{state: "none"|"env"|"locked"|"error", env, warning}` of a [`vault_config::PasswordEnv`].
fn password_env_json(out: vault_config::PasswordEnv) -> J {
    match out {
        vault_config::PasswordEnv::None => json!({"state": "none", "env": {}, "warning": ""}),
        vault_config::PasswordEnv::Locked => json!({"state": "locked", "env": {}, "warning": ""}),
        vault_config::PasswordEnv::Warning(w) => json!({"state": "error", "env": {}, "warning": w}),
        vault_config::PasswordEnv::Env(pairs) => {
            let env: serde_json::Map<String, J> =
                // shortcut: the password leaves zeroizing memory for QML here, upgrade with
                // panes env_json.
                pairs
                    .into_iter()
                    .map(|(k, v)| (k, J::String(String::from_utf8_lossy(v.expose()).into_owned())))
                    .collect();
            json!({"state": "env", "env": env, "warning": ""})
        }
    }
}

/// A plain thread; once the backend is gone the queued result is dropped (as the probes do).
fn run_worker(name: &str, f: impl FnOnce() + Send + 'static) {
    // A spawn that fails leaves the dialog waiting; nothing better to do than not crash.
    let _ = std::thread::Builder::new().name(name.to_owned()).spawn(f);
}

#[cfg(test)]
mod tests;
