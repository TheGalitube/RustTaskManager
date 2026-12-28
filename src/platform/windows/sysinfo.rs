//! Static CPU/OS facts and system-wide memory figures.
use super::{AlignedBuf, registry::*};
use windows_sys::Win32::System::Power::{CallNtPowerInformation, PROCESSOR_POWER_INFORMATION, ProcessorInformation};
use windows_sys::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows_sys::Win32::System::SystemInformation::*;
use windows_sys::Win32::System::Threading::{IsProcessorFeaturePresent, PF_VIRT_FIRMWARE_ENABLED};

#[derive(Clone, Default, Debug)]
pub struct CpuInfo {
    pub name: String,
    pub base_mhz: u32,
    pub sockets: u32,
    pub cores: u32,
    pub logical: u32,
    /// Total bytes per cache level (L1 includes data and instruction caches).
    pub l1: u64,
    pub l2: u64,
    pub l3: u64,
    pub virtualization: bool,
    pub hypervisor: bool,
}

pub fn cpu_info() -> CpuInfo {
    let mut c = CpuInfo::default();
    if let Ok(k) = Key::open(Hive::LocalMachine, "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0") {
        c.name = k.string("ProcessorNameString").unwrap_or_default().trim().to_owned();
        c.base_mhz = k.dword("~MHz").unwrap_or(0);
    }
    let n = std::thread::available_parallelism().map_or(1, |n| n.get());
    unsafe {
        let mut p: Vec<PROCESSOR_POWER_INFORMATION> = vec![std::mem::zeroed(); n.max(64)];
        let bytes = (p.len() * size_of::<PROCESSOR_POWER_INFORMATION>()) as u32;
        if CallNtPowerInformation(ProcessorInformation, std::ptr::null(), 0, p.as_mut_ptr().cast(), bytes) == 0
            && p[0].MaxMhz > 0
        {
            c.base_mhz = p[0].MaxMhz;
        }

        let mut len = 0;
        GetLogicalProcessorInformationEx(RelationAll, std::ptr::null_mut(), &mut len);
        let mut buf = AlignedBuf::with_bytes(len as usize);
        if GetLogicalProcessorInformationEx(RelationAll, buf.as_mut_ptr(), &mut len) != 0 {
            let mut off = 0;
            while off < len as usize {
                let r = &*buf.as_ptr::<u8>().add(off).cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>();
                match r.Relationship {
                    RelationProcessorPackage => c.sockets += 1,
                    RelationProcessorCore => {
                        c.cores += 1;
                        let p = &r.Anonymous.Processor;
                        let groups = std::slice::from_raw_parts(p.GroupMask.as_ptr(), p.GroupCount as usize);
                        c.logical += groups.iter().map(|g| g.Mask.count_ones()).sum::<u32>();
                    }
                    RelationCache => {
                        let k = &r.Anonymous.Cache;
                        match k.Level {
                            1 => c.l1 += u64::from(k.CacheSize),
                            2 => c.l2 += u64::from(k.CacheSize),
                            3 => c.l3 += u64::from(k.CacheSize),
                            _ => {}
                        }
                    }
                    _ => {}
                }
                off += r.Size as usize;
            }
        }
        // With a hypervisor running, Windows no longer reports the firmware flag.
        c.hypervisor = std::arch::x86_64::__cpuid(1).ecx & (1 << 31) != 0;
        c.virtualization = c.hypervisor || IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED) != 0;
    }
    c
}

pub fn uptime_ms() -> u64 {
    unsafe { GetTickCount64() }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct MemoryStatus {
    pub total: u64,
    pub available: u64,
    pub committed: u64,
    pub commit_limit: u64,
    pub paged_pool: u64,
    pub nonpaged_pool: u64,
    pub handles: u32,
    pub processes: u32,
    pub threads: u32,
}

pub fn memory_status() -> Option<MemoryStatus> {
    unsafe {
        let mut p: PERFORMANCE_INFORMATION = std::mem::zeroed();
        if GetPerformanceInfo(&mut p, size_of_val(&p) as u32) == 0 {
            return None;
        }
        let pg = p.PageSize as u64;
        Some(MemoryStatus {
            total: p.PhysicalTotal as u64 * pg,
            available: p.PhysicalAvailable as u64 * pg,
            committed: p.CommitTotal as u64 * pg,
            commit_limit: p.CommitLimit as u64 * pg,
            paged_pool: p.KernelPaged as u64 * pg,
            nonpaged_pool: p.KernelNonpaged as u64 * pg,
            handles: p.HandleCount,
            processes: p.ProcessCount,
            threads: p.ThreadCount,
        })
    }
}

/// Memory modules as installed, including what the firmware reserves.
pub fn installed_memory() -> Option<u64> {
    let mut kb = 0u64;
    (unsafe { GetPhysicallyInstalledSystemMemory(&mut kb) } != 0).then_some(kb * 1024)
}

/// e.g. ("Windows 11 Pro", "25H2", 26200)
pub fn os_version() -> (String, String, u32) {
    let Ok(k) = Key::open(Hive::LocalMachine, "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion") else {
        return Default::default();
    };
    let build: u32 = k.string("CurrentBuildNumber").and_then(|b| b.parse().ok()).unwrap_or(0);
    let mut name = k.string("ProductName").unwrap_or_default();
    // Windows 11 still calls itself "Windows 10" in this value.
    if build >= 22000 {
        name = name.replace("Windows 10", "Windows 11");
    }
    (name, k.string("DisplayVersion").unwrap_or_default(), build)
}

pub fn is_german() -> bool {
    use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
    (unsafe { GetUserDefaultUILanguage() } & 0x3FF) == 0x07
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_topology_is_plausible() {
        let c = cpu_info();
        assert!(!c.name.is_empty() && c.base_mhz > 0 && c.sockets >= 1);
        assert!(c.cores >= c.sockets && c.logical >= c.cores);
        assert!(c.l1 > 0 && c.l2 > 0);
    }

    #[test]
    fn memory_is_plausible() {
        let m = memory_status().unwrap();
        assert!(m.available < m.total && m.committed <= m.commit_limit);
        assert!(m.processes > 10 && m.threads > m.processes);
        if let Some(i) = installed_memory() {
            assert!(i >= m.total);
        }
    }
}
