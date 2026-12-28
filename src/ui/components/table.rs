//! Virtualized table: only visible rows are ever built or painted.
use crate::config::TableState;
use crate::core::i18n::t;
use crate::ui::theme::{Palette, body, bold, icon, icons};
use egui::{Align2, Color32, CursorIcon, FontId, Key, Modifiers, Pos2, Rect, Sense, Stroke, TextureId, Ui, pos2, vec2};

pub struct Column {
    pub id: &'static str,
    /// Translation key.
    pub title: &'static str,
    pub width: f32,
    /// Numbers are right-aligned.
    pub right: bool,
    pub default: bool,
    /// Translation key of the header tooltip.
    pub tip: Option<&'static str>,
}

pub const fn col(id: &'static str, title: &'static str, width: f32) -> Column {
    Column { id, title, width, right: false, default: true, tip: None }
}

impl Column {
    pub const fn num(mut self) -> Self {
        self.right = true;
        self
    }
    pub const fn hidden(mut self) -> Self {
        self.default = false;
        self
    }
    pub const fn tip(mut self, key: &'static str) -> Self {
        self.tip = Some(key);
        self
    }
}

#[derive(Default, Clone, Copy)]
pub enum CellIcon {
    #[default]
    None,
    Texture(TextureId),
    Glyph(&'static str),
}

#[derive(Default)]
pub struct Cell {
    pub text: String,
    /// 0–1 heatmap intensity.
    pub heat: Option<f32>,
    pub indent: f32,
    /// `Some(open)` draws a disclosure arrow.
    pub expander: Option<bool>,
    pub icon: CellIcon,
    pub color: Option<Color32>,
    /// Small glyph after the text, e.g. the efficiency leaf.
    pub badge: Option<&'static str>,
    pub tip: Option<String>,
}

impl From<String> for Cell {
    fn from(text: String) -> Self {
        Self { text, ..Default::default() }
    }
}
impl From<&str> for Cell {
    fn from(s: &str) -> Self {
        s.to_owned().into()
    }
}

impl Cell {
    /// Missing value with an explanation.
    pub fn na(tip: &'static str) -> Self {
        Self { text: t("common.na").into(), tip: Some(t(tip).into()), ..Default::default() }
    }
    pub fn heat(mut self, v: f32) -> Self {
        self.heat = Some(v);
        self
    }
}

#[derive(Default, Clone, Copy)]
pub struct RowStyle {
    pub selected: bool,
    pub heading: bool,
    pub background: Option<Color32>,
}

/// Everything the user did to the table in this frame.
#[derive(Default)]
pub struct TableEvents {
    pub click: Option<(usize, Modifiers)>,
    pub double_click: Option<usize>,
    pub toggle: Option<usize>,
    /// Row under the pointer when the context menu was requested.
    pub context: Option<usize>,
    /// Rows to move the cursor by.
    pub step: isize,
    pub activate: bool,
    pub collapse: Option<bool>,
    pub delete: bool,
    pub copy: bool,
    pub select_all: bool,
    pub type_ahead: Option<char>,
    pub modifiers: Modifiers,
    /// The cell under the pointer, for "copy value".
    pub hovered: Option<(usize, &'static str)>,
    pub layout_changed: bool,
}

pub struct Table<'a> {
    pub id: &'static str,
    pub columns: &'a [Column],
    pub state: &'a mut TableState,
    pub palette: &'a Palette,
    pub rows: usize,
    /// Two-line header with a total above the title.
    pub totals: Option<&'a dyn Fn(&'static str) -> Option<(String, f32)>>,
    pub scroll_to: Option<usize>,
    /// Sort order used when the user has not chosen one: `(column, descending)`.
    pub default_sort: (&'static str, bool),
    /// Columns that cannot show data here and are hidden unless requested explicitly.
    pub suppressed: &'a [&'static str],
}

pub const ROW: f32 = 26.0;
const PAD: f32 = 8.0;

