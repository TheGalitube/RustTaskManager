//! Application state and the frame: sidebar, search, page header and dialogs.
use crate::collectors::worker::{Demand, Shared, Worker};
use crate::config::{self, Config, Page, Paths};
use crate::core::{export, format::Fmt, i18n, i18n::t, i18n::tf, model::*};
use crate::history::AppHistory;
use crate::integration::{autostart, elevated::Action, run_as, startup, taskmgr, updates};
use crate::platform::windows::process::{self, Priority};
use crate::platform::windows::{WinError, icons::IconPixels, scm, shell, window, wts};
use crate::services::{Done, Jobs};
use crate::ui::components::{selection::Selection, widgets};
use crate::ui::dialogs::Dialog;
use crate::ui::pages;
use crate::ui::theme::{self, Palette, icon};
use crate::ui::titlebar;
use egui::{Align, Color32, Layout, Ui, vec2};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Requests a page makes; carried out after the page has been drawn.
#[derive(Clone, Debug)]
pub enum Act {
    End(Vec<ProcKey>),
    EndTree(ProcKey),
    Restart(ProcKey),
    SwitchTo(isize),
    Reveal(String),
    FileProperties(String),
    Inspect(ProcKey),
    Copy(String),
    SearchOnline(String),
    GoToDetails(ProcKey),
    GoToProcess(u32),
    GoToServices(u32),
    SetPriority(ProcKey, Priority),
    AskAffinity(ProcKey),
    SetAffinity(ProcKey, usize),
    Efficiency(Vec<ProcKey>, bool),
    WaitChain(ProcKey),
    Dump(ProcKey),
    Favorite(String),
    RunDialog,
    RunTask { command: String, admin: bool },
    RunAsDialog(String),
    RunAs(Box<run_as::Input>),
    BrowseProgram,
    Service(Action, String),
    Startup { id: String, name: String, enable: bool },
    Session(Action, String),
    MessageDialog(u32),
    SendMessage(u32, String),
    Confirm { title: String, text: String, yes: Box<Act> },
    Integration { on: bool, replace_other: bool },
    OriginalTaskManager,
    RestartElevated,
    Autostart(bool),
    ResetHistory,
    ResetSettings,
    CheckUpdates,
    InstallUpdate,
    OpenUrl(String),
    Export { json: bool },
    ToggleMini,
}

/// Requests to the window layer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ShellCommand {
    Quit,
    ApplyTheme,
    ApplyWindowOptions,
}

/// Last seconds of one process, for the details window.
pub struct ProcTrack {
    pub cpu: crate::core::history::Ring<f32>,
    pub memory: crate::core::history::Ring<f32>,
    pub io: crate::core::history::Ring<f32>,
    pub gpu: crate::core::history::Ring<f32>,
}

/// Samples kept per process; about 1.3 MB for 700 processes.
const TRACK: usize = 120;
const FRESH: Duration = Duration::from_secs(3);
const GHOST: Duration = Duration::from_millis(1800);

/// Notices starting and ending processes between snapshots.
#[derive(Default)]
pub struct Tracker {
    last_seq: u64,
    primed: bool,
    pub fresh: HashMap<ProcKey, Instant>,
    ghosts: Vec<(Proc, Instant)>,
    pub ghost_keys: HashSet<ProcKey>,
    pub tracks: HashMap<ProcKey, ProcTrack>,
}

impl Tracker {
    /// Returns the list to display: the snapshot plus recently ended processes.
    fn update(&mut self, old: &Snapshot, new: &Snapshot, highlight: bool) -> Arc<Vec<Proc>> {
        if new.seq == self.last_seq {
            return new.procs.clone();
        }
        self.last_seq = new.seq;
        let now = Instant::now();
        let mut seen = HashSet::with_capacity(new.procs.len());
        for p in new.procs.iter() {
            seen.insert(p.key);
            let t = self.tracks.entry(p.key).or_insert_with(|| {
                if self.primed {
                    self.fresh.insert(p.key, now);
                }
                let r = || crate::core::history::Ring::new(TRACK);
                ProcTrack { cpu: r(), memory: r(), io: r(), gpu: r() }
            });
            t.cpu.push(p.cpu);
            t.memory.push(p.ws_private as f32);
            t.io.push(p.io_rate as f32);
            t.gpu.push(p.gpu.unwrap_or(f32::NAN));
        }
        self.tracks.retain(|k, _| seen.contains(k));
        self.fresh.retain(|k, at| seen.contains(k) && now - *at < FRESH);
        self.ghosts.retain(|(_, at)| now - *at < GHOST);
        if self.primed && highlight {
            for p in old.procs.iter().filter(|p| !seen.contains(&p.key)) {
                let mut g = p.clone();
                (g.cpu, g.io_rate, g.ws_private) = (0.0, 0.0, 0);
                self.ghosts.push((g, now));
            }
        }
        self.primed = true;
        self.ghost_keys = self.ghosts.iter().map(|(p, _)| p.key).collect();
        if self.ghosts.is_empty() {
            return new.procs.clone();
        }
        let mut v = (*new.procs).clone();
        v.extend(self.ghosts.iter().map(|(p, _)| p.clone()));
        Arc::new(v)
    }
}

