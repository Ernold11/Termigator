use super::effects::effect_json;
use super::look::look_json;
use super::router::{router_handle, sink_batch_is_current, with_router};
use super::start::{needs_plain_shell, remember_plain_shell};
use super::*;
use serde_json::json;
use std::collections::BTreeSet;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use termigator_core::config::doc::Value;
use termigator_core::config::model::COPY_ON_SELECT;
use termigator_core::konsole::XdgDirs;
use termigator_core::proc::supervisor::Supervisor;
use termigator_core::session_state::Effect;

/// A reentrant `with_router` inside `f` must panic with the diagnostic, not silently
/// misattribute events (plan §3 enforcement).
#[test]
fn borrow_discipline() {
    install_router();
    let result = std::panic::catch_unwind(|| {
        with_router(|_registry| {
            with_router(|_inner| {});
        });
    });
    let message = result
        .as_ref()
        .err()
        .map(|p| {
            p.downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default()
        })
        .unwrap_or_default();
    assert!(result.is_err(), "reentrant with_router must panic");
    assert!(
        message.contains("SessionRegistry borrow held across a callback"),
        "unexpected panic message: {message}"
    );
}

/// Exactly-one-router (review finding 2): `install_router` is idempotent and
/// `router_handle` hands out clones of the *same* `Rc` — it never constructs or
/// re-initializes a second registry.
#[test]
fn router_is_created_once_and_shared() {
    install_router();
    let first = router_handle().expect("install_router created the router");
    install_router(); // idempotent
    let second = router_handle().expect("still installed");
    assert!(
        Rc::ptr_eq(&first, &second),
        "router_handle must return the one shared router, never a new one"
    );
}
use termigator_core::config::doc;
use termigator_core::session_state::TabIcon;

fn yaml(text: &str) -> Value {
    doc::load(text).expect("test yaml")
}

fn xdg_none() -> XdgDirs {
    XdgDirs {
        home: PathBuf::from("/nonexistent-termigator-home"),
        config_home: None,
        data_home: None,
        data_dirs: Some("/nonexistent-termigator-share".to_owned()),
    }
}

#[test]
fn effects_have_one_json_shape_each() {
    let e = effect_json(&Effect::SetIcon(TabIcon::Disconnected));
    assert_eq!(e, json!({"k": "icon", "v": "network-disconnect"}));
    assert_eq!(
        effect_json(&Effect::SetIcon(TabIcon::None)),
        json!({"k": "icon", "v": ""})
    );
    let e = effect_json(&Effect::Reconnect {
        attempt: 2,
        log: Some("/l".into()),
    });
    assert_eq!(e, json!({"k": "reconnect", "attempt": 2, "log": "/l"}));
    assert_eq!(effect_json(&Effect::CloseTab), json!({"k": "close"}));
}

/// One of each [`Effect`]; the match has no wildcard, so a new variant fails to compile here
/// until it is listed (and so reaches the contract test below).
fn every_effect() -> Vec<Effect> {
    let all = vec![
        Effect::SendStartupCommands("ls".into()),
        Effect::ScheduleReconnect {
            after: std::time::Duration::from_secs(1),
            attempt: 1,
        },
        Effect::UpdateTitle("t".into()),
        Effect::SetTooltip("t".into()),
        Effect::SetIcon(TabIcon::Disconnected),
        Effect::SetConnecting(true),
        Effect::SetLogMarker(true),
        Effect::ShowStoppedOverlay { text: "x".into() },
        Effect::HideStoppedOverlay,
        Effect::Restart { log: None },
        Effect::Reconnect {
            attempt: 1,
            log: None,
        },
        Effect::RetryPlain {
            inner: "ssh h".into(),
            log: None,
        },
        Effect::AskUnlock,
        Effect::CloseTab,
        Effect::SaveOutput,
        Effect::AlertWindow,
        Effect::RearmActivity,
        Effect::NotifyDisconnect {
            label: "h".into(),
            lived: std::time::Duration::from_secs(1),
        },
    ];
    for e in &all {
        match e {
            Effect::SendStartupCommands(_)
            | Effect::ScheduleReconnect { .. }
            | Effect::UpdateTitle(_)
            | Effect::SetTooltip(_)
            | Effect::SetIcon(_)
            | Effect::SetConnecting(_)
            | Effect::SetLogMarker(_)
            | Effect::ShowStoppedOverlay { .. }
            | Effect::HideStoppedOverlay
            | Effect::Restart { .. }
            | Effect::Reconnect { .. }
            | Effect::RetryPlain { .. }
            | Effect::AskUnlock
            | Effect::CloseTab
            | Effect::SaveOutput
            | Effect::AlertWindow
            | Effect::RearmActivity
            | Effect::NotifyDisconnect { .. } => {}
        }
    }
    all
}

