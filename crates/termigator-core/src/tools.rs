//! Tunnels, snippets and the bulk-edit lists: the logic behind `qml/tools/`.
//!
//! * Tunnels: the saved list is `tunnels` in the config; the running state lives in
//!   [`Runs`]. A tunnel is a supervised `ssh -N`; [`Runs::poll`] turns its events into
//!   status changes. Starting a saved tunnel ([`Runs::start_saved`]) resolves the ssh
//!   command through the SSH entry named by `via` with its credential, the password
//!   revealed with the vault's session key; a locked vault answers "locked" and the
//!   dialog asks for the master password and tries again. A tunnel's own `identity_file`
//!   (optional) replaces the entry's key.
//! * Snippets: the list, the questions and the text typed for one session.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::time::Duration;

use serde_json::{Value as J, json};

use crate::config::doc::{Value, set_in};
use crate::config::model::{section, truthy, value_str};
use crate::credentials::{apply_credential, reveal_with_credential};
use crate::platform::os_string_from_vec;
use crate::proc::tunnel::{Tunnel, TunnelEvent};
use crate::proto::gateway::find_gateway;
use crate::proto::ssh::{Env, ssh_password_env};
use crate::proto::tunnels::{
    Tunnel as SavedTunnel, forwards_summary, normalize_tunnels, parse_forwards, tunnel_argv,
};
use crate::proto::vnc::text_stripped;
use crate::text::snippets::{SnippetConn, normalize_snippets};
use crate::vault::{self, Secret};

/// `normalize_tunnels(cfg["tunnels"])`.
pub fn saved_tunnels(cfg: &Value) -> Vec<SavedTunnel> {
    normalize_tunnels(cfg.get("tunnels").unwrap_or(&Value::Null))
}

/// A tunnel as the mapping the config and `tunnel_argv` use.
fn tunnel_value(t: &SavedTunnel) -> Value {
    let s = |text: &str| Value::Str(text.to_owned());
    let mut pairs = vec![
        (s("name"), s(&t.name)),
        (s("via"), s(&t.via)),
        (
            s("forwards"),
            Value::Seq(t.forwards.iter().map(|f| s(f)).collect()),
        ),
        (s("autostart"), Value::Bool(t.autostart)),
    ];
    // Only when set, so the tunnels saved before the field existed are written unchanged.
    if !t.identity_file.is_empty() {
        pairs.push((s("identity_file"), s(&t.identity_file)));
    }
    Value::Map(pairs)
}

/// An empty list removes the key.
fn store_tunnels(cfg: &mut Value, all: &[SavedTunnel]) {
    if all.is_empty() {
        if let Value::Map(pairs) = cfg {
            pairs.retain(|(k, _)| !matches!(k, Value::Str(s) if s == "tunnels"));
        }
    } else {
        let list = Value::Seq(all.iter().map(tunnel_value).collect());
        set_in(cfg, &["tunnels"], list);
    }
}

/// `TunnelEditDialog.tunnel()`: the form's trimmed fields.
fn form_tunnel(form: &J) -> SavedTunnel {
    let text = |k: &str| form[k].as_str().unwrap_or_default().trim().to_owned();
    SavedTunnel {
        name: text("name"),
        via: text("via"),
        forwards: form["forwards"]
            .as_str()
            .unwrap_or_default()
            .lines()
            .map(|l| l.trim().to_owned())
            .filter(|l| !l.is_empty())
            .collect(),
        autostart: form["autostart"].as_bool() == Some(true),
        identity_file: text("identityFile"),
    }
}

/// `TunnelEditDialog._accept`: the first problem with the form.
fn form_error(form: &J, taken: &[String]) -> Option<String> {
    let t = form_tunnel(form);
    if t.name.is_empty() || taken.contains(&t.name) {
        return Some("Give the tunnel a name not used by another tunnel.".to_owned());
    }
    if t.via.is_empty() {
        return Some("Pick the SSH entry to tunnel through (add one first).".to_owned());
    }
    let lines = Value::Str(form["forwards"].as_str().unwrap_or_default().to_owned());
    parse_forwards(Some(&lines)).err()
}

