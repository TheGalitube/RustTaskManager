//! GPU engines and memory through the performance counters Task Manager itself is built on.
use crate::core::model::{GpuInfo, GpuSample};
use crate::platform::windows::{kmt, pdh, registry::*};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Default, Debug)]
pub struct ProcGpu {
    /// Busiest engine of this process.
    pub percent: f32,
    pub engine: Option<(u8, Arc<str>)>,
    pub dedicated: u64,
    pub shared: u64,
}

pub struct GpuCollector {
    query: pdh::Lazy<Counters>,
    /// Samples since the counters were opened; rates need two.
    collected: u32,
    gpus: Vec<Arc<GpuInfo>>,
    names: Vec<Arc<str>>,
    /// Summed over processes: (gpu, physical engine) → (type, percent)
    engines: HashMap<(u64, u16), (Arc<str>, f64)>,
    pub per_process: HashMap<u32, ProcGpu>,
}

struct Counters {
    q: pdh::Query,
    engine: pdh::Counter,
    proc_dedicated: Option<pdh::Counter>,
    proc_shared: Option<pdh::Counter>,
    dedicated: Option<pdh::Counter>,
    shared: Option<pdh::Counter>,
}

/// Fields of a counter instance such as
/// `pid_4312_luid_0x00000000_0x0000D1AB_phys_0_eng_3_engtype_VideoDecode`.
#[derive(Default, PartialEq, Debug)]
struct Instance<'a> {
    pid: u32,
    luid: u64,
    engine: u16,
    kind: &'a str,
}

fn parse(s: &str) -> Option<Instance<'_>> {
    let mut i = Instance::default();
    let mut rest = s;
    if let Some(r) = rest.strip_prefix("pid_") {
        let (pid, r) = r.split_once('_')?;
        i.pid = pid.parse().ok()?;
        rest = r;
    }
    let r = rest.strip_prefix("luid_0x")?;
    let hi = u64::from_str_radix(r.get(..8)?, 16).ok()?;
    let lo = u64::from_str_radix(r.get(8..)?.strip_prefix("_0x")?.get(..8)?, 16).ok()?;
    i.luid = hi << 32 | lo;
    if let Some((_, e)) = r.split_once("_eng_") {
        let (n, kind) = e.split_once("_engtype_").unwrap_or((e, ""));
        i.engine = n.parse().ok()?;
        i.kind = kind;
    }
    Some(i)
}

impl Default for GpuCollector {
    fn default() -> Self {
        Self {
            query: pdh::Lazy::new(Self::open),
            collected: 0,
            gpus: Vec::new(),
            names: Vec::new(),
            engines: HashMap::new(),
            per_process: HashMap::new(),
        }
    }
}

impl GpuCollector {
    /// Re-reads the adapter list (driver update, hot plug, resume).
    pub fn rescan(&mut self) {
        self.gpus.clear();
    }

    fn open() -> Option<Counters> {
        let q = pdh::Query::new().ok()?;
        let c = Counters {
            engine: q.add("\\GPU Engine(*)\\Utilization Percentage").ok()?,
            proc_dedicated: q.add("\\GPU Process Memory(*)\\Dedicated Usage").ok(),
            proc_shared: q.add("\\GPU Process Memory(*)\\Shared Usage").ok(),
            dedicated: q.add("\\GPU Adapter Memory(*)\\Dedicated Usage").ok(),
            shared: q.add("\\GPU Adapter Memory(*)\\Shared Usage").ok(),
            q,
        };
        c.q.collect().ok()?;
        Some(c)
    }

    /// Whether the per-process values are real yet.
    pub fn ready(&self) -> bool {
        self.collected > 0
    }

    fn intern(names: &mut Vec<Arc<str>>, s: &str) -> Arc<str> {
        // Unnamed engines appear as an empty type.
        let s = if s.is_empty() { "Other" } else { s };
        if let Some(n) = names.iter().find(|n| &***n == s) {
            return n.clone();
        }
        let n: Arc<str> = s.into();
        names.push(n.clone());
        n
    }

