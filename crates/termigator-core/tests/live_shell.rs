//! Real shells — the OSC 7 snippet in bash and zsh, folder
//! tracking end to end in an interactive shell and an asciicast
//! recording of a real terminal, through the production pty and [`SessionSink`].
// Unix-only for now: uses modes, symlinks, sockets or sh stubs.
#![cfg(unix)]

mod live;

use std::{ffi::OsString, process::Command, time::Duration};

use live::{Term, have, wait_until};
use serde_json::Value as J;
use termigator_core::{
    proc::pty::{SessionSink, ShellCommand, SinkEvent},
    shell,
    text::osc7::{OSC7_SHELL_SNIPPET, Osc7Scanner},
};

const SECS: Duration = Duration::from_secs(10);

#[test]
fn osc7_snippet_reports_pwd_in_real_shells() {
    for sh in ["bash", "zsh"] {
        if !have(
            &format!("osc7_snippet_reports_pwd_in_real_shells[{sh}]"),
            &[sh],
        ) {
            continue;
        }
        let d = live::scratch("osc7").join("my dir");
        std::fs::create_dir(&d).expect("dir");
        let dq = shell::quote(d.to_str().expect("utf-8"));
        let script = if sh == "bash" {
            format!("{OSC7_SHELL_SNIPPET} >/dev/null; cd {dq}; eval \"$PROMPT_COMMAND\"")
        } else {
            format!(
                "{OSC7_SHELL_SNIPPET} >/dev/null; cd {dq}; for f in $precmd_functions; do eval \"$f\"; done"
            )
        };
        let out = Command::new(sh)
            .arg("-c")
            .arg(&script)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .output()
            .expect("shell");
        let got = Osc7Scanner::new().feed(&String::from_utf8_lossy(&out.stdout));
        assert_eq!(
            got.last().map(String::as_str),
            d.to_str(),
            "{sh}: {:?}",
            out
        );
    }
}

/// The environment of an interactive test shell: no user rc files (a private `HOME` with
/// empty ones, so zsh does not start its new-user wizard) and a UTF-8 locale.
fn shell_env(home: &std::path::Path) -> Vec<(OsString, OsString)> {
    for rc in [".zshrc", ".bashrc", ".bash_profile"] {
        std::fs::write(home.join(rc), "").expect("rc file");
    }
    vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        ("HOME".into(), home.into()),
        ("LANG".into(), "C.UTF-8".into()),
    ]
}

/// "Enable folder tracking" types the OSC 7 hook into the shell (with a leading space, like
/// the terminal tab); every `cd` is then reported by the session's sink.
#[test]
fn folder_tracking_end_to_end_in_a_real_shell() {
    let _g = live::serial();
    for sh in ["bash", "zsh"] {
        let test = format!("folder_tracking_end_to_end_in_a_real_shell[{sh}]");
        if !have(&test, &[sh]) {
            continue;
        }
        let exe = live::which(sh).expect("shell");
        let home = live::scratch("track");
        let target = home.join("my dir");
        std::fs::create_dir(&target).expect("dir");
        let mut tab = Term::start(
            ShellCommand::LoginShell(exe.to_string_lossy().into_owned()),
            shell_env(&home),
            &[],
            Some("dumb"),
        );
        let mut sink = SessionSink::new();
        let mut seen = Vec::new();
        let mut pump = |tab: &mut Term, seen: &mut Vec<String>| {
            for c in tab.new_chunks() {
                for ev in sink.feed(&c) {
                    if let SinkEvent::Cwd(d) = ev {
                        seen.push(d);
                    }
                }
            }
        };
        std::thread::sleep(Duration::from_millis(500));
        tab.send(&format!(" {OSC7_SHELL_SNIPPET}\n"));
        std::thread::sleep(Duration::from_millis(300));
        tab.send(&format!("cd '{}'\n", target.display()));
        let want = target.to_string_lossy().into_owned();
        let found = wait_until(SECS, || {
            pump(&mut tab, &mut seen);
            seen.contains(&want)
        });
        assert!(found, "{test}: reported {seen:?}; output:\n{}", tab.text());
        tab.close();
        let _ = std::fs::remove_dir_all(&home);
    }
}

