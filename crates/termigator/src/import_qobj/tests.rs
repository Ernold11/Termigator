use super::*;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use termigator_core::config::doc;
use termigator_core::vault;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("termigator-u10-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

fn cfg(yaml: &str) -> Value {
    doc::load(yaml).expect("yaml")
}

fn hosts(c: &Value) -> Vec<String> {
    seq(c, "connections")
        .iter()
        .map(|e| {
            e.get("host")
                .map(termigator_core::config::model::value_str)
                .unwrap_or_default()
        })
        .collect()
}

#[test]
fn ssh_config_merges_and_reports_duplicates() {
    let dir = scratch("sshcfg");
    let file = dir.join("config");
    fs::write(
        &file,
        "Host web\n  HostName 10.0.0.1\n  User bob\nHost db\n  HostName 10.0.0.2\n  User bob\n",
    )
    .expect("write");
    let mut c = cfg("connections:\n- {label: x, host: 10.0.0.1, user: bob}\n");
    let out = ssh_config(&mut c, &file, &dir, "me");
    assert!(out.changed && !out.warn, "{}", out.text);
    assert!(
        out.text.starts_with("Imported 1 host(s) from "),
        "{}",
        out.text
    );
    assert!(out.text.contains("(1 duplicate(s) skipped)."));
    assert_eq!(hosts(&c), ["10.0.0.1", "10.0.0.2"]);
    // A second run adds nothing and leaves the config alone.
    let again = ssh_config(&mut c, &file, &dir, "me");
    assert!(!again.changed);
    assert!(again.text.starts_with("Nothing to import — all 2 host(s)"));
    let missing = ssh_config(&mut c, &dir.join("nope"), &dir, "me");
    assert!(missing.warn && missing.text.starts_with("Could not read:"));
}

#[test]
fn ssh_config_drops_commands_only_from_foreign_files() {
    let dir = scratch("sshcmd");
    let text = "Host web\n  HostName 10.0.0.1\n  User bob\n  ProxyCommand nc %h %p\n  Ciphers aes256-gcm@openssh.com\n";
    let extra = |c: &Value| format!("{:?}", seq(c, "connections")[0].get("extra_ssh_args"));
    // Someone else's file: the command is not imported and the user is warned.
    let foreign = dir.join("shared_config");
    fs::write(&foreign, text).expect("write");
    let mut c = cfg("connections: []\n");
    let out = ssh_config(&mut c, &foreign, &dir, "me");
    assert!(out.changed && out.warn, "{}", out.text);
    assert!(out.text.contains("web: ProxyCommand"), "{}", out.text);
    assert!(!extra(&c).contains("ProxyCommand") && extra(&c).contains("Ciphers"));
    // The user's own ~/.ssh/config: ssh runs it anyway, so it stays.
    fs::create_dir_all(dir.join(".ssh")).expect("mkdir");
    let own = dir.join(".ssh").join("config");
    fs::write(&own, text).expect("write");
    let mut c = cfg("connections: []\n");
    let out = ssh_config(&mut c, &own, &dir, "me");
    assert!(out.changed && !out.warn, "{}", out.text);
    assert!(extra(&c).contains("ProxyCommand"));
}

#[test]
fn putty_sessions_dir_and_empty_source() {
    let dir = scratch("putty");
    fs::write(
        dir.join("Web%20Box"),
        "HostName=10.0.0.9\nProtocol=ssh\nPortNumber=22\n",
    )
    .expect("write");
    let mut c = cfg("window: {}\n");
    let out = putty(&mut c, &dir, "me", false);
    assert!(out.changed, "{}", out.text);
    assert!(out.text.contains("got “me”"));
    assert_eq!(hosts(&c), ["10.0.0.9"]);
    // The terminal default is filled in by the config merge.
    assert!(seq(&c, "connections")[0].get("terminal").is_some());
    let none = putty(&mut c, &dir.join("missing.reg"), "me", false);
    assert!(!none.changed && none.text.starts_with("No SSH sessions found."));
}

#[test]
fn remmina_profiles_and_skipped_protocols() {
    let dir = scratch("remmina");
    fs::write(
        dir.join("a.remmina"),
        "[remmina]\nname=box\nprotocol=SSH\nserver=10.0.0.3\nusername=u\n",
    )
    .expect("write");
    fs::write(
        dir.join("b.remmina"),
        "[remmina]\nname=x\nprotocol=SPICE\nserver=10.0.0.4\n",
    )
    .expect("write");
    let mut c = cfg("window: {}\n");
    let out = remmina(&mut c, std::slice::from_ref(&dir), &dir, false);
    assert!(out.changed, "{}", out.text);
    assert!(
        out.text.contains("Not supported: 1× SPICE."),
        "{}",
        out.text
    );
    assert_eq!(hosts(&c), ["10.0.0.3"]);
    let empty = scratch("remmina-empty");
    let none = remmina(&mut c, &[empty], &dir, false);
    assert!(!none.changed && none.text.starts_with("No SSH, SFTP, RDP or VNC profiles"));
}

#[test]
fn moba_unreadable_and_no_bookmarks() {
    let dir = scratch("moba");
    let mut c = cfg("window: {}\n");
    let gone = moba(&mut c, &dir.join("nope.ini"), "me");
    assert!(gone.warn && gone.text.starts_with("Could not read file:"));
    let file = dir.join("s.ini");
    fs::write(&file, "[Bookmarks]\nSubRep=\nImgNum=42\n").expect("write");
    let empty = moba(&mut c, &file, "me");
    assert!(!empty.changed && empty.text.starts_with("No SSH, RDP or VNC bookmarks"));
}

#[test]
fn moba_text_names_sessions_with_a_guessed_credential_user() {
    let dir = scratch("moba-cred");
    let file = dir.join("s.mxtsessions");
    let mut text = String::from("[Bookmarks]\n");
    for i in 0..12 {
        text.push_str(&format!("S{i:02}=#109#0%h{i}.example%22%[cred]%\n"));
    }
    text.push_str("Plain=#109#0%plain.example%22%alice%\n");
    fs::write(&file, text).expect("write");
    let mut c = cfg("window: {}\n");
    let out = moba(&mut c, &file, "me");
    assert!(out.changed, "{}", out.text);
    let para = "These sessions use a MobaXterm saved credential, so their user is not known: \
S00, S01, S02, S03, S04, S05, S06, S07, S08, S09, and 2 more. Check the user in each before connecting.";
    assert!(out.text.contains(para), "{}", out.text);
    assert!(!out.text.contains("Plain"), "{}", out.text);
    let cred = out.text.find("saved credential").expect("credential note");
    let review = out
        .text
        .find("Review imported entries")
        .expect("review note");
    assert!(cred < review);
    let again = moba(&mut c, &file, "me");
    assert!(
        !again.changed && !again.text.contains("saved credential"),
        "{}",
        again.text
    );
}

#[test]
fn moba_imports_an_ssh_bookmark() {
    let dir = scratch("moba-ssh");
    let file = dir.join("s.mxtsessions");
    fs::write(
            &file,
            "[Bookmarks]\nSubRep=\nImgNum=42\nweb=#109#0%10.0.0.5%22%admin%%-1%-1%%%%%0%0%0%%%-1%0%0%0%%1080%%0%0%1#MobaFont%10%0%0%-1%15%236,236,236%30,30,30%180,180,192%0%-1%0%%xterm%-1%-1%_Std_Colors_0_%80%24%0%1%-1%<none>%%0%0%-1#0# #-1\n",
        )
        .expect("write");
    let mut c = cfg("window: {}\n");
    let out = moba(&mut c, &file, "me");
    assert!(out.changed, "{}", out.text);
    assert_eq!(hosts(&c), ["10.0.0.5"]);
    assert!(
        out.text
            .starts_with("Imported 1 new connection(s) from MobaXterm.")
    );
}

#[test]
#[cfg(unix)] // Unix modes (0600)
fn ssh_export_writes_private_file_with_include_hint() {
    let dir = scratch("export");
    let c = cfg(
        "connections:\n- {label: web, host: h1, user: u}\n- {label: rd, protocol: rdp, host: h2}\n",
    );
    let target = dir.join("hosts.conf");
    fs::write(&target, "old").expect("write");
    fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).expect("chmod");
    let now = Stamp {
        year: 2024,
        month: 5,
        day: 6,
        hour: 7,
        minute: 8,
    };
    let out = ssh_export(&c, &target, &dir, now);
    assert!(!out.warn, "{}", out.text);
    assert!(
        out.text
            .contains("(1 RDP / VNC / Telnet / serial entry skipped).")
    );
    assert!(out.text.contains("    Include ~/hosts.conf\n"));
    let text = fs::read_to_string(&target).expect("read");
    assert!(text.contains("Host web") && text.contains("2024-05-06 07:08"));
    assert_eq!(
        fs::metadata(&target).expect("meta").permissions().mode() & 0o777,
        0o600
    );
    let none = ssh_export(&cfg("connections: []\n"), &target, &dir, now);
    assert_eq!(none.text, "There are no SSH entries to export.");
    assert_eq!(file_stamp(now), "20240506-0708");
}

