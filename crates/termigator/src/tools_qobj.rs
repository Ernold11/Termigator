//! Tunnels, snippets, bulk edit and the connection probes of the notice: `ToolsBackend`,
//! the Rust half of `qml/tools/`, a thin adapter over `termigator_core::tools`.
//!
//! * Tunnels: the saved list is `tunnels` in the config; the running state lives in the
//!   core [`Runs`]. A tunnel is a supervised `ssh -N`; `poll()` (a QML timer) turns its
//!   events into `tunnel_changed(name)`. Starting a saved tunnel resolves the ssh command
//!   through the SSH entry named by `via` with its credential, the password revealed with
//!   the vault's session key. A locked vault answers "locked" from `start_tunnel`; the
//!   dialog asks for the master password through `panes.unlockVault` and tries again.
//!   A tunnel's own `identity_file` (optional) replaces the entry's key.
//! * Snippets: the list, the questions and the text
//!   typed for one session (`text::snippets`).
//! * The probe of "Test connection…" from a tab and of the disconnect notice,
//!   on a worker thread, answered with `test_finished(token, report)` (same shape as the editors').

use std::pin::Pin;
use std::time::Duration;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use serde_json::{Value as J, json};
use termigator_core::config::doc::Value;
use termigator_core::connectivity::probe_connection;
use termigator_core::hosts::editor::{
    key_file_problem, key_locked, key_path, report_json, ssh_entry_labels, thread_failure_report,
};
use termigator_core::hosts::probe_timeout;
use termigator_core::proc::tunnel::SETTLE;
use termigator_core::text::snippets::{expand, questions, text_to_send};
use termigator_core::tools::saved_tunnels;
use termigator_core::tools::{
    Runs, StartOutcome, answers_from_json, autostart_names, credential_names, delete_tunnel,
    environments_value, save_snippets, save_tunnel, set_autostart, snippet_conn, snippet_list,
    tunnel_error, tunnels_view,
};
use termigator_core::vault;

use crate::shell_qobj::{self, AppState, AppStateHandle};
use termigator_core::config::doc::set_in;

