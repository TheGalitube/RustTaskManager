//! Graphs and facts per device.
use crate::app::{Act, App};
use crate::config::HISTORY_CHOICES;
use crate::core::format::Fmt;
use crate::core::history::{History, Series, nice_ceiling};
use crate::core::i18n::{t, tf};
use crate::core::model::*;
use crate::platform::windows::disk::volume_space;
use crate::platform::windows::netif::LinkKind;
use crate::ui::components::widgets::{combo, copyable, facts, facts_wide, facts_width, stats, tool, truncated};
use crate::ui::graphs::{Line, Spec, caption, draw, graph};
use crate::ui::theme::{Palette, icon, icons};
use egui::{Align, Align2, Color32, Layout, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

/// Devices are remembered by identity, so that plugging something in does not switch pages.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Device {
    #[default]
    Cpu,
    Memory,
    Disk(u32),
    Net(u64),
    Gpu(u64),
}

#[derive(Default)]
pub struct State {
    pub device: Device,
    /// Only the current graph fills the window.
    pub compact: bool,
    /// Engine shown in each of the four small GPU graphs, if changed by the user.
    engines: [Option<std::sync::Arc<str>>; 4],
    /// The quiet virtual adapters are listed too.
    pub more: bool,
}

const AXIS_NET: f64 = 12_500.0;
/// Byte rates are shown in binary units, so their axis ends on round binary values.
const MIB: f64 = 1_048_576.0;

/// Everything the drawing functions need, borrowed separately from the mutable page state.
struct Cx<'a> {
    app: &'a App,
    p: Palette,
    h: &'a History,
    window: f64,
    s: &'a Snapshot,
    acts: Vec<PageAct>,
}

enum PageAct {
    Compact,
    PerCore(bool),
    Engine(usize, std::sync::Arc<str>),
    App(Act),
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let snap = app.snap.clone();
    let shared = app.shared().clone();
    if snap.seq == 0 {
        crate::ui::components::widgets::placeholder(ui, &app.pal, t("common.loading"));
        return;
    }
    let mut st = std::mem::take(&mut app.performance);
    let exists = match st.device {
        Device::Disk(i) => snap.disks.iter().any(|d| d.info.index == i),
        Device::Net(l) => snap.nets.iter().any(|n| n.info.luid == l),
        Device::Gpu(l) => snap.gpus.iter().any(|g| g.info.luid == l),
        Device::Cpu | Device::Memory => true,
    };
    if !exists {
        st.device = Device::Cpu;
    }
    let p = app.pal;
    if !st.compact {
        app.header(ui, t("page.performance"), |app, ui| {
            if tool(ui, &p, icon::COPY, t("perf.copy"), true).clicked() {
                let text = overview(app, &snap);
                app.acts.push(Act::Copy(text));
            }
            if tool(ui, &p, icon::MINI, t("perf.compact"), true).on_hover_text(t("perf.compact_tip")).clicked() {
                st.compact = true;
            }
            if combo(ui, "perf-window", &mut app.cfg.history_seconds, &HISTORY_CHOICES, window_text) {
                app.touch_config();
            }
        });
    }
    let history = shared.history();
    let window = f64::from(app.cfg.history_seconds);
    let before = st.device;
    let acts = {
        let mut cx = Cx { app, p, h: &history, window, s: &snap, acts: Vec::new() };
        if st.compact {
            detail(&mut cx, ui, &st);
        } else {
            let area = ui.available_rect_before_wrap();
            let side = (area.width() * 0.3).clamp(170.0, 250.0);
            let left = Rect::from_min_size(area.min, vec2(side, area.height()));
            let right = Rect::from_min_max(pos2(left.max.x + 18.0, area.min.y), area.max);
            ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| {
                egui::ScrollArea::vertical().id_salt("devices").auto_shrink(false).show(ui, |ui| {
                    devices(&mut cx, ui, &mut st);
                });
            });
            ui.scope_builder(egui::UiBuilder::new().max_rect(right), |ui| {
                egui::ScrollArea::vertical().id_salt("detail").auto_shrink(false).show(ui, |ui| {
                    ui.set_width(ui.available_width() - 10.0);
                    detail(&mut cx, ui, &st);
                });
            });
        }
        cx.acts
    };
    drop(history);
    for a in acts {
        match a {
            PageAct::Compact => st.compact = !st.compact,
            PageAct::PerCore(on) => {
                app.cfg.per_core_graphs = on;
                app.touch_config();
            }
            PageAct::Engine(i, e) => st.engines[i] = Some(e),
            PageAct::App(a) => app.acts.push(a),
        }
    }
    if st.compact && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        st.compact = false;
    }
    let device = st.device;
    app.performance = st;
    if device != before {
        app.update_demand();
    }
}