#[test]
#[cfg(unix)] // Unix modes (0600)
fn backup_has_both_files_readme_and_mode_0600() {
    let dir = scratch("backup");
    let paths = Paths {
        repo_root: dir.clone(),
        config_dir: dir.clone(),
        config_path: dir.join("config.yaml"),
        session_path: dir.join("session.yaml"),
        config_example_path: dir.join("c.example"),
        session_example_path: dir.join("s.example"),
    };
    fs::write(&paths.config_path, "window: {}\n").expect("write");
    let target = dir.join("termigator-settings-x.zip");
    let out = backup_zip(&paths, &target);
    // session.yaml is absent (no connections yet): an empty list goes into the zip.
    assert_eq!(
        out.text,
        format!(
            "Backup saved: config.yaml, session.yaml, README.txt → {}",
            target.display()
        )
    );
    // A missing config.yaml is an error, not a smaller zip.
    fs::remove_file(&paths.config_path).expect("rm");
    let none = backup_zip(&paths, &target);
    assert!(
        none.warn && none.text.contains("config.yaml"),
        "{}",
        none.text
    );
    fs::write(&paths.config_path, "window: {}\n").expect("write");
    assert_eq!(
        fs::metadata(&target).expect("meta").permissions().mode() & 0o777,
        0o600
    );
    // Deflated entries keep their names in clear in the zip's directory.
    let raw = fs::read(&target).expect("read zip");
    assert!(raw.starts_with(b"PK"));
    assert!(raw.windows(10).any(|w| w == b"README.txt"));
    assert!(raw.windows(12).any(|w| w == b"session.yaml"));
    let bad = backup_zip(&paths, &dir.join("no/such/dir/x.zip"));
    assert!(bad.warn && bad.text.starts_with("Could not write the backup:"));
}

