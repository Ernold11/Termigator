//! The terminal start: the request → [`TabStart`] mapping, the ControlMaster gate, the
//! parked start and everything the launch does after the gate (spawn, registration, routing,
//! attach, the session state and the automatic log).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::pin::Pin;
use std::time::Instant;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use serde_json::Value as J;
use termigator_core::config::doc::Value;
use termigator_core::credentials::apply_credential;
use termigator_core::proc::pty::SessionSpec as PtySpec;
use termigator_core::proc::supervisor::{AttemptId, SshClass};
use termigator_core::proc::tab_start::{
    GateAnswer, StartStep, TabStart, after_gate, gate_argv, session_spec, tab_start, ungate,
};
use termigator_core::remote::listing::login_key;
use termigator_core::session_state::{Effect, Event, Session};
use termigator_core::text::session_log::auto_log_path_with_home;

use crate::app::gates::Released;
use crate::files_qobj::credentials;
use crate::gate_start::{Begun, begin_gated, settle};
use crate::platform;
use crate::shell_qobj::AppState;

use super::effects::effect_json;
use super::helpers::{home_dir, launch_options, local_time, parse_json, str_of};
use super::qobject;
use super::router::with_router;
use super::supervise::{
    StartError, UNAVAILABLE_TEXT, begin_session, classify_terminal, spawn_session_on,
};

/// A terminal start held back by the gate (Stage 2.2d, D1): everything
/// [`qobject::TerminalCore::launch`] needs once the gate lets the attempt
/// through — the spawn order after the gate is exactly `start()`'s old one.
pub(super) struct ParkedStart {
    /// The attempt begun before the gate (still `Armed`).
    pub(super) attempt: AttemptId,
    spec: PtySpec,
    conn: Option<Value>,
    /// The parsed start request: session id, title, auto-reconnect attempt, carry log.
    req: J,
    plain_inner: Option<String>,
    inner: String,
}

/// Whether this run already had to start `inner` plainly: the folder-tracking start failed
/// for the same line earlier ([`Effect::RetryPlain`]), so later tabs skip the bootstrap.
pub(super) fn needs_plain_shell(app: &AppState, inner: &str) -> bool {
    app.plain_shell_lines.iter().any(|line| line == inner)
}

/// [`Effect::RetryPlain`] reached this tab: the folder-tracking start failed for `inner` in this
/// run, and every later tab of the same line starts it plainly at once.
pub(super) fn remember_plain_shell(app: &mut AppState, inner: &str) {
    app.plain_shell_lines.push(inner.to_owned());
}

