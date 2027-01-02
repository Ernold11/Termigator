//! Settings dialog : `PreferencesController`, exposed to QML as
//! `Termigator.PreferencesController`.
//!
//! The dialog (`qml/preferences/PreferencesDialog.qml`) keeps the edited draft; this object only
//! translates between the shared config (injected as an [`AppStateHandle`] in `initialize`,
//! borrowed only for one call) and a flat JSON draft whose keys are the config keys of
//! the `window` / `launch` sections. It holds no
//! copy of the config; saving is `controller.persist()` in QML, which emits `configChanged`.

use std::collections::BTreeSet;
use std::path::Path;
use std::pin::Pin;

use cxx_qt::CxxQtType;

use cxx_qt_lib::{QString, QStringList};
use serde_json::{Map, json};
use termigator_core::close_action::{self, CloseAction};
use termigator_core::config::doc::Value;
use termigator_core::config::environments;
use termigator_core::config::model::{
    COPY_ON_SELECT, DEFAULT_SCROLLBACK_LINES, default_config, normalize_terminal_mode, section,
    strip_space, truthy, value_int, value_str,
};
use termigator_core::hosttree;
use termigator_core::konsole::{XdgDirs, scheme_dirs};
use termigator_core::proto::rdp;
use termigator_core::quick_history;
use termigator_core::terminal_background::{self, BLUR_KEY, MIN_OPACITY, OPACITY_KEY};
use termigator_core::theme::{self, THEME_KEY};
use termigator_core::vault_config;
use termigator_core::window::LOOK_OFFERED_KEY;

use crate::inject::Injected;
use crate::shell_qobj::AppState;

/// The style used when nothing else is chosen: Kirigami's own Breeze look.
pub const DEFAULT_QUICK_STYLE: &str = if cfg!(windows) {
    "org.kde.breeze"
} else {
    "org.kde.desktop"
};

/// The Qt Quick Controls style `cfg` asks for: `window.quick_style`, else the default. (The
/// legacy `window.modern_style` key is ignored; there is no fallback for it any more.)
pub fn configured_style(cfg: &Value) -> String {
    style_for(
        &text_of(section(cfg, "window"), "quick_style"),
        cfg!(windows),
    )
}

/// [`configured_style`] of the stored text. On Windows a saved `org.kde.desktop` counts as the
/// default: without the GPL `breeze6.dll` it is drawn by the Windows 11 widget style.
fn style_for(chosen: &str, windows: bool) -> String {
    let chosen = strip_space(chosen);
    if chosen.is_empty() || (windows && chosen.eq_ignore_ascii_case("org.kde.desktop")) {
        let default = if windows {
            "org.kde.breeze"
        } else {
            "org.kde.desktop"
        };
        return default.to_owned();
    }
    chosen.to_owned()
}

/// `window.ui_theme`: "auto" (default; the desktop's light/dark preference), "light" or "dark".
pub fn configured_ui_theme(cfg: &Value) -> String {
    let chosen = text_of(section(cfg, "window"), "ui_theme");
    match strip_space(&chosen).to_lowercase().as_str() {
        t @ ("light" | "dark") => t.to_owned(),
        _ => "auto".to_owned(),
    }
}

/// `window.accent_color`: "#rrggbb" (lower case) chosen in Preferences, "desktop" for the desktop's
/// accent even where the theme has its own, or "" (default) for the theme's, else the desktop's.
/// Anything else counts as "".
pub fn configured_accent(cfg: &Value) -> String {
    accent_color(&text_of(section(cfg, "window"), "accent_color"))
}

/// `text` as "#rrggbb" in lower case or "desktop", or "" when it is neither.
fn accent_color(text: &str) -> String {
    let chosen = strip_space(text).to_lowercase();
    if chosen == "desktop" {
        return chosen;
    }
    let hex = chosen.strip_prefix('#').unwrap_or_default();
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        chosen
    } else {
        String::new()
    }
}

