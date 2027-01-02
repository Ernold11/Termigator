//! The local folder listing of Files: the same rows as the remote one, with exact names.

use std::fs;
use std::path::PathBuf;

use termigator_core::remote::listing::{RemoteEntry, remote_join, remote_parent};
use termigator_core::remote::local_list::{
    DirSizeCancel, dir_size, from_local, full_path, list_dir, to_local,
};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("tg-local-list-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).expect("dir");
        Self(d)
    }

    fn list(&self) -> Vec<RemoteEntry> {
        let mut rows = list_dir(&from_local(&self.0), &|s| s.to_string()).expect("listed");
        rows.sort_by(|a, b| a.name.cmp(&b.name));
        rows
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn files_and_folders_give_the_rows_of_the_remote_listing() {
    let d = Dir::new("rows");
    fs::create_dir(d.0.join("sub")).expect("mkdir");
    fs::write(d.0.join("zażółć.txt"), "12345").expect("write");
    let rows = d.list();
    assert_eq!(rows.len(), 2);
    let (sub, file) = (&rows[0], &rows[1]);
    assert_eq!(sub.name, b"sub");
    assert!(sub.is_dir && !sub.is_link && sub.mode.starts_with('d'));
    assert_eq!(file.name, "zażółć.txt".as_bytes());
    assert!(!file.is_dir && file.mode.starts_with("-r"));
    assert_eq!(file.size, 5);
    assert!(file.mtime.parse::<i64>().expect("seconds") > 1_700_000_000);
    assert!(rows.iter().all(|r| !r.hidden));
}

#[test]
fn a_panel_path_leads_back_to_the_same_place() {
    let d = Dir::new("paths");
    fs::create_dir(d.0.join("in ner")).expect("mkdir");
    let panel = from_local(&d.0);
    assert!(panel.starts_with(b"/") && !panel.contains(&b'\\'));
    assert_eq!(to_local(&panel).expect("local"), d.0);
    let inner = remote_join(&panel, b"in ner");
    assert_eq!(to_local(&inner).expect("local"), d.0.join("in ner"));
    assert!(list_dir(&inner, &|_| String::new()).expect("ok").is_empty());
    assert_eq!(remote_parent(&inner), panel);
}

#[test]
fn what_cannot_be_listed_is_an_error_not_an_empty_folder() {
    let d = Dir::new("errors");
    fs::write(d.0.join("file"), "").expect("write");
    let none = |_| String::new();
    for path in [
        remote_join(&from_local(&d.0), b"missing"),
        remote_join(&from_local(&d.0), b"file"),
        b"relative".to_vec(),
        b"/a\0b".to_vec(),
        Vec::new(),
    ] {
        assert!(list_dir(&path, &none).is_err(), "{path:?}");
    }
}

#[test]
fn a_typed_path_becomes_a_full_one() {
    let home = if cfg!(windows) {
        r"C:\\Users\\me"
    } else {
        "/home/me"
    }
    .replace("\\\\", "\\");
    let full = |p: &str| {
        let p = full_path(p.as_bytes(), home.as_ref());
        String::from_utf8(p).expect("utf-8")
    };
    let h = full("");
    assert!(h.ends_with("/me"), "{h}");
    for same in [".", "~", "~/", "./"] {
        assert_eq!(full(same), h, "{same}");
    }
    assert_eq!(full("~/a//b/"), format!("{h}/a/b"));
    assert_eq!(full("a/../b"), format!("{h}/b"));
    assert_eq!(full("/x/./y/.."), "/x");
    assert_eq!(full("/../.."), "/");
    if cfg!(windows) {
        assert_eq!(full(r"D:\\x\\".replace("\\\\", "\\").as_str()), "/D:/x");
        assert_eq!(full("d:"), "/d:");
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    #[test]
    fn links_open_like_their_target_and_broken_ones_stay_listed() {
        let d = Dir::new("links");
        fs::create_dir(d.0.join("real")).expect("mkdir");
        symlink("real", d.0.join("a-dir")).expect("link");
        symlink("nowhere", d.0.join("b-broken")).expect("link");
        let rows = d.list();
        let (dir, broken) = (&rows[0], &rows[1]);
        assert!(dir.is_link && dir.is_dir && dir.mode.starts_with('l'));
        assert_eq!(dir.link_target, b"real");
        assert!(broken.is_link && !broken.is_dir);
        assert_eq!(broken.link_target, b"nowhere");
    }

    #[test]
    #[cfg_attr(
        not(target_os = "linux"),
        ignore = "APFS refuses names that are not UTF-8"
    )]
    fn names_are_exact_bytes_and_dots_are_hidden() {
        let d = Dir::new("bytes");
        // Two names that look the same once decoded.
        for name in [&b"x\xff"[..], b"x\xfe", b".rc"] {
            fs::write(d.0.join(OsStr::from_bytes(name)), "").expect("write");
        }
        let rows = d.list();
        let names: Vec<&[u8]> = rows.iter().map(|r| r.name.as_slice()).collect();
        assert_eq!(names, [&b".rc"[..], b"x\xfe", b"x\xff"]);
        assert_eq!(rows.iter().filter(|r| r.hidden).count(), 1);
        let path = remote_join(&from_local(&d.0), names[2]);
        assert!(to_local(&path).expect("local").exists());
    }

    #[test]
    fn modes_read_like_ls() {
        let d = Dir::new("modes");
        for (name, mode) in [("a", 0o750), ("b", 0o4755), ("c", 0o1644)] {
            let p = d.0.join(name);
            fs::write(&p, "").expect("write");
            fs::set_permissions(&p, fs::Permissions::from_mode(mode)).expect("chmod");
        }
        let modes: Vec<String> = d.list().into_iter().map(|r| r.mode).collect();
        assert_eq!(modes, ["-rwxr-x---", "-rwsr-xr-x", "-rw-r--r-T"]);
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::path::Path;

    #[test]
    fn the_root_lists_the_drives() {
        let rows = list_dir(b"/", &|_| String::new()).expect("drives");
        let c = rows.iter().find(|r| r.name == b"C:").expect("C:");
        assert!(c.is_dir);
        assert_eq!(to_local(b"/C:").expect("local"), Path::new(r"C:\"));
        assert!(!list_dir(b"/C:", &|_| String::new()).expect("C:").is_empty());
        assert_eq!(from_local(Path::new(r"C:\")), b"/C:");
        assert_eq!(from_local(Path::new(r"C:\Users\me")), b"/C:/Users/me");
    }

    #[test]
    fn network_paths_keep_their_two_slashes() {
        let p = Path::new(r"\\srv\share\x");
        assert_eq!(from_local(p), b"//srv/share/x");
        assert_eq!(to_local(b"//srv/share/x").expect("local"), p);
    }

    #[test]
    fn the_hidden_attribute_hides_not_the_dot() {
        let d = Dir::new("hidden");
        fs::write(d.0.join("a"), "").expect("write");
        fs::write(d.0.join(".b"), "").expect("write");
        let ok = std::process::Command::new("attrib")
            .args(["+h".as_ref(), d.0.join("a").as_os_str()])
            .status()
            .expect("attrib");
        assert!(ok.success());
        let hidden: Vec<bool> = d.list().iter().map(|r| r.hidden).collect();
        assert_eq!(hidden, [false, true]); // ".b", "a"
    }
}

#[test]
fn a_folder_size_counts_files_and_follows_no_link() {
    let d = Dir::new("size");
    fs::create_dir_all(d.0.join("sub")).expect("dir");
    fs::write(d.0.join("a"), "1234").expect("a");
    fs::write(d.0.join("sub/b"), "56").expect("b");
    let size = |p: &std::path::Path| dir_size(&from_local(p), &DirSizeCancel::new());
    assert_eq!(size(&d.0), Some(6));
    assert_eq!(size(&d.0.join("a")), Some(4));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&d.0, d.0.join("sub/loop")).expect("link");
        assert_eq!(size(&d.0), Some(6));
        assert_eq!(size(&d.0.join("sub/loop")), Some(0));
    }
    let cancelled = DirSizeCancel::new();
    cancelled.cancel();
    assert_eq!(dir_size(&from_local(&d.0), &cancelled), None);
}