pub fn window_text(s: u32) -> String {
    if s == 60 { t("perf.seconds").into() } else { tf("perf.minutes", &[&(s / 60).to_string()]) }
}

// ---- device list -------------------------------------------------------------------------

struct Entry {
    device: Device,
    title: String,
    line1: String,
    line2: String,
    lines: Vec<Line>,
    max: f64,
    color: Color32,
    /// Listed under "More adapters".
    quiet: bool,
}

/// VPN and virtual adapters that have not moved any real data for five minutes.
fn is_quiet(h: &History, kind: LinkKind, luid: u64) -> bool {
    matches!(kind, LinkKind::Vpn | LinkKind::Virtual)
        && h.max(&Series::NetRecv(luid), 300.0).max(h.max(&Series::NetSend(luid), 300.0)) < 1024.0
}

fn entries(cx: &Cx<'_>) -> Vec<Entry> {
    let (s, f, c, p) = (cx.s, &cx.app.fmt, &cx.app.cfg.graph_colors, &cx.p);
    let mut v = Vec::new();
    let color = p.graph(c.cpu);
    v.push(Entry {
        device: Device::Cpu,
        title: t("perf.cpu").into(),
        line1: match s.cpu.mhz {
            Some(m) => format!("{}  {}", f.percent0(s.cpu.total), f.ghz(m)),
            None => f.percent0(s.cpu.total),
        },
        line2: String::new(),
        lines: vec![Line::new(Series::Cpu, color)],
        max: 100.0,
        color,
        quiet: false,
    });
    let color = p.graph(c.memory);
    v.push(Entry {
        device: Device::Memory,
        title: t("perf.memory").into(),
        line1: format!(
            "{}/{} ({})",
            f.bytes(s.memory.used()),
            f.bytes(s.memory.status.total),
            f.percent0(s.memory.percent())
        ),
        line2: String::new(),
        lines: vec![Line::new(Series::Memory, color)],
        max: 100.0,
        color,
        quiet: false,
    });
    let color = p.graph(c.gpu);
    for (i, g) in s.gpus.iter().enumerate() {
        let na = || t("common.na").to_owned();
        let temp = g.temperature().map_or_else(String::new, |v| format!("  ({})", f.temp(v)));
        v.push(Entry {
            device: Device::Gpu(g.info.luid),
            title: format!("GPU {i}"),
            line1: g.info.name.clone(),
            line2: format!("{}{temp}", g.utilization.map_or_else(na, |v| f.percent0(v))),
            lines: vec![Line::new(Series::Gpu(g.info.luid), color)],
            max: 100.0,
            color,
            quiet: false,
        });
    }
    let color = p.graph(c.disk);
    for d in &s.disks {
        v.push(Entry {
            device: Device::Disk(d.info.index),
            title: disk_title(&d.info),
            line1: d.info.kind.label().into(),
            line2: f.percent0(d.active),
            lines: vec![Line::new(Series::DiskActive(d.info.index), color)],
            max: 100.0,
            color,
            quiet: false,
        });
    }
    let color = p.graph(c.network);
    for n in &s.nets {
        let l = n.info.luid;
        v.push(Entry {
            device: Device::Net(l),
            title: t(n.info.kind.key()).into(),
            line1: n.info.name.clone(),
            line2: format!(
                "{} {}  {} {}",
                t("perf.up_short"),
                f.net(n.send_rate),
                t("perf.down_short"),
                f.net(n.recv_rate)
            ),
            lines: net_lines(l, color),
            max: net_max(cx.h, l, 60.0),
            color,
            quiet: is_quiet(cx.h, n.info.kind, l),
        });
    }
    v
}

fn disk_title(d: &crate::platform::windows::disk::DriveInfo) -> String {
    let letters = if d.letters.is_empty() { String::new() } else { format!(" ({})", d.letters.join(" ")) };
    format!("{} {}{letters}", t("perf.disk"), d.index)
}

fn net_lines(l: u64, color: Color32) -> Vec<Line> {
    vec![
        Line { label: t("perf.receive"), ..Line::new(Series::NetRecv(l), color) },
        Line { label: t("perf.send"), fill: false, dashed: true, ..Line::new(Series::NetSend(l), color) },
    ]
}

fn net_max(h: &History, l: u64, window: f64) -> f64 {
    let m = h.max(&Series::NetRecv(l), window).max(h.max(&Series::NetSend(l), window));
    nice_ceiling(f64::from(m), AXIS_NET)
}

