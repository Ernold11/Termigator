//! Which VNC viewer runs an entry and how its display options reach that viewer's command line.
//!
//! Each viewer kind takes the options its man page confirms (TigerVNC, TightVNC); an option the kind
//! does not take is left out, not an error. A viewer whose flags are not confirmed (RealVNC, TightVNC
//! for Windows, gvncviewer) is `Other`: only Extra arguments. UltraVNC is not offered: 1.8.3 ignores
//! the address on its command line (`host::port`, `-connect`, checked on Windows 11). Spec: `docs/superpowers/specs/2026-12-03-vnc-external-clients-design.md`.

use crate::config::doc::Value;
use crate::config::model::{strip_space, truthy, value_int, value_str};

/// A VNC viewer program and its kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VncViewer {
    /// What argv[0] is: a bare name found in PATH, a full path, or `open` (Screen Sharing).
    pub program: String,
    pub kind: VncKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VncKind {
    TigerVnc,
    TightVnc,
    /// macOS Screen Sharing, through `open -W vnc://…`.
    ScreenSharing,
    /// KDE's KRDC, which takes a `vnc://` URL.
    Krdc,
    Other,
}

/// A display option of a VNC entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VncOption {
    Quality,
    Compression,
    Colors,
    Fullscreen,
    ViewOnly,
    /// The server keeps its desktop size (TigerVNC resizes it to the window by default).
    KeepRemoteSize,
}

impl VncOption {
    pub const ALL: [VncOption; 6] = [
        VncOption::Quality,
        VncOption::Compression,
        VncOption::Colors,
        VncOption::Fullscreen,
        VncOption::ViewOnly,
        VncOption::KeepRemoteSize,
    ];

    /// The entry key that holds it.
    pub fn key(self) -> &'static str {
        match self {
            VncOption::Quality => "vnc_quality",
            VncOption::Compression => "vnc_compression",
            VncOption::Colors => "vnc_colors",
            VncOption::Fullscreen => "vnc_fullscreen",
            VncOption::ViewOnly => "vnc_view_only",
            VncOption::KeepRemoteSize => "vnc_keep_remote_size",
        }
    }
}

impl VncKind {
    pub fn label(self) -> &'static str {
        match self {
            VncKind::TigerVnc => "TigerVNC",
            VncKind::TightVnc => "TightVNC",
            VncKind::ScreenSharing => "Screen Sharing",
            VncKind::Krdc => "KRDC",
            VncKind::Other => "Other viewer",
        }
    }

    /// Whether this viewer takes `opt` on its command line.
    pub fn supports(self, opt: VncOption) -> bool {
        use VncOption::*;
        match self {
            VncKind::TigerVnc => true,
            VncKind::TightVnc => opt != KeepRemoteSize,
            VncKind::ScreenSharing | VncKind::Krdc | VncKind::Other => false,
        }
    }

    /// The `vnc_colors` values it takes.
    pub fn colors(self) -> &'static [&'static str] {
        match self {
            VncKind::TigerVnc => &["full", "256", "64", "8"],
            VncKind::TightVnc => &["full", "256"],
            _ => &[],
        }
    }
}

/// The text of `key`, stripped; empty when absent, null, false or blank.
fn setting(conn: &Value, key: &str) -> String {
    match conn.get(key) {
        Some(v) if truthy(v) || *v == Value::Int(0) => strip_space(&value_str(v)).to_owned(),
        _ => String::new(),
    }
}

/// A 0–9 level, `None` when not set.
fn level(conn: &Value, key: &str, err: &str) -> Result<Option<i64>, String> {
    if setting(conn, key).is_empty() {
        return Ok(None);
    }
    match conn.get(key).and_then(value_int) {
        Some(n) if (0..=9).contains(&n) => Ok(Some(n)),
        _ => Err(err.to_owned()),
    }
}

fn flag(conn: &Value, key: &str) -> bool {
    conn.get(key).is_some_and(truthy)
}

