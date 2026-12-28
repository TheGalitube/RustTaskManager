//! Resource usage per program over days, recorded by this program itself.
use super::*;
use crate::app::contains_ci;
use crate::history::Entry;
use crate::ui::components::table::{Column, RowStyle, Table, col};
use crate::ui::components::widgets::{combo, placeholder, tool};
use std::collections::HashMap;

const COLUMNS: [Column; 8] = [
    col("name", "col.name", 260.0),
    col("cpu", "col.cpu_time", 100.0).num(),
    col("network", "col.network", 110.0).num().tip("tip.network"),
    col("read", "col.io_read", 110.0).num().tip("tip.io"),
    col("write", "col.io_write", 110.0).num().tip("tip.io"),
    col("peak", "col.peak_memory", 120.0).num(),
    col("runtime", "col.runtime", 110.0).num().tip("tip.runtime"),
    col("launches", "col.launches", 90.0).num(),
];

const RANGES: [Option<i64>; 5] = [Some(1), Some(7), Some(30), Some(90), None];

pub struct State {
    sel: Selection<String>,
    scroll: Option<usize>,
    days: Option<i64>,
    /// Recomputed every few seconds, not on every frame.
    cache: Vec<Entry>,
    at: Option<(std::time::Instant, Option<i64>)>,
}

impl Default for State {
    fn default() -> Self {
        Self { sel: Selection::default(), scroll: None, days: Some(30), cache: Vec::new(), at: None }
    }
}

fn range_text(d: Option<i64>) -> String {
    match d {
        Some(1) => t("history.today").into(),
        Some(n) => tf("history.days", &[&n.to_string()]),
        None => t("history.all").into(),
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let mut st = std::mem::take(&mut app.history);
    let mut table = app.cfg.tables.remove("history").unwrap_or_default();
    let p = app.pal;
    app.header(ui, t("page.history"), |app, ui| {
        if tool(ui, &p, icon::CLEAR, t("history.reset"), true).clicked() {
            st.at = None;
            app.acts.push(Act::Confirm {
                title: t("history.reset").into(),
                text: t("confirm.reset_history").into(),
                yes: Box::new(Act::ResetHistory),
            });
        }
        combo(ui, "history-range", &mut st.days, &RANGES, range_text);
    });
    let now = crate::platform::windows::filetime_to_unix(app.snap.time);
    let fresh = |a: &(std::time::Instant, Option<i64>)| a.0.elapsed().as_secs() < 5 && a.1 == st.days;
    if app.snap.seq > 0 && !st.at.as_ref().is_some_and(fresh) {
        st.cache = app.shared().apps().entries(st.days, now);
        st.at = Some((std::time::Instant::now(), st.days));
    }
    let since = app.shared().apps().since();
    let note = match since {
        Some(s) => tf(
            "history.note",
            &[&crate::platform::windows::format_filetime(crate::platform::windows::unix_to_filetime(s))],
        ),
        None => t("history.note_empty").into(),
    };
    ui.label(egui::RichText::new(note).size(12.0).color(p.weak));
    if !app.cfg.record_history {
        ui.colored_label(p.accent, t("history.off"));
    }
    ui.add_space(4.0);

    let default_sort = ("cpu", true);
    let (c, d) = table.order(default_sort);
    let c = c.to_owned();
    let q = app.search.trim().to_lowercase();
    let list = &st.cache;
    let mut order: Vec<usize> = (0..list.len()).filter(|&i| q.is_empty() || contains_ci(&list[i].name, &q)).collect();
    let key = |i: usize| {
        let u = &list[i].usage;
        match &*c {
            "cpu" => SortKey::num(u.cpu_ms as f64),
            "network" => SortKey::opt(u.net.map(|n| n as f64)),
            "read" => SortKey::num(u.read as f64),
            "write" => SortKey::num(u.write as f64),
            "peak" => SortKey::num(u.peak_mem as f64),
            "runtime" => SortKey::num(u.runtime_s),
            "launches" => SortKey::num(u.launches),
            _ => SortKey::text(&list[i].name),
        }
    };
    sort_indices(&mut order, d, key, |i| (list[i].name.to_lowercase(), i as u64));
    if list.is_empty() {
        placeholder(ui, &p, t("history.empty"));
    } else {
        let rows: Vec<Option<String>> = order.iter().map(|&i| Some(list[i].path.clone())).collect();
        let f = app.fmt;
        let max = |g: fn(&Entry) -> f64| list.iter().map(g).fold(1.0, f64::max);
        let (cpu_max, mem_max) = (max(|e| e.usage.cpu_ms as f64), max(|e| e.usage.peak_mem as f64));
        let mut acts = Vec::new();
        let current = st.sel.cursor.clone();
        // Icons of programs that run right now; reading them for all others would cost disk access.
        let (ctx, mut icons, mut by_path) = (ui.ctx().clone(), std::mem::take(&mut app.icons), HashMap::new());
        for m in app.snap.procs.iter().map(|p| &p.meta).filter(|m| m.icon.is_some()) {
            if let Some(path) = &m.path {
                by_path.entry(path.to_string().to_lowercase()).or_insert_with(|| m.clone());
            }
        }
        let search = app.search.clone();
        let ev = Table {
            id: "history",
            columns: &COLUMNS,
            state: &mut table,
            palette: &p,
            rows: order.len(),
            totals: None,
            scroll_to: st.scroll,
            default_sort,
            suppressed: &[],
            search: &search,
        }
        .show(
            ui,
            |r| RowStyle { selected: st.sel.contains(&list[order[r]].path), ..Default::default() },
            |r, id| {
                let e = &list[order[r]];
                let u = &e.usage;
                match id {
                    "name" => {
                        let running = by_path.get(&e.path.to_lowercase());
                        let icon = running.map_or(CellIcon::Glyph(icon::APP), |m| icon_of(&mut icons, &ctx, m));
                        Cell { icon, tip: Some(e.path.clone()), ..e.name.as_str().into() }
                    }
                    "cpu" => Cell::from(f.cpu_time(u.cpu_ms as i64 * 10_000)).heat((u.cpu_ms as f64 / cpu_max) as f32),
                    "network" => u.net.map_or_else(|| Cell::na("na.admin"), |n| f.bytes(n).into()),
                    "read" => f.bytes(u.read).into(),
                    "write" => f.bytes(u.write).into(),
                    "peak" => Cell::from(f.mem(u.peak_mem)).heat((u.peak_mem as f64 / mem_max) as f32),
                    "runtime" => f.uptime(u.runtime_s as u64).into(),
                    "launches" => f.int(u.launches.into()).into(),
                    _ => Cell::default(),
                }
            },
            |ui| {
                let Some(path) = &current else { return };
                item(ui, path.contains('\\'), t("menu.reveal"), &mut acts, || Act::Reveal(path.clone()));
                item(ui, true, t("menu.copy"), &mut acts, || Act::Copy(path.clone()));
            },
        );
        st.scroll = None;
        app.icons = icons;
        select(&ev, &rows, &mut st.sel, &mut st.scroll, |i| Some(list[*order.get(i)?].name.clone()));
        app.acts.extend(acts);
        if ev.clear_search {
            app.search.clear();
        }
        if ev.layout_changed {
            app.touch_config();
        }
    }
    app.cfg.tables.insert("history".into(), table);
    app.history = st;
}
