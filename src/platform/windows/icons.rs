//! Executable icons as RGBA pixels.
use super::wide;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Shell::{SHDefExtractIconW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

/// Square image, straight (non-premultiplied) RGBA.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct IconPixels {
    pub size: usize,
    pub rgba: Vec<u8>,
}

struct Icon(HICON);
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe { DestroyIcon(self.0) };
    }
}

struct Bitmap(HBITMAP);
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.0) };
    }
}

/// Extracts icon `index` from a file, falling back to the shell's icon for it.
pub fn extract(path: &str, index: i32, size: u32) -> Option<IconPixels> {
    let w = wide(path);
    let mut h: HICON = std::ptr::null_mut();
    unsafe {
        if SHDefExtractIconW(w.as_ptr(), index, 0, &mut h, std::ptr::null_mut(), size) != 0 || h.is_null() {
            let mut fi: SHFILEINFOW = std::mem::zeroed();
            SHGetFileInfoW(w.as_ptr(), 0, &mut fi, size_of_val(&fi) as u32, SHGFI_ICON | SHGFI_LARGEICON);
            h = fi.hIcon;
        }
    }
    if h.is_null() { None } else { pixels(&Icon(h)) }
}

fn pixels(icon: &Icon) -> Option<IconPixels> {
    unsafe {
        let mut ii: ICONINFO = std::mem::zeroed();
        if GetIconInfo(icon.0, &mut ii) == 0 {
            return None;
        }
        let mask = Bitmap(ii.hbmMask);
        let color = Bitmap(ii.hbmColor);
        if color.0.is_null() {
            return None; // Monochrome icons are not worth the special case.
        }
        let mut bm: BITMAP = std::mem::zeroed();
        GetObjectW(color.0, size_of_val(&bm) as i32, (&raw mut bm).cast());
        let (w, h) = (bm.bmWidth, bm.bmHeight);
        if w <= 0 || w != h || w > 256 {
            return None;
        }
        let read = |bmp: HBITMAP| {
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            let mut px = vec![0u8; (w * h * 4) as usize];
            let dc = GetDC(std::ptr::null_mut());
            let n = GetDIBits(dc, bmp, 0, h as u32, px.as_mut_ptr().cast(), &mut bi, DIB_RGB_COLORS);
            ReleaseDC(std::ptr::null_mut(), dc);
            (n == h).then_some(px)
        };
        let mut px = read(color.0)?;
        // Icons without an alpha channel carry transparency in the mask bitmap.
        if px.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
            let m = read(mask.0)?;
            for (p, m) in px.as_chunks_mut::<4>().0.iter_mut().zip(m.chunks_exact(4)) {
                p[3] = if m[0] == 0 { 255 } else { 0 };
            }
        }
        px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
        Some(IconPixels { size: w as usize, rgba: px })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn explorer_has_an_icon() {
        let i = super::extract("C:\\Windows\\explorer.exe", 0, 32).unwrap();
        assert_eq!(i.rgba.len(), i.size * i.size * 4);
        assert!(i.rgba.chunks_exact(4).any(|p| p[3] > 0));
    }

    #[test]
    fn no_gdi_leak() {
        use windows_sys::Win32::System::Threading::{GR_GDIOBJECTS, GetCurrentProcess, GetGuiResources};
        let count = || unsafe { GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS) };
        super::extract("C:\\Windows\\explorer.exe", 0, 32);
        let before = count();
        for _ in 0..200 {
            super::extract("C:\\Windows\\explorer.exe", 0, 32);
        }
        // Other tests use GDI at the same time; a leak would add at least 200.
        assert!(count() <= before + 100, "{before} -> {}", count());
    }
}
