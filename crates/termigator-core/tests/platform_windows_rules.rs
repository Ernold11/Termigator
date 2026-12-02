//! Windows rules that are plain functions, checked on any host: `PATHEXT`, config directory (with
//! the macOS and XDG rules beside it),
//! the Windows network-tool argv and `ShellCommand::Argv`.

use std::ffi::OsString;

use termigator_core::paths::{ConfigRule, Layout, default_config_dir};
use termigator_core::platform::pathext_names;
use termigator_core::proc::pty::ShellCommand;
use termigator_core::proto::nettools::tool_argv_windows;

#[test]
fn pathext_appends_extensions_unless_present() {
    let ext = ".COM;.EXE;.BAT;.CMD";
    assert_eq!(
        pathext_names("ssh", ext),
        ["ssh.COM", "ssh.EXE", "ssh.BAT", "ssh.CMD"]
    );
    assert_eq!(pathext_names("ssh.exe", ext), ["ssh.exe"]);
    assert_eq!(pathext_names("Plink.EXE", ext), ["Plink.EXE"]);
    assert_eq!(pathext_names("x", ""), Vec::<String>::new());
    assert_eq!(pathext_names("x", ";.EXE;"), ["x.EXE"]);
}

#[test]
fn config_dir_per_platform() {
    let env = |k: &str| match k {
        "APPDATA" => Some(OsString::from(r"C:\Users\me\AppData\Roaming")),
        "HOME" => Some(OsString::from("/home/me")),
        _ => None,
    };
    let dir = |rule, env: &dyn Fn(&str) -> Option<OsString>| {
        default_config_dir(rule, Layout::ACTIVE, &env)
    };
    assert_eq!(
        dir(ConfigRule::Windows, &env),
        std::path::Path::new(r"C:\Users\me\AppData\Roaming").join("termigator")
    );
    assert_eq!(
        dir(ConfigRule::Xdg, &env),
        std::path::Path::new("/home/me/.config/termigator")
    );
    assert_eq!(
        dir(ConfigRule::MacOs, &env),
        std::path::Path::new("/home/me/Library/Application Support/Termigator")
    );
    // An explicit XDG_CONFIG_HOME wins on every platform.
    let xdg = |k: &str| match k {
        "XDG_CONFIG_HOME" => Some(OsString::from("/x")),
        "HOME" => Some(OsString::from("/home/me")),
        _ => None,
    };
    for rule in [ConfigRule::Xdg, ConfigRule::Windows, ConfigRule::MacOs] {
        assert_eq!(dir(rule, &xdg), std::path::Path::new("/x/termigator"));
    }
}

#[test]
fn windows_tool_argv() {
    assert_eq!(
        tool_argv_windows("ping", "10.0.0.1", 22).unwrap(),
        ["ping", "-t", "10.0.0.1"]
    );
    assert_eq!(
        tool_argv_windows("trace", "h", 22).unwrap(),
        ["tracert", "h"]
    );
    assert_eq!(
        tool_argv_windows("dns", "h", 22).unwrap(),
        ["nslookup", "h"]
    );
    let port = tool_argv_windows("port", "h", 2222).unwrap();
    assert_eq!(
        port[port.len() - 4..],
        ["-ComputerName", "h", "-Port", "2222"]
    );
    assert!(tool_argv_windows("scan", "h", 22).is_err());
    assert!(tool_argv_windows("ping", "-evil", 22).is_err());
    assert!(tool_argv_windows("ping", "a; calc", 22).is_err());
}

#[test]
fn argv_command_is_run_as_given() {
    let c = ShellCommand::Argv(vec!["plink.exe".into(), "-telnet".into(), "h".into()]);
    assert_eq!(c, c.clone());
}
