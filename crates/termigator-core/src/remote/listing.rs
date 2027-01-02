//! Remote listing over raw bytes: the `ssh <host> <cmd>` argv for listing, mkdir, rename, delete
//! and chmod, and the parser of the listing output, without the
//! scp/sftp builders ([`crate::proto::scp`]) and the OSC 7 scanner (terminal).
//!
//! Names are `Vec<u8>` end to end (ADR-12): names are never decoded for
//! operations, so no byte is lost or altered on the way back to the remote shell. Only
//! [`display_name`] decodes (lossily) for showing a name.
//!
//! ## Quoting of byte names
//! [`quote_bytes`] is `shlex.quote` over bytes: an empty name is `''`, a name made only of ASCII
//! `[A-Za-z0-9_@%+=:,./-]` stays as is, anything else (every non-ASCII byte included) is wrapped in
//! single quotes with `'` written as `'"'"'` and `\` as `'\\'` (fish reads it as an escape inside the
//! quotes). The remote shell receives the original bytes; without a backslash, for valid UTF-8 the
//! result equals [`crate::shell::quote`]. The remote command is one argv element and is not
//! re-encoded, so `caf\xe9` reaches the remote shell as the byte `0xe9`.
//!
//! ## Listing output
//! The command prints [`LS_MARKER`], `pwd`, a format tag (`F` = GNU `find -printf` NUL records,
//! `L` = `ls -lAn` fallback) and the entries; everything before the marker (`.bashrc` noise) is
//! ignored. The `F` records keep names containing newlines or ` -> `; the `L` fallback is
//! line-based (the `splitlines` separators below included).
//!
//! Golden fixtures: `compat/golden/listing*.json` (bytes as `{"$bytes": hex}`), tests in
//! `tests/remote_listing.rs`.
//!
//! Limits (none occur with real `find`/`ls` output):
//! - In the `ls -lAn` fallback the token classes of the line regex are ASCII: Unicode digits or
//!   non-ASCII whitespace (NBSP, U+2003, ...) between the numeric/date columns are not recognised
//!   (the line is skipped, like any exotic line). Names may contain anything.
//! - `size` is `i64` and ASCII-digit only; an unparsable size is `0`.
//! - `mode`, `mtime` and `owner` are kept as lossily decoded `String`s (only names and link
//!   targets are bytes).

use crate::platform;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::bytes::Regex;
use sha1::{Digest, Sha1};

use crate::config::doc::Value;
use crate::config::model::{proxy_jump, truthy, value_int, value_str};
use crate::proto::ssh::{Env, build_ssh_command_with, normalize_proxy_jump_hops, quote_repr};
use crate::shell::split;

use super::{
    containers::{CONTAINER_KEY, container_of, host_only},
    windows,
};

/// Everything before this line is login-shell noise (an `echo` in `.bashrc`).
pub const LS_MARKER: &str = "@@TERMIGATOR-LS@@";
const CONTAINER_LS_MARKER: &[u8] = b"@@TERMIGATOR-CTR-LS@@\n";

/// GNU find, one NUL-terminated field each: symbolic mode, size, sortable mtime, owner:group,
/// name, link target.
const FIND_FMT: &str = r"%M\0%s\0%TY-%Tm-%Td %TH:%TM\0%u:%g\0%P\0%l\0";
const FIND_FIELDS: usize = 6;

/// The subset of a connection a file operation needs: endpoint, auth, route. No
/// `remote_command`, forwards or mosh: those belong to the terminal.
const BROWSE_KEYS: [&str; 11] = [
    CONTAINER_KEY,
    "host",
    "user",
    "port",
    "password",
    "identity_file",
    "proxy_jump",
    "jumphost",
    "jump_host",
    "strict_host_key_checking",
    "ssh_keepalive",
];

/// A remote directory entry. Names and link targets are the exact bytes the host sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteEntry {
    pub name: Vec<u8>,
    pub is_dir: bool,
    pub is_link: bool,
    pub size: i64,
    /// Symbolic mode, e.g. `-rwxr-x---`.
    pub mode: String,
    pub mtime: String,
    pub link_target: Vec<u8>,
    /// `user:group` (names via find, numeric ids via the ls fallback).
    pub owner: String,
    /// A leading dot; on this computer under Windows the hidden attribute.
    pub hidden: bool,
}

/// `str(v)` of a mapping value; absent (`None`) is `"None"`.
fn str_or_none(v: Option<&Value>) -> String {
    v.map_or_else(|| "None".to_owned(), value_str)
}

/// `str(v or default)`.
fn str_or(v: Option<&Value>, default: &str) -> String {
    match v {
        Some(x) if truthy(x) => value_str(x),
        _ => default.to_owned(),
    }
}

/// `shlex.quote` over bytes (see the module doc).
pub fn quote_bytes(s: &[u8]) -> Vec<u8> {
    if s.is_empty() {
        return b"''".to_vec();
    }
    if s.iter()
        .all(|b| b.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(b))
    {
        return s.to_vec();
    }
    let mut out = vec![b'\''];
    for &b in s {
        if b == b'\'' {
            out.extend_from_slice(b"'\"'\"'");
        } else if b == b'\\' {
            // fish reads `\\` and `\'` as escapes inside single quotes: outside them `\\` is one
            // backslash to sh, fish and csh alike.
            out.extend_from_slice(b"'\\\\'");
        } else {
            out.push(b);
        }
    }
    out.push(b'\'');
    out
}

/// `bytes.rstrip(b"/")`.
fn rstrip_slashes(b: &[u8]) -> &[u8] {
    let n = b.iter().rposition(|c| *c != b'/').map_or(0, |i| i + 1);
    &b[..n]
}

/// Shell word for `cd`. A typed `~` / `~/dir` was quoted as-is, and the shell never expands
/// a quoted tilde, so it is rewritten to `"$HOME"`.
pub(super) fn cd_target(path: &[u8]) -> Vec<u8> {
    if path == b"~" {
        return b"\"$HOME\"".to_vec();
    }
    if let Some(rest) = path.strip_prefix(b"~/") {
        return if rest.is_empty() {
            b"\"$HOME\"".to_vec()
        } else {
            [b"\"$HOME\"/".as_slice(), &quote_bytes(rest)].concat()
        };
    }
    quote_bytes(if path.is_empty() { b"." } else { path })
}

/// Reports the working directory and its entries in the format read by `parse_ls_output`.
fn posix_listing_body(container: bool) -> Vec<u8> {
    let (marker, cwd) = if container {
        (
            CONTAINER_LS_MARKER,
            br#"dir=$(pwd && printf .) || exit 1; dir=${dir%.}; printf '%s\0' "${dir%?}"; "#
                .as_slice(),
        )
    } else {
        (LS_MARKER.as_bytes(), b"; pwd; ".as_slice())
    };
    [
        b"echo ".as_slice(),
        marker,
        cwd,
        b"if find . -maxdepth 0 -printf '' >/dev/null 2>&1; then echo F; ",
        b"find . -mindepth 1 -maxdepth 1 -printf '",
        FIND_FMT.as_bytes(),
        b"'; else echo L; env -u TIME_STYLE LC_ALL=C ls -lAn; fi",
    ]
    .concat()
}

/// The Files panel's copy of a connection: only the endpoint/auth/route keys, plus
/// `extra_ssh_args` minus the flags meant for the terminal (forwards, `-N -f -t -tt -T`).
pub fn browse_conn(conn: &Value) -> Value {
    let mut out: Vec<(Value, Value)> = BROWSE_KEYS
        .iter()
        .filter_map(|k| {
            conn.get(k)
                .map(|v| (Value::Str((*k).to_owned()), v.clone()))
        })
        .collect();
    let extra = ssh_extra_for_files(conn);
    if !extra.is_empty() {
        out.push((
            Value::Str("extra_ssh_args".to_owned()),
            Value::Seq(extra.into_iter().map(Value::Str).collect()),
        ));
    }
    Value::Map(out)
}

fn extra_args_list(conn: &Value) -> Vec<String> {
    match conn.get("extra_ssh_args") {
        Some(Value::Seq(items)) if !items.is_empty() => items.iter().map(value_str).collect(),
        Some(raw) if truthy(raw) && !matches!(raw, Value::Seq(_)) => {
            split(&value_str(raw)).unwrap_or_default()
        }
        _ => Vec::new(),
    }
}

