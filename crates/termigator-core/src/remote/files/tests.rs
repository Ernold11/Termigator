//! Headless tests of [`FilesService`]: the listing / op / follow / edit / upload / side
//! decisions and their effects, with a fake binary-lookup environment (no ssh, no Qt, no
//! processes).

use std::cell::Cell;
use std::time::{Duration, SystemTime};

use super::*;

/// `which` finds everything; no ControlMaster options (no control directory needed).
fn fake_env() -> Env {
    Env {
        which: Box::new(|n| Some(format!("/usr/bin/{n}"))),
        control_dir: None,
        home: None,
    }
}

fn conn(host: &str) -> Value {
    Value::from_json(&serde_json::json!({"label": "box", "host": host, "user": "u"}))
}

/// A `ls -lAn` listing of /srv: one folder, one file.
const LS_OUT: &[u8] =
    b"/srv\ndrwxr-xr-x 1 u g 0 Jan  1 00:00 sub\n-rw-r--r-- 1 u g 5 Jan  1 00:00 a.txt\n";

/// The `Run` effects of `fx`, with their tokens.
fn runs(fx: &[FilesEffect]) -> Vec<(u64, &RunPurpose)> {
    fx.iter()
        .filter_map(|e| match e {
            FilesEffect::Run { token, purpose, .. } => Some((*token, purpose)),
            _ => None,
        })
        .collect()
}

