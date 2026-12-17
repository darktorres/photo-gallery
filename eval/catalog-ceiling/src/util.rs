//! The feed (parallel generators routing MFT-order chunks to per-shard receivers, which take them back in order) and the
//! process measurements.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use pg_model::bytes::ByteUnits;

use crate::gen::{Dataset, Rec};

pub const CHUNK: u64 = 32_768;

/// Senders and receivers for `shards` consumers, each bounded.
pub fn channels(shards: usize) -> (Vec<SyncSender<(u64, Vec<Rec>)>>, Vec<Receiver<(u64, Vec<Rec>)>>) {
    (0..shards).map(|_| sync_channel(16)).unzip()
}

/// Generates every chunk on `gens` threads and sends each shard its records of each chunk (an empty vector when it has
/// none, so a receiver can take the chunks back in order). Returns when all are sent.
pub fn feed(ds: &Dataset, shard_of: &[u32], gens: usize, sinks: Vec<SyncSender<(u64, Vec<Rec>)>>) {
    let chunks = ds.n.div_ceil(CHUNK);
    let next = AtomicU64::new(0);
    std::thread::scope(|s| {
        for _ in 0..gens {
            let sinks = sinks.clone();
            let next = &next;
            s.spawn(move || {
                loop {
                    let c = next.fetch_add(1, Ordering::Relaxed);
                    if c >= chunks {
                        break;
                    }
                    let recs = ds.records(c * CHUNK, ((c + 1) * CHUNK).min(ds.n));
                    let mut per: Vec<Vec<Rec>> = (0..sinks.len()).map(|_| Vec::new()).collect();
                    for r in recs {
                        per[shard_of[r.folder as usize] as usize].push(r);
                    }
                    for (sink, v) in sinks.iter().zip(per) {
                        if sink.send((c, v)).is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
}

/// A receiver's chunks back in chunk order.
pub struct Ordered {
    rx: Receiver<(u64, Vec<Rec>)>,
    next: u64,
    pending: BTreeMap<u64, Vec<Rec>>,
}

impl Ordered {
    pub fn new(rx: Receiver<(u64, Vec<Rec>)>) -> Ordered {
        Ordered { rx, next: 0, pending: BTreeMap::new() }
    }
}

impl Iterator for Ordered {
    type Item = Vec<Rec>;
    fn next(&mut self) -> Option<Vec<Rec>> {
        loop {
            if let Some(v) = self.pending.remove(&self.next) {
                self.next += 1;
                return Some(v);
            }
            match self.rx.recv() {
                Ok((c, v)) => {
                    self.pending.insert(c, v);
                }
                Err(_) => {
                    assert!(self.pending.is_empty(), "chunks left out of order");
                    return None;
                }
            }
        }
    }
}

/// The process's CPU time (user + kernel), in seconds.
pub fn cpu_seconds() -> f64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut a, mut b, mut k, mut u) = (z, z, z, z);
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u) };
    let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7;
    t(k) + t(u)
}

/// The process's peak private bytes, in MiB.
pub fn peak_private_mib() -> f64 {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    c.PeakPagefileUsage as f64 / f64::MIB
}

/// A job object holding this process and everything it starts (a Postgres server started through pg_ctl, whose own
/// job nests under it), so CPU time, peak committed memory and bytes written cover the server too.
pub struct Job(windows_sys::Win32::Foundation::HANDLE);

unsafe impl Send for Job {}
unsafe impl Sync for Job {}

pub struct JobTotals {
    pub cpu_s: f64,
    pub peak_mib: f64,
    pub written_gib: f64,
    pub processes: u32,
}

impl Job {
    pub fn enter() -> Job {
        use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            assert!(!h.is_null(), "CreateJobObjectW");
            assert!(AssignProcessToJobObject(h, GetCurrentProcess()) != 0, "AssignProcessToJobObject");
            Job(h)
        }
    }

    pub fn totals(&self) -> JobTotals {
        use windows_sys::Win32::System::JobObjects::{
            JOBOBJECT_BASIC_AND_IO_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectBasicAndIoAccountingInformation, JobObjectExtendedLimitInformation, QueryInformationJobObject,
        };
        unsafe {
            let mut acc: JOBOBJECT_BASIC_AND_IO_ACCOUNTING_INFORMATION = std::mem::zeroed();
            let ok = QueryInformationJobObject(
                self.0,
                JobObjectBasicAndIoAccountingInformation,
                &mut acc as *mut _ as *mut _,
                std::mem::size_of_val(&acc) as u32,
                std::ptr::null_mut(),
            );
            assert!(ok != 0, "QueryInformationJobObject accounting");
            let mut ext: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            let ok = QueryInformationJobObject(
                self.0,
                JobObjectExtendedLimitInformation,
                &mut ext as *mut _ as *mut _,
                std::mem::size_of_val(&ext) as u32,
                std::ptr::null_mut(),
            );
            assert!(ok != 0, "QueryInformationJobObject limits");
            JobTotals {
                cpu_s: (acc.BasicInfo.TotalUserTime + acc.BasicInfo.TotalKernelTime) as f64 / 1e7,
                peak_mib: ext.PeakJobMemoryUsed as f64 / f64::MIB,
                written_gib: acc.IoInfo.WriteTransferCount as f64 / f64::GIB,
                processes: acc.BasicInfo.TotalProcesses,
            }
        }
    }
}

/// The bytes of the files under `path`.
pub fn dir_bytes(path: &Path) -> u64 {
    let Ok(meta) = std::fs::metadata(path) else { return 0 };
    if meta.is_file() {
        return meta.len();
    }
    std::fs::read_dir(path)
        .map(|it| it.filter_map(|e| e.ok()).map(|e| dir_bytes(&e.path())).sum())
        .unwrap_or(0)
}

/// Sample indexes for the read-back: `count` record indexes spread over the volume.
pub fn sample(n: u64, count: u64, salt: u64) -> Vec<u64> {
    (0..count).map(|j| crate::gen::mix(j ^ salt) % n).collect()
}
