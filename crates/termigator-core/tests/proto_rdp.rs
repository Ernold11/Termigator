//! `termigator_core::proto::rdp`: golden corpus (compat/golden/rdp_*.json) and the
//! logic cases.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers decode trusted golden JSON

mod common;

use serde_json::Value as J;
use termigator_core::config::doc::Value;
use termigator_core::proto::rdp::{
    EmbeddedRdp, RDP_CLIENT_CANDIDATES, SessionGeometry, build_rdp_command, clipboard_rdp_command,
    embed_blocker, embedded_rdp, freerdp_major_from, rdp_file, rdp_password_env,
    resolution_setting_is_valid, resolve_rdp_client, session_geometry, with_cert_tofu,
    with_default_geometry,
};
use termigator_core::proto::ssh::Env;

pub fn decode(v: &J) -> Value {
    if let Some((tag, p)) = common::tagged(v) {
        let s = || p.as_str().unwrap_or_default().to_owned();
        return match tag {
            "$int" => Value::Int(s().parse().expect("i64")),
            "$float" => Value::Float(s().parse().expect("f64")),
            "$map" => Value::Map(
                p.as_array()
                    .into_iter()
                    .flatten()
                    .map(|kv| (decode(&kv[0]), decode(&kv[1])))
                    .collect(),
            ),
            other => panic!("unknown tag {other}"),
        };
    }
    match v {
        J::Null => Value::Null,
        J::Bool(b) => Value::Bool(*b),
        J::String(s) => Value::Str(s.clone()),
        J::Array(a) => Value::Seq(a.iter().map(decode).collect()),
        other => panic!("not a golden value: {other}"),
    }
}

/// `shutil.which` knows only `tools`; HOME is the golden one.
fn env(tools: &[&str]) -> Env {
    let tools: Vec<String> = tools.iter().map(|s| (*s).to_owned()).collect();
    Env {
        which: Box::new(move |n| {
            tools
                .iter()
                .any(|t| t == n)
                .then(|| format!("/usr/bin/{n}"))
        }),
        control_dir: None,
        home: Some("/home/golden".to_owned()),
    }
}

fn case_tools(case: &J) -> Vec<&str> {
    case["which"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(J::as_str)
        .collect()
}

fn case_env(case: &J) -> Env {
    env(&case_tools(case))
}

#[test]
fn build_matches_golden() {
    let cases = common::golden("rdp_build");
    assert!(cases.len() > 450);
    for case in &cases {
        let n = common::name(case);
        if !common::same_rdp_client(&case_tools(case)) {
            continue;
        }
        let got = build_rdp_command(
            &decode(&case["conn"]),
            &decode(&case["launch"]),
            &case_env(case),
        );
        match (&got, case.get("expect"), case.get("message")) {
            (Ok(g), Some(e), _) => assert_eq!(Some(g.as_str()), e.as_str(), "{n}"),
            (Err(g), None, Some(m)) => assert_eq!(Some(g.as_str()), m.as_str(), "{n}"),
            _ => panic!("{n}: got {got:?}, expected {case}"),
        }
    }
}

#[test]
fn misc_matches_golden() {
    let cases = common::golden("rdp_misc");
    assert!(cases.len() > 60);
    for case in &cases {
        let n = common::name(case);
        match case["fn"].as_str().unwrap() {
            "resolve" if !common::same_rdp_client(&case_tools(case)) => {}
            "resolve" => {
                let got = resolve_rdp_client(&decode(&case["launch"]), &case_env(case));
                assert_eq!(Some(got.as_str()), case["expect"].as_str(), "{n}");
            }
            "env" => {
                let got = rdp_password_env(&decode(&case["conn"]));
                match (&got, case.get("expect"), case.get("message")) {
                    (Ok(g), Some(e), _) => {
                        let want: Vec<(String, String)> = e
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|kv| {
                                (
                                    kv[0].as_str().unwrap().to_owned(),
                                    kv[1].as_str().unwrap().to_owned(),
                                )
                            })
                            .collect();
                        assert_eq!(exposed(g), want, "{n}");
                    }
                    (Err(g), None, Some(m)) => {
                        assert_eq!(Some(g.to_string().as_str()), m.as_str(), "{n}")
                    }
                    _ => panic!("{n}: got {got:?}, expected {case}"),
                }
            }
            "clipboard" => {
                let got =
                    clipboard_rdp_command(case["cmd"].as_str().unwrap(), &decode(&case["conn"]));
                assert_eq!(Some(got.as_str()), case["expect"].as_str(), "{n}");
            }
            other => panic!("{n}: unknown fn {other}"),
        }
    }
}

