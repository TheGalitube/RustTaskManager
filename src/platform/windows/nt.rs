//! `NtQuerySystemInformation`: one call returns every process without opening any of them.
use super::{AlignedBuf, Result, WinError};
use windows_sys::Wdk::System::SystemInformation::NtQuerySystemInformation;
use windows_sys::Win32::Foundation::{RtlNtStatusToDosError, STATUS_INFO_LENGTH_MISMATCH, UNICODE_STRING};

const SYSTEM_PERFORMANCE_INFORMATION: i32 = 2;
const SYSTEM_PROCESS_INFORMATION: i32 = 5;
const SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION: i32 = 8;
const SYSTEM_PROCESS_ID_INFORMATION: i32 = 88;
/// Like `SYSTEM_PROCESS_INFORMATION` plus physical disk counters. Administrators only.
const SYSTEM_FULL_PROCESS_INFORMATION: i32 = 148;

/// Layout of `SYSTEM_PROCESS_INFORMATION` with the fields the SDK header hides.
#[repr(C)]
struct Spi {
    next: u32,
    threads: u32,
    ws_private: i64,
    hard_faults: u32,
    threads_high_watermark: u32,
    cycles: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    name: UNICODE_STRING,
    base_priority: i32,
    pid: usize,
    parent_pid: usize,
    handles: u32,
    session: u32,
    unique_key: usize,
    peak_virtual: usize,
    virtual_size: usize,
    page_faults: u32,
    peak_ws: usize,
    ws: usize,
    peak_paged_pool: usize,
    paged_pool: usize,
    peak_nonpaged_pool: usize,
    nonpaged_pool: usize,
    pagefile: usize,
    peak_pagefile: usize,
    private_bytes: usize,
    io: [i64; 6],
}

#[repr(C)]
struct Sti {
    times: [i64; 3],
    wait_time: u32,
    start: usize,
    client: [usize; 2],
    priority: i32,
    base_priority: i32,
    context_switches: u32,
    state: u32,
    wait_reason: u32,
}

/// `SYSTEM_EXTENDED_THREAD_INFORMATION` = `Sti` plus seven pointers.
const EXTENDED_THREAD_SIZE: usize = size_of::<Sti>() + 7 * 8;
const STATE_WAITING: u32 = 5;
const REASON_SUSPENDED: u32 = 5;

/// Counters of one process as reported by the kernel. All values are cumulative or instantaneous.
#[derive(Clone, Copy, Default, Debug)]
pub struct RawProcess {
    pub pid: u32,
    pub parent_pid: u32,
    pub create_time: i64,
    pub session: u32,
    pub threads: u32,
    pub handles: u32,
    pub base_priority: i32,
    /// Kernel + user time, 100 ns units.
    pub cpu_time: i64,
    pub ws_private: u64,
    pub ws: u64,
    pub peak_ws: u64,
    pub private_bytes: u64,
    pub peak_private: u64,
    pub paged_pool: u64,
    pub nonpaged_pool: u64,
    pub io_read: u64,
    pub io_write: u64,
    pub io_other: u64,
    pub io_read_ops: u64,
    pub io_write_ops: u64,
    /// Physical disk bytes (read, written). Only available to administrators.
    pub disk: Option<(u64, u64)>,
    pub suspended: bool,
}

/// Reusable process enumerator; the kernel buffer is kept between calls.
pub struct ProcessEnumerator {
    buf: AlignedBuf,
    full: bool,
}

impl Default for ProcessEnumerator {
    fn default() -> Self {
        // Try the privileged class first; the first refusal switches it off for good.
        Self { buf: AlignedBuf::with_bytes(512 * 1024), full: true }
    }
}

impl ProcessEnumerator {
    pub fn has_physical_disk(&self) -> bool {
        self.full
    }

    fn query(&mut self) -> Result<()> {
        loop {
            let class = if self.full { SYSTEM_FULL_PROCESS_INFORMATION } else { SYSTEM_PROCESS_INFORMATION };
            let mut need = 0u32;
            let status =
                unsafe { NtQuerySystemInformation(class, self.buf.as_mut_ptr(), self.buf.len() as u32, &mut need) };
            if status == STATUS_INFO_LENGTH_MISMATCH {
                // Processes may appear between the two calls, hence the slack.
                let want = need as usize + 64 * 1024;
                self.buf.ensure(want.max(self.buf.len() * 5 / 4));
            } else if status < 0 {
                if !self.full {
                    return Err(WinError(unsafe { RtlNtStatusToDosError(status) }));
                }
                self.full = false;
            } else {
                return Ok(());
            }
        }
    }

