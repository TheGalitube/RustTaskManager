//! Top-level window enumeration, window activation, theme and accent colour.
use super::{Result, from_wide, registry, wide};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug)]
pub struct AppWindow {
    pub hwnd: isize,
    pub pid: u32,
    pub title: String,
    pub hung: bool,
}

/// Windows that Task Manager would list under "Apps".
pub fn app_windows(out: &mut Vec<AppWindow>) {
    out.clear();
    unsafe { EnumWindows(Some(collect), (&raw mut *out) as LPARAM) };
}

unsafe extern "system" fn collect(hwnd: HWND, l: LPARAM) -> i32 {
    unsafe {
        let out = &mut *(l as *mut Vec<AppWindow>);
        if IsWindowVisible(hwnd) == 0 || !GetWindow(hwnd, GW_OWNER).is_null() {
            return 1;
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW != 0 && ex & WS_EX_APPWINDOW == 0 {
            return 1;
        }
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as _, (&raw mut cloaked).cast(), 4);
        // Shell-cloaked windows are on another virtual desktop and still count as apps.
        if cloaked & !DWM_CLOAKED_SHELL != 0 {
            return 1;
        }
        let mut buf = [0u16; 256];
        // GetWindowText would send a message to windows of our own process and wait for the UI
        // thread, which in turn waits for this thread at exit.
        let n = InternalGetWindowText(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if n == 0 {
            return 1;
        }
        let title = String::from_utf16_lossy(&buf[..n as usize]);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let mut class = [0u16; 64];
        GetClassNameW(hwnd, class.as_mut_ptr(), 64);
        match from_wide(&class).as_str() {
            "Progman" | "WorkerW" | "Shell_TrayWnd" => return 1,
            // Store apps are hosted by ApplicationFrameHost; the real owner is the child window.
            "ApplicationFrameWindow" => {
                let core = FindWindowExW(
                    hwnd,
                    std::ptr::null_mut(),
                    wide("Windows.UI.Core.CoreWindow").as_ptr(),
                    std::ptr::null(),
                );
                if core.is_null() || cloaked != 0 {
                    return 1;
                }
                GetWindowThreadProcessId(core, &mut pid);
            }
            _ => {}
        }
        out.push(AppWindow { hwnd: hwnd as isize, pid, title, hung: IsHungAppWindow(hwnd) != 0 });
        1
    }
}

/// Restores and focuses a window ("Switch to").
pub fn activate(hwnd: isize) {
    let h = hwnd as HWND;
    unsafe {
        if IsIconic(h) != 0 {
            ShowWindowAsync(h, SW_RESTORE);
        }
        SetForegroundWindow(h);
    }
}

/// Asks a window to close, giving the program a chance to save.
pub fn close(hwnd: isize) -> Result<()> {
    super::check(unsafe { PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0) })
}

/// `true` when Windows apps are set to dark mode.
/// "Animation effects" in the Windows settings.
pub fn system_animations() -> bool {
    let mut on = 1i32;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) == 0 || on != 0 }
}

pub fn system_dark() -> bool {
    personalize("AppsUseLightTheme") == Some(0)
}

fn personalize(v: &str) -> Option<u32> {
    registry::Key::open(
        registry::Hive::CurrentUser,
        "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
    )
    .ok()?
    .dword(v)
}

/// The user's accent colour as RGB.
pub fn accent_color() -> Option<[u8; 3]> {
    let v = registry::Key::open(registry::Hive::CurrentUser, "Software\\Microsoft\\Windows\\DWM")
        .ok()?
        .dword("AccentColor")?;
    Some([v as u8, (v >> 8) as u8, (v >> 16) as u8])
}

/// Applies the dark/light caption and paints it in the application's background colour.
pub fn style_titlebar(hwnd: isize, dark: bool, rgb: [u8; 3]) {
    let h = hwnd as HWND;
    let dark = i32::from(dark);
    let color = u32::from(rgb[0]) | u32::from(rgb[1]) << 8 | u32::from(rgb[2]) << 16;
    unsafe {
        DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE as _, (&raw const dark).cast(), 4);
        // Ignored on Windows 10, where the attribute does not exist.
        DwmSetWindowAttribute(h, DWMWA_CAPTION_COLOR as _, (&raw const color).cast(), 4);
    }
}

/// Whole-window opacity, 0.0–1.0.
pub fn set_opacity(hwnd: isize, opacity: f32) {
    let h = hwnd as HWND;
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        if opacity >= 0.999 {
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex & !(WS_EX_LAYERED as isize));
        } else {
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex | WS_EX_LAYERED as isize);
            SetLayeredWindowAttributes(h, 0, (opacity.clamp(0.2, 1.0) * 255.0) as u8, LWA_ALPHA);
        }
    }
}

pub fn find_by_class(class: &str) -> Option<isize> {
    let h = unsafe { FindWindowW(wide(class).as_ptr(), std::ptr::null()) };
    (!h.is_null()).then_some(h as isize)
}

/// Hides a window from the screen while it already counts as visible, so that its first
/// frame can be painted before anybody sees it.
pub fn cloak(hwnd: isize, on: bool) {
    let v = i32::from(on);
    unsafe {
        DwmSetWindowAttribute(hwnd as HWND, DWMWA_CLOAK as u32, (&raw const v).cast(), size_of::<i32>() as u32);
    }
}

/// Whether a top-level window of this class exists.
pub fn exists(class: &str) -> bool {
    unsafe { !FindWindowW(wide(class).as_ptr(), std::ptr::null()).is_null() }
}

/// Asks Windows itself: winit learns of it only after it has reported the new position.
pub fn is_maximized(hwnd: isize) -> bool {
    unsafe { IsZoomed(hwnd as HWND) != 0 }
}

pub fn is_minimized(hwnd: isize) -> bool {
    unsafe { IsIconic(hwnd as HWND) != 0 }
}
