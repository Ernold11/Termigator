//! End-to-end checks against a real OpenSSH server: the tg-e2e container of
//! `scripts/e2e-sshd.sh` (start it first), or a local sshd from `scripts/e2e-sshd-local.sh`
//! with `TERMIGATOR_E2E_LOCAL=1` (runs as the current user, so tests log in as that user
//! instead of the container's `alice`). Ignored by default; run with
//! `cargo test -p termigator --test e2e_ssh -- --ignored --test-threads=1`.
//!
//! The app (`qml/shell/E2eCheck.qml`, offscreen) connects through a TCP proxy in this test,
//! which counts the connections — one per login, since everything else rides the
//! ControlMaster — and can hold each one back to make the login slow (the gate's wait path).
//! After the app quits the test checks the proxy, the server and that no ssh process of the
//! run is left (every one carries the run's private ControlPath directory in its argv).
//!
//! The server's address: `TERMIGATOR_E2E_HOST` (default 127.0.0.1, port 22300) — a Windows VM
//! reaches the host's container as 10.0.2.2. With it set (and on Windows) the container's shell is
//! reached over ssh instead of podman. Windows has no ControlMaster: there the login counts are not
//! checked.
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

fn server_host() -> String {
    std::env::var("TERMIGATOR_E2E_HOST").unwrap_or_else(|_| "127.0.0.1".to_owned())
}
/// No podman next to the test (a Windows VM, the CI container): the server's shell comes over ssh.
fn by_ssh() -> bool {
    cfg!(windows) || std::env::var_os("TERMIGATOR_E2E_HOST").is_some()
}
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
        Self::throttled_both(delay, rate, None)
    }

    /// [`Proxy::start`] with each direction limited separately (client→server, server→client).
    fn throttled_both(delay: Duration, up: Option<u64>, down: Option<u64>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("proxy bind");
        let port = listener.local_addr().expect("proxy addr").port();
        let connections = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&connections);
        thread::spawn(move || {
            for client in listener.incoming().flatten() {
                count.fetch_add(1, Ordering::SeqCst);
                thread::spawn(move || {
                    thread::sleep(delay);
                    if let Ok(server) = TcpStream::connect((server_host(), 22300)) {
                        pipe(client, server, up, down);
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

fn pipe(a: TcpStream, b: TcpStream, up_rate: Option<u64>, down_rate: Option<u64>) {
    let (mut a2, mut b2) = (a.try_clone().expect("clone"), b.try_clone().expect("clone"));
    let up = thread::spawn(move || {
        let _ = match up_rate {
            None => io::copy(&mut a2, &mut b2),
            Some(rate) => copy_at(&mut a2, &mut b2, rate),
        };
        let _ = b2.shutdown(Shutdown::Write);
    });
    let (mut a, mut b) = (a, b);
    match down_rate {
        None => {
            let _ = io::copy(&mut b, &mut a);
        }
        Some(rate) => {
            let _ = copy_at(&mut b, &mut a, rate);
        }
    }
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
        .unwrap_or_else(|| {
            let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
            PathBuf::from(std::env::var_os(var).expect("home")).join(".cache")
        });
    cache.join("termigator-e2e/key")
}

/// Whether the e2e server is a local sshd (started on 127.0.0.1:22300) instead of tg-e2e.
fn local_e2e() -> bool {
    std::env::var_os("TERMIGATOR_E2E_LOCAL").is_some_and(|v| !v.is_empty())
}

/// The login name of a local sshd run: the current user (the container's `alice` does not exist).
fn local_user() -> String {
    let out = Command::new("id").arg("-un").output().expect("id -un");
    assert!(out.status.success(), "id -un: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// Runs `sh -c script` in the container as alice (or locally for `TERMIGATOR_E2E_LOCAL`);
/// its stdout.
fn remote(script: &str) -> String {
    let out = if by_ssh() {
        over_ssh("alice", script)
    } else if local_e2e() {
        Command::new("sh")
            .arg("-c")
            .arg(script)
            .output()
            .expect("local sh")
    } else {
        Command::new("podman")
            .args(["exec", "-u", "alice", CONTAINER, "sh", "-c", script])
            .output()
            .expect("podman exec")
    };
    assert!(out.status.success(), "{script}: {out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The script goes to `sh -s` on the server's stdin, so nothing needs quoting. alice has
/// the test key; the other accounts log in with their test password, given by a tiny askpass.
fn over_ssh(user: &str, script: &str) -> std::process::Output {
    use std::io::Write as _;
    let mut ssh = Command::new("ssh");
    ssh.args(["-p", "22300", "-o", "LogLevel=ERROR"]).args([
        "-o",
        "StrictHostKeyChecking=no",
        "-o",
        if cfg!(windows) {
            "UserKnownHostsFile=NUL"
        } else {
            "UserKnownHostsFile=/dev/null"
        },
    ]);
    if user == "alice" {
        ssh.args(["-o", "BatchMode=yes", "-i"]).arg(key());
    } else {
        let askpass = std::env::temp_dir().join(format!("tge2e-askpass-{user}.cmd"));
        #[cfg(windows)]
        fs::write(&askpass, format!("@echo {user}-pw\r\n")).expect("askpass");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::write(&askpass, format!("#!/bin/sh\necho {user}-pw\n")).expect("askpass");
            fs::set_permissions(&askpass, fs::Permissions::from_mode(0o700)).expect("chmod");
        }
        ssh.args(["-o", "PubkeyAuthentication=no"])
            .env("SSH_ASKPASS", askpass)
            .env("SSH_ASKPASS_REQUIRE", "force");
    }
    let mut child = ssh
        .arg(format!("{user}@{}", server_host()))
        .args(["sh", "-s"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("ssh");
    let mut stdin = child.stdin.take().expect("stdin");
    stdin.write_all(script.as_bytes()).expect("script");
    drop(stdin);
    child.wait_with_output().expect("ssh output")
}

fn require_server() {
    let ok = std::net::ToSocketAddrs::to_socket_addrs(&(server_host(), 22300))
        .ok()
        .and_then(|mut a| a.next())
        .is_some_and(|a| TcpStream::connect_timeout(&a, Duration::from_secs(2)).is_ok())
        && key().is_file();
    assert!(
        ok,
        "the tg-e2e server is not running: start it with scripts/e2e-sshd.sh (or scripts/e2e-sshd-local.sh)"
    );
}

/// ssh / scp processes whose argv mentions `dir` (the run's private runtime directory).
#[cfg(windows)]
fn leftovers(_dir: &Path) -> Vec<String> {
    // No ControlPath in argv: every ssh of a run names the test key.
    let script = "Get-CimInstance Win32_Process -Filter \"Name='ssh.exe' or Name='scp.exe' or Name='sftp.exe'\" | \
                  Where-Object { $_.CommandLine -match 'termigator-e2e' } | ForEach-Object { \"$($_.ProcessId) $($_.CommandLine)\" }";
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", script])
        .output()
        .expect("powershell");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_owned)
        .collect()
}

#[cfg(unix)]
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
    home: PathBuf,
    app_dir: PathBuf,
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
    let user = if local_e2e() {
        local_user()
    } else {
        "alice".to_owned()
    };
    let mut entry = serde_json::json!({
        "label": "e2e",
        "host": "127.0.0.1",
        "port": proxy.port,
        "user": user,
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
    let mut args = vec![format!("--e2e={scenario}"), format!("--e2e-entry={entry}")];
    args.extend(check_args.iter().cloned());
    run_prepared(name, "shell/E2eCheck.qml", &config, &args)
}

/// Starts `check` with `config.yaml` = `config` and `args` in a private HOME/runtime/cache.
fn run_prepared(name: &str, check: &str, config: &str, args: &[String]) -> Run {
    run_prepared_with_tick(name, check, config, args, |_| {})
}

fn run_prepared_with_tick(
    name: &str,
    check: &str,
    config: &str,
    args: &[String],
    tick: impl FnMut(&str),
) -> Run {
    require_server();
    // A short private runtime dir (the ControlMaster sockets live there; sun_path is 108 bytes).
    let runtime = std::env::temp_dir().join(format!("tge2e-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&runtime);
    fs::create_dir_all(&runtime).expect("runtime dir");
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(&runtime).expect("meta").permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o700);
        fs::set_permissions(&runtime, perms).expect("chmod runtime");
    }
    let home =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("termigator-e2e-{name}-home"));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).expect("home");
    let cache_home = home.join(".cache");
    let mut all = vec![format!("--smoke-check={check}")];
    all.extend(args.iter().cloned());
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    let mut env = vec![
        ("XDG_RUNTIME_DIR", runtime.to_str().expect("utf-8")),
        ("HOME", home.to_str().expect("utf-8")),
        ("XDG_CACHE_HOME", cache_home.to_str().expect("utf-8")),
        ("SSH_AUTH_SOCK", ""),
    ];
    if args.iter().any(|a| a == "--e2e=footer_shell") {
        env.push(("TERMIGATOR_FOOTER_SHELL", "1"));
    }
    let mut app = common::launch_env(&format!("e2e-{name}"), config, &all, &env);
    let status = app.wait(180, tick);
    let log = app.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(log.contains("E2E_DONE"), "the check did not finish:\n{log}");
    // The ControlPersist master outlives the app by design; give everything else a moment.
    let deadline = Instant::now() + Duration::from_secs(5);
    while leftovers(&runtime).iter().any(|l| !l.contains("[mux]")) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(100));
    }
    let app_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("termigator-e2e-{name}"));
    Run {
        log,
        runtime,
        home,
        app_dir,
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        // End the ControlPersist master of this run, then its directory.
        for l in leftovers(&self.runtime) {
            if let Some(pid) = l.split_whitespace().next() {
                let _ = if cfg!(windows) {
                    Command::new("taskkill").args(["/f", "/pid", pid]).output()
                } else {
                    Command::new("kill").arg(pid).output()
                };
            }
        }
        let _ = fs::remove_dir_all(&self.runtime);
        let _ = fs::remove_dir_all(&self.home);
        let _ = fs::remove_dir_all(&self.app_dir);
    }
}

/// The logins through the proxy: one with ControlMaster; Windows has none, there a login is only
/// known to have happened.
fn assert_logins(proxy: &Proxy, expected: usize) {
    if cfg!(windows) {
        assert!(
            proxy.connections() >= expected,
            "no login through the proxy"
        );
    } else {
        assert_eq!(proxy.connections(), expected, "logins through the proxy");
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
    assert_logins(&proxy, 1);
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
    // Windows has no sshpass: the askpass helper answers there.
    if cfg!(windows) {
        return;
    }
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
    assert_logins(&proxy, 1);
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
    // Windows has no ControlMaster, so Files has no tab login to wait for.
    assert!(
        cfg!(windows) || run.log.contains("E2E_SAW_WAIT"),
        "Files never showed the wait (the login was not slow enough?):\n{}",
        run.log
    );
    assert_logins(&proxy, 1);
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
    // Windows has no ControlMaster, so Files has no tab login to wait for.
    assert!(
        cfg!(windows) || run.log.contains("E2E_SAW_WAIT"),
        "Files never showed the wait (the login was not slow enough?):\n{}",
        run.log
    );
    assert_logins(&proxy, 1);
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
    // Windows: the footer's own connection follows the listing; the app may quit before it starts.
    let most = if cfg!(windows) { 3 } else { 2 };
    assert!(
        (2..=most).contains(&proxy.connections()),
        "the tab and Files each log in: {}",
        proxy.connections()
    );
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
        "two_tabs_apart",
        &proxy,
        &[],
        "launch:\n  ssh_control_master: false\n",
    );
    assert!(proxy.connections() >= 2, "logins: {}", proxy.connections());
    assert_clean(&run);
}

/// The footer without a shared connection, as on Windows: two tabs, one of them moved to its own
/// window, share one extra login; closing both ends it, a new tab makes one of its own, and quitting
/// leaves no ssh.
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn the_footer_opens_one_connection_per_host() {
    let proxy = Proxy::start(Duration::from_millis(200));
    let run = run_with(
        "footer",
        "footer_shell",
        &proxy,
        &[],
        "  sidebar_keep_tab: true\nlaunch:\n  ssh_control_master: false\n",
    );
    assert_eq!(
        proxy.connections(),
        7,
        "two tabs, their footer and the Files panel's listing, then the same for one tab:\n{}",
        run.log
    );
    // Without a ControlPath in argv `leftovers` sees nothing: the proxy's port names the run.
    #[cfg(unix)]
    {
        let port = format!("ssh.*-p {} ", proxy.port);
        let left = Command::new("pgrep").args(["-af", &port]).output();
        let left = String::from_utf8_lossy(&left.expect("pgrep").stdout).into_owned();
        assert!(left.is_empty(), "ssh left after quit: {left}");
    }
    #[cfg(windows)]
    assert_clean(&run);
}

/// The system icon without a greeting to read it from: `~/.hushlogin` for this one login.
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn the_host_reports_its_system() {
    struct Hush;
    impl Drop for Hush {
        fn drop(&mut self) {
            remote_as("alice", "rm -f ~/.hushlogin");
        }
    }
    require_server();
    let proxy = Proxy::start(Duration::ZERO);
    remote_as("alice", "touch ~/.hushlogin");
    let _hush = Hush;
    let entry = format!(
        "connections:\n  - {{label: e2e, host: 127.0.0.1, port: {}, user: alice, identity_file: '{}', terminal: embedded, extra_ssh_args: '-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null'}}\n",
        proxy.port,
        key().display()
    );
    let run = run_with("system", "system", &proxy, &[], &entry);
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

/// The Files panel's actions one after another on the real server (`qml/shell/E2eCheck.qml`,
/// "tour"): columns, menus, bookmarks, folder operations, permissions, transfers in every
/// direction, both panes and Synchronize.
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn files_panel_tour_on_the_server() {
    let home = remote("echo $HOME").trim().to_owned();
    let root = format!("{home}/tour-{}", std::process::id());
    let _cleanup = RemoteCleanup(root.clone());
    remote(&format!(
        "set -e; rm -rf {root}; mkdir -p {root}/sub; printf a > {root}/a.txt; \\
         printf inner > {root}/sub/inner.txt; printf big > {root}/big.bin"
    ));
    let local = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("termigator-e2e-tour-local");
    let _ = fs::remove_dir_all(&local);
    for dir in ["updir", "dlmany/sub", "sync"] {
        fs::create_dir_all(local.join(dir)).expect("local dir");
    }
    for file in [
        "up1.txt",
        "up2.txt",
        "drop.txt",
        "side.txt",
        "updir/x.txt",
        "sync/s.txt",
    ] {
        fs::write(local.join(file), file).expect("local file");
    }
    let proxy = Proxy::start(Duration::from_millis(100));
    let run = run_with_args(
        "tour",
        "tour",
        &proxy,
        &[
            format!("--e2e-root={root}"),
            // Forward slashes: the check joins names and builds file URLs.
            format!(
                "--e2e-local={}",
                local.display().to_string().replace('\\', "/")
            ),
        ],
    );
    assert_eq!(
        remote(&format!(
            "cd {root}; stat -c %a a.txt; cat up1.txt up2.txt drop.txt side.txt updir/x.txt s.txt; \\
             echo; test ! -e newdir && test ! -e renamed && echo gone"
        )),
        "600\nup1.txtup2.txtdrop.txtside.txtupdir/x.txtsync/s.txt\ngone\n"
    );
    for (file, text) in [
        ("dl_a.txt", "a"),
        ("dlmany/a.txt", "a"),
        ("dlmany/sub/inner.txt", "inner"),
        ("dlmany/sub/a.txt", "a"),
        ("big.bin", "big"),
    ] {
        let got = fs::read_to_string(local.join(file)).expect(file);
        assert_eq!(got, text, "{file}");
    }
    assert_clean(&run);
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
    assert_logins(&proxy, 1);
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
    assert_logins(&proxy, 1);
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
    assert_logins(&proxy, 1);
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
    assert_logins(&proxy, 1);
    assert_clean(&run);
}

/// The stand-in for Docker of [`containers_are_listed_and_refreshed_over_one_login`].
struct DockerStub;

impl Drop for DockerStub {
    fn drop(&mut self) {
        let _ = Command::new("podman")
            .args(["exec", "-u", "root", CONTAINER, "rm", "-f"])
            .args(["/usr/local/bin/docker", "/tmp/tg-docker-asked"])
            .status();
    }
}

/// Containers appear under the host after its login with their states, and Refresh reads them
/// again: all over the tab's connection. The stub's `web` is up once, then exited with an error.
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn containers_are_listed_and_refreshed_over_one_login() {
    // The docker stub needs root in the container, which only podman on the host gives.
    if by_ssh() {
        eprintln!("skipped: the docker stub needs podman");
        return;
    }
    require_server();
    let _stub = DockerStub;
    remote_as(
        "root",
        r#"rm -f /tmp/tg-docker-asked
cat > /usr/local/bin/docker <<'EOF'
#!/bin/sh
[ "$1 $2" = "ps -a" ] || exit 1
web="Up 5 minutes"
[ -e /tmp/tg-docker-asked ] && web="Exited (1) 2 seconds ago"
: > /tmp/tg-docker-asked
printf 'TG-CTR\tdocker\t0123456789ab\tweb\t%s\n' "$web"
printf 'TG-CTR\tdocker\tba9876543210\told\tExited (0) 3 days ago\n'
EOF
chmod 755 /usr/local/bin/docker"#,
    );
    let proxy = Proxy::start(Duration::from_millis(100));
    let entry = serde_json::json!({
        "label": "e2e", "host": "127.0.0.1", "port": proxy.port, "user": "alice",
        "identity_file": key().to_string_lossy(), "terminal": "embedded",
        "extra_ssh_args": "-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null",
    });
    let run = run_prepared(
        "workloads",
        "shell/E2eCheck.qml",
        &format!(
            "window: {{confirm_close: false, width: 1000, height: 700}}\nconnections:\n- {entry}\n"
        ),
        &[
            "--e2e=workloads".to_owned(),
            format!("--e2e-entry={entry}"),
            "--e2e-states=web:running,old:stopped".to_owned(),
            "--e2e-then=web:bad,old:stopped".to_owned(),
        ],
    );
    assert_logins(&proxy, 1);
    assert_clean(&run);
}

/// Removes a test folder in the tg-e2e container however the test ends.
struct RemoteCleanup(String);

impl Drop for RemoteCleanup {
    fn drop(&mut self) {
        if by_ssh() {
            over_ssh("alice", &format!("rm -rf '{}'", self.0));
        } else if local_e2e() {
            let _ = fs::remove_dir_all(&self.0);
        } else {
            let _ = Command::new("podman")
                .args(["exec", "-u", "alice", CONTAINER, "rm", "-rf", &self.0])
                .status();
        }
    }
}

/// Runs `sh -c script` in the container as `user`; its stdout. No local fallback: the checks
/// using it need the container's password accounts.
fn remote_as(user: &str, script: &str) -> String {
    let out = if by_ssh() {
        over_ssh(user, script)
    } else {
        Command::new("podman")
            .args(["exec", "-u", user, CONTAINER, "sh", "-c", script])
            .output()
            .expect("podman exec")
    };
    assert!(out.status.success(), "{user}: {script}: {out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Removes a test folder owned by `user` in the tg-e2e container however the test ends.
struct UserCleanup {
    user: String,
    path: String,
}

impl Drop for UserCleanup {
    fn drop(&mut self) {
        if by_ssh() {
            over_ssh(&self.user, &format!("rm -rf '{}'", self.path));
        } else {
            let _ = Command::new("podman")
                .args(["exec", "-u", &self.user, CONTAINER, "rm", "-rf", &self.path])
                .status();
        }
    }
}

/// Config with two saved entries that reach the same sshd through two proxy ports, so the
/// Commander sees them as different hosts and routes host-to-host through the relay.
fn c4_config(port_a: u16, port_b: u16, user: &str) -> String {
    let key = key();
    let key = key.to_string_lossy();
    format!(
        "window:\n  confirm_close: false\n  confirm_close_tab: false\n  width: 1000\n  height: 700\n\
         launch:\n  ssh_control_master: false\n\
         connections:\n\
         - label: e2e-c4-a\n  host: 127.0.0.1\n  port: {port_a}\n  user: {user}\n  identity_file: '{key}'\n  terminal: embedded\n  extra_ssh_args: '-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null'\n\
         - label: e2e-c4-b\n  host: 127.0.0.1\n  port: {port_b}\n  user: {user}\n  identity_file: '{key}'\n  terminal: embedded\n  extra_ssh_args: '-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null'\n"
    )
}

fn assert_relay_empty(run: &Run) {
    let relay = run.home.join(".cache/termigator/relay");
    let left: Vec<_> = fs::read_dir(&relay)
        .unwrap_or_else(|e| panic!("relay dir {}: {e}", relay.display()))
        .filter_map(Result::ok)
        .map(|e| e.file_name())
        .collect();
    assert!(left.is_empty(), "relay leftovers: {left:?}");
}

/// No sftp resume batch file left in the app's private runtime directory.
fn assert_no_resume_batches(run: &Run) {
    let dir = run.runtime.join("termigator");
    if !dir.is_dir() {
        return;
    }
    let left: Vec<String> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("runtime dir {}: {e}", dir.display()))
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        left.iter().all(|n| !n.starts_with("termigator-resume-")),
        "sftp batch leftovers: {left:?}"
    );
}

/// C4 host-to-host on a real OpenSSH server: two saved entries for the same sshd through two
/// proxies (F5/F6 relay, file/folder clashes, folder with a symlink moved, 200 MB copy with
/// matching sha256) and the same saved entry on both sides (F5/F6 on the host).
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn commander_c4_host_to_host_and_same_host() {
    let home = remote("echo $HOME").trim().to_owned();
    let user = remote("id -un").trim().to_owned();
    let root = format!("{home}/c4-{}-main", std::process::id());
    let _cleanup = RemoteCleanup(root.clone());
    remote(&format!(
        "set -e\n\
         rm -rf {root}\n\
         mkdir -p {root}/a/linkdir {root}/a/clashdir {root}/b/clashdir {root}/same-src/samecopydir {root}/same-dst\n\
         printf 'copy-from-a' > {root}/a/copy.txt\n\
         printf 'move-from-a' > {root}/a/move.txt\n\
         printf 'left-clash' > {root}/a/clash.txt\n\
         printf 'right-clash' > {root}/b/clash.txt\n\
         printf 'new' > {root}/a/clashdir/new.txt\n\
         printf 'old' > {root}/b/clashdir/old.txt\n\
         printf 'inside' > {root}/a/linkdir/inside.txt\n\
         ln -s inside.txt {root}/a/linkdir/sym\n\
         dd if=/dev/urandom of={root}/a/big.bin bs=1M count=200 status=none\n\
         printf 'same-copy' > {root}/same-src/samecopy.txt\n\
         printf 'same-dir' > {root}/same-src/samecopydir/in.txt\n\
         printf 'same-move' > {root}/same-src/samemove.txt\n\
         touch -d '2020-01-02 03:04:05 UTC' {root}/same-src/samecopy.txt\n\
         chmod 640 {root}/same-src/samecopy.txt"
    ));
    let port_a = Proxy::start(Duration::from_millis(100));
    let port_b = Proxy::start(Duration::from_millis(100));
    let config = c4_config(port_a.port, port_b.port, &user);
    let args = vec!["--e2e=main".to_owned(), format!("--e2e-root={root}")];
    let run = run_prepared("c4main", "shell/E2eCommander.qml", &config, &args);
    let read = |path: &str| remote(&format!("cat {root}/{path}"));
    // F5 relay copy: both sides have the file.
    assert_eq!(read("a/copy.txt"), "copy-from-a");
    assert_eq!(read("b/copy.txt"), "copy-from-a");
    // F6 relay move: the source is gone and the target has the file.
    remote(&format!("test ! -e {root}/a/move.txt"));
    assert_eq!(read("b/move.txt"), "move-from-a");
    // F6 folder with a symlink: the copy arrives; the original folder and its link stay.
    remote(&format!(
        "test -f {root}/a/linkdir/inside.txt && test -L {root}/a/linkdir/sym && test \"$(readlink {root}/a/linkdir/sym)\" = inside.txt"
    ));
    assert_eq!(read("b/linkdir/inside.txt"), "inside");
    // File clash asked and was skipped; F5 folder clash was cancelled (copied nothing); F6
    // folder move Overwrite merged the target and removed the source on host A.
    assert_eq!(read("b/clash.txt"), "right-clash");
    assert_eq!(read("b/clashdir/old.txt"), "old");
    assert_eq!(read("b/clashdir/new.txt"), "new");
    remote(&format!(
        "test ! -e {root}/a/clashdir && test ! -e {root}/b/clashdir/clashdir"
    ));
    // 200 MB relay copy: same sha256 and size.
    let sums = remote(&format!("sha256sum {root}/a/big.bin {root}/b/big.bin"));
    let sums: Vec<&str> = sums
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    assert_eq!(sums.len(), 2, "sha256sum output: {sums:?}");
    assert_eq!(sums[0], sums[1], "big.bin sha256");
    assert_eq!(
        remote(&format!("stat -c %s {root}/b/big.bin")).trim(),
        "209715200"
    );
    // Same host F5: cp -R -p copied the file and folder, originals stay, mtime/mode preserved.
    assert_eq!(read("same-src/samecopy.txt"), "same-copy");
    assert_eq!(read("same-dst/samecopy.txt"), "same-copy");
    assert_eq!(read("same-dst/samecopydir/in.txt"), "same-dir");
    let stats = remote(&format!(
        "stat -c '%Y %a' {root}/same-src/samecopy.txt {root}/same-dst/samecopy.txt"
    ));
    let stats: Vec<&str> = stats.lines().collect();
    assert_eq!(stats.len(), 2, "stat output: {stats:?}");
    assert_eq!(stats[0], stats[1], "cp -R -p kept mtime and mode");
    // Same host F6: mv moved the file, source gone.
    remote(&format!("test ! -e {root}/same-src/samemove.txt"));
    assert_eq!(read("same-dst/samemove.txt"), "same-move");
    assert_relay_empty(&run);
    assert_clean(&run);
}

#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn commander_same_host_copy_stops_on_cancel_and_quit() {
    let home = remote("echo $HOME").trim().to_owned();
    let user = remote("id -un").trim().to_owned();
    for (name, master, quit, stdin_null) in [
        ("host-cm-cancel", true, false, false),
        ("host-cm-quit", true, true, false),
        ("host-no-cm-cancel", false, false, false),
        ("host-no-cm-quit", false, true, false),
        ("host-stdin-null", false, false, true),
    ] {
        let root = format!("{home}/c4-{}-{name}", std::process::id());
        let _cleanup = RemoteCleanup(root.clone());
        // cp of a regular file onto an existing FIFO waits for a reader.
        remote(&format!(
            "set -e; mkdir -p {root}/same-src {root}/same-dst {root}/browse; \
             printf first > {root}/same-src/first.txt; \
             truncate -s 64M {root}/same-src/large.bin; mkfifo {root}/same-dst/large.bin"
        ));
        let proxy = Proxy::start(Duration::from_millis(50));
        let mut config = c4_config(proxy.port, proxy.port, &user).replace(
            "ssh_control_master: false",
            &format!("ssh_control_master: {master}"),
        );
        if stdin_null {
            config = config.replace(
                "StrictHostKeyChecking=no",
                "StdinNull=yes -o StrictHostKeyChecking=no",
            );
        }
        let args = vec![
            "--e2e=host_cancel".to_owned(),
            format!("--e2e-root={root}"),
            format!("--e2e-quit={quit}"),
            format!("--e2e-stdin-null={stdin_null}"),
        ];
        let ssh = |script: &str| {
            Command::new("ssh")
                .args([
                    "-o",
                    "ControlMaster=no",
                    "-o",
                    "BatchMode=yes",
                    "-o",
                    "ConnectTimeout=3",
                    "-o",
                    "StrictHostKeyChecking=no",
                    "-o",
                    "UserKnownHostsFile=/dev/null",
                    "-p",
                    "22300",
                ])
                .arg("-i")
                .arg(key())
                .arg(format!("{user}@{}", server_host()))
                .arg(script)
                .output()
                .expect("ssh check")
        };
        let matching_cp = format!("pgrep -af '^cp -R -p -- {root}/same-src/large[.]bin '");
        let mut saw_cp = false;
        let run = run_prepared_with_tick(name, "shell/E2eCommander.qml", &config, &args, |log| {
            if !saw_cp && log.contains("E2E_HOST_BROWSING") {
                let out = ssh(&format!("{matching_cp} && touch {root}/browse/running"));
                assert!(
                    out.status.success(),
                    "{name}: no running cp while browsing: {out:?}\n{log}"
                );
                saw_cp = true;
            }
        });
        assert!(saw_cp, "{name}: never saw cp:\n{}", run.log);
        if stdin_null {
            let out = ssh(&format!(
                "pids=$({matching_cp} | cut -d ' ' -f1); if test -n \"$pids\"; then kill $pids; fi"
            ));
            assert!(
                out.status.success(),
                "could not clean up the unarmed host: {out:?}"
            );
        }
        let out = ssh(&format!(
            "for i in $(seq 100); do {matching_cp} >/dev/null; case $? in \
             1) exit 0;; 0) sleep 0.05;; *) exit 2;; esac; done; {matching_cp}; exit 1"
        ));
        assert!(
            out.status.success(),
            "{name}: cp left after cancel/quit: {out:?}\n{}",
            run.log
        );
        assert_eq!(remote(&format!("cat {root}/same-dst/first.txt")), "first");
        assert_eq!(
            leftovers(&run.runtime)
                .iter()
                .any(|line| line.contains("[mux]")),
            master && !cfg!(windows)
        );
        assert_clean(&run);
    }
}

/// C4 relay cancelled while running: a throttled 50 MB copy is cancelled in flight and the
/// private relay folder is empty afterwards.
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn commander_c4_relay_cancel_cleans_up() {
    let home = remote("echo $HOME").trim().to_owned();
    let user = remote("id -un").trim().to_owned();
    let root = format!("{home}/c4-{}-cancel", std::process::id());
    let _cleanup = RemoteCleanup(root.clone());
    remote(&format!(
        "set -e\n\
         rm -rf {root}\n\
         mkdir -p {root}/a {root}/b\n\
         dd if=/dev/urandom of={root}/a/cancel.bin bs=1M count=50 status=none"
    ));
    let port_a = Proxy::throttled(Duration::from_millis(100), Some(1024 * 1024));
    let port_b = Proxy::throttled(Duration::from_millis(100), Some(512 * 1024));
    let config = c4_config(port_a.port, port_b.port, &user);
    let args = vec!["--e2e=cancel".to_owned(), format!("--e2e-root={root}")];
    let run = run_prepared("c4cancel", "shell/E2eCommander.qml", &config, &args);
    assert!(
        run.log.contains("E2E_SAW_RUNNING"),
        "the relay job never ran:\n{}",
        run.log
    );
    assert!(run.log.contains("E2E_STEP cancelled"), "{}", run.log);
    assert_relay_empty(&run);
    assert_eq!(
        remote(&format!("stat -c %s {root}/a/cancel.bin")).trim(),
        "52428800"
    );
    assert_clean(&run);
}

/// Upload (scp), download (scp) and F6 moves cancelled while running on a real OpenSSH server:
/// the originals stay whole, the relay folder is empty, and no sftp resume batch is left.
#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn commander_scp_cancels_clean_up() {
    let home = remote("echo $HOME").trim().to_owned();
    let user = remote("id -un").trim().to_owned();
    let root = format!("{home}/c4-{}-cancel-scp", std::process::id());
    let _cleanup = RemoteCleanup(root.clone());
    remote(&format!(
        "set -e\n\
         rm -rf {root}\n\
         mkdir -p {root}/a {root}/b\n\
         dd if=/dev/zero of={root}/a/down.bin bs=1M count=20 status=none\n\
         dd if=/dev/zero of={root}/a/move.bin bs=1M count=20 status=none"
    ));
    let app_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("termigator-e2e-c4scp-files");
    let local = app_dir.join("local");
    let _ = fs::remove_dir_all(&app_dir);
    fs::create_dir_all(&local).expect("local dir");
    let up = vec![0u8; 20 * 1024 * 1024];
    fs::write(local.join("up.bin"), &up).expect("local up.bin");
    fs::write(local.join("upmove.bin"), &up).expect("local upmove.bin");
    let port_a = Proxy::throttled_both(
        Duration::from_millis(100),
        Some(1024 * 1024),
        Some(1024 * 1024),
    );
    let port_b = Proxy::start(Duration::from_millis(100));
    let config = c4_config(port_a.port, port_b.port, &user);
    let args = vec![
        "--e2e=cancel_scp".to_owned(),
        format!("--e2e-root={root}"),
        format!("--e2e-local={}", local.display()),
    ];
    let run = run_prepared("c4scp", "shell/E2eCommander.qml", &config, &args);
    for marker in [
        "E2E_SAW_RUNNING_UPLOAD",
        "E2E_SAW_RUNNING_DOWNLOAD",
        "E2E_SAW_RUNNING_UPMOVE",
        "E2E_SAW_RUNNING_MOVE",
    ] {
        assert!(run.log.contains(marker), "{marker} missing:\n{}", run.log);
    }
    // The cancelled upload and upload move kept their local originals whole.
    assert_eq!(fs::read(local.join("up.bin")).expect("up.bin"), up);
    assert_eq!(fs::read(local.join("upmove.bin")).expect("upmove.bin"), up);
    // The cancelled download and relay move kept their host originals whole.
    assert_eq!(
        remote(&format!("stat -c %s {root}/a/down.bin")).trim(),
        "20971520"
    );
    assert_eq!(
        remote(&format!("stat -c %s {root}/a/move.bin")).trim(),
        "20971520"
    );
    // The relay move never reached host B and left no relay folder or batch file behind.
    remote(&format!("test ! -e {root}/b/move.bin"));
    assert_relay_empty(&run);
    assert_no_resume_batches(&run);
    assert_clean(&run);
    let _ = fs::remove_dir_all(&app_dir);
}

/// Two saved entries with passwords (sshpass) for two different users: host-to-host relay copy
/// and file clashes during the relay (Skip keeps the target, Overwrite replaces it).
fn c5_config(port_a: u16, port_b: u16) -> String {
    let entry = |label: &str, port: u16, user: &str, password: &str| {
        format!(
            "- label: {label}\n  host: 127.0.0.1\n  port: {port}\n  user: {user}\n  password: {password}\n  identity_file: ''\n  terminal: embedded\n  extra_ssh_args: '-o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o PubkeyAuthentication=no -o IdentitiesOnly=yes'\n"
        )
    };
    format!(
        "window:\n  confirm_close: false\n  confirm_close_tab: false\n  width: 1000\n  height: 700\n\
         launch:\n  ssh_control_master: false\n\
         connections:\n{}{}",
        entry("e2e-c5-a", port_a, "bob", "bob-pw"),
        entry("e2e-c5-b", port_b, "carol", "carol-pw")
    )
}

#[test]
#[ignore = "needs the tg-e2e server: scripts/e2e-sshd.sh"]
fn commander_password_relay_two_users_and_clash() {
    require_sshpass();
    if local_e2e() {
        eprintln!("skipped: needs the tg-e2e container with the bob and carol password accounts");
        return;
    }
    let home_a = remote_as("bob", "echo $HOME").trim().to_owned();
    let home_b = remote_as("carol", "echo $HOME").trim().to_owned();
    let root_a = format!("{home_a}/c5-{}-a", std::process::id());
    let root_b = format!("{home_b}/c5-{}-b", std::process::id());
    let _cleanup_a = UserCleanup {
        user: "bob".to_owned(),
        path: root_a.clone(),
    };
    let _cleanup_b = UserCleanup {
        user: "carol".to_owned(),
        path: root_b.clone(),
    };
    remote_as(
        "bob",
        &format!(
            "set -e\n\
             rm -rf {root_a}\n\
             mkdir -p {root_a}\n\
             printf 'pw-copy' > {root_a}/copy.txt\n\
             printf 'bob-skip' > {root_a}/clash_skip.txt\n\
             printf 'bob-over' > {root_a}/clash_over.txt"
        ),
    );
    remote_as(
        "carol",
        &format!(
            "set -e\n\
             rm -rf {root_b}\n\
             mkdir -p {root_b}\n\
             printf 'carol-old-skip' > {root_b}/clash_skip.txt\n\
             printf 'carol-old-over' > {root_b}/clash_over.txt"
        ),
    );
    let port_a = Proxy::start(Duration::from_millis(100));
    let port_b = Proxy::start(Duration::from_millis(100));
    let config = c5_config(port_a.port, port_b.port);
    let args = vec![
        "--e2e=password_relay".to_owned(),
        format!("--e2e-src={root_a}"),
        format!("--e2e-dst={root_b}"),
    ];
    let run = run_prepared("c5pw", "shell/E2eCommander.qml", &config, &args);
    assert!(
        !run.log.contains("bob-pw") && !run.log.contains("carol-pw"),
        "a saved password reached the app's output:\n{}",
        run.log
    );
    // Relay copy across two different password users.
    assert_eq!(
        remote_as("bob", &format!("cat {root_a}/copy.txt")),
        "pw-copy"
    );
    assert_eq!(
        remote_as("carol", &format!("cat {root_b}/copy.txt")),
        "pw-copy"
    );
    // Clash during the relay: Skip kept the target, Overwrite replaced it; sources stayed.
    assert_eq!(
        remote_as("bob", &format!("cat {root_a}/clash_skip.txt")),
        "bob-skip"
    );
    assert_eq!(
        remote_as("carol", &format!("cat {root_b}/clash_skip.txt")),
        "carol-old-skip"
    );
    assert_eq!(
        remote_as("bob", &format!("cat {root_a}/clash_over.txt")),
        "bob-over"
    );
    assert_eq!(
        remote_as("carol", &format!("cat {root_b}/clash_over.txt")),
        "bob-over"
    );
    assert_relay_empty(&run);
    assert_no_resume_batches(&run);
    assert_clean(&run);
}