fn ssh_extra_for_files(conn: &Value) -> Vec<String> {
    const DROP_FLAGS: [&str; 5] = ["-N", "-f", "-t", "-tt", "-T"];
    const DROP_WITH_VALUE: [&str; 3] = ["-L", "-R", "-D"];
    let args = extra_args_list(conn);
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if DROP_FLAGS.contains(&a) {
            i += 1;
        } else if DROP_WITH_VALUE.contains(&a) {
            i += 2;
        } else if DROP_WITH_VALUE
            .iter()
            .any(|f| a.starts_with(f) && a.len() > 2)
        {
            i += 1;
        } else {
            out.push(a.to_owned());
            i += 1;
        }
    }
    out
}

/// The app's `launch` settings as the panel follows them: keepalive and ControlMaster
/// default to on.
fn launch_for_files(launch: &Value) -> Value {
    let pick = |k: &str, default: Value| {
        (
            Value::Str(k.to_owned()),
            launch.get(k).cloned().unwrap_or(default),
        )
    };
    Value::Map(vec![
        pick("ssh_keepalive", Value::Bool(true)),
        pick("ssh_keepalive_seconds", Value::Int(15)),
        pick("ssh_control_master", Value::Bool(true)),
    ])
}

/// An argv whose elements are raw bytes (the remote command may hold non-UTF-8 names).
pub type Argv = Vec<Vec<u8>>;

/// Argv builders for one connection: `conn` and `launch` as in the app's connection model, `env` for binary
/// lookup, the ControlPath directory and `$HOME` ([`Env::system`] on the real machine).
#[derive(Clone, Copy)]
pub struct RemoteOps<'a> {
    pub conn: &'a Value,
    pub launch: &'a Value,
    pub env: &'a Env,
}

/// `remote_os` in the panel's connection: set once the host turned out to be Windows
/// (`PanelState::mark_windows`); the commands then come from [`super::windows`].
pub const REMOTE_OS_KEY: &str = "remote_os";

/// `conn` with the [`REMOTE_OS_KEY`] mark of a Windows host.
pub fn marked_windows(conn: &Value) -> Value {
    let mut out = match conn {
        Value::Map(m) => m.clone(),
        _ => Vec::new(),
    };
    out.retain(|(k, _)| !matches!(k, Value::Str(k) if k == REMOTE_OS_KEY));
    out.push((
        Value::Str(REMOTE_OS_KEY.to_owned()),
        Value::Str("windows".to_owned()),
    ));
    Value::Map(out)
}

/// The host of `conn` is Windows ([`REMOTE_OS_KEY`]).
pub fn is_windows(conn: &Value) -> bool {
    conn.get(CONTAINER_KEY).is_none()
        && conn
            .get(REMOTE_OS_KEY)
            .is_some_and(|v| value_str(v) == "windows")
}

