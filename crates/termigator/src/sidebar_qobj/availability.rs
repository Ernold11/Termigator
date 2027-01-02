use std::collections::BTreeSet;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, UNIX_EPOCH};

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use serde_json::{Map, json};
use termigator_core::config::doc::Value;
use termigator_core::config::model::value_str;
use termigator_core::connectivity::availability::{self, MAX_TARGETS, Poller, Skipped, Target};
use termigator_core::credentials::apply_credential;
use termigator_core::hosts::{self, HostList, RowKind};

use super::qobject;

#[derive(Clone, PartialEq, Eq)]
struct Plan {
    interval: Duration,
    timeout: Duration,
    targets: Vec<(usize, Result<Target, Skipped>)>,
}

impl Plan {
    fn for_visible_rows(cfg: &Value, list: &HostList, open_hosts: &[usize]) -> Option<Self> {
        let interval = availability::interval(cfg)?;
        let timeout = hosts::probe_timeout(cfg).min(Duration::from_secs(3));
        let Some(Value::Seq(connections)) = cfg.get("connections") else {
            return Some(Self {
                interval,
                timeout,
                targets: Vec::new(),
            });
        };
        let credentials = match cfg.get("credentials") {
            Some(Value::Seq(items)) => items.as_slice(),
            _ => &[],
        };
        let mut seen: BTreeSet<_> = open_hosts.iter().copied().collect();
        let targets = (0..list.row_count())
            .filter_map(|row| list.view(i32::try_from(row).ok()?))
            .filter(|view| view.row.kind == RowKind::Connection && seen.insert(view.row.index))
            .filter_map(|view| {
                let index = view.row.index;
                let conn = connections.get(index)?;
                let user = apply_credential(conn, credentials)
                    .get("user")
                    .map(value_str)
                    .unwrap_or_default();
                Some((
                    index,
                    availability::target_for(conn, user.trim().to_owned()),
                ))
            })
            .take(MAX_TARGETS)
            .collect();
        Some(Self {
            interval,
            timeout,
            targets,
        })
    }
}

#[derive(Default)]
pub(super) struct Worker {
    channel: Option<Sender<Request>>,
    generation: Arc<AtomicU64>,
    plan: Option<Plan>,
}

struct Request {
    generation: u64,
    plan: Option<Plan>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
    }
}

impl Worker {
    fn start(
        &mut self,
        qt: cxx_qt::CxxQtThread<qobject::HostListModel>,
    ) -> Option<Sender<Request>> {
        let (send, receive) = mpsc::channel::<Request>();
        let generation = self.generation.clone();
        std::thread::Builder::new()
            .name("termigator-host-availability".to_owned())
            .spawn(move || {
                let env = crate::gate_start::probe_env(&std::env::vars_os().collect());
                let mut poller = Poller::default();
                // The list takes all results of the current request at once.
                let (mut shown, mut statuses) = (0, Map::new());
                let Ok(mut request) = receive.recv() else {
                    return;
                };
                loop {
                    if let Some(latest) = receive.try_iter().last() {
                        request = latest;
                    }
                    let Some(plan) = request.plan.as_ref().filter(|p| !p.targets.is_empty()) else {
                        let Ok(next) = receive.recv() else { break };
                        request = next;
                        continue;
                    };
                    let token = request.generation;
                    let cancelled = || generation.load(Ordering::Relaxed) != token;
                    if shown != token {
                        shown = token;
                        statuses.clear();
                    }
                    poller.poll(&plan.targets, plan.interval, plan.timeout, &env, cancelled, |round| {
                        statuses.extend(round.into_iter().map(|(index, result)| {
                            let status = match result {
                                Ok(observation) => {
                                    let checked = observation.checked_at.duration_since(UNIX_EPOCH).unwrap_or_default();
                                    json!({
                                        "endpoint": observation.endpoint,
                                        "millis": observation.millis,
                                        "expires": (checked + plan.interval * 2).as_millis() as u64,
                                    })
                                }
                                Err(reason) => json!({"reason": reason.id()}),
                            };
                            (index.to_string(), status)
                        }));
                        let all = json!(statuses);
                        let _ = qt.queue(move |mut model| {
                            if model.rust().availability.generation.load(Ordering::Relaxed) == token {
                                model.as_mut().availability_changed(crate::qml_variant::from_json(&all), true);
                            }
                        });
                    });
                    match receive.recv_timeout(plan.interval) {
                        Ok(next) => request = next,
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
            .ok()?;
        Some(send)
    }
}

impl qobject::HostListModel {
    pub(super) fn watch_availability(mut self: Pin<&mut Self>, active: bool, open_hosts: &QString) {
        let open_hosts: Vec<usize> =
            serde_json::from_str(&open_hosts.to_string()).unwrap_or_default();
        let plan = active
            .then(|| {
                self.with_list(|list, app| Plan::for_visible_rows(&app.cfg, list, &open_hosts))
            })
            .flatten();
        let qt = self.qt_thread();
        let enabled = plan.is_some();
        {
            let worker = &mut self.as_mut().rust_mut().availability;
            if worker.plan == plan {
                return;
            }
            if enabled && worker.channel.is_none() {
                worker.channel = worker.start(qt);
            }
            let generation = worker.generation.fetch_add(1, Ordering::Relaxed) + 1;
            if let Some(channel) = &worker.channel {
                let _ = channel.send(Request {
                    generation,
                    plan: plan.clone(),
                });
            }
            worker.plan = plan;
        }
        self.availability_changed(crate::qml_variant::from_json(&json!({})), enabled);
    }
}
