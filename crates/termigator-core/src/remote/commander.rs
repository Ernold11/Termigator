//! Choosing the route of a two-pane Commander operation (C3.1): F5 copies and F6 moves the
//! selected items from the active side into the current folder of the other side. This is a
//! pure function over places, folders, items and the operation: it runs nothing and touches
//! neither the disk nor the network.
//!
//! The rules:
//!
//! 1. Nothing selected is refused.
//! 2. Host to the same host (same `key`) is one [`Route::OnHost`] job; two different hosts
//!    go through this computer as one [`Route::Relay`] step per item (C4.2).
//! 3. Both sides showing the same folder is refused, also when Windows spells it with another
//!    separator or drive letter case, and a folder put inside itself is refused.
//! 4. A name that is empty, `.`, `..`, or contains a slash or NUL is refused (a backslash too on
//!    a Windows path).
//! 5. Computer to computer is one [`Route::OnComputer`] job for [`local_copy`].
//! 6. Computer to host is an upload step per item.
//! 7. Host to computer is a download step per item.
//! 8. A move between computer and host, or a relay between two hosts, is refused whole
//!    unless every step is [`host_move::movable`].
//! 9. Steps keep the order of the selected items.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::platform;
use crate::remote::{host_move, listing, local_copy};

/// A side of the Commander card: this computer or a host (`key` = [`listing::machine_key`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Computer,
    Host { key: String },
}

/// What F5 / F6 does with the selected items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Copy,
    Move,
}

/// One side of the card: its place and the folder it shows (bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Side {
    pub place: Place,
    pub dir: Vec<u8>,
}

/// An item selected in `from.dir`: its name in that folder and whether it is a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub name: Vec<u8>,
    pub is_dir: bool,
}

/// One host step with full source and target paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub source: Vec<u8>,
    pub target: Vec<u8>,
    pub is_dir: bool,
}

/// How the operation is carried out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// Computer to computer: one [`local_copy::Job`] (operation, sources, target = folder).
    OnComputer {
        operation: local_copy::Operation,
        sources: Vec<PathBuf>,
        target: PathBuf,
    },
    /// Computer to host: one scp task per item; `moving` = [`Op::Move`].
    Upload { moving: bool, steps: Vec<Step> },
    /// Host to computer.
    Download { moving: bool, steps: Vec<Step> },
    /// Host to the same host: one `cp` / `mv` of full source paths into the target folder.
    OnHost {
        moving: bool,
        sources: Vec<Vec<u8>>,
        target: Vec<u8>,
    },
    /// Two different hosts: each step downloads from the source host through a private relay
    /// folder on this computer and uploads to the target host.
    Relay { moving: bool, steps: Vec<Step> },
}

