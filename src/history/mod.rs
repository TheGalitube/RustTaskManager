//! App history collected by this program while it runs, stored locally.
//!
//! Windows keeps its own usage database (SRUM), but it is locked and only readable by
//! administrators. The two are never mixed: everything here was measured by us.
use crate::core::model::{ProcKey, Snapshot};
use crate::platform::windows::filetime_to_unix;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Usage {
    /// Milliseconds.
    #[serde(rename = "c")]
    pub cpu_ms: u64,
    /// `None` when no traffic could be measured (not elevated).
    #[serde(rename = "n", skip_serializing_if = "Option::is_none")]
    pub net: Option<u64>,
    #[serde(rename = "r")]
    pub read: u64,
    #[serde(rename = "w")]
    pub write: u64,
    /// Highest summed private working set of all instances.
    #[serde(rename = "p")]
    pub peak_mem: u64,
    #[serde(rename = "s")]
    pub runtime_s: f64,
    #[serde(rename = "l")]
    pub launches: u32,
}

impl Usage {
    fn merge(&mut self, o: &Self) {
        self.cpu_ms += o.cpu_ms;
        self.net = match (self.net, o.net) {
            (Some(a), Some(b)) => Some(a + b),
            (a, b) => a.or(b),
        };
        self.read += o.read;
        self.write += o.write;
        self.peak_mem = self.peak_mem.max(o.peak_mem);
        self.runtime_s += o.runtime_s;
        self.launches += o.launches;
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    /// Unix time of the first record.
    since: i64,
    /// Day number (days since 1970) → application path → usage.
    days: BTreeMap<i64, HashMap<String, Usage>>,
    names: HashMap<String, String>,
}

#[derive(Default)]
pub struct AppHistory {
    data: Data,
    prev: HashMap<ProcKey, (i64, u64, u64)>,
    primed: bool,
    dirty: bool,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: String,
    pub name: String,
    pub usage: Usage,
}

const KEEP_DAYS: i64 = 90;

impl AppHistory {
    pub fn load(path: &Path) -> Self {
        let data = std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { data, ..Default::default() }
    }

    /// Writes to a temporary file first, so a crash never leaves a truncated history.
    pub fn save(&mut self, path: &Path) -> std::io::Result<()> {
        if !std::mem::take(&mut self.dirty) {
            return Ok(());
        }
        crate::utils::write_atomic(path, &serde_json::to_vec(&self.data)?)
    }

    pub fn reset(&mut self) {
        self.data = Data::default();
        self.dirty = true;
    }

    pub fn since(&self) -> Option<i64> {
        (self.data.since > 0).then_some(self.data.since)
    }

    pub fn record(&mut self, s: &Snapshot) {
        if s.procs.is_empty() {
            return;
        }
        let now = filetime_to_unix(s.time);
        if self.data.since == 0 {
            self.data.since = now;
        }
        let day = now.div_euclid(86400);
        let mut next = HashMap::with_capacity(s.procs.len());
        // Per application for this sample, so that memory is summed over instances.
        let mut sample: HashMap<&str, Usage> = HashMap::new();
        for p in s.procs.iter() {
            let (read, write) = (p.io_read, p.io_write);
            let known = self.prev.get(&p.key).copied();
            let Some(path) = p.meta.path.as_deref() else {
                // Path not resolved yet: keep the old baseline so nothing is lost.
                next.insert(p.key, known.unwrap_or((p.cpu_time, read, write)));
                continue;
            };
            next.insert(p.key, (p.cpu_time, read, write));
            let u = sample.entry(path).or_default();
            u.peak_mem += p.ws_private;
            u.runtime_s = s.interval;
            if let Some((c, r, w)) = known {
                u.cpu_ms += (p.cpu_time - c).max(0) as u64 / 10_000;
                u.read += read.saturating_sub(r);
                u.write += write.saturating_sub(w);
            }
            // Processes already running at our first sample were not launched just now.
            if self.primed && known.is_none() {
                u.launches += 1;
            }
            if let Some(n) = p.net_rate {
                u.net = Some(u.net.unwrap_or(0) + (n * s.interval) as u64);
            }
            if !self.data.names.contains_key(path) {
                self.data.names.insert(path.to_owned(), p.display_name().to_owned());
            }
        }
        let today = self.data.days.entry(day).or_default();
        for (path, u) in sample {
            match today.get_mut(path) {
                Some(t) => t.merge(&u),
                None => {
                    today.insert(path.to_owned(), u);
                }
            }
        }
        self.prev = next;
        self.primed = true;
        self.dirty = true;
        while self.data.days.first_key_value().is_some_and(|(d, _)| *d < day - KEEP_DAYS) {
            self.data.days.pop_first();
        }
    }

    /// Totals over the last `days` days including today; `None` means everything.
    pub fn entries(&self, days: Option<i64>, now_unix: i64) -> Vec<Entry> {
        let today = now_unix.div_euclid(86400);
        let from = days.map_or(i64::MIN, |d| today - d + 1);
        let mut m: HashMap<&str, Usage> = HashMap::new();
        for (_, apps) in self.data.days.range(from..) {
            for (path, u) in apps {
                m.entry(path).or_default().merge(u);
            }
        }
        m.into_iter()
            .map(|(p, usage)| Entry {
                path: p.to_owned(),
                name: self.data.names.get(p).cloned().unwrap_or_else(|| p.to_owned()),
                usage,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::model::{Meta, Proc};
    use std::sync::Arc;

    const T0: i64 = 134_000_000_000_000_000;

    fn snap(day: i64, procs: &[(u32, i64, u64)]) -> Snapshot {
        let meta = Arc::new(Meta { path: Some("C:\\a.exe".into()), ..Default::default() });
        let procs = procs
            .iter()
            .map(|&(pid, cpu_time, mem)| Proc {
                key: ProcKey { pid, create_time: 1 },
                name: "a.exe".into(),
                meta: meta.clone(),
                cpu_time,
                ws_private: mem,
                ..Default::default()
            })
            .collect();
        Snapshot { procs: Arc::new(procs), interval: 2.0, time: T0 + day * 864_000_000_000, ..Default::default() }
    }

    #[test]
    fn accumulates_over_instances_and_days() {
        let mut h = AppHistory::default();
        h.record(&snap(0, &[(1, 10_000, 100)]));
        h.record(&snap(0, &[(1, 30_000, 100), (2, 0, 50)]));
        h.record(&snap(3, &[(1, 50_000, 10)]));
        let now = filetime_to_unix(T0 + 3 * 864_000_000_000);
        let all = &h.entries(None, now)[0].usage;
        assert_eq!((all.cpu_ms, all.peak_mem, all.launches), (4, 150, 1));
        assert_eq!((all.runtime_s, all.net), (6.0, None));
        assert_eq!(h.entries(Some(1), now)[0].usage.cpu_ms, 2);
        h.reset();
        assert!(h.entries(None, now).is_empty());
    }

    #[test]
    fn save_and_load() {
        let dir = std::env::temp_dir().join(format!("rtm-hist-{}", std::process::id()));
        let f = dir.join("h.json");
        let mut h = AppHistory::default();
        h.record(&snap(0, &[(1, 0, 7)]));
        h.save(&f).unwrap();
        let l = AppHistory::load(&f);
        assert_eq!(l.entries(None, filetime_to_unix(T0))[0].usage.peak_mem, 7);
        std::fs::write(&f, b"{broken").unwrap();
        assert!(AppHistory::load(&f).entries(None, 0).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
