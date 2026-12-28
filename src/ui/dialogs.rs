//! Modal dialogs.
use crate::app::{Act, App};
use crate::core::history::Ring;
use crate::core::i18n::{t, tf};
use crate::core::model::*;
use crate::platform::windows::wait_chain::Chain;
use crate::ui::components::widgets::{facts, primary_button};
use crate::ui::theme::bold;
use crate::ui::{pages, run_as};
use egui::{Align, Id, Layout, Modal, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

pub enum Dialog {
    Confirm {
        title: String,
        text: String,
        yes: Act,
    },
    /// Three questions on the first start.
    Welcome {
        replace: bool,
        autostart: bool,
        mini: bool,
    },
    Run {
        command: String,
        admin: bool,
        focus: bool,
    },
    RunAs(Box<run_as::Form>),
    Affinity {
        key: ProcKey,
        name: String,
        mask: usize,
        system: usize,
    },
    Message {
        session: u32,
        text: String,
    },
    WaitChain {
        name: String,
        chains: Vec<Chain>,
    },
    /// Details of one process; `last` keeps the facts readable after it has ended.
    Inspect {
        key: ProcKey,
        last: Option<Box<Proc>>,
    },
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let mut dialogs = std::mem::take(&mut app.dialogs);
    let top = dialogs.len();
    let mut close_top = false;
    for (i, d) in dialogs.iter_mut().enumerate() {
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(20);
        let r = Modal::new(Id::unique(("dialog", i))).frame(frame).show(ctx, |ui| body(app, ui, d));
        if i + 1 == top {
            close_top = r.inner || r.should_close();
        }
    }
    if close_top {
        match dialogs.pop() {
            // Asked once, whatever the answer was.
            Some(Dialog::Welcome { .. }) => {
                app.cfg.first_start = false;
                app.touch_config();
            }
            Some(Dialog::RunAs(_)) => run_as::forget(ctx),
            _ => {}
        }
    }
    // Actions run after this may open further dialogs.
    dialogs.append(&mut app.dialogs);
    app.dialogs = dialogs;
}

pub fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(bold(16.0)));
    ui.add_space(6.0);
}

/// Right-aligned buttons; returns `(confirmed, cancelled)`.
pub fn buttons(app: &App, ui: &mut Ui, yes: Option<&str>, no: &str) -> (bool, bool) {
    ui.add_space(12.0);
    let mut out = (false, false);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        out.1 = ui.add(egui::Button::new(no).min_size(vec2(90.0, 28.0))).clicked();
        if let Some(y) = yes {
            out.0 = primary_button(ui, &app.pal, y).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter));
        }
    });
    out
}