/// Uploads each icon once and forgets it when nothing uses it any more.
#[derive(Default)]
pub struct IconCache(HashMap<usize, (std::sync::Weak<IconPixels>, egui::TextureHandle)>);

impl IconCache {
    pub fn get(&mut self, ctx: &egui::Context, i: &Arc<IconPixels>) -> egui::TextureId {
        let key = Arc::as_ptr(i) as usize;
        if let Some((w, t)) = self.0.get(&key)
            && w.strong_count() > 0
        {
            return t.id();
        }
        let img = egui::ColorImage::from_rgba_unmultiplied([i.size, i.size], &i.rgba);
        let t = ctx.load_texture("icon", img, egui::TextureOptions::LINEAR);
        let id = t.id();
        self.0.insert(key, (Arc::downgrade(i), t));
        id
    }
    pub fn prune(&mut self) {
        self.0.retain(|_, (w, _)| w.strong_count() > 0);
    }
}

pub struct Notice {
    pub text: String,
    pub error: bool,
    pub at: Instant,
}

/// Below this width the navigation shows icons only.
pub const NARROW: f32 = 700.0;

/// State shared by all pages.
pub struct App {
    pub cfg: Config,
    pub paths: Paths,
    cfg_changed: Option<Instant>,
    worker: Worker,
    pub jobs: Jobs,
    pub pal: Palette,
    pub fmt: Fmt,
    pub snap: Arc<Snapshot>,
    /// Snapshot processes plus those that just ended.
    pub procs: Arc<Vec<Proc>>,
    pub tracker: Tracker,
    pub icons: IconCache,
    pub title: titlebar::State,
    pub page: Page,
    pub search: String,
    pub focus_search: bool,
    pub paused: bool,
    /// Windows allows animations; off for tests, which look at single frames.
    pub animate: bool,
    pub dialogs: Vec<Dialog>,
    /// Newest first. Only kept while the program runs: commands may contain secrets.
    pub recent_commands: Vec<String>,
    pub run_as_last: Option<crate::ui::run_as::Last>,
    pub notice: Option<Notice>,
    pub acts: Vec<Act>,
    pub shell: Vec<ShellCommand>,
    pub services: Vec<scm::Service>,
    pub startup: Option<Vec<startup::Entry>>,
    pub sessions: Vec<wts::Session>,
    pub load_error: Option<String>,
    loaded_at: Option<(Page, Instant)>,
    pub integration: taskmgr::Status,
    pub autostart: bool,
    pub update: Option<updates::Outcome>,
    pub checking_update: bool,
    /// Set up by the installer, so an update can replace it. Not a portable copy or a build.
    pub installed: bool,
    /// Set while the new version is downloaded and its installer starts.
    pub updating: Option<Arc<updates::Progress>>,
    pub processes: pages::processes::State,
    pub performance: pages::performance::State,
    pub history: pages::app_history::State,
    pub startup_page: pages::startup::State,
    pub settings_section: pages::settings::Section,
    pub users: pages::users::State,
    pub details: pages::details::State,
    pub services_page: pages::services::State,
    pub hwnd: isize,
    pub hidden: bool,
    saved_history: Instant,
    alerts: crate::ui::pages::settings::AlertState,
    /// `(title, text)` to be shown as a notification.
    pub toasts: Vec<(String, String)>,
}

impl App {
    pub fn new(cfg: Config, paths: Paths, page: Option<Page>, notify: Arc<dyn Fn() + Send + Sync>) -> Self {
        let apps = AppHistory::load(&paths.history());
        i18n::set_language(cfg.lang());
        let page = page.unwrap_or(cfg.start_page);
        let n = notify.clone();
        let worker = Worker::start(apps, demand(&cfg, page, false, false, false), move || n());
        let exe = std::env::current_exe().unwrap_or_default();
        let installed = !paths.portable && taskmgr::is_protected_location(&exe);
        let mut app = Self {
            pal: Palette::from_config(&cfg),
            fmt: cfg.fmt(),
            jobs: Jobs::new(notify),
            worker,
            cfg_changed: None,
            snap: Arc::default(),
            procs: Arc::default(),
            tracker: Tracker::default(),
            icons: IconCache::default(),
            title: titlebar::State::default(),
            page,
            search: String::new(),
            focus_search: false,
            paused: false,
            animate: window::system_animations(),
            dialogs: Vec::new(),
            recent_commands: Vec::new(),
            run_as_last: None,
            notice: None,
            acts: Vec::new(),
            shell: Vec::new(),
            services: Vec::new(),
            startup: None,
            sessions: Vec::new(),
            load_error: None,
            loaded_at: None,
            integration: taskmgr::Status::Off,
            autostart: false,
            update: None,
            checking_update: false,
            installed,
            updating: None,
            processes: Default::default(),
            performance: Default::default(),
            history: Default::default(),
            startup_page: Default::default(),
            settings_section: Default::default(),
            users: Default::default(),
            details: Default::default(),
            services_page: Default::default(),
            hwnd: 0,
            hidden: false,
            saved_history: Instant::now(),
            alerts: Default::default(),
            toasts: Vec::new(),
            cfg,
            paths,
        };
        app.refresh_integration();
        if app.cfg.auto_update_check {
            app.acts.push(Act::CheckUpdates);
        }
        app
    }

