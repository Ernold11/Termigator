use super::*;
use serde_json::Value as J;
use std::collections::BTreeSet;
use std::collections::HashMap;
use termigator_core::config::doc;
use termigator_core::config::doc::Value;
use termigator_core::config::model::TERMINAL_EMBEDDED;
use termigator_core::config::save::merge_defaults;
use termigator_core::panes::{RestoreSource, RestoreTab, TabRecord};
use termigator_core::proto::local_shell::LocalShell;
use termigator_core::proto::rdp::EmbeddedRdp;
use termigator_core::vault::Secret;

fn cfg(yaml: &str) -> Value {
    merge_defaults(&doc::load(yaml).expect("test yaml"))
}

fn rec(title: &str, inner: &str) -> TabRecord {
    TabRecord {
        title: title.to_owned(),
        conn: None,
        inner: inner.to_owned(),
        workload: None,
    }
}

#[test]
fn local_shell_like_golden() {
    let c = cfg("window: {default_terminal: konsole}\nlaunch: {shell: zsh}\n");
    let which = |n: &str| (n == "zsh").then(|| "/usr/bin/zsh".to_owned());
    // Windows picks its default shell from its own list (core: `local_shell::windows_*`).
    if cfg!(unix) {
        assert_eq!(
            local_shell(&c, "", "/bin/bash", &which, &[]),
            (
                "/usr/bin/zsh -l".to_owned(),
                "Local shell".to_owned(),
                "external"
            )
        );
    }
    let plain = cfg("{}");
    assert_eq!(
        local_shell(&plain, "/opt/my shells/fish", "", &|_| None, &[]),
        (
            "'/opt/my shells/fish' -l".to_owned(),
            "fish".to_owned(),
            "embedded"
        )
    );
    // A menu id (Windows) runs its own command line under its label.
    let ps = LocalShell {
        id: "powershell".into(),
        label: "Windows PowerShell".into(),
        inner: Some("'C:\\ps.exe'".into()),
    };
    assert_eq!(
        local_shell(&plain, "powershell", "", &|_| None, &[ps]),
        (
            "'C:\\ps.exe'".to_owned(),
            "Windows PowerShell".to_owned(),
            "embedded"
        )
    );
    assert!(is_external("Konsole") && is_external(" window "));
    assert!(!is_external("") && !is_external("embedded") && !is_external("tab"));
}

#[test]
fn external_terminal_errors_are_golden() {
    let c = cfg("launch: {template: 'nosuchterm -e {cmd}'}\n");
    let err = external_terminal_argv(section(&c, "launch"), "htop", &|_| None);
    assert_eq!(
        err,
        Err(
            "`nosuchterm` not found in PATH. Install Konsole (KDE) or set launch.template \
             to another terminal emulator."
                .to_owned()
        )
    );
    let env = env_map("test", r#"{"SSHPASS": "s", "N": 1}"#);
    assert_eq!(env.len(), 1);
    assert!(env_map("test", "").is_empty() && env_map("test", "[1]").is_empty());
}

#[test]
fn records_from_qml() {
    let r = parse_records(
        "test",
        r#"{"3": {"title": "web", "conn": {"host": "h", "password": "p"}, "inner": ""},
            "4": {"title": "sh", "conn": null, "inner": "bash -l"}, "x": {}, "5": 7}"#,
    );
    assert_eq!(r.len(), 3);
    assert_eq!(r[&4], rec("sh", "bash -l"));
    assert!(r[&3].conn.as_ref().is_some_and(|c| c.get("host").is_some()));
    assert_eq!(r[&5], rec("", ""));
    assert!(parse_records("test", "nonsense").is_empty());
}

/// Closing saves a snapshot only when enabled, the snapshot reopens detached tabs, and the
/// window restores the last session on start, all through the config.
#[test]
fn snapshot_saved_only_when_enabled_and_restored() {
    let mut p = Panes::new();
    let (a, b, c) = (p.new_tab_id(), p.new_tab_id(), p.new_tab_id());
    p.add_tab(0, a, None).expect("main");
    p.add_tab(0, b, None).expect("main");
    let right = p.split(0, Dock::Right, true, 800).expect("split");
    p.add_tab(right, c, None).expect("right");
    p.detach_tab(c).expect("detach");
    let mut records = HashMap::new();
    records.insert(a, rec("alpha", "sleep 300"));
    records.insert(
        b,
        TabRecord {
            title: "web".to_owned(),
            conn: Some(doc::load("{host: h, user: u, password: secret}").expect("yaml")),
            inner: String::new(),
            workload: None,
        },
    );
    records.insert(c, rec("", "htop"));

    let mut off = cfg("last_session: {tabs: []}\nzz: 1\n");
    save_snapshot(&mut off, false, &p, &records);
    assert!(off.get("last_session").is_none());
    assert!(restore_session(&cfg("last_session: {tabs: []}\n"), false).is_none());
    // The restart after a style change reopens the tabs without session_restore.
    assert!(restore_session(&cfg("last_session: {tabs: []}\n"), true).is_some());

    let mut on = cfg("window: {session_restore: true}\nlast_session: old\nzz: 1\n");
    save_snapshot(&mut on, false, &p, &records);
    let text = doc::dump(&on);
    assert!(!text.contains("secret"), "{text}");
    let Value::Map(pairs) = &on else {
        panic!("a mapping")
    };
    let keys: Vec<String> = pairs.iter().map(|(k, _)| doc::dump(k)).collect();
    let pos = |name| keys.iter().position(|k| k.starts_with(name)).expect(name);
    assert!(pos("last_session") < pos("zz"), "kept in place: {keys:?}");

    let restored = restore_session(&on, false).expect("restore on");
    let tabs = restore_json(&restored.tabs);
    assert_eq!(tabs[0]["title"], "alpha");
    assert_eq!(tabs[0]["inner"], "sleep 300");
    assert_eq!(tabs[1]["entry"]["host"], "h");
    assert_eq!(tabs[1]["matched"], J::Null);
    assert!(tabs[1].get("inner").is_none());
    assert_eq!(tabs[2]["title"], "Session"); // an empty title is stored as "Session"
    assert_eq!(tabs[2]["detached"], true);
    assert_eq!(restored.panes.list_panes().len(), 2);
    assert_eq!(restored.panes.windows().len(), 1);
}

