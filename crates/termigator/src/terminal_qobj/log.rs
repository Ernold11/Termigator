//! The session log and the asciicast recording: starting / stopping them, their paths, the
//! "save terminal output" write and the suggested recording name.

use std::path::PathBuf;
use std::pin::Pin;

use cxx_qt::CxxQtType;
use cxx_qt_lib::QString;
use termigator_core::proc::pty::save_output;
use termigator_core::session_state::Event;

use super::helpers::{home_dir, launch_options, local_time};
use super::look::opt_bool;
use super::qobject;

impl qobject::TerminalCore {
    pub(super) fn start_log(mut self: Pin<&mut Self>, path: &QString) -> QString {
        let lo = self.with_state(launch_options);
        let path_text = path.to_string();
        let p = PathBuf::from(&path_text);
        let abs = std::path::absolute(&p).unwrap_or_else(|_| p.clone());
        let started = self.as_mut().rust_mut().sink.start_log(
            &abs,
            opt_bool(&lo, "session_log_strip_ansi", true),
            opt_bool(&lo, "session_log_timestamps", false),
            Box::new(local_time),
        );
        match started {
            Ok(()) => {
                self.dispatch(Event::SessionLog(Some(path_text.as_str())), false);
                QString::default()
            }
            Err(e) => QString::from(termigator_core::platform::os_error_text(&e, &abs).as_str()),
        }
    }

    pub(super) fn stop_log(mut self: Pin<&mut Self>) {
        if self.sink.log_path().is_none() {
            return;
        }
        self.as_mut().rust_mut().sink.stop_log();
        self.dispatch(Event::SessionLog(None), false);
    }

    pub(super) fn log_path(&self) -> QString {
        self.sink
            .log_path()
            .map(|p| QString::from(p.to_string_lossy().as_ref()))
            .unwrap_or_default()
    }

    pub(super) fn start_recording(
        mut self: Pin<&mut Self>,
        path: &QString,
        title: &QString,
    ) -> QString {
        let p = PathBuf::from(path.to_string());
        let env = |k: &str, default: &str| {
            (
                k.to_owned(),
                std::env::var(k)
                    .ok()
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| default.to_owned()),
            )
        };
        let env = [env("TERM", "xterm-256color"), env("SHELL", "")];
        let r = self.as_mut().rust_mut().get_mut();
        match r.sink.start_recording(&p, r.size, &title.to_string(), &env) {
            Ok(()) => QString::default(),
            Err(e) => QString::from(termigator_core::platform::os_error_text(&e, &p).as_str()),
        }
    }

    pub(super) fn stop_recording(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().sink.stop_recording();
    }

    pub(super) fn recording_path(&self) -> QString {
        self.sink
            .recording_path()
            .map(|p| QString::from(p.to_string_lossy().as_ref()))
            .unwrap_or_default()
    }

    pub(super) fn save_output_text(&self, path: &QString, text: &QString) -> QString {
        let p = PathBuf::from(path.to_string());
        match save_output(&p, text.to_string().as_bytes()) {
            Ok(()) => QString::default(),
            Err(e) => {
                let t = e.to_string();
                // Qt's QFile::errorString() has no "(os error N)".
                QString::from(t.split(" (os error").next().unwrap_or(&t))
            }
        }
    }

    pub(super) fn recording_default_path(&self, title: &QString) -> QString {
        let safe: String = title
            .to_string()
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || "-_.".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .take(60)
            .collect();
        let safe = if safe.is_empty() { "session" } else { &safe };
        let t = local_time();
        let name = format!(
            "{safe}_{:04}-{:02}-{:02}_{:02}{:02}{:02}.cast",
            t.year, t.month, t.day, t.hour, t.minute, t.second
        );
        let path = home_dir().join("termigator-recordings").join(name);
        QString::from(path.to_string_lossy().as_ref())
    }
}