/// Returns true when the dialog is finished.
fn body(app: &mut App, ui: &mut Ui, d: &mut Dialog) -> bool {
    match d {
        Dialog::Confirm { title, text, yes } => {
            ui.set_width(420.0);
            heading(ui, title);
            ui.label(&*text);
            let (y, n) = buttons(app, ui, Some(t("common.continue")), t("common.cancel"));
            if y {
                app.acts.push(yes.clone());
            }
            y || n
        }
        Dialog::Welcome { replace, autostart, mini } => {
            ui.set_width(480.0);
            heading(ui, t("welcome.title"));
            ui.label(t("welcome.text"));
            ui.add_space(8.0);
            let (on, able) = pages::settings::replacement(app);
            let weak = app.pal.weak;
            let mut ask = |able: bool, v: &mut bool, title: &str, desc: &str| {
                ui.add_enabled(able, egui::Checkbox::new(v, title));
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    ui.add(egui::Label::new(RichText::new(desc).size(12.0).color(weak)).wrap());
                });
                ui.add_space(6.0);
            };
            let mut shown = *replace || on;
            let why = if able || on { "welcome.replace_desc" } else { "integration.need_install" };
            ask(able && !on, &mut shown, t("welcome.replace"), t(why));
            *replace = shown && !on;
            ask(true, autostart, t("settings.autostart"), t("settings.autostart_desc"));
            ask(true, mini, t("welcome.mini"), t("mini.desc"));
            let (y, n) = buttons(app, ui, Some(t("welcome.done")), t("welcome.skip"));
            if y {
                if *autostart != app.autostart {
                    app.acts.push(Act::Autostart(*autostart));
                }
                if *mini != app.cfg.mini.open {
                    app.acts.push(Act::ToggleMini);
                }
                if *replace {
                    app.acts.push(pages::settings::replace_request(app));
                }
            }
            y || n
        }
        Dialog::Run { command, admin, focus } => {
            ui.set_width(460.0);
            heading(ui, t("run.title"));
            ui.label(t("run.text"));
            ui.add_space(6.0);
            let e = ui.add(egui::TextEdit::singleline(command).desired_width(f32::INFINITY));
            if std::mem::take(focus) {
                e.request_focus();
            }
            ui.add_space(4.0);
            ui.checkbox(admin, t("run.admin"));
            if app.cfg.run_as && ui.link(t("run_as.other")).clicked() {
                app.acts.push(Act::RunAsDialog(command.trim().to_owned()));
                return true;
            }
            let (y, n) = buttons(app, ui, Some(t("common.ok")), t("common.cancel"));
            let go = y && !command.trim().is_empty();
            if go {
                app.acts.push(Act::RunTask { command: command.trim().to_owned(), admin: *admin });
            }
            go || n
        }
        Dialog::RunAs(form) => run_as::show(app, ui, form),
        Dialog::Affinity { key, name, mask, system } => {
            ui.set_width(420.0);
            heading(ui, t("affinity.title"));
            ui.label(tf("affinity.text", &[name]));
            ui.add_space(6.0);
            let mut all = mask == system;
            if ui.checkbox(&mut all, t("affinity.all")).clicked() {
                *mask = if all { *system } else { 0 };
            }
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                egui::Grid::new("cpus").num_columns(4).spacing(vec2(16.0, 4.0)).show(ui, |ui| {
                    for (n, cpu) in (0..usize::BITS).filter(|c| *system >> c & 1 == 1).enumerate() {
                        let mut on = *mask >> cpu & 1 == 1;
                        if ui.checkbox(&mut on, format!("CPU {cpu}")).clicked() {
                            *mask ^= 1 << cpu;
                        }
                        if n % 4 == 3 {
                            ui.end_row();
                        }
                    }
                });
            });
            if *mask == 0 {
                ui.colored_label(app.pal.error, t("affinity.none"));
            }
            let (y, n) = buttons(app, ui, (*mask != 0).then(|| t("common.ok")), t("common.cancel"));
            if y {
                app.acts.push(Act::SetAffinity(*key, *mask));
            }
            y || n
        }
        Dialog::Message { session, text } => {
            ui.set_width(420.0);
            heading(ui, t("users.message"));
            ui.add(egui::TextEdit::multiline(text).desired_rows(4).desired_width(f32::INFINITY));
            let ready = !text.trim().is_empty();
            ui.add_space(12.0);
            let mut done = false;
            // Enter belongs to the text here, so there is no default button.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                done = ui.add(egui::Button::new(t("common.cancel")).min_size(vec2(90.0, 28.0))).clicked();
                if ui.add_enabled_ui(ready, |ui| primary_button(ui, &app.pal, t("common.send"))).inner.clicked() {
                    app.acts.push(Act::SendMessage(*session, text.clone()));
                    done = true;
                }
            });
            done
        }
        Dialog::WaitChain { name, chains } => {
            ui.set_width(520.0);
            heading(ui, t("menu.wait_chain"));
            ui.label(RichText::new(&*name).color(app.pal.weak));
            ui.add_space(6.0);
            let blocked: Vec<_> = chains.iter().filter(|c| c.nodes.len() > 1 || c.deadlock).collect();
            if blocked.is_empty() {
                ui.label(t("chain.none"));
            }
            let mut end = None;
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for c in blocked {
                    if c.deadlock {
                        ui.colored_label(app.pal.error, t("chain.deadlock"));
                    }
                    for (depth, n) in c.nodes.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.add_space(depth as f32 * 18.0);
                            let p = app.snap.by_pid(n.pid);
                            let who = p.map_or("?", |p| &p.name);
                            ui.label(tf("chain.node", &[who, &n.pid.to_string(), &n.tid.to_string()]));
                            if let Some(p) = p.filter(|p| depth > 0 && !p.meta.critical)
                                && ui.small_button(t("menu.end_task")).clicked()
                            {
                                end = Some(p.key);
                            }
                        });
                    }
                    ui.separator();
                }
            });
            if let Some(k) = end {
                app.acts.push(crate::ui::pages::end_request(app, vec![k]));
            }
            buttons(app, ui, None, t("common.close")).1 || end.is_some()
        }
        Dialog::Inspect { key, last } => inspect(app, ui, *key, last),
    }
}

