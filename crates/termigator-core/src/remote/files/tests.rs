//! Headless tests of [`FilesService`]: the listing / op / follow / edit / upload / side
//! decisions and their effects, with a fake binary-lookup environment (no ssh, no Qt, no
//! processes).

use std::cell::Cell;
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value as J;

use super::edit::is_executable_on;
use super::transfer::name_escapes;
use super::*;
use crate::remote::panel::Fingerprint;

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
    listed_with(ctx, store, LS_OUT)
}

/// Like [`listed_service`], with the listing output chosen by the test.
fn listed_with(ctx: &FilesCtx<'_>, store: &mut Value, out: &[u8]) -> FilesService {
    let mut svc = FilesService::new();
    let fx = svc.set_target(store, Some(&conn("h")), "box", true, ctx);
    let [(token, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let _ = svc.command_done(ctx, store, token, 0, out, b"", true, "", "");
    svc
}

#[test]
fn row_info_distinguishes_invalid_bytes_from_a_literal_replacement_character() {
    let launch = Value::Null;
    let env = fake_env();
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let svc = listed_with(
        &ctx,
        &mut store,
        b"/srv\n-rw-r--r-- 1 u g 5 Jan  1 00:00 a\xff\n-rw-r--r-- 1 u g 9 Jan  1 00:00 a\xef\xbf\xbd\n",
    );
    let rows: Vec<J> = (1..=2)
        .map(|r| serde_json::from_str(&svc.row_info(r)).expect("row"))
        .collect();
    assert!(rows.iter().all(|row| row["name"] == "a�"));
    assert_eq!(
        rows.iter().find(|row| row["size"] == 5).expect("invalid")["lossyName"],
        true
    );
    assert_eq!(
        rows.iter().find(|row| row["size"] == 9).expect("literal")["lossyName"],
        false
    );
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
        hidden: name.starts_with('.'),
    };
    let entries = [entry("a", true), entry("b", false), entry(".c", false)];
    assert_eq!(
        listing_status("box", "/srv", 2, &entries),
        "box · /srv — 2 shown (3 total, 1 dir(s))"
    );
}

/// The host resource command's output (CPU %, network, meminfo, df) becomes the footer's JSON.
#[test]
fn host_resource_output_is_parsed_into_json() {
    let out = b"MemTotal:        8388608 kB\nMemAvailable:    4194304 kB\n/dev/sda1 100000000 50000000 25165824 67% /\nCPU 23.42\nNET 1258291 314573\n";
    let stats = parse_resource_output(out).expect("stats");
    assert_eq!(
        stats,
        ResourceStats {
            cpu: 23.4,
            ram_used: 4.0,
            ram_total: 8.0,
            disk_free: 24.0,
            disk_total: 95.4,
            net_rx: 1258291.0,
            net_tx: 314573.0,
        }
    );
    let json: serde_json::Value = serde_json::from_str(&stats.json()).expect("json");
    assert_eq!(json["cpu"], 23.4);
    assert_eq!(json["ramUsed"], 4.0);
    assert_eq!(json["ramTotal"], 8.0);
    assert_eq!(json["diskFree"], 24.0);
    assert_eq!(json["diskTotal"], 95.4);
    assert_eq!(json["netRx"], 1258291.0);
    assert_eq!(json["netTx"], 314573.0);
    assert!(parse_resource_output(b"not a resource report\n").is_none());
}

/// Local `/proc/stat` and `/proc/net/dev` parsing, and CPU / network deltas against the
/// previous sample.
#[test]
fn local_resource_sample_parses_proc_and_deltas() {
    assert_eq!(
        parse_proc_stat("cpu  100 0 100 700 100 0 0 0 0 0\ncpu0 1 2 3 4\n"),
        Some((800, 1000))
    );
    assert!(parse_proc_stat("cpu 1 2\n").is_none());
    let net = "Inter-|   Receive |  Transmit\n face |bytes packets errs drop fifo frame compressed multicast|bytes packets errs drop fifo colls carrier compressed\n    lo: 100 1 0 0 0 0 0 0 50 1 0 0 0 0 0 0\n  eth0: 1000 2 0 0 0 0 0 0 500 2 0 0 0 0 0 0\n";
    assert_eq!(parse_proc_net_dev(net), Some((1100, 550)));

    let t0 = Instant::now();
    let sample = |at: Instant, cpu_idle, cpu_total, net_rx, net_tx| LocalResourceSample {
        counters: ResourceCounters {
            cpu_idle,
            cpu_total,
            net_rx,
            net_tx,
        },
        total_kb: 8 * 1024 * 1024,
        avail_kb: 4 * 1024 * 1024,
        disk_free: 20 * 1024 * 1024 * 1024,
        disk_total: 100 * 1024 * 1024 * 1024,
        at,
    };
    let prev = sample(t0, 800, 1000, 1100, 550);
    let curr = sample(t0 + Duration::from_secs(2), 880, 1300, 4100, 1550);
    let stats = local_resource_stats(Some(&prev), &curr);
    assert_eq!(stats.cpu, 73.3);
    assert_eq!(stats.net_rx, 1500.0);
    assert_eq!(stats.net_tx, 500.0);
    assert_eq!(stats.ram_used, 4.0);
    assert_eq!(stats.ram_total, 8.0);
    assert_eq!(stats.disk_free, 20.0);
    assert_eq!(stats.disk_total, 100.0);
    let first = local_resource_stats(None, &curr);
    assert_eq!((first.cpu, first.net_rx, first.net_tx), (0.0, 0.0, 0.0));
}

/// The service keeps the previous local sample: the next answer is a delta against it.
#[test]
fn local_resources_keep_previous_sample_in_the_service() {
    let mut svc = FilesService::new();
    let t0 = Instant::now();
    let sample = |at: Instant, net_rx: u64| LocalResourceSample {
        counters: ResourceCounters {
            cpu_idle: 800,
            cpu_total: 1000,
            net_rx,
            net_tx: 0,
        },
        total_kb: 8 * 1024 * 1024,
        avail_kb: 4 * 1024 * 1024,
        disk_free: 20 * 1024 * 1024 * 1024,
        disk_total: 100 * 1024 * 1024 * 1024,
        at,
    };
    let first = svc.local_resources_done(0, Some(sample(t0, 0)));
    assert!(matches!(
        first.as_slice(),
        [FilesEffect::SetResources(Some(_))]
    ));
    let next = svc.local_resources_done(0, Some(sample(t0 + Duration::from_secs(1), 1024)));
    match next.as_slice() {
        [FilesEffect::SetResources(Some(stats))] => assert_eq!(stats.net_rx, 1024.0),
        other => panic!("{other:?}"),
    }
}

/// A failed resource read (no sample, or a host command that fails / prints garbage) keeps the
/// last good stats on screen instead of flashing "—"; a target change still clears them.
#[test]
fn failed_resource_refresh_keeps_the_last_stats() {
    // The footer reads only over a shared connection.
    let env = Env {
        control_dir: Some("/run/user/1/termigator".to_owned()),
        ..fake_env()
    };
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut svc = FilesService::new();
    let mut store = Value::Map(Vec::new());
    let _ = svc.set_target(&mut store, Some(&conn("h")), "box", false, &ctx);
    let out = b"MemTotal:        8388608 kB\nMemAvailable:    4194304 kB\n/dev/sda1 100000000 50000000 25165824 67% /\nCPU 23.42\nNET 1258291 314573\n";
    let fx = svc.refresh_resources(&ctx);
    let [(token, _)] = side_runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let fx = svc.side_stat_done(token, 0, out);
    assert!(matches!(
        fx.as_slice(),
        [FilesEffect::SetResources(Some(_))]
    ));
    let first = svc.resources().expect("stats");
    for (rc, out) in [
        (1, b"cd: gone".as_slice()),
        (0, b"not a resource report\n".as_slice()),
    ] {
        let fx = svc.refresh_resources(&ctx);
        let [(token, _)] = side_runs(&fx)[..] else {
            panic!("{fx:?}")
        };
        let fx = svc.side_stat_done(token, rc, out);
        assert!(fx.is_empty(), "failed refresh emitted {fx:?}");
        assert_eq!(svc.resources(), Some(first));
    }
    let _ = svc.set_target(&mut store, None, "", false, &ctx);
    assert_eq!(svc.resources(), None);
}

/// The local worker's failed read (no sample) keeps the last stats too; a first failed read
/// leaves no data rather than emitting a clear.
#[test]
fn failed_local_resource_sample_keeps_the_last_stats() {
    let mut svc = FilesService::new();
    assert!(svc.local_resources_done(0, None).is_empty());
    assert_eq!(svc.resources(), None);
    let sample = LocalResourceSample {
        counters: ResourceCounters {
            cpu_idle: 800,
            cpu_total: 1000,
            net_rx: 0,
            net_tx: 0,
        },
        total_kb: 8 * 1024 * 1024,
        avail_kb: 4 * 1024 * 1024,
        disk_free: 20 * 1024 * 1024 * 1024,
        disk_total: 100 * 1024 * 1024 * 1024,
        at: Instant::now(),
    };
    let fx = svc.local_resources_done(0, Some(sample));
    let first = match fx.as_slice() {
        [FilesEffect::SetResources(Some(stats))] => *stats,
        other => panic!("{other:?}"),
    };
    assert_eq!(svc.resources(), Some(first));
    let fx = svc.local_resources_done(0, None);
    assert!(fx.is_empty(), "failed local sample emitted {fx:?}");
    assert_eq!(svc.resources(), Some(first));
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
        fx[..2],
        [
            FilesEffect::SetBusy(false),
            FilesEffect::Say(
                "Could not create the folder: mkdir: cannot create directory 'other'".to_owned()
            ),
        ]
    );
    let [(_, purpose)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    assert_eq!(purpose, &RunPurpose::List(b"/srv".to_vec()));
}

/// Commander C4.1: copying and moving on the same host is one cp / mv command on the panel's
/// connection, then the folder lists again (like delete).
#[test]
fn host_transfer_runs_cp_or_mv_and_refreshes() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);

    // A refused source is said with the prefix and starts nothing.
    let fx = svc.host_transfer(&ctx, false, vec![b"/".to_vec()], b"/srv/dst".to_vec());
    assert!(
        says(&fx)
            .first()
            .is_some_and(|s| s.starts_with("Could not copy: ")),
        "{fx:?}"
    );
    assert!(runs(&fx).is_empty(), "{fx:?}");

    let fx = svc.host_transfer(
        &ctx,
        false,
        vec![b"/srv/a.txt".to_vec(), b"/srv/sub b".to_vec()],
        b"/srv/dst".to_vec(),
    );
    let FilesEffect::Run {
        token,
        argv,
        purpose,
    } = &fx[0]
    else {
        panic!("{fx:?}");
    };
    assert_eq!(purpose, &RunPurpose::Op("Could not copy"));
    let line = String::from_utf8_lossy(argv.last().expect("command")).into_owned();
    // What it does is tested on real folders in `tests/remote_listing.rs`.
    assert!(
        line.starts_with("exec sh -c ") && line.ends_with(" sh /srv/dst 0 /srv/a.txt '/srv/sub b'"),
        "{line}"
    );
    let fx = svc.command_done(&ctx, &mut store, *token, 0, b"", b"", true, "", "");
    assert_eq!(fx[0], FilesEffect::SetBusy(false));
    let [(refresh, purpose)] = runs(&fx)[..] else {
        panic!("{fx:?}");
    };
    assert_eq!(purpose, &RunPurpose::List(b"/srv".to_vec()));
    let _ = svc.command_done(&ctx, &mut store, refresh, 0, LS_OUT, b"", true, "", "");

    let fx = svc.host_transfer(
        &ctx,
        true,
        vec![b"/srv/a.txt".to_vec()],
        b"/srv/dst".to_vec(),
    );
    let FilesEffect::Run { argv, purpose, .. } = &fx[0] else {
        panic!("{fx:?}");
    };
    assert_eq!(purpose, &RunPurpose::Op("Could not move"));
    let line = String::from_utf8_lossy(argv.last().expect("command")).into_owned();
    assert!(
        line.starts_with("exec sh -c ") && line.ends_with(" sh /srv/dst 0 /srv/a.txt"),
        "{line}"
    );
}

