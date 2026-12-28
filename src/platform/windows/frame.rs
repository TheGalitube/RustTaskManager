//! Lets the program draw its own title row while the window keeps its real frame. Resizing,
//! shadow, snapping, the snap layouts of the maximise button and the system menu stay Windows'.
use super::{Result, check};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, InvalidateRect, ScreenToClient};
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Minimize,
    Maximize,
    Close,
}

impl Button {
    pub const ALL: [Self; 3] = [Self::Minimize, Self::Maximize, Self::Close];

    fn code(self) -> u32 {
        match self {
            Self::Minimize => HTMINBUTTON,
            Self::Maximize => HTMAXBUTTON,
            Self::Close => HTCLOSE,
        }
    }

    fn from_code(c: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.code() == c)
    }
}

/// `[left, top, right, bottom]` in pixels of the client area.
pub type Area = [i32; 4];

fn inside(a: &Area, x: i32, y: i32) -> bool {
    x >= a[0] && x < a[2] && y >= a[1] && y < a[3]
}

/// What the last frame has drawn into the title row.
#[derive(Default, Clone, PartialEq, Debug)]
pub struct Layout {
    pub height: i32,
    pub buttons: [Area; 3],
    /// Controls that need the mouse themselves; everything else moves the window.
    pub controls: Vec<Area>,
}

impl Layout {
    /// `width` of the client area; `edge` is the height of the upper border, 0 if maximised.
    fn hit(&self, x: i32, y: i32, width: i32, edge: i32) -> u32 {
        let button = Button::ALL.into_iter().zip(&self.buttons).find(|(_, a)| inside(a, x, y));
        if y < edge {
            return match x {
                _ if x < edge * 2 => HTTOPLEFT,
                _ if x >= width - edge * 2 => HTTOPRIGHT,
                _ => HTTOP,
            };
        }
        match button {
            Some((b, _)) => b.code(),
            None if y < self.height && !self.controls.iter().any(|a| inside(a, x, y)) => HTCAPTION,
            None => HTCLIENT,
        }
    }
}

#[derive(Default)]
struct State {
    layout: RefCell<Layout>,
    hover: Cell<Option<Button>>,
    pressed: Cell<Option<Button>>,
}

/// The title row of one window. Must stay on the thread of the window.
pub struct Frame(Rc<State>);

const ID: usize = 1;

impl Frame {
    /// Removes the title bar of Windows. The client area keeps its size.
    pub fn install(hwnd: isize) -> Result<Self> {
        let h = hwnd as HWND;
        let state = Rc::new(State::default());
        unsafe {
            let (mut outer, mut origin) = (std::mem::zeroed::<RECT>(), POINT { x: 0, y: 0 });
            GetWindowRect(h, &mut outer);
            ClientToScreen(h, &mut origin);
            let data = Rc::into_raw(state.clone());
            if let Err(e) = check(SetWindowSubclass(h, Some(proc), ID, data as usize)) {
                drop(Rc::from_raw(data));
                return Err(e);
            }
            let (w, height) = (outer.right - outer.left, outer.bottom - origin.y);
            let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED;
            SetWindowPos(h, std::ptr::null_mut(), 0, 0, w, height, flags);
        }
        Ok(Self(state))
    }

    pub fn set_layout(&self, l: Layout) {
        *self.0.layout.borrow_mut() = l;
    }

    /// The button under the pointer, and whether it is held down.
    pub fn hovered(&self) -> Option<(Button, bool)> {
        self.0.hover.get().map(|b| (b, self.0.pressed.get() == Some(b)))
    }
}

