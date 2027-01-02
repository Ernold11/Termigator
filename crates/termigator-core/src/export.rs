//! Export: no Qt.
//!
//! * [`export_ssh_config`] — the SSH entries as an OpenSSH client config (to `Include` from
//!   `~/.ssh/config`). Passwords are never written; `import::ssh_config` reads the result back.
//! * [`build_backup_zip`] — the config files in one deflate zip with an optional `README.txt`.
//! * [`restore_backup`] — such a zip back into the config directory, checked before writing.
//!
//! Text is byte-identical to the golden fixtures (`export_alias.json`, `export_config.json`).
//! Limits: a list/map value prints as `<container>` (config values are
//! scalars or lists of strings in practice). The backup zip is created
//! with mode 0600 from the start instead of being `chmod`ed afterwards.

use crate::platform;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::config::doc::{self, Value};
use crate::config::model::{proxy_jump_value, strip_space, truthy, value_str};
use crate::config::save::{put_back, read_original, write_atomic};
use crate::proto::ssh::forward_specs_from_yaml;
use crate::shell;

/// Local wall-clock time for the header comment, injected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
}

/// Result of [`export_ssh_config`]; `skipped`: other protocols and entries without a host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshExport {
    pub text: String,
    pub exported: usize,
    pub skipped: usize,
}

/// ssh_config keywords Termigator manages itself — not copied from extra args into the file.
const SKIP_OPTS: [&str; 3] = ["controlmaster", "controlpath", "controlpersist"];

fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// A `Host` alias from an entry label: no spaces / wildcards, unique (case-insensitively).
pub fn ssh_alias(label: &str, taken: &mut HashSet<String>) -> String {
    let mut base = String::new();
    let mut in_bad = false;
    for c in strip_space(label).chars() {
        if c.is_ascii_alphanumeric() || "._@+-".contains(c) {
            base.push(c);
            in_bad = false;
        } else if !in_bad {
            base.push('-');
            in_bad = true;
        }
    }
    let mut base = base.trim_matches(['-', '.']).to_owned();
    if base.is_empty() {
        base = "host".to_owned();
    }
    let mut alias = base.clone();
    let mut n = 2;
    while taken.contains(&alias.to_lowercase()) {
        alias = format!("{base}-{n}");
        n += 1;
    }
    taken.insert(alias.to_lowercase());
    alias
}

/// OpenSSH takes the rest of these lines literally (commands) or reads them as several
/// arguments: quotes around the whole value would break them.
const UNQUOTED: [&str; 15] = [
    "remotecommand",
    "proxycommand",
    "localcommand",
    "knownhostscommand",
    "sendenv",
    "setenv",
    "localforward",
    "remoteforward",
    "ipqos",
    "rekeylimit",
    "canonicaldomains",
    "permitremoteopen",
    "channeltimeout",
    "userknownhostsfile",
    "globalknownhostsfile",
];

/// A value is one line of the file; a line break would start a new directive.
fn one_line(value: &str) -> String {
    value
        .chars()
        .map(|c| if matches!(c, '\n' | '\r') { ' ' } else { c })
        .collect()
}

fn quote(value: &str) -> String {
    if value.chars().any(is_space) {
        format!("\"{value}\"")
    } else {
        value.to_owned()
    }
}

/// `str(v)` for a present, non-null value.
fn text(v: Option<&Value>) -> Option<String> {
    v.filter(|v| !matches!(v, Value::Null)).map(value_str)
}

fn tr(v: Option<&Value>) -> bool {
    v.is_some_and(truthy)
}

fn is_true(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Bool(true)))
}

type Opts = Vec<(String, String)>;