impl qobject::TerminalCore {
    pub(super) fn start(mut self: Pin<&mut Self>, request: &QString) -> QString {
        let req = parse_json("start", request);
        let lo = self.with_state(launch_options);
        let default_shell = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/bin/bash".to_owned());
        // cmd.exe has no cwd hook except PROMPT; core injects the OSC 7 report on Windows only.
        #[cfg(windows)]
        let prompt = std::env::var("PROMPT").ok();
        #[cfg(not(windows))]
        let prompt: Option<String> = None;
        // A host the folder-tracking start already failed on in this run starts plainly. The
        // predicate sees one copy read before the call, not a borrow of the shared state.
        let plain_seen = self.with_state(|app| app.plain_shell_lines.clone());
        // The mapping from the request to the spec is pure and lives in core.
        let TabStart {
            spec,
            conn,
            inner,
            plain_inner,
        } = tab_start(
            &req,
            &lo,
            &default_shell,
            prompt.as_deref(),
            home_dir(),
            |line: &str| plain_seen.iter().any(|seen| seen == line),
        );
        // Stage 2.1c: a start never runs untracked. A previous incarnation's attempt on
        // this same core (never in the QML flow — restart replaces the tab object — but a
        // second `start` must not orphan one) is settled while its owner closes the old
        // pty, before the new attempt begins. The same goes for a start parked at the
        // gate (Stage 2.2d, D5): it never spawned, so its attempt is withdrawn — the
        // gate lets the queue go — and the waiting overlay goes with it.
        let parked_withdrawn = {
            let r = self.as_mut().rust_mut().get_mut();
            let withdrawn = r.parked.take().map(|p| p.attempt);
            if let Some(attempt) = withdrawn {
                r.deps.supervisor("TerminalCore").withdrawn(attempt);
            }
            withdrawn.is_some()
        };
        if parked_withdrawn {
            let hide = effect_json(&Effect::HideStoppedOverlay);
            self.as_mut().emit_effects(vec![hide]);
        }
        {
            let r = self.as_mut().rust_mut().get_mut();
            if let Some(mut pty) = r.pty.take() {
                r.close_pty(&mut pty);
            }
        }
        let supervisor_arc = self
            .as_mut()
            .rust_mut()
            .get_mut()
            .deps
            .supervisor("TerminalCore")
            .clone();
        // D2/D3 (Stage 2.2d): the app-built ssh line of a Unix tab may wait at
        // the gate. A `Wait` parks the start — the tab shows the waiting
        // overlay (G5, the holder may be any login to the host), `start()`
        // returns "" (poll without a pty does nothing) and `gate_released`
        // continues the start when the gate lets the attempt through; a
        // released start that fails reports on `startFailed` (D4). Only a line
        // the shell splitter accepts is gated (core's `gate_argv`): Windows
        // tabs run an argv or a login shell, never `BashLc`.
        let gated = gate_argv(&spec).map(|strings| {
            let argv: Vec<OsString> = strings.iter().map(OsString::from).collect();
            let env: BTreeMap<OsString, OsString> = std::env::vars_os().collect();
            let thread = self.qt_thread();
            // D4: the notify is how a parked start continues (C5): queued into
            // `gate_released`; a dead object withdraws the attempt inside
            // `begin_gated`, otherwise a decision for it would hold the gate's
            // queue.
            let deliver = move |released: Released| {
                thread
                    .queue(move |c: Pin<&mut qobject::TerminalCore>| c.gate_released(released))
                    .is_ok()
            };
            let app = self.deps.handle("TerminalCore").clone();
            // The class comes from the terminal's real spawn shape, the same one the ungated
            // start reports (`begin_session`), so the attempt is begun identically either way.
            let class = classify_terminal(&spec.command, conn.as_ref()).0;
            (
                begin_gated(&app, &supervisor_arc, class, &argv, &env, deliver),
                argv,
            )
        });
        let (attempt, answer) = match gated {
            Some((
                Begun::Run {
                    attempt,
                    argv: run_argv,
                },
                argv,
            )) => {
                // The gate only rewrites the line on `Ungated`, so a different argv is that
                // answer (core's `ungate` applies the same single rewrite).
                let answer = if run_argv == argv {
                    GateAnswer::Run
                } else {
                    GateAnswer::Ungated
                };
                (attempt, answer)
            }
            Some((Begun::Wait { attempt }, _)) => (attempt, GateAnswer::Wait),
            // `gated_start` already withdrew a refused attempt: nothing may start.
            Some((Begun::Failed, _)) => return QString::from(UNAVAILABLE_TEXT),
            // Not a gated line (or not splittable): `begin()` first (the attempt is
            // Armed, nothing runs yet — supervise.rs), then the launch.
            None => match begin_session(Some(supervisor_arc.as_ref()), &spec, conn.as_ref()) {
                Ok(attempt) => (attempt, GateAnswer::Run),
                Err(_) => return QString::from(UNAVAILABLE_TEXT),
            },
        };
        match after_gate(spec, conn.as_ref(), answer) {
            StartStep::Park { spec, overlay } => {
                let parked_start = ParkedStart {
                    attempt,
                    spec,
                    conn,
                    req,
                    plain_inner,
                    inner,
                };
                let wait = effect_json(&Effect::ShowStoppedOverlay { text: overlay });
                self.as_mut().rust_mut().get_mut().parked = Some(parked_start);
                // Only an ssh line is gated: its login starts with the wait.
                let connecting = effect_json(&Effect::SetConnecting(true));
                self.as_mut().emit_effects(vec![wait, connecting]);
                QString::default()
            }
            StartStep::Launch(spec) => {
                let parked_start = ParkedStart {
                    attempt,
                    spec,
                    conn,
                    req,
                    plain_inner,
                    inner,
                };
                match self.as_mut().launch(parked_start) {
                    Ok(()) => QString::default(),
                    Err(err) => QString::from(err.as_str()),
                }
            }
        }
    }

