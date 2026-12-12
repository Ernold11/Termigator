use super::*;
use termigator_core::config::doc;
use termigator_core::config::save::merge_defaults;

fn cfg(yaml: &str) -> Value {
    merge_defaults(&doc::load(yaml).expect("test yaml"))
}

/// An `AppState` pointing at the user-independent resolve of this build's paths.
fn state(yaml: &str) -> AppState {
    AppState {
        paths: app_paths(),
        cfg: cfg(yaml),
        last_konsole_pid: None,
        supervisor: std::sync::Arc::new(termigator_core::proc::supervisor::Supervisor::new()),
        gates: GateRegistry::new(Budgets::default()),
        plain_shell_lines: Vec::new(),
        transfer_queues: std::collections::HashMap::new(),
    }
}

/// Touching the state before `run()` handed it over is a loud initialization error, not a
/// silent default config (PHASE 2): it panics with the fix in the message and nothing is
/// cached for later access to work by accident.
#[test]
fn app_state_handle_panics_loudly_before_hand_over() {
    // Capture the panic message instead of printing it into the test log.
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new({
        let seen = seen.clone();
        move |info| {
            let text = if let Some(m) = info.payload().downcast_ref::<String>() {
                Some(m.clone())
            } else {
                info.payload()
                    .downcast_ref::<&str>()
                    .map(|m| (*m).to_owned())
            };
            if let Some(text) = text {
                seen.lock().expect("hook").push(text);
            }
        }
    }));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let handle = app_state_handle();
        let _state = handle.borrow_mut();
    }));
    // Nothing was cached: a second access fails the same way instead of silently working.
    let again = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let handle = app_state_handle();
        let _state = handle.borrow_mut();
    }));
    std::panic::set_hook(default_hook);
    assert!(result.is_err(), "uninitialized app_state_handle must panic");
    assert!(
        again.is_err(),
        "the failed access must not have inserted state"
    );
    // The message names both fixes: the run() ordering and the explicit test constructor.
    let seen = std::sync::Arc::try_unwrap(seen)
        .expect("messages")
        .into_inner()
        .expect("messages")
        .join("\n");
    assert!(seen.contains("hand_over"), "{seen}");
}

/// `app_state_handle` works on exactly the state `hand_over` received, and handing over again
/// replaces it (the contract the shell always had, now the only way in).
#[test]
fn app_state_handle_uses_the_handed_over_state() {
    hand_over(state("window: {follow_konsole: true}\n"));
    let handle = app_state_handle();
    let seen = {
        let mut app = handle.borrow_mut();
        app.last_konsole_pid = Some(7);
        window_bool(&app.cfg, "follow_konsole", false)
    };
    assert!(seen);
    assert_eq!(handle.borrow_mut().last_konsole_pid, Some(7));
    hand_over(state(""));
    let handle = app_state_handle();
    assert!(!{
        let app = handle.borrow_mut();
        window_bool(&app.cfg, "follow_konsole", false)
    });
    assert_eq!(handle.borrow_mut().last_konsole_pid, None);
}

/// The reentrancy rule behind `borrow_app` ("no borrow across a callback") is enforced, not
/// just a comment: the nested access panics on the held borrow, and the unwind releases the
/// borrow — the handed-over state stays usable and correct afterwards.
#[test]
fn nested_app_borrow_fails_and_releases_the_borrow() {
    hand_over(state("window: {follow_konsole: true}\n"));
    let handle = app_state_handle();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _outer = handle.borrow_mut();
        let _inner = handle.borrow_mut();
    }));
    assert!(result.is_err(), "nested AppState borrow must panic");
    // The panic happened while the state was borrowed: the unwind must have dropped the
    // borrow guard, and the state hand_over() stored must be intact.
    assert!({
        let app = handle.borrow_mut();
        window_bool(&app.cfg, "follow_konsole", false)
    });
    assert_eq!(handle.borrow_mut().last_konsole_pid, None);
}

#[test]
fn toolbar_setting_is_saved_as_a_bool() {
    let mut c = cfg("{}");
    set_in(&mut c, &["window", "toolbar"], Value::Bool(false));
    assert_eq!(
        section(&c, "window").get("toolbar"),
        Some(&Value::Bool(false))
    );
}
