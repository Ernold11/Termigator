//! Copying and moving files on this computer, for the two-pane Files (off the window's thread).
//!
//! What protects the user's files:
//! - a file is written under a temporary name next to its place and takes the place only when it is
//!   complete; stopping half-way removes the temporary file and leaves what was there;
//! - a source is deleted only after its whole item (a folder with everything in it) was copied, and
//!   only what was copied and did not change since. An error, a cancel or a skipped name keeps it;
//! - a file takes its place only while the place is as it was when the copy began, and a file that
//!   changed after the user agreed to replace it is not replaced ([`put`], [`Job::asked`]);
//! - links are copied as links, never entered; pipes, sockets and devices are left alone;
//! - existing folders are merged, nothing in the target is deleted.
//!
//! shortcut: extended attributes, ACLs and owners are not copied, when someone needs a full backup.
//! shortcut: on FAT the time of a change is the copied file's own time, so [`Job::asked`] does not see
//! a file an earlier job put there, when such a disk is worth a list of the queue's targets.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, FileTimes, Metadata, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use crate::platform;
use crate::proc::transfer::Event;
use crate::remote::listing::{display_name, human_size};

/// How much is copied between two looks at the cancel flag.
const CHUNK: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Copy,
    Move,
}

/// What happens to a file whose name exists in the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Existing {
    /// Nobody was asked, because nothing was there: a file that came meanwhile (also from an
    /// earlier job of the queue) stops the job.
    Refuse,
    Overwrite,
    Skip,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub operation: Operation,
    pub sources: Vec<PathBuf>,
    /// The folder they go into; it exists.
    pub target: PathBuf,
    /// For one source: the name it takes in `target` instead of its own (copy under a new
    /// name). `None` keeps the source's name.
    pub rename: Option<OsString>,
    pub existing: Existing,
    /// When the user was asked about existing names; what changed since is not replaced.
    pub asked: SystemTime,
}

/// What is worth telling after a job that ran to its end.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    /// Files and links that are in the target now.
    pub done: usize,
    pub skipped: usize,
    /// Not copied, or copied but the source kept: one sentence each.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    Cancelled,
    Failed(String),
}

/// Names of the job that exist in its target, for the Overwrite / Skip question.
pub fn clashes(job: &Job) -> Vec<String> {
    let mut out = Vec::new();
    for source in &job.sources {
        let name = match (&job.rename, source.file_name()) {
            (Some(name), _) => name.clone(),
            (None, Some(name)) => name.to_os_string(),
            (None, None) => continue,
        };
        if job.target.join(&name).symlink_metadata().is_ok() {
            out.push(name.to_string_lossy().into_owned());
        }
    }
    out
}