/// The Rust↔QML contract of the tab effects (audit M-4): every `k` the core sends has a
/// `case` in `TabSession.apply`, and every `case` there is something the core sends. A renamed
/// key on either side fails here instead of being an `undefined` at run time. `schedule` is
/// sent but acted on by the core's own timer (`next_deadline`), so QML has no case for it;
/// `warn` comes from `warn()`.
#[test]
fn every_effect_kind_has_its_qml_case_and_back() {
    let qml = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("qml/terminal/TabSession.qml"),
    )
    .expect("TabSession.qml");
    let body = qml
        .split("function apply(e)")
        .nth(1)
        .expect("TabSession.apply")
        .split("\n    }\n")
        .next()
        .expect("end of apply");
    let handled: BTreeSet<String> = body
        .lines()
        .filter_map(|l| l.trim().strip_prefix("case \""))
        .filter_map(|l| l.split('"').next())
        .map(str::to_owned)
        .collect();
    let mut sent: BTreeSet<String> = every_effect()
        .iter()
        .map(|e| effect_json(e)["k"].as_str().expect("k").to_owned())
        .collect();
    sent.insert("warn".to_owned());
    sent.remove("schedule");
    assert_eq!(sent, handled);
}

/// The field half of the effects contract (audit 2 D-4): every `e.<field>` that a `case` of
/// `TabSession.apply` reads is a key `effect_json` sends for that `k` (for `warn`: a key of
/// the object `warn` builds in `terminal_qobj.rs`). A renamed key on either side fails here
/// instead of being an `undefined` at run time.
#[test]
fn qml_effect_cases_read_only_fields_effect_json_sends() {
    use crate::qml_contract::{
        case_body, fields_read, function_body, literal_keys, object_keys, qml,
    };
    use std::collections::BTreeMap;

    let source = qml("terminal/TabSession.qml");
    let apply = function_body(&source, "function apply(e)");
    let mut sent: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for effect in every_effect() {
        let json = effect_json(&effect);
        let k = json["k"].as_str().expect("k").to_owned();
        let mut keys = object_keys(&json);
        keys.remove("k");
        sent.insert(k, keys);
    }
    // `warn` is not an `Effect` here: `TerminalCore.warn` emits it (terminal_qobj.rs).
    let rust = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/terminal_qobj/effects.rs"),
    )
    .expect("src/terminal_qobj.rs");
    let mut warn = literal_keys(function_body(&rust, "fn warn("));
    warn.remove("k");
    sent.insert("warn".to_owned(), warn);

    for (k, keys) in &sent {
        // `schedule` is acted on by the core's own timer (`next_deadline`): no QML case.
        let Some(body) = case_body(apply, k) else {
            continue;
        };
        let read = fields_read(body, "e");
        let missing: Vec<&String> = read.difference(keys).collect();
        assert!(
            missing.is_empty(),
            "qml/terminal/TabSession.qml: apply(), case \"{k}\" reads e.{missing:?}, \
             which effect_json does not send for that k (keys: {keys:?})"
        );
    }
}

#[test]
fn look_follows_settings_and_the_entrys_own_font() {
    let lo = yaml(
        "font_family: Hack\nfont_size: 13\ncolor_scheme: Linux\nembedded_pyte_history: 5000\nblinking_cursor: true\n",
    );
    let installed: HashSet<String> = ["Hack".to_owned(), "Fira Code".to_owned()].into();
    let avail = vec!["Linux".to_owned(), "Solarized".to_owned()];
    let j = look_json(&lo, None, &avail, true, &installed, &xdg_none());
    assert_eq!(j["history"], 5000);
    assert_eq!(j["family"], "Hack");
    assert_eq!(j["size"], 13);
    assert_eq!(j["scheme"], "Linux");
    assert_eq!(j["blinking_cursor"], true);
    assert_eq!(j["bracketed_paste"], true);
    assert_eq!(j["confirm_multiline"], true);
    assert_eq!(j["copy_on_select"], COPY_ON_SELECT);
    assert_eq!(j["paste_on_middle_click"], true);
    assert_eq!(j["clipboard_write"], true);

    let conn = yaml("font_family: Fira Code\nfont_size: 9\ncolor_scheme: Solarized\n");
    let j = look_json(&lo, Some(&conn), &avail, true, &installed, &xdg_none());
    assert_eq!(
        (j["family"].as_str(), j["size"].as_i64()),
        (Some("Fira Code"), Some(9))
    );
    assert_eq!(j["scheme"], "Solarized");
}

#[test]
fn unlimited_scrollback_and_defaults() {
    let lo = yaml("scrollback_unlimited: true\n");
    let j = look_json(&lo, None, &[], false, &HashSet::new(), &xdg_none());
    assert_eq!(j["history"], -1);
    assert_eq!(j["size"], 11, "no size anywhere: the default");
    assert_eq!(j["scheme"], "", "no schemes to choose from");
    let j = look_json(
        &yaml("{}\n"),
        None,
        &[],
        false,
        &HashSet::new(),
        &xdg_none(),
    );
    assert_eq!(j["history"], 10_000);
    assert_eq!(j["attention"], true);
    assert_eq!(
        (j["opacity"].as_f64(), j["blur"].as_bool()),
        (Some(1.0), Some(false))
    );
}

