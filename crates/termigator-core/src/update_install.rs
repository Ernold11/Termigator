//! Windows self-update: the installer of a newer release (an [`Offer`](crate::update_check::Offer))
//! replaces this installation in place.
//!
//! The UI downloads `termigator-<version>-setup.exe` and its minisign signature from the GitHub
//! release (Qt's network stack, HTTPS), [`verify`] checks the signature against the public key built
//! into the app (`packaging/windows/update-signing.pub`) and the file name it vouches for, and the app
//! then quits and starts the installer with [`installer_args`]: Inno Setup without its wizard pages,
//! into the same folder and the same install mode (this user / all users), after this process is
//! gone, and Termigator again afterwards with its tabs (`packaging/windows/termigator.iss`). The
//! installer keeps the old app until the new one is in place and puts it back when it fails. The
//! user's settings (`%APPDATA%\termigator`) are never touched.
//!
//! A [`Pending`] note in the config folder tells the next start whether the update arrived.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Value as J, json};

use crate::config::save::write_atomic;
use crate::update_check::is_newer;

/// Public keys whose signatures an update may carry (minisign). More than one while a new key
/// takes over from an old one.
const KEYS: &[&str] = &[include_str!(
    "../../../packaging/windows/update-signing.pub"
)];

/// The note of an update in progress, next to `config.yaml`.
pub const PENDING_FILE: &str = "update-pending.json";

/// Where updates are downloaded: a folder of their own in the temporary directory.
pub fn download_dir() -> PathBuf {
    std::env::temp_dir().join("termigator-update")
}

#[derive(Debug, thiserror::Error)]
pub enum VerifyError {
    #[error("cannot read the download: {0}")]
    Io(#[from] std::io::Error),
    #[error("the download has {found} bytes instead of {expected}")]
    WrongSize { expected: u64, found: u64 },
    #[error("the signature file is damaged")]
    BadSignatureFile,
    #[error("the signature is for {found:?}, not for {expected}")]
    WrongFile { expected: String, found: String },
    #[error("the signature was not made with Termigator's release key")]
    UnknownKey,
    #[error("the download does not match its signature")]
    Mismatch,
}

/// Checks `file` against its minisign `signature`: made by one of the release keys (plus
/// `extra_keys`, which only tests pass), over this very file, and naming `expected_name` in its
/// signed comment, so a correctly signed older or other file cannot pass as this release's
/// installer. `expected_size` (from the release, 0 = unknown) is compared first.
pub fn verify(
    file: &Path,
    signature: &str,
    expected_name: &str,
    expected_size: u64,
    extra_keys: &[&str],
) -> Result<(), VerifyError> {
    let found = std::fs::metadata(file)?.len();
    if expected_size != 0 && found != expected_size {
        return Err(VerifyError::WrongSize {
            expected: expected_size,
            found,
        });
    }
    let sig =
        minisign_verify::Signature::decode(signature).map_err(|_| VerifyError::BadSignatureFile)?;
    let comment = sig.trusted_comment();
    let comment = comment.strip_prefix("trusted comment: ").unwrap_or(comment);
    let wanted = format!("file:{expected_name}");
    if !comment.split_whitespace().any(|t| t == wanted) {
        return Err(VerifyError::WrongFile {
            expected: expected_name.to_owned(),
            found: comment.to_owned(),
        });
    }
    let keys = KEYS
        .iter()
        .chain(extra_keys)
        .filter_map(|k| minisign_verify::PublicKey::decode(k).ok());
    for key in keys {
        // Another key's id: try the next one.
        let Ok(mut stream) = key.verify_stream(&sig) else {
            continue;
        };
        let mut f = std::fs::File::open(file)?;
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            stream.update(&buf[..n]);
        }
        return stream.finalize().map_err(|_| VerifyError::Mismatch);
    }
    Err(VerifyError::UnknownKey)
}