/// The style to start with: the configured one when it is installed, else the default when that
/// is (a Windows development machine may lack the built Breeze style), else `org.kde.desktop`.
pub fn startup_style(cfg: &Value, available: &[String]) -> String {
    installed_style(&configured_style(cfg), DEFAULT_QUICK_STYLE, available)
}

fn installed_style(wanted: &str, default: &str, available: &[String]) -> String {
    let find = |name: &str| available.iter().find(|s| s.eq_ignore_ascii_case(name));
    find(wanted)
        .or_else(|| find(default))
        .cloned()
        .unwrap_or_else(|| "org.kde.desktop".to_owned())
}

/// Stored when the log file field is left empty.
const LOG_TEMPLATE: &str = "~/termigator-logs/{label}/{date}_{time}.log";

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        type QStringList = cxx_qt_lib::QStringList;
    }

    #[namespace = "termigator::preferences"]
    unsafe extern "C++" {
        include!("termigator/src/preferences_native.h");
        #[rust_name = "monospace_families"]
        fn monospaceFamilies() -> QStringList;
        #[rust_name = "builtin_color_schemes"]
        fn builtinColorSchemes() -> QStringList;
        #[rust_name = "available_quick_styles"]
        fn availableQuickStyles() -> QStringList;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        type PreferencesController = super::PreferencesControllerRust;

        /// The page values of the current config as a JSON object.
        #[qinvokable]
        fn load(self: &PreferencesController) -> QString;

        /// The same for `default_config()` (Restore Defaults).
        #[qinvokable]
        fn defaults(self: &PreferencesController) -> QString;

        /// Writes a draft (JSON from `load` / `defaults`, edited) into the config's `window` and
        /// `launch` sections; not saved, call `persist` afterwards.
        #[qinvokable]
        fn apply(self: &PreferencesController, draft: &QString);

        /// Colour scheme names (compiled in + Konsole's directories), sorted ignoring case.
        #[qinvokable]
        fn color_schemes(self: &PreferencesController) -> QStringList;

        /// Fixed-pitch font families, for the Font combo.
        #[qinvokable]
        fn monospace_fonts(self: &PreferencesController) -> QStringList;

        /// Qt Quick Controls styles that are installed (the Style combo).
        #[qinvokable]
        fn quick_styles(self: &PreferencesController) -> QStringList;

        /// The style this process runs with (a changed choice applies after a restart).
        #[qinvokable]
        fn running_style(self: &PreferencesController) -> QString;

        /// The themes of the Termigator style (`termigator_core::theme::THEMES`) as a JSON array of
        /// `{id, name, dark, light, windows}` ([`theme_json`](super::theme_json)): the
        /// `{window, text, terminal, accent}` of its halves (`light` null: always dark; `accent`
        /// "": the desktop's) and whether its controls have the shape of Windows 11's.
        #[qinvokable]
        fn themes(self: &PreferencesController) -> QString;

        /// This process's windows have an alpha channel (on Windows only with a see-through
        /// terminal at start: changing that needs a restart there).
        #[qinvokable]
        fn alpha_windows(self: &PreferencesController) -> bool;

        /// The local shells of this machine, `[{id, label, available}]`, for the Windows choice
        /// of the default shell.
        #[qinvokable]
        fn local_shells(self: &PreferencesController) -> QString;
    }

    impl cxx_qt::Initialize for PreferencesController {}
}

#[derive(Default)]
pub struct PreferencesControllerRust {
    /// The handed-over application state, shared with the shell (injected in `initialize`):
    /// exactly the config `AppController` reads and QML saves with `controller.persist()`.
    deps: Injected,
}

impl cxx_qt::Initialize for qobject::PreferencesController {
    fn initialize(mut self: Pin<&mut Self>) {
        // Injected once, when QML constructs the controller: the same state `AppController`
        // reads and saves. There is no fallback — a missing `hand_over` fails here, loudly.
        self.as_mut().rust_mut().deps = Injected::from_root();
    }
}

