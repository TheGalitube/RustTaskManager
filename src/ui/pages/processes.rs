//! Grouped overview of everything that is running.
use super::*;
use crate::app::{ProcSelection, matches, row_highlight};
use crate::core::group::{self, Group};
use crate::ui::components::table::{Column, RowStyle, Table, col};
use crate::ui::components::widgets::tool;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const COLUMNS: [Column; 17] = [
    col("name", "col.name", 300.0),
    col("status", "col.status", 134.0),
    col("pid", "col.pid", 64.0).num().hidden(),
    col("type", "col.type", 120.0).hidden(),
    col("publisher", "col.publisher", 160.0).hidden(),
    col("process", "col.process_name", 150.0).hidden(),
    col("user", "col.user", 110.0).hidden(),
    col("arch", "col.arch", 92.0).hidden(),
    col("command_line", "col.command_line", 300.0).hidden(),
    col("cpu", "col.cpu", 76.0).num().tip("tip.cpu"),
    col("memory", "col.memory", 92.0).num().tip("tip.memory"),
    col("disk", "col.disk", 92.0).num().tip("tip.disk"),
    col("io", "col.io", 92.0).num().tip("tip.io"),
    col("network", "col.network", 92.0).num().tip("tip.network"),
    col("gpu", "col.gpu", 72.0).num().tip("tip.gpu"),
    col("gpu_engine", "col.gpu_engine", 120.0),
    col("gpu_dedicated", "col.gpu_dedicated", 110.0).num().hidden(),
];
const SHARED: Column = col("gpu_shared", "col.gpu_shared", 110.0).num().hidden();

/// Columns that dissolve the sections when the list is sorted by them.
const LOAD: [&str; 8] = ["cpu", "memory", "disk", "io", "network", "gpu", "gpu_dedicated", "gpu_shared"];

#[derive(Clone, Debug)]
enum Row {
    Heading(Category, usize),
    Proc {
        i: usize,
        depth: usize,
        /// Index into `State::groups` for rows that stand for a whole group.
        group: Option<usize>,
        /// Has something to expand.
        parent: bool,
    },
}

#[derive(Default)]
pub struct State {
    pub sel: ProcSelection,
    expanded: HashSet<ProcKey>,
    pub tree: bool,
    procs: Arc<Vec<Proc>>,
    groups: Vec<Group>,
    rows: Vec<Row>,
    keys: Vec<Option<ProcKey>>,
    built_for: Option<(u64, String)>,
    scroll: Option<usize>,
    hovered: String,
}

/// Filter syntax understood by the menu: everything, or favourites only.
const FAVORITES: &str = "*";

impl State {
    fn rebuild(&mut self, app: &App, sort: (&str, bool), frozen: bool) {
        let q = app.search.trim().to_lowercase();
        let mut stamp = format!("{sort:?}{q}{}{}{:?}", app.cfg.group_processes, self.tree, app.cfg.expanded_categories);
        stamp.push_str(&format!("{}{:?}", self.expanded.len(), app.cfg.favorites));
        let key = (app.snap.seq, stamp);
        if self.built_for.as_ref() == Some(&key) && Arc::ptr_eq(&self.procs, &app.procs) {
            return;
        }
        let same_layout = self.built_for.as_ref().is_some_and(|(_, s)| *s == key.1);
        self.built_for = Some(key);
        let old = std::mem::take(&mut self.rows);
        let old_keys = std::mem::take(&mut self.keys);
        self.procs = app.procs.clone();
        let procs = self.procs.clone();
        self.groups = group::group(&procs);
        if frozen && same_layout {
            self.keep_order(&procs, old, old_keys);
        } else {
            self.build(app, &procs, sort, &q);
        }
        self.keys = self
            .rows
            .iter()
            .map(|r| match r {
                Row::Heading(..) => None,
                Row::Proc { i, .. } => Some(procs[*i].key),
            })
            .collect();
        self.sel.retain(|k| procs.iter().any(|p| p.key == *k));
        self.expanded.retain(|k| procs.iter().any(|p| p.key == *k));
    }