fn map(pairs: &[(&str, Value)]) -> Value {
    Value::Map(
        pairs
            .iter()
            .map(|(k, v)| (Value::Str((*k).to_owned()), v.clone()))
            .collect(),
    )
}

fn s(t: &str) -> Value {
    Value::Str(t.to_owned())
}

#[test]
fn password_goes_through_stdin_not_argv() {
    let launch = map(&[("rdp_client", s("xfreerdp"))]);
    let conn = map(&[
        ("host", s("h")),
        ("user", s("u")),
        ("password", s("s3cret")),
    ]);
    let line = build_rdp_command(&conn, &launch, &env(&[])).unwrap();
    assert!(!line.contains("s3cret") && !line.contains("/p:"));
    assert!(line.starts_with("printf '%s\\n' \"$TERMIGATOR_RDP_PW\" | xfreerdp "));
    assert!(line.ends_with("/from-stdin"));
    assert_eq!(
        exposed(&rdp_password_env(&conn).unwrap()),
        [("TERMIGATOR_RDP_PW".to_owned(), "s3cret".to_owned())]
    );
}

/// FreeRDP asks for the domain before the password: without a domain it would take the piped
/// password for it and cancel at the password prompt. An empty /d: answers the domain.
#[test]
fn a_piped_password_never_answers_the_domain_prompt() {
    let launch = map(&[("rdp_client", s("xfreerdp3"))]);
    let pw = |extra: &[(&str, Value)]| {
        let mut pairs = vec![("host", s("h")), ("user", s("u")), ("password", s("pw"))];
        pairs.extend_from_slice(extra);
        build_rdp_command(&map(&pairs), &launch, &env(&[])).unwrap()
    };
    assert!(pw(&[]).ends_with(" /u:u /d: /from-stdin"), "{}", pw(&[]));
    let corp = pw(&[("domain", s("CORP"))]);
    assert!(
        corp.contains("/d:CORP") && !corp.contains(" /d: "),
        "{corp}"
    );
    let extra = pw(&[("extra_rdp_args", s("/d:LAB"))]);
    assert!(
        extra.contains("/d:LAB") && !extra.contains(" /d: "),
        "{extra}"
    );
    // Without a saved password FreeRDP asks in the terminal: nothing to answer for the user.
    let none = build_rdp_command(
        &map(&[("host", s("h")), ("user", s("u"))]),
        &launch,
        &env(&[]),
    )
    .unwrap();
    assert!(!none.contains("/d:"), "{none}");
}

#[test]
fn sealed_token_is_refused() {
    for token in ["enc:v1:AAAA", "enc:v2:AAAA"] {
        let conn = map(&[("password", s(token))]);
        assert_eq!(
            rdp_password_env(&conn).unwrap_err().to_string(),
            "Password is still encrypted — unlock the vault first."
        );
    }
}

#[test]
fn a_password_with_a_line_break_is_refused() {
    for pw in ["two\nlines", "cr\r"] {
        let conn = map(&[("password", s(pw))]);
        assert!(
            rdp_password_env(&conn)
                .unwrap_err()
                .to_string()
                .contains("line break"),
            "{pw:?}"
        );
    }
}

#[test]
fn client_resolution_order() {
    let none = Value::Null;
    assert_eq!(
        resolve_rdp_client(&none, &env(&["xfreerdp", "xfreerdp3"])),
        "xfreerdp3"
    );
    assert_eq!(
        resolve_rdp_client(&none, &env(&["sdl-freerdp3"])),
        "sdl-freerdp3"
    );
    assert_eq!(resolve_rdp_client(&none, &env(&["xfreerdp"])), "xfreerdp");
    assert_eq!(
        resolve_rdp_client(&none, &env(&[])),
        RDP_CLIENT_CANDIDATES[0]
    );
    assert_eq!(
        resolve_rdp_client(&map(&[("rdp_client", s("my-rdp"))]), &env(&["xfreerdp3"])),
        "my-rdp"
    );
}

