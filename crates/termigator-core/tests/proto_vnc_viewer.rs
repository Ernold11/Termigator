//! VNC viewer kinds, their options in the command line, detection and the missing-viewer message
//! (`termigator_core::proto::vnc_viewer`).
#![allow(clippy::unwrap_used)]

use termigator_core::config::doc::Value;
use termigator_core::proto::vnc::build_vnc_command_with;
use termigator_core::proto::vnc_viewer::*;

fn conn(y: &str) -> Value {
    termigator_core::config::doc::load(y).expect("yaml")
}

fn v(kind: VncKind, program: &str) -> VncViewer {
    VncViewer {
        program: program.into(),
        kind,
    }
}

#[test]
fn tiger_maps_every_option() {
    let c = conn(
        "{host: h, vnc_quality: 7, vnc_compression: 3, vnc_colors: '256', vnc_fullscreen: true, \
         vnc_view_only: true, vnc_keep_remote_size: true}",
    );
    assert_eq!(
        option_flags(VncKind::TigerVnc, &c).unwrap(),
        [
            "-AutoSelect=0",
            "-QualityLevel=7",
            "-CompressLevel=3",
            "-CustomCompressLevel",
            "-FullColor=0",
            "-LowColorLevel=2",
            "-FullScreen",
            "-ViewOnly",
            "-RemoteResize=0"
        ]
    );
}

#[test]
fn tiger_full_colour() {
    assert_eq!(
        option_flags(VncKind::TigerVnc, &conn("{vnc_colors: full}")).unwrap(),
        ["-AutoSelect=0", "-FullColor"]
    );
    // Compression alone keeps the viewer's automatic selection.
    assert_eq!(
        option_flags(VncKind::TigerVnc, &conn("{vnc_compression: 0}")).unwrap(),
        ["-CompressLevel=0", "-CustomCompressLevel"]
    );
}

#[test]
fn tight_maps_and_skips_unsupported() {
    let c = conn(
        "{vnc_quality: 5, vnc_compression: 9, vnc_colors: '64', vnc_fullscreen: true, \
         vnc_view_only: true, vnc_keep_remote_size: true}",
    );
    assert_eq!(
        option_flags(VncKind::TightVnc, &c).unwrap(),
        [
            "-quality",
            "5",
            "-compresslevel",
            "9",
            "-fullscreen",
            "-viewonly"
        ]
    );
    assert_eq!(
        option_flags(VncKind::TightVnc, &conn("{vnc_colors: 256}")).unwrap(),
        ["-bgr233"]
    );
}

#[test]
fn no_options_for_screen_sharing_krdc_other() {
    let c = conn("{vnc_quality: 7, vnc_fullscreen: true}");
    for k in [VncKind::ScreenSharing, VncKind::Krdc, VncKind::Other] {
        assert!(option_flags(k, &c).unwrap().is_empty(), "{k:?}");
    }
}

#[test]
fn false_and_empty_values_add_nothing() {
    let c = conn("{vnc_quality: '', vnc_colors: null, vnc_fullscreen: false}");
    assert!(option_flags(VncKind::TigerVnc, &c).unwrap().is_empty());
}

#[test]
fn bad_values_are_errors() {
    assert_eq!(
        option_flags(VncKind::TigerVnc, &conn("{vnc_quality: 10}")).unwrap_err(),
        "Image quality must be 0–9."
    );
    assert_eq!(
        option_flags(VncKind::Other, &conn("{vnc_compression: x}")).unwrap_err(),
        "Compression level must be 0–9."
    );
    assert_eq!(
        option_flags(VncKind::TigerVnc, &conn("{vnc_colors: '16'}")).unwrap_err(),
        "Colour depth must be full, 256, 64 or 8."
    );
}

#[test]
fn supports_matches_the_flags() {
    use VncOption::*;
    assert!(VncKind::TigerVnc.supports(KeepRemoteSize));
    assert!(!VncKind::TightVnc.supports(KeepRemoteSize));
    assert!(!VncKind::Other.supports(Fullscreen));
    assert_eq!(VncKind::TightVnc.colors(), ["full", "256"]);
    assert!(VncKind::Krdc.colors().is_empty());
}

#[test]
fn targets() {
    assert_eq!(target_argv(VncKind::TigerVnc, "h", 5901), ["h::5901"]);
    assert_eq!(target_argv(VncKind::Krdc, "h", 5901), ["vnc://h:5901"]);
    assert_eq!(
        target_argv(VncKind::ScreenSharing, "h", 5900),
        ["vnc://h:5900"]
    );
    // Review Focus 1: IPv6 in a URL needs brackets; host::port stays as today.
    assert_eq!(
        target_argv(VncKind::Krdc, "2001:db8::5", 5900),
        ["vnc://[2001:db8::5]:5900"]
    );
    assert_eq!(
        target_argv(VncKind::TigerVnc, "2001:db8::5", 5900),
        ["2001:db8::5::5900"]
    );
}

