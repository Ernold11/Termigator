use std::collections::HashSet;
use std::fs::{self, File, Metadata};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use tar::{Archive, Builder, EntryType, Header};

use super::check_cancel;
use crate::platform;

pub(super) fn file_metadata(path: &Path) -> io::Result<Metadata> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_symlink() {
        match fs::metadata(path) {
            Ok(m) if m.is_file() => return Ok(m),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(meta)
}

fn walk(
    path: &Path,
    relative: &Path,
    visit: &mut impl FnMut(&Path, &Path, &Metadata) -> io::Result<()>,
) -> io::Result<()> {
    let meta = file_metadata(path)?;
    visit(path, relative, &meta)?;
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            walk(&entry.path(), &relative.join(entry.file_name()), visit)?;
        }
    }
    Ok(())
}

pub(super) fn size(path: &Path, cancelled: &dyn Fn() -> bool) -> io::Result<u64> {
    let mut total = 1024u64;
    walk(path, Path::new("."), &mut |_, _, meta| {
        check_cancel(cancelled)?;
        if meta.is_file() || meta.is_dir() {
            total = total.saturating_add(512).saturating_add(if meta.is_file() {
                meta.len().div_ceil(512).saturating_mul(512)
            } else {
                0
            });
        }
        Ok(())
    })?;
    Ok(total)
}

pub(super) fn pack(path: &Path, output: impl Write) -> io::Result<usize> {
    let mut tar = Builder::new(output);
    let mut skipped = 0;
    walk(path, Path::new("."), &mut |path, relative, meta| {
        if relative == Path::new(".") {
            return Ok(());
        }
        if meta.is_file() {
            let mut file = File::open(path)?;
            let meta = file.metadata()?;
            let size = meta.len();
            let mut header = Header::new_gnu();
            header.set_metadata(&meta);
            let mut bounded = (&mut file).take(size);
            tar.append_data(&mut header, relative, &mut bounded)?;
            if bounded.limit() != 0
                || file.metadata()?.len() != size
                || fs::metadata(path)?.len() != size
            {
                return Err(io::Error::other("A local file changed size during upload."));
            }
        } else if meta.is_dir() {
            tar.append_dir(relative, path)?;
        } else {
            skipped += 1;
        }
        Ok(())
    })?;
    tar.finish()?;
    Ok(skipped)
}

fn unsafe_path() -> io::Error {
    io::Error::other("Unsafe path in the container archive.")
}

// Validate the raw archive spelling before converting to the local path representation.
fn archive_path(raw: &[u8]) -> io::Result<PathBuf> {
    if raw.starts_with(b"/") || raw.contains(&0) {
        return Err(unsafe_path());
    }
    let mut result = PathBuf::new();
    for name in raw.split(|b| *b == b'/') {
        if name.is_empty() || name == b"." {
            continue;
        }
        if name == b".." {
            return Err(unsafe_path());
        }
        if cfg!(windows) {
            let text = std::str::from_utf8(name).map_err(|_| unsafe_path())?;
            let device = text
                .split('.')
                .next()
                .unwrap_or_default()
                .trim_end()
                .to_ascii_uppercase();
            let numbered = ["COM", "LPT"].iter().any(|prefix| {
                device.strip_prefix(prefix).is_some_and(|n| {
                    matches!(
                        n,
                        "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    )
                })
            });
            if text.ends_with(['.', ' '])
                || text.bytes().any(|c| c < 32 || b"\\:<>\"|?*".contains(&c))
                || numbered
                || matches!(
                    device.as_str(),
                    "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
                )
            {
                return Err(unsafe_path());
            }
        }
        result.push(platform::os_str_from_bytes(name));
    }
    Ok(result)
}

fn components_allowed(path: &Path, links: &HashSet<PathBuf>) -> io::Result<()> {
    if path.ancestors().any(|p| links.contains(p)) {
        return Err(unsafe_path());
    }
    Ok(())
}

pub(super) fn unpack(input: impl Read, root: &Path) -> io::Result<usize> {
    let mut tar = Archive::new(input);
    let mut links = HashSet::new();
    let mut skipped = 0;
    for entry in tar.entries()? {
        let mut entry = entry?;
        let relative = archive_path(&entry.path_bytes())?;
        let kind = entry.header().entry_type();
        if relative.as_os_str().is_empty() {
            if kind.is_dir() {
                continue;
            }
            return Err(unsafe_path());
        }
        components_allowed(&relative, &links)?;
        let target = root.join(&relative);
        if kind.is_symlink() {
            if target.try_exists()? {
                return Err(unsafe_path());
            }
            links.insert(relative);
            skipped += 1;
        } else if kind.is_dir() {
            fs::create_dir_all(&target)?;
        } else if matches!(kind, EntryType::Regular | EntryType::Link) {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let create = |executable| {
                platform::new_file_options(executable)
                    .write(true)
                    .create_new(true)
                    .open(&target)
            };
            if kind.is_hard_link() {
                let source = archive_path(&entry.link_name_bytes().ok_or_else(unsafe_path)?)?;
                components_allowed(&source, &links)?;
                let source = root.join(source);
                if source == target || !source.symlink_metadata()?.is_file() {
                    return Err(unsafe_path());
                }
                let mut file = create(platform::is_executable(&source))?;
                io::copy(&mut File::open(source)?, &mut file)?;
            } else {
                let expected = entry.size();
                let mut file = create(entry.header().mode()? & 0o111 != 0)?;
                if io::copy(&mut entry, &mut file)? != expected {
                    return Err(io::Error::other("Incomplete archive entry."));
                }
            }
        } else {
            skipped += 1;
        }
    }
    Ok(skipped)
}

// tar stops after the first zero block. The rest must be padding followed by the sender's nonce.
pub(super) fn check_end(input: &mut impl Read, nonce: &[u8]) -> io::Result<()> {
    let mut buf = [0; 8192];
    let mut end = 0;
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        for &byte in &buf[..n] {
            if end == 0 && byte == 0 {
                continue;
            }
            if nonce.get(end) != Some(&byte) {
                return Err(io::Error::other("Invalid end of the container archive."));
            }
            end += 1;
        }
    }
    if end == nonce.len() {
        Ok(())
    } else {
        Err(io::Error::other("Incomplete container archive."))
    }
}

