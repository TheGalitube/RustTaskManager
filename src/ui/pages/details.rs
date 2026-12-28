//! Flat list with every per-process figure.
use super::*;
use crate::app::{ProcSelection, matches, row_highlight};
use crate::ui::components::table::{Column, RowStyle, Table, col};
use crate::ui::components::widgets::tool;
use std::sync::Arc;

const COLUMNS: [Column; 42] = [
    col("name", "col.name", 210.0),
    col("pid", "col.pid", 64.0).num(),
    col("status", "col.status", 134.0),
    col("user", "col.user", 110.0),
    col("cpu", "col.cpu", 64.0).num().tip("tip.cpu"),
    col("memory", "col.ws_private", 110.0).num().tip("tip.memory"),
    col("arch", "col.arch", 92.0),
    col("description", "col.description", 240.0),
    col("ppid", "col.ppid", 70.0).num().hidden(),
    col("publisher", "col.publisher", 170.0).hidden(),
    col("session", "col.session", 66.0).num().hidden(),
    col("cpu_time", "col.cpu_time", 84.0).num().hidden(),
    col("ws", "col.ws", 104.0).num().hidden(),
    col("peak_ws", "col.peak_ws", 104.0).num().hidden(),
    col("commit", "col.commit", 104.0).num().hidden(),
    col("peak_commit", "col.peak_commit", 104.0).num().hidden(),
    col("paged_pool", "col.paged_pool", 96.0).num().hidden(),
    col("nonpaged_pool", "col.nonpaged_pool", 96.0).num().hidden(),
    col("threads", "col.threads", 70.0).num().hidden(),
    col("handles", "col.handles", 70.0).num().hidden(),
    col("priority", "col.priority", 100.0).hidden(),
    col("io_read", "col.io_read", 100.0).num().hidden(),
    col("io_write", "col.io_write", 100.0).num().hidden(),
    col("io_other", "col.io_other", 100.0).num().hidden(),
    col("io_read_ops", "col.io_read_ops", 90.0).num().hidden(),
    col("io_write_ops", "col.io_write_ops", 90.0).num().hidden(),
    col("io", "col.io", 90.0).num().tip("tip.io").hidden(),
    col("disk", "col.disk", 90.0).num().tip("tip.disk").hidden(),
    col("network", "col.network", 90.0).num().tip("tip.network").hidden(),
    col("gpu", "col.gpu", 64.0).num().tip("tip.gpu").hidden(),
    col("gpu_engine", "col.gpu_engine", 120.0).hidden(),
    col("gpu_dedicated", "col.gpu_dedicated", 110.0).num().hidden(),
    col("gpu_shared", "col.gpu_shared", 110.0).num().hidden(),
    col("start", "col.start", 130.0).hidden(),
    col("uptime", "col.uptime", 90.0).num().hidden(),
    col("elevated", "col.elevated", 74.0).hidden(),
    col("package", "col.package", 180.0).hidden(),
    col("window", "col.window", 220.0).hidden(),
    col("path", "col.path", 360.0).hidden(),
    col("command_line", "col.command_line", 420.0).hidden(),
    col("type", "col.type", 120.0).hidden(),
    col("base_priority", "col.base_priority", 80.0).num().hidden(),
];

#[derive(Default)]
pub struct State {
    pub sel: ProcSelection,
    procs: Arc<Vec<Proc>>,
    order: Vec<usize>,
    keys: Vec<Option<ProcKey>>,
    built_for: Option<(u64, String)>,
    scroll: Option<usize>,
    wanted: Option<ProcKey>,
    hovered: String,
}

impl State {
    /// Selects a process and scrolls to it once the list is ready.
    pub fn reveal(&mut self, k: ProcKey) {
        self.wanted = Some(k);
    }

    fn rebuild(&mut self, app: &App, col: &str, desc: bool, frozen: bool) {
        let q = app.search.trim().to_lowercase();
        let key = (app.snap.seq, format!("{col}{desc}{q}"));
        if self.built_for.as_ref() == Some(&key) && Arc::ptr_eq(&self.procs, &app.procs) {
            return;
        }
        let same = self.built_for.as_ref().is_some_and(|b| b.1 == key.1);
        self.built_for = Some(key);
        self.procs = app.procs.clone();
        let procs = &self.procs;
        if frozen && same {
            let index: std::collections::HashMap<_, _> = procs.iter().enumerate().map(|(i, p)| (p.key, i)).collect();
            self.order = self.keys.iter().flatten().filter_map(|k| index.get(k).copied()).collect();
        } else {
            self.order = (0..procs.len()).filter(|&i| matches(&procs[i], &q)).collect();
            sort_indices(
                &mut self.order,
                desc,
                |i| sort_key(col, &procs[i]),
                |i| (procs[i].name.to_lowercase(), u64::from(procs[i].key.pid)),
            );
        }
        self.keys = self.order.iter().map(|&i| Some(procs[i].key)).collect();
        self.sel.retain(|k| procs.iter().any(|p| p.key == *k));
    }
}

