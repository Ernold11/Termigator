//! Discover workloads without starting or retrying a login.

use std::collections::HashSet;
use std::ffi::OsString;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use cxx_qt::Threading;
use serde_json::{Value as Json, json};
use termigator_core::config::doc::Value;
use termigator_core::hosttree::without_secrets;
use termigator_core::platform::os_string_from_vec;
use termigator_core::proc::runner::{Command, Outcome};
use termigator_core::proc::supervisor::{SshClass, Supervisor};
use termigator_core::proto::ssh::Env;
use termigator_core::proto::ssh_master::{ControlQuery, parse_control_path, query_argv};
use termigator_core::remote::containers::{Issue, parse_discovery};
use termigator_core::remote::{
    as_user::Shell,
    footer_shell,
    listing::{RemoteOps, login_key},
    proxmox,
};
use termigator_core::window::window_bool;

use crate::files_qobj::{FOOTER_SHELL_ENV, build, report_exit, spawn_attempt};
use crate::gate_start::{begin_attempt, probe_env};

use super::qobject;

// The script bounds each of two engine lists to 96 KiB and each PVE JSON list to
// 512 KiB. Leave room for framing, serial IDs and a banner; the footer's MAX_DATA is 512 MiB.
const OUTPUT_LIMIT: usize = 2 * 1024 * 1024;
const END: &[u8] = b"\nTG-WORKLOADS-END\n";

#[derive(Clone)]
enum Transport {
    Master(Arc<[OsString]>),
    Footer(Arc<[u8]>),
}

#[derive(Clone)]
pub(super) struct Discovery {
    pub(super) key: Arc<str>,
    transport: Transport,
}

impl Discovery {
    pub(super) fn for_entry(conn: &Value, launch: &Value) -> Option<Self> {
        let key = login_key(conn).into();
        let conn = without_secrets(conn);
        let transport = if cfg!(windows) || std::env::var_os(FOOTER_SHELL_ENV).is_some() {
            let env = Env::system();
            let ops = RemoteOps {
                conn: &conn,
                launch,
                env: &env,
            };
            Transport::Footer(ops.workloads_script().ok()?.into())
        } else {
            let argv = build(&conn, launch, |ops| ops.workloads_argv()).ok()?;
            Transport::Master(argv.into_iter().map(os_string_from_vec).collect())
        };
        Some(Self { key, transport })
    }
}

static FLIGHTS: LazyLock<Mutex<HashSet<Arc<str>>>> = LazyLock::new(Mutex::default);
static NEXT_TICKET: AtomicU64 = AtomicU64::new(1);

struct Flight(Arc<str>);

impl Flight {
    fn start(key: &Arc<str>) -> Option<Self> {
        FLIGHTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.clone())
            .then(|| Self(key.clone()))
    }
}

impl Drop for Flight {
    fn drop(&mut self) {
        FLIGHTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.0);
    }
}

fn run(supervisor: &Supervisor, cmd: Command) -> Option<Outcome> {
    let attempt = begin_attempt(supervisor, SshClass::Helper)?;
    let outcome = spawn_attempt(supervisor, attempt, cmd).ok()?.wait()?;
    report_exit(supervisor, attempt, &outcome);
    (outcome.code() == 0 && !outcome.timed_out && !outcome.cancelled).then_some(outcome)
}

fn discover_over_master(supervisor: &Supervisor, argv: &[OsString]) -> Option<(Vec<u8>, bool)> {
    // Expand %C using the real route, then address only the socket. If it disappears, the
    // failing proxy prevents OpenSSH from falling back to a fresh login.
    let mut config = Command::new(query_argv(argv, ControlQuery::Config)?);
    let env = probe_env(&std::env::vars_os().collect());
    config.env = env.clone();
    config.timeout = Some(Duration::from_secs(3));
    config.max_output = 64 * 1024;
    let config = run(supervisor, config)?;
    let socket = (!config.stdout_truncated).then(|| parse_control_path(&config.stdout))??;
    let mut query = Command::new(["ssh", "-F", "none", "-S"]);
    query.argv.push(socket.into_os_string());
    query.argv.extend(
        [
            "-T",
            "-o",
            "ProxyCommand=false",
            "-o",
            "BatchMode=yes",
            "--",
            "mux-only.invalid",
        ]
        .map(OsString::from),
    );
    query.argv.push(argv.last()?.clone());
    query.env = env;
    query.timeout = Some(Duration::from_secs(8));
    query.max_output = OUTPUT_LIMIT;
    let outcome = run(supervisor, query)?;
    Some((outcome.stdout, outcome.stdout_truncated))
}

fn discover_over_footer(shell: &Shell, script: &[u8]) -> Option<(Vec<u8>, bool)> {
    let mut reply = shell.exec(script, None, &|| false, &mut |_| {}).ok()?;
    let truncated = reply.stdout.len() > OUTPUT_LIMIT;
    reply.stdout.truncate(OUTPUT_LIMIT);
    (reply.rc == 0).then_some((reply.stdout, truncated))
}

