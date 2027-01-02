use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;

use cxx_qt_lib::QString;
use serde_json::{Value as J, json};
use termigator_core::config::doc::Value;
use termigator_core::config::model::{
    PROTOCOL_RDP, PROTOCOL_SERIAL, PROTOCOL_SSH, PROTOCOL_VNC, TERMINAL_EMBEDDED,
    TERMINAL_EXTERNAL, connection_protocol, default_terminal_from_cfg, normalize_terminal_mode,
    strip_space, terminal_mode_for_entry, truthy, value_str,
};
use termigator_core::credentials::{reveal_current, reveal_with_credential};
use termigator_core::hosts::build_conn_command;
use termigator_core::hosttree::{entry_label, with_effective_environment};
use termigator_core::panes::{Panes, RestoreSource, RestoreTab, TabId, TabRecord, restore};
use termigator_core::proto::gateway;
use termigator_core::proto::local_shell::{self, LocalShell};
use termigator_core::proto::rdp::{
    EmbeddedRdp, embed_blocker, embedded_rdp, rdp_password_env, with_default_geometry,
};
use termigator_core::proto::serial::serial_access_problem;
use termigator_core::proto::ssh::{
    parse_quick_ssh_target, ssh_password_env, ssh_session_env, terminal_password_env, which,
    x11_display_warning,
};
use termigator_core::quick_connect::{QuickMatch, quick_match};
use termigator_core::remote::containers::saved_workload;
use termigator_core::shell::quote;
use termigator_core::vault::{self, Revealed, Secret, VaultError};
use termigator_core::window::window_bool;

/// `shutil.which` with the process's `PATH`.
pub(super) fn path_which(cmd: &str) -> Option<String> {
    which(cmd, std::env::var("PATH").ok().as_deref())
}

pub fn is_external(mode: &str) -> bool {
    normalize_terminal_mode(Some(&Value::Str(mode.to_owned()))) == TERMINAL_EXTERNAL
}

/// A picked shell (an id of `shells`, or a path run as `<path> -l`) is
/// titled by its name, else the configured default shell runs as "Local shell"; both in the
/// default terminal mode.
pub fn local_shell(
    cfg: &Value,
    shell_path: &str,
    shell_env: &str,
    which: &dyn Fn(&str) -> Option<String>,
    shells: &[LocalShell],
) -> (String, String, &'static str) {
    let (inner, title) = if shell_path.is_empty() {
        (
            local_shell::default_inner(cfg, shell_env, which),
            "Local shell".to_owned(),
        )
    } else if let Some((s, inner)) = shells
        .iter()
        .find(|s| s.id == shell_path)
        .and_then(|s| Some((s, s.inner.clone()?)))
    {
        (inner, s.label.clone())
    } else {
        let name = shell_path.rsplit('/').next().unwrap_or_default();
        (format!("{} -l", quote(shell_path)), name.to_owned())
    };
    (inner, title, default_terminal_from_cfg(cfg))
}

/// The shell menu's entries: `[{id, label, available}]` (Windows lists missing shells too).
pub fn local_shells_json_value(shells: &[LocalShell]) -> J {
    json!(
        shells
            .iter()
            .map(|s| json!({"id": s.id, "label": s.label, "available": s.available()}))
            .collect::<Vec<_>>()
    )
}

/// [`local_shells_json_value`] as the JSON string the controllers that have not switched to
/// `QVariant` yet hand to QML.
pub fn local_shells_json(shells: &[LocalShell]) -> String {
    local_shells_json_value(shells).to_string()
}

/// The extra environment of a spawn: a JSON object of strings (anything else is ignored).
pub(super) fn env_map(invokable: &str, json: &str) -> BTreeMap<OsString, OsString> {
    match crate::qml_json::value(invokable, json) {
        Some(J::Object(m)) => m
            .into_iter()
            .filter_map(|(k, v)| Some((k.into(), v.as_str()?.to_owned().into())))
            .collect(),
        _ => BTreeMap::new(),
    }
}

