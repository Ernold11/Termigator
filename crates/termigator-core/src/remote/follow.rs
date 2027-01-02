//! Per-terminal-tab follow state of the Files panel (R21).
//!
//! The panel keeps its position per terminal tab: Follow on/off, paused, the folder the tab's
//! terminal last reported (OSC 7) and the remote folder Files showed when the tab was left.
//! [`FollowBook`] is the pure state, owned by the browsing service (`super::files`); whether a
//! reported folder is actually followed (Navigate / Deferred / Ignore) is
//! [`PanelState::follow_directory`]'s call (`super::panel`).

use std::collections::HashMap;

/// The follow state of a panel that belongs to no terminal tab (a Files tab of its own): it
/// keeps the old single follow state, `activate` never selects it.
pub const PANEL_TAB: i64 = i64::MIN;

/// Follow state of one terminal tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabFollow {
    /// The Follow switch: on = go where the tab's terminal cd's to.
    pub follow: bool,
    /// The user went to another folder in Files: following waits (the button shows off
    /// meanwhile); a cd in the terminal to another folder, or the button, takes it back up.
    pub paused: bool,
    /// The folder the tab's terminal last reported; "" until one did.
    pub terminal_dir: String,
    /// The remote folder Files showed when this tab was left.
    pub shown_dir: Option<String>,
}

impl Default for TabFollow {
    /// A new tab starts as today: following on, not paused, nothing reported or shown yet.
    fn default() -> Self {
        Self {
            follow: true,
            paused: false,
            terminal_dir: String::new(),
            shown_dir: None,
        }
    }
}

/// What [`FollowBook::activate`] decided for the newly active tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activated {
    /// The tab's Follow switch (the button shows off while paused).
    pub follow: bool,
    /// Whether following waits on this tab.
    pub paused: bool,
    /// The folder the tab's terminal last reported.
    pub terminal_dir: String,
    /// Where to go: follow on → the tab's terminal folder; paused or off → what Files showed
    /// there. `None` = nothing known, the panel stays as it is.
    pub go_to: Option<String>,
}

/// The follow state of every terminal tab the panel saw, and which one is active.
#[derive(Debug, Default)]
pub struct FollowBook {
    tabs: HashMap<i64, TabFollow>,
    active: Option<i64>,
}

impl FollowBook {
    /// The active tab, or the implicit one of a panel without tabs ([`PANEL_TAB`]).
    fn active_id(&self) -> i64 {
        self.active.unwrap_or(PANEL_TAB)
    }

    /// The active tab's state, the defaults when the tab has none yet.
    fn entry(&self) -> TabFollow {
        self.tabs
            .get(&self.active_id())
            .cloned()
            .unwrap_or_default()
    }

    /// The active tab's entry (the implicit one when never activated), created on use.
    fn entry_mut(&mut self) -> &mut TabFollow {
        let tab = self.active_id();
        self.tabs.entry(tab).or_default()
    }

    /// The button's switch of the active tab: off while paused.
    pub fn follow_on(&self) -> bool {
        let e = self.entry();
        e.follow && !e.paused
    }

    /// Whether following waits: the user browsed elsewhere in Files and the terminal has not
    /// cd'd since.
    pub fn follow_paused(&self) -> bool {
        self.entry().paused
    }

    /// The folder the active tab's terminal last reported, "" when none did.
    pub fn terminal_dir(&self) -> &str {
        self.tabs
            .get(&self.active_id())
            .map(|e| e.terminal_dir.as_str())
            .unwrap_or("")
    }

    /// The folder Files shows belongs to the tab being left: stored as its `shown_dir`.
    pub fn leaving(&mut self, dir: &str) {
        if dir.is_empty() {
            return;
        }
        self.entry_mut().shown_dir = Some(dir.to_owned());
    }

