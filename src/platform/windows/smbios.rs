//! Memory module details from the firmware's SMBIOS tables (type 17 records).
use windows_sys::Win32::System::SystemInformation::GetSystemFirmwareTable;

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct MemoryModules {
    pub slots: u32,
    pub used: u32,
    /// MT/s of the slowest module, if reported.
    pub speed: Option<u32>,
    pub kind: Option<&'static str>,
    pub form_factor: Option<&'static str>,
}

pub fn memory_modules() -> Option<MemoryModules> {
    let rsmb = u32::from_be_bytes(*b"RSMB");
    let size = unsafe { GetSystemFirmwareTable(rsmb, 0, std::ptr::null_mut(), 0) };
    let mut buf = vec![0u8; size as usize];
    let n = unsafe { GetSystemFirmwareTable(rsmb, 0, buf.as_mut_ptr(), size) };
    // RawSMBIOSData has an 8-byte header before the tables.
    (n > 8).then(|| parse(&buf[8..]))
}

fn parse(mut t: &[u8]) -> MemoryModules {
    let mut m = MemoryModules::default();
    while t.len() >= 4 {
        let (kind, len) = (t[0], t[1] as usize);
        if len < 4 || len > t.len() || kind == 127 {
            break;
        }
        if kind == 17 {
            device(&t[..len], &mut m);
        }
        // The formatted area is followed by strings and a double NUL.
        let strings = &t[len..];
        match strings.windows(2).position(|w| w == [0, 0]) {
            Some(end) => t = &strings[end + 2..],
            None => break,
        }
    }
    m
}

fn device(r: &[u8], m: &mut MemoryModules) {
    let u16_at = |o: usize| r.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    // Some boards list on-board flash or "system ROM" as memory devices.
    if u16_at(0x0C).is_none() || r.get(0x12) == Some(&0x09) {
        return;
    }
    m.slots += 1;
    if u16_at(0x0C) == Some(0) {
        return;
    }
    m.used += 1;
    // Prefer the configured speed over the module's rated speed.
    let speed = [0x20, 0x15].iter().filter_map(|&o| u16_at(o)).find(|&s| s != 0 && s != 0xFFFF);
    if let Some(s) = speed {
        m.speed = Some(m.speed.map_or(u32::from(s), |c| c.min(u32::from(s))));
    }
    m.kind = m.kind.or(match r.get(0x12) {
        Some(0x18) => Some("DDR3"),
        Some(0x1A) => Some("DDR4"),
        Some(0x1B) => Some("LPDDR"),
        Some(0x1C) => Some("LPDDR2"),
        Some(0x1D) => Some("LPDDR3"),
        Some(0x1E) => Some("LPDDR4"),
        Some(0x22) => Some("DDR5"),
        Some(0x23) => Some("LPDDR5"),
        _ => None,
    });
    m.form_factor = m.form_factor.or(match r.get(0x0E) {
        Some(0x09) => Some("DIMM"),
        Some(0x0B) => Some("Row of chips"),
        Some(0x0D) => Some("SODIMM"),
        _ => None,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module(size: u16, speed: u16) -> Vec<u8> {
        let mut r = vec![0u8; 0x22];
        r[0] = 17;
        r[1] = 0x22;
        r[0x0C..0x0E].copy_from_slice(&size.to_le_bytes());
        r[0x0E] = 9;
        r[0x12] = 0x1A;
        r[0x20..0x22].copy_from_slice(&speed.to_le_bytes());
        r.extend(b"DIMM_A1\0\0");
        r
    }

    #[test]
    fn counts_slots() {
        let mut t = module(16384, 3600);
        t.extend(module(0, 0));
        t.extend(module(16384, 3200));
        let m = parse(&t);
        assert_eq!((m.slots, m.used, m.speed), (3, 2, Some(3200)));
        assert_eq!((m.kind, m.form_factor), (Some("DDR4"), Some("DIMM")));
    }

    #[test]
    fn survives_garbage() {
        parse(&[17, 200, 0, 0, 1, 2]);
        parse(&[17, 1, 0, 0]);
        parse(&[]);
    }

    #[test]
    fn real_table_parses() {
        if let Some(m) = memory_modules() {
            assert!(m.used <= m.slots);
        }
    }
}
