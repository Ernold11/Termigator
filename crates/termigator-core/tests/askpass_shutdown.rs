//! The askpass broker lives in a static that is never dropped: `shutdown_broker` must remove its
//! socket at app exit (own test binary — the broker is process-wide).
#![cfg(unix)]

use termigator_core::proto::askpass;

#[test]
fn shutdown_removes_the_broker_socket() {
    // The app's own short base: macOS's temp_dir() would push the socket past its 104-byte limit.
    let dir =
        termigator_core::platform::runtime_tmp_dir().join(format!("tg-ask-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    // SAFETY: this test binary has one test and no other threads yet.
    unsafe { std::env::set_var("XDG_RUNTIME_DIR", &dir) };
    let path = askpass::broker().expect("broker").path().to_owned();
    assert!(path.exists(), "socket bound: {path:?}");
    askpass::shutdown_broker();
    assert!(!path.exists(), "socket removed: {path:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