/// Thickness of the invisible sizing border.
unsafe fn border(h: HWND) -> i32 {
    unsafe {
        let dpi = GetDpiForWindow(h).max(96);
        GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, data: usize) -> LRESULT {
    unsafe {
        let state = &*(data as *const State);
        let redraw = || InvalidateRect(h, std::ptr::null(), 0);
        let hover = |b: Option<Button>| {
            if state.hover.replace(b) != b {
                redraw();
            }
        };
        let button = || Button::from_code(w as u32);
        match msg {
            WM_NCCALCSIZE if w != 0 => {
                let p = l as *mut NCCALCSIZE_PARAMS;
                let top = (*p).rgrc[0].top;
                let r = DefSubclassProc(h, msg, w, l);
                if IsIconic(h) == 0 {
                    // A maximised window reaches over the edge of the screen by its border.
                    (*p).rgrc[0].top = top + if IsZoomed(h) != 0 { border(h) } else { 0 };
                }
                return r;
            }
            WM_NCHITTEST => {
                let r = DefSubclassProc(h, msg, w, l);
                if r != HTCLIENT as LRESULT {
                    return r;
                }
                let mut p = POINT { x: i32::from(l as i16), y: i32::from((l >> 16) as i16) };
                ScreenToClient(h, &mut p);
                let mut c: RECT = std::mem::zeroed();
                GetClientRect(h, &mut c);
                let edge = if IsZoomed(h) != 0 { 0 } else { border(h) };
                return state.layout.borrow().hit(p.x, p.y, c.right, edge) as LRESULT;
            }
            WM_NCMOUSEMOVE => {
                hover(button());
                let mut t = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE | TME_NONCLIENT,
                    hwndTrack: h,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut t);
            }
            WM_NCMOUSELEAVE | WM_MOUSEMOVE => {
                state.pressed.set(None);
                hover(None);
            }
            // Windows would draw its own, old-fashioned buttons while the mouse is held.
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if button().is_some() => {
                state.pressed.set(button());
                redraw();
                return 0;
            }
            WM_NCLBUTTONUP if button().is_some() => {
                let b = button();
                if state.pressed.take() == b {
                    let command = match b {
                        Some(Button::Minimize) => SC_MINIMIZE,
                        Some(Button::Maximize) if IsZoomed(h) != 0 => SC_RESTORE,
                        Some(Button::Maximize) => SC_MAXIMIZE,
                        _ => SC_CLOSE,
                    };
                    state.hover.set(None);
                    PostMessageW(h, WM_SYSCOMMAND, command as WPARAM, l);
                }
                redraw();
                return 0;
            }
            WM_DPICHANGED => {
                // winit would add the height of a title bar on every change of the screen.
                let r = DefSubclassProc(h, msg, w, l);
                if IsZoomed(h) == 0 && l != 0 {
                    let to = *(l as *const RECT);
                    let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                    let (w, height) = (to.right - to.left, to.bottom - to.top);
                    SetWindowPos(h, std::ptr::null_mut(), to.left, to.top, w, height, flags);
                }
                return r;
            }
            WM_NCDESTROY => {
                RemoveWindowSubclass(h, Some(proc), ID);
                let r = DefSubclassProc(h, msg, w, l);
                drop(Rc::from_raw(data as *const State));
                return r;
            }
            _ => {}
        }
        DefSubclassProc(h, msg, w, l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_row_moves_the_window_except_over_controls() {
        let b = |i: i32| [662 + i * 46, 0, 708 + i * 46, 32];
        let l = Layout { height: 48, buttons: [b(0), b(1), b(2)], controls: vec![[200, 9, 500, 39]] };
        let hit = |x, y| l.hit(x, y, 800, 8);
        assert_eq!(hit(100, 20), HTCAPTION);
        assert_eq!(hit(300, 20), HTCLIENT);
        assert_eq!(hit(300, 60), HTCLIENT);
        assert_eq!(hit(300, 43), HTCAPTION);
        assert_eq!([hit(670, 20), hit(720, 20), hit(760, 20)], [HTMINBUTTON, HTMAXBUTTON, HTCLOSE]);
        assert_eq!([hit(2, 2), hit(300, 2), hit(798, 2)], [HTTOPLEFT, HTTOP, HTTOPRIGHT]);
        // Maximised there is no border, so the corner closes the window.
        assert_eq!(l.hit(799, 0, 800, 0), HTCLOSE);
    }
}