/// The flags of the entry's display options for a viewer of `kind`, in the table's order.
pub fn option_flags(kind: VncKind, conn: &Value) -> Result<Vec<String>, String> {
    let quality = level(conn, "vnc_quality", "Image quality must be 0–9.")?;
    let compression = level(conn, "vnc_compression", "Compression level must be 0–9.")?;
    let colors = setting(conn, "vnc_colors");
    if !colors.is_empty() && !["full", "256", "64", "8"].contains(&colors.as_str()) {
        return Err("Colour depth must be full, 256, 64 or 8.".to_owned());
    }
    let colors = Some(colors).filter(|c| kind.colors().contains(&c.as_str()));
    let (fullscreen, view_only) = (flag(conn, "vnc_fullscreen"), flag(conn, "vnc_view_only"));
    let mut out: Vec<String> = Vec::new();
    let mut push = |items: &[&str]| out.extend(items.iter().map(|s| (*s).to_owned()));
    match kind {
        VncKind::TigerVnc => {
            // Without it the viewer changes quality and colours on its own.
            if quality.is_some() || colors.is_some() {
                push(&["-AutoSelect=0"]);
            }
            if let Some(q) = quality {
                push(&[&format!("-QualityLevel={q}")]);
            }
            if let Some(c) = compression {
                push(&[&format!("-CompressLevel={c}"), "-CustomCompressLevel"]);
            }
            match colors.as_deref() {
                Some("full") => push(&["-FullColor"]),
                // LowColorLevel only counts with FullColor off (FullColor is on by default).
                Some("256") => push(&["-FullColor=0", "-LowColorLevel=2"]),
                Some("64") => push(&["-FullColor=0", "-LowColorLevel=1"]),
                Some("8") => push(&["-FullColor=0", "-LowColorLevel=0"]),
                _ => {}
            }
            if fullscreen {
                push(&["-FullScreen"]);
            }
            if view_only {
                push(&["-ViewOnly"]);
            }
            if flag(conn, "vnc_keep_remote_size") {
                push(&["-RemoteResize=0"]);
            }
        }
        VncKind::TightVnc => {
            if let Some(q) = quality {
                push(&["-quality", &q.to_string()]);
            }
            if let Some(c) = compression {
                push(&["-compresslevel", &c.to_string()]);
            }
            if colors.as_deref() == Some("256") {
                push(&["-bgr233"]);
            }
            if fullscreen {
                push(&["-fullscreen"]);
            }
            if view_only {
                push(&["-viewonly"]);
            }
        }
        VncKind::ScreenSharing | VncKind::Krdc | VncKind::Other => {}
    }
    Ok(out)
}

/// The server as the viewer of `kind` takes it.
pub fn target_argv(kind: VncKind, host: &str, port: i64) -> Vec<String> {
    match kind {
        VncKind::ScreenSharing | VncKind::Krdc => {
            let host = if host.contains(':') {
                format!("[{host}]")
            } else {
                host.to_owned()
            };
            vec![format!("vnc://{host}:{port}")]
        }
        // host::port is the TigerVNC syntax for a raw TCP port (single colon = display number).
        _ => vec![format!("{host}::{port}")],
    }
}

// ---- Detection ------------------------------------------------------------------------------

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Linux,
    MacOs,
    Windows,
}

impl Os {
    pub fn current() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::MacOs
        } else {
            Os::Linux
        }
    }
}

/// What detection asks of the machine; [`DetectEnv::system`] in the app, stubs in tests.
pub struct DetectEnv<'a> {
    pub os: Os,
    /// Where PATH finds a bare program name.
    pub which: &'a dyn Fn(&str) -> Option<PathBuf>,
    pub exists: &'a dyn Fn(&Path) -> bool,
    /// The TigerVNC viewers inside `/Applications/TigerVNC Viewer*.app` (macOS).
    pub mac_apps: &'a dyn Fn() -> Vec<PathBuf>,
    /// `%ProgramFiles%`, `%ProgramFiles(x86)%` (Windows).
    pub program_files: Vec<PathBuf>,
    /// The path with links resolved.
    pub canonical: &'a dyn Fn(&Path) -> Option<PathBuf>,
    /// What the program prints for `--version` (Linux, macOS only).
    pub probe: &'a dyn Fn(&Path) -> Option<String>,
    /// `/etc/os-release` (Linux), for the install command.
    pub os_release: Option<String>,
}

