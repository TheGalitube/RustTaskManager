//! Small native-looking controls.
use crate::core::i18n::{t, tf};
use crate::ui::theme::{Palette, body, bold, icon, icons, transition};
use egui::{Align, Align2, Color32, CornerRadius, Layout, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

/// Icon + label button of the command bar.
pub fn tool(ui: &mut Ui, p: &Palette, glyph: &str, text: &str, enabled: bool) -> Response {
    // Commands become icons with a tooltip when the window is small.
    if !text.is_empty() && ui.ctx().content_rect().width() < 860.0 {
        return tool(ui, p, glyph, "", enabled).on_hover_text(text).on_disabled_hover_text(text);
    }
    let color = if enabled { p.text } else { p.weak.gamma_multiply(0.6) };
    let g = ui.painter().layout_no_wrap(text.to_owned(), body(13.0), color);
    let w = if text.is_empty() { 32.0 } else { g.size().x + 42.0 };
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (r, resp) = ui.allocate_exact_size(vec2(w, 30.0), sense);
    let k = hover(ui, &resp, enabled && resp.hovered());
    if k > 0.0 {
        let bg = if resp.is_pointer_button_down_on() { p.pressed } else { p.hover };
        ui.painter().rect_filled(r, 4, bg.gamma_multiply(k));
    }
    focus_ring(ui, p, r, &resp);
    let cx = if text.is_empty() { r.center().x } else { r.min.x + 16.0 };
    ui.painter().text(pos2(cx, r.center().y), Align2::CENTER_CENTER, glyph, icons(14.0), color);
    ui.painter().galley(pos2(r.min.x + 30.0, r.center().y - g.size().y / 2.0), g, color);
    resp
}

/// Strength of a hover background, 0 to 1.
fn hover(ui: &Ui, resp: &Response, on: bool) -> f32 {
    ui.ctx().animate_bool_with_time(resp.id, on, ui.style().animation_time)
}

/// Entry of a list of sections, without an icon.
pub fn nav_text(ui: &mut Ui, p: &Palette, text: &str, selected: bool) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    let k = hover(ui, &resp, selected || resp.hovered());
    ui.painter().rect_filled(r, 4, p.hover.gamma_multiply(k));
    focus_ring(ui, p, r, &resp);
    truncated(ui, pos2(r.min.x + 14.0, r.center().y - 9.0), r.width() - 20.0, text, 13.5, p.text);
    resp
}

/// The bar next to the selected entry of the sidebar. It glides to a new entry.
pub fn nav_bar(ui: &Ui, p: &Palette, selected: usize, entries: &[Rect]) {
    let (k, before) = transition(ui.ctx(), ui.make_persistent_id("nav-bar"), selected, 0.2);
    let (Some(to), Some(from)) = (entries.get(selected), entries.get(before)) else { return };
    let y = egui::lerp(from.center().y..=to.center().y, k);
    // Stretched on the way, like in Windows 11.
    let h = 16.0 + 12.0 * (k * std::f32::consts::PI).sin();
    ui.painter().rect_filled(Rect::from_center_size(pos2(to.min.x + 1.5, y), vec2(3.0, h)), 2, p.accent);
}

pub fn focus_ring(ui: &Ui, p: &Palette, r: Rect, resp: &Response) {
    if resp.has_focus() {
        ui.painter().rect_stroke(r.shrink(1.0), 4, Stroke::new(1.5, p.text), StrokeKind::Inside);
    }
}

/// Entry of the navigation sidebar.
pub fn nav(ui: &mut Ui, p: &Palette, glyph: &str, text: &str, selected: bool, open: bool) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    let k = hover(ui, &resp, selected || resp.hovered());
    ui.painter().rect_filled(r, 4, p.hover.gamma_multiply(k));
    focus_ring(ui, p, r, &resp);
    ui.painter().text(pos2(r.min.x + 20.0, r.center().y), Align2::CENTER_CENTER, glyph, icons(16.0), p.text);
    if open {
        ui.painter().text(pos2(r.min.x + 44.0, r.center().y), Align2::LEFT_CENTER, text, body(13.5), p.text);
        resp
    } else {
        resp.on_hover_text(text)
    }
}

