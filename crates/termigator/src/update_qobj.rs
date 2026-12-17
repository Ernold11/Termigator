//! The update dialog's side (`Termigator.UpdateController`, qml/shell/UpdateDialog.qml): what the
//! latest release offers, the download folder, the signature check off the GUI thread, and handing
//! over to the installer when the app quits. The decisions are in termigator-core
//! `update_check` / `update_install`; downloads are `UpdateDownload` (update_native.cpp).
//!
//! Installing works only for an installation made by the Windows installer
//! ([`update_install::installation`]); elsewhere the dialog offers the release page.
//! The shared state reaches the controller through the [`AppStateHandle`] injected in `initialize`
//! (borrowed only for one call).

use std::path::{Path, PathBuf};
use std::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use termigator_core::update_check;
use termigator_core::update_install::{self, Installation, Pending};

use crate::inject::Injected;
use crate::shell_qobj::{AppState, SMOKE_TEST_ENV, UPDATE_URL_ENV};

/// Tests only (with [`UPDATE_URL_ENV`]): treat this folder as the installation to update.
pub const UPDATE_ROOT_ENV: &str = "TERMIGATOR_UPDATE_ROOT";
/// Tests only (debug builds, with [`UPDATE_URL_ENV`]): a public key file accepted besides the
/// release key.
pub const UPDATE_TEST_KEY_ENV: &str = "TERMIGATOR_UPDATE_TEST_KEY";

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
        #[qproperty(bool, can_install, READ, CONSTANT)]
        type UpdateController = super::UpdateControllerRust;

        /// `start_verify` finished: `""` when the installer is genuine, else why not.
        #[qsignal]
        fn verified(self: Pin<&mut UpdateController>, error: QString);

        /// The URL of "Help → Check for Updates": asked now, whatever the schedule,
        /// `window.check_updates` or a skipped version; `""` in smoke tests without a test URL.
        #[qinvokable]
        fn check_url(self: &UpdateController) -> QString;

        /// The latest release in a `releases/latest` answer: `{version, current, url, notes,
        /// newer, skipped, installable, installer: {name, url, size}, signature: {name, url}}`
        /// as a `QVariant`; nothing when the answer holds no release (an error page).
        #[qinvokable]
        fn offer(self: &UpdateController, body: &QString) -> QVariant;

        /// Where to download `name` (the update folder in the temporary directory, created).
        #[qinvokable]
        fn download_path(self: &UpdateController, name: &QString) -> QString;

        /// Checks the downloaded installer against its downloaded signature off the GUI thread;
        /// answers with `verified`. `size` is the release's (0 = unknown).
        #[qinvokable]
        fn start_verify(
            self: &UpdateController,
            installer: &QString,
            signature: &QString,
            name: &QString,
            size: f64,
        );

        /// Arms the installer (the last one `verified` passed) for when the app quits: the
        /// caller then quits like a restart, with the tabs kept. `""` when armed, else why not.
        #[qinvokable]
        fn prepare_install(
            self: &UpdateController,
            installer: &QString,
            version: &QString,
        ) -> QString;

        /// The quit was called off (a question answered No): no installer runs.
        #[qinvokable]
        fn cancel_install(self: &UpdateController);

        /// Once per start: how an update started by the previous run ended, `{result: "updated" |
        /// "failed", to, log}` as a `QVariant`, or nothing.
        #[qinvokable]
        fn take_outcome(self: &UpdateController) -> QVariant;
    }

    impl cxx_qt::Threading for UpdateController {}
    impl cxx_qt::Initialize for UpdateController {}
}

pub struct UpdateControllerRust {
    can_install: bool,
    /// The handed-over application state (injected in `initialize`): the shared config and
    /// paths the shell owns.
    deps: Injected,
}

impl Default for UpdateControllerRust {
    fn default() -> Self {
        Self {
            can_install: this_installation().is_some(),
            deps: Injected::default(),
        }
    }
}

