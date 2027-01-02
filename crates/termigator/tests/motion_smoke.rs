//! The Hosts / Files panel slides on both sides without resizing the Ghostty grid on every frame.

mod common;

#[test]
fn side_panel_slides_on_both_sides() {
    for side in ["left", "right"] {
        let mut run = common::launch_env(
            &format!("motion-{side}"),
            &format!("window: {{width: 900, sidebar_side: {side}, confirm_close: false}}\n"),
            &["--smoke-check=shell/MotionCheck.qml"],
            &[("TERMIGATOR_SMOKE_MOTION", "1")],
        );
        let status = run.wait(30, |_| {});
        let log = run.log();
        assert!(
            status.success() && log.contains("side panel motion checked"),
            "{side}: exit {status}, stderr:\n{log}"
        );
    }
}