/// Windows 11 toggle switch. Returns true when clicked.
pub fn toggle(ui: &mut Ui, p: &Palette, on: &mut bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(40.0, 20.0), Sense::click());
    let changed = resp.clicked();
    if changed {
        *on = !*on;
    }
    let round = CornerRadius::same(10);
    let k = ui.ctx().animate_bool_with_time(resp.id, *on, ui.style().animation_time * 1.3);
    let mix = |off: Color32, on: Color32| off.lerp_to_gamma(on, k);
    let knob = pos2(egui::lerp(r.min.x + 10.0..=r.max.x - 10.0, k), r.center().y);
    let border = Stroke::new(1.0, mix(p.weak, p.accent));
    ui.painter().rect(r, round, mix(p.control, p.accent), border, StrokeKind::Inside);
    ui.painter().circle_filled(knob, 6.0, mix(p.weak, p.on_accent));
    focus_ring(ui, p, r.expand(3.0), &resp);
    changed
}

/// One line of the settings page: title and description left, control right.
pub fn setting<R: Default>(ui: &mut Ui, p: &Palette, title: &str, desc: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    if let Some(mut f) = ui.data(|d| d.get_temp::<Filter>(filter_id())) {
        if ![title, desc].iter().any(|s| s.to_lowercase().contains(&f.query)) {
            return R::default();
        }
        f.found += 1;
        if let Some(t) = f.title.take() {
            section(ui, &t);
        }
        ui.data_mut(|d| d.insert_temp(filter_id(), f));
    }
    let out = egui::Frame::new()
        .fill(p.control)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(4)
        .inner_margin(egui::Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.set_min_height(30.0);
                let text_w = (ui.available_width() - 290.0).max(120.0);
                ui.allocate_ui_with_layout(vec2(text_w, 30.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(text_w);
                    if desc.is_empty() {
                        ui.add_space(6.0);
                    }
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(title);
                    if !desc.is_empty() {
                        ui.label(egui::RichText::new(desc).size(12.0).color(p.weak));
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), add).inner
            })
            .inner
        })
        .inner;
    ui.add_space(-2.0);
    out
}

/// Combo box over a list of choices. Returns true when the value changed.
pub fn combo<T: PartialEq + Copy>(
    ui: &mut Ui,
    id: &str,
    value: &mut T,
    choices: &[T],
    label: impl Fn(T) -> String,
) -> bool {
    let before = *value;
    egui::ComboBox::from_id_salt(id).width(180.0).selected_text(label(*value)).show_ui(ui, |ui| {
        for c in choices {
            ui.selectable_value(value, *c, label(*c));
        }
    });
    *value != before
}

/// Limits [`setting`] to rows that match a search.
#[derive(Clone, Default)]
struct Filter {
    query: String,
    /// Drawn above the first match.
    title: Option<String>,
    found: usize,
}

fn filter_id() -> egui::Id {
    egui::Id::unique("settings-filter")
}

/// True while only matching settings are shown.
pub fn searching(ui: &Ui) -> bool {
    ui.data(|d| d.get_temp::<Filter>(filter_id())).is_some()
}

/// Shows the settings drawn by `add` that contain `query`, below `title`. Returns their number.
pub fn filtered(ui: &mut Ui, title: &str, query: String, add: impl FnOnce(&mut Ui)) -> usize {
    ui.data_mut(|d| d.insert_temp(filter_id(), Filter { query, title: Some(title.into()), found: 0 }));
    add(ui);
    ui.data_mut(|d| d.remove_temp::<Filter>(filter_id())).map_or(0, |f| f.found)
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(egui::RichText::new(title).font(bold(13.5)));
}

/// Splits `widths` into rows of equal length that fit into `width`. Returns the number of columns
/// and where each one starts. Rows are balanced: seven items become 4 + 3 rather than 6 + 1.
fn balanced(widths: &[f32], width: f32, gap: f32) -> (usize, Vec<f32>) {
    let n = widths.len().max(1);
    for rows in 1..=n {
        let cols = n.div_ceil(rows);
        let mut wide = vec![0.0f32; cols];
        for (i, w) in widths.iter().enumerate() {
            wide[i % cols] = wide[i % cols].max(*w);
        }
        let need = wide.iter().sum::<f32>() + gap * (cols - 1) as f32;
        if need > width && cols > 1 {
            continue;
        }
        // Even columns look calmest; without room for that, the rest is shared out.
        let even = (width + gap) / cols as f32;
        if wide.iter().all(|w| w + gap <= even) {
            return (cols, (0..cols).map(|c| c as f32 * even.min(150.0)).collect());
        }
        let extra = ((width - need) / cols as f32).clamp(0.0, 40.0);
        let mut x = 0.0;
        let starts = wide
            .iter()
            .map(|w| {
                let start = x;
                x += w + gap + extra;
                start
            })
            .collect();
        return (cols, starts);
    }
    (1, vec![0.0])
}

