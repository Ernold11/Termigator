//! Locking the saved passwords. One test in a file of its own: the session key belongs to the
//! whole process.

use termigator_core::proto::askpass;
use termigator_core::vault::{Secret, lock, lock_generation, remember_key_if, session_key};

#[test]
fn an_unlock_started_before_a_lock_does_not_undo_it() {
    let key = || Secret::new(vec![b'k'; 32]);
    let before = lock_generation();
    lock();
    assert!(!remember_key_if(before, key()));
    assert!(session_key().is_none(), "the late unlock won");

    assert!(remember_key_if(lock_generation(), key()));
    assert!(session_key().is_some());

    // The passwords lent to ssh go too: a tab's old environment is worth nothing afterwards.
    let env = askpass::env_for(&Secret::new(b"pw".to_vec()), None, "helper").expect("broker");
    let get = |name: &str| env.iter().find(|(k, _)| k == name).expect("env").1.clone();
    let ask = || {
        let path = get(askpass::CHANNEL_ENV);
        askpass::fetch(path.as_ref(), &get(askpass::TOKEN_ENV), "password: ").expect("answer")
    };
    assert_eq!(ask().as_deref(), Some(&b"pw\n"[..]));

    lock();
    assert!(session_key().is_none());
    assert_eq!(ask(), None);
}