#[test]
fn injection_guards() {
    let launch = map(&[("rdp_client", s("xfreerdp"))]);
    let e = env(&[]);
    for (key, bad) in [
        ("host", "/bad"),
        ("user", "-x"),
        ("domain", "+d"),
        ("gateway", "/g"),
    ] {
        let conn = map(&[("host", s("h")), (key, s(bad))]);
        let conn = if key == "host" {
            map(&[("host", s(bad))])
        } else {
            conn
        };
        assert!(build_rdp_command(&conn, &launch, &e).is_err(), "{key}");
    }
    let sf = |p: &str| map(&[("host", s("h")), ("shared_folders", Value::Seq(vec![s(p)]))]);
    assert!(build_rdp_command(&sf("/a,b"), &launch, &e).is_err());
    assert!(build_rdp_command(&sf("rel/dir"), &launch, &e).is_err());
    assert_eq!(
        build_rdp_command(&sf("/tmp"), &launch, &e).unwrap(),
        "xfreerdp /v:h /drive:tmp,/tmp"
    );
}

#[test]
fn the_start_size_is_the_pane_unless_the_host_or_settings_say_otherwise() {
    let host = map(&[("host", s("h"))]);
    let get = |c: &Value, k: &str| c.get(k).cloned();
    let (screen, pane) = (Some("2560x1440"), Some("1700x900"));
    // Default: the pane the tab opens in.
    let got = with_default_geometry(&host, &Value::Null, screen, pane);
    assert_eq!(get(&got, "resolution"), Some(s("1700x900")));
    // Without a known pane nothing is set: the client chooses.
    assert_eq!(
        with_default_geometry(&host, &Value::Null, screen, None),
        host
    );
    // The program-wide setting: the screen, full screen, a fixed size, or "" for the client's default.
    let whole = map(&[("rdp_resolution", s("screen"))]);
    assert_eq!(
        get(
            &with_default_geometry(&host, &whole, screen, pane),
            "resolution"
        ),
        Some(s("2560x1440"))
    );
    let full = map(&[("rdp_resolution", s("fullscreen"))]);
    assert_eq!(
        get(
            &with_default_geometry(&host, &full, screen, pane),
            "fullscreen"
        ),
        Some(Value::Bool(true))
    );
    let fixed = map(&[("rdp_resolution", s(" 1600X900 "))]);
    assert_eq!(
        get(
            &with_default_geometry(&host, &fixed, screen, pane),
            "resolution"
        ),
        Some(s("1600x900"))
    );
    let none = map(&[("rdp_resolution", s(""))]);
    assert_eq!(with_default_geometry(&host, &none, screen, pane), host);
    // A host's own choice always wins.
    let own = map(&[("host", s("h")), ("resolution", s("1280x720"))]);
    assert_eq!(with_default_geometry(&own, &Value::Null, screen, pane), own);
    let fs = map(&[("host", s("h")), ("fullscreen", Value::Bool(true))]);
    assert_eq!(with_default_geometry(&fs, &fixed, screen, pane), fs);
    // A bad setting or a measured size that is no size does not break the connection.
    let bad = map(&[("rdp_resolution", s("huge"))]);
    assert_eq!(with_default_geometry(&host, &bad, screen, pane), host);
    assert_eq!(
        with_default_geometry(&host, &Value::Null, screen, Some("0x0")),
        host
    );
    for ok in ["1920x1080", "pane", "screen", "fullscreen", ""] {
        assert!(resolution_setting_is_valid(ok), "{ok}");
    }
    assert!(!resolution_setting_is_valid("huge") && !resolution_setting_is_valid("12x12"));
    // And the command line carries the result.
    let launch = map(&[("rdp_client", s("xfreerdp"))]);
    let got = with_default_geometry(&host, &Value::Null, None, Some("1920x1080"));
    let line = build_rdp_command(&got, &launch, &env(&["xfreerdp"])).expect("command");
    assert!(line.contains("/size:1920x1080"), "{line}");
}

