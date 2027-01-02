//! FreeRDP client selection and command line, password via stdin.
//!
//! Contract: `Ok(command)` or `Err(user-facing message)`, texts are stable. Client
//! resolution: `launch.rdp_client`, else the first of [`rdp_client_candidates`] (FreeRDP 3 before
//! 2, Wayland last; SDL first on macOS) that `env.which` finds, else `xfreerdp3`. All redirection flags are emitted
//! in the syntax both FreeRDP 2 and 3 parse. A stored password never reaches argv: the line is
//! `printf '%s\n' "$TERMIGATOR_RDP_PW" | client … /from-stdin`, the value travels in
//! [`rdp_password_env`] (which refuses sealed `enc:` tokens) and clipboard copies are masked
//! ([`clipboard_rdp_command`]). Guards (ARCHITECTURE.md §7, guard 5): first character of host,
//! user, domain and gateway values not `/`, `-` or `+`; sub-option values (gateway, shared
//! folders) without `,`; shared folders absolute; resolution `^\d{3,5}x\d{3,5}$`.
//!
//! Machine access goes through [`Env`] (`which`, `$HOME` for `~` in shared folders), shared with
//! `proto::ssh`, so tests are deterministic. Known limit: `~user` in a shared
//! folder is not expanded (only `~` and `~/...`).
//!
//! Golden: `compat/golden/rdp_*.json`, tests in `tests/proto_rdp.rs`.

use regex::Regex;

use crate::config::doc::Value;
use crate::config::model::{strip_space, truthy, value_str};
use crate::proto::ssh::{Env, quote_repr};
use crate::proto::vnc::{parse_port, text, text_stripped};
use crate::shell;
use crate::vault::{Secret, VaultError, is_sealed_text};

pub const RDP_DEFAULT_PORT: i64 = 3389;

/// FreeRDP binaries, in preference order (FreeRDP 3 first, SDL frontends included, 2.x next,
/// Wayland last). The first one is also the name used when none is found.
pub const RDP_CLIENT_CANDIDATES: [&str; 8] = [
    "xfreerdp3",
    "sdl-freerdp3",
    "sdl3-freerdp3",
    "xfreerdp",
    "sdl-freerdp",
    "sdl3-freerdp",
    "wlfreerdp3",
    "wlfreerdp",
];

/// macOS: the SDL client first (a native window; Homebrew's `freerdp` installs it), xfreerdp last
/// (it needs XQuartz running).
pub const MACOS_RDP_CLIENT_CANDIDATES: [&str; 6] = [
    "sdl-freerdp3",
    "sdl3-freerdp3",
    "sdl-freerdp",
    "sdl3-freerdp",
    "xfreerdp3",
    "xfreerdp",
];

/// The candidates of this platform.
pub fn rdp_client_candidates() -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        &MACOS_RDP_CLIENT_CANDIDATES
    } else {
        &RDP_CLIENT_CANDIDATES
    }
}

/// Keys fully owned by the RDP dialog; other keys on a connection are preserved on save.
pub const RDP_DIALOG_MANAGED_KEYS: &[&str] = &[
    "label",
    "protocol",
    "host",
    "user",
    "password",
    "domain",
    "port",
    "resolution",
    "fullscreen",
    "extra_rdp_args",
    "terminal",
    "group",
    "credential",
    "clipboard",
    "home_drive",
    "shared_folders",
    "sound",
    "microphone",
    "multimon",
    "dynamic_resolution",
    "rdp_in_tab",
    "gateway",
    "gateway_user",
    "gateway_domain",
    "ssh_gateway",
];

/// FreeRDP executable: `launch.rdp_client` if set, else the first of
/// [`rdp_client_candidates`] found, else `xfreerdp3` (`support::client_missing` stops a connection
/// before that is run).
pub fn resolve_rdp_client(launch: &Value, env: &Env) -> String {
    let over = text_stripped(launch.get("rdp_client"));
    if !over.is_empty() {
        return over;
    }
    rdp_client_candidates()
        .iter()
        .find(|n| (env.which)(n).is_some())
        .unwrap_or(&RDP_CLIENT_CANDIDATES[0])
        .to_string()
}

