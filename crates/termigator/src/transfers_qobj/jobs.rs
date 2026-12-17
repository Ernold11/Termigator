//! `TransfersCore`'s invokables and job lifecycle: the queue lookup, polling the running
//! handles, starting / resuming / retrying jobs through the ControlMaster gate, the cancel
//! and the close. The decisions and the counters are core's; this module drives them.

use std::ffi::OsString;
use std::pin::Pin;
use std::sync::mpsc::TryRecvError;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use termigator_core::config::model::section;
use termigator_core::proc::supervisor::{Observed, Supervised};
use termigator_core::proc::transfer::{self, Event, ResumePlan};
use termigator_core::proto::scp::{SftpResume, sftp_resume_argv};
use termigator_core::proto::ssh_master::with_control_master_no;
use termigator_core::remote::transfers::{
    Applied, CancelStep, JobState, TransferJob, close_question, job_json, resumed, retried,
    title_text, ungated_argv,
};

use crate::app::gates::Released;
use crate::files_qobj::classify_ssh;
use crate::gate_start::{Begun, begin_gated, settle};
use crate::inject::borrow_handle;

use super::TransfersCoreRust;
use super::qobject;
use super::queue::{Meta, NON_UTF8_MSG, ResumeBuild, gate_argv, transfer_env};

fn qs(s: &str) -> QString {
    QString::from(s)
}

impl qobject::TransfersCore {
    pub(super) fn register_queue(self: Pin<&mut Self>, name: &QString) {
        let thread = self.qt_thread();
        // The registry lives in the shared state (GUI thread only): `queue_scp` finds the
        // thread there through the caller's injected handle. The entry stays after close —
        // `queue()` on a dead object returns `Err`, which the caller reports.
        let app = self.deps.handle("TransfersCore").clone();
        let name = name.to_string();
        borrow_handle(&app).transfer_queues.insert(name, thread);
    }