    pub fn shared(&self) -> &Arc<Shared> {
        &self.worker.shared
    }

    pub fn refresh_integration(&mut self) {
        self.integration = taskmgr::status(&taskmgr::Location::system());
        self.autostart = autostart::is_enabled();
    }

    fn remember_command(&mut self, command: &str) {
        self.recent_commands.retain(|c| c != command);
        self.recent_commands.insert(0, command.to_owned());
        self.recent_commands.truncate(10);
    }

    /// Settings are written shortly after the last change, not on every slider step.
    pub fn touch_config(&mut self) {
        self.cfg_changed = Some(Instant::now());
        self.fmt = self.cfg.fmt();
        i18n::set_language(self.cfg.lang());
    }

    /// When [`Self::poll`] has something to do without outside events.
    pub fn next_wake(&self) -> Option<Instant> {
        self.cfg_changed.map(|t| t + Duration::from_millis(850))
    }

    pub fn save_now(&mut self) {
        self.cfg_changed = None;
        if let Err(e) = config::save(&self.paths.config(), &self.cfg) {
            self.error(tf("msg.save_failed", &[&e.to_string()]));
        }
        let _ = self.worker.shared.apps().save(&self.paths.history());
    }

    pub fn info(&mut self, text: String) {
        self.notice = Some(Notice { text, error: false, at: Instant::now() });
    }

    pub fn error(&mut self, text: String) {
        self.notice = Some(Notice { text, error: true, at: Instant::now() });
    }

    pub fn update_demand(&self) {
        self.worker.shared.set_demand(demand(
            &self.cfg,
            self.page,
            self.paused,
            self.hidden,
            matches!(self.performance.device, pages::performance::Device::Gpu(_)),
        ));
    }

