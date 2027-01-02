//! Selected rows keep their content off the edges of the highlight: every list of the app, at its
//! usual and narrow width, with long names (`qml/shell/RowSpacingCheck.qml`, offscreen).

mod common;

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use termigator as _;

const LONG: &str = "a very long name that no row has room for, ever-so-long";

#[test]
fn selected_rows_keep_their_content_off_the_edges() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("termigator-row-spacing-home");
    let _ = fs::remove_dir_all(&dir);
    let ssh = dir.join(".ssh");
    let files = dir.join("files");
    fs::create_dir_all(&ssh).expect(".ssh");
    fs::create_dir_all(&files).expect("files");
    fs::write(files.join(format!("{LONG}.txt")), "x").expect("long file");
    // The Files panel of a local shell shows the shell's folder, or home where it is not reported.
    fs::write(dir.join(format!("{LONG}.txt")), "x").expect("long file at home");
    let keygen = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", LONG, "-f"])
        .arg(ssh.join("id_ed25519_with_a_very_long_name_that_no_row_has_room_for"))
        .status()
        .expect("ssh-keygen");
    assert!(keygen.success(), "ssh-keygen: {keygen}");

    let config = format!(
        "window: {{confirm_close: false, confirm_close_tab: false, width: 1100}}
launch:
  files_local_dir: '{files}'
connections:
- {{label: 'web {LONG}', host: 10.0.0.5, user: admin, group: prod, environment: production}}
- {{label: 'desk {LONG}', host: 10.0.0.7, user: u, environment: production}}
favorites:
- {{label: '{LONG}', command: htop}}
credentials:
- {{name: '{LONG}', user: root, password: x}}
tunnels:
- {{name: '{LONG}', via: 'web {LONG}', forwards: ['L 18081:127.0.0.1:9']}}
snippets:
- {{name: '{LONG}', command: 'echo {LONG}'}}
",
        files = files.display().to_string().replace('\\', "/"),
    );
    let home = dir.display().to_string();
    let shots = std::env::var("TERMIGATOR_ROW_SHOTS").map(|d| format!("--row-shots={d}"));
    let mut args = vec!["--smoke-check=shell/RowSpacingCheck.qml"];
    args.extend(shots.as_deref());
    let mut run = common::launch_env(
        "row-spacing",
        &config,
        &args,
        &[("HOME", &home), ("USERPROFILE", &home)],
    );
    let status = run.wait(90, |_| {});
    let log = run.log();
    assert!(
        log.contains("termigator row spacing: done"),
        "the check did not finish, stderr:\n{log}"
    );
    let problems: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("termigator row spacing:") && !l.contains(": done"))
        .collect();
    assert!(
        status.success() && problems.is_empty(),
        "{} problem(s):\n{}\n\nstderr:\n{log}",
        problems.len(),
        problems.join("\n")
    );
}
