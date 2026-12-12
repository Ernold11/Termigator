//! "A newer version is out": the latest GitHub release against the running version, every
//! [`INTERVAL_SECS`] (`window.check_updates`). The request itself is made by the UI (Qt's network
//! stack); this module decides when to ask, reads the answer and remembers the last check, the
//! backoff, the last answer with its ETag and a skipped version in `<config dir>/update-check.json`.
//!
//! The requests are unauthenticated: GitHub allows 60 an hour per IP address (shared by everything
//! behind one NAT) and counts a `304 Not Modified` too (only authorized 304s are free). The ETag
//! saves the download, not the quota, so the interval stays hours, not minutes. What the update dialog shows and downloads from the answer
//! (release notes, the Windows installer and its signature) is [`offer`]; installing it is
//! [`crate::update_install`].

use std::path::Path;

use serde_json::{Value as J, json};

use crate::config::save::write_atomic;

/// Seconds between two checks.
pub const INTERVAL_SECS: u64 = 3 * 60 * 60;
/// The first retry after a failed check; it doubles with each failure in a row, up to the interval.
pub const RETRY_SECS: u64 = 10 * 60;
/// The longest wait GitHub's rate-limit headers can ask for (a bad header or clock never stops checks).
pub const MAX_WAIT_SECS: u64 = 24 * 60 * 60;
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
/// `0.2` > `0.1.9`), or the same numbers as a pre-release `current` (`0.10.0` >
/// `0.10.0-beta.1`: a beta moves on to its final release); false when `candidate` is not
/// a plain dotted number. A build suffix (`+git…`) is not a pre-release.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let pre_release = current.split('+').next().unwrap_or("").contains('-');
    let current = current.split(['+', '-']).next().unwrap_or("");
    match (numbers(candidate), numbers(current)) {
        (Some(mut a), Some(mut b)) => {
            let n = a.len().max(b.len());
            a.resize(n, 0);
            b.resize(n, 0);
            a > b || (pre_release && a == b)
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

/// The update dialog's view of an [`Offer`] (the same JSON as before it lived here):
/// `{version, current, url, notes, newer, skipped, installable, installer: {name, url, size},
/// signature: {name, url}}`. `skipped` is the version the user dismissed (compared without the
/// `v`/`V` tag prefix); `installable` needs `can_install` (this installation is updatable) and an
/// installer in the offer.
pub fn offer_view(offer: &Offer, current: &str, skipped: &str, can_install: bool) -> J {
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
    json!({
        "version": version,
        "current": current,
        "url": offer.release.url,
        "notes": offer.notes,
        "newer": is_newer(version, current),
        "skipped": *version == skipped.trim_start_matches(['v', 'V']),
        "installable": can_install && offer.installer.is_some(),
        "installer": installer,
        "signature": signature,
    })
}

/// What `update-check.json` holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    /// Unix time of the last check.
    pub checked_at: u64,
    /// When the next automatic check may start: an interval after a check, sooner after a failure
    /// (backoff), later when GitHub's rate limit says so.
    pub next_at: u64,
    /// Failed checks in a row.
    pub failures: u32,
    /// A version the user dismissed: not shown again.
    pub skipped: String,
    /// The latest release the last successful check found (the status bar shows it between checks).
    pub latest: Option<Release>,
    /// The ETag of the last `releases/latest` answer and that answer: a 304 reuses it.
    pub etag: String,
    pub body: String,
}

impl State {
    /// The state in `dir`; a missing or damaged file is the default (check now).
    pub fn load(dir: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(dir.join(STATE_FILE)) else {
            return Self::default();
        };
        let Ok(v) = serde_json::from_str::<J>(&text) else {
            return Self::default();
        };
        let text_of = |key: &str| v.get(key).and_then(J::as_str).unwrap_or("").to_owned();
        let checked_at = v.get("checked_at").and_then(J::as_u64).unwrap_or(0);
        Self {
            checked_at,
            // Files from before the backoff: an interval after the last check.
            next_at: v
                .get("next_at")
                .and_then(J::as_u64)
                .unwrap_or(checked_at.saturating_add(INTERVAL_SECS)),
            failures: v
                .get("failures")
                .and_then(J::as_u64)
                .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX)),
            skipped: text_of("skipped"),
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
            etag: text_of("etag"),
            body: text_of("body"),
        }
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let latest = self
            .latest
            .as_ref()
            .map(|r| json!({"version": r.version, "url": r.url}));
        let text = json!({
            "checked_at": self.checked_at,
            "next_at": self.next_at,
            "failures": self.failures,
            "skipped": self.skipped,
            "latest": latest,
            "etag": self.etag,
            "body": self.body,
        })
        .to_string();
        write_atomic(&dir.join(STATE_FILE), &format!("{text}\n"))
    }

    /// Time for the next automatic check, or the clock went back.
    pub fn due(&self, now: u64) -> bool {
        now < self.checked_at || now >= self.next_at
    }

    /// A check starts now (also a manual one): the next one an interval later, unless its answer
    /// moves it. Stored before asking, so neither a second window nor a restart asks again.
    pub fn begin(&mut self, now: u64) {
        self.checked_at = now;
        self.next_at = now.saturating_add(INTERVAL_SECS);
    }

    /// The `If-None-Match` to send: only together with the answer it stands for.
    pub fn etag(&self) -> &str {
        if self.body.is_empty() { "" } else { &self.etag }
    }

    /// GitHub's answer to the check [`State::begin`] started (`status` 0 = no connection,
    /// `headers` as `XMLHttpRequest.getAllResponseHeaders()` gives them): the answer to read the
    /// release from, the stored one on a 304. `None` for no release: a 404 (none yet, or the
    /// repository is private) waits the usual interval; anything else is a failure and retries
    /// sooner, doubling, or when GitHub's rate limit says.
    pub fn answer(&mut self, now: u64, status: i32, headers: &str, body: &str) -> Option<String> {
        if status == 304 && !self.body.is_empty() {
            self.failures = 0;
            return Some(self.body.clone());
        }
        // The status is not trusted for a release (a local file answers with 0 or 200).
        if let Some(release) = latest_release(body) {
            self.failures = 0;
            self.latest = Some(release);
            self.etag = header(headers, "etag").unwrap_or("").to_owned();
            self.body = if self.etag.is_empty() {
                String::new()
            } else {
                body.to_owned()
            };
            return Some(body.to_owned());
        }
        self.etag.clear();
        self.body.clear();
        if status == 404 {
            self.failures = 0;
            return None;
        }
        self.failures = self.failures.saturating_add(1);
        let backoff = RETRY_SECS
            .saturating_mul(1 << (self.failures - 1).min(20))
            .min(INTERVAL_SECS);
        let num = |name: &str| header(headers, name).and_then(|v| v.parse::<u64>().ok());
        let told = if status == 403 || status == 429 {
            num("retry-after").or_else(|| {
                (num("x-ratelimit-remaining") == Some(0))
                    .then(|| num("x-ratelimit-reset").map(|at| at.saturating_sub(now)))
                    .flatten()
            })
        } else {
            None
        };
        self.next_at = now.saturating_add(told.unwrap_or(0).max(backoff).min(MAX_WAIT_SECS));
        None
    }
}

