//! Resource metrics (CPU, memory, network) and folder sizes.

use std::time::Instant;

use crate::remote::listing::{parse_df_space, remote_join};
use crate::remote::local_list::DirSizeCancel;

use super::{FilesCtx, FilesEffect, FilesService, SideStat, local_path};

/// Resource metrics of the active host or this computer: CPU usage percent (0-100),
/// memory used / total in GiB, free / total disk in GiB, network rates in bytes per second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResourceStats {
    pub cpu: f64,
    pub ram_used: f64,
    pub ram_total: f64,
    pub disk_free: f64,
    pub disk_total: f64,
    pub net_rx: f64,
    pub net_tx: f64,
}

impl ResourceStats {
    /// The JSON QML reads: `{cpu, ramUsed, ramTotal, diskFree, diskTotal, netRx, netTx}`.
    pub fn json(&self) -> String {
        serde_json::json!({
            "cpu": self.cpu,
            "ramUsed": self.ram_used,
            "ramTotal": self.ram_total,
            "diskFree": self.disk_free,
            "diskTotal": self.disk_total,
            "netRx": self.net_rx,
            "netTx": self.net_tx,
        })
        .to_string()
    }
}

fn round_to(v: f64, places: i32) -> f64 {
    let factor = 10_f64.powi(places);
    (v * factor).round() / factor
}

/// `(MemTotal, MemAvailable)` in KiB from `/proc/meminfo` lines.
fn parse_meminfo(text: &str) -> Option<(u64, u64)> {
    let mut total = None;
    let mut avail = None;
    // Kernels before 3.14 and WSL1 report no MemAvailable: free memory and the caches instead.
    let mut reclaimable = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total = rest.split_whitespace().next()?.parse::<u64>().ok();
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail = rest.split_whitespace().next()?.parse::<u64>().ok();
        } else if let Some(rest) = ["MemFree:", "Buffers:", "Cached:"]
            .iter()
            .find_map(|k| line.strip_prefix(k))
        {
            let kb = rest.split_whitespace().next()?.parse::<u64>().ok()?;
            reclaimable = Some(reclaimable.unwrap_or(0u64).saturating_add(kb));
        }
    }
    Some((total?, avail.or(reclaimable)?))
}

/// Raw counters of one local read: `/proc/stat` CPU jiffies and `/proc/net/dev` byte totals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceCounters {
    pub cpu_idle: u64,
    pub cpu_total: u64,
    pub net_rx: u64,
    pub net_tx: u64,
}

/// One local resource read: its raw counters, memory, disk and the moment it was taken.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalResourceSample {
    pub counters: ResourceCounters,
    pub total_kb: u64,
    pub avail_kb: u64,
    pub disk_free: u64,
    pub disk_total: u64,
    pub at: Instant,
}

fn stats_from(
    cpu: f64,
    net_rx: f64,
    net_tx: f64,
    total_kb: u64,
    avail_kb: u64,
    disk_free: u64,
    disk_total: u64,
) -> ResourceStats {
    let kib_per_gib = 1024.0 * 1024.0;
    let gib = 1024.0 * 1024.0 * 1024.0;
    ResourceStats {
        cpu: round_to(cpu, 1),
        ram_used: round_to(total_kb.saturating_sub(avail_kb) as f64 / kib_per_gib, 1),
        ram_total: round_to(total_kb as f64 / kib_per_gib, 1),
        disk_free: round_to(disk_free as f64 / gib, 1),
        disk_total: round_to(disk_total as f64 / gib, 1),
        net_rx: round_to(net_rx, 0),
        net_tx: round_to(net_tx, 0),
    }
}