/// The bootstrap asks the host for its system; the greeting is not needed for the icon.
#[test]
fn bootstrap_reports_the_system() {
    let _g = live::serial();
    let home = live::scratch("os");
    let os_release = home.join("os-release");
    let script = include_str!("../src/text/osc7_bootstrap.sh");
    assert_eq!(script.matches("/etc/os-release").count(), 1);
    assert_eq!(script.matches("[ -d /etc/pve ]").count(), 1);
    let script = script
        .replace("/etc/os-release", os_release.to_str().expect("utf-8"))
        .replace("/etc/pve", home.join("pve").to_str().expect("utf-8"))
        .replace("/etc/rpi-issue", home.join("rpi").to_str().expect("utf-8"));
    std::fs::write(
        &os_release,
        "NAME=\"Tuxedo OS\"\nID=tuxedo\nID_LIKE=\"ubuntu debian\"\n",
    )
    .expect("os-release");
    for want in ["ubuntu", "proxmox"] {
        let mut env = shell_env(&home);
        env.push(("ERN_NO_MOTD".into(), "1".into()));
        env.push(("SHELL".into(), "/bin/sh".into()));
        let mut tab = Term::start(
            ShellCommand::Argv(vec!["sh".into(), "-c".into(), script.clone()]),
            env,
            &[],
            Some("dumb"),
        );
        let mut sink = SessionSink::new();
        let mut seen = Vec::new();
        wait_until(SECS, || {
            for c in tab.new_chunks() {
                seen.extend(sink.feed(&c));
            }
            seen.iter().any(|e| matches!(e, SinkEvent::Distro(_)))
        });
        assert!(
            seen.contains(&SinkEvent::Distro(want)),
            "{want}: {seen:?}; output:\n{}",
            tab.text()
        );
        tab.close();
        std::fs::create_dir_all(home.join("pve")).expect("pve dir");
    }
    let _ = std::fs::remove_dir_all(&home);
}

/// sh, dash and ash: `cd` is reported, and nothing of the report is in the prompt, where the shell
/// would count it as text and wrap the command line too early.
#[test]
fn bootstrap_keeps_the_report_out_of_the_prompt_of_sh() {
    let _g = live::serial();
    let home = live::scratch("sh-prompt");
    let target = home.join("my dir");
    std::fs::create_dir(&target).expect("dir");
    let mut env = shell_env(&home);
    env.push(("ERN_NO_MOTD".into(), "1".into()));
    env.push(("SHELL".into(), "/bin/sh".into()));
    let script = include_str!("../src/text/osc7_bootstrap.sh");
    let mut tab = Term::start(
        ShellCommand::Argv(vec!["sh".into(), "-c".into(), script.into()]),
        env,
        &[],
        Some("dumb"),
    );
    let mut sink = SessionSink::new();
    let mut seen = Vec::new();
    std::thread::sleep(Duration::from_millis(500));
    tab.send(&format!("cd '{}'\n", target.display()));
    let want = SinkEvent::Cwd(target.to_string_lossy().into_owned());
    let found = wait_until(SECS, || {
        for c in tab.new_chunks() {
            seen.extend(sink.feed(&c));
        }
        seen.contains(&want)
    });
    assert!(found, "reported {seen:?}; output:\n{}", tab.text());
    tab.send(
        "eval \"p=\\\"$PS1\\\"\"; case \"$p\" in *file:*) echo PROMPT-'DIRTY';; *) echo PROMPT-'CLEAN';; esac\n",
    );
    wait_until(SECS, || {
        tab.text().contains("PROMPT-DIRTY") || tab.text().contains("PROMPT-CLEAN")
    });
    assert!(tab.text().contains("PROMPT-CLEAN"), "{}", tab.text());
    tab.close();
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn recording_a_real_terminal() {
    let _g = live::serial();
    if !have("recording_a_real_terminal", &["bash"]) {
        return;
    }
    let home = live::scratch("rec");
    let path = home.join("s.cast");
    let env = shell_env(&home);
    let mut tab = Term::start(
        ShellCommand::BashLc("exec bash --norc -i".to_owned()),
        env.clone(),
        &[],
        None,
    );
    let mut sink = SessionSink::new();
    std::thread::sleep(Duration::from_millis(500));
    for c in tab.new_chunks() {
        sink.feed(&c);
    }
    let rec_env: Vec<(String, String)> = env
        .iter()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        })
        .collect();
    sink.start_recording(&path, live::SIZE, "rec", &rec_env)
        .expect("start recording");
    assert_eq!(sink.recording_path(), Some(path.as_path()));
    tab.send("printf 'zażółć %s\\n' END-OF-DEMO\n");
    let done = wait_until(SECS, || {
        for c in tab.new_chunks() {
            sink.feed(&c);
        }
        std::fs::read_to_string(&path)
            .is_ok_and(|t| t.replace("\\r\\n", "\n").contains("zażółć END-OF-DEMO"))
    });
    assert!(
        done,
        "recording: {:?}\noutput:\n{}",
        std::fs::read_to_string(&path),
        tab.text()
    );
    sink.stop_recording().expect("stop recording");
    assert_eq!(sink.recording_path(), None);
    let text = std::fs::read_to_string(&path).expect("cast");
    let mut lines = text.lines();
    let header: J = serde_json::from_str(lines.next().expect("header")).expect("json header");
    assert_eq!(header["version"], 2);
    for l in lines {
        let ev: J = serde_json::from_str(l).expect("json event");
        assert!(matches!(ev[1].as_str(), Some("o" | "r")), "{l}");
    }
    tab.close();
    let _ = std::fs::remove_dir_all(&home);
}
