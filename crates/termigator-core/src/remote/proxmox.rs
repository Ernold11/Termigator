//! Discover guest consoles on the Proxmox VE node reached by the existing SSH session.

use std::collections::HashSet;

use serde_json::Value;

use super::containers::{Issue, State, plain_text};

const JSON_LIMIT: usize = 512 * 1024;

pub(super) const DISCOVERY_SCRIPT: &[u8] = br#"
if [ -e /etc/pve/.version ] && command -v pvesh >/dev/null 2>&1; then
    if [ "$(id -u)" != 0 ]; then
        printf 'TG-PVE-DENIED\n'
    else
        node=$(hostname -s)
        printf 'TG-PVE-NODE\t%s\n' "$node"
        for kind in lxc qemu; do
            printf 'TG-PVE-BEGIN\t%s\n' "$kind"
            pvesh get "/nodes/$node/$kind" --output-format json 2>/dev/null | head -c 524289
            printf '\nTG-PVE-END\n'
        done
        for config in /etc/pve/qemu-server/*.conf; do
            if [ -f "$config" ] && grep -Eq '^serial0:[[:space:]]*socket[[:space:]]*$' "$config"; then
                vmid=${config##*/}
                printf 'TG-PVE-SERIAL\t%s\n' "${vmid%.conf}"
            fi
        done | head -n 1025
    fi
fi
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Lxc,
    Qemu,
}

impl Kind {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "lxc" => Some(Self::Lxc),
            "qemu" => Some(Self::Qemu),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Lxc => "lxc",
            Self::Qemu => "qemu",
        }
    }
}

pub struct Guest {
    pub kind: Kind,
    pub node: String,
    pub vmid: u32,
    pub name: String,
    pub state: State,
    pub status: String,
    pub serial: bool,
}

impl Guest {
    pub fn console_available(&self) -> bool {
        self.state == State::Running && (self.kind == Kind::Lxc || self.serial)
    }
}