    pub(super) fn poll(mut self: Pin<&mut Self>) {
        let running: Vec<u64> = self.handles.keys().copied().collect();
        for id in running {
            let mut events = Vec::new();
            let mut gone = false;
            if let Some(h) = self.handles.get(&id) {
                loop {
                    match h.events().try_recv() {
                        Ok(ev) => events.push(ev),
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            gone = true;
                            break;
                        }
                    }
                }
            }
            for ev in events {
                self.as_mut().apply_event(id, ev);
            }
            if gone && self.handles.contains_key(&id) {
                // The worker always ends with a final event; a vanished channel is a failure.
                let message = "exit -1".to_owned();
                self.as_mut().apply_event(id, Event::Failed { message });
            }
        }
    }

    /// A worker event for `id`: the queue decides what it changes, the
    /// adapter carries it out. `Updated` reports the change; `Finished`
    /// drops the handle, reports the job finished and pumps (the order of
    /// `jobUpdated` before `jobFinished` is the panel's contract).
    fn apply_event(mut self: Pin<&mut Self>, id: u64, ev: Event) {
        match self.as_mut().rust_mut().queue.apply(id, &ev) {
            Applied::Ignored => {}
            Applied::Updated => self.as_mut().updated(id),
            Applied::Finished => {
                self.as_mut().rust_mut().handles.remove(&id);
                self.as_mut().updated(id);
                self.as_mut().finished(id);
                self.pump();
            }
        }
    }

    /// Emits `jobUpdated` for `id`.
    fn updated(mut self: Pin<&mut Self>, id: u64) {
        let text = self.json_of(id);
        if let Some(text) = text {
            self.as_mut().job_updated(qs(&text));
        }
    }

    fn finished(mut self: Pin<&mut Self>, id: u64) {
        if let Some(text) = self.json_of(id) {
            self.as_mut().job_finished(qs(&text));
        }
    }

    fn json_of(&self, id: u64) -> Option<String> {
        let job = self.queue.get(id)?;
        let purpose = self.meta.get(&id).map_or("", |m| m.purpose.as_str());
        Some(job_json(job, purpose))
    }

    pub(crate) fn add_job(mut self: Pin<&mut Self>, job: TransferJob, meta: Meta) {
        let id = self.as_mut().rust_mut().queue.add(job);
        self.as_mut().rust_mut().meta.insert(id, meta);
        if let Some(text) = self.json_of(id) {
            self.as_mut().job_added(qs(&text));
        }
        self.pump();
    }

    /// Starts what the policy allows and refreshes the counters.
    fn pump(mut self: Pin<&mut Self>) {
        for id in self.queue.startable() {
            self.as_mut().start(id);
        }
        let (active, total) = self.queue.counts();
        self.as_mut()
            .set_active_count(i32::try_from(active).unwrap_or(i32::MAX));
        self.as_mut()
            .set_job_count(i32::try_from(total).unwrap_or(i32::MAX));
        // A cancelled job still has a process to reap: its end is read by `poll()` too.
        let attached = !self.handles.is_empty();
        self.as_mut().set_busy(attached);
    }

    fn start(mut self: Pin<&mut Self>, id: u64) {
        // Only a queued job starts: a nested `pump()` (from `job_failed_closing`) may
        // already have finished an id the outer loop's snapshot still holds. The queue
        // marks it Running and hands its data over.
        let Some(job) = self.as_mut().rust_mut().queue.take_to_start(id) else {
            return;
        };
        let meta = self.meta.get(&id).cloned();
        // Files as another user (experimental): through its shell while one runs for the host.
        // No gate and no Supervisor: there is no ssh process (T7).
        let shell = meta
            .as_ref()
            .and_then(|m| termigator_core::remote::as_user::active(&m.conn));
        if let (Some(m), Some(shell)) = (meta.clone(), shell) {
            let handle = transfer::start_in_process(move |cancelled, report| {
                termigator_core::remote::as_user::transfer(
                    &shell,
                    job.upload,
                    m.recursive,
                    &job.local,
                    &job.remote,
                    cancelled,
                    report,
                )
            });
            self.as_mut().rust_mut().handles.insert(id, handle);
            self.as_mut().updated(id);
            return;
        }
        let Some(m) = meta else {
            // No meta (not reachable through queue_scp): today's start, unsupervised.
            let handle = transfer::start(job, None);
            self.as_mut().rust_mut().handles.insert(id, handle);
            self.as_mut().updated(id);
            return;
        };
        // Stage 2.1d-c (T6/T7): the attempt is begun before the gate decides, and
        // the gate identity is the ssh command line the Files builder produces for
        // the same `conn` — the key comes from `ssh -G`, the probe from
        // `ssh -O check`. The Supervisor always comes from the injected state.
        let supervisor = self.deps.supervisor("TransfersCore").clone();
        // The classification argv (T7): the scp argv, or — for a resume, whose
        // real argv is built in the worker — the gate's ssh argv (T6).
        if !m.resume {
            // Non-resume jobs have no gate identity (T6/T7): the begun attempt
            // tracks the transfer and the start is exactly as before Stage 2.1d.
            let scp_argv: Vec<OsString> = job
                .argv
                .iter()
                .map(|a| termigator_core::platform::os_string_from_vec(a.clone()))
                .collect();
            let (class, observed) = classify_ssh(&scp_argv);
            let Some(attempt) = supervisor.begin(class) else {
                // The Supervisor is shutting down: nothing will run (T7's Refused path).
                self.job_failed_closing(id);
                return;
            };
            self.start_now(
                id,
                job,
                m,
                Some(Supervised {
                    supervisor,
                    attempt,
                    observed,
                }),
                false,
            );
            return;
        }
        let launch = self.with_state(|app| section(&app.cfg, "launch").clone());
        let Some(gate_ssh) = gate_argv(&m.conn, &launch) else {
            // T6: without the ssh argv the transfer starts as today.
            self.start_now(id, job, m, None, false);
            return;
        };
        let (_, observed) = classify_ssh(&gate_ssh);
        let thread = self.qt_thread();
        let deliver = move |released: Released| {
            thread
                .queue(move |c: Pin<&mut qobject::TransfersCore>| c.gate_released(id, released))
                .is_ok()
        };
        let env = transfer_env(std::env::vars_os());
        let app = self.deps.handle("TransfersCore").clone();
        match begin_gated(
            &app,
            &supervisor,
            classify_ssh(&gate_ssh).0,
            &gate_ssh,
            &env,
            deliver,
        ) {
            Begun::Run {
                attempt,
                argv: run_argv,
            } => {
                // `Ungated` is the one answer whose argv differs: G4's
                // `ControlMaster=no` rewrite of the gate's ssh argv.
                let ungated = run_argv != gate_ssh;
                self.start_now(
                    id,
                    job,
                    m,
                    Some(Supervised {
                        supervisor,
                        attempt,
                        observed,
                    }),
                    ungated,
                );
            }
            Begun::Wait { attempt } => {
                // The job stays Running and occupies its parallelism slot (T7);
                // the notify continues it through `gate_released`.
                self.as_mut().rust_mut().gated.insert(id, attempt);
                self.as_mut().updated(id);
            }
            Begun::Failed => {
                self.job_failed_closing(id);
            }
        }
    }

    /// The actual start (T7): the gate has decided (`ungated` rewrites the
    /// command to `ControlMaster=no`, G4) or there is no gate. `sup` carries
    /// the begun attempt when the Supervisor is injected. The handle goes into
    /// the map and the job's JSON is updated.
    fn start_now(
        mut self: Pin<&mut Self>,
        id: u64,
        job: TransferJob,
        meta: Meta,
        sup: Option<Supervised>,
        ungated: bool,
    ) {
        let handle = if meta.resume {
            // Read on the GUI thread before the spawn: only owned data (`launch`,
            // `conn`, `job`) moves into the worker's argv builder, never a handle
            // or borrow.
            let launch = self.with_state(|app| section(&app.cfg, "launch").clone());
            let (local, remote) = (job.local.clone(), job.remote.clone());
            let (conn, recursive) = (meta.conn, meta.recursive);
            let build: ResumeBuild = Box::new(move |batch: &str| -> Result<ResumePlan, String> {
                let (Some(local), Ok(remote)) = (local.to_str(), std::str::from_utf8(&remote))
                else {
                    return Err(NON_UTF8_MSG.to_owned());
                };
                sftp_resume_argv(
                    &conn,
                    &launch,
                    &SftpResume {
                        local_path: local,
                        remote_path: remote,
                        batch_path: batch,
                        recursive,
                    },
                )
            });
            let build: ResumeBuild = if ungated {
                // G4: the built sftp argv runs with `ControlMaster=no`.
                Box::new(move |batch: &str| -> Result<ResumePlan, String> {
                    let (argv, text) = build(batch)?;
                    let argv_os: Vec<OsString> = argv.iter().map(OsString::from).collect();
                    let ungated_argv = with_control_master_no(&argv_os);
                    Ok((
                        ungated_argv
                            .iter()
                            .map(|s| s.to_string_lossy().into_owned())
                            .collect(),
                        text,
                    ))
                })
            } else {
                build
            };
            transfer::start_resume(job, sup, build)
        } else {
            let mut job = job;
            if ungated {
                job.argv = ungated_argv(&job.argv);
            }
            transfer::start(job, sup)
        };
        self.as_mut().rust_mut().handles.insert(id, handle);
        self.as_mut().updated(id);
    }

    /// The transfer will not start (T7's `Refused` path, or a refused `begin`):
    /// nothing was spawned, the job fails with the closing text and is reported
    /// finished, like any job that reached a final state.
    fn job_failed_closing(mut self: Pin<&mut Self>, id: u64) {
        self.as_mut().rust_mut().queue.fail_closing(id);
        self.as_mut().updated(id);
        self.as_mut().finished(id);
        self.pump();
    }

    /// The gate let a waiting transfer through (T8): start it on its attempt.
    /// Without a parked entry this is a no-op — the job was cancelled (the
    /// cancel withdrew its attempt) or removed with it.
    fn gate_released(mut self: Pin<&mut Self>, id: u64, released: Released) {
        let Some(attempt) = self.as_mut().rust_mut().gated.remove(&id) else {
            return;
        };
        let supervisor = self.deps.supervisor("TransfersCore").clone();
        let Some(job) = self.as_mut().rust_mut().queue.get(id).cloned() else {
            supervisor.withdrawn(attempt);
            return;
        };
        let Some(meta) = self.meta.get(&id).cloned() else {
            supervisor.withdrawn(attempt);
            return;
        };
        if job.state == JobState::Cancelled {
            // Should not happen (the cancel removes the entry); nothing starts.
            supervisor.withdrawn(attempt);
            return;
        }
        // The observed process (T4): the scp argv, or — for a resume, whose real
        // argv is built in the worker — the gate's ssh argv, recomputed from the
        // same `conn` the start used.
        let class_argv: Option<Vec<OsString>> = if meta.resume {
            let launch = self.with_state(|app| section(&app.cfg, "launch").clone());
            gate_argv(&meta.conn, &launch)
        } else {
            Some(
                job.argv
                    .iter()
                    .map(|a| termigator_core::platform::os_string_from_vec(a.clone()))
                    .collect(),
            )
        };
        let observed = class_argv
            .map(|a| classify_ssh(&a).1)
            .unwrap_or(Observed::Foreground);
        // `Ungated` is the only release that rewrites the command (G4); like
        // `as_user_released`, the flag is computed from the release itself.
        let ungated = released == Released::Ungated;
        let Some((job, meta, observed)) =
            settle(released, (job, meta, observed), |c| c, &supervisor, attempt)
        else {
            self.job_failed_closing(id);
            return;
        };
        self.start_now(
            id,
            job,
            meta,
            Some(Supervised {
                supervisor,
                attempt,
                observed,
            }),
            ungated,
        );
    }

    pub(super) fn cancel_ids(mut self: Pin<&mut Self>, ids_json: &QString) {
        let ids_json = ids_json.to_string();
        let parsed = serde_json::from_str(&ids_json);
        let ids: Vec<u64> =
            crate::qml_json::logged("cancel_ids", &ids_json, parsed).unwrap_or_default();
        // The queue decides what the cancel does to each job (and sets the
        // states); the loop below carries the steps out. The `gated` map only
        // ever shrinks here (a withdrawn step removes the entry), so a split
        // borrow of the two fields reads it as the loop goes.
        let steps = {
            let mut me = self.as_mut().rust_mut();
            let TransfersCoreRust { queue, gated, .. } = &mut *me;
            queue.cancel(&ids, |id| gated.contains_key(&id))
        };
        for (id, step) in steps {
            match step {
                CancelStep::Report => {
                    self.as_mut().updated(id);
                    self.as_mut().finished(id);
                }
                CancelStep::Withdraw => {
                    // A start parked at the gate has no handle (T8): its
                    // attempt is withdrawn — it never spawned — and the wait
                    // ends as a cancel reported like a queued one.
                    if let Some(attempt) = self.as_mut().rust_mut().gated.remove(&id) {
                        self.deps.supervisor("TransfersCore").withdrawn(attempt);
                    }
                    self.as_mut().updated(id);
                    self.as_mut().finished(id);
                }
                CancelStep::Stop => {
                    // The exit still comes from the real wait (`poll` reads
                    // it): the handle stays until then.
                    if let Some(h) = self.handles.get(&id) {
                        h.cancel();
                    }
                    self.as_mut().updated(id);
                }
            }
        }
        self.pump();
    }

    pub(super) fn resume(mut self: Pin<&mut Self>, id: i32) {
        let Some((old, meta)) = self.interrupted(id).filter(|(j, _)| !j.upload) else {
            return;
        };
        // The queue builds the new job; the adapter keeps what it remembers
        // about the start (a resume rebuilds the sftp command in the worker).
        let job = resumed(&old);
        let meta = Meta {
            resume: true,
            ..meta
        };
        self.as_mut().add_job(job, meta);
        self.remove(id);
    }

    pub(super) fn retry(mut self: Pin<&mut Self>, id: i32) {
        let Some((old, meta)) = self.interrupted(id).filter(|(j, _)| j.upload) else {
            return;
        };
        self.as_mut().add_job(retried(&old), meta);
        self.remove(id);
    }

    /// A failed or cancelled job with what it was started with.
    fn interrupted(&self, id: i32) -> Option<(TransferJob, Meta)> {
        let id = u64::try_from(id).ok()?;
        let old = self.queue.interrupted(id)?.clone();
        let meta = self.meta.get(&id)?.clone();
        Some((old, meta))
    }

    pub(super) fn remove(mut self: Pin<&mut Self>, id: i32) {
        let Ok(id) = u64::try_from(id) else { return };
        if self.as_mut().rust_mut().queue.remove_finished(id).is_some() {
            self.as_mut().rust_mut().meta.remove(&id);
            self.as_mut().job_removed(i32::try_from(id).unwrap_or(0));
            self.pump();
        }
    }

    pub(super) fn clear_finished(mut self: Pin<&mut Self>) {
        let gone = self.as_mut().rust_mut().queue.clear_finished();
        for job in gone {
            self.as_mut().rust_mut().meta.remove(&job.id);
            self.as_mut()
                .job_removed(i32::try_from(job.id).unwrap_or(0));
        }
        self.pump();
    }

    pub(super) fn question(&self) -> QString {
        let text = close_question(self.active_count);
        if text.is_empty() {
            QString::default()
        } else {
            qs(&text)
        }
    }

    pub(super) fn title(&self) -> QString {
        qs(&title_text(self.active_count))
    }

    pub(super) fn jobs_json(&self) -> QString {
        let rows: Vec<serde_json::Value> = self
            .queue
            .jobs()
            .iter()
            .filter_map(|j| serde_json::from_str(&self.json_of(j.id)?).ok())
            .collect();
        qs(&serde_json::Value::Array(rows).to_string())
    }

    pub(super) fn shutdown(mut self: Pin<&mut Self>) {
        // The queue decides what the closing does to every unfinished job (and
        // sets the states); the `gated` map only ever shrinks here, so a split
        // borrow of the two fields reads it as the loop goes.
        let steps = {
            let mut me = self.as_mut().rust_mut();
            let TransfersCoreRust { queue, gated, .. } = &mut *me;
            queue.shutdown(|id| gated.contains_key(&id))
        };
        for (id, step) in steps {
            match step {
                CancelStep::Withdraw => {
                    // A start parked at the gate has no handle (T8): its
                    // attempt is withdrawn — it never spawned — and the job is
                    // reported finished like a queued one cancelled at close.
                    if let Some(attempt) = self.as_mut().rust_mut().gated.remove(&id) {
                        self.deps.supervisor("TransfersCore").withdrawn(attempt);
                    }
                    self.as_mut().updated(id);
                    self.as_mut().finished(id);
                }
                CancelStep::Stop => {
                    // A started job is cancelled through its handle and
                    // dropped from the map at once: nothing reads its exit
                    // after the close, so there is no signal. A queued job
                    // never had one — it is silently cancelled.
                    if let Some(h) = self.as_mut().rust_mut().handles.remove(&id) {
                        h.cancel();
                    }
                }
                // Unreachable from `shutdown` (only CancelStep::Withdraw and
                // CancelStep::Stop come out of it), but the report is the same
                // meaning as everywhere else.
                CancelStep::Report => {
                    self.as_mut().updated(id);
                    self.as_mut().finished(id);
                }
            }
        }
        self.pump();
    }
}
