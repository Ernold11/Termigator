//! The six move rules (COMMANDER_PLAN.md 3.2). The "host" is this machine: the check script and
//! the delete run through `sh` instead of ssh, so the real GNU `find` / `rm` are exercised.

use std::cell::RefCell;
use std::process::Command;

use super::*;
use crate::config::doc::{Value, load};
use crate::proto::ssh::Env;
use crate::remote::transfers::{TransferJob, resumed, retried};

struct Dir(PathBuf);

impl Dir {
    /// `src/` with `a.txt` and `d/in.txt`.
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("tg-host-move-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("src/d")).expect("dirs");
        fs::write(d.join("src/a.txt"), "aaa").expect("a");
        fs::write(d.join("src/d/in.txt"), "inner").expect("in");
        Self(d)
    }

    fn at(&self, p: &str) -> PathBuf {
        self.0.join(p)
    }

    /// The download source of `p`, run locally; the copy is taken for whole.
    fn remote(&self, p: &str) -> MoveSource {
        self.remote_to(p, &self.at(p).with_file_name(""))
    }

    /// The same, downloaded to `local`.
    fn remote_to(&self, p: &str, local: &Path) -> MoveSource {
        let path = self.at(p).into_os_string().into_encoded_bytes();
        let script = check_script(&path).expect("script");
        MoveSource::Remote {
            check: Ok(vec![b"sh".to_vec(), b"-c".to_vec(), script]),
            delete: vec![
                b"rm".to_vec(),
                b"-rf".to_vec(),
                b"--".to_vec(),
                path.clone(),
            ],
            path,
            local: local.to_path_buf(),
        }
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Runs `argv` here; records it.
fn exec_here(
    log: &RefCell<Vec<Argv>>,
) -> impl FnMut(&Argv, &dyn Fn() -> bool) -> Result<Vec<u8>, String> + '_ {
    move |argv: &Argv, _: &dyn Fn() -> bool| {
        log.borrow_mut().push(argv.clone());
        let args: Vec<_> = argv
            .iter()
            .map(|a| std::ffi::OsString::from_vec(a.clone()))
            .collect();
        let out = Command::new(&args[0])
            .args(&args[1..])
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(out.stdout)
        } else {
            Err(String::from_utf8_lossy(&out.stderr).into_owned())
        }
    }
}

use std::os::unix::ffi::OsStringExt;

/// Runs a move with `copy`; the notes it reported and its result.
fn go(
    source: &MoveSource,
    copy: Copy<'_>,
    cancelled: bool,
) -> (Result<(), String>, Vec<String>, Vec<Argv>) {
    let log = RefCell::new(Vec::new());
    let mut notes = Vec::new();
    let result = run(
        source,
        copy,
        &mut exec_here(&log),
        &|| cancelled,
        &mut |e| {
            if let Event::Note { message } = e {
                notes.push(message);
            }
        },
    );
    (result, notes, log.into_inner())
}

fn ok(_: &mut dyn FnMut(Event)) -> Result<(), String> {
    Ok(())
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "needs GNU find on the server side")]
fn a_move_with_nothing_in_the_way_deletes_the_original() {
    let d = Dir::new("plain");
    for (src, p) in [
        (MoveSource::Local(d.at("src/a.txt")), "src/a.txt"),
        (MoveSource::Local(d.at("src/d")), "src/d"),
    ] {
        let (r, notes, _) = go(&src, &mut ok, false);
        assert_eq!((r, notes), (Ok(()), vec![]));
        assert!(!d.at(p).exists(), "{p}");
    }
    let d = Dir::new("plain-remote");
    let (r, notes, log) = go(&d.remote("src"), &mut ok, false);
    assert_eq!((r, notes), (Ok(()), vec![]));
    assert!(!d.at("src").exists());
    assert_eq!(log.len(), 3, "check, check, delete");
}

