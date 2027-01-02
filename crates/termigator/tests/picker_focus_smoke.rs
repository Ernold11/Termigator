//! The keyboard after the connection picker closes, offscreen (`qml/panes/PickerFocusCheck.qml`):
//! the tab it opened takes the keys without a click (Termigator #22), Escape gives them back; and a session
//! ending in a hidden tab while another window is in use does not take them.

mod common;

use termigator as _;

#[test]
fn a_tab_opened_from_the_picker_has_the_keyboard() {
    let mut run = common::launch(
        "picker-focus",
        "window: {confirm_close: false, confirm_close_tab: false}\n",
        &["--smoke-check=panes/PickerFocusCheck.qml"],
    );
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(
        status.success() && log.contains("termigator picker focus: ok"),
        "exit {status}, stderr:\n{log}"
    );
}