#[test]
fn a_restored_entry_takes_its_folders_label() {
    let config = cfg(
        "window: {session_restore: true}\ngroup_environments: {Prod: production}\n\
         connections:\n- {label: a, host: a, group: Prod}\n\
         - {label: b, host: b, group: Prod, environment: staging}\n\
         last_session:\n  tabs:\n  - {conn: {label: a, host: a}}\n  - {conn: {label: b, host: b}}\n  \
         detached:\n  - {conn: {label: a, host: a}}\n",
    );
    let restored = restore_session(&config, false).expect("restore on");
    let tabs = restore_json(&restored.tabs);
    assert_eq!(tabs[0]["entry"]["environment"], "production");
    assert_eq!(tabs[1]["entry"]["environment"], "staging");
    assert_eq!(tabs[2]["detached"], true);
    assert_eq!(tabs[2]["entry"]["environment"], "production");
}

fn entry(yaml: &str) -> Value {
    doc::load(yaml).expect("test entry")
}

fn open(plan: Plan) -> (String, String, Vec<(String, Secret)>, Option<String>, bool) {
    match plan {
        Plan::Open {
            inner,
            title,
            env,
            notice,
            distro,
            error,
            ..
        } => (inner, title + &error, env, notice, distro),
        other => panic!("not opened: {other:?}"),
    }
}

/// Opening a favorite or a connection: favorites, files-only, X11 notice, SSH env, the vault,
/// the RDP gateway.
#[test]
fn connection_plans_like_golden() {
    let c = cfg("window: {default_terminal: konsole}\n");
    let fav = connection_plan(
        &c,
        &entry("{command: '  htop  ', terminal: embedded}"),
        None,
        None,
        StartSizes::default(),
    );
    let Plan::Open {
        inner,
        title,
        mode,
        conn,
        ..
    } = &fav
    else {
        panic!("{fav:?}")
    };
    assert_eq!(
        (inner.as_str(), title.as_str(), *mode, *conn),
        ("htop", "Favorite", "embedded", false)
    );
    let files = entry("{host: h, files_only: true}");
    assert_eq!(
        connection_plan(&c, &files, None, None, StartSizes::default()),
        Plan::Files
    );

    let ssh =
        entry("{label: web, host: h, user: u, x11_forwarding: true, remote_locale: de_DE.UTF-8}");
    let (inner, title, env, notice, distro) =
        open(connection_plan(&c, &ssh, None, None, StartSizes::default()));
    assert!(
        inner.contains("u@h") && title == "web" && distro,
        "{inner} {title}"
    );
    assert!(notice.is_some_and(|n| n.starts_with("X11 forwarding is on, but DISPLAY")));
    assert_eq!(env.len(), 2);
    let (.., notice, _) = open(connection_plan(
        &c,
        &ssh,
        None,
        Some(":0"),
        StartSizes::default(),
    ));
    assert_eq!(notice, None);

    let with_pw = entry("{host: h, user: u, password: s3}");
    let (_, title, env, ..) = open(connection_plan(
        &c,
        &with_pw,
        None,
        None,
        StartSizes::default(),
    ));
    assert!(title.starts_with("u@h"));
    // The askpass channel, one token per password (a new host key is asked in the tab); the
    // password itself stays in the app.
    let keys: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
    assert!(
        keys.contains(&"SSH_ASKPASS_REQUIRE") && !keys.contains(&"SSHPASS"),
        "{keys:?}"
    );
    assert!(env.iter().all(|(_, v)| v.expose() != b"s3"));

    let sealed = entry("{host: h, user: u, password: 'enc:v1:AAAA'}");
    let text = "Cannot decrypt the saved password:\nThe vault is locked.".to_owned();
    assert_eq!(
        connection_plan(&c, &sealed, None, None, StartSizes::default()),
        Plan::Stop(Stop {
            text: text.clone(),
            locked: false
        })
    );
    let vaulted = cfg("vault: {salt: abc, check: def}\n");
    assert_eq!(
        connection_plan(&vaulted, &sealed, None, None, StartSizes::default()),
        Plan::Stop(Stop { text, locked: true })
    );

    // The RDP start size: the pane unless the host or Settings say otherwise (FreeRDP
    // argv; mstsc gets it in the .rdp file, `proto::rdp` tests). `rdp_client: sh`: a client that
    // is always there, or connecting stops with "No FreeRDP client found" on a machine without it.
    let c = cfg("window: {default_terminal: konsole}\nlaunch: {rdp_client: sh}\n");
    let sizes = StartSizes {
        screen: Some("2560x1440"),
        pane: Some("1700x900"),
    };
    if !cfg!(windows) {
        let plain = entry("{protocol: rdp, host: w, user: u}");
        let (inner, ..) = open(connection_plan(&c, &plain, None, None, sizes));
        assert!(inner.contains("/size:1700x900"), "{inner}");
        let (inner, ..) = open(connection_plan(
            &c,
            &plain,
            None,
            None,
            StartSizes::default(),
        ));
        assert!(
            !inner.contains("/size:") && !inner.contains("/f"),
            "{inner}"
        );
        let own = entry("{protocol: rdp, host: w, user: u, resolution: 1280x720}");
        let (inner, ..) = open(connection_plan(&c, &own, None, None, sizes));
        assert!(
            inner.contains("/size:1280x720") && !inner.contains("1700"),
            "{inner}"
        );
        let fixed = cfg("launch: {rdp_resolution: fullscreen, rdp_client: sh}\n");
        let (inner, ..) = open(connection_plan(&fixed, &plain, None, None, sizes));
        assert!(inner.contains(" /f"), "{inner}");
    }
    let rdp = entry("{protocol: rdp, host: w, ssh_gateway: jump}");
    let (inner, title, ..) = open(connection_plan(&c, &rdp, None, None, StartSizes::default()));
    // Windows (mstsc) refuses an SSH gateway for RDP before looking the gateway up.
    let why = if cfg!(windows) {
        "An SSH gateway for RDP is not supported on Windows yet."
    } else {
        "SSH gateway 'jump' is not a saved SSH entry."
    };
    assert_eq!(
        (inner.as_str(), title.as_str()),
        ("", format!("w{why}").as_str())
    );
}

