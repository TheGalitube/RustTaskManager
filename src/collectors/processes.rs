use super::{delta, meta::Resolver};
use crate::core::model::{Category, Meta, Proc, ProcKey, Status, Window};
use crate::platform::windows::nt::{ProcessEnumerator, RawProcess};
use crate::platform::windows::{process, window, window::AppWindow};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

pub struct ProcessCollector {
    source: ProcessEnumerator,
    tracked: HashMap<ProcKey, Tracked>,
    resolver: Resolver,
    windows: Vec<AppWindow>,
    unresolved: Arc<Meta>,
    tick: u64,
    processors: f64,
    /// When the kernel answered the previous query.
    queried: Option<Instant>,
}

struct Tracked {
    name: Arc<str>,
    meta: Arc<Meta>,
    window: Option<Arc<Window>>,
    efficiency: bool,
    cpu_time: i64,
    io: u64,
    disk: Option<u64>,
    seen: u64,
}

/// Efficiency mode needs a handle per process, so it is refreshed less often.
const EFFICIENCY_TICKS: u64 = 4;

impl ProcessCollector {
    pub fn new(resolver: Resolver) -> Self {
        Self {
            source: ProcessEnumerator::default(),
            tracked: HashMap::new(),
            resolver,
            windows: Vec::new(),
            unresolved: Arc::default(),
            tick: 0,
            processors: f64::from(process::logical_processors()),
            queried: None,
        }
    }

    /// Physical disk figures per process need administrator rights.
    pub fn has_disk(&self) -> bool {
        self.source.has_physical_disk()
    }

    /// Rates cover the time since the previous call; the first call reports none.
    pub fn sample(&mut self, with_windows: bool) -> Vec<Proc> {
        self.tick += 1;
        for (k, m) in self.resolver.take() {
            if let Some(t) = self.tracked.get_mut(&k) {
                t.meta = m;
            }
        }
        if with_windows {
            window::app_windows(&mut self.windows);
        }
        let mut out = Vec::with_capacity(self.tracked.len() + 32);
        let Self { source, tracked, resolver, windows, unresolved, tick, processors, queried } = self;
        // Measured when the kernel has answered: on a busy computer the time until then varies.
        let mut elapsed = None;
        let (tick, processors) = (*tick, *processors);
        let check_efficiency = with_windows && tick % EFFICIENCY_TICKS == 1;
        let ok = source.for_each(|r, name| {
            let secs = *elapsed.get_or_insert_with(|| {
                let now = Instant::now();
                queried.replace(now).map_or(0.0, |q| (now - q).as_secs_f64())
            });
            let key = ProcKey { pid: r.pid, create_time: r.create_time };
            let io = r.io_read + r.io_write + r.io_other;
            let disk = r.disk.map(|(a, b)| a + b);
            let mut is_new = false;
            let t = tracked.entry(key).or_insert_with(|| {
                is_new = true;
                resolver.request(key);
                Tracked {
                    name: if r.pid == 0 { "System Idle Process".into() } else { String::from_utf16_lossy(name).into() },
                    meta: unresolved.clone(),
                    window: None,
                    efficiency: false,
                    cpu_time: r.cpu_time,
                    io,
                    disk,
                    seen: tick,
                }
            });
            let mut p = base(&r, key, t);
            if secs > 0.0 && !is_new {
                let cpu = (r.cpu_time - t.cpu_time).max(0) as f64 / 1e7 / secs / processors * 100.0;
                p.cpu = cpu.min(100.0) as f32;
                p.io_rate = delta(io, t.io) as f64 / secs;
                p.disk_rate = disk.zip(t.disk).map(|(n, o)| delta(n, o) as f64 / secs);
            } else {
                p.disk_rate = disk.map(|_| 0.0);
            }
            (t.cpu_time, t.io, t.disk, t.seen) = (r.cpu_time, io, disk, tick);

            let mut hung = false;
            if with_windows {
                let w = windows.iter().find(|w| w.pid == r.pid);
                hung = w.is_some_and(|w| w.hung);
                match (w, &t.window) {
                    (None, _) => t.window = None,
                    (Some(w), Some(old)) if old.hwnd == w.hwnd && old.title == w.title => {}
                    (Some(w), _) => t.window = Some(Arc::new(Window { hwnd: w.hwnd, title: w.title.clone() })),
                }
                if check_efficiency && r.pid > 4 {
                    t.efficiency = process::efficiency(r.pid).unwrap_or(false);
                }
            }
            p.window = t.window.clone();
            p.category = categorize(&p);
            p.status = if hung {
                Status::NotResponding
            } else if r.suspended {
                Status::Suspended
            } else if t.efficiency {
                Status::Efficiency
            } else {
                Status::Running
            };
            out.push(p);
        });
        if ok.is_err() {
            return Vec::new();
        }
        self.tracked.retain(|_, t| t.seen == tick);
        out
    }
}