/// `{"<tab id>": {"title", "conn", "inner", "workload"}}` from QML; malformed entries, and a
/// container that could not be opened again, are skipped.
pub fn parse_records(invokable: &str, json: &str) -> HashMap<TabId, TabRecord> {
    let Some(J::Object(map)) = crate::qml_json::value(invokable, json) else {
        return HashMap::new();
    };
    let text = |v: &J, k: &str| v.get(k).and_then(J::as_str).unwrap_or("").to_owned();
    map.iter()
        .filter_map(|(id, v)| {
            let conn = v
                .get("conn")
                .filter(|c| c.is_object())
                .map(Value::from_json);
            let workload = match v.get("workload").filter(|w| w.is_object()) {
                Some(w) => Some(saved_workload(&Value::from_json(w))?),
                None => None,
            };
            Some((
                id.parse().ok()?,
                TabRecord {
                    title: text(v, "title"),
                    conn,
                    inner: text(v, "inner"),
                    workload,
                },
            ))
        })
        .collect()
}

/// `cfg["last_session"] = value` keeping the key's place, or removing it for `None`.
fn set_last_session(cfg: &mut Value, value: Option<Value>) {
    let Value::Map(pairs) = cfg else { return };
    let key = Value::Str("last_session".to_owned());
    let at = pairs.iter().position(|(k, _)| *k == key);
    match (at, value) {
        (Some(i), Some(v)) => pairs[i].1 = v,
        (None, Some(v)) => pairs.push((key, v)),
        (Some(i), None) => {
            pairs.remove(i);
        }
        (None, None) => {}
    }
}

/// On close: the snapshot when `window.session_restore`, else no `last_session`.
pub fn save_snapshot(
    cfg: &mut Value,
    restarting: bool,
    panes: &Panes,
    records: &HashMap<TabId, TabRecord>,
) {
    let snap = termigator_core::window::keep_session(cfg, restarting)
        .then(|| panes.snapshot(&|t| records.get(&t).cloned()));
    set_last_session(cfg, snap);
}

/// Session restore: only with `window.session_restore` and a mapping.
/// `forced`: the restart after a style change reopens the tabs either way.
pub fn restore_session(cfg: &Value, forced: bool) -> Option<termigator_core::panes::Restored> {
    let snap = cfg.get("last_session")?;
    if !(forced || window_bool(cfg, "session_restore", false)) || !matches!(snap, Value::Map(_)) {
        return None;
    }
    let mut restored = restore(snap, cfg);
    // As opening does: a label set on the folder goes into the entry.
    for tab in &mut restored.tabs {
        if let RestoreSource::Connection { entry, .. } = &mut tab.source {
            *entry = with_effective_environment(cfg, entry);
        }
    }
    Some(restored)
}

pub(super) fn parse_entry(invokable: &str, json: &QString) -> Option<Value> {
    crate::qml_json::value(invokable, &json.to_string())
        .filter(J::is_object)
        .map(|j| Value::from_json(&j))
}

fn seq<'a>(cfg: &'a Value, key: &str) -> &'a [Value] {
    match cfg.get(key) {
        Some(Value::Seq(s)) => s,
        _ => &[],
    }
}

/// `str(conn.get(key) or "")`.
fn text(c: &Value, key: &str) -> String {
    c.get(key)
        .filter(|v| truthy(v))
        .map(value_str)
        .unwrap_or_default()
}

/// A warning instead of opening. `locked`: the vault must be unlocked first (the unlock prompt).
#[derive(Debug, Clone, PartialEq)]
pub struct Stop {
    pub text: String,
    pub locked: bool,
}

impl From<VaultError> for Stop {
    fn from(e: VaultError) -> Stop {
        Stop {
            text: e.to_string(),
            locked: false,
        }
    }
}

/// What opening an entry needs from the user or gives to `_open_inner`.
#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    /// A file-browser-only SSH entry opens the Files tab.
    Files,
    Stop(Stop),
    Open {
        inner: String,
        title: String,
        mode: &'static str,
        /// `_open_inner`'s `err`: shown instead of opening.
        error: String,
        env: Vec<(String, Secret)>,
        /// Shown, then the tab opens anyway (X11 without a display).
        notice: Option<String>,
        /// The tab keeps the entry (`conn=c`).
        conn: bool,
        /// Distro detection (SSH entries from the list).
        distro: bool,
    },
    /// Windows: the RDP session inside a tab (the Remote Desktop control, `qml/rdp/`).
    Rdp {
        title: String,
        settings: EmbeddedRdp,
        /// The revealed password, or `None`: the control asks for it.
        password: Option<Secret>,
    },
}

