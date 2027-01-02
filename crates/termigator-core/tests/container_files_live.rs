#![cfg(target_os = "linux")]

use std::fs::{self, File, Permissions};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use termigator_core::config::doc::load;
use termigator_core::proc::transfer::Event;
use termigator_core::remote::container_transfer;
use termigator_core::remote::containers::{Container, with_container};
use termigator_core::remote::transfers::TransferJob;
use termigator_core::vault::Secret;

struct Guest(String);

impl Drop for Guest {
    fn drop(&mut self) {
        let _ = Command::new("podman")
            .args(["rm", "-f", "-t", "0", &self.0])
            .output();
    }
}

#[test]
#[ignore = "requires Podman and a locally installed ubuntu:24.04 image"]
fn bind_mount_and_cancel_as_an_unprivileged_user() {
    let unique = format!(
        "termigator-files-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let root = std::env::temp_dir().join(&unique);
    fs::create_dir(&root).unwrap();
    struct Remove(std::path::PathBuf);
    impl Drop for Remove {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _remove = Remove(root.clone());
    let bin = root.join("bin");
    fs::create_dir(&bin).unwrap();
    let ssh = bin.join("ssh");
    fs::write(
        &ssh,
        "#!/bin/sh\nfor last do :; done\nexec sh -c \"$last\"\n",
    )
    .unwrap();
    fs::set_permissions(ssh, Permissions::from_mode(0o700)).unwrap();
    let container_files = root.join("mount");
    fs::create_dir(&container_files).unwrap();
    fs::set_permissions(&container_files, Permissions::from_mode(0o777)).unwrap();
    let actual = root.join("mounted-file");
    fs::write(&actual, b"old container file").unwrap();
    fs::set_permissions(&actual, Permissions::from_mode(0o666)).unwrap();
    let inode = fs::metadata(&actual).unwrap().ino();
    let remote = container_files.join("file");
    fs::write(&remote, b"host sentinel").unwrap();
    let guest_files = root.join("guest");
    fs::create_dir(&guest_files).unwrap();
    fs::set_permissions(&guest_files, Permissions::from_mode(0o777)).unwrap();
    fs::write(guest_files.join("file"), "mount point").unwrap();
    let image = "docker.io/library/ubuntu:24.04";
    let cid_file = root.join("container-id");
    let output = Command::new("podman")
        .args([
            "run",
            "--pull=never",
            "-d",
            "--name",
            &unique,
            "--network=none",
            "--cidfile",
        ])
        .arg(&cid_file)
        .args(["--user", "65534:65534", "--workdir"])
        .arg(&container_files)
        .args([
            "-v",
            &format!("{}:{}:rw", guest_files.display(), container_files.display()),
            "-v",
            &format!("{}:{}:rw", actual.display(), remote.display()),
            image,
            "sleep",
            "120",
        ])
        .output()
        .unwrap();
    // Only the ID written by this invocation is removed, including when start fails.
    let guest = fs::read_to_string(cid_file)
        .ok()
        .map(|id| Guest(id.trim().to_owned()));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let guest = guest.expect("podman container ID");
    let c = Container::from_parts("podman", &guest.0).unwrap();
    let conn = with_container(&load("{host: fake, user: test}").unwrap(), &c);
    let launch = load("{ssh_control_master: false}").unwrap();
    let path_env = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let run = |source: &Path| {
        container_transfer::start(
            TransferJob::new(
                true,
                source.to_owned(),
                remote.as_os_str().as_bytes().to_vec(),
                b"live".to_vec(),
                Vec::new(),
                vec![("PATH".to_owned(), Secret::new(path_env.as_bytes().to_vec()))],
            ),
            conn.clone(),
            launch.clone(),
            None,
            false,
        )
    };
    let small = root.join("small");
    fs::write(&small, b"replaced in container").unwrap();
    let timeout = Duration::from_secs(15);
    let handle = run(&small);
    loop {
        match handle.events().recv_timeout(timeout).unwrap() {
            Event::Done => break,
            Event::Progress { .. } => {}
            e => panic!("{e:?}"),
        }
    }
    assert_eq!(fs::read(&actual).unwrap(), b"replaced in container");
    assert_eq!(fs::metadata(&actual).unwrap().ino(), inode);
    assert_eq!(fs::read(&remote).unwrap(), b"host sentinel");
    let big = root.join("big");
    File::create(&big).unwrap().set_len(200_000_000).unwrap();
    let handle = run(&big);
    // The first report comes with the first data; 200 MB can pass before the next.
    let first = handle.events().recv_timeout(timeout).unwrap();
    assert!(matches!(first, Event::Progress { .. }), "{first:?}");
    handle.cancel();
    loop {
        match handle.events().recv_timeout(timeout).unwrap() {
            Event::Cancelled => break,
            Event::Progress { .. } => {}
            e => panic!("{e:?}"),
        }
    }
    assert_eq!(fs::read(&actual).unwrap(), b"replaced in container");
    assert_eq!(fs::read(&remote).unwrap(), b"host sentinel");
    assert!(fs::read_dir(guest_files).unwrap().all(|e| {
        !e.unwrap()
            .file_name()
            .as_bytes()
            .starts_with(b".termigator")
    }));
}

/// A file that does not fit must not cost the old one: it is written in place.
#[test]
#[ignore = "requires Podman and a locally installed alpine image"]
fn a_full_disk_keeps_the_old_file() {
    let root = std::env::temp_dir().join(format!("termigator-full-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let ssh = root.join("ssh");
    fs::write(
        &ssh,
        "#!/bin/sh\nfor last do :; done\nexec sh -c \"$last\"\n",
    )
    .unwrap();
    fs::set_permissions(ssh, Permissions::from_mode(0o700)).unwrap();
    let output = Command::new("podman")
        .args(["run", "--pull=never", "-d", "--network=none"])
        .args(["--tmpfs", "/t:size=1m", "docker.io/library/alpine:latest"])
        .args([
            "sh",
            "-c",
            "head -c 300000 /dev/zero | tr '\\0' o > /t/f; exec sleep 120",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let guest = Guest(String::from_utf8(output.stdout).unwrap().trim().to_owned());
    let sum = || {
        let out = Command::new("podman")
            .args(["exec", &guest.0, "sh", "-c"])
            .arg("ls -A /t; cksum < /t/f; tr -d on < /t/f | wc -c")
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    std::thread::sleep(Duration::from_millis(500));
    let before = sum();
    assert!(before.contains(" 300000"), "{before}");
    let conn = with_container(
        &load("{host: fake, user: test}").unwrap(),
        &Container::from_parts("podman", &guest.0).unwrap(),
    );
    let launch = load("{ssh_control_master: false}").unwrap();
    let path = format!("{}:{}", root.display(), std::env::var("PATH").unwrap());
    let send = |size: usize| {
        let source = root.join("new");
        fs::write(&source, vec![b'n'; size]).unwrap();
        let handle = container_transfer::start(
            TransferJob::new(
                true,
                source,
                b"/t/f".to_vec(),
                b"full".to_vec(),
                Vec::new(),
                vec![("PATH".to_owned(), Secret::new(path.as_bytes().to_vec()))],
            ),
            conn.clone(),
            launch.clone(),
            None,
            false,
        );
        loop {
            match handle
                .events()
                .recv_timeout(Duration::from_secs(15))
                .unwrap()
            {
                Event::Progress { .. } => {}
                e => return format!("{e:?}"),
            }
        }
    };
    // The upload fits beside the old file (300 + 600 of 1024 KiB), growing it does not.
    let error = send(600_000);
    assert!(error.contains("old content is unchanged"), "{error}");
    assert_eq!(sum(), before);
    for size in [400_000, 100_000] {
        assert_eq!(send(size), "Done");
        let after = sum();
        assert!(after.contains(&format!(" {size}\n0\n")), "{after}");
        assert!(!after.contains(".termigator"), "{after}");
    }
    fs::remove_dir_all(root).unwrap();
}