/// Rule 1: a failed or cancelled copy keeps the original.
#[test]
fn rule1_failed_or_cancelled_copy_keeps_the_original() {
    let d = Dir::new("r1");
    let sources = [MoveSource::Local(d.at("src")), d.remote("src")];
    for src in &sources {
        let (r, notes, _) = go(src, &mut |_| Err("lost connection".to_owned()), false);
        assert_eq!(r, Err("lost connection".to_owned()));
        assert!(notes.is_empty());
        assert!(d.at("src/a.txt").exists());
        let (r, _, log) = go(src, &mut ok, true);
        assert_eq!(r, Ok(()));
        assert!(d.at("src/a.txt").exists());
        assert!(
            log.iter().all(|a| a[0] != b"rm"),
            "no delete after a cancel"
        );
    }
}

/// Rule 2: a tree that changed during the copy keeps the original.
#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "needs GNU find on the server side")]
fn rule2_a_change_during_the_copy_keeps_the_original() {
    let d = Dir::new("r2");
    let sources = [MoveSource::Local(d.at("src")), d.remote("src")];
    for (i, src) in sources.iter().enumerate() {
        let new = d.at(&format!("src/d/new{i}"));
        let (r, notes, _) = go(
            src,
            &mut |_| fs::write(&new, "x").map_err(|e| e.to_string()),
            false,
        );
        assert_eq!(r, Ok(()));
        assert_eq!(
            notes,
            ["Copied; the original was kept: it changed during the copy."]
        );
        assert!(new.exists());
    }
    // A single file whose size changes.
    let a = d.at("src/a.txt");
    let (_, notes, _) = go(
        &MoveSource::Local(a.clone()),
        &mut |_| fs::write(&a, "longer").map_err(|e| e.to_string()),
        false,
    );
    assert_eq!(notes.len(), 1);
    assert!(a.exists());
}

/// Rule 3: links and special files keep the original (the copy is still made).
#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "needs GNU find on the server side")]
fn rule3_links_and_special_files_keep_the_original() {
    let d = Dir::new("r3");
    std::os::unix::fs::symlink("in.txt", d.at("src/d/link")).expect("link");
    let sources = [MoveSource::Local(d.at("src")), d.remote("src")];
    for src in &sources {
        let mut copied = false;
        let (r, notes, _) = go(
            src,
            &mut |_| {
                copied = true;
                Ok(())
            },
            false,
        );
        assert_eq!(r, Ok(()));
        assert!(copied);
        assert_eq!(
            notes,
            ["Copied; the original was kept: it contains links or special files."]
        );
        assert!(d.at("src/d/link").symlink_metadata().is_ok());
    }
    // A socket (special file) and a link as the moved item itself.
    let e = Dir::new("r3-special");
    let _sock = std::os::unix::net::UnixListener::bind(e.at("src/d/sock")).expect("sock");
    std::os::unix::fs::symlink("src/a.txt", e.at("alink")).expect("link");
    for src in [
        MoveSource::Local(e.at("src")),
        e.remote("src"),
        MoveSource::Local(e.at("alink")),
        e.remote("alink"),
    ] {
        let (_, notes, _) = go(&src, &mut ok, false);
        assert_eq!(notes.len(), 1, "{src:?}");
    }
    assert!(e.at("src/d/sock").exists() && e.at("alink").symlink_metadata().is_ok());
}

/// Rule 4: a source that cannot be checked is copied and kept.
#[test]
fn rule4_an_unchecked_source_is_kept() {
    let d = Dir::new("r4");
    let MoveSource::Remote { delete, .. } = d.remote("src") else {
        panic!("remote");
    };
    let windows = MoveSource::Remote {
        check: Err("folders on Windows hosts cannot be checked yet.".to_owned()),
        delete,
        path: b"/r/src".to_vec(),
        local: d.at("src"),
    };
    let (r, notes, log) = go(&windows, &mut ok, false);
    assert_eq!(r, Ok(()));
    assert_eq!(
        notes,
        ["Copied; the original was kept: folders on Windows hosts cannot be checked yet."]
    );
    assert!(log.is_empty() && d.at("src").exists());
    // A host whose check fails (no GNU find, a gone path): the same.
    let failing = MoveSource::Remote {
        check: Ok(vec![
            b"sh".to_vec(),
            b"-c".to_vec(),
            b"echo 'GNU find is needed on the server' >&2; exit 3".to_vec(),
        ]),
        delete: vec![b"false".to_vec()],
        path: b"/r/src".to_vec(),
        local: d.at("src"),
    };
    let (_, notes, _) = go(&failing, &mut ok, false);
    assert_eq!(
        notes,
        ["Copied; the original was kept: GNU find is needed on the server\n"]
    );
    assert!(parse_check(b"noise only").is_err());
    assert!(parse_check(format!("{SYNC_MARKER}\n").as_bytes()).is_err());
}