fn value_guard(s: &str) -> Option<&'static str> {
    let t = strip_space(s);
    let Some(first) = t.chars().next() else {
        return Some("empty value");
    };
    if "/-+".contains(first) {
        return Some("must not start with '/', '-' or '+' (pass options via Extra RDP arguments)");
    }
    None
}

/// A value inside a comma-separated FreeRDP sub-option list: a comma starts the next one.
fn sub_value(name: &str, value: &str) -> Option<String> {
    value
        .contains(',')
        .then(|| format!("{name} {}: must not contain ','", quote_repr(value)))
}

/// Splits on line boundaries (`\n`, `\r\n`, `\r`, …); a trailing break adds no empty line.
fn splitlines(t: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = t.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if matches!(
            c,
            '\n' | '\r'
                | '\x0b'
                | '\x0c'
                | '\x1c'
                | '\x1d'
                | '\x1e'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        ) {
            out.push(&t[start..i]);
            let mut end = i + c.len_utf8();
            if c == '\r' && chars.peek().is_some_and(|&(_, n)| n == '\n') {
                chars.next();
                end += 1;
            }
            start = end;
        }
    }
    if start < t.len() {
        out.push(&t[start..]);
    }
    out
}

fn shared_folders(raw: Option<&Value>) -> Vec<String> {
    match raw {
        Some(Value::Seq(items)) => items
            .iter()
            .map(|x| strip_space(&value_str(x)).to_owned())
            .filter(|s| !s.is_empty())
            .collect(),
        other => splitlines(&text(other))
            .into_iter()
            .map(|l| strip_space(l).to_owned())
            .filter(|s| !s.is_empty())
            .collect(),
    }
}

fn is_true(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Bool(true)))
}

/// `re.sub(r"[^A-Za-z0-9_-]+", "_", s)`.
fn non_word_runs(s: &str) -> String {
    let mut out = String::new();
    let mut in_run = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            out.push(c);
            in_run = false;
        } else if !in_run {
            out.push('_');
            in_run = true;
        }
    }
    out
}

/// Redirections, multimon, dynamic resolution, RD Gateway.
fn append_extras(conn: &Value, argv: &mut Vec<String>, home: Option<&str>) -> Result<(), String> {
    match conn.get("clipboard") {
        Some(Value::Bool(true)) => argv.push("+clipboard".to_owned()),
        Some(Value::Bool(false)) => argv.push("-clipboard".to_owned()),
        _ => {}
    }
    if is_true(conn.get("home_drive")) {
        argv.push("+home-drive".to_owned());
    }
    for path in shared_folders(conn.get("shared_folders")) {
        let path = super::ssh::expand_user(&path, home);
        if !path.starts_with('/') {
            return Err(format!(
                "shared folder {}: use an absolute path.",
                quote_repr(&path)
            ));
        }
        if let Some(e) = sub_value("shared folder", &path) {
            return Err(e);
        }
        let base = path.trim_end_matches('/').rsplit('/').next().unwrap_or("");
        let name = non_word_runs(base);
        let name = if name.is_empty() { "root" } else { &name };
        argv.push(format!("/drive:{name},{path}"));
    }
    for (key, flag) in [
        ("sound", "/sound"),
        ("microphone", "/microphone"),
        ("multimon", "/multimon"),
    ] {
        if is_true(conn.get(key)) {
            argv.push(flag.to_owned());
        }
    }
    if is_true(conn.get("dynamic_resolution")) && !is_true(conn.get("fullscreen")) {
        argv.push("+dynamic-resolution".to_owned());
    }
    let gw = text_stripped(conn.get("gateway"));
    if !gw.is_empty() {
        let mut parts = vec![format!("g:{gw}")];
        for (key, prefix) in [("gateway_user", "u"), ("gateway_domain", "d")] {
            let v = text_stripped(conn.get(key));
            if !v.is_empty() {
                parts.push(format!("{prefix}:{v}"));
            }
        }
        for key in ["gateway", "gateway_user", "gateway_domain"] {
            let v = text_stripped(conn.get(key));
            if !v.is_empty() {
                if let Some(e) = value_guard(&v) {
                    return Err(format!("{key} {}: {e}", quote_repr(&v)));
                }
                if let Some(e) = sub_value(key, &v) {
                    return Err(e);
                }
            }
        }
        argv.push(format!("/gateway:{}", parts.join(",")));
    }
    Ok(())
}

