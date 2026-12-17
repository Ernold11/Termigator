//! Platform layer: the only place in core that may touch OS-specific APIs.
//! Domain code calls these free functions, no `cfg` outside.

/// One variable of the process environment, as text; `None` when unset or not UTF-8.
pub fn env_var(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

/// One variable of the process environment, as an OS string.
pub fn env_var_os(key: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(key)
}

/// The whole process environment (the base of a child's environment).
pub fn process_env() -> std::collections::BTreeMap<std::ffi::OsString, std::ffi::OsString> {
    std::env::vars_os().collect()
}

/// The home folder from the environment: `$HOME`; on Windows, where it is rarely set,
/// `%USERPROFILE%` after it. No other fallback, the callers differ there.
pub fn home_var() -> Option<std::ffi::OsString> {
    home_from(|key| std::env::var_os(key), cfg!(windows))
}

/// [`home_var`] as text, to expand a leading `~`.
pub fn home_text() -> Option<String> {
    home_var()?.into_string().ok()
}

fn home_from(
    var: impl Fn(&str) -> Option<std::ffi::OsString>,
    windows: bool,
) -> Option<std::ffi::OsString> {
    let home = var("HOME");
    if !windows {
        return home;
    }
    home.filter(|h| !h.is_empty())
        .or_else(|| var("USERPROFILE"))
}

/// `%PATHEXT%`, with the Windows default when it is unset.
pub fn pathext() -> String {
    std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned())
}

/// `$XDG_CACHE_HOME` when set and not empty, else `<home>/.cache`; `None` when neither is known.
pub fn cache_home() -> Option<std::path::PathBuf> {
    std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".cache")))
}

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

/// The first program `name` on `PATH` (with the `PATHEXT` extensions on Windows), remembered:
/// the host list builds the launch line of every entry it shows, and a miss reads every `PATH`
/// directory (times each extension on Windows, ~16 ms per RDP entry there). An answer is kept
/// while `PATH`, `PATHEXT` and every `PATH` directory's modification time stay the same (checked
/// at most once a second), so a client installed or removed meanwhile is seen.
pub fn find_in_path(name: &str) -> Option<std::path::PathBuf> {
    use std::sync::{Mutex, PoisonError};
    static CACHE: Mutex<Option<PathCache>> = Mutex::new(None);
    let key = (
        std::env::var_os("PATH").unwrap_or_default(),
        std::env::var("PATHEXT").unwrap_or_default(),
    );
    let mut cache = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    cached_lookup(&mut cache, key, std::time::Instant::now(), name, |n| {
        PATH_SEARCHES.with(|c| c.set(c.get() + 1));
        search_path(n)
    })
}