impl TableState {
    pub fn is_visible(&self, c: &Column) -> bool {
        self.visible.get(c.id).copied().unwrap_or(c.default)
    }
    pub fn width(&self, c: &Column) -> f32 {
        self.widths.get(c.id).copied().unwrap_or(c.width)
    }
    /// Effective sort column and direction.
    pub fn order<'a>(&'a self, default: (&'a str, bool)) -> (&'a str, bool) {
        self.sort.as_ref().map_or(default, |(c, d)| (c.as_str(), *d))
    }
}

impl Table<'_> {
    pub fn show(
        self,
        ui: &mut Ui,
        style: impl Fn(usize) -> RowStyle,
        mut cell: impl FnMut(usize, &'static str) -> Cell,
        menu: impl FnOnce(&mut Ui),
    ) -> TableEvents {
        let mut ev = TableEvents { modifiers: ui.input(|i| i.modifiers), ..Default::default() };
        let p = self.palette;
        let visible: Vec<&Column> = self
            .columns
            .iter()
            .filter(|c| {
                self.state.is_visible(c) && (!self.suppressed.contains(&c.id) || self.state.visible.contains_key(c.id))
            })
            .collect();
        let mut widths: Vec<f32> = visible.iter().map(|c| self.state.width(c)).collect();
        let avail = ui.available_width();
        let sum: f32 = widths.iter().sum();
        // The first column absorbs spare room, like the name column in Task Manager.
        if let Some(w) = widths.first_mut()
            && sum < avail
        {
            *w += avail - sum;
        }
        let total: f32 = widths.iter().sum();
        let mut xs = Vec::with_capacity(widths.len());
        let mut x = 0.0;
        for w in &widths {
            xs.push(x);
            x += w;
        }

        let header_h = if self.totals.is_some() { 46.0 } else { 28.0 };
        let (header, _) = ui.allocate_exact_size(vec2(avail, header_h), Sense::hover());
        let scroll_id = ui.make_persistent_id((self.id, "scroll"));
        let offset_x = ui.data(|d| d.get_temp::<f32>(scroll_id)).unwrap_or(0.0);

        let mut area = egui::ScrollArea::both().id_salt(self.id).auto_shrink(false).animated(false);
        if let Some(row) = self.scroll_to {
            let h = ui.available_height();
            let y = row as f32 * ROW;
            let key = scroll_id.with("y");
            let cur = ui.data(|d| d.get_temp::<f32>(key)).unwrap_or(0.0);
            if y < cur {
                area = area.vertical_scroll_offset(y);
            } else if y + ROW > cur + h {
                area = area.vertical_scroll_offset(y + ROW - h);
            }
        }
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let rows = self.rows;
        let out = area.show_viewport(ui, |ui, view| {
            ui.set_min_size(vec2(total, rows as f32 * ROW));
            let origin = ui.min_rect().min;
            let clip = ui.clip_rect();
            let resp = ui.interact(clip, ui.scope_id().with("rows"), Sense::click());
            let row_at = |pos: Pos2| {
                let i = ((pos.y - origin.y) / ROW).floor();
                (i >= 0.0 && (i as usize) < rows).then_some(i as usize)
            };
            let col_at = |pos: Pos2| {
                let x = pos.x - origin.x;
                (0..xs.len()).find(|&i| x >= xs[i] && x < xs[i] + widths[i])
            };
            let hover_pos = resp.hover_pos();
            let hover_row = hover_pos.and_then(row_at);
            let first = (view.min.y / ROW).floor().max(0.0) as usize;
            let last = ((view.max.y / ROW).ceil().max(0.0) as usize).min(rows);
            let mut hover_expander = false;
            let mut tip = None;
            for i in first..last {
                let r =
                    Rect::from_min_size(pos2(origin.x, origin.y + i as f32 * ROW), vec2(total.max(clip.width()), ROW));
                let st = style(i);
                let hovered = hover_row == Some(i);
                let bg = if st.selected {
                    Some(p.selection)
                } else if st.background.is_some() {
                    st.background
                } else {
                    (hovered && !st.heading).then_some(p.hover)
                };
                if let Some(c) = bg {
                    ui.painter().rect_filled(r, 0, c);
                }
                for (ci, c) in visible.iter().enumerate() {
                    let cr = Rect::from_min_size(pos2(origin.x + xs[ci], r.min.y), vec2(widths[ci], ROW));
                    if cr.max.x < clip.min.x || cr.min.x > clip.max.x {
                        continue;
                    }
                    let data = cell(i, c.id);
                    let arrow = paint_cell(ui, p, cr, &data, c.right, st);
                    if hovered && let Some(pos) = hover_pos {
                        hover_expander |= arrow.is_some_and(|a| a.contains(pos));
                        if cr.contains(pos) {
                            ev.hovered = Some((i, c.id));
                            tip = data.tip.or_else(|| {
                                let w = text_width(ui, &data.text, st.heading);
                                (w > cr.width() - 2.0 * PAD - data.indent - 24.0 && !data.text.is_empty())
                                    .then_some(data.text)
                            });
                        }
                    }
                }
            }
            if resp.clicked() {
                resp.request_focus();
                if let Some(i) = resp.interact_pointer_pos().and_then(row_at) {
                    if hover_expander || style(i).heading {
                        ev.toggle = Some(i);
                    } else {
                        ev.click = Some((i, ev.modifiers));
                    }
                }
            }
            if resp.double_clicked() && !hover_expander {
                ev.double_click = resp.interact_pointer_pos().and_then(row_at);
            }
            if resp.secondary_clicked() {
                resp.request_focus();
                ev.context = resp.interact_pointer_pos().and_then(row_at);
            }
            let has_focus = resp.has_focus();
            if let Some(t) = tip
                && !resp.context_menu_opened()
            {
                resp.clone().on_hover_ui_at_pointer(|ui| {
                    ui.set_max_width(520.0);
                    ui.label(t);
                });
            }
            let _ = col_at;
            resp.context_menu(menu);
            has_focus
        });
        ui.data_mut(|d| {
            d.insert_temp(scroll_id, out.state.clamped_offset().x);
            d.insert_temp(scroll_id.with("y"), out.state.clamped_offset().y);
        });
        self.header(ui, header, &visible, &xs, &widths, offset_x, &mut ev);
        // Without any other focus the table itself reacts to the keyboard.
        if out.inner || ui.ctx().memory(|m| m.focused().is_none()) {
            keyboard(ui, out.inner_rect.height(), &mut ev);
        }
        ev
    }

    fn header(
        self,
        ui: &mut Ui,
        rect: Rect,
        visible: &[&Column],
        xs: &[f32],
        widths: &[f32],
        offset: f32,
        ev: &mut TableEvents,
    ) {
        let p = self.palette;
        let clip = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        clip.rect_filled(rect, 0, p.content);
        let line = Stroke::new(1.0, p.border);
        clip.hline(rect.x_range(), rect.max.y - 0.5, line);
        let (sort_id, desc) = {
            let (a, b) = self.state.order(self.default_sort);
            (a.to_owned(), b)
        };
        let id = ui.make_persistent_id((self.id, "header"));
        let mut sort_by = None;
        for (i, c) in visible.iter().enumerate() {
            let r = Rect::from_min_size(pos2(rect.min.x + xs[i] - offset, rect.min.y), vec2(widths[i], rect.height()));
            if r.max.x < rect.min.x || r.min.x > rect.max.x {
                continue;
            }
            let grip = Rect::from_x_y_ranges(r.max.x - 4.0..=r.max.x + 4.0, r.y_range()).intersect(rect);
            let mut resp = ui.interact(r.intersect(rect), id.with(c.id), Sense::click());
            if let Some(k) = c.tip {
                resp = resp.on_hover_text(t(k));
            }
            if resp.hovered() {
                clip.rect_filled(r, 0, p.hover);
            }
            let sorted = sort_id == c.id;
            if sorted {
                let glyph = if desc { icon::DOWN } else { icon::UP };
                clip.text(pos2(r.center().x, r.min.y + 1.0), Align2::CENTER_TOP, glyph, icons(8.0), p.weak);
            }
            let title_y = if self.totals.is_some() { r.max.y - 13.0 } else { r.center().y + 1.0 };
            let (anchor, x) =
                if c.right { (Align2::RIGHT_CENTER, r.max.x - PAD) } else { (Align2::LEFT_CENTER, r.min.x + PAD) };
            let cell_clip = clip.with_clip_rect(r.shrink2(vec2(2.0, 0.0)).intersect(rect));
            cell_clip.text(pos2(x, title_y), anchor, t(c.title), body(12.0), p.weak);
            if let Some((text, heat)) = self.totals.and_then(|f| f(c.id)) {
                let color = if heat > 0.9 { p.error } else { p.text };
                cell_clip.text(pos2(x, r.min.y + 18.0), anchor, text, bold(14.0), color);
            }
            clip.vline(r.max.x - 0.5, r.min.y + 8.0..=r.max.y - 6.0, line);
            if resp.clicked() {
                sort_by = Some((c.id, sorted, c.right));
            }
            resp.context_menu(|ui| {
                egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                    for (n, c) in self.columns.iter().enumerate() {
                        let mut on = self.state.is_visible(c);
                        // The first column identifies the row and cannot be removed.
                        if ui.add_enabled(n > 0, egui::Checkbox::new(&mut on, t(c.title))).changed() {
                            self.state.visible.insert(c.id.into(), on);
                            ev.layout_changed = true;
                        }
                    }
                });
                ui.separator();
                if ui.button(t("table.reset")).clicked() {
                    *self.state = TableState::default();
                    ev.layout_changed = true;
                    ui.close();
                }
            });
            // Added after the title so that the grip wins where both overlap.
            let g = ui.interact(grip, id.with((c.id, "grip")), Sense::click_and_drag());
            if g.hovered() || g.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            }
            if g.dragged() {
                let w = (widths[i] + g.drag_delta().x).clamp(40.0, 1600.0);
                self.state.widths.insert(c.id.into(), w);
                ev.layout_changed = true;
            }
            if g.double_clicked() {
                self.state.widths.remove(c.id);
                ev.layout_changed = true;
            }
        }
        if let Some((c, sorted, numeric)) = sort_by {
            // Numbers start with the largest value, text with A.
            self.state.sort = Some((c.into(), if sorted { !desc } else { numeric }));
            ev.layout_changed = true;
        }
    }
}