/// `launch.rdp_resolution` when unset: the size of the pane the tab opens in.
pub const RDP_RESOLUTION_DEFAULT: &str = "pane";

/// Whether `text` is a usable `launch.rdp_resolution` / host `resolution`: empty (the client's own
/// default), `pane`, `screen`, `fullscreen` or `WxH`.
pub fn resolution_setting_is_valid(text: &str) -> bool {
    matches!(text, "" | "pane" | "screen" | "fullscreen")
        || Regex::new(r"^\d{3,5}x\d{3,5}$").is_ok_and(|re| re.is_match(text))
}

/// `conn` with the program-wide start size applied (`launch.rdp_resolution`, default `pane`),
/// unless the host chose its own (`fullscreen` or a `resolution`). `pane` is the `WxH` of the pane
/// the tab opens in, `screen` that of the display the window is on; without the size nothing is
/// set and the client picks. Pure, so the FreeRDP line and the Windows `.rdp` file both see the
/// result.
pub fn with_default_geometry(
    conn: &Value,
    launch: &Value,
    screen: Option<&str>,
    pane: Option<&str>,
) -> Value {
    if is_true(conn.get("fullscreen")) || !text_stripped(conn.get("resolution")).is_empty() {
        return conn.clone();
    }
    let setting = match launch.get("rdp_resolution") {
        None | Some(Value::Null) => RDP_RESOLUTION_DEFAULT.to_owned(),
        Some(v) => value_str(v).trim().to_lowercase(),
    };
    let measured = |size: Option<&str>| {
        size.filter(|s| {
            !s.is_empty() && Regex::new(r"^\d{3,5}x\d{3,5}$").is_ok_and(|re| re.is_match(s))
        })
        .map(|s| ("resolution", Value::Str(s.to_owned())))
    };
    let picked = match setting.as_str() {
        "pane" => measured(pane),
        "screen" => measured(screen),
        "fullscreen" => Some(("fullscreen", Value::Bool(true))),
        size if resolution_setting_is_valid(size) && !size.is_empty() => {
            Some(("resolution", Value::Str(size.to_owned())))
        }
        _ => None,
    };
    let Some((key, value)) = picked else {
        return conn.clone();
    };
    let mut out = conn.clone();
    if let Value::Map(pairs) = &mut out {
        pairs.retain(|(k, _)| !matches!(k, Value::Str(s) if s == key));
        pairs.push((Value::Str(key.to_owned()), value));
    }
    out
}

