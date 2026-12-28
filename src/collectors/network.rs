use super::delta;
use crate::core::model::NetSample;
use crate::platform::windows::netif::{self, Adapter, IfCounters};
use std::sync::Arc;

#[derive(Default)]
pub struct NetCollector {
    adapters: Vec<(Arc<Adapter>, Option<IfCounters>)>,
    rescan_in: u32,
}

/// Addresses and adapters rarely change; re-reading them is comparatively expensive.
const RESCAN_SAMPLES: u32 = 15;

impl NetCollector {
    pub fn rescan(&mut self) {
        self.rescan_in = 0;
    }

    pub fn sample(&mut self, secs: f64) -> Vec<NetSample> {
        if self.rescan_in == 0 {
            self.rescan_in = RESCAN_SAMPLES;
            let old = std::mem::take(&mut self.adapters);
            self.adapters = netif::adapters()
                .into_iter()
                .map(|a| {
                    let prev = old.iter().find(|(o, _)| o.luid == a.luid).and_then(|(_, c)| *c);
                    (Arc::new(a), prev)
                })
                .collect();
        }
        self.rescan_in -= 1;
        self.adapters
            .iter_mut()
            .filter_map(|(a, prev)| {
                let c = netif::counters(a.luid).ok().filter(|c| c.up)?;
                let rate = |n, p| if secs > 0.0 { delta(n, p) as f64 / secs } else { 0.0 };
                let (r, s) = prev.map_or((0.0, 0.0), |p| (rate(c.received, p.received), rate(c.sent, p.sent)));
                *prev = Some(c);
                Some(NetSample {
                    info: a.clone(),
                    recv_rate: r,
                    send_rate: s,
                    received: c.received,
                    sent: c.sent,
                    link_bps: c.link_bps,
                })
            })
            .collect()
    }
}
