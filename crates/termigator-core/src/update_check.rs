//! "A newer version is out": the latest GitHub release against the running version, at most once a
//! day (`window.check_updates`). The request itself is made by the UI (Qt's network stack); this
//! module decides when to ask, reads the answer and remembers the last check and a skipped version
//! in `<config dir>/update-check.json`. What the update dialog shows and downloads from the answer
//! (release notes, the Windows installer and its signature) is [`offer`]; installing it is
//! [`crate::update_install`].

use std::path::Path;

use serde_json::{Value as J, json};

use crate::config::save::write_atomic;

/// Seconds between two checks.
pub const INTERVAL_SECS: u64 = 24 * 60 * 60;
/// The state file next to `config.yaml`.
pub const STATE_FILE: &str = "update-check.json";

/// GitHub's "latest release" API for the repository in `Cargo.toml` (drafts and pre-releases are
/// never "latest"); `None` when the repository is not on github.com.
pub fn latest_release_url() -> Option<String> {
    let repo = env!("CARGO_PKG_REPOSITORY").trim_end_matches('/');
    let path = repo.strip_prefix("https://github.com/")?;
    Some(format!(
        "https://api.github.com/repos/{path}/releases/latest"
    ))
}

/// A release newer than the running version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub url: String,
}

/// `1.2.3` from `v1.2.3` / `1.2.3`; a pre-release or build suffix (`-rc1`, `+git…`) makes the
/// version not comparable. `None` for anything else.
fn numbers(version: &str) -> Option<Vec<u64>> {
    let v = version.trim().trim_start_matches(['v', 'V']);
    if v.is_empty() {
        return None;
    }
    v.split('.').map(|p| p.parse::<u64>().ok()).collect()
}

/// True when `candidate` is a higher plain version than `current` (`0.1.10` > `0.1.9`,
/// `0.2` > `0.1.9`); false when either one is not a plain dotted number.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let current = current.split(['+', '-']).next().unwrap_or("");
    match (numbers(candidate), numbers(current)) {
        (Some(mut a), Some(mut b)) => {
            let n = a.len().max(b.len());
            a.resize(n, 0);
            b.resize(n, 0);
            a > b
        }
        _ => false,
    }
}

/// A file of a release (`assets` of the answer), downloadable from the release only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

/// The latest release as the update dialog shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub release: Release,
    /// The release notes (Markdown, the CHANGELOG section), at most [`NOTES_MAX`] bytes.
    pub notes: String,
    /// `termigator-<version>-setup.exe` and its `.minisig`, when the release has both.
    pub installer: Option<(Asset, Asset)>,
}

/// Longer release notes are cut (with a pointer to the release page in the dialog).
pub const NOTES_MAX: usize = 20_000;

/// The Windows installer's file name in a release (scripts/make-windows-installer.ps1).
pub fn installer_name(version: &str) -> String {
    format!("termigator-{version}-setup.exe")
}

/// The installer's signature next to it (scripts/sign-windows-update.sh).
pub fn signature_name(version: &str) -> String {
    format!("{}.minisig", installer_name(version))
}

/// A download link of this repository's releases (GitHub redirects it to its storage over HTTPS).
/// `allow_local` (tests only): a local copy too (`file://`, a server on `http://127.0.0.1`).
fn release_download(url: &str, allow_local: bool) -> bool {
    let repo = env!("CARGO_PKG_REPOSITORY").trim_end_matches('/');
    url.starts_with(&format!("{repo}/releases/download/"))
        || (allow_local && (url.starts_with("file://") || url.starts_with("http://127.0.0.1:")))
}