/// No footer connection (turned off, or its login refused) is no failed listing.
fn no_connection(ticket: u64) -> Json {
    json!({"ticket": ticket, "rows": [], "issues": [{"source": "", "code": "no_connection"}]})
}

fn snapshot(output: Option<(Vec<u8>, bool)>, ticket: u64) -> Json {
    let Some((output, truncated)) = output else {
        return json!({"ticket": ticket, "rows": [], "issues": [{"source": "", "code": "failed"}]});
    };
    let containers = parse_discovery(&output);
    let proxmox = proxmox::parse_discovery(&output);
    let mut issues: Vec<_> = containers
        .errors
        .into_iter()
        .map(|(runtime, issue)| json!({"source": runtime.executable(), "code": issue.id()}))
        .collect();
    if let Some(issue) = proxmox.issue {
        issues.push(json!({"source": "proxmox", "code": issue.id()}));
    }
    if (truncated || !output.ends_with(END) || containers.incomplete)
        && !issues
            .iter()
            .any(|issue| issue["code"] == Issue::Incomplete.id())
    {
        issues.push(json!({"source": "", "code": Issue::Incomplete.id()}));
    }
    let rows: Vec<_> = containers.rows.into_iter().map(|container| {
        let available = (container.status == "Up" || container.status.starts_with("Up "))
            && !container.status.ends_with("(Paused)");
        json!({
            "id": container.id(), "name": container.name,
            "runtime": container.runtime.executable(), "state": container.state.id(),
            "status": container.status, "available": available,
        })
    }).chain(proxmox.rows.into_iter().map(|guest| json!({
        "vmid": guest.vmid, "node": guest.node, "kind": guest.kind.id(), "name": guest.name,
        "state": guest.state.id(), "status": guest.status, "available": guest.console_available(),
    }))).collect();
    json!({"ticket": ticket, "rows": rows, "issues": issues})
}

fn current(request_epoch: u64, session_epoch: u64, exited: bool) -> bool {
    request_epoch == session_epoch && !exited
}

impl qobject::TerminalCore {
    pub(super) fn refresh_workloads(self: Pin<&mut Self>, manual: bool) -> bool {
        if self.has_exited || self.epoch == 0 || self.footer_hold.is_none() {
            return false;
        }
        let Some(discovery) = self.container_discovery.clone() else {
            return false;
        };
        let Some(flight) = Flight::start(&discovery.key) else {
            return manual;
        };
        let epoch = self.epoch;
        let ticket = NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
        let supervisor = self.deps.supervisor("TerminalCore").clone();
        // Turned off, the footer never connects: say so at once.
        let footer = self.with_state(|app| window_bool(&app.cfg, "resource_footer", true));
        let wait = Duration::from_secs(if footer { 12 } else { 0 });
        let qt = self.qt_thread();
        std::thread::Builder::new()
            .name("termigator-workloads".to_owned())
            .spawn(move || {
                let result = match discovery.transport {
                    Transport::Master(argv) => {
                        snapshot(discover_over_master(&supervisor, &argv), ticket)
                    }
                    Transport::Footer(script) => {
                        match footer_shell::wait_for_shell(&discovery.key, wait) {
                            Some(shell) => snapshot(discover_over_footer(&shell, &script), ticket),
                            None => no_connection(ticket),
                        }
                    }
                };
                drop(flight);
                let _ = qt.queue(move |core| {
                    if current(epoch, core.epoch, core.has_exited) {
                        core.workloads_discovered(crate::qml_variant::from_json(&result));
                    }
                });
            })
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_flight_per_machine_even_during_tab_handover() {
        let host = Arc::<str>::from("workloads-test-host");
        let other = Arc::<str>::from("workloads-test-other-host");
        let first = Flight::start(&host).expect("first tab");
        assert!(Flight::start(&host).is_none());
        assert!(Flight::start(&other).is_some());
        drop(first);
        assert!(Flight::start(&host).is_some());
    }

    #[test]
    fn refresh_rejects_late_results_and_reports_transport_truncation() {
        assert!(current(1, 1, false));
        assert!(!current(1, 1, true));
        assert!(!current(1, 0, true));
        assert!(!current(1, 2, false));
        let rows = b"TG-CTR\tdocker\t0123456789ab\tweb\tUp\nTG-CTR\tdocker\t111111111111\tcut\tUp";
        let partial = snapshot(Some((rows.to_vec(), true)), 1);
        assert_eq!(partial["issues"][0]["code"], "incomplete");
        assert_eq!(partial["rows"].as_array().unwrap().len(), 1);
        let complete = snapshot(Some((END.to_vec(), false)), 2);
        assert_eq!(complete["issues"], json!([]));
    }
}