#[cfg(unix)]
#[test]
fn same_host_copy_as_keeps_the_source_and_refuses_to_replace_the_target() {
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use std::process::Command;

    let env = fake_env();
    let ctx = FilesCtx {
        env: &env,
        launch: &Value::Null,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source file");
    let target = dir.path().join("target's name");
    fs::write(&source, b"source").unwrap();

    for existing in [false, true] {
        if existing {
            fs::write(&target, b"keep").unwrap();
        }
        let fx = svc.host_copy_as(
            &ctx,
            source.as_os_str().as_bytes().to_vec(),
            target.as_os_str().as_bytes().to_vec(),
        );
        let FilesEffect::Run { token, argv, .. } = &fx[0] else {
            panic!("{fx:?}");
        };
        // Execute just the remote command, in this test's private directory, without SSH.
        let out = Command::new("/bin/sh")
            .arg("-c")
            .arg(std::ffi::OsStr::from_bytes(argv.last().unwrap()))
            .output()
            .unwrap();
        assert_eq!(out.status.success(), !existing, "{out:?}");
        assert_eq!(fs::read(&source).unwrap(), b"source");
        assert_eq!(
            fs::read(&target).unwrap(),
            if existing {
                b"keep".as_slice()
            } else {
                b"source"
            }
        );
        let fx = svc.command_done(
            &ctx,
            &mut store,
            *token,
            out.status.code().unwrap(),
            &out.stdout,
            &out.stderr,
            true,
            "",
            "",
        );
        let [(refresh, RunPurpose::List(path))] = runs(&fx)[..] else {
            panic!("{fx:?}");
        };
        assert_eq!(path, b"/srv");
        let fx = svc.command_done(&ctx, &mut store, refresh, 0, LS_OUT, b"", true, "", "");
        assert_eq!(
            says(&fx)
                .iter()
                .any(|text| text.starts_with("Could not copy: ")),
            existing,
            "{fx:?}"
        );
    }
}

/// A `mv` that failed on one name may have moved the others: the folder lists again, and
/// the error is still what the status says afterwards.
#[test]
fn a_failed_host_move_lists_again_and_keeps_its_error() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);
    let fx = svc.host_transfer(
        &ctx,
        true,
        vec![b"/srv/a.txt".to_vec()],
        b"/srv/dst".to_vec(),
    );
    let [(op, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let fx = svc.command_done(&ctx, &mut store, op, 1, b"", b"mv: nope", true, "", "");
    let [(refresh, purpose)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    assert_eq!(purpose, &RunPurpose::List(b"/srv".to_vec()));
    let fx = svc.command_done(&ctx, &mut store, refresh, 0, LS_OUT, b"", true, "", "");
    assert_eq!(
        says(&fx).last().map(String::as_str),
        Some("Could not move: mv: nope"),
        "{fx:?}"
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

    // Tab 1 active; its shell reports /srv, the folder already listed above.
    let fx = svc.activate_tab(&ctx, 1);
    assert_eq!(fx, vec![FilesEffect::FollowChanged]);
    let fx = svc.terminal_reported(&ctx, "/srv");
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
            hidden: false,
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
            hidden: false,
        },
    ];
    let paths = ["/tmp/x/a.txt", "/tmp/x/b.txt", "/home/u/conf"].map(String::from);
    assert_eq!(upload_clash_names(&paths, &there, false), ["a.txt", "conf"]);
    assert!(upload_clash_names(&paths, &[], false).is_empty());
    let upper = ["/x/A.TXT".to_owned()];
    assert!(upload_clash_names(&upper, &there, false).is_empty());
    assert_eq!(upload_clash_names(&upper, &there, true), ["A.TXT"]);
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

#[test]
fn executable_names_are_per_system_and_case_insensitive() {
    let run = |os: &str, ext: &str| is_executable_on(os, format!("dir/a.{ext}").as_bytes());
    for os in ["linux", "windows", "macos"] {
        for ext in ["desktop", "AppImage", "JAR"] {
            assert!(run(os, ext), "{os} {ext}");
        }
        for name in ["a.txt", "desktop", "jar", "x.jar.txt"] {
            assert!(!is_executable_on(os, name.as_bytes()), "{os} {name}");
        }
    }
    for ext in
        "exe com bat cmd ps1 psm1 vbs vbe js jse wsf wsh msi msp cpl scr hta lnk url scf reg \
                pif dll sys py pyw pyz pyc sh msc chm inf application appref-ms msix appx \
                appinstaller settingcontent-ms rb pl"
            .split_whitespace()
    {
        assert!(run("windows", ext), "{ext}");
    }
    for ext in [
        "EXE", "msi", "lnk", "bat", "cmd", "url", "reg", "scr", "cpl",
    ] {
        assert!(run("linux", ext), "{ext}");
    }
    for ext in "js ps1 sh py command app".split_whitespace() {
        assert!(!run("linux", ext), "{ext}");
    }
    for ext in "command tool terminal app pkg dmg scpt workflow".split_whitespace() {
        assert!(run("macos", ext), "{ext}");
    }
    for ext in ["exe", "sh", "js"] {
        assert!(!run("macos", ext), "{ext}");
    }
}

/// Off: no read of any kind, so no footer connection is asked for either.
#[test]
fn a_footer_turned_off_reads_nothing() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    for own_shell in [false, true] {
        let mut svc = listed_service(&ctx, &mut store);
        svc.set_footer_shell(own_shell);
        svc.set_resources_enabled(false);
        assert!(svc.refresh_resources(&ctx).is_empty(), "host {own_shell}");
        svc.set_resources_enabled(true);
        assert!(!svc.refresh_resources(&ctx).is_empty(), "on again");
    }
    let mut svc = FilesService::new();
    let _ = svc.set_local_target(&ctx, b"/tmp", "here", false);
    svc.set_resources_enabled(false);
    let fx = svc.refresh_resources(&ctx);
    assert!(
        !fx.iter()
            .any(|e| matches!(e, FilesEffect::LocalResources { .. })),
        "{fx:?}"
    );
}

/// View refuses executable file types before downloading anything.
#[test]
fn view_refuses_executable_names() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let listing =
        b"/srv\ndrwxr-xr-x 1 u g 0 Jan  1 00:00 sub\n-rw-r--r-- 1 u g 5 Jan  1 00:00 run.jar\n";
    let mut svc = listed_with(&ctx, &mut store, listing);
    let local = PathBuf::from("/tmp/termigator-test-view/run.jar");
    let fx = svc.view_entry(2, local);
    assert_eq!(
        says(&fx),
        vec!["Not opened: executable file type".to_owned()]
    );
    assert!(enqueues(&fx).is_empty(), "{fx:?}");
}