impl PreferencesControllerRust {
    /// Runs `f` with the injected shared state (the config `AppController` persists). The
    /// borrow is held only inside `f` — no Qt call, signal emission or reentrant invokable
    /// happens while it is held (a violation panics on the `try_borrow_mut` guard); the look
    /// change of `apply` follows after it ends.
    fn with_state<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> R {
        let mut app = self.deps.state("PreferencesController");
        f(&mut app)
    }
}

impl qobject::PreferencesController {
    fn load(&self) -> QString {
        let json = self.with_state(|app| page_values(&app.cfg));
        QString::from(json.to_string().as_str())
    }

    fn defaults(&self) -> QString {
        QString::from(page_values(&default_config()).to_string().as_str())
    }

    fn apply(&self, draft: &QString) {
        // The draft comes from our own QML; a text that is not a JSON object changes nothing.
        let Some(draft) = crate::qml_json::value("apply", &draft.to_string()) else {
            return;
        };
        let look = self.with_state(|app| {
            let before = crate::look::choice(&app.cfg);
            apply_values(&mut app.cfg, &draft);
            let after = crate::look::choice(&app.cfg);
            (after != before).then_some(after)
        });
        // The theme, Light / Dark and the accent take effect at once (palette, Breeze style, icon theme).
        // Automatic inside a Plasma session keeps the look this process already has until a
        // restart, an accent chosen here aside.
        if let Some(choice) = look {
            crate::look::apply(&choice);
        }
    }

    fn color_schemes(&self) -> QStringList {
        let builtin: Vec<String> = qobject::builtin_color_schemes()
            .iter()
            .map(|s| s.to_string())
            .collect();
        let dirs = scheme_dirs(&XdgDirs::from_env());
        scheme_names(builtin, &dirs)
            .iter()
            .map(|s| QString::from(s.as_str()))
            .collect()
    }

    fn monospace_fonts(&self) -> QStringList {
        qobject::monospace_families()
    }

    fn quick_styles(&self) -> QStringList {
        qobject::available_quick_styles()
    }

    fn running_style(&self) -> QString {
        cxx_qt_lib::QQuickStyle::name()
    }

    fn themes(&self) -> QString {
        let all: Vec<_> = theme::THEMES.iter().map(theme_json).collect();
        QString::from(json!(all).to_string().as_str())
    }

    fn alpha_windows(&self) -> bool {
        crate::alpha_windows()
    }

    fn local_shells(&self) -> QString {
        let path = std::env::var("PATH").ok();
        let which = |n: &str| termigator_core::proto::ssh::which(n, path.as_deref());
        let shells = termigator_core::proto::local_shell::detect(&which);
        QString::from(crate::panes_qobj::local_shells_json(&shells).as_str())
    }
}

// ---- Pure logic (unit-tested below) ------------------------------------------------------

/// A theme as the Theme combo needs it.
fn theme_json(t: &theme::Theme) -> serde_json::Value {
    let hex = |c: theme::Rgb| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
    let half = |c: &theme::Colors| {
        json!({
            "window": hex(c.window),
            "text": hex(c.text),
            // Dark in the light half too.
            "terminal": hex(t.dark.field),
            "accent": c.accent.map(hex).unwrap_or_default(),
        })
    };
    json!({
        "id": t.id,
        "name": t.name,
        "dark": half(&t.dark),
        "light": t.light.as_ref().map(half),
        "windows": t.windows,
    })
}

/// The text of `v`, empty when it is missing or falsy.
fn text_of(sec: &Value, name: &str) -> String {
    sec.get(name)
        .filter(|v| truthy(v))
        .map(value_str)
        .unwrap_or_default()
}

/// `window.sidebar_side`: "right" puts the Hosts / Files dock right of the terminals; anything
/// else (missing, older configs) is the default "left".
pub fn sidebar_side(cfg: &Value) -> &'static str {
    if text_of(section(cfg, "window"), "sidebar_side")
        .trim()
        .eq_ignore_ascii_case("right")
    {
        "right"
    } else {
        "left"
    }
}

