//! End-to-end checks against a real OpenSSH server: the tg-e2e container of
//! `scripts/e2e-sshd.sh` (start it first). Ignored by default; run with
//! `cargo test -p termigator --test e2e_ssh -- --ignored --test-threads=1`.
//!
//! The app (`qml/shell/E2eCheck.qml`, offscreen) connects through a TCP proxy in this test,
//! which counts the connections — one per login, since everything else rides the
//! ControlMaster — and can hold each one back to make the login slow (the gate's wait path).
//! After the app quits the test checks the proxy, the server and that no ssh process of the
//! run is left (every one carries the run's private ControlPath directory in its argv).
#![cfg(unix)]
#![allow(clippy::disallowed_methods)]

mod common;

use std::fs;
use std::io;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

const SERVER: &str = "127.0.0.1:22300";
const CONTAINER: &str = "tg-e2e";

/// A TCP proxy to the server: counts accepted connections and delays each by `delay`.
struct Proxy {
    port: u16,
    connections: Arc<AtomicUsize>,
}

impl Proxy {
    fn start(delay: Duration) -> Self {
        Self::throttled(delay, None)
    }

    /// [`Proxy::start`] with the server-bound direction limited to `rate` bytes per second.
    fn throttled(delay: Duration, rate: Option<u64>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("proxy bind");
        let port = listener.local_addr().expect("proxy addr").port();
        let connections = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&connections);
        thread::spawn(move || {
            for client in listener.incoming().flatten() {
                count.fetch_add(1, Ordering::SeqCst);
                thread::spawn(move || {
                    thread::sleep(delay);
                    if let Ok(server) = TcpStream::connect(SERVER) {
                        pipe(client, server, rate);
                    }
                });
            }
        });
        Self { port, connections }
    }

    fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }
}

fn pipe(a: TcpStream, b: TcpStream, rate: Option<u64>) {
    let (mut a2, mut b2) = (a.try_clone().expect("clone"), b.try_clone().expect("clone"));
    let up = thread::spawn(move || {
        let _ = match rate {
            None => io::copy(&mut a2, &mut b2),
            Some(rate) => copy_at(&mut a2, &mut b2, rate),
        };
        let _ = b2.shutdown(Shutdown::Write);
    });
    let (mut a, mut b) = (a, b);
    let _ = io::copy(&mut b, &mut a);
    let _ = a.shutdown(Shutdown::Write);
    let _ = up.join();
}

/// `io::copy` at about `rate` bytes per second (16 KiB chunks).
fn copy_at(from: &mut TcpStream, to: &mut TcpStream, rate: u64) -> io::Result<u64> {
    use std::io::{Read, Write};
    let mut buf = [0u8; 16 * 1024];
    let mut total = 0u64;
    loop {
        let n = from.read(&mut buf)?;
        if n == 0 {
            return Ok(total);
        }
        to.write_all(&buf[..n])?;
        total += n as u64;
        thread::sleep(Duration::from_secs_f64(n as f64 / rate as f64));
    }
}

fn key() -> PathBuf {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").expect("HOME")).join(".cache"));
    cache.join("termigator-e2e/key")
}

/// Runs `sh -c script` in the container as alice; its stdout.
fn remote(script: &str) -> String {
    let out = Command::new("podman")
        .args(["exec", "-u", "alice", CONTAINER, "sh", "-c", script])
        .output()
        .expect("podman exec");
    assert!(out.status.success(), "{script}: {out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn require_server() {
    let ok = TcpStream::connect_timeout(&SERVER.parse().expect("addr"), Duration::from_secs(2))
        .is_ok()
        && key().is_file();
    assert!(
        ok,
        "the tg-e2e server is not running: start it with scripts/e2e-sshd.sh"
    );
}

/// ssh / scp processes whose argv mentions `dir` (the run's private runtime directory).
fn leftovers(dir: &Path) -> Vec<String> {
    let needle = dir.to_string_lossy().into_owned();
    let out = Command::new("pgrep")
        .args(["-af", &needle])
        .output()
        .expect("pgrep");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.contains("pgrep"))
        .map(str::to_owned)
        .collect()
}

struct Run {
    log: String,
    runtime: PathBuf,
}

/// Starts the app on `scenario` with an entry through `proxy`; waits for `E2E_DONE` and the exit.
fn run(name: &str, scenario: &str, proxy: &Proxy, extra: &[(&str, &str)]) -> Run {
    run_with(name, scenario, proxy, extra, "")
}

/// [`run`] with extra arguments for the check (`--e2e-local=…`).
fn run_with_args(name: &str, scenario: &str, proxy: &Proxy, args: &[String]) -> Run {
    run_full(name, scenario, proxy, &[], "", args)
}