/// A bare file name from the release (`../x.exe` → `x.exe`, `` → ``): a download never leaves
/// the folder it was asked for.
pub fn download_file_name(name: &str) -> String {
    Path::new(name)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The release's download size, as the QML side reports it (`0` = unknown): not a finite,
/// positive number means unknown, so [`verify`] skips the size check.
pub fn size_from_qml(size: f64) -> u64 {
    if size.is_finite() && size > 0.0 {
        size as u64
    } else {
        0
    }
}

/// Checks the downloaded installer against the signature downloaded next to it
/// ([`verify`]): made by one of the release keys (`keys`), over this very file, naming
/// `name`. `""` never: the error text is what the dialog shows.
pub fn verify_download(
    installer: &Path,
    signature_path: &Path,
    name: &str,
    size: u64,
    keys: &[&str],
) -> Result<(), String> {
    std::fs::read_to_string(signature_path)
        .map_err(|e| format!("cannot read the signature: {e}"))
        .and_then(|sig| verify(installer, &sig, name, size, keys).map_err(|e| e.to_string()))
}

/// The installer may run only when this very one passed the signature check and this
/// installation was made by the installer. The error texts are what the dialog shows.
pub fn install_precheck(
    verified: Option<&Path>,
    installer: &Path,
    installation: Option<Installation>,
) -> Result<Installation, &'static str> {
    if verified != Some(installer) {
        return Err("The installer has not been verified.");
    }
    installation.ok_or(
        "This copy of Termigator was not installed by the installer: download the new version from the release page.",
    )
}

/// The next start's view of how an update ended (`None` when nothing was pending): the JSON
/// the dialog shows and whether the download folder may go (`true` for an update; the
/// installer's log lives there after a failed one, so the folder stays).
pub fn outcome_view(outcome: Option<Outcome>) -> Option<(J, bool)> {
    match outcome {
        Some(Outcome::Updated { to }) => {
            Some((json!({"result": "updated", "to": to, "log": ""}), true))
        }
        // The download folder stays: the installer's log is there.
        Some(Outcome::Failed { to, log }) => Some((
            json!({"result": "failed", "to": to, "log": log.to_string_lossy()}),
            false,
        )),
        None => None,
    }
}

/// An installation made by the Windows installer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installation {
    /// The folder chosen in the installer (`{app}`): `bin\termigator.exe`, `unins000.exe`.
    pub root: PathBuf,
    /// Installed for this user only (under `%LOCALAPPDATA%`): updating needs no administrator.
    pub per_user: bool,
}

/// The installation `exe` belongs to: `<root>\bin\termigator.exe` with the installer's
/// `<root>\unins000.exe`. `None` for anything else (a build tree, a copied folder): there is no
/// installer to update it with. `local_app_data` is `%LOCALAPPDATA%`.
pub fn installation(exe: &Path, local_app_data: Option<&Path>) -> Option<Installation> {
    let bin = exe.parent()?;
    if !bin
        .file_name()?
        .to_string_lossy()
        .eq_ignore_ascii_case("bin")
    {
        return None;
    }
    let root = bin.parent()?;
    if !root.join("unins000.exe").is_file() {
        return None;
    }
    // Windows paths compare without case.
    let lower = |p: &Path| p.to_string_lossy().to_lowercase().replace('/', "\\");
    let per_user = local_app_data.is_some_and(|l| {
        let l = lower(l);
        let l = l.trim_end_matches('\\');
        !l.is_empty() && lower(root).starts_with(&format!("{l}\\"))
    });
    Some(Installation {
        root: root.to_owned(),
        per_user,
    })
}

/// The installer's command line for an update of `inst` (Inno Setup, `termigator.iss`):
/// progress window only, no wizard pages; the same folder and install mode (all users asks
/// Windows for administrator rights, this user never does); waits until `pid` (this process) has
/// quit; starts Termigator again with its tabs when done (`/RELAUNCH`); logs to `log`.
pub fn installer_args(inst: &Installation, pid: u32, log: &Path) -> Vec<OsString> {
    let mut dir = OsString::from("/DIR=");
    dir.push(&inst.root);
    let mut log_arg = OsString::from("/LOG=");
    log_arg.push(log);
    vec![
        "/SILENT".into(),
        "/SP-".into(),
        "/NORESTART".into(),
        "/CLOSEAPPLICATIONS".into(),
        if inst.per_user {
            "/CURRENTUSER"
        } else {
            "/ALLUSERS"
        }
        .into(),
        dir,
        log_arg,
        format!("/WAITPID={pid}").into(),
        "/RELAUNCH=1".into(),
    ]
}

