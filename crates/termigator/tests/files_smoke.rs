//! `qml/files/FilesSmoke.qml` offscreen, against a "remote host" that is this machine. A
//! stand-in `ssh` first in PATH runs the remote command (or sftp-server for scp's `-s`), so the
//! real ssh / scp / sftp argv of the Files panel run end to end: listing, sorting, uploads and
//! downloads with clashes, mkdir / rename / delete / chmod, edit in place, the transfer queue
//! (cancel, resume with sftp, retry, two at a time), drag and drop entry points, bookmarks,
//! follow, two panes, Synchronize, a Files tab and the host menu's one-shot scp. This side builds
//! the folders the check works on and then looks at the disk.
//! On Windows the "remote host" is Git for Windows' bash and sftp-server, reached through
//! copies of the system's scp / sftp; what NTFS cannot do (modes, symlinks, newlines in names)
//! is left out there.

mod common;

use std::fs::{self, File};
#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use termigator_core::config::doc::{self, Value};
use termigator_core::config::model::value_str;

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

// Where the distributions put OpenSSH's sftp-server: Arch, Debian / Ubuntu, Fedora.
const SFTP_SERVERS: [&str; 3] = [
    "/usr/lib/ssh/sftp-server",
    "/usr/lib/openssh/sftp-server",
    "/usr/libexec/openssh/sftp-server",
];

fn script(path: &Path, text: &str) {
    common::write_executable(path, text);
}

fn pseudo_random(n: usize) -> Vec<u8> {
    let mut x: u32 = 0x1234_5678;
    (0..n)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            x.to_be_bytes()[0]
        })
        .collect()
}

fn write(path: impl AsRef<Path>, data: impl AsRef<[u8]>) {
    let path = path.as_ref();
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(path, data).expect("write");
}

/// A missing program skips the smoke, except under `TERMIGATOR_REQUIRE_LIVE` (CI): then it fails,
/// so a green run never hides an unchecked Files panel.
fn skip(why: &str) {
    assert!(
        std::env::var_os("TERMIGATOR_REQUIRE_LIVE").is_none_or(|v| v.is_empty()),
        "{why} (TERMIGATOR_REQUIRE_LIVE is set, so this is a failure)"
    );
    eprintln!("{why}");
}