/// Bare names looked up in PATH, in preference order.
fn path_names(os: Os) -> &'static [&'static str] {
    match os {
        Os::Windows => &["vncviewer", "tvnviewer"],
        _ => &[
            "vncviewer",
            "xtigervncviewer",
            "xtightvncviewer",
            "gvncviewer",
            "krdc",
        ],
    }
}

/// Install folders under Program Files, in preference order (Windows).
const WINDOWS_FOLDERS: [&str; 3] = [
    "TigerVNC/vncviewer.exe",
    "TightVNC/tvnviewer.exe",
    "RealVNC/VNC Viewer/vncviewer.exe",
];

impl DetectEnv<'static> {
    pub fn system() -> DetectEnv<'static> {
        let program_files = if cfg!(windows) {
            ["ProgramFiles", "ProgramFiles(x86)"]
                .iter()
                .filter_map(|k| crate::platform::env_var_os(k))
                .map(PathBuf::from)
                .collect()
        } else {
            Vec::new()
        };
        DetectEnv {
            os: Os::current(),
            which: &crate::platform::find_in_path,
            exists: &|p: &Path| p.is_file(),
            mac_apps: &system_mac_apps,
            program_files,
            canonical: &|p: &Path| std::fs::canonicalize(p).ok(),
            probe: &probe_banner,
            os_release: std::fs::read_to_string("/etc/os-release").ok(),
        }
    }
}

fn system_mac_apps() -> Vec<PathBuf> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    let Ok(dir) = std::fs::read_dir("/Applications") else {
        return Vec::new();
    };
    let mut apps: Vec<PathBuf> = dir
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with("TigerVNC Viewer") && n.ends_with(".app")
        })
        .map(|e| e.path().join("Contents/MacOS/TigerVNC Viewer"))
        .filter(|p| p.is_file())
        .collect();
    apps.sort();
    apps.reverse(); // the newest version first
    apps
}

/// The kind a program's own name says, if it says one.
fn kind_from_name(path: &Path) -> Option<VncKind> {
    let stem = path.file_stem()?.to_string_lossy().to_lowercase();
    match stem.as_str() {
        "xtigervncviewer" | "tigervnc viewer" => Some(VncKind::TigerVnc),
        "xtightvncviewer" => Some(VncKind::TightVnc),
        "krdc" => Some(VncKind::Krdc),
        "open" => None,
        "vncviewer" => None,
        _ => Some(VncKind::Other),
    }
}

/// The kind its install folder says (Windows).
fn kind_from_folder(path: &Path) -> VncKind {
    let folders: Vec<String> = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect();
    if folders.iter().any(|f| f == "tigervnc") {
        VncKind::TigerVnc
    } else {
        VncKind::Other
    }
}

/// The kind of `program` (a bare name, a path, or `open` for Screen Sharing). Windows never runs
/// the program; elsewhere an ambiguous `vncviewer` is asked once for `--version`.
pub fn kind_of(program: &Path, env: &DetectEnv) -> VncKind {
    if env.os == Os::MacOs && program == Path::new("open") {
        return VncKind::ScreenSharing;
    }
    if let Some(kind) = kind_from_name(program) {
        return kind;
    }
    let bare = program.components().count() == 1;
    let path = if bare {
        (env.which)(&program.to_string_lossy())
    } else {
        Some(program.to_path_buf())
    };
    let Some(path) = path else {
        return VncKind::Other;
    };
    if env.os == Os::Windows {
        return kind_from_folder(&path);
    }
    if let Some(kind) = (env.canonical)(&path)
        .as_deref()
        .and_then(kind_from_name)
        .filter(|k| *k != VncKind::Other)
    {
        return kind;
    }
    match (env.probe)(&path) {
        Some(b) if b.contains("TigerVNC") => VncKind::TigerVnc,
        Some(b) if b.contains("TightVNC") => VncKind::TightVnc,
        _ => VncKind::Other,
    }
}