    pub fn sample(&mut self) -> Vec<GpuSample> {
        if self.gpus.is_empty() {
            self.gpus = enumerate().into_iter().map(Arc::new).collect();
            if self.gpus.is_empty() {
                return Vec::new();
            }
        }
        let mut out: Vec<GpuSample> =
            self.gpus.iter().map(|g| GpuSample { info: g.clone(), ..Default::default() }).collect();
        self.per_process.clear();
        self.engines.clear();
        let Some(c) = self.query.get() else { return out };
        if c.q.collect().is_err() {
            self.query.reset();
            self.collected = 0;
            return out;
        }
        self.collected += 1;

        let (gpus, names, engines, procs) = (&self.gpus, &mut self.names, &mut self.engines, &mut self.per_process);
        let index = |luid| gpus.iter().position(|g| g.luid == luid);
        let mut text = String::new();
        let mut decode = |w: &[u16]| {
            text.clear();
            text.extend(char::decode_utf16(w.iter().copied()).map(|c| c.unwrap_or('?')));
            std::mem::take(&mut text)
        };
        c.q.each(c.engine, |name, v| {
            let s = decode(name);
            let Some(i) = parse(&s) else { return };
            let e = engines.entry((i.luid, i.engine)).or_insert_with(|| (Self::intern(names, i.kind), 0.0));
            e.1 += v;
            if v > 0.0
                && let Some(g) = index(i.luid)
            {
                let p = procs.entry(i.pid).or_default();
                if v as f32 > p.percent {
                    p.percent = (v as f32).min(100.0);
                    p.engine = Some((g as u8, e.0.clone()));
                }
            }
        });
        for (counter, dedicated) in [(c.proc_dedicated, true), (c.proc_shared, false)] {
            let Some(counter) = counter else { continue };
            c.q.each(counter, |name, v| {
                let s = decode(name);
                if let Some(i) = parse(&s) {
                    let p = procs.entry(i.pid).or_default();
                    *(if dedicated { &mut p.dedicated } else { &mut p.shared }) += v as u64;
                }
            });
        }
        for (counter, dedicated) in [(c.dedicated, true), (c.shared, false)] {
            let Some(counter) = counter else { continue };
            c.q.each(counter, |name, v| {
                let s = decode(name);
                if let Some(g) = parse(&s).and_then(|i| out.iter_mut().find(|g| g.info.luid == i.luid)) {
                    let slot = if dedicated { &mut g.dedicated } else { &mut g.shared };
                    *slot = Some(slot.unwrap_or(0) + v as u64);
                }
            });
        }
        for g in &mut out {
            aggregate(g, engines);
        }
        out
    }
}

/// Task Manager semantics: percentages add up per engine across processes, and the adapter
/// is as busy as its busiest engine.
fn aggregate(g: &mut GpuSample, engines: &HashMap<(u64, u16), (Arc<str>, f64)>) {
    for ((luid, _), (kind, v)) in engines {
        if *luid != g.info.luid {
            continue;
        }
        let v = (*v as f32).clamp(0.0, 100.0);
        g.utilization = Some(g.utilization.unwrap_or(0.0).max(v));
        match g.engines.iter_mut().find(|(k, _)| k == kind) {
            Some((_, old)) => *old = old.max(v),
            None => g.engines.push((kind.clone(), v)),
        }
    }
    g.engines.sort_by(|a, b| a.0.cmp(&b.0));
}