fn base(r: &RawProcess, key: ProcKey, t: &Tracked) -> Proc {
    Proc {
        key,
        parent: r.parent_pid,
        name: t.name.clone(),
        meta: t.meta.clone(),
        session: r.session,
        threads: r.threads,
        handles: r.handles,
        base_priority: r.base_priority,
        cpu_time: r.cpu_time,
        ws_private: r.ws_private,
        ws: r.ws,
        peak_ws: r.peak_ws,
        commit: r.private_bytes,
        peak_commit: r.peak_private,
        paged_pool: r.paged_pool,
        nonpaged_pool: r.nonpaged_pool,
        io_read: r.io_read,
        io_write: r.io_write,
        io_other: r.io_other,
        io_read_ops: r.io_read_ops,
        io_write_ops: r.io_write_ops,
        ..Default::default()
    }
}

/// Components of Windows itself, by image name.
const WINDOWS_NAMES: [&str; 16] = [
    "svchost.exe",
    "dwm.exe",
    "fontdrvhost.exe",
    "sihost.exe",
    "taskhostw.exe",
    "conhost.exe",
    "spoolsv.exe",
    "ctfmon.exe",
    "dllhost.exe",
    "runtimebroker.exe",
    "wudfhost.exe",
    "dashost.exe",
    "audiodg.exe",
    "userinit.exe",
    "logonui.exe",
    "vmmem",
];

fn categorize(p: &Proc) -> Category {
    if p.window.is_some() {
        return Category::App;
    }
    // Same names outside the Windows directory are impostors, not Windows components.
    let in_windows = p.meta.path.as_ref().is_none_or(|p| {
        let p = p.to_ascii_lowercase();
        p.get(1..).is_some_and(|r| r.starts_with(":\\windows\\"))
    });
    let named = process::is_protected_name(&p.name) || WINDOWS_NAMES.iter().any(|n| p.name.eq_ignore_ascii_case(n));
    if p.key.pid <= 4 || p.meta.critical || (named && in_windows) { Category::Windows } else { Category::Background }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_real_processes() {
        let mut c = ProcessCollector::new(Resolver::new(|| ()));
        let first = c.sample(true);
        assert!(first.iter().all(|p| p.cpu == 0.0));
        let t = std::time::Instant::now();
        // Burn CPU so that this process must show up with a plausible share.
        while t.elapsed().as_millis() < 400 {
            std::hint::black_box(0);
        }
        let v = c.sample(true);
        let me = v.iter().find(|p| p.key.pid == std::process::id()).unwrap();
        let one_core = 100.0 / c.processors as f32;
        assert!(me.cpu > one_core * 0.5, "{} of {one_core}", me.cpu);
        assert!(v.iter().map(|p| p.cpu).sum::<f32>() < 115.0);
        // Paths and icons are read in the background; other tests compete for the disk.
        let resolved = (0..200).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let v = c.sample(true);
            let me = v.iter().find(|p| p.key.pid == std::process::id()).unwrap();
            me.meta.resolved && me.meta.path.is_some()
        });
        assert!(resolved);
    }

    #[test]
    fn categories() {
        let mut p = Proc { name: "svchost.exe".into(), key: ProcKey { pid: 99, create_time: 1 }, ..Default::default() };
        p.meta = Arc::new(Meta { path: Some("C:\\Windows\\System32\\svchost.exe".into()), ..Default::default() });
        assert_eq!(categorize(&p), Category::Windows);
        p.meta = Arc::new(Meta { path: Some("C:\\Users\\x\\svchost.exe".into()), ..Default::default() });
        assert_eq!(categorize(&p), Category::Background);
        p.window = Some(Arc::default());
        assert_eq!(categorize(&p), Category::App);
    }
}