impl RemoteOps<'_> {
    /// The host is Windows ([`REMOTE_OS_KEY`]).
    pub fn windows(&self) -> bool {
        is_windows(self.conn)
    }

    /// argv running `remote_cmd` on the connection's host, sharing the session's ControlMaster
    /// socket. The command is one argument; the remote shell does the word splitting, so paths
    /// must go through [`quote_bytes`].
    pub fn exec_argv(&self, remote_cmd: &[u8]) -> Result<Argv, String> {
        self.exec_with_input(remote_cmd, false)
    }

    pub(crate) fn exec_with_input(&self, remote_cmd: &[u8], input: bool) -> Result<Argv, String> {
        let container = container_of(self.conn)?;
        let command = if let Some(container) = &container {
            let input = if input { " -i" } else { "" };
            let shell = format!(
                "{} exec{input} {} sh",
                container.runtime.executable(),
                container.id()
            );
            // Docker 29 can run an exec with umask 0: what it creates would be writable by everyone.
            let script = [b"[ \"$(umask)\" -ne 0 ] || umask 022; ", remote_cmd].concat();
            encoded_sh(&script, shell.as_bytes())
        } else {
            remote_cmd.to_vec()
        };
        let line = build_ssh_command_with(
            &browse_conn(self.conn),
            &launch_for_files(self.launch),
            self.env,
        )
        .map_err(|e| {
            if e.is_empty() {
                "Could not build the ssh command.".to_owned()
            } else {
                e
            }
        })?;
        const SHAPE: &str = "Unexpected ssh command shape.";
        let mut argv = split(&line).map_err(|_| SHAPE.to_owned())?;
        let i = argv.iter().position(|a| a == "ssh").ok_or(SHAPE)? + 1;
        let mut opts = vec!["-o".to_owned(), "ConnectTimeout=10".to_owned()];
        if container.is_some() {
            opts.push("-T".to_owned());
        }
        if str_or(self.conn.get("password"), "").is_empty() {
            // A background op must never hang on a prompt; with a saved password sshpass
            // answers it, so BatchMode stays off there.
            opts.extend(["-o".to_owned(), "BatchMode=yes".to_owned()]);
        }
        argv.splice(i..i, opts);
        let mut out: Argv = argv.into_iter().map(String::into_bytes).collect();
        out.push(command);
        Ok(out)
    }

    /// List `path` (`""`/`.` = login home). The output (parse with [`parse_ls_output`]) is the
    /// marker, the resolved `pwd`, a format tag and the entries; it runs under `sh` so a
    /// csh/fish login shell does not matter, and unsets `TIME_STYLE` for the `ls` fallback.
    pub fn list_dir_argv(&self, path: &[u8]) -> Result<Argv, String> {
        let container = container_of(self.conn)?.is_some();
        if self.windows() {
            return self.exec_argv(&windows::list_dir(path));
        }
        let prefix = if container && (path.is_empty() || path == b".") {
            b"test -r . && test -x . && pwd >/dev/null || cd / || exit 1; ".to_vec()
        } else {
            [b"cd -- ".as_slice(), &cd_target(path), b" || exit 1; "].concat()
        };
        let script = [&prefix[..], &posix_listing_body(container)].concat();
        if container {
            self.exec_argv(&script)
        } else {
            self.exec_sh(&script)
        }
    }

    /// The process listing [`crate::remote::terminal_user::parse_probe`] reads. Only over the
    /// terminal's shared connection: a probe follows every command typed, and without
    /// ControlMaster (turned off, Windows) each would be a fresh login in the server's auth log.
    pub fn user_probe_argv(&self) -> Result<Argv, String> {
        host_only(self.conn, "Terminal user probing")?;
        let argv = self.exec_sh(crate::remote::terminal_user::PROBE_SCRIPT)?;
        if !argv.iter().any(|a| a.starts_with(b"ControlPath=")) {
            return Err(String::new()); // empty: nothing to tell the user
        }
        Ok(argv)
    }

    /// argv of the experimental Files shell ([`crate::remote::as_user`]): `switch` (e.g.
    /// `sudo su - func`) run with a forced terminal, sudo needs one and asks there.
    pub fn as_user_argv(&self, switch: &[u8]) -> Result<Argv, String> {
        host_only(self.conn, "Files as another user")?;
        if self.windows() {
            return Err("Files as another user needs a Unix host.".to_owned());
        }
        let mut argv = self.exec_argv(&super::as_user::announced(switch))?;
        let i = argv
            .iter()
            .position(|a| a == b"ssh")
            .ok_or("Unexpected ssh command shape.")?;
        argv.insert(i + 1, b"-tt".to_vec());
        Ok(argv)
    }

    /// The resource footer's own `sh` ([`super::footer_shell`]): it lives as long as the sessions,
    /// so it must not hold the port forwardings of `~/.ssh/config` or of the connection, and a
    /// refused password is not sent again.
    pub fn footer_argv(&self) -> Result<Argv, String> {
        let mut argv = self.as_user_argv(b"sh")?;
        let i = argv
            .iter()
            .position(|a| a == b"ssh")
            .ok_or("Unexpected ssh command shape.")?;
        let options = [
            "-o",
            "ClearAllForwardings=yes",
            "-o",
            "NumberOfPasswordPrompts=1",
        ];
        argv.splice(i + 1..i + 1, options.map(|o| o.as_bytes().to_vec()));
        Ok(argv)
    }

    fn exec_sh(&self, script: &[u8]) -> Result<Argv, String> {
        self.exec_argv(&[b"exec sh -c ".as_slice(), &quote_bytes(script)].concat())
    }

    /// A checksum of exactly the remote prefix, followed by one byte only if `head` succeeded.
    pub fn resume_prefix_argv(&self, path: &[u8], len: u64) -> Result<Argv, String> {
        host_only(self.conn, "Resume")?;
        if self.windows() || path.contains(&0) {
            return Err("This download cannot be resumed.".to_owned());
        }
        // macOS and the BSDs refuse `head -c 0`.
        let head = match len {
            0 => ":".to_owned(),
            _ => format!("head -c {len}"),
        };
        let script = [
            b"file=".as_slice(),
            &quote_bytes(path),
            b"; [ -f \"$file\" ] && { ",
            head.as_bytes(),
            b" < \"$file\" && printf x; } | cksum",
        ]
        .concat();
        let mut argv = self.exec_argv(&encoded_sh(&script, b"sh"))?;
        let i = argv
            .iter()
            .position(|a| a == b"ssh")
            .ok_or("Missing ssh command.")?;
        argv.insert(i + 1, b"-T".to_vec());
        Ok(argv)
    }

    /// `df -Pk` of `path` (POSIX format); [`parse_df_output`] reads the available 1024-byte
    /// blocks from its single data line.
    pub fn free_space_argv(&self, path: &[u8]) -> Result<Argv, String> {
        if self.windows() {
            return Err("A Windows host has no df.".to_owned());
        }
        let target: &[u8] = if path.is_empty() { b"." } else { path };
        no_backslash(target)?;
        self.exec_argv(&words(b"df -Pk", &[target]))
    }

    /// `du -sk --` of `path` in the background (Commander's folder size); [`parse_du_output`]
    /// reads the 1024-byte blocks of its single data line.
    pub fn dir_size_argv(&self, path: &[u8]) -> Result<Argv, String> {
        if self.windows() {
            return Err("A Windows host has no du.".to_owned());
        }
        let target: &[u8] = if path.is_empty() { b"." } else { path };
        no_backslash(target)?;
        self.exec_argv(&words(b"du -sk --", &[target]))
    }

    /// One shell command reporting the host's resources: CPU usage (two `/proc/stat` reads
    /// 1 s apart), network rates (two `/proc/net/dev` reads), memory (MemTotal /
    /// MemAvailable) and free/total space of `path` (`df -Pk .`), read by
    /// [`crate::remote::files::parse_resource_output`]. Windows has no /proc or df.
    pub fn resources_script(&self, path: &[u8]) -> Result<Vec<u8>, String> {
        host_only(self.conn, "Resource sampling")?;
        if self.windows() {
            return Err("A Windows host has no /proc.".to_owned());
        }
        let target: &[u8] = if path.is_empty() { b"." } else { path };
        no_backslash(target)?;
        Ok([
            b"cd -- ".as_slice(),
            &cd_target(target),
            b" || exit 1; { S1=$(head -n 1 /proc/stat); N1=$(cat /proc/net/dev); sleep 1; \
S2=$(head -n 1 /proc/stat); N2=$(cat /proc/net/dev); \
printf 'S1 %s\\nN1\\n%s\\nS2 %s\\nN2\\n%s\\nEND\\n' \"$S1\" \"$N1\" \"$S2\" \"$N2\"; \
grep -E '^(MemTotal|MemAvailable|MemFree|Buffers|Cached):' /proc/meminfo; df -Pk . | tail -1; } | \
awk 'function cpu_total(line,   a, n, i, t) { n = split(line, a, \" \"); t = 0; \
for (i = 2; i <= 9 && i <= n; i++) t += a[i] + 0; return t } \
function cpu_idle(line,   a) { split(line, a, \" \"); return (a[5] + 0) + (a[6] + 0) } \
function net_add(block, sum,   lines, n, i, p, f) { n = split(block, lines, \"\\n\"); \
for (i = 1; i <= n; i++) { if (index(lines[i], \":\") == 0) continue; \
split(lines[i], p, \":\"); split(p[2], f, \" \"); sum[\"rx\"] += f[1] + 0; sum[\"tx\"] += f[9] + 0 } } \
BEGIN { phase = \"\" } \
$0 == \"END\" { phase = \"tail\"; next } \
phase == \"tail\" { print; next } \
/^S1 / { s1 = substr($0, 4); phase = \"\"; next } \
/^S2 / { s2 = substr($0, 4); phase = \"\"; next } \
$0 == \"N1\" { phase = \"n1\"; next } \
$0 == \"N2\" { phase = \"n2\"; next } \
phase == \"n1\" { n1 = n1 $0 \"\\n\"; next } \
phase == \"n2\" { n2 = n2 $0 \"\\n\"; next } \
END { dt = cpu_total(s2) - cpu_total(s1); di = cpu_idle(s2) - cpu_idle(s1); \
cpu = (dt > 0) ? 100 * (dt - di) / dt : 0; if (cpu < 0) cpu = 0; if (cpu > 100) cpu = 100; \
a[\"rx\"] = 0; a[\"tx\"] = 0; b[\"rx\"] = 0; b[\"tx\"] = 0; net_add(n1, a); net_add(n2, b); \
rx = b[\"rx\"] - a[\"rx\"]; if (rx < 0) rx = 0; tx = b[\"tx\"] - a[\"tx\"]; if (tx < 0) tx = 0; \
printf \"CPU %.2f\\nNET %.0f %.0f\\n\", cpu, rx, tx }'",
        ]
        .concat())
    }

    /// [`Self::resources_script`] over the shared connection.
    pub fn resources_argv(&self, path: &[u8]) -> Result<Argv, String> {
        let argv = self.exec_sh(&self.resources_script(path)?)?;
        // Polled every few seconds: only over the shared connection, never a login of its own.
        if !argv.iter().any(|a| a.starts_with(b"ControlPath=")) {
            return Err("No shared connection to read resources through.".to_owned());
        }
        Ok(argv)
    }

    /// The Docker/Podman and Proxmox listings over an existing shared connection.
    pub fn workloads_argv(&self) -> Result<Argv, String> {
        let argv = self.exec_sh(&self.workloads_script()?)?;
        if !argv.iter().any(|a| a.starts_with(b"ControlPath=")) {
            return Err("No shared connection to discover workloads through.".to_owned());
        }
        Ok(argv)
    }

    /// The same listing for an existing POSIX footer shell.
    pub fn workloads_script(&self) -> Result<Vec<u8>, String> {
        host_only(self.conn, "Workload discovery")?;
        if self.windows() {
            return Err("Workload discovery requires a POSIX host.".to_owned());
        }
        Ok([
            super::containers::DISCOVERY_SCRIPT,
            super::proxmox::DISCOVERY_SCRIPT,
            b"printf '\\nTG-WORKLOADS-END\\n'\n",
        ]
        .concat())
    }

    /// `<size> <mtime seconds>` of a remote file (GNU / BusyBox `stat`), the base an
    /// edited copy is compared with before its save goes back.
    pub fn stat_argv(&self, path: &[u8]) -> Result<Argv, String> {
        if self.windows() {
            return self.exec_argv(&windows::stat(path));
        }
        no_backslash(path)?;
        self.exec_argv(&[b"stat -L -c '%s %Y' -- ".as_slice(), &quote_bytes(path)].concat())
    }

    pub fn mkdir_argv(&self, path: &[u8]) -> Result<Argv, String> {
        if self.windows() {
            return self.exec_argv(&windows::mkdir(path));
        }
        no_backslash(path)?;
        self.exec_argv(&[b"mkdir -p -- ".as_slice(), &quote_bytes(path)].concat())
    }

    /// Never clobbers; a POSIX existence check refuses with a readable message on stderr.
    pub fn rename_argv(&self, old: &[u8], new: &[u8]) -> Result<Argv, String> {
        if self.windows() {
            return self.exec_argv(&windows::rename(old, new));
        }
        let (o, n) = (quote_bytes(old), quote_bytes(new));
        let base = new.rsplit(|b| *b == b'/').next().unwrap_or(new);
        let msg = quote_bytes(&[b"'".as_slice(), base, b"' already exists"].concat());
        let script = [
            b"if [ -e ".as_slice(),
            &n,
            b" ] || [ -L ",
            &n,
            b" ]; then echo ",
            &msg,
            b" >&2; exit 17; fi; mv -- ",
            &o,
            b" ",
            &n,
        ]
        .concat();
        self.exec_sh(&script)
    }

    pub fn delete_argv(&self, path: &[u8]) -> Result<Argv, String> {
        self.delete_many_argv(&[path])
    }

    /// One `rm -rf` for a multi-selection. Guard 11: `""`, `/`, `.`, `..` (also with trailing
    /// slashes) are refused.
    pub fn delete_many_argv<P: AsRef<[u8]>>(&self, paths: &[P]) -> Result<Argv, String> {
        if paths.is_empty() {
            return Err("Nothing to delete.".to_owned());
        }
        let placeholder = |p: &P| placeholder_path(p.as_ref());
        if paths.iter().any(placeholder) {
            return Err("Refusing to delete the root or a relative placeholder path.".to_owned());
        }
        for p in paths {
            no_backslash(p.as_ref())?;
        }
        if self.windows() {
            return self.exec_argv(&windows::delete_many(paths));
        }
        self.exec_argv(&words(b"rm -rf --", paths))
    }

    /// Copy a multi-selection into `target`, checking each item for conflicts before copying it.
    pub fn copy_many_argv<P: AsRef<[u8]>, T: AsRef<[u8]>>(
        &self,
        sources: &[P],
        target: T,
    ) -> Result<Argv, String> {
        let target = target.as_ref();
        self.transfer_many_guards(sources, target)?;
        let script = [
            b"item_done() { :; }; ".as_slice(),
            COPY_WORKER,
            COPY_MANY_SCRIPT,
        ]
        .concat();
        self.exec_argv(&sh_paths(script, target, false, sources))
    }

    /// One `cp -R -p` of `source` onto the full path `target` (Commander Shift+F5). Never
    /// replaces an existing entry: a POSIX check refuses with a readable message and exit 17.
    pub fn copy_as_argv<S: AsRef<[u8]>, T: AsRef<[u8]>>(
        &self,
        source: S,
        target: T,
    ) -> Result<Argv, String> {
        let (source, target) = (source.as_ref(), target.as_ref());
        self.copy_as_guards(source, target)?;
        let (s, t) = (quote_bytes(source), quote_bytes(target));
        let base = remote_basename(target);
        let msg = quote_bytes(&[b"'".as_slice(), base, b"' already exists"].concat());
        let script = [
            b"if [ -e ".as_slice(),
            &t,
            b" ] || [ -L ",
            &t,
            b" ]; then echo ",
            &msg,
            b" >&2; exit 17; fi; cp -R -p -- ",
            &s,
            b" ",
            &t,
        ]
        .concat();
        self.exec_sh(&script)
    }

    fn copy_as_guards(&self, source: &[u8], target: &[u8]) -> Result<(), String> {
        if placeholder_path(source) || placeholder_path(target) {
            return Err("Refusing to copy the root or a relative placeholder path.".to_owned());
        }
        no_backslash(source)?;
        no_backslash(target)?;
        if self.windows() {
            return Err("Copying within a Windows host is not available yet.".to_owned());
        }
        let source_norm = normalized_remote_path(source);
        let target_norm = normalized_remote_path(target);
        if target_norm == source_norm
            || (target_norm.starts_with(source_norm)
                && target_norm.get(source_norm.len()) == Some(&b'/'))
        {
            return Err("A folder cannot go into itself.".to_owned());
        }
        Ok(())
    }

    /// The queued variant keeps stdin open for cancellation and reports each processed item.
    pub fn host_copy_argv(
        &self,
        operation: super::transfers::HostOperation,
        sources: &[Vec<u8>],
        target: &[u8],
        retry: bool,
    ) -> Result<Argv, String> {
        use super::transfers::HostOperation;
        host_only(self.conn, "Queued host copies")?;
        if operation == HostOperation::CopyAs {
            let [source] = sources else {
                return Err("Select one item to copy under a new name.".to_owned());
            };
            self.copy_as_guards(source, target)?;
        } else {
            self.transfer_many_guards(sources, target)?;
        }
        self.exec_argv(&host_copy_command(operation, sources, target, retry))
    }

    /// One `mv` of a multi-selection into `target`; the same guards as [`Self::copy_many_argv`].
    /// Merges folders like mc/Total Commander: entry by entry and recursively; a file over a
    /// file is replaced (`mv -f`), a folder over a folder is entered and the emptied source
    /// `rmdir`ed. A file↔folder clash (or a symlink to a folder in the target) reports on
    /// stderr, leaves that entry in the source and continues with the rest; non-zero status. So
    /// does an entry that is its own target (the target folder reached through a link).
    pub fn move_many_argv<P: AsRef<[u8]>, T: AsRef<[u8]>>(
        &self,
        sources: &[P],
        target: T,
    ) -> Result<Argv, String> {
        let target = target.as_ref();
        self.transfer_many_guards(sources, target)?;
        let script = [b"item_done() { :; }; ".as_slice(), MOVE_MANY_SCRIPT].concat();
        self.exec_argv(&sh_paths(script, target, false, sources))
    }

    fn transfer_many_guards<P: AsRef<[u8]>>(
        &self,
        sources: &[P],
        target: &[u8],
    ) -> Result<(), String> {
        if sources.is_empty() {
            return Err("Nothing to copy or move.".to_owned());
        }
        if sources.iter().any(|p| placeholder_path(p.as_ref())) {
            return Err(
                "Refusing to copy or move the root or a relative placeholder path.".to_owned(),
            );
        }
        if target.is_empty() {
            return Err("Refusing to copy or move onto an empty path.".to_owned());
        }
        for source in sources {
            no_backslash(source.as_ref())?;
        }
        no_backslash(target)?;
        if self.windows() {
            return Err("Copying within a Windows host is not available yet.".to_owned());
        }
        let target_norm = normalized_remote_path(target);
        for source in sources {
            let source_norm = normalized_remote_path(source.as_ref());
            if source_norm == target_norm
                || (target_norm.starts_with(source_norm)
                    && target_norm.get(source_norm.len()) == Some(&b'/'))
            {
                return Err("A folder cannot go into itself.".to_owned());
            }
        }
        Ok(())
    }

    pub fn chmod_argv<P: AsRef<[u8]>>(
        &self,
        paths: &[P],
        mode: i64,
        recursive: bool,
    ) -> Result<Argv, String> {
        if paths.is_empty() {
            return Err("Nothing to change.".to_owned());
        }
        if !(0..=0o7777).contains(&mode) {
            return Err("Invalid mode.".to_owned());
        }
        if self.windows() {
            return Err("A Windows host has no permission bits to change.".to_owned());
        }
        for p in paths {
            no_backslash(p.as_ref())?;
        }
        let head = format!("chmod {}{mode:04o} --", if recursive { "-R " } else { "" });
        self.exec_argv(&words(head.as_bytes(), paths))
    }
}

