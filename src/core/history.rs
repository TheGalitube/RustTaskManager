//! Fixed-size ring buffers for graphs.
use super::model::Snapshot;
use std::collections::HashMap;

/// One hour at one sample per second.
pub const CAPACITY: usize = 3600;

/// Overwrites the oldest value when full. Allocation grows with use up to the capacity.
#[derive(Clone, Debug)]
pub struct Ring<T> {
    data: Vec<T>,
    head: usize,
    cap: usize,
}

impl<T: Copy> Ring<T> {
    pub fn new(cap: usize) -> Self {
        Self { data: Vec::new(), head: 0, cap }
    }
    pub fn push(&mut self, v: T) {
        if self.data.len() < self.cap {
            self.data.push(v);
        } else {
            self.data[self.head] = v;
            self.head = (self.head + 1) % self.cap;
        }
    }
    pub fn len(&self) -> usize {
        self.data.len()
    }
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }
    /// `0` is the newest value.
    pub fn back(&self, i: usize) -> Option<T> {
        (i < self.len()).then(|| self.data[(self.head + self.len() - 1 - i) % self.len()])
    }
}

/// Which graph a series belongs to. Devices are keyed by a stable identity, not by index.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Series {
    Cpu,
    CpuKernel,
    Core(u16),
    Memory,
    DiskActive(u32),
    DiskRead(u32),
    DiskWrite(u32),
    NetRecv(u64),
    NetSend(u64),
    Gpu(u64),
    GpuEngine(u64, std::sync::Arc<str>),
    GpuDedicated(u64),
    GpuShared(u64),
    GpuTemp(u64),
}

/// All series share one time axis; gaps are stored as NaN.
pub struct History {
    times: Ring<f64>,
    series: HashMap<Series, Track>,
    clock: f64,
    count: u64,
}

struct Track {
    ring: Ring<f32>,
    /// Sample number of the last real value.
    touched: u64,
}

impl Default for History {
    fn default() -> Self {
        Self { times: Ring::new(CAPACITY), series: HashMap::new(), clock: 0.0, count: 0 }
    }
}

impl History {
    fn begin(&mut self, dt: f64) {
        self.clock += dt;
        self.times.push(self.clock);
    }

    fn put(&mut self, s: Series, v: Option<f32>) {
        let n = self.times.len();
        let r = self.series.entry(s).or_insert_with(|| Track { ring: Ring::new(CAPACITY), touched: 0 });
        // A series that appears later is padded so that it shares the time axis.
        while r.ring.len() + 1 < n {
            r.ring.push(f32::NAN);
        }
        r.ring.push(v.unwrap_or(f32::NAN));
        r.touched = self.count;
    }

    pub fn record(&mut self, s: &Snapshot) {
        self.begin(s.interval);
        self.put(Series::Cpu, Some(s.cpu.total));
        self.put(Series::CpuKernel, Some(s.cpu.kernel));
        for (i, c) in s.cpu.cores.iter().enumerate() {
            self.put(Series::Core(i as u16), Some(*c));
        }
        self.put(Series::Memory, Some(s.memory.percent()));
        for d in &s.disks {
            self.put(Series::DiskActive(d.info.index), Some(d.active));
            self.put(Series::DiskRead(d.info.index), Some(d.read_rate as f32));
            self.put(Series::DiskWrite(d.info.index), Some(d.write_rate as f32));
        }
        for n in &s.nets {
            self.put(Series::NetRecv(n.info.luid), Some(n.recv_rate as f32));
            self.put(Series::NetSend(n.info.luid), Some(n.send_rate as f32));
        }
        for g in &s.gpus {
            let id = g.info.luid;
            self.put(Series::Gpu(id), g.utilization);
            for (name, v) in &g.engines {
                self.put(Series::GpuEngine(id, name.clone()), Some(*v));
            }
            self.put(Series::GpuDedicated(id), g.dedicated.map(|v| v as f32));
            self.put(Series::GpuShared(id), g.shared.map(|v| v as f32));
            self.put(Series::GpuTemp(id), g.temperature());
        }
        self.finish();
    }

    /// Keeps series of absent devices aligned and drops them once only gaps are left.
    fn finish(&mut self) {
        let n = self.times.len();
        let seq = self.count;
        self.count += 1;
        self.series.retain(|_, r| {
            if r.touched != seq {
                r.ring.push(f32::NAN);
            }
            r.ring.len() <= n && seq - r.touched < CAPACITY as u64
        });
    }

    /// Points within the last `window` seconds, newest first, as `(age in seconds, value)`.
    pub fn points(&self, s: &Series, window: f64, mut f: impl FnMut(f64, f32)) {
        let Some(Track { ring: r, .. }) = self.series.get(s) else { return };
        for i in 0..r.len().min(self.times.len()) {
            let (Some(t), Some(v)) = (self.times.back(i), r.back(i)) else { return };
            let age = self.clock - t;
            f(age, v);
            // One point beyond the edge lets the line leave the graph instead of ending early.
            if age > window {
                return;
            }
        }
    }

    pub fn max(&self, s: &Series, window: f64) -> f32 {
        let mut m = 0.0f32;
        self.points(s, window, |_, v| {
            if v > m {
                m = v;
            }
        });
        m
    }

    /// Seconds since the oldest kept value.
    pub fn age(&self) -> f64 {
        self.times.len().checked_sub(1).and_then(|i| self.times.back(i)).map_or(0.0, |t| self.clock - t)
    }

    pub fn len(&self) -> usize {
        self.times.len()
    }

    pub fn is_empty(&self) -> bool {
        self.times.is_empty()
    }
}

/// Rounds a rate up to a "nice" axis limit (1, 2, 5 × 10ⁿ), never below `min`.
pub fn nice_ceiling(v: f64, min: f64) -> f64 {
    let v = v.max(min).max(f64::MIN_POSITIVE);
    let p = 10f64.powf(v.log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * p).find(|c| *c >= v * 0.999_999).unwrap_or(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_overwrites_oldest() {
        let mut r = Ring::new(3);
        assert_eq!(r.back(0), None);
        for i in 0..5 {
            r.push(i);
        }
        assert_eq!((r.len(), r.back(0), r.back(2), r.back(3)), (3, Some(4), Some(2), None));
    }

    #[test]
    fn series_stay_aligned() {
        let mut h = History::default();
        for i in 0..CAPACITY + 10 {
            h.begin(1.0);
            h.put(Series::Cpu, Some(i as f32));
            if i % 2 == 0 && i > 5 {
                h.put(Series::Memory, Some(i as f32));
            }
            h.finish();
        }
        let mut cpu = Vec::new();
        h.points(&Series::Cpu, 10.0, |a, v| cpu.push((a, v)));
        let mut mem = Vec::new();
        h.points(&Series::Memory, 10.0, |a, v| mem.push((a, v)));
        assert_eq!(cpu.len(), 12);
        for (c, m) in cpu.iter().zip(&mem) {
            assert_eq!(c.0, m.0);
            assert!(m.1.is_nan() || m.1 == c.1);
        }
    }

    #[test]
    fn ceilings() {
        assert_eq!(nice_ceiling(0.0, 100.0), 100.0);
        assert_eq!(nice_ceiling(130.0, 100.0), 200.0);
        assert_eq!(nice_ceiling(4200.0, 1.0), 5000.0);
        assert_eq!(nice_ceiling(7000.0, 1.0), 10000.0);
        assert_eq!(nice_ceiling(1000.0, 1.0), 1000.0);
    }
}
