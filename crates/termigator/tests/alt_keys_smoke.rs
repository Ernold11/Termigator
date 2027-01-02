//! `qml/terminal/AltKeysSmoke.qml` offscreen: Alt+letter reaches the terminal next to the Files
//! panel's buttons, and the window's own Alt keys still work.
// The terminals run `stty` and `cat -v`; the key routing is the same QML on every platform.
mod common;

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

#[test]
fn alt_letters_reach_the_terminal() {
    // org.kde.desktop: the style that gives every button with a text an Alt+letter.
    let config = "window: {width: 1100, quick_style: org.kde.desktop, confirm_close: false, confirm_close_tab: false}\n\
         shortcuts:\n  view.next_tab: [Ctrl+Tab, Alt+H]\n";
    let check = "terminal/AltKeysSmoke.qml";
    let log = if cfg!(windows) {
        let Some(bash) = common::git_bash() else {
            return;
        };
        let path = common::git_bash_path(&bash, None);
        let inner = termigator_core::shell::join(&[
            bash.to_str().expect("UTF-8 Git bash path"),
            "-c",
            "stty -icanon -echo; printf 'ready:'; exec cat -v",
        ]);
        let mut run = common::launch_env(
            "alt-keys",
            config,
            &[
                &format!("--smoke-check={check}"),
                &format!("--alt-keys-inner={inner}"),
            ],
            &[("PATH", path.to_str().expect("UTF-8 test PATH"))],
        );
        let status = run.wait(60, |_| {});
        let log = run.log();
        assert!(status.success(), "exit {status}, stderr:\n{log}");
        log
    } else {
        common::run_check("alt-keys", config, check)
    };
    assert!(log.contains("alt keys check: done"), "stderr:\n{log}");
}
