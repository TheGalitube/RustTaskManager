//! The "Run as another user" dialog (experimental).
use crate::app::{Act, App};
use crate::core::i18n::t;
use crate::integration::run_as::Input;
use crate::platform::windows::logon::{self, Account, DEFAULT_DESKTOP, LogonType};
use crate::platform::windows::{secret::Secret, wts};
use crate::ui::dialogs::{buttons, heading};
use crate::ui::theme::{icon, icons};
use egui::{Id, RichText, Ui, vec2};

/// Offered below the commands of this run.
const COMMON: [&str; 4] = ["cmd.exe", "powershell.exe", "notepad.exe", "regedit.exe"];

pub struct Form {
    pub command: String,
    pub user: String,
    pub password: Secret,
    pub kind: LogonType,
    pub admin: bool,
    pub session: u32,
    pub desktop: String,
    focus: bool,
    accounts: Vec<String>,
    /// `(id, user)`
    sessions: Vec<(u32, String)>,
    desktops: Vec<String>,
}

/// What the last dialog of this run was filled with. Never contains the password.
#[derive(Clone)]
pub struct Last {
    user: String,
    kind: LogonType,
    admin: bool,
    session: u32,
    desktop: String,
}

fn password_id() -> Id {
    Id::unique("run-as-password")
}

impl Form {
    pub fn new(app: &App, command: String) -> Self {
        let own = wts::own_session();
        let mut sessions: Vec<_> = wts::sessions().unwrap_or_default().into_iter().map(|s| (s.id, s.user)).collect();
        if !sessions.iter().any(|s| s.0 == own) {
            sessions.insert(0, (own, String::new()));
        }
        let last = app.run_as_last.clone().unwrap_or_else(|| Last {
            user: String::new(),
            kind: LogonType::default(),
            admin: false,
            session: own,
            desktop: DEFAULT_DESKTOP.into(),
        });
        Self {
            command,
            user: last.user,
            password: Secret::new(),
            kind: last.kind,
            admin: last.admin,
            session: if sessions.iter().any(|s| s.0 == last.session) { last.session } else { own },
            desktop: last.desktop,
            focus: true,
            accounts: logon::accounts(),
            sessions,
            desktops: logon::desktops(),
        }
    }

    fn input(&mut self) -> Input {
        let account = Account::parse(&self.user);
        // Not used with these; what is greyed out must not count.
        let plain = self.kind == LogonType::NewCredentials && !account.built_in();
        Input {
            command: self.command.trim().to_owned(),
            admin: self.admin && !plain && !account.built_in(),
            kind: if account.built_in() { LogonType::Service } else { self.kind },
            session: if plain { wts::own_session() } else { self.session },
            desktop: if plain { DEFAULT_DESKTOP.into() } else { self.desktop.trim().to_owned() },
            password: if account.built_in() { Secret::default() } else { std::mem::take(&mut self.password) },
            account,
        }
    }
}

/// Drops the undo steps egui keeps for the password field.
pub fn forget(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<egui::text_edit::TextEditState>(password_id()));
}

/// A text field with suggestions. Anything else may be typed as well.
fn suggest(ui: &mut Ui, text: &mut String, choices: &[String]) -> egui::Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let w = ui.available_width() - 32.0;
        let e = ui.add(egui::TextEdit::singleline(text).desired_width(w - 8.0));
        let b =
            ui.add(egui::Button::new(RichText::new(icon::DOWN).font(icons(9.0))).min_size(vec2(28.0, e.rect.height())));
        egui::Popup::menu(&b).show(|ui| {
            ui.set_min_width(260.0);
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for c in choices {
                    if ui.button(c).clicked() {
                        text.clone_from(c);
                        ui.close();
                    }
                }
            });
        });
        e
    })
    .inner
}