/// Runs the job; blocks. `progress(done, total)` in bytes, `cancelled` is asked between chunks.
/// An impossible job is refused before anything is written. After an error or a cancel the items
/// finished so far stay finished.
pub fn run(
    job: &Job,
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Report, Stop> {
    run_with(job, cancelled, progress, &rename_new)
}

/// [`run`] as a job of the transfer queue ([`crate::proc::transfer::start_in_process`]): at most
/// ten progress events a second. A job that left something out ends as failed and says what.
pub fn transfer(
    job: &Job,
    cancelled: &dyn Fn() -> bool,
    report: &mut dyn FnMut(Event),
) -> Result<(), String> {
    let start = Instant::now();
    let mut told: Option<Instant> = None;
    let size = |n: u64| human_size(i64::try_from(n).unwrap_or(i64::MAX));
    let mut progress = |done: u64, total: u64| {
        if told.is_some_and(|t| t.elapsed() < Duration::from_millis(100)) {
            return;
        }
        told = Some(Instant::now());
        let ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let percent = done.saturating_mul(100).checked_div(total).unwrap_or(0);
        report(Event::Progress {
            percent: u8::try_from(percent).unwrap_or(100),
            size: size(done),
            speed: format!("{}/s", size(done.saturating_mul(1000) / ms.max(1))),
            eta: String::new(),
        });
    };
    match run(job, cancelled, &mut progress) {
        Ok(r) if r.notes.is_empty() => Ok(()),
        Ok(r) => Err(r.notes.join("\n")),
        Err(Stop::Cancelled) => Err("cancelled".to_owned()),
        Err(Stop::Failed(text)) => Err(text),
    }
}

/// [`run`] with the rename that moves an item in one step (a test makes it fail as between disks).
fn run_with(
    job: &Job,
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u64, u64),
    rename: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> Result<Report, Stop> {
    if job.rename.is_some() && job.sources.len() != 1 {
        return Err(Stop::Failed(
            "Copying under a new name takes one item.".to_owned(),
        ));
    }
    let mut items = Vec::new();
    let mut total = 0;
    let mut names = HashSet::new();
    for source in &job.sources {
        let target = check(source, &job.target, job.rename.as_deref())?;
        if !names.insert(target.clone()) {
            return Err(twice(&target));
        }
        items.push((source, target));
        total += size_of(source, cancelled)?;
    }
    let mut run = Run {
        existing: job.existing,
        asked: job.asked,
        durable: job.operation == Operation::Move,
        cancelled,
        progress,
        done: 0,
        total,
        report: Report::default(),
        copied: Vec::new(),
        folders: Vec::new(),
        written: HashMap::new(),
    };
    for (source, target) in items {
        if (run.cancelled)() {
            return Err(Stop::Cancelled);
        }
        if job.operation == Operation::Move && target.symlink_metadata().is_err() {
            // Anything but "another disk" comes back with its own text from the copy below.
            let size = size_of(source, cancelled)?;
            let moved = {
                let _one = one_at_a_time();
                target.symlink_metadata().is_err() && rename(source, &target).is_ok()
            };
            if moved {
                run.written.insert(folded(&target), target);
                run.report.done += 1;
                run.advance(size);
                continue;
            }
        }
        // A copy that skips leaves an existing folder alone as a whole, like Files and the host
        // routes; a move still merges (what is skipped stays at the source).
        if job.existing == Existing::Skip
            && job.operation == Operation::Copy
            && source.symlink_metadata().is_ok_and(|m| m.is_dir())
            && target.symlink_metadata().is_ok_and(|m| m.is_dir())
        {
            run.report.skipped += 1;
            continue;
        }
        run.item(source, &target)?;
        if job.operation == Operation::Move {
            sync_folder(&job.target).map_err(|e| failed(&job.target, &e))?;
            run.delete_copied();
        }
        run.copied.clear();
        run.folders.clear();
    }
    Ok(run.report)
}

/// Where `source` goes, or why it cannot.
fn check(source: &Path, folder: &Path, rename: Option<&OsStr>) -> Result<PathBuf, Stop> {
    let refuse = |why: String| Err(Stop::Failed(why));
    let Some(source_name) = source.file_name() else {
        return refuse(format!("{} cannot be copied.", source.display()));
    };
    let name = match rename {
        Some(name) => {
            valid_target_name(name)?;
            name
        }
        None => source_name,
    };
    let meta = source.symlink_metadata().map_err(|e| failed(source, &e))?;
    let target = folder.join(name);
    // The real places, so that a way through a link is seen too. The source's own last step is
    // not followed: a link is copied as a link.
    let parent = source.parent().unwrap_or(Path::new(""));
    let real_source = fs::canonicalize(if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    })
    .map_err(|e| failed(source, &e))?
    .join(source_name);
    let real_folder = fs::canonicalize(folder).map_err(|e| failed(folder, &e))?;
    if !real_folder.is_dir() {
        return refuse(format!("{} is not a folder.", folder.display()));
    }
    let shown = name.to_string_lossy();
    if meta.is_dir() {
        // Canonical as a whole: on a disk that ignores case the last name may be written otherwise.
        let real = fs::canonicalize(source).map_err(|e| failed(source, &e))?;
        if real_folder.starts_with(&real) {
            return refuse(format!("\"{shown}\" cannot go into itself."));
        }
    }
    if real_folder.join(name) == real_source || same_file(source, &target) {
        return refuse(format!("\"{shown}\" is already there."));
    }
    Ok(target)
}

/// A target name for [`check`]: plain, with no placeholder or separator.
fn valid_target_name(name: &OsStr) -> Result<(), Stop> {
    let bytes = platform::os_str_bytes(name);
    let bytes = bytes.as_ref();
    if bytes.is_empty() {
        return Err(Stop::Failed("The name is empty.".to_owned()));
    }
    if bytes == b"." || bytes == b".." {
        return Err(Stop::Failed(format!(
            "\"{}\" is not a usable name.",
            display_name(bytes)
        )));
    }
    if bytes.iter().any(|b| matches!(b, b'/' | b'\\' | 0)) {
        return Err(Stop::Failed("A name cannot contain / or \\.".to_owned()));
    }
    // On Windows `C:x` replaces the whole folder in `join` and `a:b` writes an alternate data stream.
    if cfg!(windows) && bytes.contains(&b':') {
        return Err(Stop::Failed("A name cannot contain :".to_owned()));
    }
    Ok(())
}