/// `(idle, total)` CPU jiffies from the first `cpu ` line of `/proc/stat` (idle includes
/// iowait; guest time is already counted in user / nice).
pub fn parse_proc_stat(text: &str) -> Option<(u64, u64)> {
    let line = text.lines().find(|l| l.starts_with("cpu "))?;
    let fields: Vec<&str> = line.split_whitespace().skip(1).collect();
    if fields.len() < 4 {
        return None;
    }
    let mut vals = [0u64; 8];
    for (i, v) in vals.iter_mut().enumerate() {
        if let Some(f) = fields.get(i) {
            *v = f.parse::<u64>().ok()?;
        }
    }
    let idle = vals[3].checked_add(vals[4])?;
    let total = vals.iter().try_fold(0u64, |a, &b| a.checked_add(b))?;
    Some((idle, total))
}

/// Summed `(rx, tx)` bytes over every interface of `/proc/net/dev`.
pub fn parse_proc_net_dev(text: &str) -> Option<(u64, u64)> {
    let mut rx = 0u64;
    let mut tx = 0u64;
    let mut any = false;
    for line in text.lines() {
        let Some((_, rest)) = line.split_once(':') else {
            continue;
        };
        let fields: Vec<&str> = rest.split_whitespace().collect();
        if fields.len() < 9 {
            continue;
        }
        let r = fields[0].parse::<u64>().ok()?;
        let t = fields[8].parse::<u64>().ok()?;
        rx = rx.checked_add(r)?;
        tx = tx.checked_add(t)?;
        any = true;
    }
    any.then_some((rx, tx))
}

/// CPU usage percent between two samples (0 when no CPU time passed).
fn cpu_percent(prev: &ResourceCounters, curr: &ResourceCounters) -> f64 {
    let total = curr.cpu_total.saturating_sub(prev.cpu_total);
    if total == 0 {
        return 0.0;
    }
    let idle = curr.cpu_idle.saturating_sub(prev.cpu_idle).min(total);
    (total - idle) as f64 * 100.0 / total as f64
}

/// Resource metrics from a local sample, with CPU and network rates against the previous one
/// (no previous sample: 0 %, 0 B/s).
pub fn local_resource_stats(
    prev: Option<&LocalResourceSample>,
    curr: &LocalResourceSample,
) -> ResourceStats {
    let (cpu, net_rx, net_tx) = match prev {
        Some(prev) => {
            let dt = curr.at.saturating_duration_since(prev.at).as_secs_f64();
            let (rx, tx) = if dt > 0.0 {
                (
                    curr.counters.net_rx.saturating_sub(prev.counters.net_rx) as f64 / dt,
                    curr.counters.net_tx.saturating_sub(prev.counters.net_tx) as f64 / dt,
                )
            } else {
                (0.0, 0.0)
            };
            (cpu_percent(&prev.counters, &curr.counters), rx, tx)
        }
        None => (0.0, 0.0, 0.0),
    };
    stats_from(
        cpu,
        net_rx,
        net_tx,
        curr.total_kb,
        curr.avail_kb,
        curr.disk_free,
        curr.disk_total,
    )
}

/// The host resource command's output (`CPU <pct>`, `NET <rx> <tx>` bytes/s, `MemTotal:` /
/// `MemAvailable:` lines and a `df -Pk` line); `None` when any part is missing or unreadable.
pub fn parse_resource_output(text: &[u8]) -> Option<ResourceStats> {
    let text = String::from_utf8_lossy(text);
    let mut cpu = None;
    let mut net = None;
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() >= 2 && fields[0] == "CPU" {
            cpu = fields[1]
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(0.0, 100.0));
        } else if fields.len() >= 3 && fields[0] == "NET" {
            let rx = fields[1]
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v >= 0.0);
            let tx = fields[2]
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite() && *v >= 0.0);
            net = rx.zip(tx);
        }
    }
    let (net_rx, net_tx) = net?;
    let (total_kb, avail_kb) = parse_meminfo(&text)?;
    let (disk_free, disk_total) = parse_df_space(text.as_bytes())?;
    Some(stats_from(
        cpu?, net_rx, net_tx, total_kb, avail_kb, disk_free, disk_total,
    ))
}

