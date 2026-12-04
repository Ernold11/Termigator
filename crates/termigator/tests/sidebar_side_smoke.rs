//! Preferences → Appearance → Hosts / Files panel: the dock moves between the left and the right of
//! the terminals without a reload, the choice is saved and the next start opens on that side.

mod common;

fn run(name: &str, config_yaml: &str, expect: &str) -> String {
    let mut run = common::launch(
        name,
        config_yaml,
        &[
            "--smoke-check=shell/SidebarSideCheck.qml",
            &format!("--expect-side={expect}"),
        ],
    );
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, log:\n{log}");
    std::fs::read_to_string(run.config.join("config.yaml")).expect("config")
}

#[test]
fn dock_moves_right_and_back_across_a_restart() {
    // An older config without the key: the dock starts on the left; moved right, it is saved.
    let saved = run("sidebar-side-1", "window: {}\n", "left");
    assert!(saved.contains("sidebar_side: right"), "{saved}");
    // The next start reads it back, and moving it left saves that.
    let saved = run("sidebar-side-2", &saved, "right");
    assert!(saved.contains("sidebar_side: left"), "{saved}");
}
