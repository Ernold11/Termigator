//! The session's live state: the output tap handling, the resizes, the reaping poll, the
//! overlay keys and the attention events, plus the close and the local queries.

use std::pin::Pin;
use std::time::Instant;

#[cfg(not(unix))]
use termigator_core::proto::local_shell::windows_local_dir;

use cxx_qt::CxxQtType;
use cxx_qt_lib::QString;
use termigator_core::config::doc::Value;
use termigator_core::config::model::{section, truthy};
use termigator_core::proc::pty::{Pty, SinkEvent, Size};
use termigator_core::remote::{footer_shell, windows::is_windows_path};
use termigator_core::session_state::{Event, StopKey};
use termigator_core::text::osc7::OSC7_SHELL_SNIPPET;

use crate::platform;

use super::look::{bell_due, opt_bool};
use super::router::{sink_batch_is_current, with_router};
use super::supervise::{poll_pty, resolve_closing};
use super::{TerminalCoreRust, qobject};

impl TerminalCoreRust {
    /// The host's own shell spoke (its folder or PID report). Not the distribution's name: a
    /// server's banner shows that before the password question.
    fn logged_in(&mut self) -> bool {
        if !self.has_exited
            && let Some(machine) = self.footer_machine.take()
        {
            self.footer_hold = Some(footer_shell::hold(machine));
            return true;
        }
        false
    }

    /// The owner's `Pty::close()` with the attempt accounting (Stage 2.1c §7 C/D):
    /// cancellation signalled while the process is alive, the exit reported only from the
    /// real `wait()` inside [`Pty::close`]. A close that cannot reap leaves the attempt open
    /// (the shutdown sweep resolves it).
    pub(super) fn close_pty(&mut self, pty: &mut Pty) {
        // The reader must stop waiting for this (GUI) thread before the pty closes — closing
        // a ConPTY may wait until its output is read (back-pressure, bridge).
        termigator_term_bridge::cancel_feed_ghostty_pty(self.id, self.epoch);
        self.attempt = resolve_closing(self.deps.supervisor("TerminalCore"), self.attempt, pty);
    }
}

impl qobject::TerminalCore {
    pub(super) fn on_output(mut self: Pin<&mut Self>, data: &[u8]) {
        // Phase 3 (P3-3): the tap is stamped here; the worker does the sink work
        // off the GUI thread. The state machine (dispatch) and `output_count`
        // stay here (P3-8).
        self.as_mut()
            .rust_mut()
            .get_mut()
            .sink
            .output(data.to_vec(), Instant::now());
        let r = self.as_mut().rust_mut().get_mut();
        r.output_count = r.output_count.wrapping_add(1);
        self.as_mut().dispatch(Event::Output(data), false);
    }

    /// The worker found something in the queued chunks (P3-4): today's handling
    /// of the sink events, unchanged. A batch of another sink generation is
    /// dropped whole — a late `Cwd` must not reach the next session.
    pub(super) fn on_sink_events(
        mut self: Pin<&mut Self>,
        worker_gen: u64,
        events: Vec<SinkEvent>,
    ) {
        if !sink_batch_is_current(worker_gen, self.as_mut().rust_mut().sink_gen) {
            return;
        }
        for e in events {
            match e {
                SinkEvent::Distro(id) => self.as_mut().distro_detected(QString::from(id)),
                SinkEvent::Cwd(dir) => {
                    if !is_windows_path(dir.as_bytes()) && self.as_mut().rust_mut().logged_in() {
                        self.as_mut().announce_workloads();
                    }
                    self.as_mut().directory_changed(QString::from(dir.as_str()));
                }
                SinkEvent::ShellPid(pid) => {
                    if self.as_mut().rust_mut().logged_in() {
                        self.as_mut().announce_workloads();
                    }
                    self.as_mut().rust_mut().shell_pid = pid;
                }
            }
        }
    }

    fn announce_workloads(mut self: Pin<&mut Self>) {
        if let Some(discovery) = &self.container_discovery {
            let machine = QString::from(discovery.key.as_ref());
            self.as_mut().workloads_ready(machine);
        }
    }

