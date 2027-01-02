use std::cell::Cell;

use super::*;

struct Dir(PathBuf);

impl Dir {
    /// `src/` with `a.txt` (3 bytes), `d/in.txt`, `d/deep/x`; an empty `dst/`.
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("tg-local-copy-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("src/d/deep")).expect("dirs");
        fs::create_dir_all(d.join("dst")).expect("dst");
        let d = Self(d);
        d.write("src/a.txt", "aaa");
        d.write("src/d/in.txt", "inner");
        d.write("src/d/deep/x", "x");
        d
    }

    fn at(&self, p: &str) -> PathBuf {
        self.0.join(p)
    }

    fn write(&self, p: &str, text: &str) {
        fs::write(self.at(p), text).expect("write");
    }

    fn read(&self, p: &str) -> String {
        fs::read_to_string(self.at(p)).unwrap_or_else(|e| panic!("{p}: {e}"))
    }

    fn job(&self, operation: Operation, sources: &[&str]) -> Job {
        Job {
            operation,
            sources: sources.iter().map(|s| self.at(s)).collect(),
            target: self.at("dst"),
            rename: None,
            existing: Existing::Overwrite,
            asked: SystemTime::now(),
        }
    }

    /// Every path below, to see that nothing changed or was left behind.
    fn all(&self) -> Vec<String> {
        fn walk(d: &Path, root: &Path, out: &mut Vec<String>) {
            for e in fs::read_dir(d).expect("read").flatten() {
                let p = e.path();
                out.push(
                    p.strip_prefix(root)
                        .expect("below")
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
                if p.symlink_metadata().expect("meta").is_dir() {
                    walk(&p, root, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.0, &self.0, &mut out);
        out.sort();
        out
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn go(job: &Job) -> Result<Report, Stop> {
    run(job, &|| false, &mut |_, _| {})
}

/// A move between two disks.
fn go_far(
    job: &Job,
    cancelled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Report, Stop> {
    run_with(job, cancelled, progress, &|_, _| {
        Err(io::Error::from(io::ErrorKind::CrossesDevices))
    })
}

fn message(r: Result<Report, Stop>) -> String {
    match r {
        Err(Stop::Failed(text)) => text,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_copy_keeps_the_content_the_time_and_the_source() {
    let d = Dir::new("copy");
    let old = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    File::options()
        .write(true)
        .open(d.at("src/a.txt"))
        .and_then(|f| f.set_times(FileTimes::new().set_modified(old)))
        .expect("time");
    let mut seen = Vec::new();
    let job = d.job(Operation::Copy, &["src/a.txt", "src/d"]);
    let report = run(&job, &|| false, &mut |done, total| seen.push((done, total))).expect("copy");
    assert_eq!((report.done, report.skipped), (3, 0));
    assert_eq!(report.notes, [""; 0]);
    assert_eq!(seen.last(), Some(&(9, 9)));
    assert_eq!(d.read("dst/a.txt"), "aaa");
    assert_eq!(d.read("dst/d/deep/x"), "x");
    assert_eq!(d.read("src/d/in.txt"), "inner");
    let meta = d.at("dst/a.txt").metadata().expect("meta");
    assert_eq!(meta.modified().expect("time"), old);
}

/// Copying one item under a new name in the same folder leaves the original and refuses an
/// existing target, an empty or separator name, and more than one source.
#[test]
fn copy_under_a_new_name_leaves_the_original() {
    let d = Dir::new("as");
    let job = Job {
        existing: Existing::Refuse,
        rename: Some(OsString::from("renamed.txt")),
        ..d.job(Operation::Copy, &["src/a.txt"])
    };
    go(&job).expect("copy file as");
    assert_eq!(d.read("src/a.txt"), "aaa");
    assert_eq!(d.read("dst/renamed.txt"), "aaa");
    let dir = Job {
        existing: Existing::Refuse,
        rename: Some(OsString::from("d2")),
        ..d.job(Operation::Copy, &["src/d"])
    };
    go(&dir).expect("copy folder as");
    assert_eq!(d.read("src/d/in.txt"), "inner");
    assert_eq!(d.read("dst/d2/in.txt"), "inner");
    // An existing target is refused, not replaced.
    let clash = Job {
        existing: Existing::Refuse,
        rename: Some(OsString::from("renamed.txt")),
        ..d.job(Operation::Copy, &["src/a.txt"])
    };
    assert!(message(go(&clash)).contains("nothing was replaced"));
    assert_eq!(d.read("dst/renamed.txt"), "aaa");
    // Empty and separator names are refused.
    for bad in ["", "a/b", "a\\b", "."] {
        let job = Job {
            existing: Existing::Refuse,
            rename: Some(OsString::from(bad)),
            ..d.job(Operation::Copy, &["src/a.txt"])
        };
        assert!(!message(go(&job)).is_empty(), "{bad:?}");
    }
    let many = Job {
        existing: Existing::Refuse,
        rename: Some(OsString::from("x")),
        ..d.job(Operation::Copy, &["src/a.txt", "src/d"])
    };
    assert!(message(go(&many)).contains("one item"));
}

#[test]
fn a_move_leaves_no_source_on_one_disk_or_between_two() {
    for far in [false, true] {
        let d = Dir::new(if far { "far" } else { "near" });
        let job = d.job(Operation::Move, &["src/a.txt", "src/d"]);
        if far {
            go_far(&job, &|| false, &mut |_, _| {}).expect("move");
        } else {
            go(&job).expect("move");
        }
        assert_eq!(
            d.all(),
            [
                "dst",
                "dst/a.txt",
                "dst/d",
                "dst/d/deep",
                "dst/d/deep/x",
                "dst/d/in.txt",
                "src"
            ],
            "far: {far}"
        );
    }
}

/// The promise of the module: stopped anywhere, every file is whole in its old place or in its
/// new one, and nothing temporary is left.
#[test]
fn a_move_cancelled_at_any_moment_loses_nothing() {
    for after in 0..40 {
        let d = Dir::new(&format!("cancel-{after}"));
        d.write("dst/a.txt", "old");
        let asked = Cell::new(0);
        let cancelled = || {
            asked.set(asked.get() + 1);
            asked.get() > after
        };
        let job = d.job(Operation::Move, &["src/a.txt", "src/d"]);
        let result = go_far(&job, &cancelled, &mut |_, _| {});
        for (name, text) in [("a.txt", "aaa"), ("d/in.txt", "inner"), ("d/deep/x", "x")] {
            let whole = |p: String| fs::read_to_string(d.at(&p)).is_ok_and(|t| t == text);
            assert!(
                whole(format!("src/{name}")) || whole(format!("dst/{name}")),
                "{name} lost after {after}"
            );
        }
        let a = d.read("dst/a.txt");
        assert!(a == "old" || a == "aaa", "{a}");
        assert!(
            !d.all().iter().any(|p| p.ends_with(".part")),
            "{:?}",
            d.all()
        );
        if result.is_ok() {
            assert!(after > 5, "never cancelled");
            return;
        }
        // A folder goes as a whole: until it is all copied, its source is untouched.
        if d.at("src/d").exists() {
            assert_eq!(d.read("src/d/in.txt"), "inner");
            assert_eq!(d.read("src/d/deep/x"), "x");
        }
    }
    panic!("the move never got through");
}

#[test]
fn existing_names_are_replaced_or_skipped_and_folders_merged() {
    for existing in [Existing::Overwrite, Existing::Skip] {
        let d = Dir::new(&format!("{existing:?}"));
        fs::create_dir(d.at("dst/d")).expect("dir");
        d.write("dst/d/in.txt", "mine");
        d.write("dst/d/other", "other");
        let job = Job {
            existing,
            ..d.job(Operation::Move, &["src/a.txt", "src/d"])
        };
        assert_eq!(clashes(&job), ["d"]);
        let report = go(&job).expect("move");
        assert_eq!(d.read("dst/d/other"), "other");
        assert_eq!(d.read("dst/d/deep/x"), "x");
        if existing == Existing::Skip {
            assert_eq!(report.skipped, 1);
            assert_eq!(d.read("dst/d/in.txt"), "mine");
            assert_eq!(d.read("src/d/in.txt"), "inner", "a skipped source stays");
            assert!(!d.at("src/d/deep").exists());
        } else {
            assert_eq!(d.read("dst/d/in.txt"), "inner");
            assert!(!d.at("src/d").exists());
        }
    }
}

/// Two jobs of one name wait in the queue: the second was asked about nothing, so it may not
/// replace what the first moved there.
#[test]
fn without_an_answer_nothing_is_replaced() {
    let d = Dir::new("refuse-new");
    d.write("src/d/a.txt", "another");
    let job = |source| Job {
        existing: Existing::Refuse,
        ..d.job(Operation::Move, &[source])
    };
    let (first, second) = (job("src/a.txt"), job("src/d/a.txt"));
    assert!(clashes(&first).is_empty() && clashes(&second).is_empty());
    go(&first).expect("move");
    assert!(message(go(&second)).contains("nothing was replaced"));
    assert_eq!(d.read("dst/a.txt"), "aaa");
    assert_eq!(d.read("src/d/a.txt"), "another");
}

/// Two moves of one name side by side, as between disks: one wins, the other keeps its source.
#[test]
fn moves_side_by_side_do_not_replace_each_other() {
    for far in [false, true] {
        for round in 0..100 {
            let d = Dir::new(&format!("race-{far}-{round}"));
            d.write("src/d/a.txt", "another");
            let jobs = ["src/a.txt", "src/d/a.txt"].map(|s| Job {
                existing: Existing::Refuse,
                ..d.job(Operation::Move, &[s])
            });
            let gate = std::sync::Barrier::new(2);
            let won = std::thread::scope(|s| {
                let runs = jobs.each_ref().map(|job| {
                    s.spawn(|| {
                        gate.wait();
                        if far {
                            go_far(job, &|| false, &mut |_, _| {}).is_ok()
                        } else {
                            go(job).is_ok()
                        }
                    })
                });
                runs.map(|r| r.join().expect("join"))
            });
            assert_eq!(won.iter().filter(|w| **w).count(), 1, "{won:?}");
            let kept = if won[0] { "src/d/a.txt" } else { "src/a.txt" };
            assert!(d.at(kept).exists(), "far {far}, round {round}");
        }
    }
}

/// The answer was about the file of that moment.
#[cfg(unix)]
#[test]
fn a_target_changed_after_the_answer_is_not_replaced() {
    let d = Dir::new("asked");
    d.write("dst/a.txt", "old");
    let job = d.job(Operation::Move, &["src/a.txt"]);
    std::thread::sleep(Duration::from_millis(30));
    d.write("dst/a.txt", "my edits");
    assert!(message(go(&job)).contains("not replaced"));
    assert_eq!(d.read("dst/a.txt"), "my edits");

    // While it is copied: the same.
    let job = d.job(Operation::Move, &["src/a.txt"]);
    let path = d.at("dst/a.txt");
    let result = go_far(&job, &|| false, &mut |_, _| {
        fs::write(&path, "more edits").expect("write");
    });
    assert!(message(result).contains("not replaced"));
    assert_eq!(d.read("dst/a.txt"), "more edits");
    assert_eq!(d.read("src/a.txt"), "aaa");
}

/// One folder by two ways that no path tells (mounts): the temporary file shows in both.
#[test]
fn a_file_is_never_replaced_by_itself() {
    let d = Dir::new("itself");
    let path = d.at("src/a.txt");
    let e = Temporary::file(&path, &path).err().expect("refused");
    assert!(e.to_string().contains("already there"));
    assert_eq!(d.read("src/a.txt"), "aaa");
    assert!(!d.all().iter().any(|p| p.ends_with(".part")));
}

#[test]
fn impossible_jobs_are_refused_before_anything_is_written() {
    let d = Dir::new("refuse");
    let before = d.all();
    for (source, target, why) in [
        ("src/d", "src/d", "cannot go into itself"),
        ("src/d", "src/d/deep", "cannot go into itself"),
        ("src/a.txt", "src", "is already there"),
        ("src/d", "src", "is already there"),
        ("src/gone", "dst", "gone"),
        ("src/d", "nowhere", "nowhere"),
    ] {
        for operation in [Operation::Copy, Operation::Move] {
            let job = Job {
                target: d.at(target),
                ..d.job(operation, &["src/a.txt", source])
            };
            // The first source alone would do for the targets it is not refused for.
            let text = message(go(&job));
            let first = target == "src";
            assert!(text.contains(why) || first, "{source} → {target}: {text}");
            assert_eq!(d.all(), before, "{source} → {target}");
        }
    }
}

#[test]
fn two_sources_of_one_name_never_replace_each_other() {
    let d = Dir::new("twice");
    d.write("src/d/a.txt", "another");
    let before = d.all();
    let job = d.job(Operation::Move, &["src/a.txt", "src/d/a.txt"]);
    assert!(message(go(&job)).contains("would both become"));
    assert_eq!(d.all(), before);
}

/// `A` and `a` on a disk that ignores case: the second finds the file the first made.
#[cfg(unix)]
#[test]
fn a_file_made_by_the_job_is_not_replaced_by_it() {
    let d = Dir::new("case");
    let mut progress = |_, _| {};
    let mut run = Run {
        existing: Existing::Overwrite,
        asked: SystemTime::now(),
        durable: true,
        cancelled: &|| false,
        progress: &mut progress,
        done: 0,
        total: 0,
        report: Report::default(),
        copied: Vec::new(),
        folders: Vec::new(),
        written: HashMap::new(),
    };
    run.item(&d.at("src/a.txt"), &d.at("dst/a")).expect("first");
    let second = run.item(&d.at("src/d/in.txt"), &d.at("dst/a"));
    assert!(matches!(second, Err(Stop::Failed(t)) if t.contains("would both become")));
    assert_eq!(d.read("dst/a"), "aaa");
}

#[test]
fn a_file_and_a_folder_never_replace_each_other() {
    let d = Dir::new("kinds");
    d.write("dst/d", "a file");
    assert!(message(go(&d.job(Operation::Move, &["src/d"]))).contains("is not a folder"));
    assert_eq!(d.read("dst/d"), "a file");
    assert_eq!(d.read("src/d/in.txt"), "inner");

    fs::create_dir(d.at("dst/a.txt")).expect("dir");
    assert!(message(go(&d.job(Operation::Move, &["src/a.txt"]))).contains("is a folder"));
    assert_eq!(d.read("src/a.txt"), "aaa");
}

/// Someone writes to the file while it is copied: the move keeps the original.
#[test]
fn a_source_that_changes_meanwhile_is_kept() {
    let d = Dir::new("changed");
    let path = d.at("src/a.txt");
    let job = d.job(Operation::Move, &["src/a.txt"]);
    let report = go_far(&job, &|| false, &mut |_, _| {
        fs::write(&path, "newer text").expect("write");
    })
    .expect("move");
    assert_eq!(d.read("src/a.txt"), "newer text");
    assert!(
        report.notes[0].contains("the original is kept"),
        "{report:?}"
    );
}

#[test]
fn a_file_that_shrinks_while_copied_is_not_published() {
    let d = Dir::new("shrinks");
    let path = d.at("src/big");
    fs::write(&path, vec![b'x'; 9 * 1024 * 1024]).expect("big");
    let mut cut = false;
    for operation in [Operation::Copy, Operation::Move] {
        let result = go_far(
            &d.job(operation, &["src/big"]),
            &|| false,
            &mut |done, _| {
                if done > 0 && !cut {
                    cut = true;
                    File::options()
                        .write(true)
                        .open(&path)
                        .and_then(|f| f.set_len(5 * 1024 * 1024))
                        .expect("cut");
                }
            },
        );
        assert!(message(result).contains("became shorter"));
        assert_eq!(fs::read_dir(d.at("dst")).expect("dst").count(), 0);
        assert!(path.exists());
        fs::write(&path, vec![b'x'; 9 * 1024 * 1024]).expect("big");
        cut = false;
    }
}

#[test]
fn the_queue_job_says_how_it_ended() {
    let d = Dir::new("queue");
    let run = |job: &Job, cancelled: bool| transfer(job, &|| cancelled, &mut |_| {});
    let job = d.job(Operation::Copy, &["src/a.txt"]);
    assert_eq!(run(&job, true), Err("cancelled".to_owned()));
    assert!(!d.at("dst/a.txt").exists());
    assert_eq!(run(&job, false), Ok(()));
    let text = run(&d.job(Operation::Copy, &["src/gone"]), false).expect_err("no source");
    assert!(text.contains("gone"), "{text}");
}

/// Skipped and renamed names: the question is about the name the file gets.
#[test]
fn clashes_are_asked_about_the_new_name() {
    let d = Dir::new("clash-rename");
    d.write("dst/new", "old");
    let mut job = d.job(Operation::Copy, &["src/a.txt"]);
    assert!(clashes(&job).is_empty());
    job.rename = Some("new".into());
    assert_eq!(clashes(&job), ["new"]);
}

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    fn mode(p: &Path) -> u32 {
        p.symlink_metadata().expect("meta").permissions().mode() & 0o7777
    }

    /// The copy is complete but the original cannot go: it stays, and the job says so.
    #[test]
    fn a_move_from_a_read_only_folder_keeps_the_original_and_says_so() {
        let d = Dir::new("read-only");
        let folder = d.at("src/d/deep");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).expect("chmod");
        // Root writes anywhere.
        if File::create(folder.join("probe")).is_ok() {
            return;
        }
        let text = transfer_far(&d.job(Operation::Move, &["src/d/deep/x"]));
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).expect("chmod");
        assert!(text.contains("copied, but not deleted"), "{text}");
        assert_eq!(d.read("dst/x"), "x");
        assert_eq!(d.read("src/d/deep/x"), "x");
    }

    fn transfer_far(job: &Job) -> String {
        go_far(job, &|| false, &mut |_, _| {})
            .expect("move")
            .notes
            .join("\n")
    }

    #[test]
    fn links_are_copied_as_links_and_their_targets_stay() {
        let d = Dir::new("links");
        d.write("outside", "outside");
        symlink(d.at("outside"), d.at("src/d/file")).expect("link");
        symlink("../nothing", d.at("src/d/broken")).expect("link");
        symlink(d.at("src"), d.at("src/d/loop")).expect("link");
        // Over an existing link: the link is replaced, not what it points to.
        fs::create_dir(d.at("dst/d")).expect("dir");
        symlink(d.at("outside"), d.at("dst/d/in.txt")).expect("link");

        go_far(
            &d.job(Operation::Move, &["src/d"]),
            &|| false,
            &mut |_, _| {},
        )
        .expect("move");
        assert_eq!(
            fs::read_link(d.at("dst/d/broken")).expect("link"),
            Path::new("../nothing")
        );
        assert_eq!(
            fs::read_link(d.at("dst/d/loop")).expect("link"),
            d.at("src")
        );
        assert_eq!(d.read("outside"), "outside");
        assert_eq!(d.read("dst/d/in.txt"), "inner");
        assert!(!d.at("src/d").exists());
    }

    #[test]
    fn a_way_through_a_link_does_not_hide_the_same_place() {
        let d = Dir::new("alias");
        symlink(d.at("src"), d.at("alias")).expect("link");
        symlink(d.at("src/d/deep"), d.at("alias-deep")).expect("link");
        let before = d.all();
        for (source, target) in [("src/a.txt", "alias"), ("src/d", "alias-deep")] {
            let job = Job {
                target: d.at(target),
                ..d.job(Operation::Move, &[source])
            };
            message(go(&job));
            assert_eq!(d.all(), before);
            assert_eq!(d.read("src/a.txt"), "aaa");
        }
        // A folder is not merged through a link to another one.
        symlink(d.at("src"), d.at("dst/d")).expect("link");
        assert!(message(go(&d.job(Operation::Copy, &["src/d"]))).contains("is not a folder"));
    }

    #[test]
    fn rights_are_kept_also_of_a_read_only_folder() {
        let d = Dir::new("modes");
        fs::set_permissions(d.at("src/a.txt"), fs::Permissions::from_mode(0o4640)).expect("mode");
        fs::set_permissions(d.at("src/d"), fs::Permissions::from_mode(0o555)).expect("mode");
        go(&d.job(Operation::Copy, &["src/a.txt", "src/d"])).expect("copy");
        assert_eq!(mode(&d.at("dst/a.txt")), 0o640);
        assert_eq!(mode(&d.at("dst/d")), 0o555);
        assert_eq!(d.read("dst/d/in.txt"), "inner");
        for p in ["src/d", "dst/d"] {
            fs::set_permissions(d.at(p), fs::Permissions::from_mode(0o755)).expect("mode");
        }
    }

    /// A pipe would block the copy for ever.
    #[test]
    fn a_pipe_is_left_where_it_is() {
        let d = Dir::new("pipe");
        // The command: rustix has no mknodat on macOS.
        let made = std::process::Command::new("mkfifo")
            .arg(d.at("src/d/pipe"))
            .status()
            .expect("mkfifo");
        assert!(made.success(), "mkfifo {made}");
        let job = d.job(Operation::Move, &["src/d"]);
        let report = go_far(&job, &|| false, &mut |_, _| {}).expect("move");
        assert!(report.notes[0].contains("left out"), "{report:?}");
        assert!(d.at("src/d/pipe").symlink_metadata().is_ok());
        assert!(!d.at("src/d/in.txt").exists() && !d.at("dst/d/pipe").exists());
    }

    /// No right to write in the target: an error, the source stays (root may write anywhere).
    #[test]
    fn a_target_without_rights_keeps_the_source() {
        if rustix::process::geteuid().is_root() {
            return;
        }
        let d = Dir::new("denied");
        fs::set_permissions(d.at("dst"), fs::Permissions::from_mode(0o555)).expect("mode");
        let before = d.all();
        message(go(&d.job(Operation::Move, &["src/a.txt", "src/d"])));
        assert_eq!(d.all(), before);
        fs::set_permissions(d.at("dst"), fs::Permissions::from_mode(0o755)).expect("mode");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_move_to_another_file_system_copies_and_deletes() {
        let d = Dir::new("disks");
        let shm = PathBuf::from(format!("/dev/shm/tg-local-copy-{}", std::process::id()));
        if fs::create_dir(&shm).is_err() {
            return;
        }
        let job = Job {
            target: shm.clone(),
            ..d.job(Operation::Move, &["src/a.txt", "src/d"])
        };
        let result = go(&job);
        let moved = fs::read_to_string(shm.join("d/deep/x"));
        let _ = fs::remove_dir_all(&shm);
        result.expect("move");
        assert_eq!(moved.expect("moved"), "x");
        assert_eq!(d.all(), ["dst", "src"]);
    }
}

/// On Windows a colon in the new name would replace the whole folder (`C:x`) or write an
/// alternate data stream (`a:b`); both are refused and nothing is copied.
#[cfg(windows)]
#[test]
fn copy_under_a_new_name_refuses_a_colon_on_windows() {
    let d = Dir::new("as-colon");
    for bad in ["C:x", "a:b"] {
        let job = Job {
            existing: Existing::Refuse,
            rename: Some(OsString::from(bad)),
            ..d.job(Operation::Copy, &["src/a.txt"])
        };
        assert!(go(&job).is_err(), "{bad} must be refused");
    }
    assert_eq!(d.read("src/a.txt"), "aaa");
}
