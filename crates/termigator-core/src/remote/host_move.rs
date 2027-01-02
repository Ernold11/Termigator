//! Moving one item between this computer and a host (Commander C2.3): scp copies it, then the
//! original is deleted only when it provably did not change. The rules (COMMANDER_PLAN.md 3.2):
//!
//! 1. The original goes only after its copy succeeded; a failure, a cancel or a closed window
//!    leave it.
//! 2. Its tree is read before and after the copy ([`scan_local`] on this computer, `find` on the
//!    host); any difference means someone wrote to it, and it stays.
//! 3. Links and special files are not compared by those trees, so they are looked for apart:
//!    with any of them the copy is made and the original stays.
//! 4. A tree that cannot be read (Windows host, no GNU `find`) keeps the original too.
//! 5. A retried or resumed move is a copy: [`crate::remote::transfers::retried`] and `resumed`
//!    build a job without [`MoveSource`].
//! 6. The host deletes only through [`RemoteOps::delete_many_argv`].
//! 7. Names in the tree that differ only by case may have become one file at the target (Windows,
//!    macOS, vfat: the target's disk cannot be asked), so such an original always stays.
//! 8. The copy of a download (also a relay's, on this computer) must hold every file and folder
//!    of the original's tree, with the same sizes.
//!
//! shortcut: the trees compare whole-second mtimes and sizes, so a rewrite of the same size within
//! the same second is not seen; compare full-precision mtimes (or hashes) if that ever matters.
//!
//! Known limits: a write between the second check and the deletion is lost; a host that is this
//! machine (or shares the folder) with source = destination is not detected.
//!
//! When the original stays the job still ends `Done` (the copy is whole) with an
//! [`Event::Note`] saying why.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use crate::proc::transfer::{Event, TransferHandle};
use crate::remote::listing::{Argv, RemoteOps, quote_bytes};
use crate::remote::local_ops;
use crate::remote::sync::{
    Node, SYNC_MARKER, Tree, mtime_of, parse_float, parse_int_bytes, scan_local,
};
use crate::remote::transfers::written_path;

/// The original of a move and how to check and delete it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveSource {
    /// An upload: the item on this computer.
    Local(PathBuf),
    /// A download: the command printing the item's tree on the host (`Err`: the host cannot be
    /// checked, rule 4), the one deleting it, and what scp downloads where (rule 8).
    Remote {
        check: Result<Argv, String>,
        delete: Argv,
        path: Vec<u8>,
        local: PathBuf,
    },
}

/// What a check saw: the tree (files and folders) and whether anything else was in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub tree: Tree,
    pub odd: bool,
}

/// Whether scp copies exactly these paths, so the move checks and deletes what was copied: scp
/// trims spaces at the ends and expands `~`, and a fish login shell reads a `\\` in the host's
/// delete differently from scp (a download only).
pub fn movable(local: &Path, remote: &[u8], upload: bool) -> bool {
    let exact = |p: &str| crate::config::model::strip_space(p) == p && !p.starts_with('~');
    local.to_str().is_some_and(exact)
        && std::str::from_utf8(remote).is_ok_and(exact)
        && (upload || !remote.contains(&b'\\'))
}

/// The source of a download of `path` from the host `ops` talks to, to `local`.
pub fn remote_source(ops: &RemoteOps<'_>, path: &[u8], local: &Path) -> Result<MoveSource, String> {
    let delete = ops.delete_many_argv(&[path])?;
    let check = if ops.windows() {
        Err("folders on Windows hosts cannot be checked yet.".to_owned())
    } else {
        check_script(path)
            .and_then(|s| ops.exec_argv(&[b"exec sh -c ".as_slice(), &quote_bytes(&s)].concat()))
    };
    Ok(MoveSource::Remote {
        check,
        delete,
        path: path.to_vec(),
        local: local.to_path_buf(),
    })
}