fn devices(cx: &mut Cx<'_>, ui: &mut Ui, st: &mut State) {
    ui.spacing_mut().item_spacing.y = 2.0;
    // The selected device never disappears from the list.
    let (quiet, active): (Vec<_>, Vec<_>) = entries(cx).into_iter().partition(|e| e.quiet && e.device != st.device);
    entry_list(cx, ui, &mut st.device, active);
    if quiet.is_empty() {
        return;
    }
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 4, cx.p.hover);
    }
    let glyph = if st.more { icon::DOWN } else { icon::RIGHT };
    ui.painter().text(pos2(r.min.x + 16.0, r.center().y), Align2::CENTER_CENTER, glyph, icons(10.0), cx.p.weak);
    let text = tf("perf.more", &[&quiet.len().to_string()]);
    truncated(ui, pos2(r.min.x + 30.0, r.center().y - 9.0), r.width() - 34.0, &text, 13.0, cx.p.text);
    if resp.on_hover_text(t("perf.more_tip")).clicked() {
        st.more = !st.more;
    }
    if st.more {
        entry_list(cx, ui, &mut st.device, quiet);
    }
}

fn entry_list(cx: &Cx<'_>, ui: &mut Ui, device: &mut Device, list: Vec<Entry>) {
    for e in list {
        let h = if e.line2.is_empty() { 58.0 } else { 70.0 };
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
        if !ui.is_rect_visible(r) {
            continue;
        }
        let bg = if *device == e.device {
            cx.p.selection
        } else if resp.hovered() {
            cx.p.hover
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(r, 4, bg);
        let g = Rect::from_min_size(r.min + vec2(8.0, 9.0), vec2(64.0, 40.0));
        let spec = Spec {
            lines: &e.lines,
            window: 60.0,
            max: e.max,
            border: e.color,
            grid: false,
            format: &|_| String::new(),
        };
        draw(ui, &cx.p, g, cx.h, &spec);
        let x = g.max.x + 10.0;
        let w = r.max.x - x - 4.0;
        truncated(ui, pos2(x, r.min.y + 7.0), w, &e.title, 14.5, cx.p.text);
        truncated(ui, pos2(x, r.min.y + 28.0), w, &e.line1, 12.0, cx.p.weak);
        truncated(ui, pos2(x, r.min.y + 45.0), w, &e.line2, 12.0, cx.p.weak);
        if resp.clicked() {
            *device = e.device;
        }
        resp.on_hover_text(format!("{}\n{}\n{}", e.title, e.line1, e.line2).trim_end().to_owned());
    }
}

// ---- detail ------------------------------------------------------------------------------

fn title(cx: &Cx<'_>, ui: &mut Ui, left: &str, right: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(left).size(24.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let r = ui.add(egui::Label::new(RichText::new(right).size(14.0)).truncate());
            copyable(r, right, None);
        });
    });
    let _ = cx;
}

/// Double-click toggles the compact view; the context menu offers the same.
fn graph_menu(cx: &mut Cx<'_>, r: &Response, per_core: Option<bool>, value: String) {
    if r.double_clicked() {
        cx.acts.push(PageAct::Compact);
    }
    r.context_menu(|ui| {
        if let Some(on) = per_core {
            for (k, v) in [("perf.overall", false), ("perf.logical", true)] {
                if ui.radio(on == v, t(k)).clicked() {
                    cx.acts.push(PageAct::PerCore(v));
                    ui.close();
                }
            }
            ui.separator();
        }
        if ui.button(t("perf.compact")).clicked() {
            cx.acts.push(PageAct::Compact);
            ui.close();
        }
        if ui.button(t("menu.copy_value")).clicked() {
            cx.acts.push(PageAct::App(Act::Copy(value)));
            ui.close();
        }
    });
}

fn footer(cx: &Cx<'_>, ui: &mut Ui, w: f32) {
    caption(ui, &cx.p, &window_text(cx.window as u32), "0", w);
}

/// Height for graphs so that the facts below still fit.
fn graph_height(ui: &Ui, st: &State, reserve: f32) -> f32 {
    let room = ui.ctx().content_rect().height() - if st.compact { 92.0 } else { reserve + 6.0 };
    room.clamp(110.0, if st.compact { 4000.0 } else { 560.0 })
}