#[cfg(unix)]
#[test]
fn downloaded_copies_are_private_before_opening() {
    use std::os::unix::fs::PermissionsExt;
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);
    let dir = std::env::temp_dir().join(format!("tg-files-private-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    let local = dir.join("a.txt");
    std::fs::write(&local, "x").expect("write");
    std::fs::set_permissions(&local, std::fs::Permissions::from_mode(0o755)).expect("mode");

    let fx = svc.view_entry(2, local.clone());
    let purpose = enqueues(&fx)[0].purpose.clone();
    let job = serde_json::json!({
        "state": "done", "upload": false, "plainLabel": "👁 a.txt",
        "local": local.to_string_lossy(), "purpose": purpose, "error": ""
    });
    let _ = svc.transfer_finished(&ctx, &job, 1000, |_: &Path| None, |_: &Path| None);
    let mode = std::fs::metadata(&local)
        .expect("meta")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600, "view copy mode {mode:o}");

    let local2 = dir.join("edit.txt");
    std::fs::write(&local2, "x").expect("write");
    std::fs::set_permissions(&local2, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let fx = svc.edit_entry(2, local2.clone());
    let purpose = enqueues(&fx)[0].purpose.clone();
    let job = serde_json::json!({
        "state": "done", "upload": false, "plainLabel": "✎ edit.txt",
        "local": local2.to_string_lossy(), "purpose": purpose, "error": ""
    });
    let _ = svc.transfer_finished(
        &ctx,
        &job,
        1000,
        |_: &Path| Some((5, "first".to_owned())),
        |_: &Path| Some((SystemTime::UNIX_EPOCH, 5u64)),
    );
    let mode = std::fs::metadata(&local2)
        .expect("meta")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600, "edit copy mode {mode:o}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// View: the download opens the copy once, registers no edit session, and local changes
/// are never polled or uploaded back; a failed enqueue drops the pending view.
#[test]
fn view_flow_opens_without_tracking_or_upload() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);

    let local = PathBuf::from("/tmp/termigator-test-view/a.txt");
    let local_str = local.to_string_lossy().into_owned();
    let fp = changing_fingerprint();

    let fx = svc.view_entry(2, local.clone());
    let jobs = enqueues(&fx);
    assert_eq!(jobs.len(), 1, "{fx:?}");
    assert!(!jobs[0].upload, "{fx:?}");
    assert_eq!(jobs[0].purpose, "view:1");
    assert_eq!(jobs[0].remote, b"/srv/a.txt".to_vec());

    let job = serde_json::json!({
        "state": "done", "upload": false, "plainLabel": "👁 a.txt",
        "local": local_str, "purpose": "view:1", "error": ""
    });
    let fx = svc.transfer_finished(&ctx, &job, 1000, &fp, |_: &Path| {
        Some((SystemTime::UNIX_EPOCH, 5u64))
    });
    assert!(side_runs(&fx).is_empty(), "no base stat: {fx:?}");
    assert!(
        !fx.iter().any(|e| matches!(e, FilesEffect::SetEditing(_))),
        "{fx:?}"
    );
    let Some(FilesEffect::OpenEditor { path, ready }) = fx
        .iter()
        .find(|e| matches!(e, FilesEffect::OpenEditor { .. }))
    else {
        panic!("{fx:?}");
    };
    assert_eq!(path, &local);
    assert_eq!(
        ready,
        "Viewing a.txt — read-only; nothing is uploaded back to h:/srv/a.txt"
    );
    assert!(
        svc.edit_paths().is_empty(),
        "the view copy is polled: {fx:?}"
    );

    // A local change of the copy is ignored by the poll (no save check, no upload).
    let obs = [observed(
        &local,
        SystemTime::UNIX_EPOCH + Duration::from_secs(1),
        9,
    )];
    assert!(svc.poll_edits(&ctx, 2000, &obs, &fp).is_empty());

    // A view download that never reached the queue drops its bookkeeping.
    let _ = svc.view_entry(2, local.clone());
    assert!(svc.enqueue_failed("view:2", 2000).is_empty());
    let job = serde_json::json!({
        "state": "done", "upload": false, "plainLabel": "👁 a.txt",
        "local": local_str, "purpose": "view:2", "error": ""
    });
    let fx = svc.transfer_finished(&ctx, &job, 3000, &fp, |_: &Path| None);
    assert!(
        !fx.iter()
            .any(|e| matches!(e, FilesEffect::OpenEditor { .. })),
        "cancelled view opened: {fx:?}"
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

// ---- this computer ------------------------------------------------------------------------

/// The `RunLocal` effects of `fx`, with their tokens.
fn local_runs(fx: &[FilesEffect]) -> Vec<(u64, LocalWork)> {
    fx.iter()
        .filter_map(|e| match e {
            FilesEffect::RunLocal { token, work } => Some((*token, work.clone())),
            _ => None,
        })
        .collect()
}

/// Runs the local work `fx` asks for, and what its completion asks for, like the adapter does.
/// Returns every effect in order.
fn run_local(svc: &mut FilesService, ctx: &FilesCtx<'_>, fx: Vec<FilesEffect>) -> Vec<FilesEffect> {
    let mut all = fx.clone();
    let mut next = fx;
    while let Some((token, work)) = local_runs(&next).first().cloned() {
        next = svc.local_done(ctx, token, work.run(&|_| String::new()), true);
        all.extend(next.clone());
    }
    all
}

fn shown_names(svc: &FilesService) -> Vec<String> {
    (0..svc.rows().len())
        .filter_map(|r| svc.entry_at(r).map(|e| display_name(&e.name)))
        .collect()
}

/// A folder with `sub/`, `a.txt` and `.hid`, removed at the end.
struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("tg-files-local-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).expect("dirs");
        std::fs::write(d.join("a.txt"), "x").expect("write");
        std::fs::write(d.join(".hid"), "x").expect("write");
        Self(d)
    }

    fn panel(&self) -> Vec<u8> {
        local_list::from_local(&self.0)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn this_computer_is_browsed_and_changed_like_a_host() {
    let (env, launch) = (fake_env(), Value::Null);
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let d = TestDir::new("ops");
    let mut svc = FilesService::new();
    let fx = svc.set_local_target(&ctx, &d.panel(), "This computer", true);
    assert!(runs(&fx).is_empty() && svc.is_busy());
    run_local(&mut svc, &ctx, fx);
    assert!(svc.is_local() && !svc.is_busy());
    assert_eq!(svc.cwd(), d.panel());
    assert!(svc.conn().is_none() && svc.host_key().is_none());
    assert_eq!(shown_names(&svc), ["sub", ".hid", "a.txt"]);

    let fx = svc.mkdir(&ctx, "new");
    let fx = run_local(&mut svc, &ctx, fx);
    assert!(
        !fx.iter()
            .any(|e| matches!(e, FilesEffect::LocalOpFailed(_))),
        "a successful local operation reported an error: {fx:?}"
    );
    assert!(d.0.join("new").is_dir());
    assert_eq!(shown_names(&svc), ["new", "sub", ".hid", "a.txt"]);

    let fx = svc.rename(&ctx, 4, "b.txt");
    run_local(&mut svc, &ctx, fx);
    assert!(d.0.join("b.txt").is_file());

    let fx = svc.delete_rows(&ctx, &[1, 4]);
    run_local(&mut svc, &ctx, fx);
    assert_eq!(shown_names(&svc), ["sub", ".hid"]);

    let (fx, download) = svc.activate(&ctx, 1);
    run_local(&mut svc, &ctx, fx);
    assert!(!download && svc.cwd().ends_with(b"/sub"));
    let fx = svc.go_up(&ctx);
    run_local(&mut svc, &ctx, fx);
    assert_eq!(svc.cwd(), d.panel());
    let (fx, download) = svc.activate(&ctx, 2);
    assert!(fx.is_empty() && download, "a file is opened, not entered");
}

/// A home folder is touched all the time: a listing that says the same leaves the list alone.
#[test]
fn an_unchanged_local_folder_does_not_reset_the_list() {
    let (env, launch) = (fake_env(), Value::Null);
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let d = TestDir::new("unchanged");
    let mut svc = FilesService::new();
    let fx = svc.set_local_target(&ctx, &d.panel(), "This computer", true);
    let fx = run_local(&mut svc, &ctx, fx);
    assert!(fx.contains(&FilesEffect::Repopulate));
    let fx = svc.folder_changed();
    let fx = run_local(&mut svc, &ctx, fx);
    assert!(!fx.contains(&FilesEffect::Repopulate), "{fx:?}");
    std::fs::write(d.0.join("b.txt"), "b").expect("b");
    let fx = svc.folder_changed();
    let fx = run_local(&mut svc, &ctx, fx);
    assert!(fx.contains(&FilesEffect::Repopulate));
}

#[test]
fn a_failed_local_operation_is_still_said_after_the_listing() {
    let (env, launch) = (fake_env(), Value::Null);
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let d = TestDir::new("errors");
    let mut svc = FilesService::new();
    let fx = svc.set_local_target(&ctx, &d.panel(), "This computer", true);
    run_local(&mut svc, &ctx, fx);
    let fx = svc.rename(&ctx, 3, "sub");
    let fx = run_local(&mut svc, &ctx, fx);
    let failed: Vec<&str> = fx
        .iter()
        .filter_map(|e| match e {
            FilesEffect::LocalOpFailed(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(failed, ["\"sub\" already exists."]);
    let said = says(&fx);
    assert_eq!(said.last().expect("text"), "\"sub\" already exists.");
    assert!(d.0.join("a.txt").is_file());

    // A change on the disk lists again and keeps the text; the next step of the user ends it.
    std::fs::write(d.0.join("z.txt"), "x").expect("write");
    let fx = svc.folder_changed();
    assert!(svc.folder_changed().is_empty(), "busy: later");
    let fx = run_local(&mut svc, &ctx, fx);
    assert!(shown_names(&svc).contains(&"z.txt".to_owned()));
    assert_eq!(says(&fx).last().expect("text"), "\"sub\" already exists.");
    let fx = svc.refresh(&ctx);
    let fx = run_local(&mut svc, &ctx, fx);
    assert!(!says(&fx).last().expect("text").contains("already exists"));

    // A folder that is gone: the text says so, the panel stays where it was.
    let gone = String::from_utf8(d.panel()).expect("utf-8") + "/gone";
    let fx = svc.navigate(&ctx, &gone);
    let fx = run_local(&mut svc, &ctx, fx);
    assert!(says(&fx).last().expect("text").starts_with("Cannot open"));
    assert_eq!(svc.cwd(), d.panel());
}

#[test]
fn a_late_local_listing_never_lands_on_a_host() {
    let (env, launch) = (fake_env(), Value::Null);
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Null;
    let d = TestDir::new("late");
    let mut svc = FilesService::new();
    let fx = svc.set_local_target(&ctx, &d.panel(), "This computer", true);
    let [(token, work)] = &local_runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    // The host waits for the running listing; its own starts when that one is over.
    let fx = svc.set_target(&mut store, Some(&conn("h")), "box", true, &ctx);
    assert!(runs(&fx).is_empty());
    let fx = svc.local_done(&ctx, *token, work.run(&|_| String::new()), true);
    assert!(svc.entries().is_empty() && !svc.is_local());
    let [(token, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let _ = svc.command_done(&ctx, &mut store, token, 0, LS_OUT, b"", true, "", "");
    assert_eq!(shown_names(&svc), ["sub", "a.txt"]);
    // And back: a late host listing never lands on this computer.
    let fx = svc.navigate(&ctx, "/other");
    let [(token, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let _ = svc.set_local_target(&ctx, &d.panel(), "This computer", true);
    let fx = svc.command_done(&ctx, &mut store, token, 0, LS_OUT, b"", true, "", "");
    assert!(svc.entries().is_empty() && svc.is_local());
    run_local(&mut svc, &ctx, fx);
    assert_eq!(svc.cwd(), d.panel());
}

#[test]
fn a_start_folder_that_is_gone_falls_back_to_home() {
    let d = TestDir::new("home");
    let (mut env, launch) = (fake_env(), Value::Null);
    env.home = Some(d.0.to_string_lossy().into_owned());
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut svc = FilesService::new();
    let fx = svc.set_local_target(&ctx, b"/no/such/folder/", "This computer", true);
    run_local(&mut svc, &ctx, fx);
    assert_eq!(svc.cwd(), d.panel());
}

#[test]
fn a_selection_is_found_again_by_name_in_the_same_folder_only() {
    let (env, launch) = (fake_env(), Value::Null);
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let d = TestDir::new("carried");
    let mut svc = FilesService::new();
    let _ = svc.set_up_row(false);
    let fx = svc.set_local_target(&ctx, &d.panel(), "This computer", true);
    run_local(&mut svc, &ctx, fx);
    assert_eq!(shown_names(&svc), ["sub", ".hid", "a.txt"]);
    assert_eq!(svc.rows().len(), 3, "no \"..\"");

    std::fs::write(d.0.join("a"), "x").expect("write");
    std::fs::remove_file(d.0.join(".hid")).expect("remove");
    let fx = svc.folder_changed();
    run_local(&mut svc, &ctx, fx);
    assert_eq!(shown_names(&svc), ["sub", "a", "a.txt"]);
    assert_eq!(svc.carried_rows(&[2, 1, 0, 9]), [0, 2]);

    let (fx, _) = svc.activate(&ctx, 0);
    run_local(&mut svc, &ctx, fx);
    assert!(svc.carried_rows(&[0, 1, 2]).is_empty());
}

/// Commander upload steps: each goes into the destination folder with a trailing `/`, carries
/// `moving`, gets its own `upload:N` purpose and a ticket that refreshes the shown folder.
#[test]
fn enqueue_steps_uploads_with_moving_and_ticket() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);
    let steps = [
        crate::remote::commander::Step {
            source: b"/tmp/x/a.txt".to_vec(),
            target: b"/srv/a.txt".to_vec(),
            is_dir: false,
        },
        crate::remote::commander::Step {
            source: b"/tmp/x/d".to_vec(),
            target: b"/srv/d".to_vec(),
            is_dir: true,
        },
    ];
    let fx = svc.enqueue_steps(true, &steps, true, |p: &Path| p.ends_with("d"));
    let jobs = enqueues(&fx);
    assert_eq!(jobs.len(), 2, "{fx:?}");
    assert!(jobs.iter().all(|j| j.upload && j.moving && !j.recursive));
    assert_eq!(jobs[0].local, PathBuf::from("/tmp/x/a.txt"));
    assert_eq!(jobs[0].remote, b"/srv/".to_vec());
    assert_eq!(jobs[0].label, b"a.txt".to_vec());
    assert_eq!(jobs[0].purpose, "upload:1");
    assert_eq!(jobs[1].local, PathBuf::from("/tmp/x/d"));
    assert_eq!(jobs[1].remote, b"/srv/".to_vec());
    assert_eq!(jobs[1].label, b"d/".to_vec());
    assert_eq!(jobs[1].purpose, "upload:2");

    // The ticket of the first upload still matches: a finished upload refreshes /srv.
    let job = serde_json::json!({
        "state": "done", "upload": true, "plainLabel": "a.txt",
        "local": "/tmp/x/a.txt", "purpose": "upload:1", "error": ""
    });
    let fx = svc.transfer_finished(&ctx, &job, 1000, |_: &Path| None, |_: &Path| None);
    assert_eq!(says(&fx), vec!["Listing /srv…".to_owned()], "{fx:?}");
}

/// Commander download steps: a file goes to the full local path, a folder recursively.
#[test]
fn enqueue_steps_downloads_to_full_paths_and_folders_recursively() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);
    let steps = [
        crate::remote::commander::Step {
            source: b"/srv/a.txt".to_vec(),
            target: b"/tmp/dst/a.txt".to_vec(),
            is_dir: false,
        },
        crate::remote::commander::Step {
            source: b"/srv/sub".to_vec(),
            target: b"/tmp/dst/sub".to_vec(),
            is_dir: true,
        },
    ];
    let fx = svc.enqueue_steps(false, &steps, false, |_: &Path| false);
    let jobs = enqueues(&fx);
    assert_eq!(jobs.len(), 2, "{fx:?}");
    assert!(jobs.iter().all(|j| !j.upload && !j.moving));
    assert_eq!(jobs[0].local, PathBuf::from("/tmp/dst/a.txt"));
    assert_eq!(jobs[0].remote, b"/srv/a.txt".to_vec());
    assert_eq!(jobs[0].label, b"a.txt".to_vec());
    assert!(!jobs[0].recursive);
    assert_eq!(jobs[0].purpose, "upload:1");
    // A folder goes into its parent so that scp -r merges into an existing one (no `sub/sub`).
    assert_eq!(jobs[1].local, PathBuf::from("/tmp/dst"));
    assert_eq!(jobs[1].remote, b"/srv/sub".to_vec());
    assert_eq!(jobs[1].label, b"sub/".to_vec());
    assert!(jobs[1].recursive);
    assert_eq!(jobs[1].purpose, "upload:2");

    // A finished moving download refreshes the host folder (its source is gone there).
    let job = serde_json::json!({
        "state": "done", "upload": false, "plainLabel": "a.txt", "moving": true,
        "local": "/tmp/dst/a.txt", "purpose": "upload:1", "error": ""
    });
    let fx = svc.transfer_finished(&ctx, &job, 1000, |_: &Path| None, |_: &Path| None);
    assert!(says(&fx).contains(&"Listing /srv…".to_owned()), "{fx:?}");
}

/// Commander Space on a host folder: `du -sk --` through a side command, cached in the row
/// (Size text and status size) until the next list refresh.
#[test]
fn host_folder_size_runs_du_once_and_clears_on_refresh() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);
    let fx = svc.request_dir_size(&ctx, 1);
    let [(token, SideStat::DirSize { .. })] = side_runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let FilesEffect::SideRun { argv, .. } = &fx[0] else {
        panic!("{fx:?}")
    };
    assert_eq!(
        argv.last().map(Vec::as_slice),
        Some(b"du -sk -- /srv/sub".as_slice())
    );
    let fx = svc.side_stat_done(token, 0, b"2\t/srv/sub\n");
    assert_eq!(fx, vec![FilesEffect::DirSizeChanged]);
    let info: serde_json::Value = serde_json::from_str(&svc.row_info(1)).expect("row info json");
    assert_eq!(info["size"], 2048);
    assert_eq!(info["sizeText"], "2.0 K");
    assert!(svc.request_dir_size(&ctx, 1).is_empty());

    let fx = svc.refresh(&ctx);
    let [(token, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let _ = svc.command_done(&ctx, &mut store, token, 0, LS_OUT, b"", true, "", "");
    let info: serde_json::Value = serde_json::from_str(&svc.row_info(1)).expect("row info json");
    assert_eq!(info["size"], 0);
    assert_eq!(info["sizeText"], "");
}

/// Commander's collision listing: hidden names are included; a failed side command is an
/// error, never an empty list.
#[test]
fn names_listing_includes_hidden_and_errors_are_never_empty() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);
    let fx = svc.list_names(&ctx, 3, b"/srv");
    let [(token, SideStat::Names { request, dir })] = side_runs(&fx)[..] else {
        panic!("{fx:?}");
    };
    assert_eq!(*request, 3);
    assert_eq!(dir.as_slice(), b"/srv");
    let out = b"/srv\n-rw-r--r-- 1 u g 1 Jan  1 00:00 .x\n\
                lrwxrwxrwx 1 u g 1 Jan  1 00:00 l -> .x\n";
    let fx = svc.side_stat_done(token, 0, out);
    let [FilesEffect::NamesListed { request, json }] = fx.as_slice() else {
        panic!("{fx:?}");
    };
    assert_eq!(*request, 3);
    let value: serde_json::Value = serde_json::from_str(json).expect("names json");
    assert_eq!(value["names"][0]["name"], ".x");
    assert_eq!(value["names"][0]["isDir"], false);
    assert_eq!(value["ignoreCase"], false);
    let link = |name: &str| {
        let names = value["names"].as_array().expect("names");
        names.iter().find(|n| n["name"] == name).expect(name)["isLink"].clone()
    };
    assert_eq!((link(".x"), link("l")), (false.into(), true.into()));

    let fx = svc.list_names(&ctx, 4, b"/srv");
    let [(token, _)] = side_runs(&fx)[..] else {
        panic!("{fx:?}");
    };
    let fx = svc.side_stat_done(token, 1, out);
    let [FilesEffect::NamesListed { request, json }] = fx.as_slice() else {
        panic!("{fx:?}");
    };
    assert_eq!(*request, 4);
    let value: serde_json::Value = serde_json::from_str(json).expect("error json");
    assert!(
        value["error"]
            .as_str()
            .is_some_and(|e| e.starts_with("Cannot list")),
        "{value}"
    );
    assert!(value.get("names").is_none(), "{value}");
}

/// Without a shared connection (ControlMaster off, a Windows client) the footer's read would be
/// a login every few seconds: no command at all.
#[test]
fn resources_never_log_in_on_their_own() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut svc = FilesService::new();
    let mut store = Value::Map(Vec::new());
    let _ = svc.set_target(&mut store, Some(&conn("h")), "box", false, &ctx);
    let fx = svc.refresh_resources(&ctx);
    assert!(side_runs(&fx).is_empty(), "{fx:?}");
}

/// A host that never answers with metrics is asked three times, not for ever; a closed shared
/// connection clears the numbers.
#[test]
fn resources_stop_after_failures_and_clear_without_a_master() {
    let env = Env {
        control_dir: Some("/run/user/1/termigator".to_owned()),
        ..fake_env()
    };
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut svc = FilesService::new();
    let mut store = Value::Map(Vec::new());
    let _ = svc.set_target(&mut store, Some(&conn("h")), "box", false, &ctx);
    for rc in [1, RESOURCES_NO_MASTER, 1, 1] {
        let fx = svc.refresh_resources(&ctx);
        let [(token, _)] = side_runs(&fx)[..] else {
            panic!("{fx:?}")
        };
        let _ = svc.side_stat_done(token, rc, b"");
    }
    let fx = svc.refresh_resources(&ctx);
    assert!(side_runs(&fx).is_empty(), "{fx:?}");
}

/// With the footer's own shell the read goes there, never as a login per read; connecting (or no
/// session yet) does not use up the tries, and coming back to the host asks again.
#[test]
fn resources_through_the_footers_own_shell() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);
    svc.set_footer_shell(true);
    let read = |svc: &mut FilesService, rc| {
        let fx = svc.refresh_resources(&ctx);
        let [
            FilesEffect::FooterRead {
                token,
                shell,
                script,
                ..
            },
        ] = &fx[..]
        else {
            return false;
        };
        assert!(shell.contains(&b"-tt".to_vec()), "{shell:?}");
        assert_eq!(
            shell.last(),
            Some(&crate::remote::as_user::announced(b"sh"))
        );
        assert!(script[0].starts_with(b"cd -- /srv || exit 1;"));
        let _ = svc.side_stat_done(*token, rc, b"");
        true
    };
    for _ in 0..5 {
        assert!(read(&mut svc, RESOURCES_NO_MASTER));
    }
    for _ in 0..3 {
        assert!(read(&mut svc, 1));
    }
    assert!(!read(&mut svc, 1), "three failed reads");
    let _ = svc.set_target(&mut store, Some(&conn("h")), "box", false, &ctx);
    assert!(read(&mut svc, 1), "the host again: a new session");

    // A Windows host has no data and gets no login.
    let windows = crate::remote::listing::marked_windows(&conn("w"));
    let _ = svc.set_target(&mut store, Some(&windows), "win", false, &ctx);
    assert!(!read(&mut svc, 1));
}

/// This computer without a folder yet: the disk is the home folder's, as a panel path.
#[test]
fn local_resources_start_at_home() {
    let (home, panel): (&str, &[u8]) = if cfg!(windows) {
        ("C:\\Users\\u", b"/C:/Users/u")
    } else {
        ("/home/u", b"/home/u")
    };
    let env = Env {
        home: Some(home.to_owned()),
        ..fake_env()
    };
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut svc = FilesService::new();
    let _ = svc.set_local_target(&ctx, b"", "This computer", false);
    let fx = svc.refresh_resources(&ctx);
    let [FilesEffect::LocalResources { path, .. }] = &fx[..] else {
        panic!("{fx:?}")
    };
    assert_eq!(path, panel);
}

#[test]
fn memory_without_mem_available_is_free_plus_caches() {
    let out = b"MemTotal: 8388608 kB\nMemFree: 2097152 kB\nBuffers: 1048576 kB\nCached: 1048576 kB\n/dev/sda1 100000000 50000000 25165824 67% /\nCPU 1\nNET 0 0\n";
    let stats = parse_resource_output(out).expect("an old kernel still has metrics");
    assert_eq!((stats.ram_total, stats.ram_used), (8.0, 4.0));
}

/// Edit cannot `stat` a name with a backslash, so a save could never go back: refused at once.
#[test]
fn edit_refuses_a_name_it_could_not_save_back() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let out = b"/srv\ndrwxr-xr-x 1 u g 0 Jan  1 00:00 sub\n-rw-r--r-- 1 u g 5 Jan  1 00:00 a\\b\n";
    let mut svc = listed_with(&ctx, &mut store, out);
    let fx = svc.edit_entry(2, PathBuf::from("/tmp/termigator-test-edit/a"));
    assert!(enqueues(&fx).is_empty(), "{fx:?}");
    assert_eq!(
        says(&fx),
        vec![crate::remote::listing::BACKSLASH_MSG.to_owned()]
    );
}

