//! Files with a sealed saved password and a locked vault (`qml/files/FilesVaultCheck.qml`): the
//! listing cannot start, the panel offers a vault banner with Unlock…, and Unlock asks for the
//! master password.

mod common;

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

const CONFIG: &str = "\
window: {width: 1100}
vault: {salt: c2FsdA==, check: 'enc:v1:Y2hr', n: 1024, r: 8, p: 1}
connections:
- {label: box, host: h, user: u, password: 'enc:v2:AAAA'}
";

#[test]
fn a_locked_vault_offers_unlock_in_files() {
    let log = common::run_check("e4e-files-vault", CONFIG, "files/FilesVaultCheck.qml");
    assert!(
        log.contains("files vault check: done"),
        "check did not finish:\n{log}"
    );
}

#[cfg(target_os = "linux")]
fn run_files_error_check(name: &str, mode: &str, done: &str) {
    use std::{fs, path::PathBuf};

    let root =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    let bin = root.join("bin");
    let local = root.join("local");
    fs::create_dir_all(&bin).expect("stub bin directory");
    fs::create_dir_all(local.join("sub")).expect("local folder");
    fs::write(local.join("sub/file"), "payload").expect("local file");
    fs::write(local.join("top.txt"), "another payload").expect("top-level local file");
    common::write_executable(
        &bin.join("ssh"),
        r#"#!/bin/sh
case "$*" in
    '-G '*) printf 'controlpath %s\n' "$TERMIGATOR_CONTROL_SOCKET.sync";;
    '-O check '*) echo 'Master running (pid=123)' >&2;;
    *'/hold'*) exec /bin/sleep 60;;
    *'/never-run'*) : > "$HOME/started-cancelled-job"; exit 91;;
    *'/job-denied'*) echo 'copy denied' >&2; exit 7;;
    *'/block-active'*)
        IFS= read -r start
        [ "$start" = start ] || exit 92
        echo '@@TERMIGATOR-ITEM@@'
        while IFS= read -r line; do :; done
        ;;
    *'/panel-copy-denied'*) echo 'panel copy denied' >&2; exit 7;;
    *cp\ -R\ -p\ --*'/fixture/source'*'/panel-taken'*) echo 'name already exists' >&2; exit 17;;
    *'switch-fixture-user'*)
        echo TG-STARTED
        printf '[sudo] password for guest: '
        IFS= read -r answer
        echo 'permission denied by fixture' >&2
        exit 1
        ;;
    *'@@TERMIGATOR-LS@@'*)
        printf '@@TERMIGATOR-LS@@\n/fixture\nF\n'
        printf '%s\000' '-rw-r--r--' '7' '2026-01-01 10:00' 'u:g' 'source' ''
        ;;
    *'/list-denied'*) echo 'listing denied' >&2; exit 3;;
    *mkdir\ -p*'/mkdir-denied'*) echo 'mkdir denied' >&2; exit 4;;
    *'/changed-upload'*)
        printf '@@TERMIGATOR-SYNC@@\n'
        if [ -f "$HOME/sync-compared" ]; then
            printf '%s\000' f 99 1 top.txt
        fi
        : > "$HOME/sync-compared"
        ;;
    *'/download-folders'*)
        printf '@@TERMIGATOR-SYNC@@\n'
        printf '%s\000' d 0 1 blocked
        ;;
    *'@@TERMIGATOR-SYNC@@'*) printf '@@TERMIGATOR-SYNC@@\n';;
    *) echo "Unexpected ssh invocation: $*" >&2; exit 5;;
