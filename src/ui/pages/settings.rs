//! Settings and resource alerts.
use crate::app::{Act, App, ShellCommand, parse_shortcut};
use crate::config::*;
use crate::core::format::{Fmt, MemUnit, SpeedUnit, TempUnit};
use crate::core::i18n::{t, tf};
use crate::core::model::Snapshot;
use crate::integration::{taskmgr, updates};
use crate::platform::windows::disk::volume_space;
use crate::ui::components::widgets::{
    combo, filtered, nav_bar, nav_text, no_results, primary_button, searching, setting, toggle,
};
use egui::{Rect, RichText, Ui, pos2, vec2};
use std::time::{Duration, Instant};

fn switch(
    app: &mut App,
    ui: &mut Ui,
    title: &'static str,
    desc: &'static str,
    f: fn(&mut Config) -> &mut bool,
) -> bool {
    let p = app.pal;
    let d = if desc.is_empty() { "" } else { t(desc) };
    let changed = setting(ui, &p, t(title), d, |ui| toggle(ui, &p, f(&mut app.cfg)));
    if changed {
        app.touch_config();
        app.update_demand();
    }
    changed
}

/// Combo box row; returns true on change.
fn choose<T: PartialEq + Copy>(
    app: &mut App,
    ui: &mut Ui,
    title: &'static str,
    desc: &str,
    f: fn(&mut Config) -> &mut T,
    all: &[T],
    label: impl Fn(T) -> String,
) -> bool {
    let p = app.pal;
    let changed = setting(ui, &p, t(title), desc, |ui| combo(ui, title, f(&mut app.cfg), all, label));
    if changed {
        app.touch_config();
        app.update_demand();
    }
    changed
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Section {
    #[default]
    Appearance,
    Replacement,
    Monitoring,
    Window,
    Gaming,
    Mini,
    Alerts,
    Shortcuts,
    Updates,
    Experimental,
    About,
}

impl Section {
    pub const ALL: [Self; 11] = [
        Self::Appearance,
        Self::Replacement,
        Self::Monitoring,
        Self::Window,
        Self::Gaming,
        Self::Mini,
        Self::Alerts,
        Self::Shortcuts,
        Self::Updates,
        Self::Experimental,
        Self::About,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Appearance => t("settings.appearance"),
            Self::Replacement => t("integration.title"),
            Self::Monitoring => t("settings.monitoring"),
            Self::Window => t("settings.window"),
            Self::Gaming => t("settings.gaming_section"),
            Self::Mini => t("mini.title"),
            Self::Alerts => t("settings.alerts"),
            Self::Shortcuts => t("settings.shortcuts"),
            Self::Updates => t("settings.updates"),
            Self::Experimental => t("settings.experimental"),
            Self::About => t("settings.about"),
        }
    }

    fn show(self, app: &mut App, ui: &mut Ui) {
        match self {
            Self::Appearance => appearance(app, ui),
            Self::Replacement => integration(app, ui),
            Self::Monitoring => monitoring(app, ui),
            Self::Window => windowing(app, ui),
            Self::Gaming => gaming(app, ui),
            Self::Mini => mini(app, ui),
            Self::Alerts => alerts(app, ui),
            Self::Shortcuts => shortcuts(app, ui),
            Self::Updates => release_channel(app, ui),
            Self::Experimental => experimental(app, ui),
            Self::About => about(app, ui),
        }
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    app.header(ui, t("page.settings"), |_, _| {});
    let query = app.search.trim().to_lowercase();
    if !query.is_empty() {
        results(app, ui, &query);
        return;
    }
    let area = ui.available_rect_before_wrap();
    // Next to a list of sections there must be room for the settings themselves.
    if area.width() < 700.0 {
        combo(ui, "settings-section", &mut app.settings_section, &Section::ALL, |s| s.title().into());
        ui.add_space(6.0);
        scroll(ui, app.settings_section, |ui| app.settings_section.show(app, ui));
        return;
    }
    let left = Rect::from_min_size(area.min, vec2(190.0, area.height()));
    let right = Rect::from_min_max(pos2(left.max.x + 20.0, area.min.y), area.max);
    ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| {
        egui::ScrollArea::vertical().id_salt("sections").auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let p = app.pal;
            let mut entries = Vec::new();
            for s in Section::ALL {
                let r = nav_text(ui, &p, s.title(), app.settings_section == s);
                entries.push(r.rect);
                if r.clicked() {
                    app.settings_section = s;
                }
            }
            nav_bar(ui, &p, app.settings_section as usize, &entries);
        });
    });
    ui.scope_builder(egui::UiBuilder::new().max_rect(right), |ui| {
        scroll(ui, app.settings_section, |ui| app.settings_section.show(app, ui));
    });
}

