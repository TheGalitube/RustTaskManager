//! Windows and the event loop. A frame is only drawn when input, new data or a running
//! animation asks for one; otherwise the thread sleeps.
use crate::app::{Act, App, ShellCommand};
use crate::config::{Config, Page, Paths, WindowState};
use crate::core::i18n::t;
use crate::platform::windows::tray::{HiddenWindow, SystemEvent};
use crate::platform::windows::{frame::Frame, gdi, window};
use crate::ui::dialogs::Dialog;
use crate::ui::{mini, render::Renderer, theme};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Icon, Window, WindowId, WindowLevel};

pub enum UserEvent {
    /// New data or a finished job.
    Wake,
    System(SystemEvent),
}

/// A native window with its own egui context and frame buffer.
struct View {
    window: Window,
    hwnd: isize,
    ctx: egui::Context,
    input: egui_winit::State,
    renderer: Renderer,
    repaint_at: Option<Instant>,
    shown: bool,
    /// Set if the title row is part of the interface.
    frame: Option<Frame>,
}

impl View {
    fn new(window: Window, p: &theme::Palette) -> Self {
        let ctx = egui::Context::default();
        ctx.set_fonts(theme::fonts());
        theme::apply(&ctx, p);
        // Without this egui would tessellate on extra threads of its own.
        ctx.options_mut(|o| o.max_passes = 2.try_into().unwrap());
        let input = egui_winit::State::new(ctx.clone(), egui::ViewportId::ROOT, &window, None, None, Some(4096));
        let hwnd = match window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
            _ => 0,
        };
        Self { window, hwnd, ctx, input, renderer: Renderer::default(), repaint_at: None, shown: false, frame: None }
    }

    fn restyle(&self, p: &theme::Palette) {
        theme::apply(&self.ctx, p);
        window::style_titlebar(self.hwnd, p.dark, [p.window.r(), p.window.g(), p.window.b()]);
    }

    fn paint(&mut self, background: egui::Color32, ui: impl FnMut(&mut egui::Ui)) {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        self.repaint_at = None;
        let raw = self.input.take_egui_input(&self.window);
        let mut out = self.ctx.run_ui(raw, ui);
        self.input.handle_platform_output(&self.window, out.platform_output);
        self.renderer.set_textures(&out.textures_delta);
        let ppp = out.pixels_per_point;
        let prims = self.ctx.tessellate(out.shapes, ppp);
        let (w, h) = (size.width as usize, size.height as usize);
        let px = self.renderer.paint([w, h], ppp, background, &prims);
        if !self.shown {
            // Shown cloaked, painted, then revealed: no flash of an empty window.
            self.shown = true;
            window::cloak(self.hwnd, true);
            self.window.set_visible(true);
            gdi::present(self.hwnd, px, w, h);
            window::cloak(self.hwnd, false);
        } else {
            gdi::present(self.hwnd, px, w, h);
        }
        self.renderer.free_textures(&out.textures_delta);
        out.textures_delta.clear();
        let delay = out.viewport_output.values().map(|v| v.repaint_delay).min().unwrap_or(Duration::MAX);
        // At most 60 frames per second, even while something animates.
        self.repaint_at =
            Instant::now().checked_add(delay.max(Duration::from_millis(16))).filter(|_| delay < Duration::MAX);
    }

    fn due(&mut self, now: Instant) -> Option<Instant> {
        let at = self.repaint_at?;
        if at <= now {
            self.repaint_at = None;
            self.window.request_redraw();
            return None;
        }
        Some(at)
    }
}

/// Command line options relevant for the interface.
#[derive(Default, Clone, Debug, PartialEq)]
pub struct Options {
    pub page: Option<Page>,
    /// Started with Windows: honour "start minimized".
    pub autostart: bool,
    /// Prints the time to the first frame and to the first process list, then exits.
    pub measure_startup: bool,
    /// Started by hand, so the questions of the first start may be shown.
    pub welcome: bool,
}

