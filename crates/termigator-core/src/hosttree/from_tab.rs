//! "Add to Hosts…" on a tab: the tab's connection as a new entry or as an update of the one it
//! duplicates.

use super::*;
use crate::config::model::proxy_jump;
use crate::config::model::value_int;
use crate::credentials::apply_credential;
use crate::proto::rdp::RDP_DEFAULT_PORT;
use crate::proto::ssh::normalize_proxy_jump_hops;
use crate::proto::telnet::TELNET_DEFAULT_PORT;
use crate::proto::vnc::VNC_DEFAULT_PORT;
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

/// The saved connection `entry` would duplicate: the first in config order with the same label
/// (case-folded) or the same target (protocol, host, port, user; serial: device).
pub fn matching_connection(cfg: &Value, entry: &Value) -> Option<usize> {
    let label = casefold(&entry_label(entry));
    let want = entry_target(entry);
    let Some(Value::Seq(list)) = cfg.get("connections") else {
        return None;
    };
    list.iter().position(|c| {
        is_dict(c)
            && (casefold(&entry_label(c)) == label || (want.is_some() && entry_target(c) == want))
    })
}

/// The way to the target: one private address behind two jump hosts is two machines.
fn entry_route(c: &Value) -> [String; 3] {
    let hops = normalize_proxy_jump_hops(c).map_or_else(|_| proxy_jump(c), |hops| hops.join(","));
    let stripped = |key| strip_space(&text(c, key)).to_owned();
    [hops, stripped("ssh_gateway"), stripped("gateway")]
}

/// The saved connection a tab was opened from, as it is now: the same label, target **and** way
/// there. Unlike [`matching_connection`] an edited host is no match, so a password saved for
/// another server is never taken for the tab's. Of several, the one with the tab's credential.
pub fn current_entry<'a>(cfg: &'a Value, tab: &Value) -> Option<&'a Value> {
    let Some(Value::Seq(list)) = cfg.get("connections") else {
        return None;
    };
    // The user may come from the credential, and the tab's copy may have it applied already.
    let creds = match cfg.get("credentials") {
        Some(Value::Seq(s)) => s.as_slice(),
        _ => &[],
    };
    let target = |c: &Value| entry_target(&apply_credential(c, creds));
    let label = entry_label(tab);
    let want = target(tab)?;
    let route = entry_route(tab);
    let mut same = list
        .iter()
        .filter(|c| {
            is_dict(c)
                && entry_label(c) == label
                && target(c).as_ref() == Some(&want)
                && entry_route(c) == route
        })
        .peekable();
    let first = same.peek().copied();
    let credential = text(tab, "credential");
    same.find(|c| text(c, "credential") == credential).or(first)
}

/// The stored entry with the tab's connection layered on: each key of `tab` (secrets dropped)
/// replaces the stored one, except `label` and `group`, which stay the entry's own; keys only
/// the stored entry has (its password, its other settings) are kept.
pub fn merged_with_tab(stored: &Value, tab: &Value) -> Value {
    let mut out = stored.clone();
    if let Value::Map(pairs) = without_secrets(tab) {
        for (k, v) in pairs {
            if let Value::Str(key) = &k
                && key != "label"
                && key != "group"
            {
                set_key(&mut out, key, v);
            }
        }
    }
    out
}