/// Hardware adapters, without the software rasterizer.
pub fn enumerate() -> Vec<GpuInfo> {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
    let mut out: Vec<GpuInfo> = Vec::new();
    // SAFETY: plain COM calls on interfaces owned by this function.
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return out };
        for i in 0.. {
            let Ok(a) = f.EnumAdapters1(i) else { break };
            let Ok(d) = a.GetDesc1() else { continue };
            let luid = (d.AdapterLuid.HighPart as u32 as u64) << 32 | u64::from(d.AdapterLuid.LowPart);
            if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 || out.iter().any(|g| g.luid == luid) {
                continue;
            }
            if kmt::Adapter::open(luid).is_ok_and(|a| a.is_indirect_display()) {
                continue;
            }
            let mut g = GpuInfo {
                luid,
                name: crate::platform::windows::from_wide(&d.Description),
                vendor: d.VendorId,
                device: d.DeviceId,
                dedicated_total: d.DedicatedVideoMemory as u64,
                shared_total: d.SharedSystemMemory as u64,
                ..Default::default()
            };
            registry_details(&mut g);
            out.push(g);
        }
    }
    out
}

/// Driver version and feature level as recorded by Windows. Asking Direct3D instead would
/// load the whole user-mode driver into this process.
fn registry_details(g: &mut GpuInfo) {
    const PATH: &str = "SOFTWARE\\Microsoft\\DirectX";
    let Ok(root) = Key::open(Hive::LocalMachine, PATH) else { return };
    for sub in root.subkeys() {
        let Ok(k) = Key::open(Hive::LocalMachine, &format!("{PATH}\\{sub}")) else { continue };
        let qword = |n: &str| {
            let v = k.get(n).ok()??;
            Some(u64::from_le_bytes(v.data.get(..8)?.try_into().ok()?))
        };
        if qword("AdapterLuid") != Some(g.luid) {
            continue;
        }
        if let Some(v) = qword("DriverVersion") {
            g.driver = format!("{}.{}.{}.{}", v >> 48, v >> 32 & 0xFFFF, v >> 16 & 0xFFFF, v & 0xFFFF);
        }
        g.feature_level = k.dword("MaxD3D12FeatureLevel").and_then(|l| match l {
            0xc200 => Some("12 (FL 12.2)"),
            0xc100 => Some("12 (FL 12.1)"),
            0xc000 => Some("12 (FL 12.0)"),
            0xb100 => Some("12 (FL 11.1)"),
            0xb000 => Some("12 (FL 11.0)"),
            _ => None,
        });
        return;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_instances() {
        let i = parse("pid_4312_luid_0x00000001_0x0000D1AB_phys_0_eng_3_engtype_VideoDecode").unwrap();
        assert_eq!(i, Instance { pid: 4312, luid: 0x1_0000_D1AB, engine: 3, kind: "VideoDecode" });
        let i = parse("luid_0x00000000_0x0000D1AB_phys_0").unwrap();
        assert_eq!((i.pid, i.luid), (0, 0xD1AB));
        assert_eq!(parse("pid_1_luid_0x00000000_0x0000D1AB_phys_0_eng_9_engtype_").unwrap().kind, "");
        assert!(parse("garbage").is_none());
        assert!(parse("luid_0x00").is_none());
    }

    #[test]
    fn busiest_engine_wins() {
        let info = Arc::new(GpuInfo { luid: 1, ..Default::default() });
        let mut g = GpuSample { info, ..Default::default() };
        let mut e = HashMap::new();
        e.insert((1, 0), ("3D".into(), 40.0));
        e.insert((1, 1), ("Copy".into(), 10.0));
        e.insert((1, 2), ("Copy".into(), 30.0));
        e.insert((2, 0), ("3D".into(), 99.0));
        aggregate(&mut g, &e);
        assert_eq!(g.utilization, Some(40.0), "engines must not be summed");
        assert_eq!((g.engine("3D"), g.engine("Copy")), (Some(40.0), Some(30.0)));
    }

    #[test]
    #[ignore = "prints timings; run with --ignored --nocapture"]
    fn cost() {
        let mut c = GpuCollector::default();
        for _ in 0..4 {
            let t = std::time::Instant::now();
            let s = c.sample();
            println!("{:?} procs {} {s:?}", t.elapsed(), c.per_process.len());
            std::thread::sleep(std::time::Duration::from_millis(700));
        }
    }
}