/// Windows: an RDP entry opens in a tab (the Remote Desktop control). The plan itself is the
/// same on every platform; only `connection_plan` picks it on Windows.
#[test]
fn an_rdp_tab_gets_the_control_settings() {
    let revealed = entry(
        "{label: desk, protocol: rdp, host: w, port: 3390, user: ann, password: pw, resolution: 1600x900}",
    );
    let plan = embedded_rdp_plan(&revealed);
    let Plan::Rdp {
        title,
        settings,
        password,
    } = &plan
    else {
        panic!("{plan:?}")
    };
    assert_eq!(title, "desk");
    assert_eq!(
        (settings.server.as_str(), settings.port, settings.fixed_size),
        ("w", 3390, Some((1600, 900)))
    );
    assert_eq!(password.as_ref().map(Secret::expose), Some(&b"pw"[..]));
    let j = plan_json(&plan, true);
    assert_eq!(j["rdp"]["fixedWidth"], 1600);
    assert_eq!(j["rdp"]["clipboard"], J::Null);
    assert_eq!(j["password"], "pw");
    assert_eq!(j["recent"], true);
    // Without a password the control asks; a setting it cannot take is an error to show.
    let asks = plan_json(
        &embedded_rdp_plan(&entry("{protocol: rdp, host: w}")),
        false,
    );
    assert_eq!(
        (asks["password"].clone(), asks["rdp"]["fixedWidth"].clone()),
        (J::Null, json!(0))
    );
    let (inner, title, ..) = open(embedded_rdp_plan(&entry(
        "{protocol: rdp, host: w, extra_rdp_args: /x}",
    )));
    assert!(inner.is_empty() && title.contains("FreeRDP"), "{title}");
    if cfg!(windows) {
        let c = cfg("launch: {}\n");
        let sizes = StartSizes {
            screen: Some("2560x1440"),
            pane: Some("1700x900"),
        };
        // The pane's size is not pinned: the desktop follows the tab.
        let plain = entry("{protocol: rdp, host: w}");
        assert!(matches!(
            connection_plan(&c, &plain, None, None, sizes),
            Plan::Rdp { settings, .. } if settings.fixed_size.is_none()
        ));
        // Full screen stays mstsc's own window.
        let full = entry("{protocol: rdp, host: w, fullscreen: true}");
        let (inner, ..) = open(connection_plan(&c, &full, None, None, sizes));
        assert!(inner.to_lowercase().contains("mstsc"), "{inner}");
    }
}

/// Quick connect and reopening a tab record.
#[test]
fn quick_connect_and_reopen() {
    let c = cfg("connections: [{label: Straße, host: s}]\n");
    assert_eq!(
        quick_plan(&c, " STRASSE "),
        Quick::Entry(entry("{label: Straße, host: s}"))
    );
    assert_eq!(
        quick_plan(&c, ""),
        Quick::Error("Enter user@host.".to_owned())
    );
    assert!(matches!(quick_plan(&c, "nohost"), Quick::Error(e) if e.starts_with("Use user@host")));
    let Quick::Open {
        inner,
        title,
        mode,
        conn,
    } = quick_plan(&c, "root@10.0.0.5:2222")
    else {
        panic!("no session")
    };
    assert!(
        inner.contains("root@10.0.0.5") && inner.contains("2222"),
        "{inner}"
    );
    assert_eq!((title.as_str(), mode), ("SSH root@10.0.0.5", "embedded"));
    assert_eq!(
        conn.get("label"),
        Some(&Value::Str("root@10.0.0.5".to_owned()))
    );
    assert_eq!(conn.get("port"), Some(&Value::Int(2222)));

    let (cmd, env) = reopen_plan(
        &c,
        &entry("{host: h, user: u, remote_locale: C.UTF-8}"),
        None,
    )
    .expect("ssh reopens");
    assert!(cmd.contains("u@h") && env.len() == 2, "{cmd} {env:?}");
    assert_eq!(reopen_plan(&c, &entry("{protocol: telnet}"), None), None);
    let sealed = entry("{host: h, user: u, password: 'enc:v1:AAAA'}");
    assert!(reopen_plan(&c, &sealed, None).is_none_or(|(_, env)| env.is_empty()));
    // Only a configured vault asks; a plain entry and a telnet entry never do.
    let vaulted = cfg("vault: {salt: abc, check: def}\n");
    assert!(reopen_locked(&vaulted, &sealed, None));
    assert!(!reopen_locked(&c, &sealed, None));
    assert!(!reopen_locked(
        &vaulted,
        &entry("{host: h, password: p}"),
        None
    ));
    let telnet = entry("{protocol: telnet, host: h, password: 'enc:v1:AAAA'}");
    assert!(!reopen_locked(&vaulted, &telnet, None));
}