/// A login shell (fish included) reads a backslash in a path differently from POSIX `sh`;
/// commands run by the login shell refuse such paths rather than quote them.
pub const BACKSLASH_MSG: &str = "Name contains a backslash — not supported on this host";

fn no_backslash(path: &[u8]) -> Result<(), String> {
    if path.contains(&b'\\') {
        return Err(BACKSLASH_MSG.to_owned());
    }
    Ok(())
}

/// `""`, `/`, `.`, `..` (also with trailing slashes): refused as a destructive path.
fn placeholder_path(p: &[u8]) -> bool {
    let t = rstrip_slashes(p);
    t.is_empty() || t == b"." || t == b".."
}

/// `p` without trailing `/`, keeping `/` itself.
fn normalized_remote_path(p: &[u8]) -> &[u8] {
    let t = rstrip_slashes(p);
    if t.is_empty() && p.first() == Some(&b'/') {
        b"/"
    } else {
        t
    }
}

pub(super) fn remote_basename(path: &[u8]) -> &[u8] {
    let path = normalized_remote_path(path);
    path.rsplit(|b| *b == b'/').next().unwrap_or(path)
}

pub(super) fn host_copy_command(
    operation: super::transfers::HostOperation,
    sources: &[Vec<u8>],
    target: &[u8],
    retry: bool,
) -> Vec<u8> {
    use super::transfers::HostOperation;
    let mut script = [
        br#"item_done() { printf "%s\n" "#.as_slice(),
        super::transfers::HOST_ITEM_LINE,
        b"; }; work() { ",
    ]
    .concat();
    match operation {
        HostOperation::CopyAs => {
            script.extend(COPY_WORKER);
            script.extend(br#"t=$1; s=$3; if [ -e "$t" ] || [ -L "$t" ]; then printf "'%s' already exists\n" "${t##*/}" >&2; exit 17; fi; copy "$s" "$t"; r=$?; item_done; exit "$r"; "#);
        }
        HostOperation::Copy => {
            script.extend(COPY_WORKER);
            script.extend(COPY_MANY_SCRIPT);
        }
        HostOperation::Move => {
            script.extend(b"trap 'exit 143' TERM; ");
            script.extend(MOVE_MANY_SCRIPT);
        }
    }
    script.extend(HOST_COPY_WATCH);
    sh_paths(script, target, retry, sources)
}

// The login shell sees no newlines, history characters or raw path bytes. Decode inside POSIX sh,
// where the trailing dot keeps command substitution from stripping the script's final newlines.
pub(super) fn encoded_sh(script: &[u8], shell: &[u8]) -> Vec<u8> {
    let mut line =
        br#"exec sh -c 's=$(printf %b "$0.") || exit; exec "$@" -c "${s%.}"' '"#.to_vec();
    for &b in script {
        if matches!(b, b' '..=b'~') && !matches!(b, b'\'' | b'!' | b'\\') {
            line.push(b);
        } else {
            line.extend([
                b'\\',
                b'0',
                b'0' + (b >> 6),
                b'0' + ((b >> 3) & 7),
                b'0' + (b & 7),
            ]);
        }
    }
    line.extend(b"' ");
    line.extend(shell);
    line
}

fn sh_paths<P: AsRef<[u8]>>(
    mut script: Vec<u8>,
    target: &[u8],
    retry: bool,
    sources: &[P],
) -> Vec<u8> {
    // csh takes no line break inside quotes.
    for b in &mut script {
        if *b == b'\n' {
            *b = b' ';
        }
    }
    let mut cmd = [
        b"exec sh -c ".as_slice(),
        &quote_bytes(&script),
        b" sh ",
        &quote_bytes(target),
        if retry { b" 1" } else { b" 0" },
    ]
    .concat();
    for source in sources {
        cmd.push(b' ');
        cmd.extend(quote_bytes(source.as_ref()));
    }
    cmd
}

const COPY_MANY_SCRIPT: &[u8] = br#"t=$1; shift 2;
while [ "$t" != / ] && [ "${t%/}" != "$t" ]; do t=${t%/}; done;
if [ -L "$t" ]; then printf 'Cannot copy into a link: %s\n' "$t" >&2; exit 1; fi;
status=0;
for s do
  b=$s;
  while [ "${b%/}" != "$b" ]; do b=${b%/}; done;
  d=${t%/}/${b##*/};
  copy "$s" "$d" "${t%/}/" || status=1; item_done;
done;
exit "$status"; "#;

// `wait` is interruptible for a background cp. The trap also covers TERM just before wait.
// shortcut: a separate process can change the destination after the preflight; use a
// descriptor-relative copy worker if the same directory must be protected from concurrent edits.
const COPY_WORKER: &[u8] = br#"p=; stopped=0;
stop_copy() { stopped=1; if [ -n "$p" ]; then kill "$p" 2>/dev/null; fi; };
trap stop_copy TERM;
clash() { printf 'Cannot replace this destination: %s\n' "$1" >&2; };
check_pair() {
  if [ -L "$2" ]; then clash "$2"; return 1; fi;
  [ -e "$2" ] || return 0;
  if [ -d "$1" ] && [ ! -L "$1" ]; then
    [ -d "$2" ] || { clash "$2"; return 1; };
  elif [ -d "$2" ]; then
    clash "$2"; return 1;
  fi;
};
check_tree() (
  check_pair "$1" "$2" || exit 1;
  if [ -d "$1" ] && [ ! -L "$1" ] && [ -d "$2" ]; then
    [ -r "$1" ] && [ -x "$1" ] ||
      { printf 'Cannot read this folder: %s\n' "$1" >&2; exit 1; };
    for entry in "${1%/}"/* "${1%/}"/.*; do
      name=${entry##*/}; case $name in .|..) continue;; esac;
      [ -e "$entry" ] || [ -L "$entry" ] || continue;
      if [ -d "$entry" ] && [ ! -L "$entry" ]; then
        check_tree "$entry" "$2/$name" || exit 1;
      else
        check_pair "$entry" "$2/$name" || exit 1;
      fi;
    done;
  fi;
);
copy() {
  [ "$stopped" = 0 ] || exit 143;
  check_tree "$1" "$2" || return 1;
  [ "$stopped" = 0 ] || exit 143;
  cp -R -p -- "$1" "${3-$2}" & p=$! ;
  if [ "$stopped" = 1 ]; then stop_copy; fi;
  wait "$p"; r=$?;
  if [ "$stopped" = 1 ]; then wait "$p" 2>/dev/null; exit 143; fi;
  p=; [ "$stopped" = 0 ] || exit 143;
  return "$r";
};
"#;