/// Large values with captions above, in as many aligned rows as needed.
pub fn stats(ui: &mut Ui, p: &Palette, width: f32, items: &[(&str, String, Option<&str>)]) {
    const H: f32 = 42.0;
    let texts: Vec<_> = items
        .iter()
        .map(|(caption, value, _)| {
            let c = ui.painter().layout_no_wrap((*caption).to_owned(), body(12.0), p.weak);
            (c, ui.painter().layout_no_wrap(value.clone(), body(18.0), p.text))
        })
        .collect();
    let widths: Vec<f32> = texts.iter().map(|(c, v)| c.size().x.max(v.size().x)).collect();
    let (cols, starts) = balanced(&widths, width, 20.0);
    let rows = items.len().div_ceil(cols) as f32;
    let (r, _) = ui.allocate_exact_size(vec2(width, rows * (H + 8.0) - 8.0), Sense::hover());
    for (i, ((c, v), (_, value, tip))) in texts.into_iter().zip(items).enumerate() {
        let min = r.min + vec2(starts[i % cols], (i / cols) as f32 * (H + 8.0));
        ui.painter().galley(min, c, p.weak);
        ui.painter().galley(min + vec2(0.0, 16.0), v, p.text);
        let id = ui.scope_id().with(("stat", i));
        copyable(ui.interact(Rect::from_min_size(min, vec2(widths[i], H)), id, Sense::click()), value, *tip);
    }
}

/// Room that [`facts`] needs.
pub fn facts_width(ui: &Ui, p: &Palette, rows: &[(&str, String, Option<&str>)]) -> f32 {
    let measure = |s: String| ui.painter().layout_no_wrap(s, body(12.5), p.text).size().x;
    let max = |f: &dyn Fn(&(&str, String, Option<&str>)) -> f32| rows.iter().map(f).fold(0.0, f32::max);
    max(&|r| measure(format!("{}:", r.0))) + 18.0 + max(&|r| measure(r.1.clone()))
}

/// [`facts`] in two columns if both fit next to each other.
pub fn facts_wide(ui: &mut Ui, p: &Palette, id: &str, rows: &[(&str, String, Option<&str>)]) {
    let (left, right) = rows.split_at(rows.len().div_ceil(2));
    let (half, gap) = (ui.available_width() / 2.0, 28.0);
    let (l, r) = (facts_width(ui, p, left), facts_width(ui, p, right));
    if rows.len() < 4 || l + gap + r > ui.available_width() {
        return facts(ui, p, id, rows);
    }
    ui.horizontal_top(|ui| {
        // The second column starts in the middle unless it needs to start earlier or later.
        let start = (l + gap).max(half.min(2.0 * half - r));
        ui.allocate_ui_with_layout(vec2(start, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(start - ui.spacing().item_spacing.x);
            facts(ui, p, id, left);
        });
        ui.vertical(|ui| facts(ui, p, &format!("{id}-2"), right));
    });
}

/// One line of text that ends in "…" when it does not fit.
pub fn truncated(ui: &Ui, at: egui::Pos2, width: f32, text: &str, size: f32, color: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), body(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(1.0));
    ui.painter().galley(at, ui.painter().layout_job(job), color);
}

/// Right-click copies the value.
pub fn copyable(r: Response, value: &str, tip: Option<&str>) -> Response {
    let r = r.interact(Sense::click());
    r.context_menu(|ui| {
        if ui.button(t("menu.copy_value")).clicked() {
            ui.ctx().copy_text(value.to_owned());
            ui.close();
        }
    });
    match tip {
        Some(t) => r.on_hover_text(t),
        None => r,
    }
}