/// Reveals an entry without the unlock prompt: the entry with its credential applied
/// and its password decrypted with `key`.
fn reveal(cfg: &Value, c: &Value, key: Option<&Secret>) -> Result<Revealed<'static>, Stop> {
    reveal_with_credential(c, seq(cfg, "credentials"), key).map_err(|e| cannot_open(cfg, key, &e))
}

fn cannot_open(cfg: &Value, key: Option<&Secret>, e: &VaultError) -> Stop {
    Stop {
        text: format!("Cannot decrypt the saved password:\n{e}"),
        locked: key.is_none() && cfg.get("vault").is_some_and(vault::is_configured),
    }
}

/// Where an RDP start size is measured (`launch.rdp_resolution`): `WxH` in device pixels of the
/// window's display and of the pane the tab opens in, each `None` when unknown.
#[derive(Debug, Clone, Copy, Default)]
pub struct StartSizes<'a> {
    pub screen: Option<&'a str>,
    pub pane: Option<&'a str>,
}

impl<'a> StartSizes<'a> {
    /// From QML, where "" is unknown.
    pub fn of(screen: &'a str, pane: &'a str) -> Self {
        StartSizes {
            screen: Some(screen).filter(|s| !s.is_empty()),
            pane: Some(pane).filter(|s| !s.is_empty()),
        }
    }
}

/// `openConnection(entry)`: a favorite (the only entries with a
/// `command`) or a connection. `key`: the vault's session key; `display`: `$DISPLAY`; `sizes`:
/// for the RDP start size.
pub fn connection_plan(
    cfg: &Value,
    c: &Value,
    key: Option<&Secret>,
    display: Option<&str>,
    sizes: StartSizes,
) -> Plan {
    if c.get("command").is_some() {
        let title = c
            .get("label")
            .filter(|v| truthy(v))
            .map_or_else(|| "Favorite".to_owned(), value_str);
        return Plan::Open {
            inner: strip_space(&text(c, "command")).to_owned(),
            title,
            mode: terminal_mode_for_entry(Some(c), cfg),
            error: String::new(),
            env: Vec::new(),
            notice: None,
            conn: false,
            distro: false,
        };
    }
    let proto = connection_protocol(c);
    if proto == PROTOCOL_SSH && c.get("files_only") == Some(&Value::Bool(true)) {
        return Plan::Files;
    }
    open_connection(cfg, c, proto, key, display, sizes).unwrap_or_else(Plan::Stop)
}

/// [`termigator_core::proto::support::client_missing`] on this machine; VNC also looks at the
/// entry's own viewer (`vnc_viewer::resolve_vnc_viewer`).
fn client_missing_for(cfg: &Value, entry: &Value, proto: &str) -> Option<String> {
    if proto == PROTOCOL_VNC {
        use termigator_core::proto::vnc_viewer::{DetectEnv, resolve_vnc_viewer};
        let launch = cfg.get("launch").unwrap_or(&Value::Null);
        // shortcut: an ambiguous `vncviewer` is asked `--version` here, on the GUI thread (once per
        // program, at most 2 s); move it to a worker if a viewer turns out slow to answer.
        return resolve_vnc_viewer(entry, launch, &DetectEnv::system()).err();
    }
    termigator_core::proto::support::client_missing(
        proto,
        cfg!(windows),
        cfg.get("launch").unwrap_or(&Value::Null),
        &termigator_core::proto::vnc::which_in_path,
    )
}