/// The notice probes the host quickly and without ping.
const NOTICE_TIMEOUT: Duration = Duration::from_secs(4);

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        type ToolsBackend = super::ToolsBackendRust;

        /// The status of a tunnel changed (its name).
        #[qsignal]
        fn tunnel_changed(self: Pin<&mut ToolsBackend>, name: QString);

        /// A probe started with `start_test` / `start_notice_probe` finished.
        #[qsignal]
        fn test_finished(self: Pin<&mut ToolsBackend>, token: QString, report_json: QString);

        /// The saved tunnels with their live status as JSON:
        /// `[{name, via, forwards, summary, autostart, status, statusText, color, detail}]`.
        #[qinvokable]
        fn tunnels_json(self: &ToolsBackend) -> QString;

        /// Labels of the SSH entries (the choices of "Through SSH entry").
        #[qinvokable]
        fn ssh_labels_json(self: &ToolsBackend) -> QString;

        /// The warning for the form (`original` = the name
        /// being edited, "" for a new tunnel), or "" when it may be saved.
        #[qinvokable]
        fn tunnel_error(self: &ToolsBackend, original: &QString, form_json: &QString) -> QString;

        /// Stores the form (replacing `original`, or appended when empty); the caller persists.
        #[qinvokable]
        fn save_tunnel(self: &ToolsBackend, original: &QString, form_json: &QString);

        /// Removes the tunnel from the config and forgets its state; the caller persists.
        #[qinvokable]
        fn delete_tunnel(self: Pin<&mut ToolsBackend>, name: &QString);

        /// The Autostart check box; the caller persists.
        #[qinvokable]
        fn set_autostart(self: &ToolsBackend, name: &QString, on: bool);

        /// Starts a saved tunnel. "" = started, failed (the status says why) or already live;
        /// "locked" = the vault must be unlocked first.
        #[qinvokable]
        fn start_tunnel(self: Pin<&mut ToolsBackend>, name: &QString) -> QString;

        /// Marks a tunnel failed with `text` (an unlock that was not given).
        #[qinvokable]
        fn fail_tunnel(self: Pin<&mut ToolsBackend>, name: &QString, text: &QString);

        /// Asks a tunnel to end; its status turns "stopped" once the process is gone.
        #[qinvokable]
        fn stop_tunnel(self: Pin<&mut ToolsBackend>, name: &QString);

        /// Stops a tunnel and drops its state (edit, delete).
        #[qinvokable]
        fn forget_tunnel(self: Pin<&mut ToolsBackend>, name: &QString);

        /// The warning under the tunnel's key field ("" = none): not found, a public key, a
        /// `.ppk`, readable by others.
        #[qinvokable]
        fn key_file_problem(self: &ToolsBackend, path: &QString) -> QString;

        /// Whether the tunnel's key file is protected by a passphrase (the tunnel has no terminal
        /// to ask for it, so the key has to be in the SSH agent).
        #[qinvokable]
        fn key_needs_passphrase(self: &ToolsBackend, path: &QString) -> bool;

        /// The tunnel's key path with `~` expanded, as ssh-add and the key list name it.
        #[qinvokable]
        fn key_path(self: &ToolsBackend, path: &QString) -> QString;

        /// Ends every tunnel and waits until the processes are gone (quitting).
        #[qinvokable]
        fn stop_all(self: Pin<&mut ToolsBackend>);

        /// Tunnels that are starting or running (the close question).
        #[qinvokable]
        fn running_count(self: &ToolsBackend) -> i32;

        /// Names of the tunnels with autostart on, as a `QVariant` list.
        #[qinvokable]
        fn autostart(self: &ToolsBackend) -> QVariant;

        /// Applies the events of the tunnel processes (called by a timer).
        #[qinvokable]
        fn poll(self: Pin<&mut ToolsBackend>);

        /// The snippets (normalized) as a `QVariant` list `[{name, command, enter}]`.
        #[qinvokable]
        fn snippets(self: &ToolsBackend) -> QVariant;

        /// Stores the edited list (normalized like `SnippetsDialog.snippets()`); the caller persists.
        #[qinvokable]
        fn save_snippets(self: &ToolsBackend, list_json: &QString);

        /// The `{?Question}` prompts of a command, as a `QVariant` list.
        #[qinvokable]
        fn snippet_questions(self: &ToolsBackend, command: &QString) -> QVariant;

        /// What is typed into one session: the command expanded for `conn_json` (the tab's
        /// entry, or "" / "null"), `title` as the label when the entry has none.
        #[qinvokable]
        fn snippet_text(
            self: &ToolsBackend,
            command: &QString,
            enter: bool,
            conn_json: &QString,
            title: &QString,
            answers_json: &QString,
        ) -> QString;

        /// Names of the named credentials (bulk edit).
        #[qinvokable]
        fn credential_names(self: &ToolsBackend) -> QVariant;

        /// Environment categories for the bulk-edit combo: `[{id, name, color}, …]`.
        #[qinvokable]
        fn environments(self: &ToolsBackend) -> QVariant;

        /// `window.notify_on_disconnect` off ("Don't notify me…"); the caller persists.
        #[qinvokable]
        fn mute_disconnect_notices(self: &ToolsBackend);

        /// Test connection with ping and `launch.probe_timeout`; answers with `test_finished`.
        #[qinvokable]
        fn start_test(self: &ToolsBackend, token: &QString, conn_json: &QString);

        /// The disconnect notice's quick probe (4 s, no ping); answers with `test_finished`.
        #[qinvokable]
        fn start_notice_probe(self: &ToolsBackend, token: &QString, conn_json: &QString);
    }

    impl cxx_qt::Threading for ToolsBackend {}
    impl cxx_qt::Initialize for ToolsBackend {}
}

#[derive(Default)]
pub struct ToolsBackendRust {
    runs: Runs,
    /// The handed-over application state, shared with the shell (injected in `initialize`):
    /// exactly the config `AppController` reads and QML saves with `controller.persist()`.
    app: Option<AppStateHandle>,
}

fn qs(s: &str) -> QString {
    QString::from(s)
}

