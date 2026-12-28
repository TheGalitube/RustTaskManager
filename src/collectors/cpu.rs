use crate::core::model::CpuSample;
use crate::platform::windows::{nt, nt::CoreTimes, pdh};

pub struct CpuCollector {
    now: Vec<CoreTimes>,
    prev: Vec<CoreTimes>,
    base_mhz: u32,
    /// "% Processor Performance" relative to the base clock, as Task Manager uses it.
    perf: pdh::Lazy<(pdh::Query, pdh::Counter)>,
}

impl CpuCollector {
    pub fn new(base_mhz: u32) -> Self {
        let perf = pdh::Lazy::new(|| {
            let q = pdh::Query::new().ok()?;
            let c = q.add("\\Processor Information(_Total)\\% Processor Performance").ok()?;
            q.collect().ok()?;
            Some((q, c))
        });
        Self { now: Vec::new(), prev: Vec::new(), base_mhz, perf }
    }

    pub fn sample(&mut self) -> CpuSample {
        std::mem::swap(&mut self.now, &mut self.prev);
        if nt::core_times(&mut self.now).is_err() {
            return CpuSample::default();
        }
        let mhz = self.perf.get().and_then(|(q, c)| {
            q.collect().ok()?;
            Some((q.value(*c)? / 100.0 * f64::from(self.base_mhz)) as u32).filter(|m| *m > 0)
        });
        let mut s = usage(&self.prev, &self.now);
        s.mhz = mhz;
        s
    }
}

/// Utilization between two readings. Hot-added processors start at zero.
fn usage(prev: &[CoreTimes], now: &[CoreTimes]) -> CpuSample {
    let mut s = CpuSample { cores: vec![0.0; now.len()], ..Default::default() };
    if prev.len() != now.len() {
        return s;
    }
    let (mut busy, mut kernel, mut all) = (0i64, 0i64, 0i64);
    for (i, (p, n)) in prev.iter().zip(now).enumerate() {
        let idle = (n.idle - p.idle).max(0);
        let k = (n.kernel - p.kernel).max(0); // includes idle
        let total = k + (n.user - p.user).max(0);
        let b = (total - idle).max(0);
        s.cores[i] = percent(b, total);
        busy += b;
        kernel += (k - idle).max(0);
        all += total;
    }
    s.total = percent(busy, all);
    s.kernel = percent(kernel, all);
    s
}

fn percent(part: i64, total: i64) -> f32 {
    if total <= 0 { 0.0 } else { (part as f64 / total as f64 * 100.0).clamp(0.0, 100.0) as f32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_is_normalized() {
        let z = CoreTimes::default();
        let half = CoreTimes { idle: 50, kernel: 70, user: 30 };
        let s = usage(&[z, z], &[half, CoreTimes { idle: 100, kernel: 100, user: 0 }]);
        assert_eq!(s.cores, [50.0, 0.0]);
        assert_eq!((s.total, s.kernel), (25.0, 10.0));
    }

    #[test]
    fn live_values_are_in_range() {
        let mut c = CpuCollector::new(3000);
        c.sample();
        std::thread::sleep(std::time::Duration::from_millis(120));
        let s = c.sample();
        assert!((0.0..=100.0).contains(&s.total) && s.kernel <= s.total + 0.01);
    }
}