/// Two names of one file on the disk (also hard links: renaming one onto the other does nothing).
#[cfg(unix)]
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (a.symlink_metadata(), b.symlink_metadata()) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_file(a: &Path, b: &Path) -> bool {
    let real = |p: &Path| {
        p.symlink_metadata()
            .ok()
            .filter(|m| !m.is_symlink())
            .and_then(|_| fs::canonicalize(p).ok())
    };
    matches!((real(a), real(b)), (Some(a), Some(b)) if a == b)
}

/// The bytes of the files in `path`. What cannot be read counts as nothing; the copy says why.
fn size_of(path: &Path, cancelled: &dyn Fn() -> bool) -> Result<u64, Stop> {
    if cancelled() {
        return Err(Stop::Cancelled);
    }
    let Ok(meta) = path.symlink_metadata() else {
        return Ok(0);
    };
    if !meta.is_dir() {
        return Ok(if meta.is_file() { meta.len() } else { 0 });
    }
    let mut sum = 0;
    for entry in fs::read_dir(path).into_iter().flatten().flatten() {
        sum += size_of(&entry.path(), cancelled)?;
    }
    Ok(sum)
}

fn twice(target: &Path) -> Stop {
    Stop::Failed(format!(
        "Two of the files would both become {}.",
        target.display()
    ))
}

fn moved_on(target: &Path) -> Stop {
    Stop::Failed(format!(
        "{} changed meanwhile; it was not replaced.",
        target.display()
    ))
}

fn failed(path: &Path, e: &io::Error) -> Stop {
    Stop::Failed(format!("{}: {e}", path.display()))
}

/// Was the file not written to, nor another put in its place, between the two looks?
fn unchanged(before: &Metadata, now: &Metadata) -> bool {
    let same = before.len() == now.len()
        && before.modified().ok() == now.modified().ok()
        && before.file_type() == now.file_type();
    #[cfg(unix)]
    let same = same && {
        use std::os::unix::fs::MetadataExt;
        // Deleting one of several hard links changes the time of the others, not their number.
        changed(before) == changed(now)
            || (before.nlink() > 1 && (before.dev(), before.ino()) == (now.dev(), now.ino()))
    };
    same
}

/// When the entry last changed in any way; unlike the time of the content no copy sets it back.
#[cfg(unix)]
fn changed(meta: &Metadata) -> Option<SystemTime> {
    use std::os::unix::fs::MetadataExt;
    let (s, ns) = (meta.ctime(), meta.ctime_nsec());
    SystemTime::UNIX_EPOCH.checked_add(Duration::new(s.try_into().ok()?, ns.try_into().ok()?))
}

#[cfg(not(unix))]
fn changed(meta: &Metadata) -> Option<SystemTime> {
    meta.modified().ok().max(meta.created().ok())
}

/// Held from the last look at a target to the rename onto it: jobs run side by side.
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static PLACE: Mutex<()> = Mutex::new(());
    PLACE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A rename that never replaces, where the system has one; elsewhere the caller looked just before.
fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        use rustix::io::Errno;
        match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
            // This file system does not know the flag.
            Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {}
            done => return done.map_err(io::Error::from),
        }
    }
    fs::rename(from, to)
}

/// The names in a folder are on the disk before the sources go.
#[cfg(unix)]
fn sync_folder(folder: &Path) -> io::Result<()> {
    match File::open(folder)?.sync_all() {
        // Some network file systems sync no folders.
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported
            ) =>
        {
            Ok(())
        }
        done => done,
    }
}

#[cfg(not(unix))]
fn sync_folder(_folder: &Path) -> io::Result<()> {
    Ok(())
}

/// One key for the names that are one on a disk that ignores case.
fn folded(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

struct Run<'a> {
    existing: Existing,
    asked: SystemTime,
    /// The copy has to be on the disk before its source goes.
    durable: bool,
    cancelled: &'a dyn Fn() -> bool,
    progress: &'a mut dyn FnMut(u64, u64),
    done: u64,
    total: u64,
    report: Report,
    /// The current item's copied files and links, as they were when the copy began.
    copied: Vec<(PathBuf, Metadata)>,
    /// The current item's folders, the inner ones first.
    folders: Vec<PathBuf>,
    /// What this job made, by [`folded`] name: `A` and `a` are one on some disks, and the second
    /// must not replace the first, whose source may be gone.
    written: HashMap<String, PathBuf>,
}