/// The warning for the form (`original` = the name being edited, "" for a new tunnel), or
/// `None` when it may be saved.
pub fn tunnel_error(cfg: &Value, original: &str, form: &J) -> Option<String> {
    let taken: Vec<String> = saved_tunnels(cfg)
        .into_iter()
        .map(|t| t.name)
        .filter(|n| *n != original)
        .collect();
    form_error(form, &taken)
}

/// Stores the form in the config (replacing `original`, or appended when it is empty); the
/// caller persists.
pub fn save_tunnel(cfg: &mut Value, original: &str, form: &J) {
    let form = form_tunnel(form);
    let mut all = saved_tunnels(cfg);
    match all.iter_mut().find(|t| t.name == original) {
        Some(slot) if !original.is_empty() => *slot = form,
        _ => all.push(form),
    }
    store_tunnels(cfg, &all);
}

/// Removes the tunnel `name` from the config; the caller persists.
pub fn delete_tunnel(cfg: &mut Value, name: &str) {
    let mut all = saved_tunnels(cfg);
    all.retain(|t| t.name != name);
    store_tunnels(cfg, &all);
}

/// The Autostart check box of `name`; the caller persists.
pub fn set_autostart(cfg: &mut Value, name: &str, on: bool) {
    let mut all = saved_tunnels(cfg);
    for t in all.iter_mut().filter(|t| t.name == name) {
        t.autostart = on;
    }
    store_tunnels(cfg, &all);
}

/// Names of the tunnels with autostart on.
pub fn autostart_names(cfg: &Value) -> Vec<String> {
    saved_tunnels(cfg)
        .into_iter()
        .filter(|t| t.autostart)
        .map(|t| t.name)
        .collect()
}

/// Names of the named credentials (bulk edit).
pub fn credential_names(cfg: &Value) -> Vec<String> {
    match cfg.get("credentials") {
        Some(Value::Seq(items)) => items
            .iter()
            .filter(|c| matches!(c, Value::Map(_)))
            .filter_map(|c| c.get("name").filter(|n| truthy(n)).map(value_str))
            .collect(),
        _ => Vec::new(),
    }
}

/// The environment categories for the bulk-edit combo: `[{id, name, color}, …]`.
pub fn environments_value(cfg: &Value) -> serde_json::Value {
    crate::config::environments::to_json(&crate::config::environments::list(cfg))
}

/// The ssh argv and the environment (the password) of a tunnel.
type Resolved = (Vec<String>, Vec<(String, Secret)>);

enum Resolve {
    Locked,
    Failed(String),
}

/// The ssh argv and environment of a tunnel.
fn resolve_tunnel(cfg: &Value, tunnel: &Value, key: Option<&Secret>) -> Result<Resolved, Resolve> {
    let list = |k: &str| match cfg.get(k) {
        Some(Value::Seq(items)) => items.clone(),
        _ => Vec::new(),
    };
    let creds = list("credentials");
    let conns = list("connections");
    let via_label = tunnel.get("via");
    let via = if text_stripped(via_label).is_empty() {
        None
    } else {
        find_gateway(&conns, via_label)
    }
    .map(|v| apply_credential(v, &creds));
    let argv = tunnel_argv(tunnel, via.as_ref(), section(cfg, "launch"), &Env::system())
        .map_err(Resolve::Failed)?;
    let Some(via) = via else {
        return Err(Resolve::Failed(
            "Could not build the ssh command.".to_owned(),
        ));
    };
    let sealed = via.get("password").is_some_and(vault::is_sealed);
    if sealed && key.is_none() && cfg.get("vault").is_some_and(vault::is_configured) {
        return Err(Resolve::Locked);
    }
    let revealed = reveal_with_credential(&via, &creds, key)
        .map_err(|e| Resolve::Failed(format!("Cannot decrypt the saved password: {e}")))?;
    let env = ssh_password_env(&revealed).map_err(|e| Resolve::Failed(e.to_string()))?;
    Ok((argv, env))
}

const LOOK: [(&str, &str, &str); 4] = [
    ("running", "Running", "#27ae60"),
    ("starting", "Starting…", "#f67400"),
    ("failed", "Failed", "#da4453"),
    ("stopped", "Stopped", "#7f8c8d"),
];