    /// Calls `f` with the counters and UTF-16 image name of each process.
    pub fn for_each(&mut self, mut f: impl FnMut(RawProcess, &[u16])) -> Result<()> {
        self.query()?;
        let base = self.buf.as_ptr::<u8>();
        let mut offset = 0usize;
        loop {
            // SAFETY: the kernel wrote a chain of `Spi` records, each followed by its threads.
            // With administrator rights a SID and a package name follow as well, so the next
            // record can start at any even address.
            unsafe {
                let p = base.add(offset).cast::<Spi>().read_unaligned();
                let threads_ptr = base.add(offset + size_of::<Spi>());
                let stride = if self.full { EXTENDED_THREAD_SIZE } else { size_of::<Sti>() };
                let suspended = p.threads > 0
                    && (0..p.threads as usize).all(|i| {
                        let t = threads_ptr.add(i * stride).cast::<Sti>().read_unaligned();
                        t.state == STATE_WAITING && t.wait_reason == REASON_SUSPENDED
                    });
                let disk = self.full.then(|| {
                    let d = threads_ptr.add(p.threads as usize * stride).cast::<u64>();
                    (d.read_unaligned(), d.add(1).read_unaligned())
                });
                let name = if p.name.Buffer.is_null() {
                    &[][..]
                } else {
                    std::slice::from_raw_parts(p.name.Buffer, p.name.Length as usize / 2)
                };
                // The administrator format holds the full path instead of the file name.
                let name = name.rsplit(|c| *c == u16::from(b'\\')).next().unwrap_or(name);
                f(
                    RawProcess {
                        pid: p.pid as u32,
                        parent_pid: p.parent_pid as u32,
                        create_time: p.create_time,
                        session: p.session,
                        threads: p.threads,
                        handles: p.handles,
                        base_priority: p.base_priority,
                        cpu_time: p.kernel_time + p.user_time,
                        ws_private: p.ws_private.max(0) as u64,
                        ws: p.ws as u64,
                        peak_ws: p.peak_ws as u64,
                        private_bytes: p.private_bytes as u64,
                        peak_private: p.peak_pagefile as u64,
                        paged_pool: p.paged_pool as u64,
                        nonpaged_pool: p.nonpaged_pool as u64,
                        io_read_ops: p.io[0] as u64,
                        io_write_ops: p.io[1] as u64,
                        io_read: p.io[3] as u64,
                        io_write: p.io[4] as u64,
                        io_other: p.io[5] as u64,
                        disk,
                        suspended,
                    },
                    name,
                );
                if p.next == 0 {
                    return Ok(());
                }
                offset += p.next as usize;
            }
        }
    }
}

/// Cumulative times of one logical processor in 100 ns units.
#[derive(Clone, Copy, Default, Debug)]
pub struct CoreTimes {
    pub idle: i64,
    /// Includes `idle`.
    pub kernel: i64,
    pub user: i64,
}

/// Per-processor times across all processor groups.
pub fn core_times(out: &mut Vec<CoreTimes>) -> Result<()> {
    use windows_sys::Win32::System::Threading::{GetActiveProcessorCount, GetActiveProcessorGroupCount};
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Sppi {
        idle: i64,
        kernel: i64,
        user: i64,
        dpc: i64,
        interrupt: i64,
        interrupts: u32,
    }
    out.clear();
    for group in 0..unsafe { GetActiveProcessorGroupCount() } {
        let n = unsafe { GetActiveProcessorCount(group) } as usize;
        let mut buf = [Sppi::default(); 64];
        let mut need = 0;
        let status = unsafe {
            ntdll::NtQuerySystemInformationEx(
                SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION,
                (&raw const group).cast(),
                2,
                buf.as_mut_ptr().cast(),
                (n.min(64) * size_of::<Sppi>()) as u32,
                &mut need,
            )
        };
        if status < 0 {
            return Err(WinError(unsafe { RtlNtStatusToDosError(status) }));
        }
        out.extend(buf[..n.min(64)].iter().map(|c| CoreTimes { idle: c.idle, kernel: c.kernel, user: c.user }));
    }
    Ok(())
}

