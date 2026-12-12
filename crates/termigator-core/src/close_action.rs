//! What the main window's close button (and Alt+F4, and any other window-manager close request)
//! does: ask, hide the window in the system tray, or exit.
//!
//! Stored as `window.close_action` in config.yaml: `ask` (default), `tray` or `exit`. Older
//! configs only had the `window.close_to_tray` flag; while `close_action` is missing, a true flag
//! still means [`CloseAction::Tray`]. [`set`] writes the new key and drops the old one, so the two
//! never disagree. File → Quit and the tray's Exit always exit; this choice is only the close
//! button's. What a window-manager close request then does is [`close_step`].
//!
//! Tests: `tests/close_action.rs`.

use crate::config::doc::Value;
use crate::config::model::{section, strip_space, truthy, value_str};

/// The `window` key of the choice.
pub const KEY: &str = "close_action";
/// The `window` flag older configs used (true = [`CloseAction::Tray`]).
pub const LEGACY_KEY: &str = "close_to_tray";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CloseAction {
    /// The close dialog: Hide in Tray, Exit or Cancel.
    #[default]
    Ask,
    /// Hide the window; sessions, transfers and tunnels keep running.
    Tray,
    /// Quit, as File → Quit does.
    Exit,
}

impl CloseAction {
    /// The stored spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            CloseAction::Ask => "ask",
            CloseAction::Tray => "tray",
            CloseAction::Exit => "exit",
        }
    }

    /// `ask` / `tray` / `exit` (any case, surrounding space ignored); `None` for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        match strip_space(text).to_lowercase().as_str() {
            "ask" => Some(CloseAction::Ask),
            "tray" => Some(CloseAction::Tray),
            "exit" => Some(CloseAction::Exit),
            _ => None,
        }
    }
}

/// `window.close_action`; when it is missing or unknown, [`CloseAction::Tray`] for a true legacy
/// `window.close_to_tray`, else [`CloseAction::Ask`].
pub fn configured(cfg: &Value) -> CloseAction {
    let w = section(cfg, "window");
    if let Some(action) = w
        .get(KEY)
        .filter(|v| truthy(v))
        .and_then(|v| CloseAction::parse(&value_str(v)))
    {
        return action;
    }
    if w.get(LEGACY_KEY).is_some_and(truthy) {
        CloseAction::Tray
    } else {
        CloseAction::Ask
    }
}

/// The window's situation at a close request (what `requestClose()` knows) plus the configured
/// [`CloseAction`]: everything [`close_step`] needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloseState {
    /// `finishClose()` already ran: later close requests do nothing.
    pub closed_for_good: bool,
    /// Logout / shutdown: no question the session manager would have to wait for.
    pub session_ending: bool,
    /// One of the close dialogs (the choice or the quit question) is open.
    pub dialog_open: bool,
    /// There is a tray icon to bring the window back with.
    pub tray_ready: bool,
    /// The configured close button's choice.
    pub action: CloseAction,
}

/// Which branch of the window's `requestClose()` runs, in its exact order: a closed window
/// ignores the request; a session ending closes without asking; an open close dialog is never
/// replaced (the request only raises the window); then the configured action — hide in the tray
/// (with a tray icon to bring the window back), quit (File → Quit's question may still ask) or
/// the close dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseStep {
    /// The window is closing for good already: nothing to do.
    Ignore,
    /// Close without asking (logout / shutdown).
    Finish,
    /// A close dialog is open: bring the window forward, never a second dialog.
    Raise,
    /// Hide the window in the tray; sessions, transfers and tunnels keep running.
    HideToTray,
    /// Quit like File → Quit does.
    Quit,
    /// Open the close dialog: Hide in Tray, Exit or Cancel.
    AskChoice,
}

impl CloseStep {
    /// The spelling the app controller hands QML ("ignore", "finish", "raise", "tray",
    /// "exit" or "ask").
    pub fn as_str(self) -> &'static str {
        match self {
            CloseStep::Ignore => "ignore",
            CloseStep::Finish => "finish",
            CloseStep::Raise => "raise",
            CloseStep::HideToTray => "tray",
            CloseStep::Quit => "exit",
            CloseStep::AskChoice => "ask",
        }
    }
}

/// [`state`]'s next step ([`CloseStep`]). Without a tray icon to bring the window back, hiding
/// it would strand it and the dialog has nothing to offer: any configured choice quits.
pub fn close_step(state: &CloseState) -> CloseStep {
    if state.closed_for_good {
        return CloseStep::Ignore;
    }
    if state.session_ending {
        return CloseStep::Finish;
    }
    if state.dialog_open {
        return CloseStep::Raise;
    }
    match state.action {
        CloseAction::Tray if state.tray_ready => CloseStep::HideToTray,
        CloseAction::Ask if state.tray_ready => CloseStep::AskChoice,
        CloseAction::Tray | CloseAction::Ask | CloseAction::Exit => CloseStep::Quit,
    }
}

/// Stores `action` as `window.close_action` (the key appended when new) and removes the legacy
/// `window.close_to_tray`. Nothing changes when `action` is already in effect, so a config that
/// never chose keeps its text as written.
pub fn set(cfg: &mut Value, action: CloseAction) {
    if configured(cfg) == action {
        return;
    }
    let key = |t: &str| Value::Str(t.to_owned());
    if !matches!(cfg, Value::Map(_)) {
        *cfg = Value::Map(Vec::new());
    }
    let Value::Map(top) = cfg else { return };
    let at = top
        .iter()
        .position(|(k, _)| *k == key("window"))
        .unwrap_or_else(|| {
            top.push((key("window"), Value::Null));
            top.len() - 1
        });
    if !matches!(top[at].1, Value::Map(_)) {
        top[at].1 = Value::Map(Vec::new());
    }
    let Value::Map(pairs) = &mut top[at].1 else {
        return;
    };
    pairs.retain(|(k, _)| *k != key(LEGACY_KEY));
    let value = Value::Str(action.as_str().to_owned());
    match pairs.iter_mut().find(|(k, _)| *k == key(KEY)) {
        Some((_, slot)) => *slot = value,
        None => pairs.push((key(KEY), value)),
    }
}
