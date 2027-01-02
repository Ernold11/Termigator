//! Linux distribution detection from login output (the Qt badge painting is UI and lives elsewhere).
//!
//! An `ID=` line (as printed by `/etc/os-release`) wins; otherwise the ordered list of 27 name
//! patterns (most specific first) is tried against the text.
//!
//! Golden: `compat/golden/text_distro.json`, tests in `tests/text_distro.rs`.

use std::sync::LazyLock;

use regex::Regex;

/// Ordered name patterns matched against the session output.
const NAME_PATTERNS: [(&str, &str); 27] = [
    (r"(?i)raspberry pi os|raspbian", "raspbian"),
    (r"(?i)linux mint", "mint"),
    // Ubuntu-based: their own name in the "Welcome to …" line.
    (r"(?i)kde neon", "neon"),
    (r"(?i)zorin os", "zorin"),
    // Proxmox VE greets as Debian; its kernel (`6.8.12-4-pve` in the uname line) tells it apart.
    (r"(?i)proxmox|\d-pve\b", "proxmox"),
    (r"(?i)pop!_os|pop os", "pop"),
    (r"(?i)amazon linux", "amazon"),
    (r"(?i)oracle linux", "oracle"),
    (r"(?i)\bubuntu\b", "ubuntu"),
    (r"(?i)\bdebian\b", "debian"),
    (r"(?i)rocky linux", "rocky"),
    (r"(?i)alma\s*linux", "almalinux"),
    (r"(?i)red hat enterprise|\brhel\b", "rhel"),
    (r"(?i)\bcentos\b", "centos"),
    (r"(?i)\bfedora\b", "fedora"),
    (r"(?i)\bmanjaro\b", "manjaro"),
    (r"(?i)\bendeavouros\b", "endeavouros"),
    (r"(?i)\bcachyos\b", "cachyos"),
    (r"(?i)garuda linux", "garuda"),
    (r"(?i)arch\s*linux", "arch"),
    (r"(?i)\bkali\b", "kali"),
    (r"(?i)opensuse|suse linux", "opensuse"),
    (r"(?i)\bgentoo\b", "gentoo"),
    (r"(?i)void linux", "void"),
    (r"(?i)\balpine\b", "alpine"),
    (r"(?i)\bnixos\b", "nixos"),
    (r"(?i)\bfreebsd\b", "freebsd"),
];

/// os-release `ID=` value -> canonical id.
const ID_MAP: [(&str, &str); 30] = [
    ("ubuntu", "ubuntu"),
    ("debian", "debian"),
    ("raspbian", "raspbian"),
    ("linuxmint", "mint"),
    ("pop", "pop"),
    ("rocky", "rocky"),
    ("almalinux", "almalinux"),
    ("rhel", "rhel"),
    ("centos", "centos"),
    ("fedora", "fedora"),
    ("manjaro", "manjaro"),
    ("arch", "arch"),
    ("kali", "kali"),
    ("opensuse", "opensuse"),
    ("opensuse-leap", "opensuse"),
    ("opensuse-tumbleweed", "opensuse"),
    ("sles", "opensuse"),
    ("gentoo", "gentoo"),
    ("void", "void"),
    ("alpine", "alpine"),
    ("amzn", "amazon"),
    ("ol", "oracle"),
    ("neon", "neon"),
    ("zorin", "zorin"),
    ("endeavouros", "endeavouros"),
    ("cachyos", "cachyos"),
    ("garuda", "garuda"),
    ("nixos", "nixos"),
    ("freebsd", "freebsd"),
    ("proxmox", "proxmox"), // the bootstrap's own name for it, os-release says debian
];

// `[\s\x1c-\x1f]` is Unicode `\s` (it also counts the four information separators).
static ID_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?mi)^[\s\x1c-\x1f]*ID=["']?([a-z0-9._-]+)"#)
        .unwrap_or_else(|e| unreachable!("static regex: {e}"))
});

static NAME_RES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    NAME_PATTERNS
        .iter()
        .map(|(p, id)| {
            (
                Regex::new(p).unwrap_or_else(|e| unreachable!("static regex: {e}")),
                *id,
            )
        })
        .collect()
});

fn id_of(name: &str) -> Option<&'static str> {
    ID_MAP
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, id)| *id)
}

/// The canonical id for os-release's `ID` followed by its `ID_LIKE` names: the first one known, so
/// a derivative without an icon of its own gets its parent's.
pub fn os_release_distro(names: &str) -> Option<&'static str> {
    names.split_whitespace().find_map(id_of)
}

/// A canonical distro id found in `text`, or `None`. The os-release `ID=` wins over names.
pub fn detect_distro(text: &str) -> Option<&'static str> {
    if text.is_empty() {
        return None;
    }
    if let Some(id) = ID_RE.captures_iter(text).find_map(|m| id_of(&m[1])) {
        return Some(id);
    }
    NAME_RES
        .iter()
        .find(|(rx, _)| rx.is_match(text))
        .map(|(_, id)| *id)
}