/// Quick connect opens with the entry's effective environment, including its folder's.
#[test]
fn quick_connect_folder_environment() {
    let c = cfg(
        "group_environments: {Prod: production}\nconnections: [{label: web, host: w, group: Prod}, {label: db, host: d, group: Prod, environment: test}]\n",
    );
    assert_eq!(
        quick_plan(&c, "web"),
        Quick::Entry(entry(
            "{label: web, host: w, group: Prod, environment: production}"
        ))
    );
    assert_eq!(
        quick_plan(&c, "db"),
        Quick::Entry(entry(
            "{label: db, host: d, group: Prod, environment: test}"
        ))
    );
}

/// An entry using a named credential whose password is sealed: the tab gets the credential's
/// password (it failed with "Cannot decrypt the saved password" while the vault was unlocked).
#[test]
#[cfg(not(any(windows, target_os = "macos")))] // SSHPASS; Windows and macOS use askpass
fn a_sealed_credential_password_reaches_the_tab() {
    let (_, key) =
        termigator_core::vault::create_vault_with_salt("m", &[1; 16], &[2; 12], (1 << 10, 8, 1))
            .expect("vault");
    let cred = entry("{name: ops, user: root, password: pc}");
    let token = termigator_core::vault::seal_entry(&key, "pc", &cred).expect("seal");
    let c = cfg(&format!(
        "credentials:\n- {{name: ops, user: root, password: '{token}'}}\n"
    ));
    let ssh = entry("{label: web, host: h, user: old, credential: ops}");
    let (inner, _, env, ..) = open(connection_plan(
        &c,
        &ssh,
        Some(&key),
        None,
        StartSizes::default(),
    ));
    assert!(inner.contains("root@h"), "{inner}");
    // Revealed: the askpass helper gets it (a sealed one would have stopped the plan).
    assert!(
        env.iter().any(|(k, _)| k == "SSH_ASKPASS") && env.iter().all(|(_, v)| v.expose() != b"pc"),
        "{env:?}"
    );
}

// ---- Rust↔QML field contract of the panel plans (audit 2 D-4) --------------------------------

fn embedded_settings() -> EmbeddedRdp {
    EmbeddedRdp {
        server: "h.example".to_owned(),
        port: 3389,
        user: "u".to_owned(),
        domain: String::new(),
        fixed_size: None,
        clipboard: None,
        sound: false,
        microphone: false,
        gateway: String::new(),
        gateway_user: String::new(),
        gateway_domain: String::new(),
    }
}

fn rdp_plan() -> Plan {
    Plan::Rdp {
        title: "h.example".to_owned(),
        settings: embedded_settings(),
        password: Some(Secret::new(b"p".to_vec())),
    }
}

/// A `Plan::Open` with every field set, so a key `plan_json` forgets shows up in the contract.
fn open_plan() -> Plan {
    Plan::Open {
        inner: "ssh u@h.example".to_owned(),
        title: "h.example".to_owned(),
        mode: TERMINAL_EMBEDDED,
        error: "cannot start".to_owned(),
        env: vec![("KEY".to_owned(), Secret::new(b"v".to_vec()))],
        notice: Some("a notice".to_owned()),
        conn: true,
        distro: true,
    }
}

/// The locked [`Stop`]: the plan that asks for the vault's master password first.
fn stop_plan() -> Plan {
    Plan::Stop(Stop {
        text: "unlock the vault".to_owned(),
        locked: true,
    })
}

/// `quick_json` for the three shapes `PanesController::quick_plan` (panes_qobj.rs) hands QML: a
/// saved entry, an error, and an unsaved SSH session.
fn quick_variants() -> (J, J, J) {
    let entry_plan = quick_json(&Quick::Entry(entry("{label: web, host: h.example}")));
    let error_plan = quick_json(&Quick::Error("Invalid target.".to_owned()));
    let open_plan = quick_json(&Quick::Open {
        inner: "ssh u@h.example".to_owned(),
        title: "SSH u@h.example".to_owned(),
        mode: TERMINAL_EMBEDDED,
        conn: entry("{label: u@h.example, host: h.example}"),
    });
    (entry_plan, error_plan, open_plan)
}

/// The two [`RestoreSource`] shapes `restore_json` hands QML: an inner command and a connection.
fn restore_variants() -> (J, J) {
    let tabs = vec![
        RestoreTab {
            tab: 1,
            pane: 1,
            title: "shell".to_owned(),
            source: RestoreSource::Inner("bash --norc".to_owned()),
            detached: false,
            workload: None,
        },
        RestoreTab {
            tab: 2,
            pane: 1,
            title: "web".to_owned(),
            source: RestoreSource::Connection {
                entry: entry("{label: web, host: h.example}"),
                matched: Some(0),
            },
            detached: true,
            workload: Some(entry("{name: web, runtime: docker, id: web}")),
        },
    ];
    let J::Array(list) = restore_json(&tabs) else {
        panic!("restore_json returns a list")
    };
    let mut list = list.into_iter();
    (
        list.next().expect("the inner tab"),
        list.next().expect("the connection tab"),
    )
}

