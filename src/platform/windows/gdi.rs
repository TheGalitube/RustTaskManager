//! Presents a CPU-rendered frame. Avoids loading a GPU driver into the process.
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::*;

/// Copies `pixels` (0x00RRGGBB, top-down) to the client area of `hwnd`.
pub fn present(hwnd: isize, pixels: &[u32], width: usize, height: usize) {
    assert!(pixels.len() >= width * height);
    if width == 0 || height == 0 {
        return;
    }
    let hwnd = hwnd as HWND;
    unsafe {
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = width as i32;
        bi.bmiHeader.biHeight = -(height as i32);
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let dc = GetDC(hwnd);
        if dc.is_null() {
            return;
        }
        SetDIBitsToDevice(
            dc,
            0,
            0,
            width as u32,
            height as u32,
            0,
            0,
            0,
            height as u32,
            pixels.as_ptr().cast(),
            &bi,
            DIB_RGB_COLORS,
        );
        ReleaseDC(hwnd, dc);
        ValidateRect(hwnd, std::ptr::null());
    }
}