impl Run<'_> {
    fn advance(&mut self, bytes: u64) {
        self.done += bytes;
        // A file that grew meanwhile must not show more than all.
        self.total = self.total.max(self.done);
        (self.progress)(self.done, self.total);
    }

    fn item(&mut self, source: &Path, target: &Path) -> Result<(), Stop> {
        if (self.cancelled)() {
            return Err(Stop::Cancelled);
        }
        let meta = source.symlink_metadata().map_err(|e| failed(source, &e))?;
        let there = target.symlink_metadata().ok();
        if let (Some(t), Some(own)) = (&there, self.written.get(&folded(target)))
            && own.symlink_metadata().is_ok_and(|o| unchanged(&o, t))
        {
            return Err(twice(target));
        }
        if meta.is_dir() {
            return self.folder(source, &meta, target, there.as_ref());
        }
        if !meta.is_file() && !meta.is_symlink() {
            self.report
                .notes
                .push(format!("{} is not a file: left out.", source.display()));
            return Ok(());
        }
        if there.as_ref().is_some_and(Metadata::is_dir) {
            return Err(Stop::Failed(format!(
                "{} is a folder; a file cannot replace it.",
                target.display()
            )));
        }
        if there.is_some() && self.existing == Existing::Refuse {
            return Err(Stop::Failed(format!(
                "{} exists now; nothing was replaced.",
                target.display()
            )));
        }
        if there.is_some() && self.existing == Existing::Skip {
            self.report.skipped += 1;
            self.advance(if meta.is_file() { meta.len() } else { 0 });
            return Ok(());
        }
        if let Some(t) = &there
            && changed(t).is_none_or(|t| t > self.asked)
        {
            return Err(moved_on(target));
        }
        if meta.is_symlink() {
            let temporary = Temporary::link(source, target).map_err(|e| failed(source, &e))?;
            temporary.put(target, there.as_ref())?;
        } else {
            self.file(source, &meta, target, there.as_ref())?;
        }
        self.written.insert(folded(target), target.to_owned());
        self.copied.push((source.to_owned(), meta));
        self.report.done += 1;
        Ok(())
    }

    fn folder(
        &mut self,
        source: &Path,
        meta: &Metadata,
        target: &Path,
        there: Option<&Metadata>,
    ) -> Result<(), Stop> {
        let new = match there {
            None => {
                fs::create_dir(target).map_err(|e| failed(target, &e))?;
                self.written.insert(folded(target), target.to_owned());
                true
            }
            Some(t) if t.is_dir() => {
                if self.durable {
                    // Only to see that it is not the same folder by another way.
                    let name = "probe";
                    Temporary::file(&source.join(name), &target.join(name))
                        .map_err(|e| failed(target, &e))?;
                }
                false
            }
            // Also a link to a folder: what is behind it is another place.
            Some(_) => {
                return Err(Stop::Failed(format!(
                    "{} is not a folder; a folder cannot replace it.",
                    target.display()
                )));
            }
        };
        for entry in fs::read_dir(source).map_err(|e| failed(source, &e))? {
            let entry = entry.map_err(|e| failed(source, &e))?;
            self.item(&entry.path(), &target.join(entry.file_name()))?;
        }
        if new {
            // Last: a read-only folder takes no files, and every file changes the time.
            finish_folder(target, meta).map_err(|e| failed(target, &e))?;
        }
        if self.durable {
            sync_folder(target).map_err(|e| failed(target, &e))?;
        }
        self.folders.push(source.to_owned());
        Ok(())
    }

    fn file(
        &mut self,
        source: &Path,
        meta: &Metadata,
        target: &Path,
        there: Option<&Metadata>,
    ) -> Result<(), Stop> {
        let from = File::open(source).map_err(|e| failed(source, &e))?;
        let (temporary, mut to) =
            Temporary::file(source, target).map_err(|e| failed(target, &e))?;
        let mut copied = 0;
        loop {
            if (self.cancelled)() {
                return Err(Stop::Cancelled);
            }
            let n = io::copy(&mut (&from).take(CHUNK), &mut to).map_err(|e| failed(target, &e))?;
            if n == 0 {
                break;
            }
            copied += n;
            self.advance(n);
        }
        if copied < meta.len() {
            return Err(Stop::Failed(format!(
                "{} became shorter while it was copied.",
                source.display()
            )));
        }
        let finish = || -> io::Result<()> {
            let mut times = FileTimes::new();
            if let Ok(t) = meta.modified() {
                times = times.set_modified(t);
            }
            to.set_times(times)?;
            to.set_permissions(permissions(meta))?;
            if self.durable {
                to.sync_all()?;
            }
            Ok(())
        };
        finish().map_err(|e| failed(target, &e))?;
        drop(to); // Windows renames no open file
        temporary.put(target, there)
    }

    /// The sources of the item just copied go. Not cancellable and never an error of the job: the
    /// copies are complete, what stays is told.
    fn delete_copied(&mut self) {
        let mut kept = Vec::new();
        for (path, before) in &self.copied {
            match path.symlink_metadata() {
                Ok(now) if unchanged(before, &now) => {
                    if let Err(e) = fs::remove_file(path) {
                        kept.push(format!("{}: copied, but not deleted: {e}", path.display()));
                    }
                }
                Ok(_) => kept.push(format!(
                    "{} changed while it was copied: the original is kept.",
                    path.display()
                )),
                Err(_) => {} // gone by itself
            }
        }
        for folder in &self.folders {
            // Only an empty one goes: skipped, kept and new files hold theirs.
            let _ = fs::remove_dir(folder);
        }
        self.report.notes.append(&mut kept);
    }
}