    /// New values in the old order, for as long as Ctrl is held.
    fn keep_order(&mut self, procs: &[Proc], old: Vec<Row>, keys: Vec<Option<ProcKey>>) {
        let index: HashMap<ProcKey, usize> = procs.iter().enumerate().map(|(i, p)| (p.key, i)).collect();
        let leaders: HashMap<ProcKey, usize> =
            self.groups.iter().enumerate().map(|(g, x)| (procs[x.leader].key, g)).collect();
        self.rows = old
            .into_iter()
            .zip(keys)
            .filter_map(|(r, k)| match (r, k) {
                (Row::Proc { depth, group, parent, .. }, Some(k)) => Some(Row::Proc {
                    i: *index.get(&k)?,
                    depth,
                    group: group.and_then(|_| leaders.get(&k).copied()),
                    parent,
                }),
                (r, _) => Some(r),
            })
            .collect();
    }

    fn build(&mut self, app: &App, procs: &[Proc], (col, desc): (&str, bool), q: &str) {
        let fav = |p: &Proc| app.cfg.favorites.iter().any(|f| f.eq_ignore_ascii_case(&p.name));
        let hit = |p: &Proc| if q == FAVORITES { fav(p) } else { matches(p, q) };
        let key = |p: &Proc, x: &Totals| key_of(col, p, x);
        let tie = |p: &Proc| (p.display_name().to_lowercase(), u64::from(p.key.pid));
        if self.tree {
            let cmp = |a: &Proc, b: &Proc| {
                let o = key(a, &totals_of(a)).order(&key(b, &totals_of(b)));
                (if desc { o.reverse() } else { o }).then_with(|| tie(a).cmp(&tie(b)))
            };
            let t = group::tree(procs, &cmp);
            let mut hidden_below = usize::MAX;
            for (n, &(i, depth)) in t.iter().enumerate() {
                if q.is_empty() {
                    if depth > hidden_below {
                        continue;
                    }
                    hidden_below = usize::MAX;
                } else if !hit(&procs[i]) {
                    continue;
                }
                let parent = q.is_empty() && t.get(n + 1).is_some_and(|x| x.1 > depth);
                // In the tree everything is open unless closed explicitly.
                if parent && self.expanded.contains(&procs[i].key) {
                    hidden_below = depth;
                }
                self.rows.push(Row::Proc { i, depth: if q.is_empty() { depth } else { 0 }, group: None, parent });
            }
            return;
        }
        let mut order: Vec<usize> = (0..self.groups.len())
            .filter(|&g| q.is_empty() || self.groups[g].members.iter().any(|&m| hit(&procs[m])))
            .collect();
        sort_indices(
            &mut order,
            desc,
            |g| key(&procs[self.groups[g].leader], &self.groups[g].totals),
            |g| tie(&procs[self.groups[g].leader]),
        );
        // Favourites stay on top of their section.
        order.sort_by_key(|&g| !fav(&procs[self.groups[g].leader]));
        // Sorted by load, the biggest consumer comes first, whatever its type.
        let sections: &[Option<Category>] = if app.cfg.group_processes && !LOAD.contains(&col) {
            &[Some(Category::App), Some(Category::Background), Some(Category::Windows)]
        } else {
            &[None]
        };
        for s in sections {
            let in_section = |g: &&usize| s.is_none_or(|c| self.groups[**g].category == c);
            let n = order.iter().filter(in_section).count();
            if let Some(c) = s {
                if n == 0 {
                    continue;
                }
                self.rows.push(Row::Heading(*c, n));
                if q.is_empty() && !app.cfg.expanded_categories[*c as usize] {
                    continue;
                }
            }
            for &g in order.iter().filter(in_section) {
                let x = &self.groups[g];
                let parent = x.members.len() > 1;
                self.rows.push(Row::Proc { i: x.leader, depth: 0, group: Some(g), parent });
                // A search opens groups whose match is not the leader itself.
                let open = self.expanded.contains(&procs[x.leader].key) || !q.is_empty() && !hit(&procs[x.leader]);
                if parent && open {
                    let mut m = x.members.clone();
                    sort_indices(&mut m, desc, |i| key(&procs[i], &totals_of(&procs[i])), |i| tie(&procs[i]));
                    m.retain(|&i| q.is_empty() || hit(&procs[i]));
                    let row = |i| Row::Proc { i, depth: 1, group: None, parent: false };
                    self.rows.extend(m.into_iter().map(row));
                }
            }
        }
    }
}