/// The shell line launching FreeRDP for `conn`.
pub fn build_rdp_command(conn: &Value, launch: &Value, env: &Env) -> Result<String, String> {
    let host = text_stripped(conn.get("host"));
    if host.is_empty() {
        return Err("Host is missing.".to_owned());
    }
    if let Some(g) = value_guard(&host) {
        return Err(format!("host {}: {g}", quote_repr(&host)));
    }
    let mut argv = vec![resolve_rdp_client(launch, env)];
    let port = parse_port(conn, RDP_DEFAULT_PORT)?;
    if port != RDP_DEFAULT_PORT {
        argv.push(format!("/port:{port}"));
    }
    argv.push(format!("/v:{host}"));

    let user = text_stripped(conn.get("user"));
    if !user.is_empty() {
        if let Some(e) = value_guard(&user) {
            return Err(format!("user {}: {e}", quote_repr(&user)));
        }
        argv.push(format!("/u:{user}"));
    }
    let domain = text_stripped(conn.get("domain"));
    if !domain.is_empty() {
        if let Some(e) = value_guard(&domain) {
            return Err(format!("domain {}: {e}", quote_repr(&domain)));
        }
        argv.push(format!("/d:{domain}"));
    }

    if is_true(conn.get("fullscreen")) {
        argv.push("/f".to_owned());
    } else {
        let resolution = text_stripped(conn.get("resolution"));
        if !resolution.is_empty() {
            // Unicode-aware `\d`.
            let ok = Regex::new(r"^\d{3,5}x\d{3,5}$").is_ok_and(|re| re.is_match(&resolution));
            if !ok {
                return Err("resolution must look like 1920x1080.".to_owned());
            }
            argv.push(format!("/size:{resolution}"));
        }
    }

    append_extras(conn, &mut argv, env.home.as_deref())?;

    match conn.get("extra_rdp_args") {
        Some(Value::Seq(items)) => argv.extend(items.iter().map(value_str)),
        Some(x) if truthy(x) => argv.extend(
            shell::split(&value_str(x))
                .map_err(|_| "Could not read Extra arguments (check the quoting).".to_owned())?,
        ),
        _ => {}
    }

    if !text(conn.get("password")).is_empty() {
        if user.is_empty() {
            return Err(
                "Password is set but user is empty. FreeRDP would read the piped \
                        password as the username — set user as well."
                    .to_owned(),
            );
        }
        // FreeRDP asks for each missing credential in turn, the domain before the password: with
        // none it would read the piped password as the domain and then stop at the password
        // prompt (ERRCONNECT_CONNECT_CANCELLED). An empty /d: answers the domain up front.
        if !argv
            .iter()
            .any(|a| a.to_ascii_lowercase().starts_with("/d:"))
        {
            argv.push("/d:".to_owned());
        }
        // /from-stdin + a pipe from $TERMIGATOR_RDP_PW keeps the password out of `ps`.
        argv.push("/from-stdin".to_owned());
        return Ok(format!(
            "printf '%s\\n' \"$TERMIGATOR_RDP_PW\" | {}",
            shell::join(&argv)
        ));
    }
    Ok(shell::join(&argv))
}

/// The major version in `<client> /version` ("This is FreeRDP version 3.33.1 (…)").
pub fn freerdp_major_from(text: &str) -> Option<u32> {
    let rest = text.split("FreeRDP version ").nth(1)?;
    rest.split('.').next()?.trim().parse().ok()
}

/// The installed FreeRDP client's major version, asked once per program path and modification
/// time. Only programs named like FreeRDP are asked (another `rdp_client` might open a window
/// for `/version`); `None` when unknown.
pub fn freerdp_major(client: &str) -> Option<u32> {
    let path = if client.contains(['/', '\\']) {
        std::path::PathBuf::from(client)
    } else {
        crate::platform::find_in_path(client)?
    };
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    if !name.contains("freerdp") {
        return None;
    }
    freerdp_major_from(&crate::proto::vnc_viewer::probe_version(&path, "/version")?)
}

/// A piped password takes FreeRDP's standard input, so it cannot ask whether to trust a
/// certificate it has not seen (most Windows hosts have a self-signed one) and gives up. Such a
/// command gets trust on first use — the first certificate is remembered, a changed one refused —
/// in the client's syntax (FreeRDP 2: `/cert-tofu`, else `/cert:tofu`), unless it already names a
/// certificate option of its own (`extra_rdp_args`).
pub fn with_cert_tofu(cmd: &str, freerdp_major: Option<u32>) -> String {
    // The last one: an SSH gateway wraps the client's line in its own (`proto::gateway`).
    let Some(at) = cmd.rfind(" /from-stdin") else {
        return cmd.to_owned();
    };
    if cmd.to_ascii_lowercase().contains("/cert") {
        return cmd.to_owned();
    }
    let flag = if freerdp_major == Some(2) {
        "/cert-tofu"
    } else {
        "/cert:tofu"
    };
    format!("{} {flag}{}", &cmd[..at], &cmd[at..])
}

/// The `default_realm` of a `krb5.conf` text.
fn default_realm(krb5_conf: &str) -> Option<&str> {
    krb5_conf.lines().find_map(|l| {
        let (key, value) = l.split_once('=')?;
        (key.trim() == "default_realm").then(|| value.trim())
    })
}

