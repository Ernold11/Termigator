//! Deterministic parser robustness checks on mutated fixtures and random bytes.
//! `TERMIGATOR_FUZZ_ITERS` sets the number of inputs per parser.

mod common;

use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use serde_json::Value as J;
use termigator_core::config::doc::{self, Value};
use termigator_core::import::moba::{decode_moba_bytes, parse_moba_export};
use termigator_core::import::putty::{
    decode_text_guess, parse_putty_reg, parse_putty_session_file, parse_superputty_xml,
};
use termigator_core::import::remmina::parse_remmina_profiles;
use termigator_core::import::ssh_config::{MAX_ALIASES, parse_ssh_config};
use termigator_core::remote::listing::parse_ls_output;
use termigator_core::remote::sync::parse_remote_tree;
use termigator_core::remote::{containers, proxmox};
use termigator_core::text::osc7::Osc7Scanner;

/// xorshift64*: tiny, deterministic, good enough to pick mutations.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// Bytes that matter to these formats: separators, quotes, escapes, brackets, NUL, UTF-8 parts.
const SPECIAL: &[u8] = b"\0\n\r\t %#=\"'\\[]{}:;,|@/.-*?~$\x7f\xc3\xa4\xff";

fn mutate(seed: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut v = seed.to_vec();
    for _ in 0..1 + rng.below(8) {
        let at = rng.below(v.len() + 1);
        match rng.below(8) {
            0 if at < v.len() => v[at] ^= 1 << rng.below(8),
            1 => v.insert(at, SPECIAL[rng.below(SPECIAL.len())]),
            2 => v.insert(at, rng.next() as u8),
            3 if at < v.len() => {
                let end = (at + 1 + rng.below(16)).min(v.len());
                v.drain(at..end);
            }
            4 if at < v.len() => {
                let end = (at + 1 + rng.below(32)).min(v.len());
                let chunk = v[at..end].to_vec();
                let to = rng.below(v.len() + 1);
                v.splice(to..to, chunk);
            }
            5 => v[..at].reverse(),
            6 => v.truncate(at),
            _ => {
                v.splice(at..at, [0, 0xff]);
            }
        }
    }
    v
}