/// `-o Key=Value` / `-p`, `-i`, `-J`, `-C`, `-A` from extra_ssh_args as config lines; flags
/// with no config form are returned to be listed in a comment.
fn extra_options(conn: &Value) -> (Opts, Vec<String>) {
    let raw = conn.get("extra_ssh_args");
    let args: Vec<String> = match raw {
        Some(Value::Seq(items)) => items.iter().map(value_str).collect(),
        _ => {
            let s = if tr(raw) {
                raw.map(value_str).unwrap_or_default()
            } else {
                String::new()
            };
            match shell::split(&s) {
                Ok(a) => a,
                Err(_) => return (Vec::new(), vec![s]),
            }
        }
    };
    let mut out = Vec::new();
    let mut left = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let nxt = args.get(i + 1).map(String::as_str);
        let glued = a.starts_with("-o") && a.chars().count() > 2;
        if (a == "-o" && nxt.is_some()) || glued {
            let opt = if a == "-o" {
                nxt.unwrap_or("")
            } else {
                &a[2..]
            };
            i += if a == "-o" { 2 } else { 1 };
            let (key, val) = match opt.split_once('=') {
                Some(kv) => kv,
                None => opt.split_once(' ').unwrap_or((opt, "")),
            };
            let key = strip_space(key);
            if !SKIP_OPTS.contains(&key.to_lowercase().as_str()) {
                out.push((key.to_owned(), strip_space(val).to_owned()));
            }
            continue;
        }
        let simple = match a {
            "-p" => Some("Port"),
            "-i" => Some("IdentityFile"),
            "-J" => Some("ProxyJump"),
            _ => None,
        };
        if let (Some(key), Some(n)) = (simple, nxt) {
            out.push((key.to_owned(), n.to_owned()));
            i += 2;
            continue;
        }
        match a {
            "-C" => out.push(("Compression".to_owned(), "yes".to_owned())),
            "-A" => out.push(("ForwardAgent".to_owned(), "yes".to_owned())),
            _ => left.push(a.to_owned()),
        }
        i += 1;
    }
    (out, left)
}

/// `-L` spec `[bind:]port:host:hostport` → `[bind:]port host:hostport`.
fn forward_to_config(spec: &str) -> String {
    let parts: Vec<&str> = spec.rsplitn(3, ':').collect();
    match parts[..] {
        [hostport, host, port] => format!("{port} {host}:{hostport}"),
        _ => spec.to_owned(),
    }
}

fn host_block(conn: &Value, alias: &str) -> Vec<String> {
    let mut lines = vec![format!("Host {alias}")];
    let put = |lines: &mut Vec<String>, key: &str, value: Option<String>| {
        if let Some(v) = value {
            let v = one_line(&v);
            let v = strip_space(&v);
            if !v.is_empty() {
                let words = UNQUOTED.contains(&key.to_lowercase().as_str());
                let v = if words { v.to_owned() } else { quote(v) };
                lines.push(format!("    {key} {v}"));
            }
        }
    };
    let get = |k: &str| conn.get(k);

    put(&mut lines, "HostName", text(get("host")));
    put(&mut lines, "User", text(get("user")));
    let default_port = match get("port") {
        None | Some(Value::Null) => true,
        Some(Value::Str(s)) => s.is_empty() || s == "22",
        Some(Value::Int(22)) => true,
        Some(Value::Float(f)) => *f == 22.0,
        _ => false,
    };
    if !default_port {
        put(&mut lines, "Port", text(get("port")));
    }
    if tr(get("identity_file")) {
        put(&mut lines, "IdentityFile", text(get("identity_file")));
        put(&mut lines, "IdentitiesOnly", Some("yes".to_owned()));
    }
    let pj = match proxy_jump_value(conn) {
        Some(Value::Seq(items)) => Some(items.iter().map(value_str).collect::<Vec<_>>().join(",")),
        other => text(other),
    };
    put(&mut lines, "ProxyJump", pj);
    for spec in forward_specs_from_yaml(get("local_forwards")) {
        put(&mut lines, "LocalForward", Some(forward_to_config(&spec)));
    }
    for spec in forward_specs_from_yaml(get("remote_forwards")) {
        put(&mut lines, "RemoteForward", Some(forward_to_config(&spec)));
    }
    let df = get("dynamic_forward");
    let df_off = match df {
        None | Some(Value::Null | Value::Bool(false)) => true,
        Some(Value::Str(s)) => s.is_empty(),
        Some(Value::Int(0)) => true,
        Some(Value::Float(f)) => *f == 0.0,
        _ => false,
    };
    if !df_off {
        let s = text(df).unwrap_or_default();
        if !["none", "off", "no", "false"].contains(&s.to_lowercase().as_str()) {
            put(&mut lines, "DynamicForward", Some(s));
        }
    }
    let yes = || Some("yes".to_owned());
    if is_true(get("forward_agent")) {
        put(&mut lines, "ForwardAgent", yes());
    }
    if is_true(get("x11_forwarding")) {
        put(&mut lines, "ForwardX11", yes());
        if is_true(get("x11_trusted")) {
            put(&mut lines, "ForwardX11Trusted", yes());
        }
    }
    if is_true(get("compression")) {
        put(&mut lines, "Compression", yes());
    }
    if is_true(get("request_tty")) || tr(get("remote_command")) {
        put(&mut lines, "RequestTTY", yes());
    }
    put(&mut lines, "RemoteCommand", text(get("remote_command")));
    put(
        &mut lines,
        "StrictHostKeyChecking",
        text(get("strict_host_key_checking")),
    );
    if tr(get("remote_locale")) {
        let l = text(get("remote_locale")).unwrap_or_default();
        put(&mut lines, "SetEnv", Some(format!("LANG={l} LC_ALL={l}")));
    }
    let (opts, left) = extra_options(conn);
    let have: HashSet<String> = lines[1..]
        .iter()
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_lowercase)
        .collect();
    for (key, val) in opts {
        if !have.contains(&key.to_lowercase()) {
            put(&mut lines, &key, Some(val));
        }
    }
    if !left.is_empty() {
        lines.push(format!(
            "    # not expressible here, from extra ssh arguments: {}",
            one_line(&left.join(" "))
        ));
    }
    lines
}

