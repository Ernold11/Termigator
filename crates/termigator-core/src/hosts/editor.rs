//! The connection editors' logic, without Qt: `EditorBackend`'s invokables
//! (`termigator/src/editors_qobj.rs`) are thin conversions over this module.
//!
//! [`prepare`] is what the fields of a dialog show for an entry and [`build`] makes the entry or
//! favorite (the form laid over the *original* entry, so keys the dialog does not own survive,
//! and keys come out in insertion order). The form travels as JSON between QML and Rust; the
//! entry as `Value::to_json()`.

use serde_json::{Value as J, json};

use crate::config::doc::Value;
use crate::config::environments;
use crate::config::groups::normalize_group_path;
use crate::config::model::{
    PROTOCOL_SSH, connection_protocol, strip_space, terminal_mode_for_entry, truthy, value_int,
    value_str,
};
use crate::connectivity::ProbeReport;
use crate::hosttree::{TOP_LEVEL, all_group_names, environment_of};
use crate::proto::rdp::{RDP_DEFAULT_PORT, RDP_DIALOG_MANAGED_KEYS};
use crate::proto::serial::{BAUD_RATES, serial_access_problem};
use crate::proto::ssh::{
    DynamicForwardError, SSH_DIALOG_MANAGED_KEYS, dynamic_forward_bind, format_proxy_jump_for_ui,
    forward_spec_error, forward_specs_from_yaml, proxy_jump_parts, validate_jump_hop,
};
use crate::proto::telnet::TELNET_DEFAULT_PORT;
use crate::proto::vnc::VNC_DEFAULT_PORT;
use crate::shell;
use crate::vault::is_sealed;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ssh,
    Rdp,
    Vnc,
    Telnet,
    Serial,
    Favorite,
}

impl Kind {
    pub fn parse(name: &str) -> Option<Kind> {
        Some(match name {
            "ssh" => Kind::Ssh,
            "rdp" => Kind::Rdp,
            "vnc" => Kind::Vnc,
            "telnet" => Kind::Telnet,
            "serial" => Kind::Serial,
            "favorite" => Kind::Favorite,
            _ => return None,
        })
    }

    fn noun(self) -> &'static str {
        match self {
            Kind::Ssh => "SSH connection",
            Kind::Rdp => "RDP connection",
            Kind::Vnc => "VNC connection",
            Kind::Telnet => "Telnet connection",
            Kind::Serial => "serial connection",
            Kind::Favorite => "favorite command",
        }
    }
}

/// The entry a dialog was handed as JSON; an empty one counts as a new one. The adapter parses
/// the payload (and logs a bad one), this only takes the shape.
pub fn entry_from_json(j: &J) -> Option<Value> {
    let v = Value::from_json(j);
    (matches!(v, Value::Map(_)) && truthy(&v)).then_some(v)
}

pub fn report_json(r: &ProbeReport) -> J {
    json!({
        "ok": r.ok,
        "warn": r.doubtful(),
        "summary": r.summary,
        "via_note": r.via_note,
        "endpoint": r.endpoint(),
        "steps": r.steps.iter().map(|s| json!({
            "name": s.name, "ok": s.ok, "detail": s.detail, "ms": s.ms,
        })).collect::<Vec<_>>(),
    })
}

/// The report a probe answers with when its worker thread cannot start (P4-5): the dialog
/// must not wait forever, so the failure is the summary.
pub fn thread_failure_report(e: &std::io::Error) -> ProbeReport {
    ProbeReport {
        ok: false,
        host: String::new(),
        port: 0,
        protocol: "",
        steps: Vec::new(),
        summary: format!("Could not start a thread: {e}"),
        via_note: String::new(),
    }
}

/// The warning under the SSH key field: the file looks like a public key or a PuTTY `.ppk`.
pub fn key_problem(path: &str) -> String {
    let conn = Value::Map(vec![(
        Value::Str("identity_file".to_owned()),
        Value::Str(path.to_owned()),
    )]);
    let home = crate::proto::ssh::Env::system().home;
    crate::proto::ssh::identity_warning(&conn, home.as_deref()).unwrap_or_default()
}

/// The warning under the SSH user field ("" = fine or empty): what would stop the connection
/// later (spaces, control characters such as a `\a` a quoted YAML value turned into BEL, a
/// leading `-`), said while the user types.
pub fn user_problem(user: &str) -> String {
    let user = strip_space(user);
    if user.is_empty() {
        return String::new();
    }
    crate::proto::ssh::ssh_target_guard(user, "host").unwrap_or_default()
}

/// The warnings under the SSH routing fields ("" = fine or empty).
pub fn jump_problem(text: &str) -> String {
    proxy_jump_parts(text)
        .find_map(|hop| validate_jump_hop(hop).err())
        .unwrap_or_default()
}

