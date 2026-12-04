//! A large host list (`fixtures/yaml/session_large.yaml`, 1908 entries) builds every entry's launch
//! line the way the host list does, on the real PATH. Looking a client up on PATH reads every
//! directory (times each PATHEXT extension on Windows, ~16 ms per RDP entry there), so it must
//! be remembered, not repeated per entry: before that, a folder expand took ~0.6 s on Windows.
//! The count is the check; the time budget is a coarse tripwire for a new slow path, not a benchmark.

use std::time::{Duration, Instant};
use termigator_core::config::doc::{Value, load};
use termigator_core::config::model::value_str;
use termigator_core::platform::path_searches;
use termigator_core::proto::{rdp, ssh, telnet, vnc};

#[test]
fn launch_lines_of_1908_hosts_search_path_once_per_program() {
    let entries = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/yaml/session_large.yaml"
    ))
    .expect("fixture");
    let Value::Seq(conns) = load(&entries).expect("yaml") else {
        panic!("not a list");
    };
    assert_eq!(conns.len(), 1908);
    let lo = &Value::Map(Vec::new());
    let env = ssh::Env::system();
    let searches = path_searches();
    let started = Instant::now();
    // 20 passes: before the lookups were remembered, the 17 RDP entries alone cost ~5 s on Windows.
    for _ in 0..20 {
        for c in &conns {
            let protocol = c.get("protocol").map(value_str);
            // A missing client is an error line, which is fine: only the lookups are counted.
            let _ = match protocol.as_deref() {
                Some("rdp") => rdp::build_rdp_command(c, lo, &env),
                Some("telnet") => telnet::build_telnet_command(c, &vnc::which_in_path),
                Some("vnc") => vnc::build_vnc_command(c, lo, &vnc::which_in_path),
                _ => ssh::build_ssh_command_with(c, lo, &env),
            };
        }
    }
    let took = started.elapsed();
    let searched = path_searches() - searches;
    eprintln!("1908 launch lines ×20: {took:?}, {searched} PATH searches");
    // One per program (ssh, sshpass, the FreeRDP names, telnet, the VNC viewers…).
    assert!(searched <= 40, "{searched} PATH searches");
    assert!(took < Duration::from_secs(3), "took {took:?}");
}