pub(super) fn publish(source: &Path, target: &Path) -> io::Result<()> {
    check_destination(source, target, true)?;
    publish_folder(source, target)
}

fn check_destination(source: &Path, target: &Path, folder: bool) -> io::Result<()> {
    match target.symlink_metadata() {
        Ok(meta) if folder && meta.is_dir() => {
            for entry in fs::read_dir(source)? {
                let entry = entry?;
                check_destination(
                    &entry.path(),
                    &target.join(entry.file_name()),
                    entry.file_type()?.is_dir(),
                )?;
            }
            Ok(())
        }
        // A file is renamed over a link, never written through it.
        Ok(meta) if !folder && !meta.is_dir() => Ok(()),
        Ok(_) => Err(io::Error::other(format!(
            "{}: {}",
            if folder {
                "The download destination is not a folder"
            } else {
                "The download destination is a folder"
            },
            target.display()
        ))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn publish_folder(source: &Path, target: &Path) -> io::Result<()> {
    match target.symlink_metadata() {
        Ok(meta) if meta.is_dir() => {
            for entry in fs::read_dir(source)? {
                let entry = entry?;
                let dest = target.join(entry.file_name());
                if entry.file_type()?.is_dir() {
                    publish_folder(&entry.path(), &dest)?;
                } else {
                    if let Ok(old) = dest.symlink_metadata()
                        && old.is_file()
                    {
                        platform::copy_permissions(&File::open(entry.path())?, &old)?;
                    }
                    fs::rename(entry.path(), dest)?;
                }
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => fs::rename(source, target),
        Err(e) => Err(e),
        Ok(_) => Err(io::Error::other(
            "The download destination is not a folder.",
        )),
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn windows_archive_paths_reject_special_names_but_keep_ordinary_components() {
        for raw in [
            b"folder/CoN.txt".as_slice(),
            b"folder/LPT\xc2\xb9",
            b"folder/file:stream",
            b"folder/..\\outside",
            b"folder/name.",
            b"folder/name ",
            b"folder/\xff",
        ] {
            let error = archive_path(raw).expect_err("unsafe Windows archive path");
            assert!(
                error.to_string().contains("Unsafe path"),
                "{raw:?}: {error}"
            );
        }
        assert_eq!(
            archive_path(b"./folder//console.txt").unwrap(),
            Path::new("folder").join("console.txt")
        );
    }
}

#[cfg(all(test, unix))]
mod guard_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A header with the name written raw: the builder itself refuses `..`.
    fn entry(kind: EntryType, name: &str, link: &str, size: u64, data: &[u8]) -> Vec<u8> {
        let mut header = Header::new_gnu();
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.as_old_mut().linkname[..link.len()].copy_from_slice(link.as_bytes());
        header.set_entry_type(kind);
        header.set_mode(0o644);
        header.set_size(size);
        header.set_cksum();
        let mut out = header.as_bytes().to_vec();
        out.extend_from_slice(data);
        out.resize(out.len().next_multiple_of(512), 0);
        out
    }

    #[test]
    fn entries_that_would_write_elsewhere_are_refused() {
        let file = |name| entry(EntryType::Regular, name, "", 1, b"x");
        let symlink = |name, to| entry(EntryType::Symlink, name, to, 0, b"");
        let hardlink = |name, to| entry(EntryType::Link, name, to, 0, b"");
        for (case, entries) in [
            ("parent", vec![file("a/../../escaped")]),
            ("absolute", vec![file("/tmp/escaped")]),
            ("root as a file", vec![file(".")]),
            (
                "through a link",
                vec![symlink("way", ".."), file("way/escaped")],
            ),
            (
                "link over a file",
                vec![file("there"), symlink("there", "/etc")],
            ),
            ("hard link to itself", vec![hardlink("self", "self")]),
            ("hard link outside", vec![hardlink("out", "../secret")]),
            (
                "hard link to a folder",
                vec![
                    entry(EntryType::Directory, "dir", "", 0, b""),
                    hardlink("copy", "dir"),
                ],
            ),
        ] {
            let temp = tempfile::tempdir().expect("temp");
            let root = temp.path().join("root");
            fs::create_dir(&root).expect("root");
            fs::write(temp.path().join("secret"), "secret").expect("secret");
            let tar = entries.concat();
            assert!(unpack(&tar[..], &root).is_err(), "{case}");
            assert!(!temp.path().join("escaped").exists(), "{case}");
            assert!(!root.join("out").exists(), "{case}");
        }
    }

    #[test]
    fn a_truncated_entry_is_an_error() {
        let temp = tempfile::tempdir().expect("temp");
        let mut tar = entry(EntryType::Regular, "f", "", 600, b"abc");
        tar.truncate(515);
        assert!(unpack(&tar[..], temp.path()).is_err());
    }

    #[test]
    fn the_archive_must_end_with_the_senders_word() {
        let end = |bytes: &[u8]| check_end(&mut &bytes[..], b"nonce").map_err(|e| e.to_string());
        assert_eq!(end(b"\0\0\0nonce"), Ok(()));
        for (bytes, why) in [
            (b"\0\0nonsense".as_slice(), "Invalid end"),
            (b"\0\0non", "Incomplete"),
            (b"\0\0", "Incomplete"),
            (b"noncex", "Invalid end"),
        ] {
            assert!(end(bytes).expect_err(why).contains(why), "{bytes:?}");
        }
    }

    #[test]
    fn publishing_merges_into_a_folder_and_never_replaces_a_file_with_one() {
        let temp = tempfile::tempdir().expect("temp");
        let at = |p: &str| temp.path().join(p);
        let write = |p: &str, text: &str| {
            fs::create_dir_all(at(p).parent().expect("parent")).expect("dir");
            fs::write(at(p), text).expect("write");
        };
        let read = |p: &str| fs::read_to_string(at(p)).expect(p);
        write("new/sub/f", "new");
        write("file", "precious");
        let error = publish(&at("new"), &at("file")).expect_err("a file is in the way");
        assert!(error.to_string().contains("not a folder"), "{error}");
        assert_eq!(
            (read("file"), read("new/sub/f")),
            ("precious".into(), "new".into())
        );

        write("old/sub/f", "old");
        write("old/sub/kept", "kept");
        let mode = |p: &str| fs::metadata(at(p)).expect(p).permissions().mode() & 0o777;
        fs::set_permissions(at("old/sub/f"), fs::Permissions::from_mode(0o600)).expect("mode");
        fs::set_permissions(at("new/sub/f"), fs::Permissions::from_mode(0o644)).expect("mode");
        publish(&at("new"), &at("old")).expect("merge");
        assert_eq!(
            (read("old/sub/f"), read("old/sub/kept")),
            ("new".into(), "kept".into())
        );
        assert_eq!(mode("old/sub/f"), 0o600, "a private file stays private");
    }
}