/// The keys `PanesController::reopen_plan` (panes_qobj.rs) hands QML (`{}` when it drops a tab).
fn reopen_keys() -> BTreeSet<String> {
    let json = reopen_json(
        "ssh u@h",
        &[("A".to_owned(), Secret::new(b"b".to_vec()))],
        true,
    );
    crate::qml_contract::object_keys(&with_ssh_user(json, Some("u".to_owned())))
}

/// The keys `PanesController::local_shell` (panes_qobj.rs) hands QML.
fn local_shell_keys() -> BTreeSet<String> {
    let c = cfg("{}");
    let (inner, title, mode) = local_shell(&c, "/bin/bash", "/bin/bash", &|_| None, &[]);
    crate::qml_contract::object_keys(&local_shell_json(&inner, &title, mode))
}

/// The field half of the plan contract (audit 2 D-4, audit 3 N-2): every `<var>.<field>` a QML
/// consumer of a plan reads is a key the Rust producer sends **in the variant `var` is at that
/// point** — each guard (its condition and the block it guards) against the variant it
/// dispatches to, and what follows the guards against `Open`. The union of the variants is too
/// weak: `title` is in `Open` and in `Rdp`, so renaming it in `Open` alone left this test green
/// and `openConnection` read `undefined`. Every JSON shape comes from the builder production
/// calls (`plan_json`, `quick_json`, `reopen_json`, `local_shell_json`, `restore_json`).
#[test]
fn qml_plan_consumers_read_only_produced_fields() {
    use crate::qml_contract::{
        after_guards, fields_read, function_body, if_block, object_keys, qml,
    };

    let union =
        |variants: &[J]| -> BTreeSet<String> { variants.iter().flat_map(object_keys).collect() };
    // The fields `body` reads from `var` are all keys of `produced`, and it reads at least one:
    // an empty read set would let a broken parser pass every other assertion.
    let check = |what: &str, body: &str, var: &str, produced: &BTreeSet<String>| {
        let read = fields_read(body, var);
        assert!(
            !read.is_empty(),
            "{what} reads no `{var}.<field>`: the parser or the QML changed"
        );
        let missing: Vec<&String> = read.difference(produced).collect();
        assert!(
            missing.is_empty(),
            "{what} reads {missing:?} from `{var}`, which the Rust plan does not send for that \
             variant (keys: {produced:?})"
        );
    };
    // One guard of an opener: its condition (the discriminator, itself a key of the variant it
    // selects) and the block it guards read only that variant's fields.
    let guard = |what: &str, function: &str, condition: &str, produced: &BTreeSet<String>| {
        let text = format!("{condition}\n{}\n", if_block(function, condition));
        check(what, &text, "p", produced);
    };

    let panes = qml("panes/PanesArea.qml");
    // Opening a connection, quick connect and local shells live in PaneOpen.qml (stage D6).
    let opener = qml("panes/PaneOpen.qml");

    // The shapes `plan_json` hands QML.
    let files = object_keys(&plan_json(&Plan::Files, false));
    let stop = object_keys(&plan_json(&stop_plan(), false));
    let mut open = object_keys(&with_ssh_user(
        plan_json(&open_plan(), false),
        Some("u".to_owned()),
    ));
    open.insert("viewer".to_owned()); // `connection_plan` adds it for hosts opened side by side
    let rdp_json = plan_json(&rdp_plan(), false);
    let rdp = object_keys(&rdp_json);

    // openConnection: the guards dispatch to `Files`, the unlocked and the locked `Stop`, and
    // `Rdp`; what runs after the last guard is the `Open` path.
    let open_connection = function_body(
        &opener,
        "function openConnection(entryJson, workload, addTerminal)",
    );
    for (condition, produced) in [
        ("p.files", &files),
        ("p.locked && area.unlockVault", &stop),
        ("p.stop !== undefined", &stop),
        ("p.rdp", &rdp),
    ] {
        guard(
            &format!("qml/panes/PaneOpen.qml: openConnection() guard `if ({condition})`"),
            open_connection,
            condition,
            produced,
        );
    }
    check(
        "qml/panes/PaneOpen.qml: openConnection() after the guards",
        after_guards(open_connection),
        "p",
        &open,
    );

    // quickConnect: a saved entry, an error, then the unsaved SSH session's `Open` plan.
    let (quick_entry, quick_error, quick_open) = quick_variants();
    let quick = function_body(&opener, "function quickConnect(text)");
    guard(
        "qml/panes/PaneOpen.qml: quickConnect() guard `if (p.entry)`",
        quick,
        "p.entry",
        &object_keys(&quick_entry),
    );
    // `if (p.error)` guards one statement (no block): only the discriminator is read by name.
    check(
        "qml/panes/PaneOpen.qml: quickConnect() guard `if (p.error)`",
        "p.error",
        "p",
        &object_keys(&quick_error),
    );
    check(
        "qml/panes/PaneOpen.qml: quickConnect() after the guards",
        after_guards(quick),
        "p",
        &object_keys(&quick_open),
    );

    let local = local_shell_keys();
    for (name, signature) in [
        ("newLocalShell", "function newLocalShell(shellPath)"),
        ("newShellIn", "function newShellIn(windowId)"),
    ] {
        let body = function_body(&opener, signature);
        check(
            &format!("qml/panes/PaneOpen.qml: {name}()"),
            body,
            "s",
            &local,
        );
    }

    // restoreFrom: `r.inner === undefined` selects the `Connection` variant, so that branch is
    // checked against it and everything outside it against `Inner` (the `props` initialiser runs
    // for both and reads `r.inner` only as the discriminator).
    let restore = function_body(&panes, "function restoreFrom(list, from, skip)");
    let (restore_inner, restore_connection) = restore_variants();
    let connection_branch = if_block(restore, "r.inner === undefined");
    check(
        "qml/panes/PanesArea.qml: restoreFrom() `Connection` branch",
        connection_branch,
        "r",
        &object_keys(&restore_connection),
    );
    check(
        "qml/panes/PanesArea.qml: restoreFrom() discriminator `r.inner`",
        "r.inner",
        "r",
        &union(&[restore_inner.clone(), restore_connection.clone()]),
    );
    let inner_path = restore.replacen(connection_branch, "", 1);
    check(
        "qml/panes/PanesArea.qml: restoreFrom() outside the `Connection` branch",
        &inner_path,
        "r",
        &object_keys(&restore_inner),
    );
    // The reopened connection `p` (`reopen_json`) inside that branch.
    check(
        "qml/panes/PanesArea.qml: restoreFrom() reopen plan `p`",
        restore,
        "p",
        &reopen_keys(),
    );

    // The RDP plan is consumed in `RdpHost.openTab`; `plan.rdp` it hands untouched to
    // `RdpSession.connectTo` (rdp_native.h), so no QML field name of the settings is checked here.
    let rdp = object_keys(&plan_json(&rdp_plan(), false));
    let rdp_host = qml("rdp/RdpHost.qml");
    let open_tab = function_body(&rdp_host, "function openTab(plan, entryJson)");
    check("qml/rdp/RdpHost.qml: openTab()", open_tab, "plan", &rdp);
}