/// [`run`] with extra `config.yaml` text (e.g. a `launch:` section).
fn run_with(
    name: &str,
    scenario: &str,
    proxy: &Proxy,
    extra: &[(&str, &str)],
    config_extra: &str,
) -> Run {
    run_full(name, scenario, proxy, extra, config_extra, &[])
}

fn run_full(
    name: &str,
    scenario: &str,
    proxy: &Proxy,
    extra: &[(&str, &str)],
    config_extra: &str,
    check_args: &[String],
) -> Run {
    require_server();
    // A short private runtime dir (the ControlMaster sockets live there; sun_path is 108 bytes).
    let runtime = std::env::temp_dir().join(format!("tge2e-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&runtime);
    fs::create_dir_all(&runtime).expect("runtime dir");
    let mut perms = fs::metadata(&runtime).expect("meta").permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o700);
    fs::set_permissions(&runtime, perms).expect("chmod runtime");
    let home =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("termigator-e2e-{name}-home"));
    fs::create_dir_all(&home).expect("home");

    let mut entry = serde_json::json!({
        "label": "e2e",
        "host": "127.0.0.1",
        "port": proxy.port,
        "user": "alice",
        "identity_file": key().to_string_lossy(),
        "terminal": "embedded",
        "extra_ssh_args": "-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null",
    });
    for (k, v) in extra {
        entry[*k] = serde_json::Value::String((*v).to_owned());
    }
    let config = format!(
        "window:\n  confirm_close: false\n  confirm_close_tab: false\n  width: 1000\n  height: 700\n{config_extra}"
    );
    let mut args = vec![
        "--smoke-check=shell/E2eCheck.qml".to_owned(),
        format!("--e2e={scenario}"),
        format!("--e2e-entry={entry}"),
    ];
    args.extend(check_args.iter().cloned());
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let env = [
        ("XDG_RUNTIME_DIR", runtime.to_str().expect("utf-8")),
        ("HOME", home.to_str().expect("utf-8")),
        ("SSH_AUTH_SOCK", ""),
    ];
    let mut app = common::launch_env(&format!("e2e-{name}"), &config, &args, &env);
    let status = app.wait(120, |_| {});
    let log = app.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(log.contains("E2E_DONE"), "the check did not finish:\n{log}");
    // The ControlPersist master outlives the app by design; give everything else a moment.
    let deadline = Instant::now() + Duration::from_secs(5);
    while leftovers(&runtime).iter().any(|l| !l.contains("[mux]")) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(100));
    }
    Run { log, runtime }
}

impl Drop for Run {
    fn drop(&mut self) {
        // End the ControlPersist master of this run, then its directory.
        for l in leftovers(&self.runtime) {
            if let Some(pid) = l.split_whitespace().next() {
                let _ = Command::new("kill").arg(pid).status();
            }
        }
        let _ = fs::remove_dir_all(&self.runtime);
    }
}

fn assert_clean(run: &Run) {
    let left: Vec<_> = leftovers(&run.runtime)
        .into_iter()
        .filter(|l| !l.contains("[mux]"))
        .collect();
    assert!(left.is_empty(), "processes left after quit: {left:#?}");
    assert!(
        !run.log.contains("already exists"),
        "ControlSocket warning:\n{}",
        run.log
    );
}

/// Two tabs to one host in the same tick (a session restore): one login, both shells up with
/// the view's size (not 24 80).
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn two_tabs_one_login() {
    let tag = format!("two{}", std::process::id());
    remote(&format!("rm -f ~/{tag}"));
    let proxy = Proxy::start(Duration::from_millis(500));
    let run = run(
        "two",
        "two_tabs",
        &proxy,
        &[("startup_commands", &format!("stty size >> ~/{tag}"))],
    );
    assert_eq!(proxy.connections(), 1, "logins through the proxy");
    let sizes = remote(&format!("cat ~/{tag}; rm -f ~/{tag}"));
    let sizes: Vec<&str> = sizes.lines().collect();
    assert_eq!(
        sizes.len(),
        2,
        "both tabs ran their startup command: {sizes:?}"
    );
    assert!(
        sizes.iter().all(|s| *s != "24 80"),
        "a tab kept the default size: {sizes:?}"
    );
    assert_eq!(sizes[0], sizes[1], "both tabs have the view's size");
    assert_clean(&run);
}

