//! The Commander card offscreen (`qml/files/CommanderCheck.qml`): its menu action opens a tab
//! with two columns (the left one starts in launch.files_local_dir, the right one at home), both
//! list their folders, activate / goUp work, the active side's status line is shown and closing
//! the tab stops the shared queue cleanly.

mod common;

use std::fs;
use std::path::PathBuf;

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

#[cfg(windows)]
fn mark_hidden(path: &std::path::Path) {
    assert!(
        std::process::Command::new("attrib")
            .arg("+h")
            .arg(path)
            .status()
            .expect("attrib")
            .success()
    );
}

#[cfg(not(windows))]
fn mark_hidden(_path: &std::path::Path) {}

// The QML runs either its ordinary steps or the collision checks, so each is a test of its own.
#[test]
fn commander_card_has_two_columns_and_one_queue() {
    card(false);
}

#[test]
fn commander_card_asks_about_collisions() {
    if collisions_enabled() {
        card(true);
    }
}

fn card(collision_checks: bool) {
    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "termigator-commander-data{}",
        u8::from(collision_checks)
    ));
    let _ = fs::remove_dir_all(&data);
    let left = data.join("left");
    let right_home = data.join("home");
    fs::create_dir_all(left.join("sub")).expect("left sub");
    fs::write(left.join("sub/inner.txt"), "inner").expect("inner");
    fs::write(left.join("left.txt"), "left").expect("left file");
    fs::write(left.join(".hidden"), "hidden").expect("hidden file");
    fs::write(left.join("note.txt"), "note").expect("note file");
    fs::write(left.join("run.jar"), "run").expect("bat file");
    // Windows hides by the file attribute, not by the leading dot.
    #[cfg(windows)]
    assert!(
        std::process::Command::new("attrib")
            .arg("+h")
            .arg(left.join(".hidden"))
            .status()
            .expect("attrib")
            .success()
    );
    fs::write(left.join("copy.txt"), "copy-file").expect("copy file");
    fs::create_dir_all(left.join("copydir")).expect("copydir");
    fs::write(left.join("copydir/in.txt"), "copy-dir").expect("copydir file");
    fs::write(left.join("move.txt"), "move-me").expect("move file");
    fs::write(left.join("skip.txt"), "left-skip").expect("skip source");
    fs::write(left.join("over.txt"), "left-over").expect("overwrite source");
    fs::write(left.join("keycopy.txt"), "key-copy").expect("keyboard copy source");
    fs::write(left.join("keymove.txt"), "key-move").expect("keyboard move source");
    fs::write(left.join("keydel.txt"), "key-delete").expect("keyboard delete source");
    fs::write(left.join("mask.txt"), "mask").expect("mask source");
    fs::write(left.join("skip.bin"), "skip-bin").expect("mask skip source");
    fs::write(left.join("dropfile.txt"), "drop-row").expect("drop row source");
    fs::create_dir_all(right_home.join("sub")).expect("right sub");
    fs::write(right_home.join("right.txt"), "right").expect("right file");
    fs::write(right_home.join("skip.txt"), "home-skip").expect("skip target");
    fs::write(right_home.join("over.txt"), "home-over").expect("overwrite target");
    // Commander collision checks (`--commander-collisions`): hidden `.x` source and targets,
    // plus a visible source for the typed `sub` destination.
    fs::write(left.join(".x"), "NEW").expect("hidden copy source");
    fs::write(left.join("collide.txt"), "NEW-B").expect("typed target source");
    fs::write(right_home.join("sub/collide.txt"), "OLD-B").expect("typed target old");
    for dir in ["cc_a_cancel", "cc_a_skip", "cc_a_over"] {
        fs::create_dir_all(right_home.join(dir)).expect("collision target dir");
        let file = right_home.join(dir).join(".x");
        fs::write(&file, "OLD").expect("hidden target old");
        mark_hidden(&file);
    }
    // Scenario C: a source folder `cdir` copied/moved onto an existing `cdir` target asks.
    for suffix in [
        "cancel",
        "skip",
        "over",
        "move_cancel",
        "move_skip",
        "move_over",
    ] {
        let src = left.join(format!("cc_c_{suffix}_src")).join("cdir");
        fs::create_dir_all(&src).expect("folder collision source");
        fs::write(src.join("new.txt"), "NEW").expect("folder source new");
        fs::write(src.join("same.txt"), "NEW").expect("folder source same");
        let dst = right_home.join(format!("cc_c_{suffix}_dst")).join("cdir");
        fs::create_dir_all(&dst).expect("folder collision target");
        fs::write(dst.join("keep.txt"), "OLD").expect("folder target keep");
        fs::write(dst.join("same.txt"), "OLD").expect("folder target same");
    }

    let left_text = left.display().to_string().replace('\'', "''");
    let config = format!(
        "window:\n  width: 1100\n  height: 800\n  confirm_close: false\n  confirm_close_tab: false\n\
         launch:\n  files_local_dir: '{left_text}'\n"
    );
    let home = right_home.display().to_string();
    let mut args = vec!["--smoke-check=files/CommanderCheck.qml"];
    if collision_checks {
        args.push("--commander-collisions");
    }
    let mut run = common::launch_env(
        &format!("commander{}", u8::from(collision_checks)),
        &config,
        &args,
        &[("HOME", &home), ("USERPROFILE", &home)],
    );
    let status = run.wait(90, |_| {});
    let log = run.log();
    if collision_checks {
        let mut lines = Vec::new();
        for line in log
            .lines()
            .filter(|l| l.contains("termigator commander collision:"))
        {
            eprintln!("{line}");
            lines.push(line);
        }
        let mut problems = Vec::new();
        if !status.success() {
            problems.push(format!("QML exited {status}"));
        }
        for (path, expected) in [
            (right_home.join("cc_a_cancel/.x"), "OLD"),
            (right_home.join("cc_a_skip/.x"), "OLD"),
            (right_home.join("cc_a_over/.x"), "NEW"),
            (right_home.join("sub/collide.txt"), "OLD-B"),
        ] {
            let got = fs::read_to_string(&path).unwrap_or_else(|e| format!("<read failed: {e}>"));
            if got != expected {
                problems.push(format!(
                    "{}: got {got:?}, expected {expected:?}",
                    path.display()
                ));
            }
        }
        for suffix in ["cancel", "skip", "over"] {
            let dst = right_home.join(format!("cc_c_{suffix}_dst")).join("cdir");
            let src = left.join(format!("cc_c_{suffix}_src")).join("cdir");
            check_contents(&mut problems, &dst.join("keep.txt"), "OLD");
            check_contents(
                &mut problems,
                &dst.join("same.txt"),
                if suffix == "over" { "NEW" } else { "OLD" },
            );
            if suffix == "over" {
                check_contents(&mut problems, &dst.join("new.txt"), "NEW");
            } else {
                check_absent(&mut problems, &dst.join("new.txt"));
            }
            check_absent(&mut problems, &dst.join("cdir"));
            check_contents(&mut problems, &src.join("new.txt"), "NEW");
            check_contents(&mut problems, &src.join("same.txt"), "NEW");
        }
        // F6 folder onto an existing folder on this computer: Cancel leaves both sides alone;
        // Skip merges like mc "skip all" (existing names stay, new.txt moves over and leaves
        // the source folder, which keeps same.txt); Overwrite merges and removes the source.
        for suffix in ["move_cancel", "move_skip", "move_over"] {
            let dst = right_home.join(format!("cc_c_{suffix}_dst")).join("cdir");
            let src = left.join(format!("cc_c_{suffix}_src")).join("cdir");
            check_contents(&mut problems, &dst.join("keep.txt"), "OLD");
            check_contents(
                &mut problems,
                &dst.join("same.txt"),
                if suffix == "move_over" { "NEW" } else { "OLD" },
            );
            if suffix == "move_cancel" {
                check_absent(&mut problems, &dst.join("new.txt"));
            } else {
                check_contents(&mut problems, &dst.join("new.txt"), "NEW");
            }
            check_absent(&mut problems, &dst.join("cdir"));
            match suffix {
                "move_cancel" => {
                    check_contents(&mut problems, &src.join("new.txt"), "NEW");
                    check_contents(&mut problems, &src.join("same.txt"), "NEW");
                }
                "move_skip" => {
                    check_absent(&mut problems, &src.join("new.txt"));
                    check_contents(&mut problems, &src.join("same.txt"), "NEW");
                }
                _ => check_absent(&mut problems, &src),
            }
        }
        assert!(
            problems.is_empty(),
            "commander collision checks failed:\n{}\n\ncollision log:\n{}",
            problems.join("\n"),
            lines.join("\n")
        );
        return;
    }
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(
        log.contains("termigator commander smoke: done"),
        "stderr:\n{log}"
    );
    // The KDE style's TabBar trips over a closing tab (as in files_smoke); not ours.
    let ours: String = log
        .lines()
        .filter(|l| !l.contains("org/kde/desktop/TabBar.qml"))
        .collect::<Vec<_>>()
        .join("\n");
    for bad in ["TypeError", "ReferenceError", "qml/files/"] {
        assert!(!ours.contains(bad), "{bad} in stderr:\n{log}");
    }
    // File copy: the original stays and the copy is on the right.
    assert_eq!(
        fs::read_to_string(left.join("copy.txt")).expect("left copy"),
        "copy-file"
    );
    assert_eq!(
        fs::read_to_string(right_home.join("copy.txt")).expect("right copy"),
        "copy-file"
    );
    // Folder copy: both sides have the folder and its file.
    assert_eq!(
        fs::read_to_string(left.join("copydir/in.txt")).expect("left dir"),
        "copy-dir"
    );
    assert_eq!(
        fs::read_to_string(right_home.join("copydir/in.txt")).expect("right dir"),
        "copy-dir"
    );
    // Move: the original is gone and the copy is on the right.
    assert!(!left.join("move.txt").exists(), "move source kept");
    assert_eq!(
        fs::read_to_string(right_home.join("move.txt")).expect("moved copy"),
        "move-me"
    );
    // Skip left the target alone; Overwrite replaced it.
    assert_eq!(
        fs::read_to_string(right_home.join("skip.txt")).expect("skipped target"),
        "home-skip"
    );
    assert!(left.join("skip.txt").exists(), "skipped source gone");
    assert_eq!(
        fs::read_to_string(right_home.join("over.txt")).expect("overwritten target"),
        "left-over"
    );
    assert!(left.join("over.txt").exists(), "overwritten source gone");
    // Right-side copy went left, owned by the right side.
    assert_eq!(
        fs::read_to_string(right_home.join("right.txt")).expect("right original"),
        "right"
    );
    assert_eq!(
        fs::read_to_string(left.join("right.txt")).expect("left copy from right"),
        "right"
    );
    // Keyboard: F5 copied, F6 moved, F7 made the folder, F8 deleted.
    assert_eq!(
        fs::read_to_string(right_home.join("keycopy.txt")).expect("F5 copy"),
        "key-copy"
    );
    assert!(left.join("keycopy.txt").exists(), "F5 source gone");
    assert!(!left.join("keymove.txt").exists(), "F6 source kept");
    assert_eq!(
        fs::read_to_string(right_home.join("keymove.txt")).expect("F6 moved copy"),
        "key-move"
    );
    assert!(left.join("keynewdir").is_dir(), "F7 folder missing");
    assert!(!left.join("keydel.txt").exists(), "F8 did not delete");
    assert!(!right_home.join("right-button-folder").exists());
    assert!(!right_home.join("right-renamed-folder").exists());
    // Destination window: OK copied to the default folder; an edited path + mask copied
    // only the matching file.
    assert_eq!(
        fs::read_to_string(right_home.join("left.txt")).expect("dialog copy"),
        "left"
    );
    assert_eq!(
        fs::read_to_string(right_home.join("sub/mask.txt")).expect("masked copy"),
        "mask"
    );
    assert!(
        !right_home.join("sub/skip.bin").exists(),
        "masked-out file copied"
    );
    assert!(
        left.join("mask.txt").exists() && left.join("skip.bin").exists(),
        "masked copy source gone"
    );
    // Shift+F5 copied under a new name beside the original; the original stayed.
    assert_eq!(
        fs::read_to_string(left.join("left.txt")).expect("left original"),
        "left"
    );
    assert_eq!(
        fs::read_to_string(left.join("left-copy.txt")).expect("Shift+F5 copy"),
        "left"
    );
    // Drag and drop onto a folder row put the file inside that folder.
    assert_eq!(
        fs::read_to_string(right_home.join("sub/dropfile.txt")).expect("drop onto folder row"),
        "drop-row"
    );
}

