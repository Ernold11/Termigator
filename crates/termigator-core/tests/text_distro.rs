//! Golden tests for `termigator_core::text::distro::detect_distro`.

mod common;

use termigator_core::text::distro::{detect_distro, os_release_distro};

#[test]
fn matches_golden() {
    let cases = common::golden("text_distro");
    assert!(cases.len() > 100);
    for c in &cases {
        let n = common::name(c);
        assert_eq!(
            detect_distro(c["input"].as_str().unwrap_or_default()),
            c["expect"].as_str(),
            "{n}"
        );
    }
}

#[test]
fn os_release_id_wins_over_names() {
    assert_eq!(
        detect_distro("Welcome to Debian\nID=ubuntu"),
        Some("ubuntu")
    );
    assert_eq!(detect_distro("ID=weird\nWelcome to Debian"), Some("debian"));
    assert_eq!(detect_distro(""), None);
}

#[test]
fn os_release_names_fall_back_to_the_parent() {
    assert_eq!(os_release_distro("linuxmint ubuntu debian"), Some("mint"));
    assert_eq!(os_release_distro("tuxedo ubuntu debian"), Some("ubuntu"));
    assert_eq!(os_release_distro("proxmox "), Some("proxmox"));
    assert_eq!(os_release_distro("openwrt lede"), None);
}

#[test]
fn derivatives_win_over_their_base() {
    let cases = [
        (
            "Welcome to KDE neon User Edition (GNU/Linux 6.8.0-49-generic x86_64)\n * Ubuntu Pro",
            "neon",
        ),
        (
            "Welcome to Zorin OS 17.2 (GNU/Linux 6.8.0-52-generic x86_64)",
            "zorin",
        ),
        (
            "Linux pve 6.8.12-4-pve #1 SMP PREEMPT_DYNAMIC PMX 6.8.12-4\n\
             The programs included with the Debian GNU/Linux system are free software;",
            "proxmox",
        ),
        ("OS: EndeavourOS Linux x86_64", "endeavouros"),
        ("OS: CachyOS x86_64\nArch Linux", "cachyos"),
        ("OS: Garuda Linux x86_64", "garuda"),
        (
            "FreeBSD 14.1-RELEASE (GENERIC) releng/14.1-n267679-10e31f0946d8",
            "freebsd",
        ),
        ("ID=nixos\nWelcome to Debian", "nixos"),
        ("ID=neon", "neon"),
        ("ID=cachyos", "cachyos"),
    ];
    for (text, id) in cases {
        assert_eq!(detect_distro(text), Some(id), "{text}");
    }
    // A Debian host named "pve" without the Proxmox kernel stays Debian.
    assert_eq!(
        detect_distro("Linux pve 6.1.0-28-amd64\nDebian GNU/Linux"),
        Some("debian")
    );
}
