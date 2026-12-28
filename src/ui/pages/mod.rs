//! One module per sidebar entry, plus what the process lists have in common.
pub mod app_history;
pub mod details;
pub mod performance;
pub mod processes;
pub mod services;
pub mod settings;
pub mod startup;
pub mod users;

use crate::app::{Act, App, IconCache};
use crate::core::group::Totals;
use crate::core::i18n::{t, tf};
use crate::core::model::{Category, Meta, Proc, ProcKey, Status};
use crate::platform::windows::process::{self, Priority};
use crate::ui::components::selection::Selection;
use crate::ui::components::table::{Cell, CellIcon, TableEvents, type_ahead};
use crate::ui::theme::icon;
use std::cmp::Ordering;

/// Value a row is sorted by.
#[derive(Clone, PartialEq, Debug)]
pub enum SortKey {
    Num(f64),
    Text(String),
}

impl SortKey {
    pub fn num(v: impl Into<f64>) -> Self {
        Self::Num(v.into())
    }
    /// Missing values sort below every real one.
    pub fn opt(v: Option<impl Into<f64>>) -> Self {
        Self::Num(v.map_or(f64::NEG_INFINITY, Into::into))
    }
    pub fn text(s: &str) -> Self {
        Self::Text(s.to_lowercase())
    }
    pub fn order(&self, o: &Self) -> Ordering {
        match (self, o) {
            (Self::Num(a), Self::Num(b)) => a.total_cmp(b),
            (Self::Text(a), Self::Text(b)) => a.cmp(b),
            (Self::Num(_), Self::Text(_)) => Ordering::Less,
            (Self::Text(_), Self::Num(_)) => Ordering::Greater,
        }
    }
}

/// Sorts indices by key; equal rows keep a fixed order so that they do not jump around.
pub fn sort_indices(
    idx: &mut [usize],
    desc: bool,
    key: impl Fn(usize) -> SortKey,
    tie: impl Fn(usize) -> (String, u64),
) {
    let mut v: Vec<_> = idx.iter().map(|&i| (key(i), tie(i), i)).collect();
    v.sort_by(|a, b| {
        let o = a.0.order(&b.0);
        (if desc { o.reverse() } else { o }).then_with(|| a.1.cmp(&b.1))
    });
    for (slot, (_, _, i)) in idx.iter_mut().zip(v) {
        *slot = i;
    }
}

/// Applies clicks and keys to a selection. `rows` are the keys in display order.
pub fn select<K: Clone + PartialEq>(
    ev: &TableEvents,
    rows: &[Option<K>],
    sel: &mut Selection<K>,
    scroll: &mut Option<usize>,
    name: impl Fn(usize) -> Option<String>,
) {
    if let Some((i, m)) = ev.click {
        sel.click(rows, i, m);
    }
    if let Some(i) = ev.context
        && let Some(Some(k)) = rows.get(i)
        && !sel.contains(k)
    {
        sel.select(k.clone());
    }
    if ev.step != 0 {
        *scroll = sel.step(rows, ev.step, ev.modifiers);
    }
    if ev.select_all {
        sel.clear();
        let all = rows.iter().position(Option::is_some).zip(rows.iter().rposition(Option::is_some));
        if let Some((a, b)) = all {
            sel.click(rows, a, egui::Modifiers::NONE);
            sel.click(rows, b, egui::Modifiers::SHIFT);
        }
    }
    if let Some(c) = ev.type_ahead {
        let cur = sel.cursor.as_ref().and_then(|c| rows.iter().position(|r| r.as_ref() == Some(c)));
        if let Some(i) = type_ahead(rows.len(), cur, c, name) {
            sel.click(rows, i, egui::Modifiers::NONE);
            *scroll = Some(i);
        }
    }
}