/// Plans `op` of `items` from `from` to `to`, or says why it is refused.
pub fn route(from: &Side, to: &Side, op: Op, items: &[Item]) -> Result<Route, String> {
    if items.is_empty() {
        return Err("Nothing is selected.".to_owned());
    }
    // A host side not listed yet has no folder: "" would join to the host's root.
    if [from, to]
        .iter()
        .any(|s| matches!(s.place, Place::Host { .. }) && s.dir.is_empty())
    {
        return Err("The host side has not opened a folder yet.".to_owned());
    }
    let same_place = from.place == to.place;
    let to_norm = normalized(&to.dir);
    if same_place && normalized(&from.dir) == to_norm {
        return Err("Both sides show the same folder.".to_owned());
    }
    let windows_names = windows_path(&from.dir) || windows_path(&to.dir);
    // Names on any route that writes on this computer (download, relay, computer copy) must
    // be safe on every system; an upload keeps the local listing's names as before.
    let strict_names = !matches!(
        (&from.place, &to.place),
        (Place::Computer, Place::Host { .. })
    ) && !(matches!(from.place, Place::Host { .. }) && from.place == to.place);
    let verb = match op {
        Op::Copy => "copied",
        Op::Move => "moved",
    };
    for item in items {
        let ok = if strict_names {
            valid_name(&item.name) && !(windows_names && windows_unsafe(&item.name))
        } else {
            valid_remote_name(&item.name, windows_names)
        };
        if !ok {
            return Err(format!(
                "\"{}\" cannot be {verb}.",
                listing::display_name(&item.name)
            ));
        }
    }
    if same_place {
        for item in items.iter().filter(|item| item.is_dir) {
            let source = listing::remote_join(&from.dir, &item.name);
            if inside(&to_norm, &normalized(&source)) {
                return Err(format!(
                    "\"{}\" cannot go into itself.",
                    listing::display_name(&item.name)
                ));
            }
        }
    }
    match (&from.place, &to.place) {
        (Place::Computer, Place::Computer) => {
            let mut sources = Vec::with_capacity(items.len());
            for item in items {
                let Some(local) = checked_local_path(&from.dir, &item.name) else {
                    return Err(format!(
                        "\"{}\" cannot be {verb}.",
                        listing::display_name(&item.name)
                    ));
                };
                sources.push(local);
            }
            let target = PathBuf::from(platform::os_str_from_bytes(&to.dir));
            let operation = match op {
                Op::Copy => local_copy::Operation::Copy,
                Op::Move => local_copy::Operation::Move,
            };
            Ok(Route::OnComputer {
                operation,
                sources,
                target,
            })
        }
        (Place::Computer, Place::Host { .. }) => {
            let moving = op == Op::Move;
            let mut steps = Vec::with_capacity(items.len());
            for item in items {
                let local = local_path(&from.dir, &item.name);
                let remote = listing::remote_join(&to.dir, &item.name);
                if moving && !host_move::movable(&local, &remote, true) {
                    return Err(not_safe(&item.name));
                }
                steps.push(Step {
                    source: path_bytes(&local),
                    target: remote,
                    is_dir: item.is_dir,
                });
            }
            Ok(Route::Upload { moving, steps })
        }
        (Place::Host { .. }, Place::Computer) => {
            let moving = op == Op::Move;
            let mut steps = Vec::with_capacity(items.len());
            for item in items {
                let Some(local) = checked_local_path(&to.dir, &item.name) else {
                    return Err(format!(
                        "\"{}\" cannot be {verb}.",
                        listing::display_name(&item.name)
                    ));
                };
                let remote = listing::remote_join(&from.dir, &item.name);
                if moving && !host_move::movable(&local, &remote, false) {
                    return Err(not_safe(&item.name));
                }
                steps.push(Step {
                    source: remote,
                    target: path_bytes(&local),
                    is_dir: item.is_dir,
                });
            }
            Ok(Route::Download { moving, steps })
        }
        (Place::Host { key: from_key }, Place::Host { key: to_key }) if from_key == to_key => {
            let sources = items
                .iter()
                .map(|item| listing::remote_join(&from.dir, &item.name))
                .collect();
            Ok(Route::OnHost {
                moving: op == Op::Move,
                sources,
                target: to.dir.clone(),
            })
        }
        (Place::Host { .. }, Place::Host { .. }) => {
            let moving = op == Op::Move;
            let mut steps = Vec::with_capacity(items.len());
            for item in items {
                let source = listing::remote_join(&from.dir, &item.name);
                let target = listing::remote_join(&to.dir, &item.name);
                // The move deletes the original on the source host (a download): the same
                // exact-path check as host -> computer uses, with this computer's relay path
                // standing in for the local target the job will download to.
                if moving && !host_move::movable(Path::new("/relay"), &source, false) {
                    return Err(not_safe(&item.name));
                }
                steps.push(Step {
                    source,
                    target,
                    is_dir: item.is_dir,
                });
            }
            Ok(Route::Relay { moving, steps })
        }
    }
}

/// Where Shift+F5 copies one item in its own folder under a new name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyAs {
    /// This computer: `source` copied into `folder` under `name`.
    Computer {
        source: PathBuf,
        folder: PathBuf,
        name: OsString,
    },
    /// On a host: one `cp -R -p` of `source` to the full `target` path.
    Host { source: Vec<u8>, target: Vec<u8> },
}

/// Plans copying `item` in the folder of `side` under `new_name`, or says why it is refused.
///
/// 1. A host side not listed yet has no folder: refused.
/// 2. The item's name must be a plain name (no placeholder, slash or NUL).
/// 3. `new_name` must be non-empty, not `.` / `..`, and contain no `/`, `\` or NUL.
pub fn copy_as(side: &Side, item: &Item, new_name: &[u8]) -> Result<CopyAs, String> {
    if matches!(side.place, Place::Host { .. }) && side.dir.is_empty() {
        return Err("The host side has not opened a folder yet.".to_owned());
    }
    if !valid_name(&item.name) {
        return Err(format!(
            "\"{}\" cannot be copied.",
            listing::display_name(&item.name)
        ));
    }
    if new_name.is_empty() {
        return Err("The name is empty.".to_owned());
    }
    if new_name == b"." || new_name == b".." {
        return Err(format!(
            "\"{}\" is not a usable name.",
            listing::display_name(new_name)
        ));
    }
    if new_name
        .iter()
        .any(|b| *b == b'/' || *b == b'\\' || *b == 0)
    {
        return Err("A name cannot contain / or \\.".to_owned());
    }
    match &side.place {
        Place::Computer => {
            let source = checked_local_path(&side.dir, &item.name).ok_or_else(|| {
                format!(
                    "\"{}\" cannot be copied.",
                    listing::display_name(&item.name)
                )
            })?;
            Ok(CopyAs::Computer {
                source,
                folder: PathBuf::from(platform::os_str_from_bytes(&side.dir)),
                name: platform::os_str_from_bytes(new_name),
            })
        }
        Place::Host { .. } => Ok(CopyAs::Host {
            source: listing::remote_join(&side.dir, &item.name),
            target: listing::remote_join(&side.dir, new_name),
        }),
    }
}