fn name_is_plain(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn valid_vmid(vmid: u32) -> bool {
    (100..=999_999_999).contains(&vmid)
}

/// Revalidates identifiers passed by the view. A command created for one node must never run
/// against the same numeric ID on a different node, even if a saved address now points there.
pub fn console_command(kind: &str, node: &str, vmid: u32) -> Option<String> {
    let args = match Kind::parse(kind)? {
        Kind::Lxc => "pct enter",
        Kind::Qemu => "qm terminal",
    };
    if !valid_vmid(vmid) || node.len() > 63 || !name_is_plain(node) {
        return None;
    }
    Some(format!(
        r#"test "$(hostname -s)" = "{node}" || {{ echo 'The Proxmox node has changed.' >&2; exit 1; }}; exec {args} {vmid}"#,
    ))
}

#[derive(Default)]
pub struct Listing {
    pub rows: Vec<Guest>,
    pub issue: Option<Issue>,
}

pub fn parse_discovery(stdout: &[u8]) -> Listing {
    let text = String::from_utf8_lossy(stdout);
    let mut listing = Listing::default();
    if text.lines().any(|line| line == "TG-PVE-DENIED") {
        listing.issue = Some(Issue::Denied);
        return listing;
    }
    let Some(node) = text
        .lines()
        .find_map(|line| line.strip_prefix("TG-PVE-NODE\t"))
    else {
        return listing;
    };
    if node.len() > 63 || !name_is_plain(node) {
        listing.issue = Some(Issue::Failed);
        return listing;
    }
    let serial: HashSet<u32> = text
        .split_inclusive('\n')
        .filter_map(|line| {
            line.strip_suffix('\n')?
                .strip_prefix("TG-PVE-SERIAL\t")?
                .trim_end_matches('\r')
                .parse()
                .ok()
        })
        .collect();
    if serial.len() > 1024 {
        listing.issue = Some(Issue::Incomplete);
    }

    let mut seen = HashSet::new();
    for (kind, marker) in [
        (Kind::Lxc, "\nTG-PVE-BEGIN\tlxc\n"),
        (Kind::Qemu, "\nTG-PVE-BEGIN\tqemu\n"),
    ] {
        let Some((data, _)) = text
            .split_once(marker)
            .and_then(|(_, data)| data.split_once("\nTG-PVE-END\n"))
        else {
            listing.issue = Some(Issue::Incomplete);
            continue;
        };
        if data.len() > JSON_LIMIT || data.contains("\nTG-PVE-BEGIN\t") {
            listing.issue = Some(Issue::Incomplete);
            continue;
        }
        let Ok(rows) = serde_json::from_str::<Vec<Value>>(data) else {
            if listing.issue.is_none() {
                listing.issue = Some(if data.trim().is_empty() {
                    Issue::Failed
                } else {
                    Issue::Incomplete
                });
            }
            continue;
        };
        for row in rows {
            let Some(vmid) = row["vmid"].as_u64().and_then(|id| u32::try_from(id).ok()) else {
                continue;
            };
            if !valid_vmid(vmid) || !seen.insert((kind, vmid)) {
                continue;
            }
            if listing.rows.len() == 1024 {
                listing.issue = Some(Issue::Incomplete);
                return listing;
            }
            let name = plain_text(row["name"].as_str().unwrap_or_default());
            let status = plain_text(row["status"].as_str().unwrap_or_default());
            let (state, status) = match (status.as_str(), row["qmpstatus"].as_str()) {
                ("running", Some("paused")) => (State::Busy, "paused".to_owned()),
                ("running", _) => (State::Running, status),
                ("stopped", _) => (State::Stopped, status),
                ("paused", _) => (State::Busy, status),
                _ => (State::Unknown, status),
            };
            listing.rows.push(Guest {
                kind,
                node: node.to_owned(),
                vmid,
                name: if name.trim().is_empty() {
                    vmid.to_string()
                } else {
                    name
                },
                state,
                status,
                serial: kind == Kind::Qemu && serial.contains(&vmid),
            });
        }
    }
    listing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn probe_uses_local_node_and_never_asks_non_root_to_elevate() {
        let script = String::from_utf8_lossy(DISCOVERY_SCRIPT)
            .replace("/etc/pve/.version", "/dev/null")
            .replace("/etc/pve/qemu-server/*.conf", "/dev/null");
        let probe = |uid: u32| {
            std::process::Command::new("sh")
                .arg("-c")
                .arg(format!(
                    r#"
                    id() {{ echo {uid}; }}
                    hostname() {{ echo test-pve; }}
                    pvesh() {{
                        case "$*" in
                            'get /nodes/test-pve/lxc --output-format json')
                                printf '['
                                vmid=100
                                while [ "$vmid" -lt 600 ]; do
                                    if [ "$vmid" -ne 100 ]; then printf ','; fi
                                    printf '{{"vmid":%d,"name":"workbench-%d","status":"running"}}' "$vmid" "$vmid"
                                    vmid=$((vmid + 1))
                                done
                                printf ']\n'
                                ;;
                            'get /nodes/test-pve/qemu --output-format json')
                                printf '%s\n' '[{{"vmid":201,"name":"vm","status":"running"}}]'
                                ;;
                            *) exit 99 ;;
                        esac
                    }}
                    {script}
                    "#
                ))
                .output()
                .expect("discovery shell")
        };
        let denied = probe(1000);
        assert!(denied.status.success());
        assert_eq!(denied.stdout, b"TG-PVE-DENIED\n");
        let allowed = probe(0);
        assert!(allowed.status.success());
        let listing = parse_discovery(&allowed.stdout);
        assert_eq!(listing.issue, None);
        let guests = listing.rows;
        assert_eq!(guests.len(), 501);
        assert_eq!(guests[0].node, "test-pve");
        assert!(guests[0].console_available());
        assert!(!guests[500].console_available());

        let command = console_command("lxc", "old-node", 101).expect("console plan");
        let output = std::process::Command::new("sh")
            .args(["-c", &format!("hostname() {{ echo new-node; }}; {command}")])
            .output()
            .expect("shell");
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(output.stderr, b"The Proxmox node has changed.\n");
    }

    #[test]
    fn large_and_incomplete_guest_lists() {
        let rows: Vec<_> = (100..600).map(|vmid| serde_json::json!({
            "vmid": vmid, "name": "a".repeat(160), "status": "running", "qmpstatus": "paused",
            "unused": "b".repeat(500),
        })).collect();
        let data = serde_json::to_string(&rows).unwrap();
        assert!(data.len() > 24576);
        let start = "TG-PVE-NODE\tpve\nTG-PVE-BEGIN\tlxc\n";
        let other = "\nTG-PVE-END\nTG-PVE-BEGIN\tqemu\n[{\"vmid\":900,\"status\":\"running\"}]\nTG-PVE-END\n";
        let listing = parse_discovery(format!("{start}{data}{other}").as_bytes());
        assert_eq!(listing.issue, None);
        assert_eq!(listing.rows.len(), 501);
        assert_eq!(listing.rows[0].name.len(), 128);
        assert_eq!(listing.rows[0].state, State::Busy);
        for bytes in [&data[..20000], &" ".repeat(JSON_LIMIT + 1)] {
            let listing = parse_discovery(format!("{start}{bytes}{other}").as_bytes());
            assert_eq!(listing.issue, Some(Issue::Incomplete));
            assert_eq!(listing.rows.len(), 1);
            assert_eq!(listing.rows[0].vmid, 900);
        }
        assert_eq!(
            parse_discovery(format!("{start}{data}").as_bytes()).issue,
            Some(Issue::Incomplete)
        );
    }

    #[test]
    fn local_guests_only_get_a_console_when_running_and_supported() {
        let input = br#"banner
TG-PVE-NODE	pve-demo
TG-PVE-BEGIN	lxc
[
  {"vmid":101,"name":"workbench","status":"running"},
  {"vmid":101,"name":"duplicate","status":"running"},
  {"vmid":1,"name":"bad-id","status":"running"}
]
TG-PVE-END
TG-PVE-BEGIN	qemu
[
  {"vmid":200,"name":"serial","status":"running"},
  {"vmid":201,"name":"<img>","status":"running"},
  {"vmid":202,"name":"stopped","status":"stopped"}
]
TG-PVE-END
TG-PVE-SERIAL	200
TG-PVE-SERIAL	202
"#;
        let listing = parse_discovery(input);
        assert_eq!(listing.issue, None);
        let rows = listing.rows;
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].name, "workbench");
        assert!(rows[0].console_available());
        assert!(rows[1].console_available());
        assert_eq!(rows[2].name, "<img>");
        assert!(!rows[2].console_available());
        assert!(!rows[3].console_available());
        assert_eq!(
            parse_discovery(b"TG-PVE-DENIED\n").issue,
            Some(Issue::Denied)
        );
        assert!(
            console_command("lxc", "pve-demo", 101)
                .unwrap()
                .ends_with("pct enter 101")
        );
        assert!(
            console_command("qemu", "pve-demo", 200)
                .unwrap()
                .ends_with("qm terminal 200")
        );
        assert!(console_command("lxc", "$(touch x)", 101).is_none());
        assert!(console_command("lxc", "pve-demo", 5).is_none());
    }
}