/// A terminal tab answers ssh's password prompt through the app's own askpass helper
/// (`SSH_ASKPASS_REQUIRE=force`, OpenSSH 8.4+); `sshpass` serves the non-terminal paths only.
/// Without the helper the login can never succeed, so say that here instead of waiting out the
/// check (and report what this host has).
fn require_password_login() {
    let out = Command::new("ssh")
        .arg("-V")
        .output()
        .expect("ssh -V (is OpenSSH installed?)");
    // ssh -V writes to stderr.
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    let version = termigator_core::proto::ssh::parse_openssh_version(&text);
    let sshpass = Command::new("sshpass")
        .arg("-V")
        .output()
        .is_ok_and(|o| o.status.success());
    assert!(
        version.is_some_and(|v| v >= (8, 4)),
        "no way to answer a saved password here: a terminal tab uses the askpass helper, which \
         needs OpenSSH 8.4+ (SSH_ASKPASS_REQUIRE=force), not sshpass. ssh -V says {text:?} and \
         sshpass {}",
        if sshpass {
            "is installed"
        } else {
            "is not installed"
        }
    );
}

/// Files and transfers reach the password (`sshpass -e`) on Linux without a jump host, so this
/// check panics with the reason instead of failing on a missing tool.
fn require_sshpass() {
    let out = Command::new("sshpass").arg("-V").output();
    assert!(
        out.is_ok_and(|o| o.status.success()),
        "this check needs sshpass: Files and transfers send a saved password through \
         `sshpass -e` on Linux without a jump host (e.g. sudo apt install sshpass)"
    );
}

/// Two tabs to one host with a saved password and no key: the login really is a password one
/// (ssh is told to use neither a key nor the agent), both tabs ride it — one login — and the
/// password never reaches the app's output.
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn two_tabs_one_password_login() {
    require_password_login();
    let tag = format!("pw{}", std::process::id());
    remote(&format!("rm -f ~/{tag}"));
    let proxy = Proxy::start(Duration::from_millis(500));
    let run = run(
        "pwlogin",
        "two_tabs",
        &proxy,
        &[
            ("password", "alice-pw"),
            ("identity_file", ""),
            (
                "extra_ssh_args",
                "-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
                 -o PubkeyAuthentication=no -o IdentitiesOnly=yes",
            ),
            ("startup_commands", &format!("stty size >> ~/{tag}")),
        ],
    );
    assert_eq!(proxy.connections(), 1, "logins through the proxy");
    let sizes = remote(&format!("cat ~/{tag}; rm -f ~/{tag}"));
    assert_eq!(
        sizes.lines().count(),
        2,
        "both tabs ran their startup command: {sizes:?}"
    );
    assert!(
        !run.log.contains("alice-pw"),
        "the saved password reached the app's output:\n{}",
        run.log
    );
    assert_clean(&run);
}

/// Files opened while the tab is still logging in: the listing waits for the tab's master.
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn files_waits_for_the_tab_login() {
    let proxy = Proxy::start(Duration::from_secs(2));
    let run = run("fwait", "files_waits", &proxy, &[]);
    assert!(
        run.log.contains("E2E_SAW_WAIT"),
        "Files never showed the wait (the login was not slow enough?):\n{}",
        run.log
    );
    assert_eq!(proxy.connections(), 1, "logins through the proxy");
    assert_clean(&run);
}

/// Files opened while a password tab is still logging in: the listing waits for the tab's master,
/// so the sshpass path of Files never opens a login of its own — one connection, the tab's.
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn files_waits_for_the_tab_login_with_password() {
    require_sshpass();
    let proxy = Proxy::start(Duration::from_secs(2));
    let run = run(
        "fwaitpw",
        "files_waits",
        &proxy,
        &[
            ("password", "alice-pw"),
            ("identity_file", ""),
            (
                "extra_ssh_args",
                "-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
                 -o PubkeyAuthentication=no -o IdentitiesOnly=yes",
            ),
        ],
    );
    assert!(
        run.log.contains("E2E_SAW_WAIT"),
        "Files never showed the wait (the login was not slow enough?):\n{}",
        run.log
    );
    assert_eq!(proxy.connections(), 1, "logins through the proxy");
    assert!(
        run.log.contains("E2E_STEP files lists"),
        "the listing did not finish:\n{}",
        run.log
    );
    assert!(
        !run.log.contains("alice-pw"),
        "the saved password reached the app's output:\n{}",
        run.log
    );
    assert_clean(&run);
}

/// Without a master to ride, Files logs in on its own with the saved password: `sshpass -e`
/// carries it (public keys are off, so nothing else could), the tab logs in through askpass.
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn files_logs_in_with_password_through_sshpass() {
    require_sshpass();
    let proxy = Proxy::start(Duration::from_millis(500));
    let run = run_with(
        "fsshpass",
        "files_waits",
        &proxy,
        &[
            ("password", "alice-pw"),
            ("identity_file", ""),
            (
                "extra_ssh_args",
                "-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null \
                 -o PubkeyAuthentication=no -o IdentitiesOnly=yes",
            ),
        ],
        "launch:\n  ssh_control_master: false\n",
    );
    assert!(
        run.log.contains("E2E_STEP files lists"),
        "the listing did not finish:\n{}",
        run.log
    );
    assert_eq!(proxy.connections(), 2, "the tab and Files each log in");
    assert!(
        !run.log.contains("alice-pw"),
        "the saved password reached the app's output:\n{}",
        run.log
    );
    assert_clean(&run);
}