#[test]
fn embedded_settings_follow_the_rdp_file_rules() {
    let c = map(&[
        ("host", s(" win.lan ")),
        ("port", Value::Int(3390)),
        ("user", s("ann")),
        ("domain", s("CORP")),
        ("clipboard", Value::Bool(false)),
        ("sound", Value::Bool(true)),
        ("gateway", s("gw.corp")),
        ("gateway_user", s("gwu")),
    ]);
    assert_eq!(
        embedded_rdp(&c, true).expect("settings"),
        EmbeddedRdp {
            server: "win.lan".into(),
            port: 3390,
            user: "ann".into(),
            domain: "CORP".into(),
            fixed_size: None,
            clipboard: Some(false),
            sound: true,
            microphone: false,
            gateway: "gw.corp".into(),
            gateway_user: "gwu".into(),
            gateway_domain: String::new(),
        }
    );
    let sized = map(&[("host", s("h")), ("resolution", s("1600x900"))]);
    assert_eq!(
        embedded_rdp(&sized, false).expect("settings").fixed_size,
        Some((1600, 900))
    );
    let err =
        |pairs: &[(&str, Value)], pw: bool| embedded_rdp(&map(pairs), pw).expect_err("refused");
    assert!(err(&[("host", s(""))], false).contains("Host"));
    assert!(err(&[("host", s("h"))], true).contains("user"));
    assert!(err(&[("host", s("h")), ("ssh_gateway", s("jump"))], false).contains("SSH gateway"));
    assert!(
        err(
            &[("host", s("h")), ("extra_rdp_args", s("/cert:ignore"))],
            false
        )
        .contains("FreeRDP")
    );
    assert!(err(&[("host", s("h")), ("resolution", s("big"))], false).contains("1920x1080"));
    assert!(err(&[("host", s("h")), ("gateway_user", s("a\nb"))], false).contains("one line"));
    assert!(err(&[("host", s("h")), ("port", Value::Int(0))], false).contains("Port"));
}

#[test]
fn what_keeps_rdp_in_its_own_window() {
    let blocked = |pairs: &[(&str, Value)]| embed_blocker(&map(pairs));
    assert_eq!(blocked(&[("host", s("h"))]), None);
    // The entry's own switch: only a stored false keeps it out of the tab.
    assert_eq!(
        blocked(&[("rdp_in_tab", Value::Bool(false))]),
        Some("its own window")
    );
    assert_eq!(blocked(&[("rdp_in_tab", Value::Bool(true))]), None);
    assert_eq!(
        blocked(&[("fullscreen", Value::Bool(true))]),
        Some("full screen")
    );
    assert_eq!(
        blocked(&[("multimon", Value::Bool(true))]),
        Some("all monitors")
    );
    assert_eq!(
        blocked(&[("home_drive", Value::Bool(true))]),
        Some("shared drives")
    );
    assert_eq!(
        blocked(&[("shared_folders", Value::Seq(vec![s("D:\\data")]))]),
        Some("shared drives")
    );
    assert_eq!(blocked(&[("shared_folders", s("  "))]), None);
}

#[test]
fn the_remote_desktop_fits_the_tab() {
    let g = session_geometry(1601.4, 899.6, 1.0).expect("geometry");
    assert_eq!(
        g,
        SessionGeometry {
            width: 1600, // even
            height: 900,
            physical_width: 423,
            physical_height: 238,
            desktop_scale: 100,
            device_scale: 100,
        }
    );
    // Within the protocol's limits.
    let tiny = session_geometry(50.0, 10.0, 1.0).expect("geometry");
    assert_eq!((tiny.width, tiny.height), (200, 200));
    let huge = session_geometry(20_000.0, 9_000.0, 1.0).expect("geometry");
    assert_eq!((huge.width, huge.height), (8192, 8192));
    // DPI: the desktop scale follows the ratio, the device scale takes the nearest step.
    for (ratio, desktop, device) in [
        (1.25, 125, 140),
        (1.5, 150, 140),
        (1.75, 175, 180),
        (2.0, 200, 180),
        (7.0, 500, 180),
        (0.5, 100, 100),
    ] {
        let g = session_geometry(1000.0, 1000.0, ratio).expect("geometry");
        assert_eq!(
            (g.desktop_scale, g.device_scale),
            (desktop, device),
            "{ratio}"
        );
    }
    // Same physical size at 200 %: twice the pixels.
    let hi = session_geometry(3200.0, 1800.0, 2.0).expect("geometry");
    assert_eq!((hi.physical_width, hi.physical_height), (423, 238));
    // Hidden or minimised (no area), or a broken ratio: nothing to send.
    for (w, h, r) in [
        (0.0, 900.0, 1.0),
        (1600.0, -1.0, 1.0),
        (1600.0, 900.0, 0.0),
        (1600.0, 900.0, f64::NAN),
    ] {
        assert_eq!(session_geometry(w, h, r), None, "{w}x{h}@{r}");
    }
}