fn open_connection(
    cfg: &Value,
    c: &Value,
    proto: &'static str,
    key: Option<&Secret>,
    display: Option<&str>,
    sizes: StartSizes,
) -> Result<Plan, Stop> {
    // The program-wide RDP start size (Settings → Connections), unless the host has its own.
    let launch = cfg.get("launch").unwrap_or(&Value::Null);
    let sized;
    let c = if proto == PROTOCOL_RDP {
        // Windows' own window (mstsc) cannot be made larger than the remote desktop, so a "pane"
        // start size would cap it at the pane: there it starts at the screen's size.
        let pane = if cfg!(windows) {
            sizes.screen
        } else {
            sizes.pane
        };
        sized = with_default_geometry(c, launch, sizes.screen, pane);
        // Windows: a tab follows its pane, so only a size the user fixed (the host's own or a
        // `WxH` in Settings) stays fixed; a measured pane or screen is dropped.
        if cfg!(windows) && embed_blocker(&sized).is_none() {
            let fixed = with_default_geometry(c, launch, None, None);
            let revealed = reveal(cfg, &fixed, key)?;
            return Ok(embedded_rdp_plan(&revealed));
        }
        &sized
    } else {
        c
    };
    // No client: say what to install, before asking for a password or running a missing program.
    if let Some(why) = client_missing_for(cfg, c, proto) {
        return Err(Stop {
            text: why,
            locked: false,
        });
    }
    let revealed = reveal(cfg, c, key)?;
    // Windows has no FreeRDP: mstsc opens an .rdp file with the password DPAPI-encrypted in it.
    let built = if cfg!(windows) && proto == PROTOCOL_RDP {
        crate::rdp_windows::mstsc_command(&revealed)
    } else {
        build_conn_command(cfg, c)
    };
    if proto == PROTOCOL_SERIAL
        && built.is_ok()
        && let Some(problem) = serial_access_problem(&text(c, "device"))
    {
        return Err(Stop {
            text: problem,
            locked: false,
        });
    }
    let mut env = Vec::new();
    let mut notice = None;
    if proto == PROTOCOL_SSH {
        env = secret_pairs(ssh_session_env(c));
        env.extend(terminal_password_env(&revealed)?);
        if built.is_ok() {
            let key = termigator_core::proto::ssh::identity_warning(
                c,
                termigator_core::proto::ssh::Env::system().home.as_deref(),
            );
            notice = [x11_display_warning(c, display), key]
                .into_iter()
                .flatten()
                .reduce(|a, b| format!("{a}\n{b}"));
        }
    } else if proto == PROTOCOL_RDP && !cfg!(windows) {
        env.extend(rdp_password_env(&revealed)?);
    }
    let via_gw = (proto == PROTOCOL_RDP || proto == PROTOCOL_VNC)
        && c.get("ssh_gateway").is_some_and(truthy);
    if via_gw
        && built.is_ok()
        && let Some(gw) = gateway::find_gateway(seq(cfg, "connections"), c.get("ssh_gateway"))
    {
        // The gateway hop's password (sshpass reads $SSHPASS).
        let gw = reveal(cfg, gw, key)?;
        env.extend(ssh_password_env(&gw)?);
    }
    let (inner, error) = match built {
        Ok(cmd) => (cmd, String::new()),
        Err(e) => (String::new(), e),
    };
    Ok(Plan::Open {
        inner,
        title: entry_label(c),
        mode: terminal_mode_for_entry(Some(c), cfg),
        error,
        env,
        notice,
        conn: true,
        distro: proto == PROTOCOL_SSH,
    })
}

/// What a tab opened earlier needs to log in again (reconnect, R, duplicate).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TabLogin {
    pub env: Vec<(String, Secret)>,
    /// The new command, `None` = the tab's own.
    pub inner: Option<String>,
    /// Windows: the password of an RDP tab.
    pub password: Option<Secret>,
    /// Windows: the settings that password goes with (the credential's user may have changed).
    pub rdp: Option<EmbeddedRdp>,
}

