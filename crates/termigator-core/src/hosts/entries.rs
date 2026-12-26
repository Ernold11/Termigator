//! Entry helpers: config access, launch commands, add / edit validation, Copy command, probe.

use super::*;

/// `str(v.get(key) or "")`.
pub(super) fn text(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(x) if truthy(x) => value_str(x),
        _ => String::new(),
    }
}

pub(super) fn seq<'a>(cfg: &'a Value, key: &str) -> &'a [Value] {
    match cfg.get(key) {
        Some(Value::Seq(items)) => items,
        _ => &[],
    }
}

pub(super) fn entry_at(cfg: &Value, e: EntryRef) -> Option<&Value> {
    let key = match e.kind {
        EntryKind::Connection => "connections",
        EntryKind::Favorite => "favorites",
    };
    seq(cfg, key)
        .get(e.index)
        .filter(|v| matches!(v, Value::Map(_)))
}

pub(super) fn connection_at(cfg: &Value, index: i32) -> Option<&Value> {
    entry_at(
        cfg,
        EntryRef {
            kind: EntryKind::Connection,
            index: usize::try_from(index).ok()?,
        },
    )
}

pub(super) fn set_key(map: &mut Value, key: &str, value: Value) {
    let Value::Map(pairs) = map else { return };
    match pairs
        .iter_mut()
        .find(|(k, _)| matches!(k, Value::Str(s) if s == key))
    {
        Some(slot) => slot.1 = value,
        None => pairs.push((Value::Str(key.to_owned()), value)),
    }
}

pub(super) fn remove_key(map: &mut Value, key: &str) {
    if let Value::Map(pairs) = map {
        pairs.retain(|(k, _)| !matches!(k, Value::Str(s) if s == key));
    }
}

/// The mutable entry at `e`, for the environment menu.
pub(super) fn entry_at_mut(cfg: &mut Value, e: EntryRef) -> Option<&mut Value> {
    let key = match e.kind {
        EntryKind::Connection => "connections",
        EntryKind::Favorite => "favorites",
    };
    match cfg.get_mut(key)? {
        Value::Seq(items) => items
            .get_mut(e.index)
            .filter(|v| matches!(v, Value::Map(_))),
        _ => None,
    }
}

/// Stores `distro` on the first saved connection equal to `conn`; true when something changed.
/// The caller persists the config afterwards.
pub fn set_distro_in(cfg: &mut Value, conn: &Value, distro: &str) -> bool {
    let Value::Map(root) = cfg else { return false };
    let Some((_, Value::Seq(list))) = root
        .iter_mut()
        .find(|(k, _)| matches!(k, Value::Str(s) if s == "connections"))
    else {
        return false;
    };
    let Some(Value::Map(entry)) = list.iter_mut().find(|e| e.loose_eq(conn)) else {
        return false;
    };
    let new = Value::Str(distro.to_owned());
    match entry
        .iter_mut()
        .find(|(k, _)| matches!(k, Value::Str(s) if s == "distro"))
    {
        Some((_, v)) => *v = new,
        None => entry.push((Value::Str("distro".to_owned()), new)),
    }
    true
}

/// `self._cfg[key] = [*list, item]`.
fn push_entry(cfg: &mut Value, key: &str, item: Value) {
    let mut items = seq(cfg, key).to_vec();
    items.push(item);
    set_key(cfg, key, Value::Seq(items));
}

/// The entry with its named credential's user and password.
pub(super) fn with_credential(cfg: &Value, c: &Value) -> Value {
    apply_credential(c, seq(cfg, "credentials"))
}

/// `launch.track_remote_folder` (Preferences → Terminal, on unless turned off) as the flag
/// `build_ssh_command` reads: the SSH tab then starts its shell through the OSC 7 bootstrap.
/// Also [`ssh::ASKPASS_IN_TERMINAL`]: a new host key is asked in the tab (the env side is
/// `ssh::terminal_password_env`).
fn for_terminal(lo: &Value) -> Value {
    let mut lo = lo.clone();
    let on = lo.get("track_remote_folder").is_none_or(truthy);
    if let Value::Map(m) = &mut lo {
        m.retain(|(k, _)| !matches!(k, Value::Str(k) if k == "track_remote_folder"));
        m.push((
            Value::Str("track_remote_folder".to_owned()),
            Value::Bool(on),
        ));
        m.push((
            Value::Str(ssh::ASKPASS_IN_TERMINAL.to_owned()),
            Value::Bool(true),
        ));
    }
    lo
}

/// [`for_terminal`] for a line that is only checked: folder tracking and the ControlMaster
/// change the text, never whether there is an error, and cost the most per row.
fn for_check(lo: &Value) -> Value {
    let mut lo = for_terminal(lo);
    for key in ["track_remote_folder", "ssh_control_master"] {
        set_key(&mut lo, key, Value::Bool(false));
    }
    lo
}