/// The SSH entries as ssh_config text. Mosh / file-only flags and passwords have no
/// ssh_config form and are left out.
pub fn export_ssh_config(conns: &[Value], now: Stamp) -> SshExport {
    let mut out = vec![
        format!(
            "# Termigator export, {:04}-{:02}-{:02} {:02}:{:02} — SSH entries as an OpenSSH client config.",
            now.year, now.month, now.day, now.hour, now.minute
        ),
        format!(
            "# Use it from {} with:  Include <path of this file>",
            if cfg!(windows) {
                "%USERPROFILE%\\.ssh\\config"
            } else {
                "~/.ssh/config"
            }
        ),
        "# Saved passwords are never exported.".to_owned(),
        String::new(),
    ];
    let mut taken = HashSet::new();
    let (mut exported, mut skipped) = (0, 0);
    for c in conns {
        if !matches!(c, Value::Map(_)) {
            continue;
        }
        let proto = if tr(c.get("protocol")) {
            text(c.get("protocol")).unwrap_or_default().to_lowercase()
        } else {
            "ssh".to_owned()
        };
        let host = if tr(c.get("host")) {
            text(c.get("host")).unwrap_or_default()
        } else {
            String::new()
        };
        if proto != "ssh" || strip_space(&host).is_empty() {
            skipped += 1;
            continue;
        }
        let label = if tr(c.get("label")) {
            c.get("label")
        } else {
            c.get("host")
        };
        let alias = ssh_alias(&text(label).unwrap_or_default(), &mut taken);
        let grp = if tr(c.get("group")) {
            text(c.get("group")).unwrap_or_default()
        } else {
            String::new()
        };
        let grp = one_line(&grp);
        let grp = strip_space(&grp);
        if !grp.is_empty() {
            out.push(format!("# group: {grp}"));
        }
        out.extend(host_block(c, &alias));
        out.push(String::new());
        exported += 1;
    }
    SshExport {
        text: out.join("\n"),
        exported,
        skipped,
    }
}

/// Zip `files` (`name in the zip → content`) into `target` (created with mode 0600).
/// Returns the names written.
pub fn build_backup_zip(
    target: &Path,
    files: &[(&str, Vec<u8>)],
    note: &str,
) -> io::Result<Vec<String>> {
    let file = platform::private_file(OpenOptions::new().write(true).create(true).truncate(true))
        .open(target)?;
    // An existing target keeps its old mode on open; the backup may hold passwords.
    platform::set_private_file(target)?;
    let mut zw = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut written = Vec::new();
    for (name, data) in files {
        zw.start_file(*name, opts)?;
        zw.write_all(data)?;
        written.push((*name).to_owned());
    }
    if !note.is_empty() {
        zw.start_file("README.txt", opts)?;
        zw.write_all(note.as_bytes())?;
        written.push("README.txt".to_owned());
    }
    zw.finish()?;
    Ok(written)
}