/// This computer's resource sample on Linux (`/proc/stat`, `/proc/net/dev`, `/proc/meminfo`,
/// `statvfs(cwd)`); `None` elsewhere (Windows is sampled by the app, which may call its API).
#[cfg(target_os = "linux")]
pub fn local_resource_sample(cwd: &[u8]) -> Option<LocalResourceSample> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let (cpu_idle, cpu_total) = parse_proc_stat(&stat)?;
    let net = std::fs::read_to_string("/proc/net/dev").ok()?;
    let (net_rx, net_tx) = parse_proc_net_dev(&net)?;
    let mem = std::fs::read_to_string("/proc/meminfo").ok()?;
    let (total_kb, avail_kb) = parse_meminfo(&mem)?;
    let (disk_free, disk_total) = crate::remote::local_list::disk_space(cwd)?;
    Some(LocalResourceSample {
        counters: ResourceCounters {
            cpu_idle,
            cpu_total,
            net_rx,
            net_tx,
        },
        total_kb,
        avail_kb,
        disk_free,
        disk_total,
        at: Instant::now(),
    })
}

/// Not Linux: no `/proc` (the footer shows "—").
#[cfg(not(target_os = "linux"))]
pub fn local_resource_sample(_cwd: &[u8]) -> Option<LocalResourceSample> {
    None
}

/// The exit code an adapter reports for a resource read it did not run: no shared connection.
pub const RESOURCES_NO_MASTER: i32 = -2;
pub(super) const RESOURCE_TRIES: u8 = 3;

impl FilesService {
    /// The active target's resource metrics, if known.
    pub fn resources(&self) -> Option<ResourceStats> {
        self.resources
    }

    /// Which way a host's resources are read: over the shared connection only (the default), or
    /// through the footer's own shell ([`super::footer_shell`]).
    pub fn set_footer_shell(&mut self, on: bool) {
        self.footer_shell = on;
    }

    /// Forgets the resource metrics and drops any answer in flight.
    pub(super) fn reset_resources(&mut self) -> Vec<FilesEffect> {
        self.resources_gen += 1;
        self.resources_inflight = false;
        self.resources_failures = 0;
        self.local_sample = None;
        if self.resources.take().is_some() {
            vec![FilesEffect::SetResources(None)]
        } else {
            Vec::new()
        }
    }

    /// No resource data (no target, or a command that could not start).
    pub(super) fn no_resource_data(&mut self) -> Vec<FilesEffect> {
        self.resources_inflight = false;
        self.resources = None;
        vec![FilesEffect::SetResources(None)]
    }

    /// The resource footer's setting; see [`Self::refresh_resources`].
    pub fn set_resources_enabled(&mut self, on: bool) {
        self.resources_off = !on;
    }

    /// Asks for the active target's resource metrics: this computer's through the adapter, off
    /// the window thread, a host's through one side command or the footer's own shell. One request is in flight at a time; no target clears them.
    pub fn refresh_resources(&mut self, ctx: &FilesCtx<'_>) -> Vec<FilesEffect> {
        if self.resources_off || !self.panel.has_target() || self.is_container() {
            return self.reset_resources();
        }
        if self.resources_inflight || self.resources_failures >= RESOURCE_TRIES {
            return Vec::new();
        }
        if self.is_local() {
            let cwd = if !self.panel.cwd().is_empty() {
                self.panel.cwd().to_vec()
            } else if !self.panel.start_dir().is_empty() {
                self.panel.start_dir().to_vec()
            } else {
                local_path(ctx, b"")
            };
            let generation = self.resources_gen;
            self.resources_inflight = true;
            return vec![FilesEffect::LocalResources {
                generation,
                path: cwd,
            }];
        }
        let Some(conn) = self.panel.conn().cloned() else {
            return self.no_resource_data();
        };
        let cwd = self.panel.cwd().to_vec();
        let shell = self
            .footer_shell
            .then(|| ctx.build(&conn, |o| o.footer_argv()))
            .transpose();
        let argv = ctx.build(&conn, |o| {
            if self.footer_shell {
                Ok(vec![o.resources_script(&cwd)?])
            } else {
                o.resources_argv(&cwd)
            }
        });
        let (Ok(shell), Ok(argv)) = (shell, argv) else {
            return self.no_resource_data();
        };
        let token = self.take_token();
        let generation = self.resources_gen;
        self.resources_inflight = true;
        let what = SideStat::Resources { generation };
        self.side_pending.insert(token, what.clone());
        vec![match shell {
            Some(shell) => FilesEffect::FooterRead {
                token,
                conn,
                shell,
                script: argv,
            },
            None => FilesEffect::SideRun {
                token,
                conn,
                argv,
                what,
            },
        }]
    }