struct Shell {
    app: App,
    options: Options,
    started: Instant,
    main: Option<View>,
    mini: Option<View>,
    system: Option<HiddenWindow>,
    proxy: winit::event_loop::EventLoopProxy<UserEvent>,
    /// The main window is on screen (not in the tray, not minimized).
    visible: bool,
    quit: bool,
    placement: Option<WindowState>,
    icon: Option<Icon>,
}

const TRAY_OPEN: u32 = 1;
const TRAY_RUN: u32 = 2;
const TRAY_MINI: u32 = 3;
const TRAY_PAUSE: u32 = 4;
const TRAY_EXIT: u32 = 9;

pub fn run(cfg: Config, paths: Paths, options: Options, started: Instant) -> Result<(), String> {
    let event_loop = EventLoop::<UserEvent>::with_user_event().build().map_err(|e| e.to_string())?;
    let proxy = event_loop.create_proxy();
    let wake = event_loop.create_proxy();
    let wake = std::sync::Mutex::new(wake);
    let notify: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        let _ = wake.lock().unwrap_or_else(|e| e.into_inner()).send_event(UserEvent::Wake);
    });
    let placement = cfg.window;
    let mut app = App::new(cfg, paths, options.page, notify);
    if options.welcome && app.cfg.first_start {
        app.dialogs.push(Dialog::Welcome { replace: false, autostart: app.autostart, mini: app.cfg.mini.open });
    }
    let mut shell = Shell {
        app,
        options,
        started,
        main: None,
        mini: None,
        system: None,
        proxy,
        visible: false,
        quit: false,
        placement,
        icon: Icon::from_resource(1, None).ok(),
    };
    event_loop.run_app(&mut shell).map_err(|e| e.to_string())
}

/// A saved position is only used if its title bar would be reachable on a current monitor.
fn reachable(el: &ActiveEventLoop, s: &WindowState) -> bool {
    el.available_monitors().any(|m| {
        let (p, z) = (m.position(), m.size());
        s.x + 80 < p.x + z.width as i32
            && s.x + s.w as i32 > p.x + 80
            && s.y >= p.y - 16
            && s.y + 40 < p.y + z.height as i32
    })
}

fn level(on_top: bool) -> WindowLevel {
    if on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal }
}

impl Shell {
    fn create_main(&mut self, el: &ActiveEventLoop) {
        let mut a = Window::default_attributes()
            .with_title(t("app.name"))
            .with_visible(false)
            .with_window_icon(self.icon.clone())
            .with_min_inner_size(LogicalSize::new(480.0, 440.0))
            .with_window_level(level(self.app.cfg.always_on_top))
            .with_inner_size(LogicalSize::new(1120.0, 760.0));
        if let Some(s) = self.placement.filter(|s| reachable(el, s) && s.w > 200 && s.h > 150) {
            a = a.with_position(PhysicalPosition::new(s.x, s.y)).with_inner_size(PhysicalSize::new(s.w, s.h));
        }
        let maximized = self.placement.is_some_and(|s| s.maximized);
        match el.create_window(a) {
            Ok(w) => {
                let mut v = View::new(w, &self.app.pal);
                v.restyle(&self.app.pal);
                match Frame::install(v.hwnd) {
                    Ok(f) => v.frame = Some(f),
                    Err(e) => eprintln!("title row: {e}"),
                }
                // Only now, so that the size to restore is that of a window without title bar.
                if maximized {
                    window::cloak(v.hwnd, true);
                    v.window.set_maximized(true);
                }
                self.app.hwnd = v.hwnd;
                self.main = Some(v);
                self.set_visible(true);
                // Hidden windows get no paint events, so the first frame is drawn directly.
                self.paint_main();
            }
            Err(e) => {
                eprintln!("window: {e}");
                el.exit();
            }
        }
    }