/// The connection entry for "Open terminal here": the same entry with `cd -- <quoted folder>`
/// typed after login through `startup_commands`, before the entry's own commands. A
/// files-only entry opens a terminal here too, so `files_only` is dropped from the copy.
pub fn terminal_entry(conn: &Value, folder: &str) -> Result<Value, String> {
    let mut out = conn.clone();
    remove_key(&mut out, "files_only");
    if folder.is_empty() || text(conn, "remote_os") == "windows" {
        return Ok(out);
    }
    if folder.contains('\\') {
        return Err(crate::remote::listing::BACKSLASH_MSG.to_owned());
    }
    if folder.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Ok(out);
    }
    let cd = format!("cd -- {}", crate::shell::quote(folder));
    let existing = text(&out, "startup_commands");
    let merged = if existing.trim().is_empty() {
        cd
    } else {
        format!("{cd}\n{existing}")
    };
    set_key(&mut out, "startup_commands", Value::Str(merged));
    Ok(out)
}

/// The launch command of an entry, by its protocol.
pub fn build_conn_command(cfg: &Value, c: &Value) -> Result<String, String> {
    conn_command(cfg, c, true)
}

/// As [`build_conn_command`], for checking an entry (the host tree's error badge): a VNC entry is
/// built for today's default viewer, so drawing the tree never runs a viewer's `--version` probe.
pub fn check_conn_command(cfg: &Value, c: &Value) -> Result<String, String> {
    conn_command(cfg, c, false)
}

fn conn_command(cfg: &Value, c: &Value, resolve_vnc: bool) -> Result<String, String> {
    let c = with_credential(cfg, c);
    let proto = connection_protocol(&c);
    let lo = section(cfg, "launch");
    let gateway_set = c
        .get("ssh_gateway")
        .is_some_and(|g| truthy(g) && !strip_space(&value_str(g)).is_empty());
    if (proto == PROTOCOL_RDP || proto == PROTOCOL_VNC) && gateway_set {
        return build_via_gateway(cfg, &c, proto, resolve_vnc);
    }
    match proto {
        PROTOCOL_RDP => rdp_command(&c, lo, &Env::system()),
        PROTOCOL_VNC => vnc_command(&c, lo, resolve_vnc),
        PROTOCOL_TELNET => telnet::build_telnet_command(&c, &vnc::which_in_path),
        PROTOCOL_SERIAL => serial::build_serial_command(&c, lo, &vnc::which_in_path),
        _ if resolve_vnc => ssh::build_ssh_command(&c, &for_terminal(lo)),
        _ => ssh::build_ssh_command_with(&c, &for_check(lo), &Env::without_control_dir()),
    }
}

/// The VNC line for the viewer this entry resolves to, with its display options. With no viewer
/// (connecting stops earlier, `panes_qobj::plans`) the line names today's default, as "Copy command"
/// always did.
fn vnc_command(c: &Value, lo: &Value, resolve: bool) -> Result<String, String> {
    use crate::proto::vnc_viewer::{DetectEnv, VncKind, VncViewer, resolve_vnc_viewer};
    if !resolve {
        return vnc::build_vnc_command(c, lo, &vnc::which_in_path);
    }
    let viewer = resolve_vnc_viewer(c, lo, &DetectEnv::system()).unwrap_or_else(|_| VncViewer {
        program: vnc::resolve_vnc_client(lo, &vnc::which_in_path),
        kind: VncKind::Other,
    });
    vnc::build_vnc_command_with(c, &viewer)
}

/// The FreeRDP line with trust on first use for a piped password, in the installed client's syntax
/// (`proto::rdp::with_cert_tofu`).
fn rdp_command(c: &Value, lo: &Value, env: &Env) -> Result<String, String> {
    let cmd = rdp::build_rdp_command(c, lo, env)?;
    let major = rdp::freerdp_major(&rdp::resolve_rdp_client(lo, env));
    Ok(rdp::with_cert_tofu(&cmd, major))
}

/// RDP / VNC through an SSH entry.
fn build_via_gateway(
    cfg: &Value,
    c: &Value,
    proto: &str,
    resolve_vnc: bool,
) -> Result<String, String> {
    let name = c.get("ssh_gateway");
    let Some(gw) = gateway::find_gateway(seq(cfg, "connections"), name) else {
        let shown = match name {
            Some(Value::Str(s)) => quote_repr(s),
            Some(v) => value_str(v),
            None => "None".to_owned(),
        };
        return Err(format!("SSH gateway {shown} is not a saved SSH entry."));
    };
    let gw = with_credential(cfg, gw);
    let lo = section(cfg, "launch");
    let env = Env::system();
    // Only checking (`check_conn_command`): no socket for every row drawn, any port will do.
    let port = if resolve_vnc {
        free_local_port().map_err(|e| e.to_string())?
    } else {
        1024
    };
    let client = |cc: &Value| {
        if proto == PROTOCOL_RDP {
            rdp_command(cc, lo, &env)
        } else {
            vnc_command(cc, lo, resolve_vnc)
        }
    };
    gateway::build_via_gateway(c, &gw, &client, lo, port, &env)
}

