//! Listing of a folder on this computer, as the rows the remote listing gives ([`RemoteEntry`]).
//!
//! Paths have the panel's form: bytes with `/` between the parts. On Windows that is the form a
//! Windows host's paths have too, `/C:/Users/me` (`/` lists the drives), so `remote_join` and
//! `remote_parent` work on them unchanged. Names are the exact bytes on Unix; on Windows a name
//! that is not valid Unicode is shown, but [`to_local`] refuses it: never act on a similar name.
//!
//! Blocking `std::fs`: a folder on a slow network drive can take long, so call it on a worker.

use std::ffi::OsStr;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use super::listing::{RemoteEntry, display_name, remote_join};
use super::local_ops;

/// A command of a panel that shows this computer, run on a worker thread ([`LocalWork::run`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalWork {
    /// List a full panel path.
    List(Vec<u8>),
    Mkdir {
        dir: Vec<u8>,
        name: String,
    },
    Rename {
        path: Vec<u8>,
        name: String,
    },
    Delete(Vec<Vec<u8>>),
}

/// The outcome of a [`LocalWork`]; errors are whole sentences for the status line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalDone {
    Listed(Result<Vec<RemoteEntry>, String>),
    Changed(Result<(), String>),
}

impl LocalWork {
    /// The outcome when the work could not even start.
    pub fn not_started(&self, why: &str) -> LocalDone {
        match self {
            Self::List(_) => LocalDone::Listed(Err(why.to_owned())),
            _ => LocalDone::Changed(Err(why.to_owned())),
        }
    }

    /// Blocks until done. `stamp`: see [`list_dir`].
    pub fn run(&self, stamp: &dyn Fn(i64) -> String) -> LocalDone {
        match self {
            Self::List(path) => LocalDone::Listed(list_dir(path, stamp)),
            Self::Mkdir { dir, name } => LocalDone::Changed(
                to_local(dir).and_then(|d| local_ops::mkdir(&d, name).map(|_| ())),
            ),
            Self::Rename { path, name } => LocalDone::Changed(
                to_local(path).and_then(|p| local_ops::rename(&p, name).map(|_| ())),
            ),
            // One name that cannot be used exactly: nothing is deleted.
            Self::Delete(paths) => LocalDone::Changed(
                paths
                    .iter()
                    .map(|p| to_local(p))
                    .collect::<Result<Vec<_>, _>>()
                    .and_then(|p| local_ops::delete(&p)),
            ),
        }
    }
}

