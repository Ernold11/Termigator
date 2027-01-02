#![cfg(unix)]
#![allow(clippy::unwrap_used)]

use std::fs::{self, File, Permissions};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, SystemTime};

use tempfile::TempDir;
use termigator_core::config::doc::{Value, load};
use termigator_core::platform::os_string_from_vec;
use termigator_core::proc::transfer::{Event, TransferHandle};
use termigator_core::proto::{scp::*, ssh::Env};
use termigator_core::remote::container_transfer;
use termigator_core::remote::containers::{Container, INVALID_CONTAINER, with_container};
use termigator_core::remote::files::{FilesCtx, FilesEffect, FilesService};
use termigator_core::remote::listing::*;
use termigator_core::remote::sync::remote_tree_argv;
use termigator_core::remote::transfers::{HostOperation, TransferJob, host_target};
use termigator_core::vault::Secret;

const ID: &str = "0123456789ab";
const WAIT: Duration = Duration::from_secs(8);

struct Stub {
    root: TempDir,
    conn: Value,
    host: Value,
    env: Env,
    launch: Value,
}

impl Stub {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        fs::create_dir(dir.join("container")).unwrap();
        fs::create_dir(dir.join("bin")).unwrap();
        script(
            &dir.join("bin/ssh"),
            "#!/bin/sh\nfor last do :; done\nexec sh -c \"$last\"\n",
        );
        script(
            &dir.join("bin/podman"),
            r#"#!/bin/sh
[ "$1" = exec ] || exit 10
shift
if [ "$1" = -i ]; then shift; fi
[ "$1" = 0123456789ab ] || exit 11
shift
cd -- "$TG_CONTAINER" || exit 12
case "$TG_SCENARIO" in
    no-shell) exit 127;;
    stopped) echo 'container state improper' >&2; exit 125;;
    missing) echo 'no such container' >&2; exit 125;;
    denied) echo 'socket: permission denied' >&2; exit 125;;
    no-tar) PATH="$TG_CONTAINER";;
    no-du) PATH="$TG_CONTAINER/../bin/tar-only";;
    workdir-gone) exec /bin/sh -c 'cd() { [ "$1" = / ] || return 1; entered_root=yes; }; pwd() { [ "$entered_root" = yes ] && printf "/\n"; }; eval "$1"' shim "$3";;
    bad-header) printf '@@TERMIGATOR-CONTAINER@@ socket 3\nabc'; exit 0;;
    no-header) echo motd; exit 0;;
    malicious) printf '@@TERMIGATOR-CONTAINER@@ folder \n'; exec cat -- "$TG_CONTAINER/archive";;
    short-download) printf '@@TERMIGATOR-CONTAINER@@ file 10\nabc'; exit 0;;
    short-archive) printf '@@TERMIGATOR-CONTAINER@@ folder \n'; exec tar -cf - -C "$TG_CONTAINER/incomplete" .;;
    slow-download) printf '@@TERMIGATOR-CONTAINER@@ file 200000000\n'; head -c 1000000 /dev/zero; exec sleep 10;;
    inherited-stderr) sleep 4 >/dev/null & printf '@@TERMIGATOR-CONTAINER@@ file 3\nabc'; exit 0;;
    inherited-stdout) sleep 4 2>/dev/null & printf '@@TERMIGATOR-CONTAINER@@ file 3\nabc'; exit 0;;
    cancel-inherited-stderr) sleep 4 >/dev/null & printf '@@TERMIGATOR-CONTAINER@@ file 3\nabc'; sleep 0.3; exit 0;;
    cancel-inherited-stdout) sleep 4 2>/dev/null & printf '@@TERMIGATOR-CONTAINER@@ file 3\nabc'; sleep 0.3; exit 0;;
    cancel-inherited-stdin) exec 3<&0; sleep 4 <&3 >/dev/null 2>/dev/null & head -c 8192 >/dev/null; sleep 0.3; exit 0;;
    umask-zero) umask 0;;
    greedy-head) PATH="$TG_CONTAINER/../bin/greedy:$PATH";;
    stopped-podman) echo 'Error: can only create exec sessions on running containers: container state improper' >&2; exit 255;;
    stopped-docker) echo 'Error response from daemon: container 0123 is not running' >&2; exit 1;;
    denied-docker) echo 'permission denied while trying to connect to the Docker daemon socket' >&2; exit 1;;
    slow-upload) PATH="$TG_CONTAINER/slow:$PATH";;