pub fn forwards_problem(text: &str) -> String {
    form_lines(text)
        .find_map(forward_spec_error)
        .unwrap_or_default()
}

pub fn socks_problem(text: &str) -> String {
    match dynamic_forward_bind(text) {
        Ok(_) => String::new(),
        Err(DynamicForwardError::Port) => "Port must be 1–65535.".to_owned(),
        Err(DynamicForwardError::Spec(err)) => err,
    }
}

/// A key path with `~` expanded ("" when blank).
pub fn key_path(path: &str) -> String {
    let path = path.trim();
    if path.is_empty() {
        return String::new();
    }
    crate::proto::ssh::expand_user(path, crate::proto::ssh::Env::system().home.as_deref())
}

/// [`key_problem`] plus "not found", for the keys used without a terminal to read ssh's own
/// error in (the jump host key, a tunnel's key).
pub fn key_file_problem(path: &str) -> String {
    let full = key_path(path);
    if full.is_empty() {
        return String::new();
    }
    if !std::path::Path::new(&full).is_file() {
        return format!("SSH key file not found: {full}");
    }
    key_problem(path.trim())
}

/// Whether the key file is protected by a passphrase.
pub fn key_locked(path: &str) -> bool {
    let full = key_path(path);
    !full.is_empty() && crate::proto::ssh_keys::key_needs_passphrase(std::path::Path::new(&full))
}

/// `serial_access_problem` for a device path (`SerialConnectionDialog._update_hint`).
pub fn serial_problem(device: &str) -> String {
    let dev = strip_space(device);
    if dev.starts_with('/') {
        serial_access_problem(dev).unwrap_or_default()
    } else {
        String::new()
    }
}

// -- an insertion-ordered dict -----------------------------------------------------------

/// `dict(initial)`: assignment keeps the position of an existing key, a new or popped-and-set key
/// goes last.
struct Dict(Vec<(Value, Value)>);

impl Dict {
    fn from_entry(entry: Option<&Value>) -> Dict {
        match entry {
            Some(Value::Map(pairs)) => Dict(pairs.clone()),
            _ => Dict(Vec::new()),
        }
    }

    fn pop(&mut self, key: &str) {
        self.0
            .retain(|(k, _)| !matches!(k, Value::Str(s) if s == key));
    }

    fn set(&mut self, key: &str, value: Value) {
        match self
            .0
            .iter_mut()
            .find(|(k, _)| matches!(k, Value::Str(s) if s == key))
        {
            Some(slot) => slot.1 = value,
            None => self.0.push((Value::Str(key.to_owned()), value)),
        }
    }

    fn set_str(&mut self, key: &str, value: &str) {
        self.set(key, Value::Str(value.to_owned()));
    }

    fn pop_managed(&mut self, keys: &[&str], keep: &[&str]) {
        for k in keys.iter().filter(|k| !keep.contains(k)) {
            self.pop(k);
        }
    }

    fn into_value(self) -> Value {
        Value::Map(self.0)
    }
}

// -- reading the entry (the dialogs' `__init__`) -----------------------------------------------

/// A stored 0–9 level for the dialog's spin box, -1 when unset or not a level.
fn vnc_level(entry: Option<&Value>, key: &str) -> i64 {
    entry
        .and_then(|e| e.get(key))
        .and_then(value_int)
        .filter(|n| (0..=9).contains(n))
        .unwrap_or(-1)
}

/// `str(entry.get(key) or "")`.
fn sx(entry: Option<&Value>, key: &str) -> String {
    entry
        .and_then(|e| e.get(key))
        .filter(|v| truthy(v))
        .map(value_str)
        .unwrap_or_default()
}

/// `entry.get(key) is True`.
fn is_true(entry: Option<&Value>, key: &str) -> bool {
    matches!(entry.and_then(|e| e.get(key)), Some(Value::Bool(true)))
}

/// The port field: a stored port that `int()` accepts, clamped like a QSpinBox, else `default`.
fn port_of(entry: Option<&Value>, default: i64) -> i64 {
    let Some(p) = entry
        .and_then(|e| e.get("port"))
        .filter(|p| !matches!(p, Value::Null) && !strip_space(&value_str(p)).is_empty())
    else {
        return default;
    };
    value_int(p).map_or(default, |v| v.clamp(1, 65535))
}

/// Extra arguments: a list is shown shell-joined, anything else as its text.
fn args_text(entry: Option<&Value>, key: &str) -> String {
    match entry.and_then(|e| e.get(key)) {
        None | Some(Value::Null) => String::new(),
        Some(Value::Seq(items)) => shell::join(&items.iter().map(value_str).collect::<Vec<_>>()),
        Some(v) => value_str(v),
    }
}

