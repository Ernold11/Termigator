//! The session key's page is locked out of swap. One test in a file of its own: `VmLck` and
//! `RLIMIT_MEMLOCK` belong to the whole process.
#![cfg(target_os = "linux")]

use rustix::process::{Resource, Rlimit, geteuid, setrlimit};
use termigator_core::vault::{Secret, remember_key, session_key};

fn locked_kb() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").expect("status");
    let line = status.lines().find(|l| l.starts_with("VmLck:"));
    line.and_then(|l| l.split_whitespace().nth(1))
        .and_then(|n| n.parse().ok())
        .expect("VmLck")
}

fn held() -> Option<Vec<u8>> {
    session_key().map(|k| k.expose().to_vec())
}

#[test]
fn session_key_is_locked_in_ram() {
    let before = locked_kb();
    remember_key(Some(Secret::new(vec![b'a'; 32])));
    assert!(locked_kb() > before, "the key's page is not locked");

    // The two keys may share a page: releasing the old one must not unlock the new one.
    remember_key(Some(Secret::new(vec![b'b'; 32])));
    assert!(locked_kb() > before, "replacing the key unlocked it");
    assert_eq!(held(), Some(vec![b'b'; 32]));

    remember_key(None);
    assert_eq!(locked_kb(), before);

    // The system refuses: the key still works, as it did before the lock existed.
    let none = Rlimit {
        current: Some(0),
        maximum: Some(0),
    };
    setrlimit(Resource::Memlock, none).expect("setrlimit");
    remember_key(Some(Secret::new(vec![b'c'; 32])));
    assert_eq!(held(), Some(vec![b'c'; 32]));
    if !geteuid().is_root() {
        assert_eq!(locked_kb(), before, "the refusal was not exercised");
    }
    remember_key(None);
    assert_eq!(held(), None);
}