/// The `default_realm` libkrb5 uses here: `$KRB5_CONFIG` (a list of files), else `/etc/krb5.conf`.
pub fn system_default_realm() -> Option<String> {
    crate::platform::env_var("KRB5_CONFIG")
        .unwrap_or_else(|| "/etc/krb5.conf".to_owned())
        .split(':')
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .find_map(|conf| default_realm(&conf).map(str::to_owned))
}

/// MIT's sample `krb5.conf`, which Arch installs as it is, has MIT's own realm as the default:
/// FreeRDP 3 would then ask the servers of MIT about the user of every login without a domain. Such
/// a login gets no Kerberos configuration and goes on with NTLM. One that names a domain or a realm,
/// and a machine with a realm of its own, stay as they are.
pub fn without_sample_realm(cmd: &str, realm: Option<&str>) -> String {
    let names_a_realm = |arg: &String| {
        let arg = arg.to_ascii_lowercase();
        (arg.starts_with("/d:") && arg.len() > 3)
            || (arg.starts_with("/u:") && arg.contains(['@', '\\']))
            || (arg.starts_with("/gateway:") && arg.contains(",d:"))
            || arg.starts_with("/kerberos")
    };
    if realm != Some("ATHENA.MIT.EDU")
        || !shell::split(cmd).is_ok_and(|argv| !argv.iter().any(names_a_realm))
    {
        return cmd.to_owned();
    }
    // The client comes after the pipe of a saved password.
    let at = if cmd.starts_with("printf ") {
        cmd.find(" | ").map_or(0, |i| i + 3)
    } else {
        0
    };
    format!("{}KRB5_CONFIG=/dev/null {}", &cmd[..at], &cmd[at..])
}

/// What the `.rdp` file and the embedded control (Windows) both need, checked the same way:
/// one-line values, a valid port, nothing only FreeRDP can do.
struct MstscTarget {
    host: String,
    port: i64,
    user: String,
    domain: String,
    gateway: String,
}

/// One value per line: in a `.rdp` file a line break would start another setting.
fn one_line(name: &str, v: &str) -> Result<(), String> {
    if v.contains(['\r', '\n']) {
        return Err(format!("{name} {}: must be one line", quote_repr(v)));
    }
    Ok(())
}

fn mstsc_target(conn: &Value) -> Result<MstscTarget, String> {
    let host = text_stripped(conn.get("host"));
    if host.is_empty() {
        return Err("Host is missing.".to_owned());
    }
    one_line("host", &host)?;
    if conn
        .get("ssh_gateway")
        .is_some_and(|g| truthy(g) && !strip_space(&value_str(g)).is_empty())
    {
        return Err("An SSH gateway for RDP is not supported on Windows yet.".to_owned());
    }
    if conn.get("extra_rdp_args").is_some_and(truthy) {
        return Err(
            "Extra RDP arguments are FreeRDP options; Windows uses mstsc. Clear them in the entry."
                .to_owned(),
        );
    }
    let port = parse_port(conn, RDP_DEFAULT_PORT)?;
    let user = text_stripped(conn.get("user"));
    let domain = text_stripped(conn.get("domain"));
    let gateway = text_stripped(conn.get("gateway"));
    one_line("user", &user)?;
    one_line("domain", &domain)?;
    one_line("gateway", &gateway)?;
    Ok(MstscTarget {
        host,
        port,
        user,
        domain,
        gateway,
    })
}

/// A host `resolution` as `(width, height)`; `Ok(None)` when unset.
fn fixed_resolution(conn: &Value) -> Result<Option<(u32, u32)>, String> {
    let resolution = text_stripped(conn.get("resolution"));
    if resolution.is_empty() {
        return Ok(None);
    }
    resolution
        .split_once('x')
        .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
        .filter(|(w, h)| (100..=99_999).contains(w) && (100..=99_999).contains(h))
        .map(Some)
        .ok_or_else(|| "resolution must look like 1920x1080.".to_owned())
}

