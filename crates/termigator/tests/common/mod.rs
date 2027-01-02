//! Launcher shared by the offscreen checks: the real binary in smoke-test mode
//! (`TERMIGATOR_SMOKE_TEST`) with a private config dir and control socket. `tests/smoke.rs` runs the
//! shell's `SmokeCheck.qml`; an area's test passes `--smoke-check=<area>/<File>.qml` so the window
//! runs that file from `qml/` instead (same `required property var shell`), and uses
//! [`run_check`] when the check quits by itself.

#![allow(dead_code)] // each test binary uses its own part

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// An executable script at `path`, created without this process ever holding a write descriptor
/// to it: `fs::write` + `chmod` on the script leaves a window in which a sibling thread's
/// `fork()` child inherits the descriptor and an `execve` of the script fails with ETXTBSY. The
/// body goes to a plain file and a child process (`install`) makes the executable inode.
pub fn write_executable(path: &std::path::Path, body: &str) {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let tmp = path.with_extension(format!(
        "tmp{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&tmp, body).expect("write script body");
    let out = Command::new("install")
        .args(["-m", "755"])
        .arg(&tmp)
        .arg(path)
        .output()
        .expect("run install");
    let _ = fs::remove_file(&tmp);
    assert!(
        out.status.success(),
        "install {path:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Prepends fixture programs without assuming a platform's PATH separator.
pub fn prepend_path(dirs: &[&Path]) -> std::ffi::OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::join_paths(
        dirs.iter()
            .map(|p| std::borrow::Cow::Borrowed(p.as_os_str()))
            .chain(
                std::env::split_paths(&path).map(|p| std::borrow::Cow::Owned(p.into_os_string())),
            ),
    )
    .expect("test PATH")
}

pub fn build_windows_ssh(bin: &Path) {
    fs::create_dir_all(bin).expect("stub bin directory");
    let mut rustc = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()));
    if let Some(linker) = std::env::var_os("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER") {
        rustc
            .arg("-C")
            .arg(format!("linker={}", linker.to_string_lossy()));
    }
    let out = rustc
        .args(["--edition=2024", "-o"])
        .arg(bin.join("ssh.exe"))
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common/ssh_stub.rs"))
        .output()
        .expect("run rustc for the SSH fixture");
    assert!(
        out.status.success(),
        "build ssh.exe: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A fake SSH client for tunnels: record each invocation, then fail or wait to be stopped.
pub fn tunnel_ssh_stub(dir: &Path) -> PathBuf {
    let (bin, pids, args) = (dir.join("bin"), dir.join("pids"), dir.join("args"));
    for subdir in [&bin, &pids, &args] {
        fs::create_dir_all(subdir).expect("SSH fixture directory");
    }
    if cfg!(windows) {
        build_windows_ssh(&bin);
    } else {
        let script = format!(
            "#!/bin/sh\n\
             echo $$ > '{pids}'/$$\n\
             printf '%s\\n' \"$@\" > '{args}'/$$\n\
             case \"$*\" in '-O check '*) echo 'Control socket connect(x): No such file or directory' >&2; exit 255;; esac\n\
             case \"$*\" in *fail:1*) echo 'Could not request local forwarding.' >&2; exit 255;; esac\n\
             exec sleep 60\n",
            pids = pids.display(),
            args = args.display()
        );
        write_executable(&bin.join("ssh"), &script);
    }
    bin
}

/// Git for Windows, not the WSL bash on PATH. The test can also use a nonstandard installation.
pub fn git_bash() -> Option<PathBuf> {
    let git = std::env::var_os("TERMIGATOR_TEST_GIT_DIR").map_or_else(
        || {
            let root =
                std::env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into());
            PathBuf::from(root).join("Git")
        },
        PathBuf::from,
    );
    let bash = git.join("bin/bash.exe");
    if bash.is_file() {
        Some(bash)
    } else {
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr(),
            "Skipping {}: Git for Windows bash.exe not found at {}",
            std::thread::current().name().unwrap_or("smoke test"),
            bash.display()
        );
        None
    }
}

pub fn git_bash_path(bash: &Path, stub_bin: Option<&Path>) -> std::ffi::OsString {
    let git = bash.parent().and_then(Path::parent).expect("Git directory");
    let tools = git.join("usr/bin");
    match stub_bin {
        Some(bin) => prepend_path(&[bin, &tools]),
        None => prepend_path(&[&tools]),
    }
}

pub struct Launched {
    pub child: Child,
    pub config: PathBuf,
    pub socket: PathBuf,
    pub shot: PathBuf,
    pub log_path: PathBuf,
}

/// A panic in `wait()`/`log()` must not leave termigator running as an orphan.
impl Drop for Launched {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The lines of a smoke's stderr that are a JavaScript error in *our* QML: a handler that threw
/// stops halfway and the check can still quit with 0, so a passing exit status alone lies.
/// KDE's style QML (`org/kde/desktop`), binding-loop warnings and Qt's harmless chatter are not
/// ours; a stack overflow is always ours, wherever it is reported.
pub fn qml_errors(log: &str) -> Vec<&str> {
    const JS_ERRORS: [&str; 5] = [
        "RangeError",
        "TypeError",
        "ReferenceError",
        "SyntaxError",
        "Maximum call stack size exceeded",
    ];
    log.lines()
        .filter(|line| {
            // An overflow reported from KDE's style still comes from our recursion (it was
            // `org/kde/desktop/SplitView.qml` in the pane rebuild loop).
            if line.contains("Maximum call stack size exceeded") {
                return true;
            }
            if line.contains("org/kde/desktop")
                || line.contains("Binding loop detected")
                || line.contains("propagateSizeHints")
                || line.contains("qt.qml.propertyCache")
            {
                return false;
            }
            line.contains("qrc:/qt/qml/Termigator/")
                && (line.contains("Unable to assign [undefined]")
                    || JS_ERRORS.iter().any(|error| line.contains(error))
                    || (line.contains("Error:")
                        && (line.contains("Cannot ")
                            || line.contains("is not defined")
                            || line.contains("is not a function"))))
        })
        .collect()
}

/// A smoke's stderr. Lossy: on Windows Qt writes it in the system's code page, and one "…" printed
/// by a check used to make the whole log, its errors too, read as empty.
pub fn read_log(path: &Path) -> String {
    String::from_utf8_lossy(&fs::read(path).unwrap_or_default()).into_owned()
}

impl Launched {
    /// The smoke's stderr; panics when it holds a JavaScript error from our QML, listing both the
    /// offending lines and the whole log.
    pub fn log(&self) -> String {
        let log = read_log(&self.log_path);
        let errors = qml_errors(&log);
        assert!(
            errors.is_empty(),
            "JavaScript error(s) in the app's QML:\n{}\n\nstderr:\n{log}",
            errors.join("\n")
        );
        log
    }

    /// Waits up to `secs` for the process to quit; `tick` runs every 100 ms with the log so far.
    pub fn wait(&mut self, secs: u64, mut tick: impl FnMut(&str)) -> ExitStatus {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            if let Some(status) = self.child.try_wait().expect("wait for termigator") {
                return status;
            }
            if Instant::now() > deadline {
                panic!(
                    "termigator did not quit within {secs} s in smoke-test mode, stderr:\n{}",
                    self.log()
                );
            }
            tick(&self.log());
            thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Starts termigator offscreen with `config.yaml` = `config_yaml` in a fresh dir named `name`.
pub fn launch(name: &str, config_yaml: &str, args: &[&str]) -> Launched {
    launch_env(name, config_yaml, args, &[])
}

/// [`launch`] with extra environment variables for the process (e.g. a stub `ssh` first in `PATH`).
pub fn launch_env(name: &str, config_yaml: &str, args: &[&str], env: &[(&str, &str)]) -> Launched {
    launch_files(name, &[("config.yaml", config_yaml)], args, env)
}

/// Whether the smokes run in another interface style than the default (see [`in_style`]).
#[allow(dead_code)] // not every test file asks
pub fn styled() -> bool {
    std::env::var_os("TERMIGATOR_SMOKE_STYLE").is_some_and(|v| !v.is_empty())
}

/// TERMIGATOR_SMOKE_STYLE=<style>: the smokes with that interface style wherever a config names none
/// (by hand: `TERMIGATOR_SMOKE_STYLE=Termigator.Style cargo test ...`).
#[allow(dead_code)] // files_smoke.rs starts the binary itself
pub fn in_style(yaml: &str) -> String {
    let style = std::env::var("TERMIGATOR_SMOKE_STYLE").unwrap_or_default();
    if style.is_empty() || yaml.contains("quick_style") {
        return yaml.to_owned();
    }
    let line = format!("quick_style: {style}");
    if yaml.contains("window: {") {
        yaml.replacen("window: {", &format!("window: {{{line}, "), 1)
    } else if yaml.contains("window:\n") {
        yaml.replacen("window:\n", &format!("window:\n  {line}\n"), 1)
    } else {
        let rest = if yaml.trim() == "{}" { "" } else { yaml };
        format!("window: {{{line}}}\n{rest}")
    }
}

/// [`launch_env`] with any files in the config dir (`config.yaml`, `session.yaml`, …).
pub fn launch_files(
    name: &str,
    files: &[(&str, &str)],
    args: &[&str],
    env: &[(&str, &str)],
) -> Launched {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("termigator-{name}"));
    let _ = fs::remove_dir_all(&dir);
    let config = dir.join("config");
    fs::create_dir_all(&config).expect("config dir");
    for (file, text) in files {
        let text = if *file == "config.yaml" {
            in_style(text)
        } else {
            text.to_string()
        };
        fs::write(config.join(file), text).expect("config file");
    }
    // A Unix socket path must fit in sun_path (108 bytes); the target dir may be deeper.
    let socket =
        std::env::temp_dir().join(format!("termigator-{name}-{}.sock", std::process::id()));
    let shot = dir.join("shot.png");
    let log_path = dir.join("stderr.log");
    let child = Command::new(env!("CARGO_BIN_EXE_termigator"))
        .args(args)
        .env("QT_QPA_PLATFORM", "offscreen")
        .env("QT_QPA_PLATFORMTHEME", "") // the smokes assume the plain Qt theme, not the developer's KDE one
        .env("QT_QUICK_BACKEND", "software")
        // Qt logs to journald when stderr is not a terminal; the check reads stderr.
        .env("QT_FORCE_STDERR_LOGGING", "1")
        .env("TERMIGATOR_SMOKE_TEST", &shot)
        .env("TERMIGATOR_CONFIG_DIR", &config)
        .env("TERMIGATOR_CONTROL_SOCKET", &socket)
        .envs(env.iter().copied())
        .stdout(Stdio::null())
        .stderr(File::create(&log_path).expect("create smoke log"))
        .spawn()
        .expect("spawn termigator");
    Launched {
        child,
        config,
        socket,
        shot,
        log_path,
    }
}

/// Runs `qml/<check>` (e.g. `"sidebar/SidebarSmoke.qml"`), which must end with `Qt.exit(0)`
/// (`Qt.exit(1)` after a `console.error` on failure). Returns the stderr log; panics on failure.
pub fn run_check(name: &str, config_yaml: &str, check: &str) -> String {
    let mut run = launch(name, config_yaml, &[&format!("--smoke-check={check}")]);
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    log
}

/// `QT_QPA_PLATFORM` for offscreen with Qt's offscreen config `json` (e.g. its screens), written
/// to the target dir as `file`.
pub fn offscreen_config(file: &str, json: &str) -> String {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(file);
    fs::write(&path, json).expect("offscreen config");
    let path = path.display().to_string();
    // shortcut: on Windows the drive is dropped (its ':' would split the platform spec), so the
    // test must run from the target dir's drive; pass a relative path if that ever differs.
    let path = match path.split_once(':') {
        Some((_, rest)) if cfg!(windows) => rest,
        _ => &path,
    };
    format!("offscreen:configfile={path}")
}