    /// The Files tab switched to `tab`; `leaving_dir` (the panel's current folder) is stored
    /// as the previously active tab's `shown_dir` first. Returns the new tab's state and
    /// where to go: follow on → its terminal folder, paused or off → what Files showed there.
    pub fn activate(&mut self, tab: i64, leaving_dir: Option<&str>) -> Activated {
        if let Some(dir) = leaving_dir {
            self.leaving(dir);
        }
        self.active = Some(tab);
        let e = self.tabs.entry(tab).or_default();
        let go_to = if e.follow && !e.paused && !e.terminal_dir.is_empty() {
            Some(e.terminal_dir.clone())
        } else if e.follow && e.paused || !e.follow {
            e.shown_dir.clone()
        } else {
            None // following on, no folder reported yet: stay as today
        };
        Activated {
            follow: e.follow,
            paused: e.paused,
            terminal_dir: e.terminal_dir.clone(),
            go_to,
        }
    }

    /// The active tab's terminal reported `path` (every prompt reports it, changed or not):
    /// the folder is remembered, a different one than before ends a pause, and when following is on the
    /// answer is the folder to follow to.
    pub fn terminal_reported(&mut self, path: &str) -> Option<String> {
        if path.is_empty() {
            return None;
        }
        let e = self.entry_mut();
        // The first report is where the shell started, not a cd: a slow shell (PowerShell) sends it
        // after the user has gone elsewhere in Files.
        let cd = !e.terminal_dir.is_empty() && path != e.terminal_dir;
        e.terminal_dir = path.to_owned();
        if cd {
            e.paused = false;
        }
        (e.follow && !e.paused).then(|| path.to_owned())
    }

    /// The user went to another folder in Files: following pauses while it is on.
    pub fn user_navigated(&mut self) {
        let e = self.entry_mut();
        if e.follow && !e.paused {
            e.paused = true;
        }
    }

