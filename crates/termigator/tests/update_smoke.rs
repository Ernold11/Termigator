//! Update check against a local "latest release" file (`TERMIGATOR_UPDATE_URL`): banner, skip,
//! a message box's check box, and nothing at all with `window.check_updates: false`.
#![allow(clippy::disallowed_methods)]

mod common;

const LATEST: &str = r#"{"tag_name": "v9.9.9", "html_url": "https://github.com/Ernold11/Termigator/releases/tag/v9.9.9", "draft": false, "prerelease": false}"#;

/// `file:///C:/dir/x` on Windows (`file://C:\dir\x` is no URL), `file:///dir/x` elsewhere.
fn file_url(path: &Path) -> String {
    let p = path.display().to_string().replace('\\', "/");
    format!("file://{}{p}", if p.starts_with('/') { "" } else { "/" })
}

fn run(name: &str, config_yaml: &str, args: &[&str]) -> (String, std::path::PathBuf) {
    let file =
        std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-latest.json"));
    std::fs::write(&file, LATEST).expect("latest.json");
    let url = file_url(&file);
    let mut smoke_args = vec!["--smoke-check=shell/UpdateCheck.qml"];
    smoke_args.extend_from_slice(args);
    let mut run = common::launch_env(
        name,
        config_yaml,
        &smoke_args,
        &[
            ("TERMIGATOR_UPDATE_URL", &url),
            ("QML_XHR_ALLOW_FILE_READ", "1"),
        ],
    );
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    (log, run.config.clone())
}

#[test]
fn newer_release_shows_the_banner_and_skip_is_remembered() {
    let (log, config) = run("update-on", "window: {confirm_close: false}\n", &[]);
    assert!(log.contains("update: shown 9.9.9"), "{log}");
    assert!(log.contains("update: checkbox ok"), "{log}");
    let state = std::fs::read_to_string(config.join("update-check.json")).expect("state");
    assert!(state.contains(r#""skipped":"9.9.9""#), "{state}");
    // The status bar shows the latest release between checks.
    assert!(
        state.contains(r#""latest":{"#) && state.contains(r#""version":"9.9.9""#),
        "{state}"
    );
}

#[test]
fn release_details_can_remind_later_and_then_skip() {
    let (_, config) = run(
        "update-dialog",
        "window: {confirm_close: false}\n",
        &["--skip-from-dialog"],
    );
    let state = std::fs::read_to_string(config.join("update-check.json")).expect("state");
    assert!(state.contains(r#""skipped":"9.9.9""#), "{state}");
}

#[test]
fn switched_off_asks_nothing() {
    let (log, config) = run(
        "update-off",
        "window: {confirm_close: false, check_updates: false}\n",
        &[],
    );
    assert!(log.contains("update: none"), "{log}");
    assert!(
        !config.join("update-check.json").exists(),
        "checked although switched off"
    );
}

/// A "GitHub" on 127.0.0.1 for the conditional check: 200 with an ETag, 304 for a matching
/// `If-None-Match`, then the primary rate limit (403). Hands back each request's `If-None-Match`.
fn github_server(reset: u64) -> (u16, std::sync::mpsc::Receiver<String>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for (n, stream) in listener.incoming().enumerate() {
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 8192];
            let len = stream.read(&mut buf).unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..len]).into_owned();
            let inm = request
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case("if-none-match")
                        .then(|| v.trim().to_owned())
                })
                .unwrap_or_default();
            let answer = match n {
                0 => format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: W/\"r1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{LATEST}",
                    LATEST.len()
                ),
                1 if inm == r#"W/"r1""# => {
                    "HTTP/1.1 304 Not Modified\r\nETag: W/\"r1\"\r\nConnection: close\r\n\r\n"
                        .to_owned()
                }
                _ => {
                    let body = r#"{"message": "API rate limit exceeded"}"#;
                    format!(
                        "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nx-ratelimit-limit: 60\r\nx-ratelimit-remaining: 0\r\nx-ratelimit-reset: {reset}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                }
            };
            let _ = stream.write_all(answer.as_bytes());
            let _ = tx.send(inm);
        }
    });
    (port, rx)
}

