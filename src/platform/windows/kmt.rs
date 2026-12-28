//! Vendor-neutral GPU sensors from the display kernel (the source Task Manager uses).
use super::{Result, WinError};

#[repr(C)]
#[derive(Clone, Copy)]
struct Luid {
    low: u32,
    high: i32,
}

#[repr(C)]
struct OpenFromLuid {
    luid: Luid,
    adapter: u32,
}

#[repr(C)]
struct QueryAdapterInfo {
    adapter: u32,
    kind: i32,
    data: *mut core::ffi::c_void,
    size: u32,
}

#[repr(C)]
#[derive(Default)]
struct AdapterPerfData {
    physical_index: u32,
    memory_frequency: u64,
    max_memory_frequency: u64,
    max_memory_frequency_oc: u64,
    memory_bandwidth: u64,
    pcie_bandwidth: u64,
    fan_rpm: u32,
    /// Tenths of a percent of the power limit.
    power: u32,
    /// Tenths of a degree Celsius.
    temperature: u32,
    power_state_override: u8,
}

#[repr(C)]
#[derive(Default)]
struct NodePerfData {
    node: u32,
    physical_index: u32,
    frequency: u64,
    max_frequency: u64,
    max_frequency_oc: u64,
    voltage: u32,
    voltage_max: u32,
    voltage_max_oc: u32,
    max_transition_latency: u64,
}

const KMTQAITYPE_ADAPTERTYPE: i32 = 15;
const KMTQAITYPE_NODEPERFDATA: i32 = 61;
const KMTQAITYPE_ADAPTERPERFDATA: i32 = 62;

#[link(name = "gdi32")]
unsafe extern "system" {
    fn D3DKMTOpenAdapterFromLuid(p: *mut OpenFromLuid) -> i32;
    fn D3DKMTQueryAdapterInfo(p: *mut QueryAdapterInfo) -> i32;
    fn D3DKMTCloseAdapter(p: *const u32) -> i32;
}

pub struct Adapter(u32);

impl Drop for Adapter {
    fn drop(&mut self) {
        unsafe { D3DKMTCloseAdapter(&self.0) };
    }
}

/// `None` fields are not reported by the driver.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Sensors {
    pub temperature: Option<f32>,
    pub fan_rpm: Option<u32>,
    pub power_percent: Option<f32>,
    pub memory_mhz: Option<u32>,
    pub core_mhz: Option<u32>,
}

impl Adapter {
    pub fn open(luid: u64) -> Result<Self> {
        let mut o = OpenFromLuid { luid: Luid { low: luid as u32, high: (luid >> 32) as i32 }, adapter: 0 };
        let st = unsafe { D3DKMTOpenAdapterFromLuid(&mut o) };
        if st < 0 { Err(WinError(st as u32)) } else { Ok(Self(o.adapter)) }
    }

    fn query<T: Default>(&self, kind: i32, mut data: T) -> Option<T> {
        let mut q =
            QueryAdapterInfo { adapter: self.0, kind, data: (&raw mut data).cast(), size: size_of::<T>() as u32 };
        (unsafe { D3DKMTQueryAdapterInfo(&mut q) } >= 0).then_some(data)
    }

    /// Virtual monitors (remote desktop, streaming tools, emulators) appear as a second copy of
    /// the graphics card they render on. Bit 6 of the adapter type marks them.
    pub fn is_indirect_display(&self) -> bool {
        self.query(KMTQAITYPE_ADAPTERTYPE, 0u32).is_some_and(|t| t & (1 << 6) != 0)
    }

    pub fn sensors(&self) -> Sensors {
        let mut s = Sensors::default();
        let nz = |v: u32| (v != 0).then_some(v);
        if let Some(d) = self.query(KMTQAITYPE_ADAPTERPERFDATA, AdapterPerfData::default()) {
            s.temperature = nz(d.temperature).map(|t| t as f32 / 10.0);
            // Drivers report 0 both for "stopped" and "unsupported"; only trust it alongside other data.
            s.fan_rpm = if d.temperature != 0 { Some(d.fan_rpm) } else { nz(d.fan_rpm) };
            s.power_percent = nz(d.power).map(|p| p as f32 / 10.0);
            s.memory_mhz = nz((d.memory_frequency / 1_000_000) as u32);
        }
        if let Some(d) = self.query(KMTQAITYPE_NODEPERFDATA, NodePerfData::default()) {
            s.core_mhz = nz((d.frequency / 1_000_000) as u32);
        }
        s
    }
}