/// A header of `getAllResponseHeaders()` ("Name: value" lines), by name in any case.
fn header<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.lines().find_map(|line| {
        let (n, v) = line.split_once(':')?;
        n.trim().eq_ignore_ascii_case(name).then(|| v.trim())
    })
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
        // A beta moves on to its final release and later ones, never back or sideways.
        assert!(is_newer("0.10.0", "0.10.0-beta.1"));
        assert!(is_newer("v0.10.1", "0.10.0-beta.1"));
        assert!(is_newer("0.10.0", "0.10.0-beta.1+git7511464"));
        assert!(!is_newer("0.9.0", "0.10.0-beta.1"));
        assert!(!is_newer("0.10.0-beta.2", "0.10.0-beta.1"));
        // A git build of the final release is not a pre-release.
        assert!(!is_newer("0.10.0", "0.10.0+git7511464"));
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
    fn offer_view_is_the_dialogs_json() {
        let body = answer(&format!(
            r#"{{"name": "termigator-0.6.0-setup.exe", "browser_download_url": "{DL}/termigator-0.6.0-setup.exe", "size": 80000000}},
               {{"name": "termigator-0.6.0-setup.exe.minisig", "browser_download_url": "{DL}/termigator-0.6.0-setup.exe.minisig"}}"#
        ));
        let o = offer(&body, false).expect("offer");
        let v = offer_view(&o, "0.5.0", "", true);
        assert_eq!(
            v,
            json!({
                "version": "0.6.0",
                "current": "0.5.0",
                "url": "https://github.com/Ernold11/Termigator/releases/tag/v0.6.0",
                "notes": "Added:\n- Updates",
                "newer": true,
                "skipped": false,
                "installable": true,
                "installer": {
                    "name": "termigator-0.6.0-setup.exe",
                    "url": format!("{DL}/termigator-0.6.0-setup.exe"),
                    "size": 80_000_000,
                },
                "signature": {
                    "name": "termigator-0.6.0-setup.exe.minisig",
                    "url": format!("{DL}/termigator-0.6.0-setup.exe.minisig"),
                },
            })
        );
        // Skipped compares without the tag's v prefix.
        assert_eq!(
            offer_view(&o, "0.5.0", "v0.6.0", true)["skipped"],
            json!(true)
        );
        assert_eq!(
            offer_view(&o, "0.5.0", "0.6.0", true)["skipped"],
            json!(true)
        );
        // Not newer, and nothing to install without a signed installer in the offer.
        assert_eq!(offer_view(&o, "0.6.0", "", true)["newer"], json!(false));
        let unsigned = offer(
            &answer(r#"{"name": "SHA256SUMS", "browser_download_url": "https://github.com/Ernold11/Termigator/releases/download/v0.6.0/SHA256SUMS"}"#),
            false,
        )
        .expect("offer");
        assert_eq!(
            offer_view(&unsigned, "0.5.0", "", true)["installable"],
            json!(false)
        );
        // Not this installation's update: the dialog offers the release page.
        assert_eq!(
            offer_view(&o, "0.5.0", "", false)["installable"],
            json!(false)
        );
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
            next_at: 1_000_000 + INTERVAL_SECS,
            skipped: "0.1.4".into(),
            ..State::default()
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

    const NOW: u64 = 1_700_000_000;
    const BODY: &str = r#"{"tag_name": "v0.9.0", "html_url": "https://github.com/Ernold11/Termigator/releases/tag/v0.9.0"}"#;
    const HEADERS: &str =
        "Content-Type: application/json\r\nETag: W/\"abc\"\r\nX-RateLimit-Remaining: 57\r\n";

    fn started() -> State {
        let mut s = State::default();
        s.begin(NOW);
        s
    }

    #[test]
    fn begin_blocks_a_second_check_until_the_interval() {
        let mut s = State::default();
        assert!(s.due(NOW), "never checked");
        s.begin(NOW);
        // A second window, a restart or the next timer tick asks nothing until then.
        assert!(!s.due(NOW));
        assert!(!s.due(NOW + INTERVAL_SECS - 1));
        assert!(s.due(NOW + INTERVAL_SECS));
        const { assert!(INTERVAL_SECS < 24 * 60 * 60, "more often than once a day") };
    }

    #[test]
    fn a_release_stores_its_etag_and_a_304_reuses_it() {
        let mut s = started();
        assert_eq!(s.etag(), "");
        assert_eq!(s.answer(NOW, 200, HEADERS, BODY).as_deref(), Some(BODY));
        assert_eq!(s.etag(), r#"W/"abc""#);
        assert_eq!(s.latest.as_ref().map(|r| r.version.as_str()), Some("0.9.0"));
        assert_eq!(s.next_at, NOW + INTERVAL_SECS);
        // Not modified: the stored answer, not an error and not "no release".
        s.begin(NOW + INTERVAL_SECS);
        assert_eq!(
            s.answer(NOW + INTERVAL_SECS, 304, "ETag: W/\"abc\"", "")
                .as_deref(),
            Some(BODY)
        );
        assert_eq!(s.failures, 0);
        assert_eq!(s.etag(), r#"W/"abc""#);
        assert_eq!(newer_release(BODY, "0.8.0", ""), latest_release(BODY));
    }

    #[test]
    fn no_etag_keeps_no_answer_and_a_304_without_one_is_a_failure() {
        let mut s = started();
        assert!(s.answer(NOW, 200, "", BODY).is_some());
        assert_eq!((s.etag(), s.body.as_str()), ("", ""));
        assert_eq!(s.answer(NOW, 304, "", ""), None);
        assert_eq!(s.failures, 1);
    }

    #[test]
    fn a_404_or_an_error_page_drops_the_stored_answer() {
        let mut s = started();
        s.answer(NOW, 200, HEADERS, BODY);
        assert_eq!(s.answer(NOW, 404, "", r#"{"message": "Not Found"}"#), None);
        assert_eq!(
            (s.etag(), s.failures, s.next_at),
            ("", 0, NOW + INTERVAL_SECS)
        );
        // The last release found stays for the status bar.
        assert!(s.latest.is_some());
    }

    #[test]
    fn network_errors_back_off_exponentially_up_to_the_interval() {
        let mut s = started();
        let mut waits = Vec::new();
        for _ in 0..8 {
            assert_eq!(s.answer(NOW, 0, "", ""), None);
            waits.push(s.next_at - NOW);
        }
        assert_eq!(&waits[..5], &[600, 1200, 2400, 4800, 9600]);
        assert!(waits[5..].iter().all(|w| *w == INTERVAL_SECS), "{waits:?}");
        assert!(s.due(NOW + 600 * 1000) && !s.due(NOW + 599));
        // A server error is a failure too; a good answer ends the backoff.
        assert_eq!(s.answer(NOW, 502, "", "<html>"), None);
        assert_eq!(s.failures, 9);
        s.begin(NOW);
        assert!(s.answer(NOW, 200, HEADERS, BODY).is_some());
        assert_eq!((s.failures, s.next_at), (0, NOW + INTERVAL_SECS));
        assert!(s.answer(NOW, 1000, "", "").is_none());
        assert_eq!(s.next_at, NOW + RETRY_SECS);
    }

    #[test]
    fn the_rate_limit_waits_until_github_says() {
        let rate = |status, headers: &str| {
            let mut s = started();
            assert_eq!(
                s.answer(
                    NOW,
                    status,
                    headers,
                    r#"{"message": "API rate limit exceeded"}"#
                ),
                None
            );
            s.next_at - NOW
        };
        let reset = format!(
            "x-ratelimit-remaining: 0\r\nx-ratelimit-reset: {}\r\n",
            NOW + 3000
        );
        assert_eq!(rate(403, &reset), 3000);
        assert_eq!(rate(429, &reset), 3000);
        assert_eq!(
            rate(429, "Retry-After: 120\r\n"),
            RETRY_SECS,
            "never sooner than the backoff"
        );
        assert_eq!(rate(403, "retry-after: 7200"), 7200);
        // Remaining > 0: not the primary limit, the plain backoff.
        assert_eq!(rate(403, &reset.replace(": 0", ": 5")), RETRY_SECS);
        // A reset in the past, or absurdly far (bad header or clock).
        assert_eq!(
            rate(
                403,
                &format!("x-ratelimit-remaining: 0\nx-ratelimit-reset: {}", NOW - 5)
            ),
            RETRY_SECS
        );
        assert_eq!(rate(403, "retry-after: 99999999"), MAX_WAIT_SECS);
        assert_eq!(rate(403, "retry-after: soon"), RETRY_SECS);
    }

    #[test]
    fn a_restart_reads_the_schedule_backoff_and_answer() {
        let dir = std::env::temp_dir().join(format!("tg-update-restart-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let mut s = started();
        s.answer(NOW, 200, HEADERS, BODY);
        s.begin(NOW + 10);
        s.answer(NOW + 10, 0, "", "");
        // A failure drops the stored answer: store one again to see it survive the restart.
        s.etag = "\"e1\"".into();
        s.body = BODY.into();
        s.save(&dir).expect("save");
        let back = State::load(&dir);
        assert_eq!(back, s);
        assert_eq!(
            (back.failures, back.next_at, back.etag()),
            (1, NOW + 10 + RETRY_SECS, "\"e1\"")
        );
        assert!(!back.due(NOW + 11), "a quick restart does not ask again");
        // A file from before the backoff: an interval after its last check.
        std::fs::write(
            dir.join(STATE_FILE),
            format!(r#"{{"checked_at": {NOW}, "skipped": ""}}"#),
        )
        .expect("write");
        let old = State::load(&dir);
        assert_eq!(
            (old.next_at, old.failures, old.etag()),
            (NOW + INTERVAL_SECS, 0, "")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