#[test]
fn etag_304_reuses_the_answer_and_the_rate_limit_waits() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    let reset = now + 2 * 60 * 60;
    let (port, requests) = github_server(reset);
    let url = format!("http://127.0.0.1:{port}/repos/x/y/releases/latest");
    let mut run = common::launch_env(
        "update-etag",
        "window: {confirm_close: false}\n",
        &["--smoke-check=shell/UpdateEtagCheck.qml"],
        &[("TERMIGATOR_UPDATE_URL", &url)],
    );
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(log.contains("etag: ok"), "{log}");
    let seen: Vec<String> = requests.try_iter().collect();
    // The first request has nothing to match; the second sends the ETag; two start() calls in a
    // row made one request; the 403 dropped the stored answer.
    assert_eq!(
        seen,
        ["", r#"W/"r1""#, r#"W/"r1""#],
        "If-None-Match per request"
    );
    let state: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(run.config.join("update-check.json")).expect("state"),
    )
    .expect("json");
    assert_eq!(state["failures"], 1, "{state}");
    assert_eq!(state["etag"], "", "{state}");
    let next = state["next_at"].as_u64().expect("next_at");
    assert!(
        next >= reset && next <= reset + 60,
        "waits for the reset: {state}"
    );
    assert_eq!(state["latest"]["version"], "9.9.9", "{state}");
}

// ---- Update dialog: download, signature check, handing over to the installer ----------------

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const SETUP: &str = "termigator-9.9.9-setup.exe";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../termigator-core/tests/fixtures/update")
}

/// A local release 9.9.9 in a fresh folder: the stand-in installer and its signature (`tamper`:
/// one byte changed, so the signature no longer matches) and `latest.json` whose files are under
/// `base` (`file://` of the folder, or the test's HTTP server).
fn release(name: &str, base: Option<&str>, tamper: bool) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("update-release-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    let files = dir.join("files");
    std::fs::create_dir_all(&files).expect("release dir");
    std::fs::create_dir_all(dir.join("inst")).expect("install dir");
    std::fs::create_dir_all(dir.join("tmp")).expect("tmp dir");
    let mut setup = std::fs::read(fixtures().join(SETUP)).expect("installer");
    if tamper {
        setup[20] ^= 1;
    }
    std::fs::write(files.join(SETUP), &setup).expect("installer copy");
    std::fs::copy(
        fixtures().join(format!("{SETUP}.minisig")),
        files.join(format!("{SETUP}.minisig")),
    )
    .expect("signature copy");
    let base = base.map_or_else(|| file_url(&files), str::to_owned);
    let latest = format!(
        r#"{{"tag_name": "v9.9.9", "html_url": "https://github.com/Ernold11/Termigator/releases/tag/v9.9.9",
            "draft": false, "prerelease": false, "body": "Added:\n- Signed updates",
            "assets": [
              {{"name": "{SETUP}", "browser_download_url": "{base}/{SETUP}", "size": {size}}},
              {{"name": "{SETUP}.minisig", "browser_download_url": "{base}/{SETUP}.minisig", "size": 300}}
            ]}}"#,
        size = setup.len()
    );
    std::fs::write(dir.join("latest.json"), latest).expect("latest.json");
    dir
}

fn run_case(name: &str, case: &str, rel: &Path) -> common::Launched {
    let url = file_url(&rel.join("latest.json"));
    let key = fixtures().join("test-key.pub");
    common::launch_env(
        name,
        "window: {confirm_close: false}\n",
        &[
            "--smoke-check=shell/UpdateInstallCheck.qml",
            &format!("--update-case={case}"),
        ],
        &[
            ("TERMIGATOR_UPDATE_URL", &url),
            ("QML_XHR_ALLOW_FILE_READ", "1"),
            (
                "TERMIGATOR_UPDATE_ROOT",
                &rel.join("inst").to_string_lossy(),
            ),
            ("TERMIGATOR_UPDATE_TEST_KEY", &key.to_string_lossy()),
            // The download folder: TMPDIR on Unix, TMP / TEMP on Windows (one per case, as the
            // cases run side by side).
            ("TMPDIR", &rel.join("tmp").to_string_lossy()),
            ("TMP", &rel.join("tmp").to_string_lossy()),
            ("TEMP", &rel.join("tmp").to_string_lossy()),
            (
                "TERMIGATOR_STUB_INSTALLER_OUT",
                &rel.join("installer-args.txt").to_string_lossy(),
            ),
        ],
    )
}