#[test]
fn command_order_and_screen_sharing() {
    let c = conn("{host: h, port: 5901, vnc_fullscreen: true, extra_vnc_args: [-Shared]}");
    assert_eq!(
        build_vnc_command_with(&c, &v(VncKind::TigerVnc, "vncviewer")).unwrap(),
        "vncviewer -FullScreen -Shared h::5901"
    );
    // `open` would take Extra arguments (meant for another viewer) as its own options.
    assert_eq!(
        build_vnc_command_with(
            &conn("{host: h, extra_vnc_args: [-FullScreen]}"),
            &v(VncKind::ScreenSharing, "open")
        )
        .unwrap(),
        "open -W vnc://h:5900"
    );
    assert_eq!(
        build_vnc_command_with(
            &conn("{host: h}"),
            &v(VncKind::TigerVnc, "C:/Program Files/TigerVNC/vncviewer.exe")
        )
        .unwrap(),
        "'C:/Program Files/TigerVNC/vncviewer.exe' h::5900"
    );
    // Today's guards still come first.
    assert_eq!(
        build_vnc_command_with(&conn("{host: -x}"), &v(VncKind::TigerVnc, "vncviewer"))
            .unwrap_err(),
        "host '-x': must not start with '/', '-' or '+' (pass options via Extra VNC arguments)"
    );
}

// ---- Detection (Task 2) ---------------------------------------------------------------------

use std::cell::Cell;
use std::path::{Path, PathBuf};

/// A detection environment: `path` maps bare names to where PATH finds them, `files` exist,
/// `links` resolve one path to another, `banner` is what a probe prints.
struct Fake {
    os: Os,
    path: Vec<(&'static str, &'static str)>,
    files: Vec<&'static str>,
    links: Vec<(&'static str, &'static str)>,
    apps: Vec<&'static str>,
    program_files: Vec<&'static str>,
    banner: Option<&'static str>,
    probes: Cell<usize>,
    os_release: Option<&'static str>,
}

impl Fake {
    fn new(os: Os) -> Fake {
        Fake {
            os,
            path: vec![],
            files: vec![],
            links: vec![],
            apps: vec![],
            program_files: vec![],
            banner: None,
            probes: Cell::new(0),
            os_release: None,
        }
    }

    fn detect(&self) -> Vec<VncViewer> {
        self.with_env(detect_vnc_viewers)
    }

    fn with_env<R>(&self, f: impl FnOnce(&DetectEnv) -> R) -> R {
        let which = |n: &str| {
            self.path
                .iter()
                .find(|(name, _)| *name == n)
                .map(|(_, p)| PathBuf::from(p))
        };
        let exists = |p: &Path| self.files.iter().any(|f| Path::new(f) == p);
        let apps = || self.apps.iter().map(PathBuf::from).collect();
        let canonical = |p: &Path| {
            let l = self.links.iter().find(|(from, _)| Path::new(from) == p);
            Some(l.map_or_else(|| p.to_path_buf(), |(_, to)| PathBuf::from(to)))
        };
        let probe = |_: &Path| {
            self.probes.set(self.probes.get() + 1);
            self.banner.map(str::to_owned)
        };
        let env = DetectEnv {
            os: self.os,
            which: &which,
            exists: &exists,
            mac_apps: &apps,
            program_files: self.program_files.iter().map(PathBuf::from).collect(),
            canonical: &canonical,
            probe: &probe,
            os_release: self.os_release.map(str::to_owned),
        };
        f(&env)
    }
}

fn kinds(found: &[VncViewer]) -> Vec<(String, VncKind)> {
    found.iter().map(|v| (v.program.clone(), v.kind)).collect()
}

#[test]
fn linux_order() {
    let mut f = Fake::new(Os::Linux);
    f.path = vec![
        ("gvncviewer", "/usr/bin/gvncviewer"),
        ("xtigervncviewer", "/usr/bin/xtigervncviewer"),
        ("krdc", "/usr/bin/krdc"),
    ];
    assert_eq!(
        kinds(&f.detect()),
        [
            ("xtigervncviewer".to_owned(), VncKind::TigerVnc),
            ("gvncviewer".to_owned(), VncKind::Other),
            ("krdc".to_owned(), VncKind::Krdc),
        ]
    );
}

