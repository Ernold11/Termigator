//! Files as another user (experimental, [`termigator_core::remote::as_user`]): starting the
//! shell, the password question, and the panel's commands going through it.

use std::sync::Arc;

use termigator_core::remote::as_user::{self, Shell, Step};

use super::*;

impl qobject::FilesCore {
    /// `asUser` for the panel's connection: "" without a switch command (or on Windows), else
    /// `{"state", "command", …}` with `state` off / starting / password / ready / failed.
    pub(super) fn as_user_show(mut self: Pin<&mut Self>, state: &str, extra: J) {
        let Some(conn) = self.panel.conn() else {
            self.as_mut().set_as_user(QString::default());
            return;
        };
        let Some(command) = as_user::switch_command(conn).filter(|_| !self.panel.is_windows())
        else {
            self.as_mut().set_as_user(QString::default());
            return;
        };
        let mut j = json!({"state": state, "command": command});
        if let (Some(m), J::Object(e)) = (j.as_object_mut(), extra) {
            m.extend(e);
        }
        self.as_mut().set_as_user(qs(&j.to_string()));
    }

    /// After the target changed: a shell already running for this connection is used at once.
    pub(super) fn as_user_retarget(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().as_user_gen += 1;
        if let Some(s) = self.as_mut().rust_mut().as_user_pending.take() {
            std::thread::spawn(move || s.stop());
        }
        match self.panel.conn().and_then(as_user::active) {
            Some(s) => self.as_user_show("ready", json!({"user": s.user()})),
            None => self.as_user_show("off", json!({})),
        }
    }

    /// The shell the panel's commands go through, when it is on. A shell that died turns the
    /// mode off (the frame says so) and the command runs as the login user.
    pub(super) fn as_user_shell(self: Pin<&mut Self>) -> Option<Arc<Shell>> {
        let ready = self.as_user.to_string().contains("\"state\":\"ready\"");
        if !ready {
            return None;
        }
        let shell = self.panel.conn().and_then(as_user::active);
        if shell.is_none() {
            self.as_user_show(
                "failed",
                json!({"error": "The shell as the other user has ended."}),
            );
        }
        shell
    }

    /// Runs the remote command of `argv` (its last element) in `shell` on a worker thread and
    /// hands the result to `done` on the Qt thread.
    pub(super) fn as_user_exec(
        &self,
        shell: Arc<Shell>,
        argv: &Argv,
        done: impl FnOnce(Pin<&mut qobject::FilesCore>, i32, Vec<u8>, Vec<u8>) + Send + 'static,
    ) {
        let script = argv.last().cloned().unwrap_or_default();
        let thread = self.qt_thread();
        std::thread::spawn(move || {
            let (rc, out, err) = match shell.exec(&script, None, &|| false, &mut |_| {}) {
                Ok(r) => (r.rc, r.stdout, r.stderr),
                Err(e) => (1, Vec::new(), e.into_bytes()),
            };
            let _ = thread.queue(move |c: Pin<&mut qobject::FilesCore>| done(c, rc, out, err));
        });
    }

    pub(super) fn start_as_user(mut self: Pin<&mut Self>) {
        let Some(conn) = self.panel.conn().cloned() else {
            return;
        };
        let Some(command) = as_user::switch_command(&conn) else {
            return;
        };
        if let Some(s) = as_user::active(&conn) {
            self.as_mut()
                .as_user_show("ready", json!({"user": s.user()}));
            self.navigate_bytes(Vec::new());
            return;
        }
        let round = self.as_user_gen + 1;
        self.as_mut().rust_mut().as_user_gen = round;
        self.as_mut().as_user_show("starting", json!({}));
        let started = command_env(&conn, &self.host_label()).and_then(|env| {
            let argv = build(&conn, |o| o.as_user_argv(command.as_bytes()))?;
            let argv: Vec<_> = argv
                .into_iter()
                .map(termigator_core::platform::os_string_from_vec)
                .collect();
            Shell::spawn(&argv, env)
        });
        let shell = match started {
            Ok(s) => Arc::new(s),
            Err(e) => {
                self.as_user_show("failed", json!({"error": e}));
                return;
            }
        };
        let thread = self.qt_thread();
        std::thread::spawn(move || {
            let step = shell.settle();
            let _ = thread.queue(move |c: Pin<&mut qobject::FilesCore>| {
                c.as_user_step(round, shell, step);
            });
        });
    }

    pub(super) fn answer_as_user(mut self: Pin<&mut Self>, password: &QString) {
        let Some(shell) = self.as_user_pending.clone() else {
            return;
        };
        let round = self.as_user_gen;
        let mut typed = password.to_string();
        let secret = termigator_core::vault::Secret::new(std::mem::take(&mut typed).into_bytes());
        self.as_mut().as_user_show("starting", json!({}));
        let thread = self.qt_thread();
        std::thread::spawn(move || {
            let step = shell.answer(&secret);
            drop(secret);
            let _ = thread.queue(move |c: Pin<&mut qobject::FilesCore>| {
                c.as_user_step(round, shell, step);
            });
        });
    }

    fn as_user_step(mut self: Pin<&mut Self>, round: u64, shell: Arc<Shell>, step: Step) {
        if round != self.as_user_gen {
            std::thread::spawn(move || shell.stop()); // cancelled, or another tab by now
            return;
        }
        match step {
            Step::Password(prompt) => {
                self.as_mut().rust_mut().as_user_pending = Some(shell);
                self.as_user_show("password", json!({"prompt": prompt}));
            }
            Step::Ready(user) => {
                self.as_mut().rust_mut().as_user_pending = None;
                if let Some(conn) = self.panel.conn() {
                    as_user::register(conn, shell);
                }
                self.as_mut().as_user_show("ready", json!({"user": user}));
                self.navigate_bytes(Vec::new()); // the new user's home
            }
            Step::Failed(error) => {
                self.as_mut().rust_mut().as_user_pending = None;
                std::thread::spawn(move || shell.stop());
                self.as_user_show("failed", json!({"error": error}));
            }
        }
    }

    /// Cancels a start or ends the shell; Files goes back to the login user's home.
    pub(super) fn stop_as_user(mut self: Pin<&mut Self>) {
        let was_ready = self.as_user.to_string().contains("\"state\":\"ready\"");
        self.as_mut().rust_mut().as_user_gen += 1;
        if let Some(s) = self.as_mut().rust_mut().as_user_pending.take() {
            std::thread::spawn(move || s.stop());
        }
        if let Some(conn) = self.panel.conn().cloned() {
            as_user::stop(&conn);
        }
        self.as_mut().as_user_show("off", json!({}));
        if was_ready {
            self.navigate_bytes(Vec::new());
        }
    }
}