/// `launch.files_user_switch` (Terminal page): what the Files panel does when the terminal of an SSH
/// tab switches user (`sudo su func`) — "ask" (default), "always", "off".
const USER_SWITCH_KEY: &str = "files_user_switch";

fn user_switch_of(sec: &Value) -> String {
    user_switch_value(text_of(sec, USER_SWITCH_KEY))
}

fn user_switch_value(v: String) -> String {
    if matches!(v.as_str(), "always" | "off") {
        v
    } else {
        "ask".to_owned()
    }
}

/// `launch.rdp_resolution`: "screen" until chosen; "" is a choice too (the client's own default).
fn rdp_resolution_of(sec: &Value) -> String {
    match sec.get("rdp_resolution") {
        None | Some(Value::Null) => rdp::RDP_RESOLUTION_DEFAULT.to_owned(),
        Some(v) => strip_space(&value_str(v)).to_owned(),
    }
}

/// The truthiness of `sec[name]`, `default` when the key is missing.
/// `window.new_tab_picker`: File → New tab asks where to connect (issue #6). The QML side
/// (`PanesArea.readNewTabPicker`) has the same default: on Windows only.
const NEW_TAB_PICKER_KEY: &str = "new_tab_picker";

fn new_tab_picker(cfg: &Value) -> bool {
    flag_of(section(cfg, "window"), NEW_TAB_PICKER_KEY, cfg!(windows))
}

fn flag_of(sec: &Value, name: &str, default: bool) -> bool {
    sec.get(name).map_or(default, truthy)
}

/// `sec[name]` as an integer (`default` when missing, falsy or not a number), then a spin box's
/// clamp to `lo..=hi`.
fn number_of(sec: &Value, name: &str, default: i64, lo: i64, hi: i64) -> i64 {
    sec.get(name)
        .filter(|v| truthy(v))
        .and_then(value_int)
        .unwrap_or(default)
        .clamp(lo, hi)
}