// The initial line distinguishes a live control pipe from a login with StdinNull.
const HOST_COPY_WATCH: &[u8] = br#"};
exec 3<&0; work "$@" 3<&- & c=$! ;
( if IFS= read -r line <&3; then while IFS= read -r line <&3; do :; done; kill "$c" 2>/dev/null; fi; ) & w=$! ;
exec 3<&-; wait "$c"; r=$?; kill "$w" 2>/dev/null; wait "$w" 2>/dev/null; exit "$r"
"#;

/// Merge-move one entry at a time over real folders. Between `[ -e "$d" ]` and `mv`, someone
/// may create folder `d`; `mv` then puts the entry inside it, nothing is lost.
// Sent as one line (see `move_many_argv`): every statement ends itself, and "!" stands only before
// a blank or "=", which csh leaves alone.
const MOVE_MANY_SCRIPT: &[u8] = br#"t=$1; retry=$2; shift 2;
m() (
s=$1; d=$2;
if [ ! -e "$d" ] && [ ! -L "$d" ]; then
  mv -- "$s" "$d";
  exit $?;
fi;
if [ "$s" -ef "$d" ] 2>/dev/null; then
  printf "termigator: %s and %s are the same\\n" "$s" "$d" >&2;
  exit 1;
fi;
if [ -L "$d" ] && [ -d "$d" ]; then
  printf "termigator: cannot overwrite %s with %s\n" "$d" "$s" >&2;
  exit 1;
fi;
if [ -d "$s" ] && [ ! -L "$s" ]; then
  if [ -d "$d" ] && [ ! -L "$d" ]; then
    status=0;
    for x in "$s"/* "$s"/.*; do
      c=${x##*/};
      case $c in .|..) continue;; esac;
      [ -e "$x" ] || [ -L "$x" ] || continue;
      m "$x" "$d/$c" || status=1;
    done;
    rmdir -- "$s" || status=1;
    exit "$status";
  fi;
  printf "termigator: cannot overwrite %s with %s\n" "$d" "$s" >&2;
  exit 1;
fi;
if [ -d "$d" ] && [ ! -L "$d" ]; then
  printf "termigator: cannot overwrite %s with %s\n" "$d" "$s" >&2;
  exit 1;
fi;
mv -f -- "$s" "$d";
exit $?;
);
status=0;
for s do
  b=$s;
  while [ "${b%/}" != "$b" ]; do b=${b%/}; done;
  b=${b##*/};
  d=$t/$b;
  if [ "$retry" = 1 ] && [ ! -e "$s" ] && [ ! -L "$s" ] && { [ -e "$d" ] || [ -L "$d" ]; }; then
    item_done; continue;
  fi;
  m "$s" "$d" || status=1;
  item_done;
done;
exit "$status";
"#;

/// `head` followed by every path, quoted, each after a space.
fn words<P: AsRef<[u8]>>(head: &[u8], paths: &[P]) -> Vec<u8> {
    let mut cmd = head.to_vec();
    for p in paths {
        cmd.push(b' ');
        cmd.extend(quote_bytes(p.as_ref()));
    }
    cmd
}

/// `-rwxr-x---` gives `0o750`; setuid / setgid / sticky (`s`/`S`, `t`/`T`) are folded in.
pub fn mode_bits(mode: &str) -> u32 {
    let c: Vec<char> = mode.chars().collect();
    if c.len() < 10 {
        return 0;
    }
    let mut bits = 0;
    for (i, ch) in c[1..10].iter().enumerate() {
        if !matches!(ch, '-' | 'S' | 'T') {
            bits |= 1 << (8 - i);
        }
    }
    for (pos, bit, chars) in [(3, 0o4000, "sS"), (6, 0o2000, "sS"), (9, 0o1000, "tT")] {
        if chars.contains(c[pos]) {
            bits |= bit;
        }
    }
    bits
}

/// `(available, total)` bytes from `df -Pk` output: the first data line's `Available` and
/// `1024-blocks` columns are in 1024-byte blocks, and the mount point (the last column) may
/// contain spaces. `None` on no data line, a header only or garbage.
pub fn parse_df_space(text: &[u8]) -> Option<(u64, u64)> {
    let text = String::from_utf8_lossy(text);
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 6 || fields[0] == "Filesystem" {
            continue;
        }
        let Ok(total) = fields[1].parse::<u64>() else {
            continue;
        };
        let Ok(used) = fields[2].parse::<u64>() else {
            continue;
        };
        let Ok(available) = fields[3].parse::<u64>() else {
            continue;
        };
        let capacity = fields[4]
            .strip_suffix('%')
            .and_then(|v| v.parse::<u64>().ok());
        if capacity.is_none() || total < used {
            continue;
        }
        return Some((available.checked_mul(1024)?, total.checked_mul(1024)?));
    }
    None
}

