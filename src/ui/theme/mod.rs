//! Colours, fonts and metrics modelled on the Windows 11 Task Manager.
use crate::config::{Config, Theme};
use crate::platform::windows::{registry::expand_env, window};
use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, Visuals};
use std::sync::Arc;

/// Glyphs of Segoe Fluent Icons (Windows 11) / Segoe MDL2 Assets (Windows 10); both fonts
/// share these code points and ship with Windows.
pub mod icon {
    pub const MENU: &str = "\u{E700}";
    pub const PROCESSES: &str = "\u{ECAA}";
    pub const PERFORMANCE: &str = "\u{E9D9}";
    pub const HISTORY: &str = "\u{E81C}";
    pub const STARTUP: &str = "\u{EC4A}";
    pub const USERS: &str = "\u{E716}";
    pub const DETAILS: &str = "\u{E8FD}";
    pub const SERVICES: &str = "\u{EA86}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const SEARCH: &str = "\u{E721}";
    pub const CLEAR: &str = "\u{E711}";
    pub const RUN: &str = "\u{E8F4}";
    pub const END: &str = "\u{E733}";
    pub const EFFICIENCY: &str = "\u{EC0A}";
    pub const MORE: &str = "\u{E712}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const WINDOW_MINIMIZE: &str = "\u{E921}";
    pub const WINDOW_MAXIMIZE: &str = "\u{E922}";
    pub const WINDOW_RESTORE: &str = "\u{E923}";
    pub const WINDOW_CLOSE: &str = "\u{E8BB}";
    pub const UPDATE: &str = "\u{E896}";
    pub const PAUSE: &str = "\u{E769}";
    pub const PLAY: &str = "\u{E768}";
    pub const STOP: &str = "\u{E71A}";
    pub const RIGHT: &str = "\u{E76C}";
    pub const DOWN: &str = "\u{E70D}";
    pub const UP: &str = "\u{E70E}";
    pub const STAR: &str = "\u{E735}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const INFO: &str = "\u{E946}";
    pub const MINI: &str = "\u{E8A7}";
    pub const CHECK: &str = "\u{E73E}";
    pub const APP: &str = "\u{ECAA}";
    pub const SUSPENDED: &str = "\u{E769}";
    pub const OPEN: &str = "\u{E8A7}";
    pub const COPY: &str = "\u{E8C8}";
    pub const ADMIN: &str = "\u{E7EF}";
    pub const SERVICE: &str = "\u{EA86}";
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub dark: bool,
    /// Window and sidebar.
    pub window: Color32,
    /// Page background.
    pub content: Color32,
    pub control: Color32,
    pub hover: Color32,
    pub pressed: Color32,
    pub border: Color32,
    pub text: Color32,
    pub weak: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub selection: Color32,
    pub heat: Color32,
    pub new_row: Color32,
    pub dead_row: Color32,
    pub error: Color32,
    pub grid: Color32,
}

pub fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

fn luminance(c: Color32) -> f32 {
    (0.299 * f32::from(c.r()) + 0.587 * f32::from(c.g()) + 0.114 * f32::from(c.b())) / 255.0
}

impl Palette {
    pub fn new(dark: bool, accent: [u8; 3]) -> Self {
        let raw = rgb(accent);
        // Lift dark accents on dark backgrounds (and vice versa) so that they stay visible.
        let accent = if dark && luminance(raw) < 0.55 {
            mix(raw, Color32::WHITE, 0.45)
        } else if !dark && luminance(raw) > 0.55 {
            mix(raw, Color32::BLACK, 0.35)
        } else {
            raw
        };
        let on_accent = if luminance(accent) > 0.55 { Color32::BLACK } else { Color32::WHITE };
        let g = Color32::from_gray;
        if dark {
            let content = g(39);
            Self {
                dark,
                window: g(32),
                content,
                control: g(51),
                hover: g(56),
                pressed: g(48),
                border: g(62),
                text: g(255),
                weak: g(172),
                accent,
                on_accent,
                selection: mix(content, accent, 0.28),
                heat: mix(content, accent, if luminance(accent) > 0.7 { 0.38 } else { 0.6 }),
                new_row: Color32::from_rgb(34, 72, 44),
                dead_row: Color32::from_rgb(92, 38, 38),
                error: Color32::from_rgb(255, 153, 164),
                grid: g(60),
            }
        } else {
            let content = g(251);
            Self {
                dark,
                window: g(243),
                content,
                control: g(255),
                hover: g(234),
                pressed: g(226),
                border: g(218),
                text: g(26),
                weak: g(96),
                accent,
                on_accent,
                selection: mix(content, accent, 0.20),
                heat: mix(content, accent, 0.55),
                new_row: Color32::from_rgb(214, 240, 218),
                dead_row: Color32::from_rgb(250, 214, 214),
                error: Color32::from_rgb(196, 43, 28),
                grid: g(228),
            }
        }
    }

