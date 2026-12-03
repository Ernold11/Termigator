//! The RDP and VNC clients of this machine, on every platform: Termigator finds the one it would
//! start (with the PATH the app has, Homebrew's directories added on macOS), says nothing is
//! missing, and the program runs: FreeRDP prints its version and parses the command line
//! Termigator builds (the connection to the closed port 1 then fails), TigerVNC prints its usage.
//! On Windows RDP is mstsc (only its presence is checked); without TigerVNC (the Clients workflow
//! does not install it there) a VNC entry must say to install it, when connecting and in the
//! "New connection" menu; with it the viewer is only found, not run (a GUI program).
//!
//! Without a client the test is skipped (`skipped: …` on stderr); with
//! `TERMIGATOR_REQUIRE_CLIENTS` set (`.github/workflows/clients.yml`, which installs them) a
//! missing client fails it. The messages for a missing client are checked without any client.

use std::{
    ffi::OsString,
    fs::File,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use termigator_core::{
    config::doc::{self, Value},
    platform,
    proto::{
        rdp::{build_rdp_command, resolve_rdp_client},
        ssh::{self, Env},
        support::{client_missing, kind_unavailable},
        vnc_viewer::{DetectEnv, Os, no_vnc_viewer_message, resolve_vnc_viewer},
    },
    shell,
};

/// Missing clients fail instead of skipping.
fn required() -> bool {
    std::env::var_os("TERMIGATOR_REQUIRE_CLIENTS").is_some_and(|v| !v.is_empty())
}

fn skip(test: &str, why: &str) {
    assert!(
        !required(),
        "{test}: {why} (TERMIGATOR_REQUIRE_CLIENTS is set, so this is a failure)"
    );
    eprintln!("skipped: {test}: {why}");
}

/// PATH as the app sees it: on macOS with Homebrew's directories (`lib.rs` adds them at start).
fn app_path() -> OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    if cfg!(target_os = "macos") {
        platform::path_with_homebrew(Some(&path)).unwrap_or(path)
    } else {
        path
    }
}

/// `name` (or a path) on [`app_path`], as the full path.
fn find(name: &str) -> Option<PathBuf> {
    let path = app_path();
    ssh::which(name, Some(&path.to_string_lossy())).map(PathBuf::from)
}

