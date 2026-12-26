//! The vault, named credentials and SSH keys in the real binary, offscreen
//! (`qml/vault/VaultSmoke.qml`), twice. The first run drives the master password dialog, the unlock
//! hook, a connection with a sealed password, the Credentials dialog with a locked vault, and the
//! SSH keys window; this side checks that `session.yaml` holds sealed passwords and no plain text.
//! The second run restores the tabs with the vault locked (Cancel, then the master password) and
//! removes the master password; this side checks that the passwords are plain again.

mod common;

use std::fs;
use std::path::PathBuf;
use std::process::Command;

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

const CONFIG: &str = "\
window:
  session_restore: true
  confirm_close: false
  confirm_close_tab: false
connections:
- {label: web, host: 127.0.0.1, port: 1, user: u, password: pw1}
- {label: db, host: 127.0.0.1, port: 1, user: root, credential: ops}
credentials:
- {name: ops, user: root, password: cpw}
";
const CHECK: &str = "--smoke-check=vault/VaultSmoke.qml";

fn no_qml_errors(log: &str) {
    // The tab bar of the style warns once about a null height while the first tab is created
    // (not from this area).
    let ours: Vec<&str> = log
        .lines()
        .filter(|l| !l.contains("org/kde/desktop/TabBar.qml"))
        .collect();
    for bad in ["TypeError", "ReferenceError", "qml/vault/"] {
        assert!(
            !ours.iter().any(|l| l.contains(bad)),
            "{bad} in stderr:\n{log}"
        );
    }
}

#[test]
fn vault_credentials_and_ssh_keys_offscreen() {
    let ssh_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("termigator-u7-ssh");
    let _ = fs::remove_dir_all(&ssh_dir);
    fs::create_dir_all(&ssh_dir).expect("ssh dir");
    let key = ssh_dir.join("id_ed25519");
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "u7@test", "-f"])
        .arg(&key)
        .status()
        .expect("ssh-keygen is needed for this test");
    assert!(made.success(), "ssh-keygen failed");

    let dir_arg = format!("--u7-ssh-dir={}", ssh_dir.display());
    let mut run = common::launch("u7-vault", CONFIG, &[CHECK, &dir_arg]);
    let status = run.wait(120, |_| {});
    let log = run.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(
        log.contains("termigator vault smoke: first run done"),
        "stderr:\n{log}"
    );
    no_qml_errors(&log);
    assert!(
        fs::metadata(&run.shot).map(|m| m.len()).unwrap_or(0) > 0,
        "no grab of the SSH keys window"
    );

    // The connections are in session.yaml, the credentials and the vault in config.yaml.
    let session = fs::read_to_string(run.config.join("session.yaml")).expect("session.yaml");
    let config = fs::read_to_string(run.config.join("config.yaml")).expect("config.yaml");
    assert!(config.contains("vault:"), "no vault section:\n{config}");
    // web, prod and late are sealed; late2 (Cancel) never was. Passwords are v2 tokens
    // (bound to their entry), only the vault's own check value stays v1 (the old count of four
    // `enc:v1:` strings was these three plus that check).
    let tokens = session.matches("enc:v2:").count() + config.matches("enc:v2:").count();
    assert_eq!(tokens, 3, "{session}\n{config}");
    let legacy = session.matches("enc:v1:").count() + config.matches("enc:v1:").count();
    assert_eq!(legacy, 1, "only the check token is v1:\n{config}");
    // A three-letter password can turn up by chance inside a base64 token: leave those out.
    let readable = format!("{session}\n{config}")
        .split_whitespace()
        .filter(|word| !word.contains("enc:v"))
        .collect::<Vec<_>>()
        .join(" ");
    for plain in ["pw1", "cpw", "pw3", "pw4"] {
        assert!(
            !readable.contains(plain),
            "{plain} written in the clear:\n{session}\n{config}"
        );
    }
    assert!(
        session.contains("credential: prod"),
        "rename not followed:\n{session}"
    );
    assert!(config.contains("name: late"), "{config}");
    assert_eq!(
        config.matches("title: web").count(),
        2,
        "snapshot:\n{config}"
    );

    // The next start: the vault is locked, the restore asks.
    let rows: Vec<&str> = session.lines().filter(|l| !l.starts_with('#')).collect();
    let again = format!("{config}\nconnections:\n{}\n", rows.join("\n"));
    let mut second = common::launch("u7-vault-restore", &again, &[CHECK, "--u7-restore"]);
    let status = second.wait(120, |_| {});
    let log = second.log();
    assert!(status.success(), "exit {status}, stderr:\n{log}");
    assert!(
        log.contains("termigator vault smoke: restore run done"),
        "stderr:\n{log}"
    );
    no_qml_errors(&log);

    // Remove put the passwords back in plain text.
    let session = fs::read_to_string(second.config.join("session.yaml")).expect("session.yaml");
    let config = fs::read_to_string(second.config.join("config.yaml")).expect("config.yaml");
    assert!(
        !session.contains("enc:v1:") && !config.contains("enc:v1:") && !config.contains("vault:"),
        "{session}\n{config}"
    );
    assert!(session.contains("password: pw1"), "{session}");
    assert!(
        config.contains("password: cpw") && config.contains("password: pw3"),
        "{config}"
    );
}