#[test]
fn plaintext_passwords_count_connections_and_credentials() {
    let c = cfg(
        "connections:\n- {label: a, host: h, password: pw}\n- {label: b, host: h}\n\
             credentials:\n- {name: n, password: x}\n",
    );
    assert_eq!(plain_passwords(&c), 2);
}

#[test]
fn a_partial_ssh_config_import_names_the_unreadable_include_and_match() {
    let dir = scratch("partial-ssh");
    let file = dir.join("config");
    let bad = dir.join("broken.conf");
    fs::File::create(&bad)
        .expect("oversized include")
        .set_len(termigator_core::import::putty::MAX_FILE_BYTES + 1)
        .expect("sparse oversized file");
    fs::write(
        &file,
        format!(
            "Include \"{}\"\nHost ok\n  HostName ok.invalid\n  User guest\nMatch host ok\n  Port 2222\n",
            bad.display()
        ),
    )
    .expect("SSH fixture");
    let mut c = cfg("{}");
    let out = ssh_config(&mut c, &file, &dir, "guest");
    assert!(out.changed && !out.warn, "{}", out.text);
    assert_eq!(hosts(&c), ["ok.invalid"]);
    assert!(
        out.text.contains("1 Match block(s) were not evaluated"),
        "{}",
        out.text
    );
    assert!(
        // An Include is read with forward slashes, on Windows too.
        out.text
            .replace('\\', "/")
            .contains(&format!("Could not read: {}", bad.display()).replace('\\', "/")),
        "{}",
        out.text
    );
    assert_ne!(
        seq(&c, "connections")[0].get("port"),
        Some(&Value::Int(2222))
    );
    fs::remove_dir_all(&dir).expect("remove fixture files");
}