/// The release notes, installer and signature of a `releases/latest` answer ([`latest_release`]
/// decides whether there is a release at all). Files outside this repository's releases are
/// ignored; `allow_local` lets tests point them at local copies.
pub fn offer(body: &str, allow_local: bool) -> Option<Offer> {
    let release = latest_release(body)?;
    let v: J = serde_json::from_str(body).ok()?;
    let mut notes = v
        .get("body")
        .and_then(J::as_str)
        .unwrap_or("")
        .replace("\r\n", "\n");
    if notes.len() > NOTES_MAX {
        let mut cut = NOTES_MAX;
        while !notes.is_char_boundary(cut) {
            cut -= 1;
        }
        notes.truncate(cut);
        notes.push('…');
    }
    let assets: Vec<Asset> = v
        .get("assets")
        .and_then(J::as_array)
        .into_iter()
        .flatten()
        .filter_map(|a| {
            Some(Asset {
                name: a.get("name")?.as_str()?.to_owned(),
                url: a
                    .get("browser_download_url")?
                    .as_str()
                    .filter(|u| release_download(u, allow_local))?
                    .to_owned(),
                size: a.get("size").and_then(J::as_u64).unwrap_or(0),
            })
        })
        .collect();
    let find = |name: String| assets.iter().find(|a| a.name == name).cloned();
    let installer =
        find(installer_name(&release.version)).zip(find(signature_name(&release.version)));
    Some(Offer {
        release,
        notes,
        installer,
    })
}

/// The release in a `releases/latest` answer. Bad JSON, an error object (404 while the repository
/// is private), a draft, a pre-release or a page outside github.com give `None`.
pub fn latest_release(body: &str) -> Option<Release> {
    let v: J = serde_json::from_str(body).ok()?;
    if v.get("draft").and_then(J::as_bool) == Some(true)
        || v.get("prerelease").and_then(J::as_bool) == Some(true)
    {
        return None;
    }
    let tag = v.get("tag_name")?.as_str()?;
    let version = tag.trim().trim_start_matches(['v', 'V']).to_owned();
    let url = v
        .get("html_url")
        .and_then(J::as_str)
        .filter(|u| u.starts_with("https://github.com/"))?
        .to_owned();
    Some(Release { version, url })
}

/// [`latest_release`] when it is newer than `current` and not `skipped`.
pub fn newer_release(body: &str, current: &str, skipped: &str) -> Option<Release> {
    latest_release(body).filter(|r| {
        is_newer(&r.version, current) && r.version != skipped.trim_start_matches(['v', 'V'])
    })
}

/// What `update-check.json` holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    /// Unix time of the last check.
    pub checked_at: u64,
    /// A version the user dismissed: not shown again.
    pub skipped: String,
    /// The latest release the last successful check found (the status bar shows it between checks).
    pub latest: Option<Release>,
}

impl State {
    /// The state in `dir`; a missing or damaged file is the default (check now).
    pub fn load(dir: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(dir.join(STATE_FILE)) else {
            return Self::default();
        };
        let v: J = serde_json::from_str(&text).unwrap_or(J::Null);
        Self {
            checked_at: v.get("checked_at").and_then(J::as_u64).unwrap_or(0),
            skipped: v
                .get("skipped")
                .and_then(J::as_str)
                .unwrap_or("")
                .to_owned(),
            latest: v.get("latest").and_then(|l| {
                Some(Release {
                    version: l.get("version")?.as_str()?.to_owned(),
                    url: l
                        .get("url")?
                        .as_str()
                        .filter(|u| u.starts_with("https://github.com/"))?
                        .to_owned(),
                })
            }),
        }
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let latest = self
            .latest
            .as_ref()
            .map(|r| json!({"version": r.version, "url": r.url}));
        let text =
            json!({"checked_at": self.checked_at, "skipped": self.skipped, "latest": latest})
                .to_string();
        write_atomic(&dir.join(STATE_FILE), &format!("{text}\n"))
    }