/// Every section keeps its own scroll position.
fn scroll(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical().id_salt(id).auto_shrink(false).show(ui, |ui| {
        ui.set_width((ui.available_width() - 12.0).min(900.0));
        ui.spacing_mut().item_spacing.y = 6.0;
        add(ui);
        ui.add_space(16.0);
    });
}

/// All settings whose name or description contains the search.
fn results(app: &mut App, ui: &mut Ui, query: &str) {
    let area = ui.available_rect_before_wrap();
    let mut found = 0;
    scroll(ui, "results", |ui| {
        for s in Section::ALL {
            // The name of a section stands for everything in it.
            let q = if s.title().to_lowercase().contains(query) { String::new() } else { query.to_owned() };
            found += filtered(ui, s.title(), q, |ui| s.show(app, ui));
        }
    });
    if found == 0 && no_results(ui, &app.pal, area, query) {
        app.search.clear();
    }
}

/// Whether RustTaskManager replaces Task Manager, and whether this copy could.
pub fn replacement(app: &App) -> (bool, bool) {
    let exe = std::env::current_exe().unwrap_or_default();
    let on = matches!(app.integration, taskmgr::Status::On { .. } | taskmgr::Status::Broken { .. });
    (on, taskmgr::is_protected_location(&exe))
}

/// The confirmation that comes before the replacement is turned on.
pub fn replace_request(app: &App) -> Act {
    let exe = std::env::current_exe().unwrap_or_default();
    let (text, other) = match &app.integration {
        taskmgr::Status::Other { command } => {
            (tf("integration.confirm_other", &[&tf("integration.other", &[command])]), true)
        }
        _ => (tf("integration.confirm", &[&exe.to_string_lossy()]), false),
    };
    Act::Confirm {
        title: t("integration.use").into(),
        text,
        yes: Box::new(Act::Integration { on: true, replace_other: other }),
    }
}

fn appearance(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    if choose(app, ui, "settings.theme", "", |c| &mut c.theme, Theme::ALL, |v| t(v.key()).into()) {
        app.shell.push(ShellCommand::ApplyTheme);
    }
    if choose(app, ui, "settings.language", "", |c| &mut c.language, LangChoice::ALL, |v| t(v.key()).into()) {
        app.shell.push(ShellCommand::ApplyWindowOptions);
    }
    switch(app, ui, "settings.animations", "settings.animations_desc", |c| &mut c.animations);
    let changed = setting(ui, &p, t("settings.accent"), t("settings.accent_desc"), |ui| {
        let mut own = app.cfg.accent.is_some();
        let mut changed = toggle(ui, &p, &mut own);
        if changed {
            app.cfg.accent = own.then_some([p.accent.r(), p.accent.g(), p.accent.b()]);
        }
        if let Some(c) = &mut app.cfg.accent {
            changed |= ui.color_edit_button_srgb(c).changed();
        }
        changed
    });
    if changed {
        app.touch_config();
        app.shell.push(ShellCommand::ApplyTheme);
    }
    let changed = setting(ui, &p, t("settings.graph_colors"), "", |ui| {
        let c = &mut app.cfg.graph_colors;
        let mut changed = false;
        for (k, v) in [
            ("col.gpu", &mut c.gpu),
            ("col.network", &mut c.network),
            ("col.disk", &mut c.disk),
            ("col.memory", &mut c.memory),
            ("col.cpu", &mut c.cpu),
        ] {
            changed |= ui.color_edit_button_srgb(v).on_hover_text(t(k)).changed();
        }
        if ui.button(t("common.default")).clicked() {
            *c = GraphColors::default();
            changed = true;
        }
        changed
    });
    if changed {
        app.touch_config();
    }
    choose(app, ui, "settings.start_page", "", |c| &mut c.start_page, Page::ALL, |v| t(v.key()).into());
}

