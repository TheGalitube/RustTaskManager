//! Immutable snapshots passed from the monitoring worker to the UI.
//!
//! `Option` means "not available on this system or without administrator rights" and is
//! shown as N/A, never as zero.
pub use crate::platform::windows::process::ProcKey;
use crate::platform::windows::{
    disk::DriveInfo, icons::IconPixels, kmt::Sensors, netif::Adapter, nvml::NvReading, process::Arch,
    smbios::MemoryModules, sysinfo::CpuInfo, sysinfo::MemoryStatus,
};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, PartialOrd, Ord, Hash)]
pub enum Category {
    App,
    #[default]
    Background,
    Windows,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, PartialOrd, Ord)]
pub enum Status {
    #[default]
    Running,
    Suspended,
    NotResponding,
    Efficiency,
}

impl Status {
    pub fn key(self) -> &'static str {
        match self {
            Self::Running => "status.running",
            Self::Suspended => "status.suspended",
            Self::NotResponding => "status.hung",
            Self::Efficiency => "status.efficiency",
        }
    }
}

/// Process facts that never change; resolved in the background and then shared.
#[derive(Default, Debug)]
pub struct Meta {
    /// False until the background resolver has looked at the process.
    pub resolved: bool,
    pub path: Option<Arc<str>>,
    pub command_line: Option<String>,
    pub description: String,
    pub publisher: String,
    pub user: Option<Arc<str>>,
    pub elevated: Option<bool>,
    pub arch: Arch,
    pub critical: bool,
    pub package: Option<String>,
    pub icon: Option<Arc<IconPixels>>,
}

#[derive(Clone, Debug, Default)]
pub struct Proc {
    pub key: ProcKey,
    pub parent: u32,
    pub name: Arc<str>,
    pub meta: Arc<Meta>,
    pub category: Category,
    pub status: Status,
    pub session: u32,
    pub threads: u32,
    pub handles: u32,
    pub base_priority: i32,
    /// Percent of the whole machine, 0–100.
    pub cpu: f32,
    /// 100 ns units.
    pub cpu_time: i64,
    pub ws_private: u64,
    pub ws: u64,
    pub peak_ws: u64,
    pub commit: u64,
    pub peak_commit: u64,
    pub paged_pool: u64,
    pub nonpaged_pool: u64,
    pub io_read: u64,
    pub io_write: u64,
    pub io_other: u64,
    pub io_read_ops: u64,
    pub io_write_ops: u64,
    /// Bytes per second over all I/O (files, pipes, devices, network).
    pub io_rate: f64,
    /// Physical disk bytes per second.
    pub disk_rate: Option<f64>,
    /// Network bytes per second.
    pub net_rate: Option<f64>,
    pub gpu: Option<f32>,
    /// Index into [`Snapshot::gpus`] and engine name.
    pub gpu_engine: Option<(u8, Arc<str>)>,
    pub gpu_dedicated: Option<u64>,
    pub gpu_shared: Option<u64>,
    /// Main window, if the process has one.
    pub window: Option<Arc<Window>>,
}

#[derive(Debug, Default)]
pub struct Window {
    pub hwnd: isize,
    pub title: String,
}

impl Proc {
    /// Friendly name: file description, falling back to the image name.
    pub fn display_name(&self) -> &str {
        if self.meta.description.is_empty() { &self.name } else { &self.meta.description }
    }
}