/// The env pairs with their secret values shown, for exact comparison.
fn exposed(env: &[(String, termigator_core::vault::Secret)]) -> Vec<(String, String)> {
    env.iter()
        .map(|(k, v)| {
            (
                k.clone(),
                String::from_utf8(v.expose().to_vec()).expect("utf-8"),
            )
        })
        .collect()
}

#[test]
fn platform_candidate_order() {
    use termigator_core::proto::rdp::{MACOS_RDP_CLIENT_CANDIDATES, rdp_client_candidates};
    // Homebrew installs both: macOS takes the SDL client, which needs no XQuartz.
    let pick = |names: &[&str], found: &[&str]| -> Option<String> {
        names
            .iter()
            .find(|n| found.contains(n))
            .map(|n| (*n).to_owned())
    };
    let brew = ["xfreerdp", "sdl-freerdp"];
    assert_eq!(
        pick(&MACOS_RDP_CLIENT_CANDIDATES, &brew).as_deref(),
        Some("sdl-freerdp")
    );
    assert_eq!(
        pick(&RDP_CLIENT_CANDIDATES, &brew).as_deref(),
        Some("xfreerdp")
    );
    let want = if cfg!(target_os = "macos") {
        "sdl-freerdp"
    } else {
        "xfreerdp"
    };
    assert_eq!(resolve_rdp_client(&Value::Null, &env(&brew)), want);
    assert_eq!(
        rdp_client_candidates().len(),
        if cfg!(target_os = "macos") { 6 } else { 8 }
    );
    // SDL3-only builds (Arch, Homebrew without versioning) are found too.
    assert_eq!(
        resolve_rdp_client(&Value::Null, &env(&["sdl3-freerdp3"])),
        "sdl3-freerdp3"
    );
}

/// A piped password leaves FreeRDP no way to ask about an unknown certificate: trust on first use,
/// in the client's own syntax, unless the line names a certificate option already.
#[test]
fn a_piped_password_trusts_the_first_certificate() {
    let line = "printf '%s\\n' \"$TERMIGATOR_RDP_PW\" | xfreerdp3 /v:h /u:u /d: /from-stdin";
    assert_eq!(
        with_cert_tofu(line, Some(3)),
        line.replace(" /from-stdin", " /cert:tofu /from-stdin")
    );
    assert_eq!(
        with_cert_tofu(line, None),
        line.replace(" /from-stdin", " /cert:tofu /from-stdin")
    );
    assert_eq!(
        with_cert_tofu(line, Some(2)),
        line.replace(" /from-stdin", " /cert-tofu /from-stdin")
    );
    let own = line.replace(" /d:", " /d: /cert:ignore");
    assert_eq!(with_cert_tofu(&own, Some(3)), own);
    // No piped password: FreeRDP asks in the terminal itself.
    assert_eq!(with_cert_tofu("xfreerdp3 /v:h", Some(3)), "xfreerdp3 /v:h");
    assert_eq!(
        freerdp_major_from("This is FreeRDP version 3.33.1 (65bcca1913)"),
        Some(3)
    );
    assert_eq!(
        freerdp_major_from("This is FreeRDP version 2.11.7 (2.11.7)"),
        Some(2)
    );
    assert_eq!(freerdp_major_from("Remmina"), None);
}

/// mstsc follows the window when the host can (dynamic resolution) and scales the picture when it
/// cannot (smart sizing), instead of scroll bars.
#[test]
fn an_rdp_file_that_follows_the_window_also_scales() {
    let c = map(&[("host", s("h")), ("dynamic_resolution", Value::Bool(true))]);
    let f = rdp_file(&c, None, None).unwrap();
    assert!(
        f.contains("dynamic resolution:i:1") && f.contains("smart sizing:i:1"),
        "{f}"
    );
    let plain = rdp_file(&map(&[("host", s("h"))]), None, None).unwrap();
    assert!(!plain.contains("smart sizing"), "{plain}");
}
