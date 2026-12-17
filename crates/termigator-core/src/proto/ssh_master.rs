//! ControlMaster identity queries for OpenSSH: `ssh -G` and `ssh -O check`.
//!
//! The ControlPath expanded by `ssh -G` is the identity of a ControlMaster: two ssh
//! processes configured with the same expanded ControlPath share one master socket, so
//! the Gate keys on it (config `cm-%C` templates expand per connection parameters).
//! `ssh -G` only expands the configuration; it never connects.
//!
//! `ssh -O check` asks the socket whether a master runs. With one it prints
//! `Master running (pid=N)` on stderr and exits 0 (N is the master's real pid). With
//! no socket it exits 255 with `Control socket connect(<path>): No such file or
//! directory` (or `Connection refused` on some platforms). A timeout or any other
//! answer is inconclusive — never proof that no master exists.
//!
//! The queries run through [`crate::proc::runner`]: the child gets exactly the supplied
//! environment, a bounded timeout and a small output cap.

use std::{collections::BTreeMap, ffi::OsString, path::PathBuf, time::Duration};

use crate::proc::runner::{Command, spawn};

/// Output cap for the query runs: `ssh -G` and `-O check` print little.
const MAX_OUTPUT: usize = 64 * 1024;

/// Which local query to run against an app-built `ssh` command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlQuery {
    /// `ssh -G`: expand the configuration, to learn the ControlPath.
    Config,
    /// `ssh -O check`: ask whether a ControlMaster runs for the target.
    Check,
}

/// ssh options whose letter takes the next token as its value (`-p 2222`, `-J j@x`);
/// every other option is a flag or carries an attached value (`-t`, `-oFoo=1`).
const VALUE_OPTION_LETTERS: &[char] = &[
    'B', 'b', 'c', 'D', 'E', 'e', 'F', 'I', 'i', 'J', 'L', 'l', 'm', 'O', 'o', 'P', 'p', 'Q', 'R',
    'S', 'W', 'w',
];

/// True when the option token is exactly two characters and its letter takes the next
/// token as its value.
fn takes_value_option(token: &str) -> bool {
    let mut chars = token.chars();
    matches!(chars.next(), Some('-'))
        && matches!(chars.next(), Some(c) if VALUE_OPTION_LETTERS.contains(&c))
        && chars.next().is_none()
}

/// Rebuild an app-built command as a local ControlMaster query.
///
/// The input is `[sshpass -e] ssh <options...> <target> [remote command]`. Everything
/// before `ssh` (the sshpass wrapper) and after the target (the remote command) is
/// dropped; the option tokens between `ssh` and the target are kept as they are. The
/// result is `ssh`, the query token (`-G`, or `-O check`), the options, `--` when the
/// input had one, and the target. `None` when there is no `ssh` element or no target.
pub fn query_argv(argv: &[OsString], query: ControlQuery) -> Option<Vec<OsString>> {
    let ssh_at = argv.iter().position(|a| a == "ssh")?;
    let mut j = ssh_at + 1;
    let mut dashdash_at = None;
    let target_at = loop {
        let token = argv.get(j)?;
        if token == "--" {
            dashdash_at = Some(j);
            break j + 1;
        }
        let text = token.to_string_lossy();
        if text.starts_with('-') && text.chars().count() > 1 {
            j += if takes_value_option(&text) { 2 } else { 1 };
        } else {
            break j;
        }
    };
    let target = argv.get(target_at)?;
    // The options end before `--`: it is re-added once, between the options and the target.
    let options = &argv[ssh_at + 1..dashdash_at.unwrap_or(target_at)];

    let mut out = vec![OsString::from("ssh")];
    match query {
        ControlQuery::Config => out.push(OsString::from("-G")),
        ControlQuery::Check => {
            out.push(OsString::from("-O"));
            out.push(OsString::from("check"));
        }
    }
    out.extend(options.iter().cloned());
    if dashdash_at.is_some() {
        out.push(OsString::from("--"));
    }
    out.push(target.clone());
    Some(out)
}

/// Copy `argv` with every `ControlMaster=auto` and `-oControlMaster=auto` token
/// rewritten to `no`: the fallback start uses an existing master when there is one and
/// connects on its own otherwise, without claiming the socket. Nothing else changes.
pub fn with_control_master_no(argv: &[OsString]) -> Vec<OsString> {
    argv.iter()
        .map(|token| match token {
            t if t == "ControlMaster=auto" => OsString::from("ControlMaster=no"),
            t if t == "-oControlMaster=auto" => OsString::from("-oControlMaster=no"),
            t => t.clone(),
        })
        .collect()
}