fn finish(run: &mut common::Launched) -> String {
    let status = run.wait(90, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    log
}

/// The stand-in installer ran after the app had quit, with the update's command line.
fn installer_ran_with_the_update_arguments(rel: &Path, tmp: &Path, pid: u32) {
    let args_file = rel.join("installer-args.txt");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !args_file.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let args = std::fs::read_to_string(&args_file).expect("installer did not run");
    let expected = [
        "/SILENT".to_owned(),
        "/SP-".to_owned(),
        "/NORESTART".to_owned(),
        "/CLOSEAPPLICATIONS".to_owned(),
        "/CURRENTUSER".to_owned(),
        format!("/DIR={}", rel.join("inst").display()),
        format!("/LOG={}", tmp.join("install-9.9.9.log").display()),
        format!("/WAITPID={pid}"),
        "/RELAUNCH=1".to_owned(),
    ];
    assert_eq!(args.lines().collect::<Vec<_>>(), expected);
}

#[test]
fn update_now_downloads_verifies_and_hands_over_to_the_installer() {
    let rel = release("install", None, false);
    let mut run = run_case("update-install", "install", &rel);
    let pid = run.child.id();
    let log = finish(&mut run);
    assert!(log.contains("update: install ok"), "{log}");
    let tmp = rel.join("tmp").join("termigator-update");
    // The stand-in installer is a sh script (signed with a test key not kept here), so Windows
    // cannot start it; the real update is tried on Windows for each release.
    if cfg!(unix) {
        installer_ran_with_the_update_arguments(&rel, &tmp, pid);
    }
    // Downloaded into the update folder, verified, kept until the next start.
    assert!(tmp.join(SETUP).is_file());
    // The next start learns how it ended; the user's settings are where they were.
    let pending = std::fs::read_to_string(run.config.join("update-pending.json")).expect("note");
    assert!(pending.contains(r#""to":"9.9.9""#), "{pending}");
    assert!(run.config.join("config.yaml").is_file());
}

#[test]
fn a_tampered_installer_is_refused_and_deleted() {
    let rel = release("tampered", None, true);
    let mut run = run_case("update-tampered", "tampered", &rel);
    let log = finish(&mut run);
    assert!(log.contains("update: tampered ok"), "{log}");
    assert!(
        !rel.join("tmp")
            .join("termigator-update")
            .join(SETUP)
            .exists(),
        "the rejected download was left behind"
    );
    assert!(
        !rel.join("installer-args.txt").exists(),
        "installer started"
    );
    assert!(!run.config.join("update-pending.json").exists());
}

/// Serves the release files over HTTP on 127.0.0.1: the first time the installer trickles in, a
/// byte every 200 ms (to be cancelled; Qt reports progress at most every 50 ms), and comes whole
/// the next time.
fn slow_server(files: PathBuf) -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        let mut installer_requests = 0;
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]).into_owned();
            let path = request
                .split_whitespace()
                .nth(1)
                .unwrap_or("/")
                .trim_start_matches('/')
                .to_owned();
            let Ok(body) = std::fs::read(files.join(&path)) else {
                let _ = stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
                continue;
            };
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            if path == SETUP {
                installer_requests += 1;
                if installer_requests == 1 {
                    // Until the client cancels (the write fails) or the test ends.
                    std::thread::spawn(move || {
                        for b in body {
                            std::thread::sleep(std::time::Duration::from_millis(200));
                            if stream.write_all(&[b]).is_err() {
                                break;
                            }
                        }
                    });
                    continue;
                }
            }
            let _ = stream.write_all(&body);
        }
    });
    port
}

#[test]
fn a_download_can_be_cancelled_and_retried() {
    let rel = release("cancel", Some("http://127.0.0.1:PORT"), false);
    let port = slow_server(rel.join("files"));
    let latest = std::fs::read_to_string(rel.join("latest.json")).expect("latest");
    std::fs::write(
        rel.join("latest.json"),
        latest.replace("PORT", &port.to_string()),
    )
    .expect("latest.json");
    let mut run = run_case("update-cancel", "cancel", &rel);
    let log = finish(&mut run);
    assert!(log.contains("update: progress Downloading:"), "{log}");
    assert!(log.contains("update: cancel ok"), "{log}");
    assert!(
        !rel.join("installer-args.txt").exists(),
        "installer started"
    );
}

fn outcome(name: &str, to: &str) -> (String, PathBuf) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("update-outcome-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let mut run = common::launch_env(
        name,
        "window: {confirm_close: false}\n",
        &[
            "--smoke-check=shell/UpdateInstallCheck.qml",
            "--update-case=outcome",
        ],
        &[("TMPDIR", &dir.to_string_lossy())],
    );
    // Written while the app starts; the check polls until it is there.
    let note = format!(r#"{{"from": "0.0.1", "to": "{to}", "log": "/x/install-{to}.log"}}"#);
    std::fs::write(run.config.join("update-pending.json"), note).expect("note");
    let log = finish(&mut run);
    assert!(log.contains("update: outcome ok"), "{log}");
    (log, run.config.clone())
}

#[test]
fn the_next_start_reports_how_the_update_ended() {
    let current = env!("CARGO_PKG_VERSION");
    let (log, config) = outcome("update-outcome-ok", current);
    assert!(
        log.contains(&format!(
            "update: outcome updated {current} status=Termigator was updated to {current}."
        )),
        "{log}"
    );
    assert!(!config.join("update-pending.json").exists());
    let (log, _) = outcome("update-outcome-failed", "9.9.9");
    assert!(log.contains("update: outcome failed 9.9.9"), "{log}");
}