/// A typed or reported folder as a full panel path: `~`, `.` (and nothing) are `home`, `..` goes
/// up by name, a Windows path may have its own form.
pub fn full_path(path: &[u8], home: &Path) -> Vec<u8> {
    let mut path = path.to_vec();
    if cfg!(windows) {
        path = super::windows::panel_path(&path);
        if super::windows::is_windows_path(&[b"/", path.as_slice()].concat()) {
            path.insert(0, b'/');
        }
    }
    let full = match path.as_slice() {
        b"~" => from_local(home),
        [b'~', rest @ ..] if rest.starts_with(b"/") => [&from_local(home), rest].concat(),
        [b'/', ..] => path,
        _ => remote_join(&from_local(home), &path),
    };
    let mut parts: Vec<&[u8]> = Vec::new();
    for part in full.split(|b| *b == b'/') {
        match part {
            b"" | b"." => {}
            b".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    let root: &[u8] = if cfg!(windows) && full.starts_with(b"//") {
        b"//"
    } else {
        b"/"
    };
    [root, parts.join(&b'/').as_slice()].concat()
}

/// A panel path as this computer writes it, for showing.
pub fn shown_path(path: &[u8]) -> String {
    match to_local(path) {
        Ok(p) if cfg!(windows) => p.display().to_string(),
        _ => display_name(path),
    }
}

/// The path on this computer of a panel path. `/` on Windows is the list of drives, not a path.
pub fn to_local(path: &[u8]) -> Result<PathBuf, String> {
    if path.contains(&0) || !path.starts_with(b"/") {
        return Err(format!(
            "\"{}\" is not a full path.",
            String::from_utf8_lossy(path)
        ));
    }
    native(path)
}

#[cfg(unix)]
fn native(path: &[u8]) -> Result<PathBuf, String> {
    use std::os::unix::ffi::OsStrExt as _;
    Ok(PathBuf::from(OsStr::from_bytes(path)))
}

#[cfg(not(unix))]
fn native(path: &[u8]) -> Result<PathBuf, String> {
    let shown = || String::from_utf8_lossy(path).into_owned();
    let text = std::str::from_utf8(path)
        .map_err(|_| format!("The name \"{}\" cannot be used here.", shown()))?;
    // `//server/share/…` is a network path as it stands.
    if text.starts_with("//") && text.len() > 2 {
        return Ok(PathBuf::from(text.replace('/', "\\")));
    }
    if !super::windows::is_windows_path(path) {
        return Err(format!("\"{}\" is not a full path.", shown()));
    }
    let mut p = text[1..].replace('/', "\\");
    if p.len() == 2 {
        p.push('\\'); // `C:` alone is the drive's current folder.
    }
    Ok(PathBuf::from(p))
}

/// The panel path of an absolute path on this computer.
pub fn from_local(path: &Path) -> Vec<u8> {
    let bytes = path.as_os_str().as_encoded_bytes();
    if cfg!(windows) {
        // `\\?\C:\…`, as `canonicalize` gives it.
        let bytes = bytes.strip_prefix(br"\\?\").unwrap_or(bytes);
        let mut p = super::windows::panel_path(bytes);
        if !p.starts_with(b"/") {
            p.insert(0, b'/');
        }
        return super::windows::panel_path(&p);
    }
    bytes.to_vec()
}

/// Free bytes available on the filesystem holding `path` (a full panel path); `None` when
/// unknown (e.g. Windows).
pub fn free_space(path: &[u8]) -> Option<u64> {
    let dir = to_local(path).ok()?;
    crate::platform::free_space(&dir)
}

/// `(free, total)` bytes of the filesystem holding `path` (a full panel path); `None` when
/// unknown (e.g. Windows).
pub fn disk_space(path: &[u8]) -> Option<(u64, u64)> {
    let dir = to_local(path).ok()?;
    crate::platform::disk_space(&dir)
}

/// The cancellation switch of one local folder-size walk.
#[derive(Debug, Clone)]
pub struct DirSizeCancel(Arc<AtomicBool>);

impl PartialEq for DirSizeCancel {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Default for DirSizeCancel {
    fn default() -> Self {
        Self::new()
    }
}

impl DirSizeCancel {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    /// The folder changed or was refreshed: stop the walk at its next entry.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// The sum of the regular files under the folder `path` (a full panel path), recursively.
/// Symlinks are skipped (never followed), and unreadable entries are left out instead of
/// failing the walk. `None` when the path is unusable or `cancel` was raised.
pub fn dir_size(path: &[u8], cancel: &DirSizeCancel) -> Option<u64> {
    let root = to_local(path).ok()?;
    let meta = fs::symlink_metadata(&root).ok()?;
    if meta.file_type().is_symlink() {
        return Some(0);
    }
    if !meta.is_dir() {
        return Some(meta.len());
    }
    let mut total: u64 = 0;
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        if cancel.is_cancelled() {
            return None;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            if cancel.is_cancelled() {
                return None;
            }
            let Ok(entry) = entry else {
                continue;
            };
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let file_type = meta.file_type();
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                stack.push(path);
            } else {
                total = total.saturating_add(meta.len());
            }
        }
    }
    Some(total)
}

/// The entries of the folder `path` (a full panel path), unsorted. A link has the `is_dir`, `size` and
/// `mtime` of its target: it opens like the target. `stamp` writes a
/// modification time (seconds since 1970) as local `YYYY-MM-DD HH:MM`, like the remote listing.
pub fn list_dir(path: &[u8], stamp: &dyn Fn(i64) -> String) -> Result<Vec<RemoteEntry>, String> {
    if cfg!(windows) && path == b"/" {
        return Ok(drives());
    }
    let dir = to_local(path)?;
    let error = |e: std::io::Error| format!("Cannot open \"{}\": {e}", dir.display());
    let mut out = Vec::new();
    for item in fs::read_dir(&dir).map_err(error)? {
        let item = item.map_err(error)?;
        out.push(row(&item.path(), &item.file_name(), stamp));
    }
    Ok(out)
}

/// An entry whose details cannot be read still gets its row.
fn row(path: &Path, name: &OsStr, stamp: &dyn Fn(i64) -> String) -> RemoteEntry {
    let own = path.symlink_metadata().ok();
    let is_link = own.as_ref().is_some_and(Metadata::is_symlink);
    let target = if is_link { path.metadata().ok() } else { None };
    let shown = target.as_ref().or(own.as_ref());
    let is_dir = shown.is_some_and(Metadata::is_dir);
    let mtime = shown
        .and_then(|m| m.modified().ok())
        .map(|t| match t.duration_since(UNIX_EPOCH) {
            Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
            Err(e) => -i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX),
        });
    let link_target = if is_link {
        fs::read_link(path).map_or_else(
            |_| Vec::new(),
            |t| t.as_os_str().as_encoded_bytes().to_vec(),
        )
    } else {
        Vec::new()
    };
    RemoteEntry {
        hidden: is_hidden(name, own.as_ref()),
        name: name.as_encoded_bytes().to_vec(),
        is_dir,
        is_link,
        size: shown.map_or(0, |m| i64::try_from(m.len()).unwrap_or(i64::MAX)),
        mode: own.as_ref().map(mode_text).unwrap_or_default(),
        mtime: mtime.map(stamp).unwrap_or_default(),
        link_target,
        owner: String::new(),
    }
}

#[cfg(unix)]
fn is_hidden(name: &OsStr, _meta: Option<&Metadata>) -> bool {
    name.as_encoded_bytes().starts_with(b".")
}

#[cfg(windows)]
fn is_hidden(_name: &OsStr, meta: Option<&Metadata>) -> bool {
    use std::os::windows::fs::MetadataExt as _;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    meta.is_some_and(|m| m.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0)
}

/// `-rwxr-x---`, as `ls -l` writes it.
#[cfg(unix)]
fn mode_text(meta: &Metadata) -> String {
    use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _};
    let t = meta.file_type();
    let kind = match () {
        () if t.is_symlink() => 'l',
        () if t.is_dir() => 'd',
        () if t.is_fifo() => 'p',
        () if t.is_socket() => 's',
        () if t.is_block_device() => 'b',
        () if t.is_char_device() => 'c',
        () => '-',
    };
    let mode = meta.mode();
    let mut out = String::from(kind);
    for (shift, special, set, unset) in [
        (6, 0o4000, 's', 'S'),
        (3, 0o2000, 's', 'S'),
        (0, 0o1000, 't', 'T'),
    ] {
        let bits = mode >> shift;
        out.push(if bits & 4 != 0 { 'r' } else { '-' });
        out.push(if bits & 2 != 0 { 'w' } else { '-' });
        out.push(match (mode & special != 0, bits & 1 != 0) {
            (true, true) => set,
            (true, false) => unset,
            (false, true) => 'x',
            (false, false) => '-',
        });
    }
    out
}

