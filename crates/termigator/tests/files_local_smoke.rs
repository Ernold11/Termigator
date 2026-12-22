//! `FilesCore` showing this computer (`qml/files/FilesLocalCheck.qml`): the work runs off the
//! window's thread, and a change made by another program is listed without asking.

mod common;

use std::fs;

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

#[test]
fn this_computer_is_listed_and_watched() {
    let mut run = common::launch(
        "c1-files-local",
        "window: {width: 1100}\n",
        &["--smoke-check=files/FilesLocalCheck.qml"],
    );
    // The launcher made the directory afresh; the check retries until it lists these.
    let dir = run.shot.with_file_name("local");
    fs::create_dir_all(dir.join("sub")).expect("sub");
    fs::write(dir.join("a.txt"), "a").expect("a");
    fs::write(dir.join(".hid"), "h").expect("hid");
    fs::write(dir.join("note.txt"), "note").expect("note");
    fs::write(dir.join("run.jar"), "run").expect("bat");
    // A folder this user cannot list, beside the test folder (not in the listing).
    #[cfg(unix)]
    let denied = run.shot.with_file_name("denied");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir(&denied).expect("denied");
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).expect("denied chmod");
    }
    let (made, outside) = (dir.join("made"), dir.join("outside.txt"));
    let status = run.wait(60, |_| {
        // Well after the listing that follows the new folder: only the watcher can see it.
        if made.is_dir() && !outside.exists() {
            std::thread::sleep(std::time::Duration::from_secs(1));
            fs::write(&outside, "x").expect("outside");
        }
    });
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&denied, fs::Permissions::from_mode(0o700));
    }
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(
        log.contains("termigator files local smoke: done"),
        "stderr:\n{log}"
    );
    let moved = fs::read_to_string(dir.join("sub/a.txt"));
    assert_eq!(moved.expect("moved by the queue"), "a");
    assert!(!dir.join("a.txt").exists());
}