fn iters() -> usize {
    std::env::var("TERMIGATOR_FUZZ_ITERS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3000)
}

fn input(seeds: &[Vec<u8>], case: usize, rng: &mut Rng) -> Vec<u8> {
    let base = &seeds[case % seeds.len()];
    if case < seeds.len() {
        return base.clone();
    }
    match case % 16 {
        0 => (0..rng.below(512)).map(|_| rng.next() as u8).collect(),
        1..=3 => {
            let at = rng.below(base.len() + 1);
            let start = base[..at]
                .iter()
                .rposition(|&b| b == b'\n')
                .map_or(0, |i| i + 1);
            let end = base[at..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(base.len(), |i| at + i + 1);
            let mut v = base.clone();
            match case % 16 {
                1 => {
                    v.drain(start..end);
                }
                2 => {
                    v.splice(start..start, base[start..end].iter().copied());
                }
                _ => {
                    v.splice(at..at, std::iter::repeat_n(b'x', 16 * 1024));
                }
            }
            v
        }
        _ => mutate(base, rng),
    }
}

fn fuzz(name: &str, seeds: &[Vec<u8>], salt: u64, mut check: impl FnMut(&[u8])) {
    let seed = 0x9E37_79B9_7F4A_7C15 ^ salt;
    let mut rng = Rng(seed);
    assert!(!seeds.is_empty(), "{name}: missing fixtures");
    std::thread::scope(|scope| {
        let (progress, cases) = mpsc::channel();
        scope.spawn(move || {
            let mut case = 0;
            loop {
                match cases.recv_timeout(Duration::from_secs(20)) {
                    Ok(next) => case = next,
                    Err(RecvTimeoutError::Disconnected) => return,
                    Err(RecvTimeoutError::Timeout) => {
                        eprintln!("{name}: timed out, seed {seed:#x}, case {case}");
                        std::process::abort();
                    }
                }
            }
        });
        for case in 0..iters() {
            progress.send(case).expect("watchdog");
            let bytes = input(seeds, case, &mut rng);
            if let Err(panic) = catch_unwind(AssertUnwindSafe(|| check(&bytes))) {
                let escaped: String = bytes
                    .iter()
                    .flat_map(|&b| std::ascii::escape_default(b))
                    .map(char::from)
                    .collect();
                eprintln!("{name}: seed {seed:#x}, case {case}, input: {escaped}");
                resume_unwind(panic);
            }
        }
    });
}

fn text_seeds(golden: &str) -> Vec<Vec<u8>> {
    common::golden(golden)
        .iter()
        .filter_map(|c| c.get("input").map(common::bytes))
        .collect()
}

/// yaml_load cases name fixture files (relative to the repo root) or carry the text inline.
fn yaml_seeds() -> Vec<Vec<u8>> {
    common::golden("yaml_load")
        .iter()
        .map(|c| common::input_text(c).into_bytes())
        .collect()
}

fn file_seeds(golden: &str) -> Vec<Vec<u8>> {
    common::golden(golden)
        .iter()
        .filter_map(|c| c.get("files").and_then(J::as_object))
        .flat_map(|m| {
            m.values()
                .filter_map(J::as_str)
                .map(|s| s.as_bytes().to_vec())
        })
        .collect()
}

fn nonempty_host(row: &Value) -> bool {
    matches!(row.get("host"), Some(Value::Str(host)) if !host.is_empty())
}

#[test]
fn moba() {
    let mut seeds = text_seeds("moba_parse");
    seeds.extend(text_seeds("moba_decode"));
    fuzz("MobaXterm", &seeds, 1, |b| {
        if let Ok(text) = decode_moba_bytes(b) {
            let (rows, skipped) = parse_moba_export(&text, "me");
            let skipped = skipped.iter().map(|(_, n)| *n as usize).sum::<usize>();
            assert!(rows.len() + skipped <= text.bytes().filter(|&b| b == b'=').count());
            assert!(rows.iter().all(nonempty_host));
        }
    });
}

#[test]
fn putty_reg() {
    fuzz("PuTTY .reg", &text_seeds("putty_reg"), 2, |b| {
        let text = decode_text_guess(b);
        let rows = parse_putty_reg(&text, "me");
        assert!(rows.len() <= text.bytes().filter(|&b| b == b'[').count());
        assert!(rows.iter().all(nonempty_host));
    });
}

#[test]
fn putty_session() {
    fuzz("PuTTY session", &text_seeds("putty_session"), 3, |b| {
        let text = String::from_utf8_lossy(b);
        if let Some(row) = parse_putty_session_file("s", &text, "me") {
            assert!(nonempty_host(&row));
        }
    });
}

#[test]
fn superputty() {
    fuzz("SuperPuTTY", &text_seeds("putty_xml"), 4, |b| {
        let text = decode_text_guess(b);
        let rows = parse_superputty_xml(&text);
        assert!(rows.len() <= text.matches("SessionData").count());
        assert!(rows.iter().all(nonempty_host));
    });
}

#[test]
fn ssh_config() {
    let dir = tempfile::tempdir().expect("scratch");
    let config = dir.path().join("config");
    let mut seeds = file_seeds("ssh_config");
    seeds
        .push(b"Host web db\n  HostName %h.example\n  User deploy\nHost *\n  Port 2222\n".to_vec());
    fuzz("ssh_config", &seeds, 5, |b| {
        std::fs::write(&config, b).expect("write");
        let result = parse_ssh_config(&config, dir.path(), "me");
        assert!(result.connections.len() <= MAX_ALIASES);
        assert!(result.connections.iter().all(nonempty_host));
    });
}

#[test]
fn remmina() {
    let dir = tempfile::tempdir().expect("scratch");
    let profile = dir.path().join("x.remmina");
    fuzz("Remmina", &file_seeds("remmina"), 6, |b| {
        std::fs::write(&profile, b).expect("write");
        let result = parse_remmina_profiles(&[&profile], &[], dir.path());
        let skipped = result.skipped.iter().map(|(_, n)| *n).sum::<usize>();
        assert!(result.connections.len() + result.unreadable.len() + skipped <= 1);
        assert!(result.connections.iter().all(nonempty_host));
    });
}

#[test]
fn osc7() {
    let seeds = [b"prompt\x1b]7;file://host/a%20b\x07\n\x1b]7;file://host/tmp\x1b\\".to_vec()];
    fuzz("OSC 7", &seeds, 7, |b| {
        let text = String::from_utf8_lossy(b);
        let mid = text.floor_char_boundary(text.len() / 2);
        let mut scanner = Osc7Scanner::new();
        let found = scanner
            .feed(&text[..mid])
            .into_iter()
            .chain(scanner.feed(&text[mid..]));
        let mut count = 0;
        for path in found {
            assert!(path.starts_with('/'));
            count += 1;
        }
        assert!(count <= text.matches("\x1b]7;").count());
    });
}

#[test]
fn docker_and_podman() {
    let seeds = [concat!(
        "TG-CTR\tdocker\t0123456789ab\tweb\tUp 3 seconds\n",
        "TG-CTR\tpodman\tfedcba987654\tdb\tExited (0) 2 seconds ago\n",
        "TG-CTR-END\n",
    )
    .as_bytes()
    .to_vec()];
    fuzz("Docker/Podman", &seeds, 8, |b| {
        let result = containers::parse_discovery(b);
        assert!(
            result.rows.len() + result.errors.len() <= b.iter().filter(|&&c| c == b'\n').count()
        );
        let mut ids = HashSet::new();
        for row in &result.rows {
            assert!(ids.insert(row.id()), "duplicate container ID");
            assert!(!row.name.is_empty() && !row.name.chars().any(char::is_control));
        }
    });
}

#[test]
fn proxmox() {
    let seeds = [concat!(
        "TG-PVE-NODE\tlab\nTG-PVE-BEGIN\tlxc\n",
        "[{\"vmid\":100,\"name\":\"web\",\"status\":\"running\"}]\nTG-PVE-END\n",
        "TG-PVE-BEGIN\tqemu\n",
        "[{\"vmid\":101,\"name\":\"db\",\"status\":\"running\"}]\nTG-PVE-END\n",
        "TG-PVE-SERIAL\t101\n",
    )
    .as_bytes()
    .to_vec()];
    fuzz("Proxmox", &seeds, 9, |b| {
        let result = proxmox::parse_discovery(b);
        assert!(result.rows.len() <= 1024);
        let mut ids = HashSet::new();
        for row in &result.rows {
            assert!(ids.insert((row.kind, row.vmid)), "duplicate guest ID");
            assert!(proxmox::console_command(row.kind.id(), &row.node, row.vmid).is_some());
            assert!(!row.name.is_empty() && !row.name.chars().any(char::is_control));
        }
    });
}

#[test]
fn yaml() {
    let target = doc::load("window: {width: 800}\nlaunch: {template: x}\n").expect("yaml");
    fuzz("config YAML", &yaml_seeds(), 10, |b| {
        let text = String::from_utf8_lossy(b);
        if let Ok(value) = doc::load(&text)
            && value != Value::Null
        {
            assert!(doc::load(&format!("{text}\n...\n---\nnull\n")).is_err());
        }
        let edited = doc::update_preserving_comments(&text, &target);
        assert!(doc::load(&edited).expect("edited YAML").loose_eq(&target));
    });
}

#[test]
fn ls_and_sync_output_never_panic() {
    let mut seeds = text_seeds("listing_parse");
    seeds.extend(text_seeds("sync_parse"));
    fuzz("listing and sync", &seeds, 11, |b| {
        let _ = parse_ls_output(b);
        let _ = parse_remote_tree(b);
    });
}

/// Found by this file: libyaml-safer 0.3.0 unwraps `None` on a backslash at the end of a
/// double-quoted scalar. The config must come back as an error (shown to the user), not a panic.
#[test]
fn yaml_backslash_at_the_end_is_an_error() {
    assert!(doc::load("a: \"\\").is_err());
}