#[test]
fn symlinked_vncviewer_is_tiger_without_probe() {
    // Review Focus 2: Debian alternatives.
    let mut f = Fake::new(Os::Linux);
    f.path = vec![
        ("vncviewer", "/usr/bin/vncviewer"),
        ("xtigervncviewer", "/usr/bin/xtigervncviewer"),
    ];
    f.links = vec![("/usr/bin/vncviewer", "/usr/bin/xtigervncviewer")];
    // The same program twice (link and target) is listed once, under the first name.
    assert_eq!(
        kinds(&f.detect()),
        [("vncviewer".to_owned(), VncKind::TigerVnc)]
    );
    assert_eq!(f.probes.get(), 0);
}

#[test]
fn bare_vncviewer_probed() {
    for (banner, kind) in [
        (
            Some("\nTigerVNC v1.16.2\nBuilt on: 2026-03-26"),
            VncKind::TigerVnc,
        ),
        (Some("TightVNC Viewer version 1.3.10"), VncKind::TightVnc),
        (None, VncKind::Other),
    ] {
        let mut f = Fake::new(Os::Linux);
        f.path = vec![("vncviewer", "/usr/bin/vncviewer")];
        f.banner = banner;
        assert_eq!(kinds(&f.detect()), [("vncviewer".to_owned(), kind)]);
        assert_eq!(f.probes.get(), 1);
    }
}

#[test]
fn windows_never_probes() {
    let mut f = Fake::new(Os::Windows);
    f.program_files = vec!["C:/PF"];
    f.files = vec![
        "C:/PF/TigerVNC/vncviewer.exe",
        // UltraVNC 1.8.3 ignores the address on its command line (checked on the VM): not offered.
        "C:/PF/uvnc/UltraVNC/vncviewer.exe",
    ];
    f.path = vec![("vncviewer", "C:/tools/vncviewer.exe")];
    f.banner = Some("TigerVNC v1.16.2");
    assert_eq!(
        kinds(&f.detect()),
        [
            ("vncviewer".to_owned(), VncKind::Other),
            // Joined per folder: native separators on Windows (C:/PF\TigerVNC\vncviewer.exe).
            (
                Path::new("C:/PF")
                    .join("TigerVNC")
                    .join("vncviewer.exe")
                    .to_string_lossy()
                    .into_owned(),
                VncKind::TigerVnc
            ),
        ]
    );
    assert_eq!(f.probes.get(), 0);
}

#[test]
fn windows_path_viewer_kind_from_its_folder() {
    let mut f = Fake::new(Os::Windows);
    f.path = vec![("vncviewer", "C:/Program Files/TigerVNC/vncviewer.exe")];
    assert_eq!(
        kinds(&f.detect()),
        [("vncviewer".to_owned(), VncKind::TigerVnc)]
    );
}

#[test]
fn macos_apps_then_screen_sharing() {
    let mut f = Fake::new(Os::MacOs);
    let app = "/Applications/TigerVNC Viewer 1.16.2.app/Contents/MacOS/TigerVNC Viewer";
    f.apps = vec![app];
    assert_eq!(
        kinds(&f.detect()),
        [
            (app.to_owned(), VncKind::TigerVnc),
            ("open".to_owned(), VncKind::ScreenSharing),
        ]
    );
}

#[test]
fn kind_of_a_custom_path() {
    let f = Fake::new(Os::Linux);
    f.with_env(|env| {
        assert_eq!(
            kind_of(Path::new("/opt/x/xtightvncviewer"), env),
            VncKind::TightVnc
        );
        assert_eq!(kind_of(Path::new("krdc"), env), VncKind::Krdc);
        assert_eq!(kind_of(Path::new("remmina"), env), VncKind::Other);
    });
}