impl cxx_qt::Initialize for qobject::UpdateController {
    fn initialize(mut self: Pin<&mut Self>) {
        // Injected once, when QML constructs the controller: the shared state the shell
        // owns. There is no fallback — a missing hand_over fails here, loudly.
        self.as_mut().rust_mut().deps = Injected::from_root();
    }
}

impl UpdateControllerRust {
    /// Runs `f` with the injected shared state. The borrow is held only inside `f` — no Qt call,
    /// signal emission or reentrant invokable happens while it is held (a violation panics on
    /// the `try_borrow_mut` guard).
    fn with_state<R>(&self, f: impl FnOnce(&mut AppState) -> R) -> R {
        let mut app = self.deps.state("UpdateController");
        f(&mut app)
    }
}

/// The installer to start once the app has quit, armed by `prepare_install`.
pub(crate) struct Armed {
    installer: PathBuf,
    installation: Installation,
    pending: Pending,
    config_dir: PathBuf,
}

/// The update run's state, kept in [`AppState`] (GUI thread only): the installer armed for the
/// quit and the one the last signature check passed. `Default` is a run that has neither.
#[derive(Default)]
pub(crate) struct UpdateRun {
    armed: Option<Armed>,
    verified: Option<PathBuf>,
}

impl UpdateRun {
    /// The armed installer, taken once after the event loop ([`run_armed_installer`]).
    pub(crate) fn take_armed(&mut self) -> Option<Armed> {
        self.armed.take()
    }
}

fn test_mode() -> bool {
    std::env::var_os(UPDATE_URL_ENV).is_some_and(|u| !u.is_empty())
}