    pub fn from_config(c: &Config) -> Self {
        let dark = match c.theme {
            Theme::Dark => true,
            Theme::Light => false,
            Theme::System => window::system_dark(),
        };
        Self::new(dark, c.accent.or_else(window::accent_color).unwrap_or([0, 120, 212]))
    }

    /// Heatmap background; small values stay visibly tinted like in Task Manager.
    pub fn heat(&self, v: f32) -> Color32 {
        if v <= 0.0 {
            return Color32::TRANSPARENT;
        }
        mix(self.content, self.heat, 0.12 + 0.88 * v.clamp(0.0, 1.0).sqrt())
    }

    /// Readable variant of a graph colour for the current theme.
    pub fn graph(&self, c: [u8; 3]) -> Color32 {
        let c = rgb(c);
        if self.dark { mix(c, Color32::WHITE, 0.25) } else { c }
    }

    pub fn graph_fill(&self, c: Color32) -> Color32 {
        mix(self.content, c, if self.dark { 0.22 } else { 0.16 })
    }
}

pub const SEMIBOLD: &str = "semibold";
pub const ICONS: &str = "icons";

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

pub fn icons(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(ICONS.into()))
}

pub fn body(size: f32) -> FontId {
    FontId::proportional(size)
}

/// Maps a font file read-only. The pages are shared with every other process using it and
/// never count as private memory.
fn map_file(path: &str) -> Option<&'static [u8]> {
    use crate::platform::windows::{Handle, wide};
    use windows_sys::Win32::Storage::FileSystem::*;
    use windows_sys::Win32::System::Memory::*;
    unsafe {
        let f = Handle::new(CreateFileW(
            wide(path).as_ptr(),
            FILE_GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        ))
        .ok()?;
        let mut size = 0;
        if GetFileSizeEx(f.raw(), &mut size) == 0 || size <= 0 {
            return None;
        }
        let m =
            Handle::new(CreateFileMappingW(f.raw(), std::ptr::null(), PAGE_READONLY, 0, 0, std::ptr::null())).ok()?;
        let v = MapViewOfFile(m.raw(), FILE_MAP_READ, 0, 0, 0);
        // The view stays mapped for the life of the process.
        (!v.Value.is_null()).then(|| std::slice::from_raw_parts(v.Value.cast(), size as usize))
    }
}

/// Fonts are taken from Windows; nothing is bundled.
pub fn fonts() -> FontDefinitions {
    let dir = expand_env("%SystemRoot%\\Fonts");
    let mut d = FontDefinitions::empty();
    let mut add = |name: &str, files: &[(&str, u32)]| {
        let found = files.iter().find_map(|(f, i)| Some((map_file(&format!("{dir}\\{f}"))?, *i)));
        found.is_some_and(|(bytes, index)| {
            let mut data = FontData::from_static(bytes);
            data.index = index;
            d.font_data.insert(name.into(), Arc::new(data)).is_none()
        })
    };
    let regular = add("segoe", &[("segoeui.ttf", 0), ("arial.ttf", 0)]);
    let semibold = add("segoe-semibold", &[("seguisb.ttf", 0), ("segoeuib.ttf", 0), ("arialbd.ttf", 0)]);
    let icon = add("segoe-icons", &[("SegoeIcons.ttf", 0), ("segmdl2.ttf", 0)]);
    // Other scripts in window titles and file names.
    let fallbacks: Vec<String> = [
        ("symbols", "seguisym.ttf"),
        ("chinese", "msyh.ttc"),
        ("japanese", "YuGothR.ttc"),
        ("korean", "malgun.ttf"),
        ("thai", "LeelawUI.ttf"),
        ("indic", "Nirmala.ttc"),
    ]
    .iter()
    .filter(|(n, f)| add(n, &[(f, 0)]))
    .map(|(n, _)| (*n).to_owned())
    .collect();

    let chain = |first: &[(&str, bool)]| {
        let mut v: Vec<String> = first.iter().filter(|(_, ok)| *ok).map(|(n, _)| (*n).to_owned()).collect();
        v.extend(fallbacks.iter().cloned());
        v
    };
    let text = chain(&[("segoe", regular)]);
    d.families.insert(FontFamily::Proportional, text.clone());
    d.families.insert(FontFamily::Monospace, text);
    d.families.insert(FontFamily::Name(SEMIBOLD.into()), chain(&[("segoe-semibold", semibold), ("segoe", regular)]));
    d.families.insert(FontFamily::Name(ICONS.into()), chain(&[("segoe-icons", icon), ("segoe", regular)]));
    d
}

