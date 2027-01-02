//! RDP inside a tab with a real server (`qml/rdp/RdpLiveCheck.qml`): the Remote Desktop control logs in
//! with the shared login of an entry, and after that login changed its user, Reconnect takes the new
//! user together with the new password.
//!
//! By hand, on the desktop of a Windows machine: `scripts/rdp-server.sh` on a Linux host, then
//! `TERMIGATOR_RDP_SERVER=<host>:33890 cargo test -p termigator --test live_rdp_tab -- --ignored`.
#![cfg(windows)]
// A test may fail when no thread can start.
#![allow(clippy::disallowed_methods)]

mod common;

use std::io;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use termigator as _;

/// A port that hangs up on every client until `on`, then leads to `server`.
fn late_server(server: String, on: Arc<AtomicBool>) -> u16 {
    // Not .1: the control refuses "this computer" by that name.
    let listener = TcpListener::bind(("127.0.0.2", 0)).expect("late port");
    let port = listener.local_addr().expect("late port").port();
    thread::spawn(move || {
        for client in listener.incoming().flatten() {
            if !on.load(Ordering::Relaxed) {
                continue;
            }
            let server = TcpStream::connect(&server).expect("server");
            for (mut from, mut to) in [
                (client.try_clone(), server.try_clone()),
                (Ok(server), Ok(client)),
            ]
            .map(|(a, b)| (a.expect("socket"), b.expect("socket")))
            {
                thread::spawn(move || {
                    let _ = io::copy(&mut from, &mut to);
                    let _ = to.shutdown(Shutdown::Both);
                });
            }
        }
    });
    port
}

type Hwnd = *mut std::ffi::c_void;

#[link(name = "user32")]
unsafe extern "system" {
    fn FindWindowExW(parent: Hwnd, after: Hwnd, class: *const u16, title: *const u16) -> Hwnd;
    fn GetWindowThreadProcessId(window: Hwnd, pid: *mut u32) -> u32;
    fn PostMessageW(window: Hwnd, message: u32, w: usize, l: isize) -> i32;
}

/// Says Yes to a certificate warning of the process `pid`, as the user would: the test server has a
/// certificate of its own.
fn accept_certificate(pid: u32) {
    const BM_CLICK: u32 = 0xF5;
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (title, button) = (wide("Remote Desktop Connection"), wide("&Yes"));
    let none = std::ptr::null_mut();
    // SAFETY: the strings end with a zero and outlive the calls; a window that is gone is an error
    // of the call, not a dangling pointer.
    unsafe {
        let mut window = FindWindowExW(none, none, std::ptr::null(), title.as_ptr());
        while !window.is_null() {
            let mut owner = 0;
            GetWindowThreadProcessId(window, &mut owner);
            let yes = FindWindowExW(window, none, std::ptr::null(), button.as_ptr());
            if owner == pid && !yes.is_null() {
                PostMessageW(yes, BM_CLICK, 0, 0);
            }
            window = FindWindowExW(none, window, std::ptr::null(), title.as_ptr());
        }
    }
}

#[test]
#[ignore = "needs an RDP server and a real desktop"]
fn an_rdp_tab_logs_in_and_reconnects_as_the_new_user() {
    let server =
        std::env::var("TERMIGATOR_RDP_SERVER").expect("TERMIGATOR_RDP_SERVER=<host>:<port>");
    let (host, port) = server.rsplit_once(':').expect("<host>:<port>");
    let on = Arc::new(AtomicBool::new(false));
    let late = late_server(server.clone(), on.clone());
    let mut run = common::launch_env(
        "rdp-live",
        "window: {confirm_close: false, confirm_close_tab: false, new_tab_picker: false, plain_passwords_ok: true}\n\
         credentials: [{name: ops, user: alice, password: alice-test-pw}]\n",
        &[
            "--smoke-check=rdp/RdpLiveCheck.qml",
            &format!("--rdp-host={host}"),
            &format!("--rdp-port={port}"),
            &format!("--rdp-late={late}"),
        ],
        &[("QT_QPA_PLATFORM", "windows"), ("QT_QUICK_BACKEND", "")],
    );
    let pid = run.child.id();
    let status = run.wait(150, |log| {
        accept_certificate(pid);
        if log.contains("rdp live: server on") {
            on.store(true, Ordering::Relaxed);
        }
    });
    let log = run.log();
    assert!(
        status.success() && log.contains("termigator rdp live: ok"),
        "exit {status}, stderr:\n{log}"
    );
}