fn category_one(c: Category) -> &'static str {
    match c {
        Category::App => "type.app",
        Category::Background => "type.background",
        Category::Windows => "type.windows",
    }
}

/// Small graph of the last two minutes of one process.
fn spark(app: &App, ui: &mut Ui, title: &str, r: &Ring<f32>, max: f64, color: [u8; 3], text: &dyn Fn(f32) -> String) {
    let p = &app.pal;
    ui.vertical(|ui| {
        let size = vec2(152.0, 58.0);
        ui.set_width(size.x);
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).size(12.0).color(p.weak));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let now = r.back(0).filter(|v| !v.is_nan());
                ui.label(RichText::new(now.map_or_else(|| t("common.na").into(), text)).size(12.0));
            });
        });
        let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
        let color = p.graph(color);
        ui.painter().rect_filled(rect, 0, p.content);
        let n = 120usize;
        let x = |i: usize| rect.max.x - i as f32 / (n - 1) as f32 * rect.width();
        let y = |v: f32| rect.max.y - (f64::from(v) / max.max(1e-9)).clamp(0.0, 1.0) as f32 * (rect.height() - 2.0);
        let pts: Vec<_> = (0..n)
            .map_while(|i| r.back(i).map(|v| (i, v)))
            .filter(|v| !v.1.is_nan())
            .map(|(i, v)| pos2(x(i), y(v)))
            .collect();
        ui.painter().line(pts, Stroke::new(1.2, color));
        ui.painter().rect_stroke(rect, 0, Stroke::new(1.0, p.border), StrokeKind::Inside);
        if let Some(pos) = resp.hover_pos() {
            let i = ((rect.max.x - pos.x) / rect.width() * (n - 1) as f32).round() as usize;
            if let Some(v) = r.back(i).filter(|v| !v.is_nan()) {
                resp.on_hover_text_at_pointer(text(v));
            }
        }
    });
}