esac
exec /bin/sh -c "$3"
"#,
        );
        let host = load("{host: fake, user: test, proxy_jump: bastion}").unwrap();
        let conn = with_container(&host, &Container::from_parts("podman", ID).unwrap());
        let launch = load("{ssh_control_master: false}").unwrap();
        Self {
            root,
            conn,
            host,
            env: Env::without_control_dir(),
            launch,
        }
    }

    fn folder(&self) -> std::path::PathBuf {
        self.root.path().join("container")
    }

    fn opts(&self) -> RemoteOps<'_> {
        RemoteOps {
            conn: &self.conn,
            launch: &self.launch,
            env: &self.env,
        }
    }

    fn env(&self, scenario: &str) -> Vec<(String, Secret)> {
        vec![
            (
                "PATH".to_owned(),
                Secret::new(
                    format!("{}:/usr/bin:/bin", self.root.path().join("bin").display())
                        .into_bytes(),
                ),
            ),
            (
                "TG_CONTAINER".to_owned(),
                Secret::new(bytes(&self.folder()).to_vec()),
            ),
            (
                "TG_SCENARIO".to_owned(),
                Secret::new(scenario.as_bytes().to_vec()),
            ),
        ]
    }

    fn command(&self, argv: Argv, scenario: &str) -> Command {
        let mut argv = argv.into_iter().map(os_string_from_vec);
        let mut cmd = Command::new(argv.next().unwrap());
        cmd.args(argv);
        for (k, v) in self.env(scenario) {
            cmd.env(k, std::ffi::OsStr::from_bytes(v.expose()));
        }
        cmd
    }

    fn run(&self, argv: Result<Argv, String>) -> Output {
        let out = self.command(argv.unwrap(), "").output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }

    fn transfer(
        &self,
        upload: bool,
        local: &Path,
        remote: &Path,
        scenario: &str,
    ) -> TransferHandle {
        let job = TransferJob::new(
            upload,
            local.to_owned(),
            bytes(remote).to_vec(),
            b"test".to_vec(),
            Vec::new(),
            self.env(scenario),
        );
        container_transfer::start(job, self.conn.clone(), self.launch.clone(), None, false)
    }

    fn edit_transfer(&self, effect: &FilesEffect, scenario: &str) -> serde_json::Value {
        let FilesEffect::Enqueue {
            conn: Some(conn),
            job,
        } = effect
        else {
            panic!("expected an edit transfer: {effect:?}");
        };
        let request = TransferJob::new(
            job.upload,
            job.local.clone(),
            job.remote.clone(),
            job.label.clone(),
            Vec::new(),
            self.env(scenario),
        );
        let handle =
            container_transfer::start(request, conn.clone(), self.launch.clone(), None, false);
        let events = events(&handle);
        let (state, error) = match events.last().unwrap() {
            Event::Done => ("done", ""),
            Event::Failed { message } => ("failed", message.as_str()),
            event => panic!("unexpected transfer result: {event:?}"),
        };
        serde_json::json!({"state": state, "error": error, "local": job.local,
            "purpose": job.purpose, "upload": job.upload, "plainLabel": "app.conf"})
    }

    fn no_temps(&self, folder: &Path) {
        assert!(fs::read_dir(folder).unwrap().all(|e| {
            !e.unwrap()
                .file_name()
                .as_bytes()
                .starts_with(b".termigator")
        }));
    }
}

/// `name` without its last byte on macOS: APFS refuses names that are not UTF-8.
fn odd_name(name: &[u8]) -> &std::ffi::OsStr {
    let end = name.len() - usize::from(cfg!(target_os = "macos"));
    std::ffi::OsStr::from_bytes(&name[..end])
}

fn bytes(path: &Path) -> &[u8] {
    path.as_os_str().as_bytes()
}

fn script(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, Permissions::from_mode(0o700)).unwrap();
}

fn events(handle: &TransferHandle) -> Vec<Event> {
    let mut seen = Vec::new();
    loop {
        let event = handle.events().recv_timeout(WAIT).unwrap();
        let end = matches!(event, Event::Done | Event::Cancelled | Event::Failed { .. });
        seen.push(event);
        if end {
            return seen;
        }
    }
}

fn done(handle: TransferHandle) -> Vec<Event> {
    let seen = events(&handle);
    assert_eq!(seen.last(), Some(&Event::Done), "{seen:?}");
    seen
}

fn failed(handle: TransferHandle, text: &str) {
    let seen = events(&handle);
    assert!(
        matches!(seen.last(), Some(Event::Failed { message }) if message.contains(text)),
        "{seen:?}"
    );
}

fn cancel_after_data(handle: TransferHandle) {
    loop {
        match handle.events().recv_timeout(WAIT).unwrap() {
            Event::Progress { size, .. } if size != "0 B" => break,
            Event::Done | Event::Failed { .. } | Event::Cancelled => {
                panic!("ended before cancellation")
            }
            _ => {}
        }
    }
    handle.cancel();
    assert_eq!(events(&handle).last(), Some(&Event::Cancelled));
}

