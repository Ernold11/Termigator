//! The terminal look and the bell: the appearance / option JSON (`look`) and the bell's
//! rate limit, whose rule lives in core (`session_state::bell_due`).

use std::collections::HashSet;
use std::time::Instant;

use cxx_qt_lib::{QString, QStringList, QVariant};
use serde_json::{Value as J, json};
use termigator_core::config::doc::Value;
use termigator_core::config::model::{
    COPY_ON_SELECT, DEFAULT_SCROLLBACK_LINES, launch_embedded_int, section, strip_space, truthy,
    value_int, value_str,
};
use termigator_core::konsole::{
    XdgDirs, choose_color_scheme, default_appearance, effective_font_size, pick_terminal_font,
};

use super::helpers::launch_options;
use super::qobject;

pub(super) fn opt_bool(lo: &Value, key: &str, default: bool) -> bool {
    lo.get(key).map_or(default, truthy)
}

/// `str(v or "").strip() or None`.
fn text_opt(v: Option<&Value>) -> Option<String> {
    let t = strip_space(&v.filter(|v| truthy(v)).map(value_str).unwrap_or_default()).to_owned();
    (!t.is_empty()).then_some(t)
}

/// The terminal look (appearance and terminal options) as JSON.
/// `installed` are the installed font families, `available` the terminal's colour schemes.
pub(super) fn look_json(
    lo: &Value,
    conn: Option<&Value>,
    available: &[String],
    dark: bool,
    installed: &HashSet<String>,
    xdg: &XdgDirs,
) -> J {
    // An entry's own font / scheme on top of the settings.
    let own = |k: &str| {
        conn.and_then(|c| c.get(k))
            .filter(|v| truthy(v))
            .or_else(|| lo.get(k))
    };
    let mut history = launch_embedded_int(
        lo,
        &["embedded_pyte_history", "pyte_history"],
        DEFAULT_SCROLLBACK_LINES,
    );
    if matches!(lo.get("scrollback_unlimited"), Some(Value::Bool(true))) {
        history = -1; // a negative size = unlimited (file-backed) history
    }
    let configured_size = own("font_size")
        .filter(|v| !matches!(v, Value::Null))
        .and_then(value_int);
    let konsole = default_appearance(xdg);
    let family = text_opt(own("font_family")).or(konsole.font_family.clone());
    let scheme = text_opt(own("color_scheme")).or(konsole.color_scheme.clone());
    // One setting for every tab (not the entry's own scheme): termigator_core::terminal_background.
    let background = termigator_core::terminal_background::configured(lo, xdg);
    json!({
        "history": history,
        "family": pick_terminal_font(family.as_deref(), installed),
        "size": effective_font_size(configured_size, konsole.font_size),
        "scheme": choose_color_scheme(available, scheme.as_deref(), dark).unwrap_or_default(),
        "blinking_cursor": opt_bool(lo, "blinking_cursor", false),
        "bracketed_paste": opt_bool(lo, "bracketed_paste", true),
        "confirm_multiline": opt_bool(lo, "confirm_multiline_paste", true),
        "copy_on_select": opt_bool(lo, "copy_on_select", COPY_ON_SELECT),
        "paste_on_right_click": opt_bool(lo, "paste_on_right_click", false),
        "paste_on_middle_click": opt_bool(lo, "paste_on_middle_click", true),
        "clipboard_write": opt_bool(lo, "allow_clipboard_write", true),
        "attention": opt_bool(lo, "tab_attention_marks", true),
        "opacity": background.opacity as f64 / 100.0,
        "blur": background.blur,
    })
}

thread_local! {
    static LAST_BELL: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// One bell sound per [`termigator_core::session_state::BELL_GAP`] at most: a shell that rings
/// on every failed completion, or a `cat` of a binary file, would otherwise play a burst. GUI
/// thread only (thread-local); the rule is core's, the remembered time is here.
pub(super) fn bell_due(now: Instant) -> bool {
    LAST_BELL.with(|last| {
        let due = termigator_core::session_state::bell_due(last.get(), now);
        if due {
            last.set(Some(now));
        }
        due
    })
}

impl qobject::TerminalCore {
    pub(super) fn look(
        &self,
        conn_json: &QString,
        available: &QStringList,
        dark: bool,
    ) -> QVariant {
        let conn: Option<Value> = crate::qml_json::value("look", &conn_json.to_string())
            .filter(J::is_object)
            .map(|j| Value::from_json(&j));
        let available: Vec<String> = available.iter().map(|s| s.to_string()).collect();
        let installed: HashSet<String> = qobject::installed_families()
            .iter()
            .map(|s| s.to_string())
            .collect();
        let lo = self.with_state(launch_options);
        let mut j = look_json(
            &lo,
            conn.as_ref(),
            &available,
            dark,
            &installed,
            &XdgDirs::from_env(),
        );
        let notify = self.with_state(|app| {
            section(&app.cfg, "window")
                .get("notify_on_disconnect")
                .is_some_and(truthy)
        });
        j["notify_on_disconnect"] = J::Bool(notify);
        crate::qml_variant::from_json(&j)
    }
}
