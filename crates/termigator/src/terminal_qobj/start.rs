//! The terminal start: the request → [`TabStart`] mapping, the ControlMaster gate, the
//! parked start and everything the launch does after the gate (spawn, registration, routing,
//! attach, the session state and the automatic log).

use super::effects::effect_json;
use super::helpers::{home_dir, launch_options, local_time, parse_json, str_of};
use super::router::with_router;
use super::*;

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
            mut spec,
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
            if let Some(attempt) = withdrawn
                && let Some(supervisor) = r.supervisor.as_deref()
            {
                supervisor.withdrawn(attempt);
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
        let supervisor_arc = self.as_mut().rust_mut().get_mut().supervisor.clone();
        let Some(supervisor_arc) = supervisor_arc else {
            // The same controlled error a refused `begin()` produces.
            return QString::from(UNAVAILABLE_TEXT);
        };
        // D2/D3 (Stage 2.2d): the app-built ssh line of a Unix tab may wait at
        // the gate. A `Wait` parks the start — the tab shows the waiting
        // overlay (G5, the holder may be any login to the host), `start()`
        // returns "" (poll without a pty does nothing) and `gate_released`
        // continues the start when the gate lets the attempt through; a
        // released start that fails reports on `startFailed` (D4).
        #[cfg_attr(windows, allow(unused_mut))]
        // Windows tabs run an argv or a login shell, never `BashLc`
        let mut gated_command: Option<ShellCommand> = None;
        #[cfg_attr(windows, allow(unused_mut))]
        let mut parked = false;
        #[cfg_attr(windows, allow(unused_mut))]
        let mut gated_attempt: Option<AttemptId> = None;
        if let ShellCommand::BashLc(line) = &spec.command
            && let Ok(built) = termigator_core::shell::split(line)
        {
            let argv: Vec<OsString> = built.iter().map(OsString::from).collect();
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
            let app = injected_app(&self.app, "TerminalCore").clone();
            match begin_gated(&app, &supervisor_arc, &argv, &env, deliver) {
                Begun::Run {
                    attempt,
                    argv: run_argv,
                } => {
                    gated_attempt = Some(attempt);
                    if run_argv != argv
                        && let Some(ungated) = ungated_line(line)
                    {
                        gated_command = Some(ShellCommand::BashLc(ungated));
                    }
                }
                Begun::Wait { attempt } => {
                    gated_attempt = Some(attempt);
                    parked = true;
                }
                Begun::Failed => return QString::from(UNAVAILABLE_TEXT),
            }
        }
        let Some(attempt) = gated_attempt.or_else(|| {
            // Not a gated line (or not splittable): `begin()` first (the attempt is
            // Armed, nothing runs yet — supervise.rs), then the launch.
            begin_session(Some(supervisor_arc.as_ref()), &spec, conn.as_ref()).ok()
        }) else {
            return QString::from(UNAVAILABLE_TEXT);
        };
        if let Some(command) = gated_command {
            spec.command = command;
        }
        let parked_start = ParkedStart {
            attempt,
            spec,
            conn,
            req,
            plain_inner,
            inner,
        };
        if parked {
            let wait = effect_json(&Effect::ShowStoppedOverlay {
                text: waiting_text(parked_start.conn.as_ref()),
            });
            self.as_mut().rust_mut().get_mut().parked = Some(parked_start);
            self.as_mut().emit_effects(vec![wait]);
            return QString::default();
        }
        match self.as_mut().launch(parked_start) {
            Ok(()) => QString::default(),
            Err(err) => QString::from(err.as_str()),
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
        let Some(supervisor) = self.as_mut().rust_mut().get_mut().supervisor.clone() else {
            return; // not reachable: a gated start needed the Supervisor
        };
        // The gate fell back after `max_wait` (G4): start with `ControlMaster=no`
        // (Stage 2.2c) — the line keeps its single `ControlMaster=auto` rewritten,
        // or stays as it is when the text does not occur exactly once.
        let Some(spec) = settle(
            released,
            spec,
            |mut spec| {
                if let ShellCommand::BashLc(line) = &spec.command
                    && let Some(ungated) = ungated_line(line)
                {
                    spec.command = ShellCommand::BashLc(ungated);
                }
                spec
            },
            &supervisor,
            attempt,
        ) else {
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
        let supervisor_arc = self.as_mut().rust_mut().supervisor.clone();
        let Some(supervisor) = supervisor_arc.as_deref() else {
            return Err(UNAVAILABLE_TEXT.to_owned());
        };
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
            supervisor,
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
        let startup = conn
            .as_ref()
            .and_then(|c| c.get("startup_commands"))
            .filter(|v| truthy(v))
            .map(value_str);
        let auto_reconnect = conn
            .as_ref()
            .and_then(|c| c.get("auto_reconnect"))
            .is_some_and(|v| matches!(v, Value::Bool(true)));
        let carry = str_of(&req, "carry_log").to_owned();
        // Re-read at launch time (as the old static was): a line this run already had to start
        // plainly runs without the bootstrap from the first effect, not only on the retry.
        let plain_seen = self.with_state(|app| needs_plain_shell(app, &inner));
        let state_spec = SessionSpec {
            title: title.clone(),
            startup_commands: startup,
            auto_reconnect,
            has_connection: conn.is_some(),
            reconnect_attempt: req
                .get("attempt")
                .and_then(J::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0),
            log_path: None,
            plain_inner: plain_inner.filter(|_| !plain_seen),
        };
        self.as_mut().rust_mut().inner = inner;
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
            std::env::var("HOME").ok().as_deref(),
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