fn says(fx: &[FilesEffect]) -> Vec<String> {
    fx.iter()
        .filter_map(|e| match e {
            FilesEffect::Say(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

/// The `SideRun` effects of `fx`, with their tokens and purposes.
fn side_runs(fx: &[FilesEffect]) -> Vec<(u64, &SideStat)> {
    fx.iter()
        .filter_map(|e| match e {
            FilesEffect::SideRun { token, what, .. } => Some((*token, what)),
            _ => None,
        })
        .collect()
}

/// The `Enqueue` effects of `fx`.
fn enqueues(fx: &[FilesEffect]) -> Vec<&TransferJob> {
    fx.iter()
        .filter_map(|e| match e {
            FilesEffect::Enqueue { job, .. } => Some(job),
            _ => None,
        })
        .collect()
}

/// A service bound to `conn("h")` and listed into `/srv` (one folder `sub`, one file
/// `a.txt`): the rows are `..`, `sub` (1), `a.txt` (2).
fn listed_service(ctx: &FilesCtx<'_>, store: &mut Value) -> FilesService {
    let mut svc = FilesService::new();
    let fx = svc.set_target(store, Some(&conn("h")), "box", true, ctx);
    let [(token, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let _ = svc.command_done(ctx, store, token, 0, LS_OUT, b"", true, "", "");
    svc
}

/// The fingerprint of the fresh download, then of a changed working copy.
fn changing_fingerprint() -> impl Fn(&Path) -> Option<Fingerprint> {
    let calls = Cell::new(0u32);
    move |_| {
        let n = calls.get();
        calls.set(n + 1);
        if n == 0 {
            Some((5, "first".to_owned()))
        } else {
            Some((7, "second".to_owned()))
        }
    }
}

fn observed(path: &Path, mtime: SystemTime, len: u64) -> (PathBuf, Option<(SystemTime, u64)>) {
    (path.to_path_buf(), Some((mtime, len)))
}

/// The last stderr line is the message; an empty one falls back to the exit code.
#[test]
fn err_text_is_the_last_line_or_the_exit_code() {
    assert_eq!(
        err_text(b"warning\nPermission denied\n", 1),
        "Permission denied"
    );
    assert_eq!(err_text(b"  \n", 3), "failed (exit 3)");
    assert_eq!(err_text(b"", 124), "failed (exit 124)");
}

/// The status line counts what is shown and what the folder has, folders included.
#[test]
fn listing_status_counts_shown_total_and_folders() {
    let entry = |name: &str, is_dir: bool| RemoteEntry {
        name: name.as_bytes().to_vec(),
        is_dir,
        is_link: false,
        size: 1,
        mode: "-rw-r--r--".to_owned(),
        mtime: "2026-01-01 00:00".to_owned(),
        link_target: Vec::new(),
        owner: "u:g".to_owned(),
    };
    let entries = [entry("a", true), entry("b", false), entry(".c", false)];
    assert_eq!(
        listing_status("box", b"/srv", 2, &entries),
        "box · /srv — 2 shown (3 total, 1 dir(s))"
    );
}

/// One listing finished successfully: the model reset, the path bar and the status line,
/// and the remembered folder written to the store.
#[test]
fn listing_ok_repopulates_and_sets_cwd() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut svc = FilesService::new();
    let mut store = Value::Map(Vec::new());

    let fx = svc.set_target(&mut store, Some(&conn("h")), "box", true, &ctx);
    assert!(fx.contains(&FilesEffect::SetHasTarget(true)));
    assert_eq!(
        says(&fx),
        vec!["box: ready.".to_owned(), "Listing home…".to_owned()]
    );
    let [(token, purpose)] = runs(&fx)[..] else {
        panic!("one Run: {fx:?}");
    };
    assert_eq!(purpose, &RunPurpose::List(b".".to_vec()));

    let fx = svc.command_done(&ctx, &mut store, token, 0, LS_OUT, b"", true, "", "");
    assert_eq!(
        fx,
        vec![
            FilesEffect::SetBusy(false),
            FilesEffect::SetAuthRequired(false),
            FilesEffect::SetListingError(String::new()),
            FilesEffect::Repopulate,
            FilesEffect::SetCwd("/srv".to_owned()),
            FilesEffect::Say("box · /srv — 2 shown (2 total, 1 dir(s))".to_owned()),
        ]
    );
    assert_eq!(svc.cwd(), b"/srv");
    assert_eq!(svc.rows().len(), 3, "\"..\" first, then the two entries");
    assert_eq!(
        panel::last_folder(&store, "u@h:22"),
        b"/srv".to_vec(),
        "remembered"
    );
}

/// The remembered folder of a host is gone: the panel lists home instead.
#[test]
fn listing_failed_with_a_remembered_folder_gone_runs_home() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut svc = FilesService::new();
    let mut store = Value::Map(Vec::new());
    panel::remember_last(&mut store, "u@h:22", b"/gone");

    let fx = svc.set_target(&mut store, Some(&conn("h")), "box", true, &ctx);
    let [(token, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let fx = svc.command_done(
        &ctx,
        &mut store,
        token,
        1,
        b"",
        b"cd: /gone: No such file",
        true,
        "",
        "",
    );
    assert_eq!(fx[0], FilesEffect::SetBusy(false), "{fx:?}");
    assert_eq!(says(&fx), vec!["Listing home…".to_owned()]);
    assert_eq!(runs(&fx).len(), 1);
    assert_eq!(runs(&fx)[0].1, &RunPurpose::List(b".".to_vec()));
}

/// The server wanted a password: the panel asks for it.
#[test]
fn auth_failure_sets_auth_required_and_says() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut svc = FilesService::new();
    let mut store = Value::Map(Vec::new());
    let fx = svc.set_target(&mut store, Some(&conn("h")), "box", true, &ctx);
    let [(token, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let fx = svc.command_done(
        &ctx,
        &mut store,
        token,
        255,
        b"",
        b"Permission denied, please try again.",
        true,
        "",
        "",
    );
    assert_eq!(
        fx,
        vec![
            FilesEffect::SetBusy(false),
            FilesEffect::SetAuthRequired(true),
            FilesEffect::Say(super::AUTH_REQUIRED_TEXT.to_owned()),
        ]
    );
}

/// The first listing failed and the host is not marked Windows (yet): the same listing is
/// run again through the Windows commands.
#[test]
fn first_listing_failure_probes_windows() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut svc = FilesService::new();
    let mut store = Value::Map(Vec::new());
    let fx = svc.set_target(&mut store, Some(&conn("h")), "box", true, &ctx);
    let [(token, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let fx = svc.command_done(
        &ctx,
        &mut store,
        token,
        1,
        b"",
        b"sh: ls: not found",
        true,
        "",
        "",
    );
    assert_eq!(says(&fx), Vec::<String>::new(), "nothing said yet");
    let [(t2, purpose)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    assert_ne!(t2, token, "a fresh token");
    assert!(
        matches!(purpose, RunPurpose::WinProbe { .. }),
        "{purpose:?}"
    );
    // The probe's argv runs the Windows listing (an encoded PowerShell script).
    let FilesEffect::Run { argv, .. } = &fx[fx.len() - 1] else {
        panic!("{fx:?}")
    };
    let line = String::from_utf8_lossy(&argv[argv.len() - 1]).into_owned();
    assert!(line.contains("EncodedCommand"), "{line}");

    // A successful probe marks the host and lists as Windows.
    let marker = crate::remote::listing::LS_MARKER;
    let out = format!(
        "{marker}\n/C:/Users/me\nF\ndrwxr-xr-x\u{0}0\u{0}2026-01-01 00:00\u{0}u:g\u{0}sub\u{0}\u{0}"
    );
    let fx = svc.command_done(&ctx, &mut store, t2, 0, out.as_bytes(), b"", true, "", "");
    assert!(fx.contains(&FilesEffect::Repopulate), "{fx:?}");
    assert!(svc.is_windows(), "marked");
    assert_eq!(svc.cwd(), b"/C:/Users/me");
}

/// An op succeeded: the folder is listed again; it failed: the prefix names it.
#[test]
fn op_success_refreshes_and_op_failure_says_the_prefix() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut svc = FilesService::new();
    let mut store = Value::Map(Vec::new());
    let fx = svc.set_target(&mut store, Some(&conn("h")), "box", true, &ctx);
    let [(token, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let _ = svc.command_done(&ctx, &mut store, token, 0, LS_OUT, b"", true, "", "");

    let fx = svc.mkdir(&ctx, " newdir ");
    let [(t2, purpose)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    assert_eq!(purpose, &RunPurpose::Op("Could not create the folder"));

    let fx = svc.command_done(&ctx, &mut store, t2, 0, b"", b"", true, "", "");
    assert_eq!(
        fx[0],
        FilesEffect::SetBusy(false),
        "then the refresh listing: {fx:?}"
    );
    assert_eq!(runs(&fx).len(), 1, "a refresh Run: {fx:?}");
    assert_eq!(
        runs(&fx)[0].1,
        &RunPurpose::List(b"/srv".to_vec()),
        "{fx:?}"
    );
    let [(t2r, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let _ = svc.command_done(&ctx, &mut store, t2r, 0, LS_OUT, b"", true, "", "");

    let fx = svc.mkdir(&ctx, "other");
    let [(t3, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let fx = svc.command_done(
        &ctx,
        &mut store,
        t3,
        1,
        b"",
        b"mkdir: cannot create directory 'other'",
        true,
        "",
        "",
    );
    assert_eq!(
        fx,
        vec![
            FilesEffect::SetBusy(false),
            FilesEffect::Say(
                "Could not create the folder: mkdir: cannot create directory 'other'".to_owned()
            ),
        ]
    );
}

/// A completion for a token nobody knows is ignored; so is the result of an earlier
/// target's command.
#[test]
fn late_and_stale_completions_are_ignored() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut svc = FilesService::new();
    let mut store = Value::Map(Vec::new());

    assert!(
        svc.command_done(&ctx, &mut store, 999, 0, LS_OUT, b"", true, "", "")
            .is_empty()
    );

    let fx = svc.set_target(&mut store, Some(&conn("a")), "a", true, &ctx);
    let [(t1, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    // The panel switched to another host while the first command is still running
    // (active=false: no new listing while the slot is busy).
    let fx = svc.set_target(&mut store, Some(&conn("b")), "b", false, &ctx);
    assert_eq!(runs(&fx), Vec::<(u64, &RunPurpose)>::new(), "{fx:?}");
    let fx = svc.command_done(&ctx, &mut store, t1, 0, LS_OUT, b"", false, "", "");
    assert_eq!(fx, vec![FilesEffect::SetBusy(false)], "stale: dropped");
    assert_eq!(svc.cwd(), b"", "nothing applied");
    // The new target's command still works.
    let fx = svc.set_target(&mut store, Some(&conn("b")), "b", true, &ctx);
    let [(t2, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let fx = svc.command_done(&ctx, &mut store, t2, 0, LS_OUT, b"", true, "", "");
    assert!(fx.contains(&FilesEffect::Repopulate), "{fx:?}");
    assert_eq!(svc.cwd(), b"/srv");
}

/// The R21 follow scenario through the service: two tabs, browsing elsewhere pauses tab A,
/// the other tab goes to its own terminal folder, back to A to the folder Files showed.
#[test]
fn follow_scenarios_through_the_service() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut svc = FilesService::new();
    let mut store = Value::Map(Vec::new());
    let fx = svc.set_target(&mut store, Some(&conn("h")), "box", true, &ctx);
    let [(t, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let _ = svc.command_done(&ctx, &mut store, t, 0, LS_OUT, b"", true, "", "");

    // Tab 1 active; its shell reported /srv already (the listing above).
    let fx = svc.activate_tab(&ctx, 1);
    assert_eq!(fx, vec![FilesEffect::FollowChanged]);
    assert!(svc.follow_on());

    // The user went to /etc: paused, the local pane hears about it.
    let fx = svc.user_navigated();
    assert_eq!(
        fx,
        vec![FilesEffect::FollowChanged, FilesEffect::NavigatedByUser]
    );
    assert!(!svc.follow_on() && svc.follow_paused());

    // Tab 2: a new tab, no terminal folder of its own yet — nothing to go to.
    let fx = svc.activate_tab(&ctx, 2);
    assert_eq!(fx, vec![FilesEffect::FollowChanged]);
    assert!(svc.follow_on() && !svc.follow_paused());

    // Tab 2's shell reports /tmp: Files follows it.
    let fx = svc.terminal_reported(&ctx, "/tmp");
    assert_eq!(fx[0], FilesEffect::FollowChanged, "{fx:?}");
    assert_eq!(says(&fx), vec!["Listing /tmp…".to_owned()]);
    assert_eq!(runs(&fx)[0].1, &RunPurpose::List(b"/tmp".to_vec()));
    // The listing completes (the folder moves while tab 2 is active).
    let [(t, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let _ = svc.command_done(
        &ctx,
        &mut store,
        t,
        0,
        b"/tmp\n-rw-r--r-- 1 u g 5 Jan  1 00:00 f\n",
        b"",
        true,
        "",
        "",
    );
    assert_eq!(svc.cwd(), b"/tmp");

    // Back to tab 1: the folder Files showed there ("..-less /srv"), and the pause kept.
    let fx = svc.activate_tab(&ctx, 1);
    assert_eq!(fx[0], FilesEffect::FollowChanged, "{fx:?}");
    assert_eq!(says(&fx), vec!["Listing /srv…".to_owned()]);
    assert_eq!(runs(&fx)[0].1, &RunPurpose::List(b"/srv".to_vec()));
    assert!(!svc.follow_on() && svc.follow_paused());
    let [(t, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let _ = svc.command_done(&ctx, &mut store, t, 0, LS_OUT, b"", true, "", "");

    // A cd in tab 1 to another folder ends the pause.
    let fx = svc.terminal_reported(&ctx, "/var");
    assert!(svc.follow_on() && !svc.follow_paused());
    assert_eq!(runs(&fx)[0].1, &RunPurpose::List(b"/var".to_vec()));
}

/// The Follow button: on goes to the terminal's folder at once, off stops following.
#[test]
fn set_follow_through_the_service() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut svc = FilesService::new();
    let mut store = Value::Map(Vec::new());
    let fx = svc.set_target(&mut store, Some(&conn("h")), "box", true, &ctx);
    let [(t, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let _ = svc.command_done(&ctx, &mut store, t, 0, LS_OUT, b"", true, "", "");

    let fx = svc.set_follow(&ctx, false);
    assert_eq!(fx, vec![FilesEffect::FollowChanged]);
    let fx = svc.terminal_reported(&ctx, "/var");
    assert_eq!(
        fx,
        vec![FilesEffect::FollowChanged],
        "no report follows while off"
    );
    let fx = svc.set_follow(&ctx, true);
    assert_eq!(fx[0], FilesEffect::FollowChanged);
    assert_eq!(says(&fx), vec!["Listing /var…".to_owned()], "at once");
    assert_eq!(runs(&fx)[0].1, &RunPurpose::List(b"/var".to_vec()));
}

// ---- 5b-3: transfers -------------------------------------------------------------------------

/// The clash question and the clash names (moved from the adapter's helpers).
#[test]
fn clash_questions_and_names() {
    let names: Vec<String> = (1..=12).map(|i| format!("f{i}")).collect();
    let q = clash_question(&names, "/srv");
    assert!(
        q.starts_with("12 item(s) already exist in /srv:\n  • f1\n"),
        "{q}"
    );
    assert!(
        q.contains("  • f10\n  …\n\nOverwrite them, or skip them?"),
        "{q}"
    );
    assert!(!q.contains("f11"), "{q}");
    let one = clash_question(&names[..1], "/srv");
    assert_eq!(
        one,
        "1 item(s) already exist in /srv:\n  • f1\n\nOverwrite them, or skip them?"
    );

    let there = [
        RemoteEntry {
            name: b"a.txt".to_vec(),
            is_dir: false,
            is_link: false,
            size: 1,
            mode: "-rw-r--r--".to_owned(),
            mtime: "2026-01-01 00:00".to_owned(),
            link_target: Vec::new(),
            owner: "u:g".to_owned(),
        },
        RemoteEntry {
            name: b"conf".to_vec(),
            is_dir: true,
            is_link: false,
            size: 1,
            mode: "-rw-r--r--".to_owned(),
            mtime: "2026-01-01 00:00".to_owned(),
            link_target: Vec::new(),
            owner: "u:g".to_owned(),
        },
    ];
    let paths = ["/tmp/x/a.txt", "/tmp/x/b.txt", "/home/u/conf"].map(String::from);
    assert_eq!(upload_clash_names(&paths, &there), ["a.txt", "conf"]);
    assert!(upload_clash_names(&paths, &[]).is_empty());
}

/// An upload into the shown folder queues right away; `skip_clashes` leaves out what the
/// listing already has.
#[test]
fn upload_paths_enqueue_or_skip() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);
    let is_dir = |_: &Path| false;

    let fx = svc.upload_paths(&ctx, vec!["/tmp/a.txt".to_owned()], -1, false, is_dir);
    let jobs = enqueues(&fx);
    assert_eq!(jobs.len(), 1, "{fx:?}");
    assert!(jobs[0].upload);
    assert_eq!(
        jobs[0].remote,
        b"/srv/".to_vec(),
        "the bare folder; scp appends the name"
    );
    assert_eq!(jobs[0].local, PathBuf::from("/tmp/a.txt"));
    assert_eq!(jobs[0].purpose, "upload:1");

    // The same name is already in the listing: skipped, nothing queued.
    let fx = svc.upload_paths(&ctx, vec!["/tmp/a.txt".to_owned()], -1, true, is_dir);
    assert_eq!(enqueues(&fx).len(), 0, "{fx:?}");
    let fx = svc.upload_clashes(&["/tmp/a.txt".to_owned()], -1);
    assert_eq!(
        fx,
        "1 item(s) already exist in /srv:\n  • a.txt\n\nOverwrite them, or skip them?"
    );
}

/// An upload into another folder is listed first; clashes are asked about
/// (`AskClash`), and the answer starts the checked upload.
#[test]
fn upload_check_asks_about_clashes() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);
    let is_dir = |_: &Path| false;

    // `sub` is row 1: an upload into it is not the listed folder → the check listing.
    let fx = svc.upload_paths(&ctx, vec!["/tmp/a.txt".to_owned()], 1, false, is_dir);
    assert_eq!(says(&fx), Vec::<String>::new(), "{fx:?}");
    let [(token, RunPurpose::UploadCheck { dir, paths })] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    assert_eq!(dir, &b"/srv/sub".to_vec());
    assert_eq!(paths, &["/tmp/a.txt".to_owned()]);

    // The check listing found the name: the user is asked, nothing queued yet.
    let out = b"/srv/sub\n-rw-r--r-- 1 u g 5 Jan  1 00:00 a.txt\n";
    let fx = svc.command_done(&ctx, &mut store, token, 0, out, b"", true, "", "");
    assert_eq!(
        fx,
        vec![
            FilesEffect::SetBusy(false),
            FilesEffect::AskClash {
                question: "1 item(s) already exist in /srv/sub:\n  • a.txt\n\nOverwrite them, or skip them?".to_owned(),
            },
        ],
        "{fx:?}"
    );
    let fx = svc.upload_checked(false, is_dir);
    let jobs = enqueues(&fx);
    assert_eq!(jobs.len(), 1, "{fx:?}");
    assert_eq!(jobs[0].remote, b"/srv/sub/".to_vec());
    assert_eq!(jobs[0].purpose, "upload:1");

    // A second answer has nothing to answer.
    assert!(svc.upload_checked(false, is_dir).is_empty());

    // A failed check listing uploads nothing.
    let fx = svc.upload_paths(&ctx, vec!["/tmp/b.txt".to_owned()], 1, false, is_dir);
    let [(token, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let fx = svc.command_done(
        &ctx,
        &mut store,
        token,
        1,
        b"",
        b"cd: /srv/sub: nope",
        true,
        "",
        "",
    );
    assert_eq!(
        says(&fx),
        vec!["Upload stopped: cannot list /srv/sub: cd: /srv/sub: nope".to_owned()],
        "{fx:?}"
    );
    assert!(svc.upload_checked(false, is_dir).is_empty());
}

/// A finished upload refreshes the shown folder; one whose folder the panel left does not.
#[test]
fn transfer_finished_refreshes_only_the_shown_folder() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);

    let fx = svc.enqueue_uploads(b"/srv", &["/tmp/x/f.txt".to_owned()], &[], |_: &Path| false);
    assert_eq!(enqueues(&fx)[0].purpose, "upload:1", "{fx:?}");
    let job = serde_json::json!({
        "state": "done", "upload": true, "plainLabel": "f.txt",
        "local": "/tmp/x/f.txt", "purpose": "upload:1", "error": ""
    });
    let fx = svc.transfer_finished(&ctx, &job, 1000, |_: &Path| None, |_: &Path| None);
    assert_eq!(
        says(&fx),
        vec!["Listing /srv…".to_owned()],
        "the shown folder is listed again: {fx:?}"
    );
    assert_eq!(runs(&fx)[0].1, &RunPurpose::List(b"/srv".to_vec()));
    let [(token, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let _ = svc.command_done(&ctx, &mut store, token, 0, LS_OUT, b"", true, "", "");

    // The panel went to another folder: the old ticket does not match any more.
    let fx = svc.navigate(&ctx, "/tmp");
    let [(token, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let _ = svc.command_done(
        &ctx,
        &mut store,
        token,
        0,
        b"/tmp\n-rw-r--r-- 1 u g 5 Jan  1 00:00 f\n",
        b"",
        true,
        "",
        "",
    );
    assert_eq!(svc.cwd(), b"/tmp");
    let job = serde_json::json!({
        "state": "done", "upload": true, "plainLabel": "f.txt",
        "local": "/tmp/x/f.txt", "purpose": "upload:1", "error": ""
    });
    let fx = svc.transfer_finished(&ctx, &job, 1001, |_: &Path| None, |_: &Path| None);
    assert_eq!(
        fx,
        Vec::<FilesEffect>::new(),
        "no refresh elsewhere: {fx:?}"
    );
}

// ---- 5b-3: edits -----------------------------------------------------------------------------

/// The edit flow: download → open (base stat, editing, editor) → local change seen → save
/// check → the server copy unchanged → the save is queued; a changed server copy becomes
/// a conflict question instead.
#[test]
fn edit_flow_download_then_save() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);

    let local = PathBuf::from("/tmp/termigator-test-edit/a.txt");
    let local_str = local.to_string_lossy().into_owned();
    let fp = changing_fingerprint();
    let meta = |_: &Path| Some((SystemTime::UNIX_EPOCH, 5u64));

    // Edit `a.txt` (row 2): the download is queued through the transfer queue.
    let fx = svc.edit_entry(2, local.clone());
    let jobs = enqueues(&fx);
    assert_eq!(jobs.len(), 1, "{fx:?}");
    assert!(!jobs[0].upload, "the download: {fx:?}");
    assert_eq!(jobs[0].purpose, "edit:1");
    assert_eq!(jobs[0].remote, b"/srv/a.txt".to_vec());

    // The download is done: the working copy opens (base stat, editing, editor).
    let job = serde_json::json!({
        "state": "done", "upload": false, "plainLabel": "✎ a.txt",
        "local": local_str, "purpose": "edit:1", "error": ""
    });
    let fx = svc.transfer_finished(&ctx, &job, 1000, &fp, meta);
    let [(token, SideStat::Base(base))] = side_runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    assert_eq!(*base, local);
    assert_eq!(
        fx.iter()
            .filter(|e| matches!(e, FilesEffect::SetEditing(true)))
            .count(),
        1,
        "{fx:?}"
    );
    let Some(FilesEffect::OpenEditor { path, ready }) = fx.get(2) else {
        panic!("{fx:?}")
    };
    assert_eq!(path, &local);
    assert_eq!(
        ready,
        "Editing a.txt — every save is uploaded back to h:/srv/a.txt"
    );
    // The edit download is a download too: it is said after the editor opened (the
    // "Editing …" status is the `OpenEditor` effect's `ready`, set by the adapter).
    assert_eq!(
        says(&fx),
        vec!["Downloaded ✎ a.txt → /tmp/termigator-test-edit/a.txt".to_owned()],
        "{fx:?}"
    );

    // The server copy as the base; a failed stat leaves no base.
    assert!(svc.side_stat_done(token, 0, b"server-stat").is_empty());
    assert_eq!(svc.edit_paths(), vec![local.clone()], "{fx:?}");

    // The first poll records what the download left; nothing is saved yet.
    let obs = [observed(&local, SystemTime::UNIX_EPOCH, 5)];
    let fx = svc.poll_edits(&ctx, 1000, &obs, &fp);
    assert!(fx.is_empty(), "{fx:?}");

    // The user saved: the change restarts the debounce (700 ms).
    let obs = [observed(
        &local,
        SystemTime::UNIX_EPOCH + Duration::from_secs(1),
        7,
    )];
    let fx = svc.poll_edits(&ctx, 1001, &obs, &fp);
    assert!(fx.is_empty(), "the debounce runs: {fx:?}");

    // After the debounce the fingerprint differs: the save is checked against the base.
    let fx = svc.poll_edits(&ctx, 2000, &obs, &fp);
    let [(check_token, SideStat::Check(up))] = side_runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    assert_eq!(up.local, local);
    assert_eq!(up.remote, b"/srv/a.txt".to_vec());

    // The server copy is still the base: the save is queued (as an upload).
    let fx = svc.side_stat_done(check_token, 0, b"server-stat");
    let jobs = enqueues(&fx);
    assert_eq!(jobs.len(), 1, "{fx:?}");
    assert!(jobs[0].upload, "{fx:?}");
    assert_eq!(jobs[0].purpose, format!("save:{local_str}"));
    assert_eq!(jobs[0].remote, b"/srv/a.txt".to_vec());
    assert_eq!(jobs[0].label, "✎ a.txt (save)".as_bytes().to_vec());

    // A save queued and lost: the bookkeeping goes, the poll sends it again later.
    let now = 2500;
    assert!(
        svc.enqueue_failed(&format!("save:{local_str}"), now)
            .is_empty()
    );
}

/// A save check against a changed server copy is held back and asked about;
/// `edit_overwrite` uploads it anyway.
#[test]
fn edit_save_conflict_is_asked_and_can_be_overwritten() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);
    let local = PathBuf::from("/tmp/termigator-test-edit/a.txt");
    let local_str = local.to_string_lossy().into_owned();
    let fp = changing_fingerprint();
    let meta = |_: &Path| Some((SystemTime::UNIX_EPOCH, 5u64));

    let _fx = svc.edit_entry(2, local.clone());
    let job = serde_json::json!({
        "state": "done", "upload": false, "plainLabel": "✎ a.txt",
        "local": local_str, "purpose": "edit:1", "error": ""
    });
    let fx = svc.transfer_finished(&ctx, &job, 1000, &fp, meta);
    let [(token, _)] = side_runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let _ = svc.side_stat_done(token, 0, b"server-stat");

    let obs = [observed(
        &local,
        SystemTime::UNIX_EPOCH + Duration::from_secs(1),
        7,
    )];
    let _ = svc.poll_edits(&ctx, 1001, &obs, &fp);
    let fx = svc.poll_edits(&ctx, 2000, &obs, &fp);
    let [(check_token, _)] = side_runs(&fx)[..] else {
        panic!("{fx:?}")
    };

    // The server copy changed since the file was opened: the save waits for the answer.
    let fx = svc.side_stat_done(check_token, 0, b"a-different-server-copy");
    assert_eq!(
        fx,
        vec![
            FilesEffect::Say("Not uploaded yet: a.txt changed on the server.".to_owned()),
            FilesEffect::EditConflict {
                question: "a.txt changed on the server since you opened it. Upload your save over it?\n\nCancel keeps the server copy; your next save asks again.".to_owned(),
                local: local_str.clone(),
            },
        ],
        "{fx:?}"
    );
    // "Overwrite": the save is queued after all.
    let fx = svc.edit_overwrite(local.clone());
    let jobs = enqueues(&fx);
    assert_eq!(jobs.len(), 1, "{fx:?}");
    assert_eq!(jobs[0].purpose, format!("save:{local_str}"));
    assert!(svc.edit_overwrite(local).is_empty(), "answered once");
}

/// A side answer for a token nobody knows (a cancelled run, the window gone) is ignored;
/// so is a second answer for the same token.
#[test]
fn stale_side_stat_is_ignored() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);

    assert!(svc.side_stat_done(999, 0, b"stat").is_empty());

    let local = PathBuf::from("/tmp/termigator-test-edit/a.txt");
    let _fx = svc.edit_entry(2, local.clone());
    let job = serde_json::json!({
        "state": "done", "upload": false, "plainLabel": "✎ a.txt",
        "local": local.to_string_lossy(), "purpose": "edit:1", "error": ""
    });
    let fx = svc.transfer_finished(&ctx, &job, 1000, changing_fingerprint(), |_: &Path| {
        Some((SystemTime::UNIX_EPOCH, 5u64))
    });
    let [(token, _)] = side_runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    assert!(svc.side_stat_done(token, 0, b"base").is_empty());
    assert!(
        svc.side_stat_done(token, 0, b"again").is_empty(),
        "one answer per token"
    );
}

/// A fake environment whose ssh commands share an app-managed ControlPersist connection
/// (the ControlPath directory is what a probe needs; `which` finds everything).
fn fake_env_shared() -> Env {
    Env {
        which: Box::new(|n| Some(format!("/usr/bin/{n}"))),
        control_dir: Some("/tmp/termigator-test-cm".to_owned()),
        home: None,
    }
}

/// A user probe answered: a switched terminal becomes `terminalUser` (and the listing
/// error is cleared); the login user or a probe of a host the panel left is nothing.
#[test]
fn user_probe_answers_become_terminal_user() {
    // The shape `ps` answers (a `sudo su func` session on a new pty below root 100).
    const SWITCHED: &[u8] = b"\
  1     0 Ss   root     systemd
100    50 Ss   tester   sh
101   100 S    tester   bash
102   101 S+   root     sudo
103   102 Ss   root     sudo
104   103 S    root     su
105   104 S+   func     bash
110   101 S    tester   sleep
";
    const LOGIN: &[u8] = b"\
100    50 Ss   tester   sh
101   100 Ss+  tester   -bash
";
    let env = fake_env_shared();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);

    let c = svc.conn().unwrap().clone();
    let fx = svc.probe_terminal_user(&ctx, &c, 100, "u@h:22");
    let [(token, SideStat::UserProbe { root, host })] = side_runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    assert_eq!(*root, 100);
    assert_eq!(host, "u@h:22");

    // A `sudo su func` session: terminalUser is set (the user-switch banner is cleared
    // only when the probe finds the login user again).
    let fx = svc.side_stat_done(token, 0, SWITCHED);
    assert_eq!(
        fx,
        vec![FilesEffect::UserProbed {
            json: r#"{"user":"func","login":"tester","pid":105,"root":100,"snippet":true}"#
                .to_owned(),
        }],
        "{fx:?}"
    );

    // The login user's own shell: nothing (back to the login user).
    let fx = svc.probe_terminal_user(&ctx, &c, 100, "u@h:22");
    let [(token, _)] = side_runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let fx = svc.side_stat_done(token, 0, LOGIN);
    assert_eq!(
        fx,
        vec![
            FilesEffect::SetListingError(String::new()),
            FilesEffect::UserProbed {
                json: String::new(),
            },
        ],
        "{fx:?}"
    );

    // A probe of another host (the panel switched meanwhile) is dropped.
    let fx = svc.probe_terminal_user(&ctx, &c, 100, "other:22");
    let [(token, _)] = side_runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let _ = svc.set_target(&mut store, Some(&conn("z")), "z", false, &ctx);
    assert!(
        svc.side_stat_done(token, 0, SWITCHED).is_empty(),
        "a stale host's probe"
    );
}