fn key_of(col: &str, p: &Proc, x: &Totals) -> SortKey {
    match col {
        "name" => SortKey::text(title(p)),
        "status" => SortKey::num(p.status as u8),
        "pid" => SortKey::num(p.key.pid),
        "type" => SortKey::num(p.category as u8),
        "publisher" => SortKey::text(&p.meta.publisher),
        "process" => SortKey::text(&p.name),
        "user" => SortKey::text(p.meta.user.as_deref().unwrap_or_default()),
        "arch" => SortKey::text(p.meta.arch.label()),
        "command_line" => SortKey::text(p.meta.command_line.as_deref().unwrap_or_default()),
        "gpu_engine" => SortKey::text(p.gpu_engine.as_ref().map_or("", |e| &e.1)),
        id => metric_key(id, x),
    }
}

fn title(p: &Proc) -> &str {
    p.display_name()
}

pub fn category_key(c: Category) -> &'static str {
    match c {
        Category::App => "cat.apps",
        Category::Background => "cat.background",
        Category::Windows => "cat.windows",
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let mut st = std::mem::take(&mut app.processes);
    let mut table = app.cfg.tables.remove("processes").unwrap_or_default();
    header(app, ui, &mut st);

    let default_sort = ("name", false);
    let (c, d) = table.order(default_sort);
    let frozen = ui.input(|i| i.modifiers.command) && !ui.ctx().egui_wants_keyboard_input();
    let sort = (c.to_owned(), d);
    st.rebuild(app, (&sort.0, sort.1), frozen);

    let columns: Vec<Column> = COLUMNS.into_iter().chain([SHARED]).collect();
    // Without administrator rights Windows only reveals I/O totals, so show those instead.
    let suppressed: &[&'static str] = match (app.snap.has_disk, app.snap.has_net) {
        (true, true) => &["io"],
        (true, false) => &["io", "network"],
        (false, true) => &["disk"],
        (false, false) => &["disk", "network"],
    };
    let p = app.pal;
    let ctx = ui.ctx().clone();
    let mut icons = std::mem::take(&mut app.icons);
    let menu_keys: Vec<ProcKey> = selected(&st);
    let single = st.sel.cursor;
    let hovered = st.hovered.clone();
    let mut menu_acts = Vec::new();
    let search = app.search.clone();
    let ev = {
        let (app, st, menu_acts) = (&*app, &st, &mut menu_acts);
        Table {
            id: "processes",
            columns: &columns,
            state: &mut table,
            palette: &p,
            rows: st.rows.len(),
            totals: Some(&|id| column_total(app, id)),
            scroll_to: st.scroll,
            default_sort,
            suppressed,
            search: &search,
        }
        .show(
            ui,
            |r| match st.rows[r] {
                Row::Heading(..) => RowStyle { heading: true, ..Default::default() },
                Row::Proc { i, .. } => {
                    let k = st.procs[i].key;
                    RowStyle { selected: st.sel.contains(&k), background: row_highlight(app, k), heading: false }
                }
            },
            |r, id| cell(app, st, &mut icons, &ctx, r, id),
            |ui| {
                if let Some(k) = single {
                    process_menu(app, menu_acts, ui, k, &menu_keys, &hovered);
                }
            },
        )
    };
    app.icons = icons;
    app.acts.extend(menu_acts);
    st.scroll = None;
    let rows = std::mem::take(&mut st.keys);
    let names = |i: usize| match st.rows.get(i) {
        Some(Row::Proc { i, .. }) => Some(title(&st.procs[*i]).to_owned()),
        _ => None,
    };
    select(&ev, &rows, &mut st.sel, &mut st.scroll, names);
    st.keys = rows;
    if ev.context.is_some()
        && let Some((r, id)) = ev.hovered
        && r < st.rows.len()
    {
        let mut icons = std::mem::take(&mut app.icons);
        st.hovered = cell(app, &st, &mut icons, ui.ctx(), r, id).text;
        app.icons = icons;
    }
    toggle(app, &mut st, &ev);
    if ev.delete && endable(app, &selected(&st)) {
        app.acts.push(end_request(app, selected(&st)));
    }
    if ev.copy
        && let Some(p) = st.sel.cursor.and_then(|k| app.snap.find(k))
    {
        let s = summary(app, p);
        app.acts.push(Act::Copy(s));
    }
    if ev.activate
        && let Some(k) = st.sel.cursor
    {
        app.acts.push(Act::Inspect(k));
    }
    if ev.clear_search {
        app.search.clear();
    }
    if ev.layout_changed {
        app.touch_config();
    }
    app.cfg.tables.insert("processes".into(), table);
    app.processes = st;
}