/// Writing an executable and forking in a sibling test can give ETXTBSY; run one of these at a time.
#[cfg(unix)]
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(unix)]
#[test]
fn probe_times_out() {
    let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // Review Focus 3: a viewer that opens a window instead of printing its version.
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("tg-vnc-probe-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stub = dir.join("vncviewer");
    std::fs::write(&stub, "#!/bin/sh\nsleep 30\n").unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    let start = std::time::Instant::now();
    assert_eq!(probe_banner(&stub), None);
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn probe_reads_stderr() {
    let _one = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("tg-vnc-banner-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let stub = dir.join("vncviewer");
    std::fs::write(
        &stub,
        "#!/bin/sh\necho >&2\necho 'TigerVNC v1.16.2' >&2\nexit 0\n",
    )
    .unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(probe_banner(&stub).unwrap().contains("TigerVNC v1.16.2"));
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- The entry's viewer and the missing-viewer message (Task 3) ------------------------------

fn resolve(f: &Fake, entry: &str, launch: &str) -> Result<VncViewer, String> {
    f.with_env(|env| resolve_vnc_viewer(&conn(entry), &conn(launch), env))
}

#[test]
fn entry_override_wins() {
    let mut f = Fake::new(Os::Linux);
    f.files = vec!["/opt/x/xtigervncviewer"];
    f.path = vec![("gvncviewer", "/usr/bin/gvncviewer")];
    assert_eq!(
        resolve(
            &f,
            "{vnc_client: /opt/x/xtigervncviewer}",
            "{vnc_client: gvncviewer}"
        )
        .unwrap(),
        v(VncKind::TigerVnc, "/opt/x/xtigervncviewer")
    );
}

#[test]
fn settings_then_detected() {
    let mut f = Fake::new(Os::Linux);
    f.path = vec![
        ("gvncviewer", "/usr/bin/gvncviewer"),
        ("xtightvncviewer", "/usr/bin/xtightvncviewer"),
    ];
    assert_eq!(
        resolve(&f, "{host: h}", "{vnc_client: gvncviewer}").unwrap(),
        v(VncKind::Other, "gvncviewer")
    );
    assert_eq!(
        resolve(&f, "{host: h, vnc_client: ''}", "{}").unwrap(),
        v(VncKind::TightVnc, "xtightvncviewer")
    );
}

#[test]
fn missing_entry_viewer_names_the_entry() {
    // Review Focus 4: nothing is run, the entry's own setting is named.
    let mut f = Fake::new(Os::Linux);
    f.path = vec![("xtigervncviewer", "/usr/bin/xtigervncviewer")];
    let why = resolve(&f, "{vnc_client: /nope/vncviewer}", "{}").unwrap_err();
    assert!(
        why.contains("set in this entry") && why.contains("'/nope/vncviewer'"),
        "{why}"
    );
    let why = resolve(&f, "{}", "{vnc_client: /nope/vncviewer}").unwrap_err();
    assert!(
        why.starts_with(
            "The VNC viewer set in Settings → Connections ('/nope/vncviewer') was not found"
        ),
        "{why}"
    );
    assert_eq!(f.probes.get(), 0);
}

#[test]
fn nothing_found_says_what_to_install() {
    let mut f = Fake::new(Os::Linux);
    f.os_release = Some("NAME=Ubuntu\nID=ubuntu\nID_LIKE=debian\n");
    let why = resolve(&f, "{}", "{}").unwrap_err();
    assert_eq!(why, no_vnc_viewer_message(Os::Linux, f.os_release));
    assert!(why.contains("sudo apt install tigervnc-viewer"), "{why}");
    assert!(
        why.contains("https://tigervnc.org/") && !why.contains("pacman"),
        "{why}"
    );
}

#[test]
fn install_command_per_distribution() {
    let msg = |r: &str| no_vnc_viewer_message(Os::Linux, Some(r));
    assert!(msg("ID=arch\n").contains("sudo pacman -S tigervnc"));
    assert!(msg("ID=cachyos\nID_LIKE=arch\n").contains("sudo pacman -S tigervnc"));
    assert!(msg("ID=fedora\n").contains("sudo dnf install tigervnc"));
    assert!(
        msg("ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n")
            .contains("sudo zypper install tigervnc")
    );
    let unknown = no_vnc_viewer_message(Os::Linux, None);
    for cmd in [
        "sudo apt install tigervnc-viewer",
        "sudo dnf install tigervnc",
        "sudo pacman -S tigervnc",
        "sudo zypper install tigervnc",
    ] {
        assert!(unknown.contains(cmd), "{unknown}");
    }
    let win = no_vnc_viewer_message(Os::Windows, None);
    assert!(
        win.contains("winget install --id TigerVNC.TigerVNC -e"),
        "{win}"
    );
    assert!(
        win.contains("https://tigervnc.org/") && !win.contains("sudo"),
        "{win}"
    );
    let mac = no_vnc_viewer_message(Os::MacOs, None);
    assert!(
        mac.contains("brew install tiger-vnc") && mac.contains("Screen Sharing"),
        "{mac}"
    );
    for m in [win, mac, unknown] {
        assert!(m.contains("Settings → Connections"), "{m}");
    }
}

#[test]
fn tiger_low_colour_levels() {
    for (colors, level) in [("64", 1), ("8", 0)] {
        let flags = option_flags(
            VncKind::TigerVnc,
            &conn(&format!("{{vnc_colors: '{colors}'}}")),
        );
        assert_eq!(
            flags.unwrap(),
            [
                "-AutoSelect=0".to_owned(),
                "-FullColor=0".to_owned(),
                format!("-LowColorLevel={level}")
            ]
        );
    }
}
