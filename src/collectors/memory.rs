use crate::core::model::MemorySample;
use crate::platform::windows::{pdh, sysinfo};

pub struct MemoryCollector {
    installed: Option<u64>,
    lists: pdh::Lazy<Lists>,
}

struct Lists {
    query: pdh::Query,
    modified: pdh::Counter,
    free: pdh::Counter,
    standby: [pdh::Counter; 3],
}

impl Lists {
    fn new() -> Option<Self> {
        let q = pdh::Query::new().ok()?;
        let c = |n: &str| q.add(&format!("\\Memory\\{n}")).ok();
        Some(Self {
            modified: c("Modified Page List Bytes")?,
            free: c("Free & Zero Page List Bytes")?,
            standby: [
                c("Standby Cache Core Bytes")?,
                c("Standby Cache Normal Priority Bytes")?,
                c("Standby Cache Reserve Bytes")?,
            ],
            query: q,
        })
    }
}

impl Default for MemoryCollector {
    fn default() -> Self {
        Self { installed: sysinfo::installed_memory(), lists: pdh::Lazy::new(Lists::new) }
    }
}

impl MemoryCollector {
    /// `compressed` is the working set of the "Memory Compression" process.
    pub fn sample(&mut self, compressed: Option<u64>) -> MemorySample {
        let mut m = MemorySample {
            status: sysinfo::memory_status().unwrap_or_default(),
            installed: self.installed,
            compressed,
            ..Default::default()
        };
        if let Some(l) = self.lists.get()
            && l.query.collect().is_ok()
        {
            let get = |c| l.query.value(c).map(|v| v as u64);
            m.modified = get(l.modified);
            m.free = get(l.free);
            m.standby = l.standby.iter().map(|c| get(*c)).sum();
        }
        m
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn page_lists_add_up() {
        let mut c = super::MemoryCollector::default();
        let mut m = c.sample(None);
        for _ in 0..500 {
            if m.free.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            m = c.sample(None);
        }
        let (standby, free) = (m.standby.unwrap(), m.free.unwrap());
        // "Available" is standby + free + zero; allow for changes between the two calls.
        assert!((standby + free).abs_diff(m.status.available) < 512 << 20);
    }
}
