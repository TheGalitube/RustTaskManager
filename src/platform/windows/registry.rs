//! Minimal RAII registry access.
use super::{Result, WinError, check_code, from_wide, wide};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA};
use windows_sys::Win32::System::Registry::*;

/// Raw registry value: type plus bytes, so that foreign data can be restored bit for bit.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Value {
    pub kind: u32,
    pub data: Vec<u8>,
}

impl Value {
    pub fn sz(s: &str) -> Self {
        Self { kind: REG_SZ, data: wide(s).into_iter().flat_map(u16::to_le_bytes).collect() }
    }
    pub fn dword(v: u32) -> Self {
        Self { kind: REG_DWORD, data: v.to_le_bytes().to_vec() }
    }
    pub fn as_string(&self) -> Option<String> {
        matches!(self.kind, REG_SZ | REG_EXPAND_SZ).then(|| {
            let u: Vec<u16> = self.data.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            from_wide(&u)
        })
    }
    pub fn as_dword(&self) -> Option<u32> {
        (self.kind == REG_DWORD).then(|| Some(u32::from_le_bytes(self.data.get(..4)?.try_into().ok()?)))?
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hive {
    CurrentUser,
    LocalMachine,
}

impl Hive {
    fn raw(self) -> HKEY {
        match self {
            Self::CurrentUser => HKEY_CURRENT_USER,
            Self::LocalMachine => HKEY_LOCAL_MACHINE,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::CurrentUser => "HKCU",
            Self::LocalMachine => "HKLM",
        }
    }
}

pub struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

impl Key {
    pub fn open(hive: Hive, path: &str) -> Result<Self> {
        Self::open_with(hive, path, KEY_READ)
    }

    fn open_with(hive: Hive, path: &str, access: u32) -> Result<Self> {
        let mut k = std::ptr::null_mut();
        check_code(unsafe { RegOpenKeyExW(hive.raw(), wide(path).as_ptr(), 0, access | KEY_WOW64_64KEY, &mut k) })?;
        Ok(Self(k))
    }

    pub fn open_write(hive: Hive, path: &str) -> Result<Self> {
        Self::open_with(hive, path, KEY_READ | KEY_WRITE)
    }

    pub fn create(hive: Hive, path: &str) -> Result<Self> {
        let mut k = std::ptr::null_mut();
        check_code(unsafe {
            RegCreateKeyExW(
                hive.raw(),
                wide(path).as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_READ | KEY_WRITE | KEY_WOW64_64KEY,
                std::ptr::null(),
                &mut k,
                std::ptr::null_mut(),
            )
        })?;
        Ok(Self(k))
    }

    /// `Ok(None)` when the value does not exist.
    pub fn get(&self, name: &str) -> Result<Option<Value>> {
        let name = wide(name);
        let (mut kind, mut len) = (0u32, 0u32);
        loop {
            let mut data = vec![0u8; len as usize + 2];
            len = data.len() as u32;
            let code = unsafe {
                RegQueryValueExW(self.0, name.as_ptr(), std::ptr::null(), &mut kind, data.as_mut_ptr(), &mut len)
            };
            match code {
                0 => {
                    data.truncate(len as usize);
                    return Ok(Some(Value { kind, data }));
                }
                ERROR_FILE_NOT_FOUND => return Ok(None),
                ERROR_MORE_DATA => {}
                e => return Err(WinError(e)),
            }
        }
    }

    pub fn string(&self, name: &str) -> Option<String> {
        self.get(name).ok()??.as_string()
    }

    pub fn dword(&self, name: &str) -> Option<u32> {
        self.get(name).ok()??.as_dword()
    }

    pub fn set(&self, name: &str, v: &Value) -> Result<()> {
        check_code(unsafe {
            RegSetValueExW(self.0, wide(name).as_ptr(), 0, v.kind, v.data.as_ptr(), v.data.len() as u32)
        })
    }

    /// Deleting a missing value is not an error.
    pub fn delete(&self, name: &str) -> Result<()> {
        match unsafe { RegDeleteValueW(self.0, wide(name).as_ptr()) } {
            0 | ERROR_FILE_NOT_FOUND => Ok(()),
            e => Err(WinError(e)),
        }
    }

    pub fn value_names(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut buf = vec![0u16; 16384];
        for i in 0.. {
            let mut len = buf.len() as u32;
            let null = std::ptr::null_mut();
            let r = unsafe {
                RegEnumValueW(self.0, i, buf.as_mut_ptr(), &mut len, std::ptr::null(), null, null.cast(), null)
            };
            if r != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        out
    }

    pub fn subkeys(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut buf = [0u16; 256];
        for i in 0.. {
            let mut len = buf.len() as u32;
            let r = unsafe {
                RegEnumKeyExW(
                    self.0,
                    i,
                    buf.as_mut_ptr(),
                    &mut len,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if r != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        out
    }
}

/// Deletes a key that has no subkeys.
pub fn delete_key(hive: Hive, path: &str) -> Result<()> {
    match unsafe { RegDeleteKeyExW(hive.raw(), wide(path).as_ptr(), KEY_WOW64_64KEY, 0) } {
        0 | ERROR_FILE_NOT_FOUND => Ok(()),
        e => Err(WinError(e)),
    }
}

/// Expands `%VAR%` references.
pub fn expand_env(s: &str) -> String {
    use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
    if !s.contains('%') {
        return s.to_owned();
    }
    let src = wide(s);
    let need = unsafe { ExpandEnvironmentStringsW(src.as_ptr(), std::ptr::null_mut(), 0) };
    let mut buf = vec![0u16; need as usize + 1];
    unsafe { ExpandEnvironmentStringsW(src.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    from_wide(&buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_under_hkcu() {
        let path = format!("Software\\RustTaskManager-test-{}", std::process::id());
        let k = Key::create(Hive::CurrentUser, &path).unwrap();
        k.set("s", &Value::sz("Käse")).unwrap();
        k.set("d", &Value::dword(7)).unwrap();
        assert_eq!(k.string("s").as_deref(), Some("Käse"));
        assert_eq!(k.dword("d"), Some(7));
        assert_eq!(k.get("missing").unwrap(), None);
        assert_eq!(k.value_names().len(), 2);
        k.delete("s").unwrap();
        k.delete("s").unwrap();
        assert_eq!(k.string("s"), None);
        drop(k);
        delete_key(Hive::CurrentUser, &path).unwrap();
        assert!(Key::open(Hive::CurrentUser, &path).is_err());
    }

    #[test]
    fn expands() {
        assert!(!expand_env("%SystemRoot%\\x").contains('%'));
        assert_eq!(expand_env("plain"), "plain");
    }
}