/// Returns true when the dialog is finished.
pub fn show(app: &mut App, ui: &mut Ui, f: &mut Form) -> bool {
    let window = ui.ctx().content_rect().size();
    let width = (window.x - 80.0).clamp(240.0, 500.0);
    ui.set_width(width);
    heading(ui, t("run_as.title"));
    egui::ScrollArea::vertical().max_height((window.y - 170.0).max(80.0)).show(ui, |ui| {
        fields(app, ui, f, width);
    });
    let ready = !f.command.trim().is_empty() && !f.user.trim().is_empty() && !f.desktop.trim().is_empty();
    let (y, n) = buttons(app, ui, ready.then(|| t("common.ok")), t("common.cancel"));
    if y {
        app.run_as_last = Some(Last {
            user: f.user.trim().to_owned(),
            kind: f.kind,
            admin: f.admin,
            session: f.session,
            desktop: f.desktop.clone(),
        });
        app.acts.push(Act::RunAs(Box::new(f.input())));
    }
    y || n
}

fn fields(app: &mut App, ui: &mut Ui, f: &mut Form, width: f32) {
    let weak = app.pal.weak;
    let label_w = 120.0;
    let row = |ui: &mut Ui, title: &str, add: &mut dyn FnMut(&mut Ui)| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.allocate_ui_with_layout(vec2(label_w, 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_width(label_w);
                ui.label(title);
            });
            add(ui);
        });
    };
    let hint = |ui: &mut Ui, text: &str| {
        ui.horizontal(|ui| {
            ui.add_space(label_w + 8.0);
            ui.add(egui::Label::new(RichText::new(text).size(12.0).color(weak)).wrap());
        });
    };
    ui.spacing_mut().item_spacing.y = 6.0;
    ui.set_width(width - 12.0);

    let mut commands = app.recent_commands.clone();
    commands.extend(COMMON.iter().map(|c| (*c).to_owned()).filter(|c| !app.recent_commands.contains(c)));
    row(ui, t("run_as.program"), &mut |ui| {
        let e = suggest(ui, &mut f.command, &commands);
        if std::mem::take(&mut f.focus) {
            e.request_focus();
        }
    });
    row(ui, "", &mut |ui| {
        if ui.button(t("run_as.browse")).clicked() {
            app.acts.push(Act::BrowseProgram);
        }
    });
    row(ui, t("run_as.user"), &mut |ui| {
        suggest(ui, &mut f.user, &f.accounts);
    });
    let account = Account::parse(&f.user);
    let built_in = account.built_in();
    let network_only = !built_in && f.kind == LogonType::NewCredentials;
    row(ui, t("run_as.password"), &mut |ui| {
        let w = ui.available_width() - 8.0;
        let e = egui::TextEdit::singleline(f.password.edit()).password(true).id(password_id()).desired_width(w);
        ui.add_enabled(!built_in, e);
    });
    hint(
        ui,
        t(match (&account, network_only) {
            (Account::System, _) => "run_as.hint_system",
            (_, true) => "run_as.hint_network",
            _ if built_in => "run_as.hint_service",
            _ => "run_as.hint_password",
        }),
    );
    row(ui, t("run_as.type"), &mut |ui| {
        ui.add_enabled_ui(!built_in, |ui| {
            // The built-in accounts only know this one.
            let mut service = LogonType::Service;
            let kind = if built_in { &mut service } else { &mut f.kind };
            crate::ui::components::widgets::combo(ui, "run-as-type", kind, &LogonType::ALL, |k| t(k.key()).into());
        });
    });
    row(ui, "", &mut |ui| {
        ui.add_enabled(!built_in && !network_only, egui::Checkbox::new(&mut f.admin, t("run_as.admin")));
    });
    ui.add_enabled_ui(!network_only, |ui| {
        row(ui, t("run_as.session"), &mut |ui| {
            let ids: Vec<u32> = f.sessions.iter().map(|s| s.0).collect();
            let name = |id: u32| match f.sessions.iter().find(|s| s.0 == id) {
                Some((_, u)) if !u.is_empty() => format!("{id}: {u}"),
                _ => id.to_string(),
            };
            crate::ui::components::widgets::combo(ui, "run-as-session", &mut f.session, &ids, name);
        });
        row(ui, t("run_as.desktop"), &mut |ui| {
            suggest(ui, &mut f.desktop, &f.desktops);
        });
    });
}