#[test]
fn look_carries_the_background_setting_for_every_tab() {
    let lo = yaml("background_opacity: 70\nbackground_blur: true\n");
    let conn = yaml("color_scheme: Solarized\n");
    let j = look_json(&lo, Some(&conn), &[], false, &HashSet::new(), &xdg_none());
    assert_eq!(
        (j["opacity"].as_f64(), j["blur"].as_bool()),
        (Some(0.7), Some(true))
    );
}

// ---- Phase 3: the sink worker's generation ---------------------------------------------------

/// The `gen` check of the sink events (P3-4): only a batch of the current
/// worker generation is applied — the worker the core replaced or closed has
/// no voice in this one, so a late `Cwd` cannot reach the next session.
#[test]
fn a_sink_batch_of_another_generation_is_dropped() {
    assert!(
        sink_batch_is_current(1, 1),
        "the current worker's batch is applied"
    );
    assert!(
        !sink_batch_is_current(0, 1),
        "a batch of the replaced worker is dropped"
    );
    assert!(
        !sink_batch_is_current(2, 1),
        "a batch of the closed worker is dropped"
    );
}

// ---- the run's remembered plain-shell lines (audit 2 §4, D4) --------------------------------

/// An `AppState` like `run()` builds, without touching the user's config directory.
fn plain_state() -> AppState {
    AppState {
        paths: crate::shell_qobj::app_paths(),
        cfg: yaml(""),
        last_konsole_pid: None,
        supervisor: Arc::new(Supervisor::new()),
        gates: crate::app::gates::GateRegistry::new(crate::app::cm_gate::Budgets::default()),
        plain_shell_lines: Vec::new(),
        transfer_queues: std::collections::HashMap::new(),
        commander_conns: std::collections::HashMap::new(),
        restart: false,
        update: Default::default(),
    }
}

/// `Effect::RetryPlain` is remembered in the shared state, not in a process-wide static: the
/// same `AppState` then starts the line plainly at once, while a fresh state (a new run, another
/// test's app) has never seen the failure.
#[test]
fn retry_plain_is_remembered_per_state() {
    let mut app = plain_state();
    assert!(!needs_plain_shell(&app, "ssh h"));
    remember_plain_shell(&mut app, "ssh h");
    assert!(needs_plain_shell(&app, "ssh h"));
    assert!(!needs_plain_shell(&app, "ssh other"));
    let fresh = plain_state();
    assert!(!needs_plain_shell(&fresh, "ssh h"));
}

mod proc;

/// The field half of the start-request contract (audit 2 D-4): every key of the `request`
/// object `TabSession.begin()` stringifies into `TerminalCore.start` is read by the start — in
/// the adapter (`start.rs`) or in core's `tab_start` / `session_spec` (proc/tab_start.rs).
/// A renamed key would start the tab with a default title / size instead of failing anywhere.
#[test]
fn qml_start_request_keys_are_read_by_the_start() {
    use crate::qml_contract::{function_body, literal_keys, qml, quoted_after};

    let source = qml("terminal/TabSession.qml");
    let sent = literal_keys(function_body(&source, "function begin()"));

    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let adapter = std::fs::read_to_string(dir.join("src/terminal_qobj/start.rs"))
        .expect("src/terminal_qobj/start.rs");
    let core = std::fs::read_to_string(dir.join("../termigator-core/src/proc/tab_start.rs"))
        .expect("../termigator-core/src/proc/tab_start.rs");
    // `req\n    .get("conn")` is split across lines; without whitespace the reader is
    // `req.get("conn")` / `dim(req, "cols", 80)` (the keys have no spaces of their own).
    let tight = |body: &str| -> String { body.chars().filter(|c| !c.is_whitespace()).collect() };
    let mut read = quoted_after(
        &tight(function_body(
            &adapter,
            "pub(super) fn launch(mut self: Pin<&mut Self>, p: ParkedStart)",
        )),
        &["req.get(\"", "str_of(&req,\""],
    );
    read.extend(quoted_after(
        &tight(function_body(&core, "pub fn tab_start(")),
        &["req.get(\"", "dim(req,\""],
    ));
    read.extend(quoted_after(
        &tight(function_body(&core, "pub fn session_spec(")),
        &["req.get(\""],
    ));

    assert!(!sent.is_empty() && !read.is_empty(), "no keys parsed");
    let missing: Vec<&String> = sent.difference(&read).collect();
    let extra: Vec<&String> = read.difference(&sent).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "start request: TabSession.begin() sends {missing:?}, which the start does not read, \
         and the start reads {extra:?}, which the request does not send — rename one side \
         (sent: {sent:?}, read: {read:?})"
    );
}