#[test]
fn an_export_failure_is_a_warning_and_a_mixed_export_excludes_non_ssh() {
    let dir = scratch("mixed-export");
    let c =
        cfg("connections: [{host: ok.invalid, user: guest}, {host: other.invalid, protocol: vnc}]");
    let now = Stamp {
        year: 2026,
        month: 1,
        day: 1,
        hour: 0,
        minute: 0,
    };
    let failed = ssh_export(&c, &dir.join("absent/ssh.conf"), &dir, now);
    assert!(!failed.changed && failed.warn && failed.text.starts_with("Could not write the file:"));
    let file = dir.join("ssh.conf");
    let saved = ssh_export(&c, &file, &dir, now);
    assert!(
        !saved.warn
            && saved
                .text
                .contains("(1 RDP / VNC / Telnet / serial entry skipped).")
    );
    let actual = fs::read_to_string(file).expect("partial export");
    assert!(
        actual.contains("HostName ok.invalid") && !actual.contains("other.invalid"),
        "{actual}"
    );
    fs::remove_dir_all(&dir).expect("remove fixture files");
}

#[test]
fn restoring_an_old_config_only_backup_keeps_the_current_session() {
    let dir = scratch("old-backup");
    let paths = Paths {
        repo_root: dir.clone(),
        config_dir: dir.clone(),
        config_path: dir.join("config.yaml"),
        session_path: dir.join("session.yaml"),
        config_example_path: dir.join("c.example"),
        session_example_path: dir.join("s.example"),
    };
    fs::write(&paths.config_path, "window: {width: 1000}\n").expect("old config");
    fs::write(&paths.session_path, "- {host: current.invalid}\n").expect("current sessions");
    let zip = dir.join("old.zip");
    let legacy = b"window: {width: 800}\n";
    build_backup_zip(&zip, &[("config.yaml", legacy.to_vec())], "legacy backup")
        .expect("fixture backup");
    let result = restore_zip(&paths, &zip);
    assert!(result.changed && !result.warn, "{}", result.text);
    assert!(
        result
            .text
            .contains("the zip has no session.yaml: connections unchanged")
    );
    assert_eq!(
        fs::read(&paths.config_path).expect("restored config"),
        legacy
    );
    assert_eq!(
        fs::read_to_string(&paths.session_path).expect("untouched session"),
        "- {host: current.invalid}\n"
    );
    fs::remove_dir_all(&dir).expect("remove fixture files");
}

