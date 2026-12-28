//! The sampling thread. The UI describes what it needs in [`Demand`]; everything else is
//! skipped or sampled less often.
use super::{cpu::CpuCollector, disk::DiskCollector, gpu::GpuCollector, memory::MemoryCollector};
use super::{meta::Resolver, net_etw::NetTrace, network::NetCollector, processes::ProcessCollector};
use crate::core::{history::History, model::*};
use crate::history::AppHistory;
use crate::platform::windows::{now_filetime, process, smbios, sysinfo};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Demand {
    pub interval: Duration,
    pub paused: bool,
    /// No window is visible.
    pub hidden: bool,
    /// Something needs regular samples even while hidden (mini monitor, alerts).
    pub background: bool,
    /// The performance page or mini monitor shows sensor data.
    pub sensors: bool,
    /// The GPU detail page is open: also load NVML.
    pub gpu_details: bool,
    pub record_apps: bool,
}

impl Default for Demand {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(1),
            paused: false,
            hidden: false,
            background: false,
            sensors: true,
            gpu_details: false,
            record_apps: true,
        }
    }
}

/// While hidden without a consumer, only app history needs occasional samples.
const HIDDEN_INTERVAL: Duration = Duration::from_secs(15);
/// The second sample follows quickly so that the first rates appear without a full interval.
const WARMUP: Duration = Duration::from_millis(300);

impl Demand {
    fn period(&self) -> Option<Duration> {
        if self.paused || (self.hidden && !self.background && !self.record_apps) {
            None
        } else if self.hidden && !self.background {
            Some(self.interval.max(HIDDEN_INTERVAL))
        } else {
            Some(self.interval)
        }
    }
}

#[derive(Default)]
struct Control {
    demand: Demand,
    refresh: bool,
    rescan: bool,
    quit: bool,
}

/// State shared between the sampling thread and the UI.
#[derive(Default)]
pub struct Shared {
    snapshot: Mutex<Arc<Snapshot>>,
    history: Mutex<History>,
    apps: Mutex<AppHistory>,
    control: Mutex<Control>,
    wake: Condvar,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // The data stays usable even if another thread panicked while holding the lock.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    pub fn snapshot(&self) -> Arc<Snapshot> {
        lock(&self.snapshot).clone()
    }
    pub fn history(&self) -> MutexGuard<'_, History> {
        lock(&self.history)
    }
    pub fn apps(&self) -> MutexGuard<'_, AppHistory> {
        lock(&self.apps)
    }
    pub fn set_demand(&self, d: Demand) {
        let mut c = lock(&self.control);
        if c.demand != d {
            c.demand = d;
            self.wake.notify_all();
        }
    }
    /// Take a sample now, even while paused.
    pub fn refresh(&self) {
        lock(&self.control).refresh = true;
        self.wake.notify_all();
    }
    /// Hardware may have changed (resume from sleep, device arrival).
    pub fn rescan(&self) {
        let mut c = lock(&self.control);
        c.rescan = true;
        c.refresh = true;
        self.wake.notify_all();
    }
}

