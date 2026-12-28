//! Notification-area icon and system messages, received by a hidden window on the UI thread.
use super::{from_pwstr, wide};
use std::cell::RefCell;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Power::RegisterSuspendResumeNotification;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLASS: &str = "RustTaskManager.Hidden";
const WM_TRAY: u32 = WM_APP + 1;
/// Sent by a second instance: "show yourself".
const WM_ACTIVATE_INSTANCE: u32 = WM_APP + 2;
const ICON_ID: u32 = 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SystemEvent {
    /// Tray icon clicked or another instance was started.
    Show,
    TrayCommand(u32),
    /// Theme, accent colour or other user settings changed.
    SettingsChanged,
    Resumed,
    DeviceChanged,
}

type Callback = Box<dyn Fn(SystemEvent)>;

struct State {
    callback: Callback,
    menu: Vec<(u32, String)>,
    taskbar_created: u32,
    icon: HICON,
    tip: String,
    visible: bool,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

pub struct HiddenWindow(HWND);

impl HiddenWindow {
    /// Must be created on the thread that pumps messages.
    pub fn new(callback: Callback) -> Option<Self> {
        unsafe {
            let hinst = GetModuleHandleW(std::ptr::null());
            let class = wide(CLASS);
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(wndproc);
            wc.hInstance = hinst;
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);
            // Resource 1 is the application icon embedded by build.rs.
            let icon = LoadImageW(hinst, 1 as _, IMAGE_ICON, 0, 0, LR_DEFAULTSIZE | LR_SHARED);
            STATE.with(|s| {
                *s.borrow_mut() = Some(State {
                    callback,
                    menu: Vec::new(),
                    taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
                    icon,
                    tip: String::new(),
                    visible: false,
                });
            });
            // A top-level (not message-only) window, because broadcasts are needed.
            let null = std::ptr::null_mut();
            let h = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                class.as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null,
                null,
                hinst,
                std::ptr::null(),
            );
            if h.is_null() {
                return None;
            }
            // An elevated instance must still accept the message from a normal one.
            ChangeWindowMessageFilterEx(h, WM_ACTIVATE_INSTANCE, MSGFLT_ALLOW, std::ptr::null_mut());
            RegisterSuspendResumeNotification(h, DEVICE_NOTIFY_WINDOW_HANDLE);
            Some(Self(h))
        }
    }

    pub fn set_menu(&self, items: Vec<(u32, String)>) {
        with(|s| s.menu = items);
    }

    pub fn show_icon(&self, tip: &str) {
        with(|s| tip.clone_into(&mut s.tip));
        add_icon(self.0);
    }

    pub fn set_tip(&self, tip: &str) {
        let changed = with(|s| {
            let c = s.visible && s.tip != tip;
            tip.clone_into(&mut s.tip);
            c
        });
        if changed == Some(true) {
            notify(self.0, NIM_MODIFY, NIF_TIP | NIF_SHOWTIP, None);
        }
    }

    pub fn hide_icon(&self) {
        if with(|s| std::mem::replace(&mut s.visible, false)) == Some(true) {
            notify(self.0, NIM_DELETE, 0, None);
        }
    }

    /// Shows a balloon/toast. Requires the icon, which is added temporarily if hidden.
    pub fn toast(&self, title: &str, text: &str) {
        if with(|s| s.visible) != Some(true) {
            add_icon(self.0);
        }
        notify(self.0, NIM_MODIFY, NIF_INFO, Some((title, text)));
    }
}

impl Drop for HiddenWindow {
    fn drop(&mut self) {
        self.hide_icon();
        unsafe { DestroyWindow(self.0) };
    }
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}

fn add_icon(h: HWND) {
    with(|s| s.visible = true);
    notify(h, NIM_ADD, NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP, None);
    notify(h, NIM_SETVERSION, 0, None);
}

fn copy(dst: &mut [u16], s: &str) {
    let n = dst.len() - 1;
    for (d, c) in dst[..n].iter_mut().zip(s.encode_utf16()) {
        *d = c;
    }
}

fn notify(h: HWND, msg: u32, flags: u32, info: Option<(&str, &str)>) {
    unsafe {
        let mut n: NOTIFYICONDATAW = std::mem::zeroed();
        n.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        n.hWnd = h;
        n.uID = ICON_ID;
        n.uFlags = flags;
        n.uCallbackMessage = WM_TRAY;
        n.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        with(|s| {
            n.hIcon = s.icon;
            copy(&mut n.szTip, &s.tip);
        });
        if let Some((title, text)) = info {
            copy(&mut n.szInfoTitle, title);
            copy(&mut n.szInfo, text);
            n.dwInfoFlags = NIIF_WARNING;
        }
        Shell_NotifyIconW(msg, &n);
    }
}

fn emit(e: SystemEvent) {
    // The callback only forwards to an event queue, so holding the borrow is fine.
    STATE.with(|s| {
        if let Ok(s) = s.try_borrow()
            && let Some(s) = s.as_ref()
        {
            (s.callback)(e);
        }
    });
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TRAY => match (l & 0xFFFF) as u32 {
                NIN_SELECT | WM_LBUTTONDBLCLK => emit(SystemEvent::Show),
                WM_CONTEXTMENU => show_menu(h),
                _ => {}
            },
            WM_ACTIVATE_INSTANCE => emit(SystemEvent::Show),
            WM_SETTINGCHANGE if from_pwstr(l as *const u16) == "ImmersiveColorSet" => {
                emit(SystemEvent::SettingsChanged);
            }
            WM_DWMCOLORIZATIONCOLORCHANGED => emit(SystemEvent::SettingsChanged),
            WM_POWERBROADCAST if w as u32 == PBT_APMRESUMEAUTOMATIC => emit(SystemEvent::Resumed),
            WM_DEVICECHANGE => emit(SystemEvent::DeviceChanged),
            // Explorer restarted: the icon has to be added again.
            m if with(|s| m == s.taskbar_created && s.visible) == Some(true) => add_icon(h),
            _ => return DefWindowProcW(h, msg, w, l),
        }
        if msg == WM_POWERBROADCAST { 1 } else { 0 }
    }
}

fn show_menu(h: HWND) {
    let items = with(|s| s.menu.clone()).unwrap_or_default();
    unsafe {
        let menu = CreatePopupMenu();
        for (id, text) in &items {
            if text.is_empty() {
                AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            } else {
                AppendMenuW(menu, MF_STRING, *id as usize, wide(text).as_ptr());
            }
        }
        let mut p: POINT = std::mem::zeroed();
        GetCursorPos(&mut p);
        // Without this the menu would not close when clicking elsewhere.
        SetForegroundWindow(h);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let cmd = TrackPopupMenu(menu, flags, p.x, p.y, 0, h, std::ptr::null());
        DestroyMenu(menu);
        if cmd != 0 {
            emit(SystemEvent::TrayCommand(cmd as u32));
        }
    }
}

/// Brings an already running instance to the front. Returns `false` if there is none.
pub fn activate_running_instance() -> bool {
    unsafe {
        let h = FindWindowW(wide(CLASS).as_ptr(), std::ptr::null());
        if h.is_null() {
            return false;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, &mut pid);
        // We were just launched by the user, so we may pass on the right to take focus.
        AllowSetForegroundWindow(pid);
        PostMessageW(h, WM_ACTIVATE_INSTANCE, 0, 0) != 0
    }
}