/// Windows: the `.rdp` file `mstsc.exe` opens for `conn` (there is no FreeRDP). `password_blob`
/// is the password encrypted for this user with DPAPI, hex (`password 51:b:`), or `None`: mstsc
/// then asks for it itself. `home_drive` is the drive letter (`C:`) of the user's profile, for
/// `home_drive`. Shared folders map to their drives (mstsc redirects drives, not folders).
/// FreeRDP's own extra arguments and the SSH gateway have no `.rdp` form: refused, not ignored.
pub fn rdp_file(
    conn: &Value,
    password_blob: Option<&str>,
    home_drive: Option<&str>,
) -> Result<String, String> {
    let MstscTarget {
        host,
        port,
        user,
        domain,
        gateway: gw,
    } = mstsc_target(conn)?;
    let mut lines = vec![if port == RDP_DEFAULT_PORT {
        format!("full address:s:{host}")
    } else {
        format!("full address:s:{host}:{port}")
    }];
    if !user.is_empty() {
        lines.push(if domain.is_empty() {
            format!("username:s:{user}")
        } else {
            format!("username:s:{domain}\\{user}")
        });
    }
    if let Some(blob) = password_blob {
        if user.is_empty() {
            return Err("Password is set but user is empty — set user as well.".to_owned());
        }
        lines.push(format!("password 51:b:{blob}"));
        lines.push("prompt for credentials:i:0".to_owned());
    }
    if is_true(conn.get("fullscreen")) {
        lines.push("screen mode id:i:2".to_owned());
    } else {
        lines.push("screen mode id:i:1".to_owned());
        if let Some((w, h)) = fixed_resolution(conn)? {
            lines.push(format!("desktopwidth:i:{w}"));
            lines.push(format!("desktopheight:i:{h}"));
        }
        if is_true(conn.get("dynamic_resolution")) {
            lines.push("dynamic resolution:i:1".to_owned());
            // A host that cannot change its resolution (xrdp, older Windows) is scaled to the
            // window instead of leaving it with scroll bars.
            lines.push("smart sizing:i:1".to_owned());
        }
    }
    if let Some(Value::Bool(b)) = conn.get("clipboard") {
        lines.push(format!("redirectclipboard:i:{}", i32::from(*b)));
    }
    let mut drives: Vec<String> = Vec::new();
    if is_true(conn.get("home_drive"))
        && let Some(d) = home_drive
    {
        drives.push(format!("{}\\", d.trim_end_matches('\\')));
    }
    for path in shared_folders(conn.get("shared_folders")) {
        let b = path.as_bytes();
        if b.len() < 2 || !b[0].is_ascii_alphabetic() || b[1] != b':' {
            return Err(format!(
                "shared folder {}: on Windows give a folder on a drive (mstsc shares whole drives).",
                quote_repr(&path)
            ));
        }
        let drive = format!("{}:\\", path[..1].to_ascii_uppercase());
        if !drives.contains(&drive) {
            drives.push(drive);
        }
    }
    if !drives.is_empty() {
        lines.push(format!("drivestoredirect:s:{};", drives.join(";")));
    }
    lines.push(format!(
        "audiomode:i:{}",
        if is_true(conn.get("sound")) { 0 } else { 2 }
    ));
    if is_true(conn.get("microphone")) {
        lines.push("audiocapturemode:i:1".to_owned());
    }
    if is_true(conn.get("multimon")) {
        lines.push("use multimon:i:1".to_owned());
    }
    if !gw.is_empty() {
        lines.push(format!("gatewayhostname:s:{gw}"));
        lines.push("gatewayusagemethod:i:1".to_owned());
        lines.push("gatewayprofileusagemethod:i:1".to_owned());
    }
    let mut out = lines.join("\r\n");
    out.push_str("\r\n");
    Ok(out)
}

/// Windows: an RDP session inside a tab, through the Remote Desktop ActiveX control (mstscax.dll,
/// the engine of mstsc). The settings the control gets; the password travels separately.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedRdp {
    pub server: String,
    pub port: i64,
    pub user: String,
    pub domain: String,
    /// A desktop size the host chose (`resolution`): kept and scaled into the tab. `None`: the
    /// desktop follows the tab's size.
    pub fixed_size: Option<(u32, u32)>,
    /// `None`: the control's default (on).
    pub clipboard: Option<bool>,
    pub sound: bool,
    pub microphone: bool,
    pub gateway: String,
    pub gateway_user: String,
    pub gateway_domain: String,
}