/// The field half of the snapshot contract (audit 2 D-4): every key of the `records` object
/// `PanesArea.shutdown()` builds is a key `parse_records` (plans.rs) reads, and the reader
/// takes no key the snapshot has no place for. A renamed key would restore a tab with an empty
/// title / no connection instead of failing anywhere.
#[test]
fn qml_panes_snapshot_records_keys_are_parsed_by_parse_records() {
    use crate::qml_contract::{function_body, literal_keys, qml, quoted_after};

    let source = qml("panes/PanesArea.qml");
    let sent = literal_keys(function_body(&source, "function shutdown()"));

    let rust = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/panes_qobj/plans.rs"),
    )
    .expect("src/panes_qobj/plans.rs");
    let read = quoted_after(
        function_body(&rust, "pub fn parse_records(invokable: &str, json: &str)"),
        // `v\n    .get("conn")` is split across lines.
        &[".get(\"", "text(v, \""],
    );

    assert!(!sent.is_empty() && !read.is_empty(), "no keys parsed");
    let missing: Vec<&String> = sent.difference(&read).collect();
    let extra: Vec<&String> = read.difference(&sent).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "panes snapshot: `shutdown()` sends {missing:?}, which `parse_records` does not read, \
         and it reads {extra:?}, which the snapshot does not send — rename one side \
         (sent: {sent:?}, read: {read:?})"
    );
}

// ---- logging a tab in again (reconnect, R, duplicate) ------------------------------------------

fn vault_key(master: &str) -> Secret {
    termigator_core::vault::create_vault_with_salt(master, &[1; 16], &[2; 12], (1 << 10, 8, 1))
        .expect("vault")
        .1
}

/// `yaml` (a flow map) with `password` sealed for it.
fn sealed(yaml: &str, password: &str, key: &Secret) -> Value {
    let mut e = entry(yaml);
    let token = termigator_core::vault::seal_entry(key, password, &e).expect("seal");
    set(&mut e, "password", Value::Str(token));
    e
}

fn config(connections: Vec<Value>) -> Value {
    let mut c = cfg("vault: {salt: abc, check: def}\n");
    set(&mut c, "connections", Value::Seq(connections));
    c
}

fn set(map: &mut Value, key: &str, value: Value) {
    let Value::Map(pairs) = map else { panic!() };
    pairs.retain(|(k, _)| *k != Value::Str(key.to_owned()));
    pairs.push((Value::Str(key.to_owned()), value));
}

fn login(cfg: &Value, conn: &Value, key: Option<&Secret>) -> Result<TabLogin, Stop> {
    tab_login(cfg, conn, key, StartSizes::default())
}

fn names(l: &TabLogin) -> Vec<&str> {
    l.env.iter().map(|(k, _)| k.as_str()).collect()
}

const WEB: &str = "{label: web, host: h, user: u}";

#[test]
fn tab_login_after_a_new_master_opens_the_current_entry() {
    let (old, new) = (vault_key("old"), vault_key("new"));
    let tab = sealed(WEB, "pw", &old);
    let c = config(vec![sealed(WEB, "pw", &new)]);
    let l = login(&c, &tab, Some(&new)).expect("the tab logs in with the entry's password");
    assert!(names(&l).contains(&"SSH_ASKPASS"), "{:?}", names(&l));
    assert_eq!(l.inner, None, "an SSH tab keeps its command");
}

#[test]
fn tab_login_never_takes_the_password_of_another_target() {
    let key = vault_key("m");
    let tab = entry(WEB);
    let c = config(vec![
        sealed("{label: web, host: other, user: u}", "pw", &key),
        sealed("{label: elsewhere, host: h, user: u}", "pw", &key),
    ]);
    let l = login(&c, &tab, Some(&key)).expect("nothing to decrypt");
    assert!(l.env.is_empty(), "{:?}", names(&l));
}

