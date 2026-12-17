//! What quick connect (the toolbar field, the connection picker) offers and what a text opens.
//!
//! A saved entry goes by its name. Entries sharing a name each get a longer one, with the folder
//! and, when that is not enough, the target: `web — Production`, `web — Staging, ssh root@h:22`.
//! The longer names work wherever a name does, the history included.

use crate::config::doc::Value;
use crate::config::environments;
use crate::config::model::{PROTOCOL_SSH, strip_space};
use crate::credentials::apply_credential;
use crate::hosttree::{
    casefold, effective_environment, entry_label, entry_target, group_of,
    with_effective_environment,
};
use crate::proto::ssh::parse_quick_ssh_target;
use crate::quick_history;
use crate::vault_config::seq;

/// The saved entry a text stands for.
#[derive(Debug, Clone, PartialEq)]
pub enum QuickMatch {
    None,
    /// With the label it inherits from its folder.
    Entry(Value),
    /// Different entries share this name: their longer names.
    Several(Vec<String>),
}

struct Named<'a> {
    entry: &'a Value,
    /// Shortest first: the label, with the folder, with the folder and the target.
    names: [String; 3],
    folded: [String; 3],
}

fn named(entry: &Value) -> Named<'_> {
    let label = entry_label(entry);
    let folder = group_of(entry);
    let target = match entry_target(entry) {
        Some((proto, host, port, user)) => {
            let at = if user.is_empty() { "" } else { "@" };
            let port = if port == 0 {
                String::new()
            } else {
                format!(":{port}")
            };
            format!("{proto} {user}{at}{host}{port}")
        }
        None => String::new(),
    };
    let with = |extra: &str| match extra {
        "" => label.clone(),
        _ => format!("{label} — {extra}"),
    };
    let full = match (folder.as_str(), target.as_str()) {
        ("", t) => with(t),
        (f, "") => with(f),
        (f, t) => with(&format!("{f}, {t}")),
    };
    let names = [label.clone(), with(&folder), full];
    let folded = names.each_ref().map(|n| casefold(n));
    Named {
        entry,
        names,
        folded,
    }
}

fn all_named(cfg: &Value) -> Vec<Named<'_>> {
    seq(cfg, "connections")
        .iter()
        .filter(|c| matches!(c, Value::Map(_)))
        .map(named)
        .collect()
}

/// The entries going by `want` (case-folded), by the shortest kind of name that has any.
fn hits<'a, 'b>(all: &'b [Named<'a>], want: &str) -> Vec<&'b Named<'a>> {
    (0..3)
        .map(|k| all.iter().filter(|n| n.folded[k] == want).collect())
        .find(|h: &Vec<_>| !h.is_empty())
        .unwrap_or_default()
}

/// Entries with one full name (the same folder and target) are as good as one: the first opens.
fn same(hits: &[&Named]) -> bool {
    hits.iter().all(|n| n.folded[2] == hits[0].folded[2])
}

/// The shortest name that stands for this entry alone.
fn own_name<'b>(all: &[Named], n: &'b Named) -> &'b str {
    let k = (0..2)
        .find(|&k| same(&hits(all, &n.folded[k])))
        .unwrap_or(2);
    &n.names[k]
}

/// The entry `text` opens: the one of that name (case-folded), else the first SSH entry whose
/// `user@host[:port]` it is.
pub fn quick_match(cfg: &Value, text: &str) -> QuickMatch {
    let text = strip_space(text);
    if text.is_empty() {
        return QuickMatch::None;
    }
    let all = all_named(cfg);
    let hits = hits(&all, &casefold(text));
    if !same(&hits) {
        let names = hits.iter().map(|n| own_name(&all, n).to_owned());
        return QuickMatch::Several(names.collect());
    }
    hits.first()
        .map(|n| n.entry)
        .or_else(|| by_target(cfg, text))
        .map_or(QuickMatch::None, |c| {
            QuickMatch::Entry(with_effective_environment(cfg, c))
        })
}

fn by_target<'a>(cfg: &'a Value, text: &str) -> Option<&'a Value> {
    let t = parse_quick_ssh_target(text).ok()?;
    let port = i64::from(t.port.unwrap_or(22));
    let typed = Some((PROTOCOL_SSH, casefold(&t.host), port, t.user));
    // A named credential has the user name the entry logs in with.
    let creds = seq(cfg, "credentials");
    seq(cfg, "connections")
        .iter()
        .find(|c| matches!(c, Value::Map(_)) && entry_target(&apply_credential(c, creds)) == typed)
}

/// The name the history keeps for a saved entry.
pub fn quick_name(cfg: &Value, entry: &Value) -> String {
    own_name(&all_named(cfg), &named(entry)).to_owned()
}

/// The label (name, colour) of the tab quick connect opens for `text`; empty when it has none.
pub fn quick_label(cfg: &Value, text: &str) -> (String, String) {
    let env = match quick_match(cfg, text) {
        QuickMatch::Entry(e) => effective_environment(cfg, &e),
        _ => String::new(),
    };
    (
        environments::name(cfg, &env),
        environments::color(cfg, &env),
    )
}

/// Quick-connect completions: the history, then the names of the entries, without duplicates. A
/// name in the history that several entries share is left out; theirs follow.
pub fn quick_completions(cfg: &Value) -> Vec<String> {
    let all = all_named(cfg);
    let history = quick_history::entries(cfg)
        .into_iter()
        .filter(|h| same(&hits(&all, &casefold(h))));
    let mut out: Vec<String> = Vec::new();
    for s in history.chain(all.iter().map(|n| own_name(&all, n).to_owned())) {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

#[cfg(test)]
mod tests;