/// Heat of a value relative to the machine's capacity.
pub fn heat(app: &App, id: &str, x: &Totals) -> f32 {
    let mem = app.snap.memory.status.total.max(1) as f32;
    match id {
        "cpu" => x.cpu / 100.0,
        "memory" => x.memory as f32 / mem * 4.0,
        "io" => (x.io / 100e6) as f32,
        "disk" => (x.disk.unwrap_or(0.0) / 100e6) as f32,
        "network" => (x.net.unwrap_or(0.0) / 12.5e6) as f32,
        "gpu" => x.gpu.unwrap_or(0.0) / 100.0,
        _ => 0.0,
    }
}

/// Columns made of measured values, shared by all process lists.
pub fn metric_cell(app: &App, id: &str, x: &Totals) -> Cell {
    let f = &app.fmt;
    let pct = app.cfg.percent_values;
    let of = |v: u64, total: u64| f.percent((v as f64 / total.max(1) as f64 * 100.0) as f32);
    let c: Cell = match id {
        "cpu" => f.percent(x.cpu).into(),
        "memory" if pct => of(x.memory, app.snap.memory.status.total).into(),
        "memory" => f.mem(x.memory).into(),
        "io" => f.rate(x.io).into(),
        "disk" => match x.disk {
            Some(v) => f.rate(v).into(),
            None => return Cell::na("na.admin"),
        },
        "network" => match x.net {
            Some(v) => f.net(v).into(),
            None => return Cell::na("na.admin"),
        },
        "gpu" => match x.gpu {
            Some(v) => f.percent(v).into(),
            None if app.snap.gpus.is_empty() => return Cell::na("na.no_gpu"),
            None => f.percent(0.0).into(),
        },
        "gpu_dedicated" | "gpu_shared" => {
            let (v, total) = if id == "gpu_dedicated" {
                (x.gpu_dedicated, app.snap.gpus.first().map_or(0, |g| g.info.dedicated_total))
            } else {
                (x.gpu_shared, app.snap.gpus.first().map_or(0, |g| g.info.shared_total))
            };
            return match v {
                Some(v) if pct => of(v, total).into(),
                Some(v) => f.mem(v).into(),
                None if app.snap.gpus.is_empty() => Cell::na("na.no_gpu"),
                None => f.mem(0).into(),
            };
        }
        _ => return Cell::default(),
    };
    if app.cfg.heatmap { c.heat(heat(app, id, x)) } else { c }
}

pub fn metric_key(id: &str, x: &Totals) -> SortKey {
    match id {
        "cpu" => SortKey::num(x.cpu),
        "memory" => SortKey::num(x.memory as f64),
        "io" => SortKey::num(x.io),
        "disk" => SortKey::opt(x.disk),
        "network" => SortKey::opt(x.net),
        "gpu" => SortKey::opt(x.gpu),
        "gpu_dedicated" => SortKey::opt(x.gpu_dedicated.map(|v| v as f64)),
        "gpu_shared" => SortKey::opt(x.gpu_shared.map(|v| v as f64)),
        _ => SortKey::num(0.0),
    }
}

pub fn totals_of(p: &Proc) -> Totals {
    let mut x = Totals::default();
    x.add(p);
    x
}

/// Machine-wide figure shown above a column title, with its heat.
pub fn column_total(app: &App, id: &str) -> Option<(String, f32)> {
    let (s, f) = (&app.snap, &app.fmt);
    if s.seq == 0 {
        return None;
    }
    let max = |it: &mut dyn Iterator<Item = f32>| it.reduce(f32::max);
    let v = match id {
        "cpu" => s.cpu.total,
        "memory" => s.memory.percent(),
        // Physical disk activity; there is no matching figure for the I/O column.
        "disk" => max(&mut s.disks.iter().map(|d| d.active))?,
        "network" => max(&mut s
            .nets
            .iter()
            .filter(|n| n.link_bps > 0)
            .map(|n| (n.recv_rate.max(n.send_rate) * 800.0 / n.link_bps as f64).min(100.0) as f32))?,
        "gpu" => max(&mut s.gpus.iter().filter_map(|g| g.utilization))?,
        _ => return None,
    };
    Some((f.percent0(v), v / 100.0))
}