/// Free bytes from `df -Pk` output; [`parse_df_space`] also gives the total.
pub fn parse_df_output(text: &[u8]) -> Option<u64> {
    parse_df_space(text).map(|(available, _)| available)
}

/// Folder size in bytes from `du -sk`: the first data line's block count (1024-byte blocks),
/// with the path after it; `None` on empty output or garbage.
pub fn parse_du_output(text: &[u8]) -> Option<u64> {
    let text = String::from_utf8_lossy(text);
    let line = text.lines().find(|l| !l.trim().is_empty())?;
    let blocks = line.split_whitespace().next()?.parse::<u64>().ok()?;
    blocks.checked_mul(1024)
}

/// `1536` gives `1.5 K`; bytes are whole numbers.
pub fn human_size(n: i64) -> String {
    let mut f = n as f64;
    for unit in ["B", "K", "M", "G", "T"] {
        if f < 1024.0 || unit == "T" {
            return if unit == "B" {
                format!("{} B", f as i64)
            } else {
                format!("{f:.1} {unit}")
            };
        }
        f /= 1024.0;
    }
    format!("{n} B")
}

/// The name for showing; undecodable bytes become U+FFFD (Qt would silently drop them).
pub fn display_name(name: &[u8]) -> String {
    String::from_utf8_lossy(name).into_owned()
}

/// Stable per-host key for remembered Files-panel state (bookmarks, last folder). A container goes
/// by its name here: recreated, or restored with the last session, it has another ID.
pub fn host_key(conn: &Value) -> String {
    let key = host_login(conn);
    match container_of(conn) {
        Ok(Some(c)) => format!("{key}\n{}:{}", c.runtime.executable(), c.name),
        _ => container_key(conn, key),
    }
}

fn container_key(conn: &Value, key: String) -> String {
    match container_of(conn) {
        Ok(Some(c)) => format!("{key}\n{}:{}", c.runtime.executable(), c.id()),
        Ok(None) => key,
        Err(_) => format!("{key}\ninvalid container"),
    }
}

fn host_login(conn: &Value) -> String {
    format!(
        "{}@{}:{}",
        str_or(conn.get("user"), ""),
        str_or(conn.get("host"), ""),
        str_or(conn.get("port"), "22")
    )
}

/// Which filesystem `conn` reaches, including its route and container identity.
pub fn machine_key(conn: &Value) -> String {
    container_key(conn, login_key(conn))
}

/// Which SSH login `conn` needs, independent of the container executed after login.
pub fn login_key(conn: &Value) -> String {
    let hops =
        normalize_proxy_jump_hops(conn).map_or_else(|_| proxy_jump(conn), |hops| hops.join(","));
    let mut key = host_login(conn);
    if !hops.is_empty() {
        key = format!("{key} via {hops}");
    }
    for option in route_options(conn) {
        key = format!("{key} {option}");
    }
    key
}

/// The extra ssh options that send the login to another server or user than the entry names.
pub(crate) fn route_options(conn: &Value) -> Vec<String> {
    let args = extra_args_list(conn);
    let mut args = args.iter();
    let mut out = Vec::new();
    while let Some(arg) = args.next() {
        let Some(flag) = ["-o", "-p", "-l", "-J", "-F"]
            .into_iter()
            .find(|f| arg.starts_with(f))
        else {
            continue;
        };
        let glued = &arg[flag.len()..];
        let value = if glued.is_empty() {
            args.next().map_or("", String::as_str)
        } else {
            glued
        }
        .trim();
        if flag != "-o" {
            out.push(format!("{flag} {value}"));
            continue;
        }
        let (name, value) = value
            .split_once(|c: char| c == '=' || c.is_whitespace())
            .unwrap_or((value, ""));
        let name = name.to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "hostname" | "port" | "user" | "proxycommand" | "proxyjump"
        ) {
            out.push(format!("{name}={}", value.trim_start_matches(['=', ' '])));
        }
    }
    out
}

/// Whether an ssh run failed because the server wanted a password (or key) it did not get:
/// the background commands of Files run with `BatchMode`, so without a saved password and
/// before the terminal's own login has created the shared connection they end like this.
pub fn is_auth_failure(rc: i32, stderr: &[u8]) -> bool {
    if rc != 255 {
        return false;
    }
    let text = String::from_utf8_lossy(stderr).to_lowercase();
    text.contains("permission denied") || text.contains("authentication failed")
}

/// `conn` with `password` set (a password typed into Files for this session).
pub fn with_typed_password(conn: &Value, password: &str) -> Value {
    let mut out = conn.clone();
    if let Value::Map(pairs) = &mut out {
        pairs.retain(|(k, _)| !matches!(k, Value::Str(s) if s == "password"));
        pairs.push((
            Value::Str("password".to_owned()),
            Value::Str(password.to_owned()),
        ));
    }
    out
}

fn default_edit_root() -> PathBuf {
    let base = platform::cache_home().unwrap_or_else(|| PathBuf::from(".cache"));
    base.join("termigator").join("edit")
}

fn default_view_root() -> PathBuf {
    let base = platform::cache_home().unwrap_or_else(|| PathBuf::from(".cache"));
    base.join("termigator").join("view")
}

/// At start: working copies of earlier runs are gone with their sessions, so they are deleted
/// (their content came from servers).
pub fn clear_edit_cache() {
    let _ = std::fs::remove_dir_all(default_edit_root());
    let _ = std::fs::remove_dir_all(default_view_root());
}

/// Local working copy for "Edit": one stable folder per host + remote path under
/// `$XDG_CACHE_HOME/termigator/edit` (or `cache_root`), named after the remote file.
pub fn edit_cache_path(conn: &Value, remote_path: &[u8], cache_root: Option<&Path>) -> PathBuf {
    cache_path(
        conn,
        remote_path,
        cache_root.map_or_else(default_edit_root, Path::to_path_buf),
    )
}

/// Local read-only copy for "View": one stable folder per host + remote path under
/// `$XDG_CACHE_HOME/termigator/view` (or `cache_root`), named after the remote file.
pub fn view_cache_path(conn: &Value, remote_path: &[u8], cache_root: Option<&Path>) -> PathBuf {
    cache_path(
        conn,
        remote_path,
        cache_root.map_or_else(default_view_root, Path::to_path_buf),
    )
}

fn cache_path(conn: &Value, remote_path: &[u8], root: PathBuf) -> PathBuf {
    let mut key = [
        str_or_none(conn.get("user")).as_bytes(),
        b"@",
        str_or_none(conn.get("host")).as_bytes(),
        b":",
        str_or(conn.get("port"), "22").as_bytes(),
        b":",
        remote_path,
    ]
    .concat();
    // Behind other jump hosts it is another machine; without hops the path stays as it was.
    let machine = machine_key(conn);
    if conn.get(CONTAINER_KEY).is_some() || machine != host_key(conn) {
        key.push(0);
        key.extend_from_slice(machine.as_bytes());
    }
    let digest: String = Sha1::digest(&key)
        .iter()
        .take(6)
        .map(|b| format!("{b:02x}"))
        .collect();
    let trimmed = rstrip_slashes(remote_path);
    let base = trimmed.rsplit(|b| *b == b'/').next().unwrap_or(trimmed);
    // `.` / `..` or a name unsafe on any system (separators, colon, control bytes, a trailing
    // dot or space) from a hostile server would climb out or hide a file type.
    let unsafe_name = base
        .iter()
        .any(|b| matches!(*b, b'\\' | b':' | 0..=0x1f | 0x7f))
        || matches!(base.last(), Some(b'.' | b' '));
    let name = if base.is_empty() || base == b"." || base == b".." || unsafe_name {
        b"file".to_vec()
    } else {
        base.to_vec()
    };
    root.join(digest).join(platform::os_string_from_vec(name))
}