/// What the dialog's widgets show for `cfg` .
pub fn page_values(cfg: &Value) -> serde_json::Value {
    let (w, l) = (section(cfg, "window"), section(cfg, "launch"));
    let mut v = Map::new();
    let mut put = |key: &str, value: serde_json::Value| {
        v.insert(key.to_owned(), value);
    };
    put(
        "font_family",
        json!(strip_space(&text_of(l, "font_family"))),
    );
    put("font_size", json!(number_of(l, "font_size", 0, 0, 72)));
    put(
        "color_scheme",
        json!(strip_space(&text_of(l, "color_scheme"))),
    );
    put(
        "blinking_cursor",
        json!(flag_of(l, "blinking_cursor", false)),
    );
    put("quick_style", json!(configured_style(cfg)));
    put("sidebar_side", json!(sidebar_side(cfg)));
    put(
        "sidebar_keep_tab",
        json!(flag_of(w, "sidebar_keep_tab", false)),
    );
    put("ui_theme", json!(configured_ui_theme(cfg)));
    put("accent_color", json!(configured_accent(cfg)));
    put(THEME_KEY, json!(theme::configured(cfg).id));
    put(
        "embedded_pyte_history",
        json!(number_of(
            l,
            "embedded_pyte_history",
            DEFAULT_SCROLLBACK_LINES,
            1_000,
            2_000_000
        )),
    );
    put(
        "scrollback_unlimited",
        json!(flag_of(l, "scrollback_unlimited", false)),
    );
    put(
        "bracketed_paste",
        json!(flag_of(l, "bracketed_paste", true)),
    );
    put(
        "tab_attention_marks",
        json!(flag_of(l, "tab_attention_marks", true)),
    );
    let background =
        terminal_background::configured(&crate::look::launch(cfg), &XdgDirs::from_env());
    put(OPACITY_KEY, json!(background.opacity));
    put(BLUR_KEY, json!(background.blur));
    put("bell_sound", json!(flag_of(l, "bell_sound", true)));
    put(
        "track_remote_folder",
        json!(flag_of(l, "track_remote_folder", true)),
    );
    put(
        "default_terminal",
        json!(normalize_terminal_mode(w.get("default_terminal"))),
    );
    put("shell", json!(text_of(l, "shell")));
    put("template", json!(text_of(l, "template")));
    put(
        "confirm_multiline_paste",
        json!(flag_of(l, "confirm_multiline_paste", true)),
    );
    put(
        "copy_on_select",
        json!(flag_of(l, "copy_on_select", COPY_ON_SELECT)),
    );
    put(
        "paste_on_right_click",
        json!(flag_of(l, "paste_on_right_click", false)),
    );
    put(
        "paste_on_middle_click",
        json!(flag_of(l, "paste_on_middle_click", true)),
    );
    put(
        "allow_clipboard_write",
        json!(flag_of(l, "allow_clipboard_write", true)),
    );
    put(
        "session_log_auto",
        json!(flag_of(l, "session_log_auto", false)),
    );
    put(
        "session_log_template",
        json!(text_of(l, "session_log_template")),
    );
    put(
        "session_log_strip_ansi",
        json!(flag_of(l, "session_log_strip_ansi", true)),
    );
    put(
        "session_log_timestamps",
        json!(flag_of(l, "session_log_timestamps", false)),
    );
    put("ssh_keepalive", json!(flag_of(l, "ssh_keepalive", true)));
    put(
        "ssh_keepalive_seconds",
        json!(number_of(l, "ssh_keepalive_seconds", 15, 3, 300)),
    );
    put(
        "probe_timeout",
        json!(number_of(l, "probe_timeout", 5, 1, 60)),
    );
    use termigator_core::connectivity::availability as status;
    put(status::ENABLED, json!(flag_of(l, status::ENABLED, false)));
    put(
        status::INTERVAL,
        json!(number_of(
            l,
            status::INTERVAL,
            status::DEFAULT_SECONDS,
            status::MIN_SECONDS,
            status::MAX_SECONDS
        )),
    );
    put("rdp_client", json!(text_of(l, "rdp_client")));
    put("rdp_resolution", json!(rdp_resolution_of(l)));
    put(USER_SWITCH_KEY, json!(user_switch_of(l)));
    put("vnc_client", json!(text_of(l, "vnc_client")));
    put("editor", json!(text_of(l, "editor")));
    put("tray_icon", json!(flag_of(w, "tray_icon", true)));
    put(
        close_action::KEY,
        json!(close_action::configured(cfg).as_str()),
    );
    put("show_recent", json!(flag_of(w, "show_recent", true)));
    put(
        hosttree::REMEMBER_FOLDERS_KEY,
        json!(hosttree::remembers_folders(cfg)),
    );
    put(NEW_TAB_PICKER_KEY, json!(new_tab_picker(cfg)));
    put(quick_history::LIMIT_KEY, json!(quick_history::limit(cfg)));
    put(
        "host_list_detailed",
        json!(flag_of(w, "host_list_detailed", false)),
    );
    put("confirm_close", json!(flag_of(w, "confirm_close", true)));
    put(
        "confirm_close_tab",
        json!(flag_of(w, "confirm_close_tab", true)),
    );
    put(
        "notify_on_disconnect",
        json!(flag_of(w, "notify_on_disconnect", false)),
    );
    put("check_updates", json!(flag_of(w, "check_updates", true)));
    put(
        "single_instance",
        json!(flag_of(w, "single_instance", true)),
    );
    put("always_on_top", json!(flag_of(w, "always_on_top", false)));
    put(
        "session_restore",
        json!(flag_of(w, "session_restore", false)),
    );
    put(
        "environment_frame",
        json!(flag_of(w, "environment_frame", false)),
    );
    put(
        "active_pane_line",
        json!(flag_of(w, "active_pane_line", true)),
    );
    put("animations", json!(flag_of(w, "animations", true)));
    put(
        "resource_footer",
        json!(flag_of(w, "resource_footer", true)),
    );
    let footer_place = if flag_of(w, "resource_footer_per_pane", false) {
        "panes"
    } else {
        "one"
    };
    put("resource_footer_place", json!(footer_place));
    let footer_style = if flag_of(w, "resource_footer_quiet", false) {
        "quiet"
    } else {
        "color"
    };
    put("resource_footer_style", json!(footer_style));
    put(
        vault_config::LOCK_ON_SLEEP_KEY,
        json!(flag_of(w, vault_config::LOCK_ON_SLEEP_KEY, true)),
    );
    // Text, like every choice of a combo box.
    put(
        vault_config::LOCK_IDLE_KEY,
        json!(vault_config::lock_idle_minutes(cfg).to_string()),
    );
    put(
        "environment_badge",
        json!(flag_of(w, "environment_badge", true)),
    );
    put(
        "environments",
        environments::to_json(&environments::list(cfg)),
    );
    serde_json::Value::Object(v)
}

