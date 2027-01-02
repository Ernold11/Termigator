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
        commander_conns: std::collections::HashMap::new(),
        restart: false,
        update: Default::default(),
    }
}

/// Touching the state before `run()` handed it over is a loud initialization error, not a
/// silent default config (PHASE 2): it panics with the fix in the message and nothing is
/// cached for later access to work by accident.
#[test]
fn from_root_panics_loudly_before_hand_over() {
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
        let injected = crate::inject::Injected::from_root();
        let _state = injected.state("test");
    }));
    // Nothing was cached: a second access fails the same way instead of silently working.
    let again = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let injected = crate::inject::Injected::from_root();
        let _state = injected.state("test");
    }));
    std::panic::set_hook(default_hook);
    assert!(
        result.is_err(),
        "uninitialized Injected::from_root must panic"
    );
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

/// `hand_over` works on exactly the state it received, and handing over again replaces it
/// (the contract the shell always had, now the only way in).
#[test]
fn hand_over_uses_the_handed_over_state() {
    let handle = crate::inject::hand_over(state("window: {follow_konsole: true}\n"));
    let seen = {
        let mut app = handle.borrow_mut();
        app.last_konsole_pid = Some(7);
        window_bool(&app.cfg, "follow_konsole", false)
    };
    assert!(seen);
    assert_eq!(handle.borrow_mut().last_konsole_pid, Some(7));
    let handle = crate::inject::hand_over(state(""));
    assert!(!{
        let app = handle.borrow_mut();
        window_bool(&app.cfg, "follow_konsole", false)
    });
    assert_eq!(handle.borrow_mut().last_konsole_pid, None);
}

/// The reentrancy rule behind the state borrow ("no borrow across a callback") is enforced,
/// not just a comment: the nested access panics on the held borrow, and the unwind releases
/// the borrow — the handed-over state stays usable and correct afterwards.
#[test]
fn nested_app_borrow_fails_and_releases_the_borrow() {
    let handle = crate::inject::hand_over(state("window: {follow_konsole: true}\n"));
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

/// Commander's place picker: quick-connect text as a Files host entry — a saved SSH entry keeps
/// its stored fields, `user@host[:port]` builds an unsaved one, non-SSH entries and bad text say
/// why.
#[test]
fn quick_entry_resolves_a_saved_host_or_builds_an_ssh_target() {
    let c = cfg(
        "connections: [{label: web, host: w.example, user: u}, {label: desk, protocol: rdp, host: 10.0.0.7, user: u}]\n",
    );
    let saved = quick_entry_json(&c, "web");
    assert_eq!(saved["label"], "web");
    assert_eq!(saved["entry"]["host"], "w.example");
    assert_eq!(saved["entry"]["user"], "u");
    let typed = quick_entry_json(&c, "root@10.0.0.5:2222");
    assert_eq!(typed["label"], "root@10.0.0.5");
    assert_eq!(typed["entry"]["host"], "10.0.0.5");
    assert_eq!(typed["entry"]["user"], "root");
    assert_eq!(typed["entry"]["port"], 2222);
    assert_eq!(
        quick_entry_json(&c, "desk")["error"],
        "Files need an SSH host."
    );
    assert!(
        quick_entry_json(&c, "nohost")["error"]
            .as_str()
            .is_some_and(|e| e.starts_with("Use user@host"))
    );
}

#[test]
fn edited_shortcuts_keep_explicitly_disabled_actions_and_reject_malformed_drafts() {
    let parse = |text| draft_bindings("test", &QString::from(text));
    let draft = parse(r#"{"file.open": ["Ctrl+O", "Ctrl+Shift+O"], "file.close": []}"#);
    assert_eq!(draft["file.open"], ["Ctrl+O", "Ctrl+Shift+O"]);
    assert_eq!(draft["file.close"], Vec::<String>::new());
    assert!(parse(r#"{"file.open": true}"#).is_empty());
}

#[test]
fn a_password_that_cannot_be_encrypted_warns_once_not_at_every_save() {
    let mut warned = false;
    let shown = [
        Seal::Failed,
        Seal::Failed,
        Seal::NeedsUnlock,
        Seal::Failed,
        Seal::Sealed,
        Seal::Failed,
    ]
    .map(|seal| warn_unsealed(seal, &mut warned));
    assert_eq!(shown, [true, false, false, false, false, true]);
}
