//! Physical drives. Opened without read/write access, so no administrator rights are needed.
use super::{AlignedBuf, Handle, Result, check, wide};
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DriveKind {
    #[default]
    Unknown,
    Hdd,
    Ssd,
    Nvme,
    Usb,
    Virtual,
}

impl DriveKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "Disk",
            Self::Hdd => "HDD",
            Self::Ssd => "SSD",
            Self::Nvme => "SSD (NVMe)",
            Self::Usb => "USB",
            Self::Virtual => "Virtual",
        }
    }
}

#[derive(Clone, Default, Debug)]
pub struct DriveInfo {
    pub index: u32,
    pub model: String,
    pub kind: DriveKind,
    pub capacity: u64,
    /// Mounted volumes, e.g. ["C:", "D:"].
    pub letters: Vec<String>,
}

/// Cumulative counters, times in 100 ns units.
#[derive(Clone, Copy, Default, Debug)]
pub struct DriveCounters {
    pub read_bytes: i64,
    pub write_bytes: i64,
    pub read_time: i64,
    pub write_time: i64,
    pub idle_time: i64,
    pub transfers: u32,
    pub queue: u32,
    pub time: i64,
}

pub struct Drive {
    handle: Handle,
    pub info: DriveInfo,
}

fn ioctl<I>(h: &Handle, code: u32, input: Option<&I>, out: &mut AlignedBuf) -> Result<u32> {
    let mut n = 0;
    check(unsafe {
        DeviceIoControl(
            h.raw(),
            code,
            input.map_or(std::ptr::null(), |i| std::ptr::from_ref(i).cast()),
            if input.is_some() { size_of::<I>() as u32 } else { 0 },
            out.as_mut_ptr(),
            out.len() as u32,
            &mut n,
            std::ptr::null_mut(),
        )
    })?;
    Ok(n)
}

fn open(path: &str) -> Result<Handle> {
    Handle::new(unsafe {
        CreateFileW(
            wide(path).as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    })
}

fn property(id: STORAGE_PROPERTY_ID) -> STORAGE_PROPERTY_QUERY {
    let mut q: STORAGE_PROPERTY_QUERY = unsafe { std::mem::zeroed() };
    q.PropertyId = id;
    q.QueryType = PropertyStandardQuery;
    q
}

/// `(drive letter, physical drive numbers)` for every fixed or removable volume.
fn volume_map() -> Vec<(String, Vec<u32>)> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .filter_map(|i| {
            let l = format!("{}:", (b'A' + i) as char);
            let kind = unsafe { GetDriveTypeW(wide(&format!("{l}\\")).as_ptr()) };
            if kind != 2 && kind != 3 {
                return None; // Neither removable nor fixed.
            }
            let h = open(&format!("\\\\.\\{l}")).ok()?;
            let mut out = AlignedBuf::with_bytes(1024);
            ioctl::<()>(&h, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, None, &mut out).ok()?;
            let e = unsafe { &*out.as_ptr::<VOLUME_DISK_EXTENTS>() };
            let ext = unsafe { std::slice::from_raw_parts(e.Extents.as_ptr(), e.NumberOfDiskExtents as usize) };
            Some((l, ext.iter().map(|x| x.DiskNumber).collect()))
        })
        .collect()
}

pub fn enumerate() -> Vec<Drive> {
    let volumes = volume_map();
    (0..32)
        .filter_map(|index| {
            let handle = open(&format!("\\\\.\\PhysicalDrive{index}")).ok()?;
            let mut info = describe(&handle, index);
            info.letters = volumes.iter().filter(|(_, d)| d.contains(&index)).map(|(l, _)| l.clone()).collect();
            Some(Drive { handle, info })
        })
        .collect()
}

fn describe(h: &Handle, index: u32) -> DriveInfo {
    let mut info = DriveInfo { index, ..Default::default() };
    let mut out = AlignedBuf::with_bytes(4096);
    let mut bus = 0;
    if ioctl(h, IOCTL_STORAGE_QUERY_PROPERTY, Some(&property(StorageDeviceProperty)), &mut out).is_ok() {
        let d = unsafe { &*out.as_ptr::<STORAGE_DEVICE_DESCRIPTOR>() };
        bus = d.BusType;
        let text = |off: u32| {
            let b = out.bytes().get(off as usize..).filter(|_| off != 0).unwrap_or(&[]);
            let end = b.iter().position(|&c| c == 0).unwrap_or(0);
            String::from_utf8_lossy(&b[..end]).trim().to_owned()
        };
        let vendor = text(d.VendorIdOffset);
        let product = text(d.ProductIdOffset);
        // NVMe/SATA drives often report "NVMe"/"ATA" or nothing as the vendor.
        info.model = if vendor.is_empty() || vendor == "NVMe" || vendor == "ATA" {
            product
        } else {
            format!("{vendor} {product}")
        };
    }
    let seek = ioctl(h, IOCTL_STORAGE_QUERY_PROPERTY, Some(&property(StorageDeviceSeekPenaltyProperty)), &mut out)
        .ok()
        .map(|_| unsafe { (*out.as_ptr::<DEVICE_SEEK_PENALTY_DESCRIPTOR>()).IncursSeekPenalty });
    info.kind = match (bus, seek) {
        (b, _) if b == BusTypeNvme => DriveKind::Nvme,
        (b, _) if b == BusTypeUsb => DriveKind::Usb,
        (b, _) if b == BusTypeVirtual || b == BusTypeFileBackedVirtual => DriveKind::Virtual,
        (_, Some(0)) => DriveKind::Ssd,
        (_, Some(_)) => DriveKind::Hdd,
        _ => DriveKind::Unknown,
    };
    if ioctl::<()>(h, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, None, &mut out).is_ok() {
        info.capacity = unsafe { (*out.as_ptr::<DISK_GEOMETRY_EX>()).DiskSize } as u64;
    }
    info
}

