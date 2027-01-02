//! The main window's logic, without Qt: `AppController`'s invokables
//! (`termigator/src/shell_qobj.rs`) are thin conversions over this module.
//!
//! Everything here reads or writes the merged config ([`Value`]): follow-the-terminal mode, the
//! geometry, placement and dialog sizes the window remembers, the close question, the setup
//! state, and the About / action table / shortcut payloads QML shows.

use std::path::{Path, PathBuf};

use serde_json::json;

use crate::actions::{self, Context};
use crate::config::doc::{Value, set_in};
use crate::config::model::{section, strip_space, truthy, value_int, value_str};
use crate::paths::Paths;
use crate::update_check;

/// `window.quick_style` of the "Termigator" look: the QML module of our own Qt Quick Controls style.
pub const OWN_STYLE: &str = "Termigator.Style";

fn key(text: &str) -> Value {
    Value::Str(text.to_owned())
}

fn remove_key(cfg: &mut Value, name: &str) {
    if let Value::Map(pairs) = cfg {
        pairs.retain(|(k, _)| *k != key(name));
    }
}

pub fn window_bool(cfg: &Value, name: &str, default: bool) -> bool {
    section(cfg, "window").get(name).map_or(default, truthy)
}

pub fn window_int(cfg: &Value, name: &str, default: i64) -> i64 {
    section(cfg, "window")
        .get(name)
        .filter(|v| truthy(v))
        .and_then(value_int)
        .unwrap_or(default)
}

/// `follow_konsole` is set and `xdotool` is available.
pub fn follow_wanted(cfg: &Value, xdotool_found: bool) -> bool {
    window_bool(cfg, "follow_konsole", false) && xdotool_found
}

/// `follow_poll_ms` (default 500); a QTimer interval below 1 ms would spin.
pub fn follow_interval_ms(cfg: &Value) -> i32 {
    i32::try_from(window_int(cfg, "follow_poll_ms", 500).max(1)).unwrap_or(500)
}

/// Below the terminal window (2 px gap), horizontally centred on
/// it but never left of its edge. `None` when the numbers do not fit an `i32`.
pub fn follow_target(geo: (i64, i64, i64, i64), frame_width: i32) -> Option<(i32, i32)> {
    let (x, y, w, h) = geo;
    let dx = (w - i64::from(frame_width)).div_euclid(2).max(0);
    Some((i32::try_from(x + dx).ok()?, i32::try_from(y + h + 2).ok()?))
}

/// The command-line flag of that new process: reopen `last_session` once, whatever
/// `window.session_restore` says.
pub const RESTORE_ARG: &str = "--restore-session";

/// Whether `last_session` is written on exit: `window.session_restore`, or a restart
/// (`restarting`: the user asked for one in this run).
pub fn keep_session(cfg: &Value, restarting: bool) -> bool {
    restarting || window_bool(cfg, "session_restore", false)
}

/// Saves the window geometry plus the `last_session` part of the close handling.
pub fn save_window_state(
    cfg: &mut Value,
    restarting: bool,
    width: i32,
    height: i32,
    list_width: i32,
) {
    if !keep_session(cfg, restarting) {
        remove_key(cfg, "last_session");
    }
    set_in(cfg, &["window", "width"], Value::Int(width.into()));
    set_in(cfg, &["window", "height"], Value::Int(height.into()));
    if list_width > 0 {
        set_in(
            cfg,
            &["window", "list_width"],
            Value::Int(list_width.into()),
        );
    }
}

/// `window.maximized`, and `window.x` / `window.y` of the normal geometry when `pos` is given
/// (Windows: the window manager does not place a window there; Wayland ignores positions).
pub fn set_window_placement(cfg: &mut Value, pos: Option<(i32, i32)>, maximized: bool) {
    set_in(cfg, &["window", "maximized"], Value::Bool(maximized));
    if let Some((x, y)) = pos {
        set_in(cfg, &["window", "x"], Value::Int(x.into()));
        set_in(cfg, &["window", "y"], Value::Int(y.into()));
    }
}