/// The folder shown: the entry's own (stripped) or the folder the editor was opened for.
fn group_of_entry(entry: Option<&Value>, default_group: &str) -> String {
    let own = strip_space(&sx(entry, "group")).to_owned();
    if own.is_empty() {
        default_group.to_owned()
    } else {
        own
    }
}

/// `-J` text, tags and the other SSH-only fields.
fn dynamic_text(entry: Option<&Value>) -> String {
    match entry.and_then(|e| e.get("dynamic_forward")) {
        None | Some(Value::Null | Value::Bool(_)) => String::new(),
        Some(v) => {
            let text = value_str(v);
            let t = strip_space(&text);
            if t.is_empty() || matches!(t.to_lowercase().as_str(), "none" | "false" | "no") {
                String::new()
            } else {
                t.to_owned()
            }
        }
    }
}

fn tags_text(entry: Option<&Value>) -> String {
    match entry.and_then(|e| e.get("tags")) {
        Some(Value::Seq(items)) => items
            .iter()
            .map(value_str)
            .filter(|t| !strip_space(t).is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        Some(v) if truthy(v) => value_str(v),
        _ => String::new(),
    }
}

/// The select the stored value maps to: "" (default), "on" or "off".
fn keepalive_of(entry: Option<&Value>) -> &'static str {
    match entry.and_then(|e| e.get("ssh_keepalive")) {
        Some(Value::Bool(true)) => "on",
        Some(Value::Bool(false)) => "off",
        _ => "",
    }
}

fn strict_host_of(entry: Option<&Value>) -> String {
    match entry.and_then(|e| e.get("strict_host_key_checking")) {
        None | Some(Value::Null) => String::new(),
        Some(v) => {
            let t = strip_space(&value_str(v)).to_owned();
            if STRICT_HOST.contains(&t.as_str()) {
                t
            } else {
                String::new()
            }
        }
    }
}

const STRICT_HOST: [&str; 5] = ["accept-new", "yes", "no", "ask", "off"];

