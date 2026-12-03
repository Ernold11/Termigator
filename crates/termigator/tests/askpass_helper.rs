//! The binary as ssh's `SSH_ASKPASS` helper: no Qt, answers over the channel.
#![cfg(unix)]

use std::process::Command;

use termigator_core::proto::askpass::{self, Server};
use termigator_core::vault::Secret;

fn run_helper(path: &std::path::Path, token: &str, prompt: &str) -> (bool, Vec<u8>) {
    let out = Command::new(env!("CARGO_BIN_EXE_termigator"))
        .arg(prompt)
        .env(askpass::CHANNEL_ENV, path)
        .env(askpass::TOKEN_ENV, token)
        .output()
        .expect("run helper");
    (out.status.success(), out.stdout)
}

#[test]
fn helper_prints_the_password_and_refuses_other_prompts() {
    let dir = std::env::temp_dir().join(format!("tg-askpass-bin-{}", std::process::id()));
    let path = dir.join("ask.sock");
    let server = Server::start(&path).expect("server");
    server.add("tok", Secret::new(b"s3cret".to_vec()), None);

    assert_eq!(
        run_helper(&path, "tok", "u@h's password: "),
        (true, b"s3cret\n".to_vec())
    );
    assert_eq!(
        run_helper(&path, "tok", "Enter passphrase for key 'k': "),
        (false, Vec::new())
    );
    assert_eq!(
        run_helper(&path, "wrong", "u@h's password: "),
        (false, Vec::new())
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn helper_fails_when_nobody_listens() {
    let path = std::env::temp_dir().join(format!("tg-askpass-none-{}.sock", std::process::id()));
    assert_eq!(run_helper(&path, "tok", "Password: "), (false, Vec::new()));
}

const HOST_KEY_QUESTION: &str = "The authenticity of host '[127.0.0.1]:2222' can't be established.\r\n\
    ED25519 key fingerprint is SHA256:abc.\r\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ";

fn have(tools: &[&str]) -> bool {
    tools.iter().all(|t| {
        Command::new("sh")
            .args(["-c", &format!("command -v {t}")])
            .output()
            .is_ok_and(|o| o.status.success())
    })
}

/// `sh -c line` on a fresh pty (util-linux `script`), `typed` written to it: the output.
fn on_pty(line: &str, typed: &str, envs: &[(&str, &std::ffi::OsStr)]) -> (bool, String) {
    use std::io::Write;
    let mut child = Command::new("script")
        .args(["-qec", line, "/dev/null"])
        .envs(envs.iter().copied())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("script");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(typed.as_bytes())
        .expect("type");
    let out = child.wait_with_output().expect("wait");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

/// A new host key is asked on the terminal, never answered with the saved password; without a
/// terminal (Files, scp, tunnels) it is refused.
#[test]
fn helper_asks_a_host_key_question_on_the_terminal() {
    if !have(&["script", "setsid"]) {
        eprintln!("skipped: script / setsid missing");
        return;
    }
    let helper = env!("CARGO_BIN_EXE_termigator");
    let line = format!("{helper} \"$Q\"; echo \" exit=$?\"");
    let channel = std::ffi::OsStr::new("/nonexistent/channel");
    let q = std::ffi::OsStr::new(HOST_KEY_QUESTION);
    let envs = [(askpass::CHANNEL_ENV, channel), ("Q", q)];
    let (_, out) = on_pty(&line, "yes\n", &envs);
    assert!(out.contains("(yes/no/[fingerprint])?"), "{out:?}");
    assert!(out.contains("yes\r\n exit=0"), "{out:?}");

    let out = Command::new("setsid")
        .args(["-w", helper, HOST_KEY_QUESTION])
        .env(askpass::CHANNEL_ENV, channel)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("setsid");
    assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
}

/// Real sshd and ssh, the binary as ssh's askpass helper (as for a terminal tab with a saved
/// password): yes adds the key and logs in, then no question; no refuses; a changed key is
/// refused without a question.
#[test]
fn a_new_host_key_is_accepted_in_the_terminal_with_a_real_sshd() {
    if !have(&["sshd", "ssh", "ssh-keygen", "script"]) {
        eprintln!("skipped: sshd / ssh / ssh-keygen / script missing");
        return;
    }
    let d = std::env::temp_dir().join(format!("tg-hostkey-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("dir");
    let keygen = |file: &str| {
        let st = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(d.join(file))
            .status()
            .expect("ssh-keygen");
        assert!(st.success(), "ssh-keygen {file}");
    };
    keygen("id");
    keygen("host");
    keygen("host2");
    std::fs::copy(d.join("id.pub"), d.join("authorized_keys")).expect("authorized_keys");
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .expect("port")
        .local_addr()
        .expect("addr")
        .port();
    let sshd_cfg = |host: &str| {
        let cfg = d.join(format!("sshd_{host}"));
        std::fs::write(
            &cfg,
            format!(
                "Port {port}\nListenAddress 127.0.0.1\nHostKey {d}/{host}\nPidFile {d}/sshd.pid\n\
                 AuthorizedKeysFile {d}/authorized_keys\nStrictModes no\nUsePAM no\n\
                 PasswordAuthentication no\nKbdInteractiveAuthentication no\n",
                d = d.display()
            ),
        )
        .expect("sshd_config");
        cfg
    };
    let sshd_path = String::from_utf8(
        Command::new("sh")
            .args(["-c", "command -v sshd"])
            .output()
            .expect("sshd")
            .stdout,
    )
    .expect("utf-8");
    let start = |cfg: &std::path::Path| {
        let child = Command::new(sshd_path.trim())
            .arg("-D")
            .arg("-f")
            .arg(cfg)
            .spawn()
            .expect("sshd");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(std::time::Instant::now() < deadline, "sshd did not listen");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        child
    };
    let known = d.join("known_hosts");
    let user = std::env::var("USER").unwrap_or_else(|_| "root".to_owned());
    let line = format!(
        "ssh -n -F /dev/null -o UserKnownHostsFile={k} -o GlobalKnownHostsFile=/dev/null \
         -o StrictHostKeyChecking=ask -o BatchMode=no -o IdentitiesOnly=yes -i {id} -p {port} \
         {user}@127.0.0.1 echo LOGGED_IN; echo \" exit=$?\"",
        k = known.display(),
        id = d.join("id").display()
    );
    let helper = std::ffi::OsStr::new(env!("CARGO_BIN_EXE_termigator"));
    let channel = std::ffi::OsStr::new("/nonexistent/channel");
    let envs = [
        ("SSH_ASKPASS", helper),
        ("SSH_ASKPASS_REQUIRE", std::ffi::OsStr::new("force")),
        (askpass::CHANNEL_ENV, channel),
        ("SSH_AUTH_SOCK", std::ffi::OsStr::new("")),
    ];
    let mut server = start(&sshd_cfg("host"));
    let (_, out) = on_pty(&line, "no\n", &envs);
    assert!(
        out.contains("(yes/no") && !out.contains("LOGGED_IN"),
        "no: {out}"
    );
    let (_, out) = on_pty(&line, "yes\n", &envs);
    assert!(
        out.contains("(yes/no") && out.contains("LOGGED_IN"),
        "yes: {out}"
    );
    let (_, out) = on_pty(&line, "", &envs);
    assert!(
        !out.contains("(yes/no") && out.contains("LOGGED_IN"),
        "known: {out}"
    );
    let _ = server.kill();
    let _ = server.wait();

    let mut server = start(&sshd_cfg("host2"));
    let (_, out) = on_pty(&line, "yes\n", &envs);
    assert!(
        out.contains("IDENTIFICATION HAS CHANGED") && !out.contains("LOGGED_IN"),
        "changed: {out}"
    );
    let _ = server.kill();
    let _ = server.wait();
    let _ = std::fs::remove_dir_all(&d);
}