/// On close: what is still running, when the general setting or a label asks about it.
pub fn close_question(
    cfg: &Value,
    sessions: i32,
    transfers: i32,
    tunnels: i32,
    running: &[crate::panes::actions::RunningTab<'_>],
) -> Option<String> {
    let (labels, other_sessions) = crate::panes::actions::labelled_sessions(cfg, running);
    if labels.is_empty()
        && ((sessions <= 0 && transfers <= 0 && tunnels <= 0)
            || !window_bool(cfg, "confirm_close", true))
    {
        return None;
    }
    let what = running_lines(sessions, transfers, tunnels, other_sessions);
    Some(format!("{what}.\nClose the window and end them?{labels}"))
}

/// The close dialog's details: what Exit ends and Hide in Tray keeps; "" when nothing runs.
pub fn close_choice_details(
    cfg: &Value,
    sessions: i32,
    transfers: i32,
    tunnels: i32,
    running: &[crate::panes::actions::RunningTab<'_>],
) -> String {
    let (labels, other_sessions) = crate::panes::actions::labelled_sessions(cfg, running);
    let what = running_lines(sessions, transfers, tunnels, other_sessions);
    if what.is_empty() {
        return String::new();
    }
    format!("{what}.\nExit ends them; in the tray they keep running.{labels}")
}

/// One line per kind of work still running (none for a zero count).
fn running_lines(sessions: i32, transfers: i32, tunnels: i32, other_sessions: usize) -> String {
    let mut what = Vec::new();
    if sessions > 0 {
        what.push(format!("{sessions} embedded session(s) are still running"));
    }
    if other_sessions > 0 {
        what.push(format!(
            "{other_sessions} other session(s) are still running"
        ));
    }
    if transfers > 0 {
        what.push(format!(
            "{transfers} file transfer(s) are still in progress"
        ));
    }
    if tunnels > 0 {
        what.push(format!("{tunnels} tunnel(s) will be stopped"));
    }
    what.join("\n")
}

pub fn dialog_size(cfg: &Value, name: &str) -> Option<(i32, i32)> {
    let entry = section(cfg, "window").get("dialog_sizes")?.get(name)?;
    let dim = |k| {
        entry
            .get(k)
            .and_then(value_int)
            .and_then(|v| i32::try_from(v).ok())
            .filter(|v| *v > 0)
    };
    Some((dim("width")?, dim("height")?))
}

pub fn set_dialog_size(cfg: &mut Value, name: &str, width: i32, height: i32) {
    let size = Value::Map(vec![
        (key("width"), Value::Int(width.into())),
        (key("height"), Value::Int(height.into())),
    ]);
    set_in(cfg, &["window", "dialog_sizes", name], size);
}

/// `window.setup_done`: how Settings → Set Up Termigator stands (see [`setup_state`]). Not in the
/// defaults table: a default would be stripped on save, and the answer lost.
pub const SETUP_DONE_KEY: &str = "setup_done";

/// At start: without a `config.yaml` this is the first run, noted as "not answered yet" so that
/// whatever saves the config before the answer (an import, quitting) does not make the next start
/// look like an update from a version without the key.
///
/// The first run also takes our own look. It is stored here instead of being the default of
/// `window.quick_style`, so a config from before it keeps the look it had.
pub fn begin_setup(cfg: &mut Value, paths: &Paths) {
    if !paths.config_path.is_file() && setup_state(cfg) == "offer" {
        set_in(cfg, &["window", SETUP_DONE_KEY], Value::Bool(false));
        use_own_style(cfg);
    }
}

/// The Termigator style from the next start on.
pub fn use_own_style(cfg: &mut Value) {
    set_in(
        cfg,
        &["window", "quick_style"],
        Value::Str(OWN_STYLE.to_owned()),
    );
}

/// `window.look_offered`: the banner that offers the Termigator style was answered.
pub const LOOK_OFFERED_KEY: &str = "look_offered";

/// Whether to offer the Termigator style: once, to who runs another one and has nothing else to
/// answer about the setup.
pub fn offer_look(cfg: &Value) -> bool {
    let style = section(cfg, "window").get("quick_style").map(value_str);
    setup_state(cfg) == "done"
        && !window_bool(cfg, LOOK_OFFERED_KEY, false)
        && !style.is_some_and(|s| strip_space(&s).eq_ignore_ascii_case(OWN_STYLE))
}

/// "first": the first run, not answered yet (the setup window opens, the update check waits for
/// it); "offer": a config from before the key (a banner offers the setup once); "done".
pub fn setup_state(cfg: &Value) -> &'static str {
    match cfg.get("window").and_then(|w| w.get(SETUP_DONE_KEY)) {
        None | Some(Value::Null) => "offer",
        Some(v) if truthy(v) => "done",
        Some(_) => "first",
    }
}

/// Whether a "6.10.2"-style version is at least `want` (missing parts count as 0).
pub fn qt_at_least(version: &str, want: [u32; 3]) -> bool {
    let mut have = [0; 3];
    for (slot, part) in have.iter_mut().zip(version.split('.')) {
        *slot = part.parse().unwrap_or(0);
    }
    have >= want
}

/// Help → About Termigator (the toolkit line names what Rust uses).
pub fn about_html(version: &str, qt: &str) -> String {
    let repo = env!("CARGO_PKG_REPOSITORY");
    format!(
        "<h3>Termigator {version}</h3><p>SSH, RDP, VNC, Telnet and serial sessions with an embedded \
         terminal: a session manager for Linux and Windows.</p>\
         <p>Qt {qt} · Ghostty terminal engine · Rust</p><p>MIT License</p>\
         <p><a href=\"{repo}\">{repo}</a></p>"
    )
}

/// About's line on updates: the latest release the last check found against this version.
pub fn about_update_html(current: &str, latest: Option<&update_check::Release>) -> String {
    match latest {
        Some(r) if update_check::is_newer(&r.version, current) => format!(
            "<p><b>Termigator {} is available</b>: Help → Check for Updates.</p>",
            r.version
        ),
        Some(_) => "<p>This is the latest release.</p>".to_owned(),
        None => String::new(),
    }
}

fn context_name(c: Context) -> &'static str {
    match c {
        Context::Window => "window",
        Context::HostList => "hostList",
        Context::Terminal => "terminal",
        Context::DetachedWindow => "detachedWindow",
        Context::DisplayOnly => "displayOnly",
    }
}