/// Every process the selection stands for; a collapsed group counts with all its members.
fn selected(st: &State) -> Vec<ProcKey> {
    let mut out = Vec::new();
    for k in st.sel.keys() {
        let group = st.rows.iter().find_map(|r| match r {
            Row::Proc { i, group: Some(g), .. } if st.procs[*i].key == *k => Some(*g),
            _ => None,
        });
        match group.and_then(|g| st.groups.get(g)) {
            Some(g) => out.extend(g.members.iter().map(|&m| st.procs[m].key)),
            None => out.push(*k),
        }
    }
    let mut seen = HashSet::new();
    out.retain(|k| seen.insert(*k));
    out
}

fn toggle(app: &mut App, st: &mut State, ev: &TableEvents) {
    let mut flip = |st: &mut State, r: usize, open: Option<bool>| match st.rows.get(r) {
        Some(Row::Heading(c, _)) => {
            let e = &mut app.cfg.expanded_categories[*c as usize];
            *e = open.unwrap_or(!*e);
            app.touch_config();
        }
        Some(Row::Proc { i, parent: true, .. }) => {
            let k = st.procs[*i].key;
            // The set lists open groups, but closed branches in the tree view.
            let is_open = st.expanded.contains(&k) != st.tree;
            if open.unwrap_or(!is_open) != is_open && !st.expanded.remove(&k) {
                st.expanded.insert(k);
            }
            st.built_for = None;
        }
        _ => {}
    };
    if let Some(r) = ev.toggle.or(ev.double_click) {
        flip(st, r, None);
    }
    if let Some(close) = ev.collapse
        && let Some(r) = st.sel.cursor.and_then(|c| st.keys.iter().position(|k| *k == Some(c)))
    {
        flip(st, r, Some(!close));
    }
}

fn cell(app: &App, st: &State, icons: &mut IconCache, ctx: &egui::Context, r: usize, id: &'static str) -> Cell {
    let (i, depth, group, parent) = match st.rows[r] {
        Row::Heading(c, n) => {
            let open = app.cfg.expanded_categories[c as usize] || !app.search.is_empty();
            return if id == "name" {
                Cell { expander: Some(open), ..format!("{} ({n})", t(category_key(c))).into() }
            } else {
                Cell::default()
            };
        }
        Row::Proc { i, depth, group, parent } => (i, depth, group, parent),
    };
    let p = &st.procs[i];
    let g = group.map(|g| &st.groups[g]);
    let m = &p.meta;
    let own;
    let x = match g {
        Some(g) => &g.totals,
        None => {
            own = totals_of(p);
            &own
        }
    };
    match id {
        "name" => {
            let n = g.map_or(1, |g| g.members.len());
            let single_title = p.window.as_ref().filter(|w| !w.title.is_empty() && depth > 0);
            let text = match single_title {
                Some(w) => w.title.clone(),
                None if n > 1 => format!("{} ({n})", title(p)),
                None => title(p).to_owned(),
            };
            let fav = app.cfg.favorites.iter().any(|f| f.eq_ignore_ascii_case(&p.name));
            Cell {
                indent: depth as f32 * 18.0 + if parent { 0.0 } else { 18.0 },
                expander: parent.then(|| st.expanded.contains(&p.key) != st.tree),
                icon: icon_of(icons, ctx, m),
                badge: fav.then_some(icon::STAR),
                tip: Some(format!("{}\nPID {}{}", m.path.as_deref().unwrap_or(&p.name), p.key.pid, owner_line(m))),
                ..text.into()
            }
        }
        "status" => {
            // A group shows the most noteworthy state of its members.
            let worst = g.map_or(i, |g| {
                let all = g.members.iter().copied();
                all.max_by_key(|&m| (st.procs[m].status == Status::NotResponding, m == i)).unwrap_or(i)
            });
            status_cell(&st.procs[worst])
        }
        "pid" if g.is_some_and(|g| g.members.len() > 1) => Cell::default(),
        "pid" => p.key.pid.to_string().into(),
        "type" => t(category_key(p.category)).into(),
        "publisher" => m.publisher.as_str().into(),
        "process" => (&*p.name).into(),
        "user" => match &m.user {
            Some(u) => (&**u).into(),
            None => Cell::na("na.denied"),
        },
        "arch" => arch_cell(m),
        "command_line" => match &m.command_line {
            Some(c) => c.as_str().into(),
            None => Cell::na("na.denied"),
        },
        "gpu_engine" => {
            let busiest = g.and_then(|g| {
                let it = g.members.iter().map(|&m| &st.procs[m]).filter(|p| p.gpu_engine.is_some());
                it.max_by(|a, b| a.gpu.unwrap_or(0.0).total_cmp(&b.gpu.unwrap_or(0.0)))
            });
            match &busiest.unwrap_or(p).gpu_engine {
                Some((n, e)) => format!("GPU {n} – {e}").into(),
                None => Cell::default(),
            }
        }
        id => metric_cell(app, id, x),
    }
}