/// The bulk apply, without the persist.
pub(super) fn bulk_apply(
    cfg: &mut Value,
    state: &mut TreeState,
    indices: &[i64],
    changes: &Value,
) -> Outcome {
    let mut conns = seq(cfg, "connections").to_vec();
    let creds = seq(cfg, "credentials").to_vec();
    let (changed, na) = apply_bulk(&mut conns, indices, changes, &creds);
    let mut out = Outcome::default();
    if changed > 0 {
        set_key(cfg, "connections", Value::Seq(conns));
        if let Some(g) = changes.get("group").filter(|g| truthy(g)) {
            let group = normalize_group_path(&value_str(g));
            state.expanded_groups.extend(group_path_ancestors(&group));
        }
        out.changed = true;
        out.notice = Some(format!(
            "Changed {changed} entr{}.",
            if changed == 1 { "y" } else { "ies" }
        ));
    }
    if na > 0 {
        out.info = Some(format!(
            "{na} entr{} left partly unchanged — a jump host applies only to SSH, a credential \
             only to SSH and RDP.",
            if na == 1 { "y was" } else { "ies were" }
        ));
    }
    out
}

/// "Add to Hosts…" for a tab's connection: `kind` (the editor), `entry` (the connection without
/// secrets), and the saved connection it duplicates (by label or by target) as `existing` (its
/// index, else -1), `existingLabel`, `merged` (that entry with the tab's values layered on) and
/// `mergedKind` (its editor).
pub fn tab_save_plan(cfg: &Value, tab: &Value) -> serde_json::Value {
    let entry = hosttree::without_secrets(tab);
    let existing = hosttree::matching_connection(cfg, &entry)
        .and_then(|i| Some((i, seq(cfg, "connections").get(i)?)));
    let merged = existing.map(|(_, c)| hosttree::merged_with_tab(c, tab));
    json!({
        "kind": connection_protocol(&entry),
        "entry": entry.to_json(),
        "existing": existing.map_or(-1, |(i, _)| i64::try_from(i).unwrap_or(-1)),
        "existingLabel": existing.map(|(_, c)| entry_label(c)).unwrap_or_default(),
        "merged": merged.as_ref().map(Value::to_json),
        "mergedKind": merged.as_ref().map(connection_protocol),
    })
}

fn has(data: &Value, keys: &[&str]) -> bool {
    keys.iter().all(|k| data.get(k).is_some_and(truthy))
}

/// The add / edit flows after the editor's OK: validation, the default
/// label, the launch-command check, then the entry goes into the list. `Ok(false)`: the edited
/// entry is gone; nothing changed.
pub fn store_entry(
    cfg: &mut Value,
    kind: &str,
    target: Option<EntryRef>,
    mut data: Value,
) -> Result<bool, Msg> {
    let lo = section(cfg, "launch").clone();
    let info = |t: &str| Msg::Info(t.to_owned());
    if kind == "favorite" || target.is_some_and(|t| t.kind == EntryKind::Favorite) {
        // FavoriteDialog.favorite_dict() is None without both.
        let ok = matches!(data, Value::Map(_))
            && !strip_space(&text(&data, "label")).is_empty()
            && !strip_space(&text(&data, "command")).is_empty();
        if !ok {
            return Err(info("Enter label and command."));
        }
        return Ok(match target {
            None => {
                push_entry(cfg, "favorites", data);
                true
            }
            Some(t) => replace_entry(cfg, "favorites", t.index, data),
        });
    }
    if !matches!(data, Value::Map(_)) {
        data = Value::Map(Vec::new());
    }
    let Some(t) = target else {
        // `_add_ssh` / `_add_rdp` / `_add_vnc` check with the bare builder (no credential, no
        // gateway); `_add_simple_entry` (Telnet, serial) with `_build_conn_command`.
        let built = match kind {
            "rdp" | "vnc" | "telnet" => {
                if !has(&data, &["host"]) {
                    return Err(info("Enter a host."));
                }
                let label = entry_label(&data);
                label_default(&mut data, label);
                match kind {
                    "rdp" => rdp::build_rdp_command(&data, &lo, &Env::system()),
                    "vnc" => vnc::build_vnc_command(&data, &lo, &vnc::which_in_path),
                    _ => build_conn_command(cfg, &data),
                }
            }
            "serial" => {
                if !has(&data, &["device"]) {
                    return Err(info("Enter a device."));
                }
                let label = entry_label(&data);
                label_default(&mut data, label);
                build_conn_command(cfg, &data)
            }
            _ => {
                if !has(&data, &["host", "user"]) {
                    return Err(info("Enter host and user."));
                }
                let label = format!("{}@{}", text(&data, "user"), text(&data, "host"));
                label_default(&mut data, label);
                ssh::build_ssh_command(&data, &lo)
            }
        };
        built.map_err(Msg::Warning)?;
        push_entry(cfg, "connections", data);
        return Ok(true);
    };
    let Some(cur) = entry_at(cfg, t) else {
        return Ok(false);
    };
    match connection_protocol(cur) {
        PROTOCOL_SERIAL if !has(&data, &["device"]) => return Err(info("Enter a device.")),
        PROTOCOL_RDP | PROTOCOL_VNC | PROTOCOL_TELNET if !has(&data, &["host"]) => {
            return Err(info("Enter a host."));
        }
        PROTOCOL_SSH if !has(&data, &["host", "user"]) => {
            return Err(info("Enter host and user."));
        }
        _ => {}
    }
    let label = entry_label(&data);
    label_default(&mut data, label);
    build_conn_command(cfg, &data).map_err(Msg::Warning)?;
    let label = text(&data, "label");
    hosttree::move_references(cfg, t.index, strip_space(&label)).map_err(Msg::Warning)?;
    Ok(replace_entry(cfg, "connections", t.index, data))
}