#[test]
// Containers run Linux; here this machine's tools stand in, and macOS has BSD's.
#[cfg(not(target_os = "macos"))]
fn listing_and_mutations_stay_in_the_container() {
    let s = Stub::new();
    let ops = s.opts();
    let folder = s.folder();
    let source = folder.join(odd_name(b"-a b'c\n\xff"));
    fs::write(&source, b"sample").unwrap();
    let out = s.run(ops.list_dir_argv(b"."));
    let (cwd, entries) = parse_ls_output(&out.stdout).unwrap();
    assert_eq!(cwd, bytes(&folder));
    let out = s
        .command(ops.list_dir_argv(b".").unwrap(), "workdir-gone")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(parse_ls_output(&out.stdout).unwrap().0, b"/");
    assert_eq!(entries[0].name, source.file_name().unwrap().as_bytes());
    assert!(
        s.run(ops.stat_argv(bytes(&source)))
            .stdout
            .starts_with(b"6 ")
    );
    assert!(parse_df_output(&s.run(ops.free_space_argv(bytes(&folder))).stdout).is_some());
    let nested = folder.join("nested\n");
    s.run(ops.mkdir_argv(bytes(&nested)));
    let out = s.run(ops.list_dir_argv(bytes(&nested)));
    assert_eq!(parse_ls_output(&out.stdout).unwrap().0, bytes(&nested));
    s.run(ops.copy_many_argv(&[bytes(&source)], bytes(&nested)));
    let copy = nested.join(source.file_name().unwrap());
    let renamed = nested.join("renamed'");
    s.run(ops.rename_argv(bytes(&copy), bytes(&renamed)));
    s.run(ops.chmod_argv(&[bytes(&renamed)], 0o641, false));
    s.run(ops.move_many_argv(&[bytes(&renamed)], bytes(&folder)));
    let moved = folder.join("renamed'");
    assert_eq!(fs::metadata(&moved).unwrap().mode() & 0o777, 0o641);
    assert_eq!(fs::read(&moved).unwrap(), b"sample");
    s.run(ops.delete_many_argv(&[bytes(&nested), bytes(&moved)]));
    assert!(!moved.exists() && !nested.exists() && source.exists());
}

#[test]
fn edit_keeps_its_container_after_switching_tabs_and_keeps_failed_saves_locally() {
    let stub = Stub::new();
    let source = stub.folder().join("app.conf");
    fs::write(&source, b"before").unwrap();
    symlink("app.conf", stub.folder().join("link.conf")).unwrap();
    let ctx = FilesCtx {
        env: &stub.env,
        launch: &stub.launch,
    };
    let mut service = FilesService::new();
    let mut store = Value::Null;
    let effects = service.set_target(&mut store, Some(&stub.conn), "Container", true, &ctx);
    let (token, argv) = effects
        .iter()
        .find_map(|e| match e {
            FilesEffect::Run { token, argv, .. } => Some((*token, argv.clone())),
            _ => None,
        })
        .unwrap();
    let listing = stub.run(Ok(argv));
    service.command_done(
        &ctx,
        &mut store,
        token,
        0,
        &listing.stdout,
        b"",
        true,
        "",
        "",
    );
    let row = |name: &[u8]| {
        (0..5)
            .find(|&r| service.entry_at(r).is_some_and(|e| e.name == name))
            .unwrap() as i32
    };
    let file_row = row(b"app.conf");
    let link_row = row(b"link.conf");
    let working = stub.root.path().join("working.conf");
    assert_eq!(
        service.edit_entry(link_row, working.clone()),
        [FilesEffect::Say(
            "This is a link. Open the folder of the file it points to and edit it there."
                .to_owned()
        )]
    );

    let download = service.edit_entry(file_row, working.clone());
    let report = stub.edit_transfer(&download[0], "");
    assert_eq!(report["state"], "done", "{report}");
    assert_eq!(fs::read(&working).unwrap(), b"before");
    let fingerprint = |path: &Path| {
        let data = fs::read_to_string(path).ok()?;
        Some((data.len() as u64, data))
    };
    let base = service.transfer_finished(&ctx, &report, 0, fingerprint, |_| {
        Some((SystemTime::UNIX_EPOCH, 6))
    });
    let stat = |fx: Vec<FilesEffect>, service: &mut FilesService, scenario| {
        let (token, conn, argv) = fx
            .into_iter()
            .find_map(|e| match e {
                FilesEffect::SideRun {
                    token, conn, argv, ..
                } => Some((token, conn, argv)),
                _ => None,
            })
            .unwrap();
        assert_eq!(conn, stub.conn);
        let result = stub.command(argv, scenario).output().unwrap();
        service.side_stat_done(token, result.status.code().unwrap(), &result.stdout)
    };
    stat(base, &mut service, "");

    service.set_target(&mut store, Some(&stub.host), "Host", false, &ctx);
    service.activate_tab(&ctx, 2);
    let mut save = |time, text: &str, scenario| {
        fs::write(&working, text).unwrap();
        let observed = [(
            working.clone(),
            Some((
                SystemTime::UNIX_EPOCH + Duration::from_secs(time),
                text.len() as u64,
            )),
        )];
        let now = time * 2000;
        assert!(
            service
                .poll_edits(&ctx, now, &observed, fingerprint)
                .is_empty()
        );
        let check = service.poll_edits(&ctx, now + 1000, &observed, fingerprint);
        let upload = stat(check, &mut service, scenario);
        let report = stub.edit_transfer(&upload[0], scenario);
        let effects = service.transfer_finished(&ctx, &report, now + 1200, fingerprint, |_| None);
        (report, effects)
    };
    let (report, _) = save(1, "saved in container", "");
    assert_eq!(report["state"], "done", "{report}");
    assert_eq!(fs::read(&source).unwrap(), b"saved in container");

    let (report, effects) = save(2, "kept in editor", "missing");
    assert_eq!(report["state"], "failed", "{report}");
    assert!(effects.iter().any(|e| matches!(e, FilesEffect::Say(text) if text.contains("This container is not running."))), "{effects:?}");
    assert_eq!(fs::read(&source).unwrap(), b"saved in container");
    assert_eq!(fs::read(&working).unwrap(), b"kept in editor");
    assert_eq!(service.edit_names(fingerprint).len(), 1);
}

