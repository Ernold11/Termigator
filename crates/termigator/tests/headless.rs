//! Startup errors on a Linux host without an X11 or Wayland display.

#![cfg(target_os = "linux")]

mod common;

// The generated C++ linked into this test needs the library's Rust half.
use termigator as _;

#[test]
fn invalid_user_config_exits_with_an_error_without_requiring_a_display() {
    let mut run = common::launch_env(
        "invalid-headless-config",
        "connections: [\n",
        &[],
        &[
            ("DISPLAY", ""),
            ("WAYLAND_DISPLAY", ""),
            ("QT_QPA_PLATFORM", ""),
            ("TERMIGATOR_SMOKE_TEST", ""),
            ("TERMIGATOR_ASKPASS_CHANNEL", ""),
        ],
    );
    let status = run.wait(20, |_| {});
    let log = run.log();
    assert_eq!(status.code(), Some(1), "{status}:\n{log}");
    assert!(
        log.contains("Error loading config:") && log.contains("config.yaml"),
        "{log}"
    );
    assert!(
        !log.contains("platform plugin") && !log.contains("could not connect to display"),
        "{log}"
    );
}
