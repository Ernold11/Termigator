//! An RDP tab offscreen (`qml/rdp/RdpCheck.qml`), with no server: on Windows the Remote Desktop
//! control fails on a closed local port
//! (offscreen it has no window to start in; then the tab says so), elsewhere the tab says that it needs Windows.

mod common;

use termigator as _;

#[test]
fn an_rdp_tab_ends_with_a_reason_reconnects_and_closes() {
    let mut run = common::launch(
        "rdp-tab",
        "window: {confirm_close: false, confirm_close_tab: false, new_tab_picker: false}\n",
        &["--smoke-check=rdp/RdpCheck.qml"],
    );
    let status = run.wait(90, |_| {});
    let log = run.log();
    assert!(
        status.success() && log.contains("termigator rdp: ok"),
        "exit {status}, stderr:\n{log}"
    );
}