/// The action table for `ShellActions.qml` as JSON: `{menus: [...], menuIcons: {menu: icon},
/// actions: [...]}`; `icon` resolves `a|b`.
pub fn actions_json_value(icon: &dyn Fn(&str) -> String) -> serde_json::Value {
    let list: Vec<_> = actions::ACTIONS
        .iter()
        .map(|a| {
            json!({
                "id": a.id,
                "menu": a.menu,
                "text": a.text,
                "icon": if a.icon.is_empty() { String::new() } else { icon(a.icon) },
                "keys": a.keys,
                "context": context_name(a.context),
                "sep": a.sep_before,
                "checkable": a.checkable,
                "submenu": a.submenu,
                "tip": a.tip,
            })
        })
        .collect();
    let menu_icons: serde_json::Map<String, serde_json::Value> = actions::MENUS
        .iter()
        .map(|m| ((*m).to_owned(), json!(icon(actions::menu_icon(m)))))
        .collect();
    json!({ "menus": actions::MENUS, "menuIcons": menu_icons, "actions": list })
}

/// `{rows, keys, mouse, detachedMouse}` with the bindings `b`:
/// - `rows`: Settings → Configure Keyboard Shortcuts, `[{menu, text, id, keys, defaults}]` (`id` "" = fixed keys);
/// - `keys`: `{id: [key sequences]}` of every editable action, without the mouse gestures;
/// - `mouse` / `detachedMouse`: `{gesture: id}` for the input filter of the main window / a
///   detached window (the terminal commands in both; a window's own action wins a shared gesture);
/// - `altLetters` / `detachedAltLetters`: `{"Alt+B": id}`, the letters and digits bound with Alt in
///   that window; a focused terminal runs these itself (TerminalView.qml).
pub fn shortcuts_json_value(b: &actions::Bindings) -> serde_json::Value {
    use serde_json::Map;
    let rows: Vec<_> = actions::shortcut_rows(b)
        .into_iter()
        .map(|r| {
            let defaults = actions::by_id(r.id).map_or(&[][..], |a| a.keys);
            json!({"menu": r.menu, "text": r.text, "id": r.id, "keys": r.keys, "defaults": defaults})
        })
        .collect();
    let (mut keys, mut mouse, mut detached) = (Map::new(), Map::new(), Map::new());
    let (mut alt, mut detached_alt) = (Map::new(), Map::new());
    for a in actions::ACTIONS.iter().filter(|a| actions::editable(a)) {
        let all = actions::keys_of(a, b);
        let typed: Vec<_> = all.iter().filter(|k| !actions::is_mouse(k)).collect();
        keys.insert(a.id.to_owned(), json!(typed));
        for k in typed.iter().filter_map(|k| actions::alt_letter(k)) {
            let window = if a.context == Context::DetachedWindow {
                &mut detached_alt
            } else {
                &mut alt
            };
            window.entry(k).or_insert(json!(a.id));
        }
        for g in all.iter().filter_map(|k| actions::mouse_gesture(k)) {
            if a.context == Context::DetachedWindow {
                detached.insert(g, json!(a.id));
                continue;
            }
            if a.context == Context::DisplayOnly {
                detached.entry(g.clone()).or_insert(json!(a.id));
            }
            mouse.entry(g).or_insert(json!(a.id));
        }
    }
    json!({"rows": rows, "keys": keys, "mouse": mouse, "detachedMouse": detached,
        "altLetters": alt, "detachedAltLetters": detached_alt})
}