#[test]
fn identities_and_unsupported_builders_are_fail_closed() {
    let s = Stub::new();
    let first = &s.conn;
    let second = with_container(&s.host, &Container::from_parts("docker", ID).unwrap());
    for key in [host_key, machine_key] {
        assert_ne!(key(first), key(&second));
        assert_ne!(key(first), key(&s.host));
    }
    assert_eq!(login_key(first), login_key(&s.host));
    assert_ne!(host_target(first, b"/x"), host_target(&s.host, b"/x"));
    assert_ne!(
        view_cache_path(first, b"/x", None),
        view_cache_path(&s.host, b"/x", None)
    );
    assert_ne!(
        edit_cache_path(first, b"/x", None),
        edit_cache_path(&second, b"/x", None)
    );
    let malformed =
        load("{host: fake, container: {runtime: podman, id: 'not valid', name: test}}").unwrap();
    for conn in [first, &malformed] {
        let ops = RemoteOps { conn, ..s.opts() };
        let scp = ScpTransfer {
            local_path: "file",
            remote_path: "/file",
            upload: true,
            recursive: false,
            preserve: false,
        };
        let sftp = SftpResume {
            local_path: "file",
            remote_path: "/file",
            batch_path: "batch",
            recursive: false,
        };
        let errors = [
            build_scp_command_with(conn, "file", "/file", true, &s.env).unwrap_err(),
            scp_argv(conn, &s.launch, &scp).unwrap_err(),
            relay_upload_argv(conn, &s.launch, &scp).unwrap_err(),
            sftp_resume_argv(conn, &s.launch, &sftp).unwrap_err(),
            remote_tree_argv(&ops, b"/").unwrap_err(),
            termigator_core::remote::sync::RunPlan::prepare(Path::new("/local"), b"/remote", &[])
                .unwrap()
                .mkdir_argv(&ops)
                .unwrap()
                .unwrap_err(),
            ops.host_copy_argv(HostOperation::Copy, &[b"/file".to_vec()], b"/dir", false)
                .unwrap_err(),
            ops.as_user_argv(b"sudo -s").unwrap_err(),
        ];
        assert!(errors.iter().all(|e| if conn == &malformed {
            e == INVALID_CONTAINER
        } else {
            e.contains("container connections")
        }));
    }
    let ops = RemoteOps {
        conn: &malformed,
        ..s.opts()
    };
    assert_eq!(ops.list_dir_argv(b"/").unwrap_err(), INVALID_CONTAINER);
    assert_eq!(ops.delete_argv(b"/file").unwrap_err(), INVALID_CONTAINER);
}