    /// Picks up new data. Returns true when something visible may have changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        let s = self.worker.shared.snapshot();
        if s.seq != self.snap.seq {
            self.procs = self.tracker.update(&self.snap, &s, self.cfg.highlight);
            self.snap = s;
            changed = true;
            self.icons.prune();
            let snap = self.snap.clone();
            if let Some(toast) = self.alerts.check(&self.cfg.alerts, &snap, &self.fmt) {
                self.toasts.push(toast);
            }
            if self.saved_history.elapsed() > Duration::from_secs(300) {
                self.saved_history = Instant::now();
                let _ = self.worker.shared.apps().save(&self.paths.history());
            }
        }
        while let Some(d) = self.jobs.poll() {
            changed = true;
            self.finish(d);
        }
        if self.cfg_changed.is_some_and(|t| t.elapsed() > Duration::from_millis(800)) {
            self.save_now();
        }
        changed
    }

    fn finish(&mut self, d: Done) {
        self.load_error = None;
        match d {
            Done::Services(Ok(l)) => self.services = l,
            Done::Sessions(Ok(l)) => self.sessions = l,
            Done::Services(Err(e)) | Done::Sessions(Err(e)) => self.load_error = Some(e.to_string()),
            Done::Startup(l) => self.startup = Some(l),
            Done::Action { result: Ok(()), success, .. } => {
                if let Some(s) = success {
                    self.info(s);
                }
                self.refresh_integration();
                self.loaded_at = None;
                self.worker.shared.refresh();
            }
            // Dismissing the UAC prompt is a decision, not an error.
            Done::Action { result: Err(WinError::CANCELLED), .. } => self.loaded_at = None,
            Done::Action { label, result: Err(e), .. } => {
                self.refresh_integration();
                self.loaded_at = None;
                self.error(tf("msg.action_failed", &[&label, &explain(e)]));
            }
            Done::Picked(file) => {
                for d in &mut self.dialogs {
                    if let Dialog::RunAs(f) = d {
                        f.command = if file.contains(' ') { format!("\"{file}\"") } else { file.clone() };
                    }
                }
            }
            Done::Update(o) => {
                self.checking_update = false;
                self.update = Some(o);
            }
            Done::Installer(r) => {
                self.updating = None;
                match r {
                    // The installer waits for this program to exit and starts the new version.
                    Ok(()) => {
                        self.save_now();
                        self.shell.push(ShellCommand::Quit);
                    }
                    Err(updates::InstallError::Cancelled) => {}
                    Err(updates::InstallError::Damaged) => self.error(t("update.damaged").into()),
                    Err(updates::InstallError::Http(c)) => self.error(tf("update.failed", &[&format!("HTTP {c}")])),
                    Err(updates::InstallError::Windows(e)) => self.error(tf("update.failed", &[&explain(e)])),
                }
            }
            Done::WaitChain { name, result } => match result {
                Ok(chains) => self.dialogs.push(Dialog::WaitChain { name, chains }),
                Err(e) => self.error(tf("msg.action_failed", &[&name, &explain(e)])),
            },
        }
    }

    pub fn go(&mut self, p: Page) {
        if self.page != p {
            self.page = p;
            self.search.clear();
            self.update_demand();
        }
    }

    /// Loads page data that is not part of the snapshot.
    fn load_page(&mut self) {
        let max_age = match self.page {
            Page::Services | Page::Users => Duration::from_secs(4),
            Page::Startup => Duration::from_secs(3600),
            _ => return,
        };
        let first = !matches!(self.loaded_at, Some((p, _)) if p == self.page);
        let due = self.loaded_at.is_none_or(|(_, t)| t.elapsed() > max_age) && !self.paused;
        if (first || due) && !self.jobs.busy() {
            self.loaded_at = Some((self.page, Instant::now()));
            match self.page {
                Page::Services => self.jobs.load_services(first),
                Page::Users => self.jobs.load_sessions(),
                Page::Startup => self.jobs.load_startup(),
                _ => {}
            }
        }
    }

    pub fn reload(&mut self) {
        self.loaded_at = None;
        self.worker.shared.refresh();
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.load_page();
        self.shortcuts(ui);
        let p = self.pal;
        let animate = self.animate && self.cfg.animations && !self.cfg.gaming;
        theme::set_animations(ui.ctx(), animate);
        let compact = self.page == Page::Performance && self.performance.compact;
        let height = if compact { titlebar::HEIGHT_COMPACT } else { titlebar::HEIGHT };
        egui::Panel::top("top")
            .exact_size(height)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(p.window))
            .show(ui, |ui| titlebar::show(self, ui, compact));
        if !compact {
            let time = ui.style().animation_time * 1.5;
            let open = ui.ctx().animate_bool_with_time(egui::Id::unique("sidebar-open"), self.sidebar_wide(ui), time);
            let w = egui::lerp(48.0..=200.0, open).round();
            let f = egui::Frame::new().fill(p.window).inner_margin(egui::Margin::symmetric(4, 2));
            egui::Panel::left("nav")
                .exact_size(w)
                .resizable(false)
                .show_separator_line(false)
                .frame(f)
                .show(ui, |ui| self.sidebar(ui));
        }
        // A new page fades in while it moves up a little.
        let (shown, _) = theme::transition(ui.ctx(), egui::Id::unique("page-shown"), self.page, 0.18);
        let mut margin =
            if compact { egui::Margin::same(6) } else { egui::Margin { left: 16, right: 12, top: 6, bottom: 0 } };
        margin.top += (14.0 * (1.0 - shown)).round() as i8;
        let corner = egui::CornerRadius { nw: if compact { 0 } else { 8 }, ..Default::default() };
        let frame = egui::Frame::new().fill(p.content).corner_radius(corner).inner_margin(margin);
        egui::CentralPanel::no_frame().frame(frame).show(ui, |ui| {
            ui.set_opacity(shown);
            match self.page {
                Page::Processes => pages::processes::show(self, ui),
                Page::Performance => pages::performance::show(self, ui),
                Page::AppHistory => pages::app_history::show(self, ui),
                Page::Startup => pages::startup::show(self, ui),
                Page::Users => pages::users::show(self, ui),
                Page::Details => pages::details::show(self, ui),
                Page::Services => pages::services::show(self, ui),
                Page::Settings => pages::settings::show(self, ui),
            }
        });
        self.notice_bar(ui);
        crate::ui::dialogs::show(self, ui.ctx());
        for a in std::mem::take(&mut self.acts) {
            self.perform(a, ui.ctx());
        }
    }

    /// A narrow window has no room for the labels, whatever the setting says.
    fn sidebar_wide(&self, ui: &Ui) -> bool {
        self.cfg.sidebar_open && ui.ctx().content_rect().width() >= NARROW
    }

    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        self.update_demand();
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let p = self.pal;
        let open = self.sidebar_wide(ui);
        ui.spacing_mut().item_spacing.y = 3.0;
        if ui.ctx().content_rect().width() >= NARROW {
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                if widgets::tool(ui, &p, icon::MENU, "", true).on_hover_text(t("nav.toggle")).clicked() {
                    self.cfg.sidebar_open = !self.cfg.sidebar_open;
                    self.touch_config();
                }
            });
        }
        let mut entries = Vec::with_capacity(8);
        let mut selected = 7;
        for (page, glyph) in [
            (Page::Processes, icon::PROCESSES),
            (Page::Performance, icon::PERFORMANCE),
            (Page::AppHistory, icon::HISTORY),
            (Page::Startup, icon::STARTUP),
            (Page::Users, icon::USERS),
            (Page::Details, icon::DETAILS),
            (Page::Services, icon::SERVICES),
        ] {
            if self.page == page {
                selected = entries.len();
            }
            let r = widgets::nav(ui, &p, glyph, t(page.key()), self.page == page, open);
            entries.push(r.rect);
            if r.clicked() {
                self.go(page);
            }
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.add_space(6.0);
            let r = widgets::nav(ui, &p, icon::SETTINGS, t("page.settings"), self.page == Page::Settings, open);
            entries.push(r.rect);
            if r.clicked() {
                self.go(Page::Settings);
            }
            if matches!(self.update, Some(updates::Outcome::Available { .. }))
                && widgets::nav(ui, &p, icon::UPDATE, t("update.hint"), false, open).clicked()
            {
                self.go(Page::Settings);
                self.settings_section = pages::settings::Section::Updates;
            }
        });
        widgets::nav_bar(ui, &p, selected, &entries);
    }

    /// Title row of a page with its commands on the right.
    pub fn header(&mut self, ui: &mut Ui, title: &str, commands: impl FnOnce(&mut Self, &mut Ui)) {
        ui.horizontal(|ui| {
            ui.set_min_height(36.0);
            ui.label(egui::RichText::new(title).font(theme::bold(15.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                commands(self, ui);
            });
        });
        ui.add_space(2.0);
    }

    fn notice_bar(&mut self, ui: &Ui) {
        let Some(n) = &self.notice else { return };
        let life = Duration::from_secs(if n.error { 10 } else { 4 });
        let age = n.at.elapsed();
        if age >= life {
            self.notice = None;
            return;
        }
        ui.ctx().request_repaint_after(life - age);
        let (p, mut close) = (self.pal, false);
        let anchor = (egui::Align2::CENTER_BOTTOM, vec2(0.0, -16.0));
        egui::Area::new(egui::Id::unique("notice")).anchor(anchor.0, anchor.1).order(egui::Order::Foreground).show(
            ui.ctx(),
            |ui| {
                let stroke = egui::Stroke::new(1.0, if n.error { p.error } else { p.border });
                egui::Frame::popup(ui.style()).stroke(stroke).inner_margin(10).show(ui, |ui| {
                    ui.set_max_width(620.0);
                    ui.horizontal(|ui| {
                        let (g, c) = if n.error { (icon::WARNING, p.error) } else { (icon::INFO, p.accent) };
                        ui.label(egui::RichText::new(g).font(theme::icons(15.0)).color(c));
                        ui.add(egui::Label::new(&n.text).wrap());
                        close = widgets::tool(ui, &p, icon::CLEAR, "", true).clicked();
                    });
                });
            },
        );
        if close {
            self.notice = None;
        }
    }

    fn shortcuts(&mut self, ui: &Ui) {
        let hit = |s: &str| parse_shortcut(s).is_some_and(|k| ui.input_mut(|i| i.consume_shortcut(&k)));
        let s = self.cfg.shortcuts.clone();
        if hit(&s.search) {
            self.focus_search = true;
        }
        if hit(&s.run_task) {
            self.acts.push(Act::RunDialog);
        }
        if hit(&s.refresh) {
            self.reload();
        }
        if hit(&s.pause) {
            self.toggle_pause();
        }
        if hit(&s.mini) {
            self.acts.push(Act::ToggleMini);
        }
        // Ctrl+1 … Ctrl+8 switch pages, Ctrl+Tab cycles.
        for (i, page) in Page::ALL.iter().enumerate() {
            if hit(&format!("Ctrl+{}", i + 1)) {
                self.go(*page);
            }
        }
        let cycle = i32::from(hit("Ctrl+Tab")) - i32::from(hit("Ctrl+Shift+Tab"));
        if cycle != 0 {
            let n = Page::ALL.len() as i32;
            let i = Page::ALL.iter().position(|p| *p == self.page).unwrap_or(0) as i32;
            self.go(Page::ALL[(i + cycle).rem_euclid(n) as usize]);
        }
    }

    fn name_of(&self, k: ProcKey) -> String {
        self.snap.find(k).map_or_else(|| format!("PID {}", k.pid), |p| format!("{} ({})", p.name, k.pid))
    }

    pub fn perform(&mut self, a: Act, ctx: &egui::Context) {
        match a {
            Act::End(keys) => self.end(keys),
            Act::EndTree(k) => {
                let keys = self.snap.descendants(k);
                let text = tf("confirm.end_tree", &[&self.name_of(k), &keys.len().to_string()]);
                self.confirm(t("menu.end_tree").into(), text, Act::End(keys));
            }
            Act::Restart(k) => self.restart(k),
            Act::SwitchTo(h) => window::activate(h),
            Act::Reveal(p) => {
                let q = p.clone();
                self.jobs.run(p, None, move || shell::reveal(&q));
            }
            // The property sheet needs the UI thread's message loop.
            Act::FileProperties(p) => {
                if let Err(e) = shell::properties(self.hwnd, &p) {
                    self.error(tf("msg.action_failed", &[&p, &explain(e)]));
                }
            }
            Act::Inspect(key) => self.dialogs.push(Dialog::Inspect { key, last: None }),
            Act::Copy(s) => {
                ctx.copy_text(s);
                self.info(t("msg.copied").into());
            }
            Act::SearchOnline(q) => {
                let url = format!("https://www.bing.com/search?q={}", shell::url_encode(&q));
                self.perform(Act::OpenUrl(url), ctx);
            }
            Act::OpenUrl(u) => {
                self.jobs.run(u.clone(), None, move || shell::open_as_user(&u, ""));
            }
            Act::GoToDetails(k) => {
                self.go(Page::Details);
                self.details.reveal(k);
            }
            Act::GoToProcess(pid) => {
                if let Some(k) = self.snap.by_pid(pid).map(|p| p.key) {
                    self.go(Page::Details);
                    self.details.reveal(k);
                }
            }
            Act::GoToServices(pid) => {
                self.go(Page::Services);
                self.services_page.select_pid = Some(pid);
            }
            Act::SetPriority(k, p) => {
                self.jobs.act(self.name_of(k), None, Action::SetPriority(k, p));
            }
            Act::AskAffinity(k) => match process::affinity(k) {
                Ok((mask, system)) => {
                    let name = self.name_of(k);
                    self.dialogs.push(Dialog::Affinity { key: k, name, mask, system });
                }
                Err(e) => self.error(tf("msg.action_failed", &[&self.name_of(k), &explain(e)])),
            },
            Act::SetAffinity(k, m) => self.jobs.act(self.name_of(k), None, Action::SetAffinity(k, m)),
            Act::Efficiency(keys, on) => {
                let label = keys.first().map_or_else(String::new, |k| self.name_of(*k));
                self.jobs.run(label, None, move || keys.iter().try_for_each(|k| process::set_efficiency(*k, on)));
            }
            Act::WaitChain(k) => self.jobs.wait_chain(k.pid, self.name_of(k)),
            Act::Dump(k) => {
                let name = self.snap.find(k).map_or("process", |p| &p.name).replace(['\\', '/', ':'], "_");
                let file = std::env::temp_dir().join(format!("{name}_{}.dmp", k.pid));
                let done = tf("msg.dump_written", &[&file.to_string_lossy()]);
                self.info(t("msg.dump_started").into());
                self.jobs.run(self.name_of(k), Some(done), move || process::create_dump(k, &file));
            }
            Act::Favorite(name) => {
                match self.cfg.favorites.iter().position(|f| f.eq_ignore_ascii_case(&name)) {
                    Some(i) => {
                        self.cfg.favorites.remove(i);
                    }
                    None => self.cfg.favorites.push(name),
                }
                self.touch_config();
            }
            Act::RunDialog => {
                if !self.dialogs.iter().any(|d| matches!(d, Dialog::Run { .. })) {
                    self.dialogs.push(Dialog::Run { command: String::new(), admin: false, focus: true });
                }
            }
            Act::RunAsDialog(command) => {
                if !self.dialogs.iter().any(|d| matches!(d, Dialog::RunAs(_))) {
                    let form = crate::ui::run_as::Form::new(self, command);
                    self.dialogs.push(Dialog::RunAs(Box::new(form)));
                }
            }
            Act::RunAs(input) => {
                self.remember_command(&input.command);
                // Arguments may contain secrets, so messages only name the program.
                let program = process::split_command(&input.command).0;
                let done = tf("run_as.started", &[&program, &input.account.name()]);
                self.jobs.run(program, Some(done), move || run_as::run(*input));
            }
            Act::BrowseProgram => self.jobs.pick_program(self.hwnd, t("run_as.filter").into()),
            Act::RunTask { command, admin } => {
                self.remember_command(&command);
                let c = crate::platform::windows::registry::expand_env(command.trim());
                self.jobs.run(command, None, move || {
                    let (exe, args) = process::split_command(&c);
                    if admin { shell::open_as_admin(&exe, &args) } else { shell::open_as_user(&exe, &args) }
                });
            }
            Act::Service(a, name) | Act::Session(a, name) => self.jobs.act(name, None, a),
            Act::Startup { id, name, enable } => self.jobs.act(name, None, Action::Startup { id, enable }),
            Act::MessageDialog(session) => {
                self.dialogs.push(Dialog::Message { session, text: String::new() });
            }
            Act::SendMessage(id, text) => {
                self.jobs.run(t("users.message").into(), Some(t("msg.sent").into()), move || {
                    wts::send_message(id, "RustTaskManager", &text)
                });
            }
            Act::Confirm { title, text, yes } => self.dialogs.push(Dialog::Confirm { title, text, yes: *yes }),
            Act::Integration { on, replace_other } => {
                let a = if on { Action::IntegrationOn { replace_other } } else { Action::IntegrationOff };
                let ok = t(if on { "integration.enabled_ok" } else { "integration.disabled_ok" });
                let label = t("integration.title").to_owned();
                self.jobs.spawn(move || {
                    // HKLM is never writable without elevation, so ask straight away.
                    let r = if process::self_elevated() { a.run() } else { a.elevate() };
                    Done::Action { label, result: r, success: Some(ok.into()) }
                });
            }
            Act::OriginalTaskManager => {
                let label = t("settings.original").to_owned();
                self.jobs.act(label, None, Action::OriginalTaskManager);
            }
            Act::RestartElevated => {
                self.save_now();
                let exe = std::env::current_exe().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
                match shell::open_as_admin(&exe, "--replace") {
                    Ok(()) => self.shell.push(ShellCommand::Quit),
                    Err(WinError::CANCELLED) => {}
                    Err(e) => self.error(tf("msg.action_failed", &[t("tool.admin"), &explain(e)])),
                }
            }
            Act::Autostart(on) => {
                if let Err(e) = autostart::set(on) {
                    self.error(tf("msg.action_failed", &[t("settings.autostart"), &explain(e)]));
                }
                self.refresh_integration();
            }
            Act::ResetHistory => {
                let mut h = self.worker.shared.apps();
                h.reset();
                let _ = h.save(&self.paths.history());
            }
            Act::ResetSettings => {
                self.cfg = Config { window: self.cfg.window, ..Config::default() };
                self.touch_config();
                self.update_demand();
                self.shell.extend([ShellCommand::ApplyTheme, ShellCommand::ApplyWindowOptions]);
            }
            Act::CheckUpdates => {
                self.checking_update = true;
                self.jobs.check_updates(self.cfg.channel);
            }
            Act::InstallUpdate => {
                if let Some(updates::Outcome::Available { setup: Some(s), .. }) = &self.update
                    && self.updating.is_none()
                {
                    let progress = Arc::new(updates::Progress::default());
                    self.jobs.install_update(s.clone(), progress.clone());
                    self.updating = Some(progress);
                }
            }
            Act::Export { json } => self.export(json),
            Act::ToggleMini => {
                self.cfg.mini.open = !self.cfg.mini.open;
                self.touch_config();
                self.update_demand();
            }
        }
    }

    fn confirm(&mut self, title: String, text: String, yes: Act) {
        if self.cfg.confirm {
            self.dialogs.push(Dialog::Confirm { title, text, yes });
        } else {
            self.acts.push(yes);
        }
    }

    /// Ends processes. Critical ones are refused here and once more in the platform layer.
    fn end(&mut self, keys: Vec<ProcKey>) {
        let blocked: Vec<String> = keys
            .iter()
            .filter_map(|k| self.snap.find(*k))
            .filter(|p| p.key.pid <= 4 || p.meta.critical || process::is_protected_name(&p.name))
            .map(|p| p.name.to_string())
            .collect();
        if !blocked.is_empty() {
            self.error(tf("msg.critical", &[&blocked.join(", ")]));
            return;
        }
        if let Some(first) = keys.first() {
            self.jobs.act(self.name_of(*first), None, Action::Kill(keys));
        }
    }

    fn restart(&mut self, k: ProcKey) {
        let Some(p) = self.snap.find(k) else { return };
        let explorer = p.name.eq_ignore_ascii_case("explorer.exe");
        let cmd = p.meta.command_line.clone().or_else(|| p.meta.path.as_ref().map(|p| shell::quote(p)));
        let dir = p.meta.path.as_deref().and_then(|p| p.rsplit_once('\\')).map(|(d, _)| d.to_owned());
        let Some(cmd) = cmd else {
            self.error(tf("msg.cannot_restart", &[&p.name]));
            return;
        };
        let own_session = p.session == wts::own_session();
        let label = self.name_of(k);
        self.jobs.run(label, None, move || {
            process::terminate(k)?;
            process::wait_exit(k, 5000);
            if explorer && own_session {
                // Windows normally restarts the shell itself; only step in if it does not.
                std::thread::sleep(Duration::from_millis(1500));
                if window::find_by_class("Shell_TrayWnd").is_some() {
                    return Ok(());
                }
            }
            process::spawn(&cmd, dir.as_deref()).map(drop)
        });
    }

    fn export(&mut self, json: bool) {
        let ext = if json { "json" } else { "csv" };
        let dir = std::env::var_os("USERPROFILE")
            .map(|p| std::path::PathBuf::from(p).join("Documents"))
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| self.paths.dir.clone());
        let secs = crate::platform::windows::filetime_to_unix(self.snap.time);
        let file = dir.join(format!("RustTaskManager-{secs}.{ext}"));
        let data = if json { export::json(&self.snap) } else { export::csv(&self.snap) };
        match std::fs::write(&file, data) {
            Ok(()) => self.info(tf("msg.exported", &[&file.to_string_lossy()])),
            Err(e) => self.error(tf("msg.save_failed", &[&e.to_string()])),
        }
    }
}