impl Drive {
    pub fn counters(&self) -> Result<DriveCounters> {
        let mut out = AlignedBuf::with_bytes(size_of::<DISK_PERFORMANCE>());
        ioctl::<()>(&self.handle, IOCTL_DISK_PERFORMANCE, None, &mut out)?;
        let p = unsafe { &*out.as_ptr::<DISK_PERFORMANCE>() };
        Ok(DriveCounters {
            read_bytes: p.BytesRead,
            write_bytes: p.BytesWritten,
            read_time: p.ReadTime,
            write_time: p.WriteTime,
            idle_time: p.IdleTime,
            transfers: p.ReadCount.wrapping_add(p.WriteCount),
            queue: p.QueueDepth,
            time: p.QueryTime,
        })
    }

    /// Degrees Celsius, if the drive reports a temperature through the storage stack.
    pub fn temperature(&self) -> Option<f32> {
        let mut out = AlignedBuf::with_bytes(512);
        let q = property(StorageDeviceTemperatureProperty);
        ioctl(&self.handle, IOCTL_STORAGE_QUERY_PROPERTY, Some(&q), &mut out).ok()?;
        let d = unsafe { &*out.as_ptr::<STORAGE_TEMPERATURE_DATA_DESCRIPTOR>() };
        if d.InfoCount == 0 {
            return None;
        }
        let t = unsafe { (*d.TemperatureInfo.as_ptr()).Temperature };
        // Drivers use the minimum value for "not reported"; 0 is equally meaningless here.
        (t > 0 && t < 200).then_some(f32::from(t))
    }

    /// Remaining endurance in percent from the NVMe health log. `None` if not readable.
    pub fn health_percent(&self) -> Option<u8> {
        if self.info.kind != DriveKind::Nvme {
            return None;
        }
        #[repr(C)]
        struct Request {
            property: STORAGE_PROPERTY_ID,
            query: STORAGE_QUERY_TYPE,
            data: STORAGE_PROTOCOL_SPECIFIC_DATA,
        }
        const HEALTH_LOG_PAGE: u32 = 2;
        const LOG_SIZE: u32 = 512;
        let mut r: Request = unsafe { std::mem::zeroed() };
        r.property = StorageDeviceProtocolSpecificProperty;
        r.query = PropertyStandardQuery;
        r.data.ProtocolType = ProtocolTypeNvme;
        r.data.DataType = NVMeDataTypeLogPage as u32;
        r.data.ProtocolDataRequestValue = HEALTH_LOG_PAGE;
        r.data.ProtocolDataOffset = size_of::<STORAGE_PROTOCOL_SPECIFIC_DATA>() as u32;
        r.data.ProtocolDataLength = LOG_SIZE;
        let header = size_of::<STORAGE_PROTOCOL_DATA_DESCRIPTOR>();
        let mut out = AlignedBuf::with_bytes(header + LOG_SIZE as usize);
        ioctl(&self.handle, IOCTL_STORAGE_QUERY_PROPERTY, Some(&r), &mut out).ok()?;
        // Byte 5 of the log is "Percentage Used" and may exceed 100.
        let used = *out.bytes().get(header + 5)?;
        Some(100u8.saturating_sub(used))
    }
}

/// `(free, total)` bytes of a volume such as "C:".
pub fn volume_space(letter: &str) -> Option<(u64, u64)> {
    let (mut free, mut total) = (0, 0);
    let ok = unsafe {
        GetDiskFreeSpaceExW(wide(&format!("{letter}\\")).as_ptr(), std::ptr::null_mut(), &mut total, &mut free)
    };
    (ok != 0).then_some((free, total))
}

#[cfg(test)]
mod tests {
    #[test]
    fn system_drive_is_listed() {
        let d = super::enumerate();
        let sys = d.iter().find(|d| d.info.letters.iter().any(|l| l == "C:")).expect("C: not mapped");
        assert!(sys.info.capacity > 1 << 30 && !sys.info.model.is_empty());
        let c = sys.counters().unwrap();
        assert!(c.read_bytes > 0 && c.time > 0);
        let (free, total) = super::volume_space("C:").unwrap();
        assert!(free < total);
    }
}