#[test]
fn file_upload_and_download_replace_without_touching_the_wrong_target() {
    let s = Stub::new();
    let folder = s.folder();
    let src = s.root.path().join("src");
    let dest = folder.join(odd_name(b"-a b'c\n\xff"));
    fs::write(&src, b"binary\xff\0data").unwrap();
    fs::set_permissions(&src, Permissions::from_mode(0o755)).unwrap();
    done(s.transfer(true, &src, &dest, ""));
    assert_eq!(fs::metadata(&dest).unwrap().mode() & 0o100, 0o100);
    fs::set_permissions(&dest, Permissions::from_mode(0o640)).unwrap();
    let before = fs::metadata(&dest).unwrap();
    fs::write(&src, b"replacement").unwrap();
    done(s.transfer(true, &src, &dest, ""));
    let after = fs::metadata(&dest).unwrap();
    assert_eq!(
        (after.ino(), after.uid(), after.mode()),
        (before.ino(), before.uid(), before.mode())
    );
    // A new local file has the usual mode and keeps the program bit, a replaced one its own.
    let mode = |p: &Path| fs::metadata(p).unwrap().mode() & 0o777;
    let plain = s.root.path().join("plain");
    File::create(&plain).unwrap();
    let new = s.root.path().join("new");
    done(s.transfer(false, &new, &dest, ""));
    assert_eq!(mode(&new), mode(&plain));
    fs::set_permissions(&dest, Permissions::from_mode(0o755)).unwrap();
    let program = s.root.path().join("program");
    done(s.transfer(false, &program, &dest, ""));
    assert_eq!(mode(&program) & 0o100, 0o100);
    fs::set_permissions(&new, Permissions::from_mode(0o640)).unwrap();
    done(s.transfer(false, &new, &dest, ""));
    assert_eq!(mode(&new), 0o640);
    let link = folder.join("link");
    symlink(dest, &link).unwrap();
    done(s.transfer(false, &src, &link, ""));
    assert_eq!(fs::read(&src).unwrap(), b"replacement");
    failed(s.transfer(true, &src, &folder, ""), "not a regular file");
    s.no_temps(&folder);
}

#[test]
fn a_reply_that_is_no_transfer_leaves_the_local_file() {
    let s = Stub::new();
    let remote = s.folder().join("existing");
    let local = s.root.path().join("existing");
    fs::write(&remote, "remote").unwrap();
    fs::write(&local, "local old").unwrap();
    for (scenario, why) in [
        ("bad-header", "Invalid container transfer header"),
        ("no-header", "Missing container transfer header"),
    ] {
        failed(s.transfer(false, &local, &remote, scenario), why);
        assert_eq!(fs::read(&local).unwrap(), b"local old");
        s.no_temps(s.root.path());
    }
    // A relative path would be read against whatever folder the container starts in.
    failed(
        s.transfer(false, &local, Path::new("existing"), ""),
        "needs an absolute path",
    );
    assert_eq!(fs::read(&local).unwrap(), b"local old");
}

// Docker 29 can run an exec with umask 0.
#[test]
fn uploads_are_never_writable_by_everyone() {
    let s = Stub::new();
    let tree = s.root.path().join("tree");
    fs::create_dir(&tree).unwrap();
    fs::write(tree.join("file"), "data").unwrap();
    let mode = |p: &Path| fs::metadata(p).unwrap().mode() & 0o777;
    done(s.transfer(
        true,
        &tree.join("file"),
        &s.folder().join("one"),
        "umask-zero",
    ));
    done(s.transfer(true, &tree, &s.folder().join("tree"), "umask-zero"));
    assert_eq!(mode(&s.folder().join("one")), 0o644);
    assert_eq!(mode(&s.folder().join("tree")), 0o755);
}

// BusyBox (Alpine) reads ahead: what follows the asked bytes is gone for the next reader.
#[test]
fn upload_survives_a_head_that_reads_ahead() {
    let s = Stub::new();
    let greedy = s.root.path().join("bin/greedy");
    fs::create_dir(&greedy).unwrap();
    script(
        &greedy.join("head"),
        "#!/bin/sh\n/usr/bin/head \"$@\"\nexec cat > /dev/null\n",
    );
    let src = s.root.path().join("src");
    let dest = s.folder().join("dest");
    for size in [0usize, 1, 100_000] {
        let data = vec![b'x'; size];
        fs::write(&src, &data).unwrap();
        done(s.transfer(true, &src, &dest, "greedy-head"));
        assert_eq!(fs::read(&dest).unwrap(), data);
    }
    s.no_temps(&s.folder());
}