/// What each dialog shows for `entry` (None = a new entry), plus the lists its combos offer.
pub fn prepare(
    cfg: &Value,
    kind: Kind,
    entry: Option<&Value>,
    default_group: &str,
    devices: &[String],
) -> J {
    let e = entry;
    let terminal = terminal_mode_for_entry(e, cfg);
    let group = group_of_entry(e, default_group);
    let sealed = e.and_then(|x| x.get("password")).is_some_and(is_sealed);
    // A typed password is stored in plain text without a master password: the dialog says so.
    let vault_on = cfg.get("vault").is_some_and(crate::vault::is_configured);
    let common = |port_default: i64| {
        json!({
            "label": sx(e, "label"), "host": sx(e, "host"), "user": sx(e, "user"),
            "port": port_of(e, port_default), "group": group, "terminal": terminal,
        })
    };
    let form = match kind {
        Kind::Ssh => {
            let mut f = common(22);
            merge(
                &mut f,
                json!({
                    "password": password_text(e), "passwordSealed": sealed, "vaultOn": vault_on,
                    "credential": sx(e, "credential"),
                    "identityFile": sx(e, "identity_file"), "extra": args_text(e, "extra_ssh_args"),
                    "tags": tags_text(e), "useMosh": is_true(e, "use_mosh"),
                    "autoReconnect": is_true(e, "auto_reconnect"),
                    "proxyJump": e.map(format_proxy_jump_for_ui).unwrap_or_default(),
                    "jumpIdentityFile": sx(e, "jump_identity_file"),
                    "forwardAgent": is_true(e, "forward_agent"),
                    "x11": if is_true(e, "x11_forwarding") {
                        if is_true(e, "x11_trusted") { "y" } else { "x" }
                    } else { "" },
                    "localFwd": forward_specs_from_yaml(e.and_then(|x| x.get("local_forwards"))).join("\n"),
                    "remoteFwd": forward_specs_from_yaml(e.and_then(|x| x.get("remote_forwards"))).join("\n"),
                    "dynamic": dynamic_text(e), "remoteCmd": sx(e, "remote_command"),
                    "strictHost": strict_host_of(e),
                    "filesOnly": is_true(e, "files_only"), "compression": is_true(e, "compression"),
                    "requestTty": is_true(e, "request_tty"), "keepalive": keepalive_of(e),
                    "locale": sx(e, "remote_locale"), "fontFamily": sx(e, "font_family"),
                    "fontSize": font_size_of(e), "colorScheme": sx(e, "color_scheme"),
                    "startup": sx(e, "startup_commands"),
                    "filesSwitch": sx(e, crate::remote::as_user::FIELD),
                }),
            );
            f
        }
        Kind::Rdp => {
            let mut f = common(RDP_DEFAULT_PORT);
            merge(
                &mut f,
                json!({
                    "password": password_text(e), "passwordSealed": sealed, "vaultOn": vault_on,
                    "credential": sx(e, "credential"), "domain": sx(e, "domain"),
                    "sshGateway": sx(e, "ssh_gateway"),
                    "clipboard": !matches!(e.and_then(|x| x.get("clipboard")), Some(Value::Bool(false))),
                    "inTab": !matches!(e.and_then(|x| x.get("rdp_in_tab")), Some(Value::Bool(false))),
                    "sound": is_true(e, "sound"), "microphone": is_true(e, "microphone"),
                    "homeDrive": is_true(e, "home_drive"), "multimon": is_true(e, "multimon"),
                    // New: on (the desktop follows the window); saved ones keep what they have.
                    "dynamicRes": e.is_none() || is_true(e, "dynamic_resolution"),
                    "folders": shared_folders_text(e), "gateway": sx(e, "gateway"),
                    "gwUser": sx(e, "gateway_user"), "gwDomain": sx(e, "gateway_domain"),
                    "fullscreen": is_true(e, "fullscreen"),
                    "resolution": strip_space(&sx(e, "resolution")),
                    "extra": args_text(e, "extra_rdp_args"),
                }),
            );
            f
        }
        Kind::Vnc => {
            let mut f = common(VNC_DEFAULT_PORT);
            merge(
                &mut f,
                json!({"sshGateway": sx(e, "ssh_gateway"), "extra": args_text(e, "extra_vnc_args"),
                    "viewer": strip_space(&sx(e, "vnc_client")),
                    "quality": vnc_level(e, "vnc_quality"),
                    "compression": vnc_level(e, "vnc_compression"),
                    "colors": strip_space(&sx(e, "vnc_colors")),
                    "fullscreen": is_true(e, "vnc_fullscreen"),
                    "viewOnly": is_true(e, "vnc_view_only"),
                    "keepRemoteSize": is_true(e, "vnc_keep_remote_size"),
                    "settingsViewer": strip_space(&sx(cfg.get("launch"), "vnc_client"))}),
            );
            f
        }
        Kind::Telnet => {
            // Telnet reads `int(port or 23)` rather than the guarded spin-box load.
            let port = e
                .and_then(|x| x.get("port"))
                .filter(|p| truthy(p))
                .and_then(value_int)
                .map_or(TELNET_DEFAULT_PORT, |v| v.clamp(1, 65535));
            json!({
                "label": sx(e, "label"), "host": sx(e, "host"), "port": port,
                "user": sx(e, "user"), "group": group, "terminal": terminal,
            })
        }
        Kind::Serial => {
            let device = {
                let own = sx(e, "device");
                if own.is_empty() {
                    devices.first().cloned().unwrap_or_default()
                } else {
                    own
                }
            };
            let or = |key: &str, default: &str| {
                let v = sx(e, key);
                if v.is_empty() { default.to_owned() } else { v }
            };
            // A fixed list ignores a value it does not offer and stays on its first item.
            let pick = |key: &str, items: &[&str]| {
                let v = sx(e, key);
                items
                    .iter()
                    .find(|i| **i == v)
                    .unwrap_or(&items[0])
                    .to_string()
            };
            json!({
                "label": sx(e, "label"), "device": device, "baud": or("baud", "115200"),
                "dataBits": pick("data_bits", &["8", "7", "6", "5"]),
                "parity": pick("parity", &["none", "even", "odd"]),
                "stopBits": pick("stop_bits", &["1", "2"]),
                "flow": pick("flow", &["none", "hardware", "software"]),
                "group": group, "terminal": terminal,
            })
        }
        Kind::Favorite => json!({
            "label": sx(e, "label"), "command": sx(e, "command"), "group": group,
            "terminal": terminal,
        }),
    };
    let mut form = form;
    if let Some(e) = entry {
        let own = environment_of(e);
        let own = environments::canonical_id(cfg, &own).unwrap_or(own);
        merge(&mut form, json!({ "environment": own }));
    }
    json!({
        "title": format!("{} {}", if entry.is_some() { "Edit" } else { "Add" }, kind.noun()),
        "isNew": entry.is_none(),
        "form": form,
        "groups": group_choices(cfg),
        "gateways": ssh_entry_labels(cfg),
        "credentials": credential_choices(cfg),
        "devices": devices,
        "baudRates": BAUD_RATES,
        "environments": environments::to_json(&environments::list(cfg)),
    })
}

fn merge(into: &mut J, more: J) {
    if let (J::Object(a), J::Object(b)) = (into, more) {
        a.extend(b);
    }
}