fn parse_json(invokable: &str, text: &QString) -> J {
    crate::qml_json::value(invokable, &text.to_string()).unwrap_or(J::Null)
}

impl cxx_qt::Initialize for qobject::ToolsBackend {
    fn initialize(mut self: Pin<&mut Self>) {
        // Injected once, when QML constructs the helper: the same state `AppController` reads
        // and saves. There is no fallback — a missing `hand_over` fails here, loudly.
        self.as_mut().rust_mut().app = Some(shell_qobj::app_state_handle());
    }
}

impl ToolsBackendRust {
    /// Runs `f` with the injected shared state (the config `AppController` persists). The
    /// borrow is held only inside `f` — no Qt call, signal emission or reentrant invokable
    /// happens while it is held (a violation panics on the `try_borrow_mut` guard); Qt work
    /// follows after it ends.
    fn with_state<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> R {
        let mut app = shell_qobj::borrow_app(&self.app, "ToolsBackend");
        f(&mut app)
    }
}

impl qobject::ToolsBackend {
    fn tunnels_json(&self) -> QString {
        let saved = self.with_state(|app| saved_tunnels(&app.cfg));
        qs(&tunnels_view(&saved, &self.runs).to_string())
    }

    fn ssh_labels_json(&self) -> QString {
        qs(&json!(self.with_state(|app| ssh_entry_labels(&app.cfg))).to_string())
    }

    fn tunnel_error(&self, original: &QString, form_json: &QString) -> QString {
        let form = parse_json("tunnel_error", form_json);
        let original = original.to_string();
        qs(&self
            .with_state(|app| tunnel_error(&app.cfg, &original, &form))
            .unwrap_or_default())
    }

    fn save_tunnel(&self, original: &QString, form_json: &QString) {
        let form = parse_json("save_tunnel", form_json);
        let original = original.to_string();
        self.with_state(|app| save_tunnel(&mut app.cfg, &original, &form));
    }

    fn delete_tunnel(mut self: Pin<&mut Self>, name: &QString) {
        let name = name.to_string();
        self.with_state(|app| delete_tunnel(&mut app.cfg, &name));
        self.as_mut().rust_mut().runs.forget(&name);
        self.as_mut().tunnel_changed(qs(&name));
    }

    fn set_autostart(&self, name: &QString, on: bool) {
        let name = name.to_string();
        self.with_state(|app| set_autostart(&mut app.cfg, &name, on));
    }

    fn start_tunnel(mut self: Pin<&mut Self>, name: &QString) -> QString {
        let name = name.to_string();
        let key = vault::session_key();
        // The borrow spans the core vault reads in `start_saved` (`key`, from
        // `vault::session_key()` above); they touch core-global vault state, not the borrowed
        // config, and call no Qt or state borrow back — the borrow ends before any signal fires.
        // The struct is borrowed apart (`with_state` would hold the whole `ToolsBackendRust`),
        // since `start_saved` resolves against the config and starts on `runs`.
        let outcome = {
            let ToolsBackendRust { runs, app } = &mut *self.as_mut().rust_mut();
            let app = shell_qobj::borrow_app(app, "ToolsBackend");
            runs.start_saved(&app.cfg, &name, key.as_ref(), SETTLE)
        };
        match outcome {
            StartOutcome::Locked => return qs("locked"),
            StartOutcome::Live => {}
            StartOutcome::Started | StartOutcome::Failed => {
                self.as_mut().tunnel_changed(qs(&name));
            }
        }
        QString::default()
    }

    fn fail_tunnel(mut self: Pin<&mut Self>, name: &QString, text: &QString) {
        self.as_mut()
            .rust_mut()
            .runs
            .fail(&name.to_string(), &text.to_string());
        self.as_mut().tunnel_changed(name.clone());
    }

    fn stop_tunnel(mut self: Pin<&mut Self>, name: &QString) {
        let changed = self.as_mut().rust_mut().runs.stop(&name.to_string());
        if changed {
            self.as_mut().tunnel_changed(name.clone());
        }
    }

