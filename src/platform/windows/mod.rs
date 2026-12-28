//! Safe wrappers over the native Windows APIs.
pub mod disk;
pub mod frame;
pub mod gdi;
pub mod icons;
pub mod kmt;
pub mod logon;
pub mod netif;
pub mod nt;
pub mod nvml;
pub mod pdh;
pub mod pipe;
pub mod process;
pub mod registry;
pub mod scm;
pub mod secret;
pub mod shell;
pub mod smbios;
pub mod sysinfo;
pub mod tray;
pub mod version_info;
pub mod wait_chain;
pub mod window;
pub mod winhttp;
pub mod wts;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_CANCELLED, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    FORMAT_MESSAGE_FROM_SYSTEM, FORMAT_MESSAGE_IGNORE_INSERTS, FormatMessageW,
};

/// A Win32 error code that formats itself with the localized system message.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WinError(pub u32);

pub type Result<T> = std::result::Result<T, WinError>;

impl WinError {
    pub const ACCESS_DENIED: Self = Self(ERROR_ACCESS_DENIED);
    /// The user dismissed the UAC prompt.
    pub const CANCELLED: Self = Self(ERROR_CANCELLED);

    pub fn last() -> Self {
        Self(unsafe { GetLastError() })
    }
}

impl std::fmt::Display for WinError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut buf = [0u16; 512];
        let n = unsafe {
            FormatMessageW(
                FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS,
                std::ptr::null(),
                self.0,
                0,
                buf.as_mut_ptr(),
                buf.len() as u32,
                std::ptr::null(),
            )
        };
        let text = String::from_utf16_lossy(&buf[..n as usize]);
        let text = text.trim();
        if text.is_empty() { write!(f, "Windows error {:#x}", self.0) } else { write!(f, "{text} ({})", self.0) }
    }
}

impl std::error::Error for WinError {}

/// Converts a Win32 `BOOL` into a `Result`, capturing `GetLastError`.
pub fn check(ok: i32) -> Result<()> {
    if ok != 0 { Ok(()) } else { Err(WinError::last()) }
}

/// Converts a Win32 status code (registry, PDH, IP helper) into a `Result`.
pub fn check_code(code: u32) -> Result<()> {
    if code == 0 { Ok(()) } else { Err(WinError(code)) }
}

/// Owned kernel handle, closed on drop.
#[derive(Debug)]
pub struct Handle(HANDLE);

// Kernel handles are process-wide and may be used from any thread.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Handle {
    /// Takes ownership of `raw`; null and `INVALID_HANDLE_VALUE` become the last error.
    pub fn new(raw: HANDLE) -> Result<Self> {
        if raw.is_null() || raw == INVALID_HANDLE_VALUE { Err(WinError::last()) } else { Ok(Self(raw)) }
    }

    pub fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// NUL-terminated UTF-16.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Reads UTF-16 up to the first NUL (or the end of the slice).
pub fn from_wide(s: &[u16]) -> String {
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..end])
}

/// Reads a NUL-terminated UTF-16 string.
///
/// # Safety
/// `p` must be null or point to a NUL-terminated UTF-16 string.
pub unsafe fn from_pwstr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let len = (0..).take_while(|&i| *p.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
    }
}

/// A `u8` buffer with 8-byte alignment, for APIs that return variable-length structs.
#[derive(Default)]
pub struct AlignedBuf(Vec<u64>);

impl AlignedBuf {
    pub fn with_bytes(n: usize) -> Self {
        let mut b = Self::default();
        b.ensure(n);
        b
    }
    pub fn ensure(&mut self, bytes: usize) {
        let words = bytes.div_ceil(8);
        if self.0.len() < words {
            self.0.resize(words, 0);
        }
    }
    pub fn len(&self) -> usize {
        self.0.len() * 8
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn as_ptr<T>(&self) -> *const T {
        self.0.as_ptr().cast()
    }
    pub fn as_mut_ptr<T>(&mut self) -> *mut T {
        self.0.as_mut_ptr().cast()
    }
    pub fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.0.as_ptr().cast(), self.len()) }
    }
}

/// Seconds since the Unix epoch for a FILETIME value (100 ns ticks since 1601).
pub fn filetime_to_unix(ft: i64) -> i64 {
    ft / 10_000_000 - 11_644_473_600
}

/// Current time as a FILETIME value.
pub fn unix_to_filetime(secs: i64) -> i64 {
    (secs + 11_644_473_600) * 10_000_000
}

pub fn now_filetime() -> i64 {
    use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
    let mut ft = unsafe { std::mem::zeroed() };
    unsafe { GetSystemTimeAsFileTime(&mut ft) };
    (i64::from(ft.dwHighDateTime) << 32) | i64::from(ft.dwLowDateTime)
}

/// Formats a FILETIME using the user's locale, e.g. "28.12.2026 13:05:11".
pub fn format_filetime(ft: i64) -> String {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::Globalization::{DATE_SHORTDATE, GetDateFormatEx, GetTimeFormatEx};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    unsafe {
        let f = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut local: SYSTEMTIME = std::mem::zeroed();
        if FileTimeToSystemTime(&f, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
        {
            return String::new();
        }
        let mut d = [0u16; 64];
        let mut t = [0u16; 64];
        let null = std::ptr::null();
        GetDateFormatEx(null, DATE_SHORTDATE, &local, null, d.as_mut_ptr(), 64, null);
        GetTimeFormatEx(null, 0, &local, null, t.as_mut_ptr(), 64);
        format!("{} {}", from_wide(&d), from_wide(&t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_roundtrip() {
        assert_eq!(from_wide(&wide("Größe ✓")), "Größe ✓");
        assert_eq!(unsafe { from_pwstr(wide("abc").as_ptr()) }, "abc");
        assert_eq!(unsafe { from_pwstr(std::ptr::null()) }, "");
    }

    #[test]
    fn filetime_epoch() {
        assert_eq!(filetime_to_unix(116_444_736_000_000_000), 0);
        let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        assert!((filetime_to_unix(now_filetime()) - unix).abs() <= 2);
    }

    #[test]
    fn error_text_is_not_empty() {
        assert!(WinError::ACCESS_DENIED.to_string().contains("(5)"));
    }
}