#[test]
fn interrupted_streams_never_publish() {
    let s = Stub::new();
    let folder = s.folder();
    let remote = folder.join("existing");
    let local = s.root.path().join("existing");
    fs::write(&remote, "remote old").unwrap();
    fs::write(&local, "local old").unwrap();
    failed(
        s.transfer(false, &local, &remote, "short-download"),
        "advertised file size",
    );
    cancel_after_data(s.transfer(false, &local, &remote, "slow-download"));
    assert_eq!(fs::read(&local).unwrap(), b"local old");
    s.no_temps(s.root.path());

    let slow = folder.join("slow");
    fs::create_dir(&slow).unwrap();
    script(
        &slow.join("cat"),
        "#!/bin/sh\nif [ $# = 0 ]; then /usr/bin/head -c 200000; sleep 0.3; fi\nexec /bin/cat \"$@\"\n",
    );
    let big = s.root.path().join("big");
    File::create(&big).unwrap().set_len(20_000_000).unwrap();
    cancel_after_data(s.transfer(true, &big, &remote, "slow-upload"));
    assert_eq!(fs::read(&remote).unwrap(), b"remote old");
    s.no_temps(&folder);

    // Close stdin before its commit marker by truncating the source after data starts.
    let handle = s.transfer(true, &big, &remote, "slow-upload");
    assert!(matches!(
        handle.events().recv_timeout(WAIT).unwrap(),
        Event::Progress { .. }
    ));
    File::options()
        .write(true)
        .open(big)
        .unwrap()
        .set_len(0)
        .unwrap();
    assert!(matches!(events(&handle).last(), Some(Event::Failed { .. })));
    assert_eq!(fs::read(remote).unwrap(), b"remote old");
    s.no_temps(&folder);
}

#[test]
fn folder_upload_conflicts_leave_the_destination_unchanged() {
    folder_conflicts_leave_the_destination_unchanged(true);
}

#[test]
fn folder_download_conflicts_leave_the_destination_unchanged() {
    folder_conflicts_leave_the_destination_unchanged(false);
}

fn folder_conflicts_leave_the_destination_unchanged(upload: bool) {
    for dir_in_source in [true, false] {
        let s = Stub::new();
        let local = s.root.path().join("local");
        let remote = s.folder().join("remote");
        let (src, dst) = if upload {
            (&local, &remote)
        } else {
            (&remote, &local)
        };
        for root in [src, dst] {
            fs::create_dir_all(root.join("nested")).unwrap();
        }
        fs::write(src.join("changed"), b"new").unwrap();
        fs::write(src.join("added"), b"added").unwrap();
        fs::write(dst.join("changed"), b"old").unwrap();
        let directory = if dir_in_source { src } else { dst };
        let file = if dir_in_source { dst } else { src };
        fs::create_dir(directory.join("nested/clash")).unwrap();
        fs::write(file.join("nested/clash"), b"old file").unwrap();
        failed(s.transfer(upload, &local, &remote, ""), "clash");
        assert_eq!(
            fs::read(dst.join("changed")).unwrap(),
            b"old",
            "upload={upload}, dir_in_source={dir_in_source}"
        );
        assert!(!dst.join("added").exists());
        assert!(directory.join("nested/clash").is_dir());
        assert_eq!(fs::read(file.join("nested/clash")).unwrap(), b"old file");
    }
}

#[test]
fn folder_upload_script_survives_login_shells() {
    for shell in [
        &["sh"][..],
        &["bash"],
        &["dash"],
        &["busybox", "sh"],
        &["tcsh", "-f"],
        &["csh", "-f"],
        &["fish", "--no-config"],
    ] {
        if Command::new(shell[0])
            .args(&shell[1..])
            .args(["-c", "true"])
            .status()
            .is_err()
        {
            eprintln!("{shell:?} not installed: skipped");
            continue;
        }
        let s = Stub::new();
        script(
            &s.root.path().join("bin/ssh"),
            &format!(
                "#!/bin/sh\nfor last do :; done\n\
                 case \"$last\" in *'\n'*|*'!'*) echo 'Login command contains a raw newline or bang.' >&2; exit 1;; esac\n\
                 exec {} -c \"$last\"\n",
                shell.join(" ")
            ),
        );
        let local = s.root.path().join("local");
        let remote = s.folder().join(odd_name(b"target !a'\\\n\xff"));
        fs::create_dir(&local).unwrap();
        fs::create_dir(&remote).unwrap();
        fs::write(local.join("file"), b"new").unwrap();
        fs::write(remote.join("keep"), b"old").unwrap();
        eprintln!("checking {shell:?}");
        done(s.transfer(true, &local, &remote, ""));
        assert_eq!(fs::read(remote.join("file")).unwrap(), b"new");
        assert_eq!(fs::read(remote.join("keep")).unwrap(), b"old");
    }
}