    /// A local resource sample finished: CPU and network are deltas against the previous one
    /// kept here (`generation` drops stale answers).
    pub fn local_resources_done(
        &mut self,
        generation: u64,
        sample: Option<LocalResourceSample>,
    ) -> Vec<FilesEffect> {
        if generation != self.resources_gen {
            return Vec::new();
        }
        self.resources_inflight = false;
        let Some(curr) = sample else {
            // A failed read keeps the last good stats (and sample) on screen.
            return Vec::new();
        };
        let stats = local_resource_stats(self.local_sample.as_ref(), &curr);
        self.local_sample = Some(curr);
        self.resources = Some(stats);
        vec![FilesEffect::SetResources(Some(stats))]
    }

    /// Asks for the recursive size of the folder row `row` (Commander's Space on a folder):
    /// a local tree walk off the window thread or `du -sk --` on the host through a side
    /// command. A cached or already running row asks for nothing; a file row asks for nothing.
    pub fn request_dir_size(&mut self, ctx: &FilesCtx<'_>, row: i32) -> Vec<FilesEffect> {
        let Some(row) = usize::try_from(row).ok() else {
            return Vec::new();
        };
        let Some(entry) = self.entry_at(row).cloned() else {
            return Vec::new();
        };
        if !entry.is_dir
            || self.dir_sizes.contains_key(&entry.name)
            || self.dir_size_inflight.contains(&entry.name)
        {
            return Vec::new();
        }
        let cwd = self.panel.cwd().to_vec();
        if cwd.is_empty() {
            return Vec::new();
        }
        let path = remote_join(&cwd, &entry.name);
        let generation = self.dir_size_gen;
        if self.is_local() {
            let token = self.take_token();
            let cancel = DirSizeCancel::new();
            self.dir_size_inflight.insert(entry.name.clone());
            self.dir_size_local.insert(token, cancel.clone());
            return vec![FilesEffect::LocalDirSize {
                token,
                path,
                name: entry.name,
                generation,
                cancel,
            }];
        }
        let Some(conn) = self.panel.conn().cloned() else {
            return Vec::new();
        };
        self.dir_size_inflight.insert(entry.name.clone());
        self.side_start(
            ctx,
            &conn,
            SideStat::DirSize {
                generation,
                name: entry.name,
            },
            |o| o.dir_size_argv(&path),
        )
    }

    /// A local folder-size walk finished; `None` is a cancelled or unusable walk.
    pub fn dir_size_done(
        &mut self,
        token: u64,
        generation: u64,
        name: Vec<u8>,
        bytes: Option<u64>,
    ) -> Vec<FilesEffect> {
        self.dir_size_local.remove(&token);
        if generation != self.dir_size_gen {
            return Vec::new();
        }
        self.dir_size_inflight.remove(&name);
        let Some(bytes) = bytes else {
            return Vec::new();
        };
        self.dir_sizes.insert(name, bytes);
        vec![FilesEffect::DirSizeChanged]
    }

    /// Forgets computed folder sizes and stops local walks in flight; true when anything shown
    /// was cleared (the adapter then bumps `dirSizeVersion`).
    pub(super) fn reset_dir_sizes(&mut self) -> bool {
        let had = !self.dir_sizes.is_empty();
        self.dir_size_gen += 1;
        for (_, cancel) in self.dir_size_local.drain() {
            cancel.cancel();
        }
        self.dir_sizes.clear();
        self.dir_size_inflight.clear();
        had
    }
}