fn monitoring(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let mut picked = None;
    setting(ui, &p, t("settings.speed"), t("settings.speed_desc"), |ui| {
        let mut custom = app.cfg.interval_ms;
        if let Some(ms) = &mut custom
            && ui.add(egui::DragValue::new(ms).range(250..=60_000).speed(50.0).suffix(" ms")).changed()
        {
            picked = Some((app.cfg.speed, custom));
        }
        let text = match app.cfg.interval_ms {
            Some(_) => t("speed.custom"),
            None => t(app.cfg.speed.key()),
        };
        egui::ComboBox::from_id_salt("speed").width(150.0).selected_text(text).show_ui(ui, |ui| {
            for s in Speed::ALL {
                let on = app.cfg.interval_ms.is_none() && app.cfg.speed == *s;
                if ui.selectable_label(on, t(s.key())).clicked() {
                    picked = Some((*s, None));
                }
            }
            if ui.selectable_label(app.cfg.interval_ms.is_some(), t("speed.custom")).clicked() {
                picked = Some((app.cfg.speed, Some(app.cfg.speed.millis())));
            }
        });
    });
    if let Some((s, ms)) = picked {
        (app.cfg.speed, app.cfg.interval_ms) = (s, ms);
        app.touch_config();
        app.update_demand();
    }
    let label = super::performance::window_text;
    choose(app, ui, "settings.graph_length", "", |c| &mut c.history_seconds, &HISTORY_CHOICES, label);
    let temp = |v| if v == TempUnit::Celsius { "°C".to_owned() } else { "°F".to_owned() };
    choose(app, ui, "settings.temp_unit", "", |c| &mut c.temp_unit, &[TempUnit::Celsius, TempUnit::Fahrenheit], temp);
    let net = |v| t(if v == SpeedUnit::Bits { "unit.bits" } else { "unit.bytes" }).to_owned();
    choose(app, ui, "settings.net_unit", "", |c| &mut c.speed_unit, &[SpeedUnit::Bits, SpeedUnit::Bytes], net);
    let mem = |v| match v {
        MemUnit::Auto => t("unit.auto").to_owned(),
        MemUnit::Mb => "MB".to_owned(),
        MemUnit::Gb => "GB".to_owned(),
    };
    choose(app, ui, "settings.mem_unit", "", |c| &mut c.mem_unit, &[MemUnit::Auto, MemUnit::Mb, MemUnit::Gb], mem);
    switch(app, ui, "settings.percent", "settings.percent_desc", |c| &mut c.percent_values);
    switch(app, ui, "settings.heatmap", "", |c| &mut c.heatmap);
    switch(app, ui, "settings.highlight", "settings.highlight_desc", |c| &mut c.highlight);
    switch(app, ui, "settings.sensors", "settings.sensors_desc", |c| &mut c.sensors);
    switch(app, ui, "settings.record_history", "settings.record_history_desc", |c| &mut c.record_history);
}

fn windowing(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let mut changed = switch(app, ui, "settings.on_top", "", |c| &mut c.always_on_top);
    changed |= switch(app, ui, "settings.min_tray", "", |c| &mut c.minimize_to_tray);
    changed |= switch(app, ui, "settings.close_tray", "", |c| &mut c.close_to_tray);
    let mut on = app.autostart;
    if setting(ui, &p, t("settings.autostart"), t("settings.autostart_desc"), |ui| toggle(ui, &p, &mut on)) {
        app.acts.push(Act::Autostart(on));
    }
    switch(app, ui, "settings.start_min", "settings.start_min_desc", |c| &mut c.start_minimized);
    switch(app, ui, "settings.always_admin", "settings.always_admin_desc", |c| &mut c.always_admin);
    switch(app, ui, "settings.confirm", "settings.confirm_desc", |c| &mut c.confirm);
    if changed {
        app.shell.push(ShellCommand::ApplyWindowOptions);
    }
}

fn gaming(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    switch(app, ui, "settings.gaming", "settings.gaming_desc", |c| &mut c.gaming);
    let changed = setting(ui, &p, t("settings.gaming_interval"), "", |ui| {
        ui.add(egui::Slider::new(&mut app.cfg.gaming_interval_ms, 1000..=10_000).step_by(500.0).suffix(" ms")).changed()
    });
    if changed {
        app.touch_config();
        app.update_demand();
    }
}