    /// A day since the last check, or the clock went back.
    pub fn due(&self, now: u64) -> bool {
        now < self.checked_at || now - self.checked_at >= INTERVAL_SECS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(is_newer("0.1.4", "0.1.3"));
        assert!(is_newer("v0.1.10", "0.1.9"));
        assert!(is_newer("0.2", "0.1.9"));
        assert!(is_newer("1.0.0", "0.9.99"));
        assert!(!is_newer("0.1.3", "0.1.3"));
        assert!(!is_newer("0.1.3", "0.1.4"));
        assert!(!is_newer("0.1.3.0", "0.1.3"));
        // A build suffix on the running version does not count.
        assert!(!is_newer("0.1.3", "0.1.3+git7511464"));
        assert!(is_newer("0.1.4", "0.1.3+git7511464"));
        // Not comparable: never "newer".
        assert!(!is_newer("0.1.4-rc1", "0.1.3"));
        assert!(!is_newer("nightly", "0.1.3"));
        assert!(!is_newer("", "0.1.3"));
    }

    #[test]
    fn reads_a_latest_release() {
        let body = r#"{"tag_name": "v0.1.4", "html_url": "https://github.com/Ernold11/Termigator/releases/tag/v0.1.4", "draft": false, "prerelease": false}"#;
        assert_eq!(
            newer_release(body, "0.1.3", ""),
            Some(Release {
                version: "0.1.4".into(),
                url: "https://github.com/Ernold11/Termigator/releases/tag/v0.1.4".into()
            })
        );
        assert_eq!(newer_release(body, "0.1.4", ""), None);
        assert_eq!(newer_release(body, "0.1.3", "0.1.4"), None);
        assert_eq!(newer_release(body, "0.1.3", "v0.1.4"), None);
    }