/// Adds a hint to errors people actually run into.
pub fn explain(e: WinError) -> String {
    match e {
        WinError(1260) => t("err.protected").into(),
        WinError(1321) => t("err.not_admin").into(),
        WinError(1168) => t("err.gone").into(),
        WinError(183) => t("err.other_replacement").into(),
        e => e.to_string(),
    }
}

fn demand(cfg: &Config, page: Page, paused: bool, hidden: bool, gpu_page: bool) -> Demand {
    let mini = cfg.mini.open;
    let alerts = cfg.alerts.any();
    Demand {
        interval: cfg.interval(),
        paused,
        hidden,
        background: mini || alerts,
        sensors: cfg.sensors && (!cfg.gaming || mini || cfg.alerts.temperature.enabled),
        gpu_details: cfg.sensors && !hidden && page == Page::Performance && gpu_page && !cfg.gaming,
        record_apps: cfg.record_history,
    }
}

/// `Ctrl+Shift+F5` → egui shortcut.
pub fn parse_shortcut(s: &str) -> Option<egui::KeyboardShortcut> {
    let mut m = egui::Modifiers::NONE;
    let mut key = None;
    for part in s.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "strg" => m.command = true,
            "shift" | "umschalt" => m.shift = true,
            "alt" => m.alt = true,
            _ => key = Some(egui::Key::from_name(part).or_else(|| egui::Key::from_name(&part.to_ascii_uppercase()))?),
        }
    }
    Some(egui::KeyboardShortcut::new(m, key?))
}