fn mini(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let mut open = app.cfg.mini.open;
    if setting(ui, &p, t("mini.toggle"), t("mini.desc"), |ui| toggle(ui, &p, &mut open)) {
        app.acts.push(Act::ToggleMini);
    }
    let mut changed = switch(app, ui, "settings.on_top", "", |c| &mut c.mini.on_top);
    changed |= switch(app, ui, "mini.graphs", "", |c| &mut c.mini.graphs);
    changed |= setting(ui, &p, t("mini.opacity"), "", |ui| {
        let s = egui::Slider::new(&mut app.cfg.mini.opacity, 0.2..=1.0);
        ui.add(s.custom_formatter(|v, _| format!("{:.0} %", v * 100.0))).changed()
    });
    changed |= setting(ui, &p, t("mini.metrics"), "", |ui| {
        let mut changed = false;
        ui.menu_button(tf("mini.selected", &[&app.cfg.mini.metrics.len().to_string()]), |ui| {
            for m in MiniMetric::ALL {
                let list = &mut app.cfg.mini.metrics;
                let mut on = list.contains(m);
                if ui.checkbox(&mut on, t(m.key())).clicked() {
                    changed = true;
                    if on {
                        list.push(*m);
                        list.sort_by_key(|x| *x as u8);
                    } else if list.len() > 1 {
                        list.retain(|x| x != m);
                    }
                }
            }
        });
        changed
    });
    if changed {
        app.touch_config();
        app.shell.push(ShellCommand::ApplyWindowOptions);
    }
}

fn alerts(app: &mut App, ui: &mut Ui) {
    if !searching(ui) {
        ui.label(RichText::new(t("settings.alerts_desc")).size(12.0).color(app.pal.weak));
    }
    let p = app.pal;
    let mut changed = false;
    type Pick = fn(&mut Alerts) -> &mut Alert;
    let rules: [(&str, Pick, std::ops::RangeInclusive<f32>, &str); 6] = [
        ("alert.cpu", |a| &mut a.cpu, 10.0..=100.0, " %"),
        ("alert.memory", |a| &mut a.memory, 10.0..=100.0, " %"),
        ("alert.gpu", |a| &mut a.gpu, 10.0..=100.0, " %"),
        ("alert.temperature", |a| &mut a.temperature, 40.0..=110.0, " °C"),
        ("alert.disk", |a| &mut a.disk_space, 1.0..=50.0, " %"),
        ("alert.process", |a| &mut a.process_cpu, 5.0..=100.0, " %"),
    ];
    for (key, pick, range, unit) in rules {
        let title = match key {
            "alert.cpu" => t("alert.cpu"),
            "alert.memory" => t("alert.memory"),
            "alert.gpu" => t("alert.gpu"),
            "alert.temperature" => t("alert.temperature"),
            "alert.disk" => t("alert.disk"),
            _ => t("alert.process"),
        };
        changed |= setting(ui, &p, title, "", |ui| {
            let a = pick(&mut app.cfg.alerts);
            let c = toggle(ui, &p, &mut a.enabled);
            let s = egui::Slider::new(&mut a.limit, range).step_by(1.0).suffix(unit);
            c | ui.add_enabled(a.enabled, s).changed()
        });
    }
    changed |= setting(ui, &p, t("alert.hold"), t("alert.hold_desc"), |ui| {
        ui.add(egui::Slider::new(&mut app.cfg.alerts.hold_seconds, 5..=300).suffix(" s")).changed()
    });
    if changed {
        app.touch_config();
        app.update_demand();
        app.shell.push(ShellCommand::ApplyWindowOptions);
    }
}

fn shortcuts(app: &mut App, ui: &mut Ui) {
    if !searching(ui) {
        ui.label(RichText::new(t("settings.shortcuts_desc")).size(12.0).color(app.pal.weak));
    }
    let p = app.pal;
    let mut changed = false;
    let s = &mut app.cfg.shortcuts;
    for (title, v) in [
        (t("shortcut.search"), &mut s.search),
        (t("tool.run"), &mut s.run_task),
        (t("tool.refresh"), &mut s.refresh),
        (t("tool.pause"), &mut s.pause),
        (t("mini.toggle"), &mut s.mini),
    ] {
        changed |= setting(ui, &p, title, "", |ui| {
            let ok = parse_shortcut(v).is_some();
            let e = egui::TextEdit::singleline(v).desired_width(140.0).text_color(if ok { p.text } else { p.error });
            let r = ui.add(e);
            if !ok {
                ui.colored_label(p.error, t("shortcut.invalid"));
            }
            r.changed()
        });
    }
    if changed {
        app.touch_config();
    }
}

