//! Which kinds of new entries this machine can open, for the "New connection" menus: a kind it
//! cannot open is shown greyed out, with the reason, instead of letting the user build an entry
//! that only fails when connecting.

use crate::config::doc::Value;
use crate::proto::install::localized;
use crate::proto::rdp::rdp_client_candidates;
use crate::proto::ssh::quote_repr;
use crate::proto::vnc::{Which, text_stripped};
use crate::proto::vnc_viewer::{DetectEnv, Os, detect_vnc_viewers, no_vnc_viewer_message};

/// Why `kind` (`ssh`, `rdp`, `vnc`, `telnet`, `serial`, `favorite`) cannot be opened here, or
/// `None`. `windows`: the platform; `launch`: the `launch` section (a configured VNC client counts
/// as found); `which`: is a program on PATH. Linux opens every kind (a missing client is reported
/// when connecting, as before).
pub fn kind_unavailable(kind: &str, windows: bool, launch: &Value, which: Which) -> Option<String> {
    kind_unavailable_in(kind, windows, launch, which, system_program_files)
}

/// [`kind_unavailable`] with the Program Files folders given (tests use none: the machine's own
/// installs must not decide the result).
fn kind_unavailable_in(
    kind: &str,
    windows: bool,
    launch: &Value,
    which: Which,
    program_files: fn() -> Vec<std::path::PathBuf>,
) -> Option<String> {
    if !windows {
        return None;
    }
    match kind {
        "serial" => Some("Serial connections are not supported on Windows yet.".to_owned()),
        "vnc"
            if text_stripped(launch.get("vnc_client")).is_empty()
                && !windows_viewer(which, program_files()) =>
        {
            Some(no_vnc_viewer_message(Os::Windows, None))
        }
        "telnet" if crate::proto::telnet::telnet_client_argv(which).is_none() => Some(
            "telnet.exe is not installed: turn on the Windows feature \"Telnet Client\"."
                .to_owned(),
        ),
        _ => None,
    }
}

/// No FreeRDP client on PATH (Linux, macOS).
pub const NO_RDP_CLIENT: &str = "No FreeRDP client found: install FreeRDP \
     (e.g. sudo apt install freerdp3-x11) or choose the program in Settings → Connections.";
/// `%ProgramFiles%` and `%ProgramFiles(x86)%` (none off Windows).
fn system_program_files() -> Vec<std::path::PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter(|_| cfg!(windows))
        .filter_map(|k| crate::platform::env_var_os(k))
        .map(Into::into)
        .collect()
}

/// Whether Windows has a VNC viewer: `which` for PATH, the install folders for the rest (never run).
fn windows_viewer(which: Which, program_files: Vec<std::path::PathBuf>) -> bool {
    let env = DetectEnv {
        os: Os::Windows,
        which: &|n: &str| which(n).then(|| n.into()),
        exists: &|p: &std::path::Path| p.is_file(),
        mac_apps: &Vec::new,
        program_files,
        canonical: &|p: &std::path::Path| Some(p.to_path_buf()),
        probe: &|_: &std::path::Path| None,
        os_release: None,
    };
    !detect_vnc_viewers(&env).is_empty()
}

/// Why an RDP entry cannot start here: the program set in Settings → Connections is not
/// there, or nothing is set and none of the known clients is on PATH (VNC:
/// `vnc_viewer::resolve_vnc_viewer`, which also knows the entry's own viewer). Checked when connecting, not
/// by the command builders (they still name the default client, as the golden data expects), so
/// an entry can be saved before its client is installed. `None` for other kinds and for RDP on
/// Windows (mstsc, part of Windows). `which` also takes a path (`/opt/homebrew/bin/sdl-freerdp`).
pub fn client_missing(kind: &str, windows: bool, launch: &Value, which: Which) -> Option<String> {
    let check = |key: &str, names: &[&str], what: &str, none: &str| {
        let set = text_stripped(launch.get(key));
        if set.is_empty() {
            return (!names.iter().any(|n| which(n))).then(|| localized(none));
        }
        (!which(&set)).then(|| {
            format!(
                "The {what} set in Settings → Connections ({}) was not found: install it, \
                 correct the path, or clear the field to use the first one installed.",
                quote_repr(&set)
            )
        })
    };
    match kind {
        "rdp" if windows => None,
        "rdp" => check(
            "rdp_client",
            rdp_client_candidates(),
            "RDP client",
            NO_RDP_CLIENT,
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_rdp_or_vnc_client_is_named_when_connecting() {
        let none = |_: &str| false;
        let rdp = client_missing("rdp", false, &Value::Null, &none).expect("rdp");
        assert!(rdp.contains("FreeRDP"), "{rdp}");
        if cfg!(target_os = "macos") {
            assert!(rdp.contains("brew install freerdp"), "{rdp}");
        }
        for kind in ["ssh", "telnet", "serial", "vnc"] {
            assert_eq!(client_missing(kind, false, &Value::Null, &none), None);
        }
        // Found, configured, or Windows: nothing to say.
        let sdl = |n: &str| n == "sdl-freerdp3";
        assert_eq!(client_missing("rdp", false, &Value::Null, &sdl), None);
        let set =
            crate::config::doc::load("{rdp_client: my-rdp, vnc_client: my-vnc}").expect("yaml");
        let mine = |n: &str| n.starts_with("my-");
        assert_eq!(client_missing("rdp", false, &set, &mine), None);
        assert_eq!(client_missing("rdp", true, &Value::Null, &none), None); // mstsc
        // A configured program that is not there is named, not replaced by a found one.
        let any = |n: &str| !n.starts_with("my-");
        let why = client_missing("rdp", false, &set, &any).expect("configured rdp");
        assert!(
            why.contains("RDP client") && why.contains("'my-rdp'"),
            "{why}"
        );
    }

    #[test]
    fn linux_opens_everything() {
        for kind in ["ssh", "rdp", "vnc", "telnet", "serial", "favorite"] {
            assert_eq!(
                kind_unavailable(kind, false, &Value::Null, &|_| false),
                None
            );
        }
    }

    #[test]
    fn windows_greys_serial_and_missing_clients() {
        let none = |_: &str| false;
        // No install folders: a viewer installed on this machine must not change the result (R16).
        let kind_unavailable = |k: &str, w: bool, l: &Value, which: Which| {
            kind_unavailable_in(k, w, l, which, Vec::new)
        };
        assert!(kind_unavailable("serial", true, &Value::Null, &none).is_some());
        let vnc = kind_unavailable("vnc", true, &Value::Null, &none).expect("vnc");
        assert!(vnc.contains("https://tigervnc.org/"), "{vnc}");
        assert!(kind_unavailable("telnet", true, &Value::Null, &none).is_some());
        for kind in ["ssh", "rdp", "favorite"] {
            assert_eq!(
                kind_unavailable(kind, true, &Value::Null, &none),
                None,
                "{kind}"
            );
        }
        let all = |_: &str| true;
        assert_eq!(kind_unavailable("vnc", true, &Value::Null, &all), None);
        assert_eq!(kind_unavailable("telnet", true, &Value::Null, &all), None);
        let configured =
            crate::config::doc::load("vnc_client: C:/TigerVNC/vncviewer.exe\n").expect("yaml");
        assert_eq!(kind_unavailable("vnc", true, &configured, &none), None);
    }
}
