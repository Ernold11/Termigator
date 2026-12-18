//! The warning crocodile (`qml/sidebar/WarningSmoke.qml`): a local port that accepts and sends no
//! greeting makes both connection tests warn; the warning message box and the import question
//! show it too.

mod common;

use std::net::TcpListener;
use std::thread;

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

#[test]
fn a_port_without_a_greeting_warns() {
    let silent = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = silent.local_addr().expect("addr").port();
    // Accepts and closes at once: open, but no SSH banner. Lives until the test process ends.
    thread::Builder::new()
        .spawn(move || {
            for conn in silent.incoming() {
                drop(conn);
            }
        })
        .expect("listener thread");
    let config = format!(
        "window:\n  width: 900\nlaunch:\n  probe_timeout: 2\nconnections:\n- {{label: silent, host: 127.0.0.1, port: {port}, user: u}}\n"
    );
    let log = common::run_check("warning", &config, "sidebar/WarningSmoke.qml");
    assert!(
        log.contains("termigator warning smoke: ok"),
        "stderr:\n{log}"
    );
}
