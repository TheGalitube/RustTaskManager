//! Optional NVIDIA Management Library, loaded at run time from System32.
use super::wide;
use std::ffi::{c_char, c_void};
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};

type Device = *mut c_void;

#[repr(C)]
struct PciInfo {
    bus_id_legacy: [c_char; 16],
    domain: u32,
    bus: u32,
    device: u32,
    pci_device_id: u32,
    pci_subsystem_id: u32,
    bus_id: [c_char; 32],
}

struct Fns {
    shutdown: unsafe extern "C" fn() -> i32,
    count: unsafe extern "C" fn(*mut u32) -> i32,
    by_index: unsafe extern "C" fn(u32, *mut Device) -> i32,
    pci: unsafe extern "C" fn(Device, *mut PciInfo) -> i32,
    temperature: unsafe extern "C" fn(Device, u32, *mut u32) -> i32,
    power: unsafe extern "C" fn(Device, *mut u32) -> i32,
    clock: unsafe extern "C" fn(Device, u32, *mut u32) -> i32,
    fan: unsafe extern "C" fn(Device, *mut u32) -> i32,
}

pub struct Nvml {
    module: HMODULE,
    f: Fns,
    /// `(vendor/device id, handle)`
    devices: Vec<(u32, Device)>,
}

unsafe impl Send for Nvml {}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct NvReading {
    pub temperature: Option<f32>,
    pub power_w: Option<f32>,
    pub core_mhz: Option<u32>,
    pub memory_mhz: Option<u32>,
    pub fan_percent: Option<u32>,
}

macro_rules! sym {
    ($m:expr, $name:literal) => {
        // SAFETY: the signature matches the documented NVML prototype.
        std::mem::transmute(GetProcAddress($m, concat!($name, "\0").as_ptr())?)
    };
}

impl Nvml {
    pub fn load() -> Option<Self> {
        unsafe {
            let module = LoadLibraryExW(wide("nvml.dll").as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if module.is_null() {
                return None;
            }
            let load = || -> Option<Fns> {
                let init: unsafe extern "C" fn() -> i32 = sym!(module, "nvmlInit_v2");
                let f = Fns {
                    shutdown: sym!(module, "nvmlShutdown"),
                    count: sym!(module, "nvmlDeviceGetCount_v2"),
                    by_index: sym!(module, "nvmlDeviceGetHandleByIndex_v2"),
                    pci: sym!(module, "nvmlDeviceGetPciInfo_v3"),
                    temperature: sym!(module, "nvmlDeviceGetTemperature"),
                    power: sym!(module, "nvmlDeviceGetPowerUsage"),
                    clock: sym!(module, "nvmlDeviceGetClockInfo"),
                    fan: sym!(module, "nvmlDeviceGetFanSpeed"),
                };
                (init() == 0).then_some(f)
            };
            let Some(f) = load() else {
                FreeLibrary(module);
                return None;
            };
            let mut n = 0;
            (f.count)(&mut n);
            let mut devices = Vec::new();
            for i in 0..n {
                let mut d = std::ptr::null_mut();
                let mut pci: PciInfo = std::mem::zeroed();
                if (f.by_index)(i, &mut d) == 0 && (f.pci)(d, &mut pci) == 0 {
                    devices.push((pci.pci_device_id, d));
                }
            }
            Some(Self { module, f, devices })
        }
    }

    /// `nth` distinguishes identical cards.
    pub fn read(&self, vendor: u32, device: u32, nth: usize) -> Option<NvReading> {
        let id = device << 16 | vendor;
        let d = self.devices.iter().filter(|(i, _)| *i == id).nth(nth)?.1;
        let get = |f: &dyn Fn(*mut u32) -> i32| {
            let mut v = 0;
            (f(&mut v) == 0).then_some(v)
        };
        unsafe {
            Some(NvReading {
                temperature: get(&|v| (self.f.temperature)(d, 0, v)).map(|t| t as f32),
                power_w: get(&|v| (self.f.power)(d, v)).map(|p| p as f32 / 1000.0),
                core_mhz: get(&|v| (self.f.clock)(d, 0, v)),
                memory_mhz: get(&|v| (self.f.clock)(d, 2, v)),
                fan_percent: get(&|v| (self.f.fan)(d, v)),
            })
        }
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        unsafe {
            (self.f.shutdown)();
            FreeLibrary(self.module);
        }
    }
}