/// Build a `PathBuf` from the raw bytes of a ControlPath line.
#[cfg(unix)]
fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

/// Build a `PathBuf` from the raw bytes of a ControlPath line (lossy on non-Unix).
#[cfg(not(unix))]
fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).as_ref())
}

/// Pull the `controlpath` value out of `ssh -G` output. `None` when the line is
/// missing, empty or `none` (multiplexing disabled for that host).
pub fn parse_control_path(stdout: &[u8]) -> Option<PathBuf> {
    for line in stdout.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let Some(space) = line.iter().position(|&b| b == b' ') else {
            continue;
        };
        if &line[..space] != b"controlpath" {
            continue;
        }
        let rest = &line[space + 1..];
        if rest.is_empty() || rest == b"none" {
            return None;
        }
        return Some(path_from_bytes(rest));
    }
    None
}

/// What `ssh -O check` proved about a ControlMaster. `Inconclusive` covers timeouts,
/// other exit codes and unexpected output — never read it as "no master".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MasterCheck {
    /// `Master running (pid=N)`, exit 0: the master's real pid.
    Running { pid: u32 },
    /// Exit 255 with a missing socket: no master for this ControlPath.
    NoMaster,
    /// Anything else: unknown, try again.
    Inconclusive,
}

const RUNNING_MARK: &[u8] = b"Master running (pid=";

/// The pid in `Master running (pid=N)`; `None` when absent or not a `u32`.
fn running_pid(stderr: &[u8]) -> Option<u32> {
    let start = stderr
        .windows(RUNNING_MARK.len())
        .position(|w| w == RUNNING_MARK)?
        + RUNNING_MARK.len();
    let digits = stderr[start..]
        .iter()
        .position(|&b| !b.is_ascii_digit())
        .unwrap_or(stderr.len() - start);
    if digits == 0 || stderr.get(start + digits) != Some(&b')') {
        return None;
    }
    std::str::from_utf8(&stderr[start..start + digits])
        .ok()?
        .parse()
        .ok()
}

/// Classify the exit code and stderr of `ssh -O check`.
pub fn parse_master_check(exit_code: i32, stderr: &[u8]) -> MasterCheck {
    match exit_code {
        0 => match running_pid(stderr) {
            Some(pid) => MasterCheck::Running { pid },
            None => MasterCheck::Inconclusive,
        },
        255 => {
            let text = String::from_utf8_lossy(stderr);
            if text.contains("Control socket connect(")
                && (text.contains("No such file or directory")
                    || text.contains("Connection refused"))
            {
                MasterCheck::NoMaster
            } else {
                MasterCheck::Inconclusive
            }
        }
        _ => MasterCheck::Inconclusive,
    }
}

/// Run `ssh -G` for `argv`. `Some(path)` is ssh's answer: the expanded ControlPath, or
/// `None` for `controlpath none` / no ControlPath. The outer `None` is no answer at all
/// (no query, spawn failure, timeout, cancellation, non-zero exit) — a transient state the
/// caller must neither read as "no master" nor remember.
pub fn control_path(
    argv: &[OsString],
    env: &BTreeMap<OsString, OsString>,
    timeout: Duration,
) -> Option<Option<PathBuf>> {
    let query = query_argv(argv, ControlQuery::Config)?;
    let mut cmd = Command::new(query);
    cmd.env = env.clone();
    cmd.timeout = Some(timeout);
    cmd.max_output = MAX_OUTPUT;
    let out = spawn(cmd).ok()?.wait()?;
    if out.timed_out || out.cancelled || out.status.is_none() || out.code() != 0 {
        return None;
    }
    Some(parse_control_path(&out.stdout))
}