/// The refresh after a failed operation can fail too; its error must not return later.
#[test]
fn a_host_op_error_is_not_said_after_a_later_listing() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);
    let fx = svc.mkdir(&ctx, "other");
    let [(op, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let fx = svc.command_done(&ctx, &mut store, op, 255, b"", b"closed", true, "", "");
    let [(refresh, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let _ = svc.command_done(&ctx, &mut store, refresh, 255, b"", b"closed", true, "", "");
    let fx = svc.refresh(&ctx);
    let [(again, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let fx = svc.command_done(&ctx, &mut store, again, 0, LS_OUT, b"", true, "", "");
    assert!(
        !says(&fx).iter().any(|s| s.starts_with("Could not")),
        "{fx:?}"
    );
}

/// The clash question of an upload check, answered after the panel went to another host,
/// uploads nothing: the files would land on that host.
#[test]
fn a_clash_answer_after_the_host_changed_uploads_nothing() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);
    let fx = svc.upload_paths(&ctx, vec!["/tmp/a.txt".to_owned()], 1, false, |_: &Path| {
        false
    });
    let [(token, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let out = b"/srv/sub\n-rw-r--r-- 1 u g 5 Jan  1 00:00 a.txt\n";
    let _ = svc.command_done(&ctx, &mut store, token, 0, out, b"", true, "", "");
    let _ = svc.set_target(&mut store, Some(&conn("other")), "other", true, &ctx);
    let fx = svc.upload_checked(false, |_: &Path| false);
    assert!(enqueues(&fx).is_empty(), "{fx:?}");
    assert_eq!(says(&fx).len(), 1, "and it says so: {fx:?}");
}

/// A service with `a.txt` open for editing and its base stat answered.
fn editing_service(ctx: &FilesCtx<'_>, store: &mut Value, local: &Path) -> FilesService {
    let mut svc = listed_service(ctx, store);
    let _ = svc.edit_entry(2, local.to_path_buf());
    let job = job_of("done", false, "edit:1", local);
    let fx = svc.transfer_finished(
        ctx,
        &job,
        1000,
        |_: &Path| Some((5, "first".to_owned())),
        |_| Some((SystemTime::UNIX_EPOCH, 5)),
    );
    let [(token, _)] = side_runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let _ = svc.side_stat_done(token, 0, b"server-stat");
    svc
}

fn job_of(state: &str, upload: bool, purpose: &str, local: &Path) -> J {
    serde_json::json!({
        "state": state, "upload": upload, "plainLabel": "a.txt",
        "local": local, "purpose": purpose, "error": "lost"
    })
}

/// Re-opening an edited file: a download that fails or is cancelled says that the open copy
/// is no longer uploaded, and a Retry of it in Transfers opens the edit again.
#[test]
fn a_failed_re_edit_is_said_and_its_retry_opens() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let local = PathBuf::from("/tmp/termigator-test-edit/a.txt");
    for state in ["failed", "cancelled"] {
        let mut store = Value::Map(Vec::new());
        let mut svc = editing_service(&ctx, &mut store, &local);
        let _ = svc.edit_entry(2, local.clone());
        let none = |_: &Path| None;
        let job = job_of(state, false, "edit:2", &local);
        let fx = svc.transfer_finished(&ctx, &job, 2000, none, |_: &Path| None);
        assert!(
            says(&fx).last().is_some_and(|s| s.contains("not uploaded")),
            "{state}: {fx:?}"
        );
        let job = job_of("done", false, "edit:2", &local);
        let fx = svc.transfer_finished(&ctx, &job, 3000, none, |_: &Path| None);
        assert!(
            fx.iter()
                .any(|e| matches!(e, FilesEffect::OpenEditor { .. })),
            "{state}: {fx:?}"
        );
    }
}

/// The first Edit of a file has no open copy to warn about.
#[test]
fn a_failed_first_edit_says_nothing_about_an_open_copy() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);
    let local = PathBuf::from("/tmp/termigator-test-edit/a.txt");
    let _ = svc.edit_entry(2, local.clone());
    let job = job_of("failed", false, "edit:1", &local);
    let fx = svc.transfer_finished(&ctx, &job, 1000, |_: &Path| None, |_: &Path| None);
    assert!(!says(&fx).iter().any(|s| s.contains("open copy")), "{fx:?}");
}

/// A cancelled save is not sent again by itself, but it is said and the next save goes out,
/// even with the same content.
#[test]
fn a_cancelled_save_is_said_and_the_next_save_uploads() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let local = PathBuf::from("/tmp/termigator-test-edit/a.txt");
    let mut svc = editing_service(&ctx, &mut store, &local);
    let fp = |_: &Path| Some((7, "second".to_owned()));
    let at = |s| {
        [observed(
            &local,
            SystemTime::UNIX_EPOCH + Duration::from_secs(s),
            7,
        )]
    };
    let _ = svc.poll_edits(&ctx, 1001, &at(1), fp);
    let fx = svc.poll_edits(&ctx, 3000, &at(1), fp);
    let [(token, _)] = side_runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let fx = svc.side_stat_done(token, 0, b"server-stat");
    let purpose = enqueues(&fx)[0].purpose.clone();
    let job = job_of("cancelled", true, &purpose, &local);
    let fx = svc.transfer_finished(&ctx, &job, 4000, fp, |_: &Path| None);
    assert!(
        says(&fx).iter().any(|s| s.contains("Not uploaded")),
        "{fx:?}"
    );
    assert!(svc.poll_edits(&ctx, 60_000, &at(1), fp).is_empty());
    let _ = svc.poll_edits(&ctx, 61_000, &at(2), fp);
    let fx = svc.poll_edits(&ctx, 63_000, &at(2), fp);
    assert_eq!(side_runs(&fx).len(), 1, "{fx:?}");
}

/// A job that never reached the queue leaves no bookkeeping.
#[test]
fn a_refused_edit_download_is_forgotten() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);
    let _ = svc.edit_entry(2, PathBuf::from("/tmp/termigator-test-edit/a.txt"));
    let _ = svc.enqueue_failed("edit:1", 1000);
    assert!(svc.edit_pending.is_empty());
}