/// `posixpath.join(parent or "/", name)`.
pub fn remote_join(parent: &[u8], name: &[u8]) -> Vec<u8> {
    if name.starts_with(b"/") {
        return name.to_vec();
    }
    let mut path = if parent.is_empty() {
        b"/".to_vec()
    } else {
        parent.to_vec()
    };
    if !path.ends_with(b"/") {
        path.push(b'/');
    }
    path.extend_from_slice(name);
    path
}

/// `posixpath.dirname(path.rstrip("/")) or "/"`.
pub fn remote_parent(path: &[u8]) -> Vec<u8> {
    let p = rstrip_slashes(if path.is_empty() { b"/" } else { path });
    let head = &p[..p.iter().rposition(|b| *b == b'/').map_or(0, |i| i + 1)];
    let head = if head.iter().all(|b| *b == b'/') {
        head
    } else {
        rstrip_slashes(head)
    };
    if head.is_empty() {
        b"/".to_vec()
    } else {
        head.to_vec()
    }
}

// ---------------------------------------------------------------------------------------------
// Parsing

/// Quoted repr of the first 80 characters of the bytes (invalid bytes escaped), for error messages.
fn repr80(b: &[u8]) -> String {
    let mut items: Vec<Result<char, u8>> = Vec::new();
    let mut rest = b;
    while !rest.is_empty() {
        match std::str::from_utf8(rest) {
            Ok(s) => {
                items.extend(s.chars().map(Ok));
                break;
            }
            Err(e) => {
                let (good, bad) = rest.split_at(e.valid_up_to());
                items.extend(
                    std::str::from_utf8(good)
                        .into_iter()
                        .flat_map(str::chars)
                        .map(Ok),
                );
                let n = e.error_len().unwrap_or(bad.len());
                items.extend(bad[..n].iter().map(|b| Err(*b)));
                rest = &bad[n..];
            }
        }
    }
    items.truncate(80);
    let has = |q: char| items.contains(&Ok(q));
    let quote = if has('\'') && !has('"') { '"' } else { '\'' };
    let mut out = String::from(quote);
    for it in items {
        match it {
            Ok(c) if c == quote => {
                out.push('\\');
                out.push(c);
            }
            Ok(c) => {
                let one = quote_repr(&c.to_string());
                out.push_str(&one[1..one.len() - 1]);
            }
            Err(byte) => out.push_str(&format!("\\udc{byte:02x}")),
        }
    }
    out.push(quote);
    out
}

fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

fn first_char(b: &[u8]) -> Option<char> {
    let head = &b[..b.len().min(4)];
    let s = match std::str::from_utf8(head) {
        Ok(s) => s,
        Err(e) => std::str::from_utf8(&head[..e.valid_up_to()]).ok()?,
    };
    s.chars().next()
}

fn last_char(b: &[u8]) -> Option<char> {
    (1..=b.len().min(4)).find_map(|k| std::str::from_utf8(&b[b.len() - k..]).ok()?.chars().next())
}

/// Strips leading/trailing Unicode whitespace over bytes (invalid bytes are never whitespace).
fn strip_space_bytes(mut b: &[u8]) -> &[u8] {
    while let Some(c) = first_char(b).filter(|c| is_space(*c)) {
        b = &b[c.len_utf8()..];
    }
    while let Some(c) = last_char(b).filter(|c| is_space(*c)) {
        b = &b[..b.len() - c.len_utf8()];
    }
    b
}

/// `splitlines` over bytes (`\n \r \r\n \v \f \x1c-\x1e`, U+0085, U+2028, U+2029;
/// a lead byte always starts a new character, so scanning bytes finds exactly those).
fn splitlines(b: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < b.len() {
        let sep = match b[i] {
            b'\r' if b.get(i + 1) == Some(&b'\n') => 2,
            b'\n' | b'\r' | 0x0b | 0x0c | 0x1c..=0x1e => 1,
            0xc2 if b.get(i + 1) == Some(&0x85) => 2,
            0xe2 if b.get(i + 1) == Some(&0x80) && matches!(b.get(i + 2), Some(0xa8 | 0xa9)) => 3,
            _ => 0,
        };
        if sep == 0 {
            i += 1;
        } else {
            out.push(&b[start..i]);
            i += sep;
            start = i;
        }
    }
    if start < b.len() {
        out.push(&b[start..]);
    }
    out
}