/// One private address behind two jump hosts is two machines, also once the tab's own entry is gone.
#[test]
fn tab_login_never_takes_the_password_of_the_same_address_behind_another_jump_host() {
    let _open = crate::VAULT_STAYS_OPEN.read();
    let key = vault_key("m");
    let via =
        |jump: &str| format!("{{label: router, host: 10.0.0.1, user: u, proxy_jump: {jump}}}");
    let tab = entry(&via("b"));
    let both = config(vec![
        sealed(&via("a"), "pw-a", &key),
        sealed(&via("b"), "pw-b", &key),
    ]);
    let l = login(&both, &tab, Some(&key)).expect("login");
    assert_eq!(
        answer(&l, "u@10.0.0.1's password: ").as_deref(),
        Some("pw-b\n")
    );
    let other = config(vec![sealed(&via("a"), "pw-a", &key)]);
    let l = login(&other, &tab, Some(&key)).expect("nothing to decrypt");
    assert!(l.env.is_empty(), "{:?}", names(&l));
}

/// The same behind two SSH gateways (RDP, VNC).
#[test]
fn tab_login_never_takes_the_password_of_the_same_address_behind_another_gateway() {
    let key = vault_key("m");
    let via = |gw: &str| {
        format!("{{label: pc, protocol: vnc, host: 10.0.0.1, user: u, ssh_gateway: {gw}}}")
    };
    let c = config(vec![
        sealed(&via("a"), "pw-a", &key),
        sealed(&via("b"), "pw-b", &key),
    ]);
    let got = termigator_core::credentials::reveal_current(&c, &entry(&via("b")), Some(&key))
        .expect("reveal");
    assert_eq!(got.get("password"), Some(&Value::Str("pw-b".to_owned())));
}

/// "Open terminal here" with a password typed into Files: the entry has none saved.
#[test]
fn tab_login_keeps_a_typed_password_when_none_is_saved() {
    let _open = crate::VAULT_STAYS_OPEN.read();
    let tab = entry("{label: web, host: h, user: u, password: typed}");
    let c = config(vec![entry(WEB)]);
    let l = login(&c, &tab, None).expect("login");
    assert_eq!(answer(&l, "u@h's password: ").as_deref(), Some("typed\n"));
}

/// The tab's command still goes through its jump host: the helper must answer the target only.
#[test]
fn tab_login_keeps_the_jump_host_of_the_tab() {
    let _open = crate::VAULT_STAYS_OPEN.read();
    let key = vault_key("m");
    let tab = entry("{label: web, host: h, user: u, proxy_jump: jump}");
    let c = config(vec![sealed(
        "{label: web, host: h, user: u, proxy_jump: jump}",
        "pw",
        &key,
    )]);
    let l = login(&c, &tab, Some(&key)).expect("login");
    assert!(!names(&l).contains(&"SSHPASS"));
    assert_eq!(answer(&l, "u@jump's password: "), None);
    assert_eq!(answer(&l, "u@h's password: ").as_deref(), Some("pw\n"));
}

/// What the askpass helper would answer to `prompt` with the tab's environment.
fn answer(l: &TabLogin, prompt: &str) -> Option<String> {
    use termigator_core::proto::askpass::{CHANNEL_ENV, TOKEN_ENV, fetch};
    let get = |name: &str| {
        let (_, v) = l.env.iter().find(|(k, _)| k == name).expect("askpass env");
        String::from_utf8(v.expose().to_vec()).expect("text")
    };
    fetch(
        std::path::Path::new(&get(CHANNEL_ENV)),
        &get(TOKEN_ENV),
        prompt,
    )
    .expect("the broker answers")
    .map(|b| String::from_utf8(b).expect("text"))
}

/// An RDP tab through a gateway: the command and the passwords come from the same gateway entry.
#[test]
#[cfg(not(any(windows, target_os = "macos")))] // SSHPASS, and mstsc has no SSH gateway
fn tab_login_of_a_gateway_rdp_follows_the_edited_gateway() {
    let key = vault_key("m");
    let rdp = sealed(
        "{label: win, protocol: rdp, host: w, user: a, ssh_gateway: gw}",
        "rpw",
        &key,
    );
    let gw = sealed("{label: gw, host: new-gw, user: g}", "gpw", &key);
    let mut c = config(vec![rdp.clone(), gw]);
    // A client that is there on every machine: only its presence matters.
    set(&mut c, "launch", entry("{rdp_client: /bin/sh}"));
    let l = login(&c, &rdp, Some(&key)).expect("login");
    assert!(
        l.inner.as_deref().is_some_and(|i| i.contains("new-gw")),
        "{:?}",
        l.inner
    );
    let value = |name: &str| {
        let found = l.env.iter().find(|(k, _)| k == name);
        found.map(|(_, v)| String::from_utf8_lossy(v.expose()).into_owned())
    };
    assert_eq!(value("TERMIGATOR_RDP_PW").as_deref(), Some("rpw"));
    assert_eq!(value("SSHPASS").as_deref(), Some("gpw"));
}

fn with_credential(connections: Vec<Value>, cred_yaml: &str) -> Value {
    let mut c = config(connections);
    set(&mut c, "credentials", Value::Seq(vec![entry(cred_yaml)]));
    c
}

