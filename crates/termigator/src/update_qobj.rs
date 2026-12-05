//! The update dialog's side (`Termigator.UpdateController`, qml/shell/UpdateDialog.qml): what the
//! latest release offers, the download folder, the signature check off the GUI thread, and handing
//! over to the installer when the app quits. The decisions are in termigator-core
//! `update_check` / `update_install`; downloads are `UpdateDownload` (update_native.cpp).
//!
//! Installing works only for an installation made by the Windows installer
//! ([`update_install::installation`]); elsewhere the dialog offers the release page.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use cxx_qt::Threading;
use cxx_qt_lib::QString;
use serde_json::json;
use termigator_core::update_check;
use termigator_core::update_install::{self, Installation, Outcome, Pending};

use crate::shell_qobj::{SMOKE_TEST_ENV, UPDATE_URL_ENV, with_app};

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
        /// newer, skipped, installable, installer: {name, url, size}, signature: {name, url}}`;
        /// `""` when the answer holds no release (an error page).
        #[qinvokable]
        fn offer_json(self: &UpdateController, body: &QString) -> QString;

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
        /// "failed", to, log}`, or `""`.
        #[qinvokable]
        fn take_outcome(self: &UpdateController) -> QString;
    }

    impl cxx_qt::Threading for UpdateController {}
}

pub struct UpdateControllerRust {
    can_install: bool,
}

impl Default for UpdateControllerRust {
    fn default() -> Self {
        Self {
            can_install: this_installation().is_some(),
        }
    }
}

/// The installer to start once the app has quit, armed by `prepare_install`.
struct Armed {
    installer: PathBuf,
    installation: Installation,
    pending: Pending,
    config_dir: PathBuf,
}

static ARMED: Mutex<Option<Armed>> = Mutex::new(None);
/// The installer the last signature check passed.
static VERIFIED: Mutex<Option<PathBuf>> = Mutex::new(None);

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
        with_app(|app| {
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

    fn offer_json(&self, body: &QString) -> QString {
        let Some(offer) = update_check::offer(&body.to_string(), test_mode()) else {
            return QString::default();
        };
        let skipped = with_app(|app| {
            let dir = &app.paths.config_dir;
            let mut state = update_check::State::load(dir);
            state.latest = Some(offer.release.clone());
            save_state(dir, &state);
            state.skipped
        });
        let current = env!("CARGO_PKG_VERSION");
        let version = &offer.release.version;
        let (installer, signature) =
            offer
                .installer
                .as_ref()
                .map_or((json!(null), json!(null)), |(exe, sig)| {
                    (
                        json!({"name": exe.name, "url": exe.url, "size": exe.size}),
                        json!({"name": sig.name, "url": sig.url}),
                    )
                });
        let out = json!({
            "version": version,
            "current": current,
            "url": offer.release.url,
            "notes": offer.notes,
            "newer": update_check::is_newer(version, current),
            "skipped": *version == skipped.trim_start_matches(['v', 'V']),
            "installable": self.can_install && offer.installer.is_some(),
            "installer": installer,
            "signature": signature,
        });
        QString::from(out.to_string().as_str())
    }

    fn download_path(&self, name: &QString) -> QString {
        let dir = update_install::download_dir();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            eprintln!("termigator: update: cannot create {}: {e}", dir.display());
        }
        // A bare file name from the release; never a path out of the folder.
        let name = name.to_string();
        let name = Path::new(&name)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        QString::from(dir.join(name).to_string_lossy().as_ref())
    }

    fn start_verify(&self, installer: &QString, signature: &QString, name: &QString, size: f64) {
        let installer = PathBuf::from(installer.to_string());
        let signature = PathBuf::from(signature.to_string());
        let name = name.to_string();
        let size = if size.is_finite() && size > 0.0 {
            size as u64
        } else {
            0
        };
        let keys = test_keys();
        if let Ok(mut v) = VERIFIED.lock() {
            *v = None;
        }
        let thread = self.qt_thread();
        let spawned = std::thread::Builder::new()
            .name("termigator-update-verify".into())
            .spawn(move || {
                let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
                let result = std::fs::read_to_string(&signature)
                    .map_err(|e| format!("cannot read the signature: {e}"))
                    .and_then(|sig| {
                        update_install::verify(&installer, &sig, &name, size, &keys)
                            .map_err(|e| e.to_string())
                    });
                if result.is_ok()
                    && let Ok(mut v) = VERIFIED.lock()
                {
                    *v = Some(installer.clone());
                }
                if result.is_err() {
                    // Never left where it could be started by mistake.
                    let _ = std::fs::remove_file(&installer);
                }
                let error = result.err().unwrap_or_default();
                let _ = thread.queue(move |m| m.verified(QString::from(error.as_str())));
            });
        if let Err(e) = spawned {
            eprintln!("termigator: update: cannot start the signature check: {e}");
        }
    }

    fn prepare_install(&self, installer: &QString, version: &QString) -> QString {
        let installer = PathBuf::from(installer.to_string());
        let verified = VERIFIED.lock().ok().and_then(|v| v.clone());
        if verified.as_deref() != Some(installer.as_path()) {
            return QString::from("The installer has not been verified.");
        }
        let Some(installation) = this_installation() else {
            return QString::from(
                "This copy of Termigator was not installed by the installer: download the new version from the release page.",
            );
        };
        let version = version.to_string();
        let log = update_install::download_dir().join(format!("install-{version}.log"));
        let config_dir = with_app(|app| app.paths.config_dir.clone());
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
        match ARMED.lock() {
            Ok(mut a) => {
                *a = Some(armed);
                QString::default()
            }
            Err(_) => QString::from("internal error"),
        }
    }

    fn cancel_install(&self) {
        if let Ok(mut a) = ARMED.lock() {
            *a = None;
        }
    }

    fn take_outcome(&self) -> QString {
        let dir = with_app(|app| app.paths.config_dir.clone());
        let out = match Pending::take(&dir).map(|p| p.outcome(env!("CARGO_PKG_VERSION"))) {
            Some(Outcome::Updated { to }) => {
                let _ = std::fs::remove_dir_all(update_install::download_dir());
                json!({"result": "updated", "to": to, "log": ""})
            }
            // The download folder stays: the installer's log is there.
            Some(Outcome::Failed { to, log }) => {
                json!({"result": "failed", "to": to, "log": log.to_string_lossy()})
            }
            None => return QString::default(),
        };
        QString::from(out.to_string().as_str())
    }
}

/// After the event loop: starts the armed installer, which waits for this process to end, installs
/// and starts Termigator again. False when nothing was armed or it could not start (the caller then
/// restarts the old version as asked).
pub fn run_armed_installer() -> bool {
    let Some(armed) = ARMED.lock().ok().and_then(|mut a| a.take()) else {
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