/// Binding the same host again drops the folder sizes and tells the view.
#[test]
fn a_rebound_target_redraws_the_dropped_folder_sizes() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);
    let fx = svc.request_dir_size(&ctx, 1);
    let [(token, _)] = side_runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let fx = svc.side_stat_done(token, 0, b"4\t/srv/sub\n");
    assert!(fx.contains(&FilesEffect::DirSizeChanged), "sized: {fx:?}");
    let fx = svc.set_target(&mut store, Some(&conn("h")), "box", true, &ctx);
    assert!(fx.contains(&FilesEffect::DirSizeChanged), "{fx:?}");
}

/// A server's name must not walk out of the chosen folder on a Windows computer.
#[test]
fn a_download_name_with_a_windows_separator_is_refused_on_windows_only() {
    for name in [&b"..\\..\\x.bat"[..], b"C:x", b"a/b", b".."] {
        assert!(name_escapes("windows", name), "{name:?}");
    }
    assert!(!name_escapes("linux", b"back\\slash: fine"));
    assert!(!name_escapes("windows", b"a b.txt"));
}

/// The path of the listing an effect list starts.
fn listed_path(fx: &[FilesEffect]) -> (u64, Vec<u8>) {
    match runs(fx)[..] {
        [(token, RunPurpose::List(path))] => (token, path.clone()),
        _ => panic!("{fx:?}"),
    }
}