fn label_default(data: &mut Value, label: String) {
    if !data.get("label").is_some_and(truthy) {
        set_key(data, "label", Value::Str(label));
    }
}

fn replace_entry(cfg: &mut Value, key: &str, index: usize, data: Value) -> bool {
    let mut items = seq(cfg, key).to_vec();
    let Some(slot) = items.get_mut(index) else {
        return false;
    };
    *slot = data;
    set_key(cfg, key, Value::Seq(items));
    true
}

/// The clipboard text and the status-bar notice.
pub fn copy_command(cfg: &Value, c: &Value) -> Result<(String, String), String> {
    let proto = connection_protocol(c);
    let name = match proto {
        PROTOCOL_RDP => "RDP",
        PROTOCOL_VNC => "VNC",
        PROTOCOL_TELNET => "Telnet",
        PROTOCOL_SERIAL => "serial",
        _ => "SSH",
    };
    let cmd = build_conn_command(cfg, c)
        .map_err(|e| format!("Could not build the {name} command:\n{e}"))?;
    if strip_space(&cmd).is_empty() {
        return Err(format!("Empty {name} command."));
    }
    let cmd = match proto {
        PROTOCOL_SSH => ssh::clipboard_ssh_command(&cmd, &with_credential(cfg, c)),
        PROTOCOL_RDP => rdp::clipboard_rdp_command(&cmd, &with_credential(cfg, c)),
        _ => cmd,
    };
    let notice = format!(
        "Copied the {name} command of “{}” to the clipboard.",
        entry_label(c)
    );
    Ok((cmd, notice))
}

/// Before the tab opens: `(command, title)` or the warning.
pub fn nettool_line(c: &Value, tool: &str) -> Result<(String, String), String> {
    let (cmd, title) = nettools::tool_for_entry(tool, c, &vnc::which_in_path)?;
    if cmd.is_empty() {
        return Err("Nothing to run.".to_owned());
    }
    Ok((cmd, title))
}

/// `launch.probe_timeout` as seconds, 5 s when unusable: a positive integer or a finite,
/// positive float; everything else (missing, zero, negative, `true`/`false`, text such as
/// `'1.5'`) is the default.
pub fn probe_timeout(cfg: &Value) -> Duration {
    let secs = match section(cfg, "launch").get("probe_timeout") {
        Some(Value::Int(i)) if *i > 0 => Some(*i as f64),
        Some(Value::Float(f)) if f.is_finite() && *f > 0.0 => Some(*f),
        _ => None,
    };
    secs.and_then(|s| Duration::try_from_secs_f64(s).ok())
        .unwrap_or(DEFAULT_TIMEOUT)
}

/// The Test connection dialog's data.
pub fn report_json(r: &ProbeReport) -> String {
    let steps: Vec<_> = r
        .steps
        .iter()
        .map(|s| {
            // The dialog draws `ok` as a theme icon: ✔ ✘ ⚠ glyphs depend on the font.
            json!({
                "check": s.name,
                "ok": s.ok,
                "detail": s.detail,
                "time": s.ms.map(|ms| format!("{ms:.0} ms")).unwrap_or_default(),
            })
        })
        .collect();
    json!({
        "ok": r.ok,
        "warn": r.doubtful(),
        "headline": r.summary,
        "note": r.via_note,
        "steps": steps,
    })
    .to_string()
}
