//! `FileMenu.qml` (`qml/files/FileMenuCheck.qml`): every entry's id → files/commander shortcut
//! equals the canonical action table in core (`actions::files_menu_shortcuts`).

mod common;

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

#[test]
fn file_menu_shortcuts_match_actions() {
    let log = common::run_check(
        "files-file-menu",
        "window: {width: 900}\n",
        "files/FileMenuCheck.qml",
    );
    assert!(!log.contains("FAILED"), "stderr:\n{log}");
    assert!(log.contains("file menu check: done"), "stderr:\n{log}");
}
