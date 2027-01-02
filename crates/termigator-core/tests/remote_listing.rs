//! `termigator_core::remote::listing` against the golden corpus
//! (compat/golden/listing_*.json), the non-OSC7, non-scp logic, and
//! the listing/mkdir/rename/delete/chmod commands run for real by a local `sh` on non-UTF-8 names.
// Unix-only for now: uses modes, symlinks, sockets or sh stubs.
#![cfg(unix)]
// The real-command tests are off on macOS: their helpers and imports are unused there.
#![cfg_attr(target_os = "macos", allow(unused_imports, dead_code))]

mod common;

use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value as J;
use termigator_core::config::doc::Value;
use termigator_core::proto::ssh::Env;
use termigator_core::remote::listing::{
    LS_MARKER, RemoteEntry, RemoteOps, browse_conn, display_name, edit_cache_path, host_key,
    human_size, is_auth_failure, machine_key, mode_bits, parse_ls_output, quote_bytes, remote_join,
    remote_parent,
};
use termigator_core::remote::transfers::{HOST_ITEM_LINE, HostOperation, TransferJob, retried};

fn fix_dir() -> String {
    common::repo_root()
        .join("crates/termigator-core/tests/fixtures/ssh")
        .canonicalize()
        .expect("fixtures dir")
        .to_string_lossy()
        .into_owned()
}

fn from_golden(v: &J, fix: &str) -> Value {
    if let Some((tag, p)) = common::tagged(v) {
        let s = || p.as_str().unwrap_or_default().to_owned();
        return match tag {
            "$int" => Value::Int(s().parse().expect("i64")),
            "$float" => Value::Float(s().parse().expect("f64")),
            "$map" => Value::Map(
                p.as_array()
                    .into_iter()
                    .flatten()
                    .map(|kv| (from_golden(&kv[0], fix), from_golden(&kv[1], fix)))
                    .collect(),
            ),
            other => panic!("unknown tag {other}"),
        };
    }
    match v {
        J::Null => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::String(s) => Value::Str(s.replace("@FIX@", fix)),
        J::Array(a) => Value::Seq(a.iter().map(|x| from_golden(x, fix)).collect()),
        other => panic!("not a golden value: {other}"),
    }
}