fn detail(cx: &mut Cx<'_>, ui: &mut Ui, st: &State) {
    ui.spacing_mut().item_spacing.y = 4.0;
    match st.device {
        Device::Cpu => cpu(cx, ui, st),
        Device::Memory => memory(cx, ui, st),
        Device::Disk(i) => {
            if let Some(d) = cx.s.disks.iter().find(|d| d.info.index == i) {
                disk(cx, ui, st, d);
            }
        }
        Device::Net(l) => {
            if let Some(n) = cx.s.nets.iter().find(|n| n.info.luid == l) {
                network(cx, ui, st, n);
            }
        }
        Device::Gpu(l) => {
            if let Some((i, g)) = cx.s.gpus.iter().enumerate().find(|(_, g)| g.info.luid == l) {
                gpu(cx, ui, st, i, g);
            }
        }
    }
}

/// From this width on, the facts are next to the values instead of below them.
const BESIDE: f32 = 520.0;

type Stats<'a> = Vec<(&'a str, String, Option<&'a str>)>;

fn columns(ui: &mut Ui, cx: &Cx<'_>, left: &Stats<'_>, id: &str, right: &[(&str, String, Option<&str>)]) {
    ui.add_space(6.0);
    let w = ui.available_width();
    // The facts are never cut off: the values next to them flow into the room that is left.
    let left_w = (w * 0.5).min(w - facts_width(ui, &cx.p, right) - 24.0);
    if w < BESIDE || left_w < 190.0 {
        stats(ui, &cx.p, w, left);
        ui.add_space(8.0);
        facts_wide(ui, &cx.p, id, right);
        return;
    }
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(left_w, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(left_w);
            stats(ui, &cx.p, left_w - 12.0, left);
        });
        ui.vertical(|ui| facts(ui, &cx.p, id, right));
    });
}

fn cpu(cx: &mut Cx<'_>, ui: &mut Ui, st: &State) {
    let (s, f) = (cx.s, cx.app.fmt);
    let m = &s.machine.cpu;
    title(cx, ui, t("perf.cpu"), &m.name);
    let w = ui.available_width();
    let color = cx.p.graph(cx.app.cfg.graph_colors.cpu);
    let per_core = cx.app.cfg.per_core_graphs;
    caption(ui, &cx.p, t("perf.utilization"), "100%", w);
    // In small windows the facts are below the values instead of next to them.
    let height = graph_height(ui, st, if ui.available_width() < BESIDE { 480.0 } else { 420.0 });
    let fmt = |v: f32| f.percent(v);
    let value = f.percent(s.cpu.total);
    if per_core && !s.cpu.cores.is_empty() {
        let n = s.cpu.cores.len();
        // Roughly 3:2 cells, like Task Manager arranges them.
        let cols = ((n as f32 * w / height / 1.4).sqrt().round() as usize).clamp(1, n);
        let rows = n.div_ceil(cols);
        let gap = 5.0;
        let cell = vec2(
            ((w - gap * (cols - 1) as f32) / cols as f32).floor(),
            ((height - gap * (rows - 1) as f32) / rows as f32).max(28.0).floor(),
        );
        egui::Grid::new("cores").spacing(vec2(gap, gap)).min_col_width(0.0).min_row_height(0.0).show(ui, |ui| {
            for (i, &load) in s.cpu.cores.iter().enumerate() {
                let lines = [Line::new(Series::Core(i as u16), color)];
                let spec =
                    Spec { lines: &lines, window: cx.window, max: 100.0, border: color, grid: false, format: &fmt };
                let r = graph(ui, &cx.p, cell, cx.h, &spec);
                graph_menu(cx, &r, Some(true), value.clone());
                r.on_hover_text(format!("{} {i}: {}", t("perf.core"), f.percent(load)));
                if i % cols == cols - 1 {
                    ui.end_row();
                }
            }
        });
    } else {
        let kernel = Line { fill: false, dashed: true, label: t("perf.kernel"), ..Line::new(Series::CpuKernel, color) };
        let lines = [Line { label: t("perf.total"), ..Line::new(Series::Cpu, color) }, kernel];
        let spec = Spec { lines: &lines, window: cx.window, max: 100.0, border: color, grid: true, format: &fmt };
        let r = graph(ui, &cx.p, vec2(w, height), cx.h, &spec);
        graph_menu(cx, &r, Some(false), value.clone());
    }
    footer(cx, ui, w);
    if st.compact {
        return;
    }
    let ms = &s.memory.status;
    let left = vec![
        (t("perf.utilization"), value, None),
        (t("perf.speed"), f.opt(s.cpu.mhz, Fmt::ghz), None),
        (t("perf.processes"), f.int(ms.processes.into()), None),
        (t("perf.threads"), f.int(ms.threads.into()), None),
        (t("perf.handles"), f.int(ms.handles.into()), None),
        (t("perf.uptime"), f.uptime(s.uptime_ms / 1000), None),
        // Reading CPU sensors needs a kernel driver, which this program does not install.
        (t("perf.temperature"), t("common.na").into(), Some(t("na.cpu_temp"))),
    ];
    let virt = if m.hypervisor {
        t("perf.virt_hypervisor")
    } else if m.virtualization {
        t("common.enabled")
    } else {
        t("common.disabled")
    };
    let cache = |v: u64| if v == 0 { t("common.na").to_owned() } else { f.bytes(v) };
    let right = [
        (t("perf.base_speed"), if m.base_mhz > 0 { f.ghz(m.base_mhz) } else { t("common.na").into() }, None),
        (t("perf.sockets"), m.sockets.to_string(), None),
        (t("perf.cores"), m.cores.to_string(), None),
        (t("perf.logical"), m.logical.to_string(), None),
        (t("perf.virtualization"), virt.into(), None),
        (t("perf.l1"), cache(m.l1), None),
        (t("perf.l2"), cache(m.l2), None),
        (t("perf.l3"), cache(m.l3), None),
    ];
    columns(ui, cx, &left, "cpu-facts", &right);
}