/// Rule 5: a retried or resumed move is a copy.
#[test]
fn rule5_retry_and_resume_do_not_move() {
    let mut job = TransferJob::new(
        true,
        PathBuf::from("/l/a"),
        b"/r/a".to_vec(),
        b"a".to_vec(),
        vec![b"scp".to_vec()],
        Vec::new(),
    );
    job.moving = Some(MoveSource::Local(PathBuf::from("/l/a")));
    assert!(retried(&job).moving.is_none());
    assert!(resumed(&job).moving.is_none());
}

/// Rule 6: the host deletes only through `delete_many_argv`, which refuses the root and the
/// placeholders; a Windows host cannot be checked.
#[test]
fn rule6_the_host_deletes_through_delete_many_argv() {
    let launch = Value::Map(vec![]);
    let env = Env {
        which: Box::new(|_| None),
        control_dir: None,
        home: None,
    };
    let conn = load("{host: h, user: u}").expect("yaml");
    let ops = RemoteOps {
        conn: &conn,
        launch: &launch,
        env: &env,
    };
    for bad in [&b"/"[..], b"", b".", b"..", b"//"] {
        assert!(
            remote_source(&ops, bad, Path::new("/l")).is_err(),
            "{bad:?}"
        );
    }
    let Ok(MoveSource::Remote { check, delete, .. }) =
        remote_source(&ops, b"/srv/a b", Path::new("/l"))
    else {
        panic!("source");
    };
    assert_eq!(Ok(delete), ops.delete_many_argv(&[b"/srv/a b"]));
    assert!(check.is_ok());
    let win = load("{host: h, user: u, remote_os: windows}").expect("yaml");
    let ops = RemoteOps {
        conn: &win,
        launch: &launch,
        env: &env,
    };
    let Ok(MoveSource::Remote { check, .. }) = remote_source(&ops, b"C:/a", Path::new("/l")) else {
        panic!(
            "source: {:?}",
            remote_source(&ops, b"C:/a", Path::new("/l"))
        );
    };
    assert!(check.is_err());
}

/// A deletion that fails after a good copy says so; the job still succeeds.
#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "needs GNU find on the server side")]
fn a_failed_delete_is_a_note() {
    let d = Dir::new("del");
    let MoveSource::Remote { check, .. } = d.remote("src") else {
        panic!("remote");
    };
    let src = MoveSource::Remote {
        check,
        delete: vec![
            b"sh".to_vec(),
            b"-c".to_vec(),
            b"echo denied >&2; exit 1".to_vec(),
        ],
        path: b"/r/src".to_vec(),
        local: d.0.clone(),
    };
    let (r, notes, _) = go(&src, &mut ok, false);
    assert_eq!(r, Ok(()));
    assert_eq!(
        notes,
        ["Copied, but the original could not be deleted: denied\n"]
    );
}