    /// The gate let a parked start through (Stage 2.2d, D4): hide the waiting
    /// overlay and launch exactly as a synchronous start would have, with the
    /// error reported on `startFailed` instead of `start()`'s return value.
    /// Without a parked start this is a no-op — the start was withdrawn (the
    /// tab closed or a new `start` replaced it) and its notify with it.
    pub(super) fn gate_released(mut self: Pin<&mut Self>, released: Released) {
        let Some(parked) = self.as_mut().rust_mut().get_mut().parked.take() else {
            return;
        };
        let ParkedStart {
            attempt,
            spec,
            conn,
            req,
            plain_inner,
            inner,
        } = parked;
        let supervisor = self
            .as_mut()
            .rust_mut()
            .get_mut()
            .deps
            .supervisor("TerminalCore")
            .clone();
        // The gate fell back after `max_wait` (G4): start with `ControlMaster=no`
        // (Stage 2.2c) — the line keeps its single `ControlMaster=auto` rewritten,
        // or stays as it is when the text does not occur exactly once.
        let Some(spec) = settle(released, spec, ungate, &supervisor, attempt) else {
            // The application is closing: no message (D4) — the tab goes with it.
            return;
        };
        // D3: the wait is over — the overlay goes before the launch.
        let hide = effect_json(&Effect::HideStoppedOverlay);
        self.as_mut().emit_effects(vec![hide]);
        match self.as_mut().launch(ParkedStart {
            attempt,
            spec,
            conn,
            req,
            plain_inner,
            inner,
        }) {
            Ok(()) => {}
            Err(err) => self.as_mut().start_failed(QString::from(err.as_str())),
        }
    }

