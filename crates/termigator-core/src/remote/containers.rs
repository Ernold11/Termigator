//! Discover Docker and Podman workloads and build a shell command for a discovered ID.

use std::collections::HashSet;

use crate::config::doc::Value;

pub const CONTAINER_KEY: &str = "container";
pub const INVALID_CONTAINER: &str = "Invalid container connection.";

pub fn with_container(conn: &Value, container: &Container) -> Value {
    let mut pairs = match conn {
        Value::Map(pairs) => pairs.clone(),
        _ => Vec::new(),
    };
    pairs.retain(|(key, _)| key != &Value::Str(CONTAINER_KEY.to_owned()));
    let field = |key: &str, value: &str| (Value::Str(key.to_owned()), Value::Str(value.to_owned()));
    pairs.push((
        Value::Str(CONTAINER_KEY.to_owned()),
        Value::Map(vec![
            field("runtime", container.runtime.executable()),
            field("id", container.id()),
            field("name", &container.name),
        ]),
    ));
    Value::Map(pairs)
}

pub fn container_of(conn: &Value) -> Result<Option<Container>, String> {
    let Some(mark) = conn.get(CONTAINER_KEY) else {
        return Ok(None);
    };
    let field = |key| match mark.get(key) {
        Some(Value::Str(s)) => Some(s.as_str()),
        _ => None,
    };
    let read = || {
        let mut container = Container::from_parts(field("runtime")?, field("id")?)?;
        container.name = field("name")?.to_owned();
        Some(container)
    };
    read().map(Some).ok_or_else(|| INVALID_CONTAINER.to_owned())
}

pub fn host_only(conn: &Value, operation: &str) -> Result<(), String> {
    if container_of(conn)?.is_some() {
        return Err(format!(
            "{operation} is not available for container connections."
        ));
    }
    Ok(())
}

pub fn files_error(rc: i32, stderr: &[u8]) -> Option<&'static str> {
    let text = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    if matches!(rc, 126 | 127) {
        Some("This container has no shell, so its files cannot be browsed.")
    } else if (rc == 125 && text.contains("permission denied"))
        || text.contains("permission denied while trying to connect")
    {
        Some("No permission to access the container engine.")
    } else if [
        // Docker exits with 1 and Podman with 125 or 255, so only the text tells.
        "is not running",
        "not in running state",
        "container state improper",
        "no such container",
    ]
    .iter()
    .any(|msg| text.contains(msg))
    {
        Some("This container is not running.")
    } else if rc == 93 {
        Some("This container has no tar, so folders cannot be copied. Copy the files one by one.")
    } else {
        None
    }
}

// Keep stderr separate even when an engine writes some rows before it fails. Appending the
// cut marker without a newline lets the parser discard exactly the unfinished row.
pub(crate) const DISCOVERY_SCRIPT: &[u8] = br#"
(
    tg_listing=
    for engine in docker podman; do
        command -v "$engine" >/dev/null 2>&1 || continue
        if [ -z "$tg_listing" ]; then
            tg_listing=$(mktemp -d 2>/dev/null) || { printf 'TG-CTR-ERROR\t%s\tfailed\n' "$engine"; continue; }
            trap 'rm -rf -- "$tg_listing"' EXIT
        fi
        if LC_ALL=C "$engine" ps -a --no-trunc --format "TG-CTR	$engine	{{.ID}}	{{.Names}}	{{.Status}}" >"$tg_listing/out" 2>"$tg_listing/err"; then
            if [ "$(wc -c <"$tg_listing/out")" -gt 98304 ]; then
                head -c 98304 "$tg_listing/out"
                printf 'TG-CTR-CUT\n'
            else
                cat "$tg_listing/out"
                printf 'TG-CTR-END\n'
            fi
        else
            err=$(head -c 8192 "$tg_listing/err" | tr '[:upper:]' '[:lower:]')
            case "$err" in
                *'sock'*'permission denied'*|*'permission denied'*'sock'*|*'dial unix'*'permission denied'*) category=denied ;;
                *'cannot connect to the docker daemon'*|*'cannot connect to podman'*|*'connection refused'*|*'dial unix'*'no such file or directory'*) category=offline ;;
                *) category=failed ;;
            esac
            printf 'TG-CTR-ERROR\t%s\t%s\n' "$engine" "$category"
        fi
    done
)
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Runtime {
    Docker,
    Podman,
}