pub fn icon_of(icons: &mut IconCache, ctx: &egui::Context, m: &Meta) -> CellIcon {
    match &m.icon {
        Some(i) => CellIcon::Texture(icons.get(ctx, i)),
        None => CellIcon::Glyph(icon::APP),
    }
}

pub fn arch_cell(m: &Meta) -> Cell {
    // Windows hides the machine type of protected processes.
    if m.arch == process::Arch::Unknown { Cell::na("na.denied") } else { m.arch.label().into() }
}

pub fn status_cell(p: &Proc) -> Cell {
    let mut c: Cell = match p.status {
        // An ordinary running process needs no remark in this column.
        Status::Running => "".into(),
        s => t(s.key()).into(),
    };
    c.badge = match p.status {
        Status::Efficiency => Some(icon::EFFICIENCY),
        Status::Suspended => Some(icon::SUSPENDED),
        Status::NotResponding => Some(icon::WARNING),
        Status::Running => None,
    };
    c
}

/// Ends processes, asking first if parts of Windows are among them.
pub fn end_request(app: &App, keys: Vec<ProcKey>) -> Act {
    let risky: Vec<&str> = keys
        .iter()
        .filter_map(|k| app.snap.find(*k))
        // Every console program has a console host; ending it harms nothing else.
        .filter(|p| p.category == Category::Windows && !p.name.eq_ignore_ascii_case("conhost.exe"))
        .map(Proc::display_name)
        .collect();
    if risky.is_empty() || !app.cfg.confirm {
        Act::End(keys)
    } else {
        Act::Confirm {
            title: t("menu.end_task").into(),
            text: tf("confirm.end_windows", &[&risky.join(", ")]),
            yes: Box::new(Act::End(keys)),
        }
    }
}

/// Menu entry that queues an action.
pub fn item(ui: &mut egui::Ui, on: bool, text: &str, acts: &mut Vec<Act>, a: impl FnOnce() -> Act) {
    if ui.add_enabled(on, egui::Button::new(text)).clicked() {
        acts.push(a());
        ui.close();
    }
}