fn integration(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let (on, installed) = replacement(app);
    use taskmgr::Status;
    let status = app.integration.clone();
    let (text, bad) = match &status {
        Status::Off => (t("integration.off").to_owned(), false),
        Status::On { exe } => (tf("integration.on", &[exe]), false),
        Status::Broken { exe } => (tf("integration.broken", &[exe]), true),
        Status::Other { command } => (tf("integration.other", &[command]), true),
    };
    setting(ui, &p, t("integration.use"), t("integration.desc"), |ui| {
        if on {
            if ui.button(t("integration.restore")).clicked() {
                app.acts.push(Act::Integration { on: false, replace_other: false });
            }
        } else {
            let r = ui.add_enabled_ui(installed, |ui| primary_button(ui, &p, t("integration.enable"))).inner;
            if r.on_disabled_hover_text(t("integration.need_install")).clicked() {
                app.acts.push(replace_request(app));
            }
        }
    });
    if !searching(ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(t("integration.status")).size(12.5).color(p.weak));
            ui.label(RichText::new(&text).size(12.5).color(if bad { p.error } else { p.text }));
        });
        if !installed && !on {
            ui.label(RichText::new(t("integration.need_install")).size(12.0).color(p.weak));
        }
    }
    setting(ui, &p, t("settings.original"), t("settings.original_desc"), |ui| {
        if ui.button(t("common.open")).clicked() {
            app.acts.push(Act::OriginalTaskManager);
        }
    });
}

fn release_channel(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let label = |c: Channel| t(c.key()).to_owned();
    if choose(app, ui, "settings.channel", t("settings.channel_desc"), |c| &mut c.channel, Channel::ALL, label) {
        app.update = None;
    }
    let installed = app.installed;
    let text = match &app.update {
        _ if app.checking_update => t("update.checking").to_owned(),
        None => tf("update.version", &[updates::VERSION]),
        Some(updates::Outcome::UpToDate) => tf("update.current", &[updates::VERSION]),
        Some(updates::Outcome::Available { version, .. }) => match app.updating.as_ref().map(|u| u.percent()) {
            Some(Some(p)) => tf("update.downloading", &[&p.to_string()]),
            Some(None) => t("update.confirm").to_owned(),
            None if installed => tf("update.available", &[version]),
            None => format!("{} {}", tf("update.available", &[version]), t("update.manual")),
        },
        Some(updates::Outcome::NoReleases) => t("update.none").to_owned(),
        Some(updates::Outcome::Failed(e)) => tf("update.failed", &[e]),
    };
    let busy = app.checking_update || app.updating.is_some();
    setting(ui, &p, t("update.title"), &text, |ui| {
        if let Some(updates::Outcome::Available { url, setup, .. }) = &app.update {
            if installed && setup.is_some() {
                let r = ui.add_enabled_ui(!busy, |ui| primary_button(ui, &p, t("update.install"))).inner;
                if r.on_hover_text(t("update.install_tip")).clicked() {
                    app.acts.push(Act::InstallUpdate);
                }
            }
            if ui.button(t("update.open")).clicked() {
                app.acts.push(Act::OpenUrl(url.clone()));
            }
        } else if ui.add_enabled(!busy, egui::Button::new(t("update.check"))).clicked() {
            app.acts.push(Act::CheckUpdates);
        }
    });
    switch(app, ui, "update.auto", "update.auto_desc", |c| &mut c.auto_update_check);
}

fn experimental(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    switch(app, ui, "settings.run_as", "settings.run_as_desc", |c| &mut c.run_as);
    if app.cfg.run_as {
        setting(ui, &p, t("run_as.title"), t("settings.run_as_where"), |ui| {
            if ui.button(t("run_as.open")).clicked() {
                app.acts.push(Act::RunAsDialog(String::new()));
            }
        });
    }
}

fn about(app: &mut App, ui: &mut Ui) {
    let p = app.pal;
    let dir = app.paths.dir.to_string_lossy().into_owned();
    setting(ui, &p, t("settings.data"), &dir, |ui| {
        if ui.button(t("common.open")).clicked() {
            app.acts.push(Act::Reveal(app.paths.config().to_string_lossy().into_owned()));
        }
    });
    setting(ui, &p, t("settings.reset"), t("settings.reset_desc"), |ui| {
        if ui.button(t("settings.reset")).clicked() {
            app.acts.push(Act::Confirm {
                title: t("settings.reset").into(),
                text: t("confirm.reset").into(),
                yes: Box::new(Act::ResetSettings),
            });
        }
    });
    setting(ui, &p, &format!("{} {}", t("app.name"), updates::VERSION), t("settings.license"), |ui| {
        if ui.button(t("settings.source")).clicked() {
            app.acts.push(Act::OpenUrl(format!("https://github.com/{}", updates::repository())));
        }
    });
}

