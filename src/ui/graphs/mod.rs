//! Lightweight time-series graphs. Points are reduced to one per pixel column before they
//! are tessellated, so an hour of history costs no more than a minute.
use crate::core::history::{History, Series};
use crate::core::i18n::tf;
use crate::ui::theme::{Palette, body};
use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::{Align2, Color32, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};

pub struct Line {
    pub series: Series,
    pub color: Color32,
    pub fill: bool,
    pub dashed: bool,
    /// Shown in the tooltip when a graph has several lines.
    pub label: &'static str,
}

impl Line {
    pub fn new(series: Series, color: Color32) -> Self {
        Self { series, color, fill: true, dashed: false, label: "" }
    }
}

pub struct Spec<'a> {
    pub lines: &'a [Line],
    /// Seconds.
    pub window: f64,
    pub max: f64,
    pub border: Color32,
    pub grid: bool,
    pub format: &'a dyn Fn(f32) -> String,
}

/// Maximum per pixel column, newest first; NaN marks gaps.
fn reduce(h: &History, s: &Series, window: f64, width: f32) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = Vec::new();
    let per_px = window / f64::from(width.max(1.0));
    h.points(s, window, |age, v| {
        let x = (age / per_px) as f32;
        match out.last_mut() {
            Some((lx, lv)) if (x - *lx) < 1.0 => {
                if v > *lv || lv.is_nan() {
                    *lv = v;
                }
            }
            _ => out.push((x, v)),
        }
    });
    out
}

pub fn draw(ui: &Ui, p: &Palette, r: Rect, h: &History, spec: &Spec<'_>) {
    let painter = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    painter.rect_filled(r, 0, p.content);
    if spec.grid {
        let g = Stroke::new(1.0, p.grid);
        for i in 1..10 {
            painter.hline(r.x_range(), (r.min.y + r.height() * i as f32 / 10.0).round() + 0.5, g);
        }
        for i in 1..6 {
            painter.vline((r.min.x + r.width() * i as f32 / 6.0).round() + 0.5, r.y_range(), g);
        }
    }
    let y = |v: f32| r.max.y - (f64::from(v) / spec.max).clamp(0.0, 1.0) as f32 * (r.height() - 1.0);
    for l in spec.lines {
        let pts = reduce(h, &l.series, spec.window, r.width());
        for run in pts.split(|(_, v)| v.is_nan()) {
            let line: Vec<Pos2> = run.iter().map(|(x, v)| pos2(r.max.x - x, y(*v))).collect();
            if line.len() < 2 {
                continue;
            }
            if l.fill {
                painter.add(area(&line, r.max.y, p.graph_fill(l.color).gamma_multiply(0.85)));
            }
            let s = Stroke::new(1.0, l.color);
            if l.dashed {
                painter.extend(Shape::dashed_line(&line, s, 3.0, 2.0));
            } else {
                painter.line(line, s);
            }
        }
    }
    painter.rect_stroke(r, 0, Stroke::new(1.0, spec.border), StrokeKind::Inside);
}

fn area(line: &[Pos2], bottom: f32, color: Color32) -> Shape {
    let mut m = Mesh::default();
    for p in line {
        m.vertices.push(Vertex { pos: *p, uv: WHITE_UV, color });
        m.vertices.push(Vertex { pos: pos2(p.x, bottom), uv: WHITE_UV, color });
    }
    for i in 0..line.len() as u32 - 1 {
        let b = i * 2;
        m.indices.extend([b, b + 1, b + 2, b + 2, b + 1, b + 3]);
    }
    Shape::mesh(m)
}

/// Graph with hover read-out.
pub fn graph(ui: &mut Ui, p: &Palette, size: egui::Vec2, h: &History, spec: &Spec<'_>) -> Response {
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    if !ui.is_rect_visible(r) {
        return resp;
    }
    draw(ui, p, r, h, spec);
    let age = h.age();
    if age < 60.0 && r.width() > 260.0 && r.height() > 110.0 {
        // The curve grows from the right, so the left side is still free.
        let text = tf("graph.recording", &[&format!("0:{:02}", age as u32)]);
        ui.painter().text(r.min + vec2(12.0, 10.0), Align2::LEFT_TOP, text, body(12.0), p.weak);
    }
    if let Some(pos) = resp.hover_pos() {
        let age = f64::from((r.max.x - pos.x) / r.width().max(1.0)) * spec.window;
        let painter = ui.painter().with_clip_rect(r);
        painter.vline(pos.x, r.y_range(), Stroke::new(1.0, p.weak));
        let mut lines = Vec::new();
        for l in spec.lines {
            // The sample closest to the pointer.
            let mut best: Option<(f64, f32)> = None;
            h.points(&l.series, spec.window, |a, v| {
                if best.is_none_or(|(d, _)| (a - age).abs() < d) {
                    best = Some(((a - age).abs(), v));
                }
            });
            if let Some((_, v)) = best.filter(|b| !b.1.is_nan()) {
                let label = if l.label.is_empty() { String::new() } else { format!("{}: ", l.label) };
                lines.push(format!("{label}{}", (spec.format)(v)));
            }
        }
        if !lines.is_empty() {
            let secs = age.round() as u64;
            let text = format!("{}\n−{}:{:02}", lines.join("\n"), secs / 60, secs % 60);
            let g = painter.layout_no_wrap(text, body(12.0), p.text);
            let left = pos.x + g.size().x + 24.0 > r.max.x;
            let x = if left { pos.x - g.size().x - 18.0 } else { pos.x + 10.0 };
            let bg = Rect::from_min_size(pos2(x, r.min.y + 8.0), g.size() + vec2(12.0, 8.0));
            painter.rect(bg, 4, p.control, Stroke::new(1.0, p.border), StrokeKind::Inside);
            painter.galley(bg.min + vec2(6.0, 4.0), g, p.text);
        }
    }
    resp
}

/// Caption row above a graph: name left, scale right.
pub fn caption(ui: &mut Ui, p: &Palette, left: &str, right: &str, width: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(width, 16.0), Sense::hover());
    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, left, body(11.5), p.weak);
    ui.painter().text(r.right_center(), Align2::RIGHT_CENTER, right, body(11.5), p.weak);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::model::{CpuSample, Snapshot};

    #[test]
    fn long_histories_are_reduced_but_keep_peaks() {
        let mut h = History::default();
        for i in 0..3600 {
            let total = if i == 3000 { 100.0 } else { 1.0 };
            h.record(&Snapshot { interval: 1.0, cpu: CpuSample { total, ..Default::default() }, ..Default::default() });
        }
        let r = reduce(&h, &Series::Cpu, 3600.0, 300.0);
        assert!(r.len() <= 302, "{}", r.len());
        assert!(r.iter().any(|(_, v)| *v == 100.0), "a one-sample spike must stay visible");
    }
}
