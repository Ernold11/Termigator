//! Which look this process runs with: the desktop style's (Breeze) or our own, the "Termigator"
//! style with its themes (`termigator_core::theme`), and what follows from it.
//!
//! The style is chosen once, at start; the theme, light or dark and the accent apply at once.

use cxx_qt_lib::{QQuickStyle, QString};
use termigator_core::config::doc::{Value, set_in};
use termigator_core::config::model::{section, strip_space, truthy, value_str};
use termigator_core::theme;

use crate::preferences_qobj::{configured_accent, configured_ui_theme};
use crate::shell_qobj::qobject as native;

pub use termigator_core::window::OWN_STYLE;

/// This process runs with the Termigator style (not: the config asks for it).
pub fn styled() -> bool {
    QQuickStyle::name()
        .to_string()
        .eq_ignore_ascii_case(OWN_STYLE)
}

/// Everything of the config that [`apply`] reads, to tell whether a change needs it.
pub fn choice(cfg: &Value) -> (String, String, &'static str) {
    (
        configured_ui_theme(cfg),
        configured_accent(cfg),
        theme::configured(cfg).id,
    )
}

/// Colours, icons and fonts for `choice`. The theme only counts under our own style: chosen while
/// Breeze still runs, it waits for the restart.
pub fn apply((mode, accent, id): &(String, String, &'static str)) {
    let mode_text = QString::from(mode.as_str());
    let follow = accent == "desktop";
    if !styled() {
        // The native look follows the desktop's accent anyway.
        let chosen = if follow { "" } else { accent.as_str() };
        native::apply_fixed_look(&mode_text, &QString::from(chosen));
        return;
    }
    let theme = theme::find(id);
    // A theme that is only dark does not ask the desktop: the question itself changes the scheme,
    // which brings us back here (follow_desktop), and on a light desktop that never ended.
    let (dark, _) = theme.half(theme.light.is_none() || native::wants_dark(&mode_text));
    let desktop = theme::parse_rgb(&native::desktop_accent().to_string());
    // "desktop" wins over the theme's own; without one reported the theme's stays.
    let chosen = if follow {
        desktop
    } else {
        theme::parse_rgb(accent)
    };
    let scheme = theme::scheme_text(theme, dark, chosen, desktop, follow);
    native::apply_theme(
        &QString::from(scheme.as_str()),
        dark,
        mode == "auto" && theme.light.is_some(),
        theme.windows,
    );
}

/// The `launch` section as the terminals see it: under our own style a terminal without a chosen
/// colour scheme takes the theme's.
pub fn launch(cfg: &Value) -> Value {
    let launch = section(cfg, "launch").clone();
    let chosen = launch
        .get("color_scheme")
        .filter(|v| truthy(v))
        .is_some_and(|v| !strip_space(&value_str(v)).is_empty());
    if chosen || !styled() {
        return launch;
    }
    let mut themed = Value::Map(vec![(Value::Str("launch".to_owned()), launch)]);
    let scheme = theme::configured(cfg).terminal.to_owned();
    set_in(&mut themed, &["launch", "color_scheme"], Value::Str(scheme));
    section(&themed, "launch").clone()
}