pub fn apply(ctx: &egui::Context, p: &Palette) {
    let mut v = if p.dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = p.content;
    v.window_fill = if p.dark { Color32::from_gray(44) } else { Color32::from_gray(252) };
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(8);
    v.menu_corner_radius = CornerRadius::same(7);
    v.extreme_bg_color = p.control;
    v.faint_bg_color = p.hover;
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.selection;
    v.selection.stroke = Stroke::new(1.0, p.text);
    v.error_fg_color = p.error;
    v.weak_text_color = Some(p.weak);
    v.slider_trailing_fill = true;
    let w = &mut v.widgets;
    for (s, bg, stroke) in [
        (&mut w.noninteractive, p.content, p.border),
        (&mut w.inactive, p.control, p.border),
        (&mut w.hovered, p.hover, p.border),
        (&mut w.active, p.pressed, p.border),
        (&mut w.open, p.hover, p.border),
    ] {
        s.bg_fill = bg;
        s.weak_bg_fill = bg;
        s.bg_stroke = Stroke::new(1.0, stroke);
        s.fg_stroke = Stroke::new(1.0, p.text);
        s.corner_radius = CornerRadius::same(4);
        s.expansion = 0.0;
    }
    let mut style = (*ctx.global_style()).clone();
    style.visuals = v;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 4.0);
    style.spacing.interact_size.y = 26.0;
    style.spacing.menu_margin = egui::Margin::same(4);
    style.spacing.scroll = egui::style::ScrollStyle::floating();
    style.text_styles = [
        (TextStyle::Small, body(11.0)),
        (TextStyle::Body, body(13.0)),
        (TextStyle::Button, body(13.0)),
        (TextStyle::Monospace, body(12.0)),
        (TextStyle::Heading, bold(16.0)),
    ]
    .into();
    // Decided by `set_animations`, a new style must not change it.
    style.animation_time = ctx.global_style().animation_time;
    style.interaction.selectable_labels = false;
    ctx.set_theme(if p.dark { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.set_global_style(style);
}

/// Turns all transitions on or off. While nothing moves they cost nothing.
pub fn set_animations(ctx: &egui::Context, on: bool) {
    let time = if on { 0.1 } else { 0.0 };
    if ctx.global_style().animation_time != time {
        ctx.global_style_mut(|s| s.animation_time = time);
    }
}

/// Progress from 0 to 1 since `key` last changed, slowing down towards the end.
/// Also returns the previous key. The first call counts as finished.
pub fn transition<K: PartialEq + Copy + Send + Sync + 'static>(
    ctx: &egui::Context,
    id: egui::Id,
    key: K,
    seconds: f64,
) -> (f32, K) {
    let now = ctx.input(|i| i.time);
    let (current, previous, start) = ctx.data(|d| d.get_temp(id)).unwrap_or((key, key, f64::MIN));
    let (previous, start) = if current == key { (previous, start) } else { (current, now) };
    ctx.data_mut(|d| d.insert_temp(id, (key, previous, start)));
    let x = ((now - start) / seconds).clamp(0.0, 1.0) as f32;
    if x >= 1.0 || ctx.global_style().animation_time == 0.0 {
        return (1.0, previous);
    }
    ctx.request_repaint();
    (1.0 - (1.0 - x).powi(3), previous)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Color32, b: Color32) -> f32 {
        let l = |c: Color32| {
            let f = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
        };
        let (a, b) = (l(a), l(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_is_readable_with_any_accent() {
        for dark in [true, false] {
            for accent in [[0, 120, 212], [255, 255, 0], [0, 0, 0], [255, 255, 255], [232, 17, 35], [16, 137, 62]] {
                let p = Palette::new(dark, accent);
                assert!(contrast(p.text, p.content) > 7.0);
                assert!(contrast(p.weak, p.content) > 4.5);
                assert!(contrast(p.text, p.heat(1.0)) > 3.0, "{dark} {accent:?}");
                assert!(contrast(p.text, p.selection) > 4.5, "{dark} {accent:?}");
                assert!(contrast(p.on_accent, p.accent) > 3.0, "{dark} {accent:?}");
            }
        }
    }

    #[test]
    fn system_fonts_are_found() {
        let f = fonts();
        for n in ["segoe", "segoe-semibold", "segoe-icons"] {
            assert!(f.font_data.contains_key(n), "{n}");
        }
    }
}