    /// Everything after the gate (D1): the spawn, the registration, the
    /// routing, the attach, the session state, `dispatch(Spawned)` and the
    /// automatic log — in exactly the order `start()` has always followed.
    /// `Err(text)` is the controlled error the tab shows: synchronously as
    /// `start()`'s return value, for a parked start through `start_failed`.
    pub(super) fn launch(mut self: Pin<&mut Self>, p: ParkedStart) -> Result<(), String> {
        let supervisor = self
            .as_mut()
            .rust_mut()
            .deps
            .supervisor("TerminalCore")
            .clone();
        let ParkedStart {
            attempt,
            spec,
            conn,
            req,
            plain_inner,
            inner,
        } = p;
        let id = req.get("session_id").and_then(J::as_u64).unwrap_or(0);
        let lo = self.with_state(launch_options);
        // `begin()` → the gate → spawn → `spawned()`, or `spawn_failed()` / a
        // controlled error before any process runs (supervise.rs): the attempt is
        // this session's from here on.
        let mut pty = match spawn_session_on(
            &supervisor,
            attempt,
            &spec,
            conn.as_ref(),
            std::env::vars_os(),
        ) {
            Ok(pty) => pty,
            Err(StartError::Spawn(e)) => return Err(e.to_string()),
            Err(StartError::Unavailable) => return Err(UNAVAILABLE_TEXT.to_owned()),
        };
        self.as_mut().rust_mut().get_mut().attempt = Some(attempt);
        // Plan §6 ordering: spawn → register → store `id` + `epoch` → attach → state/sink →
        // dispatch. The holder token is a C++ registry lookup, so it is copied **before** any
        // registry borrow (copy-then-act); registration itself is pure Rust under a short
        // `with_router` borrow that spans nothing reentrant. The delivery address (this core's
        // thread handle) is stored with the registration, so the router needs no second
        // address book.
        let core_token = self.as_mut().rust_mut().core_token;
        let holder = termigator_term_bridge::ghostty_session_holder(id);
        let delivery = self.qt_thread();
        let handle = match with_router(|registry| {
            registry.register_verified(id, core_token, holder, delivery)
        }) {
            Ok(handle) => handle,
            Err(e) => {
                // Cases A/B/E: visible error (no silent fallback); the tab closes with it.
                // The spawn succeeded, so the attempt is Running: it is settled while the
                // owner closes the pty (cancelled if alive, exited from the real wait).
                self.as_mut().rust_mut().get_mut().close_pty(&mut pty);
                return Err(e.to_string());
            }
        };
        let title = str_of(&req, "title").to_owned();
        let carry = str_of(&req, "carry_log").to_owned();
        // Re-read at launch time (as the old static was): a line this run already had to start
        // plainly runs without the bootstrap from the first effect, not only on the retry.
        let plain_seen = self.with_state(|app| needs_plain_shell(app, &inner));
        let mut state_spec = session_spec(&req, conn.as_ref(), plain_inner, plain_seen);
        self.as_mut().rust_mut().ssh_session =
            classify_terminal(&spec.command, conn.as_ref()).0 == SshClass::Session;
        state_spec.watch_login = self.ssh_session;
        self.as_mut().rust_mut().inner = inner;
        // As Files resolves the entry: the credential may bring the user name.
        let resolved = conn
            .as_ref()
            .map(|c| self.with_state(|app| apply_credential(c, credentials(&app.cfg))));
        self.as_mut().rust_mut().footer_machine = resolved.as_ref().map(login_key);
        self.as_mut().rust_mut().container_discovery = resolved.as_ref().and_then(|entry| {
            if self.ssh_session && entry.get("remote_command").is_none() {
                super::containers::Discovery::for_entry(entry, &lo)
            } else {
                None
            }
        });
        // Registered before attach: the bridge may deliver the first bytes right after
        // attach_pty(), and the registration already holds this core's delivery address.
        if let Err(e) = platform::attach(handle, &mut pty) {
            // Failure unwinding (plan §6): retire the fresh registration, detach exactly this
            // epoch's writer, close the pty and release the C++ claim (the object proved
            // unable to own the session). No registry borrow is held across any of these —
            // each is a reentrant-capable boundary.
            let epoch = handle.epoch;
            with_router(|registry| {
                registry.retire(id, epoch);
            });
            platform::detach(id, epoch);
            // `close_pty` cancels the feed of `r.id`/`r.epoch`, not yet this incarnation's.
            termigator_term_bridge::cancel_feed_ghostty_pty(id, epoch);
            // The spawn succeeded, so the attempt is Running: it is settled while the
            // owner closes the pty (cancelled if alive, exited from the real wait).
            self.as_mut().rust_mut().get_mut().close_pty(&mut pty);
            termigator_term_bridge::release_session(id, handle.holder_token);
            return Err(e.to_string());
        }
        {
            let r = self.as_mut().rust_mut().get_mut();
            r.id = id;
            r.epoch = handle.epoch;
            r.size = spec.size;
            r.pty = Some(pty);
            r.state = Some(Session::new(state_spec));
            r.base = Instant::now();
            r.has_exited = false;
        }
        self.as_mut().dispatch(Event::Spawned, false);
        // A remote session logs itself to a templated path (the decision and the path are
        // core's), unless a log runs on from the tab this one replaces.
        if !carry.is_empty() {
            let _ = self.as_mut().start_log(&QString::from(carry.as_str()));
        } else if let Some(path) = auto_log_path_with_home(
            &lo,
            conn.as_ref(),
            &title,
            local_time(),
            termigator_core::platform::home_text().as_deref(),
        ) {
            let err = self.as_mut().start_log(&QString::from(path.as_str()));
            if !err.is_empty() {
                let text = format!("Automatic session log could not start:\n{path}\n{}", err);
                self.as_mut().warn(&text);
            }
        }
        Ok(())
    }
}
