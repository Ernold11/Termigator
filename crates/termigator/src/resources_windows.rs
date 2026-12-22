//! Windows: this computer's sample for the resource footer (core has no Windows API and no
//! `unsafe`; Linux reads `/proc` there).

use std::os::windows::ffi::OsStrExt as _;
use std::path::PathBuf;
use std::time::Instant;

use termigator_core::remote::files::{LocalResourceSample, ResourceCounters};
use termigator_core::remote::local_list::to_local;
use windows_sys::Win32::Foundation::{FILETIME, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfTable2, IF_TYPE_SOFTWARE_LOOPBACK, MIB_IF_TABLE2,
};
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::GetSystemTimes;

/// `HardwareInterface` and `FilterInterface` in `MIB_IF_ROW2.InterfaceAndOperStatusFlags`
/// (netioapi.h: the first two bits).
const HARDWARE_INTERFACE: u8 = 0x01;
const FILTER_INTERFACE: u8 = 0x02;

/// CPU times, network byte totals, memory, and the disk holding the panel path `cwd`: the home
/// folder's when that has none (the list of drives, a folder that is gone).
pub fn sample(cwd: &[u8]) -> Option<LocalResourceSample> {
    let (cpu_idle, cpu_total) = cpu_times()?;
    let (net_rx, net_tx) = network_bytes()?;
    let (total_kb, avail_kb) = memory_kb()?;
    let (disk_free, disk_total) = disk_space(cwd).or_else(|| dir_space(std::env::home_dir()?))?;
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

/// `(free for this user, total)` bytes of the disk holding a local panel path.
pub fn disk_space(path: &[u8]) -> Option<(u64, u64)> {
    dir_space(to_local(path).ok()?)
}

fn dir_space(dir: PathBuf) -> Option<(u64, u64)> {
    // A network folder (WSL too) must end in a separator; `join("")` adds a missing one.
    let dir = dir.join("");
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: `wide` is a NUL-terminated UTF-16 path alive for the call; the out-pointers are
    // valid `u64`s, and the last one may be null.
    let ok =
        unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
    (ok != 0).then_some((free, total))
}

/// `(idle, total)` in 100 ns units over all processors; the kernel time includes the idle time.
fn cpu_times() -> Option<(u64, u64)> {
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut idle, mut kernel, mut user) = (zero, zero, zero);
    // SAFETY: three valid, writable FILETIMEs.
    let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    (ok != 0).then(|| (ticks(idle), ticks(kernel).saturating_add(ticks(user))))
}

/// `(total, available)` physical memory in KiB.
fn memory_kb() -> Option<(u64, u64)> {
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `m` is writable and `dwLength` holds its size, as the call requires.
    let ok = unsafe { GlobalMemoryStatusEx(&mut m) };
    (ok != 0).then_some((m.ullTotalPhys / 1024, m.ullAvailPhys / 1024))
}

/// Received and sent bytes over the network interfaces. Loopback is left out, and so are the
/// filter layers (firewall, packet scheduler) that Windows lists on top of an interface: they
/// repeat its counters.
fn network_bytes() -> Option<(u64, u64)> {
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    // SAFETY: `table` is a valid out-pointer; it is set only on success.
    if unsafe { GetIfTable2(&mut table) } != NO_ERROR || table.is_null() {
        return None;
    }
    // SAFETY: on success `table` points to `NumEntries` rows starting at `Table`, declared with
    // one element; the raw pointer covers the whole allocation. They live until `FreeMibTable`,
    // after the last use of `rows`.
    let rows = unsafe {
        std::slice::from_raw_parts(
            (&raw const (*table).Table)
                .cast::<windows_sys::Win32::NetworkManagement::IpHelper::MIB_IF_ROW2>(),
            (*table).NumEntries as usize,
        )
    };
    let sum = rows
        .iter()
        .filter(|r| {
            // Real adapters only: a VPN or a virtual switch carries the same bytes again.
            r.Type != IF_TYPE_SOFTWARE_LOOPBACK
                && r.InterfaceAndOperStatusFlags._bitfield & (HARDWARE_INTERFACE | FILTER_INTERFACE)
                    == HARDWARE_INTERFACE
        })
        .fold((0u64, 0u64), |(rx, tx), r| {
            (
                rx.saturating_add(r.InOctets),
                tx.saturating_add(r.OutOctets),
            )
        });
    // SAFETY: allocated by `GetIfTable2` above and freed once; `rows` is not used after this.
    unsafe { FreeMibTable(table.cast()) };
    Some(sum)
}

#[cfg(test)]
mod tests {
    #[test]
    fn this_computer_has_metrics() {
        let first = super::sample(b"/").expect("the list of drives: the home disk");
        assert!(first.total_kb >= first.avail_kb && first.avail_kb > 0);
        assert!(first.disk_total >= first.disk_free && first.disk_total > 0);
        std::thread::sleep(std::time::Duration::from_millis(200));
        let next = super::sample(b"/C:/Windows").expect("sample");
        let (a, b) = (first.counters, next.counters);
        assert!(b.cpu_total > a.cpu_total && b.cpu_idle >= a.cpu_idle);
        assert!(b.cpu_total - a.cpu_total >= b.cpu_idle - a.cpu_idle);
        assert!(b.net_rx >= a.net_rx && b.net_tx >= a.net_tx);
    }
}