/// A name safe for a path written on this computer: no empty, placeholder, `/`, `\` or control
/// bytes; on Windows also nothing [`windows_unsafe`].
pub fn valid_name(name: &[u8]) -> bool {
    !name.is_empty()
        && name != b"."
        && name != b".."
        && !name
            .iter()
            .any(|b| matches!(*b, b'/' | b'\\' | 0..=0x1f | 0x7f))
        && !(cfg!(windows) && windows_unsafe(name))
}

/// A stream separator, or an ending Windows silently drops.
fn windows_unsafe(name: &[u8]) -> bool {
    name.contains(&b':') || matches!(name.last(), Some(b'.' | b' '))
}

/// The previous rule, kept for a local listing uploaded to a host and for same-host copies.
fn valid_remote_name(name: &[u8], windows: bool) -> bool {
    !name.is_empty()
        && name != b"."
        && name != b".."
        && !name
            .iter()
            .any(|b| *b == b'/' || *b == 0 || (windows && *b == b'\\'))
}

/// Whether `dir` is a Windows path in the local shown form (`C:\dir`, `\\srv\share`) or the
/// host panel form (`/C:/dir`, `//srv/share`).
fn windows_path(dir: &[u8]) -> bool {
    let drive = |p: &[u8]| {
        matches!(p, [d, b':', rest @ ..]
            if d.is_ascii_alphabetic() && matches!(rest.first(), None | Some(b'/' | b'\\')))
    };
    drive(dir) || matches!(dir, [b'/', rest @ ..] if drive(rest)) || unc_path(dir)
}

/// A Windows network path: `\\server\share` or the panel form `//server/share` (not `///`).
fn unc_path(dir: &[u8]) -> bool {
    (dir.starts_with(b"\\\\") || dir.starts_with(b"//"))
        && dir.get(2).is_some_and(|b| *b != b'/' && *b != b'\\')
}

/// Whether `path` is `folder` itself or lies below it.
fn inside(path: &[u8], folder: &[u8]) -> bool {
    path == folder
        || (path.len() > folder.len()
            && path.starts_with(folder)
            && path.get(folder.len()) == Some(&b'/'))
}

/// The folder in one spelling for comparison: trailing slashes ignored; `/` stays `/`; a
/// Windows path has `\` as `/`, repeated separators folded and its drive letter lower-cased.
fn normalized(dir: &[u8]) -> Vec<u8> {
    if !windows_path(dir) {
        let trimmed = match dir.iter().rposition(|b| *b != b'/') {
            Some(i) => &dir[..=i],
            None => &dir[..0],
        };
        if trimmed.is_empty() && dir.first() == Some(&b'/') {
            return b"/".to_vec();
        }
        return trimmed.to_vec();
    }
    let unc = unc_path(dir);
    let mut out = Vec::with_capacity(dir.len());
    let mut prev_slash = false;
    if unc {
        out.extend_from_slice(b"//");
        prev_slash = true;
    }
    let rest = if unc { &dir[2..] } else { dir };
    for &b in rest {
        let c = if b == b'\\' { b'/' } else { b };
        if c == b'/' {
            if prev_slash {
                continue;
            }
            prev_slash = true;
        } else {
            prev_slash = false;
        }
        out.push(c);
    }
    let keep = if unc { 2 } else { 1 };
    while out.len() > keep && out.last() == Some(&b'/') {
        out.pop();
    }
    let at = usize::from(out.starts_with(b"/"));
    if out.len() > at + 1 && out[at].is_ascii_alphabetic() && out.get(at + 1) == Some(&b':') {
        out[at] = out[at].to_ascii_lowercase();
    }
    out
}

/// `dir/name` on this computer.
fn local_path(dir: &[u8], name: &[u8]) -> PathBuf {
    PathBuf::from(platform::os_str_from_bytes(dir)).join(platform::os_str_from_bytes(name))
}

/// `local_path` for a path written on this computer, refusing a name that could leave the
/// folder or be unsafe on another system.
fn checked_local_path(dir: &[u8], name: &[u8]) -> Option<PathBuf> {
    valid_name(name).then(|| local_path(dir, name))
}

/// A local path as bytes.
fn path_bytes(path: &Path) -> Vec<u8> {
    platform::os_str_bytes(path.as_os_str()).into_owned()
}

/// Why a move between computer and host is refused.
fn not_safe(name: &[u8]) -> String {
    format!(
        "\"{}\" cannot be moved safely (spaces at its ends, a backslash or ~). Copy it instead.",
        listing::display_name(name)
    )
}

#[cfg(test)]
mod tests;