fn case_env(case: &J, fix: &str) -> Env {
    let tools: Vec<String> = case["which"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(J::as_str)
        .map(str::to_owned)
        .collect();
    Env {
        which: Box::new(move |n| {
            tools
                .iter()
                .any(|t| t == n)
                .then(|| format!("/usr/bin/{n}"))
        }),
        control_dir: case["control_dir"].as_str().map(str::to_owned),
        home: Some(fix.to_owned()),
    }
}

fn byte_list(v: &J) -> Vec<Vec<u8>> {
    v.as_array()
        .expect("list")
        .iter()
        .map(common::bytes)
        .collect()
}

/// The golden files write the fixture directory as `@FIX@`.
fn replace_fix(b: &[u8], fix: &str) -> Vec<u8> {
    let (needle, mut out, mut i) = (b"@FIX@".as_slice(), Vec::new(), 0);
    while i < b.len() {
        if b[i..].starts_with(needle) {
            out.extend_from_slice(fix.as_bytes());
            i += needle.len();
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

#[test]
fn argv_matches_golden() {
    let fix = fix_dir();
    let cases = common::golden("listing_argv");
    assert!(cases.len() > 400);
    for case in &cases {
        let n = common::name(case);
        let conn = from_golden(&case["conn"], &fix);
        let launch = from_golden(&case["launch"], &fix);
        let env = case_env(case, &fix);
        let ops = RemoteOps {
            conn: &conn,
            launch: &launch,
            env: &env,
        };
        let args = byte_list(&case["args"]);
        // The login shell runs these too: a path with a backslash must not reach it.
        let bad: &[u8] = b"/tmp/a\\'b";
        for (what, argv) in [
            ("stat", ops.stat_argv(bad)),
            ("mkdir", ops.mkdir_argv(bad)),
            ("chmod", ops.chmod_argv(&[bad], 0o644, false)),
        ] {
            if !ops.windows() {
                assert_eq!(
                    argv,
                    Err(termigator_core::remote::listing::BACKSLASH_MSG.to_owned()),
                    "{n} {what}"
                );
            }
        }
        let got = match case["fn"].as_str().expect("fn") {
            "exec" => ops.exec_argv(&args[0]),
            "list" => ops.list_dir_argv(&args[0]),
            "mkdir" => ops.mkdir_argv(&args[0]),
            "rename" => ops.rename_argv(&args[0], &args[1]),
            "delete" => ops.delete_argv(&args[0]),
            "delete_many" => ops.delete_many_argv(&args),
            "chmod" => ops.chmod_argv(
                &args,
                case["mode"].as_i64().expect("mode"),
                case["recursive"].as_bool().expect("recursive"),
            ),
            other => panic!("{n}: unknown fn {other}"),
        };
        // Deliberately changed after the Python oracle: a backslash in a path run through the
        // login shell is refused (fish reads it as an escape inside quotes).
        let refuses = matches!(
            case["fn"].as_str(),
            Some("delete" | "delete_many" | "mkdir" | "chmod")
        ) && !ops.windows();
        if refuses && case.get("error").is_none() && args.iter().any(|a| a.contains(&b'\\')) {
            assert_eq!(
                got,
                Err(termigator_core::remote::listing::BACKSLASH_MSG.to_owned()),
                "{n}"
            );
            continue;
        }
        // A backslash in an argument is quoted twice: the fish round-trip test covers that.
        if !ops.windows() && case.get("error").is_none() && args.iter().any(|a| a.contains(&b'\\'))
        {
            continue;
        }
        if case.get("error").is_some() {
            let msg = case["message"].as_str().expect("message");
            if common::sshpass_error(msg) {
                continue;
            }
            assert_eq!(got, Err(msg.to_owned()), "{n}");
        } else {
            let want: Vec<Vec<u8>> = byte_list(&case["expect"])
                .into_iter()
                .map(|a| replace_fix(&a, &fix))
                .collect();
            let want = common::requoted(want, ops.windows());
            assert_eq!(got, Ok(common::platform_argv(want)), "{n}");
        }
    }
}

fn entry_from_golden(e: &J) -> RemoteEntry {
    let text = |k: &str| String::from_utf8(common::bytes(&e[k])).expect("utf-8 field");
    RemoteEntry {
        name: common::bytes(&e["name"]),
        is_dir: e["is_dir"].as_bool().expect("is_dir"),
        is_link: e["is_link"].as_bool().expect("is_link"),
        size: e["size"].as_i64().expect("size"),
        mode: text("mode"),
        mtime: text("mtime"),
        link_target: common::bytes(&e["link_target"]),
        owner: text("owner"),
        hidden: common::bytes(&e["name"]).starts_with(b"."),
    }
}

#[test]
fn parse_matches_golden() {
    let cases = common::golden("listing_parse");
    assert!(cases.len() > 200);
    for case in &cases {
        let n = common::name(case);
        let got = parse_ls_output(&common::bytes(&case["input"]));
        if case.get("error").is_some() {
            let msg = case["message"].as_str().expect("message");
            if common::sshpass_error(msg) {
                continue;
            }
            assert_eq!(got, Err(msg.to_owned()), "{n}");
        } else {
            let want = (
                common::bytes(&case["expect"]["cwd"]),
                case["expect"]["entries"]
                    .as_array()
                    .expect("entries")
                    .iter()
                    .map(entry_from_golden)
                    .collect::<Vec<_>>(),
            );
            assert_eq!(got, Ok(want), "{n}");
        }
    }
}

#[test]
fn misc_matches_golden() {
    let fix = fix_dir();
    let cases = common::golden("listing_misc");
    assert!(cases.len() > 350);
    for case in &cases {
        let n = common::name(case);
        let a = &case["args"];
        let want = &case["expect"];
        match case["fn"].as_str().expect("fn") {
            "mode_bits" => {
                let got = mode_bits(a[0].as_str().expect("mode"));
                assert_eq!(i64::from(got), want.as_i64().expect("int"), "{n}");
            }
            "human_size" => {
                let (_, v) = common::tagged(&a[0]).expect("$int");
                let got = human_size(v.as_str().expect("digits").parse().expect("i64"));
                assert_eq!(got, want.as_str().expect("str"), "{n}");
            }
            "display_name" => {
                assert_eq!(
                    display_name(&common::bytes(&a[0])),
                    want.as_str().expect("str"),
                    "{n}"
                );
            }
            "host_key" => {
                let conn = from_golden(&a[0], &fix);
                assert_eq!(host_key(&conn), want.as_str().expect("str"), "{n}");
            }
            "edit_cache_path" => {
                let conn = from_golden(&a[0], &fix);
                let root = PathBuf::from(a[2].as_str().expect("root"));
                let got = edit_cache_path(&conn, &common::bytes(&a[1]), Some(&root));
                assert_eq!(got.as_os_str().as_bytes(), common::bytes(want), "{n}");
            }
            "remote_join" => {
                let got = remote_join(&common::bytes(&a[0]), &common::bytes(&a[1]));
                assert_eq!(got, common::bytes(want), "{n}");
            }
            "remote_parent" => {
                assert_eq!(
                    remote_parent(&common::bytes(&a[0])),
                    common::bytes(want),
                    "{n}"
                );
            }
            "browse_conn" => {
                let got = browse_conn(&from_golden(&a[0], &fix));
                assert_eq!(got, from_golden(want, &fix), "{n}");
            }
            other => panic!("{n}: unknown fn {other}"),
        }
    }
}

// ---------------------------------------------------------------------------- real sh

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("remote_listing_{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

fn os(b: &[u8]) -> OsString {
    OsString::from_vec(b.to_vec())
}

fn path_bytes(dir: &Path, name: &[u8]) -> Vec<u8> {
    [dir.as_os_str().as_bytes(), b"/", name].concat()
}

fn at(dir: &Path, parts: &[&[u8]]) -> PathBuf {
    let mut p = dir.to_path_buf();
    for part in parts {
        p.push(os(part));
    }
    p
}

fn ops_env() -> Env {
    Env {
        which: Box::new(|_| None),
        control_dir: None,
        home: None,
    }
}

/// Run the remote command of `argv` with a local `sh -c` (what the remote login shell would do).
fn run_remote(argv: &[Vec<u8>], prefix: &[u8], env: &[(&str, &str)]) -> (Vec<u8>, Vec<u8>, bool) {
    let cmd = [prefix, argv.last().expect("remote command")].concat();
    let mut c = Command::new("sh");
    c.arg("-c").arg(os(&cmd));
    for (k, v) in env {
        c.env(k, v);
    }
    let out = c.output().expect("sh");
    (out.stdout, out.stderr, out.status.success())
}

fn conn() -> Value {
    Value::Map(vec![
        (Value::Str("host".into()), Value::Str("srv".into())),
        (Value::Str("user".into()), Value::Str("root".into())),
    ])
}

#[test]
// The "server" is this machine: on macOS APFS refuses non-UTF-8 names and the tools are BSD's,
// while the panel's commands are for Linux servers.
#[cfg(not(target_os = "macos"))]
fn real_listing_keeps_non_utf8_newline_and_arrow_names() {
    let dir = scratch("list");
    let names: [&[u8]; 6] = [
        b"caf\xe9",
        b"new\nline",
        b"a -> b",
        b"my file.txt",
        b"it's \"q\"",
        b"plain",
    ];
    for n in names {
        std::fs::write(os(&path_bytes(&dir, n)), b"x").expect("file");
    }
    std::os::unix::fs::symlink("plain", os(&path_bytes(&dir, b"link -> \xff"))).expect("link");
    std::fs::create_dir(os(&path_bytes(&dir, b"d\xe9"))).expect("dir");

    let (conn, launch, env) = (conn(), Value::Null, ops_env());
    let ops = RemoteOps {
        conn: &conn,
        launch: &launch,
        env: &env,
    };
    let argv = ops.list_dir_argv(dir.as_os_str().as_bytes()).expect("argv");
    // `.bashrc` noise before the marker and a TIME_STYLE that used to eat the first word.
    let (out, _, ok) = run_remote(&argv, b"echo noise; ", &[("TIME_STYLE", "long-iso")]);
    assert!(ok);
    assert!(out.starts_with(b"noise\n"));
    let (cwd, entries) = parse_ls_output(&out).expect("parse");
    assert_eq!(
        cwd,
        std::fs::canonicalize(&dir)
            .expect("canon")
            .as_os_str()
            .as_bytes()
    );
    let mut got: Vec<&[u8]> = entries.iter().map(|e| e.name.as_slice()).collect();
    got.sort();
    let mut want: Vec<&[u8]> = names.to_vec();
    want.extend([b"link -> \xff".as_slice(), b"d\xe9"]);
    want.sort();
    assert_eq!(got, want);
    let link = entries
        .iter()
        .find(|e| e.name == b"link -> \xff")
        .expect("link");
    assert!(link.is_link);
    assert_eq!(link.link_target, b"plain");
    assert!(
        entries
            .iter()
            .find(|e| e.name == b"d\xe9")
            .expect("dir")
            .is_dir
    );
    assert_eq!(display_name(b"caf\xe9"), "caf\u{fffd}");
    assert!(
        out.windows(LS_MARKER.len())
            .any(|w| w == LS_MARKER.as_bytes())
    );
}

#[test]
// The "server" is this machine: on macOS APFS refuses non-UTF-8 names and the tools are BSD's,
// while the panel's commands are for Linux servers.
#[cfg(not(target_os = "macos"))]
fn real_stat_gives_size_and_mtime() {
    let dir = scratch("stat");
    let file = dir.join("it's.txt");
    std::fs::write(&file, b"12345").expect("file");
    let (conn, launch, env) = (conn(), Value::Null, ops_env());
    let ops = RemoteOps {
        conn: &conn,
        launch: &launch,
        env: &env,
    };
    let argv = ops.stat_argv(file.as_os_str().as_bytes()).expect("argv");
    let (out, _, ok) = run_remote(&argv, b"", &[]);
    assert!(ok);
    let text = String::from_utf8_lossy(&out);
    let mut it = text.split_whitespace();
    assert_eq!(it.next(), Some("5"));
    assert!(
        it.next().is_some_and(|m| m.parse::<u64>().is_ok()),
        "{text}"
    );
}

#[test]
fn real_tilde_expands_and_missing_dir_fails() {
    let home = scratch("home");
    std::fs::create_dir_all(home.join("my dir")).expect("dirs");
    let home = std::fs::canonicalize(&home).expect("canon");
    let (conn, launch, env) = (conn(), Value::Null, ops_env());
    let ops = RemoteOps {
        conn: &conn,
        launch: &launch,
        env: &env,
    };
    let home_s = home.to_str().expect("utf-8");
    for (typed, want) in [
        (&b"~"[..], home.clone()),
        (b"~/", home.clone()),
        (b"~/my dir", home.join("my dir")),
    ] {
        let argv = ops.list_dir_argv(typed).expect("argv");
        let (out, _, ok) = run_remote(&argv, b"", &[("HOME", home_s)]);
        assert!(ok);
        let (cwd, _) = parse_ls_output(&out).expect("parse");
        assert_eq!(cwd, want.as_os_str().as_bytes(), "{typed:?}");
    }
    let argv = ops.list_dir_argv(b"~/nope").expect("argv");
    assert!(!run_remote(&argv, b"", &[("HOME", home_s)]).2);
}

#[test]
// The "server" is this machine: on macOS APFS refuses non-UTF-8 names and the tools are BSD's,
// while the panel's commands are for Linux servers.
#[cfg(not(target_os = "macos"))]
fn real_rename_never_clobbers_and_moves_non_utf8() {
    let d = scratch("rename");
    let p = |n: &[u8]| path_bytes(&d, n);
    std::fs::create_dir(os(&p(b"dir"))).expect("dir");
    std::fs::write(os(&p(b"a.txt")), "A").expect("a");
    std::fs::write(os(&p(b"b.txt")), "precious").expect("b");
    std::fs::write(os(&p(b"it's c\xe9")), "C").expect("c");
    let (conn, launch, env) = (conn(), Value::Null, ops_env());
    let ops = RemoteOps {
        conn: &conn,
        launch: &launch,
        env: &env,
    };
    let run =
        |a: &[u8], b: &[u8]| run_remote(&ops.rename_argv(&p(a), &p(b)).expect("argv"), b"", &[]);

    let (_, err, ok) = run(b"a.txt", b"b.txt");
    assert!(!ok && String::from_utf8_lossy(&err).contains("already exists"));
    assert_eq!(std::fs::read(os(&p(b"b.txt"))).expect("b"), b"precious");
    assert!(!run(b"it's c\xe9", b"dir").2);
    assert_eq!(std::fs::read_dir(os(&p(b"dir"))).expect("dir").count(), 0);
    assert!(run(b"it's c\xe9", b"new \xe9 name").2);
    assert_eq!(
        std::fs::read(os(&p(b"new \xe9 name"))).expect("moved"),
        b"C"
    );
}

#[test]
// The "server" is this machine: on macOS APFS refuses non-UTF-8 names and the tools are BSD's,
// while the panel's commands are for Linux servers.
#[cfg(not(target_os = "macos"))]
fn real_mkdir_delete_chmod_hit_the_right_non_utf8_files() {
    let d = scratch("ops");
    let p = |n: &[u8]| path_bytes(&d, n);
    let (conn, launch, env) = (conn(), Value::Null, ops_env());
    let ops = RemoteOps {
        conn: &conn,
        launch: &launch,
        env: &env,
    };

    assert!(
        run_remote(
            &ops.mkdir_argv(&p(b"n\xe9w dir/sub")).expect("argv"),
            b"",
            &[]
        )
        .2
    );
    assert!(Path::new(&os(&p(b"n\xe9w dir/sub"))).is_dir());

    std::fs::write(os(&p(b"keep")), "k").expect("keep");
    std::fs::write(os(&p(b"caf\xe9")), "x").expect("file");
    std::fs::write(os(&p(b"caf\xc3\xa9")), "y").expect("utf8 twin");
    let argv = ops
        .chmod_argv(&[p(b"caf\xe9")], 0o600, false)
        .expect("argv");
    assert!(run_remote(&argv, b"", &[]).2);
    let mode = |n: &[u8]| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(os(&p(n)))
            .expect("meta")
            .permissions()
            .mode()
            & 0o7777
    };
    assert_eq!(mode(b"caf\xe9"), 0o600);
    assert_ne!(
        mode(b"caf\xc3\xa9"),
        0o600,
        "the UTF-8 twin must not be touched"
    );

    let argv = ops
        .delete_many_argv(&[p(b"caf\xe9"), p(b"n\xe9w dir")])
        .expect("argv");
    assert!(run_remote(&argv, b"", &[]).2);
    assert!(
        !Path::new(&os(&p(b"caf\xe9"))).exists() && !Path::new(&os(&p(b"n\xe9w dir"))).exists()
    );
    assert!(Path::new(&os(&p(b"caf\xc3\xa9"))).exists() && Path::new(&os(&p(b"keep"))).exists());
}

#[test]
fn quote_bytes_round_trips_through_sh_and_matches_shell_quote() {
    let samples: [&[u8]; 14] = [
        b"",
        b"plain",
        b"a b",
        b"it's",
        b"\"q\"",
        b"$HOME `id` ;&|<>*?[]{}()#!~\\",
        b"caf\xe9",
        b"\xff\xfe",
        b"new\nline",
        b"tab\t",
        b"-rf",
        "zażółć".as_bytes(),
        b"a\x01b",
        b"/safe/p-1_2.3@x%y+z=w:v,u",
    ];
    for s in samples {
        let q = quote_bytes(s);
        let mut c = Command::new("sh");
        c.arg("-c")
            .arg(os(&[b"printf %s ".as_slice(), &q].concat()));
        assert_eq!(c.output().expect("sh").stdout, s, "{s:?}");
        // A backslash differs on purpose: fish reads it inside single quotes.
        if let Ok(t) = std::str::from_utf8(s)
            && !t.contains('\\')
        {
            assert_eq!(q, termigator_core::shell::quote(t).into_bytes(), "{t:?}");
        }
    }
}

/// A folder name from the server must stay data for a fish login shell too: the command is
/// quoted once for `sh -c`, and fish parses that first.
#[test]
fn quote_bytes_keeps_a_backslash_name_data_under_fish() {
    if Command::new("fish").arg("--version").output().is_err() {
        eprintln!("no fish here: skipped");
        return;
    }
    let samples: [&[u8]; 5] = [
        br#"x\'\"'\';echo INJECTED #;'"#,
        br"a\b",
        br"a\\b",
        br"end\",
        br"\' \\' '\",
    ];
    for s in samples {
        let script = [b"printf %s ".as_slice(), &quote_bytes(s)].concat();
        let line = [b"sh -c ".as_slice(), &quote_bytes(&script)].concat();
        for shell in ["fish", "sh"] {
            let mut c = Command::new(shell);
            if shell == "fish" {
                c.arg("--no-config");
            }
            let out = c.arg("-c").arg(os(&line)).output().expect(shell);
            assert_eq!(
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(s),
                "{shell}"
            );
        }
    }
}

fn queued_shell(shell: &[&str], argv: &[Vec<u8>]) -> termigator_core::proc::runner::Command {
    let mut cmd = termigator_core::proc::runner::Command::new(shell.iter().copied());
    cmd.argv
        .extend(["-c".into(), os(argv.last().expect("remote command"))]);
    cmd.env = termigator_core::platform::process_env();
    cmd.timeout = Some(std::time::Duration::from_secs(3));
    cmd
}

fn queued_ops<T>(f: impl FnOnce(RemoteOps<'_>) -> T) -> T {
    f(RemoteOps {
        conn: &conn(),
        launch: &Value::Null,
        env: &ops_env(),
    })
}

fn item_lines(output: &[u8]) -> usize {
    output
        .split(|&b| b == b'\n')
        .filter(|line| *line == HOST_ITEM_LINE)
        .count()
}

#[test]
fn folder_copy_refuses_conflicts_before_writing_any_entry() {
    use std::fs;
    use std::os::unix::fs::symlink;
    use termigator_core::proc::runner::spawn;
    for shell in [&["sh"][..], &["bash"], &["dash"], &["busybox", "sh"]] {
        if Command::new(shell[0])
            .args(&shell[1..])
            .args(["-c", "true"])
            .status()
            .is_err()
        {
            eprintln!("{shell:?} not installed: skipped");
            continue;
        }
        let root = tempfile::tempdir().expect("root");
        let p = |name| path_bytes(root.path(), name);
        let source = p(b"-project");
        let target = p(b"target");
        let original = p(b"outside");
        let diff = p(b"target/-project/.nested/-settings\n ini");
        let input = p(b"-project/.nested/-settings\n ini");
        let touched = p(b"target/-project/ordinary");
        fs::create_dir_all(os(&p(b"-project/.nested"))).expect("source");
        fs::create_dir_all(os(&p(b"target/-project/.nested"))).expect("destination");
        fs::write(os(&original), b"outside").expect("outside");
        fs::write(os(&p(b"-project/ordinary")), b"new").expect("ordinary");
        fs::write(os(&input), b"secret").expect("settings");
        symlink(os(&original), os(&diff)).expect("link");
        for conflict in ["link", "file over folder", "folder over file"] {
            for queued in [true, false] {
                let argv = queued_ops(|ops| {
                    if queued {
                        ops.host_copy_argv(
                            HostOperation::Copy,
                            std::slice::from_ref(&source),
                            &target,
                            false,
                        )
                    } else {
                        ops.copy_many_argv(std::slice::from_ref(&source), &target)
                    }
                    .expect("argv")
                });
                let out = spawn(queued_shell(shell, &argv))
                    .expect("spawn")
                    .wait()
                    .expect("outcome");
                assert_ne!(out.code(), 0, "{shell:?} {queued} {conflict}: {out:?}");
                assert!(out.stderr.windows(diff.len()).any(|s| s == diff), "{out:?}");
                assert!(
                    !Path::new(&os(&touched)).exists(),
                    "{conflict}: wrote another entry"
                );
                assert_eq!(fs::read(os(&original)).expect("outside"), b"outside");
            }
            if conflict == "link" {
                assert!(fs::symlink_metadata(os(&diff)).expect("link").is_symlink());
                fs::remove_file(os(&diff)).expect("unlink");
                fs::create_dir(os(&diff)).expect("folder");
            } else if conflict == "file over folder" {
                fs::remove_dir(os(&diff)).expect("remove target folder");
                fs::write(os(&diff), b"old").expect("target file");
                fs::remove_file(os(&input)).expect("remove source file");
                fs::create_dir(os(&input)).expect("source folder");
            }
        }
        assert_eq!(fs::read(os(&diff)).expect("target file"), b"old");
        fs::remove_file(os(&diff)).expect("remove clash");
        let argv = queued_ops(|ops| ops.copy_many_argv(std::slice::from_ref(&source), &target))
            .expect("argv");
        let out = spawn(queued_shell(shell, &argv))
            .expect("spawn")
            .wait()
            .expect("outcome");
        assert_eq!(out.code(), 0, "{out:?}");
        assert!(Path::new(&os(&diff)).is_dir());
        assert_eq!(fs::read(os(&touched)).expect("ordinary"), b"new");
    }
}
#[test]
fn queued_host_commands_copy_move_and_retry_under_login_shells() {
    use HostOperation::{Copy, CopyAs, Move};
    use std::fs;
    use termigator_core::proc::runner::spawn;
    for shell in [
        &["sh"][..],
        &["dash"],
        &["busybox", "sh"],
        &["tcsh", "-f"],
        &["csh", "-f"],
    ] {
        if shell[0] != "sh"
            && Command::new(shell[0])
                .args(&shell[1..])
                .args(["-c", "true"])
                .status()
                .is_err()
        {
            continue;
        }
        let d = scratch(shell[0]);
        let p = |name| path_bytes(&d, name);
        let source = p(b"it's spaced");
        let later = p(b"later");
        let dst = p(b"target dir");
        fs::create_dir(os(&dst)).expect("destination");
        fs::write(os(&source), "first").expect("first");
        fs::write(os(&later), "last").expect("last");
        let run = |argv: &[Vec<u8>], armed: bool| {
            let mut cmd = queued_shell(shell, argv);
            if armed {
                cmd.stdin = b"start\n".to_vec();
                cmd.keep_stdin = true;
            }
            spawn(cmd).expect("spawn").wait().expect("outcome")
        };
        let build = |op, sources: &[Vec<u8>], target: &[u8]| {
            queued_ops(|ops| {
                ops.host_copy_argv(op, sources, target, false)
                    .expect("argv")
            })
        };
        let argv = build(Copy, &[source.clone(), p(b"missing"), later.clone()], &dst);
        let out = run(&argv, true);
        assert_eq!(out.code(), 1, "{shell:?}: {out:?}");
        assert_eq!(item_lines(&out.stdout), 3, "{shell:?}: {out:?}");
        assert_eq!(
            fs::read(os(&p(b"target dir/it's spaced"))).expect("first"),
            b"first"
        );
        assert_eq!(
            fs::read(os(&p(b"target dir/later"))).expect("last"),
            b"last"
        );

        let argv = build(
            CopyAs,
            std::slice::from_ref(&source),
            &p(b"target dir/later"),
        );
        let out = run(&argv, true);
        assert_eq!(out.code(), 17, "{shell:?}: {out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("'later' already exists"));
        assert_eq!(
            fs::read(os(&p(b"target dir/later"))).expect("last"),
            b"last"
        );
        let out = run(
            &build(
                CopyAs,
                std::slice::from_ref(&source),
                &p(b"target dir/new name"),
            ),
            false,
        );
        assert_eq!(out.code(), 0, "{shell:?}: {out:?}");
        assert_eq!(
            fs::read(os(&p(b"target dir/new name"))).expect("new name"),
            b"first"
        );

        fs::create_dir(os(&p(b"merge dir"))).expect("source folder");
        fs::create_dir(os(&p(b"target dir/merge dir"))).expect("target folder");
        fs::write(os(&p(b"merge dir/.hidden")), "new").expect("new");
        fs::write(os(&p(b"target dir/merge dir/keep")), "keep").expect("keep");
        let job = queued_ops(|ops| {
            TransferJob::on_host(&ops, Move, vec![p(b"merge dir"), later], dst, Vec::new())
                .expect("move job")
        });
        let out = run(&job.argv, true);
        assert_eq!(out.code(), 0, "{shell:?}: {out:?}");
        assert_eq!(item_lines(&out.stdout), 2);
        assert!(!Path::new(&os(&p(b"merge dir"))).exists());
        assert_eq!(
            fs::read(os(&p(b"target dir/merge dir/.hidden"))).expect("merged"),
            b"new"
        );
        assert_eq!(
            fs::read(os(&p(b"target dir/merge dir/keep"))).expect("kept"),
            b"keep"
        );
        assert_eq!(
            run(&job.argv, false).code(),
            1,
            "only Retry skips moved sources"
        );
        let again = retried(&job);
        assert_eq!(run(&again.argv, true).code(), 0, "{shell:?} retry");
        fs::remove_file(os(&p(b"target dir/later"))).expect("remove destination");
        assert_eq!(
            run(&again.argv, true).code(),
            1,
            "{shell:?} missing on both sides"
        );
        fs::remove_dir_all(d).expect("cleanup");
    }
}

#[test]
fn queued_host_eof_kills_cp_but_no_handshake_does_not() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc;
    use std::time::Duration;
    use termigator_core::proc::runner::spawn;
    let d = scratch("host-copy-cancel");
    let cp = d.join("cp");
    fs::write(&cp, "#!/bin/sh\nprintf '%s\\n' \"$$\"; exec sleep 30\n").expect("stub cp");
    fs::set_permissions(&cp, fs::Permissions::from_mode(0o700)).expect("chmod");
    let argv = queued_ops(|ops| {
        ops.host_copy_argv(
            HostOperation::Copy,
            &[b"/source".to_vec()],
            b"/target",
            false,
        )
        .expect("argv")
    });
    let mut cmd = queued_shell(&["sh"], &argv);
    cmd.env.insert(
        "PATH".into(),
        std::env::join_paths([d.as_path(), Path::new("/usr/bin"), Path::new("/bin")])
            .expect("PATH"),
    );
    let (tx, rx) = mpsc::channel();
    cmd.stdout_chunks = Some(tx);
    cmd.stdin = b"start\n".to_vec();
    cmd.keep_stdin = true;
    let mut r = spawn(cmd.clone()).expect("spawn");
    let mut stdout = Vec::new();
    while !stdout.ends_with(b"\n") {
        stdout.extend(rx.recv_timeout(Duration::from_secs(1)).expect("cp started"));
    }
    let pid = std::str::from_utf8(&stdout).expect("pid").trim();
    r.close_stdin();
    let out = r.wait().expect("outcome");
    assert_eq!(out.code(), 143, "{out:?}");
    assert!(!out.timed_out);
    assert!(
        !Command::new("sh")
            .args(["-c", "kill -0 \"$1\" 2>/dev/null", "sh", pid])
            .status()
            .expect("kill -0")
            .success()
    );

    fs::write(&cp, "#!/bin/sh\nsleep 0.1; printf 'completed\\n'\n").expect("stub cp");
    cmd.stdout_chunks = None;
    cmd.stdin.clear();
    cmd.keep_stdin = false;
    let out = spawn(cmd).expect("spawn").wait().expect("outcome");
    assert_eq!(out.code(), 0, "{out:?}");
    assert!(out.stdout.starts_with(b"completed\n"));
    fs::remove_dir_all(d).expect("cleanup");
}

#[test]
fn queued_host_move_finishes_its_current_item_on_eof() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc;
    use std::time::Duration;
    use termigator_core::proc::runner::spawn;
    let d = scratch("host-move-cancel");
    let gate = d.join("gate");
    assert!(
        Command::new("mkfifo")
            .arg(&gate)
            .status()
            .expect("mkfifo")
            .success()
    );
    let mv = d.join("mv");
    fs::write(&mv, "#!/bin/sh\nprintf 'moving\\n'; read -r line < \"$GATE\"; PATH=/usr/bin:/bin exec mv \"$@\"\n").expect("stub mv");
    fs::set_permissions(&mv, fs::Permissions::from_mode(0o700)).expect("chmod");
    let first = d.join("first");
    let second = d.join("second");
    let dst = d.join("destination");
    fs::write(&first, "first").expect("first");
    fs::write(&second, "second").expect("second");
    fs::create_dir(&dst).expect("destination");
    let argv = queued_ops(|ops| {
        ops.host_copy_argv(
            HostOperation::Move,
            &[
                first.as_os_str().as_bytes().to_vec(),
                second.as_os_str().as_bytes().to_vec(),
            ],
            dst.as_os_str().as_bytes(),
            false,
        )
        .expect("argv")
    });
    let (tx, rx) = mpsc::channel();
    let mut cmd = queued_shell(&["sh"], &argv);
    cmd.env.insert("GATE".into(), gate.clone().into_os_string());
    cmd.env.insert(
        "PATH".into(),
        std::env::join_paths([d.as_path(), Path::new("/usr/bin"), Path::new("/bin")])
            .expect("PATH"),
    );
    cmd.stdout_chunks = Some(tx);
    cmd.stdin = b"start\n".to_vec();
    cmd.keep_stdin = true;
    let mut r = spawn(cmd).expect("spawn");
    let mut stdout = Vec::new();
    while !stdout.ends_with(b"\n") {
        stdout.extend(rx.recv_timeout(Duration::from_secs(1)).expect("mv started"));
    }
    assert_eq!(stdout, b"moving\n");
    r.close_stdin();
    assert!(matches!(
        r.receiver().recv_timeout(Duration::from_millis(100)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    fs::write(gate, b"finish\n").expect("release mv");
    let out = r.wait().expect("outcome");
    assert_eq!(out.code(), 143, "{out:?}");
    assert_eq!(
        fs::read(dst.join("first")).expect("finished first"),
        b"first"
    );
    assert!(!first.exists());
    assert_eq!(fs::read(second).expect("second kept"), b"second");
    assert!(!dst.join("second").exists());
    fs::remove_dir_all(d).expect("cleanup");
}

#[test]
fn delete_guard_refuses_placeholders() {
    let (conn, launch, env) = (conn(), Value::Null, ops_env());
    let ops = RemoteOps {
        conn: &conn,
        launch: &launch,
        env: &env,
    };
    for bad in [&b""[..], b"/", b"//", b".", b"./", b"..", b"../", b"..//"] {
        assert!(ops.delete_argv(bad).is_err(), "{bad:?}");
        assert!(
            ops.delete_many_argv(&[&b"/ok"[..], bad]).is_err(),
            "{bad:?}"
        );
    }
    assert!(ops.delete_many_argv::<&[u8]>(&[]).is_err());
    assert!(ops.delete_argv(b"/t/a b").is_ok());
}

/// One private address behind two jump hosts is two machines; the stored key does not change.
#[test]
fn machine_key_tells_jump_hosts_apart() {
    let conn = |jump: &str| {
        termigator_core::config::doc::load(&format!("{{host: 10.0.0.5, user: u{jump}}}"))
            .expect("yaml")
    };
    let (plain, a, b) = (conn(""), conn(", proxy_jump: a"), conn(", jumphost: 'b,c'"));
    assert_eq!(machine_key(&plain), host_key(&plain));
    assert_ne!(machine_key(&a), machine_key(&plain));
    assert_ne!(machine_key(&a), machine_key(&b));
    assert_eq!(host_key(&a), host_key(&b));
}

#[test]
fn copy_and_move_many_argv_quote_and_guard() {
    let (conn, launch, env) = (conn(), Value::Null, ops_env());
    let ops = RemoteOps {
        conn: &conn,
        launch: &launch,
        env: &env,
    };
    let last = |argv: Vec<Vec<u8>>| argv.into_iter().last().expect("remote command");
    let copy = ops
        .copy_many_argv(&[b"/t/a b".as_slice(), b"/t/it's".as_slice()], b"/t/dst")
        .expect("copy");
    assert!(last(copy).ends_with(b" sh /t/dst 0 '/t/a b' '/t/it'\"'\"'s'"));
    let mv = ops
        .move_many_argv(&[b"/t/a".as_slice()], b"/t/it's dir")
        .expect("move");
    let cmd = last(mv);
    let cmd_s = String::from_utf8_lossy(&cmd);
    // csh takes no line break inside quotes, and expands "!" there unless a blank or "=" follows.
    assert!(!cmd.contains(&b'\n'), "{cmd_s}");
    assert!(
        cmd.iter()
            .zip(cmd.iter().skip(1))
            .all(|(&c, &next)| c != b'!' || next == b' ' || next == b'='),
        "{cmd_s}"
    );
    assert!(cmd.starts_with(b"exec sh -c "), "{cmd_s}");
    assert!(cmd.ends_with(b" sh '/t/it'\"'\"'s dir' 0 /t/a"), "{cmd_s}");
    // Refused sources and empty targets.
    for bad in [&b""[..], b"/", b"//", b".", b"./", b"..", b"../"] {
        assert!(
            ops.copy_many_argv(&[b"/ok".as_slice(), bad], b"/dst")
                .is_err(),
            "{bad:?}"
        );
        assert!(ops.move_many_argv(&[bad], b"/dst").is_err(), "{bad:?}");
    }
    assert!(ops.copy_many_argv::<&[u8], _>(&[], b"/dst").is_err());
    assert!(
        ops.move_many_argv::<&[u8], _>(&[b"/ok".as_slice()], b"")
            .is_err()
    );
    // A folder into itself (also with trailing slashes) is refused.
    for (src, dst) in [
        (b"/t/a".as_slice(), b"/t/a".as_slice()),
        (b"/t/a/".as_slice(), b"/t/a".as_slice()),
        (b"/t/a".as_slice(), b"/t/a/b".as_slice()),
        (b"/t/a/".as_slice(), b"/t/a/b/".as_slice()),
    ] {
        assert_eq!(
            ops.copy_many_argv(&[b"/other".as_slice(), src], dst),
            Err("A folder cannot go into itself.".to_owned()),
            "{src:?} -> {dst:?}"
        );
        assert_eq!(
            ops.move_many_argv(&[src], dst),
            Err("A folder cannot go into itself.".to_owned()),
            "{src:?} -> {dst:?}"
        );
    }
    // A sibling sharing the prefix is fine.
    assert!(ops.copy_many_argv(&[b"/t/a".as_slice()], b"/t/ab").is_ok());
    // Copy under a new name: one cp onto the full target path, refusing an existing one.
    let script = String::from_utf8(last(
        ops.copy_as_argv(b"/t/a b", b"/t/new's name")
            .expect("copy as"),
    ))
    .expect("utf8");
    assert!(
        script.contains("cp -R -p --")
            && script.contains("exit 17")
            && script.contains("already exists"),
        "{script}"
    );
    for (src, dst) in [
        (b"/t/a".as_slice(), b"/t/a".as_slice()),
        (b"/t/a".as_slice(), b"/t/a/b".as_slice()),
        (b"/".as_slice(), b"/t/b".as_slice()),
    ] {
        assert!(ops.copy_as_argv(src, dst).is_err(), "{src:?} -> {dst:?}");
    }
    // Windows hosts are refused whole.
    let win =
        Value::from_json(&serde_json::json!({"host": "h", "user": "u", "remote_os": "windows"}));
    let win_ops = RemoteOps {
        conn: &win,
        launch: &launch,
        env: &env,
    };
    assert_eq!(
        win_ops.copy_many_argv(&[b"/C:/a".as_slice()], b"/C:/b"),
        Err("Copying within a Windows host is not available yet.".to_owned())
    );
    assert_eq!(
        win_ops.move_many_argv(&[b"/C:/a".as_slice()], b"/C:/b"),
        Err("Copying within a Windows host is not available yet.".to_owned())
    );
    assert_eq!(
        win_ops.copy_as_argv(b"/C:/a", b"/C:/b"),
        Err("Copying within a Windows host is not available yet.".to_owned())
    );
}

#[test]
#[cfg(not(target_os = "macos"))]
fn real_move_many_merges_folders_and_overwrites_files() {
    let d = scratch("move_merge");
    std::fs::create_dir_all(at(&d, &[b"src", b"x"])).expect("src");
    std::fs::create_dir_all(at(&d, &[b"dst", b"x"])).expect("dst");
    std::fs::write(at(&d, &[b"src", b"x", b"a"]), b"new").expect("a");
    std::fs::write(at(&d, &[b"src", b"x", b"b"]), b"B").expect("b");
    std::fs::write(at(&d, &[b"src", b"x", b".h"]), b"H").expect(".h");
    std::fs::write(at(&d, &[b"src", b"x", b"..x"]), b"X").expect("..x");
    std::fs::write(at(&d, &[b"dst", b"x", b"a"]), b"old").expect("old a");
    std::fs::write(at(&d, &[b"dst", b"x", b"c"]), b"C").expect("c");

    let (conn, launch, env) = (conn(), Value::Null, ops_env());
    let ops = RemoteOps {
        conn: &conn,
        launch: &launch,
        env: &env,
    };
    let argv = ops
        .move_many_argv(&[path_bytes(&d, b"src/x")], path_bytes(&d, b"dst"))
        .expect("argv");
    let (_, err, ok) = run_remote(&argv, b"", &[]);
    assert!(ok, "{}", String::from_utf8_lossy(&err));
    assert_eq!(
        std::fs::read(at(&d, &[b"dst", b"x", b"a"])).expect("a"),
        b"new"
    );
    assert_eq!(
        std::fs::read(at(&d, &[b"dst", b"x", b"b"])).expect("b"),
        b"B"
    );
    assert_eq!(
        std::fs::read(at(&d, &[b"dst", b"x", b".h"])).expect(".h"),
        b"H"
    );
    assert_eq!(
        std::fs::read(at(&d, &[b"dst", b"x", b"c"])).expect("c"),
        b"C"
    );
    assert!(!at(&d, &[b"src", b"x"]).exists(), "src/x must be gone");
}

/// The target is the source's own folder, seen through a link: nothing moves, nothing is lost.
#[test]
#[cfg(all(unix, not(target_os = "macos")))]
fn real_move_many_onto_itself_stops() {
    let d = scratch("move_itself");
    std::fs::create_dir_all(at(&d, &[b"src", b"x"])).expect("src");
    std::fs::write(at(&d, &[b"src", b"x", b"a"]), b"A").expect("a");
    std::fs::write(at(&d, &[b"src", b"f"]), b"F").expect("f");
    std::os::unix::fs::symlink("src", at(&d, &[b"alias"])).expect("alias");

    let (conn, launch, env) = (conn(), Value::Null, ops_env());
    let ops = RemoteOps {
        conn: &conn,
        launch: &launch,
        env: &env,
    };
    let argv = ops
        .move_many_argv(
            &[path_bytes(&d, b"src/x"), path_bytes(&d, b"src/f")],
            path_bytes(&d, b"alias"),
        )
        .expect("argv");
    let (_, err, ok) = run_remote(&argv, b"", &[]);
    let err = String::from_utf8_lossy(&err);
    assert!(!ok && err.matches("are the same").count() == 2, "{err}");
    let read = |p: &[&[u8]]| std::fs::read(at(&d, p)).expect("still there");
    assert_eq!(read(&[b"src", b"x", b"a"]), b"A");
    assert_eq!(read(&[b"src", b"f"]), b"F");
}

#[test]
#[cfg(not(target_os = "macos"))]
fn real_move_many_conflict_leaves_entry_and_continues() {
    let d = scratch("move_conflict");
    std::fs::create_dir_all(at(&d, &[b"src", b"x"])).expect("src");
    std::fs::create_dir_all(at(&d, &[b"dst", b"x", b"conflict"])).expect("dst conflict dir");
    std::fs::write(at(&d, &[b"src", b"x", b"conflict"]), b"file").expect("src conflict");
    std::fs::write(at(&d, &[b"src", b"x", b"ok"]), b"K").expect("ok");

    let (conn, launch, env) = (conn(), Value::Null, ops_env());
    let ops = RemoteOps {
        conn: &conn,
        launch: &launch,
        env: &env,
    };
    let argv = ops
        .move_many_argv(&[path_bytes(&d, b"src/x")], path_bytes(&d, b"dst"))
        .expect("argv");
    let (_, err, ok) = run_remote(&argv, b"", &[]);
    assert!(!ok, "conflict must fail");
    assert!(!err.is_empty(), "conflict must report on stderr");
    assert_eq!(
        std::fs::read(at(&d, &[b"src", b"x", b"conflict"])).expect("stays"),
        b"file"
    );
    assert!(at(&d, &[b"dst", b"x", b"conflict"]).is_dir());
    assert_eq!(
        std::fs::read(at(&d, &[b"dst", b"x", b"ok"])).expect("moved"),
        b"K"
    );
    assert!(!at(&d, &[b"src", b"x", b"ok"]).exists());
}

#[test]
#[cfg(not(target_os = "macos"))]
fn real_move_many_does_not_enter_symlinked_folder_in_target() {
    let d = scratch("move_link_dir");
    std::fs::create_dir_all(at(&d, &[b"src", b"x"])).expect("src");
    std::fs::create_dir_all(at(&d, &[b"dst", b"x"])).expect("dst");
    std::fs::create_dir_all(at(&d, &[b"real"])).expect("real");
    std::os::unix::fs::symlink("../../real", at(&d, &[b"dst", b"x", b"link"])).expect("symlink");
    std::fs::write(at(&d, &[b"src", b"x", b"link"]), b"new").expect("src link");

    let (conn, launch, env) = (conn(), Value::Null, ops_env());
    let ops = RemoteOps {
        conn: &conn,
        launch: &launch,
        env: &env,
    };
    let argv = ops
        .move_many_argv(&[path_bytes(&d, b"src/x")], path_bytes(&d, b"dst"))
        .expect("argv");
    let (_, err, ok) = run_remote(&argv, b"", &[]);
    assert!(!ok, "link to folder in target must fail");
    assert!(!err.is_empty(), "must report on stderr");
    assert!(
        std::fs::read_dir(at(&d, &[b"real"]))
            .expect("real")
            .next()
            .is_none(),
        "nothing may be written through the link"
    );
    assert_eq!(
        std::fs::read(at(&d, &[b"src", b"x", b"link"])).expect("stays"),
        b"new"
    );
    assert!(
        std::fs::symlink_metadata(at(&d, &[b"dst", b"x", b"link"]))
            .expect("meta")
            .file_type()
            .is_symlink()
    );
}

#[test]
#[cfg(not(target_os = "macos"))]
fn real_move_many_quotes_awkward_names() {
    let d = scratch("move_quotes");
    std::fs::create_dir_all(at(&d, &[b"src", b"x"])).expect("src");
    let names: [&[u8]; 4] = [b"a b", b"-x", b"it's", b"new\nline"];
    for (i, n) in names.iter().enumerate() {
        std::fs::write(at(&d, &[b"src", b"x", n]), format!("{i}")).expect("write");
    }
    std::fs::create_dir_all(at(&d, &[b"dst"])).expect("dst");

    let (conn, launch, env) = (conn(), Value::Null, ops_env());
    let ops = RemoteOps {
        conn: &conn,
        launch: &launch,
        env: &env,
    };
    let argv = ops
        .move_many_argv(&[path_bytes(&d, b"src/x")], path_bytes(&d, b"dst"))
        .expect("argv");
    let (_, err, ok) = run_remote(&argv, b"", &[]);
    assert!(ok, "{}", String::from_utf8_lossy(&err));
    for (i, n) in names.iter().enumerate() {
        assert_eq!(
            std::fs::read(at(&d, &[b"dst", b"x", n])).expect("moved"),
            format!("{i}").as_bytes()
        );
        assert!(!at(&d, &[b"src", b"x", n]).exists(), "{n:?}");
    }
    assert!(!at(&d, &[b"src", b"x"]).exists());
}

#[test]
#[cfg(not(target_os = "macos"))]
fn real_move_many_into_empty_or_missing_target_like_mv() {
    let d = scratch("move_plain");
    for (tag, make_target) in [(&b"empty"[..], true), (&b"missing"[..], false)] {
        let base = at(&d, &[tag]);
        std::fs::create_dir_all(at(&base, &[b"src", b"x"])).expect("src");
        std::fs::write(at(&base, &[b"src", b"x", b"f"]), b"F").expect("f");
        std::fs::create_dir_all(at(&base, &[b"dst"])).expect("dst");
        if make_target {
            std::fs::create_dir_all(at(&base, &[b"dst", b"x"])).expect("dst/x");
        }
        let (conn, launch, env) = (conn(), Value::Null, ops_env());
        let ops = RemoteOps {
            conn: &conn,
            launch: &launch,
            env: &env,
        };
        let argv = ops
            .move_many_argv(&[path_bytes(&base, b"src/x")], path_bytes(&base, b"dst"))
            .expect("argv");
        let (_, err, ok) = run_remote(&argv, b"", &[]);
        assert!(ok, "{}", String::from_utf8_lossy(&err));
        assert_eq!(
            std::fs::read(at(&base, &[b"dst", b"x", b"f"])).expect("moved"),
            b"F"
        );
        assert!(!at(&base, &[b"src", b"x"]).exists());
    }
}

#[test]
fn argv_shape() {
    let (conn, launch, env) = (conn(), Value::Null, ops_env());
    let ops = RemoteOps {
        conn: &conn,
        launch: &launch,
        env: &env,
    };
    let argv = ops.exec_argv(b"pwd").expect("argv");
    assert_eq!(argv[0], b"ssh");
    assert_eq!(argv[argv.len() - 2], b"root@srv");
    assert_eq!(argv[argv.len() - 1], b"pwd");
    let line: Vec<String> = argv
        .iter()
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect();
    assert!(
        line.contains(&"BatchMode=yes".to_owned())
            && line.contains(&"ConnectTimeout=10".to_owned())
    );
}

/// A server-chosen `..` or `.` never leaves the digest folder.
#[test]
fn edit_cache_path_stays_inside_its_digest_folder() {
    let conn = Value::Map(Vec::new());
    let root = std::path::Path::new("/cache");
    for remote in [&b"/srv/.."[..], b"/srv/.", b"..", b"/"] {
        let p = edit_cache_path(&conn, remote, Some(root));
        assert_eq!(
            p.file_name().and_then(|n| n.to_str()),
            Some("file"),
            "{p:?}"
        );
        assert_eq!(p.parent().and_then(|d| d.parent()), Some(root), "{p:?}");
    }
}

#[test]
fn a_refused_login_is_told_from_other_failures() {
    let denied = b"root@srv: Permission denied (publickey,password).\n";
    assert!(is_auth_failure(255, denied));
    assert!(is_auth_failure(255, b"Authentication failed.\n"));
    // Other ssh failures, and success, are not an authentication problem.
    assert!(!is_auth_failure(
        255,
        b"ssh: connect to host srv port 22: Connection refused\n"
    ));
    assert!(!is_auth_failure(1, denied));
    assert!(!is_auth_failure(0, b""));
}

#[test]
#[cfg(not(target_os = "macos"))] // sshpass; macOS always uses askpass
fn a_typed_password_lifts_batch_mode() {
    let launch = Value::Null;
    let env = Env {
        which: Box::new(|n| (n == "sshpass").then(|| "/usr/bin/sshpass".to_owned())),
        control_dir: Some("/run/user/1000/termigator".into()),
        home: None,
    };
    let text = |argv: Vec<Vec<u8>>| {
        argv.iter()
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let plain = conn();
    let ops = RemoteOps {
        conn: &plain,
        launch: &launch,
        env: &env,
    };
    let before = text(ops.exec_argv(b"true").expect("argv"));
    assert!(
        before.contains("BatchMode=yes") && !before.contains("sshpass"),
        "{before}"
    );

    let typed = termigator_core::remote::listing::with_typed_password(&plain, "s3cret");
    assert_eq!(host_key(&typed), host_key(&plain));
    assert_eq!(machine_key(&typed), machine_key(&plain));
    let ops = RemoteOps {
        conn: &typed,
        launch: &launch,
        env: &env,
    };
    let after = text(ops.exec_argv(b"true").expect("argv"));
    // The password goes through sshpass's environment, never the command line.
    assert!(
        after.starts_with("sshpass -e")
            && !after.contains("BatchMode")
            && !after.contains("s3cret"),
        "{after}"
    );
    let prefix = ops
        .resume_prefix_argv(b"/file with spaces", 7)
        .expect("prefix check");
    let plain = text(prefix.clone());
    assert!(plain.starts_with("sshpass -e ssh -T"), "{plain}");
    assert!(
        plain.contains("ControlMaster=auto") && plain.contains("ControlPath="),
        "{plain}"
    );
    assert!(
        !plain.contains("BatchMode") && !plain.contains("s3cret"),
        "{plain}"
    );
    let ungated = text(termigator_core::remote::transfers::ungated_argv(&prefix));
    assert!(
        ungated.contains("ControlMaster=no") && !ungated.contains("ControlMaster=auto"),
        "{ungated}"
    );
}

/// The terminal-user probe runs only over the shared connection, and its script lists processes.
#[test]
fn user_probe_needs_the_control_master() {
    let conn = conn();
    let shared = Env {
        which: Box::new(|_| None),
        control_dir: Some("/run/user/1000/termigator".into()),
        home: None,
    };
    let launch = Value::Null; // ControlMaster defaults to on for the panel
    let ops = RemoteOps {
        conn: &conn,
        launch: &launch,
        env: &shared,
    };
    let argv = ops.user_probe_argv().expect("argv over the master");
    let (out, _, ok) = run_remote(&argv, b"", &[]);
    let me = format!("{} ", std::process::id());
    assert!(
        ok && String::from_utf8_lossy(&out)
            .lines()
            .any(|l| l.trim_start().starts_with(&me))
    );

    let off = Value::Map(vec![(
        Value::Str("ssh_control_master".into()),
        Value::Bool(false),
    )]);
    let ops = RemoteOps {
        conn: &conn,
        launch: &off,
        env: &shared,
    };
    assert_eq!(ops.user_probe_argv(), Err(String::new()), "said to nobody");
    let none = ops_env(); // no ControlPath directory (Windows)
    let ops = RemoteOps {
        conn: &conn,
        launch: &launch,
        env: &none,
    };
    assert!(ops.user_probe_argv().is_err());
}

/// The move script as a csh login shell reads it.
#[test]
#[cfg(not(target_os = "macos"))]
fn real_move_many_under_a_csh_login_shell() {
    for shell in ["tcsh", "csh"] {
        if Command::new(shell)
            .args(["-f", "-c", "exit 0"])
            .output()
            .is_err()
        {
            eprintln!("no {shell} here: skipped");
            continue;
        }
        let d = scratch(&format!("move_{shell}"));
        std::fs::create_dir_all(at(&d, &[b"src", b"x"])).expect("src");
        std::fs::create_dir_all(at(&d, &[b"dst", b"x"])).expect("dst");
        std::fs::write(at(&d, &[b"src", b"x", b".h"]), b"H").expect(".h");
        std::fs::write(at(&d, &[b"src", b"x", b"..x"]), b"X").expect("..x");

        let (conn, launch, env) = (conn(), Value::Null, ops_env());
        let ops = RemoteOps {
            conn: &conn,
            launch: &launch,
            env: &env,
        };
        let argv = ops
            .move_many_argv(&[path_bytes(&d, b"src/x")], path_bytes(&d, b"dst"))
            .expect("argv");
        let cmd = argv.last().expect("remote command");
        let out = Command::new(shell)
            .args(["-f", "-c"])
            .arg(os(cmd))
            .output()
            .expect(shell);
        assert!(
            out.status.success(),
            "{shell}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(at(&d, &[b"dst", b"x", b".h"]).exists(), "{shell}");
        assert!(at(&d, &[b"dst", b"x", b"..x"]).exists(), "{shell}");
        assert!(!at(&d, &[b"src", b"x"]).exists(), "{shell}");
    }
}