    fn paint_main(&mut self) {
        let Some(v) = &mut self.main else { return };
        let app = &mut self.app;
        app.title.active = v.window.has_focus();
        app.title.maximized = window::is_maximized(v.hwnd);
        app.title.hovered = v.frame.as_ref().and_then(Frame::hovered);
        v.paint(app.pal.window, |ui| app.ui(ui));
        if let Some(f) = &v.frame {
            f.set_layout(app.title.hits(v.ctx.pixels_per_point()));
        }
        self.after_frame();
    }

    fn set_visible(&mut self, on: bool) {
        self.visible = on;
        self.app.hidden = !on;
        self.app.update_demand();
        if !on && let Some(v) = &mut self.main {
            v.renderer.release_frame();
            v.repaint_at = None;
        }
    }

    fn show_main(&mut self, el: &ActiveEventLoop) {
        match &self.main {
            Some(v) => {
                v.window.set_visible(true);
                v.window.set_minimized(false);
                window::activate(v.hwnd);
                v.window.request_redraw();
                self.set_visible(true);
            }
            None => self.create_main(el),
        }
        self.sync_tray();
    }

    fn hide_main(&mut self) {
        if let Some(v) = &self.main {
            v.window.set_visible(false);
        }
        self.set_visible(false);
        self.sync_tray();
    }

    /// The icon is shown whenever it is the way back into the program.
    fn sync_tray(&self) {
        let c = &self.app.cfg;
        let Some(s) = &self.system else { return };
        s.set_menu(vec![
            (TRAY_OPEN, t("tray.open").into()),
            (TRAY_RUN, t("tool.run").into()),
            (TRAY_MINI, t("mini.toggle").into()),
            (TRAY_PAUSE, t(if self.app.paused { "tool.resume" } else { "tool.pause" }).into()),
            (0, String::new()),
            (TRAY_EXIT, t("tray.exit").into()),
        ]);
        let hidden = self.main.as_ref().is_none_or(|v| v.window.is_visible() == Some(false));
        if c.minimize_to_tray || c.close_to_tray || hidden || c.alerts.any() {
            s.show_icon(t("app.name"));
        } else {
            s.hide_icon();
        }
    }

    fn tray_tip(&self) {
        if let Some(s) = &self.system
            && self.app.snap.seq > 0
        {
            let (f, sn) = (&self.app.fmt, &self.app.snap);
            s.set_tip(&format!(
                "{}  {}  |  {}  {}",
                t("col.cpu"),
                f.percent0(sn.cpu.total),
                t("col.memory"),
                f.percent0(sn.memory.percent())
            ));
        }
    }

    fn sync_mini(&mut self, el: &ActiveEventLoop) {
        let open = self.app.cfg.mini.open;
        if !open && let Some(v) = self.mini.take() {
            self.app.cfg.mini.window = placement_of(&v, None);
            self.app.touch_config();
        }
        if open && self.mini.is_none() {
            let m = &self.app.cfg.mini;
            let size = mini::size(m);
            let mut a = Window::default_attributes()
                .with_title(t("mini.title"))
                .with_visible(false)
                .with_decorations(false)
                .with_undecorated_shadow(true)
                .with_resizable(false)
                .with_skip_taskbar(true)
                .with_active(false)
                .with_window_icon(self.icon.clone())
                .with_window_level(level(m.on_top))
                .with_inner_size(LogicalSize::new(size.x, size.y));
            if let Some(s) = m.window.filter(|s| reachable(el, s)) {
                a = a.with_position(PhysicalPosition::new(s.x, s.y));
            }
            match el.create_window(a) {
                Ok(w) => {
                    let v = View::new(w, &self.app.pal);
                    window::set_opacity(v.hwnd, m.opacity);
                    self.mini = Some(v);
                    self.paint_mini();
                }
                Err(e) => {
                    self.app.cfg.mini.open = false;
                    self.app.error(e.to_string());
                }
            }
        }
    }

