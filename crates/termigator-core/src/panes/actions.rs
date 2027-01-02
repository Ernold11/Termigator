//! The panes workflow's user-facing decisions: close / reconnect questions and refusals, tab
//! navigation and the tab / shell menus ([`tab_menu`], [`shell_menu`]). Pure logic, the texts
//! included (the app has no translations, precedent `CLOSING_TEXT`); QML only shows what these
//! return and wires each menu item's `id` to its action.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde_json::{Value as J, json};

use crate::config::{doc::Value, environments};
use crate::proto::local_shell::LocalShell;

/// A live session asks before its tab closes (window.confirm_close_tab).
pub const CLOSE_TAB_QUESTION: &str = "This session is still running. Close the tab?";
/// A live session asks before the pane closes with it (window.confirm_close_tab).
pub const CLOSE_PANE_QUESTION: &str = " session(s) in this pane are still running. Close the pane?";
/// A live session asks before its detached window closes (window.confirm_close).
pub const CLOSE_WINDOW_QUESTION: &str = " session(s) in this window are still running. Close them?";
/// Reconnecting ends the running session first.
pub const RECONNECT_QUESTION: &str =
    "This session is still running. Reconnect anyway (the running session ends)?";
/// Duplicate / reconnect only make sense for an embedded terminal tab.
pub const DUPLICATE_EMBEDDED_REFUSAL: &str =
    "Duplicate is only available for embedded terminal tabs.";
pub const DUPLICATE_COMMAND_REFUSAL: &str = "This tab has no stored command to duplicate.";
pub const RECONNECT_REFUSAL: &str = "Reconnect is only available for embedded terminal tabs.";

const SHELL_ICON: &str = "utilities-terminal";

/// A running tab with a label. Non-terminal sessions (e.g. embedded RDP) are not in the
/// ordinary live-terminal count but can still be protected by their label.
pub struct RunningTab<'a> {
    pub title: &'a str,
    pub environment: &'a str,
    pub embedded: bool,
}

fn session_question(
    cfg: &Value,
    live: bool,
    confirm: bool,
    title: &str,
    environment: &str,
    question: &'static str,
) -> Option<Cow<'static, str>> {
    if !live {
        return None;
    }
    if let Some(label) = (!environment.is_empty())
        .then(|| environments::find(cfg, environment))
        .flatten()
        .filter(|e| e.ask_close)
    {
        let action = question
            .strip_prefix("This session is still running. ")
            .unwrap_or(question);
        return Some(Cow::Owned(format!(
            "“{title}” is labelled {} and its session is still running. {action}",
            label.name
        )));
    }
    confirm.then_some(Cow::Borrowed(question))
}

/// Closing a tab with a live session asks when either the label or the general setting says so.
pub fn close_tab_question(
    cfg: &Value,
    live: bool,
    confirm: bool,
    title: &str,
    environment: &str,
) -> Option<Cow<'static, str>> {
    session_question(cfg, live, confirm, title, environment, CLOSE_TAB_QUESTION)
}

/// Reconnecting a live tab follows the same policy as closing it.
pub fn reconnect_question(
    cfg: &Value,
    live: bool,
    confirm: bool,
    title: &str,
    environment: &str,
) -> Option<Cow<'static, str>> {
    session_question(cfg, live, confirm, title, environment, RECONNECT_QUESTION)
}

