//! Signed-in users with their processes.
use super::*;
use crate::app::matches;
use crate::integration::elevated::Action;
use crate::platform::windows::wts::Session;
use crate::ui::components::table::{Column, RowStyle, Table, col};
use crate::ui::components::widgets::{placeholder, tool};

const COLUMNS: [Column; 10] = [
    col("name", "col.user", 300.0),
    col("id", "col.session", 70.0).num(),
    col("status", "col.status", 120.0),
    col("client", "col.client", 120.0).hidden(),
    col("cpu", "col.cpu", 76.0).num().tip("tip.cpu"),
    col("memory", "col.memory", 96.0).num().tip("tip.memory"),
    col("io", "col.io", 92.0).num().tip("tip.io"),
    col("disk", "col.disk", 92.0).num().tip("tip.disk"),
    col("network", "col.network", 92.0).num().tip("tip.network"),
    col("gpu", "col.gpu", 72.0).num().tip("tip.gpu"),
];

#[derive(Clone, PartialEq, Debug)]
enum Key {
    Session(u32),
    Proc(ProcKey),
}

#[derive(Default)]
pub struct State {
    sel: Selection<Key>,
    open: std::collections::HashSet<u32>,
    scroll: Option<usize>,
}

enum Row {
    /// Index into the session list.
    Session(usize, Totals, usize),
    Proc(usize),
}