    pub(super) fn on_resized(mut self: Pin<&mut Self>, cols: u16, rows: u16, pixels: (u16, u16)) {
        let r = self.as_mut().rust_mut().get_mut();
        r.size = Size { cols, rows };
        r.sink.resized(r.size);
        // The pty is ours: the bridge's on_resize leaves the resizing to Rust.
        if let Some(pty) = r.pty.as_ref() {
            let _ = pty.resize(r.size, pixels); // the child is gone, or the pty closed under us
        }
    }

    pub(super) fn poll(mut self: Pin<&mut Self>) {
        let exited = {
            let r = self.as_mut().rust_mut().get_mut();
            if r.has_exited {
                return;
            }
            let Some(pty) = r.pty.as_mut() else { return };
            // Stage 2.1c §7 B/E: only a confirmed `Ok(Some(status))` from `try_wait` is an
            // exit — it settles the attempt exactly once, with the platform exit code.
            // `Ok(None)` (still running) and an `Err` (the child cannot be asked about:
            // not a confirmed, reaped exit) report nothing to the Supervisor; the attempt
            // stays open for a real outcome (a later close's `wait()`, or the sweep).
            poll_pty(Some(r.deps.supervisor("TerminalCore")), &mut r.attempt, pty)
        };
        let Some(code) = exited else {
            return;
        };
        let r = self.as_mut().rust_mut();
        // OpenSSH also exits 255 on a failed login. Only an observed login can be lost.
        let transport_lost = r.ssh_session && r.footer_hold.is_some() && code == Some(255);
        // The epoch is copied out before the bridge/thread operations below (copy-then-act).
        let (id, epoch) = (r.id, r.epoch);
        // ConPTY keeps its pipe open after the child exits, so the reader thread never reaches
        // EOF: end the session here, the way a real EOF would, and drop the writer so both
        // feed threads finish instead of staying blocked on a dead pty. The posted EOF carries
        // this incarnation's epoch (E2/E3): after a `close()` the route-time check rejects it.
        platform::detach(id, epoch);
        // Only ConPTY needs it: a Unix reader reaches EIO itself after the last output,
        // and an EOF posted here would overtake the output it has not read yet.
        #[cfg(windows)]
        termigator_term_bridge::eof_ghostty_pty(id, epoch);
        self.as_mut().rust_mut().has_exited = true;
        self.as_mut().rust_mut().footer_hold = None;
        let notify = self.with_state(|app| {
            section(&app.cfg, "window")
                .get("notify_on_disconnect")
                .is_some_and(truthy)
        });
        self.as_mut().exited(transport_lost);
        self.as_mut().dispatch(
            Event::Exited {
                notify_on_disconnect: notify,
                code,
            },
            false,
        );
    }

    pub(super) fn tick(self: Pin<&mut Self>) {
        self.dispatch(Event::Tick, true);
    }

    pub(super) fn overlay_key(self: Pin<&mut Self>, key: &QString, modifier: bool) -> bool {
        let key = match key.to_string().as_str() {
            "r" => StopKey::R,
            "enter" => StopKey::Enter,
            "s" => StopKey::S,
            _ => return false,
        };
        if modifier {
            return false;
        }
        // The machine only reacts on a stopped session with its overlay up; the key is the
        // overlay's either way, so the terminal never sees R / Enter / S of a dead session.
        self.dispatch(Event::Key { key, modifier }, false);
        true
    }

    pub(super) fn restart_requested(self: Pin<&mut Self>) {
        self.dispatch(Event::RestartRequested, false);
    }

    pub(super) fn start_refused(self: Pin<&mut Self>, reason: &QString, locked: bool) {
        let reason = &reason.to_string();
        self.dispatch(Event::StartRefused { reason, locked }, false);
    }

    pub(super) fn unlocked(self: Pin<&mut Self>) {
        self.dispatch(Event::Unlocked, false);
    }

