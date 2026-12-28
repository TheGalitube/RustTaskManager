//! The title row: name, search, a few commands and the window buttons in one line, like in
//! the Windows 11 Task Manager. `platform::windows::frame` turns it into a real title bar.
use crate::app::{Act, App};
use crate::config::Page;
use crate::core::i18n::t;
use crate::platform::windows::{
    frame::{Area, Button, Layout as Hits},
    icons,
};
use crate::ui::components::widgets;
use crate::ui::theme::{self, icon};
use egui::{Align, Align2, Color32, Layout, Rect, Ui, pos2, vec2};

pub const HEIGHT: f32 = 48.0;
/// Without search and commands, above the graph in the compact view.
pub const HEIGHT_COMPACT: f32 = 32.0;
const BUTTON: egui::Vec2 = vec2(46.0, 32.0);

/// Filled by the window before a frame, read by it afterwards.
#[derive(Default)]
pub struct State {
    pub active: bool,
    pub maximized: bool,
    pub hovered: Option<(Button, bool)>,
    buttons: [Option<Rect>; 3],
    controls: Vec<Rect>,
    height: f32,
    /// `None` until the first frame; then the icon, if the program has one.
    icon: Option<Option<egui::TextureHandle>>,
}

impl State {
    /// Where the window buttons and controls are, in pixels.
    pub fn hits(&self, ppp: f32) -> Hits {
        let px = |r: &Rect| -> Area { [r.min.x, r.min.y, r.max.x, r.max.y].map(|v| (v * ppp).round() as i32) };
        Hits {
            height: (self.height * ppp).round() as i32,
            buttons: self.buttons.map(|r| r.map_or([0; 4], |r| px(&r))),
            controls: self.controls.iter().map(px).collect(),
        }
    }
}

fn load_icon(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let exe = std::env::current_exe().ok()?;
    let size = (16.0 * ctx.pixels_per_point()).round() as u32;
    let i = icons::extract(&exe.to_string_lossy(), 0, size)?;
    let image = egui::ColorImage::from_rgba_unmultiplied([i.size; 2], &i.rgba);
    Some(ctx.load_texture("app-icon", image, egui::TextureOptions::LINEAR))
}

pub fn show(app: &mut App, ui: &mut Ui, compact: bool) {
    let p = app.pal;
    let row = ui.max_rect();
    app.title.height = row.height();
    app.title.controls.clear();
    let middle = row.center().y;
    let weak = if app.title.active { p.text } else { p.weak };

    let logo = Rect::from_center_size(pos2(row.min.x + 24.0, middle), vec2(16.0, 16.0));
    match app.title.icon.get_or_insert_with(|| load_icon(ui.ctx())) {
        Some(i) => {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(i.id(), logo, uv, Color32::WHITE);
        }
        None => {
            ui.painter().text(logo.center(), Align2::CENTER_CENTER, icon::PERFORMANCE, theme::icons(15.0), p.accent);
        }
    }
    let mut left = logo.max.x + 12.0;
    if compact || row.width() >= crate::app::NARROW {
        let at = pos2(row.min.x + 48.0, middle);
        left = ui.painter().text(at, Align2::LEFT_CENTER, t("app.name"), theme::body(12.0), weak).max.x + 16.0;
    }

    let mut right = row.max.x;
    for (i, b) in Button::ALL.into_iter().enumerate().rev() {
        let r = Rect::from_min_size(pos2(right - BUTTON.x, row.min.y), BUTTON);
        right = r.min.x;
        app.title.buttons[i] = Some(r);
        let (hover, held) = app.title.hovered.map_or((false, false), |(h, held)| (h == b, h == b && held));
        let mut color = weak;
        if hover {
            let bg = match b {
                // The red of Windows, the same in every theme.
                Button::Close => Color32::from_rgb(0xC4, 0x2B, 0x1C).gamma_multiply(if held { 0.9 } else { 1.0 }),
                _ if held => p.pressed,
                _ => p.hover,
            };
            ui.painter().rect_filled(r, 0, bg);
            color = if b == Button::Close { Color32::WHITE } else { p.text };
        }
        let glyph = match b {
            Button::Minimize => icon::WINDOW_MINIMIZE,
            Button::Maximize if app.title.maximized => icon::WINDOW_RESTORE,
            Button::Maximize => icon::WINDOW_MAXIMIZE,
            Button::Close => icon::WINDOW_CLOSE,
        };
        ui.painter().text(r.center(), Align2::CENTER_CENTER, glyph, theme::icons(10.0), color);
    }
    if compact {
        return;
    }

    let room = Rect::from_min_max(pos2(left, row.min.y), pos2(right - 6.0, row.max.y));
    let tools = egui::UiBuilder::new().max_rect(room).layout(Layout::right_to_left(Align::Center));
    let tools = ui.scope_builder(tools, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let label = if row.width() >= 1000.0 { t("mini.toggle") } else { "" };
        if widgets::tool(ui, &p, icon::MINI, label, true).on_hover_text(t("mini.desc")).clicked() {
            app.acts.push(Act::ToggleMini);
        }
        let (g, k) = if app.paused { (icon::PLAY, "tool.resume") } else { (icon::PAUSE, "tool.pause") };
        if widgets::tool(ui, &p, g, "", true).on_hover_text(t(k)).clicked() {
            app.toggle_pause();
        }
        if app.paused {
            ui.colored_label(p.accent, t("tool.paused"));
        }
        if app.cfg.gaming {
            ui.colored_label(p.accent, t("settings.gaming"));
        }
        ui.min_rect()
    });
    let tools = tools.inner;
    app.title.controls.push(tools);

    // In the middle of the window, unless something is in the way.
    let max = (tools.min.x - 12.0 - left).max(60.0);
    let w = (row.width() * 0.42).clamp(160.0, 460.0).min(max);
    let x = (row.center().x - w / 2.0).min(tools.min.x - 12.0 - w).max(left);
    let r = Rect::from_center_size(pos2(x + w / 2.0, middle), vec2(w, 30.0));
    app.title.controls.push(r);
    let hint = t(if app.page == Page::Settings { "search.settings" } else { "search.hint" });
    let focus = std::mem::take(&mut app.focus_search);
    let typed = ui
        .scope_builder(egui::UiBuilder::new().max_rect(r), |ui| {
            widgets::search(ui, &p, &mut app.search, hint, w, focus)
        })
        .inner;
    if typed && app.page == Page::Performance {
        // Typing on a page without a list searches the processes instead.
        let s = std::mem::take(&mut app.search);
        app.go(Page::Processes);
        app.search = s;
    }
}