esac
"#,
    );
    // The builder can find the wrapper, but spawn cannot start its interpreter.
    common::write_executable(
        &bin.join("sshpass"),
        "#!/no-such-termigator-test-interpreter\n",
    );
    let mut run = common::launch_env(
        name,
        &format!("{CONFIG}\nlaunch: {{ssh_control_master: true}}\n"),
        &[
            "--smoke-check=files/FilesVaultCheck.qml",
            mode,
            &format!("--sync-root={}", local.display()),
        ],
        &[
            ("PATH", bin.to_str().expect("stub bin directory")),
            ("HOME", root.to_str().expect("test home")),
            (
                "XDG_RUNTIME_DIR",
                root.to_str().expect("test runtime directory"),
            ),
        ],
    );
    let status = run.wait(40, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(log.contains(done), "{log}");
    assert!(!root.join("started-cancelled-job").exists());
    fs::remove_dir_all(&root).expect("remove fixture files");
}

#[cfg(target_os = "linux")]
#[test]
fn sync_reports_failures_and_keeps_the_plan_for_retry() {
    run_files_error_check("sync-errors", "--sync-errors", "files sync errors: done");
}

#[cfg(target_os = "linux")]
#[test]
fn cancelling_a_parked_transfer_does_not_start_it() {
    run_files_error_check("job-errors", "--jobs-check", "files transfer errors: done");
}

#[cfg(target_os = "linux")]
#[test]
fn files_surfaces_host_copy_edit_and_user_switch_failures() {
    run_files_error_check(
        "file-op-errors",
        "--file-ops-check",
        "files operation errors: done",
    );
}

/// Every file below `dir`, but not the log of the program itself.
#[cfg(target_os = "linux")]
fn files_below(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).expect("read dir").flatten() {
        let kind = entry.file_type().expect("file type");
        if kind.is_dir() {
            found.extend(files_below(&entry.path()));
        } else if kind.is_file() {
            found.push(entry.path());
        }
    }
    found
}

/// A password typed into Files is for this session only: nothing the program writes has it.
#[cfg(target_os = "linux")]
#[test]
fn a_password_typed_into_files_is_never_written() {
    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("typed-password-{}", std::process::id()));
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).expect("stub bin directory");
    common::write_executable(
        &bin.join("ssh"),
        r#"#!/bin/sh
case "$*" in *'@@TERMIGATOR-LS@@'*) ;; *) exit 255;; esac
if [ "$SSHPASS" != typed-secret-31 ]; then
    echo 'Permission denied (publickey,password).' >&2
    exit 255
fi
printf '@@TERMIGATOR-LS@@\n/fixture\nF\n'
printf '%s\000' '-rw-r--r--' '7' '2026-01-01 10:00' 'u:g' 'source' ''
"#,
    );
    common::write_executable(
        &bin.join("sshpass"),
        "#!/bin/sh\n[ \"$1\" = -e ] && shift\nexec \"$@\"\n",
    );
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let dir = root.to_str().expect("test home");
    let mut run = common::launch_env(
        "typed-password",
        "connections:\n- {label: asks, host: asks.invalid, user: u}\n",
        &[
            "--smoke-check=files/FilesVaultCheck.qml",
            "--typed-password",
        ],
        &[
            ("PATH", &path),
            ("HOME", dir),
            ("XDG_CACHE_HOME", dir),
            ("XDG_STATE_HOME", dir),
            ("XDG_DATA_HOME", dir),
            ("XDG_RUNTIME_DIR", dir),
        ],
    );
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(
        status.success() && log.contains("files typed password: done"),
        "exit {status}, stderr:\n{log}"
    );
    let written = files_below(&run.config);
    let text = |p: &std::path::Path| {
        String::from_utf8_lossy(&std::fs::read(p).expect("file")).into_owned()
    };
    assert!(
        written.iter().any(|p| text(p).contains("/fixture")),
        "the bookmark was not saved: {written:?}"
    );
    for file in written.into_iter().chain(files_below(&root)) {
        assert!(
            file.starts_with(&bin) || !text(&file).contains("typed-secret-31"),
            "the password is in {}",
            file.display()
        );
    }
    assert!(
        !log.contains("typed-secret-31"),
        "the password is in the log"
    );
    std::fs::remove_dir_all(&root).expect("remove fixture files");
}