fn text_width(ui: &Ui, s: &str, heading: bool) -> f32 {
    let f = if heading { bold(13.0) } else { body(13.0) };
    ui.painter().layout_no_wrap(s.to_owned(), f, Color32::WHITE).size().x
}

/// Paints one cell and returns the area of its disclosure arrow.
fn paint_cell(ui: &Ui, p: &Palette, r: Rect, c: &Cell, right: bool, st: RowStyle) -> Option<Rect> {
    let painter = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    if let Some(h) = c.heat
        && !st.selected
        && !st.heading
    {
        painter.rect_filled(r, 0, p.heat(h));
    }
    let y = r.center().y;
    let mut x = r.min.x + PAD + c.indent;
    let mut arrow = None;
    if let Some(open) = c.expander {
        let a = Rect::from_center_size(pos2(x + 6.0, y), vec2(18.0, ROW));
        let g = if open { icon::DOWN } else { icon::RIGHT };
        painter.text(a.center(), Align2::CENTER_CENTER, g, icons(9.0), p.weak);
        arrow = Some(a);
        x += 18.0;
    }
    match c.icon {
        CellIcon::None => {}
        CellIcon::Texture(id) => {
            let ir = Rect::from_center_size(pos2((x + 8.0).round(), y.round()), vec2(16.0, 16.0));
            painter.image(id, ir, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            x += 23.0;
        }
        CellIcon::Glyph(g) => {
            painter.text(pos2(x + 8.0, y), Align2::CENTER_CENTER, g, icons(14.0), p.weak);
            x += 23.0;
        }
    }
    let font: FontId = if st.heading { bold(13.0) } else { body(13.0) };
    let color = c.color.unwrap_or(p.text);
    // Command lines can be thousands of characters long; a cell never shows that much.
    let text = c.text.char_indices().nth(400).map_or(&*c.text, |(i, _)| &c.text[..i]).to_owned();
    let badge = if c.badge.is_some() { 22.0 } else { 0.0 };
    let room = r.max.x - if right { PAD } else { PAD / 2.0 } - x - badge;
    let mut job = egui::text::LayoutJob::simple_singleline(text, font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(room.max(1.0));
    let g = painter.layout_job(job);
    let left = if right { r.max.x - PAD - g.size().x } else { x };
    let tr = Rect::from_min_size(pos2(left, y - g.size().y / 2.0), g.size());
    painter.galley(tr.min, g, color);
    if let Some(b) = c.badge {
        painter.text(pos2(tr.max.x + 12.0, y), Align2::CENTER_CENTER, b, icons(12.0), p.accent);
    }
    arrow
}

fn keyboard(ui: &Ui, height: f32, ev: &mut TableEvents) {
    let page = ((height / ROW) as isize - 1).max(1);
    ui.input(|i| {
        let pressed = |k| i.num_presses(k) as isize;
        ev.step += pressed(Key::ArrowDown) - pressed(Key::ArrowUp);
        ev.step += page * (pressed(Key::PageDown) - pressed(Key::PageUp));
        if i.key_pressed(Key::Home) {
            ev.step = isize::MIN / 2;
        }
        if i.key_pressed(Key::End) {
            ev.step = isize::MAX / 2;
        }
        ev.activate = i.key_pressed(Key::Enter);
        ev.delete = i.key_pressed(Key::Delete);
        if i.key_pressed(Key::ArrowRight) {
            ev.collapse = Some(false);
        }
        if i.key_pressed(Key::ArrowLeft) {
            ev.collapse = Some(true);
        }
        ev.copy = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
        ev.select_all = i.modifiers.command && i.key_pressed(Key::A);
        ev.type_ahead = i.events.iter().find_map(|e| match e {
            egui::Event::Text(s) if !i.modifiers.command => s.chars().next().filter(|c| c.is_alphanumeric()),
            _ => None,
        });
    });
}

/// Finds the next row whose name starts with `c`, beginning after `from`.
pub fn type_ahead(n: usize, from: Option<usize>, c: char, name: impl Fn(usize) -> Option<String>) -> Option<usize> {
    let start = from.map_or(0, |f| f + 1);
    let c = c.to_lowercase().next()?;
    (0..n).map(|i| (start + i) % n).find(|&i| name(i).and_then(|s| s.chars().next()?.to_lowercase().next()) == Some(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_ahead_wraps() {
        let names = ["alpha", "beta", "Bravo", "gamma"];
        let n = |i: usize| Some(names[i].to_owned());
        assert_eq!(type_ahead(4, None, 'b', n), Some(1));
        assert_eq!(type_ahead(4, Some(1), 'B', n), Some(2));
        assert_eq!(type_ahead(4, Some(2), 'b', n), Some(1));
        assert_eq!(type_ahead(4, None, 'z', n), None);
        assert_eq!(type_ahead(0, None, 'z', n), None);
    }

    #[test]
    fn column_state() {
        let c = col("x", "common.na", 80.0).hidden();
        let mut s = TableState::default();
        assert!(!s.is_visible(&c));
        s.visible.insert("x".into(), true);
        s.widths.insert("x".into(), 55.0);
        assert!(s.is_visible(&c));
        assert_eq!(s.width(&c), 55.0);
        assert_eq!(s.order(("a", true)), ("a", true));
    }
}