/// A zip entry larger than this is refused (the config files are a few KiB; a zip bomb is not).
const MAX_RESTORE_ENTRY: u64 = 16 << 20;

/// `config.yaml.before-restore`: where [`restore_backup`] keeps the file it replaces.
pub fn before_restore_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".before-restore");
    path.with_file_name(name)
}

/// One entry as text; `None` when the zip has no such entry.
fn zip_text(zip: &mut ZipArchive<fs::File>, name: &str) -> Result<Option<String>, String> {
    let entry = match zip.by_name(name) {
        Ok(e) => e,
        Err(ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(format!("{name}: {e}")),
    };
    let mut text = String::new();
    entry
        .take(MAX_RESTORE_ENTRY + 1)
        .read_to_string(&mut text)
        .map_err(|e| format!("{name}: {e}"))?;
    if text.len() as u64 > MAX_RESTORE_ENTRY {
        return Err(format!("{name} is larger than 16 MiB"));
    }
    Ok(Some(text))
}

/// Puts a [`build_backup_zip`] zip back: `config.yaml` (required, a mapping) to `config`,
/// `session.yaml` (a list, or a mapping with `connections`) to `session` when the zip has one —
/// older backups made without connections have none, and the current file then stays.
/// Nothing is written unless both parse; each replaced file is kept as
/// [`before_restore_path`] first. A failed write puts both files back. Returns whether `session.yaml` was restored.
pub fn restore_backup(zip_path: &Path, config: &Path, session: &Path) -> Result<bool, String> {
    let file = fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut zip = ZipArchive::new(file).map_err(|e| format!("not a Termigator backup: {e}"))?;
    let cfg_text = zip_text(&mut zip, "config.yaml")?
        .ok_or("not a Termigator backup: no config.yaml in the zip")?;
    let session_text = zip_text(&mut zip, "session.yaml")?;
    match doc::load(&cfg_text) {
        Ok(Value::Map(_)) => {}
        Ok(_) => return Err("config.yaml in the zip is not a mapping".into()),
        Err(e) => return Err(format!("config.yaml in the zip: {e}")),
    }
    if let Some(t) = &session_text {
        match doc::load(t) {
            Ok(Value::Seq(_) | Value::Map(_)) => {}
            Ok(_) => return Err("session.yaml in the zip is not a list of connections".into()),
            Err(e) => return Err(format!("session.yaml in the zip: {e}")),
        }
    }
    // The connections stay as they are: with a file the app cannot read next to it, the restored
    // config.yaml would not be read either and the next save would write over it.
    if session_text.is_none() && session.is_file() {
        let text = fs::read_to_string(session).map_err(|e| e.to_string());
        if let Err(e) = text.and_then(|t| doc::load(&t).map_err(|e| e.to_string())) {
            return Err(format!(
                "the zip has no session.yaml and the current one cannot be read. Repair or move it \
                 first; nothing was changed.\n{}: {e}",
                session.display()
            ));
        }
    }
    let mut writes = vec![(config, cfg_text)];
    if let Some(t) = session_text {
        writes.push((session, t));
    }
    let mut originals = Vec::new();
    for (path, _) in &writes {
        let original = read_original(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if original.is_some() {
            let keep = before_restore_path(path);
            fs::copy(path, &keep).map_err(|e| format!("{}: {e}", keep.display()))?;
            platform::set_private_file(&keep).map_err(|e| format!("{}: {e}", keep.display()))?;
        } else if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        originals.push(original);
    }
    for (i, (path, text)) in writes.iter().enumerate() {
        let written = write_atomic(path, text).and_then(|()| platform::set_private_file(path));
        let Err(e) = written else {
            continue;
        };
        let mut message = format!("{}: {e}", path.display());
        for ((p, _), original) in writes[..=i].iter().zip(&originals) {
            if let Err(e) = put_back(p, original.as_deref()) {
                message += &format!("\nCould not put {} back: {e}", p.display());
                if original.is_some() {
                    let keep = before_restore_path(p);
                    message += &format!(" (the old file is {})", keep.display());
                }
            }
        }
        return Err(message);
    }
    Ok(writes.len() == 2)
}