#[derive(Clone, Default, Debug)]
pub struct CpuSample {
    pub total: f32,
    /// Share spent in the kernel.
    pub kernel: f32,
    pub cores: Vec<f32>,
    pub mhz: Option<u32>,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct MemorySample {
    pub status: MemoryStatus,
    pub installed: Option<u64>,
    pub compressed: Option<u64>,
    pub modified: Option<u64>,
    pub standby: Option<u64>,
    pub free: Option<u64>,
}

impl MemorySample {
    pub fn used(&self) -> u64 {
        self.status.total.saturating_sub(self.status.available)
    }
    pub fn percent(&self) -> f32 {
        if self.status.total == 0 { 0.0 } else { (self.used() as f64 / self.status.total as f64 * 100.0) as f32 }
    }
    pub fn cached(&self) -> Option<u64> {
        Some(self.standby? + self.modified?)
    }
}

#[derive(Clone, Default, Debug)]
pub struct DiskSample {
    pub info: Arc<DriveInfo>,
    pub active: f32,
    pub read_rate: f64,
    pub write_rate: f64,
    /// Milliseconds per transfer; `None` when nothing was transferred.
    pub response_ms: Option<f32>,
    pub queue: u32,
    pub temperature: Option<f32>,
    pub health: Option<u8>,
}

#[derive(Clone, Default, Debug)]
pub struct NetSample {
    pub info: Arc<Adapter>,
    pub recv_rate: f64,
    pub send_rate: f64,
    pub received: u64,
    pub sent: u64,
    pub link_bps: u64,
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct GpuInfo {
    pub luid: u64,
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    pub dedicated_total: u64,
    pub shared_total: u64,
    pub driver: String,
    pub feature_level: Option<&'static str>,
}

#[derive(Clone, Default, Debug)]
pub struct GpuSample {
    pub info: Arc<GpuInfo>,
    /// Busiest engine, the way Windows Task Manager reports it.
    pub utilization: Option<f32>,
    /// `(engine type, percent)`, sorted by name; several engines of a type report the busiest.
    pub engines: Vec<(Arc<str>, f32)>,
    pub dedicated: Option<u64>,
    pub shared: Option<u64>,
    pub sensors: Sensors,
    pub nv: Option<NvReading>,
}

impl GpuSample {
    pub fn engine(&self, kind: &str) -> Option<f32> {
        self.engines.iter().find(|(n, _)| &**n == kind).map(|(_, v)| *v)
    }
    pub fn temperature(&self) -> Option<f32> {
        self.sensors.temperature.or(self.nv.and_then(|n| n.temperature))
    }
}

/// Facts that are read once at start-up.
#[derive(Clone, Default, Debug)]
pub struct Machine {
    pub cpu: CpuInfo,
    pub memory: Option<MemoryModules>,
    pub os: (String, String, u32),
    pub elevated: bool,
}

#[derive(Clone, Default, Debug)]
pub struct Snapshot {
    /// Increases with every sample.
    pub seq: u64,
    /// Seconds between this sample and the previous one.
    pub interval: f64,
    /// FILETIME of the sample.
    pub time: i64,
    pub uptime_ms: u64,
    pub machine: Arc<Machine>,
    pub procs: Arc<Vec<Proc>>,
    pub cpu: CpuSample,
    pub memory: MemorySample,
    pub disks: Vec<DiskSample>,
    pub nets: Vec<NetSample>,
    pub gpus: Vec<GpuSample>,
    /// True when per-process physical disk / network figures are available.
    pub has_disk: bool,
    pub has_net: bool,
}

impl Snapshot {
    pub fn find(&self, key: ProcKey) -> Option<&Proc> {
        self.procs.iter().find(|p| p.key == key)
    }

    pub fn by_pid(&self, pid: u32) -> Option<&Proc> {
        self.procs.iter().find(|p| p.key.pid == pid)
    }

    /// `root` and everything started by it, parents first. Guards against reused parent PIDs.
    pub fn descendants(&self, root: ProcKey) -> Vec<ProcKey> {
        let mut out = vec![root];
        let mut i = 0;
        while i < out.len() {
            let parent = out[i];
            for p in self.procs.iter() {
                if p.parent == parent.pid
                    && p.key.create_time >= parent.create_time
                    && p.key.pid != 0
                    && !out.contains(&p.key)
                {
                    out.push(p.key);
                }
            }
            i += 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, parent: u32, t: i64) -> Proc {
        Proc { key: ProcKey { pid, create_time: t }, parent, ..Default::default() }
    }

    #[test]
    fn descendants_ignore_reused_pids() {
        // 30 claims parent 10 but is older than it: its real parent is long gone.
        let s = Snapshot {
            procs: Arc::new(vec![p(10, 1, 100), p(20, 10, 110), p(21, 20, 120), p(30, 10, 50)]),
            ..Default::default()
        };
        let d: Vec<u32> = s.descendants(ProcKey { pid: 10, create_time: 100 }).iter().map(|k| k.pid).collect();
        assert_eq!(d, [10, 20, 21]);
    }

    #[test]
    fn descendants_terminate_on_cycles() {
        let s = Snapshot { procs: Arc::new(vec![p(1, 2, 5), p(2, 1, 5)]), ..Default::default() };
        assert_eq!(s.descendants(ProcKey { pid: 1, create_time: 5 }).len(), 2);
    }
}