/// Run `ssh -O check` for `argv`. Any failure to build, spawn, wait, a timeout or a
/// cancellation is [`MasterCheck::Inconclusive`]; otherwise the exit code and stderr
/// are classified by [`parse_master_check`].
pub fn master_check(
    argv: &[OsString],
    env: &BTreeMap<OsString, OsString>,
    timeout: Duration,
) -> MasterCheck {
    let Some(query) = query_argv(argv, ControlQuery::Check) else {
        return MasterCheck::Inconclusive;
    };
    let mut cmd = Command::new(query);
    cmd.env = env.clone();
    cmd.timeout = Some(timeout);
    cmd.max_output = MAX_OUTPUT;
    let Ok(running) = spawn(cmd) else {
        return MasterCheck::Inconclusive;
    };
    let Some(out) = running.wait() else {
        return MasterCheck::Inconclusive;
    };
    if out.timed_out || out.cancelled || out.status.is_none() {
        return MasterCheck::Inconclusive;
    }
    parse_master_check(out.code(), &out.stderr)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(tokens: &[&str]) -> Vec<OsString> {
        tokens.iter().map(|t| OsString::from(*t)).collect()
    }

    #[test]
    fn query_argv_config_plain() {
        let input = argv(&["ssh", "-o", "A=1", "-t", "u@h", "cmd"]);
        assert_eq!(
            query_argv(&input, ControlQuery::Config),
            Some(argv(&["ssh", "-G", "-o", "A=1", "-t", "u@h"]))
        );
    }

    #[test]
    fn query_argv_check_plain() {
        let input = argv(&["ssh", "-o", "A=1", "-t", "u@h", "cmd"]);
        assert_eq!(
            query_argv(&input, ControlQuery::Check),
            Some(argv(&["ssh", "-O", "check", "-o", "A=1", "-t", "u@h"]))
        );
    }

    #[test]
    fn query_argv_drops_sshpass_and_remote_command() {
        let input = argv(&[
            "sshpass", "-e", "ssh", "-p", "2222", "-J", "j@x", "u@h", "sh", "-c", "x",
        ]);
        assert_eq!(
            query_argv(&input, ControlQuery::Config),
            Some(argv(&["ssh", "-G", "-p", "2222", "-J", "j@x", "u@h"]))
        );
        assert_eq!(
            query_argv(&input, ControlQuery::Check),
            Some(argv(&[
                "ssh", "-O", "check", "-p", "2222", "-J", "j@x", "u@h"
            ]))
        );
    }

    #[test]
    fn query_argv_attached_value() {
        let input = argv(&["ssh", "-oControlPath=/d/cm-%C", "u@h"]);
        assert_eq!(
            query_argv(&input, ControlQuery::Config),
            Some(argv(&["ssh", "-G", "-oControlPath=/d/cm-%C", "u@h"]))
        );
    }

    #[test]
    fn query_argv_dash_dash() {
        let input = argv(&["ssh", "-N", "--", "u@h", "cmd"]);
        assert_eq!(
            query_argv(&input, ControlQuery::Config),
            Some(argv(&["ssh", "-G", "-N", "--", "u@h"]))
        );
        assert_eq!(
            query_argv(&input, ControlQuery::Check),
            Some(argv(&["ssh", "-O", "check", "-N", "--", "u@h"]))
        );
    }

    #[test]
    fn query_argv_without_ssh_is_none() {
        assert_eq!(
            query_argv(&argv(&["scp", "u@h"]), ControlQuery::Config),
            None
        );
        assert_eq!(
            query_argv(&argv(&["sshd", "-D"]), ControlQuery::Check),
            None
        );
    }

    #[test]
    fn query_argv_without_target_is_none() {
        assert_eq!(
            query_argv(&argv(&["ssh", "-N"]), ControlQuery::Config),
            None
        );
        assert_eq!(
            query_argv(&argv(&["ssh", "-N", "--"]), ControlQuery::Check),
            None
        );
    }

    #[test]
    fn with_control_master_no_rewrites_both_spellings() {
        let input = argv(&[
            "ssh",
            "-oControlMaster=auto",
            "ControlMaster=auto",
            "-oControlPath=/d/cm-%C",
            "-oControlMaster=autox",
            "u@h",
        ]);
        assert_eq!(
            with_control_master_no(&input),
            argv(&[
                "ssh",
                "-oControlMaster=no",
                "ControlMaster=no",
                "-oControlPath=/d/cm-%C",
                "-oControlMaster=autox",
                "u@h",
            ])
        );
    }

    #[test]
    fn parse_control_path_finds_the_line() {
        let out = b"hostname u@h.invalid\nuser u\ncontrolpath /run/user/1000/termigator/cm-d0208e5c7e1e270f0d95a0e39d81e81a03709385\nbatchmode no\n";
        assert_eq!(
            parse_control_path(out),
            Some(PathBuf::from(
                "/run/user/1000/termigator/cm-d0208e5c7e1e270f0d95a0e39d81e81a03709385"
            ))
        );
    }

    #[test]
    fn parse_control_path_none_and_missing() {
        assert_eq!(parse_control_path(b"controlpath none\nuser u\n"), None);
        assert_eq!(parse_control_path(b"hostname u@h.invalid\nuser u\n"), None);
        assert_eq!(parse_control_path(b""), None);
    }

    #[test]
    fn parse_master_check_running() {
        assert_eq!(
            parse_master_check(0, b"Master running (pid=57790)\r\n"),
            MasterCheck::Running { pid: 57790 }
        );
    }

    #[test]
    fn parse_master_check_no_master() {
        assert_eq!(
            parse_master_check(
                255,
                b"Control socket connect(/run/user/1000/termigator/cm-aff3): No such file or directory\r\n"
            ),
            MasterCheck::NoMaster
        );
        assert_eq!(
            parse_master_check(
                255,
                b"Control socket connect(/run/user/1000/termigator/cm-aff3): Connection refused\r\n"
            ),
            MasterCheck::NoMaster
        );
    }

    #[test]
    fn parse_master_check_inconclusive() {
        assert_eq!(
            parse_master_check(
                255,
                b"ssh: connect to host x port 22: Connection timed out\r\n"
            ),
            MasterCheck::Inconclusive
        );
        assert_eq!(
            parse_master_check(0, b"some garbage\r\n"),
            MasterCheck::Inconclusive
        );
        assert_eq!(
            parse_master_check(1, b"Master running (pid=57790)\r\n"),
            MasterCheck::Inconclusive
        );
    }

    /// The real `ssh -G` expands the ControlPath template without connecting.
    #[cfg(unix)]
    #[test]
    fn live_ssh_g_expands_control_path() {
        if crate::platform::find_in_path("ssh").is_none() {
            return;
        }
        let input = argv(&["ssh", "-o", "ControlPath=/tmp/tg-test/cm-%C", "u@h.invalid"]);
        let env = crate::proc::tunnel::with_system_env(&BTreeMap::new());
        let path = control_path(&input, &env, Duration::from_secs(5))
            .flatten()
            .expect("ssh -G must report an expanded ControlPath");
        let text = path.to_string_lossy();
        assert!(text.starts_with("/tmp/tg-test/cm-"), "{text}");
        let name = text.rsplit('/').next().unwrap_or_default();
        let hash = name.strip_prefix("cm-").expect("cm- prefix");
        assert_eq!(hash.len(), 40, "{text}");
        assert!(
            hash.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_uppercase()),
            "{text}"
        );
    }

    /// ssh's own "no ControlPath" is an answer (`Some(None)`); a failing or hanging
    /// `ssh -G` is no answer (`None`), which the gate must not remember (audit M-1).
    #[cfg(unix)]
    #[test]
    fn control_path_tells_no_answer_from_no_control_path() {
        let dir = std::env::temp_dir().join(format!("termigator-ssh-g-{}", std::process::id()));
        let stub = |body: &str| {
            std::fs::create_dir_all(&dir).expect("stub dir");
            let ssh = dir.join("ssh");
            // A child makes the executable: a sibling test's fork must not hold it open for
            // writing (ETXTBSY), as in tests/live/mod.rs.
            let plain = dir.join("ssh.txt");
            std::fs::write(&plain, format!("#!/bin/sh\n{body}\n")).expect("stub ssh");
            let made = std::process::Command::new("install")
                .args(["-m", "755"])
                .args([&plain, &ssh])
                .status()
                .expect("run install");
            assert!(made.success(), "install {ssh:?}: {made}");
            let mut path = OsString::from(&dir);
            path.push(":");
            path.push(crate::platform::env_var_os("PATH").unwrap_or_default());
            BTreeMap::from([(OsString::from("PATH"), path)])
        };
        let input = argv(&["ssh", "u@h.invalid"]);
        let quick = Duration::from_secs(5);
        let env = stub("echo 'controlpath none'");
        assert_eq!(control_path(&input, &env, quick), Some(None));
        let env = stub("exit 255");
        assert_eq!(control_path(&input, &env, quick), None);
        let env = stub("exec sleep 5");
        assert_eq!(control_path(&input, &env, Duration::from_millis(200)), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
