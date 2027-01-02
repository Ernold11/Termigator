//! The experimental Files shell as another user against a real server (not only Unix: on
//! Windows it is `ssh.exe -tt` through pipes).
#![allow(clippy::unwrap_used)]

use std::ffi::OsString;

use termigator_core::{
    remote::as_user::{Reply, Shell, Step, announced},
    vault::Secret,
};

fn run(sh: &Shell, script: &str, stdin: Option<&[u8]>) -> Reply {
    sh.exec(script.as_bytes(), stdin, &|| false, &mut |_| {})
        .unwrap()
}

/// Against a real server, by hand: `TERMIGATOR_AS_USER_SSH` = the ssh words up to the host
/// (`ssh -tt -i key -p 2222 alice@127.0.0.1`), `TERMIGATOR_AS_USER_SWITCH` = the switch command,
/// `TERMIGATOR_AS_USER_PASSWORD` = sudo's password (unset: none asked). Then
/// `cargo test -p termigator-core --test as_user_live -- --ignored --nocapture`.
#[test]
#[ignore = "needs a server: TERMIGATOR_AS_USER_SSH / _SWITCH / _PASSWORD"]
fn live_server() {
    let (Ok(ssh), Ok(switch)) = (
        std::env::var("TERMIGATOR_AS_USER_SSH"),
        std::env::var("TERMIGATOR_AS_USER_SWITCH"),
    ) else {
        panic!("set TERMIGATOR_AS_USER_SSH and TERMIGATOR_AS_USER_SWITCH");
    };
    let mut argv: Vec<OsString> = ssh.split_whitespace().map(OsString::from).collect();
    argv.push(
        String::from_utf8(announced(switch.as_bytes()))
            .unwrap()
            .into(),
    );
    let sh = Shell::spawn(&argv, std::env::vars_os().collect(), None).unwrap();
    let mut step = sh.settle();
    if let Step::Password(prompt) = &step {
        eprintln!("asked: {prompt:?}");
        let pw = std::env::var("TERMIGATOR_AS_USER_PASSWORD").expect("a password is asked");
        step = sh.answer(&Secret::new(pw.into_bytes()));
    }
    let Step::Ready(user) = step else {
        panic!("{step:?}")
    };
    eprintln!("ready as {user}");
    let r = run(&sh, "id -un; pwd; ls -A", None);
    eprintln!("{}", String::from_utf8_lossy(&r.stdout));
    assert_eq!(
        String::from_utf8_lossy(&r.stdout).lines().next(),
        Some(user.as_str())
    );
    let data: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8).collect();
    let t = std::time::Instant::now();
    assert_eq!(
        run(&sh, "cat > .tg-live; wc -c < .tg-live", Some(&data)).stdout,
        b"300000\n"
    );
    let up = t.elapsed();
    let t = std::time::Instant::now();
    assert_eq!(run(&sh, "cat .tg-live; rm -f .tg-live", None).stdout, data);
    eprintln!("300 kB up {up:?}, down {:?}", t.elapsed());
    sh.stop();
}
