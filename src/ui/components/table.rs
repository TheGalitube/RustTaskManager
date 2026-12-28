//! Virtualized table: only visible rows are ever built or painted.
use crate::config::TableState;
use crate::core::i18n::t;
use crate::ui::components::widgets::no_results;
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
    pub clear_search: bool,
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
    /// The current search, to explain an empty list.
    pub search: &'a str,
}

pub const ROW: f32 = 26.0;
const PAD: f32 = 8.0;
/// No column gets narrower than this, not even by hand.
const NARROWEST: f32 = 40.0;
/// Half the width of the area that grabs a column border.
const GRIP: f32 = 6.0;

/// Fits columns into the window: spare room goes to the columns with `grow`, missing room is
/// taken from the widest columns first, so short texts stay readable.
fn fit(natural: &[f32], min: &[f32], grow: &[f32], avail: f32) -> Vec<f32> {
    let sum: f32 = natural.iter().sum();
    if sum <= avail {
        let total: f32 = grow.iter().sum::<f32>().max(1.0);
        return natural.iter().zip(grow).map(|(n, g)| n + (avail - sum) * g / total).collect();
    }
    // No column is wider than `limit`, except for its minimum.
    let cut = |limit: f32| natural.iter().zip(min).map(move |(n, m)| n.min(limit.max(*m)));
    let (mut low, mut high) = (0.0, natural.iter().copied().fold(0.0, f32::max));
    for _ in 0..24 {
        let limit = (low + high) / 2.0;
        if cut(limit).sum::<f32>() > avail { high = limit } else { low = limit }
    }
    cut(low).collect()
}

/// Width the columns share. `base` is the room there was when the user chose the widths: they stay
/// exactly as chosen then, and only a change of the window moves them.
fn room(total: f32, base: Option<f32>, avail: f32) -> f32 {
    match base {
        None => avail,
        // Wider than the window on purpose; it scrolls.
        Some(b) if total > b + 0.5 => total.max(avail),
        Some(b) if avail >= b => total + avail - b,
        Some(_) => total.min(avail),
    }
}

/// Remembers the widths of all visible columns.
fn keep(state: &mut TableState, visible: &[&Column], widths: &[f32]) {
    for (c, w) in visible.iter().zip(widths) {
        state.widths.insert(c.id.into(), *w);
    }
}

