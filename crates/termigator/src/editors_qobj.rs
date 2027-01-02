//! Connection editors: `EditorBackend`, the Rust half of the SSH / RDP / VNC / Telnet /
//! Serial / Favorite dialogs in `qml/editors/`.
//!
//! The dialogs hold only widgets; the logic they decide lives in
//! [`termigator_core::hosts::editor`]. This file is the adapter: Qt types in and out, the shared
//! state, and the two worker threads (`detect_vnc_viewers`, `start_test`) that answer with a
//! signal.

use std::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use serde_json::Value as J;
use termigator_core::config::doc::Value;
use termigator_core::config::model::{default_terminal_from_cfg, strip_space};
use termigator_core::connectivity::probe_connection;
use termigator_core::hosts::{
    self,
    editor::{self, Kind},
};
use termigator_core::proto::serial::detect_serial_devices;

use crate::inject::Injected;
use crate::shell_qobj::AppState;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        type EditorBackend = super::EditorBackendRust;

        /// A "Test connection" probe started with `start_test` finished: the `token` it was
        /// started with and the report as JSON (`{ok, summary, via_note, steps: [...]}`).
        #[qsignal]
        fn test_finished(self: Pin<&mut EditorBackend>, token: QString, report_json: QString);

        /// What the dialog of `kind` shows for `entry_json` ("" = a new entry) as JSON:
        /// `{title, form, groups, gateways, credentials, devices}`; "" for an unknown kind.
        #[qinvokable]
        fn prepare(
            self: &EditorBackend,
            kind: &QString,
            entry_json: &QString,
            default_group: &QString,
        ) -> QString;

        /// `connection_dict()` / `favorite_dict()`: the entry to store, as JSON; "" when a
        /// favorite lacks its label or command.
        #[qinvokable]
        fn build(
            self: &EditorBackend,
            kind: &QString,
            entry_json: &QString,
            form_json: &QString,
        ) -> QString;

        /// `window.default_terminal` as "embedded" / "external" (Quick SSH starts on it).
        #[qinvokable]
        fn default_terminal(self: &EditorBackend) -> QString;

        /// The warning under a serial device ("" = none).
        #[qinvokable]
        fn serial_problem(self: &EditorBackend, device: &QString) -> QString;

        /// The warning under the SSH key field when the file looks like a public key or a PuTTY
        /// `.ppk` ("" = fine, empty or not a file).
        #[qinvokable]
        fn key_problem(self: &EditorBackend, path: &QString) -> QString;

        /// The warning under the SSH user field ("" = fine).
        #[qinvokable]
        fn user_problem(self: &EditorBackend, user: &QString) -> QString;

        #[qinvokable]
        fn jump_problem(self: &EditorBackend, text: &QString) -> QString;

        #[qinvokable]
        fn forwards_problem(self: &EditorBackend, text: &QString) -> QString;

        #[qinvokable]
        fn socks_problem(self: &EditorBackend, text: &QString) -> QString;

        /// Probes the entry in `conn_json` off the GUI thread; answers with `test_finished`.
        #[qinvokable]
        fn start_test(self: &EditorBackend, token: &QString, conn_json: &QString);

        /// The warning under the jump host key field: [`key_problem`] plus "not found".
        #[qinvokable]
        fn key_file_problem(self: &EditorBackend, path: &QString) -> QString;

        /// Whether the key file is protected by a passphrase.
        #[qinvokable]
        fn key_needs_passphrase(self: &EditorBackend, path: &QString) -> bool;

        /// The key path with `~` expanded, as ssh-add and the key list name it.
        #[qinvokable]
        fn key_path(self: &EditorBackend, path: &QString) -> QString;

        /// Finds the VNC viewers off the GUI thread (a `--version` probe can take 2 s); answers
        /// with `vnc_viewers_ready`. `extra_program` (a typed path, the Settings value) is listed
        /// first when it is not among them.
        #[qinvokable]
        fn detect_vnc_viewers(self: &EditorBackend, extra_program: &QString);

        /// The viewers as JSON: `[{program, label, kind, options: [...], colors: [...]}]`.
        #[qsignal]
        fn vnc_viewers_ready(self: Pin<&mut EditorBackend>, viewers_json: QString);
    }

    impl cxx_qt::Threading for EditorBackend {}
    impl cxx_qt::Initialize for EditorBackend {}
}

#[derive(Default)]
pub struct EditorBackendRust {
    /// The handed-over application state, shared with the shell (injected in `initialize`):
    /// exactly the config `AppController` reads and QML saves with `controller.persist()`.
    deps: Injected,
}

impl cxx_qt::Initialize for qobject::EditorBackend {
    fn initialize(mut self: Pin<&mut Self>) {
        // Injected once, when QML constructs the helper: the same state `AppController` reads
        // and saves. There is no fallback — a missing `hand_over` fails here, loudly.
        self.as_mut().rust_mut().deps = Injected::from_root();
    }
}

impl EditorBackendRust {
    /// Runs `f` with the injected shared state (the config `AppController` persists). The
    /// borrow is held only inside `f` — no Qt call, signal emission or reentrant invokable
    /// happens while it is held (a violation panics on the `try_borrow_mut` guard); Qt work
    /// follows after it ends.
    fn with_state<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> R {
        let mut app = self.deps.state("EditorBackend");
        f(&mut app)
    }
}

/// The entry a QML payload carries ("" / empty = a new one); a bad payload is logged by
/// [`crate::qml_json`] and counts as a new one too.
fn parse_entry(invokable: &str, json: &str) -> Option<Value> {
    editor::entry_from_json(&crate::qml_json::value(invokable, json)?)
}