    fn paint_mini(&mut self) {
        let Some(v) = &mut self.mini else { return };
        let app = &mut self.app;
        let mut out = mini::Output::default();
        v.paint(app.pal.window, |ui| out = mini::show(app, ui));
        if out.drag {
            let _ = v.window.drag_window();
        }
        if out.close {
            self.app.perform(Act::ToggleMini, &v.ctx.clone());
        }
        if out.open_main {
            let _ = self.proxy.send_event(UserEvent::System(SystemEvent::Show));
        }
    }

    fn after_frame(&mut self) {
        for c in std::mem::take(&mut self.app.shell) {
            match c {
                ShellCommand::Quit => self.quit = true,
                ShellCommand::ApplyTheme => self.apply_theme(),
                ShellCommand::ApplyWindowOptions => {
                    if let Some(v) = &self.main {
                        v.window.set_window_level(level(self.app.cfg.always_on_top));
                        v.window.set_title(t("app.name"));
                    }
                    if let Some(v) = &self.mini {
                        let m = &self.app.cfg.mini;
                        v.window.set_window_level(level(m.on_top));
                        window::set_opacity(v.hwnd, m.opacity);
                        let s = mini::size(m);
                        let _ = v.window.request_inner_size(LogicalSize::new(s.x, s.y));
                        v.window.request_redraw();
                    }
                    self.sync_tray();
                }
            }
        }
    }

    fn apply_theme(&mut self) {
        self.app.pal = theme::Palette::from_config(&self.app.cfg);
        for v in self.main.iter().chain(&self.mini) {
            v.restyle(&self.app.pal);
            v.window.request_redraw();
        }
    }

    fn wake(&mut self, el: &ActiveEventLoop) {
        let changed = self.app.poll();
        if let Some(s) = &self.system {
            for (title, text) in self.app.toasts.drain(..) {
                s.show_icon(t("app.name"));
                s.toast(&title, &text);
            }
        }
        if changed {
            if self.visible
                && let Some(v) = &self.main
            {
                v.window.request_redraw();
            }
            if let Some(v) = &self.mini {
                v.window.request_redraw();
            }
            if !self.visible {
                self.tray_tip();
            }
            if self.options.measure_startup && self.app.snap.seq > 0 {
                self.paint_main();
                println!("first_list_ms {:.1}", self.started.elapsed().as_secs_f64() * 1000.0);
                el.exit();
            }
        }
    }

    fn remember_placement(&mut self) {
        if let Some(v) = &self.main
            && self.visible
            && !window::is_minimized(v.hwnd)
        {
            self.placement = placement_of(v, self.placement);
        }
    }
}

/// Position and size to restore next time; a maximized window keeps its previous size.
fn placement_of(v: &View, old: Option<WindowState>) -> Option<WindowState> {
    let (p, s) = (v.window.outer_position().ok()?, v.window.inner_size());
    if window::is_maximized(v.hwnd) {
        let base = old.unwrap_or(WindowState {
            x: p.x + 60,
            y: p.y + 60,
            w: s.width * 2 / 3,
            h: s.height * 2 / 3,
            maximized: true,
        });
        return Some(WindowState { maximized: true, ..base });
    }
    Some(WindowState { x: p.x, y: p.y, w: s.width, h: s.height, maximized: false })
}