#[test]
fn inherited_ssh_output_does_not_hold_up_completion_or_cancel() {
    for (scenario, cancel) in [
        ("cancel-inherited-stderr", true),
        ("cancel-inherited-stdout", true),
        ("inherited-stderr", false),
        ("inherited-stdout", false),
    ] {
        let s = Stub::new();
        let local = s.root.path().join("local");
        let remote = s.folder().join("remote");
        let h = s.transfer(false, &local, &remote, scenario);
        if cancel {
            assert!(matches!(
                h.events().recv_timeout(Duration::from_secs(2)),
                Ok(Event::Progress { .. })
            ));
            h.cancel();
        }
        loop {
            match h.events().recv_timeout(Duration::from_secs(2)) {
                Ok(Event::Progress { .. }) => {}
                Ok(Event::Done) if !cancel => {
                    assert_eq!(fs::read(&local).unwrap(), b"abc");
                    break;
                }
                Ok(Event::Cancelled) if cancel => {
                    assert!(!local.exists());
                    break;
                }
                other => panic!("{scenario}, cancel={cancel}: {other:?}"),
            }
        }
    }
}

#[test]
fn a_download_is_not_kept_in_a_temporary_file_on_the_way() {
    let s = Stub::new();
    let bin = s.root.path().join("bin");
    fs::rename(bin.join("ssh"), bin.join("ssh-real")).unwrap();
    script(
        &bin.join("ssh"),
        "#!/bin/sh\n[ -p /dev/stdout ] || { echo 'stdout is a file' >&2; exit 1; }\nexec \"${0%/*}/ssh-real\" \"$@\"\n",
    );
    let remote = s.folder().join("remote");
    let local = s.root.path().join("local");
    let data = vec![b'x'; 3_000_000];
    fs::write(&remote, &data).unwrap();
    done(s.transfer(false, &local, &remote, ""));
    assert_eq!(fs::read(&local).unwrap(), data);
}

#[test]
fn inherited_ssh_stdin_does_not_hold_up_upload_cancellation() {
    let s = Stub::new();
    let local = s.root.path().join("local");
    let remote = s.folder().join("remote");
    File::create(&local).unwrap().set_len(10_000_000).unwrap();
    let h = s.transfer(true, &local, &remote, "cancel-inherited-stdin");
    assert!(matches!(
        h.events().recv_timeout(Duration::from_secs(2)),
        Ok(Event::Progress { .. })
    ));
    h.cancel();
    loop {
        match h.events().recv_timeout(Duration::from_secs(2)) {
            Ok(Event::Progress { .. }) => {}
            Ok(Event::Cancelled) => break,
            other => panic!("cancelled upload: {other:?}"),
        }
    }
    assert!(!remote.exists());
}

#[test]
fn folders_merge_copy_hard_links_and_skip_symbolic_links() {
    let s = Stub::new();
    let source = s.root.path().join("source");
    let remote = s.folder().join("dest");
    fs::create_dir_all(source.join("deep")).unwrap();
    fs::create_dir(&remote).unwrap();
    fs::write(source.join("deep/file"), b"new").unwrap();
    symlink("deep/file", source.join("file-link")).unwrap();
    symlink("deep", source.join("dir-link")).unwrap();
    fs::write(remote.join("keep"), b"old").unwrap();
    fs::write(remote.join("a:b"), b"colon").unwrap();
    fs::write(remote.join("run"), b"program").unwrap();
    fs::set_permissions(remote.join("run"), Permissions::from_mode(0o755)).unwrap();
    let uploaded = done(s.transfer(true, &source, &remote, ""));
    assert!(
        uploaded
            .iter()
            .any(|e| matches!(e, Event::Note { message } if message.starts_with("Skipped 1 ")))
    );
    assert_eq!(fs::read(remote.join("file-link")).unwrap(), b"new");
    assert_eq!(fs::read(remote.join("keep")).unwrap(), b"old");
    fs::hard_link(remote.join("file-link"), remote.join("hard")).unwrap();
    symlink("keep", remote.join("skip")).unwrap();
    let downloaded = done(s.transfer(false, &source, &remote, ""));
    assert!(
        downloaded
            .iter()
            .any(|e| matches!(e, Event::Note { message } if message.starts_with("Skipped 1 ")))
    );
    assert_eq!(fs::read(source.join("hard")).unwrap(), b"new");
    assert_eq!(fs::read(source.join("a:b")).unwrap(), b"colon");
    let mode = |name: &str| fs::metadata(source.join(name)).unwrap().mode();
    assert_eq!((mode("run") & 0o100, mode("keep") & 0o111), (0o100, 0));
    assert_ne!(
        fs::metadata(source.join("hard")).unwrap().ino(),
        fs::metadata(source.join("file-link")).unwrap().ino()
    );
    assert!(!source.join("skip").exists());
}

