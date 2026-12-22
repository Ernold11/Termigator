//! The one place the handed-over [`AppState`] reaches the QObjects.
//!
//! `run()` loads the config and calls [`hand_over`] once, before the QML engine starts. Every
//! `initialize()` that needs the state calls [`Injected::from_root`], which keeps one handle
//! ([`AppStateHandle`]) and one `Arc<Supervisor>` clone for the object's lifetime — replacing
//! the per-object `Option` fields and the helpers each of them used to reach through
//! `shell_qobj`. The state itself is shared, never copied, and a borrow is held only for one
//! call ([`Injected::state`]).

use std::cell::{RefCell, RefMut};
use std::rc::Rc;
use std::sync::Arc;

use termigator_core::proc::supervisor::Supervisor;

use crate::shell_qobj::AppState;

thread_local! {
    static APP: RefCell<Option<AppStateHandle>> = const { RefCell::new(None) };
}

/// A shared handle to the handed-over [`AppState`]: clones all borrow the one state the shell
/// saves (`Rc`, GUI thread only, like the state itself). Injected into every QObject that needs
/// it in `initialize()`; a handle is never a copy — mutations through it are exactly the ones
/// [`Injected::state`] hands out and `persist()` saves.
pub(crate) type AppStateHandle = Rc<RefCell<AppState>>;

/// Hands the loaded config to the QObjects that `ShellWindow.qml` creates. `run()` calls this
/// once before QML starts; calling it again replaces the stored state (what [`root`] then
/// sees), it is not an error. Returns a clone of the stored handle.
pub(crate) fn hand_over(state: AppState) -> AppStateHandle {
    let handle = Rc::new(RefCell::new(state));
    APP.with(|s| *s.borrow_mut() = Some(Rc::clone(&handle)));
    handle
}

/// A clone of the handle to the handed-over state ([`AppStateHandle`]): the state itself is
/// shared, never copied. Fails loudly before [`hand_over`] — there is no fallback that would
/// construct a default config implicitly.
fn root() -> AppStateHandle {
    APP.with(|s| {
        s.borrow().as_ref().map(Rc::clone).expect(
            "AppState is not handed over: run() must load it and call hand_over() before the QML \
             engine starts; tests construct AppState and call hand_over() on the current thread",
        )
    })
}

/// [`Injected::state`] for a handle the caller already holds.
pub(crate) fn borrow_handle(app: &AppStateHandle) -> RefMut<'_, AppState> {
    app.try_borrow_mut()
        .expect("AppState borrow held across a callback")
}

/// What one QObject takes from the handed-over state in `initialize()`: the shared handle and
/// the one Supervisor of this app instance (a clone of the state's — workers only ever receive
/// that `Arc`, never the handle). `None` before injection; every accessor then fails loudly
/// with the owner's name instead of silently working on a default config (audit L-2).
#[derive(Default)]
pub(crate) struct Injected(Option<(AppStateHandle, Arc<Supervisor>)>);

impl Injected {
    /// Takes the handed-over state: the same handle every other object shares and one
    /// `Arc<Supervisor>` clone. The state is borrowed only for that clone.
    pub(crate) fn from_root() -> Self {
        let handle = root();
        let supervisor = Arc::clone(&handle.borrow().supervisor);
        Self(Some((handle, supervisor)))
    }

    /// The injected handle when there is one (e.g. for a destructor, which must not fail
    /// loudly when the object was never initialized).
    pub(crate) fn handle_opt(&self) -> Option<&AppStateHandle> {
        self.0.as_ref().map(|(handle, _)| handle)
    }

    /// The checked handle: an object that `initialize()` did not inject fails loudly here
    /// instead of silently working on a default config.
    pub(crate) fn handle(&self, owner: &str) -> &AppStateHandle {
        self.0
            .as_ref()
            .map(|(handle, _)| handle)
            .unwrap_or_else(|| {
                panic!(
                    "{owner} has no AppState: initialize() must inject the handed-over state \
                     (run() calls hand_over() before the QML engine starts)"
                )
            })
    }

    /// The checked Supervisor: by the same rule as [`Self::handle`].
    pub(crate) fn supervisor(&self, owner: &str) -> &Arc<Supervisor> {
        self.0
            .as_ref()
            .map(|(_, supervisor)| supervisor)
            .unwrap_or_else(|| {
                panic!(
                    "{owner} has no Supervisor: initialize() must inject the handed-over state's \
                     supervisor"
                )
            })
    }

    /// The state, borrowed for one call. Fails loudly when `initialize()` did not inject it or
    /// when a borrow is held across a callback (an invokable reentering).
    pub(crate) fn state(&self, owner: &str) -> RefMut<'_, AppState> {
        borrow_handle(self.handle(owner))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use termigator_core::config::doc::Value;

    fn state() -> AppState {
        AppState {
            paths: crate::shell_qobj::app_paths(),
            cfg: Value::Map(Vec::new()),
            last_konsole_pid: None,
            supervisor: Arc::new(Supervisor::new()),
            gates: crate::app::gates::GateRegistry::new(crate::app::cm_gate::Budgets::default()),
            plain_shell_lines: Vec::new(),
            transfer_queues: std::collections::HashMap::new(),
            commander_conns: std::collections::HashMap::new(),
            restart: false,
            update: Default::default(),
        }
    }

    /// Not injected: the accessor fails loudly with the owner's name (the message QML-side
    /// objects show instead of a silent default config).
    #[test]
    #[should_panic(expected = "X has no AppState")]
    fn handle_without_injection_fails_loudly() {
        let _ = Injected::default().handle("X");
    }

    #[test]
    #[should_panic(expected = "X has no Supervisor")]
    fn supervisor_without_injection_fails_loudly() {
        let _ = Injected::default().supervisor("X");
    }

    /// `from_root` takes exactly the handed-over state (the same `Rc`) and the same
    /// Supervisor the state carries (the same `Arc`).
    #[test]
    fn from_root_shares_the_handed_over_state() {
        let handed = hand_over(state());
        let injected = Injected::from_root();
        assert!(Rc::ptr_eq(injected.handle("test"), &handed));
        assert!(Arc::ptr_eq(
            injected.supervisor("test"),
            &handed.borrow().supervisor
        ));
    }
}
