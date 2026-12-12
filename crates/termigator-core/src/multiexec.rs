//! MultiExec targets, broadcast line, per-target snippet expansion (no Qt, no I/O).
//!
//! Covers the broadcast line, the snippet run, the MultiExec targets and the session labels
//! (the banner text lives in `MultiExecBanner.qml`). The caller describes every embedded/detached
//! tab as a [`TabInfo`]; this module only decides *which* tab ids receive input and *what* is
//! sent. The C++ hub replays keys to the ids returned by [`multiexec_targets`] through
//! `termigator_term_bridge::set_multiexec_targets`.
//!
//! Rules: live embedded tabs that have a connection (`conn` is set, so local shells never
//! qualify), detached windows included. MultiExec and the line broadcast honour
//! "Exclude from MultiExec" the same way.

use std::collections::HashMap;

use crate::panes::TabId;
use crate::text::snippets::{Snippet, SnippetConn, expand, is_space, text_to_send};

pub use crate::text::snippets::questions;

/// Everything the target rules need to know about one terminal tab.
#[derive(Debug, Clone, Default)]
pub struct TabInfo {
    pub id: TabId,
    /// Display title (`termigator_title`); `?` in the broadcast listing when empty.
    pub title: String,
    /// An embedded terminal (not a Files/VNC/... tab).
    pub embedded: bool,
    /// The session has not finished.
    pub alive: bool,
    pub has_connection: bool,
    /// A local shell (informational: the rules rely on `conn` being unset — a local shell has
    /// no connection object, so a stray "reboot" cannot hit this machine).
    pub local_shell: bool,
    /// "Exclude from MultiExec" is ticked.
    pub excluded: bool,
    /// Lives in a detached window (still a valid target).
    pub detached: bool,
    pub conn: Option<SnippetConn>,
}

fn live_remote(t: &TabInfo) -> bool {
    t.embedded && t.alive && t.conn.is_some()
}

/// Live embedded remote sessions not excluded by the user, in the given order: the MultiExec
/// targets, and the broadcast's (it honours the exclusion too).
pub fn multiexec_targets(tabs: &[TabInfo]) -> Vec<TabId> {
    tabs.iter()
        .filter(|t| live_remote(t) && !t.excluded)
        .map(|t| t.id)
        .collect()
}

/// The broadcast's targets: the same sessions as [`multiexec_targets`].
pub fn broadcast_targets(tabs: &[TabInfo]) -> Vec<&TabInfo> {
    tabs.iter()
        .filter(|t| live_remote(t) && !t.excluded)
        .collect()
}

/// `title (user@host)` / `title (host)` / `title`; `?` for an empty title. Two tabs to one host
/// differ by title.
pub fn target_label(t: &TabInfo) -> String {
    let at = t
        .conn
        .as_ref()
        .filter(|c| !c.host.is_empty())
        .map_or_else(String::new, |c| {
            let user = if c.user.is_empty() {
                String::new()
            } else {
                format!("{}@", c.user)
            };
            format!(" ({user}{})", c.host)
        });
    let name = if t.title.is_empty() { "?" } else { &t.title };
    format!("{name}{at}")
}

/// The labels of the target ids, in the given order.
fn labels_of(tabs: &[TabInfo], ids: &[TabId]) -> Vec<String> {
    ids.iter()
        .filter_map(|id| tabs.iter().find(|t| t.id == *id))
        .map(target_label)
        .collect()
}

/// The MultiExec plan: the target ids and the banner's names (`"a, b"`).
pub fn multiexec_plan(tabs: &[TabInfo]) -> (Vec<TabId>, String) {
    let targets = multiexec_targets(tabs);
    let names = labels_of(tabs, &targets).join(", ");
    (targets, names)
}

pub const BROADCAST_TITLE: &str = "Broadcast to remote sessions";
pub const BROADCAST_PROMPT: &str =
    "Text to send to every live remote session (newline is appended):";
pub const NO_LIVE_SESSIONS: &str = "No live remote sessions are open.";
pub const NO_SNIPPET_TARGET: &str = "Open an embedded terminal to send a snippet to.";

/// True for blank text (empty or only Unicode whitespace): the broadcast is silently dropped.
pub fn broadcast_is_blank(text: &str) -> bool {
    text.chars().all(is_space)
}

/// Confirmation question: count, the text, and up to 12 session labels ("…" after that).
pub fn broadcast_confirmation(text: &str, targets: &[&TabInfo]) -> String {
    let mut listing = targets
        .iter()
        .take(12)
        .map(|t| format!("  • {}", target_label(t)))
        .collect::<Vec<_>>()
        .join("\n");
    if targets.len() > 12 {
        listing.push_str("\n  …");
    }
    format!(
        "Send this line to {} session(s)?\n\n{text}\n\n{listing}",
        targets.len()
    )
}

/// The broadcast's confirmation of `text` over `tabs`: `("", [])` for blank text (the send is
/// silently dropped), [`NO_LIVE_SESSIONS`] when no target is open, else the question text
/// (the listing inside) and the target ids.
pub fn broadcast_question(
    text: &str,
    tabs: &[TabInfo],
) -> Result<(String, Vec<TabId>), &'static str> {
    if broadcast_is_blank(text) {
        return Ok((String::new(), Vec::new()));
    }
    let targets = broadcast_targets(tabs);
    if targets.is_empty() {
        return Err(NO_LIVE_SESSIONS);
    }
    let ids = targets.iter().map(|t| t.id).collect();
    Ok((broadcast_confirmation(text, &targets), ids))
}

/// The bytes sent to each target: the text with trailing newlines collapsed to a single one.
pub fn broadcast_payload(text: &str) -> String {
    format!("{}\n", text.trim_end_matches('\n'))
}

/// Up to 12 "  • label" lines of the given tabs (as given, no filtering — the caller has
/// already chosen them), "…" after that.
pub fn target_listing(tabs: &[TabInfo]) -> String {
    let names: Vec<String> = tabs.iter().map(target_label).collect();
    let mut listing = names
        .iter()
        .take(12)
        .map(|n| format!("  • {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    if names.len() > 12 {
        listing.push_str("\n  …");
    }
    listing
}

/// Snippet recipients: every MultiExec target when MultiExec is on, else the current tab if it
/// is an embedded terminal. Empty means "show [`NO_SNIPPET_TARGET`]".
pub fn snippet_targets(
    tabs: &[TabInfo],
    multiexec_on: bool,
    current: Option<TabId>,
) -> Vec<&TabInfo> {
    if multiexec_on {
        let ids = multiexec_targets(tabs);
        return tabs.iter().filter(|t| ids.contains(&t.id)).collect();
    }
    tabs.iter()
        .filter(|t| Some(t.id) == current && t.embedded)
        .collect()
}

/// What to type into each target: placeholders expanded per target (label falls back to the
/// tab title), questions answered once for all.
pub fn snippet_plan(
    snippet: &Snippet,
    answers: &HashMap<String, String>,
    targets: &[&TabInfo],
) -> Vec<(TabId, Vec<u8>)> {
    targets
        .iter()
        .map(|t| {
            let mut conn = t.conn.clone().unwrap_or_default();
            if conn.label.is_empty() {
                conn.label.clone_from(&t.title);
            }
            let text = text_to_send(&expand(&snippet.command, &conn, answers), snippet.enter);
            (t.id, text.into_bytes())
        })
        .collect()
}