fn memory(cx: &mut Cx<'_>, ui: &mut Ui, st: &State) {
    let (s, f) = (cx.s, cx.app.fmt);
    let m = &s.memory;
    title(cx, ui, t("perf.memory"), &f.bytes(m.installed.unwrap_or(m.status.total)));
    let w = ui.available_width();
    let color = cx.p.graph(cx.app.cfg.graph_colors.memory);
    caption(ui, &cx.p, t("perf.mem_usage"), &f.bytes(m.status.total), w);
    let lines = [Line::new(Series::Memory, color)];
    let total = m.status.total;
    let fmt = move |v: f32| format!("{} ({})", f.bytes((f64::from(v) / 100.0 * total as f64) as u64), f.percent(v));
    let spec = Spec { lines: &lines, window: cx.window, max: 100.0, border: color, grid: true, format: &fmt };
    let height = graph_height(ui, st, 500.0);
    let r = graph(ui, &cx.p, vec2(w, height), cx.h, &spec);
    graph_menu(cx, &r, None, f.bytes(m.used()));
    footer(cx, ui, w);
    if st.compact {
        return;
    }
    composition(cx, ui, w, color);
    let na = Some(t("na.unreported"));
    let left = vec![
        (t("perf.in_use"), f.bytes(m.used()), None),
        (t("perf.available"), f.bytes(m.status.available), None),
        (t("perf.compressed"), f.opt(m.compressed, Fmt::bytes), m.compressed.map_or(na, |_| None)),
        (t("perf.committed"), format!("{}/{}", f.bytes(m.status.committed), f.bytes(m.status.commit_limit)), None),
        (t("perf.cached"), f.opt(m.cached(), Fmt::bytes), m.cached().map_or(na, |_| None)),
        (t("perf.paged"), f.bytes(m.status.paged_pool), None),
        (t("perf.nonpaged"), f.bytes(m.status.nonpaged_pool), None),
    ];
    let mods = s.machine.memory.as_ref();
    let text = |v: Option<String>| v.unwrap_or_else(|| t("common.na").into());
    let reserved = m.installed.map(|i| f.bytes(i.saturating_sub(m.status.total)));
    let right = [
        (t("perf.speed"), text(mods.and_then(|m| m.speed).map(|v| format!("{v} MT/s"))), None),
        (t("perf.type"), text(mods.and_then(|m| m.kind).map(Into::into)), None),
        (t("perf.slots"), text(mods.map(|m| tf("perf.slots_of", &[&m.used.to_string(), &m.slots.to_string()]))), None),
        (t("perf.form"), text(mods.and_then(|m| m.form_factor).map(Into::into)), None),
        (t("perf.reserved"), text(reserved), None),
    ];
    columns(ui, cx, &left, "memory-facts", &right);
}