/// The rights of a copy: without set-user-ID and the like, the copy is the user's own file.
#[cfg(unix)]
fn permissions(meta: &Metadata) -> fs::Permissions {
    use std::os::unix::fs::PermissionsExt;
    fs::Permissions::from_mode(meta.permissions().mode() & 0o777)
}

#[cfg(not(unix))]
fn permissions(meta: &Metadata) -> fs::Permissions {
    meta.permissions()
}

#[cfg(unix)]
fn finish_folder(target: &Path, meta: &Metadata) -> io::Result<()> {
    let folder = File::open(target)?;
    if let Ok(t) = meta.modified() {
        folder.set_times(FileTimes::new().set_modified(t))?;
    }
    folder.set_permissions(permissions(meta))
}

/// Windows opens no folder as a file; its time stays the time of the copy.
#[cfg(not(unix))]
fn finish_folder(_target: &Path, _meta: &Metadata) -> io::Result<()> {
    Ok(())
}

/// A file being written beside its place; removed unless it was [`Temporary::put`] there.
struct Temporary(Option<PathBuf>);

impl Temporary {
    fn file(source: &Path, target: &Path) -> io::Result<(Self, File)> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        Self::make(source, target, |p| options.open(p))
    }

    fn link(source: &Path, target: &Path) -> io::Result<Self> {
        let to = fs::read_link(source)?;
        Self::make(source, target, |p| symlink(source, &to, p)).map(|(t, ())| t)
    }

    /// `create` on a free name; it must refuse an existing one. Seen beside the source too, the two
    /// folders are one (two mounts, a share of this computer): replacing would replace the source.
    fn make<T>(
        source: &Path,
        target: &Path,
        create: impl Fn(&Path) -> io::Result<T>,
    ) -> io::Result<(Self, T)> {
        static N: AtomicU64 = AtomicU64::new(0);
        loop {
            let n = N.fetch_add(1, Ordering::Relaxed);
            let path =
                target.with_file_name(format!(".termigator-{}-{n}.part", std::process::id()));
            match create(&path) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
                Ok(made) => {
                    let beside = path.file_name().map(|n| source.with_file_name(n));
                    let temporary = Self(Some(path));
                    // The source's own folder seen beside the target's means the same place
                    // through another path only when both carry the same name: writing the
                    // target would replace the source. A copy to another name in that folder
                    // is fine.
                    if source.file_name() == target.file_name()
                        && beside.is_some_and(|b| b.symlink_metadata().is_ok())
                    {
                        return Err(io::Error::other("it is already there"));
                    }
                    return Ok((temporary, made));
                }
            }
        }
    }

    /// Takes the place, if it is as it was when the copy began (`there`).
    fn put(mut self, target: &Path, there: Option<&Metadata>) -> Result<(), Stop> {
        let Some(path) = &self.0 else { return Ok(()) };
        let _one = one_at_a_time();
        match (there, target.symlink_metadata().ok()) {
            (None, None) => rename_new(path, target),
            (Some(then), Some(now)) if unchanged(then, &now) => fs::rename(path, target),
            _ => return Err(moved_on(target)),
        }
        .map_err(|e| failed(target, &e))?;
        self.0 = None;
        Ok(())
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(unix)]
fn symlink(_source: &Path, to: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(to, at)
}

#[cfg(windows)]
fn symlink(source: &Path, to: &Path, at: &Path) -> io::Result<()> {
    use std::os::windows::fs::{FileTypeExt, symlink_dir, symlink_file};
    if source.symlink_metadata()?.file_type().is_symlink_dir() {
        symlink_dir(to, at)
    } else {
        symlink_file(to, at)
    }
}

#[cfg(test)]
mod tests;