/// The viewers installed here, the preferred first; one program found twice (a link and its
/// target) is listed once. macOS always ends with Screen Sharing.
pub fn detect_vnc_viewers(env: &DetectEnv) -> Vec<VncViewer> {
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    for name in path_names(env.os) {
        if let Some(p) = (env.which)(name) {
            found.push(((*name).to_owned(), p));
        }
    }
    match env.os {
        Os::MacOs => found.extend((env.mac_apps)().into_iter().map(|p| (path_text(&p), p))),
        Os::Windows => {
            for base in &env.program_files {
                for rel in WINDOWS_FOLDERS {
                    let p = rel.split('/').fold(base.clone(), |p, part| p.join(part));
                    if (env.exists)(&p) {
                        found.push((path_text(&p), p));
                    }
                }
            }
        }
        Os::Linux => {}
    }
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut out: Vec<VncViewer> = Vec::new();
    for (program, path) in found {
        let real = (env.canonical)(&path).unwrap_or_else(|| path.clone());
        if seen.contains(&real) {
            continue;
        }
        seen.push(real);
        let kind = kind_of(&path, env);
        out.push(VncViewer { program, kind });
    }
    if env.os == Os::MacOs {
        out.push(VncViewer {
            program: "open".to_owned(),
            kind: VncKind::ScreenSharing,
        });
    }
    out
}

fn path_text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// What `program --version` prints (stdout and stderr together), asked once per program path and
/// modification time; `None` when it fails or takes over 2 seconds (it is then killed).
pub fn probe_banner(program: &Path) -> Option<String> {
    probe_version(program, "--version")
}