/// Bar showing what physical memory is used for.
fn composition(cx: &Cx<'_>, ui: &mut Ui, w: f32, color: Color32) {
    let m = &cx.s.memory;
    let (Some(modified), Some(standby), Some(free)) = (m.modified, m.standby, m.free) else { return };
    caption(ui, &cx.p, t("perf.composition"), "", w);
    let (r, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
    let total = m.status.total.max(1) as f64;
    let used = m.used().saturating_sub(modified);
    let mut x = r.min.x;
    let f = &cx.app.fmt;
    for (i, (key, tip, v, strength)) in [
        ("perf.in_use", "tip.in_use", used, 0.55),
        ("perf.modified", "tip.modified", modified, 0.35),
        ("perf.standby", "tip.standby", standby, 0.15),
        ("perf.free", "tip.free", free, 0.0),
    ]
    .into_iter()
    .enumerate()
    {
        let end = if i == 3 { r.max.x } else { (x + (v as f64 / total) as f32 * w).min(r.max.x) };
        let part = Rect::from_min_max(pos2(x, r.min.y), pos2(end, r.max.y));
        ui.painter().rect_filled(part, 0, color.gamma_multiply(strength));
        ui.painter().vline(end, r.y_range(), Stroke::new(1.0, color));
        ui.interact(part, ui.scope_id().with(key), Sense::hover()).on_hover_text(format!(
            "{}: {}\n{}",
            t(key),
            f.bytes(v),
            t(tip)
        ));
        x = end;
    }
    ui.painter().rect_stroke(r, 0, Stroke::new(1.0, color), StrokeKind::Inside);
}

fn disk(cx: &mut Cx<'_>, ui: &mut Ui, st: &State, d: &DiskSample) {
    let f = cx.app.fmt;
    let i = d.info.index;
    title(cx, ui, &disk_title(&d.info), &d.info.model);
    let w = ui.available_width();
    let color = cx.p.graph(cx.app.cfg.graph_colors.disk);
    let height = graph_height(ui, st, 430.0);
    caption(ui, &cx.p, t("perf.active_time"), "100%", w);
    let lines = [Line::new(Series::DiskActive(i), color)];
    let pct = move |v: f32| f.percent(v);
    let spec = Spec { lines: &lines, window: cx.window, max: 100.0, border: color, grid: true, format: &pct };
    let r = graph(ui, &cx.p, vec2(w, height * 0.64), cx.h, &spec);
    graph_menu(cx, &r, None, f.percent(d.active));
    let peak = cx.h.max(&Series::DiskRead(i), cx.window).max(cx.h.max(&Series::DiskWrite(i), cx.window));
    let max = nice_ceiling(f64::from(peak) / MIB, 0.1) * MIB;
    caption(ui, &cx.p, t("perf.transfer_rate"), &f.rate(max), w);
    let lines = [
        Line { label: t("perf.read"), ..Line::new(Series::DiskRead(i), color) },
        Line { label: t("perf.write"), fill: false, dashed: true, ..Line::new(Series::DiskWrite(i), color) },
    ];
    let rate = move |v: f32| f.rate(v.into());
    let spec = Spec { lines: &lines, window: cx.window, max, border: color, grid: true, format: &rate };
    let r = graph(ui, &cx.p, vec2(w, height * 0.32), cx.h, &spec);
    graph_menu(cx, &r, None, format!("{} / {}", f.rate(d.read_rate), f.rate(d.write_rate)));
    footer(cx, ui, w);
    if st.compact {
        return;
    }
    let idle = Some(t("na.disk_idle"));
    let left = vec![
        (t("perf.active_time"), f.percent0(d.active), None),
        (
            t("perf.response"),
            f.opt(d.response_ms, |f, v| format!("{} ms", f.num(v.into(), 1))),
            d.response_ms.map_or(idle, |_| None),
        ),
        (t("perf.queue"), d.queue.to_string(), None),
        (t("perf.read_speed"), f.rate(d.read_rate), None),
        (t("perf.write_speed"), f.rate(d.write_rate), None),
        (
            t("perf.temperature"),
            f.opt(d.temperature, Fmt::temp),
            d.temperature.map_or(Some(t("na.disk_temp")), |_| None),
        ),
    ];
    let space: Vec<String> = d
        .info
        .letters
        .iter()
        .filter_map(|l| volume_space(l).map(|(free, total)| format!("{l} {} / {}", f.bytes(free), f.bytes(total))))
        .collect();
    let right = [
        (t("perf.capacity"), f.bytes(d.info.capacity), None),
        (t("perf.type"), d.info.kind.label().into(), None),
        (t("perf.free_space"), if space.is_empty() { t("common.na").into() } else { space.join("\n") }, None),
        (
            t("perf.health"),
            d.health.map_or_else(|| t("common.na").into(), |h| f.percent0(h.into())),
            d.health.map_or(Some(t("na.disk_health")), |_| None),
        ),
    ];
    columns(ui, cx, &left, "disk-facts", &right);
}

fn network(cx: &mut Cx<'_>, ui: &mut Ui, st: &State, n: &NetSample) {
    let f = cx.app.fmt;
    let a = &n.info;
    title(cx, ui, t(a.kind.key()), &a.description);
    let w = ui.available_width();
    let color = cx.p.graph(cx.app.cfg.graph_colors.network);
    let max = net_max(cx.h, a.luid, cx.window);
    caption(ui, &cx.p, t("perf.throughput"), &f.net(max), w);
    let lines = net_lines(a.luid, color);
    let rate = move |v: f32| f.net(v.into());
    let spec = Spec { lines: &lines, window: cx.window, max, border: color, grid: true, format: &rate };
    let r = graph(ui, &cx.p, vec2(w, graph_height(ui, st, 440.0)), cx.h, &spec);
    graph_menu(cx, &r, None, format!("{} / {}", f.net(n.recv_rate), f.net(n.send_rate)));
    footer(cx, ui, w);
    if st.compact {
        return;
    }
    let left = vec![
        (t("perf.send"), f.net(n.send_rate), None),
        (t("perf.receive"), f.net(n.recv_rate), None),
        (t("perf.sent"), f.bytes(n.sent), Some(t("tip.net_totals"))),
        (t("perf.received"), f.bytes(n.received), Some(t("tip.net_totals"))),
    ];
    let join = |v: Vec<String>| if v.is_empty() { t("common.na").into() } else { v.join("\n") };
    let na = || t("common.na").to_owned();
    let right = [
        (t("perf.adapter"), a.name.clone(), None),
        (t("perf.connection"), t(a.kind.key()).into(), None),
        (t("perf.manufacturer"), a.manufacturer.clone().unwrap_or_else(na), None),
        (t("perf.link_speed"), if n.link_bps > 0 { f.bits(n.link_bps as f64) } else { na() }, None),
        (t("perf.ipv4"), join(a.ipv4.iter().map(ToString::to_string).collect()), None),
        (t("perf.ipv6"), join(a.ipv6.iter().map(ToString::to_string).collect()), None),
        (t("perf.mac"), a.mac.clone().unwrap_or_else(na), None),
        (t("perf.dns_suffix"), if a.dns_suffix.is_empty() { na() } else { a.dns_suffix.clone() }, None),
    ];
    columns(ui, cx, &left, "net-facts", &right);
}

pub fn engine_label(e: &str) -> String {
    match e {
        "VideoDecode" => t("gpu.decode").into(),
        "VideoEncode" => t("gpu.encode").into(),
        "Copy" => t("gpu.copy").into(),
        "Other" => t("gpu.other").into(),
        e => e.replace('_', " "),
    }
}

fn gpu(cx: &mut Cx<'_>, ui: &mut Ui, st: &State, index: usize, g: &GpuSample) {
    let f = cx.app.fmt;
    let luid = g.info.luid;
    title(cx, ui, &format!("GPU {index}"), &g.info.name);
    let w = ui.available_width();
    let color = cx.p.graph(cx.app.cfg.graph_colors.gpu);
    let height = graph_height(ui, st, 420.0);
    let pct = move |v: f32| f.percent(v);
    // The four engines people look for, then whatever else the driver has.
    let mut order: Vec<_> = g.engines.iter().map(|e| e.0.clone()).collect();
    let rank = |e: &str| ["3D", "Copy", "VideoEncode", "VideoDecode"].iter().position(|x| *x == e).unwrap_or(9);
    order.sort_by_key(|e| rank(e));
    let gap = 8.0;
    let cell = vec2((w - gap) / 2.0, (height * 0.62 - 44.0) / 2.0);
    if !order.is_empty() {
        egui::Grid::new("engines").spacing(vec2(gap, 4.0)).num_columns(2).show(ui, |ui| {
            for slot in 0..order.len().min(4) {
                let e = st.engines[slot].clone().filter(|e| order.contains(e)).unwrap_or_else(|| order[slot].clone());
                ui.vertical(|ui| {
                    let v = g.engine(&e).unwrap_or(0.0);
                    ui.horizontal(|ui| {
                        ui.set_width(cell.x);
                        ui.menu_button(RichText::new(format!("{} ⏷", engine_label(&e))).size(12.0), |ui| {
                            for x in &order {
                                if ui.add(egui::Button::new(engine_label(x)).selected(*x == e)).clicked() {
                                    cx.acts.push(PageAct::Engine(slot, x.clone()));
                                    ui.close();
                                }
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(f.percent0(v)).size(12.0).color(cx.p.weak));
                        });
                    });
                    let lines = [Line::new(Series::GpuEngine(luid, e.clone()), color)];
                    let spec =
                        Spec { lines: &lines, window: cx.window, max: 100.0, border: color, grid: true, format: &pct };
                    let r = graph(ui, &cx.p, cell, cx.h, &spec);
                    graph_menu(cx, &r, None, f.percent(v));
                });
                if slot % 2 == 1 {
                    ui.end_row();
                }
            }
        });
    }
    let bytes = move |v: f32| f.bytes(f64::from(v) as u64);
    for (key, series, total) in [
        ("gpu.dedicated", Series::GpuDedicated(luid), g.info.dedicated_total),
        ("gpu.shared", Series::GpuShared(luid), g.info.shared_total),
    ] {
        if total == 0 {
            continue;
        }
        caption(ui, &cx.p, t(key), &f.bytes(total), w);
        let lines = [Line::new(series, color)];
        let spec =
            Spec { lines: &lines, window: cx.window, max: total as f64, border: color, grid: true, format: &bytes };
        let r = graph(ui, &cx.p, vec2(w, height * 0.15), cx.h, &spec);
        graph_menu(cx, &r, None, String::new());
    }
    footer(cx, ui, w);
    if st.compact {
        return;
    }
    let of = |v: Option<u64>, total: u64| f.opt(v, |f, v| format!("{}/{}", f.bytes(v), f.bytes(total)));
    let nv = g.nv.unwrap_or_default();
    let na = Some(t("na.gpu_sensor"));
    let tip = |have: bool| if have { None } else { na };
    let mhz = |v: Option<u32>| v.map_or_else(|| t("common.na").into(), |v| format!("{v} MHz"));
    let (core, mem) = (nv.core_mhz.or(g.sensors.core_mhz), nv.memory_mhz.or(g.sensors.memory_mhz));
    let power = match (nv.power_w, g.sensors.power_percent) {
        (Some(w), _) => format!("{} W", f.num(w.into(), 1)),
        (None, Some(p)) => tf("gpu.of_limit", &[&f.percent0(p)]),
        _ => t("common.na").into(),
    };
    let fan = match (g.sensors.fan_rpm, nv.fan_percent) {
        (Some(r), Some(p)) => format!("{r} RPM ({p}%)"),
        (Some(r), None) => format!("{r} RPM"),
        (None, Some(p)) => format!("{p}%"),
        _ => t("common.na").into(),
    };
    let left = vec![
        (t("perf.utilization"), f.opt(g.utilization, Fmt::percent0), tip(g.utilization.is_some())),
        (t("gpu.dedicated"), of(g.dedicated, g.info.dedicated_total), None),
        (t("gpu.shared"), of(g.shared, g.info.shared_total), None),
        (t("perf.temperature"), f.opt(g.temperature(), Fmt::temp), tip(g.temperature().is_some())),
    ];
    let has_power = nv.power_w.is_some() || g.sensors.power_percent.is_some();
    let right = [
        (t("gpu.core_clock"), mhz(core), tip(core.is_some())),
        (t("gpu.memory_clock"), mhz(mem), tip(mem.is_some())),
        (t("gpu.power"), power, tip(has_power)),
        (t("gpu.fan"), fan, tip(g.sensors.fan_rpm.is_some() || nv.fan_percent.is_some())),
        (t("gpu.driver"), if g.info.driver.is_empty() { t("common.na").into() } else { g.info.driver.clone() }, None),
        (t("gpu.directx"), g.info.feature_level.unwrap_or(t("common.na")).into(), None),
    ];
    columns(ui, cx, &left, "gpu-facts", &right);
}

/// Hardware summary for the clipboard.
fn overview(app: &App, s: &Snapshot) -> String {
    let f = &app.fmt;
    let mut o = vec![format!("{} {} ({})", s.machine.os.0, s.machine.os.1, s.machine.os.2)];
    let c = &s.machine.cpu;
    o.push(format!("{}: {} ({}C/{}T) – {}", t("perf.cpu"), c.name, c.cores, c.logical, f.percent(s.cpu.total)));
    let m = &s.memory;
    o.push(format!(
        "{}: {} / {} ({})",
        t("perf.memory"),
        f.bytes(m.used()),
        f.bytes(m.status.total),
        f.percent(m.percent())
    ));
    for d in &s.disks {
        o.push(format!(
            "{}: {}, {}, {}",
            disk_title(&d.info),
            d.info.model,
            d.info.kind.label(),
            f.bytes(d.info.capacity)
        ));
    }
    for n in &s.nets {
        o.push(format!("{}: {} – {}", t(n.info.kind.key()), n.info.description, f.bits(n.link_bps as f64)));
    }
    for (i, g) in s.gpus.iter().enumerate() {
        o.push(format!("GPU {i}: {}, {}, {}", g.info.name, f.bytes(g.info.dedicated_total), g.info.driver));
    }
    o.join("\r\n")
}
