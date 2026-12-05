//! Who runs the terminal of an SSH tab now (`sudo su func`, `sudo -i`, `su - user`).
//!
//! SFTP and the Files panel's own ssh commands cannot change user after login, and the new
//! user's shell drops the folder-tracking hook (sudo and `su -` clear the environment). The
//! bootstrap reports the PID of the `sh` the login shell runs under
//! ([`crate::text::osc7::PidScanner`]); the panel lists the host's processes through the
//! ControlMaster and takes the foreground process below that PID: its owner is the terminal's
//! user. A host that hides other users' processes (`hidepid`) shows no foreground process there,
//! which reads as "unknown", never as a switch.

/// The listing: pid, ppid, state (`+` = foreground process group), owner, command name. The
/// procps width keeps long user names whole; BSD / macOS `ps` knows `-A` but not widths;
/// BusyBox knows neither.
pub const PROBE_SCRIPT: &[u8] = b"LC_ALL=C ps -A -o pid=,ppid=,stat=,user:64=,comm= 2>/dev/null \
|| LC_ALL=C ps -A -o pid=,ppid=,stat=,user=,comm= 2>/dev/null \
|| LC_ALL=C ps -o pid=,ppid=,stat=,user=,comm=";

/// The terminal's foreground process as [`parse_probe`] found it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalUser {
    /// Owner of the reported `sh` (the user the connection logged in as).
    pub login: String,
    /// Owner of the foreground process.
    pub user: String,
    pub pid: u32,
    /// Its command name (`bash`, `zsh`, `vim`, …).
    pub command: String,
}

impl TerminalUser {
    /// The terminal runs as someone else than the login.
    pub fn switched(&self) -> bool {
        self.user != self.login
    }

    /// The foreground process is a shell [`crate::text::osc7::OSC7_SHELL_SNIPPET`] works in, so
    /// typing it there is safe (never into an editor or a running program).
    pub fn takes_snippet(&self) -> bool {
        matches!(self.command.trim_start_matches('-'), "bash" | "zsh")
    }
}

struct Proc<'a> {
    ppid: u32,
    foreground: bool,
    user: &'a str,
    command: &'a str,
}

/// The deepest foreground process below `root` (ties: the newest PID) from [`PROBE_SCRIPT`]'s
/// output. `None` when `root` is not listed (shell gone, other host) or nothing below it is in a
/// foreground group (processes hidden).
pub fn parse_probe(out: &[u8], root: u32) -> Option<TerminalUser> {
    let text = String::from_utf8_lossy(out);
    let mut procs = std::collections::HashMap::new();
    for line in text.lines() {
        let mut f = line.split_whitespace();
        let (Some(pid), Some(ppid), Some(stat), Some(user)) =
            (f.next(), f.next(), f.next(), f.next())
        else {
            continue;
        };
        let (Ok(pid), Ok(ppid)) = (pid.parse::<u32>(), ppid.parse::<u32>()) else {
            continue; // a header line (BusyBox) or garbage
        };
        let command = f.next().unwrap_or("");
        let foreground = stat.contains('+');
        procs.insert(
            pid,
            Proc {
                ppid,
                foreground,
                user,
                command,
            },
        );
    }
    let login = procs.get(&root)?.user;
    let depth = |mut pid: u32| -> Option<usize> {
        // `None` unless `root` is an ancestor; the bound stops a ppid loop in odd output.
        for d in 0..64 {
            if pid == root {
                return Some(d);
            }
            pid = procs.get(&pid)?.ppid;
        }
        None
    };
    let (pid, p) = procs
        .iter()
        .filter(|(_, p)| p.foreground)
        .filter_map(|(pid, p)| Some((depth(*pid)?, *pid, p)))
        .max_by_key(|(d, pid, _)| (*d, *pid))
        .map(|(_, pid, p)| (pid, p))?;
    Some(TerminalUser {
        login: login.to_owned(),
        user: p.user.to_owned(),
        pid,
        command: p.command.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // sh -c (100) → bash (101, tester); `sudo su func`: sudo (102, root) → [use_pty: sudo monitor
    // on a new pty (103)] → su (104) → bash (105, func, foreground there); a background job (110).
    const SUDO_SU: &str = "\
  1     0 Ss   root     systemd
100    50 Ss   tester   sh
101   100 S    tester   bash
102   101 S+   root     sudo
103   102 Ss   root     sudo
104   103 S    root     su
105   104 S+   func     bash
110   101 S    tester   sleep
200     1 S+   other    bash
";

    #[test]
    fn sudo_su_shows_the_functional_account() {
        let t = parse_probe(SUDO_SU.as_bytes(), 100).expect("found");
        assert_eq!(
            (t.login.as_str(), t.user.as_str(), t.pid),
            ("tester", "func", 105)
        );
        assert!(t.switched() && t.takes_snippet());
    }

    #[test]
    fn idle_prompt_is_the_login_user() {
        let out = "100 50 Ss tester sh\n101 100 Ss+ tester -bash\n110 101 S tester sleep\n";
        let t = parse_probe(out.as_bytes(), 100).expect("found");
        assert_eq!((t.user.as_str(), t.pid), ("tester", 101));
        assert!(!t.switched() && t.takes_snippet());
    }

    #[test]
    fn a_program_in_front_takes_no_snippet() {
        let out = "100 50 Ss tester sh\n101 100 Ss tester bash\n102 101 S+ func vim\n";
        let t = parse_probe(out.as_bytes(), 100).expect("found");
        assert!(t.switched() && !t.takes_snippet());
    }

    #[test]
    fn hidden_processes_and_other_roots_read_as_unknown() {
        // hidepid: only one's own processes, none of them in front.
        let hidden = "100 50 Ss tester sh\n101 100 Ss tester bash\n";
        assert_eq!(parse_probe(hidden.as_bytes(), 100), None);
        assert_eq!(parse_probe(SUDO_SU.as_bytes(), 999), None);
        assert_eq!(parse_probe(b"  PID  PPID STAT USER COMMAND\n", 100), None);
    }
}