fn session_acts(app: &App, s: &Session) -> [(&'static str, Act); 3] {
    let ask = |title: &'static str, text: &'static str, a: Action| Act::Confirm {
        title: t(title).into(),
        text: tf(text, &[&s.user]),
        yes: Box::new(Act::Session(a, s.user.clone())),
    };
    let _ = app;
    [
        ("users.message", Act::MessageDialog(s.id)),
        ("users.disconnect", ask("users.disconnect", "confirm.disconnect", Action::Disconnect(s.id))),
        // Signing off always asks: unsaved work of that user is lost.
        ("users.logoff", ask("users.logoff", "confirm.logoff", Action::Logoff(s.id))),
    ]
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let mut st = std::mem::take(&mut app.users);
    let mut table = app.cfg.tables.remove("users").unwrap_or_default();
    let p = app.pal;
    let current = match st.sel.cursor {
        Some(Key::Session(id)) => app.sessions.iter().find(|s| s.id == id).cloned(),
        _ => None,
    };
    app.header(ui, t("page.users"), |app, ui| {
        if let Some(s) = &current {
            for ((key, a), glyph) in session_acts(app, s).into_iter().zip([icon::INFO, icon::USERS, icon::STOP]).rev() {
                if tool(ui, &p, glyph, t(key), true).clicked() {
                    app.acts.push(a);
                }
            }
        }
    });
    if app.sessions.is_empty() {
        let msg = app.load_error.clone().unwrap_or_else(|| t("common.loading").into());
        placeholder(ui, &p, &msg);
        app.cfg.tables.insert("users".into(), table);
        app.users = st;
        return;
    }
    let default_sort = ("cpu", true);
    let (c, d) = table.order(default_sort);
    let c = c.to_owned();
    let q = app.search.trim().to_lowercase();
    let (procs, sessions) = (app.procs.clone(), app.sessions.clone());
    let mut list: Vec<(usize, Totals, Vec<usize>)> = sessions
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mut x = Totals::default();
            let mut members = Vec::new();
            for (n, p) in procs.iter().enumerate().filter(|(_, p)| p.session == s.id && p.key.pid != 0) {
                x.add(p);
                if q.is_empty() || matches(p, &q) || crate::app::contains_ci(&s.user, &q) {
                    members.push(n);
                }
            }
            (i, x, members)
        })
        .filter(|(_, _, m)| q.is_empty() || !m.is_empty())
        .collect();
    let skey = |(i, x, _): &(usize, Totals, Vec<usize>)| match &*c {
        "name" | "client" => SortKey::text(&sessions[*i].user),
        "id" => SortKey::num(sessions[*i].id),
        "status" => SortKey::num(sessions[*i].state as u8),
        id => metric_key(id, x),
    };
    list.sort_by(|a, b| {
        let o = skey(a).order(&skey(b));
        (if d { o.reverse() } else { o }).then(a.0.cmp(&b.0))
    });
    let mut rows = Vec::new();
    let mut keys = Vec::new();
    for (i, x, mut members) in list {
        let id = sessions[i].id;
        keys.push(Some(Key::Session(id)));
        rows.push(Row::Session(i, x, members.len()));
        if st.open.contains(&id) || !q.is_empty() {
            let k = |i: usize| match &*c {
                "name" | "client" => SortKey::text(procs[i].display_name()),
                "id" | "status" => SortKey::num(procs[i].status as u8),
                id => metric_key(id, &totals_of(&procs[i])),
            };
            sort_indices(&mut members, d, k, |i| (procs[i].name.to_lowercase(), u64::from(procs[i].key.pid)));
            keys.extend(members.iter().map(|&m| Some(Key::Proc(procs[m].key))));
            rows.extend(members.into_iter().map(Row::Proc));
        }
    }
    let ctx = ui.ctx().clone();
    let mut icons = std::mem::take(&mut app.icons);
    let mut acts = Vec::new();
    let suppressed: &[&'static str] = match (app.snap.has_disk, app.snap.has_net) {
        (true, true) => &["io"],
        (true, false) => &["io", "network"],
        (false, true) => &["disk"],
        (false, false) => &["disk", "network"],
    };
    let search = app.search.clone();
    let ev = Table {
        id: "users",
        columns: &COLUMNS,
        state: &mut table,
        palette: &p,
        rows: rows.len(),
        totals: Some(&|id| column_total(app, id)),
        scroll_to: st.scroll,
        default_sort,
        suppressed,
        search: &search,
    }
    .show(
        ui,
        |r| RowStyle { selected: keys[r].as_ref().is_some_and(|k| st.sel.contains(k)), ..Default::default() },
        |r, id| match &rows[r] {
            Row::Session(i, x, n) => {
                let s = &sessions[*i];
                match id {
                    "name" => {
                        let user = if s.user.is_empty() { t("users.system") } else { &s.user };
                        Cell {
                            expander: Some(st.open.contains(&s.id) || !q.is_empty()),
                            icon: CellIcon::Glyph(icon::USERS),
                            tip: Some(format!("{}\\{}\n{}", s.domain, s.user, s.station)),
                            ..format!("{user} ({n})").into()
                        }
                    }
                    "id" => s.id.to_string().into(),
                    "status" => t(s.state.key()).into(),
                    "client" => s.client.as_str().into(),
                    id => metric_cell(app, id, x),
                }
            }
            Row::Proc(i) => {
                let p = &procs[*i];
                match id {
                    "name" => {
                        Cell { indent: 18.0, icon: icon_of(&mut icons, &ctx, &p.meta), ..p.display_name().into() }
                    }
                    "id" | "client" => Cell::default(),
                    "status" => status_cell(p),
                    id => metric_cell(app, id, &totals_of(p)),
                }
            }
        },
        |ui| match &st.sel.cursor {
            Some(Key::Proc(k)) => process_menu(app, &mut acts, ui, *k, &[*k], ""),
            Some(Key::Session(_)) => {
                if let Some(s) = &current {
                    for (key, a) in session_acts(app, s) {
                        item(ui, true, t(key), &mut acts, || a);
                    }
                }
            }
            None => {}
        },
    );
    app.icons = icons;
    app.acts.extend(acts);
    st.scroll = None;
    select(&ev, &keys, &mut st.sel, &mut st.scroll, |i| match rows.get(i)? {
        Row::Session(i, ..) => Some(sessions[*i].user.clone()),
        Row::Proc(i) => Some(procs[*i].display_name().to_owned()),
    });
    let mut flip = |r: usize, open: Option<bool>| {
        if let Some(Row::Session(i, ..)) = rows.get(r) {
            let id = sessions[*i].id;
            let is = st.open.contains(&id);
            if open.unwrap_or(!is) != is && !st.open.remove(&id) {
                st.open.insert(id);
            }
        }
    };
    if let Some(r) = ev.toggle.or(ev.double_click) {
        flip(r, None);
    }
    if let Some(close) = ev.collapse
        && let Some(r) = keys.iter().position(|k| *k == st.sel.cursor && k.is_some())
    {
        flip(r, Some(!close));
    }
    if ev.clear_search {
        app.search.clear();
    }
    if ev.layout_changed {
        app.touch_config();
    }
    app.cfg.tables.insert("users".into(), table);
    app.users = st;
}
