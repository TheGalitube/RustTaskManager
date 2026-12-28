//! Optional GPU sensors: the display kernel for every vendor, NVML for extra NVIDIA figures.
use crate::core::model::{GpuInfo, GpuSample};
use crate::platform::windows::{kmt, nvml::Nvml};

const VENDOR_NVIDIA: u32 = 0x10DE;

#[derive(Default)]
pub struct Sensors {
    /// Outer `None`: not tried yet. NVML adds several megabytes, so it is loaded on demand.
    nvml: Option<Option<Nvml>>,
    adapters: Vec<(u64, Option<kmt::Adapter>)>,
}

impl Sensors {
    pub fn read(&mut self, gpus: &mut [GpuSample], detailed: bool) {
        let infos: Vec<_> = gpus.iter().map(|g| g.info.clone()).collect();
        self.adapters.retain(|(l, _)| infos.iter().any(|i| i.luid == *l));
        for (i, g) in gpus.iter_mut().enumerate() {
            let luid = g.info.luid;
            if !self.adapters.iter().any(|(l, _)| *l == luid) {
                self.adapters.push((luid, kmt::Adapter::open(luid).ok()));
            }
            if let Some((_, Some(a))) = self.adapters.iter().find(|(l, _)| *l == luid) {
                g.sensors = a.sensors();
            }
            if detailed && g.info.vendor == VENDOR_NVIDIA {
                let same = |o: &GpuInfo| (o.vendor, o.device) == (g.info.vendor, g.info.device);
                let nth = infos[..i].iter().filter(|o| same(o)).count();
                g.nv = self
                    .nvml
                    .get_or_insert_with(Nvml::load)
                    .as_ref()
                    .and_then(|n| n.read(g.info.vendor, g.info.device, nth));
            }
        }
    }

    /// Unloads NVML when nobody looks at GPU details any more.
    pub fn release(&mut self) {
        self.nvml = None;
    }
}