/// The shell script printing `path` and everything under it as `type NUL size NUL mtime NUL
/// path NUL` records after [`SYNC_MARKER`]; links are listed, not followed.
pub fn check_script(path: &[u8]) -> Result<Vec<u8>, String> {
    let trimmed = path.strip_suffix(b"/").unwrap_or(path);
    let (parent, name) = match trimmed.iter().rposition(|b| *b == b'/') {
        Some(0) => (&b"/"[..], &trimmed[1..]),
        Some(i) => (&trimmed[..i], &trimmed[i + 1..]),
        None => (&b"."[..], trimmed),
    };
    if name.is_empty() || name == b"." || name == b".." {
        return Err("This path cannot be moved.".to_owned());
    }
    Ok([
        b"cd -- ".as_slice(),
        &quote_bytes(parent),
        b" || exit 1; find . -maxdepth 0 -printf '' >/dev/null 2>&1 || ",
        b"{ echo 'GNU find is needed on the server' >&2; exit 3; }; echo ",
        SYNC_MARKER.as_bytes(),
        b"; find ",
        &quote_bytes(&[b"./", name].concat()),
        br" -printf '%y\0%s\0%T@\0%p\0'",
    ]
    .concat())
}

/// The output of [`check_script`].
pub fn parse_check(out: &[u8]) -> Result<Snapshot, String> {
    let unreadable = || "its tree on the host could not be read.".to_owned();
    let marker = [SYNC_MARKER.as_bytes(), b"\n"].concat();
    let at = out
        .windows(marker.len())
        .position(|w| w == marker)
        .ok_or_else(unreadable)?;
    let mut snap = Snapshot {
        tree: Tree::new(),
        odd: false,
    };
    let fields: Vec<&[u8]> = out[at + marker.len()..].split(|b| *b == 0).collect();
    let (chunks, tail) = fields.as_chunks::<4>();
    // Whole records end with NUL, so exactly one empty field follows them.
    if tail != [b""] {
        return Err(unreadable());
    }
    for &[kind, size, mtime, path] in chunks {
        if kind != b"f" && kind != b"d" {
            snap.odd = true;
            continue;
        }
        let is_dir = kind == b"d";
        let size = if is_dir {
            Some(0)
        } else {
            parse_int_bytes(size)
        };
        let mtime = parse_float(mtime)
            .filter(|f| f.is_finite())
            .map(|f| f.trunc() as i64);
        let (Some(size), Some(mtime)) = (size, mtime) else {
            return Err(unreadable());
        };
        snap.tree.insert(
            path.to_vec(),
            Node {
                is_dir,
                size,
                mtime,
                mtime_nanos: 0,
            },
        );
    }
    if chunks.is_empty() {
        return Err(unreadable());
    }
    Ok(snap)
}

/// The item at `path` on this computer: a file is the tree's one entry (key `""`), a folder
/// its content; a link or a special file anywhere (the root too) makes it `odd`.
pub fn snapshot_local(path: &Path) -> Result<Snapshot, String> {
    let md = fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut tree = Tree::new();
    let odd = if md.is_dir() {
        tree = scan_local(path);
        has_odd(path)
    } else if md.is_file() {
        let size = i64::try_from(md.len()).unwrap_or(i64::MAX);
        let mtime = mtime_of(&md);
        tree.insert(
            Vec::new(),
            Node {
                is_dir: false,
                size,
                mtime,
                mtime_nanos: 0,
            },
        );
        false
    } else {
        true
    };
    Ok(Snapshot { tree, odd })
}

/// A link, a special file or anything unreadable under `dir` ([`scan_local`] skips them all).
fn has_odd(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return true;
    };
    for entry in entries {
        let Ok(md) = entry.and_then(|e| fs::symlink_metadata(e.path()).map(|m| (e, m))) else {
            return true;
        };
        let (entry, md) = md;
        if md.is_dir() {
            if has_odd(&entry.path()) {
                return true;
            }
        } else if !md.is_file() {
            return true;
        }
    }
    false
}

/// Whether two names of `tree` differ only by case (rule 7).
fn case_twins(tree: &Tree) -> bool {
    let mut seen = HashSet::new();
    !tree
        .keys()
        .all(|k| seen.insert(String::from_utf8_lossy(k).to_lowercase()))
}

/// Whether the download at `copy` holds everything of the host's `tree` (rule 8). More is fine: a
/// folder merges into an existing one.
fn copied_whole(tree: &Tree, copy: &Path) -> bool {
    let Ok(here) = snapshot_local(copy) else {
        return false;
    };
    tree.iter().all(|(key, node)| {
        // `./name` is the item itself, `./name/rest` its content.
        let rest = key.splitn(3, |b| *b == b'/').nth(2).unwrap_or_default();
        if node.is_dir && rest.is_empty() {
            return copy.is_dir();
        }
        here.tree
            .get(rest)
            .is_some_and(|n| n.is_dir == node.is_dir && n.size == node.size)
    })
}