/// The rows of the Tunnels window.
pub fn tunnels_view(saved: &[SavedTunnel], runs: &Runs) -> J {
    let rows: Vec<J> = saved
        .iter()
        .map(|t| {
            let (status, detail) = runs.state(&t.name);
            let (_, text, color) = LOOK
                .iter()
                .find(|(k, _, _)| *k == status)
                .copied()
                .unwrap_or(("", status, "#7f8c8d"));
            json!({
                "name": t.name, "via": t.via, "forwards": t.forwards, "autostart": t.autostart,
                "identityFile": t.identity_file,
                "summary": forwards_summary(&tunnel_value(t)),
                "status": status, "statusText": text, "color": color, "detail": detail,
            })
        })
        .collect();
    J::Array(rows)
}

/// The config's snippets, normalized, as JSON.
pub fn snippet_list(cfg: &J) -> J {
    let list = normalize_snippets(&cfg["snippets"]);
    J::Array(
        list.iter()
            .map(|s| json!({"name": s.name, "command": s.command, "enter": s.enter}))
            .collect(),
    )
}

/// Stores the edited list (normalized like `SnippetsDialog.snippets()`); the caller persists.
pub fn save_snippets(cfg: &mut Value, list: &J) {
    let list = snippet_list(&json!({"snippets": list}));
    set_in(cfg, &["snippets"], Value::from_json(&list));
}

/// The placeholders' values for one session: `str(conn.get(f) or "")`, the label falling back to
/// the tab title when the entry has none.
pub fn snippet_conn(conn: &J, title: &str) -> SnippetConn {
    let conn = Value::from_json(conn);
    let field = |k: &str| match conn.get(k) {
        Some(v) if truthy(v) => value_str(v),
        _ => String::new(),
    };
    SnippetConn {
        host: field("host"),
        user: field("user"),
        label: if conn.get("label").is_some() {
            field("label")
        } else {
            title.to_owned()
        },
        port: field("port"),
    }
}

/// The snippet answers from QML JSON: the strings of an object (the other values and shapes
/// count as empty).
pub fn answers_from_json(answers: J) -> HashMap<String, String> {
    match answers {
        J::Object(o) => o
            .into_iter()
            .map(|(k, v)| (k, v.as_str().unwrap_or_default().to_owned()))
            .collect(),
        _ => HashMap::new(),
    }
}

/// One tunnel's live state.
#[derive(Default)]
struct Run {
    tunnel: Option<Tunnel>,
    status: &'static str,
    detail: String,
}

/// The running tunnels (no Qt).
#[derive(Default)]
pub struct Runs {
    map: HashMap<String, Run>,
}

/// What [`Runs::start_saved`] decided; the caller answers QML and signals from it.
pub enum StartOutcome {
    /// The vault is locked: the dialog asks for the master password and tries again.
    Locked,
    /// The tunnel was already starting or running; nothing was resolved or started.
    Live,
    /// A new `ssh -N` process was started.
    Started,
    /// Marked failed with a reason (the status text says why).
    Failed,
}

impl Runs {
    /// The live status and detail of `name`.
    fn state(&self, name: &str) -> (&'static str, &str) {
        self.map
            .get(name)
            .map_or(("stopped", ""), |r| (r.status, r.detail.as_str()))
    }

    fn live(&self, name: &str) -> bool {
        matches!(self.state(name).0, "starting" | "running")
    }

    pub fn running_count(&self) -> usize {
        self.map
            .values()
            .filter(|r| matches!(r.status, "starting" | "running"))
            .count()
    }

    fn set(&mut self, name: &str, status: &'static str, detail: &str) {
        let run = self.map.entry(name.to_owned()).or_default();
        run.status = status;
        run.detail = detail.to_owned();
    }

    /// Marks a tunnel failed with `text` (an unlock that was not given, a resolver error).
    pub fn fail(&mut self, name: &str, text: &str) {
        self.map.entry(name.to_owned()).or_default().tunnel = None;
        self.set(name, "failed", text);
    }