    /// The Follow button clicked: on resumes (the terminal's folder if known), off stops
    /// following until clicked again.
    pub fn set_follow(&mut self, on: bool) -> Option<String> {
        let e = self.entry_mut();
        e.follow = on;
        e.paused = false;
        (on && !e.terminal_dir.is_empty()).then(|| e.terminal_dir.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_report_keeps_a_pause() {
        let mut book = FollowBook::default();
        book.activate(1, None);
        book.user_navigated();
        assert_eq!(book.terminal_reported("/home/u"), None);
        assert!(book.follow_paused());
        assert_eq!(book.terminal_reported("/srv").as_deref(), Some("/srv"));
        assert!(!book.follow_paused());
    }

    /// The R21 scenario: two tabs on one folder; browsing elsewhere pauses tab A, tab B goes
    /// to its own terminal folder, back to A goes to the folder Files showed there and keeps
    /// the pause; a cd in the terminal to another folder ends it.
    #[test]
    fn follow_per_tab_scenario() {
        let mut book = FollowBook::default();
        book.activate(1, None);
        assert_eq!(book.terminal_reported("/tmp").as_deref(), Some("/tmp"));
        // The user went to /etc in Files: paused.
        book.user_navigated();
        // Switch to tab 2: a new tab, no terminal folder of its own yet.
        let a = book.activate(2, Some("/etc"));
        assert!(a.follow && !a.paused && a.go_to.is_none());
        assert!(book.follow_on());
        // Tab 2's shell reports /tmp; Files follows it.
        assert_eq!(book.terminal_reported("/tmp").as_deref(), Some("/tmp"));
        // Back to tab 1: the folder Files showed there, and the pause kept.
        let a = book.activate(1, Some("/tmp"));
        assert_eq!(a.go_to.as_deref(), Some("/etc"));
        assert!(a.follow && a.paused);
        assert!(!book.follow_on());
        // A cd in tab 1 to another folder ends the pause.
        assert_eq!(book.terminal_reported("/var").as_deref(), Some("/var"));
        assert!(book.follow_on() && !book.follow_paused());
    }

    /// A prompt in the same folder keeps the pause, one in another folder ends it.
    #[test]
    fn only_a_different_folder_ends_a_pause() {
        let mut book = FollowBook::default();
        book.activate(1, None);
        book.terminal_reported("/tmp");
        book.user_navigated();
        assert_eq!(book.terminal_reported("/tmp"), None);
        assert!(book.follow_paused());
        assert_eq!(book.terminal_reported("/var").as_deref(), Some("/var"));
        assert!(book.follow_on() && !book.follow_paused());
    }

    /// The Follow button on goes to the terminal's folder at once; off never stays paused.
    #[test]
    fn set_follow_returns_the_terminal_folder() {
        let mut book = FollowBook::default();
        book.activate(1, None);
        assert_eq!(book.set_follow(true), None, "nothing reported yet");
        book.terminal_reported("/tmp");
        book.user_navigated();
        assert!(book.follow_paused());
        assert_eq!(book.set_follow(true).as_deref(), Some("/tmp"));
        assert!(book.follow_on() && !book.follow_paused());
        assert_eq!(book.set_follow(false), None);
        assert!(!book.follow_on() && !book.follow_paused());
        book.terminal_reported("/var");
        assert_eq!(book.set_follow(false), None);
        assert!(!book.follow_on(), "a report does not follow while off");
    }

    /// A tab the panel has not seen starts as today: following on, not paused.
    #[test]
    fn a_new_tab_gets_the_defaults() {
        let mut book = FollowBook::default();
        let a = book.activate(7, None);
        assert!(a.follow && !a.paused);
        assert!(a.terminal_dir.is_empty() && a.go_to.is_none());
        assert!(book.follow_on() && !book.follow_paused());
        assert_eq!(book.terminal_dir(), "");
    }

    /// `leaving_dir` lands on the tab being left, not on the one coming up.
    #[test]
    fn the_leaving_folder_is_stored_on_the_right_tab() {
        let mut book = FollowBook::default();
        book.activate(1, None);
        book.activate(2, Some("/a"));
        book.activate(1, Some("/b"));
        // Tab 2 has no terminal folder yet: nothing to go to.
        assert_eq!(book.activate(2, None).go_to, None);
        // Once paused, tab 2 goes back to the folder Files showed on it.
        book.terminal_reported("/t");
        book.user_navigated();
        book.activate(1, Some("/now"));
        let a = book.activate(2, None);
        assert_eq!(a.go_to.as_deref(), Some("/now"));
        assert!(a.paused);
    }

    /// A panel with no terminal tab of its own (a Files tab) keeps one follow state.
    #[test]
    fn a_panel_without_tabs_keeps_one_state() {
        let mut book = FollowBook::default();
        assert!(book.follow_on());
        book.user_navigated();
        assert!(book.follow_paused() && !book.follow_on());
        assert_eq!(book.set_follow(true), None);
        assert!(book.follow_on());
    }

    /// A prompt with no folder in it (`OSC 7` missing) neither follows nor ends a pause.
    #[test]
    fn an_empty_report_changes_nothing() {
        let mut book = FollowBook::default();
        book.activate(1, None);
        book.terminal_reported("/tmp");
        book.user_navigated();
        assert_eq!(book.terminal_reported(""), None);
        assert!(book.follow_paused());
        assert_eq!(book.terminal_dir(), "/tmp");
    }

    /// Browsing in Files while following is off leaves nothing to resume.
    #[test]
    fn navigating_with_follow_off_does_not_pause() {
        let mut book = FollowBook::default();
        book.activate(1, None);
        assert_eq!(book.set_follow(false), None);
        book.user_navigated();
        assert!(!book.follow_paused() && !book.follow_on());
    }

    /// A tab with following off returns to the folder Files showed there, whichever the tab's
    /// terminal did meanwhile.
    #[test]
    fn a_tab_with_follow_off_returns_to_where_files_was_left() {
        let mut book = FollowBook::default();
        book.activate(1, None);
        book.terminal_reported("/tmp");
        book.set_follow(false);
        assert_eq!(book.activate(2, Some("/etc")).go_to, None, "a new tab");
        let a = book.activate(1, None);
        assert!(!a.follow && !a.paused);
        assert_eq!(a.terminal_dir, "/tmp");
        assert_eq!(a.go_to.as_deref(), Some("/etc"));
    }

    /// An empty "folder being left" is not stored; a paused tab then has nowhere to go back to.
    #[test]
    fn an_empty_leaving_folder_is_not_stored() {
        let mut book = FollowBook::default();
        book.activate(1, None);
        book.terminal_reported("/tmp");
        book.user_navigated();
        book.leaving("");
        let a = book.activate(1, None);
        assert_eq!(a.go_to, None, "no folder was ever shown there");
        assert!(a.paused);
    }
}
