//! The animations with motion on (`qml/sidebar/FoldMotionCheck.qml`): folders and workloads fold,
//! a menu fades in. The other smokes run without motion.

mod common;

// cxx-qt's generated C++ is linked into this test too; it needs the library's Rust half.
use termigator as _;

#[test]
fn folding_animates_and_ends_right() {
    let mut config = String::from(
        "window:\n  width: 900\n  height: 800\nconnections:\n- {label: solo, host: 10.0.0.1, user: u}\n",
    );
    for n in 1..=3 {
        config += &format!("- {{label: a{n}, host: 10.0.1.{n}, user: u, group: a}}\n");
    }
    for n in 0..61 {
        config += &format!("- {{label: b{n:02}, host: 10.0.2.{n}, user: u, group: big}}\n");
    }
    // Slowed down four times, so that a middle of an animation is there to be seen.
    let mut run = common::launch_env(
        "fold-motion",
        &config,
        &["--smoke-check=sidebar/FoldMotionCheck.qml"],
        &[("TERMIGATOR_SMOKE_MOTION", "4")],
    );
    let status = run.wait(60, |_| {});
    let log = run.log();
    assert!(
        status.success() && log.contains("termigator fold motion check: ok"),
        "exit {status}, stderr:\n{log}"
    );
}