/// `cd` typed while an operation runs: the panel follows after the refresh, and the error of a
/// failed operation is said after the last listing.
#[test]
fn a_folder_reported_during_an_operation_is_followed_after_the_refresh() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    for (rc, later) in [(0, None), (1, None), (0, Some(b"/var".as_slice()))] {
        let mut store = Value::Map(Vec::new());
        let mut svc = listed_service(&ctx, &mut store);
        let fx = svc.mkdir(&ctx, "other");
        let [(op, _)] = runs(&fx)[..] else {
            panic!("{fx:?}")
        };
        assert!(runs(&svc.follow_reported(&ctx, b"/tmp", true)).is_empty());
        let fx = svc.command_done(&ctx, &mut store, op, rc, b"", b"denied", true, "", "");
        let (refresh, path) = listed_path(&fx);
        assert_eq!(path, b"/srv");
        if let Some(newer) = later {
            assert!(runs(&svc.follow_reported(&ctx, newer, true)).is_empty());
        }
        let fx = svc.command_done(&ctx, &mut store, refresh, 0, LS_OUT, b"", true, "", "");
        let (follow, path) = listed_path(&fx);
        assert_eq!(path, later.unwrap_or(b"/tmp"));
        let out = [
            b"/tmp\n".as_slice(),
            LS_OUT.splitn(2, |&b| b == b'\n').nth(1).unwrap(),
        ]
        .concat();
        let fx = svc.command_done(&ctx, &mut store, follow, 0, &out, b"", true, "", "");
        let said = says(&fx)
            .iter()
            .any(|t| t.starts_with("Could not create the folder"));
        assert_eq!(said, rc != 0, "{fx:?}");
    }
}

