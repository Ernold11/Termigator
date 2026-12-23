//! Golden fixtures from `compat/golden/*.json` (convention: compat/golden/README.md).
#![allow(dead_code)] // each test binary uses its own subset

use std::path::{Path, PathBuf};

use serde_json::Value as J;

/// The repository root (two levels above this crate).
pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `canonicalize` without the `\\?\` prefix Windows adds (it would break paths joined with `/`).
pub fn canon(p: impl AsRef<Path>) -> PathBuf {
    let c = p.as_ref().canonicalize().expect("canonicalize");
    match c.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(plain) => PathBuf::from(plain),
        None => c,
    }
}

/// The `cases` array of `compat/golden/<name>.json`.
pub fn golden(name: &str) -> Vec<J> {
    let path = repo_root()
        .join("compat/golden")
        .join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    // Install hints as this platform words them (Homebrew on macOS).
    let text = termigator_core::proto::install::localized(&text);
    let doc: J = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    doc["cases"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("{}: no cases", path.display()))
}

/// A case's `name`.
pub fn name(case: &J) -> &str {
    case["name"].as_str().unwrap_or("<unnamed>")
}

/// A case's text input: `"file"` (relative to the repo root) or inline `"input"`.
pub fn input_text(case: &J) -> String {
    match case.get("file").and_then(J::as_str) {
        Some(rel) => {
            std::fs::read_to_string(repo_root().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
        }
        None => case["input"]
            .as_str()
            .unwrap_or_else(|| panic!("{}: no input", name(case)))
            .to_owned(),
    }
}

/// Bytes from a JSON string (UTF-8) or `{"$bytes": "<hex>"}`.
pub fn bytes(v: &J) -> Vec<u8> {
    if let Some(s) = v.as_str() {
        return s.as_bytes().to_vec();
    }
    let hex = v["$bytes"]
        .as_str()
        .unwrap_or_else(|| panic!("not bytes: {v}"));
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or_else(|e| panic!("{hex}: {e}")))
        .collect()
}

/// The single `$tag` of a tagged golden value, e.g. `("$int", "90")`.
pub fn tagged(v: &J) -> Option<(&str, &J)> {
    let obj = v.as_object()?;
    if obj.len() != 1 {
        return None;
    }
    obj.iter()
        .next()
        .map(|(k, v)| (k.as_str(), v))
        .filter(|(k, _)| k.starts_with('$'))
}

/// Golden import rows (MobaXterm, PuTTY) hold the Linux key-path mapping. On Windows a key path
/// stays a Windows path by design (`import::windows::moba_identity_to_windows`, tested there), so
/// there `identity_file` is left out of the comparison with the golden; elsewhere `v` is unchanged.
pub fn without_win_key_paths(
    v: &termigator_core::config::doc::Value,
) -> termigator_core::config::doc::Value {
    use termigator_core::config::doc::Value;
    if !cfg!(windows) {
        return v.clone();
    }
    match v {
        Value::Seq(s) => Value::Seq(s.iter().map(without_win_key_paths).collect()),
        Value::Map(m) => Value::Map(
            m.iter()
                .filter(|(k, _)| !matches!(k, Value::Str(t) if t == "identity_file"))
                .cloned()
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The golden data writes a saved password as `sshpass -e …`; macOS has no sshpass and always
/// uses the askpass helper (`password_via_askpass`). Windows gates these tests on its own.
pub const SSHPASS: bool = !cfg!(target_os = "macos");

/// A golden command line as this platform builds it: no leading `sshpass -e ` without [`SSHPASS`].
pub fn platform_line(s: String) -> String {
    match s.strip_prefix("sshpass -e ") {
        Some(rest) if !SSHPASS => rest.to_owned(),
        _ => s,
    }
}

/// [`platform_line`] for an argv of byte strings.
/// The golden argv as `quote_bytes` writes it now: a backslash of the script goes outside the
/// single quotes (fish), unlike in the Python oracle. Only for scripts quoted once; `windows`
/// commands are not quoted for a shell.
pub fn requoted(mut argv: Vec<Vec<u8>>, windows: bool) -> Vec<Vec<u8>> {
    if !windows && let Some(cmd) = argv.last_mut() {
        let parts: Vec<&[u8]> = cmd.split(|b| *b == b'\\').collect();
        *cmd = parts.join(&b"'\\\\'"[..]);
    }
    argv
}

pub fn platform_argv(v: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    if !SSHPASS && v.len() >= 2 && v[0] == b"sshpass" && v[1] == b"-e" {
        return v[2..].to_vec();
    }
    v
}

/// A golden error that only a missing sshpass gives; nothing to compare without [`SSHPASS`].
pub fn sshpass_error(message: &str) -> bool {
    !SSHPASS && message.contains("sshpass")
}

/// The golden data picks the FreeRDP client in the Linux order; macOS prefers the SDL client and
/// has no Wayland one. Whether a case whose PATH holds `which` picks the same client here.
pub fn same_rdp_client(which: &[&str]) -> bool {
    use termigator_core::proto::rdp::{RDP_CLIENT_CANDIDATES, rdp_client_candidates};
    fn pick(names: &[&'static str], which: &[&str]) -> Option<&'static str> {
        names.iter().find(|n| which.contains(n)).copied()
    }
    pick(&RDP_CLIENT_CANDIDATES, which) == pick(rdp_client_candidates(), which)
}

/// The case writes `files` whose names differ only in letter case, and this disk folds case
/// (macOS APFS by default): they would collapse into one, so the case cannot be replayed here.
pub fn case_collides(case: &J, folds: bool) -> bool {
    let Some(files) = case["files"].as_object() else {
        return false;
    };
    let mut seen = std::collections::HashSet::new();
    folds && !files.keys().all(|f| seen.insert(f.to_lowercase()))
}

/// The temp dir folds letter case (see [`case_collides`]).
pub fn folds_case() -> bool {
    let d = std::env::temp_dir().join(format!("tg-case-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&d);
    let _ = std::fs::write(d.join("Case"), b"x");
    let folds = d.join("case").exists();
    let _ = std::fs::remove_dir_all(&d);
    folds
}