fn check_contents(problems: &mut Vec<String>, path: &std::path::Path, expected: &str) {
    let got = fs::read_to_string(path).unwrap_or_else(|e| format!("<read failed: {e}>"));
    if got != expected {
        problems.push(format!(
            "{}: got {got:?}, expected {expected:?}",
            path.display()
        ));
    }
}

fn check_absent(problems: &mut Vec<String>, path: &std::path::Path) {
    if path.exists() {
        problems.push(format!("{}: should not exist", path.display()));
    }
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

fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_string_lossy()
        .split(':')
        .map(|d| std::path::Path::new(d).join(name))
        .find(|p| p.is_file())
}

/// Upload and download moves of the Commander card against a stand-in ssh/scp: the "host" is
/// this machine (as in files_smoke), so the real scp argv and host_move checks run end to end.
#[test]
fn commander_host_upload_and_download_moves() {
    host_card(false);
}

#[test]
fn commander_host_asks_about_collisions() {
    if collisions_enabled() {
        host_card(true);
    }
}

fn host_card(collision_checks: bool) {
    let (Some(scp), Some(sftp)) = (which("scp"), which("sftp")) else {
        eprintln!("skipped: needs scp and sftp");
        return;
    };
    let sftp_server = [
        "/usr/lib/ssh/sftp-server",
        "/usr/lib/openssh/sftp-server",
        "/usr/libexec/openssh/sftp-server",
    ]
    .into_iter()
    .find(|p| std::path::Path::new(p).is_file());
    let Some(sftp_server) = sftp_server else {
        eprintln!("skipped: needs sftp-server");
        return;
    };
    let data = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "termigator-commander-host{}",
        u8::from(collision_checks)
    ));
    let _ = fs::remove_dir_all(&data);
    let big = pseudo_random(3 * 1024 * 1024);
    let left = data.join("left");
    let remote = data.join("remote");
    let remote_b = data.join("remoteB");
    let sync_local = data.join("synclocal");
    let sync_remote = data.join("syncremote");
    let bin = data.join("bin");
    fs::create_dir_all(left.join("clashdir")).expect("left clashdir");
    fs::create_dir_all(remote.join("clashdir")).expect("remote clashdir");
    fs::create_dir_all(remote.join("dst/hclashdir")).expect("remote dst clashdir");
    fs::create_dir_all(remote.join("hcopydir")).expect("host copydir");
    fs::create_dir_all(remote.join("hclashdir")).expect("host clashdir");
    fs::create_dir_all(remote.join("relaycopydir")).expect("relay copydir");
    fs::create_dir_all(remote.join("relayclashdir")).expect("relay clash source");
    fs::create_dir_all(remote_b.join("relayclashdir")).expect("relay clash target");
    fs::create_dir_all(&sync_local).expect("sync local");
    fs::create_dir_all(&sync_remote).expect("sync remote");
    fs::create_dir_all(&bin).expect("bin");
    fs::write(left.join("up.txt"), "upload-me").expect("up");
    fs::write(left.join("clashdir/new.txt"), "new").expect("left clash");
    // A merge that would go through a link inside the folder on the host.
    fs::create_dir_all(left.join("clash_linked/sub")).expect("left linked");
    fs::write(left.join("clash_linked/sub/new.txt"), "new").expect("left linked file");
    fs::create_dir_all(remote.join("clash_linked")).expect("remote linked");
    fs::create_dir_all(data.join("outside")).expect("outside");
    #[cfg(unix)]
    std::os::unix::fs::symlink(data.join("outside"), remote.join("clash_linked/sub"))
        .expect("link inside");
    for (name, local, remote_text) in [
        ("clash_up_cancel.txt", "local-up-cancel", "remote-up-cancel"),
        ("clash_up_skip.txt", "local-up-skip", "remote-up-skip"),
        ("clash_up_over.txt", "local-up-over", "remote-up-over"),
        (
            "clash_down_cancel.txt",
            "local-down-cancel",
            "remote-down-cancel",
        ),
        ("clash_down_skip.txt", "local-down-skip", "remote-down-skip"),
        ("clash_down_over.txt", "local-down-over", "remote-down-over"),
    ] {
        fs::write(left.join(name), local).expect("local clash file");
        fs::write(remote.join(name), remote_text).expect("remote clash file");
    }
    fs::write(remote.join("hdel_no.txt"), "keep-no").expect("host delete No file");
    fs::write(remote.join("hdel_yes.txt"), "delete-yes").expect("host delete Yes file");
    fs::create_dir_all(remote.join("hdeldir")).expect("host delete dir");
    fs::write(remote.join("hdeldir/inside.txt"), "dir-child").expect("host delete dir file");
    fs::create_dir_all(remote.join("hrenamedir")).expect("host rename dir");
    fs::write(remote.join("hrenamedir/child.txt"), "renamed-child").expect("host rename dir file");
    fs::write(remote.join("hrename_target.txt"), "target-keep").expect("host rename target");
    fs::write(remote.join("hcollide.txt"), "collide-keep").expect("host rename source");
    fs::write(remote.join("hguard.txt"), "guard-keep").expect("host held guard file");
    fs::write(remote.join("down.txt"), "download-me").expect("down");
    #[cfg(unix)]
    std::os::unix::fs::symlink(remote.join("down.txt"), remote.join("hlink.txt"))
        .expect("host symlink");
    fs::write(remote.join("clashdir/old.txt"), "old").expect("remote clash");
    fs::write(remote.join("dst/hclashdir/old.txt"), "old").expect("host target clash");
    fs::write(remote.join("hcopy.txt"), "host-copy").expect("host copy");
    fs::write(remote.join("hcopydir/in.txt"), "host-copy-dir").expect("host copydir file");
    fs::write(remote.join("hmove.txt"), "host-move").expect("host move");
    fs::write(remote.join("hclashdir/new.txt"), "new").expect("host clash source");
    fs::write(remote.join("relaycopy.txt"), "relay-copy").expect("relay copy");
    fs::write(remote.join("relaycopydir/in.txt"), "relay-copy-dir").expect("relay copydir file");
    fs::write(remote.join("relaymove.txt"), "relay-move").expect("relay move");
    fs::write(remote.join("relayclashdir/new.txt"), "relay-clash-new")
        .expect("relay clash source file");
    fs::write(remote_b.join("relayclashdir/old.txt"), "relay-clash-old")
        .expect("relay clash target file");
    fs::write(sync_local.join("l_only.txt"), "sync-from-local").expect("sync local file");
    fs::write(sync_remote.join("r_only.txt"), "sync-from-remote").expect("sync remote file");
    // Commander card gaps: chmod from the card, Retry / Resume in TransfersView, drag and
    // drop between the host column and this computer, and files dropped from a file manager.
    fs::write(left.join("drop_up.txt"), "dropped-up").expect("drop upload source");
    fs::write(left.join("retry_up.txt"), "retry-me").expect("retry source");
    fs::write(left.join("SLOW"), "x").expect("slow marker");
    fs::create_dir_all(left.join("resume")).expect("resume dir");
    fs::create_dir_all(left.join("droptarget")).expect("drop target dir");
    fs::write(remote.join("dragdown.txt"), "drag-down").expect("drag down source");
    fs::write(left.join("FAIL_ALL"), "").expect("force failure marker");
    fs::write(remote.join("hperm.txt"), "perm").expect("perm file");
    fs::create_dir_all(remote.join("hpermdir")).expect("perm dir");
    fs::write(remote.join("hpermdir/inner.txt"), "perm inner").expect("perm inner");
    fs::write(remote.join("rbig.bin"), &big).expect("resume remote");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(remote.join("hperm.txt"), fs::Permissions::from_mode(0o644))
            .expect("mode file");
        fs::set_permissions(remote.join("hpermdir"), fs::Permissions::from_mode(0o755))
            .expect("mode dir");
        fs::set_permissions(
            remote.join("hpermdir/inner.txt"),
            fs::Permissions::from_mode(0o644),
        )
        .expect("mode inner");
    }
    // Commander collision checks: hidden `.x` (sources and targets), typed `sub` targets,
    // per-route sources for the visible-file cases.
    for dir in [
        left.join("ch_up_src"),
        remote.join("ch_down_src"),
        remote.join("ch_relay_src"),
        remote.join("ch_same_src"),
    ] {
        fs::create_dir_all(dir).expect("collision source dir");
    }
    fs::write(left.join("ch_up_src/.x"), "NEW").expect("upload hidden source");
    fs::write(left.join("ch_up_src/b_up.txt"), "NEW-B").expect("upload typed source");
    fs::write(remote.join("ch_down_src/.x"), "NEW").expect("download hidden source");
    fs::write(remote.join("ch_down_src/b_down.txt"), "NEW-B").expect("download typed source");
    fs::write(remote.join("ch_relay_src/.x"), "NEW").expect("relay hidden source");
    fs::write(remote.join("ch_relay_src/b_relay.txt"), "NEW-B").expect("relay typed source");
    fs::write(remote.join("ch_same_src/.x"), "NEW").expect("same host hidden source");
    fs::write(remote.join("ch_same_src/b_same.txt"), "NEW-B").expect("same host typed source");
    for base in [&left, &remote, &remote_b] {
        for dir in [
            "ch_up_a_cancel",
            "ch_up_a_skip",
            "ch_up_a_over",
            "ch_down_a_cancel",
            "ch_down_a_skip",
            "ch_down_a_over",
            "ch_relay_a_cancel",
            "ch_relay_a_skip",
            "ch_relay_a_over",
            "ch_same_a_cancel",
            "ch_same_a_skip",
            "ch_same_a_over",
        ] {
            fs::create_dir_all(base.join(dir)).expect("collision target dir");
            let file = base.join(dir).join(".x");
            fs::write(&file, "OLD").expect("hidden target old");
            mark_hidden(&file);
        }
    }
    for (dir, name, old) in [
        ("remote/ch_up_b_dst/sub", "b_up.txt", "OLD-B"),
        ("remote/ch_down_b_dst/sub", "b_down.txt", "OLD-B"),
        ("remoteB/ch_relay_b_dst/sub", "b_relay.txt", "OLD-B"),
        ("remote/ch_same_b_dst/sub", "b_same.txt", "OLD-B"),
        ("left/ch_down_b_dst/sub", "b_down.txt", "OLD-B"),
    ] {
        let under = match dir.split_once('/') {
            Some(("left", rest)) => left.join(rest),
            Some(("remote", rest)) => remote.join(rest),
            Some(("remoteB", rest)) => remote_b.join(rest),
            _ => unreachable!("fixture base {dir}"),
        };
        fs::create_dir_all(&under).expect("typed target dir");
        fs::write(under.join(name), old).expect("typed target old");
    }
    // Scenario C: a folder `cdir` copied/moved onto an existing `cdir` target asks on every
    // route; Skip/Cancel leave the target alone, Overwrite merges without a nested folder.
    // A folder move asks the same clash question, then the move confirmation: Cancel/Skip
    // leave both sides alone, Overwrite merges and removes the source.
    for (src_base, dst_base, prefix) in [
        (&left, &remote, "ch_up"),
        (&remote, &left, "ch_down"),
        (&remote, &remote_b, "ch_relay"),
        (&remote, &remote, "ch_same"),
    ] {
        for suffix in [
            "cancel",
            "skip",
            "over",
            "move_cancel",
            "move_skip",
            "move_over",
        ] {
            let src = src_base
                .join(format!("{prefix}_c_{suffix}_src"))
                .join("cdir");
            fs::create_dir_all(&src).expect("folder collision source");
            fs::write(src.join("new.txt"), "NEW").expect("folder source new");
            fs::write(src.join("same.txt"), "NEW").expect("folder source same");
            let dst = dst_base
                .join(format!("{prefix}_c_{suffix}_dst"))
                .join("cdir");
            fs::create_dir_all(&dst).expect("folder collision target");
            fs::write(dst.join("keep.txt"), "OLD").expect("folder target keep");
            fs::write(dst.join("same.txt"), "OLD").expect("folder target same");
        }
    }
    let remote_path = remote.display();
    let left_path = left.display();
    common::write_executable(
        &bin.join("ssh"),
        &format!(
            "#!/bin/sh\nsub=\nfor a in \"$@\"; do last=\"$a\"; [ \"$a\" = -s ] && sub=1; done\n\
             case \"$*\" in *u@locked*) [ \"$SSHPASS\" = open-sesame ] || {{ echo 'u@locked: Permission denied (publickey,password).' >&2; exit 255; }};; esac\n\
             case \"$*\" in *u@win*) case \"$last\" in powershell\\ *) printf '@@TERMIGATOR-LS@@\\n/C:/test\\nL\\n-rw-r--r-- 1 1 1 3 Jan 1 12:00 one.txt\\n'; exit 0;; *) exit 1;; esac;; esac\n\
             if [ -n \"$sub\" ]; then\n\
               [ -e '{remote_path}/FAIL_ALL' ] && {{ echo 'forced failure' >&2; exit 1; }}\n\
               [ -e '{remote_path}/SLOW' ] && {{ [ -e '{left_path}/resume/rbig.bin' ] || head -c 1048576 '{remote_path}/rbig.bin' >'{left_path}/resume/rbig.bin'; sleep 3; }}\n\
               exec {sftp_server}\n\
             fi\nexec sh -c \"$last\"\n"
        ),
    );
    common::write_executable(&bin.join("sshpass"), "#!/bin/sh\nshift\nexec \"$@\"\n");
    for (name, real) in [("scp", &scp), ("sftp", &sftp)] {
        common::write_executable(
            &bin.join(name),
            &format!(
                "#!/bin/sh\nexec {} -S {}/ssh \"$@\"\n",
                real.display(),
                bin.display()
            ),
        );
    }
    let config = format!(
        "window:\n  width: 1100\n  height: 800\n  confirm_close: false\n  confirm_close_tab: false\n\
         launch:\n  files_local_dir: '{}'\n\
         connections:\n- {{label: box, host: h, user: u, environment: production}}\n- {{label: box2, host: h, user: v}}\n- {{label: locked, host: locked, user: u}}\n",
        left.display().to_string().replace('\'', "''")
    );
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let config_dir = data.join("config");
    fs::create_dir_all(&config_dir).expect("config dir");
    fs::write(config_dir.join("config.yaml"), &config).expect("config.yaml");
    let socket = std::env::temp_dir().join(format!(
        "termigator-commander-host-{}-{}.sock",
        std::process::id(),
        u8::from(collision_checks)
    ));
    let runtime = data.join("runtime");
    fs::create_dir_all(&runtime).expect("runtime dir");
    let log_path = data.join("stderr.log");
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_termigator"));
    command
        .arg("--smoke-check=files/CommanderHostCheck.qml")
        .current_dir(&data);
    if collision_checks {
        command.arg("--commander-collisions");
    }
    let mut child = command
        .env("PATH", &path)
        .env("HOME", &data)
        .env("QT_QPA_PLATFORM", "offscreen")
        .env("QT_QPA_PLATFORMTHEME", "")
        .env("QT_QUICK_BACKEND", "software")
        .env("QT_FORCE_STDERR_LOGGING", "1")
        .env("TERMIGATOR_SMOKE_TEST", data.join("shot.png"))
        .env("TERMIGATOR_CONFIG_DIR", &config_dir)
        .env("TERMIGATOR_CONTROL_SOCKET", &socket)
        .env("XDG_CACHE_HOME", data.join("cache"))
        .env("XDG_RUNTIME_DIR", &runtime)
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create(&log_path).expect("log"))
        .spawn()
        .expect("spawn termigator");
    let deadline = std::time::Instant::now()
        + std::time::Duration::from_secs(if collision_checks { 300 } else { 120 });
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait") {
            break status;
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
    if collision_checks {
        let mut lines = Vec::new();
        for line in log
            .lines()
            .filter(|l| l.contains("termigator commander collision:"))
        {
            eprintln!("{line}");
            lines.push(line);
        }
        let mut problems = Vec::new();
        if !status.success() {
            problems.push(format!("QML exited {status}"));
        }
        for (path, expected) in [
            (remote.join("ch_up_a_cancel/.x"), "OLD"),
            (remote.join("ch_up_a_skip/.x"), "OLD"),
            (remote.join("ch_up_a_over/.x"), "NEW"),
            (remote.join("ch_up_b_dst/sub/b_up.txt"), "OLD-B"),
            (left.join("ch_down_a_cancel/.x"), "OLD"),
            (left.join("ch_down_a_skip/.x"), "OLD"),
            (left.join("ch_down_a_over/.x"), "NEW"),
            (left.join("ch_down_b_dst/sub/b_down.txt"), "OLD-B"),
            (remote_b.join("ch_relay_a_cancel/.x"), "OLD"),
            (remote_b.join("ch_relay_a_skip/.x"), "OLD"),
            (remote_b.join("ch_relay_a_over/.x"), "NEW"),
            (remote_b.join("ch_relay_b_dst/sub/b_relay.txt"), "OLD-B"),
            (remote.join("ch_same_a_cancel/.x"), "OLD"),
            (remote.join("ch_same_a_skip/.x"), "OLD"),
            (remote.join("ch_same_a_over/.x"), "NEW"),
            (remote.join("ch_same_b_dst/sub/b_same.txt"), "OLD-B"),
        ] {
            let got = fs::read_to_string(&path).unwrap_or_else(|e| format!("<read failed: {e}>"));
            if got != expected {
                problems.push(format!(
                    "{}: got {got:?}, expected {expected:?}",
                    path.display()
                ));
            }
        }
        for (src_base, dst_base, prefix) in [
            (&left, &remote, "ch_up"),
            (&remote, &left, "ch_down"),
            (&remote, &remote_b, "ch_relay"),
            (&remote, &remote, "ch_same"),
        ] {
            for suffix in ["cancel", "skip", "over"] {
                let dst = dst_base
                    .join(format!("{prefix}_c_{suffix}_dst"))
                    .join("cdir");
                let src = src_base
                    .join(format!("{prefix}_c_{suffix}_src"))
                    .join("cdir");
                check_contents(&mut problems, &dst.join("keep.txt"), "OLD");
                check_contents(
                    &mut problems,
                    &dst.join("same.txt"),
                    if suffix == "over" { "NEW" } else { "OLD" },
                );
                if suffix == "over" {
                    check_contents(&mut problems, &dst.join("new.txt"), "NEW");
                } else {
                    check_absent(&mut problems, &dst.join("new.txt"));
                }
                check_absent(&mut problems, &dst.join("cdir"));
                check_contents(&mut problems, &src.join("new.txt"), "NEW");
                check_contents(&mut problems, &src.join("same.txt"), "NEW");
            }
            for suffix in ["move_cancel", "move_skip", "move_over"] {
                let dst = dst_base
                    .join(format!("{prefix}_c_{suffix}_dst"))
                    .join("cdir");
                let src = src_base
                    .join(format!("{prefix}_c_{suffix}_src"))
                    .join("cdir");
                check_contents(&mut problems, &dst.join("keep.txt"), "OLD");
                check_contents(
                    &mut problems,
                    &dst.join("same.txt"),
                    if suffix == "move_over" { "NEW" } else { "OLD" },
                );
                if suffix == "move_over" {
                    check_contents(&mut problems, &dst.join("new.txt"), "NEW");
                } else {
                    check_absent(&mut problems, &dst.join("new.txt"));
                }
                check_absent(&mut problems, &dst.join("cdir"));
                if suffix == "move_over" {
                    check_absent(&mut problems, &src);
                } else {
                    check_contents(&mut problems, &src.join("new.txt"), "NEW");
                    check_contents(&mut problems, &src.join("same.txt"), "NEW");
                }
            }
        }
        assert!(
            problems.is_empty(),
            "commander host collision checks failed:\n{}\n\ncollision log:\n{}",
            problems.join("\n"),
            lines.join("\n")
        );
        return;
    }
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(
        log.contains("termigator commander host smoke: done"),
        "stderr:\n{log}"
    );
    for bad in ["TypeError", "ReferenceError", "qml/files/"] {
        assert!(!log.contains(bad), "{bad} in stderr:\n{log}");
    }
    // Host View downloaded its private copy without uploading anything back.
    let view_root = data.join("cache/termigator/view");
    let view_copy = fs::read_dir(&view_root)
        .expect("view cache")
        .filter_map(Result::ok)
        .map(|e| e.path().join("down.txt"))
        .find(|p| p.is_file());
    assert_eq!(
        fs::read_to_string(view_copy.expect("view copy")).expect("view copy"),
        "download-me"
    );
    // The upload move reached the host and removed the source.
    assert_eq!(
        fs::read_to_string(remote.join("up.txt")).expect("uploaded"),
        "upload-me"
    );
    assert!(!left.join("up.txt").exists(), "upload source kept");
    // The download move reached the computer and removed the host source.
    assert_eq!(
        fs::read_to_string(left.join("down.txt")).expect("downloaded"),
        "download-me"
    );
    assert!(!remote.join("down.txt").exists(), "download source kept");
    // The folder clash left both sides alone.
    assert_eq!(
        fs::read_to_string(remote.join("clashdir/old.txt")).expect("remote clash"),
        "old"
    );
    assert_eq!(
        fs::read_dir(data.join("outside")).expect("outside").count(),
        0,
        "the upload went through the link"
    );
    assert_eq!(
        fs::read_to_string(left.join("clashdir/new.txt")).expect("left clash"),
        "new"
    );
    // Same-host copy: originals stay and copies appear in dst.
    assert_eq!(
        fs::read_to_string(remote.join("hcopy.txt")).expect("host origin"),
        "host-copy"
    );
    assert_eq!(
        fs::read_to_string(remote.join("dst/hcopy.txt")).expect("host copy"),
        "host-copy"
    );
    assert_eq!(
        fs::read_to_string(remote.join("hcopydir/in.txt")).expect("host origin dir"),
        "host-copy-dir"
    );
    assert_eq!(
        fs::read_to_string(remote.join("dst/hcopydir/in.txt")).expect("host copy dir"),
        "host-copy-dir"
    );
    // Same-host move: the original is gone and the copy is in dst.
    assert!(!remote.join("hmove.txt").exists(), "host move source kept");
    assert_eq!(
        fs::read_to_string(remote.join("dst/hmove.txt")).expect("host moved"),
        "host-move"
    );
    // Same-host folder clash left both folders alone.
    assert_eq!(
        fs::read_to_string(remote.join("hclashdir/new.txt")).expect("host clash source"),
        "new"
    );
    assert_eq!(
        fs::read_to_string(remote.join("dst/hclashdir/old.txt")).expect("host clash target"),
        "old"
    );
    assert!(
        !remote.join("dst/hclashdir/new.txt").exists(),
        "clash copied"
    );
    // Relay between the two hosts: copies appear on host B, originals stay on host A (F5).
    assert_eq!(
        fs::read_to_string(remote.join("relaycopy.txt")).expect("relay source"),
        "relay-copy"
    );
    assert_eq!(
        fs::read_to_string(remote_b.join("relaycopy.txt")).expect("relayed copy"),
        "relay-copy"
    );
    assert_eq!(
        fs::read_to_string(remote.join("relaycopydir/in.txt")).expect("relay dir source"),
        "relay-copy-dir"
    );
    assert_eq!(
        fs::read_to_string(remote_b.join("relaycopydir/in.txt")).expect("relayed dir copy"),
        "relay-copy-dir"
    );
    // F6 move: the original on host A is gone and the copy is on host B.
    assert!(!remote.join("relaymove.txt").exists(), "relay source kept");
    assert_eq!(
        fs::read_to_string(remote_b.join("relaymove.txt")).expect("relayed move"),
        "relay-move"
    );
    // A folder clash on the destination blocks the whole relay.
    assert_eq!(
        fs::read_to_string(remote.join("relayclashdir/new.txt")).expect("relay clash source"),
        "relay-clash-new"
    );
    assert_eq!(
        fs::read_to_string(remote_b.join("relayclashdir/old.txt")).expect("relay clash target"),
        "relay-clash-old"
    );
    assert!(
        !remote_b.join("relayclashdir/new.txt").exists(),
        "relay clash copied"
    );
    // Synchronize: upload copied the local-only file, download copied the remote-only file.
    assert_eq!(
        fs::read_to_string(sync_remote.join("l_only.txt")).expect("synced upload"),
        "sync-from-local"
    );
    assert_eq!(
        fs::read_to_string(sync_local.join("r_only.txt")).expect("synced download"),
        "sync-from-remote"
    );
    // File clashes on a host: Cancel and Skip left both sides alone; Overwrite replaced
    // the target on the other side while the source stayed.
    for (name, local, remote_text) in [
        ("clash_up_cancel.txt", "local-up-cancel", "remote-up-cancel"),
        ("clash_up_skip.txt", "local-up-skip", "remote-up-skip"),
    ] {
        assert_eq!(
            fs::read_to_string(left.join(name)).expect("upload clash source"),
            local
        );
        assert_eq!(
            fs::read_to_string(remote.join(name)).expect("upload clash target"),
            remote_text
        );
    }
    assert_eq!(
        fs::read_to_string(remote.join("clash_up_over.txt")).expect("upload overwrite target"),
        "local-up-over"
    );
    assert_eq!(
        fs::read_to_string(left.join("clash_up_over.txt")).expect("upload overwrite source"),
        "local-up-over"
    );
    for (name, local, remote_text) in [
        (
            "clash_down_cancel.txt",
            "local-down-cancel",
            "remote-down-cancel",
        ),
        ("clash_down_skip.txt", "local-down-skip", "remote-down-skip"),
    ] {
        assert_eq!(
            fs::read_to_string(left.join(name)).expect("download clash target"),
            local
        );
        assert_eq!(
            fs::read_to_string(remote.join(name)).expect("download clash source"),
            remote_text
        );
    }
    assert_eq!(
        fs::read_to_string(left.join("clash_down_over.txt")).expect("download overwrite target"),
        "remote-down-over"
    );
    assert_eq!(
        fs::read_to_string(remote.join("clash_down_over.txt")).expect("download overwrite source"),
        "remote-down-over"
    );
    // F8 on the host: No kept the file; Yes removed a file and a non-empty folder.
    assert_eq!(
        fs::read_to_string(remote.join("hdel_no.txt")).expect("host delete No kept file"),
        "keep-no"
    );
    assert!(
        !remote.join("hdel_yes.txt").exists(),
        "host F8 Yes kept file"
    );
    assert!(!remote.join("hdeldir").exists(), "host F8 Yes kept folder");
    // F7 made a folder; F2 renamed a non-empty folder (contents kept) and refused a clash.
    assert!(remote.join("hnewdir").is_dir(), "host F7 folder missing");
    assert!(
        !remote.join("hrenamedir").exists(),
        "host F2 old folder kept"
    );
    assert_eq!(
        fs::read_to_string(remote.join("hrenamedir2/child.txt")).expect("host F2 renamed child"),
        "renamed-child"
    );
    assert_eq!(
        fs::read_to_string(remote.join("hrename_target.txt")).expect("host F2 clash target"),
        "target-keep"
    );
    assert_eq!(
        fs::read_to_string(remote.join("hcollide.txt")).expect("host F2 clash source"),
        "collide-keep"
    );
    // The held guard refused the rename after the folder changed under the prompt.
    assert!(
        !remote.join("hguard.txt").exists(),
        "held guard kept old name"
    );
    assert!(
        !remote.join("hguard_new.txt").exists(),
        "held guard renamed a stale row"
    );
    assert_eq!(
        fs::read_to_string(remote.join("hguard_moved.txt")).expect("held guard moved file"),
        "guard-keep"
    );
    // The relay folders are cleaned up: the cache base stays, empty.
    let relay_dir = data.join("cache/termigator/relay");
    assert!(relay_dir.is_dir(), "relay base not created");
    let left_over: Vec<_> = fs::read_dir(&relay_dir)
        .expect("relay dir")
        .filter_map(Result::ok)
        .map(|e| e.file_name())
        .collect();
    assert!(left_over.is_empty(), "relay leftovers: {left_over:?}");
    // Retry in TransfersView retried the failed upload once the failure was gone.
    assert!(!remote.join("FAIL_ALL").exists(), "FAIL_ALL marker left");
    assert!(!remote.join("SLOW").exists(), "SLOW marker left");
    assert_eq!(
        fs::read_to_string(left.join("retry_up.txt")).expect("retry source"),
        "retry-me"
    );
    assert_eq!(
        fs::read_to_string(remote.join("retry_up.txt")).expect("retried upload"),
        "retry-me"
    );
    // Resume in TransfersView finished the interrupted download with sftp reget.
    assert_eq!(
        fs::read(left.join("resume/rbig.bin")).expect("resumed download"),
        big
    );
    // Dragged from the host column onto a local folder row, and file URLs dropped onto the host.
    assert_eq!(
        fs::read_to_string(remote.join("dragdown.txt")).expect("dragdown source"),
        "drag-down"
    );
    assert_eq!(
        fs::read_to_string(left.join("droptarget/dragdown.txt")).expect("host drop download"),
        "drag-down"
    );
    assert_eq!(
        fs::read_to_string(remote.join("dst/drop_up.txt")).expect("external drop upload"),
        "dropped-up"
    );
    // chmod from the card: file mode, folder mode without recursion, then recursive.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: PathBuf| fs::metadata(p).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode(remote.join("hperm.txt")), 0o600, "chmod file");
        assert_eq!(mode(remote.join("hpermdir")), 0o700, "chmod folder");
        assert_eq!(
            mode(remote.join("hpermdir/inner.txt")),
            0o700,
            "chmod recursive"
        );
    }
    // The sftp resume batch file is removed however the job ended.
    let runtime_termigator = runtime.join("termigator");
    if runtime_termigator.is_dir() {
        let left: Vec<String> = fs::read_dir(&runtime_termigator)
            .expect("runtime termigator")
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            left.iter().all(|n| !n.starts_with("termigator-resume-")),
            "sftp batch leftovers: {left:?}"
        );
    }
}

/// The Commander is there for everyone (`qml/files/CommanderAvailableCheck.qml`), also with the
/// switch of earlier versions saved as off.
#[test]
fn commander_ignores_the_old_switch() {
    let config = "window:\n  commander_experimental: false\nconnections:\n- {label: web, host: h, user: u}\n";
    let mut run = common::launch(
        "commander-available",
        config,
        &["--smoke-check=files/CommanderAvailableCheck.qml"],
    );
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(
        log.contains("termigator commander available: done"),
        "stderr:\n{log}"
    );
}

/// The collision checks (the data-loss fix W4) run by default; `TERMIGATOR_COMMANDER_COLLISIONS=0`
/// turns them off.
fn collisions_enabled() -> bool {
    std::env::var("TERMIGATOR_COMMANDER_COLLISIONS").as_deref() != Ok("0")
}