/// [`actions::binding_conflicts`] with the actions' names.
pub fn conflicts_json(b: &actions::Bindings) -> serde_json::Value {
    let name = |id: &str| {
        actions::by_id(id)
            .map(|a| {
                actions::strip_mnemonics(a.text)
                    .trim_end_matches('…')
                    .to_owned()
            })
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| match id.split_once('.') {
                // The fixed keys (bound in their QML, `actions::editable` = false).
                Some(("files", _)) => "Files (fixed key)".to_owned(),
                Some(("commander", _)) => "Commander (fixed key)".to_owned(),
                Some(("hostlist", _)) => "Host list (fixed key)".to_owned(),
                _ => id.to_owned(),
            })
    };
    json!(
        actions::binding_conflicts(b)
            .into_iter()
            .map(|c| json!({
                "key": c.key,
                "first": c.first,
                "second": c.second,
                "firstKey": c.first_key,
                "secondKey": c.second_key,
                "firstText": name(c.first),
                "secondText": name(c.second),
            }))
            .collect::<Vec<_>>()
    )
}

pub const THEME_ICON_NAME: &str = "termigator";

/// Where the tray icon comes from: the installed theme icon first, then the build tree's file
/// (development run), else nothing (QML falls back to `utilities-terminal`).
#[derive(Debug, PartialEq, Eq)]
pub enum TrayIcon {
    Theme(&'static str),
    File(PathBuf),
    /// The PNG compiled into the binary (build.rs): an installed build without the hicolor
    /// theme icon, e.g. on Windows.
    Bundled,
}

/// The tray icon source from the theme lookup's answer and the build tree's file.
pub fn choose_tray_icon(theme_has_icon: bool, dev_file: &Path) -> TrayIcon {
    if theme_has_icon {
        TrayIcon::Theme(THEME_ICON_NAME)
    } else if dev_file.is_file() {
        TrayIcon::File(dev_file.to_path_buf())
    } else {
        TrayIcon::Bundled
    }
}

#[cfg(test)]
mod tests;