/// Runs a host command, stopping it when the check says so; `Ok` is its standard output, `Err`
/// why it failed.
pub type Exec<'a> = &'a mut dyn FnMut(&Argv, &dyn Fn() -> bool) -> Result<Vec<u8>, String>;

/// Makes the copy, reporting its progress through the callback.
pub type Copy<'a> = &'a mut dyn FnMut(&mut dyn FnMut(Event)) -> Result<(), String>;

fn snapshot(
    source: &MoveSource,
    exec: Exec<'_>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Snapshot, String> {
    match source {
        MoveSource::Local(path) => snapshot_local(path),
        MoveSource::Remote { check, .. } => {
            parse_check(&exec(check.as_ref().map_err(Clone::clone)?, cancelled)?)
        }
    }
}

/// The whole move: `copy` makes the copy, reporting through the callback it gets (its `Err`
/// fails the job and keeps the original),
/// then the original is checked again and deleted. Every reason to keep it is reported as an
/// [`Event::Note`] and the job still succeeds.
pub fn run(
    source: &MoveSource,
    copy: Copy<'_>,
    exec: Exec<'_>,
    cancelled: &dyn Fn() -> bool,
    report: &mut dyn FnMut(Event),
) -> Result<(), String> {
    let before = snapshot(source, exec, cancelled);
    let download = match source {
        MoveSource::Local(_) => None,
        MoveSource::Remote { path, local, .. } => Some(written_path(local, path)),
    };
    copy(report)?;
    if cancelled() {
        return Ok(());
    }
    let mut keep = |why: &str| {
        report(Event::Note {
            message: format!("Copied; the original was kept: {why}"),
        });
        Ok(())
    };
    let before = match before {
        Ok(b) => b,
        Err(e) => return keep(&e),
    };
    if before.odd {
        return keep("it contains links or special files.");
    }
    if case_twins(&before.tree) {
        return keep("it has names differing only by letter case, which may be one file there.");
    }
    match snapshot(source, exec, cancelled) {
        Ok(after) if after == before => {}
        Ok(_) => return keep("it changed during the copy."),
        Err(e) => return keep(&e),
    }
    if download.is_some_and(|copy| !copied_whole(&before.tree, &copy)) {
        return keep("the copy on this computer is not the same as the original.");
    }
    if cancelled() {
        return Ok(());
    }
    let deleted = match source {
        MoveSource::Local(path) => local_ops::delete(std::slice::from_ref(path)),
        // Once begun the deletion is not stopped half-way: a cancel then would say "cancelled"
        // over a half-deleted original.
        MoveSource::Remote { delete, .. } => exec(delete, &|| false).map(drop),
    };
    if deleted.is_ok() && cancelled() {
        report(Event::Note {
            message: "the copy is whole and the original was deleted.".to_owned(),
        });
    } else if let Err(e) = deleted {
        report(Event::Note {
            message: format!("Copied, but the original could not be deleted: {e}"),
        });
    }
    Ok(())
}

/// Waits for an scp started with [`crate::proc::transfer::start`]: its progress goes to
/// `report`, a cancel is passed on, its end becomes the result ([`run`]'s `copy`).
pub fn wait_copy(
    handle: &TransferHandle,
    cancelled: &dyn Fn() -> bool,
    report: &mut dyn FnMut(Event),
) -> Result<(), String> {
    let mut passed_on = false;
    loop {
        if !passed_on && cancelled() {
            handle.cancel();
            passed_on = true;
        }
        match handle.events().recv_timeout(Duration::from_millis(100)) {
            Ok(Event::Done) => return Ok(()),
            Ok(Event::Failed { message }) => return Err(message),
            Ok(Event::Cancelled) => return Err("cancelled".to_owned()),
            Ok(other) => report(other),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err("exit -1".to_owned()),
        }
    }
}

// The tests run the real `find` / `rm` through `sh`.
#[cfg(all(test, unix))]
mod tests;