/// Saving a password without a master password asks first (`--u7-plain`): the refused one and the
/// one sealed after "Set Master Password…" are never in any file, at any time.
fn plain_password_is_asked_about(place: &str) {
    let config = "\
window: {confirm_close: false, confirm_close_tab: false}
connections:
- {label: web, host: 127.0.0.1, port: 1, user: u, password: old1}
credentials:
- {name: ops, user: root, password: old1}
tunnels:
- {name: t1, via: web, forwards: ['L 18181:127.0.0.1:9'], autostart: true}
- {name: t2, via: web, forwards: ['L 18182:127.0.0.1:9'], autostart: true}
";
    // Two saved passwords either way; the tunnels go through the one that is edited.
    let config = if place == "credentials" {
        config.replace(
            "user: u, password: old1}",
            "user: root, credential: ops}\n- {label: db, host: h, user: u, password: old1}",
        )
    } else {
        config.to_owned()
    };
    let mode = format!("--u7-plain={place}");
    let mut run = common::launch(&format!("u7-plain-{place}"), &config, &[CHECK, &mode]);
    let dir = run.config.clone();
    let files = || -> String {
        fs::read_dir(&dir)
            .expect("config dir")
            .filter_map(|f| fs::read(f.ok()?.path()).ok())
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .collect()
    };
    let never = |text: &str| {
        for secret in ["never1", "sealed1"] {
            assert!(!text.contains(secret), "{secret} written in the clear");
        }
    };
    let status = run.wait(120, |_| never(&files()));
    let log = run.log();
    assert!(
        status.success() && log.contains("termigator vault smoke: plain run done"),
        "exit {status}, stderr:\n{log}"
    );
    no_qml_errors(&log);
    never(&files());
    let yaml = fs::read_to_string(dir.join("session.yaml")).expect("session.yaml")
        + &fs::read_to_string(dir.join("config.yaml")).expect("config.yaml");
    for plain in ["old1", "plain1", "plain2"] {
        assert!(!yaml.contains(plain), "{plain} left in the clear:\n{yaml}");
    }
    assert!(yaml.contains("enc:v2:"), "nothing sealed:\n{yaml}");
}

#[test]
fn the_editor_asks_before_saving_a_plain_password() {
    plain_password_is_asked_about("editor");
}

#[test]
fn the_credentials_dialog_asks_before_saving_a_plain_password() {
    plain_password_is_asked_about("credentials");
}

/// logind's sleep signal, from a fake one on a private bus: the passwords are locked before the
/// delay lock is let go. No computer sleeps.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs dbus-daemon and python3 with dbus and gi"]
fn saved_passwords_are_locked_before_a_sleep() {
    use std::io::{BufRead, BufReader, Read};
    use std::process::{Child, Stdio};

    struct Stop(Child);
    impl Drop for Stop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut bus = Stop(
        Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon"),
    );
    let mut address = String::new();
    BufReader::new(bus.0.stdout.take().expect("stdout"))
        .read_line(&mut address)
        .expect("bus address");
    let env = [("DBUS_SYSTEM_BUS_ADDRESS", address.trim())];

    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/fake-login1.py");
    let mut login1 = Stop(
        Command::new("python3")
            .arg(script)
            .envs(env)
            .stdout(Stdio::piped())
            .spawn()
            .expect("python3"),
    );
    let mut said = BufReader::new(login1.0.stdout.take().expect("stdout"));
    let mut line = String::new();
    said.read_line(&mut line).expect("fake login1");
    assert_eq!(line.trim(), "ready");

    let mut run = common::launch_env("u7-sleep", CONFIG, &[CHECK, "--u7-sleep"], &env);
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(
        status.success() && log.contains("termigator vault smoke: sleep run done"),
        "exit {status}, stderr:\n{log}"
    );
    no_qml_errors(&log);
    let mut rest = String::new();
    said.read_to_string(&mut rest).expect("fake login1");
    assert!(
        rest.contains("inhibit sleep delay") && rest.contains("released"),
        "{rest}"
    );
}