/// The credential's user changed while the tab was open: its command still logs in as the old
/// user, so the new user's password must not be released to it.
#[test]
fn tab_login_refuses_when_the_credential_user_changed() {
    let key = vault_key("m");
    let tab = entry("{label: web, host: h, user: old, credential: c1}");
    let c = with_credential(
        vec![entry("{label: web, host: h, user: new, credential: c1}")],
        "{name: c1, user: new, password: plain-new}",
    );
    let stop = login(&c, &tab, Some(&key)).expect_err("another user");
    assert!(
        !stop.locked && stop.text.contains("Open a new connection"),
        "{}",
        stop.text
    );
}

/// A saved copy with no user (an older tab) cannot be proven the same as a credential with one.
#[test]
fn tab_login_refuses_a_credential_tab_whose_user_is_unknown() {
    let tab = entry("{label: web, host: h, credential: c1}");
    let c = with_credential(
        vec![entry("{label: web, host: h, credential: c1}")],
        "{name: c1, user: new, password: pw}",
    );
    assert!(login(&c, &tab, None).is_err());
}

/// Same user, rotated password: still logs in with the new password.
#[test]
fn tab_login_follows_a_rotated_credential_password() {
    let _open = crate::VAULT_STAYS_OPEN.read();
    let tab = entry("{label: web, host: h, user: u, credential: c1}");
    let c = with_credential(
        vec![entry("{label: web, host: h, user: u, credential: c1}")],
        "{name: c1, user: u, password: rotated}",
    );
    let l = login(&c, &tab, None).expect("same user");
    assert_eq!(answer(&l, "u@h's password: ").as_deref(), Some("rotated\n"));
}

/// A raw entry whose `user` copy is stale: the command is built for the credential's user, and
/// that is the user a tab opened or restored from it must remember, not `conn.user`.
#[test]
fn ssh_user_of_the_plan_is_the_credentials_not_the_stale_raw_user() {
    const RAW: &str = "{label: web, host: h, user: stale, credential: c1}";
    let c = with_credential(vec![entry(RAW)], "{name: c1, user: cur, password: pw}");
    let raw = entry(RAW);
    assert_eq!(ssh_user_of_entry(&c, &raw).as_deref(), Some("cur"));
    let (inner, _) = reopen_plan(&c, &raw, None).expect("restored command");
    assert!(
        inner.contains("cur@h") && !inner.contains("stale@"),
        "{inner}"
    );
    let open = connection_plan(&c, &raw, None, None, StartSizes::default());
    assert!(
        matches!(&open, Plan::Open { inner, .. } if inner.contains("cur@h")),
        "{open:?}"
    );
    // Other protocols and favorites have none.
    assert_eq!(
        ssh_user_of_entry(&c, &entry("{host: h, protocol: vnc}")),
        None
    );
    assert_eq!(
        ssh_user_of_entry(&c, &entry("{label: f, command: ls}")),
        None
    );
}

/// With the remembered user the stale raw copy does not matter: same effective user logs in (even
/// with a rotated password), another one is refused before anything is revealed.
#[test]
fn tab_login_compares_the_remembered_user_not_the_raw_copy() {
    let _open = crate::VAULT_STAYS_OPEN.read();
    let tab = entry("{label: web, host: h, user: stale, credential: c1}");
    let same = with_credential(
        vec![tab.clone()],
        "{name: c1, user: cur, password: rotated}",
    );
    let l = tab_login_as(&same, &tab, Some("cur"), None, StartSizes::default())
        .expect("same effective user");
    assert_eq!(
        answer(&l, "cur@h's password: ").as_deref(),
        Some("rotated\n")
    );
    let moved = with_credential(vec![tab.clone()], "{name: c1, user: other, password: pw}");
    assert!(tab_login_as(&moved, &tab, Some("cur"), None, StartSizes::default()).is_err());
    // A raw copy that merely looks like the new user is no proof of the old one.
    let looks = entry("{label: web, host: h, user: other, credential: c1}");
    let moved = with_credential(vec![looks.clone()], "{name: c1, user: other, password: pw}");
    assert!(tab_login_as(&moved, &looks, Some("cur"), None, StartSizes::default()).is_err());
}

#[test]
fn tab_login_says_locked() {
    let key = vault_key("m");
    let tab = sealed(WEB, "pw", &key);
    let c = config(vec![tab.clone()]);
    assert!(login(&c, &tab, None).is_err_and(|s| s.locked));
    // Nothing sealed: nothing to unlock.
    assert!(login(&c, &entry("{label: x, host: x}"), None).is_ok_and(|l| l.env.is_empty()));
}

#[cfg(target_os = "linux")]
#[test]
fn tab_login_returns_the_gateway_error_instead_of_an_empty_rdp_command() {
    let c = cfg("launch: {rdp_client: /bin/sh}");
    let tab = entry("{protocol: rdp, host: desk.invalid, user: a, ssh_gateway: absent}");
    assert_eq!(
        login(&c, &tab, None),
        Err(Stop {
            text: "SSH gateway 'absent' is not a saved SSH entry.".to_owned(),
            locked: false,
        })
    );
}

#[test]
fn quick_connect_requires_a_choice_between_two_entries_with_the_same_label() {
    let c = cfg("connections: [{label: web, host: a.invalid}, {label: WEB, host: b.invalid}]");
    let Quick::Error(text) = quick_plan(&c, "web") else {
        panic!("ambiguous label resolved to a single host");
    };
    assert!(
        text.starts_with("Several saved entries are named web. Use one of: "),
        "{text}"
    );
    assert!(text.contains("web") && text.contains("WEB"), "{text}");
}