    #[test]
    fn ignores_errors_drafts_and_foreign_links() {
        assert_eq!(
            newer_release(r#"{"message": "Not Found"}"#, "0.1.3", ""),
            None
        );
        assert_eq!(newer_release("<html>", "0.1.3", ""), None);
        assert_eq!(newer_release("", "0.1.3", ""), None);
        let draft =
            r#"{"tag_name": "v9.0.0", "html_url": "https://github.com/x/y", "draft": true}"#;
        assert_eq!(newer_release(draft, "0.1.3", ""), None);
        let foreign = r#"{"tag_name": "v9.0.0", "html_url": "https://evil.example/download"}"#;
        assert_eq!(newer_release(foreign, "0.1.3", ""), None);
    }

    const DL: &str = "https://github.com/Ernold11/Termigator/releases/download/v0.6.0";

    fn answer(assets: &str) -> String {
        format!(
            r#"{{"tag_name": "v0.6.0", "html_url": "https://github.com/Ernold11/Termigator/releases/tag/v0.6.0",
                "body": "Added:\r\n- Updates", "assets": [{assets}]}}"#
        )
    }

    #[test]
    fn offer_has_the_notes_installer_and_signature() {
        let body = answer(&format!(
            r#"{{"name": "SHA256SUMS", "browser_download_url": "{DL}/SHA256SUMS", "size": 900}},
               {{"name": "termigator-0.6.0-setup.exe", "browser_download_url": "{DL}/termigator-0.6.0-setup.exe", "size": 80000000}},
               {{"name": "termigator-0.6.0-setup.exe.minisig", "browser_download_url": "{DL}/termigator-0.6.0-setup.exe.minisig", "size": 300}}"#
        ));
        let o = offer(&body, false).expect("offer");
        assert_eq!(o.release.version, "0.6.0");
        assert_eq!(o.notes, "Added:\n- Updates");
        let (exe, sig) = o.installer.expect("installer");
        assert_eq!(exe.name, "termigator-0.6.0-setup.exe");
        assert_eq!(exe.url, format!("{DL}/termigator-0.6.0-setup.exe"));
        assert_eq!(exe.size, 80_000_000);
        assert_eq!(sig.name, "termigator-0.6.0-setup.exe.minisig");
    }

    #[test]
    fn offer_without_a_signed_installer_has_none() {
        // No signature: nothing to install (the dialog offers the release page).
        let unsigned = answer(&format!(
            r#"{{"name": "termigator-0.6.0-setup.exe", "browser_download_url": "{DL}/termigator-0.6.0-setup.exe"}}"#
        ));
        assert_eq!(offer(&unsigned, false).expect("offer").installer, None);
        // An installer of another version, or files outside this repository's releases.
        let other = answer(&format!(
            r#"{{"name": "termigator-0.5.0-setup.exe", "browser_download_url": "{DL}/termigator-0.5.0-setup.exe"}},
               {{"name": "termigator-0.5.0-setup.exe.minisig", "browser_download_url": "{DL}/termigator-0.5.0-setup.exe.minisig"}}"#
        ));
        assert_eq!(offer(&other, false).expect("offer").installer, None);
        let foreign = answer(
            r#"{"name": "termigator-0.6.0-setup.exe", "browser_download_url": "https://evil.example/termigator-0.6.0-setup.exe"},
               {"name": "termigator-0.6.0-setup.exe.minisig", "browser_download_url": "https://github.com/someone/else/releases/download/v0.6.0/termigator-0.6.0-setup.exe.minisig"}"#,
        );
        assert_eq!(offer(&foreign, false).expect("offer").installer, None);
        // Local copies only where tests allow them.
        let local = answer(
            r#"{"name": "termigator-0.6.0-setup.exe", "browser_download_url": "file:///tmp/a.exe"},
               {"name": "termigator-0.6.0-setup.exe.minisig", "browser_download_url": "file:///tmp/a.exe.minisig"}"#,
        );
        assert_eq!(offer(&local, false).expect("offer").installer, None);
        assert!(offer(&local, true).expect("offer").installer.is_some());
        let plain_http = answer(
            r#"{"name": "termigator-0.6.0-setup.exe", "browser_download_url": "http://github.com/Ernold11/Termigator/releases/download/v0.6.0/termigator-0.6.0-setup.exe"},
               {"name": "termigator-0.6.0-setup.exe.minisig", "browser_download_url": "http://127.0.0.1:8080/termigator-0.6.0-setup.exe.minisig"}"#,
        );
        assert_eq!(offer(&plain_http, false).expect("offer").installer, None);
        assert_eq!(offer(&plain_http, true).expect("offer").installer, None);
        // Not a release at all.
        assert_eq!(offer(r#"{"message": "Not Found"}"#, true), None);
    }

    #[test]
    fn long_notes_are_cut_on_a_character() {
        let long = "ż".repeat(NOTES_MAX);
        let body = format!(
            r#"{{"tag_name": "v1.0.0", "html_url": "https://github.com/x/y", "body": "{long}"}}"#
        );
        let notes = offer(&body, false).expect("offer").notes;
        assert!(notes.len() <= NOTES_MAX + '…'.len_utf8());
        assert!(notes.ends_with('…'));
    }

    #[test]
    fn url_comes_from_the_manifest() {
        assert_eq!(
            latest_release_url().as_deref(),
            Some("https://api.github.com/repos/Ernold11/Termigator/releases/latest")
        );
    }

    #[test]
    fn state_round_trip_and_due() {
        let dir = std::env::temp_dir().join(format!("tg-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        assert_eq!(State::load(&dir), State::default());
        let mut s = State {
            checked_at: 1_000_000,
            skipped: "0.1.4".into(),
            latest: None,
        };
        s.save(&dir).expect("save");
        assert_eq!(State::load(&dir), s);
        s.latest = Some(Release {
            version: "0.5.0".into(),
            url: "https://github.com/x/y/releases/tag/v0.5.0".into(),
        });
        s.save(&dir).expect("save");
        assert_eq!(State::load(&dir), s);
        // A stored page outside github.com is dropped, as in an answer.
        std::fs::write(
            dir.join(STATE_FILE),
            r#"{"checked_at": 1, "latest": {"version": "9.0", "url": "https://evil.example/x"}}"#,
        )
        .expect("write");
        assert_eq!(State::load(&dir).latest, None);
        assert!(!s.due(1_000_000 + INTERVAL_SECS - 1));
        assert!(s.due(1_000_000 + INTERVAL_SECS));
        assert!(s.due(999_999)); // clock went back
        std::fs::write(dir.join(STATE_FILE), "garbage").expect("write");
        assert_eq!(State::load(&dir), State::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