thread_local! {
    static PATH_SEARCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times [`find_in_path`] read the `PATH` directories (a miss of its memory) on this
/// thread: the tests check the host list does not search once per entry (seconds on Windows).
pub fn path_searches() -> usize {
    PATH_SEARCHES.with(std::cell::Cell::get)
}

/// Answers of [`find_in_path`] for one `PATH` and `PATHEXT`, with what they depend on.
struct PathCache {
    key: (std::ffi::OsString, String),
    stamp: Vec<Option<std::time::SystemTime>>,
    checked: std::time::Instant,
    found: std::collections::HashMap<String, Option<std::path::PathBuf>>,
}

/// The modification time of each `PATH` directory.
fn path_stamp(path: &std::ffi::OsStr) -> Vec<Option<std::time::SystemTime>> {
    std::env::split_paths(path)
        .map(|d| std::fs::metadata(d).and_then(|m| m.modified()).ok())
        .collect()
}

// shortcut: a program made executable in place (chmod +x) changes no directory, so a miss stays
// until PATH changes or a file is added or removed there; upgrade if that ever matters.
fn cached_lookup(
    cache: &mut Option<PathCache>,
    key: (std::ffi::OsString, String),
    now: std::time::Instant,
    name: &str,
    search: impl Fn(&str) -> Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    match cache {
        Some(c) if c.key == key => {
            if now.saturating_duration_since(c.checked) >= std::time::Duration::from_secs(1) {
                let stamp = path_stamp(&key.0);
                if stamp != c.stamp {
                    c.found.clear();
                    c.stamp = stamp;
                }
                c.checked = now;
            }
        }
        _ => {
            *cache = Some(PathCache {
                stamp: path_stamp(&key.0),
                key,
                checked: now,
                found: Default::default(),
            });
        }
    }
    let c = cache.as_mut()?;
    if let Some(hit) = c.found.get(name) {
        return hit.clone();
    }
    let hit = search(name);
    c.found.insert(name.to_owned(), hit.clone());
    hit
}

/// OS error text in the `[Errno 13] Permission denied: '/path'` style.
pub fn os_error_text(e: &std::io::Error, path: &std::path::Path) -> String {
    match e.raw_os_error() {
        Some(n) => {
            let text = std::io::Error::from_raw_os_error(n).to_string();
            let text = text.split(" (os error").next().unwrap_or(&text);
            format!("[Errno {n}] {text}: '{}'", path.display())
        }
        None => e.to_string(),
    }
}

#[cfg(test)]
mod error_text_tests {
    use super::os_error_text;
    use std::path::Path;

    #[test]
    fn os_errors_read_like_golden() {
        // "Permission denied" is errno 13 on Unix, ERROR_ACCESS_DENIED (5) on Windows.
        let (n, text) = if cfg!(windows) {
            (5, "Access is denied.")
        } else {
            (13, "Permission denied")
        };
        let e = std::io::Error::from_raw_os_error(n);
        assert_eq!(
            os_error_text(&e, Path::new("/x/y.log")),
            format!("[Errno {n}] {text}: '/x/y.log'")
        );
    }
}

#[cfg(test)]
mod path_cache_tests {
    use super::cached_lookup;
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    #[test]
    fn lookups_are_remembered_until_a_path_directory_changes() {
        let dir = std::env::temp_dir().join(format!("tg-path-cache-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let key = (dir.as_os_str().to_owned(), String::new());
        let asked = Cell::new(0);
        let search = |n: &str| {
            asked.set(asked.get() + 1);
            let p = dir.join(n);
            p.exists().then_some(p)
        };
        let mut cache = None;
        let t0 = Instant::now();
        assert_eq!(
            cached_lookup(&mut cache, key.clone(), t0, "tool", search),
            None
        );
        assert_eq!(
            cached_lookup(&mut cache, key.clone(), t0, "tool", search),
            None
        );
        assert_eq!(asked.get(), 1, "the second miss is remembered");

        std::thread::sleep(Duration::from_millis(20)); // a later modification time
        std::fs::write(dir.join("tool"), "").expect("write");
        // Within the second the directory is not looked at again.
        assert_eq!(
            cached_lookup(&mut cache, key.clone(), t0, "tool", search),
            None
        );
        let later = t0 + Duration::from_secs(2);
        assert_eq!(
            cached_lookup(&mut cache, key.clone(), later, "tool", search),
            Some(dir.join("tool"))
        );
        assert_eq!(asked.get(), 2);

        // Another PATH starts afresh.
        let other = (std::ffi::OsString::from("elsewhere"), String::new());
        cached_lookup(&mut cache, other, later, "tool", search);
        assert_eq!(asked.get(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod home_tests {
    use super::home_from;
    use std::ffi::OsString;

    #[test]
    fn windows_without_home_uses_the_profile() {
        let profile = |k: &str| (k == "USERPROFILE").then(|| OsString::from(r"C:\Users\ann"));
        assert_eq!(home_from(profile, true), profile("USERPROFILE"));
        assert_eq!(home_from(profile, false), None);
        let empty = |k: &str| match k {
            "HOME" => Some(OsString::new()),
            k => profile(k),
        };
        assert_eq!(home_from(empty, true), profile("USERPROFILE"));
        let both = |k: &str| Some(OsString::from(k));
        assert_eq!(home_from(both, true), Some(OsString::from("HOME")));
    }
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
