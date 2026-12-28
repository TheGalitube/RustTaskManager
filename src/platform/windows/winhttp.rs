//! HTTPS GET, used only for the update check and the download the user asks for.
use super::{Result, WinError, check, wide};
use windows_sys::Win32::Networking::WinHttp::*;

struct H(*mut core::ffi::c_void);
impl Drop for H {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}
impl H {
    fn new(p: *mut core::ffi::c_void) -> Result<Self> {
        if p.is_null() { Err(WinError::last()) } else { Ok(Self(p)) }
    }
}

const MAX_BODY: usize = 4 << 20;

/// Returns `(HTTP status, body)`.
pub fn get(host: &str, path: &str) -> Result<(u32, Vec<u8>)> {
    get_with(host, path, MAX_BODY, |_| ())
}

/// Reads at most about `max` bytes and reports how many have arrived. Redirects are followed,
/// but never from HTTPS to HTTP.
pub fn get_with(host: &str, path: &str, max: usize, mut progress: impl FnMut(usize)) -> Result<(u32, Vec<u8>)> {
    let null = std::ptr::null();
    unsafe {
        let agent = wide("RustTaskManager");
        let s = H::new(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null, null, 0))?;
        check(WinHttpSetTimeouts(s.0, 5000, 5000, 8000, 8000))?;
        let c = H::new(WinHttpConnect(s.0, wide(host).as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let r = H::new(WinHttpOpenRequest(
            c.0,
            wide("GET").as_ptr(),
            wide(path).as_ptr(),
            null,
            null,
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        check(WinHttpSendRequest(r.0, null, 0, std::ptr::null(), 0, 0, 0))?;
        check(WinHttpReceiveResponse(r.0, std::ptr::null_mut()))?;
        let (mut code, mut len) = (0u32, 4u32);
        check(WinHttpQueryHeaders(
            r.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null,
            (&raw mut code).cast(),
            &mut len,
            std::ptr::null_mut(),
        ))?;
        let mut body = Vec::new();
        let mut buf = [0u8; 16384];
        loop {
            let mut n = 0;
            check(WinHttpReadData(r.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n))?;
            if n == 0 || body.len() > max {
                return Ok((code, body));
            }
            body.extend_from_slice(&buf[..n as usize]);
            progress(body.len());
        }
    }
}