/// A second operation while one runs is refused out loud, and the first still finishes.
#[test]
fn an_operation_on_a_busy_panel_says_so() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let mut svc = listed_service(&ctx, &mut store);
    let fx = svc.mkdir(&ctx, "one");
    let [(op, _)] = runs(&fx)[..] else {
        panic!("{fx:?}")
    };
    let fx = svc.mkdir(&ctx, "two");
    assert!(runs(&fx).is_empty(), "{fx:?}");
    assert_eq!(says(&fx), ["Busy — try again in a moment."]);
    let fx = svc.command_done(&ctx, &mut store, op, 0, b"", b"", true, "", "");
    assert_eq!(listed_path(&fx).1, b"/srv");
}

fn first(_: &Path) -> Option<(u64, String)> {
    Some((5, "first".to_owned()))
}

/// A copy whose last save arrived is not asked about; one with anything newer, or whose upload
/// did not end well, is.
#[test]
fn edit_names_leaves_out_what_the_server_has() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let local = PathBuf::from("/c/a.txt"); // nothing is read: the fingerprints are stubs
    let purpose = format!("save:{}", local.display());
    let print = |text: &'static str| move |_: &Path| Some((9u64, text.to_owned()));
    // A save seen by the poll and put into the queue.
    let save = |svc: &mut FilesService, at: u64, text: &'static str| {
        let meta = Some((SystemTime::UNIX_EPOCH + Duration::from_secs(at), 9));
        let observed = [(local.clone(), meta)];
        let _ = svc.poll_edits(&ctx, at * 1000, &observed, print(text));
        let fx = svc.poll_edits(&ctx, at * 1000 + 900, &observed, print(text));
        let [(token, _)] = side_runs(&fx)[..] else {
            panic!("{fx:?}")
        };
        let fx = svc.side_stat_done(token, 0, b"server-stat");
        assert!(
            fx.iter().any(|e| matches!(e, FilesEffect::Enqueue { .. })),
            "{fx:?}"
        );
    };
    let end = |svc: &mut FilesService, state: &str| {
        let job = job_of(state, true, &purpose, &local);
        let fx = svc.transfer_finished(&ctx, &job, 99_000, print("x"), |_: &Path| None);
        for (token, _) in side_runs(&fx) {
            let _ = svc.side_stat_done(token, 0, b"server-stat");
        }
    };
    let asked = ["a.txt (h)"];

    let mut store = Value::Map(Vec::new());
    let mut svc = editing_service(&ctx, &mut store, &local);
    save(&mut svc, 10, "one");
    assert_eq!(svc.edit_names(print("one")), asked, "still in the queue");
    end(&mut svc, "done");
    assert!(svc.edit_names(print("one")).is_empty());
    assert_eq!(
        svc.edit_names(print("two")),
        asked,
        "saved since the last poll"
    );
    assert_eq!(svc.edit_names(|_: &Path| None), asked, "cannot be read");

    // A second save during an upload: the first one's end does not cover it.
    save(&mut svc, 20, "two");
    save(&mut svc, 30, "three");
    end(&mut svc, "done");
    assert_eq!(svc.edit_names(print("three")), asked);
    end(&mut svc, "done");
    assert!(svc.edit_names(print("three")).is_empty());

    for state in ["failed", "cancelled"] {
        let mut store = Value::Map(Vec::new());
        let mut svc = editing_service(&ctx, &mut store, &local);
        save(&mut svc, 10, "one");
        end(&mut svc, state);
        assert_eq!(svc.edit_names(print("one")), asked, "{state}");
    }
}

