//! Low-rate TCP checks of saved, directly reachable connections.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::hash::Hash;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use super::{endpoint_for, ms_since};
use crate::config::doc::Value;
use crate::config::model::{
    PROTOCOL_RDP, PROTOCOL_SSH, PROTOCOL_TELNET, PROTOCOL_VNC, connection_protocol,
    proxy_jump_value, section, truthy, value_int,
};
use crate::proc::runner::{Command, Running, spawn};
use crate::proto::ssh::{conn_port, ssh_target_guard};
use crate::proto::vnc::text_stripped;

pub const ENABLED: &str = "host_status_poll";
pub const INTERVAL: &str = "host_status_interval";
pub const DEFAULT_SECONDS: i64 = 300;
pub const MIN_SECONDS: i64 = 60;
pub const MAX_SECONDS: i64 = 3600;
pub const MAX_TARGETS: usize = 64;
const PARALLEL: usize = 16;

pub fn interval(cfg: &Value) -> Option<Duration> {
    let launch = section(cfg, "launch");
    launch.get(ENABLED).filter(|v| truthy(v))?;
    let seconds = launch
        .get(INTERVAL)
        .and_then(value_int)
        .unwrap_or(DEFAULT_SECONDS);
    Some(Duration::from_secs(
        seconds.clamp(MIN_SECONDS, MAX_SECONDS) as u64
    ))
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Endpoint(String, u16);

impl Endpoint {
    fn label(&self) -> String {
        let Self(host, port) = self;
        if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Target {
    Tcp(Endpoint),
    Ssh {
        user: String,
        host: String,
        port: Option<u16>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Skipped {
    Route,
    Options,
    Unknown,
}

impl Skipped {
    pub fn id(self) -> &'static str {
        match self {
            Self::Route => "route",
            Self::Options => "options",
            Self::Unknown => "unknown",
        }
    }
}

/// Excludes relayed sessions and extra command-line options whose effect is application-specific.
/// SSH's standard configuration is resolved separately before a TCP connection is attempted.
pub fn target_for(conn: &Value, user: String) -> Result<Target, Skipped> {
    let proto = connection_protocol(conn);
    let has = |key| conn.get(key).is_some_and(truthy);
    if proxy_jump_value(conn).is_some_and(truthy) || has("ssh_gateway") || has("gateway") {
        return Err(Skipped::Route);
    }
    if proto == PROTOCOL_SSH {
        if has("extra_ssh_args") || has("use_mosh") {
            return Err(Skipped::Options);
        }
        let host = text_stripped(conn.get("host"));
        if host.is_empty() || user.is_empty() || ssh_target_guard(&user, &host).is_some() {
            return Err(Skipped::Unknown);
        }
        let port = conn_port(conn).map_err(|_| Skipped::Unknown)?;
        return Ok(Target::Ssh { user, host, port });
    }
    if !matches!(proto, PROTOCOL_RDP | PROTOCOL_VNC | PROTOCOL_TELNET) {
        return Err(Skipped::Unknown);
    }
    if has("extra_rdp_args") || has("extra_vnc_args") {
        return Err(Skipped::Options);
    }
    let (host, port, _, error) = endpoint_for(conn);
    if error.is_some() {
        return Err(Skipped::Unknown);
    }
    make_endpoint(host, u16::try_from(port).unwrap_or_default()).map(Target::Tcp)
}

fn make_endpoint(host: String, port: u16) -> Result<Endpoint, Skipped> {
    if host.is_empty() || port == 0 {
        return Err(Skipped::Unknown);
    }
    Ok(Endpoint(host, port))
}

fn ssh_endpoint(config: &str) -> Result<Endpoint, Skipped> {
    let mut host = "";
    let mut port = 0;
    for (key, value) in config.lines().filter_map(|line| line.split_once(' ')) {
        match key {
            "hostname" => host = value,
            "port" => port = value.parse().unwrap_or_default(),
            "proxyjump" | "proxycommand" if !value.eq_ignore_ascii_case("none") => {
                return Err(Skipped::Route);
            }
            _ => {}
        }
    }
    make_endpoint(host.trim_matches(['[', ']']).to_owned(), port)
}

fn resolve(target: &Target, env: &BTreeMap<OsString, OsString>) -> Result<Endpoint, Skipped> {
    match target {
        Target::Tcp(endpoint) => Ok(endpoint.clone()),
        Target::Ssh { user, host, port } => {
            let mut cmd = Command::new(["ssh", "-G"]);
            if let Some(port) = port {
                cmd.argv.extend(["-p".into(), port.to_string().into()]);
            }
            cmd.argv
                .extend(["--".into(), format!("{user}@{host}").into()]);
            cmd.env = env.clone();
            cmd.timeout = Some(Duration::from_secs(2));
            cmd.max_output = 64 * 1024;
            let output = spawn(cmd)
                .ok()
                .and_then(Running::wait)
                .filter(|o| o.code() == 0 && !o.stdout_truncated && !o.timed_out)
                .ok_or(Skipped::Unknown)?;
            ssh_endpoint(std::str::from_utf8(&output.stdout).map_err(|_| Skipped::Unknown)?)
        }
    }
}

/// The system resolver has no time limit: an answer later than `timeout` is dropped.
fn within<T: Send + 'static>(
    timeout: Duration,
    ask: impl FnOnce() -> Option<T> + Send + 'static,
) -> Option<T> {
    let (send, receive) = mpsc::channel();
    thread::Builder::new()
        .name("termigator-host-lookup".to_owned())
        .spawn(move || {
            let _ = send.send(ask());
        })
        .ok()?;
    receive.recv_timeout(timeout).ok().flatten()
}

fn connect(endpoint: &Endpoint, timeout: Duration) -> Option<f64> {
    // The address loop shares the same budget rather than timing out once per address.
    let start = Instant::now();
    let Endpoint(host, port) = endpoint.clone();
    let addrs = within(timeout, move || {
        (host.as_str(), port).to_socket_addrs().ok()
    })?;
    for addr in addrs {
        let remaining = timeout.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            break;
        }
        let attempt = Instant::now();
        if TcpStream::connect_timeout(&addr, remaining.min(timeout / 2)).is_ok() {
            return Some(ms_since(attempt));
        }
    }
    None
}

#[derive(Clone)]
pub struct Observation {
    pub endpoint: String,
    pub millis: Option<f64>,
    pub checked_at: SystemTime,
}

/// What is known for a key and since when. Whoever asks for the same key meanwhile waits for it.
type Known<K, V> = Mutex<HashMap<K, Arc<OnceLock<(Instant, V)>>>>;

fn known<K: Clone + Eq + Hash, V: Clone>(
    map: &Known<K, V>,
    key: &K,
    find: impl FnOnce() -> V,
) -> V {
    let cell = map
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(key.clone())
        .or_default()
        .clone();
    cell.get_or_init(|| (Instant::now(), find())).1.clone()
}

fn forget_old<K, V>(map: &mut Known<K, V>, age: Duration) {
    let map = map.get_mut().unwrap_or_else(PoisonError::into_inner);
    map.retain(|_, cell| cell.get().is_some_and(|(at, _)| at.elapsed() < age));
    if map.len() > MAX_TARGETS * 2 {
        map.clear();
    }
}

/// Lives in the single polling worker. Fresh results are shared by all entries with that endpoint.
#[derive(Default)]
pub struct Poller {
    results: Known<Endpoint, Observation>,
    resolved: Known<Target, Result<Endpoint, Skipped>>,
}

impl Poller {
    /// Checks several targets at a time and hands over each result as soon as it is there.
    pub fn poll(
        &mut self,
        targets: &[(usize, Result<Target, Skipped>)],
        interval: Duration,
        timeout: Duration,
        env: &BTreeMap<OsString, OsString>,
        cancelled: impl Fn() -> bool + Sync,
        mut report: impl FnMut(Vec<(usize, Result<Observation, Skipped>)>),
    ) {
        forget_old(&mut self.results, interval);
        forget_old(&mut self.resolved, interval);
        let (results, resolved) = (&self.results, &self.resolved);
        let targets = &targets[..targets.len().min(MAX_TARGETS)];
        let (next, cancelled) = (&AtomicUsize::new(0), &cancelled);
        let (send, receive) = mpsc::channel();
        thread::scope(|scope| {
            for _ in 0..PARALLEL.min(targets.len()) {
                let send = send.clone();
                let _ = thread::Builder::new()
                    .name("termigator-host-check".to_owned())
                    .spawn_scoped(scope, move || {
                        while !cancelled() {
                            let Some((index, target)) =
                                targets.get(next.fetch_add(1, Ordering::Relaxed))
                            else {
                                break;
                            };
                            let endpoint = target
                                .clone()
                                .and_then(|t| known(resolved, &t, || resolve(&t, env)));
                            if cancelled() {
                                break;
                            }
                            let result =
                                endpoint.map(|e| known(results, &e, || observe(&e, timeout)));
                            let _ = send.send((*index, result));
                        }
                    });
            }
            drop(send);
            while let Ok(first) = receive.recv() {
                let round = std::iter::once(first).chain(receive.try_iter()).collect();
                if !cancelled() {
                    report(round);
                }
            }
        });
    }
}

fn observe(endpoint: &Endpoint, timeout: Duration) -> Observation {
    let millis = connect(endpoint, timeout);
    Observation {
        endpoint: endpoint.label(),
        millis,
        checked_at: SystemTime::now(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    type Round = Vec<(usize, Result<Observation, Skipped>)>;

    fn poll(
        poller: &mut Poller,
        targets: &[(usize, Result<Target, Skipped>)],
        env: &BTreeMap<OsString, OsString>,
    ) -> Vec<Round> {
        let mut rounds = Vec::new();
        poller.poll(
            targets,
            Duration::from_secs(60),
            Duration::from_secs(1),
            env,
            || false,
            |round| rounds.push(round),
        );
        rounds
    }

    fn results(rounds: Vec<Round>) -> BTreeMap<usize, Result<Observation, Skipped>> {
        rounds.into_iter().flatten().collect()
    }

    #[cfg(unix)]
    fn ssh_stub(body: &str) -> (tempfile::TempDir, BTreeMap<OsString, OsString>) {
        use std::os::unix::fs::PermissionsExt;

        let bin = tempfile::tempdir().expect("private bin");
        let ssh = bin.path().join("ssh");
        std::fs::write(&ssh, format!("#!/bin/sh\n{body}")).expect("ssh stub");
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o700))
            .expect("executable stub");
        let path = format!("{}:/usr/bin:/bin", bin.path().display());
        (bin, BTreeMap::from([("PATH".into(), path.into())]))
    }

    #[cfg(unix)]
    fn ssh_target(host: &str) -> Result<Target, Skipped> {
        Ok(Target::Ssh {
            user: "tester".into(),
            host: host.into(),
            port: Some(2222),
        })
    }

    #[cfg(unix)]
    #[test]
    fn a_slow_host_does_not_hold_the_others_back() {
        let socket = TcpListener::bind("127.0.0.1:0").expect("loopback listener");
        let port = socket.local_addr().expect("local address").port();
        let (_bin, env) = ssh_stub("sleep 0.5\nexit 1\n");
        let mut targets: Vec<_> = (0..6)
            .map(|i| (i, ssh_target(&format!("slow{i}"))))
            .collect();
        targets.push((6, Ok(Target::Tcp(Endpoint("127.0.0.1".into(), port)))));

        let start = Instant::now();
        let rounds = poll(&mut Poller::default(), &targets, &env);
        let took = start.elapsed();

        let first: Vec<_> = rounds[0].iter().map(|(index, _)| *index).collect();
        assert_eq!(first, [6], "the host that answered is shown at once");
        assert_eq!(results(rounds).len(), targets.len());
        assert!(took < Duration::from_secs(2), "one after another: {took:?}");
    }

    #[test]
    fn a_silent_resolver_is_given_up() {
        let start = Instant::now();
        let answer = within(Duration::from_millis(50), || {
            thread::sleep(Duration::from_secs(2));
            Some(())
        });
        assert_eq!(answer, None);
        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!(within(Duration::from_secs(5), || Some(1)), Some(1));
    }

    #[test]
    fn a_cancelled_round_reports_nothing_more() {
        let targets = [(0, Err(Skipped::Route))];
        Poller::default().poll(
            &targets,
            Duration::from_secs(60),
            Duration::from_secs(1),
            &BTreeMap::new(),
            || true,
            |round| assert!(round.is_empty(), "reported after the cancel"),
        );
    }

    #[test]
    fn rejects_proxy_routes_and_uses_the_effective_direct_ssh_endpoint() {
        assert_eq!(
            ssh_endpoint("hostname [2001:db8::1]\nport 2222\n"),
            Ok(Endpoint("2001:db8::1".into(), 2222))
        );
        assert_eq!(
            ssh_endpoint("hostname target\nport 22\nproxyjump hop\n"),
            Err(Skipped::Route)
        );
        assert_eq!(
            ssh_endpoint("hostname target\nport 22\nproxycommand ssh -W %h:%p jump\n"),
            Err(Skipped::Route)
        );
    }

    #[test]
    fn ssh_options_that_change_the_connection_are_not_probed() {
        for options in ["extra_ssh_args: '-p 42'", "use_mosh: true"] {
            let conn = crate::config::doc::load(&format!("host: 127.0.0.1\n{options}\n"))
                .expect("fixture");
            assert_eq!(target_for(&conn, "tester".into()), Err(Skipped::Options));
        }
    }

    #[cfg(unix)]
    #[test]
    fn ssh_check_connects_to_the_effective_local_endpoint() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("loopback listener");
        let port = listener.local_addr().expect("local address").port();
        let (_bin, env) = ssh_stub(&format!(
            "[ \"$*\" = '-G -p 2222 -- tester@smoke-alias' ] || exit 1\n\
             printf 'hostname 127.0.0.1\\nport {port}\\nproxyjump none\\n'\n"
        ));
        let targets = [(0, ssh_target("smoke-alias"))];

        let results = results(poll(&mut Poller::default(), &targets, &env));
        let hit = results[&0].as_ref().expect("ssh config resolved");
        assert_eq!(hit.endpoint, format!("127.0.0.1:{port}"));
        assert!(
            hit.millis.is_some(),
            "the resolved listener was not reachable"
        );
    }

    #[test]
    fn direct_tcp_check_reuses_the_observation_for_duplicate_endpoints() {
        let socket = TcpListener::bind("127.0.0.1:0").expect("loopback listener");
        let port = socket.local_addr().expect("local address").port();
        let target = Target::Tcp(Endpoint("127.0.0.1".into(), port));
        let targets = [(0, Ok(target.clone())), (1, Ok(target))];
        let results = results(poll(&mut Poller::default(), &targets, &BTreeMap::new()));
        let a = results[&0].as_ref().expect("first observation");
        let b = results[&1].as_ref().expect("second observation");
        assert!(a.millis.is_some());
        assert_eq!(a.checked_at, b.checked_at);
    }
}
