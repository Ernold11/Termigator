//! `window.sidebar_keep_tab` offscreen (`qml/shell/SidebarKeepTabCheck.qml`): off by default, on
//! from the Hosts / Files tabs' menu, kept across a restart, off again. The hosts are `.invalid`:
//! only the tabs matter, not the connections.

mod common;

use termigator as _;

fn run(name: &str, config_yaml: &str, args: &[&str]) -> String {
    let mut all = vec!["--smoke-check=shell/SidebarKeepTabCheck.qml"];
    all.extend(args);
    let mut run = common::launch(name, config_yaml, &all);
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(
        status.success() && log.contains("termigator keep tab: ok"),
        "exit {status}, stderr:\n{log}"
    );
    std::fs::read_to_string(run.config.join("config.yaml")).expect("config")
}

#[test]
fn sessions_leave_the_chosen_side_tab_across_a_restart() {
    let saved = run("keep-tab-1", "window: {}\n", &[]);
    assert!(saved.contains("sidebar_keep_tab: true"), "{saved}");
    let saved = run("keep-tab-2", &saved, &["--expect-keep"]);
    assert!(saved.contains("sidebar_keep_tab: false"), "{saved}");
}
