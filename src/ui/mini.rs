//! Small always-on-top monitor.
use crate::app::App;
use crate::config::{Mini, MiniMetric};
use crate::core::history::Series;
use crate::core::i18n::t;
use crate::ui::graphs::{self, Line, Spec};
use crate::ui::theme::{body, bold, icon, icons};
use egui::{Align2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

const ROW: f32 = 24.0;

#[derive(Default)]
pub struct Output {
    pub drag: bool,
    pub close: bool,
    pub open_main: bool,
}

pub fn size(m: &Mini) -> Vec2 {
    let w = if m.graphs { 236.0 } else { 156.0 };
    vec2(w, m.metrics.len().max(1) as f32 * ROW + 12.0)
}

pub fn show(app: &mut App, ui: &mut Ui) -> Output {
    let p = app.pal;
    let area = ui.max_rect();
    let resp = ui.interact(area, ui.scope_id().with("mini"), Sense::click_and_drag());
    let mut out = Output { drag: resp.drag_started(), open_main: resp.double_clicked(), close: false };
    ui.painter().rect_stroke(area, 0, Stroke::new(1.0, p.border), StrokeKind::Inside);
    let s = app.snap.clone();
    let f = app.fmt;
    let gpu = s.gpus.first();
    let net = s.nets.iter().max_by_key(|n| n.received + n.sent);
    let c = &app.cfg.graph_colors;
    let h = app.shared().history();
    let na = || t("common.na").to_owned();
    for (i, m) in app.cfg.mini.metrics.iter().enumerate() {
        let r = Rect::from_min_size(
            pos2(area.min.x + 8.0, area.min.y + 6.0 + i as f32 * ROW),
            vec2(area.width() - 16.0, ROW),
        );
        let luid = gpu.map_or(0, |g| g.info.luid);
        let nid = net.map_or(0, |n| n.info.luid);
        let (value, color, series, max) = match m {
            MiniMetric::Cpu => (f.percent0(s.cpu.total), c.cpu, Some(Series::Cpu), 100.0),
            MiniMetric::Memory => (f.percent0(s.memory.percent()), c.memory, Some(Series::Memory), 100.0),
            MiniMetric::Gpu => (
                gpu.and_then(|g| g.utilization).map_or_else(na, |v| f.percent0(v)),
                c.gpu,
                Some(Series::Gpu(luid)),
                100.0,
            ),
            MiniMetric::Vram => (
                gpu.and_then(|g| g.dedicated).map_or_else(na, |v| f.bytes(v)),
                c.gpu,
                Some(Series::GpuDedicated(luid)),
                gpu.map_or(1.0, |g| g.info.dedicated_total.max(1) as f64),
            ),
            MiniMetric::GpuTemp => (
                gpu.and_then(|g| g.temperature()).map_or_else(na, |v| f.temp(v)),
                c.gpu,
                Some(Series::GpuTemp(luid)),
                100.0,
            ),
            MiniMetric::GpuCodec => {
                let v = |k| gpu.and_then(|g| g.engine(k)).map_or_else(na, |v| f.percent0(v));
                (format!("{} / {}", v("VideoEncode"), v("VideoDecode")), c.gpu, None, 100.0)
            }
            MiniMetric::Download => {
                (net.map_or_else(na, |n| f.net(n.recv_rate)), c.network, Some(Series::NetRecv(nid)), 0.0)
            }
            MiniMetric::Upload => {
                (net.map_or_else(na, |n| f.net(n.send_rate)), c.network, Some(Series::NetSend(nid)), 0.0)
            }
        };
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, t(m.key()), body(12.0), p.weak);
        ui.painter().text(r.right_center(), Align2::RIGHT_CENTER, value, bold(12.5), p.text);
        if app.cfg.mini.graphs
            && let Some(series) = series
        {
            let max = if max > 0.0 {
                max
            } else {
                crate::core::history::nice_ceiling(f64::from(h.max(&series, 60.0)), 12_500.0)
            };
            let g = Rect::from_min_max(pos2(r.min.x + 66.0, r.min.y + 3.0), pos2(r.max.x - 82.0, r.max.y - 3.0));
            let color = p.graph(color);
            let lines = [Line::new(series, color)];
            let spec =
                Spec { lines: &lines, window: 60.0, max, border: p.border, grid: false, format: &|_| String::new() };
            graphs::draw(ui, &p, g, &h, &spec);
        }
    }
    drop(h);
    if resp.contains_pointer() {
        let x = Rect::from_min_size(pos2(area.max.x - 22.0, area.min.y + 1.0), vec2(21.0, 21.0));
        let close = ui.interact(x, ui.scope_id().with("close"), Sense::click()).on_hover_text(t("common.close"));
        ui.painter().rect_filled(x, 0, if close.hovered() { p.error } else { p.control });
        ui.painter().text(x.center(), Align2::CENTER_CENTER, icon::CLEAR, icons(9.0), p.text);
        out.close = close.clicked();
    }
    out
}