    pub(super) fn tab_seen(self: Pin<&mut Self>) {
        self.dispatch(Event::TabSeen, false);
    }

    pub(super) fn bell(self: Pin<&mut Self>, current_tab: bool, window_active: bool) {
        let sound = self.with_state(|app| {
            let empty = Value::Null;
            opt_bool(app.cfg.get("launch").unwrap_or(&empty), "bell_sound", true)
        });
        if sound && bell_due(Instant::now()) {
            qobject::play_bell();
        }
        self.dispatch(
            Event::Bell {
                current_tab,
                window_active,
            },
            false,
        );
    }

    pub(super) fn activity(self: Pin<&mut Self>, current_tab: bool, window_active: bool) {
        self.dispatch(
            Event::Activity {
                current_tab,
                window_active,
            },
            false,
        );
    }

    pub(super) fn close(mut self: Pin<&mut Self>) {
        // Plan §9 (close): retire the registration first — every later route-time check sees
        // the tombstone — then detach exactly this epoch's writer. No registry borrow is held
        // across `platform::detach` (C++/thread operations). The C++ claim is NOT released
        // (restart timing and deferred destroy must not be raced); the object's destructor
        // frees it.
        let id = self.id;
        let epoch = self.epoch;
        if epoch != 0 {
            with_router(|registry| {
                registry.retire(id, epoch);
            });
        }
        platform::detach(id, epoch);
        let disarm = {
            let r = self.as_mut().rust_mut().get_mut();
            // Phase 3 (P3-7): the worker drains — every queued output written, the
            // recording's final flush done — and the thread is joined. The
            // generation is bumped: late batches of the closed worker are dropped.
            r.sink.close();
            r.sink_gen += 1;
            // Stage 2.2d (D5): a start parked at the gate never spawned — its
            // attempt is withdrawn, so the gate lets the queue go; a later
            // `gate_released` finds no parked start (its notify went with the
            // owner entry in the registry).
            if let Some(parked) = r.parked.take() {
                r.deps.supervisor("TerminalCore").withdrawn(parked.attempt);
            }
            if let Some(mut pty) = r.pty.take() {
                // Stage 2.1c §7 C: the tab's close is a cancellation of a *live* process
                // at most; the exit comes only from the real `wait()` inside the existing
                // `Pty::close()`. A process `poll()` already reaped resolves nothing more
                // (its attempt was settled there), and a close that cannot reap leaves
                // the attempt open for the shutdown sweep.
                r.close_pty(&mut pty); // kills only our own child, only while it is alive
            }
            // Invalidate queued deliveries (plan §7 site 5) after cancelling the real epoch.
            r.epoch = 0;
            let now = r.base.elapsed();
            if let Some(state) = r.state.as_mut() {
                state.handle(now, Event::UserClosed);
            }
            r.has_exited = true;
            r.footer_hold = None;
            r.container_discovery = None;
            r.armed.take().is_some()
        };
        if disarm {
            self.timer_arm(-1);
        }
    }

    pub(super) fn is_running(&self) -> bool {
        self.pty.is_some() && !self.has_exited
    }

    pub(super) fn local_cwd(&self, reported: &QString) -> QString {
        // Windows: the child's directory is not ours to read, only what the shell reports.
        #[cfg(unix)]
        let cwd = {
            let _ = reported;
            self.pty
                .as_ref()
                .filter(|_| !self.has_exited)
                .and_then(|p| std::fs::read_link(format!("/proc/{}/cwd", p.pid())).ok())
                .map(|c| c.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        #[cfg(not(unix))]
        let cwd = windows_local_dir(&self.inner, &reported.to_string());
        QString::from(cwd.as_str())
    }

    pub(super) fn osc7_snippet(&self) -> QString {
        QString::from(OSC7_SHELL_SNIPPET)
    }

    pub(super) fn shell_pid(&self) -> i32 {
        i32::try_from(self.shell_pid).unwrap_or(0)
    }

    pub(super) fn output_count(&self) -> i32 {
        self.output_count
    }
}