fn inspect(app: &mut App, ui: &mut Ui, key: ProcKey, last: &mut Option<Box<Proc>>) -> bool {
    ui.set_width(660.0);
    let alive = app.snap.find(key).cloned();
    if let Some(p) = &alive {
        *last = Some(Box::new(p.clone()));
    }
    let Some(p) = last.as_deref().cloned() else {
        ui.label(t("err.gone"));
        return buttons(app, ui, None, t("common.close")).1;
    };
    let (f, m, pal) = (app.fmt, p.meta.clone(), app.pal);
    ui.horizontal(|ui| {
        if let Some(i) = &m.icon {
            let id = app.icons.get(ui.ctx(), i);
            ui.image((id, vec2(32.0, 32.0)));
        }
        ui.vertical(|ui| {
            ui.label(RichText::new(p.display_name()).font(bold(16.0)));
            ui.label(RichText::new(format!("{} · PID {}", p.name, p.key.pid)).color(pal.weak));
        });
        if alive.is_none() {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.colored_label(pal.error, t("inspect.ended")));
        }
    });
    ui.add_space(8.0);
    if let Some(tr) = app.tracker.tracks.get(&key) {
        let peak =
            |r: &Ring<f32>| (0..r.len()).filter_map(|i| r.back(i)).filter(|v| !v.is_nan()).fold(0.0f32, f32::max);
        let c = &app.cfg.graph_colors;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let cpu_max = f64::from(peak(&tr.cpu)).max(5.0) * 1.1;
            spark(app, ui, t("col.cpu"), &tr.cpu, cpu_max, c.cpu, &|v| f.percent(v));
            let mem = f64::from(peak(&tr.memory)) * 1.2;
            spark(app, ui, t("col.memory"), &tr.memory, mem, c.memory, &|v| f.mem(v as u64));
            spark(app, ui, t("col.io"), &tr.io, f64::from(peak(&tr.io)).max(1e5) * 1.1, c.disk, &|v| f.rate(v.into()));
            spark(app, ui, t("col.gpu"), &tr.gpu, f64::from(peak(&tr.gpu)).max(5.0) * 1.1, c.gpu, &|v| f.percent(v));
        });
        ui.add_space(10.0);
    }
    let denied = Some(t("na.denied"));
    let opt = |v: Option<String>| v.unwrap_or_else(|| t("common.na").into());
    let started = p.key.create_time != 0;
    let left = [
        (t("col.status"), t(p.status.key()).to_owned(), None),
        (t("col.type"), t(category_one(p.category)).to_owned(), None),
        (t("col.user"), opt(m.user.as_deref().map(str::to_owned)), m.user.as_ref().map_or(denied, |_| None)),
        (t("col.elevated"), opt(m.elevated.map(|e| t(if e { "common.yes" } else { "common.no" }).into())), None),
        (t("col.arch"), m.arch.label().to_owned(), None),
        (t("col.session"), p.session.to_string(), None),
        (
            t("col.priority"),
            t(crate::platform::windows::process::Priority::from_base(p.base_priority).key()).into(),
            None,
        ),
        (
            t("col.start"),
            if started { crate::platform::windows::format_filetime(p.key.create_time) } else { opt(None) },
            None,
        ),
        (t("col.cpu_time"), f.cpu_time(p.cpu_time), None),
        (
            t("col.ppid"),
            match app.snap.by_pid(p.parent).filter(|x| x.key.create_time <= p.key.create_time) {
                Some(x) => format!("{} ({})", x.name, p.parent),
                None => p.parent.to_string(),
            },
            None,
        ),
    ];
    let right = [
        (t("col.ws_private"), f.mem(p.ws_private), None),
        (t("col.ws"), f.mem(p.ws), None),
        (t("col.peak_ws"), f.mem(p.peak_ws), None),
        (t("col.commit"), f.mem(p.commit), None),
        (t("col.threads"), f.int(p.threads.into()), None),
        (t("col.handles"), f.int(p.handles.into()), None),
        (t("col.io_read"), f.bytes(p.io_read), None),
        (t("col.io_write"), f.bytes(p.io_write), None),
        (t("col.gpu_dedicated"), f.opt(p.gpu_dedicated, |f, v| f.mem(v)), None),
        (t("col.publisher"), if m.publisher.is_empty() { opt(None) } else { m.publisher.clone() }, None),
    ];
    ui.horizontal_top(|ui| {
        ui.allocate_ui(vec2(320.0, 0.0), |ui| {
            ui.set_width(320.0);
            facts(ui, &pal, "inspect-l", &left);
        });
        facts(ui, &pal, "inspect-r", &right);
    });
    ui.add_space(6.0);
    for (k, v) in [("col.path", m.path.as_deref()), ("col.command_line", m.command_line.as_deref())] {
        ui.label(RichText::new(t(k)).size(12.0).color(pal.weak));
        let mut text = v.unwrap_or(t("na.denied"));
        ui.add(egui::TextEdit::multiline(&mut text).desired_rows(1).desired_width(f32::INFINITY));
    }
    ui.add_space(12.0);
    let mut close = false;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        close = primary_button(ui, &pal, t("common.close")).clicked();
        if ui.button(t("menu.copy_all")).clicked() {
            app.acts.push(Act::Copy(crate::ui::pages::summary(app, &p)));
        }
        if let Some(path) = &m.path {
            if ui.button(t("menu.file_properties")).clicked() {
                app.acts.push(Act::FileProperties(path.to_string()));
            }
            if ui.button(t("menu.reveal")).clicked() {
                app.acts.push(Act::Reveal(path.to_string()));
            }
        }
        if alive.is_some()
            && crate::ui::pages::endable(app, &[key])
            && ui.button(RichText::new(t("menu.end_task")).color(pal.error)).clicked()
        {
            app.acts.push(crate::ui::pages::end_request(app, vec![key]));
        }
    });
    close
}