/// Context menu of a process. `all` contains every selected process, `value` the text of the
/// cell the menu was opened on.
pub fn process_menu(app: &App, acts: &mut Vec<Act>, ui: &mut egui::Ui, key: ProcKey, all: &[ProcKey], value: &str) {
    let Some(p) = app.snap.find(key) else {
        ui.label(t("err.gone"));
        return;
    };
    let m = &p.meta;
    let one = all.len() <= 1;
    let path = m.path.as_deref().unwrap_or_default();
    ui.set_min_width(210.0);
    if let Some(w) = &p.window {
        item(ui, true, t("menu.switch"), acts, || Act::SwitchTo(w.hwnd));
    }
    item(ui, endable(app, all), t("menu.end_task"), acts, || end_request(app, all.to_vec()));
    item(ui, endable(app, &[key]), t("menu.end_tree"), acts, || Act::EndTree(key));
    if p.name.eq_ignore_ascii_case("explorer.exe") {
        item(ui, true, t("menu.restart_explorer"), acts, || Act::Restart(key));
    } else if p.category == Category::App {
        item(ui, !path.is_empty(), t("menu.restart"), acts, || Act::Restart(key));
    }
    let eco = p.status == Status::Efficiency;
    let text = t(if eco { "menu.efficiency_off" } else { "menu.efficiency" });
    item(ui, true, text, acts, || Act::Efficiency(all.to_vec(), !eco));
    ui.separator();
    ui.menu_button(t("menu.priority"), |ui| {
        let now = Priority::from_base(p.base_priority);
        for pr in Priority::ALL {
            if ui.add(egui::Button::new(t(pr.key())).selected(pr == now)).clicked() {
                let a = Act::SetPriority(key, pr);
                acts.push(if pr == Priority::Realtime {
                    Act::Confirm {
                        title: t("menu.priority").into(),
                        text: t("confirm.realtime").into(),
                        yes: Box::new(a),
                    }
                } else {
                    a
                });
                ui.close();
            }
        }
    });
    item(ui, one, t("menu.affinity"), acts, || Act::AskAffinity(key));
    item(ui, one, t("menu.wait_chain"), acts, || Act::WaitChain(key));
    item(ui, one, t("menu.dump"), acts, || Act::Dump(key));
    ui.separator();
    item(ui, one, t("menu.inspect"), acts, || Act::Inspect(key));
    item(ui, !path.is_empty(), t("menu.reveal"), acts, || Act::Reveal(path.into()));
    item(ui, !path.is_empty(), t("menu.file_properties"), acts, || Act::FileProperties(path.into()));
    item(ui, true, t("menu.search_online"), acts, || {
        Act::SearchOnline(format!("{} {}", p.name, m.description).trim().to_owned())
    });
    if app.page != crate::config::Page::Details {
        item(ui, true, t("menu.details"), acts, || Act::GoToDetails(key));
    }
    if p.name.eq_ignore_ascii_case("svchost.exe") || app.services.iter().any(|s| s.pid == key.pid) {
        item(ui, true, t("menu.services"), acts, || Act::GoToServices(key.pid));
    }
    ui.menu_button(t("menu.copy"), |ui| {
        if !value.is_empty() {
            item(ui, true, &format!("{} ({value})", t("menu.copy_value")), acts, || Act::Copy(value.into()));
        }
        item(ui, true, t("col.name"), acts, || Act::Copy(p.name.to_string()));
        item(ui, true, t("col.pid"), acts, || Act::Copy(key.pid.to_string()));
        item(ui, !path.is_empty(), t("col.path"), acts, || Act::Copy(path.into()));
        let cl = m.command_line.as_deref().unwrap_or_default();
        item(ui, !cl.is_empty(), t("col.command_line"), acts, || Act::Copy(cl.into()));
        item(ui, true, t("menu.copy_all"), acts, || Act::Copy(summary(app, p)));
    });
    let fav = app.cfg.favorites.iter().any(|f| f.eq_ignore_ascii_case(&p.name));
    let text = t(if fav { "menu.unfavorite" } else { "menu.favorite" });
    item(ui, true, text, acts, || Act::Favorite(p.name.to_string()));
}

/// Plain text facts of a process for the clipboard.
pub fn summary(app: &App, p: &Proc) -> String {
    let f = &app.fmt;
    let na = || t("common.na").to_owned();
    let mut s = String::new();
    for (k, v) in [
        ("col.name", p.name.to_string()),
        ("col.description", p.meta.description.clone()),
        ("col.publisher", p.meta.publisher.clone()),
        ("col.pid", p.key.pid.to_string()),
        ("col.cpu", f.percent(p.cpu)),
        ("col.memory", f.mem(p.ws_private)),
        ("col.threads", p.threads.to_string()),
        ("col.handles", p.handles.to_string()),
        ("col.user", p.meta.user.as_deref().map_or_else(na, str::to_owned)),
        ("col.path", p.meta.path.as_deref().map_or_else(na, str::to_owned)),
        ("col.command_line", p.meta.command_line.clone().unwrap_or_else(na)),
    ] {
        s.push_str(&format!("{}: {v}\r\n", t(k)));
    }
    s
}

/// Rows selected for actions that must not hit critical processes.
pub fn endable(app: &App, keys: &[ProcKey]) -> bool {
    !keys.is_empty()
        && keys.iter().all(|k| {
            app.snap.find(*k).is_some_and(|p| k.pid > 4 && !p.meta.critical && !process::is_protected_name(&p.name))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorting_is_stable_and_puts_missing_values_last() {
        let v = [Some(1.0), None, Some(3.0), Some(1.0)];
        let mut i = vec![0, 1, 2, 3];
        sort_indices(&mut i, true, |i| SortKey::opt(v[i]), |i| (String::new(), i as u64));
        assert_eq!(i, [2, 0, 3, 1]);
        sort_indices(&mut i, false, |i| SortKey::text(["b", "A", "c", "B"][i]), |i| (String::new(), i as u64));
        assert_eq!(i, [1, 0, 3, 2]);
    }
}