/// An SSH tab keeps the command it was built with, so its user is the one in `conn` (a copy of the
/// entry from when the tab opened). When a named credential now gives the entry another user, the
/// password it would release belongs to that user, not to the one the command logs in as: refuse,
/// before anything is decrypted, and leave the open tab as it is. A tab whose copy has no user
/// while the credential now has one cannot be proven the same either, so it is refused too.
///
/// `origin`: the user the command was built with, as [`ssh_user_of`] gave it when the tab opened or
/// was restored; `None` (a tab that never got it) falls back to the copy's own `user`.
fn refuse_changed_ssh_user(cfg: &Value, conn: &Value, origin: Option<&str>) -> Result<(), Stop> {
    let entry = termigator_core::hosttree::current_entry(cfg, conn).unwrap_or(conn);
    if !conn.get("credential").is_some_and(truthy) && !entry.get("credential").is_some_and(truthy) {
        return Ok(());
    }
    let new = ssh_user_of(cfg, entry);
    let old = origin.map_or_else(|| text(conn, "user"), str::to_owned);
    if old.trim() == new.trim() {
        return Ok(());
    }
    Err(Stop {
        text: format!(
            "The login of this connection changed while the tab was open (the saved credential \
             now uses another user).\nOpen a new connection to {} instead of reconnecting.",
            entry_label(conn)
        ),
        locked: false,
    })
}

/// The login of a tab whose connection is `conn`. The password is the saved entry's as it is now
/// (`conn` may hold one sealed with an older master password); everything else is the tab's own,
/// because its command was built from it. RDP and VNC get a new command with it: the address of
/// their gateway is only there.
pub fn tab_login(
    cfg: &Value,
    conn: &Value,
    key: Option<&Secret>,
    sizes: StartSizes,
) -> Result<TabLogin, Stop> {
    tab_login_as(cfg, conn, None, key, sizes)
}

/// The user an SSH command for `entry` logs in as: its own, or its named credential's, exactly as
/// `build_conn_command` resolves it now. `None` for any other protocol.
pub fn ssh_user_of_entry(cfg: &Value, entry: &Value) -> Option<String> {
    (connection_protocol(entry) == PROTOCOL_SSH && entry.get("command").is_none())
        .then(|| ssh_user_of(cfg, entry))
}

fn ssh_user_of(cfg: &Value, entry: &Value) -> String {
    let applied = termigator_core::credentials::apply_credential(entry, seq(cfg, "credentials"));
    text(&applied, "user")
}

/// `json` (a plan) with `sshUser`, the user its command was built for, when there is one.
pub(super) fn with_ssh_user(mut json: J, user: Option<String>) -> J {
    if let (Some(user), Some(map)) = (user, json.as_object_mut()) {
        map.insert("sshUser".to_owned(), J::String(user));
    }
    json
}

/// [`tab_login`] for a tab that knows the user its command was built with (`origin`).
pub fn tab_login_as(
    cfg: &Value,
    conn: &Value,
    origin: Option<&str>,
    key: Option<&Secret>,
    sizes: StartSizes,
) -> Result<TabLogin, Stop> {
    let proto = connection_protocol(conn);
    if proto == PROTOCOL_SSH {
        refuse_changed_ssh_user(cfg, conn, origin)?;
    }
    let revealed = reveal_current(cfg, conn, key).map_err(|e| cannot_open(cfg, key, &e))?;
    if proto == PROTOCOL_SSH {
        let mut env = secret_pairs(ssh_session_env(conn));
        env.extend(terminal_password_env(&revealed)?);
        return Ok(TabLogin {
            env,
            ..TabLogin::default()
        });
    }
    if proto != PROTOCOL_RDP && proto != PROTOCOL_VNC {
        return Ok(TabLogin::default());
    }
    match open_connection(cfg, &revealed, proto, key, None, sizes)? {
        Plan::Open { error, .. } if !error.is_empty() => Err(Stop {
            text: error,
            locked: false,
        }),
        Plan::Open { inner, env, .. } => Ok(TabLogin {
            env,
            inner: Some(inner),
            ..TabLogin::default()
        }),
        Plan::Rdp {
            password, settings, ..
        } => Ok(TabLogin {
            password,
            rdp: Some(settings),
            ..TabLogin::default()
        }),
        Plan::Stop(stop) => Err(stop),
        Plan::Files => Ok(TabLogin::default()),
    }
}