mod ntdll {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        pub fn NtQuerySystemInformationEx(
            class: i32,
            input: *const core::ffi::c_void,
            input_len: u32,
            out: *mut core::ffi::c_void,
            out_len: u32,
            ret: *mut u32,
        ) -> i32;
    }
}

/// Cumulative page-file read operations, used to notice hard paging.
pub fn system_page_reads() -> Option<u32> {
    let mut buf = [0u32; 100];
    let mut need = 0;
    let status =
        unsafe { NtQuerySystemInformation(SYSTEM_PERFORMANCE_INFORMATION, buf.as_mut_ptr().cast(), 400, &mut need) };
    (status >= 0).then(|| buf[24])
}

/// NT device path of a process image. Works for protected processes too.
pub fn image_path_nt(pid: u32) -> Option<String> {
    #[repr(C)]
    struct Info {
        pid: usize,
        name: UNICODE_STRING,
    }
    let mut buf = vec![0u16; 1024];
    let mut info = Info {
        pid: pid as usize,
        name: UNICODE_STRING { Length: 0, MaximumLength: (buf.len() * 2) as u16, Buffer: buf.as_mut_ptr() },
    };
    let status = unsafe {
        NtQuerySystemInformation(
            SYSTEM_PROCESS_ID_INFORMATION,
            (&raw mut info).cast(),
            size_of::<Info>() as u32,
            std::ptr::null_mut(),
        )
    };
    (status >= 0 && info.name.Length > 0).then(|| String::from_utf16_lossy(&buf[..info.name.Length as usize / 2]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnose_full_record() {
        use std::io::Write;
        let path = std::env::temp_dir().join("rtm-diagnose");
        let mut file = std::fs::File::create(&path).unwrap();
        for round in 0..3 {
            let mut e = ProcessEnumerator::default();
            e.query().unwrap();
            println!("round {round} full {} path {path:?}", e.full);
            let base = e.buf.as_ptr::<u8>();
            let mut off = 0;
            loop {
                unsafe {
                    let p = base.add(off).cast::<Spi>().read_unaligned();
                    let own = p.pid as u32 == std::process::id();
                    if own || (round == 0 && off < 40000) {
                        let name = if p.name.Buffer.is_null() { &[][..] } else {
                            std::slice::from_raw_parts(p.name.Buffer, p.name.Length as usize / 2) };
                        let tail = off + size_of::<Spi>() + p.threads as usize * EXTENDED_THREAD_SIZE;
                        let words: Vec<u64> = (0..12).map(|i| base.add(tail + i * 8).cast::<u64>().read_unaligned()).collect();
                        println!("pid {} threads {} next {} tail {} {:?} {:x?} io {:?}", p.pid, p.threads, p.next, tail - off, String::from_utf16_lossy(name), words, p.io);
                    }
                    if p.next == 0 { break; }
                    off += p.next as usize;
                }
            }
            file.write_all(&vec![1u8; 16 << 20]).unwrap();
            file.sync_all().unwrap();
        }
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn struct_sizes_match_x64_layout() {
        assert_eq!(size_of::<Spi>(), 256);
        assert_eq!(size_of::<Sti>(), 80);
    }

    #[test]
    fn finds_this_process() {
        let me = std::process::id();
        let mut found = None;
        ProcessEnumerator::default()
            .for_each(|p, name| {
                if p.pid == me {
                    found = Some((p, String::from_utf16_lossy(name)));
                }
            })
            .unwrap();
        let (p, name) = found.expect("own process missing");
        assert!(name.ends_with(".exe"));
        assert!(p.ws > 0 && p.threads > 0 && p.create_time > 0 && !p.suspended);
        assert!(p.ws_private <= p.ws);
    }

    #[test]
    fn core_count_matches() {
        let mut v = Vec::new();
        core_times(&mut v).unwrap();
        assert_eq!(v.len(), std::thread::available_parallelism().unwrap().get());
        assert!(v.iter().all(|c| c.kernel >= c.idle));
    }

    #[test]
    fn image_path_of_self() {
        let p = image_path_nt(std::process::id()).unwrap();
        assert!(p.starts_with("\\Device\\"), "{p}");
    }
}