fn owner_line(m: &Meta) -> String {
    m.user.as_ref().map_or_else(String::new, |u| format!("\n{u}"))
}

fn header(app: &mut App, ui: &mut egui::Ui, st: &mut State) {
    let keys = selected(st);
    let p = app.pal;
    app.header(ui, t("page.processes"), |app, ui| {
        let r = tool(ui, &p, icon::MORE, t("tool.view"), true);
        egui::Popup::menu(&r).show(|ui| view_menu(app, ui, st));
        let eco = keys.iter().filter_map(|k| app.snap.find(*k)).all(|p| p.status == Status::Efficiency);
        if tool(ui, &p, icon::EFFICIENCY, t("menu.efficiency"), !keys.is_empty()).clicked() {
            app.acts.push(Act::Efficiency(keys.clone(), !eco));
        }
        if tool(ui, &p, icon::END, t("menu.end_task"), endable(app, &keys)).clicked() {
            app.acts.push(end_request(app, keys.clone()));
        }
        if tool(ui, &p, icon::RUN, t("tool.run"), true).clicked() {
            app.acts.push(Act::RunDialog);
        }
        if !app.snap.machine.elevated
            && app.snap.seq > 0
            && tool(ui, &p, icon::ADMIN, t("tool.admin"), true).on_hover_text(t("tool.admin_tip")).clicked()
        {
            app.acts.push(Act::RestartElevated);
        }
    });
}

fn view_menu(app: &mut App, ui: &mut egui::Ui, st: &mut State) {
    let mut changed = false;
    changed |= ui.checkbox(&mut app.cfg.group_processes, t("view.group")).clicked();
    if ui.checkbox(&mut st.tree, t("view.tree")).clicked() {
        st.expanded.clear();
        st.built_for = None;
    }
    changed |= ui.checkbox(&mut app.cfg.heatmap, t("view.heatmap")).clicked();
    changed |= ui.checkbox(&mut app.cfg.percent_values, t("view.percent")).clicked();
    let mut mini = app.cfg.mini.open;
    if ui.checkbox(&mut mini, t("mini.toggle")).clicked() {
        app.acts.push(Act::ToggleMini);
    }
    let mut fav = app.search == FAVORITES;
    if ui.checkbox(&mut fav, t("view.favorites")).clicked() {
        app.search = if fav { FAVORITES.into() } else { String::new() };
    }
    ui.separator();
    for (k, open) in [("view.expand_all", true), ("view.collapse_all", false)] {
        if ui.button(t(k)).clicked() {
            st.expanded.clear();
            if open != st.tree {
                st.expanded.extend(st.groups.iter().filter(|g| g.members.len() > 1).map(|g| st.procs[g.leader].key));
            }
            if open {
                app.cfg.expanded_categories = [true; 3];
            }
            st.built_for = None;
            ui.close();
        }
    }
    ui.separator();
    for (k, json) in [("view.export_csv", false), ("view.export_json", true)] {
        if ui.button(t(k)).clicked() {
            app.acts.push(Act::Export { json });
            ui.close();
        }
    }
    if changed {
        app.touch_config();
    }
}