/// `_fill_password_field`: an encrypted token never goes into the field.
fn password_text(entry: Option<&Value>) -> String {
    match entry.and_then(|e| e.get("password")) {
        Some(v) if is_sealed(v) => String::new(),
        _ => sx(entry, "password"),
    }
}

fn font_size_of(entry: Option<&Value>) -> i64 {
    entry
        .and_then(|e| e.get("font_size"))
        .filter(|v| truthy(v))
        .and_then(value_int)
        .map_or(0, |v| v.clamp(0, 72))
}

fn shared_folders_text(entry: Option<&Value>) -> String {
    match entry.and_then(|e| e.get("shared_folders")) {
        Some(Value::Seq(items)) => items.iter().map(value_str).collect::<Vec<_>>().join("\n"),
        _ => sx(entry, "shared_folders"),
    }
}

/// `_make_group_combo`: the typed-or-picked folder choices, without blanks and repeats.
fn group_choices(cfg: &Value) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for g in all_group_names(cfg) {
        let g = strip_space(&g).to_owned();
        if !g.is_empty() && !seen.contains(&g) {
            seen.push(g);
        }
    }
    seen
}

/// `_ssh_entry_labels`: labels of SSH entries, the choices for an SSH gateway.
pub fn ssh_entry_labels(cfg: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // Membership in a set: a scan of `out` is quadratic with thousands of hosts.
    let mut seen = std::collections::HashSet::new();
    if let Some(Value::Seq(conns)) = cfg.get("connections") {
        for c in conns {
            if !matches!(c, Value::Map(_)) || connection_protocol(c) != PROTOCOL_SSH {
                continue;
            }
            let label = strip_space(&sx(Some(c), "label")).to_owned();
            if !label.is_empty() && seen.insert(label.clone()) {
                out.push(label);
            }
        }
    }
    out
}

/// The credential combo's choices: `[{name, label, user, domain}]` (named dicts only).
fn credential_choices(cfg: &Value) -> Vec<J> {
    let Some(Value::Seq(items)) = cfg.get("credentials") else {
        return Vec::new();
    };
    items
        .iter()
        .filter(|c| matches!(c, Value::Map(_)) && c.get("name").is_some_and(truthy))
        .map(|c| {
            let name = sx(Some(c), "name");
            let user = sx(Some(c), "user");
            let shown = if user.is_empty() {
                "no user"
            } else {
                user.as_str()
            };
            json!({
                "name": name, "label": format!("{name}  ({shown})"),
                "user": user, "domain": sx(Some(c), "domain"),
            })
        })
        .collect()
}

// -- the form (`connection_dict`) --------------------------------------------------------------

