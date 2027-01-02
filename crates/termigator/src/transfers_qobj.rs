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
use std::pin::Pin;

use cxx_qt::CxxQtType;
use termigator_core::proc::supervisor::AttemptId;
use termigator_core::proc::transfer::TransferHandle;
use termigator_core::remote::transfers::{DEFAULT_PARALLEL, TransferQueue};

use crate::inject::Injected;
use crate::shell_qobj::AppState;

// The pure view helpers of the queue live in core (`state_text`, `job_json`, `title_text`,
// `ungated_argv`). (`StopRunning` / `stop_of_running` are core's decision internals now —
// 5b-4b — nothing outside the queue needs them.)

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

        /// Queues a copy (`move_them`: a move) of the paths `sources_json` into the folder
        /// `target` on this computer. `existing`: "overwrite" or "skip"; with "" nothing is
        /// queued when names exist there, and they come back as a JSON array to ask about
        /// (otherwise "").
        #[qinvokable]
        fn copy_on_computer(
            self: Pin<&mut TransfersCore>,
            sources_json: &QString,
            target: &QString,
            move_them: bool,
            existing: &QString,
            owner: &QString,
        ) -> QString;

        /// Queues copying one local path into `folder` under `new_name` (Commander
        /// Shift+F5); an existing target is refused, never replaced.
        #[qinvokable]
        fn copy_on_computer_as(
            self: Pin<&mut TransfersCore>,
            source: &QString,
            folder: &QString,
            new_name: &QString,
            owner: &QString,
        );

        /// Queues a copy or move within the source side's host. Returns any preparation error.
        #[qinvokable]
        fn copy_on_host(
            self: Pin<&mut TransfersCore>,
            sources_json: &QString,
            target: &QString,
            move_them: bool,
            owner: &QString,
        ) -> QString;

        /// Queues copying a host path to a new name. Returns any preparation error.
        #[qinvokable]
        fn copy_on_host_as(
            self: Pin<&mut TransfersCore>,
            source: &QString,
            target: &QString,
            owner: &QString,
        ) -> QString;

        /// Drains the running jobs' events (a timer calls it while `busy`).
        #[qinvokable]
        fn poll(self: Pin<&mut TransfersCore>);

        /// Cancel: the jobs in `ids_json` (a JSON array), all active ones when it is empty.
        #[qinvokable]
        fn cancel_ids(self: Pin<&mut TransfersCore>, ids_json: &QString);

        /// Context menu "Resume" of an interrupted download (sftp `reget`).
        #[qinvokable]
        fn resume(self: Pin<&mut TransfersCore>, id: i32) -> QString;

        /// Context menu "Retry" of a failed or cancelled upload.
        #[qinvokable]
        fn retry(self: Pin<&mut TransfersCore>, id: i32) -> QString;

        /// The saved passwords were locked: ended jobs keep none. (`resume` / `retry` read it
        /// again: "" = queued, "locked" = the master password first, else why not.)
        #[qinvokable]
        fn forget_passwords(self: Pin<&mut TransfersCore>);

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
    queue_name: String,
    meta: HashMap<u64, Meta>,
    /// Passwords typed into this queue's Files panels since the last lock, by
    /// `login_key` (memory only): Retry after a lock ([`login_again`]).
    typed: HashMap<String, termigator_core::vault::Secret>,
    handles: HashMap<u64, TransferHandle>,
    /// Starts parked at the gate (Stage 2.1d-c, T7), by job id: the attempt
    /// waits for the terminal's login; `gate_released` starts the job when the
    /// gate lets it through. No handle while parked — the job stays `Running`
    /// and occupies its parallelism slot.
    gated: HashMap<u64, AttemptId>,
    /// The one Supervisor of this app instance (a clone of the state's, injected in
    /// `initialize`, like FilesCore's): every transfer process is reported to it as an
    /// attempt (Stage 2.1d-b/c); also the handed-over application state, read for the launch
    /// section when a resume is built and never sent to a worker thread.
    deps: Injected,
}

impl Default for TransfersCoreRust {
    fn default() -> Self {
        Self {
            active_count: 0,
            job_count: 0,
            busy: false,
            queue: TransferQueue::new(DEFAULT_PARALLEL),
            queue_name: String::new(),
            meta: HashMap::new(),
            typed: HashMap::new(),
            handles: HashMap::new(),
            gated: HashMap::new(),
            deps: Injected::default(),
        }
    }
}

impl TransfersCoreRust {
    /// Runs `f` with the injected shared state (the config `AppController` persists). Called
    /// only on the GUI thread; the borrow is held only inside `f` — no Qt call, signal
    /// emission or reentrant invokable happens while it is held (a violation panics on the
    /// `try_borrow_mut` guard). Worker threads only ever receive owned data extracted here.
    fn with_state<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> R {
        let mut app = self.deps.state("TransfersCore");
        f(&mut app)
    }
}

impl cxx_qt::Initialize for qobject::TransfersCore {
    fn initialize(mut self: Pin<&mut Self>) {
        // Injected once, when QML constructs the queue: the same state `AppController` reads
        // and saves. There is no fallback — a missing `hand_over` fails here, loudly.
        self.as_mut().rust_mut().deps = Injected::from_root();
    }
}

#[cfg(test)]
mod tests;

#[cfg(all(test, target_os = "linux"))]
pub(crate) use jobs::check_transfer_refusal;
