use crate::core::model::DiskSample;
use crate::platform::windows::disk::{self, Drive, DriveCounters, DriveInfo};
use std::sync::Arc;

#[derive(Default)]
pub struct DiskCollector {
    drives: Vec<Tracked>,
    /// Samples until drives are enumerated again (hot plug without a device message).
    rescan_in: u32,
    ticks: u32,
}

struct Tracked {
    drive: Drive,
    info: Arc<DriveInfo>,
    prev: Option<DriveCounters>,
    temperature: Option<f32>,
    health: Option<u8>,
}

const RESCAN_SAMPLES: u32 = 60;
const TEMPERATURE_SAMPLES: u32 = 10;

impl DiskCollector {
    pub fn rescan(&mut self) {
        self.rescan_in = 0;
    }

    pub fn sample(&mut self, sensors: bool) -> Vec<DiskSample> {
        if self.rescan_in == 0 {
            self.rescan_in = RESCAN_SAMPLES;
            self.enumerate();
        }
        self.rescan_in -= 1;
        let read_sensors = sensors && self.ticks.is_multiple_of(TEMPERATURE_SAMPLES);
        self.ticks = self.ticks.wrapping_add(1);
        self.drives
            .iter_mut()
            .filter_map(|t| {
                // A drive that vanished simply drops out until the next enumeration.
                let now = t.drive.counters().ok()?;
                if read_sensors {
                    t.temperature = t.drive.temperature();
                    t.health = t.drive.health_percent();
                }
                let mut s = t.prev.map_or_else(DiskSample::default, |p| rates(&p, &now));
                t.prev = Some(now);
                s.info = t.info.clone();
                s.temperature = t.temperature.filter(|_| sensors);
                s.health = t.health.filter(|_| sensors);
                Some(s)
            })
            .collect()
    }

    fn enumerate(&mut self) {
        let mut old = std::mem::take(&mut self.drives);
        self.drives = disk::enumerate()
            .into_iter()
            .map(|drive| {
                // Same number and model: keep the previous counters so rates stay continuous.
                let prev = old
                    .iter()
                    .position(|o| o.info.index == drive.info.index && o.info.model == drive.info.model)
                    .map(|i| old.swap_remove(i));
                Tracked {
                    info: Arc::new(drive.info.clone()),
                    drive,
                    prev: prev.as_ref().and_then(|p| p.prev),
                    temperature: prev.as_ref().and_then(|p| p.temperature),
                    health: prev.as_ref().and_then(|p| p.health),
                }
            })
            .collect();
    }
}

fn rates(p: &DriveCounters, n: &DriveCounters) -> DiskSample {
    let dt = n.time - p.time;
    let transfers = n.transfers.wrapping_sub(p.transfers);
    if dt <= 0 || n.read_bytes < p.read_bytes || n.write_bytes < p.write_bytes {
        return DiskSample::default(); // Counter reset, e.g. after resume.
    }
    let secs = dt as f64 / 1e7;
    let busy_time = (n.read_time - p.read_time + n.write_time - p.write_time).max(0);
    DiskSample {
        active: (100.0 - (n.idle_time - p.idle_time) as f64 / dt as f64 * 100.0).clamp(0.0, 100.0) as f32,
        read_rate: (n.read_bytes - p.read_bytes) as f64 / secs,
        write_rate: (n.write_bytes - p.write_bytes) as f64 / secs,
        response_ms: (transfers > 0).then(|| (busy_time as f64 / f64::from(transfers) / 1e4) as f32),
        queue: n.queue,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_rates() {
        let p = DriveCounters::default();
        let n = DriveCounters {
            read_bytes: 2_000_000,
            write_bytes: 4_000_000,
            read_time: 200_000,
            write_time: 200_000,
            idle_time: 15_000_000,
            transfers: 40,
            queue: 3,
            time: 20_000_000,
        };
        let s = rates(&p, &n);
        assert_eq!((s.active, s.read_rate, s.write_rate), (25.0, 1e6, 2e6));
        assert_eq!((s.response_ms, s.queue), (Some(1.0), 3));
        assert_eq!(rates(&n, &p).active, 0.0, "reset must not produce values");
    }
}