/// The plan of an RDP tab on Windows ([`Plan::Rdp`]); a setting the control cannot take is
/// shown like a command that cannot be built (an empty `Open` with its error). `revealed`: the
/// entry with its password decrypted.
pub fn embedded_rdp_plan(revealed: &Value) -> Plan {
    let password = text(revealed, "password");
    match embedded_rdp(revealed, !password.is_empty()) {
        Ok(settings) => Plan::Rdp {
            title: entry_label(revealed),
            settings,
            password: (!password.is_empty()).then(|| Secret::new(password.into_bytes())),
        },
        Err(error) => Plan::Open {
            inner: String::new(),
            title: entry_label(revealed),
            mode: TERMINAL_EMBEDDED,
            error,
            env: Vec::new(),
            notice: None,
            conn: true,
            distro: false,
        },
    }
}

/// Non-secret pairs in the type of the secret ones, for one env list.
fn secret_pairs(env: Vec<(String, String)>) -> Vec<(String, Secret)> {
    env.into_iter()
        .map(|(k, v)| (k, Secret::new(v.into_bytes())))
        .collect()
}

/// `{"KEY": "value"}`; a later key wins.
/// shortcut: the password leaves zeroizing memory here (JSON, QString, QML), upgrade if QML
/// stops carrying the env and the spawn takes it from Rust directly.
pub(super) fn env_json(env: &[(String, Secret)]) -> J {
    J::Object(
        env.iter()
            .map(|(k, v)| (k.clone(), json!(String::from_utf8_lossy(v.expose()))))
            .collect(),
    )
}

pub(super) fn plan_json(plan: &Plan, recent: bool) -> J {
    match plan {
        Plan::Files => json!({"files": true}),
        Plan::Stop(Stop { text, locked }) => json!({"stop": text, "locked": locked}),
        Plan::Open {
            inner,
            title,
            mode,
            error,
            env,
            notice,
            conn,
            distro,
        } => json!({"inner": inner, "title": title, "mode": mode, "error": error,
                    "env": env_json(env), "notice": notice, "conn": conn, "distro": distro,
                    "recent": recent}),
        Plan::Rdp {
            title,
            settings,
            password,
        } => json!({"title": title, "recent": recent, "rdp": embedded_rdp_json(settings),
                    "password": password.as_ref().map(|p| String::from_utf8_lossy(p.expose()).into_owned())}),
    }
}

/// What `tab_login` hands QML: `{env, inner, password}` or `{stop, locked}`.
pub fn tab_login_json(login: &Result<TabLogin, Stop>) -> J {
    match login {
        Ok(l) => json!({"env": env_json(&l.env), "inner": l.inner,
            "password": l.password.as_ref().map(|p| String::from_utf8_lossy(p.expose())),
            "rdp": l.rdp.as_ref().map(embedded_rdp_json)}),
        Err(Stop { text, locked }) => json!({"stop": text, "locked": locked}),
    }
}

/// [`EmbeddedRdp`] for `RdpSession.open` (rdp_native.h): the names of the control's settings.
fn embedded_rdp_json(s: &EmbeddedRdp) -> J {
    json!({
        "server": s.server,
        "port": s.port,
        "user": s.user,
        "domain": s.domain,
        "fixedWidth": s.fixed_size.map_or(0, |(w, _)| w),
        "fixedHeight": s.fixed_size.map_or(0, |(_, h)| h),
        "clipboard": s.clipboard,
        "sound": s.sound,
        "microphone": s.microphone,
        "gateway": s.gateway,
        "gatewayUser": s.gateway_user,
        "gatewayDomain": s.gateway_domain,
    })
}

/// A restored SSH tab whose sealed password cannot be revealed because the vault is locked: the
/// restore asks for the master password first.
pub fn reopen_locked(cfg: &Value, entry: &Value, key: Option<&Secret>) -> bool {
    connection_protocol(entry) == PROTOCOL_SSH && reveal(cfg, entry, key).is_err_and(|s| s.locked)
}

/// For a restored connection: its command and environment, `None`
/// when it cannot be built. A password that cannot be revealed now (vault locked) is left out,
/// as when the user cancels the unlock prompt.
pub fn reopen_plan(
    cfg: &Value,
    entry: &Value,
    key: Option<&Secret>,
) -> Option<(String, Vec<(String, Secret)>)> {
    if client_missing_for(cfg, entry, connection_protocol(entry)).is_some() {
        return None;
    }
    // Windows: an RDP tab is the control or mstsc, never a command line to run again.
    if cfg!(windows) && connection_protocol(entry) == PROTOCOL_RDP {
        return None;
    }
    let cmd = build_conn_command(cfg, entry)
        .ok()
        .filter(|c| !c.is_empty())?;
    let mut env = Vec::new();
    if connection_protocol(entry) == PROTOCOL_SSH
        && let Ok(revealed) = reveal(cfg, entry, key)
    {
        env = secret_pairs(ssh_session_env(entry));
        env.extend(terminal_password_env(&revealed).unwrap_or_default());
    }
    Some((cmd, env))
}