/// [`probe_banner`] with the program's own version argument.
pub(crate) fn probe_version(program: &Path, arg: &'static str) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::{Mutex, PoisonError};
    type Program = (PathBuf, Option<std::time::SystemTime>, &'static str);
    static SEEN: Mutex<Option<HashMap<Program, Option<String>>>> = Mutex::new(None);
    let modified = std::fs::metadata(program).and_then(|m| m.modified()).ok();
    let key = (program.to_path_buf(), modified, arg);
    if let Some(v) = SEEN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .get(&key)
    {
        return v.clone();
    }
    let banner = run_probe(program, arg);
    SEEN.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(key, banner.clone());
    banner
}

fn run_probe(program: &Path, arg: &str) -> Option<String> {
    use std::io::Read;
    let (reader, writer) = std::io::pipe().ok()?;
    let mut cmd = std::process::Command::new(program);
    cmd.arg(arg)
        .stdin(std::process::Stdio::null())
        .stdout(writer.try_clone().ok()?)
        .stderr(writer);
    crate::platform::background_process(&mut cmd);
    let mut child = cmd.spawn().ok()?;
    drop(cmd); // closes our copies of the write end, so the reader sees the end
    let (tx, rx) = std::sync::mpsc::channel();
    // A grandchild may keep the pipe open after a kill; the reader thread then ends with it.
    if let Err(e) = std::thread::Builder::new()
        .name("termigator-probe".to_owned())
        .spawn(move || {
            let mut out = Vec::new();
            let _ = reader.take(64 * 1024).read_to_end(&mut out);
            let _ = tx.send(out);
        })
    {
        // The probe is over without its reader: the child must not leak (P4-5).
        let _ = child.kill();
        let _ = child.wait();
        eprintln!("termigator: cannot start the version probe reader thread: {e}");
        return None;
    }
    match rx.recv_timeout(std::time::Duration::from_secs(2)) {
        Ok(out) => {
            let _ = child.kill();
            let _ = child.wait();
            Some(String::from_utf8_lossy(&out).into_owned())
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            None
        }
    }
}

// ---- The entry's viewer ---------------------------------------------------------------------

/// Whether a configured program is there: a bare name in PATH, a path on disk, `open` on macOS.
fn present(program: &str, env: &DetectEnv) -> bool {
    let p = Path::new(program);
    if env.os == Os::MacOs && program == "open" {
        return true;
    }
    if p.components().count() == 1 {
        (env.which)(program).is_some()
    } else {
        (env.exists)(p)
    }
}

/// The viewer for `conn`: its own `vnc_client`, else `launch.vnc_client`, else the first one found.
/// `Err` is the message to show instead of running a program that is not there.
pub fn resolve_vnc_viewer(
    conn: &Value,
    launch: &Value,
    env: &DetectEnv,
) -> Result<VncViewer, String> {
    use crate::proto::vnc::{quote_repr, text_stripped};
    for (set, whose, clear) in [
        (
            text_stripped(conn.get("vnc_client")),
            "set in this entry (".to_owned(),
            "the one from Settings",
        ),
        (
            text_stripped(launch.get("vnc_client")),
            "set in Settings → Connections (".to_owned(),
            "the first one installed",
        ),
    ] {
        if set.is_empty() {
            continue;
        }
        if !present(&set, env) {
            return Err(format!(
                "The VNC viewer {whose}{}) was not found: install it, correct the path, or clear \
                 the field to use {clear}.",
                quote_repr(&set)
            ));
        }
        let kind = kind_of(Path::new(&set), env);
        return Ok(VncViewer { program: set, kind });
    }
    detect_vnc_viewers(env)
        .into_iter()
        .next()
        .ok_or_else(|| no_vnc_viewer_message(env.os, env.os_release.as_deref()))
}

/// The download page named in the missing-viewer message.
pub const TIGERVNC_URL: &str = "https://tigervnc.org/";

const LINUX_INSTALL: [(&str, &str); 4] = [
    ("debian", "sudo apt install tigervnc-viewer"),
    ("fedora", "sudo dnf install tigervnc"),
    ("arch", "sudo pacman -S tigervnc"),
    ("suse", "sudo zypper install tigervnc"),
];

/// The Linux family named by `ID` / `ID_LIKE` in os-release (`ubuntu` → debian, …).
fn linux_family(os_release: &str) -> Option<&'static str> {
    let ids: Vec<String> = os_release
        .lines()
        .filter_map(|l| l.strip_prefix("ID=").or_else(|| l.strip_prefix("ID_LIKE=")))
        .flat_map(|v| {
            v.trim_matches('"')
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect();
    ids.iter().find_map(|id| match id.as_str() {
        "debian" | "ubuntu" | "linuxmint" | "pop" => Some("debian"),
        "fedora" | "rhel" | "centos" => Some("fedora"),
        "arch" => Some("arch"),
        i if i == "suse" || i.starts_with("opensuse") => Some("suse"),
        _ => None,
    })
}

/// No viewer anywhere: what to install on this system and where to get it.
pub fn no_vnc_viewer_message(os: Os, os_release: Option<&str>) -> String {
    let install = match os {
        Os::Linux => match os_release.and_then(linux_family) {
            Some(f) => LINUX_INSTALL
                .iter()
                .find(|(fam, _)| *fam == f)
                .map_or(String::new(), |(_, cmd)| format!("Install: {cmd}")),
            None => format!(
                "Install with one of: {}",
                LINUX_INSTALL.map(|(_, cmd)| cmd).join(" · ")
            ),
        },
        // Homebrew's formula puts `vncviewer` on PATH (formulae.brew.sh/formula/tiger-vnc).
        Os::MacOs => {
            "Install: brew install tiger-vnc (or use the built-in Screen Sharing)".to_owned()
        }
        // The winget id from microsoft/winget-pkgs (manifests/t/TigerVNC/TigerVNC).
        Os::Windows => "Install: winget install --id TigerVNC.TigerVNC -e".to_owned(),
    };
    format!(
        "No VNC viewer found. Recommended: TigerVNC.\n{install}\nDownload: {TIGERVNC_URL}\n\
         Or choose the program in Settings → Connections."
    )
}
