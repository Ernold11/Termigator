//! The tab effects: the state machine's [`Effect`]s as the JSON `TabSession.qml` applies,
//! the QVariant emission and the dispatch that feeds the machine and arms its timer.

use std::pin::Pin;
use std::time::Duration;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QList, QVariant};
use serde_json::{Value as J, json};
use termigator_core::session_state::{Effect, Event};

use super::start::remember_plain_shell;
use super::{TerminalCoreRust, qobject};

/// The JSON of one [`Effect`] for `TabSession.qml`.
pub(super) fn effect_json(e: &Effect) -> J {
    match e {
        Effect::SendStartupCommands(t) => json!({"k": "startup", "v": t}),
        Effect::ScheduleReconnect { after, attempt } => {
            json!({"k": "schedule", "ms": after.as_millis() as u64, "attempt": attempt})
        }
        Effect::UpdateTitle(t) => json!({"k": "title", "v": t}),
        Effect::SetTooltip(t) => json!({"k": "tip", "v": t}),
        Effect::SetIcon(i) => json!({"k": "icon", "v": i.theme_name().unwrap_or("")}),
        Effect::SetConnecting(on) => json!({"k": "connecting", "v": on}),
        Effect::SetLogMarker(on) => json!({"k": "logmarker", "v": on}),
        Effect::ShowStoppedOverlay { text } => json!({"k": "overlay", "v": text}),
        Effect::HideStoppedOverlay => json!({"k": "overlay_hide"}),
        Effect::Restart { log } => json!({"k": "restart", "log": log}),
        Effect::Reconnect { attempt, log } => {
            json!({"k": "reconnect", "attempt": attempt, "log": log})
        }
        Effect::RetryPlain { inner, log } => {
            json!({"k": "retry_plain", "inner": inner, "log": log})
        }
        Effect::AskUnlock => json!({"k": "ask_unlock"}),
        Effect::CloseTab => json!({"k": "close"}),
        Effect::SaveOutput => json!({"k": "save"}),
        Effect::AlertWindow => json!({"k": "alert"}),
        Effect::RearmActivity => json!({"k": "rearm"}),
        Effect::NotifyDisconnect { label, lived } => {
            json!({"k": "notify", "label": label, "lived": lived.as_secs_f64()})
        }
    }
}

impl TerminalCoreRust {
    fn now(&self) -> Duration {
        self.base.elapsed()
    }
}

impl qobject::TerminalCore {
    /// Emits the effects as a QVariant list of `effect_json` maps (QML applies them in order).
    pub(super) fn emit_effects(mut self: Pin<&mut Self>, effects: Vec<J>) {
        if effects.is_empty() {
            return;
        }
        let list = effects
            .iter()
            .map(crate::qml_variant::from_json)
            .collect::<QList<QVariant>>();
        self.as_mut().effects(QVariant::from(&list));
    }

    /// Feeds the state machine and emits what it asks for.
    pub(super) fn dispatch(mut self: Pin<&mut Self>, event: Event<'_>, force_arm: bool) {
        let (effects, deadline, now) = {
            let r = self.as_mut().rust_mut().get_mut();
            let now = r.now();
            let Some(state) = r.state.as_mut() else {
                return;
            };
            (state.handle(now, event), state.next_deadline(), now)
        };
        if effects
            .iter()
            .any(|e| matches!(e, Effect::RetryPlain { .. }))
        {
            // The state is borrowed only for the push: the effects follow outside it.
            let inner = self.inner.clone();
            self.with_state(|app| remember_plain_shell(app, &inner));
        }
        self.as_mut()
            .emit_effects(effects.iter().map(effect_json).collect());
        if force_arm {
            self.as_mut().rust_mut().armed = None;
        }
        if self.armed != deadline {
            self.as_mut().rust_mut().armed = deadline;
            // +1: the timer rounds down, and an early tick would find the deadline still ahead.
            let ms = deadline.map_or(-1, |d| {
                i32::try_from(d.saturating_sub(now).as_millis() + 1).unwrap_or(i32::MAX)
            });
            self.as_mut().timer_arm(ms);
        }
    }

    pub(super) fn warn(mut self: Pin<&mut Self>, text: &str) {
        self.as_mut()
            .emit_effects(vec![json!({"k": "warn", "v": text})]);
    }
}