impl qobject::EditorBackend {
    fn prepare(&self, kind: &QString, entry_json: &QString, default_group: &QString) -> QString {
        let Some(kind) = Kind::parse(&kind.to_string()) else {
            return QString::default();
        };
        let entry = parse_entry("prepare", &entry_json.to_string());
        let devices = if kind == Kind::Serial {
            detect_serial_devices()
        } else {
            Vec::new()
        };
        let out = self.with_state(|app| {
            editor::prepare(
                &app.cfg,
                kind,
                entry.as_ref(),
                &default_group.to_string(),
                &devices,
            )
        });
        QString::from(out.to_string().as_str())
    }

    fn build(&self, kind: &QString, entry_json: &QString, form_json: &QString) -> QString {
        let Some(kind) = Kind::parse(&kind.to_string()) else {
            return QString::default();
        };
        let entry = parse_entry("build", &entry_json.to_string());
        let form: J = crate::qml_json::value("build", &form_json.to_string()).unwrap_or(J::Null);
        editor::build(kind, entry.as_ref(), &form)
            .map(|v| QString::from(v.to_json().to_string().as_str()))
            .unwrap_or_default()
    }

    fn default_terminal(&self) -> QString {
        QString::from(self.with_state(|app| default_terminal_from_cfg(&app.cfg)))
    }

    fn serial_problem(&self, device: &QString) -> QString {
        QString::from(editor::serial_problem(&device.to_string()).as_str())
    }

    fn key_problem(&self, path: &QString) -> QString {
        QString::from(editor::key_problem(&path.to_string()).as_str())
    }

    fn user_problem(&self, user: &QString) -> QString {
        QString::from(editor::user_problem(&user.to_string()).as_str())
    }

    fn jump_problem(&self, text: &QString) -> QString {
        QString::from(editor::jump_problem(&text.to_string()).as_str())
    }

    fn forwards_problem(&self, text: &QString) -> QString {
        QString::from(editor::forwards_problem(&text.to_string()).as_str())
    }

    fn socks_problem(&self, text: &QString) -> QString {
        QString::from(editor::socks_problem(&text.to_string()).as_str())
    }

    fn key_file_problem(&self, path: &QString) -> QString {
        QString::from(editor::key_file_problem(&path.to_string()).as_str())
    }

    fn key_needs_passphrase(&self, path: &QString) -> bool {
        editor::key_locked(&path.to_string())
    }

    fn key_path(&self, path: &QString) -> QString {
        QString::from(editor::key_path(&path.to_string()).as_str())
    }

    fn detect_vnc_viewers(&self, extra_program: &QString) {
        use termigator_core::proto::vnc_viewer::{
            DetectEnv, VncViewer, detect_vnc_viewers, kind_of,
        };
        let extra = strip_space(&extra_program.to_string()).to_owned();
        let thread = self.qt_thread();
        let reply = thread.clone();
        let plain_extra = extra.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("termigator-vnc-detect".to_owned())
            .spawn(move || {
                let env = DetectEnv::system();
                let mut viewers = detect_vnc_viewers(&env);
                if !extra.is_empty() && !viewers.iter().any(|v| v.program == extra) {
                    let kind = kind_of(std::path::Path::new(&extra), &env);
                    viewers.insert(
                        0,
                        VncViewer {
                            program: extra,
                            kind,
                        },
                    );
                }
                let out = editor::vnc_viewers_json(&viewers).to_string();
                let _ = thread.queue(move |c: Pin<&mut qobject::EditorBackend>| {
                    c.vnc_viewers_ready(QString::from(out.as_str()));
                });
            })
        {
            // The dialog still gets its list: only the extra program, or an empty one —
            // exactly today's empty detection (P4-5).
            eprintln!("termigator: cannot start the viewer detection thread: {e}");
            let env = DetectEnv::system();
            let mut viewers = Vec::new();
            if !plain_extra.is_empty() {
                let kind = kind_of(std::path::Path::new(&plain_extra), &env);
                viewers.push(VncViewer {
                    program: plain_extra,
                    kind,
                });
            }
            let out = editor::vnc_viewers_json(&viewers).to_string();
            let _ = reply.queue(move |c: Pin<&mut qobject::EditorBackend>| {
                c.vnc_viewers_ready(QString::from(out.as_str()));
            });
        }
    }

    fn start_test(&self, token: &QString, conn_json: &QString) {
        let Some(conn) = parse_entry("start_test", &conn_json.to_string()) else {
            return;
        };
        let timeout = self.with_state(|app| hosts::probe_timeout(&app.cfg));
        let token = token.to_string();
        let thread = self.qt_thread();
        let reply = thread.clone();
        let answer_token = token.clone();
        // A probe cannot be interrupted (blocking connect), so a closed dialog just never reads
        // the answer; the thread ends by itself.
        if let Err(e) = std::thread::Builder::new()
            .name("termigator-editor-probe".to_owned())
            .spawn(move || {
                let report =
                    editor::report_json(&probe_connection(&conn, timeout, true)).to_string();
                let _ = thread.queue(move |c: Pin<&mut qobject::EditorBackend>| {
                    c.test_finished(
                        QString::from(token.as_str()),
                        QString::from(report.as_str()),
                    );
                });
            })
        {
            // The dialog must not wait forever: a failed report carries the error text (P4-5).
            let report = editor::report_json(&editor::thread_failure_report(&e)).to_string();
            let _ = reply.queue(move |c: Pin<&mut qobject::EditorBackend>| {
                c.test_finished(
                    QString::from(answer_token.as_str()),
                    QString::from(report.as_str()),
                );
            });
        }
    }
}

#[cfg(test)]
mod tests;
