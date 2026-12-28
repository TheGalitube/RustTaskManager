//! File description and publisher from an executable's version resource.
use super::{from_pwstr, wide};
use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct VersionInfo {
    pub description: String,
    pub company: String,
    pub product: String,
    pub version: String,
}

pub fn read(path: &str) -> Option<VersionInfo> {
    let path = wide(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(path.as_ptr(), std::ptr::null_mut());
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let query = |sub: &str| {
            let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
            (VerQueryValueW(data.as_ptr().cast(), wide(sub).as_ptr(), &mut p, &mut len) != 0 && len > 0)
                .then_some((p.cast::<u16>(), len))
        };
        // Prefer the language the file declares; fall back to common ones.
        let mut langs = Vec::new();
        if let Some((p, len)) = query("\\VarFileInfo\\Translation") {
            for i in 0..len as usize / 4 {
                langs.push((*p.add(i * 2), *p.add(i * 2 + 1)));
            }
        }
        langs.extend([(0x409, 0x4B0), (0x409, 0x4E4), (0, 0x4B0)]);
        let field = |name: &str| {
            langs
                .iter()
                .find_map(|(l, c)| {
                    let (p, _) = query(&format!("\\StringFileInfo\\{l:04x}{c:04x}\\{name}"))?;
                    let s = from_pwstr(p).trim().to_owned();
                    (!s.is_empty()).then_some(s)
                })
                .unwrap_or_default()
        };
        Some(VersionInfo {
            description: field("FileDescription"),
            company: field("CompanyName"),
            product: field("ProductName"),
            version: field("FileVersion"),
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_system_binary() {
        let v = super::read("C:\\Windows\\System32\\kernel32.dll").unwrap();
        assert!(v.company.contains("Microsoft"), "{v:?}");
        assert!(super::read("C:\\does\\not\\exist.exe").is_none());
    }
}