/// Remembers how long each alert condition has held.
#[derive(Default)]
pub struct AlertState {
    since: [Option<Instant>; 6],
    fired: [bool; 6],
    disk_checked: Option<Instant>,
    /// Drive with the least free space in percent.
    low_disk: Option<(String, f32)>,
}

impl AlertState {
    /// Returns a notification when a condition has held long enough. It fires once and is
    /// armed again after the value has dropped.
    pub fn check(&mut self, a: &Alerts, s: &Snapshot, f: &Fmt) -> Option<(String, String)> {
        if !a.any() {
            *self = Self::default();
            return None;
        }
        if a.disk_space.enabled && self.disk_checked.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
            self.disk_checked = Some(Instant::now());
            let all = s.disks.iter().flat_map(|d| &d.info.letters).filter_map(|l| {
                volume_space(l)
                    .filter(|v| v.1 > 0)
                    .map(|(free, total)| (l.clone(), (free as f64 / total as f64 * 100.0) as f32))
            });
            self.low_disk = all.min_by(|a, b| a.1.total_cmp(&b.1));
        }
        self.evaluate(a, s, f, Instant::now())
    }

    fn evaluate(&mut self, a: &Alerts, s: &Snapshot, f: &Fmt, now: Instant) -> Option<(String, String)> {
        let gpu = s.gpus.iter().filter_map(|g| g.utilization).reduce(f32::max);
        let temp = s.gpus.iter().filter_map(|g| g.temperature()).reduce(f32::max);
        let top = s.procs.iter().filter(|p| p.key.pid != 0).max_by(|a, b| a.cpu.total_cmp(&b.cpu));
        let above = |r: &Alert, v: Option<f32>| r.enabled && v.is_some_and(|v| v >= r.limit);
        let hit = [
            above(&a.cpu, Some(s.cpu.total)),
            above(&a.memory, Some(s.memory.percent())),
            above(&a.gpu, gpu),
            above(&a.temperature, temp),
            a.disk_space.enabled && self.low_disk.as_ref().is_some_and(|d| d.1 <= a.disk_space.limit),
            above(&a.process_cpu, top.map(|p| p.cpu)),
        ];
        let hold = Duration::from_secs(a.hold_seconds.into());
        let mut out = None;
        for (i, hit) in hit.into_iter().enumerate() {
            if !hit {
                (self.since[i], self.fired[i]) = (None, false);
                continue;
            }
            let since = *self.since[i].get_or_insert(now);
            if self.fired[i] || out.is_some() || now.duration_since(since) < hold {
                continue;
            }
            self.fired[i] = true;
            let pct = |v: f32| f.percent0(v);
            let text = match i {
                0 => tf("alert.msg_cpu", &[&pct(s.cpu.total)]),
                1 => tf("alert.msg_memory", &[&pct(s.memory.percent())]),
                2 => tf("alert.msg_gpu", &[&pct(gpu.unwrap_or_default())]),
                3 => tf("alert.msg_temperature", &[&f.temp(temp.unwrap_or_default())]),
                4 => {
                    let (l, v) = self.low_disk.clone().unwrap_or_default();
                    tf("alert.msg_disk", &[&l, &f.percent(v)])
                }
                _ => {
                    let (n, v) = top.map_or(("", 0.0), |p| (p.display_name(), p.cpu));
                    tf("alert.msg_process", &[n, &pct(v)])
                }
            };
            out = Some((t("alert.title").to_owned(), text));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::model::CpuSample;

    #[test]
    fn alerts_wait_fire_once_and_rearm() {
        let mut a = Alerts { hold_seconds: 10, ..Default::default() };
        a.cpu = Alert { enabled: true, limit: 90.0 };
        let snap = |total| Snapshot { cpu: CpuSample { total, ..Default::default() }, ..Default::default() };
        let (high, low, f) = (snap(95.0), snap(20.0), Config::default().fmt());
        let mut st = AlertState::default();
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        assert!(st.evaluate(&a, &high, &f, at(0)).is_none());
        assert!(st.evaluate(&a, &high, &f, at(9)).is_none());
        assert!(st.evaluate(&a, &high, &f, at(10)).is_some());
        assert!(st.evaluate(&a, &high, &f, at(20)).is_none(), "only once");
        assert!(st.evaluate(&a, &low, &f, at(21)).is_none());
        assert!(st.evaluate(&a, &high, &f, at(22)).is_none());
        assert!(st.evaluate(&a, &high, &f, at(33)).is_some(), "armed again");
    }
}
