//! Small helpers shared by the terminal modules: the `launch` snapshot, the environment
//! lookups and the request-JSON accessors, plus the invokables that only read or change a
//! saved entry / a home path.

use std::path::PathBuf;

use cxx_qt_lib::QString;
use serde_json::Value as J;
use termigator_core::config::doc::Value;
use termigator_core::config::model::{section, value_str};
use termigator_core::text::session_log::LocalTime;

use crate::shell_qobj::AppState;

use super::qobject;

pub(super) fn local_time() -> LocalTime {
    let n = qobject::local_stamp();
    let part = |div: i64, modulo: i64| u32::try_from(n / div % modulo).unwrap_or(0);
    LocalTime {
        year: part(10_000_000_000, 100_000),
        month: part(100_000_000, 100),
        day: part(1_000_000, 100),
        hour: part(10_000, 100),
        minute: part(100, 100),
        second: part(1, 100),
    }
}

/// The `launch` mapping of the shared config (one borrow, taken by the caller).
pub(super) fn launch_options(app: &mut AppState) -> Value {
    section(&app.cfg, "launch").clone()
}

pub(super) fn home_dir() -> PathBuf {
    termigator_core::platform::home_var()
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| PathBuf::from("/"))
}

pub(super) fn parse_json(invokable: &str, text: &QString) -> J {
    crate::qml_json::value(invokable, &text.to_string()).unwrap_or(J::Null)
}

pub(super) fn str_of<'a>(j: &'a J, key: &str) -> &'a str {
    j.get(key).and_then(J::as_str).unwrap_or("")
}

impl qobject::TerminalCore {
    pub(super) fn remember_distro(&self, conn_json: &QString, distro: &QString) -> bool {
        let Some(j) = crate::qml_json::value("remember_distro", &conn_json.to_string()) else {
            return false;
        };
        let conn = Value::from_json(&j);
        if conn
            .get("distro")
            .is_some_and(|d| value_str(d) == distro.to_string())
        {
            return false;
        }
        self.with_state(|app| {
            termigator_core::hosts::set_distro_in(&mut app.cfg, &conn, &distro.to_string())
        })
    }

    pub(super) fn home_file(&self, name: &QString) -> QString {
        let path = home_dir().join(name.to_string());
        QString::from(path.to_string_lossy().as_ref())
    }
}