#[test]
fn check_script_splits_the_path() {
    let s = |p: &[u8]| String::from_utf8(check_script(p).expect("script")).expect("utf8");
    assert!(s(b"/x").starts_with("cd -- / ||"));
    assert!(s(b"/a/b/").starts_with("cd -- /a ||") && s(b"/a/b/").contains("find ./b -printf"));
    assert!(s(b"rel").starts_with("cd -- . ||"));
    assert!(s(b"/a/it's").contains(r#"find './it'"'"'s'"#));
    assert!(check_script(b"/a/..").is_err());
}

/// Output cut inside a record is not a tree.
#[test]
fn a_cut_tree_is_unreadable() {
    let whole = format!("{SYNC_MARKER}\nd\x000\x001.5\x00./a\x00f\x003\x002\x00./a/x\x00");
    assert!(parse_check(whole.as_bytes()).is_ok());
    let cut = &whole.as_bytes()[..whole.len() - 3];
    assert!(parse_check(cut).is_err());
}

/// A cancel that comes during the deletion does not stop it, and the job says what happened.
#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "needs GNU find on the server side")]
fn a_cancel_during_the_delete_says_the_original_is_gone() {
    let d = Dir::new("late-cancel");
    let src = d.remote("src");
    let log = RefCell::new(Vec::new());
    let mut exec = exec_here(&log);
    let calls = std::cell::Cell::new(0);
    let mut notes = Vec::new();
    let r = run(
        &src,
        &mut ok,
        &mut exec,
        // Cancelled from the third look on: after both checks.
        &|| {
            calls.set(calls.get() + 1);
            calls.get() > 2
        },
        &mut |e| {
            if let Event::Note { message } = e {
                notes.push(message);
            }
        },
    );
    assert_eq!(r, Ok(()));
    assert_eq!(notes, ["the copy is whole and the original was deleted."]);
    assert!(!d.at("src").exists());
}

/// Only paths scp copies as they are can be moved.
#[test]
fn only_exact_paths_are_movable() {
    let ok = |l: &str, r: &str, up: bool| movable(Path::new(l), r.as_bytes(), up);
    assert!(ok("/l/a b", "/r/a b", false));
    assert!(!ok("/l/a ", "/r/a", true));
    assert!(!ok("/l/a", "/r/a\u{3000}", false));
    assert!(!ok("~/a", "/r/a", true));
    assert!(!ok("/l/a", "/r/a\\b", false));
    assert!(ok("/l/a", "/r/a\\b", true));
}

/// Rule 7: `d` and `D` may have become one folder at the target, so nothing is deleted.
#[test]
#[cfg(not(target_os = "macos"))] // its usual disk ignores case: no twins to make
fn rule7_names_differing_only_by_case_keep_the_original() {
    let d = Dir::new("twins");
    fs::write(d.at("src/A.txt"), "AAA").expect("twin");
    for src in [MoveSource::Local(d.at("src")), d.remote("src")] {
        let (r, notes, _) = go(&src, &mut ok, false);
        assert_eq!(r, Ok(()));
        assert!(
            notes.len() == 1 && notes[0].contains("only by letter case"),
            "{notes:?}"
        );
        assert!(d.at("src/a.txt").exists() && d.at("src/A.txt").exists());
    }
}

/// Rule 8: a download that lacks a file, or has it with another size, keeps the original; one
/// merged into a folder with other files is whole.
#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "needs GNU find on the server side")]
fn rule8_the_original_stays_when_the_download_is_not_whole() {
    let d = Dir::new("whole");
    fs::create_dir_all(d.at("dst/src/d")).expect("dst");
    fs::write(d.at("dst/src/other.txt"), "was here").expect("other");
    fs::write(d.at("dst/src/a.txt"), "aaa").expect("a");
    let src = d.remote_to("src", &d.at("dst"));
    for part in [None, Some("inn")] {
        if let Some(part) = part {
            fs::write(d.at("dst/src/d/in.txt"), part).expect("part");
        }
        let (r, notes, _) = go(&src, &mut ok, false);
        assert_eq!(r, Ok(()));
        assert!(
            notes.len() == 1 && notes[0].contains("not the same"),
            "{part:?}: {notes:?}"
        );
        assert!(d.at("src/d/in.txt").exists());
    }
    fs::write(d.at("dst/src/d/in.txt"), "inner").expect("whole");
    let (r, notes, _) = go(&src, &mut ok, false);
    assert_eq!((r, notes), (Ok(()), vec![]));
    assert!(!d.at("src").exists());
}