/// Why `conn` opens in mstsc's own window instead of a tab, or `None`. Full screen and several
/// monitors are mstsc's window by nature; shared drives need the control's non-scriptable drive
/// list, which the tab does not drive yet (`RedirectDrives` alone would share every drive).
pub fn embed_blocker(conn: &Value) -> Option<&'static str> {
    // The entry's own choice (RDP editor → "Open in a tab"): only a stored `false` counts.
    if conn.get("rdp_in_tab") == Some(&Value::Bool(false)) {
        Some("its own window")
    } else if is_true(conn.get("fullscreen")) {
        Some("full screen")
    } else if is_true(conn.get("multimon")) {
        Some("all monitors")
    } else if is_true(conn.get("home_drive"))
        || !shared_folders(conn.get("shared_folders")).is_empty()
    {
        Some("shared drives")
    } else {
        None
    }
}

/// The settings of an embedded session (see [`EmbeddedRdp`]); the same checks as [`rdp_file`].
/// `has_password`: a password goes with them (it then needs a user, as in the file).
pub fn embedded_rdp(conn: &Value, has_password: bool) -> Result<EmbeddedRdp, String> {
    let t = mstsc_target(conn)?;
    if has_password && t.user.is_empty() {
        return Err("Password is set but user is empty — set user as well.".to_owned());
    }
    let gateway_user = text_stripped(conn.get("gateway_user"));
    let gateway_domain = text_stripped(conn.get("gateway_domain"));
    one_line("gateway_user", &gateway_user)?;
    one_line("gateway_domain", &gateway_domain)?;
    Ok(EmbeddedRdp {
        server: t.host,
        port: t.port,
        user: t.user,
        domain: t.domain,
        fixed_size: fixed_resolution(conn)?,
        clipboard: match conn.get("clipboard") {
            Some(Value::Bool(b)) => Some(*b),
            _ => None,
        },
        sound: is_true(conn.get("sound")),
        microphone: is_true(conn.get("microphone")),
        gateway: t.gateway,
        gateway_user,
        gateway_domain,
    })
}

/// The remote desktop's size for a tab area, in the units the RDP display update takes
/// (MS-RDPEDISP monitor layout, `IMsRdpClient9::UpdateSessionDisplaySettings`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionGeometry {
    /// Desktop size in pixels: 200..=8192 each, the width even.
    pub width: u32,
    pub height: u32,
    /// The area's physical size in millimetres (at 96 dpi per scale step).
    pub physical_width: u32,
    pub physical_height: u32,
    /// Percent: the desktop scale (100..=500) and the device scale (100, 140 or 180).
    pub desktop_scale: u32,
    pub device_scale: u32,
}

/// Smallest and largest desktop side the protocol accepts.
pub const RDP_DESKTOP_MIN: u32 = 200;
pub const RDP_DESKTOP_MAX: u32 = 8192;

/// The [`SessionGeometry`] of an area `width` x `height` device pixels at device pixel ratio
/// `ratio` (1.0 = 96 dpi). `None` for an area that is not there to show (zero or negative, as a
/// hidden or minimised tab reports) or a ratio that is not a number.
pub fn session_geometry(width: f64, height: f64, ratio: f64) -> Option<SessionGeometry> {
    if !(width >= 1.0 && height >= 1.0 && ratio.is_finite() && ratio > 0.0) {
        return None;
    }
    let side = |v: f64| {
        // Clamped first, so the cast cannot overflow.
        v.round()
            .clamp(f64::from(RDP_DESKTOP_MIN), f64::from(RDP_DESKTOP_MAX)) as u32
    };
    let w = side(width) & !1; // the monitor layout refuses an odd width
    let h = side(height);
    let desktop_scale = (ratio * 100.0).round().clamp(100.0, 500.0) as u32;
    let device_scale = match desktop_scale {
        0..125 => 100,
        125..175 => 140,
        _ => 180,
    };
    let mm = |px: u32| (f64::from(px) * 25.4 / (96.0 * ratio)).round() as u32;
    Some(SessionGeometry {
        width: w,
        height: h,
        physical_width: mm(w),
        physical_height: mm(h),
        desktop_scale,
        device_scale,
    })
}