/// `cfg[section][name] = value`; the section becomes a mapping if it is not one,
/// the key is appended when new.
fn store(cfg: &mut Value, sec: &str, name: &str, value: Value) {
    let key = |t: &str| Value::Str(t.to_owned());
    if !matches!(cfg, Value::Map(_)) {
        *cfg = Value::Map(Vec::new());
    }
    let Value::Map(top) = cfg else { return };
    let at = top
        .iter()
        .position(|(k, _)| *k == key(sec))
        .unwrap_or_else(|| {
            top.push((key(sec), Value::Null));
            top.len() - 1
        });
    if !matches!(top[at].1, Value::Map(_)) {
        top[at].1 = Value::Map(Vec::new());
    }
    let Value::Map(pairs) = &mut top[at].1 else {
        return;
    };
    match pairs.iter_mut().find(|(k, _)| *k == key(name)) {
        Some((_, slot)) => *slot = value,
        None => pairs.push((key(name), value)),
    }
}

/// Writes a draft into `cfg["window"]` / `cfg["launch"]` A missing or
/// mistyped draft field falls back to the value the dialog would show for an empty config.
pub fn apply_values(cfg: &mut Value, draft: &serde_json::Value) {
    let base = page_values(&Value::Map(Vec::new()));
    let field = |name: &str| draft.get(name).or_else(|| base.get(name));
    let flag = |name: &str| field(name).and_then(|v| v.as_bool()).unwrap_or(false);
    let text = |name: &str| {
        field(name)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned()
    };
    let stripped = |name: &str| strip_space(&text(name)).to_owned();
    let num = |name: &str, lo: i64, hi: i64| {
        field(name)
            .and_then(|v| v.as_i64())
            .unwrap_or(lo)
            .clamp(lo, hi)
    };
    let optional = |name: &str| match stripped(name) {
        t if t.is_empty() => Value::Null,
        t => Value::Str(t),
    };

    // Only a changed choice is stored, so a config that never chose one stays as it was written.
    let style = stripped("quick_style");
    if !style.is_empty() && style != configured_style(cfg) {
        store(cfg, "window", "quick_style", Value::Str(style));
        // Who picks a style here has seen ours in the list: no banner about it afterwards.
        store(cfg, "window", LOOK_OFFERED_KEY, Value::Bool(true));
    }
    let ui_theme = stripped("ui_theme");
    if !ui_theme.is_empty() && ui_theme != configured_ui_theme(cfg) {
        store(cfg, "window", "ui_theme", Value::Str(ui_theme));
    }
    let chosen = theme::find(&stripped(THEME_KEY)).id;
    if chosen != theme::configured(cfg).id {
        store(cfg, "window", THEME_KEY, Value::Str(chosen.to_owned()));
    }
    let side = stripped("sidebar_side");
    if matches!(side.as_str(), "left" | "right") && side != sidebar_side(cfg) {
        store(cfg, "window", "sidebar_side", Value::Str(side));
    }
    // "" (the desktop's accent) is a choice too; a malformed colour changes nothing.
    let typed = stripped("accent_color");
    let accent = accent_color(&typed);
    if (typed.is_empty() || !accent.is_empty()) && accent != configured_accent(cfg) {
        store(cfg, "window", "accent_color", Value::Str(accent));
    }
    // Not in the defaults table (its default depends on the OS): stored only when changed.
    if flag(NEW_TAB_PICKER_KEY) != new_tab_picker(cfg) {
        store(
            cfg,
            "window",
            NEW_TAB_PICKER_KEY,
            Value::Bool(flag(NEW_TAB_PICKER_KEY)),
        );
    }
    // Not in the defaults table: stored only when changed.
    let per_pane = text("resource_footer_place") == "panes";
    if per_pane != flag_of(section(cfg, "window"), "resource_footer_per_pane", false) {
        store(
            cfg,
            "window",
            "resource_footer_per_pane",
            Value::Bool(per_pane),
        );
    }
    let quiet = text("resource_footer_style") == "quiet";
    if quiet != flag_of(section(cfg, "window"), "resource_footer_quiet", false) {
        store(cfg, "window", "resource_footer_quiet", Value::Bool(quiet));
    }
    let on_sleep = flag(vault_config::LOCK_ON_SLEEP_KEY);
    if on_sleep
        != flag_of(
            section(cfg, "window"),
            vault_config::LOCK_ON_SLEEP_KEY,
            true,
        )
    {
        store(
            cfg,
            "window",
            vault_config::LOCK_ON_SLEEP_KEY,
            Value::Bool(on_sleep),
        );
    }
    if let Ok(minutes) = text(vault_config::LOCK_IDLE_KEY).parse()
        && minutes != vault_config::lock_idle_minutes(cfg)
    {
        store(
            cfg,
            "window",
            vault_config::LOCK_IDLE_KEY,
            Value::Int(minutes),
        );
    }
    // Not in the defaults table: stored only when changed, like the style.
    let history_limit = num(quick_history::LIMIT_KEY, 0, quick_history::MAX_LIMIT as i64);
    if usize::try_from(history_limit).ok() != Some(quick_history::limit(cfg)) {
        store(
            cfg,
            "window",
            quick_history::LIMIT_KEY,
            Value::Int(history_limit),
        );
    }
    // Not in the defaults table either: stored once it differs from what is in effect (which also
    // retires the legacy window.close_to_tray flag).
    if let Some(action) = CloseAction::parse(&text(close_action::KEY)) {
        close_action::set(cfg, action);
    }
    let mut win = |name: &str, value: Value| store(cfg, "window", name, value);
    win(
        "default_terminal",
        Value::Str(normalize_terminal_mode(Some(&Value::Str(text("default_terminal")))).to_owned()),
    );
    for name in [
        "tray_icon",
        "show_recent",
        "sidebar_keep_tab",
        hosttree::REMEMBER_FOLDERS_KEY,
        "host_list_detailed",
        "confirm_close",
        "confirm_close_tab",
        "notify_on_disconnect",
        "check_updates",
        "single_instance",
        "always_on_top",
        "session_restore",
        "environment_frame",
        "environment_badge",
        "active_pane_line",
        "animations",
        "resource_footer",
    ] {
        win(name, Value::Bool(flag(name)));
    }

    // Like the history limit: stored only once it differs from what is in effect, so the colour
    // scheme's Opacity / Blur keep applying until the user picks something else.
    let background =
        terminal_background::configured(&crate::look::launch(cfg), &XdgDirs::from_env());
    let opacity = num(OPACITY_KEY, MIN_OPACITY, 100);
    if opacity != background.opacity {
        store(cfg, "launch", OPACITY_KEY, Value::Int(opacity));
    }
    if flag(BLUR_KEY) != background.blur {
        store(cfg, "launch", BLUR_KEY, Value::Bool(flag(BLUR_KEY)));
    }

    let resolution_chosen_before = cfg
        .get("launch")
        .is_some_and(|l| l.get("rdp_resolution").is_some());
    let switch_chosen_before = cfg
        .get("launch")
        .is_some_and(|l| l.get(USER_SWITCH_KEY).is_some());
    let mut launch = |name: &str, value: Value| store(cfg, "launch", name, value);
    launch("font_family", Value::Str(stripped("font_family")));
    launch("font_size", Value::Int(num("font_size", 0, 72)));
    launch("color_scheme", Value::Str(stripped("color_scheme")));
    launch(
        "embedded_pyte_history",
        Value::Int(num("embedded_pyte_history", 1_000, 2_000_000)),
    );
    for name in [
        "scrollback_unlimited",
        "blinking_cursor",
        "bracketed_paste",
        "confirm_multiline_paste",
        "copy_on_select",
        "paste_on_right_click",
        "paste_on_middle_click",
        "allow_clipboard_write",
        "tab_attention_marks",
        "bell_sound",
        "track_remote_folder",
        "session_log_auto",
    ] {
        launch(name, Value::Bool(flag(name)));
    }
    let log_template = stripped("session_log_template");
    launch(
        "session_log_template",
        Value::Str(if log_template.is_empty() {
            LOG_TEMPLATE.to_owned()
        } else {
            log_template
        }),
    );
    for name in [
        "session_log_strip_ansi",
        "session_log_timestamps",
        "ssh_keepalive",
    ] {
        launch(name, Value::Bool(flag(name)));
    }
    launch(
        "ssh_keepalive_seconds",
        Value::Int(num("ssh_keepalive_seconds", 3, 300)),
    );
    let template = stripped("template");
    if !template.is_empty() {
        launch("template", Value::Str(template));
    }
    // Empty is meaningful (= $SHELL), so it is stored too: a shell once set can be cleared again.
    launch("shell", Value::Str(stripped("shell")));
    launch("editor", Value::Str(stripped("editor")));
    launch("rdp_client", optional("rdp_client"));
    // Not stored while it is the default and was never chosen, so an untouched config stays as is.
    let resolution = {
        let t = stripped("rdp_resolution").to_lowercase();
        if rdp::resolution_setting_is_valid(&t) {
            t
        } else {
            rdp::RDP_RESOLUTION_DEFAULT.to_owned()
        }
    };
    if resolution_chosen_before || resolution != rdp::RDP_RESOLUTION_DEFAULT {
        launch("rdp_resolution", Value::Str(resolution));
    }
    launch("vnc_client", optional("vnc_client"));
    // Like the resolution: an untouched config keeps no key for the default.
    let switch = user_switch_value(stripped(USER_SWITCH_KEY));
    if switch_chosen_before || switch != "ask" {
        launch(USER_SWITCH_KEY, Value::Str(switch));
    }
    launch("probe_timeout", Value::Int(num("probe_timeout", 1, 60)));
    use termigator_core::connectivity::availability as status;
    launch(status::ENABLED, Value::Bool(flag(status::ENABLED)));
    launch(
        status::INTERVAL,
        Value::Int(num(
            status::INTERVAL,
            status::MIN_SECONDS,
            status::MAX_SECONDS,
        )),
    );

    if let Some(list) = draft.get("environments") {
        environments::apply(cfg, list);
    }
}

/// The names of the compiled-in schemes and of the
/// `*.colorscheme` files in `dirs`, once each, sorted ignoring case.
pub fn scheme_names(builtin: Vec<String>, dirs: &[std::path::PathBuf]) -> Vec<String> {
    let mut names: BTreeSet<String> = builtin.into_iter().collect();
    for dir in dirs {
        names.extend(scheme_files(dir));
    }
    let mut names: Vec<String> = names.into_iter().collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

fn scheme_files(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".colorscheme").map(str::to_owned)
        })
        .collect()
}

#[cfg(test)]
mod tests;