fn find_sub(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// `bytes.partition(b"\n")`: the part before and after the first newline (`rest` empty if none).
fn partition_nl(b: &[u8]) -> (&[u8], &[u8]) {
    match b.iter().position(|c| *c == b'\n') {
        Some(i) => (&b[..i], &b[i + 1..]),
        None => (b, &[]),
    }
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// `int(s)` of a size field; anything unparsable is 0.
fn parse_size(b: &[u8]) -> i64 {
    std::str::from_utf8(b)
        .ok()
        .and_then(|s| value_int(&Value::Str(s.to_owned())))
        .unwrap_or(0)
}

fn parse_find_records(body: &[u8]) -> Vec<RemoteEntry> {
    let fields: Vec<&[u8]> = body.split(|b| *b == 0).collect();
    let mut entries = Vec::new();
    for rec in fields.as_chunks::<FIND_FIELDS>().0 {
        let (mode, size, mtime, owner, name, target) =
            (rec[0], rec[1], rec[2], rec[3], rec[4], rec[5]);
        if mode.is_empty() || name.is_empty() {
            continue;
        }
        let kind = mode[0];
        entries.push(RemoteEntry {
            hidden: name.starts_with(b"."),
            name: name.to_vec(),
            is_dir: kind == b'd',
            is_link: kind == b'l',
            size: parse_size(size),
            mode: lossy(mode),
            mtime: lossy(mtime),
            link_target: if kind == b'l' {
                target.to_vec()
            } else {
                Vec::new()
            },
            owner: lossy(owner),
        });
    }
    entries
}

/// `LC_ALL=C ls -lAn`: mode links uid gid size  month day time|year  name[ -> target]. Sizes of
/// device nodes appear as "major, minor" (stored as 0). `\s` is the ASCII whitespace set plus the
/// `\x1c-\x1f` separators.
static LS_LINE_RE: LazyLock<Regex> = LazyLock::new(|| {
    let (s, n) = (r"[\s\x1c-\x1f]", r"[^\s\x1c-\x1f]");
    let pat = format!(
        r"(?-u)^([bcdlps-][rwxsStT-]{{9}}[+.@]?){s}+\d+{s}+({n}+){s}+({n}+){s}+(\d+|\d+,{s}*\d+){s}+({n}+{s}+{n}+{s}+{n}+){s}(.+)$"
    );
    Regex::new(&pat).unwrap_or_else(|e| unreachable!("static regex: {e}"))
});

/// `(resolved_path, entries)` from the output of [`RemoteOps::list_dir_argv`]; output without the
/// marker is read as the older plain `pwd` + `ls -lAn` form. Errors carry the messages shown to the user.
pub fn parse_ls_output(text: &[u8]) -> Result<(Vec<u8>, Vec<RemoteEntry>), String> {
    let unexpected =
        |cwd: &[u8]| format!("Unexpected response (no absolute path): {}", repr80(cwd));
    let container = find_sub(text, CONTAINER_LS_MARKER);
    let (cwd, text) = if container.is_some() || find_sub(text, LS_MARKER.as_bytes()).is_some() {
        let (cwd, rest) = if let Some(i) = container {
            let after = &text[i + CONTAINER_LS_MARKER.len()..];
            let split = after
                .iter()
                .position(|&b| b == 0)
                .ok_or_else(|| unexpected(after))?;
            (&after[..split], &after[split + 1..])
        } else {
            let key = [LS_MARKER.as_bytes(), b"\n"].concat();
            let after = find_sub(text, &key).map_or(text, |i| &text[i + key.len()..]);
            partition_nl(after)
        };
        let (tag, body) = partition_nl(rest);
        if !cwd.starts_with(b"/") {
            return Err(unexpected(cwd));
        }
        if tag == b"F" {
            return Ok((cwd.to_vec(), parse_find_records(body)));
        }
        (
            Some(if container.is_some() {
                cwd
            } else {
                strip_space_bytes(cwd)
            }),
            body,
        )
    } else {
        (None, text)
    };
    let mut lines = splitlines(text).into_iter().peekable();
    let cwd = if let Some(cwd) = cwd {
        cwd
    } else {
        while lines.next_if(|l| strip_space_bytes(l).is_empty()).is_some() {}
        let Some(first) = lines.next() else {
            return Err("Empty response from the remote host.".to_owned());
        };
        strip_space_bytes(first)
    };
    if !cwd.starts_with(b"/") {
        return Err(unexpected(cwd));
    }
    let mut entries = Vec::new();
    for ln in lines {
        if strip_space_bytes(ln).is_empty() || ln.starts_with(b"total ") {
            continue;
        }
        let Some(m) = LS_LINE_RE.captures(ln) else {
            continue; // exotic line (odd locale): skip rather than fail the listing
        };
        let mode = &m[1];
        let is_link = mode[0] == b'l';
        let mut name = m[6].to_vec();
        let mut link_target = Vec::new();
        if is_link && let Some(i) = find_sub(&name, b" -> ") {
            link_target = name[i + 4..].to_vec();
            name.truncate(i);
        }
        entries.push(RemoteEntry {
            hidden: name.starts_with(b"."),
            name,
            is_dir: mode[0] == b'd',
            is_link,
            size: parse_size(&m[4]),
            mode: lossy(mode),
            mtime: lossy(&m[5]),
            link_target,
            owner: format!("{}:{}", lossy(&m[2]), lossy(&m[3])),
        });
    }
    Ok((cwd.to_vec(), entries))
}

#[cfg(test)]
mod df_tests {
    use super::parse_df_output;

    #[test]
    fn parses_available_blocks_including_spaces_and_garbage() {
        let normal = b"Filesystem     1024-blocks    Used Available Capacity Mounted on\n\
                       /dev/sda1          1000000  400000    600000      40% /\n";
        assert_eq!(parse_df_output(normal), Some(600000 * 1024));

        let spaced = b"Filesystem 1024-blocks Used Available Capacity Mounted on\n\
                       /dev/sdb1 2048 1024 1024 50% /mnt/my drive\n";
        assert_eq!(parse_df_output(spaced), Some(1024 * 1024));

        assert_eq!(parse_df_output(b""), None);
        assert_eq!(
            parse_df_output(b"Filesystem 1024-blocks Used Available Capacity Mounted on\n"),
            None
        );
        assert_eq!(parse_df_output(b"garbage\nnot a df line\n"), None);
        assert_eq!(parse_df_output(b"bad 10 20 nope 30% /\n"), None);
    }
}

#[cfg(test)]
mod du_tests {
    use super::{RemoteOps, parse_du_output};
    use crate::config::doc::Value;
    use crate::proto::ssh::Env;

    fn fake_env() -> Env {
        Env {
            which: Box::new(|n| Some(format!("/usr/bin/{n}"))),
            control_dir: None,
            home: None,
        }
    }

    #[test]
    fn dir_size_argv_runs_du_with_a_quoted_path() {
        let conn = Value::from_json(&serde_json::json!({"host": "h", "user": "u"}));
        let launch = Value::Null;
        let env = fake_env();
        let ops = RemoteOps {
            conn: &conn,
            launch: &launch,
            env: &env,
        };
        let argv = ops.dir_size_argv(b"/srv/my drive").expect("argv");
        assert_eq!(
            argv.last().map(Vec::as_slice),
            Some(b"du -sk -- '/srv/my drive'".as_slice())
        );
        let windows = Value::from_json(
            &serde_json::json!({"host": "h", "user": "u", "remote_os": "windows"}),
        );
        let ops = RemoteOps {
            conn: &windows,
            launch: &launch,
            env: &env,
        };
        assert!(ops.dir_size_argv(b"/srv").is_err());
    }

    #[test]
    fn parse_du_output_reads_kilobyte_blocks() {
        assert_eq!(parse_du_output(b"1536\t/srv/my drive\n"), Some(1536 * 1024));
        assert_eq!(parse_du_output(b"\n2048\t/srv\n"), Some(2048 * 1024));
        assert_eq!(parse_du_output(b""), None);
        assert_eq!(parse_du_output(b"du: cannot access\n"), None);
    }
}

#[cfg(test)]
mod cache_path_tests {
    use super::{edit_cache_path, view_cache_path};
    use crate::config::doc::Value;
    use std::path::PathBuf;

    #[test]
    fn cache_path_replaces_unsafe_file_names() {
        let conn = Value::from_json(&serde_json::json!({"host": "h", "user": "u"}));
        let root = PathBuf::from("/tmp/tg-cache-root");
        for name in [&b"..\\..\\x.bat"[..], b"C:x", b"a:b", b"x\x01y", b"x."] {
            let p = view_cache_path(&conn, name, Some(&root));
            assert_eq!(
                p.file_name().and_then(|n| n.to_str()),
                Some("file"),
                "{name:?} -> {}",
                p.display()
            );
            assert!(
                p.starts_with(&root),
                "escaped the cache root: {}",
                p.display()
            );
        }
        let p = edit_cache_path(&conn, b"/srv/a.txt", Some(&root));
        assert_eq!(p.file_name().and_then(|n| n.to_str()), Some("a.txt"));
    }

    #[test]
    fn edit_cache_distinguishes_host_and_containers() {
        use crate::remote::containers::{Container, with_container};

        let host = Value::from_json(&serde_json::json!({"host": "h", "user": "u"}));
        let root = PathBuf::from("/tmp/tg-cache-root");
        let a = with_container(
            &host,
            &Container::from_parts("docker", "0123456789ab").unwrap(),
        );
        let b = with_container(
            &host,
            &Container::from_parts("docker", "0123456789ac").unwrap(),
        );
        let paths: std::collections::HashSet<_> = [&host, &a, &b]
            .into_iter()
            .map(|conn| edit_cache_path(conn, b"/etc/app.conf", Some(&root)))
            .collect();
        assert_eq!(paths.len(), 3);
    }

    #[test]
    fn cache_path_tells_machines_behind_jump_hosts_apart() {
        let conn = |jump: &str| {
            Value::from_json(&serde_json::json!({"host": "h", "user": "u", "proxy_jump": jump}))
        };
        let at = |jump| edit_cache_path(&conn(jump), b"/a", Some(&PathBuf::from("/r")));
        assert_ne!(at("bastion-a"), at("bastion-b"));
        assert_ne!(at(""), at("bastion-a"));
    }
}

#[cfg(test)]
mod backslash_path_tests {
    use super::RemoteOps;
    use crate::config::doc::Value;
    use crate::proto::ssh::Env;

    fn fake_env() -> Env {
        Env {
            which: Box::new(|n| Some(format!("/usr/bin/{n}"))),
            control_dir: None,
            home: None,
        }
    }

    #[test]
    fn backslash_paths_are_refused_for_login_shell_commands() {
        let conn = Value::from_json(&serde_json::json!({"host": "h", "user": "u"}));
        let launch = Value::Null;
        let env = fake_env();
        let ops = RemoteOps {
            conn: &conn,
            launch: &launch,
            env: &env,
        };
        let bad: &[u8] = b"A\\'X\";echo PWNED #";
        let msg = "Name contains a backslash — not supported on this host";
        assert_eq!(ops.dir_size_argv(bad).unwrap_err(), msg);
        assert_eq!(ops.free_space_argv(bad).unwrap_err(), msg);
        assert!(ops.copy_many_argv(&[bad], b"/dst").is_err());
        assert!(ops.move_many_argv(&[bad], b"/dst").is_err());
        assert!(ops.copy_as_argv(bad, b"/dst").is_err());
        assert!(ops.delete_many_argv(&[bad]).is_err());
        assert!(ops.copy_many_argv(&[b"/src"], bad).is_err());
        assert!(ops.move_many_argv(&[b"/src"], bad).is_err());
        assert!(ops.copy_as_argv(b"/src", bad).is_err());
        assert!(ops.delete_many_argv(&[b"/ok", bad]).is_err());
    }
}