pub struct Worker {
    pub shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Worker {
    /// `notify` runs on the worker thread after each published snapshot.
    pub fn start(apps: AppHistory, demand: Demand, notify: impl Fn() + Send + 'static) -> Self {
        let shared = Arc::new(Shared { apps: Mutex::new(apps), ..Default::default() });
        lock(&shared.control).demand = demand;
        let s = shared.clone();
        let thread = std::thread::Builder::new().name("sampler".into()).spawn(move || run(&s, &notify)).ok();
        Self { shared, thread }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        lock(&self.shared.control).quit = true;
        self.shared.wake.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// All collectors plus the bookkeeping to turn them into a [`Snapshot`].
pub struct Sampler {
    machine: Arc<Machine>,
    cpu: CpuCollector,
    memory: MemoryCollector,
    processes: ProcessCollector,
    disk: DiskCollector,
    net: NetCollector,
    gpu: GpuCollector,
    sensors: super::sensors::Sensors,
    trace: Option<NetTrace>,
    last: Option<Instant>,
    seq: u64,
    /// Time each collector needed for the last sample.
    pub timings: [(&'static str, Duration); 7],
}

impl Sampler {
    pub fn new(on_meta: impl Fn() + Send + 'static) -> Self {
        let cpu = sysinfo::cpu_info();
        let elevated = process::self_elevated();
        Self {
            cpu: CpuCollector::new(cpu.base_mhz),
            machine: Arc::new(Machine { cpu, memory: smbios::memory_modules(), os: sysinfo::os_version(), elevated }),
            memory: MemoryCollector::default(),
            processes: ProcessCollector::new(Resolver::new(on_meta)),
            disk: DiskCollector::default(),
            net: NetCollector::default(),
            gpu: GpuCollector::default(),
            sensors: Default::default(),
            trace: elevated.then(|| NetTrace::start().ok()).flatten(),
            last: None,
            seq: 0,
            timings: Default::default(),
        }
    }

    pub fn rescan(&mut self) {
        self.disk.rescan();
        self.net.rescan();
        self.gpu.rescan();
    }

    pub fn sample(&mut self, d: &Demand) -> Snapshot {
        let now = Instant::now();
        let secs = self.last.map_or(0.0, |l| (now - l).as_secs_f64());
        self.last = Some(now);
        self.seq += 1;
        let visible = !d.hidden || d.background;

        let (mut mark, mut timings) = (now, [("", Duration::ZERO); 7]);
        let mut lap = |i: usize, name| {
            timings[i] = (name, mark.elapsed());
            mark = Instant::now();
        };
        let mut procs = self.processes.sample(secs, !d.hidden);
        lap(0, "processes");
        let mut gpus = if visible { self.gpu.sample() } else { Vec::new() };
        if visible && d.sensors {
            self.sensors.read(&mut gpus, d.gpu_details);
        }
        if !d.gpu_details {
            self.sensors.release();
        }
        lap(1, "gpu and sensors");
        let traffic = self.trace.as_ref().map(NetTrace::drain);
        for p in &mut procs {
            if visible && self.gpu.ready() {
                let g = self.gpu.per_process.get(&p.key.pid);
                p.gpu = Some(g.map_or(0.0, |g| g.percent));
                p.gpu_engine = g.and_then(|g| g.engine.clone());
                p.gpu_dedicated = Some(g.map_or(0, |g| g.dedicated));
                p.gpu_shared = Some(g.map_or(0, |g| g.shared));
            }
            p.net_rate = traffic.as_ref().map(|t| {
                let b = t.get(&p.key.pid).copied().unwrap_or(0);
                if secs > 0.0 { b as f64 / secs } else { 0.0 }
            });
        }
        let compressed = procs.iter().find(|p| &*p.name == "Memory Compression").map(|p| p.ws);
        lap(2, "combine");
        let cpu = self.cpu.sample();
        lap(3, "cpu");
        let memory = self.memory.sample(compressed);
        lap(4, "memory");
        let disks = self.disk.sample(d.sensors && visible);
        lap(5, "disk");
        let nets = self.net.sample(secs);
        lap(6, "network");
        self.timings = timings;
        Snapshot {
            seq: self.seq,
            interval: secs,
            time: now_filetime(),
            uptime_ms: sysinfo::uptime_ms(),
            machine: self.machine.clone(),
            cpu,
            memory,
            disks,
            nets,
            gpus,
            has_disk: self.processes.has_disk(),
            has_net: self.trace.is_some(),
            procs: Arc::new(procs),
        }
    }
}

fn run(s: &Arc<Shared>, notify: &dyn Fn()) {
    let weak = Arc::downgrade(s);
    let mut sampler = Sampler::new(move || {
        // Icons and descriptions arrived: publish them soon instead of at the next interval.
        if let Some(s) = weak.upgrade()
            && s.snapshot().seq < 4
        {
            s.refresh();
        }
    });
    loop {
        let (demand, rescan) = {
            let mut c = lock(&s.control);
            c.refresh = false;
            (c.demand.clone(), std::mem::take(&mut c.rescan))
        };
        if rescan {
            sampler.rescan();
        }
        let started = Instant::now();
        let snap = Arc::new(sampler.sample(&demand));
        if snap.interval > 0.0 {
            lock(&s.history).record(&snap);
        }
        if demand.record_apps {
            lock(&s.apps).record(&snap);
        }
        let first = snap.seq == 1;
        *lock(&s.snapshot) = snap;
        notify();

        let mut c = lock(&s.control);
        loop {
            if c.quit {
                return;
            }
            if c.refresh {
                // Coalesce bursts and keep rates meaningful: never sample more often than this.
                let min = Duration::from_millis(100);
                if started.elapsed() < min {
                    drop(c);
                    std::thread::sleep(min.saturating_sub(started.elapsed()));
                }
                break;
            }
            let period = if first { Some(WARMUP) } else { c.demand.period() };
            c = match period {
                None => s.wake.wait(c).unwrap_or_else(|e| e.into_inner()),
                Some(p) => {
                    let left = p.saturating_sub(started.elapsed());
                    if left.is_zero() {
                        break;
                    }
                    s.wake.wait_timeout(c, left).unwrap_or_else(|e| e.into_inner()).0
                }
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periods() {
        let d = Demand::default();
        assert_eq!(d.period(), Some(Duration::from_secs(1)));
        assert_eq!(Demand { paused: true, ..d.clone() }.period(), None);
        assert_eq!(Demand { hidden: true, ..d.clone() }.period(), Some(HIDDEN_INTERVAL));
        assert_eq!(Demand { hidden: true, record_apps: false, ..d.clone() }.period(), None);
        assert_eq!(Demand { hidden: true, background: true, ..d.clone() }.period(), Some(d.interval));
    }

    #[test]
    fn worker_publishes_and_stops() {
        let (tx, rx) = std::sync::mpsc::channel();
        let w = Worker::start(AppHistory::default(), Demand::default(), move || {
            let _ = tx.send(());
        });
        rx.recv_timeout(Duration::from_secs(20)).unwrap();
        rx.recv_timeout(Duration::from_secs(20)).unwrap();
        let s = w.shared.snapshot();
        assert!(s.seq >= 2 && s.procs.len() > 10 && s.memory.status.total > 0);
        assert!(!w.shared.history().is_empty());
        drop(w);
    }
}
