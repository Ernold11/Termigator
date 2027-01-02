//! Container files through a real ssh client, on any system: the containers and the sshd in front
//! of their engine are given by the environment (`TG_SSH_HOST`, `_PORT`, `_USER`, `_KEY`, the IDs
//! `TG_CONTAINER`, running, and `TG_CONTAINER_STOPPED`; `TG_CONTAINER_ENGINE` is podman unless set).
//! On Windows run it on the desktop: `ssh.exe` hangs on piped input inside an sshd session.

#![allow(clippy::unwrap_used)]

use std::fs::{self, File};
use std::path::Path;
use std::time::Duration;

use termigator_core::config::doc::{Value, load};
use termigator_core::proc::transfer::{Event, TransferHandle};
use termigator_core::remote::container_transfer;
use termigator_core::remote::containers::{Container, with_container};
use termigator_core::remote::transfers::TransferJob;

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"))
}

fn conn(id: &str) -> Value {
    let host = format!(
        "{{host: {}, port: {}, user: {}, identity_file: '{}', strict_host_key_checking: 'no', \
         extra_ssh_args: '-o UserKnownHostsFile=/dev/null'}}",
        var("TG_SSH_HOST"),
        var("TG_SSH_PORT"),
        var("TG_SSH_USER"),
        var("TG_SSH_KEY")
    );
    let engine = std::env::var("TG_CONTAINER_ENGINE").unwrap_or_else(|_| "podman".to_owned());
    let c = Container::from_parts(&engine, &var(id)).expect("container ID");
    with_container(&load(&host).unwrap(), &c)
}

fn start(conn: &Value, upload: bool, local: &Path, remote: &str, launch: &str) -> TransferHandle {
    let job = TransferJob::new(
        upload,
        local.to_owned(),
        remote.as_bytes().to_vec(),
        b"live".to_vec(),
        Vec::new(),
        Vec::new(),
    );
    container_transfer::start(job, conn.clone(), load(launch).unwrap(), None, false)
}

fn end(handle: &TransferHandle) -> Event {
    loop {
        match handle
            .events()
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
        {
            Event::Progress { .. } => {}
            e => return e,
        }
    }
}

#[test]
#[ignore = "requires an sshd in front of a container engine, see the top of the file"]
fn files_and_folders_round_trip_over_real_ssh() {
    let conn = conn("TG_CONTAINER");
    let root = tempfile::tempdir().unwrap();
    let copy = |upload, local: &Path, remote: &str, launch: &str| {
        let e = end(&start(&conn, upload, local, remote, launch));
        assert_eq!(e, Event::Done, "{remote}");
    };
    let data: Vec<u8> = (0..5_000_003u32).map(|n| ((n * 31) >> 3) as u8).collect();
    let tree = root.path().join("tree");
    fs::create_dir_all(tree.join("sub dir")).unwrap();
    let source = tree.join("sub dir/it's");
    fs::write(&source, &data).unwrap();
    // First as the connection that becomes the shared one, then over it, then without sharing.
    for (i, launch) in ["{}", "{}", "{ssh_control_master: false}"]
        .iter()
        .enumerate()
    {
        let file = root.path().join(format!("file{i}"));
        copy(true, &source, "/tmp/a b", launch);
        copy(false, &file, "/tmp/a b", launch);
        assert!(fs::read(&file).unwrap() == data, "file differs");
        let back = root.path().join(format!("tree{i}"));
        copy(true, &tree, "/tmp/tree", launch);
        copy(false, &back, "/tmp/tree", launch);
        assert!(
            fs::read(back.join("sub dir/it's")).unwrap() == data,
            "tree differs"
        );
    }

    // Stopped midway, the file in the container stays as it was.
    let big = root.path().join("big");
    File::create(&big).unwrap().set_len(1_000_000_000).unwrap();
    let handle = start(&conn, true, &big, "/tmp/a b", "{}");
    loop {
        match handle
            .events()
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
        {
            Event::Progress { percent: 0..=2, .. } => {}
            Event::Progress { .. } => break,
            e => panic!("ended before the cancel: {e:?}"),
        }
    }
    handle.cancel();
    assert_eq!(end(&handle), Event::Cancelled);
    let kept = root.path().join("kept");
    copy(false, &kept, "/tmp/a b", "{}");
    assert!(
        fs::read(&kept).unwrap() == data,
        "a cancelled upload changed the file"
    );
    copy(false, &root.path().join("tmp"), "/tmp", "{}");
    let mut names: Vec<_> = fs::read_dir(root.path().join("tmp"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["a b", "tree"],
        "temporary files left in the container"
    );
}

#[test]
#[ignore = "requires an sshd in front of a container engine, see the top of the file"]
fn a_stopped_container_is_named_as_such() {
    let conn = conn("TG_CONTAINER_STOPPED");
    let root = tempfile::tempdir().unwrap();
    let message = "This container is not running.".to_owned();
    for (upload, local) in [(false, root.path().join("new")), (true, root.path().into())] {
        assert_eq!(
            end(&start(&conn, upload, &local, "/tmp/x", "{}")),
            Event::Failed {
                message: message.clone()
            }
        );
    }
}
