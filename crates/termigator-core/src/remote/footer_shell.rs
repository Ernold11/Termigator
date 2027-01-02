//! The resource footer's own connection to a host, for clients without a shared one (Windows'
//! OpenSSH has no ControlMaster): one [`Shell`] on a plain `sh` per machine, apart from the
//! as-user shell of Files, since each read sleeps a second and must not hold up listings.
//!
//! It never logs in on its own account. Whoever is already logged in (a terminal session, a Files
//! panel that has listed a folder) takes a [`hold`]; without one nothing starts. Each new hold is
//! worth one attempt: after a drop the machine stays silent until the next hold, that is until a
//! session logs in again. A refused login (or a password question) is not tried again while any
//! hold lasts: it would be refused for every tab. The last hold ends the connection.

use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

use super::as_user::{Shell, Step, stop_in_background};

enum State {
    /// Not tried yet, failed, or dropped.
    Idle,
    Connecting(Arc<Shell>),
    Ready(Arc<Shell>),
}

struct Machine {
    key: String,
    holds: usize,
    /// A hold came since the last attempt: a login may be tried. Apart from `state`, as a session
    /// may log in again before the connection that broke with the old one is seen to be dead.
    fresh: bool,
    /// The last attempt did not get in; further holds bring no new one.
    refused: bool,
    state: State,
}

static MACHINES: Mutex<Vec<Machine>> = Mutex::new(Vec::new());
static SHELL_CHANGED: Condvar = Condvar::new();

fn machines() -> MutexGuard<'static, Vec<Machine>> {
    MACHINES.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Machine {
    /// Moves to `state`; a shell left behind ends in the background.
    fn set(&mut self, state: State) {
        if let State::Connecting(shell) | State::Ready(shell) =
            std::mem::replace(&mut self.state, state)
        {
            stop_in_background(shell);
        }
    }

    fn dropped(&self) -> bool {
        matches!(&self.state, State::Ready(shell) if shell.is_dead())
    }
}

/// Proof that someone is logged in to a machine; see the module doc.
#[derive(Debug)]
pub struct Hold(String);

/// Takes a hold on the machine `key` ([`super::listing::machine_key`]).
pub fn hold(key: String) -> Hold {
    let mut all = machines();
    match all.iter_mut().find(|m| m.key == key) {
        Some(m) => {
            m.holds += 1;
            m.fresh = !m.refused;
        }
        None => all.push(Machine {
            key: key.clone(),
            holds: 1,
            fresh: true,
            refused: false,
            state: State::Idle,
        }),
    }
    Hold(key)
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut all = machines();
        // Not there after `stop_all`.
        let Some(i) = all.iter().position(|m| m.key == self.0) else {
            return;
        };
        all[i].holds -= 1;
        if all[i].holds == 0 {
            all.remove(i).set(State::Idle);
            SHELL_CHANGED.notify_all();
        }
    }
}

/// The shell to read `key`'s resources through, `None` while there is none. When a login may be
/// tried, `spawn` starts it (it settles on a thread of its own); `spawn` answers `None` for "not
/// now" (a locked vault), which costs no attempt.
pub fn shell(
    key: &str,
    spawn: impl FnOnce() -> Option<Result<Shell, String>>,
) -> Option<Arc<Shell>> {
    let mut all = machines();
    let m = all.iter_mut().find(|m| m.key == key)?;
    if m.dropped() {
        m.set(State::Idle);
    }
    match &m.state {
        State::Ready(shell) => return Some(Arc::clone(shell)),
        State::Connecting(_) => return None,
        State::Idle if !m.fresh => return None,
        State::Idle => {}
    }
    // Spawned and stored under the lock: `stop_all` finds every process there is.
    let spawned = spawn()?;
    m.fresh = false;
    m.state = match spawned {
        Ok(shell) => {
            let shell = Arc::new(shell);
            let settling = Arc::clone(&shell);
            let started = thread::Builder::new()
                .name("termigator-footer-settle".to_owned())
                .spawn(move || settle(&settling));
            if started.is_ok() {
                State::Connecting(shell)
            } else {
                stop_in_background(shell);
                State::Idle
            }
        }
        Err(_) => State::Idle,
    };
    None
}

/// Waits for `shell` to answer. A question ends it: nobody is there to answer.
fn settle(shell: &Arc<Shell>) {
    let ready = matches!(shell.settle(), Step::Ready(_));
    // Gone from the list meanwhile (the last hold went, or the app quits): already being ended.
    if let Some(m) = machines()
        .iter_mut()
        .find(|m| matches!(&m.state, State::Connecting(s) if Arc::ptr_eq(s, shell)))
    {
        m.refused = !ready;
        if ready {
            m.state = State::Ready(Arc::clone(shell));
        } else {
            m.set(State::Idle);
        }
        SHELL_CHANGED.notify_all();
    }
}

/// Waits for the shell the footer starts (or is about to) to become ready, without starting or
/// retrying a login: a session's first request comes before the footer's own first read.
/// The caller must be on a worker thread.
pub fn wait_for_shell(key: &str, timeout: Duration) -> Option<Arc<Shell>> {
    let (all, _) = SHELL_CHANGED
        .wait_timeout_while(machines(), timeout, |all| {
            all.iter().any(|m| {
                m.key == key
                    && match m.state {
                        State::Connecting(_) => true,
                        State::Idle => m.fresh,
                        State::Ready(_) => false,
                    }
            })
        })
        .unwrap_or_else(PoisonError::into_inner);
    all.iter().find_map(|m| match &m.state {
        State::Ready(shell) if m.key == key => Some(Arc::clone(shell)),
        _ => None,
    })
}

/// The footer was turned off: every connection ends. The holds stay (those sessions are still
/// logged in), so turning it on again may connect without a new login.
pub fn close_all() {
    for m in machines().iter_mut() {
        m.set(State::Idle);
        m.fresh = !m.refused;
    }
    SHELL_CHANGED.notify_all();
}

/// The application is closing: every shell starts ending, [`super::as_user::stop_all`] waits.
pub(super) fn stop_all() {
    for mut m in std::mem::take(&mut *machines()) {
        m.set(State::Idle);
    }
    SHELL_CHANGED.notify_all();
}