fn sort_key(id: &str, p: &Proc) -> SortKey {
    let (n, x) = (|v: u64| SortKey::num(v as f64), SortKey::text);
    match id {
        "name" => x(&p.name),
        "pid" => SortKey::num(p.key.pid),
        "ppid" => SortKey::num(p.parent),
        "status" => SortKey::num(p.status as u8),
        "user" => x(p.meta.user.as_deref().unwrap_or_default()),
        "arch" => x(p.meta.arch.label()),
        "description" => x(&p.meta.description),
        "publisher" => x(&p.meta.publisher),
        "session" => SortKey::num(p.session),
        "cpu_time" => SortKey::num(p.cpu_time as f64),
        "ws" => n(p.ws),
        "peak_ws" => n(p.peak_ws),
        "commit" => n(p.commit),
        "peak_commit" => n(p.peak_commit),
        "paged_pool" => n(p.paged_pool),
        "nonpaged_pool" => n(p.nonpaged_pool),
        "threads" => SortKey::num(p.threads),
        "handles" => SortKey::num(p.handles),
        "priority" | "base_priority" => SortKey::num(p.base_priority),
        "io_read" => n(p.io_read),
        "io_write" => n(p.io_write),
        "io_other" => n(p.io_other),
        "io_read_ops" => n(p.io_read_ops),
        "io_write_ops" => n(p.io_write_ops),
        "gpu_engine" => x(p.gpu_engine.as_ref().map_or("", |e| &e.1)),
        "start" => SortKey::num(p.key.create_time as f64),
        "uptime" => SortKey::num(-(p.key.create_time as f64)),
        "elevated" => SortKey::opt(p.meta.elevated.map(u8::from)),
        "package" => x(p.meta.package.as_deref().unwrap_or_default()),
        "window" => x(p.window.as_ref().map_or("", |w| &w.title)),
        "path" => x(p.meta.path.as_deref().unwrap_or_default()),
        "command_line" => x(p.meta.command_line.as_deref().unwrap_or_default()),
        "type" => SortKey::num(p.category as u8),
        id => metric_key(id, &totals_of(p)),
    }
}

/// Text of a column that needs access rights to the process.
fn guarded(v: Option<&str>) -> Cell {
    v.map_or_else(|| Cell::na("na.denied"), Into::into)
}