#[test]
fn files_panel_runs_offscreen_against_a_local_host() {
    let windows = cfg!(windows);
    let git_bash = if windows {
        let Some(bash) = common::git_bash() else {
            skip("skipped: needs Git for Windows");
            return;
        };
        Some(bash)
    } else {
        None
    };
    let (scp, sftp) = if windows {
        Default::default()
    } else {
        let (Some(scp), Some(sftp)) = (which("scp"), which("sftp")) else {
            skip("skipped: needs scp and sftp");
            return;
        };
        (scp, sftp)
    };
    let sftp_server = if windows {
        "/usr/lib/ssh/sftp-server" // inside Git Bash
    } else {
        let Some(found) = SFTP_SERVERS.into_iter().find(|p| Path::new(p).is_file()) else {
            skip(&format!(
                "skipped: needs sftp-server (one of {SFTP_SERVERS:?})"
            ));
            return;
        };
        found
    };
    let root = !windows
        && Command::new("id")
            .arg("-u")
            .output()
            .ok()
            .is_some_and(|o| o.stdout == b"0\n");
    // A read-only folder does not stop root (CI runs as root): then the app runs as nobody, in
    // a tree nobody owns.
    if root && which("setpriv").is_none() {
        skip("skipped: running as root without setpriv");
        return;
    }
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("termigator-u9-files");
    // An interrupted run can leave ro/ read-only, which would make remove_dir_all fail.
    #[cfg(unix)]
    let _ = fs::set_permissions(dir.join("remote/ro"), fs::Permissions::from_mode(0o755));
    let _ = fs::remove_dir_all(&dir);
    // The "remote" paths, as the stand-in host's shell writes them.
    let stem = format!("{}/", posix(&dir));
    let (remote, local, bin) = (dir.join("remote"), dir.join("local"), dir.join("bin"));
    fs::create_dir_all(&bin).expect("bin");

    // The stand-in ssh: the remote command runs here; scp / sftp ask for the sftp subsystem with
    // `-s`, which waits 3 s while a remote file called SLOW exists (the check makes it), with the
    // first megabyte of big.bin already here: the download the check interrupts.
    // Git Bash needs no execute bit: a file with a `#!` line is a program there.
    let script = |path: &Path, text: &str| {
        if windows {
            write(path, text);
        } else {
            script(path, text);
        }
    };
    // On Windows there is no sshpass: ssh asks the askpass helper (the program itself).
    let password = if windows {
        "$([ -z \"$SSH_ASKPASS\" ] || \"$SSH_ASKPASS\" \"u@locked's password: \" </dev/null)"
    } else {
        "$SSHPASS"
    };
    let ssh = format!(
        "sub=\nfor a in \"$@\"; do last=\"$a\"; [ \"$a\" = -s ] && sub=1; done\n\
             case \"$*\" in *u@asu*) [ -n \"$sub\" ] && {{ echo 'asu: subsystem request failed' >&2; exit 1; }};; esac\n\
             case \"$*\" in *-tt*u@asu*) echo 'Authorized users only.' >&2; sleep 2;; esac\n\
             case \"$*\" in *u@locked*) [ \"{password}\" = open-sesame ] || {{ echo 'u@locked: Permission denied (publickey,password).' >&2; exit 255; }};; esac\n\
             if [ -n \"$sub\" ]; then\n  [ -e '{stem}remote/SLOW' ] && {{ [ -e '{stem}local/resume/big.bin' ] || head -c 1048576 '{stem}remote/big.bin' >'{stem}local/resume/big.bin'; sleep 3; }}\n  exec {sftp_server}\nfi\n\
             case \"$last\" in 'stat -L -c '*'/edit-conflict/conflict.txt')\n\
                 sh -c \"$last\" || exit $?\n\
                 : > '{stem}edit-base-read'\n\
                 exit 0;; esac\n\
             exec sh -c \"$last\"\n"
    );
    if windows {
        // ssh.exe is the shared stand-in that runs this shell function; scp and sftp are the
        // system's own, which take the ssh.exe beside them. The bin folder goes first again:
        // Git Bash puts its own tools before it.
        common::build_windows_ssh(&bin);
        let openssh = PathBuf::from(std::env::var_os("SystemRoot").expect("SystemRoot"))
            .join("System32/OpenSSH");
        for file in fs::read_dir(openssh).expect("Windows OpenSSH") {
            let file = file.expect("entry").path();
            let name = file
                .file_name()
                .expect("name")
                .to_string_lossy()
                .into_owned();
            if name == "scp.exe" || name == "sftp.exe" || name.ends_with(".dll") {
                fs::copy(&file, bin.join(name)).expect("copy OpenSSH");
            }
        }
        write(
            bin.join("fn.sh"),
            format!(
                "ssh() {{\nexport PATH='{}':\"$PATH\"\n{ssh}}}\n",
                posix(&bin)
            ),
        );
    } else {
        script(&bin.join("ssh"), &format!("#!/bin/sh\n{ssh}"));
        // sshpass only has to hand the command on: the stand-in ssh reads $SSHPASS itself.
        script(&bin.join("sshpass"), "#!/bin/sh\nshift\nexec \"$@\"\n");
    }
    script(
        &bin.join("podman"),
        &format!(
            "#!/bin/sh\n[ \"$1\" = exec ] || exit 125\nshift\ncase \"$1\" in -i|-it) shift;; esac\n\
             [ \"$1\" = 0123456789ab ] || exit 125\nshift\ncd -- '{stem}container' || exit 125\n\
             case \"$*\" in */container/slow*) sleep 0.4;; esac\nexec \"$@\"\n"
        ),
    );
    // The "host's" processes for the terminal-user probe: `sudo su func` below the shell a tab
    // reported (PID 4242), with sudo's own pty (use_pty) in between.
    script(
        &bin.join("ps"),
        "#!/bin/sh\nprintf '%s\\n' '4242 1 Ss tester sh' '4243 4242 S tester bash' \
         '4244 4243 S+ root sudo' '4245 4244 Ss root sudo' '4246 4245 S root su' '4247 4246 S+ func bash'\n",
    );
    // scp and sftp start /usr/bin/ssh, not the one in PATH: `-S` points them at the stand-in.
    for (name, real) in [("scp", &scp), ("sftp", &sftp)]
        .into_iter()
        .filter(|_| !windows)
    {
        script(
            &bin.join(name),
            &format!(
                "#!/bin/sh\nexec {} -S {}/ssh \"$@\"\n",
                real.display(),
                bin.display()
            ),
        );
    }
    // The "editor" of Edit: appends a line to the working copy it is given. Later the
    // server copy changes behind its back, then it saves again — that save must ask first.
    // For conflict.txt, wait for the SSH stub to read the original fingerprint before changing it.
    script(
        &bin.join("edit"),
        &format!(
            "#!/bin/sh\n\
             case \"$1\" in *conflict.txt)\n\
                 for i in $(seq 1 200); do [ -e '{stem}edit-base-read' ] && break; sleep .05; done\n\
                 [ -e '{stem}edit-base-read' ] || exit 1\n\
                 echo CHANGED-ON-SERVER >> '{stem}edit-conflict/conflict.txt'\n\
                 echo APPROVED >> \"$1\"\n\
                 exit 0;;\n\
             esac\n\
             echo EDITED >> \"$1\"\n\
             case \"$1\" in *a.txt) ;; *) exit 0;; esac\n\
             (for i in $(seq 1 200); do grep -q EDITED '{server}' && break; sleep .1; done; sleep 3; \
              echo SERVER >> '{server}'; sleep 2; echo SECOND >> \"$1\") >/dev/null 2>&1 &\n",
            server = posix(&remote.join("a.txt"))
        ),
    );

    let big = pseudo_random(3 * 1024 * 1024);
    write(remote.join("a.txt"), "alpha\n");
    write(dir.join("container/sub/guest.txt"), "from the container");
    #[cfg(unix)]
    symlink("guest.txt", dir.join("container/sub/guest-link")).expect("container link");
    write(dir.join("container/slow/late.txt"), "late listing");
    write(remote.join("big.bin"), &big);
    write(remote.join(".hidden"), "h");
    write(remote.join("sub/in.txt"), "inner");
    fs::create_dir_all(remote.join("ro")).expect("ro");
    #[cfg(unix)]
    {
        write(remote.join("sub/odd\n!touch PWNED"), "odd");
        symlink("a.txt", remote.join("link")).expect("link");
        fs::set_permissions(remote.join("ro"), fs::Permissions::from_mode(0o555))
            .expect("chmod ro");
    }
    // Windows: a plain file of the same name, so the rows stay the same.
    if windows {
        write(remote.join("link"), "alpha\n");
    }
    write(dir.join("syncr/r_only.txt"), "from the server");
    write(dir.join("syncr/common.txt"), "same");
    let old = dir.join("syncr/replace.txt");
    write(&old, "older remote content");
    fs::File::options()
        .write(true)
        .open(old)
        .expect("open old sync file")
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(86_400))
        .expect("set old sync timestamp");

    write(local.join("up1.txt"), "one\n");
    write(local.join("up2.txt"), "two\n");
    write(local.join("a.txt"), "LOCAL\n");
    write(local.join("in.txt"), "LOCAL_IN\n"); // clashes with sub/in.txt
    write(local.join("SLOW"), "x");
    write(local.join("lfolder/f1.txt"), "f1");
    write(local.join("lfolder/deep/f2.txt"), "f2");
    // Enough rows for the local pane's wheel check.
    for i in 0..60 {
        write(local.join(format!("many/f{i:02}.txt")), "x");
    }
    for n in 1..=4 {
        write(local.join(format!("bulk{n}.bin")), pseudo_random(64 * 1024));
    }
    fs::create_dir_all(local.join("resume")).expect("resume");
    fs::create_dir_all(local.join("dlmany")).expect("dlmany");
    write(dir.join("syncl/l_only.txt"), "from here");
    write(dir.join("syncl/common.txt"), "same");
    write(dir.join("syncl/sub/deep.txt"), "deep");
    write(dir.join("syncl/unchecked.txt"), "not selected");
    write(dir.join("syncl/replace.txt"), "new local content");
    write(dir.join("edit-conflict/conflict.txt"), "before\n");

    let editor = match &git_bash {
        // YAML in single quotes, and inside it the command quoted for the program's splitter.
        Some(bash) => format!(
            "'\"{}\" \"{}\"'",
            bash.display().to_string().replace('\\', "/"),
            bin.join("edit").display().to_string().replace('\\', "/")
        ),
        None => format!("{}/edit", bin.display()),
    };
    let config = dir.join("config");
    fs::create_dir_all(&config).expect("config dir");
    fs::write(
        config.join("config.yaml"),
        common::in_style(&format!(
            "window:\n  confirm_close: false\n  confirm_close_tab: false\n  width: 1100\n  height: 800\n\
             launch:\n  editor: {editor}\n\
             connections:\n- {{label: box, host: h, user: u}}\n- {{label: locked, host: locked, user: u}}\n",
        )),
    )
    .expect("config.yaml");
    let socket = std::env::temp_dir().join(format!("termigator-u9-{}.sock", std::process::id()));
    let log_path = dir.join("stderr.log");
    let path = match &git_bash {
        Some(bash) => common::git_bash_path(bash, Some(&bin)),
        None => common::prepend_path(&[&bin]),
    };
    let mut command = if root {
        let owned = Command::new("chown")
            .args(["-R", "nobody:nobody"])
            .arg(&dir)
            .status()
            .expect("chown");
        assert!(owned.success(), "chown -R nobody {}", dir.display());
        let mut c = Command::new("setpriv");
        c.args(["--reuid=nobody", "--regid=nobody", "--clear-groups", "--"])
            .arg(env!("CARGO_BIN_EXE_termigator"))
            .env("HOME", &dir);
        c
    } else {
        Command::new(env!("CARGO_BIN_EXE_termigator"))
    };
    if let Some(bash) = &git_bash {
        command
            .env("TERMIGATOR_TEST_SSH_BASH", bash)
            .env("BASH_ENV", bin.join("fn.sh"));
    }
    let mut child = command
        .arg("--smoke-check=files/FilesSmoke.qml")
        .current_dir(&dir) // an sftp batch line that ran a command would leave its file here
        .env("PATH", path)
        .env("QT_QPA_PLATFORM", "offscreen")
        .env("QT_QUICK_BACKEND", "software")
        .env("QT_FORCE_STDERR_LOGGING", "1")
        .env("TERMIGATOR_SMOKE_TEST", dir.join("shot.png"))
        .env("TERMIGATOR_CONFIG_DIR", &config)
        .env("TERMIGATOR_CONTROL_SOCKET", &socket)
        .env("XDG_CACHE_HOME", dir.join("cache"))
        // An editor inherits it; a Git Bash one waits forever on an SSH session's pipe.
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(File::create(&log_path).expect("log"))
        .spawn()
        .expect("spawn termigator");
    let deadline =
        std::time::Instant::now() + std::time::Duration::from_secs(if windows { 230 } else { 180 });
    let status = loop {
        if let Some(s) = child.try_wait().expect("wait") {
            break s;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            panic!(
                "termigator did not quit in time, stderr:\n{}",
                common::read_log(&log_path)
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    let log = common::read_log(&log_path);
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(
        log.contains("FILES_DONE"),
        "the check did not finish:\n{log}"
    );
    // This smoke starts the binary itself (it may run it as nobody), so it has to ask the shared
    // helper explicitly; the TabBar filter below stays for the style's own warning.
    let qml_errors = common::qml_errors(&log);
    assert!(
        qml_errors.is_empty(),
        "JavaScript error(s) in the app's QML:\n{}\n\nstderr:\n{log}",
        qml_errors.join("\n")
    );
    // The style's empty TabBar of a pane without tabs logs a TypeError at start (the panes and
    // the terminals show it too); anything else is ours.
    // Qt also says so when a model resets while the list is still building rows (the local pane
    // appearing): that line, and the Loader line just before it.
    let lines: Vec<&str> = log.lines().collect();
    let incubation =
        |l: Option<&&str>| l.is_some_and(|l| l.contains("destroyed during incubation"));
    let ours: Vec<&str> = lines
        .iter()
        .enumerate()
        .filter(|&(i, l)| {
            !l.contains("org/kde/desktop/TabBar.qml")
                && !l.contains("DelegateModel::cancel")
                && !incubation(Some(l))
                && !(l.contains("Cannot create delegate") && incubation(lines.get(i + 1)))
        })
        .map(|(_, l)| *l)
        .collect();
    for bad in ["TypeError", "ReferenceError", "qml/files/"] {
        assert!(
            !ours.iter().any(|l| l.contains(bad)),
            "{bad} in stderr:\n{log}"
        );
    }

    let text =
        |p: PathBuf| fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    // Uploads: new, overwriting, folder, dropped into a folder, the arrow of the local pane.
    assert_eq!(text(remote.join("up1.txt")), "one\n");
    assert_eq!(text(remote.join("lfolder/f1.txt")), "f1");
    assert_eq!(text(remote.join("lfolder/deep/f2.txt")), "f2");
    assert_eq!(text(remote.join("sub/up2.txt")), "two\n");
    assert_eq!(text(remote.join("sub/in.txt")), "inner"); // answered No, kept
    assert_eq!(text(remote.join("up2.txt")), "two\n");
    // The overwrite, then the edited save: the working copy got a line and went back.
    // The second save met a changed server copy and was answered No.
    assert_eq!(text(remote.join("a.txt")), "LOCAL\nEDITED\nSERVER\n");
    assert_eq!(
        text(dir.join("edit-conflict/conflict.txt")),
        "before\nAPPROVED\n"
    );
    assert_eq!(
        text(dir.join("container/sub/guest.txt")),
        "from the containerEDITED\n"
    );
    // Downloads.
    assert_eq!(text(local.join("dl_a.txt")), "LOCAL\n");
    assert_eq!(text(local.join("dlmany/sub/in.txt")), "inner");
    assert_eq!(fs::read(local.join("dlmany/big.bin")).expect("big"), big);
    assert_eq!(fs::read(local.join("big.bin")).expect("dropped big"), big);
    // Resumed with sftp reget from the first megabyte.
    assert_eq!(
        fs::read(local.join("resume/big.bin")).expect("resumed"),
        big
    );
    // The retried upload into a folder that was read-only at first.
    if !windows {
        assert_eq!(text(remote.join("ro/up2.txt")), "two\n");
    }
    // The name with a line break never reached the sftp batch file.
    assert!(!dir.join("PWNED").exists(), "an sftp batch line was run");
    assert!(!remote.join("PWNED").exists() && !local.join("PWNED").exists());
    // Synchronize (both ways): the new files crossed, with their times.
    assert_eq!(text(dir.join("syncr/l_only.txt")), "from here");
    assert_eq!(text(dir.join("syncr/sub/deep.txt")), "deep");
    assert_eq!(text(dir.join("syncl/r_only.txt")), "from the server");
    assert_eq!(text(dir.join("syncr/replace.txt")), "new local content");
    assert!(!dir.join("syncr/unchecked.txt").exists());
    let mtime = |p: PathBuf| fs::metadata(p).and_then(|m| m.modified()).expect("mtime");
    let (a, b) = (
        mtime(dir.join("syncl/l_only.txt")),
        mtime(dir.join("syncr/l_only.txt")),
    );
    let apart = a
        .duration_since(b)
        .or_else(|_| b.duration_since(a))
        .expect("diff");
    assert!(
        apart.as_secs() <= 2,
        "copies keep their modification time ({apart:?})"
    );
    // The one-shot scp of the host menu ran in a terminal tab.
    assert_eq!(text(remote.join("scp_up.txt")), "one\n");
    assert_eq!(text(local.join("scp_down.txt")), "one\n");
    assert_eq!(
        text(local.join("container-download.txt")),
        "from the container"
    );
    // No SLOW left behind, nothing deleted by accident.
    assert!(!remote.join("SLOW").exists(), "SLOW left");
    assert!(!remote.join("renamed").exists() && !remote.join("newdir").exists());
    assert!(remote.join("a.txt").exists() && remote.join("sub/in.txt").exists());

    // What the config remembers: bookmarks, the last folder, optional columns, two panes off.
    let saved = text(config.join("config.yaml"));
    assert!(!saved.contains("0123456789ab"), "container ID persisted");
    let cfg = doc::load(&saved).expect("saved yaml");
    let marks = cfg
        .get("files_bookmarks")
        .and_then(|s| s.get("u@h:22"))
        .expect("host state");
    let Some(Value::Seq(bookmarks)) = marks.get("bookmarks") else {
        panic!("no bookmarks:\n{saved}");
    };
    assert_eq!(
        bookmarks.iter().map(value_str).collect::<Vec<_>>(),
        [posix(&remote)]
    );
    assert!(marks.get("last").is_some(), "no last folder:\n{saved}");
    let launch = cfg.get("launch").expect("launch");
    let Some(Value::Seq(columns)) = launch.get("files_columns") else {
        panic!("no files_columns:\n{saved}");
    };
    assert_eq!(
        columns.iter().map(value_str).collect::<Vec<_>>(),
        ["permissions", "owner"]
    );
    assert_eq!(
        launch.get("files_two_pane_side").map(value_str).as_deref(),
        Some("False")
    );
    // Column widths dragged in the header are remembered next to files_columns (every width, Name
    // included, after the first drag); the check ends with "Automatic column widths", which
    // forgets them: the key stays, empty.
    let widths = launch
        .get("files_column_widths")
        .expect("no files_column_widths");
    assert!(
        matches!(widths, Value::Map(pairs) if pairs.is_empty()),
        "widths not forgotten:\n{saved}"
    );
}

/// `path` as a POSIX shell (Git Bash on Windows) writes it: `C:\a` is `/c/a`.
fn posix(path: &Path) -> String {
    let text = path.display().to_string();
    if !cfg!(windows) {
        return text;
    }
    match text.split_once(':') {
        Some((drive, rest)) => format!("/{}{}", drive.to_lowercase(), rest.replace('\\', "/")),
        None => text.replace('\\', "/"),
    }
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_string_lossy()
        .split(':')
        .map(|d| Path::new(d).join(name))
        .find(|p| p.is_file())
}