/// Windows has no such modes: what [`super::windows`] shows for a Windows host.
#[cfg(windows)]
fn mode_text(meta: &Metadata) -> String {
    let text = if meta.is_symlink() {
        "lrwxrwxrwx"
    } else if meta.is_dir() {
        "drwxr-xr-x"
    } else if meta.permissions().readonly() {
        "-r--r--r--"
    } else {
        "-rw-r--r--"
    };
    text.to_owned()
}

/// The drives that answer (Windows).
fn drives() -> Vec<RemoteEntry> {
    (b'A'..=b'Z')
        .filter(|d| Path::new(&format!("{}:\\", char::from(*d))).exists())
        .map(|d| RemoteEntry {
            hidden: false,
            name: vec![d, b':'],
            is_dir: true,
            is_link: false,
            size: 0,
            mode: "drwxr-xr-x".to_owned(),
            mtime: String::new(),
            link_target: Vec::new(),
            owner: String::new(),
        })
        .collect()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn scratch(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("tg-local-dir-size-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).expect("scratch");
        d
    }

    #[test]
    fn dir_size_sums_files_and_skips_symlinks_and_unreadable_dirs() {
        let root = scratch("walk");
        fs::write(root.join("a.bin"), [1u8; 3]).expect("a");
        fs::create_dir_all(root.join("sub")).expect("sub");
        fs::write(root.join("sub/b.bin"), [2u8; 4]).expect("b");
        let outside = scratch("outside");
        fs::write(outside.join("big.bin"), [3u8; 100]).expect("big");
        symlink(root.join("sub"), root.join("link-dir")).expect("link dir");
        symlink(outside.join("big.bin"), root.join("link-file")).expect("link file");
        let denied = root.join("denied");
        fs::create_dir_all(&denied).expect("denied");
        fs::write(denied.join("hidden.bin"), [4u8; 11]).expect("hidden");
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).expect("chmod");
        let denied_readable = fs::read_dir(&denied).is_ok();

        let cancel = DirSizeCancel::new();
        let panel = from_local(&root);
        let expected = 3 + 4 + if denied_readable { 11 } else { 0 };
        assert_eq!(dir_size(&panel, &cancel), Some(expected));

        cancel.cancel();
        assert_eq!(dir_size(&panel, &cancel), None);

        let _ = fs::set_permissions(&denied, fs::Permissions::from_mode(0o700));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }
}