/// Control: with ControlMaster off every tab logs in on its own — the proxy's count is what the
/// other checks rely on, so it must see more than one login here.
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn control_without_master_each_tab_logs_in() {
    let proxy = Proxy::start(Duration::from_millis(500));
    let run = run_with(
        "nomaster",
        "two_tabs",
        &proxy,
        &[],
        "launch:\n  ssh_control_master: false\n",
    );
    assert!(proxy.connections() >= 2, "logins: {}", proxy.connections());
    assert_clean(&run);
}

/// Local files for an upload: `count` files of `size` bytes in a fresh dir; their names.
fn local_files(name: &str, count: usize, size: usize) -> (PathBuf, Vec<String>) {
    let dir =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("termigator-e2e-{name}-local"));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("local dir");
    let names: Vec<String> = (0..count)
        .map(|i| format!("{name}{}-{i}.bin", std::process::id()))
        .collect();
    for (i, n) in names.iter().enumerate() {
        let byte = u8::try_from(i % 251).expect("byte");
        fs::write(dir.join(n), vec![byte; size]).expect("local file");
    }
    (dir, names)
}

/// Five uploads at once: one login, every file arrives whole.
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn uploads_share_one_login() {
    let (dir, names) = local_files("up", 5, 200 * 1024);
    let proxy = Proxy::start(Duration::from_millis(300));
    let run = run_with_args(
        "up",
        "upload",
        &proxy,
        &[
            format!("--e2e-local={}", dir.display()),
            format!("--e2e-files={}", names.join(",")),
        ],
    );
    assert_eq!(proxy.connections(), 1, "logins through the proxy");
    let sizes = remote(&format!(
        "for f in {}; do stat -c %s ~/$f; rm -f ~/$f; done",
        names.join(" ")
    ));
    assert_eq!(
        sizes.lines().collect::<Vec<_>>(),
        vec!["204800"; 5],
        "remote sizes"
    );
    assert_clean(&run);
}

/// Quit while throttled uploads run: the app exits and no scp / ssh of the run is left
/// (only the ControlPersist master, by design).
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn quit_during_uploads_leaves_no_process() {
    let (dir, names) = local_files("quit", 3, 8 * 1024 * 1024);
    let proxy = Proxy::throttled(Duration::from_millis(300), Some(1024 * 1024));
    let run = run_with_args(
        "quit",
        "quit_mid_upload",
        &proxy,
        &[
            format!("--e2e-local={}", dir.display()),
            format!("--e2e-files={}", names.join(",")),
        ],
    );
    let _ = remote(&format!("cd ~ && rm -f {}", names.join(" ")));
    assert_clean(&run);
}

/// Files as another user: the `ssh -tt` shell rides the tab's master (one login), lists
/// func's home and ends on Stop; nothing is left after quit.
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn as_user_shell_rides_the_master() {
    let proxy = Proxy::start(Duration::from_millis(300));
    let run = run(
        "asu",
        "as_user",
        &proxy,
        &[("files_switch_command", "sudo su - func")],
    );
    assert_eq!(proxy.connections(), 1, "logins through the proxy");
    assert_clean(&run);
}

/// As another user started during a slow tab login: the shell waits at the gate (still one
/// login), and quitting with the shell up ends it with the app (no `ssh -tt` left).
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn as_user_waits_and_ends_with_the_app() {
    let proxy = Proxy::start(Duration::from_secs(2));
    let run = run(
        "asuw",
        "as_user_waits",
        &proxy,
        &[("files_switch_command", "sudo su - func")],
    );
    assert_eq!(proxy.connections(), 1, "logins through the proxy");
    assert_clean(&run);
}

/// Follow per tab (R21): two tabs whose shells `cd /tmp`; Files browsed to /etc in tab A,
/// tab B brings Files back to /tmp, and returning to A goes back to /etc — the folder Files
/// showed when A was left. One login (the second tab rides the first one's master).
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn follow_per_tab_shown_folders() {
    let proxy = Proxy::start(Duration::from_millis(300));
    let run = run("fpt", "follow_per_tab", &proxy, &[]);
    assert_eq!(proxy.connections(), 1, "logins through the proxy");
    assert_clean(&run);
}