/// Two-column list of facts.
pub fn facts(ui: &mut Ui, p: &Palette, id: &str, rows: &[(&str, String, Option<&str>)]) {
    ui.spacing_mut().interact_size.y = 17.0;
    egui::Grid::new(id).num_columns(2).spacing(vec2(18.0, 3.0)).show(ui, |ui| {
        for (k, v, tip) in rows {
            // As many lines as the value, so that the name is next to the first one.
            let name = format!("{k}:{}", "\n".repeat(v.matches('\n').count()));
            ui.label(egui::RichText::new(name).size(12.5).color(p.weak));
            let r = ui.label(egui::RichText::new(v).size(12.5));
            copyable(r, v, *tip);
            ui.end_row();
        }
    });
}

/// Centered hint for empty lists.
pub fn placeholder(ui: &mut Ui, p: &Palette, text: &str) {
    ui.centered_and_justified(|ui| ui.label(egui::RichText::new(text).color(p.weak)));
}

/// Explains an empty list; true when the button to clear the search was clicked.
pub fn no_results(ui: &mut Ui, p: &Palette, area: Rect, query: &str) -> bool {
    // The filter of the menu "Favourites only".
    let text = if query == "*" { t("search.no_favorites").to_owned() } else { tf("search.none", &[query.trim()]) };
    let area = Rect::from_min_size(area.min + vec2(0.0, 48.0), vec2(area.width(), 80.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(area).layout(Layout::top_down(Align::Center)), |ui| {
        ui.add(egui::Label::new(egui::RichText::new(text).color(p.weak)).truncate());
        ui.add_space(8.0);
        ui.button(t("search.clear")).clicked()
    })
    .inner
}

pub fn primary_button(ui: &mut Ui, p: &Palette, text: &str) -> Response {
    ui.add(egui::Button::new(egui::RichText::new(text).color(p.on_accent)).fill(p.accent).min_size(vec2(90.0, 28.0)))
}

/// Search field; returns true when the text changed.
pub fn search(ui: &mut Ui, p: &Palette, text: &mut String, hint: &str, width: f32, focus: bool) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
    ui.painter().rect(r, 4, p.control, Stroke::new(1.0, p.border), StrokeKind::Inside);
    ui.painter().text(pos2(r.min.x + 16.0, r.center().y), Align2::CENTER_CENTER, icon::SEARCH, icons(12.0), p.weak);
    let clear = Rect::from_center_size(pos2(r.max.x - 16.0, r.center().y), vec2(24.0, 24.0));
    let edit = Rect::from_min_max(pos2(r.min.x + 28.0, r.min.y + 5.0), pos2(clear.min.x - 2.0, r.max.y - 3.0));
    let e = egui::TextEdit::singleline(text)
        .id(egui::Id::unique("global-search"))
        .frame(egui::Frame::NONE)
        .hint_text(egui::RichText::new(hint).color(p.weak));
    let resp = ui.put(edit, e);
    if focus {
        resp.request_focus();
    }
    if resp.has_focus() {
        ui.painter().hline(r.x_range().shrink(2.0), r.max.y - 1.0, Stroke::new(2.0, p.accent));
    }
    let mut changed = resp.changed();
    if !text.is_empty() {
        let c = ui.interact(clear, ui.scope_id().with("clear-search"), Sense::click());
        let color = if c.hovered() { p.text } else { p.weak };
        ui.painter().text(clear.center(), Align2::CENTER_CENTER, icon::CLEAR, icons(9.0), color);
        if c.clicked() || (resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape))) {
            text.clear();
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_balanced_and_fit() {
        // Seven values of the processor page: one row, 4 + 3, never 6 + 1.
        let w = [50.0, 72.0, 54.0, 53.0, 62.0, 80.0, 66.0];
        assert_eq!(balanced(&w, 900.0, 20.0).0, 7);
        assert_eq!(balanced(&w, 513.0, 20.0).0, 4);
        assert_eq!(balanced(&w, 60.0, 20.0).0, 1);
        for width in 80..900 {
            let (cols, starts) = balanced(&w, width as f32, 20.0);
            for (i, x) in w.iter().enumerate() {
                let end = starts.get(i % cols + 1).copied().unwrap_or(width as f32 + 0.01);
                assert!(starts[i % cols] + x <= end, "{width}: {starts:?}");
            }
        }
    }
}
