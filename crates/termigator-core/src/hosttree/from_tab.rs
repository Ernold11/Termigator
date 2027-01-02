//! "Add to Hosts…" on a tab: the tab's connection as a new entry or as an update of the one it
//! duplicates.

use super::*;
use crate::config::environments;
use crate::config::groups::normalize_group_value;
use crate::config::model::proxy_jump;
use crate::config::model::value_int;
use crate::credentials::apply_credential;
use crate::proto::rdp::RDP_DEFAULT_PORT;
use crate::proto::ssh::normalize_proxy_jump_hops;
use crate::proto::telnet::TELNET_DEFAULT_PORT;
use crate::proto::vnc::VNC_DEFAULT_PORT;
use crate::remote::listing::route_options;
use crate::vault::is_sealed;

/// Keys holding secrets, dropped at any depth (gateway hops, tunnels). `password_env` names a
/// variable and `credential` a shared credential; both stay.
const SECRET_KEYS: [&str; 2] = ["password", "passphrase"];

/// The connection without its secrets: [`SECRET_KEYS`] and sealed vault tokens, at any depth.
pub fn without_secrets(v: &Value) -> Value {
    match v {
        Value::Map(pairs) => Value::Map(
            pairs
                .iter()
                .filter(|(k, x)| {
                    !is_sealed(x)
                        && !matches!(k, Value::Str(s) if SECRET_KEYS.contains(&s.as_str()))
                })
                .map(|(k, x)| (k.clone(), without_secrets(x)))
                .collect(),
        ),
        Value::Seq(items) => Value::Seq(
            items
                .iter()
                .filter(|x| !is_sealed(x))
                .map(without_secrets)
                .collect(),
        ),
        other => other.clone(),
    }
}

/// What makes two entries the same connection: protocol, host (case-folded), port (unset = the
/// protocol's default) and user; a serial line by its device.
pub(crate) fn entry_target(c: &Value) -> Option<(&'static str, String, i64, String)> {
    let proto = connection_protocol(c);
    if proto == PROTOCOL_SERIAL {
        let device = strip_space(&text(c, "device")).to_owned();
        return (!device.is_empty()).then(|| (proto, device, 0, String::new()));
    }
    let host = casefold(strip_space(&text(c, "host")));
    if host.is_empty() {
        return None;
    }
    let default = match proto {
        PROTOCOL_RDP => RDP_DEFAULT_PORT,
        PROTOCOL_VNC => VNC_DEFAULT_PORT,
        PROTOCOL_TELNET => TELNET_DEFAULT_PORT,
        _ => 22,
    };
    let port = c.get("port").and_then(value_int).unwrap_or(default);
    let user = strip_space(&text(c, "user")).to_owned();
    Some((proto, host, port, user))
}

/// The saved connection with the same target and route, preferring label, then credential.
pub fn matching_connection(cfg: &Value, entry: &Value) -> Option<usize> {
    matching_entry_index(cfg, entry, false)
}

/// The way to the target: one private address behind two jump hosts is two machines.
pub(super) fn entry_route(c: &Value) -> [String; 3] {
    let hops = normalize_proxy_jump_hops(c).map_or_else(|_| proxy_jump(c), |hops| hops.join(","));
    let stripped = |key| strip_space(&text(c, key)).to_owned();
    [hops, stripped("ssh_gateway"), stripped("gateway")]
}

/// The saved connection a tab was opened from, as it is now: the same label, target **and** way
/// there. An edited host is no match, so a password saved for another server is never taken for
/// the tab's.
pub fn current_entry<'a>(cfg: &'a Value, tab: &Value) -> Option<&'a Value> {
    let Value::Seq(list) = cfg.get("connections")? else {
        return None;
    };
    current_entry_index(cfg, tab).and_then(|index| list.get(index))
}

/// The label a tab shows now: that of the saved entry it was opened from (`""` once removed);
/// without one (quick connect, a deleted or edited target) that of the only saved entry with the
/// tab's target and route (the host was renamed), if it has a label, else the tab's own. That entry
/// may also be another host, its own deleted: a label that asks before closing stays then.
pub fn tab_environment(cfg: &Value, tab: &Value) -> String {
    if let Some(entry) = current_entry(cfg, tab) {
        return effective_environment(cfg, entry);
    }
    let own = environment_of(tab);
    let asks = |label: &str| environments::find(cfg, label).is_some_and(|e| e.ask_close);
    let mut same = matching_entries(cfg, tab);
    match (same.next(), same.next()) {
        (Some((_, entry)), None) => Some(effective_environment(cfg, entry)),
        _ => None,
    }
    .filter(|label| !label.is_empty() && (asks(label) || !asks(&own)))
    .unwrap_or(own)
}

/// The config index of [`current_entry`], also used by both copies of a host in the sidebar.
pub fn current_entry_index(cfg: &Value, tab: &Value) -> Option<usize> {
    matching_entry_index(cfg, tab, true)
}

/// The saved connections with the tab's target and route, whatever their names.
fn matching_entries<'a>(cfg: &'a Value, tab: &Value) -> impl Iterator<Item = (usize, &'a Value)> {
    let list = match cfg.get("connections") {
        Some(Value::Seq(list)) => list.as_slice(),
        _ => &[],
    };
    // The user may come from the credential, and the tab's copy may have it applied already.
    let creds = match cfg.get("credentials") {
        Some(Value::Seq(s)) => s.as_slice(),
        _ => &[],
    };
    let target = |c: &Value| {
        if c.get("credential").is_some() {
            entry_target(&apply_credential(c, creds))
        } else {
            entry_target(c)
        }
    };
    let want = target(tab);
    let (route, options) = (entry_route(tab), route_options(tab));
    list.iter().enumerate().filter(move |(_, c)| {
        is_dict(c)
            && want.is_some()
            && target(c) == want
            && entry_route(c) == route
            && route_options(c) == options
    })
}

fn matching_entry_index(cfg: &Value, tab: &Value, require_label: bool) -> Option<usize> {
    let label = |c| {
        let name = entry_label(c);
        if require_label { name } else { casefold(&name) }
    };
    let name = label(tab);
    let credential = text(tab, "credential");
    let folder = |c: &Value| {
        c.get("group")
            .map(normalize_group_value)
            .unwrap_or_default()
    };
    let group = folder(tab);
    // The first of the best: `min_by_key` keeps the earlier one of equals.
    matching_entries(cfg, tab)
        .map(|(index, c)| {
            let rank = (
                label(c) != name,
                text(c, "credential") != credential,
                folder(c) != group,
            );
            (rank, index)
        })
        .filter(|(rank, _)| !(require_label && rank.0))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, index)| index)
}

/// The stored entry with the tab's connection layered on: each key of `tab` (secrets dropped)
/// replaces the stored one, except `label`, `group` and `pinned`, which stay the entry's own; keys only
/// the stored entry has (its password, its other settings) are kept.
pub fn merged_with_tab(stored: &Value, tab: &Value) -> Value {
    let mut out = stored.clone();
    if let Value::Map(pairs) = without_secrets(tab) {
        for (k, v) in pairs {
            if let Value::Str(key) = &k
                && key != "label"
                && key != "group"
                && key != "pinned"
            {
                set_key(&mut out, key, v);
            }
        }
    }
    out
}