impl Runtime {
    pub fn executable(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Podman => "podman",
        }
    }

    fn parse(name: &[u8]) -> Option<Self> {
        match name {
            b"docker" => Some(Self::Docker),
            b"podman" => Some(Self::Podman),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Issue {
    Denied,
    Offline,
    Failed,
    Incomplete,
}

impl Issue {
    pub fn id(self) -> &'static str {
        match self {
            Self::Denied => "denied",
            Self::Offline => "offline",
            Self::Failed => "failed",
            Self::Incomplete => "incomplete",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Running,
    Busy,
    Bad,
    Stopped,
    Unknown,
}

impl State {
    pub fn id(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Busy => "busy",
            Self::Bad => "bad",
            Self::Stopped => "stopped",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    pub runtime: Runtime,
    id: String,
    pub name: String,
    pub status: String,
    pub state: State,
}

impl Container {
    /// Validates a container identity received back from a view before any shell use. The engine
    /// takes a name for `id` too: a restored tab has only that (see [`saved_workload`]).
    pub fn from_parts(runtime: &str, id: &str) -> Option<Self> {
        let runtime = Runtime::parse(runtime.as_bytes())?;
        (valid_id(id.as_bytes()) || valid_name(id)).then(|| Self {
            runtime,
            id: id.to_owned(),
            name: id.to_owned(),
            status: String::new(),
            state: State::Unknown,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Bash where the image has it, else `sh`. Only the fixed executable and the validated ID
    /// enter the remote command.
    pub fn shell_command(&self) -> String {
        format!(
            "{} exec -it {} sh -c 'if command -v bash >/dev/null 2>&1; then exec bash; fi; exec sh'",
            self.runtime.executable(),
            self.id
        )
    }

    /// Follows the last 500 lines, including for containers that no longer run. The colour reset
    /// before them shows nothing: a container may have logged nothing yet, and the first output is
    /// what tells that the login is over (`session_state::Login`).
    pub fn logs_command(&self) -> String {
        format!(
            r"printf '\033[m'; {} logs --tail 500 -f {}",
            self.runtime.executable(),
            self.id
        )
    }
}

/// What the session snapshot keeps of a tab's container or guest, `None` for one it cannot open
/// again. A container goes by its name: recreated (`docker compose up`) it has another ID.
pub fn saved_workload(workload: &Value) -> Option<Value> {
    let field = |key: &str| match workload.get(key) {
        Some(Value::Str(s)) => Some(s.as_str()),
        _ => None,
    };
    let name = field("name")?;
    let pair = |key: &str, value: Value| (Value::Str(key.to_owned()), value);
    let text = |key: &str, value: &str| pair(key, Value::Str(value.to_owned()));
    let mut pairs = vec![text("name", name)];
    if let Some(runtime) = field("runtime") {
        let id = if valid_name(name) { name } else { field("id")? };
        let container = Container::from_parts(runtime, id)?;
        pairs.push(text("runtime", container.runtime.executable()));
        pairs.push(text("id", container.id()));
        if matches!(workload.get("logs"), Some(Value::Bool(true))) {
            pairs.push(pair("logs", Value::Bool(true)));
        }
    } else {
        let (kind, node) = (field("kind")?, field("node")?);
        let Some(Value::Int(vmid)) = workload.get("vmid") else {
            return None;
        };
        super::proxmox::console_command(kind, node, u32::try_from(*vmid).ok()?)?;
        pairs.extend([
            text("kind", kind),
            text("node", node),
            pair("vmid", Value::Int(*vmid)),
        ]);
    }
    Some(Value::Map(pairs))
}

/// A name as the engines allow it, whole (a listed one is cut at 128 characters).
fn valid_name(name: &str) -> bool {
    name.len() < 128
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn valid_id(id: &[u8]) -> bool {
    (12..=64).contains(&id.len())
        && id
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
}

pub(super) fn plain_text(text: &str) -> String {
    text.chars()
        .filter(|ch| !ch.is_control() && !matches!(ch, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .take(128)
        .collect()
}

fn state(status: &str) -> State {
    use State::{Bad, Busy, Running, Stopped, Unknown};
    if status == "Paused"
        || status.starts_with("Restarting")
        || status == "Removal In Progress"
        || status.starts_with("Up ")
            && (status.ends_with("(Paused)") || status.ends_with("(health: starting)"))
    {
        Busy
    } else if status == "Dead" || status.starts_with("Up ") && status.ends_with("(unhealthy)") {
        Bad
    } else if status == "Up" || status.starts_with("Up ") {
        Running
    } else if status == "Created" {
        Stopped
    } else if let Some((code, _)) = status
        .strip_prefix("Exited (")
        .and_then(|s| s.split_once(')'))
    {
        match code.parse::<i32>() {
            Ok(0 | 137 | 143) => Stopped,
            Ok(_) => Bad,
            Err(_) => Unknown,
        }
    } else {
        Unknown
    }
}

#[derive(Debug, Default)]
pub struct Listing {
    pub rows: Vec<Container>,
    pub errors: Vec<(Runtime, Issue)>,
    pub incomplete: bool,
}

pub fn parse_discovery(stdout: &[u8]) -> Listing {
    let mut listing = Listing::default();
    let mut seen = HashSet::new();
    for record in stdout.split_inclusive(|&byte| byte == b'\n') {
        let Some(line) = record.strip_suffix(b"\n") else {
            listing.incomplete = true;
            break;
        };
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.ends_with(b"TG-CTR-CUT") || line != b"TG-CTR-END" && line.ends_with(b"TG-CTR-END") {
            listing.incomplete = true;
            continue;
        }
        let mut fields = line.splitn(5, |&b| b == b'\t');
        match fields.next() {
            Some(b"TG-CTR-ERROR") => {
                if let (Some(runtime), Some(code)) =
                    (fields.next().and_then(Runtime::parse), fields.next())
                {
                    let issue = match code {
                        b"denied" => Issue::Denied,
                        b"offline" => Issue::Offline,
                        _ => Issue::Failed,
                    };
                    listing.errors.push((runtime, issue));
                }
            }
            Some(b"TG-CTR") => {
                let (Some(runtime), Some(id), Some(name), Some(status)) = (
                    fields.next().and_then(Runtime::parse),
                    fields.next(),
                    fields.next(),
                    fields.next(),
                ) else {
                    continue;
                };
                if !valid_id(id) || !seen.insert(id) {
                    continue;
                }
                if listing.rows.len() == 1024 {
                    listing.incomplete = true;
                    continue;
                }
                let id = String::from_utf8_lossy(id).into_owned();
                let name = plain_text(&String::from_utf8_lossy(name));
                let status = plain_text(&String::from_utf8_lossy(status));
                listing.rows.push(Container {
                    runtime,
                    name: if name.trim().is_empty() {
                        id.clone()
                    } else {
                        name
                    },
                    state: state(&status),
                    status,
                    id,
                });
            }
            _ => {}
        }
    }
    listing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn discovery_script_tags_the_engine_and_categorizes_errors() {
        let probe = |body: &str| {
            let script = format!("{body}\n{}", String::from_utf8_lossy(DISCOVERY_SCRIPT));
            let output = std::process::Command::new("sh")
                .args(["-c", &script])
                .env("PATH", "/usr/bin:/bin")
                .output()
                .expect("discovery shell");
            assert!(output.status.success());
            assert!(output.stderr.is_empty());
            parse_discovery(&output.stdout)
        };
        let rows = probe(
            "docker() { [ \"$*\" = 'ps -a --no-trunc --format TG-CTR\tdocker\t{{.ID}}\t{{.Names}}\t{{.Status}}' ] || return 1; printf 'TG-CTR\\tdocker\\t0123456789ab\\tweb\\tUp 6 seconds\\n'; }; podman() { :; }",
        );
        assert_eq!(rows.rows[0].name, "web");
        assert!(
            rows.errors.is_empty(),
            "an empty rootless engine is not an error"
        );
        for (stderr, expected) in [
            (
                "permission denied while connecting to the Docker daemon socket",
                Issue::Denied,
            ),
            (
                "Cannot connect to the Docker daemon. Is the docker daemon running?",
                Issue::Offline,
            ),
            // Docker 29
            (
                "permission denied while trying to connect to the docker API at unix:///var/run/docker.sock",
                Issue::Denied,
            ),
            (
                "failed to connect to the docker API at unix:///var/run/docker.sock; check if the path is correct and if the daemon is running: dial unix /var/run/docker.sock: connect: no such file or directory",
                Issue::Offline,
            ),
            ("unexpected engine error", Issue::Failed),
        ] {
            let result = probe(&format!(
                "docker() {{ printf '%s\\n' '{stderr}' 'TG-CTR\tdocker\t0123456789ab\tspoofed\tUp' >&2; return 1; }}; podman() {{ :; }}"
            ));
            assert!(result.rows.is_empty());
            assert_eq!(result.errors, [(Runtime::Docker, expected)]);
        }
        let missing = probe("command() { return 1; }");
        assert!(missing.rows.is_empty() && missing.errors.is_empty());
        let cut = probe(
            "docker() { i=0; while [ \"$i\" -lt 1000 ]; do printf 'TG-CTR\\tdocker\\t%012x\\t%100s\\tUp 6 seconds\\n' \"$i\" web; i=$((i + 1)); done; }; podman() { :; }",
        );
        assert!(cut.incomplete);
        assert_eq!(cut.rows.last().unwrap().status, "Up 6 seconds");
        assert!(cut.rows.len() < 1000);
    }

    #[test]
    fn docker_and_podman_status_shapes() {
        use State::*;
        for (status, expected) in [
            ("Up 6 seconds", Running),
            ("Up 4 seconds (healthy)", Running),
            ("Up 4 seconds (unhealthy)", Bad),
            ("Paused", Busy),
            ("Created", Stopped),
            ("Exited (0) 6 seconds ago", Stopped),
            ("Exited (1) 6 seconds ago", Bad),
            ("Exited (137) Less than a second ago", Stopped),
            ("Exited (143) 6 seconds ago", Stopped),
            ("Up 3 days (Paused)", Busy),
            ("Up 2 seconds (health: starting)", Busy),
            ("Restarting (1) 5 seconds ago", Busy),
            ("Dead", Bad),
            ("Removal In Progress", Busy),
            ("Other", Unknown),
        ] {
            let output = format!("TG-CTR\tpodman\t0123456789ab\tweb\t{status}\n");
            let rows = parse_discovery(output.as_bytes()).rows;
            assert_eq!((rows[0].status.as_str(), rows[0].state), (status, expected));
        }
    }

    #[test]
    fn logs_use_only_the_engine_and_validated_id() {
        for engine in ["docker", "podman"] {
            let container = Container::from_parts(engine, "0123456789ab").unwrap();
            assert_eq!(
                container.logs_command(),
                format!(r"printf '\033[m'; {engine} logs --tail 500 -f 0123456789ab")
            );
            for bad in [
                "$(touch bad)",
                "-it",
                "",
                "a b",
                "a,b",
                "a;b",
                "a'b",
                "\u{e9}",
            ] {
                assert!(Container::from_parts(engine, bad).is_none(), "{bad}");
            }
        }
    }

    #[test]
    fn a_saved_container_goes_by_its_name_and_a_guest_by_its_number() {
        let saved = |yaml: &str| {
            saved_workload(&crate::config::doc::load(yaml).unwrap()).map(|v| v.to_json())
        };
        assert_eq!(
            saved("{runtime: docker, id: 0123456789ab, name: web_1, status: Up, available: true}"),
            Some(serde_json::json!({"name": "web_1", "runtime": "docker", "id": "web_1"}))
        );
        assert_eq!(
            saved("{runtime: podman, id: 0123456789ab, name: 'web,db/web', logs: true}"),
            Some(serde_json::json!({
                "name": "web,db/web", "runtime": "podman", "id": "0123456789ab", "logs": true
            }))
        );
        assert_eq!(
            saved("{kind: lxc, node: pve, vmid: 101, name: dns, status: running}"),
            Some(serde_json::json!({"name": "dns", "kind": "lxc", "node": "pve", "vmid": 101}))
        );
        for bad in [
            "{runtime: docker, id: '$(x)', name: 'a b'}",
            "{runtime: sh, id: 0123456789ab, name: web}",
            "{kind: lxc, node: 'a;b', vmid: 101, name: dns}",
            "{kind: lxc, node: pve, vmid: -1, name: dns}",
            "{name: web}",
        ] {
            assert_eq!(saved(bad), None, "{bad}");
        }
    }

    #[test]
    fn discovery_ignores_noise_duplicates_and_unsafe_ids() {
        let listing = parse_discovery(
            b"login banner\n\
              TG-CTR\tdocker\t0123456789ab\tweb\tUp\n\
              TG-CTR\tdocker\t0123456789ab\tduplicate\tUp\n\
              TG-CTR\tpodman\t0123456789ab\talias\tUp\n\
              TG-CTR\tpodman\tfedcba987654\twork\x1ber\tPause\x1bd\r\n\
              TG-CTR\tpodman\t$(touch x)\tbad\tUp\n\
              TG-CTR\tunknown\t000000000000\tbad\tUp\n\
              TG-CTR\tpodman\t000000000000\t\tUp\n\
              TG-CTR\tpodman\t111111111111\tcut\tUp",
        );
        assert_eq!(listing.rows.len(), 3);
        assert!(listing.incomplete);
        assert_eq!(listing.rows[0].name, "web");
        assert_eq!(
            listing.rows[0].shell_command(),
            "docker exec -it 0123456789ab sh -c \
             'if command -v bash >/dev/null 2>&1; then exec bash; fi; exec sh'"
        );
        assert_eq!(listing.rows[1].name, "worker");
        assert_eq!(listing.rows[1].status, "Paused");
        assert_eq!(listing.rows[2].name, listing.rows[2].id());
        let long = "a".repeat(200);
        let output = format!("TG-CTR\tdocker\t0123456789ab\t{long}\t{long}\n");
        let rows = parse_discovery(output.as_bytes()).rows;
        assert_eq!((rows[0].name.len(), rows[0].status.len()), (128, 128));
    }
}