/// One line per protected label (each prefixed by a newline), plus the number of protected
/// sessions not in the ordinary live-terminal count.
pub(crate) fn labelled_sessions(cfg: &Value, running: &[RunningTab<'_>]) -> (String, usize) {
    if running.is_empty() {
        return (String::new(), 0);
    }
    let labels = environments::list(cfg);
    let mut groups = BTreeMap::<usize, (Vec<&str>, usize)>::new();
    let mut other_sessions = 0;
    for tab in running {
        let Some((index, label)) = labels.iter().enumerate().find(|(_, label)| {
            label.id.eq_ignore_ascii_case(tab.environment)
                || label.name.eq_ignore_ascii_case(tab.environment)
        }) else {
            continue;
        };
        if !label.ask_close {
            continue;
        }
        let (names, more) = groups.entry(index).or_default();
        if names.len() < 5 {
            names.push(tab.title);
        } else {
            *more += 1;
        }
        other_sessions += usize::from(!tab.embedded);
    }
    let mut details = String::new();
    for (index, (names, more)) in groups {
        let _ = write!(
            details,
            "\nLabelled {}: {}",
            labels[index].name,
            names.join(", ")
        );
        if more > 0 {
            let _ = write!(details, " and {more} more");
        }
    }
    (details, other_sessions)
}

fn close_group_question(
    cfg: &Value,
    live_count: usize,
    confirm: bool,
    running: &[RunningTab<'_>],
    question: &str,
) -> Option<String> {
    let (labels, other_sessions) = labelled_sessions(cfg, running);
    ((live_count > 0 && confirm) || !labels.is_empty())
        .then(|| format!("{}{question}{labels}", live_count + other_sessions))
}

/// Closing a pane asks about its running sessions.
pub fn close_pane_question(
    cfg: &Value,
    live_count: usize,
    confirm: bool,
    running: &[RunningTab<'_>],
) -> Option<String> {
    close_group_question(cfg, live_count, confirm, running, CLOSE_PANE_QUESTION)
}

/// Closing a detached window asks about its running sessions.
pub fn close_window_question(
    cfg: &Value,
    live_count: usize,
    confirm: bool,
    running: &[RunningTab<'_>],
) -> Option<String> {
    close_group_question(cfg, live_count, confirm, running, CLOSE_WINDOW_QUESTION)
}

/// Why a tab cannot be duplicated, checked in this order: embedded first, then the command.
pub fn duplicate_refusal(embedded: bool, inner_empty: bool) -> Option<&'static str> {
    if !embedded {
        Some(DUPLICATE_EMBEDDED_REFUSAL)
    } else if inner_empty {
        Some(DUPLICATE_COMMAND_REFUSAL)
    } else {
        None
    }
}

/// Why a tab cannot be reconnected.
pub fn reconnect_refusal(embedded: bool) -> Option<&'static str> {
    (!embedded).then_some(RECONNECT_REFUSAL)
}

/// The tab next to `current` in a pane of `count` (`Ctrl+Tab` / `Ctrl+Shift+Tab`); `None`
/// when the pane has fewer than two tabs.
pub fn cycle_index(current: usize, count: usize, step: i32) -> Option<usize> {
    if count < 2 {
        return None;
    }
    let n = i64::try_from(count).ok()?;
    let cur = i64::try_from(current).ok()?;
    let i = (cur + i64::from(step)).rem_euclid(n);
    usize::try_from(i).ok()
}

/// The tab `n` selects (`Alt+1..8` that tab, `Alt+9` the last one); `None` out of range.
pub fn goto_index(n: usize, count: usize) -> Option<usize> {
    let i = if n == 9 {
        count.checked_sub(1)?
    } else {
        n.checked_sub(1)?
    };
    (i < count).then_some(i)
}

/// One menu item: a separator or an action QML wires up by `id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuItem {
    Separator,
    Action {
        /// The action QML maps to its function (`rename`, `shell:<id>`, …).
        id: String,
        text: String,
        icon: String,
        enabled: bool,
        checkable: bool,
        checked: bool,
    },
}

impl MenuItem {
    /// An enabled, non-checkable action.
    fn action(id: &str, text: &str, icon: &str) -> Self {
        MenuItem::Action {
            id: id.to_owned(),
            text: text.to_owned(),
            icon: icon.to_owned(),
            enabled: true,
            checkable: false,
            checked: false,
        }
    }

    fn enabled(mut self, enabled: bool) -> Self {
        if let MenuItem::Action { enabled: e, .. } = &mut self {
            *e = enabled;
        }
        self
    }

    fn checked(mut self, checked: bool) -> Self {
        if let MenuItem::Action {
            checkable,
            checked: c,
            ..
        } = &mut self
        {
            *checkable = true;
            *c = checked;
        }
        self
    }

    pub fn to_json(&self) -> J {
        match self {
            MenuItem::Separator => json!("-"),
            MenuItem::Action {
                id,
                text,
                icon,
                enabled,
                checkable,
                checked,
            } => json!({"id": id, "text": text, "icon": icon, "enabled": enabled,
                        "checkable": checkable, "checked": checked}),
        }
    }
}

/// A menu as QML reads it: `"-"` separators between [`MenuItem`] items.
pub fn menu_json(items: &[MenuItem]) -> J {
    J::Array(items.iter().map(MenuItem::to_json).collect())
}

/// What a tab tells [`tab_menu`] about itself and its world (the flags QML used to compute).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TabMenuInput {
    pub embedded: bool,
    pub has_conn: bool,
    pub detached: bool,
    pub log_active: bool,
    pub recording_active: bool,
    pub multiexec_excluded: bool,
    pub can_detach: bool,
    pub test_connection_available: bool,
    pub save_to_hosts_available: bool,
}

