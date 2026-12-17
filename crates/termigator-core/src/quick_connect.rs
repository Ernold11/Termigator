//! What quick connect (the toolbar field, the connection picker) offers and what a text opens.
//!
//! A saved entry goes by its name. Entries sharing a name each get a longer one, with the folder
//! and, when that is not enough, the target: `web — Production`, `web — Staging, ssh root@h:22`.
//! The longer names work wherever a name does, the history included.

use std::collections::{HashMap, HashSet};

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

/// A name of the entry: the label (`k` 0), with the folder (1), with the folder and the target (2).
fn name(entry: &Value, k: usize) -> String {
    let label = entry_label(entry);
    let folder = if k > 0 {
        group_of(entry)
    } else {
        String::new()
    };
    let target = if k > 1 { target(entry) } else { String::new() };
    match (folder.as_str(), target.as_str()) {
        ("", "") => label,
        ("", t) => format!("{label} — {t}"),
        (f, "") => format!("{label} — {f}"),
        (f, t) => format!("{label} — {f}, {t}"),
    }
}

fn target(entry: &Value) -> String {
    let Some((proto, host, port, user)) = entry_target(entry) else {
        return String::new();
    };
    let at = if user.is_empty() { "" } else { "@" };
    let port = if port == 0 {
        String::new()
    } else {
        format!(":{port}")
    };
    format!("{proto} {user}{at}{host}{port}")
}

fn entries(cfg: &Value) -> impl Iterator<Item = &Value> {
    seq(cfg, "connections")
        .iter()
        .filter(|c| matches!(c, Value::Map(_)))
}

/// The entries going by `want` (case-folded), by the shortest kind of name that has any.
fn hits<'a>(cfg: &'a Value, want: &str) -> Vec<&'a Value> {
    (0..3)
        .map(|k| {
            entries(cfg)
                .filter(|e| casefold(&name(e, k)) == want)
                .collect()
        })
        .find(|h: &Vec<_>| !h.is_empty())
        .unwrap_or_default()
}

/// Entries with one full name (the same folder and target) are as good as one: the first opens.
fn same(hits: &[&Value]) -> bool {
    let full = |e: &Value| casefold(&name(e, 2));
    match hits {
        [] | [_] => true,
        [first, rest @ ..] => {
            let first = full(first);
            rest.iter().all(|e| full(e) == first)
        }
    }
}

/// [`hits`] and [`same`] for every name at once: the lists ask about each entry, and looking
/// through all entries for each one takes seconds with thousands of hosts.
struct Names([HashMap<String, Use>; 3]);

/// The full name of the first entry going by a name, and whether the others share it.
struct Use {
    full: String,
    same: bool,
}

impl Names {
    fn new(cfg: &Value) -> Self {
        let mut by: [HashMap<String, Use>; 3] = Default::default();
        for e in entries(cfg) {
            let full = casefold(&name(e, 2));
            for (k, names) in by.iter_mut().enumerate() {
                names
                    .entry(casefold(&name(e, k)))
                    .and_modify(|u| u.same &= u.full == full)
                    .or_insert_with(|| Use {
                        full: full.clone(),
                        same: true,
                    });
            }
        }
        Self(by)
    }

    /// What `want` (case-folded) stands for, by the shortest kind of name that has any.
    fn get(&self, want: &str) -> Option<&Use> {
        self.0.iter().find_map(|names| names.get(want))
    }

    /// `want` (case-folded) stands for at most one entry.
    fn single(&self, want: &str) -> bool {
        self.get(want).is_none_or(|u| u.same)
    }

    /// The shortest name that stands for this entry alone.
    fn own(&self, entry: &Value) -> String {
        let full = casefold(&name(entry, 2));
        (0..2)
            .map(|k| name(entry, k))
            .find(|n| {
                self.get(&casefold(n))
                    .is_some_and(|u| u.same && u.full == full)
            })
            .unwrap_or_else(|| name(entry, 2))
    }
}

/// The entry `text` opens: the one of that name (case-folded), else the first SSH entry whose
/// `user@host[:port]` it is.
pub fn quick_match(cfg: &Value, text: &str) -> QuickMatch {
    let text = strip_space(text);
    if text.is_empty() {
        return QuickMatch::None;
    }
    let hits = hits(cfg, &casefold(text));
    if !same(&hits) {
        let names = Names::new(cfg);
        return QuickMatch::Several(hits.iter().map(|e| names.own(e)).collect());
    }
    hits.first()
        .copied()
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
    Names::new(cfg).own(entry)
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
    let names = Names::new(cfg);
    let history = quick_history::entries(cfg)
        .into_iter()
        .filter(|h| names.single(&casefold(h)));
    let mut seen = HashSet::new();
    history
        .chain(entries(cfg).map(|e| names.own(e)))
        .filter(|s| seen.insert(s.clone()))
        .collect()
}

#[cfg(test)]
mod tests;