    fn forget_tunnel(mut self: Pin<&mut Self>, name: &QString) {
        self.as_mut().rust_mut().runs.forget(&name.to_string());
        self.as_mut().tunnel_changed(name.clone());
    }

    fn key_file_problem(&self, path: &QString) -> QString {
        qs(&key_file_problem(&path.to_string()))
    }

    fn key_needs_passphrase(&self, path: &QString) -> bool {
        key_locked(&path.to_string())
    }

    fn key_path(&self, path: &QString) -> QString {
        qs(&key_path(&path.to_string()))
    }

    fn stop_all(mut self: Pin<&mut Self>) {
        for n in self.as_mut().rust_mut().runs.stop_all() {
            self.as_mut().tunnel_changed(qs(&n));
        }
    }

    fn running_count(&self) -> i32 {
        i32::try_from(self.runs.running_count()).unwrap_or(i32::MAX)
    }

    fn autostart(&self) -> QVariant {
        crate::qml_variant::from_json(&json!(self.with_state(|app| autostart_names(&app.cfg))))
    }

    fn poll(mut self: Pin<&mut Self>) {
        for n in self.as_mut().rust_mut().runs.poll() {
            self.as_mut().tunnel_changed(qs(&n));
        }
    }

    fn snippets(&self) -> QVariant {
        crate::qml_variant::from_json(&snippet_list(&self.with_state(|app| app.cfg.to_json())))
    }

    fn save_snippets(&self, list_json: &QString) {
        let list = parse_json("save_snippets", list_json);
        self.with_state(|app| save_snippets(&mut app.cfg, &list));
    }

    fn snippet_questions(&self, command: &QString) -> QVariant {
        crate::qml_variant::from_json(&json!(questions(&command.to_string())))
    }

    fn snippet_text(
        &self,
        command: &QString,
        enter: bool,
        conn_json: &QString,
        title: &QString,
        answers_json: &QString,
    ) -> QString {
        let answers = answers_from_json(parse_json("snippet_text", answers_json));
        let conn = snippet_conn(&parse_json("snippet_text", conn_json), &title.to_string());
        qs(&text_to_send(
            &expand(&command.to_string(), &conn, &answers),
            enter,
        ))
    }

    fn credential_names(&self) -> QVariant {
        crate::qml_variant::from_json(&json!(self.with_state(|app| credential_names(&app.cfg))))
    }

    fn environments(&self) -> QVariant {
        self.with_state(|app| crate::qml_variant::from_json(&environments_value(&app.cfg)))
    }

    fn mute_disconnect_notices(&self) {
        self.with_state(|app| {
            set_in(
                &mut app.cfg,
                &["window", "notify_on_disconnect"],
                Value::Bool(false),
            )
        });
    }

    fn start_test(&self, token: &QString, conn_json: &QString) {
        let timeout = self.with_state(|app| probe_timeout(&app.cfg));
        self.probe(token, conn_json, timeout, true);
    }

    fn start_notice_probe(&self, token: &QString, conn_json: &QString) {
        self.probe(token, conn_json, NOTICE_TIMEOUT, false);
    }

    /// A plain thread; a probe cannot be interrupted, and once the object is gone the queued
    /// answer is dropped.
    fn probe(&self, token: &QString, conn_json: &QString, timeout: Duration, ping: bool) {
        let conn = Value::from_json(&parse_json("probe", conn_json));
        if !matches!(conn, Value::Map(_)) {
            return;
        }
        let token = token.to_string();
        let thread = self.qt_thread();
        let reply = thread.clone();
        let answer_token = token.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("termigator-probe".to_owned())
            .spawn(move || {
                let report = report_json(&probe_connection(&conn, timeout, ping)).to_string();
                let _ = thread.queue(move |t: Pin<&mut qobject::ToolsBackend>| {
                    t.test_finished(qs(&token), qs(&report));
                });
            })
        {
            // The dialog must not wait forever: a failed report carries the error text (P4-5).
            let report = report_json(&thread_failure_report(&e)).to_string();
            let _ = reply.queue(move |t: Pin<&mut qobject::ToolsBackend>| {
                t.test_finished(qs(&answer_token), qs(&report));
            });
        }
    }
}