#[test]
fn missing_du_keeps_folder_downloads_and_byte_progress() {
    let s = Stub::new();
    let tools = s.root.path().join("bin/tar-only");
    fs::create_dir(&tools).unwrap();
    symlink("/usr/bin/tar", tools.join("tar")).unwrap();
    let source = s.folder();
    fs::write(source.join("file"), b"content").unwrap();
    let target = s.root.path().join("target");
    let received = done(s.transfer(false, &target, &source, "no-du"));
    assert!(
        received
            .iter()
            .any(|e| matches!(e, Event::Progress { percent: 255, eta, .. } if eta.is_empty()))
    );
    assert_eq!(fs::read(target.join("file")).unwrap(), b"content");
}

#[test]
fn malicious_archive_paths_are_not_published() {
    let s = Stub::new();
    let folder = s.folder();
    let target = s.root.path().join("target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("keep"), b"old").unwrap();
    let outside = s.root.path().join("outside");
    fs::write(&outside, b"outside").unwrap();
    for (name, through_link) in [
        ("../outside", false),
        ("/absolute", false),
        ("link/keep", true),
        ("hard", false),
    ] {
        let mut archive = tar::Builder::new(File::create(folder.join("archive")).unwrap());
        let mut replacement = tar::Header::new_ustar();
        replacement.set_mode(0o644);
        replacement.set_size(3);
        archive
            .append_data(&mut replacement, "keep", b"new".as_slice())
            .unwrap();
        if through_link {
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(tar::EntryType::Symlink);
            h.set_size(0);
            archive.append_link(&mut h, "link", "..").unwrap();
        }
        let mut h = tar::Header::new_ustar();
        if name == "hard" {
            h.set_entry_type(tar::EntryType::Link);
            h.set_size(0);
            archive.append_link(&mut h, name, "../outside").unwrap();
        } else {
            h.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
            h.set_mode(0o644);
            h.set_size(1);
            h.set_cksum();
            archive.append(&h, b"x".as_slice()).unwrap();
        }
        archive.finish().unwrap();
        failed(
            s.transfer(false, &target, &folder, "malicious"),
            "Unsafe path",
        );
        assert_eq!(fs::read(target.join("keep")).unwrap(), b"old", "{name}");
        assert_eq!(fs::read(&outside).unwrap(), b"outside", "{name}");
        assert_eq!(fs::read_dir(&target).unwrap().count(), 1, "{name}");
        s.no_temps(s.root.path());
    }
}

#[test]
fn engine_failures_are_distinguished() {
    let s = Stub::new();
    let path = s.folder();
    let target = s.root.path().join("target");
    for (scenario, text) in [
        ("no-shell", "no shell"),
        ("no-tar", "no tar"),
        ("stopped", "not running"),
        ("denied", "No permission"),
        ("stopped-podman", "not running"),
        ("stopped-docker", "not running"),
        ("denied-docker", "No permission"),
    ] {
        failed(s.transfer(false, &target, &path, scenario), text);
    }
    failed(
        s.transfer(true, &path, &path.join("target"), "no-tar"),
        "no tar",
    );
}

#[test]
fn incomplete_folder_payload_never_starts_merging() {
    let s = Stub::new();
    let source = s.folder().join("incomplete");
    let target = s.root.path().join("target");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&target).unwrap();
    fs::write(source.join("file"), b"new").unwrap();
    fs::write(target.join("file"), b"old").unwrap();
    failed(
        s.transfer(false, &target, &source, "short-archive"),
        "Incomplete container archive",
    );
    assert_eq!(fs::read(target.join("file")).unwrap(), b"old");
    s.no_temps(s.root.path());

    script(
        &s.root.path().join("bin/ssh"),
        "#!/bin/sh\nfor last do :; done\nhead -c 700 | sh -c \"$last\"\n",
    );
    failed(s.transfer(true, &target, &source, ""), "Incomplete upload");
    assert_eq!(fs::read(source.join("file")).unwrap(), b"new");
    s.no_temps(&s.folder());
}

#[test]
fn short_stdin_does_not_replace_an_existing_file() {
    let s = Stub::new();
    let target = s.folder().join("existing");
    fs::write(&target, b"old").unwrap();
    // The stdin and cleanup path are exercised by the live worker; use a stub that cuts the bytes
    // delivered to the real upload script without changing its command or its exit status.
    let ssh = s.root.path().join("bin/ssh");
    script(
        &ssh,
        "#!/bin/sh\nfor last do :; done\nhead -c 2 | sh -c \"$last\"\n",
    );
    let input = s.root.path().join("local");
    fs::write(&input, b"not truncated locally").unwrap();
    failed(s.transfer(true, &input, &target, ""), "Incomplete upload");
    assert_eq!(fs::read(&target).unwrap(), b"old");
    s.no_temps(&s.folder());
}
