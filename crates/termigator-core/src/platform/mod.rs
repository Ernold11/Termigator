//! Platform layer: the only place in core that may touch OS-specific APIs.
//! Domain code calls these free functions, no `cfg` outside.

/// Names to try for `name` on Windows: itself when it already ends in one of `pathext`
/// (`;`-separated, like `%PATHEXT%`), else `name` plus each extension, in that order.
/// This program, to run again (restart, the askpass helper). A bundled build starts through its
/// own dynamic loader (`AppRun`), so `current_exe` is that loader there: `AppRun` names itself in
/// `TERMIGATOR_EXE`.
pub fn self_exe() -> std::io::Result<std::path::PathBuf> {
    match std::env::var_os("TERMIGATOR_EXE") {
        Some(p) if !p.is_empty() => Ok(p.into()),
        _ => std::env::current_exe(),
    }
}

pub fn pathext_names(name: &str, pathext: &str) -> Vec<String> {
    let exts: Vec<&str> = pathext.split(';').filter(|e| !e.is_empty()).collect();
    let lower = name.to_ascii_lowercase();
    if exts
        .iter()
        .any(|e| lower.ends_with(&e.to_ascii_lowercase()))
    {
        return vec![name.to_owned()];
    }
    exts.iter().map(|e| format!("{name}{e}")).collect()
}

/// One value of a registry key read by [`registry_keys`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegData {
    Str(String),
    Dword(u32),
}

/// A registry key and its values; `name` is the subkey under the key read ("" for that key).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegKeyValues {
    pub name: String,
    pub values: Vec<(String, RegData)>,
}

/// `PATH` for a macOS app started from Finder or the Dock: launchd gives it only
/// `/usr/bin:/bin:/usr/sbin:/sbin`, so Homebrew's tools (FreeRDP, TigerVNC, picocom, nmap, …) would
/// not be found. Appends Homebrew's directories that are missing (after the given ones, so a
/// `PATH` set by the user still wins); `None` when nothing is missing.
pub fn path_with_homebrew(path: Option<&std::ffi::OsStr>) -> Option<std::ffi::OsString> {
    const HOMEBREW: [&str; 3] = ["/opt/homebrew/bin", "/opt/homebrew/sbin", "/usr/local/bin"];
    let mut dirs: Vec<std::path::PathBuf> = path
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    let before = dirs.len();
    for d in HOMEBREW {
        if !dirs.iter().any(|x| x.as_os_str() == d) {
            dirs.push(d.into());
        }
    }
    (dirs.len() != before)
        .then(|| std::env::join_paths(dirs).ok())
        .flatten()
}

#[cfg(all(test, unix))] // `:`-separated, as on macOS
mod tests {
    use super::path_with_homebrew;
    use std::ffi::OsStr;

    #[test]
    fn homebrew_dirs_are_appended_once() {
        let got = path_with_homebrew(Some(OsStr::new("/usr/bin:/opt/homebrew/bin")));
        assert_eq!(
            got.as_deref(),
            Some(OsStr::new(
                "/usr/bin:/opt/homebrew/bin:/opt/homebrew/sbin:/usr/local/bin"
            ))
        );
        let full = "/opt/homebrew/bin:/opt/homebrew/sbin:/usr/local/bin:/usr/bin";
        assert_eq!(path_with_homebrew(Some(OsStr::new(full))), None);
        assert!(path_with_homebrew(None).is_some());
    }
}

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;
