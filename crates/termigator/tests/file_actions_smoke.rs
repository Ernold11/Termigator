//! `FileActions` (`qml/files/FileActionsCheck.qml`): remote mkdir / rename / deleteRows ask their
//! dialog while the folder is busy and queue the work until idle, two `whenIdle` works run in
//! order, the local mkdir control waits for busy to end, and the shared navigation queue keeps
//! the last target (user goTo/goUp over follow) after pending work.

mod common;

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

#[test]
fn file_actions_ask_and_queue_while_busy() {
    let log = common::run_check(
        "files-file-actions",
        "window: {width: 900}\n",
        "files/FileActionsCheck.qml",
    );
    assert!(!log.contains("FAILED"), "stderr:\n{log}");
    assert!(log.contains("file actions check: done"), "stderr:\n{log}");
}