/// Position in front of which a column dropped at `x` lands. Never before the first column.
fn drop_index(xs: &[f32], widths: &[f32], x: f32) -> usize {
    (1..xs.len()).find(|&i| x < xs[i] + widths[i] / 2.0).unwrap_or(xs.len())
}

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
        let mut visible: Vec<&Column> = self
            .columns
            .iter()
            .filter(|c| {
                self.state.is_visible(c) && (!self.suppressed.contains(&c.id) || self.state.visible.contains_key(c.id))
            })
            .collect();
        if !self.state.order.is_empty() {
            // The first column identifies the row and stays where it is.
            let place = |c: &Column| self.state.order.iter().position(|o| o == c.id).unwrap_or(usize::MAX);
            visible[1..].sort_by_key(|c| place(c));
        }
        let avail = ui.available_width();
        let titles: Vec<f32> = visible
            .iter()
            .map(|c| {
                ui.painter().layout_no_wrap(t(c.title).into(), body(12.0), Color32::WHITE).size().x + 2.0 * PAD + 4.0
            })
            .collect();
        let layout = |state: &TableState| {
            // Until somebody chooses a width, the title fits in every language.
            let natural: Vec<f32> = visible
                .iter()
                .zip(&titles)
                .map(|(c, title)| state.widths.get(c.id).copied().unwrap_or(c.width.max(*title)))
                .collect();
            let min: Vec<f32> = visible
                .iter()
                .zip(&natural)
                .enumerate()
                .map(|(i, (c, n))| {
                    // Numbers must stay readable, text can be cut off.
                    let least = if i == 0 {
                        150.0
                    } else if c.right {
                        c.width * 0.85
                    } else {
                        64.0
                    };
                    titles[i].max(least).min(*n)
                })
                .collect();
            let grow: Vec<f32> = visible
                .iter()
                .zip(&natural)
                .enumerate()
                .map(|(i, (c, n))| {
                    if i == 0 {
                        2.0 * n
                    } else if c.right {
                        0.0
                    } else {
                        *n
                    }
                })
                .collect();
            fit(&natural, &min, &grow, room(natural.iter().sum(), state.base, avail))
        };
        let mut widths = layout(self.state);
        // Requested in the last frame by a double-click on a border or by the menu.
        let fit_id = ui.make_persistent_id((self.id, "fit"));
        if let Some(which) = ui.data_mut(|d| d.remove_temp::<Option<usize>>(fit_id)) {
            for (i, c) in visible.iter().enumerate().filter(|(i, _)| which.is_none_or(|w| w == *i)) {
                let mut need = titles[i];
                for row in 0..self.rows.min(500) {
                    if !style(row).heading {
                        need = need.max(content_width(ui, &cell(row, c.id)));
                    }
                }
                widths[i] = need.clamp(NARROWEST, 600.0).ceil();
            }
            if which.is_none() {
                // All at once: they share the window, as long as that leaves them readable.
                self.state.base = None;
                keep(self.state, &visible, &widths);
                widths = layout(self.state);
            }
            keep(self.state, &visible, &widths);
            self.state.base = Some(avail);
            ev.layout_changed = true;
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
        let search = self.search;
        self.header(ui, header, &visible, &xs, &widths, offset_x, &mut ev);
        // Without any other focus the table itself reacts to the keyboard.
        if rows == 0 && !search.is_empty() {
            ev.clear_search = no_results(ui, p, out.inner_rect, search);
        }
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
        // Column being moved, pointer position, and whether it was dropped.
        let mut moving: Option<(usize, f32, bool)> = None;
        let mut fit_now: Option<Option<usize>> = None;
        for (i, c) in visible.iter().enumerate() {
            let r = Rect::from_min_size(pos2(rect.min.x + xs[i] - offset, rect.min.y), vec2(widths[i], rect.height()));
            if r.max.x < rect.min.x || r.min.x > rect.max.x {
                continue;
            }
            let mut resp = ui.interact(r.intersect(rect), id.with(c.id), Sense::click_and_drag());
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
            if i > 0
                && (resp.dragged_by(egui::PointerButton::Primary) || resp.drag_stopped_by(egui::PointerButton::Primary))
                && let Some(pos) = resp.interact_pointer_pos()
            {
                moving = Some((i, pos.x, resp.drag_stopped()));
            }
            resp.context_menu(|ui| {
                egui::ScrollArea::vertical()
                    .max_height((ui.ctx().content_rect().max.y - rect.max.y - 130.0).max(160.0))
                    .show(ui, |ui| {
                        for (n, c) in self.columns.iter().enumerate() {
                            let mut on = self.state.is_visible(c);
                            // The first column identifies the row and cannot be removed.
                            if ui.add_enabled(n > 0, egui::Checkbox::new(&mut on, t(c.title))).changed() {
                                self.state.visible.insert(c.id.into(), on);
                                // The others make room for it.
                                self.state.base = None;
                                ev.layout_changed = true;
                            }
                        }
                    });
                ui.separator();
                for (label, which) in [("table.fit", Some(i)), ("table.fit_all", None)] {
                    if ui.button(t(label)).clicked() {
                        fit_now = Some(which);
                        ui.close();
                    }
                }
                if ui.button(t("table.reset")).clicked() {
                    *self.state = TableState::default();
                    ev.layout_changed = true;
                    ui.close();
                }
            });
        }
        // After all titles, so that the grip wins on both sides of a border.
        for (i, c) in visible.iter().enumerate() {
            let x = rect.min.x + xs[i] + widths[i] - offset;
            let grip = Rect::from_x_y_ranges(x - GRIP..=x + GRIP, rect.y_range()).intersect(rect);
            if !grip.is_positive() {
                continue;
            }
            let g = ui.interact(grip, id.with((c.id, "grip")), Sense::click_and_drag());
            if g.hovered() || g.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                clip.vline(x - 1.0, rect.y_range(), Stroke::new(2.0, p.accent));
            }
            let start = id.with("grip-start");
            if g.drag_started() {
                ui.data_mut(|d| d.insert_temp(start, widths[i]));
            }
            if g.dragged()
                && let (Some(pos), Some(from)) = (g.interact_pointer_pos(), ui.input(|i| i.pointer.press_origin()))
                && let Some(width) = ui.data(|d| d.get_temp::<f32>(start))
            {
                // Like everywhere in Windows: only this column changes, those behind it move along.
                let mut w = widths.to_vec();
                w[i] = (width + pos.x - from.x).max(NARROWEST);
                if w[i] != widths[i] {
                    keep(self.state, visible, &w);
                    self.state.base = Some(rect.width());
                    ev.layout_changed = true;
                    ui.ctx().request_repaint();
                }
            }
            if g.double_clicked() {
                fit_now = Some(Some(i));
            }
        }
        if let Some((i, x, dropped)) = moving {
            let to = drop_index(xs, widths, x - rect.min.x + offset);
            // Directly before or after itself nothing changes.
            let stays = to == i || to == i + 1;
            if dropped {
                if !stays {
                    let mut order: Vec<&str> = visible.iter().map(|c| c.id).collect();
                    let id = order.remove(i);
                    order.insert(if to > i { to - 1 } else { to }, id);
                    // Hidden columns keep their place behind the visible ones.
                    let hidden: Vec<&str> = self.columns.iter().map(|c| c.id).filter(|c| !order.contains(c)).collect();
                    self.state.order = order.into_iter().chain(hidden).map(Into::into).collect();
                    ev.layout_changed = true;
                    ui.ctx().request_repaint();
                }
            } else {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                if !stays {
                    let edge = xs.get(to).copied().unwrap_or_else(|| xs[to - 1] + widths[to - 1]);
                    let edge = (rect.min.x + edge - offset).clamp(rect.min.x + 1.0, rect.max.x - 1.0);
                    clip.vline(edge, rect.y_range(), Stroke::new(3.0, p.accent));
                }
                // The title travels with the pointer.
                let title = ui.painter().layout_no_wrap(t(visible[i].title).into(), body(12.0), p.text);
                let r = Rect::from_center_size(pos2(x, rect.max.y - 13.0), title.size() + vec2(2.0 * PAD, 8.0));
                clip.rect(r, 4, p.control, Stroke::new(1.0, p.accent), egui::StrokeKind::Inside);
                clip.galley(r.min + vec2(PAD, 4.0), title, p.text);
            }
        }
        if let Some(which) = fit_now {
            let fit_id = ui.make_persistent_id((self.id, "fit"));
            ui.data_mut(|d| d.insert_temp::<Option<usize>>(fit_id, which));
            ui.ctx().request_repaint();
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

/// Room a cell needs to show everything it contains, see [`paint_cell`].
fn content_width(ui: &Ui, c: &Cell) -> f32 {
    let icon = if matches!(c.icon, CellIcon::None) { 0.0 } else { 23.0 };
    let extra = if c.expander.is_some() { 18.0 } else { 0.0 } + if c.badge.is_some() { 22.0 } else { 0.0 };
    let text = c.text.char_indices().nth(400).map_or(&*c.text, |(i, _)| &c.text[..i]);
    text_width(ui, text, false) + icon + extra + c.indent + 2.0 * PAD + 2.0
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
    fn columns_follow_the_window() {
        let (natural, min, grow) = ([300.0, 100.0, 80.0], [150.0, 64.0, 70.0], [2.0, 1.0, 0.0]);
        assert_eq!(fit(&natural, &min, &grow, 480.0), natural);
        // Wider: numbers keep their width.
        assert_eq!(fit(&natural, &min, &grow, 780.0), [500.0, 200.0, 80.0]);
        // Narrower: still fits, nothing below its minimum.
        let w = fit(&natural, &min, &grow, 380.0);
        assert!((w.iter().sum::<f32>() - 380.0).abs() < 0.01 && w.iter().zip(&min).all(|(w, m)| w >= m));
        // Too narrow for everything: the minimum, and the table scrolls.
        assert_eq!(fit(&natural, &min, &grow, 100.0), min);
    }

    #[test]
    fn chosen_widths_only_react_to_the_window() {
        // Never chosen: always as wide as the window.
        assert_eq!(room(500.0, None, 700.0), 700.0);
        // Filled the window: still does after a change.
        assert_eq!((room(700.0, Some(700.0), 900.0), room(700.0, Some(700.0), 600.0)), (900.0, 600.0));
        // Wider than the window: scrolls, until the window is wide enough.
        assert_eq!((room(800.0, Some(700.0), 700.0), room(800.0, Some(700.0), 900.0)), (800.0, 900.0));
        // Narrower: the gap stays, and is used up first when the window shrinks.
        assert_eq!((room(500.0, Some(700.0), 700.0), room(500.0, Some(700.0), 800.0)), (500.0, 600.0));
        assert_eq!((room(500.0, Some(700.0), 550.0), room(500.0, Some(700.0), 450.0)), (500.0, 450.0));
    }

    #[test]
    fn columns_drop_at_the_nearest_gap() {
        let (xs, w) = ([0.0, 200.0, 300.0], [200.0, 100.0, 100.0]);
        // The first column stays first.
        assert_eq!([-50.0, 100.0, 240.0].map(|x| drop_index(&xs, &w, x)), [1, 1, 1]);
        assert_eq!([260.0, 340.0, 360.0, 9999.0].map(|x| drop_index(&xs, &w, x)), [2, 2, 3, 3]);
    }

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