/// Extra environment for spawning a command from [`build_rdp_command`]: the pipeline reads the
/// password from `$TERMIGATOR_RDP_PW`. A sealed token is refused (reveal the connection first).
pub fn rdp_password_env(conn: &Value) -> Result<Vec<(String, Secret)>, VaultError> {
    let password = text(conn.get("password"));
    if is_sealed_text(&password) {
        return Err(VaultError::Vault(
            "Password is still encrypted — unlock the vault first.".to_owned(),
        ));
    }
    // FreeRDP reads one line from its standard input: the rest would be cut off without a word.
    if password.contains(['\r', '\n']) {
        return Err(VaultError::Vault(
            "The saved password has a line break, which FreeRDP cannot take: edit the entry and type it again."
                .to_owned(),
        ));
    }
    Ok(if password.is_empty() {
        Vec::new()
    } else {
        vec![(
            "TERMIGATOR_RDP_PW".to_owned(),
            Secret::new(password.into_bytes()),
        )]
    })
}

/// Clipboard variant of an RDP command line: a masked `TERMIGATOR_RDP_PW=` prefix.
pub fn clipboard_rdp_command(cmd: &str, conn: &Value) -> String {
    if text(conn.get("password")).is_empty() {
        cmd.to_owned()
    } else {
        format!("TERMIGATOR_RDP_PW='****' {cmd}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn(yaml: &str) -> Value {
        crate::config::doc::load(yaml).expect("yaml")
    }

    #[test]
    fn rdp_file_for_mstsc() {
        let c = conn(
            "host: win.lan\nport: 3390\nuser: ann\ndomain: CORP\nresolution: 1600x900\nclipboard: true\n\
             home_drive: true\nshared_folders: ['D:\\\\data', 'd:\\\\more']\nsound: true\nmultimon: true\n\
             gateway: gw.corp\n",
        );
        let f = rdp_file(&c, Some("01ABCD"), Some("C:")).expect("file");
        for line in [
            "full address:s:win.lan:3390",
            "username:s:CORP\\ann",
            "password 51:b:01ABCD",
            "prompt for credentials:i:0",
            "screen mode id:i:1",
            "desktopwidth:i:1600",
            "desktopheight:i:900",
            "redirectclipboard:i:1",
            "drivestoredirect:s:C:\\;D:\\;",
            "audiomode:i:0",
            "use multimon:i:1",
            "gatewayhostname:s:gw.corp",
        ] {
            assert!(f.contains(&format!("{line}\r\n")), "{line} missing in\n{f}");
        }
    }

    #[test]
    fn rdp_file_without_password_lets_mstsc_ask() {
        let f = rdp_file(&conn("host: h\nfullscreen: true\n"), None, None).expect("file");
        assert!(f.starts_with("full address:s:h\r\n"));
        assert!(!f.contains("password") && !f.contains("prompt for credentials"));
        assert!(f.contains("screen mode id:i:2") && f.contains("audiomode:i:2"));
    }

    #[test]
    fn rdp_file_refuses_what_mstsc_cannot_do() {
        let e = |y: &str| rdp_file(&conn(y), None, None).expect_err(y);
        assert!(e("host: h\nssh_gateway: jump\n").contains("SSH gateway"));
        assert!(e("host: h\nextra_rdp_args: /cert:ignore\n").contains("FreeRDP"));
        assert!(e("host: h\nshared_folders: [/home/x]\n").contains("drive"));
        assert!(e("host: h\nresolution: big\n").contains("1920x1080"));
        assert!(rdp_file(&conn("host: h\n"), Some("AA"), None).is_err()); // a password needs a user
        assert!(e("host: ''\n").contains("Host"));
    }

    #[test]
    fn splitlines_like_golden() {
        assert_eq!(splitlines("a\r\nb\n\nc"), ["a", "b", "", "c"]);
        assert_eq!(splitlines("a\u{2028}b\n"), ["a", "b"]);
    }

    #[test]
    fn drive_name_sanitised() {
        assert_eq!(non_word_runs("my dir!!x"), "my_dir_x");
    }
}