/// Agent and X11 forwarding from a file the user picked are turned off and named; the user's own
/// sessions keep them.
#[test]
fn picked_putty_and_remmina_files_lose_forwarding_own_ones_keep_it() {
    let dir = scratch("forwards");
    fs::write(
        dir.join("Box"),
        "HostName=10.0.0.9\nProtocol=ssh\nAgentFwd=1\nX11Forward=1\n",
    )
    .expect("write");
    let reg = dir.join("shared.reg");
    fs::write(
        &reg,
        "Windows Registry Editor Version 5.00\r\n\r\n\
         [HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\Box]\r\n\
         \"HostName\"=\"10.0.0.8\"\r\n\"AgentFwd\"=dword:00000001\r\n",
    )
    .expect("write");
    let remmina_dir = dir.join("remmina");
    fs::create_dir_all(&remmina_dir).expect("dir");
    let profile = remmina_dir.join("a.remmina");
    fs::write(
        &profile,
        "[remmina]\nname=r\nprotocol=SSH\nserver=10.0.0.3\nssh_forward_x11=1\n",
    )
    .expect("write");
    let flag = |c: &Value, key: &str| seq(c, "connections")[0].get(key) == Some(&Value::Bool(true));

    let mut c = cfg("connections: []\n");
    let out = putty(&mut c, &reg, "me", true);
    assert!(out.changed && out.warn, "{}", out.text);
    assert!(out.text.contains("Box: ForwardAgent"), "{}", out.text);
    assert!(!flag(&c, "forward_agent"));

    let mut c = cfg("connections: []\n");
    let out = remmina(&mut c, std::slice::from_ref(&profile), &dir, true);
    assert!(out.changed && out.warn, "{}", out.text);
    assert!(out.text.contains("r: ForwardX11"), "{}", out.text);
    assert!(!flag(&c, "x11_forwarding"));

    let mut c = cfg("connections: []\n");
    let out = putty(&mut c, &dir, "me", false);
    assert!(out.changed && !out.warn, "{}", out.text);
    assert!(flag(&c, "forward_agent") && flag(&c, "x11_forwarding"));

    let mut c = cfg("connections: []\n");
    let out = remmina(&mut c, std::slice::from_ref(&remmina_dir), &dir, false);
    assert!(out.changed && !out.warn, "{}", out.text);
    assert!(flag(&c, "x11_forwarding"));
    fs::remove_dir_all(&dir).expect("remove fixture files");
}

/// A restored backup brings its own vault: the old key must not seal anything afterwards.
/// One test: the key is process-wide.
#[test]
fn a_restore_that_changed_files_locks_the_vault() {
    let _alone = crate::VAULT_STAYS_OPEN.write();
    let dir = scratch("restore-lock");
    let paths = Paths {
        repo_root: dir.clone(),
        config_dir: dir.clone(),
        config_path: dir.join("config.yaml"),
        session_path: dir.join("session.yaml"),
        config_example_path: dir.join("c.example"),
        session_example_path: dir.join("s.example"),
    };
    fs::write(&paths.config_path, "window: {}\n").expect("config");
    let zip = dir.join("b.zip");
    build_backup_zip(&zip, &[("config.yaml", b"window: {}\n".to_vec())], "").expect("zip");
    let held = || vault::remember_key(Some(vault::Secret::new(vec![7; 32])));
    let mut c = cfg("window: {}\n");

    held();
    let (out, restored) = restore_and_reload(&paths, &mut c, &dir.join("missing.zip"));
    assert!(!restored && out.warn);
    assert!(
        vault::session_key().is_some(),
        "nothing changed, still open"
    );

    let (out, restored) = restore_and_reload(&paths, &mut c, &zip);
    assert!(restored && out.changed, "{}", out.text);
    assert!(vault::session_key().is_none(), "the old key stayed");

    // The session.yaml that would stay cannot be read: the next save would undo the restore.
    held();
    fs::write(&paths.config_path, "window: {menubar: true}\n").expect("config");
    fs::write(&paths.session_path, "[\n").expect("broken session");
    let (out, restored) = restore_and_reload(&paths, &mut c, &zip);
    assert!(!restored && !out.changed && out.warn, "{}", out.text);
    assert_eq!(
        fs::read_to_string(&paths.config_path).expect("config"),
        "window: {menubar: true}\n",
        "nothing was replaced"
    );
    assert!(
        vault::session_key().is_some(),
        "nothing changed, still open"
    );
    vault::lock();
    fs::remove_dir_all(&dir).expect("remove fixture files");
}