/// What a quick-connect target opens.
#[derive(Debug, Clone, PartialEq)]
pub enum Quick {
    /// A saved entry of that name (`_open_connection_at`).
    Entry(Value),
    Error(String),
    /// An unsaved SSH session.
    Open {
        inner: String,
        title: String,
        mode: &'static str,
        conn: Value,
    },
}

/// Quick connect: a saved entry's name, or the `user@host[:port]` of a saved SSH entry, opens that
/// entry ([`quick_match`]); any other `user@host[:port]` an unsaved SSH session.
pub fn quick_plan(cfg: &Value, text: &str) -> Quick {
    let target = strip_space(text);
    match quick_match(cfg, target) {
        QuickMatch::Entry(entry) => return Quick::Entry(entry),
        QuickMatch::Several(names) => {
            return Quick::Error(format!(
                "Several saved entries are named {target}. Use one of: {}.",
                names.join("; ")
            ));
        }
        QuickMatch::None => {}
    }
    let t = match parse_quick_ssh_target(target) {
        Ok(t) if !t.user.is_empty() && !t.host.is_empty() => t,
        Ok(_) => return Quick::Error("Invalid target.".to_owned()),
        Err(e) => return Quick::Error(e),
    };
    let s = |x: &str| Value::Str(x.to_owned());
    let conn = Value::Map(vec![
        (s("label"), s(&format!("{}@{}", t.user, t.host))),
        (s("host"), s(&t.host)),
        (s("user"), s(&t.user)),
        (
            s("port"),
            t.port.map_or(Value::Null, |p| Value::Int(p.into())),
        ),
        (s("terminal"), s(default_terminal_from_cfg(cfg))),
    ]);
    // As for a saved entry, so the shell reports its folder (Preferences → Terminal).
    match build_conn_command(cfg, &conn) {
        Err(e) => Quick::Error(e),
        Ok(inner) => Quick::Open {
            inner,
            title: format!("SSH {}@{}", t.user, t.host),
            mode: terminal_mode_for_entry(Some(&conn), cfg),
            conn,
        },
    }
}

/// What `quick_plan` hands QML: `{entry}`, `{error}` or `{inner, title, mode, conn}`.
pub fn quick_json(q: &Quick) -> J {
    match q {
        Quick::Entry(e) => json!({"entry": e.to_json()}),
        Quick::Error(e) => json!({"error": e}),
        Quick::Open {
            inner,
            title,
            mode,
            conn,
        } => json!({"inner": inner, "title": title, "mode": mode, "conn": conn.to_json()}),
    }
}

/// What `reopen_plan` hands QML for a tab it can reopen (`{}` when it drops the tab).
pub fn reopen_json(inner: &str, env: &[(String, Secret)], locked: bool) -> J {
    json!({"inner": inner, "env": env_json(env), "locked": locked})
}

/// What `local_shell` hands QML.
pub fn local_shell_json(inner: &str, title: &str, mode: &str) -> J {
    json!({"inner": inner, "title": title, "mode": mode})
}

pub fn restore_json(tabs: &[RestoreTab]) -> J {
    let list: Vec<J> = tabs
        .iter()
        .map(|t| {
            let mut o =
                json!({"tab": t.tab, "pane": t.pane, "title": t.title, "detached": t.detached});
            match &t.source {
                RestoreSource::Inner(inner) => o["inner"] = json!(inner),
                RestoreSource::Connection { entry, matched } => {
                    o["entry"] = entry.to_json();
                    o["matched"] = json!(matched);
                }
            }
            if let Some(workload) = &t.workload {
                o["workload"] = workload.to_json();
            }
            o
        })
        .collect();
    J::Array(list)
}
