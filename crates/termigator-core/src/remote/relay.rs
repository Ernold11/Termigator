//! The private relay folder of a host-to-host transfer (Commander C4.2): a download from the
//! source host and an upload to the target host meet in a folder of its own under this user's
//! cache directory, readable only by the user, and removed however the job ends.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::platform;

static NEXT: AtomicU64 = AtomicU64::new(0);

/// Where the per-job folders live: `<cache_home>/termigator/relay`, or the temporary folder
/// when no cache home is known.
pub fn relay_base() -> PathBuf {
    platform::cache_home()
        .unwrap_or_else(std::env::temp_dir)
        .join("termigator")
        .join("relay")
}

/// Relay jobs that may still have a folder on disk.
static OPEN: Mutex<usize> = Mutex::new(0);
static CLOSED: Condvar = Condvar::new();

/// Counts one relay job until it is dropped, after the job removed its folder.
pub struct Open(());

impl Open {
    #[allow(clippy::new_without_default)] // taking one has an effect
    pub fn new() -> Self {
        *OPEN.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        Self(())
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        *OPEN.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        CLOSED.notify_all();
    }
}

/// Waits until every (cancelled) relay job has removed its folder: the process must not end
/// before, or a private copy of the user's files stays on disk. False when `limit` ran out.
pub fn wait_closed(limit: Duration) -> bool {
    let open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    let (open, _) = CLOSED
        .wait_timeout_while(open, limit, |n| *n > 0)
        .unwrap_or_else(PoisonError::into_inner);
    *open == 0
}

/// A fresh, unique folder path under `base`: the process id, the time in nanoseconds and a
/// process-wide counter make a collision effectively impossible.
pub fn new_relay_dir(base: &Path) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    base.join(format!("{}-{nanos}-{n}", std::process::id()))
}

/// Creates the base folder and then `dir` itself (an existing `dir` is an error, never reused);
/// the folder is made private (0700, on Windows an ACL), so only this user can read the files.
pub fn prepare(dir: &Path) -> Result<(), String> {
    let base = dir
        .parent()
        .ok_or_else(|| format!("{}: no parent folder.", dir.display()))?;
    std::fs::create_dir_all(base).map_err(|e| format!("{}: {e}", base.display()))?;
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut b = std::fs::DirBuilder::new();
        b.mode(0o700); // private from the first moment, no window before a chmod
        b
    };
    #[cfg(not(unix))]
    let builder = std::fs::DirBuilder::new();
    builder
        .create(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    // The Windows side of 0700: the relayed files are for this user only.
    #[cfg(windows)]
    if let Err(e) = crate::platform::set_private_dir(dir) {
        let _ = std::fs::remove_dir(dir);
        return Err(format!("{}: {e}", dir.display()));
    }
    Ok(())
}

/// `remove_dir_all`, and once more after making the folders writable: legacy scp restores a
/// folder's read-only mode, which would otherwise keep the relayed copy behind.
fn remove_tree(dir: &Path) -> io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            make_writable(dir);
            std::fs::remove_dir_all(dir)
        }
        other => other,
    }
}

/// Owner write on `dir` and every folder under it; links are never followed.
fn make_writable(dir: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return;
    };
    if !meta.is_dir() {
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() | 0o700;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    {
        let mut perms = meta.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        let _ = std::fs::set_permissions(dir, perms);
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            make_writable(&entry.path());
        }
    }
}

/// Removes `dir` and everything in it. A folder that is already gone is fine; any other
/// failure comes back as text for the job's note.
pub fn cleanup(dir: &Path) -> Result<(), String> {
    match remove_tree(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("{e}")),
    }
}

/// Removes the folders under `base` whose modification time is older than `max_age` (left
/// behind by an earlier run that ended abruptly). Returns how many were removed.
pub fn sweep_stale(base: &Path, max_age: Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(base) else {
        return 0;
    };
    let now = SystemTime::now();
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let Ok(age) = now.duration_since(modified) else {
            continue;
        };
        if age > max_age && remove_tree(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let d = std::env::temp_dir().join(format!(
                "tg-relay-{name}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).expect("temp dir");
            Self(d)
        }

        fn base(&self) -> PathBuf {
            self.0.join("relay")
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn cleanup_removes_read_only_folders() {
        use std::os::unix::fs::PermissionsExt;
        let d = Dir::new("readonly");
        let dir = new_relay_dir(&d.base());
        prepare(&dir).expect("prepare");
        let inner = dir.join("folder");
        std::fs::create_dir(&inner).expect("inner");
        std::fs::write(inner.join("f"), b"x").expect("file");
        std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o555)).expect("chmod");
        cleanup(&dir).expect("cleanup");
        assert!(!dir.exists());
    }

    #[test]
    fn waiting_ends_when_the_last_job_is_done() {
        assert!(wait_closed(Duration::ZERO));
        let (a, b) = (Open::new(), Open::new());
        assert!(!wait_closed(Duration::from_millis(10)));
        drop(a);
        assert!(!wait_closed(Duration::from_millis(10)));
        std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                drop(b);
            });
            assert!(wait_closed(Duration::from_secs(10)));
        });
    }

    #[test]
    fn new_dirs_are_unique_under_the_base() {
        let d = Dir::new("unique");
        let base = d.base();
        let a = new_relay_dir(&base);
        let b = new_relay_dir(&base);
        assert_ne!(a, b);
        assert_eq!(a.parent(), Some(base.as_path()));
        assert_eq!(b.parent(), Some(base.as_path()));
    }

    #[test]
    fn prepare_creates_a_private_folder_and_refuses_to_reuse_it() {
        let d = Dir::new("prepare");
        let dir = new_relay_dir(&d.base());
        assert!(prepare(&dir).is_ok());
        assert!(dir.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&dir).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }
        let again = prepare(&dir);
        assert!(again.is_err(), "prepare reused an existing folder");
    }

    #[test]
    fn cleanup_removes_the_tree_and_ignores_a_missing_folder() {
        let d = Dir::new("cleanup");
        let dir = new_relay_dir(&d.base());
        prepare(&dir).expect("prepare");
        std::fs::write(dir.join("file"), "data").expect("file");
        assert!(cleanup(&dir).is_ok());
        assert!(!dir.exists());
        assert!(cleanup(&dir).is_ok(), "a missing folder is fine");
        assert!(cleanup(&d.0.join("never-there")).is_ok());
    }

    #[test]
    fn sweep_removes_only_the_old_folders() {
        let d = Dir::new("sweep");
        let base = d.base();
        let old = new_relay_dir(&base);
        let fresh = new_relay_dir(&base);
        prepare(&old).expect("old");
        prepare(&fresh).expect("fresh");
        // Move the old folder's mtime two hours back; the fresh one keeps the current time.
        let mut opts = std::fs::OpenOptions::new();
        #[cfg(windows)]
        {
            // A folder opens on Windows only with FILE_FLAG_BACKUP_SEMANTICS, and set_times needs write.
            use std::os::windows::fs::OpenOptionsExt;
            opts.write(true).custom_flags(0x0200_0000);
        }
        #[cfg(not(windows))]
        opts.read(true);
        let file = opts.open(&old).expect("open dir");
        let earlier = SystemTime::now() - Duration::from_secs(2 * 3600);
        file.set_times(std::fs::FileTimes::new().set_modified(earlier))
            .expect("set mtime");
        drop(file);
        assert_eq!(sweep_stale(&base, Duration::from_secs(3600)), 1);
        assert!(!old.exists());
        assert!(fresh.is_dir(), "a fresh folder stays");
    }
}