/// Case-insensitive match against name, description, publisher, PID, user and path.
pub fn matches(p: &Proc, q: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    let has = |s: &str| contains_ci(s, q);
    has(&p.name)
        || has(&p.meta.description)
        || has(&p.meta.publisher)
        || p.window.as_ref().is_some_and(|w| has(&w.title))
        || p.meta.user.as_ref().is_some_and(|u| has(u))
        || q.parse::<u32>().is_ok_and(|n| p.key.pid.to_string().starts_with(&n.to_string()))
}

/// `needle` must already be lower case.
pub fn contains_ci(hay: &str, needle: &str) -> bool {
    if hay.is_ascii() && needle.is_ascii() {
        let n = needle.len();
        return n == 0 || hay.as_bytes().windows(n).any(|w| w.eq_ignore_ascii_case(needle.as_bytes()));
    }
    hay.to_lowercase().contains(needle)
}

/// Row colour for processes that just started or ended.
pub fn row_highlight(app: &App, k: ProcKey) -> Option<Color32> {
    if !app.cfg.highlight {
        None
    } else if app.tracker.ghost_keys.contains(&k) {
        Some(app.pal.dead_row)
    } else {
        app.tracker.fresh.contains_key(&k).then_some(app.pal.new_row)
    }
}

pub type ProcSelection = Selection<ProcKey>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_parse() {
        let s = parse_shortcut("Ctrl+Shift+F5").unwrap();
        assert!(s.modifiers.command && s.modifiers.shift && s.logical_key == egui::Key::F5);
        assert!(parse_shortcut("ctrl+f").is_some());
        assert!(parse_shortcut("Ctrl+").is_none() && parse_shortcut("Ctrl+Quux").is_none());
        let c = Config::default().shortcuts;
        for d in [&c.search, &c.run_task, &c.refresh, &c.pause, &c.mini] {
            assert!(parse_shortcut(d).is_some(), "{d}");
        }
    }

    #[test]
    fn search() {
        assert!(contains_ci("Google Chrome", "chrome") && contains_ci("ÜBERSICHT", "über"));
        assert!(!contains_ci("abc", "abcd"));
        let p = Proc { key: ProcKey { pid: 1234, create_time: 0 }, name: "x.exe".into(), ..Default::default() };
        assert!(matches(&p, "12") && matches(&p, "x.e") && !matches(&p, "34"));
    }

    #[test]
    fn tracker_reports_new_and_ended() {
        let snap = |seq, pids: &[u32]| Snapshot {
            seq,
            procs: Arc::new(
                pids.iter().map(|&pid| Proc { key: ProcKey { pid, create_time: 1 }, ..Default::default() }).collect(),
            ),
            ..Default::default()
        };
        let mut t = Tracker::default();
        let (a, b) = (snap(1, &[1, 2]), snap(2, &[2, 3]));
        t.update(&Snapshot::default(), &a, true);
        assert!(t.fresh.is_empty(), "nothing is new at start-up");
        let shown = t.update(&a, &b, true);
        assert_eq!(shown.len(), 3);
        assert_eq!(t.fresh.keys().map(|k| k.pid).collect::<Vec<_>>(), [3]);
        assert!(t.ghost_keys.iter().all(|k| k.pid == 1));
        assert_eq!(t.tracks.len(), 2);
    }
}