/// The installation this binary belongs to; in tests [`UPDATE_ROOT_ENV`].
fn this_installation() -> Option<Installation> {
    if test_mode()
        && let Some(root) = std::env::var_os(UPDATE_ROOT_ENV).filter(|r| !r.is_empty())
    {
        return Some(Installation {
            root: PathBuf::from(root),
            per_user: true,
        });
    }
    if !cfg!(windows) {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    update_install::installation(&exe, local.as_deref())
}

fn test_keys() -> Vec<String> {
    if !cfg!(debug_assertions) || !test_mode() {
        return Vec::new();
    }
    std::env::var_os(UPDATE_TEST_KEY_ENV)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .into_iter()
        .collect()
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn save_state(dir: &Path, state: &update_check::State) {
    if let Err(e) = state.save(dir) {
        eprintln!(
            "termigator: update check: cannot save {}: {e}",
            update_check::STATE_FILE
        );
    }
}

impl qobject::UpdateController {
    fn check_url(&self) -> QString {
        let forced = std::env::var(UPDATE_URL_ENV).ok().filter(|u| !u.is_empty());
        if forced.is_none() && std::env::var_os(SMOKE_TEST_ENV).is_some() {
            return QString::default();
        }
        // The automatic check need not ask again for an interval.
        self.with_state(|app| {
            let dir = &app.paths.config_dir;
            let mut state = update_check::State::load(dir);
            state.begin(now());
            save_state(dir, &state);
        });
        QString::from(
            forced
                .or_else(update_check::latest_release_url)
                .unwrap_or_default()
                .as_str(),
        )
    }

    fn offer(&self, body: &QString) -> QVariant {
        let Some(offer) = update_check::offer(&body.to_string(), test_mode()) else {
            return crate::qml_variant::from_json(&serde_json::Value::Null);
        };
        let skipped = self.with_state(|app| {
            let dir = &app.paths.config_dir;
            let mut state = update_check::State::load(dir);
            state.latest = Some(offer.release.clone());
            save_state(dir, &state);
            state.skipped
        });
        let current = env!("CARGO_PKG_VERSION");
        crate::qml_variant::from_json(&update_check::offer_view(
            &offer,
            current,
            &skipped,
            self.can_install,
        ))
    }

    fn download_path(&self, name: &QString) -> QString {
        let dir = update_install::download_dir();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            eprintln!("termigator: update: cannot create {}: {e}", dir.display());
        }
        // A bare file name from the release; never a path out of the folder.
        let name = update_install::download_file_name(&name.to_string());
        QString::from(dir.join(name).to_string_lossy().as_ref())
    }

    fn start_verify(&self, installer: &QString, signature: &QString, name: &QString, size: f64) {
        let installer = PathBuf::from(installer.to_string());
        let signature = PathBuf::from(signature.to_string());
        let name = name.to_string();
        let size = update_install::size_from_qml(size);
        let keys = test_keys();
        self.with_state(|app| app.update.verified = None);
        let thread = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("termigator-update-verify".into())
            .spawn(move || {
                let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
                let result =
                    update_install::verify_download(&installer, &signature, &name, size, &keys);
                let verified = result.is_ok().then(|| installer.clone());
                if result.is_err() {
                    // Never left where it could be started by mistake.
                    let _ = std::fs::remove_file(&installer);
                }
                let error = result.err().unwrap_or_default();
                let _ = thread.queue(move |mut m| {
                    // The state lives on the GUI thread: the result lands here, not in the worker.
                    if let Some(path) = verified {
                        m.as_mut()
                            .rust_mut()
                            .with_state(|app| app.update.verified = Some(path));
                    }
                    m.verified(QString::from(error.as_str()));
                });
            });
        if let Err(e) = spawned {
            eprintln!("termigator: update: cannot start the signature check: {e}");
        }
    }

    fn prepare_install(&self, installer: &QString, version: &QString) -> QString {
        let installer = PathBuf::from(installer.to_string());
        let verified = self.with_state(|app| app.update.verified.clone());
        let installation = match update_install::install_precheck(
            verified.as_deref(),
            &installer,
            this_installation(),
        ) {
            Ok(installation) => installation,
            Err(why) => return QString::from(why),
        };
        let version = version.to_string();
        let log = update_install::download_dir().join(format!("install-{version}.log"));
        let config_dir = self.with_state(|app| app.paths.config_dir.clone());
        let armed = Armed {
            installer,
            installation,
            pending: Pending {
                from: env!("CARGO_PKG_VERSION").to_owned(),
                to: version,
                log,
            },
            config_dir,
        };
        self.with_state(|app| app.update.armed = Some(armed));
        QString::default()
    }

    fn cancel_install(&self) {
        self.with_state(|app| app.update.armed = None);
    }

    fn take_outcome(&self) -> QVariant {
        let dir = self.with_state(|app| app.paths.config_dir.clone());
        let outcome = Pending::take(&dir).map(|p| p.outcome(env!("CARGO_PKG_VERSION")));
        let Some((out, remove_dir)) = update_install::outcome_view(outcome) else {
            return crate::qml_variant::from_json(&serde_json::Value::Null);
        };
        if remove_dir {
            let _ = std::fs::remove_dir_all(update_install::download_dir());
        }
        crate::qml_variant::from_json(&out)
    }
}

/// After the event loop: starts the armed installer, which waits for this process to end, installs
/// and starts Termigator again. False when nothing was armed or it could not start (the caller then
/// restarts the old version as asked).
pub fn run_armed_installer(armed: Option<Armed>) -> bool {
    let Some(armed) = armed else {
        return false;
    };
    // Tests: the stand-in installer is a script.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&armed.installer, std::fs::Permissions::from_mode(0o700));
    }
    let args =
        update_install::installer_args(&armed.installation, std::process::id(), &armed.pending.log);
    if let Err(e) = armed.pending.save(&armed.config_dir) {
        eprintln!(
            "termigator: update: cannot save {}: {e}",
            update_install::PENDING_FILE
        );
    }
    // Not from inside the folder the installer replaces.
    let cwd = armed
        .installer
        .parent()
        .map_or_else(std::env::temp_dir, Path::to_path_buf);
    match std::process::Command::new(&armed.installer)
        .args(args)
        .current_dir(cwd)
        .spawn()
    {
        Ok(_) => true,
        Err(e) => {
            eprintln!(
                "termigator: update: cannot start {}: {e}",
                armed.installer.display()
            );
            false
        }
    }
}