    fn start(&mut self, name: &str, argv: &[String], env: &[(String, Secret)], settle: Duration) {
        let mut env: BTreeMap<OsString, OsString> = env
            .iter()
            .map(|(k, v)| (OsString::from(k), os_string_from_vec(v.expose().to_vec())))
            .collect();
        let tunnel = Tunnel::start_with_settle(argv, &env, settle);
        vault::wipe_env(&mut env);
        self.set(name, "starting", "connecting…");
        if let Some(run) = self.map.get_mut(name) {
            run.tunnel = Some(tunnel);
        }
    }

    /// Starts the saved tunnel `name` from `cfg`: resolves the ssh command (the SSH entry
    /// named by `via` with its credential, the password revealed with the vault's session
    /// `key`) and spawns the supervisor. A missing tunnel and a resolver error mark the
    /// tunnel failed; a locked vault changes nothing.
    pub fn start_saved(
        &mut self,
        cfg: &Value,
        name: &str,
        key: Option<&Secret>,
        settle: Duration,
    ) -> StartOutcome {
        if self.live(name) {
            return StartOutcome::Live;
        }
        let saved = saved_tunnels(cfg).into_iter().find(|t| t.name == name);
        let Some(tunnel) = saved else {
            self.fail(name, &format!("No tunnel named {name:?}."));
            return StartOutcome::Failed;
        };
        match resolve_tunnel(cfg, &tunnel_value(&tunnel), key) {
            Err(Resolve::Locked) => StartOutcome::Locked,
            Err(Resolve::Failed(text)) => {
                self.fail(name, &text);
                StartOutcome::Failed
            }
            Ok((argv, env)) => {
                self.start(name, &argv, &env, settle);
                StartOutcome::Started
            }
        }
    }

    /// Asks the process to end. True when the status changed at once (nothing was running).
    pub fn stop(&mut self, name: &str) -> bool {
        match self.map.get(name).and_then(|r| r.tunnel.as_ref()) {
            Some(t) => {
                t.stop();
                false
            }
            None if self.state(name).0 != "stopped" => {
                self.set(name, "stopped", "");
                true
            }
            None => false,
        }
    }

    /// Dropping a `Tunnel` stops it.
    pub fn forget(&mut self, name: &str) {
        self.map.remove(name);
    }

    /// Ends every process and waits for the supervisors (SIGTERM, SIGKILL after 500 ms), so no
    /// `ssh -N` outlives the application. Returns the names whose status changed.
    pub fn stop_all(&mut self) -> Vec<String> {
        let mut changed = Vec::new();
        for run in self.map.values() {
            if let Some(t) = &run.tunnel {
                t.stop();
            }
        }
        for (name, run) in &mut self.map {
            if let Some(t) = run.tunnel.take() {
                while let Ok(ev) = t.events().recv_timeout(Duration::from_secs(3)) {
                    if matches!(ev, TunnelEvent::Stopped | TunnelEvent::Failed { .. }) {
                        break;
                    }
                }
            }
            if run.status != "stopped" {
                run.status = "stopped";
                run.detail.clear();
                changed.push(name.clone());
            }
        }
        changed
    }

    /// Applies the pending events; the names that changed.
    pub fn poll(&mut self) -> Vec<String> {
        let mut changed = Vec::new();
        for (name, run) in &mut self.map {
            let Some(t) = &run.tunnel else { continue };
            let events: Vec<TunnelEvent> = t.events().try_iter().collect();
            for ev in events {
                match &ev {
                    TunnelEvent::Starting => {
                        run.status = "starting";
                        run.detail = "connecting…".to_owned();
                    }
                    TunnelEvent::Running => {
                        run.status = "running";
                        run.detail.clear();
                    }
                    TunnelEvent::Failed { .. } => {
                        run.status = "failed";
                        run.detail = ev.detail().unwrap_or_default();
                        run.tunnel = None;
                    }
                    TunnelEvent::Stopped => {
                        run.status = "stopped";
                        run.detail.clear();
                        run.tunnel = None;
                    }
                }
                changed.push(name.clone());
                if run.tunnel.is_none() {
                    break;
                }
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests;
