//! Programs that start with Windows.
use super::*;
use crate::app::contains_ci;
use crate::integration::startup::{Entry, Impact};
use crate::ui::components::table::{Column, RowStyle, Table, col};
use crate::ui::components::widgets::{placeholder, tool};

const COLUMNS: [Column; 6] = [
    col("name", "col.name", 300.0),
    col("publisher", "col.publisher", 200.0),
    col("status", "col.status", 100.0),
    col("impact", "col.impact", 130.0).tip("tip.impact"),
    col("command", "col.command_line", 380.0).hidden(),
    col("source", "col.source", 260.0),
];

#[derive(Default)]
pub struct State {
    sel: Selection<String>,
    scroll: Option<usize>,
}

fn set(e: &Entry, enable: bool) -> Act {
    Act::Startup { id: e.id.clone(), name: e.name.clone(), enable }
}

fn text(e: &Entry, id: &str) -> String {
    match id {
        "name" => e.name.clone(),
        "publisher" => e.publisher.clone(),
        "status" => t(if e.enabled { "startup.enabled" } else { "startup.disabled" }).into(),
        "impact" => t(e.impact.key()).into(),
        "command" => e.command.clone(),
        "source" => e.source.clone(),
        _ => String::new(),
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let mut st = std::mem::take(&mut app.startup_page);
    let mut table = app.cfg.tables.remove("startup").unwrap_or_default();
    let p = app.pal;
    let list = app.startup.take();
    let current = st.sel.cursor.as_ref().and_then(|id| list.iter().flatten().find(|e| e.id == *id)).cloned();
    app.header(ui, t("page.startup"), |app, ui| {
        if tool(ui, &p, icon::REFRESH, t("tool.refresh"), true).clicked() {
            app.reload();
        }
        for (key, glyph, on) in [("startup.disable", icon::STOP, true), ("startup.enable", icon::CHECK, false)] {
            let e = current.as_ref().filter(|e| e.enabled == on);
            if tool(ui, &p, glyph, t(key), e.is_some()).clicked()
                && let Some(e) = e
            {
                app.acts.push(set(e, !on));
            }
        }
    });
    let Some(list) = list else {
        placeholder(ui, &p, t("common.loading"));
        app.cfg.tables.insert("startup".into(), table);
        app.startup_page = st;
        return;
    };
    let default_sort = ("name", false);
    let (c, d) = table.order(default_sort);
    let c = c.to_owned();
    let q = app.search.trim().to_lowercase();
    let mut order: Vec<usize> = (0..list.len())
        .filter(|&i| {
            let e = &list[i];
            q.is_empty() || [&e.name, &e.publisher, &e.command].iter().any(|s| contains_ci(s, &q))
        })
        .collect();
    let key = |i: usize| match &*c {
        "impact" => SortKey::num(list[i].impact as u8),
        id => SortKey::text(&text(&list[i], id)),
    };
    sort_indices(&mut order, d, key, |i| (list[i].name.to_lowercase(), i as u64));
    let rows: Vec<Option<String>> = order.iter().map(|&i| Some(list[i].id.clone())).collect();
    let ctx = ui.ctx().clone();
    let mut icons = std::mem::take(&mut app.icons);
    let mut acts = Vec::new();
    // Windows only reveals the impact to administrators, and not for every program.
    let measured = list.iter().any(|e| e.impact != Impact::NotMeasured);
    let search = app.search.clone();
    let ev = Table {
        id: "startup",
        columns: &COLUMNS,
        state: &mut table,
        palette: &p,
        rows: order.len(),
        totals: None,
        scroll_to: st.scroll,
        default_sort,
        suppressed: if measured { &[] } else { &["impact"] },
        search: &search,
    }
    .show(
        ui,
        |r| RowStyle { selected: st.sel.contains(&list[order[r]].id), ..Default::default() },
        |r, id| {
            let e = &list[order[r]];
            let mut c: Cell = text(e, id).into();
            match id {
                "name" => {
                    c.icon = match &e.icon {
                        Some(i) => CellIcon::Texture(icons.get(&ctx, i)),
                        None => CellIcon::Glyph(icon::APP),
                    };
                    if e.missing {
                        c.badge = Some(icon::WARNING);
                        c.tip = Some(t("startup.missing").into());
                    }
                }
                "status" if !e.enabled => c.color = Some(p.weak),
                _ => {}
            }
            c
        },
        |ui| {
            let Some(e) = &current else { return };
            let key = if e.enabled { "startup.disable" } else { "startup.enable" };
            item(ui, true, t(key), &mut acts, || set(e, !e.enabled));
            ui.separator();
            let path = e.path.clone().unwrap_or_default();
            let there = !path.is_empty() && !e.missing;
            item(ui, there, t("menu.reveal"), &mut acts, || Act::Reveal(path.clone()));
            item(ui, there, t("menu.file_properties"), &mut acts, || Act::FileProperties(path.clone()));
            item(ui, true, t("menu.search_online"), &mut acts, || Act::SearchOnline(e.name.clone()));
            item(ui, true, t("menu.copy"), &mut acts, || {
                Act::Copy(COLUMNS.iter().map(|c| format!("{}: {}\r\n", t(c.title), text(e, c.id))).collect())
            });
        },
    );
    st.scroll = None;
    select(&ev, &rows, &mut st.sel, &mut st.scroll, |i| Some(list[*order.get(i)?].name.clone()));
    app.icons = icons;
    app.startup = Some(list);
    app.acts.extend(acts);
    if ev.clear_search {
        app.search.clear();
    }
    if ev.layout_changed {
        app.touch_config();
    }
    app.cfg.tables.insert("startup".into(), table);
    app.startup_page = st;
}