fn fs(form: &J, key: &str) -> String {
    match form.get(key) {
        Some(J::String(s)) => s.clone(),
        Some(J::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn ft(form: &J, key: &str) -> String {
    strip_space(&fs(form, key)).to_owned()
}

fn fb(form: &J, key: &str) -> bool {
    form.get(key).and_then(J::as_bool).unwrap_or(false)
}

fn fi(form: &J, key: &str, default: i64) -> i64 {
    form.get(key).and_then(J::as_i64).unwrap_or(default)
}

/// The VNC viewers for the dialog: what each one is called and which options it takes.
pub fn vnc_viewers_json(viewers: &[crate::proto::vnc_viewer::VncViewer]) -> J {
    use crate::proto::vnc_viewer::{VncKind, VncOption};
    let name = |o: VncOption| match o {
        VncOption::Quality => "quality",
        VncOption::Compression => "compression",
        VncOption::Colors => "colors",
        VncOption::Fullscreen => "fullscreen",
        VncOption::ViewOnly => "viewOnly",
        VncOption::KeepRemoteSize => "keepRemoteSize",
    };
    J::Array(
        viewers
            .iter()
            .map(|v| {
                let label = if v.kind == VncKind::ScreenSharing {
                    v.kind.label().to_owned()
                } else {
                    format!("{} — {}", v.kind.label(), v.program)
                };
                json!({
                    "program": v.program,
                    "label": label,
                    "kind": format!("{:?}", v.kind),
                    "options": VncOption::ALL.iter().filter(|o| v.kind.supports(**o)).map(|o| name(*o)).collect::<Vec<_>>(),
                    "colors": v.kind.colors(),
                })
            })
            .collect(),
    )
}

/// The VNC viewer and display options; a default (empty, -1, unticked) stores nothing.
fn store_vnc_display(out: &mut Dict, form: &J) {
    if !ft(form, "viewer").is_empty() {
        out.set_str("vnc_client", &ft(form, "viewer"));
    }
    for (field, key) in [
        ("quality", "vnc_quality"),
        ("compression", "vnc_compression"),
    ] {
        let n = fi(form, field, -1);
        if (0..=9).contains(&n) {
            out.set(key, Value::Int(n));
        }
    }
    if !ft(form, "colors").is_empty() {
        out.set_str("vnc_colors", &ft(form, "colors"));
    }
    for (field, key) in [
        ("fullscreen", "vnc_fullscreen"),
        ("viewOnly", "vnc_view_only"),
        ("keepRemoteSize", "vnc_keep_remote_size"),
    ] {
        if fb(form, field) {
            out.set(key, Value::Bool(true));
        }
    }
}

fn form_lines(text: &str) -> impl Iterator<Item = &str> {
    text.split(['\n', '\r'])
        .map(strip_space)
        .filter(|l| !l.is_empty())
}

fn lines_of(text: &str) -> Vec<Value> {
    form_lines(text).map(|l| Value::Str(l.to_owned())).collect()
}

/// `shlex.split`, or the raw text when it has an unbalanced quote.
fn split_args(raw: &str) -> Value {
    match shell::split(raw) {
        Ok(parts) => Value::Seq(parts.into_iter().map(Value::Str).collect()),
        Err(_) => Value::Str(raw.to_owned()),
    }
}

/// `int(text)`, or the text itself when it is not an integer.
fn int_or_text(text: String) -> Value {
    match value_int(&Value::Str(text.clone())) {
        Some(i) => Value::Int(i),
        None => Value::Str(text),
    }
}

/// The dialog's folder. Typing the pickers' top choice must not create a folder of that name;
/// an entry already in an old one stays there.
fn form_group(initial: Option<&Value>, form: &J) -> String {
    let group = normalize_group_path(&fs(form, "group"));
    let old = || normalize_group_path(&sx(initial, "group"));
    if group == TOP_LEVEL && old() != TOP_LEVEL {
        String::new()
    } else {
        group
    }
}

/// Folder (canonical path), terminal; shared by every dialog.
fn store_group(out: &mut Dict, initial: Option<&Value>, form: &J) {
    let group = form_group(initial, form);
    if group.is_empty() {
        out.pop("group");
    } else {
        out.set_str("group", &group);
    }
    // Only a dialog with the Environment field sends it; the others keep the entry's.
    if form.get("environment").is_some() {
        let env = fs(form, "environment");
        if env.is_empty() {
            out.pop("environment");
        } else {
            out.set_str("environment", &env);
        }
    }
}

fn store_port(out: &mut Dict, form: &J, default: i64) {
    let port = fi(form, "port", default);
    out.set(
        "port",
        if port == default {
            Value::Null
        } else {
            Value::Int(port)
        },
    );
}

/// The password to store, or None to drop it. A typed one wins; an encrypted one stays while
/// the field is empty unless "Remove the saved password" is ticked.
fn resolve_password(form: &J, initial: Option<&Value>) -> Option<String> {
    let typed = fs(form, "password");
    if !typed.is_empty() {
        return Some(typed);
    }
    let stored = initial.and_then(|e| e.get("password"));
    match stored {
        Some(v) if is_sealed(v) && !fb(form, "forgetPassword") => Some(value_str(v)),
        _ => None,
    }
}

/// `credential` and `password` after everything else.
fn store_login(out: &mut Dict, form: &J, initial: Option<&Value>) {
    let pwd = resolve_password(form, initial);
    let credential = fs(form, "credential");
    if !credential.is_empty() {
        out.set_str("credential", &credential);
        out.pop("password");
    } else {
        out.pop("credential");
        match pwd {
            Some(p) if !p.is_empty() => out.set_str("password", &p),
            _ => out.pop("password"),
        }
    }
}

/// The entry the dialog of `kind` stores for `form`, laid over `initial`; None only for a favorite
/// without its label or command.
pub fn build(kind: Kind, initial: Option<&Value>, form: &J) -> Option<Value> {
    let mut out = Dict::from_entry(initial);
    match kind {
        Kind::Ssh => build_ssh(&mut out, initial, form),
        Kind::Rdp => build_rdp(&mut out, initial, form),
        Kind::Vnc => {
            out.pop_managed(
                &[
                    "label",
                    "protocol",
                    "host",
                    "port",
                    "extra_vnc_args",
                    "terminal",
                    "group",
                    "password",
                    "ssh_gateway",
                    "vnc_client",
                    "vnc_quality",
                    "vnc_compression",
                    "vnc_colors",
                    "vnc_fullscreen",
                    "vnc_view_only",
                    "vnc_keep_remote_size",
                ],
                &[],
            );
            out.set_str("protocol", "vnc");
            out.set_str("label", &ft(form, "label"));
            out.set_str("host", &ft(form, "host"));
            store_port(&mut out, form, VNC_DEFAULT_PORT);
            let extra = ft(form, "extra");
            if !extra.is_empty() {
                out.set("extra_vnc_args", split_args(&extra));
            }
            store_group(&mut out, initial, form);
            out.set_str("terminal", &fs(form, "terminal"));
            if !fs(form, "sshGateway").is_empty() {
                out.set_str("ssh_gateway", &fs(form, "sshGateway"));
            }
            store_vnc_display(&mut out, form);
        }
        Kind::Telnet => {
            out.pop_managed(
                &[
                    "label", "protocol", "host", "port", "user", "terminal", "group", "password",
                ],
                &[],
            );
            out.set_str("protocol", "telnet");
            out.set_str("host", &ft(form, "host"));
            let port = fi(form, "port", TELNET_DEFAULT_PORT);
            if port != TELNET_DEFAULT_PORT {
                out.set("port", Value::Int(port));
            }
            if !ft(form, "user").is_empty() {
                out.set_str("user", &ft(form, "user"));
            }
            store_common(&mut out, initial, form);
        }
        Kind::Serial => {
            out.pop_managed(
                &[
                    "label",
                    "protocol",
                    "device",
                    "baud",
                    "data_bits",
                    "parity",
                    "stop_bits",
                    "flow",
                    "terminal",
                    "group",
                    "host",
                ],
                &[],
            );
            out.set_str("protocol", "serial");
            out.set_str("device", &ft(form, "device"));
            let baud = ft(form, "baud");
            out.set("baud", int_or_text(baud));
            for (key, field, default) in [
                ("data_bits", "dataBits", "8"),
                ("stop_bits", "stopBits", "1"),
            ] {
                let v = fs(form, field);
                if v != default {
                    out.set(key, int_or_text(v));
                }
            }
            for (key, field) in [("parity", "parity"), ("flow", "flow")] {
                let v = fs(form, field);
                if v != "none" {
                    out.set_str(key, &v);
                }
            }
            store_common(&mut out, initial, form);
        }
        Kind::Favorite => {
            let (label, command) = (ft(form, "label"), ft(form, "command"));
            if label.is_empty() || command.is_empty() {
                return None;
            }
            // A favorite is built fresh: nothing of the old entry is kept.
            let mut fav = Dict(Vec::new());
            fav.set_str("label", &label);
            fav.set_str("command", &command);
            fav.set_str("terminal", &fs(form, "terminal"));
            let group = form_group(initial, form);
            if !group.is_empty() {
                fav.set_str("group", &group);
            }
            return Some(fav.into_value());
        }
    }
    Some(out.into_value())
}

/// `_store_common`: label, folder, terminal.
fn store_common(out: &mut Dict, initial: Option<&Value>, form: &J) {
    out.set_str("label", &ft(form, "label"));
    store_group(out, initial, form);
    out.set_str("terminal", &fs(form, "terminal"));
}

fn build_ssh(out: &mut Dict, initial: Option<&Value>, form: &J) {
    out.pop_managed(SSH_DIALOG_MANAGED_KEYS, &["password", "identity_file"]);
    out.set_str("label", &ft(form, "label"));
    out.set_str("host", &ft(form, "host"));
    out.set_str("user", &ft(form, "user"));
    store_port(out, form, 22);
    let extra = ft(form, "extra");
    if !extra.is_empty() {
        out.set("extra_ssh_args", split_args(&extra));
    }
    out.set_str("terminal", &fs(form, "terminal"));
    store_group(out, initial, form);
    let local = lines_of(&fs(form, "localFwd"));
    if !local.is_empty() {
        out.set("local_forwards", Value::Seq(local));
    }
    let remote = lines_of(&fs(form, "remoteFwd"));
    if !remote.is_empty() {
        out.set("remote_forwards", Value::Seq(remote));
    }
    if !ft(form, "proxyJump").is_empty() {
        out.set_str("proxy_jump", &ft(form, "proxyJump"));
    }
    if !ft(form, "jumpIdentityFile").is_empty() {
        out.set_str("jump_identity_file", &ft(form, "jumpIdentityFile"));
    }
    if fb(form, "forwardAgent") {
        out.set("forward_agent", Value::Bool(true));
    }
    let x11 = fs(form, "x11");
    if !x11.is_empty() {
        out.set("x11_forwarding", Value::Bool(true));
        if x11 == "y" {
            out.set("x11_trusted", Value::Bool(true));
        }
    }
    for (key, field) in [
        ("files_only", "filesOnly"),
        ("compression", "compression"),
        ("request_tty", "requestTty"),
    ] {
        if fb(form, field) {
            out.set(key, Value::Bool(true));
        }
    }
    match fs(form, "keepalive").as_str() {
        "on" => out.set("ssh_keepalive", Value::Bool(true)),
        "off" => out.set("ssh_keepalive", Value::Bool(false)),
        _ => {}
    }
    for (key, field) in [
        ("remote_locale", "locale"),
        ("font_family", "fontFamily"),
        ("color_scheme", "colorScheme"),
        ("startup_commands", "startup"),
        (crate::remote::as_user::FIELD, "filesSwitch"),
    ] {
        let v = ft(form, field);
        if !v.is_empty() {
            out.set_str(key, &v);
        }
    }
    let size = fi(form, "fontSize", 0);
    if size != 0 {
        out.set("font_size", Value::Int(size));
    }
    let dynamic = ft(form, "dynamic");
    if !dynamic.is_empty()
        && !matches!(
            dynamic.to_lowercase().as_str(),
            "off" | "none" | "no" | "false" | "0"
        )
    {
        let digits = dynamic.chars().all(|c| c.is_ascii_digit());
        out.set(
            "dynamic_forward",
            dynamic
                .parse::<i64>()
                .ok()
                .filter(|_| digits)
                .map_or_else(|| Value::Str(dynamic.clone()), Value::Int),
        );
    }
    if !ft(form, "remoteCmd").is_empty() {
        out.set_str("remote_command", &ft(form, "remoteCmd"));
    }
    if !ft(form, "strictHost").is_empty() {
        out.set_str("strict_host_key_checking", &ft(form, "strictHost"));
    }
    if fb(form, "useMosh") {
        out.set("use_mosh", Value::Bool(true));
    }
    if fb(form, "autoReconnect") {
        out.set("auto_reconnect", Value::Bool(true));
    }
    let tags: Vec<Value> = fs(form, "tags")
        .split(',')
        .map(strip_space)
        .filter(|t| !t.is_empty())
        .map(|t| Value::Str(t.to_owned()))
        .collect();
    if !tags.is_empty() {
        out.set("tags", Value::Seq(tags));
    }
    // The field is prefilled with the stored key, so clearing it removes the key.
    let key = ft(form, "identityFile");
    if key.is_empty() {
        out.pop("identity_file");
    } else {
        out.set_str("identity_file", &key);
    }
    store_login(out, form, initial);
}

fn build_rdp(out: &mut Dict, initial: Option<&Value>, form: &J) {
    out.pop_managed(RDP_DIALOG_MANAGED_KEYS, &["password"]);
    out.set_str("protocol", "rdp");
    out.set_str("label", &ft(form, "label"));
    out.set_str("host", &ft(form, "host"));
    if !ft(form, "user").is_empty() {
        out.set_str("user", &ft(form, "user"));
    }
    if !ft(form, "domain").is_empty() {
        out.set_str("domain", &ft(form, "domain"));
    }
    store_port(out, form, RDP_DEFAULT_PORT);
    if fb(form, "fullscreen") {
        out.set("fullscreen", Value::Bool(true));
    } else if !ft(form, "resolution").is_empty() {
        out.set_str("resolution", &ft(form, "resolution"));
    }
    let extra = ft(form, "extra");
    if !extra.is_empty() {
        out.set("extra_rdp_args", split_args(&extra));
    }
    store_group(out, initial, form);
    out.set_str("terminal", &fs(form, "terminal"));
    if !fs(form, "sshGateway").is_empty() {
        out.set_str("ssh_gateway", &fs(form, "sshGateway"));
    }
    // The clipboard is on unless switched off — only "off" is worth storing.
    if !fb(form, "clipboard") {
        out.set("clipboard", Value::Bool(false));
    }
    // Windows: in a tab unless switched off (a form without the field keeps the default).
    if form.get("inTab") == Some(&J::Bool(false)) {
        out.set("rdp_in_tab", Value::Bool(false));
    }
    for (key, field) in [
        ("sound", "sound"),
        ("microphone", "microphone"),
        ("home_drive", "homeDrive"),
        ("multimon", "multimon"),
        ("dynamic_resolution", "dynamicRes"),
    ] {
        if fb(form, field) {
            out.set(key, Value::Bool(true));
        }
    }
    let folders = lines_of(&fs(form, "folders"));
    if !folders.is_empty() {
        out.set("shared_folders", Value::Seq(folders));
    }
    for (key, field) in [
        ("gateway", "gateway"),
        ("gateway_user", "gwUser"),
        ("gateway_domain", "gwDomain"),
    ] {
        if !ft(form, field).is_empty() {
            out.set_str(key, &ft(form, field));
        }
    }
    store_login(out, form, initial);
}

#[cfg(test)]
mod tests;
