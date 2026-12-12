//! Transfer queue of a Files panel: `TransfersCore`, exposed to QML as
//! `Termigator.TransfersCore`; one per panel (the side panel and every Files tab keep their own
//! queue).
//!
//! The model of a job, the FIFO policy and the scp meter parser are core's
//! (`termigator_core::remote::transfers`); the scp / sftp processes are core's too
//! (`termigator_core::proc::transfer`), which reports them to the Supervisor (Stage
//! 2.1d-b). This object owns the queue and the running [`TransferHandle`]s and tells QML
//! what changed: `jobAdded` / `jobUpdated` (a JSON object, see
//! [`job_json`]), `jobRemoved(id)` and `jobFinished(json)` for every job reaching a final state.
//! QML calls `poll()` from a timer while `busy` (the handles' channels are drained
//! there), so no thread has to reach into this object.
//!
//! A transfer whose argv carries an app-managed ControlPersist goes through the
//! ControlMaster gate before it starts (Stage 2.1d-c, T5–T8): its key is the ssh
//! command line the Files builder produces for the same `conn` ([`gate_argv`]), and a
//! start that has to wait is parked in `gated` — the job stays `Running` (it occupies
//! its parallelism slot) and the notify continues it through `gate_released`. Files as
//! another user runs in its own shell with no ssh process: no gate, no Supervisor.
//!
//! Other objects add jobs with [`queue_scp`]: the queue is looked up by the name the QML side
//! registered (`registerQueue`) in the shared application state, so the Files object and the
//! sync dialog need no reference to it.
//!
//! The handed-over application state reaches this object as an [`AppStateHandle`] injected in
//! `initialize` (borrowed only for one call); the registry of queues lives in that same state,
//! so [`queue_scp`] takes the caller's handle and never reaches a global. All AppState borrows
//! are on the GUI thread and short-lived: they end before `CxxQtThread::queue`, and every
//! worker only ever gets owned data extracted before the spawn.

use std::collections::HashMap;
use std::ffi::OsString;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::mpsc::TryRecvError;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use termigator_core::config::doc::Value;
use termigator_core::config::model::section;
use termigator_core::credentials::reveal_with_credential;
use termigator_core::proc::supervisor::{AttemptId, Observed, Supervisor};
use termigator_core::proc::transfer::{self, Event, ResumePlan, Supervised, TransferHandle};
use termigator_core::proto::scp::{ScpTransfer, SftpResume, scp_argv, sftp_resume_argv};
use termigator_core::proto::ssh::{self, ssh_password_env};
use termigator_core::proto::ssh_master::with_control_master_no;
use termigator_core::remote::transfers::{
    Applied, CancelStep, DEFAULT_PARALLEL, JobState, TransferJob, TransferQueue, close_question,
    resumed, retried,
};
use termigator_core::vault::{self, Revealed, Secret};

// The pure view helpers of the queue live in core (`state_text`, `job_json`, `title_text`,
// `ungated_argv`); re-exported so their path does not move. (`StopRunning` / `stop_of_running`
// are core's decision internals now — 5b-4b — nothing outside the queue needs them.)
pub use termigator_core::remote::transfers::{job_json, title_text, ungated_argv};