/// The question before closing names a copy opened and never saved.
#[test]
fn edit_names_lists_the_watched_copies() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let local = PathBuf::from("/c/a.txt"); // nothing is read: the fingerprints are stubs
    assert!(
        listed_service(&ctx, &mut store)
            .edit_names(first)
            .is_empty()
    );
    let mut svc = editing_service(&ctx, &mut store, &local);
    assert_eq!(svc.edit_names(first), ["a.txt (h)"]);
    // Edit again: watched only once the new download has arrived.
    let _ = svc.edit_entry(2, local.clone());
    assert!(svc.edit_names(first).is_empty());
    let finish = |svc: &mut FilesService, state: &str| {
        let job = job_of(state, false, "edit:2", &local);
        let _ = svc.transfer_finished(
            &ctx,
            &job,
            2000,
            |_: &Path| Some((5, "first".to_owned())),
            |_| Some((SystemTime::UNIX_EPOCH, 5)),
        );
    };
    finish(&mut svc, "failed");
    assert!(svc.edit_names(first).is_empty());
    finish(&mut svc, "done");
    assert_eq!(svc.edit_names(first), ["a.txt (h)"]);
}

/// A lock forgets a password typed into Files: in the panel, for the machine and in the working
/// copies that are open.
#[test]
fn forget_typed_passwords_asks_again() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut svc = FilesService::new();
    let mut store = Value::Map(Vec::new());
    svc.set_target(&mut store, Some(&conn("h")), "box", true, &ctx);
    svc.submit_password(&mut store, "typed", &ctx);
    let typed = svc.conn().cloned().expect("conn");
    assert!(typed.get("password").is_some());
    let local = PathBuf::from("/nonexistent/copy");
    svc.open_for_edit(
        &ctx,
        local.clone(),
        typed.clone(),
        b"/r".to_vec(),
        |_| None,
        |_| None,
    );
    // Under way for a file: a check before a save, a question, a save, two downloads.
    let up = EditUpload {
        local: local.clone(),
        conn: typed.clone(),
        remote: b"/r".to_vec(),
        fingerprint: (5, "first".to_owned()),
    };
    svc.side_pending.insert(99, SideStat::Check(up.clone()));
    svc.edit_conflicts.insert(local.clone(), up);
    svc.save_targets
        .insert(local.clone(), (typed.clone(), b"/r".to_vec()));
    svc.edit_pending
        .insert("edit:9".to_owned(), (typed.clone(), b"/r".to_vec(), false));
    svc.view_pending
        .insert("view:9".to_owned(), (typed, b"/r".to_vec()));
    svc.forget_typed_passwords();
    for kept in [
        format!("{:?}", svc.side_pending),
        format!("{:?}", svc.edit_conflicts),
        format!("{:?}", svc.save_targets),
        format!("{:?}", svc.edit_pending),
        format!("{:?}", svc.view_pending),
    ] {
        assert!(!kept.contains("typed"), "{kept}");
    }
    assert!(svc.typed_passwords.is_empty());
    let conn_now = svc.conn().expect("still on the host");
    assert_eq!(conn_now.get("password"), None);
    assert!(!format!("{:?}", svc.edits[&local]).contains("typed"));
    // Typed again: the file open in the editor saves with it too.
    svc.submit_password(&mut store, "again", &ctx);
    assert!(format!("{:?}", svc.edits[&local]).contains("again"));
    // So does what was under way during the lock.
    for kept in [
        format!("{:?}", svc.side_pending[&99]),
        format!("{:?}", svc.edit_conflicts),
        format!("{:?}", svc.save_targets),
        format!("{:?}", svc.edit_pending),
        format!("{:?}", svc.view_pending),
    ] {
        assert!(kept.contains("again"), "{kept}");
    }
}

/// The list in view shows the new size and time of an edited file once its save has arrived; the
/// same path of another machine or container, or another folder, is not listed again.
#[test]
fn a_finished_save_lists_the_folder_in_view_again() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let local = PathBuf::from("/c/a.txt");
    let job = job_of("done", true, &format!("save:{}", local.display()), &local);
    let container = crate::remote::containers::Container::from_parts("docker", "web").unwrap();
    let inside = crate::remote::containers::with_container(&conn("h"), &container);
    for (target, folder, listed) in [
        (conn("h"), None, true),
        (conn("h"), Some(&b"/elsewhere"[..]), false),
        (conn("other"), None, false),
        (inside, None, false),
    ] {
        let mut svc = listed_service(&ctx, &mut Value::Map(Vec::new()));
        let folder = folder.unwrap_or(svc.panel.cwd()).to_vec();
        svc.save_targets.insert(
            local.clone(),
            (target.clone(), remote_join(&folder, b"a.txt")),
        );
        let fx = svc.transfer_finished(&ctx, &job, 1, |_: &Path| None, |_: &Path| None);
        assert_eq!(!runs(&fx).is_empty(), listed, "{target:?} {fx:?}");
    }
}

/// A container's last folder (and its bookmarks, under the same key) belong to its name: a tab
/// restored with the session knows only that, and a recreated container has another ID.
#[test]
fn a_container_remembers_its_folder_by_name() {
    use crate::remote::containers::{Container, with_container};
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let named = |id: &str, name: &str| {
        let mut c = Container::from_parts("docker", id).unwrap();
        c.name = name.to_owned();
        with_container(&conn("h"), &c)
    };
    let mut store = Value::Map(Vec::new());
    let mut open = |conn: &Value| {
        let mut svc = FilesService::new();
        let fx = svc.set_target(&mut store, Some(conn), "box", true, &ctx);
        let [(token, RunPurpose::List(path))] = runs(&fx)[..] else {
            panic!("{fx:?}")
        };
        let path = path.clone();
        let _ = svc.command_done(&ctx, &mut store, token, 0, LS_OUT, b"", true, "", "");
        (path, svc.panel.cwd().to_vec())
    };
    let (first, listed) = open(&named("0123456789ab", "web"));
    assert_ne!(first, listed);
    assert_eq!(open(&named("ba9876543210", "web")).0, listed, "recreated");
    assert_eq!(open(&named("web", "web")).0, listed, "restored by name");
    assert_eq!(open(&named("0123456789ab", "db")).0, first, "another one");
    assert_eq!(open(&conn("h")).0, first, "the host itself");
}

/// A server that lists a name with a path in it must not be able to write outside the folder.
#[test]
fn a_listed_name_that_leaves_the_folder_is_not_downloaded() {
    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let out: &[u8] = b"/srv\n-rw-r--r-- 1 u g 5 Jan  1 00:00 ../../.bashrc\n\
-rw-r--r-- 1 u g 5 Jan  1 00:00 a.txt\n";
    let mut svc = listed_with(&ctx, &mut store, out);
    let fx = svc.download_into(&[1, 2], "/tmp/tg-dl", false, |_| false);
    let jobs = enqueues(&fx);
    assert_eq!(jobs.len(), 1, "{fx:?}");
    assert_eq!(jobs[0].remote, b"/srv/a.txt");
    assert_eq!(
        says(&fx),
        ["Not downloaded: ../../.bashrc is no file name on this computer."]
    );
}

/// The file is written under the raw bytes of its name, so those are what must be looked for.
#[cfg(unix)]
#[test]
fn a_name_that_is_not_utf8_is_asked_about_and_skipped() {
    use std::os::unix::ffi::OsStrExt;

    let env = fake_env();
    let launch = Value::Null;
    let ctx = FilesCtx {
        env: &env,
        launch: &launch,
    };
    let mut store = Value::Map(Vec::new());
    let out: &[u8] = b"/srv\n-rw-r--r-- 1 u g 5 Jan  1 00:00 report-\xff\n";
    let mut svc = listed_with(&ctx, &mut store, out);
    let there = |p: &Path| p.as_os_str().as_bytes() == b"/tmp/tg-dl/report-\xff";
    let question = svc.download_clashes(&[1], "/tmp/tg-dl", there);
    assert!(question.contains("report-\u{fffd}"), "{question:?}");
    assert!(enqueues(&svc.download_into(&[1], "/tmp/tg-dl", true, there)).is_empty());
}