pub fn detail_cell(app: &App, icons: &mut IconCache, ctx: &egui::Context, p: &Proc, id: &str) -> Cell {
    let (f, m) = (&app.fmt, &p.meta);
    match id {
        "name" => Cell { icon: icon_of(icons, ctx, m), ..(&*p.name).into() },
        "pid" => p.key.pid.to_string().into(),
        "ppid" => p.parent.to_string().into(),
        "status" => {
            let mut c = status_cell(p);
            if c.text.is_empty() {
                c.text = t(p.status.key()).into();
            }
            c
        }
        "user" => guarded(m.user.as_deref()),
        "arch" => arch_cell(m),
        "description" => m.description.as_str().into(),
        "publisher" => m.publisher.as_str().into(),
        "session" => p.session.to_string().into(),
        "cpu_time" => f.cpu_time(p.cpu_time).into(),
        "memory" => f.kb(p.ws_private).into(),
        "ws" => f.kb(p.ws).into(),
        "peak_ws" => f.kb(p.peak_ws).into(),
        "commit" => f.kb(p.commit).into(),
        "peak_commit" => f.kb(p.peak_commit).into(),
        "paged_pool" => f.kb(p.paged_pool).into(),
        "nonpaged_pool" => f.kb(p.nonpaged_pool).into(),
        "threads" => f.int(p.threads.into()).into(),
        "handles" => f.int(p.handles.into()).into(),
        "priority" => t(Priority::from_base(p.base_priority).key()).into(),
        "base_priority" => p.base_priority.to_string().into(),
        "io_read" => f.bytes(p.io_read).into(),
        "io_write" => f.bytes(p.io_write).into(),
        "io_other" => f.bytes(p.io_other).into(),
        "io_read_ops" => f.int(p.io_read_ops).into(),
        "io_write_ops" => f.int(p.io_write_ops).into(),
        "gpu_engine" => p.gpu_engine.as_ref().map_or_else(Cell::default, |(n, e)| format!("GPU {n} – {e}").into()),
        // System processes report no creation time.
        "start" | "uptime" if p.key.create_time == 0 => Cell::na("na.system"),
        "start" => crate::platform::windows::format_filetime(p.key.create_time).into(),
        "uptime" => f.uptime((app.snap.time - p.key.create_time).max(0) as u64 / 10_000_000).into(),
        "elevated" => guarded(m.elevated.map(|e| t(if e { "common.yes" } else { "common.no" }))),
        "package" => m.package.as_deref().unwrap_or_default().into(),
        "window" => p.window.as_ref().map_or("", |w| &w.title).into(),
        "path" => guarded(m.path.as_deref()),
        "command_line" => guarded(m.command_line.as_deref()),
        "type" => t(super::processes::category_key(p.category)).into(),
        id => {
            let mut c = metric_cell(app, id, &totals_of(p));
            c.heat = None;
            c
        }
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let mut st = std::mem::take(&mut app.details);
    let mut table = app.cfg.tables.remove("details").unwrap_or_default();
    let p = app.pal;
    app.header(ui, t("page.details"), |app, ui| {
        let keys = st.sel.keys();
        if tool(ui, &p, icon::INFO, t("menu.inspect"), st.sel.single().is_some()).clicked()
            && let Some(k) = st.sel.single()
        {
            app.acts.push(Act::Inspect(*k));
        }
        if tool(ui, &p, icon::END, t("menu.end_task"), endable(app, keys)).clicked() {
            app.acts.push(end_request(app, keys.to_vec()));
        }
        if tool(ui, &p, icon::RUN, t("tool.run"), true).clicked() {
            app.acts.push(Act::RunDialog);
        }
    });
    let default_sort = ("name", false);
    let (c, d) = table.order(default_sort);
    let c = c.to_owned();
    let frozen = ui.input(|i| i.modifiers.command) && !ui.ctx().egui_wants_keyboard_input();
    st.rebuild(app, &c, d, frozen);
    if let Some(k) = st.wanted.take_if(|_| app.snap.seq > 0) {
        st.sel.select(k);
        st.scroll = st.keys.iter().position(|x| *x == Some(k));
    }

    let ctx = ui.ctx().clone();
    let mut icons = std::mem::take(&mut app.icons);
    let mut acts = Vec::new();
    let search = app.search.clone();
    let ev = Table {
        id: "details",
        columns: &COLUMNS,
        state: &mut table,
        palette: &p,
        rows: st.order.len(),
        totals: None,
        scroll_to: st.scroll,
        default_sort,
        suppressed: &[],
        search: &search,
    }
    .show(
        ui,
        |r| {
            let k = st.procs[st.order[r]].key;
            RowStyle { selected: st.sel.contains(&k), background: row_highlight(app, k), heading: false }
        },
        |r, id| detail_cell(app, &mut icons, &ctx, &st.procs[st.order[r]], id),
        |ui| {
            if let Some(k) = st.sel.cursor {
                process_menu(app, &mut acts, ui, k, st.sel.keys(), &st.hovered);
            }
        },
    );
    if ev.context.is_some()
        && let Some((r, id)) = ev.hovered
        && r < st.order.len()
    {
        st.hovered = detail_cell(app, &mut icons, &ctx, &st.procs[st.order[r]], id).text;
    }
    app.icons = icons;
    app.acts.extend(acts);
    st.scroll = None;
    let (procs, order) = (&st.procs, &st.order);
    select(&ev, &st.keys, &mut st.sel, &mut st.scroll, |i| Some(procs[*order.get(i)?].name.to_string()));
    if ev.delete && endable(app, st.sel.keys()) {
        app.acts.push(end_request(app, st.sel.keys().to_vec()));
    }
    if (ev.activate || ev.double_click.is_some())
        && let Some(k) = st.sel.cursor
    {
        app.acts.push(Act::Inspect(k));
    }
    if ev.copy
        && let Some(p) = st.sel.cursor.and_then(|k| app.snap.find(k))
    {
        let s = summary(app, p);
        app.acts.push(Act::Copy(s));
    }
    if ev.clear_search {
        app.search.clear();
    }
    if ev.layout_changed {
        app.touch_config();
    }
    app.cfg.tables.insert("details".into(), table);
    app.details = st;
}