use crate::app::gates::Released;
use crate::files_qobj::{classify_ssh, credentials};
use crate::gate_start::{Begun, begin_gated, settle};
use crate::shell_qobj::{self, AppState, AppStateHandle};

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
        #[qproperty(i32, active_count)]
        #[qproperty(i32, job_count)]
        #[qproperty(bool, busy)]
        type TransfersCore = super::TransfersCoreRust;

        /// A job entered the queue (`json`: [`super::job_json`]).
        #[qsignal]
        fn job_added(self: Pin<&mut TransfersCore>, json: QString);

        /// A job's state or progress changed.
        #[qsignal]
        fn job_updated(self: Pin<&mut TransfersCore>, json: QString);

        /// A job left the list (Remove from list, Clear finished, resume / retry replacing it).
        #[qsignal]
        fn job_removed(self: Pin<&mut TransfersCore>, id: i32);

        /// A job reached done / failed / cancelled (the panel refreshes, opens the editor, …).
        #[qsignal]
        fn job_finished(self: Pin<&mut TransfersCore>, json: QString);

        /// Makes this queue findable by `name` for [`super::queue_scp`]; call once.
        #[qinvokable]
        fn register_queue(self: Pin<&mut TransfersCore>, name: &QString);

        /// Drains the running jobs' events (a timer calls it while `busy`).
        #[qinvokable]
        fn poll(self: Pin<&mut TransfersCore>);

        /// Cancel: the jobs in `ids_json` (a JSON array), all active ones when it is empty.
        #[qinvokable]
        fn cancel_ids(self: Pin<&mut TransfersCore>, ids_json: &QString);

        /// Context menu "Resume" of an interrupted download (sftp `reget`).
        #[qinvokable]
        fn resume(self: Pin<&mut TransfersCore>, id: i32);

        /// Context menu "Retry" of a failed or cancelled upload.
        #[qinvokable]
        fn retry(self: Pin<&mut TransfersCore>, id: i32);

        /// Context menu "Remove from list" (finished jobs only).
        #[qinvokable]
        fn remove(self: Pin<&mut TransfersCore>, id: i32);

        #[qinvokable]
        fn clear_finished(self: Pin<&mut TransfersCore>);

        /// The close question of a Files tab with transfers running, else "".
        #[qinvokable]
        fn question(self: &TransfersCore) -> QString;

        /// "Transfers" or "Transfers — N active".
        #[qinvokable]
        fn title(self: &TransfersCore) -> QString;

        /// Every job as a JSON array (for the view when it is created again, and tests).
        #[qinvokable]
        fn jobs_json(self: &TransfersCore) -> QString;

        /// Window or tab closing: cancels everything that is not finished.
        #[qinvokable]
        fn shutdown(self: Pin<&mut TransfersCore>);
    }

    impl cxx_qt::Threading for TransfersCore {}
    impl cxx_qt::Initialize for TransfersCore {}
}

mod jobs;
mod queue;

pub use queue::*;

pub struct TransfersCoreRust {
    active_count: i32,
    job_count: i32,
    busy: bool,
    queue: TransferQueue,
    meta: HashMap<u64, Meta>,
    handles: HashMap<u64, TransferHandle>,
    /// Starts parked at the gate (Stage 2.1d-c, T7), by job id: the attempt
    /// waits for the terminal's login; `gate_released` starts the job when the
    /// gate lets it through. No handle while parked — the job stays `Running`
    /// and occupies its parallelism slot.
    gated: HashMap<u64, AttemptId>,
    /// The one Supervisor of this app instance (a clone of the state's, injected in
    /// `initialize`, like FilesCore's): every transfer process is reported to it as an
    /// attempt (Stage 2.1d-b/c). `None` before injection: the jobs start unsupervised,
    /// exactly as they did before Stage 2.1d.
    supervisor: Option<Arc<Supervisor>>,
    /// The handed-over application state, shared with the shell (injected in `initialize`):
    /// read for the launch section when a resume is built; never sent to a worker thread.
    app: Option<AppStateHandle>,
}

impl Default for TransfersCoreRust {
    fn default() -> Self {
        Self {
            active_count: 0,
            job_count: 0,
            busy: false,
            queue: TransferQueue::new(DEFAULT_PARALLEL),
            meta: HashMap::new(),
            handles: HashMap::new(),
            gated: HashMap::new(),
            supervisor: None,
            app: None,
        }
    }
}

impl TransfersCoreRust {
    /// Runs `f` with the injected shared state (the config `AppController` persists). Called
    /// only on the GUI thread; the borrow is held only inside `f` — no Qt call, signal
    /// emission or reentrant invokable happens while it is held (a violation panics on the
    /// `try_borrow_mut` guard). Worker threads only ever receive owned data extracted here.
    fn with_state<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> R {
        let mut app = shell_qobj::borrow_app(&self.app, "TransfersCore");
        f(&mut app)
    }
}

impl cxx_qt::Initialize for qobject::TransfersCore {
    fn initialize(mut self: Pin<&mut Self>) {
        // Injected once, when QML constructs the queue: the same state `AppController` reads
        // and saves. There is no fallback — a missing `hand_over` fails here, loudly.
        let app = shell_qobj::app_state_handle();
        self.as_mut().rust_mut().supervisor = Some(Arc::clone(&app.borrow().supervisor));
        self.as_mut().rust_mut().app = Some(app);
    }
}

#[cfg(test)]
mod tests;