impl ApplicationHandler<UserEvent> for Shell {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.system.is_some() || self.main.is_some() {
            return;
        }
        let minimized = self.app.cfg.start_minimized && self.options.autostart;
        if minimized {
            self.set_visible(false);
        } else {
            self.create_main(el);
            if self.options.measure_startup {
                println!("first_frame_ms {:.1}", self.started.elapsed().as_secs_f64() * 1000.0);
            }
        }
        let proxy = self.proxy.clone();
        self.system = HiddenWindow::new(Box::new(move |e| {
            let _ = proxy.send_event(UserEvent::System(e));
        }));
        self.sync_tray();
        self.sync_mini(el);
    }

    fn user_event(&mut self, el: &ActiveEventLoop, e: UserEvent) {
        match e {
            UserEvent::Wake => self.wake(el),
            UserEvent::System(SystemEvent::Show) => self.show_main(el),
            UserEvent::System(SystemEvent::SettingsChanged) => {
                let p = theme::Palette::from_config(&self.app.cfg);
                if p != self.app.pal {
                    self.apply_theme();
                }
            }
            UserEvent::System(SystemEvent::Resumed | SystemEvent::DeviceChanged) => self.app.shared().rescan(),
            UserEvent::System(SystemEvent::TrayCommand(c)) => match c {
                TRAY_OPEN => self.show_main(el),
                TRAY_RUN => {
                    self.app.acts.push(Act::RunDialog);
                    self.show_main(el);
                }
                TRAY_MINI => {
                    self.app.perform(Act::ToggleMini, &egui::Context::default());
                    self.sync_mini(el);
                }
                TRAY_PAUSE => {
                    self.app.toggle_pause();
                    self.sync_tray();
                }
                TRAY_EXIT => el.exit(),
                _ => {}
            },
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, e: WindowEvent) {
        let is_mini = self.mini.as_ref().is_some_and(|v| v.window.id() == id);
        let view = if is_mini { self.mini.as_mut() } else { self.main.as_mut() };
        let Some(v) = view.filter(|v| v.window.id() == id) else { return };
        if matches!(e, WindowEvent::RedrawRequested) {
            if is_mini {
                self.paint_mini();
            } else if self.visible {
                self.paint_main();
            }
            self.sync_mini(el);
            if self.quit {
                el.exit();
            }
            return;
        }
        let r = v.input.on_window_event(&v.window, &e);
        if r.repaint && (is_mini || self.visible) {
            v.window.request_redraw();
        }
        match e {
            WindowEvent::CloseRequested if is_mini => {
                self.app.cfg.mini.open = false;
                self.sync_mini(el);
            }
            WindowEvent::CloseRequested => {
                self.remember_placement();
                if self.app.cfg.close_to_tray || self.mini.is_some() {
                    self.hide_main();
                } else {
                    el.exit();
                }
            }
            WindowEvent::Resized(s) if !is_mini => {
                let minimized = s.width == 0 || s.height == 0;
                if minimized && self.visible {
                    if self.app.cfg.minimize_to_tray {
                        self.hide_main();
                    } else {
                        self.set_visible(false);
                    }
                } else if !minimized {
                    if !self.visible && v.shown && v.window.is_visible() == Some(true) {
                        self.set_visible(true);
                    }
                    self.remember_placement();
                }
            }
            WindowEvent::Moved(_) if !is_mini => self.remember_placement(),
            WindowEvent::Moved(_) => {
                self.app.cfg.mini.window = placement_of(v, None);
                self.app.touch_config();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        let mut next = self.app.next_wake();
        if next.is_some_and(|t| t <= now) {
            self.app.poll();
            next = self.app.next_wake();
        }
        // Commands are otherwise handled after a frame, and a minimised window draws none. The
        // installer of an update waits for this program to exit.
        if self.app.shell.iter().any(|c| matches!(c, ShellCommand::Quit)) {
            el.exit();
            return;
        }
        if self.visible
            && let Some(v) = &mut self.main
        {
            next = next.into_iter().chain(v.due(now)).min();
        }
        if let Some(v) = &mut self.mini {
            next = next.into_iter().chain(v.due(now)).min();
        }
        el.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.remember_placement();
        if let Some(p) = self.placement {
            self.app.cfg.window = Some(p);
        }
        if !self.options.measure_startup {
            self.app.save_now();
        }
        if let Some(s) = &self.system {
            s.hide_icon();
        }
    }
}
