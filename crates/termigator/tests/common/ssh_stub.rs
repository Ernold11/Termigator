//! Standalone Windows smoke-test fixture, compiled by rustc (not a Cargo test).

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{self, Command};
use std::thread;
use std::time::Duration;

fn main() {
    if let Some(bash) = env::var_os("TERMIGATOR_TEST_SSH_BASH") {
        // Git Bash does not source BASH_ENV automatically when started by this Windows fixture.
        let script = env::var_os("BASH_ENV").expect("terminal SSH fixture script");
        // The arguments travel in the environment: MSYS re-splits a native command line and
        // mangles quotes next to backslashes.
        let args: Vec<_> = env::args_os().skip(1).collect();
        let status = Command::new(bash)
            .args([
                "-c",
                ". \"$1\" && set -- && for ((i = 0; i < TG_ARGC; i++)); do n=TG_ARG$i; \
                 set -- \"$@\" \"${!n}\"; done && declare -F ssh >/dev/null && ssh \"$@\"",
                "ssh",
            ])
            .arg(script)
            .env("TG_ARGC", args.len().to_string())
            .envs(args.iter().enumerate().map(|(i, a)| (format!("TG_ARG{i}"), a)))
            .status()
            .expect("run terminal SSH fixture");
        process::exit(status.code().unwrap_or(1));
    }
    let Some(dir) = env::var_os("TERMIGATOR_TEST_SSH_LOG_DIR").map(PathBuf::from) else {
        process::exit(255);
    };
    let pid = process::id().to_string();
    let args: Vec<_> = env::args().skip(1).collect();
    fs::write(dir.join("pids").join(&pid), format!("{pid}\n")).expect("record pid");
    fs::write(dir.join("args").join(pid), format!("{}\n", args.join("\n")))
        .expect("record arguments");
    if matches!(args.as_slice(), [flag, command, ..] if flag == "-O" && command == "check") {
        eprintln!("Control socket connect(x): No such file or directory");
        process::exit(255);
    }
    if args.iter().any(|arg| arg.contains("fail:1")) {
        eprintln!("Could not request local forwarding.");
        process::exit(255);
    }
    thread::sleep(Duration::from_secs(60));
}
