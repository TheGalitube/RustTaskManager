//! Windows services.
use super::*;
use crate::app::contains_ci;
use crate::integration::elevated::Action;
use crate::platform::windows::scm::{Service, StartType, State as Run};
use crate::ui::components::table::{Column, RowStyle, Table, col};
use crate::ui::components::widgets::{placeholder, tool};

const COLUMNS: [Column; 9] = [
    col("name", "col.name", 230.0),
    col("pid", "col.pid", 64.0).num(),
    col("description", "col.description", 280.0),
    col("status", "col.status", 100.0),
    col("start_type", "col.start_type", 150.0),
    col("group", "col.group", 160.0),
    col("account", "col.account", 160.0).hidden(),
    col("binary", "col.path", 360.0).hidden(),
    col("details", "col.long_description", 420.0).hidden(),
];

#[derive(Default)]
pub struct State {
    pub sel: Selection<String>,
    pub select_pid: Option<u32>,
    scroll: Option<usize>,
}

fn text(s: &Service, id: &str) -> String {
    let c = s.config.as_deref();
    match id {
        "name" => s.name.clone(),
        "pid" if s.pid > 0 => s.pid.to_string(),
        "description" => s.display_name.clone(),
        "status" => t(s.state.key()).into(),
        "start_type" => t(c.map_or("common.na", |c| c.start_type.key())).into(),
        "group" => c.map_or_else(String::new, |c| c.group.clone()),
        "account" => c.map_or_else(String::new, |c| c.account.clone()),
        "binary" => c.map_or_else(String::new, |c| c.binary.clone()),
        "details" => c.map_or_else(String::new, |c| c.description.clone()),
        _ => String::new(),
    }
}

/// Buttons and menu entries: label key, action, whether it makes sense right now.
fn commands(s: &Service) -> [(&'static str, &'static str, Action, bool); 3] {
    let disabled = s.config.as_ref().is_some_and(|c| c.start_type == StartType::Disabled);
    let n = || s.name.clone();
    [
        ("svc.start", icon::PLAY, Action::ServiceStart(n()), s.state == Run::Stopped && !disabled),
        ("svc.stop", icon::STOP, Action::ServiceStop(n()), s.state == Run::Running && s.can_stop),
        ("svc.restart", icon::REFRESH, Action::ServiceRestart(n()), s.state == Run::Running && s.can_stop),
    ]
}

/// Stopping a service can take others down with it, so that is confirmed.
fn act_for(app: &App, s: &Service, a: Action) -> Act {
    let run = Act::Service(a.clone(), s.name.clone());
    if app.cfg.confirm && !matches!(a, Action::ServiceStart(_)) {
        let deps = crate::platform::windows::scm::dependents(&s.name).unwrap_or_default();
        if !deps.is_empty() {
            return Act::Confirm {
                title: s.display_name.clone(),
                text: tf("confirm.dependents", &[&deps.join(", ")]),
                yes: Box::new(run),
            };
        }
    }
    run
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let mut st = std::mem::take(&mut app.services_page);
    let mut table = app.cfg.tables.remove("services").unwrap_or_default();
    let p = app.pal;
    let current = st.sel.cursor.as_ref().and_then(|n| app.services.iter().find(|s| s.name == *n)).cloned();
    app.header(ui, t("page.services"), |app, ui| {
        if tool(ui, &p, icon::OPEN, t("svc.console"), true).clicked() {
            app.acts.push(Act::RunTask { command: "services.msc".into(), admin: false });
        }
        if tool(ui, &p, icon::REFRESH, t("tool.refresh"), true).clicked() {
            app.reload();
        }
        for (key, glyph, a, on) in current.iter().flat_map(commands).rev() {
            if tool(ui, &p, glyph, t(key), on).clicked()
                && let Some(s) = &current
            {
                app.acts.push(act_for(app, s, a));
            }
        }
    });
    if app.services.is_empty() {
        let msg = app.load_error.clone().unwrap_or_else(|| t("common.loading").into());
        placeholder(ui, &p, &msg);
        app.cfg.tables.insert("services".into(), table);
        app.services_page = st;
        return;
    }
    let default_sort = ("name", false);
    let (c, d) = table.order(default_sort);
    let c = c.to_owned();
    let q = app.search.trim().to_lowercase();
    let list = &app.services;
    let mut order: Vec<usize> = (0..list.len())
        .filter(|&i| {
            let s = &list[i];
            q.is_empty()
                || contains_ci(&s.name, &q)
                || contains_ci(&s.display_name, &q)
                || s.pid > 0 && s.pid.to_string() == q
                || s.config.as_ref().is_some_and(|c| contains_ci(&c.description, &q))
        })
        .collect();
    let key = |i: usize| match &*c {
        "pid" => SortKey::num(list[i].pid),
        "status" => SortKey::num(list[i].state as u8),
        id => SortKey::text(&text(&list[i], id)),
    };
    sort_indices(&mut order, d, key, |i| (list[i].name.to_lowercase(), 0));
    let rows: Vec<Option<String>> = order.iter().map(|&i| Some(list[i].name.clone())).collect();
    if let Some(pid) = st.select_pid.take() {
        st.sel.clear();
        for (r, _) in order.iter().enumerate().filter(|(_, i)| list[**i].pid == pid) {
            if st.sel.is_empty() {
                st.scroll = Some(r);
            }
            st.sel.click(&rows, r, egui::Modifiers::COMMAND);
        }
    }
    let mut acts = Vec::new();
    let search = app.search.clone();
    let ev = Table {
        id: "services",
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
        |r| RowStyle { selected: st.sel.contains(&list[order[r]].name), ..Default::default() },
        |r, id| {
            let s = &list[order[r]];
            let mut c: Cell = text(s, id).into();
            if id == "name" {
                c.icon = CellIcon::Glyph(icon::SERVICE);
                c.tip = s.config.as_ref().map(|c| c.description.clone()).filter(|d| !d.is_empty());
            }
            c
        },
        |ui| {
            let Some(s) = &current else { return };
            for (key, _, a, on) in commands(s) {
                item(ui, on, t(key), &mut acts, || act_for(app, s, a));
            }
            ui.separator();
            item(ui, s.pid > 0, t("svc.go_process"), &mut acts, || Act::GoToProcess(s.pid));
            item(ui, true, t("menu.search_online"), &mut acts, || {
                Act::SearchOnline(format!("{} {}", s.name, s.display_name))
            });
            item(ui, true, t("menu.copy"), &mut acts, || {
                Act::Copy(COLUMNS.iter().map(|c| format!("{}: {}\r\n", t(c.title), text(s, c.id))).collect())
            });
        },
    );
    st.scroll = None;
    select(&ev, &rows, &mut st.sel, &mut st.scroll, |i| rows.get(i).cloned().flatten());
    if ev.double_click.is_some()
        && let Some(s) = current.filter(|s| s.pid > 0)
    {
        acts.push(Act::GoToProcess(s.pid));
    }
    app.acts.extend(acts);
    if ev.clear_search {
        app.search.clear();
    }
    if ev.layout_changed {
        app.touch_config();
    }
    app.cfg.tables.insert("services".into(), table);
    app.services_page = st;
}