fn env() -> Env {
    Env {
        which: Box::new(|n| find(n).map(|p| p.to_string_lossy().into_owned())),
        control_dir: None,
        home: std::env::var("HOME").ok(),
    }
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("termigator-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("scratch dir");
    d
}

/// Runs `program args` with HOME in `dir` (FreeRDP writes its config there), at most 30 s (then
/// killed); whether it finished, its exit code and stdout + stderr.
fn run(program: &Path, args: &[String], dir: &Path) -> (bool, Option<i32>, String) {
    let (out, err) = (dir.join("out"), dir.join("err"));
    let mut child = Command::new(program)
        .args(args)
        .env("HOME", dir)
        .stdin(Stdio::null())
        .stdout(File::create(&out).expect("out"))
        .stderr(File::create(&err).expect("err"))
        .spawn()
        .unwrap_or_else(|e| panic!("{}: {e}", program.display()));
    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().expect("wait") {
            break Some(s);
        }
        if start.elapsed() > Duration::from_secs(30) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let text = std::fs::read_to_string(&out).unwrap_or_default()
        + &std::fs::read_to_string(&err).unwrap_or_default();
    (status.is_some(), status.and_then(|s| s.code()), text)
}

#[test]
fn rdp_client_is_found_and_runs() {
    let test = "rdp_client_is_found_and_runs";
    if cfg!(windows) {
        // mstsc is part of Windows; Termigator never looks for FreeRDP there.
        assert_eq!(
            client_missing("rdp", true, &Value::Null, &|n| find(n).is_some()),
            None
        );
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let mstsc = Path::new(&root).join("System32").join("mstsc.exe");
        if !mstsc.is_file() {
            skip(test, &format!("no {}", mstsc.display()));
        }
        return;
    }
    let which = |n: &str| find(n).is_some();
    if let Some(why) = client_missing("rdp", false, &Value::Null, &which) {
        skip(test, &why);
        return;
    }
    let env = env();
    let client = resolve_rdp_client(&Value::Null, &env);
    let program = find(&client).expect("the resolved client is on PATH");
    eprintln!("{test}: {client} = {}", program.display());
    let dir = scratch("rdp-client");

    let (done, _, text) = run(&program, &["/version".to_owned()], &dir);
    assert!(
        done && text.contains("FreeRDP"),
        "{client} /version: {text}"
    );

    // The line Termigator builds, with the usual flags, against a closed port: FreeRDP must
    // accept every flag (a parse error exits with 23 and prints "Failed at index").
    let conn = doc::load(
        "{protocol: rdp, host: 127.0.0.1, port: 1, user: adm, clipboard: false, \
         dynamic_resolution: true, resolution: 1024x768, extra_rdp_args: ['/cert:ignore']}",
    )
    .expect("yaml");
    let cmd = build_rdp_command(&conn, &Value::Null, &env).expect("rdp command");
    let argv = shell::split(&cmd).expect("split");
    assert_eq!(argv[0], client, "{cmd}");
    // A client may show the connection error in a window and wait: killed after 30 s, it still
    // got past the command line.
    let (done, code, text) = run(&program, &argv[1..], &dir);
    eprintln!(
        "{test}: finished {done}, exit {code:?} (port 1 is closed): {}",
        text.lines().last().unwrap_or_default()
    );
    assert!(
        !text.contains("Failed at index") && code != Some(23),
        "{client} refused the flags ({code:?}): {cmd}\n{text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn vnc_viewer_is_found_and_runs() {
    let test = "vnc_viewer_is_found_and_runs";
    let which = |n: &str| find(n).is_some();
    let env = DetectEnv::system();
    let viewer = match resolve_vnc_viewer(&Value::Null, &Value::Null, &env) {
        Ok(v) => v,
        Err(why) => {
            if cfg!(windows) {
                // No viewer: a checked state, not a skip. Connecting and the menu say the same.
                assert_eq!(why, no_vnc_viewer_message(Os::Windows, None));
                assert_eq!(
                    kind_unavailable("vnc", true, &Value::Null, &which).as_deref(),
                    Some(why.as_str())
                );
                eprintln!("{test}: no VNC viewer; the message: {why}");
            } else {
                skip(test, &why);
            }
            return;
        }
    };
    eprintln!("{test}: {viewer:?}");
    if viewer.program == "open" {
        return; // macOS Screen Sharing: nothing to run without a server
    }
    let viewer = viewer.program;
    let program = if viewer.contains(['/', '\\']) {
        PathBuf::from(&viewer)
    } else {
        find(&viewer).expect("the resolved viewer is on PATH")
    };
    eprintln!("{test}: {viewer} = {}", program.display());
    if cfg!(windows) {
        return; // vncviewer.exe answers -h with a dialog box
    }
    let dir = scratch("vnc-viewer");
    let (done, _, text) = run(&program, &["-h".to_owned()], &dir);
    assert!(
        done && text.contains("TigerVNC") || text.to_lowercase().contains("usage"),
        "{viewer} -h: {text}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Nothing installed: each platform says what to install, in its own words.
#[test]
fn missing_clients_say_what_to_install() {
    let none = |_: &str| false;
    let windows = cfg!(windows);
    let os = if windows {
        Os::Windows
    } else if cfg!(target_os = "macos") {
        Os::MacOs
    } else {
        Os::Linux
    };
    let vnc = no_vnc_viewer_message(os, None);
    let rdp = client_missing("rdp", windows, &Value::Null, &none);
    if windows {
        assert!(vnc.contains("https://tigervnc.org/"), "{vnc}");
        assert_eq!(rdp, None); // mstsc
    } else {
        let rdp = rdp.expect("rdp");
        let (rdp_hint, vnc_hint) = if cfg!(target_os = "macos") {
            ("brew install freerdp", "brew install")
        } else {
            (
                "sudo apt install freerdp3-x11",
                "sudo apt install tigervnc-viewer", // the list for an unknown distribution
            )
        };
        assert!(rdp.contains(rdp_hint), "{rdp}");
        assert!(vnc.contains(vnc_hint), "{vnc}");
    }
    for msg in [
        Some(vnc),
        client_missing("rdp", windows, &Value::Null, &none),
    ]
    .into_iter()
    .flatten()
    {
        assert!(msg.contains("Settings → Connections"), "{msg}");
    }
    // A program set in Settings that is not there is named.
    let set = doc::load("{rdp_client: /nonexistent/xfreerdp, vnc_client: /nonexistent/vncviewer}")
        .expect("yaml");
    let why = resolve_vnc_viewer(&Value::Null, &set, &DetectEnv::system()).expect_err("set vnc");
    assert!(why.contains("/nonexistent/vncviewer"), "{why}");
}