/// The tab bar's context menu, in the order and with the texts of `tabMenuEntries`.
pub fn tab_menu(input: &TabMenuInput) -> Vec<MenuItem> {
    let log = if input.log_active {
        MenuItem::action("log", "Stop session log", "process-stop")
    } else {
        MenuItem::action("log", "Log output to file…", "document-save")
    };
    let rec = if input.recording_active {
        MenuItem::action("record", "Stop recording", "media-playback-stop")
    } else {
        MenuItem::action("record", "Record (asciinema)…", "media-record")
    };
    let rename = MenuItem::action("rename", "Rename tab…", "edit-rename");
    let close = MenuItem::action("close", "Close tab", "tab-close");
    let dup =
        MenuItem::action("duplicate", "Duplicate tab", "tab-duplicate").enabled(input.embedded);
    let reconnect =
        MenuItem::action("reconnect", "Reconnect", "view-refresh").enabled(input.embedded);
    let add_to_hosts = MenuItem::action("add_to_hosts", "Add to Hosts…", "list-add")
        .enabled(input.save_to_hosts_available);
    if input.detached {
        let mut out = vec![
            MenuItem::action("attach", "Attach to main window", "window-restore"),
            rename,
        ];
        if input.embedded {
            out.push(dup);
            out.push(reconnect);
        }
        if input.has_conn {
            out.push(add_to_hosts);
        }
        if input.embedded {
            out.push(MenuItem::Separator);
            out.push(log);
            out.push(rec);
        }
        out.push(MenuItem::Separator);
        out.push(close);
        return out;
    }
    let mut out = vec![rename, dup, reconnect];
    if input.has_conn {
        out.push(
            MenuItem::action("test_connection", "Test connection…", "network-connect")
                .enabled(input.test_connection_available),
        );
        out.push(add_to_hosts);
    }
    out.push(MenuItem::Separator);
    if input.embedded && input.has_conn {
        out.push(
            MenuItem::action("multiexec_exclude", "Exclude from MultiExec", "system-run")
                .checked(input.multiexec_excluded),
        );
    }
    if input.embedded {
        out.push(log);
        out.push(rec);
    }
    out.push(MenuItem::Separator);
    out.push(
        MenuItem::action("detach", "Detach to window", "window-new").enabled(input.can_detach),
    );
    out.push(MenuItem::action(
        "split_left",
        "Split left",
        "view-split-left-right",
    ));
    out.push(MenuItem::action(
        "split_right",
        "Split right",
        "view-split-left-right",
    ));
    out.push(MenuItem::action(
        "split_up",
        "Split up",
        "view-split-top-bottom",
    ));
    out.push(MenuItem::action(
        "split_down",
        "Split down",
        "view-split-top-bottom",
    ));
    out.push(MenuItem::action("close_pane", "Close pane", "view-close"));
    out.push(MenuItem::Separator);
    out.push(close);
    out
}

/// The "+" button's press-and-hold menu: the default shell, then the others when there is a
/// choice (Linux: /etc/shells; Windows: cmd, PowerShell and WSL, the missing ones greyed out).
/// The theme icon lookup stays in QML; here only the base name.
pub fn shell_menu(shells: &[LocalShell]) -> Vec<MenuItem> {
    let mut out = vec![MenuItem::action("local_shell", "Local shell", SHELL_ICON)];
    if shells.len() > 1 || shells.iter().any(|s| !s.available()) {
        out.push(MenuItem::Separator);
        for s in shells {
            out.push(
                MenuItem::action(&format!("shell:{}", s.id), &s.label, "").enabled(s.available()),
            );
        }
    }
    out
}