/// "Termigator `to` is being installed": written just before the app quits for the installer,
/// read (and removed) by the next start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub from: String,
    pub to: String,
    /// The installer's log.
    pub log: PathBuf,
}

/// How a [`Pending`] update ended, seen from the version that starts next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Updated {
        to: String,
    },
    /// Still the old version: the installer failed, was cancelled, or put the old app back.
    Failed {
        to: String,
        log: PathBuf,
    },
}

impl Pending {
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let text = json!({"from": self.from, "to": self.to, "log": self.log.to_string_lossy()})
            .to_string();
        write_atomic(&dir.join(PENDING_FILE), &format!("{text}\n"))
    }

    /// The note in `dir`, removed; `None` when there is none or it is damaged.
    pub fn take(dir: &Path) -> Option<Pending> {
        let path = dir.join(PENDING_FILE);
        let text = std::fs::read_to_string(&path).ok()?;
        let _ = std::fs::remove_file(&path);
        let v: J = serde_json::from_str(&text).ok()?;
        let s = |k: &str| v.get(k).and_then(J::as_str).map(str::to_owned);
        Some(Pending {
            from: s("from")?,
            to: s("to")?,
            log: PathBuf::from(s("log").unwrap_or_default()),
        })
    }

    /// The result for the version now running.
    pub fn outcome(&self, running: &str) -> Outcome {
        let running = running.split(['+', '-']).next().unwrap_or(running);
        if running == self.to || is_newer(running, &self.to) {
            Outcome::Updated {
                to: self.to.clone(),
            }
        } else {
            Outcome::Failed {
                to: self.to.clone(),
                log: self.log.clone(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/update");
    const NAME: &str = "termigator-9.9.9-setup.exe";

    fn fixture(name: &str) -> PathBuf {
        Path::new(FIXTURES).join(name)
    }

    fn test_key() -> String {
        std::fs::read_to_string(fixture("test-key.pub")).expect("key")
    }

    fn sig() -> String {
        std::fs::read_to_string(fixture(&format!("{NAME}.minisig"))).expect("sig")
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tg-update-install-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        dir.join(name)
    }

    #[test]
    fn the_release_key_is_built_in() {
        assert!(minisign_verify::PublicKey::decode(KEYS[0]).is_ok());
    }

    #[test]
    fn a_signed_installer_passes() {
        let key = test_key();
        let size = std::fs::metadata(fixture(NAME)).expect("size").len();
        verify(&fixture(NAME), &sig(), NAME, size, &[&key]).expect("valid");
        verify(&fixture(NAME), &sig(), NAME, 0, &[&key]).expect("size unknown");
    }

    #[test]
    fn only_the_release_keys_count() {
        // The test key is not a release key.
        assert!(matches!(
            verify(&fixture(NAME), &sig(), NAME, 0, &[]),
            Err(VerifyError::UnknownKey)
        ));
    }

    #[test]
    fn a_changed_file_fails() {
        let key = test_key();
        let copy = temp("changed.exe");
        let mut bytes = std::fs::read(fixture(NAME)).expect("read");
        bytes[20] ^= 1;
        std::fs::write(&copy, &bytes).expect("write");
        assert!(matches!(
            verify(&copy, &sig(), NAME, 0, &[&key]),
            Err(VerifyError::Mismatch)
        ));
        // Cut short (an interrupted download).
        std::fs::write(&copy, &bytes[..10]).expect("write");
        let size = bytes.len() as u64;
        assert!(matches!(
            verify(&copy, &sig(), NAME, size, &[&key]),
            Err(VerifyError::WrongSize { .. })
        ));
    }

    #[test]
    fn a_signature_for_another_file_fails() {
        // Correctly signed, but for termigator-9.9.8-setup.exe: an older installer offered as new.
        let key = test_key();
        let older = std::fs::read_to_string(fixture("older-name.minisig")).expect("sig");
        assert!(matches!(
            verify(&fixture(NAME), &older, NAME, 0, &[&key]),
            Err(VerifyError::WrongFile { .. })
        ));
        // A changed signed comment breaks the signature.
        let forged = older.replace("termigator-9.9.8-setup.exe", NAME);
        assert!(matches!(
            verify(&fixture(NAME), &forged, NAME, 0, &[&key]),
            Err(VerifyError::Mismatch)
        ));
    }

    #[test]
    fn a_damaged_signature_file_fails() {
        let key = test_key();
        for bad in ["", "<html>Not Found</html>", "untrusted comment: x\nAAAA\n"] {
            assert!(matches!(
                verify(&fixture(NAME), bad, NAME, 0, &[&key]),
                Err(VerifyError::BadSignatureFile)
            ));
        }
        assert!(matches!(
            verify(&temp("missing.exe"), &sig(), NAME, 0, &[&key]),
            Err(VerifyError::Io(_))
        ));
    }

    #[test]
    fn installations_are_found_by_their_uninstaller() {
        let base = temp("inst");
        let local = base.join("AppData").join("Local");
        let per_user = local.join("Programs").join("Termigator");
        let all = base.join("Program Files").join("Termigator");
        for root in [&per_user, &all] {
            std::fs::create_dir_all(root.join("bin")).expect("dir");
            std::fs::write(root.join("unins000.exe"), "").expect("uninstaller");
        }
        let found = installation(&per_user.join("bin").join("termigator.exe"), Some(&local));
        assert_eq!(
            found,
            Some(Installation {
                root: per_user.clone(),
                per_user: true
            })
        );
        let found = installation(&all.join("bin").join("termigator.exe"), Some(&local));
        assert_eq!(
            found,
            Some(Installation {
                root: all.clone(),
                per_user: false
            })
        );
        // Case and a trailing separator do not matter.
        let upper = PathBuf::from(local.to_string_lossy().to_uppercase() + "/");
        assert!(
            installation(&per_user.join("bin").join("termigator.exe"), Some(&upper))
                .expect("found")
                .per_user
        );
        // A build tree or a copied folder: no uninstaller, nothing to update.
        let build = base.join("target").join("release");
        std::fs::create_dir_all(&build).expect("dir");
        assert_eq!(
            installation(&build.join("termigator.exe"), Some(&local)),
            None
        );
        std::fs::remove_file(all.join("unins000.exe")).expect("rm");
        assert_eq!(
            installation(&all.join("bin").join("termigator.exe"), Some(&local)),
            None
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn installer_arguments_keep_the_folder_and_mode() {
        let inst = Installation {
            root: PathBuf::from(r"C:\Program Files\Termigator"),
            per_user: false,
        };
        let args = installer_args(&inst, 4242, Path::new(r"C:\Temp\update.log"));
        let args: Vec<String> = args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            [
                "/SILENT",
                "/SP-",
                "/NORESTART",
                "/CLOSEAPPLICATIONS",
                "/ALLUSERS",
                r"/DIR=C:\Program Files\Termigator",
                r"/LOG=C:\Temp\update.log",
                "/WAITPID=4242",
                "/RELAUNCH=1",
            ]
        );
        let mine = Installation {
            per_user: true,
            ..inst
        };
        let args = installer_args(&mine, 1, Path::new("x.log"));
        assert!(args.iter().any(|a| a == "/CURRENTUSER"));
        assert!(!args.iter().any(|a| a == "/ALLUSERS"));
    }

    #[test]
    fn downloads_take_a_bare_file_name_and_a_sane_size() {
        assert_eq!(download_file_name("../x.exe"), "x.exe");
        assert_eq!(download_file_name(""), "");
        assert_eq!(
            download_file_name("termigator-9.9.9-setup.exe"),
            "termigator-9.9.9-setup.exe"
        );
        assert_eq!(download_file_name("a/b/x.exe"), "x.exe");
        assert_eq!(size_from_qml(80_000_000.0), 80_000_000);
        assert_eq!(size_from_qml(0.0), 0);
        assert_eq!(size_from_qml(-1.0), 0);
        assert_eq!(size_from_qml(f64::NAN), 0);
        assert_eq!(size_from_qml(f64::INFINITY), 0);
    }

    #[test]
    fn the_signature_file_is_read_where_it_was_downloaded() {
        let key = test_key();
        assert!(matches!(
            verify_download(
                &fixture(NAME),
                Path::new("missing.minisig"),
                NAME,
                0,
                &[&key]
            ),
            Err(e) if e.starts_with("cannot read the signature: ")
        ));
        // The signature file is there, but only the release keys count: unknown key.
        assert!(matches!(
            verify_download(
                &fixture(NAME),
                fixture(&format!("{NAME}.minisig")).as_path(),
                NAME,
                0,
                &[]
            ),
            Err(e) if e == VerifyError::UnknownKey.to_string()
        ));
    }

    #[test]
    fn installing_needs_a_verified_installer_and_an_installation() {
        let inst = Installation {
            root: PathBuf::from(r"C:\Program Files\Termigator"),
            per_user: false,
        };
        let installer = Path::new(r"C:\Temp\termigator-9.9.9-setup.exe");
        // Not verified (or another file was): no.
        assert_eq!(
            install_precheck(None, installer, Some(inst.clone())),
            Err("The installer has not been verified.")
        );
        assert_eq!(
            install_precheck(
                Some(Path::new(r"C:\Temp\other.exe")),
                installer,
                Some(inst.clone())
            ),
            Err("The installer has not been verified.")
        );
        // Verified, but not an installer-made installation.
        assert_eq!(
            install_precheck(Some(installer), installer, None),
            Err(
                "This copy of Termigator was not installed by the installer: download the new version from the release page."
            )
        );
        // Both: the installation goes to the installer.
        assert_eq!(
            install_precheck(Some(installer), installer, Some(inst.clone())),
            Ok(inst)
        );
    }

    #[test]
    fn the_outcome_tells_the_dialog_what_happened() {
        let updated = outcome_view(Some(Outcome::Updated { to: "9.9.9".into() }));
        assert_eq!(
            updated,
            Some((json!({"result": "updated", "to": "9.9.9", "log": ""}), true))
        );
        let log = PathBuf::from(r"C:\Temp\install-9.9.9.log");
        let failed = outcome_view(Some(Outcome::Failed {
            to: "9.9.9".into(),
            log: log.clone(),
        }));
        assert_eq!(
            failed,
            Some((
                json!({"result": "failed", "to": "9.9.9", "log": log}),
                false
            ))
        );
        assert_eq!(outcome_view(None), None);
    }

    #[test]
    fn the_next_start_learns_the_outcome() {
        let dir = temp("pending");
        std::fs::create_dir_all(&dir).expect("dir");
        assert_eq!(Pending::take(&dir), None);
        let p = Pending {
            from: "0.5.0".into(),
            to: "0.6.0".into(),
            log: PathBuf::from("/tmp/update.log"),
        };
        p.save(&dir).expect("save");
        let back = Pending::take(&dir).expect("note");
        assert_eq!(back, p);
        // Read once.
        assert_eq!(Pending::take(&dir), None);
        assert_eq!(p.outcome("0.6.0"), Outcome::Updated { to: "0.6.0".into() });
        assert_eq!(p.outcome("0.6.1"), Outcome::Updated { to: "0.6.0".into() });
        assert_eq!(
            p.outcome("0.5.0"),
            Outcome::Failed {
                to: "0.6.0".into(),
                log: PathBuf::from("/tmp/update.log")
            }
        );
        std::fs::write(dir.join(PENDING_FILE), "garbage").expect("write");
        assert_eq!(Pending::take(&dir), None);
        assert!(!dir.join(PENDING_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
