//! The windows of the panel: a connection's settings, its password, a
//! value, and the question before a connection is removed.

use super::results::Editing;
use super::saved::{self, Saved};
use crate::motion::UiExt as _;
use egui::{Context, RichText, TextEdit};
use nex_db::{Config, Harm, Kind, Tls};

/// The window that makes or changes a connection.
pub struct Edit {
    pub config: Config,
    /// It is in the list already.
    pub exists: bool,
    pub port: String,
    pub password: String,
    pub save_password: bool,
    /// Its password is saved, and stays unless another is typed.
    pub had_password: bool,
    pub error: Option<String>,
}

impl Edit {
    pub fn new() -> Edit {
        Edit {
            config: Config {
                id: saved::new_id(),
                ..Default::default()
            },
            exists: false,
            port: String::new(),
            password: String::new(),
            save_password: false,
            had_password: false,
            error: None,
        }
    }

    pub fn of(s: &Saved) -> Edit {
        Edit {
            config: s.config.clone(),
            exists: true,
            port: match s.config.port {
                0 => String::new(),
                p => p.to_string(),
            },
            password: String::new(),
            save_password: s.password_saved,
            had_password: s.password_saved,
            error: None,
        }
    }

    /// The connection as typed, checked.
    pub fn checked(&self) -> Result<Config, String> {
        let mut c = self.config.clone();
        c.port = match self.port.trim() {
            "" => 0,
            p => p
                .parse()
                .ok()
                .filter(|p| *p > 0)
                .ok_or("The port is a number from 1 to 65535.")?,
        };
        if c.kind == Kind::Sqlite && c.path.trim().is_empty() {
            return Err("Choose the database file.".into());
        }
        c.path = c.path.trim().to_string();
        c.host = c.host.trim().to_string();
        c.name = c.name.trim().to_string();
        c.ssh = c.ssh.trim().to_string();
        c.ssh_server().map_err(|e| e.message)?;
        Ok(c)
    }
}

pub enum EditAct {
    Save,
    Connect,
    Close,
}

fn pick_file(title: &str) -> Option<String> {
    rfd::FileDialog::new()
        .set_title(title)
        .pick_file()
        .map(|p| p.display().to_string())
}

/// `store`: the system has a credential store.
pub fn edit(ctx: &Context, e: &mut Edit, store: bool) -> Option<EditAct> {
    let mut act = None;
    let mut open = true;
    let title = if e.exists {
        "Edit Connection"
    } else {
        "New Connection"
    };
    if crate::os_window::escaped(ctx, egui::Id::unique("db_connection")) {
        open = false;
    }
    egui::Window::new(title)
        .id(egui::Id::unique("db_connection"))
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(480.0)
        .show(ctx, |ui| {
            let w = crate::narrow::field(ui.ctx(), 330.0);
            let c = &mut e.config;
            egui::Grid::new("db_connection_grid")
                .num_columns(2)
                .spacing([10.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Database:");
                    // (a grid does not count the lines after the first)
                    ui.vertical(|ui| {
                        crate::narrow::row(ui, |ui| {
                            for k in Kind::ALL {
                                ui.radio_value(&mut c.kind, k, k.label());
                            }
                        });
                    });
                    ui.end_row();
                    let hint = c.title();
                    let text = |ui: &mut egui::Ui, label: &str, v: &mut String, hint: &str| {
                        let l = ui.label(label);
                        ui.add(TextEdit::singleline(v).hint_text(hint).desired_width(w))
                            .labelled_by(l.id);
                        ui.end_row();
                    };
                    text(ui, "Name:", &mut c.name, &hint);
                    if c.kind == Kind::Sqlite {
                        let l = ui.label("File:");
                        crate::narrow::row(ui, |ui| {
                            ui.add(TextEdit::singleline(&mut c.path).desired_width(w - 80.0))
                                .labelled_by(l.id);
                            if ui.button("Browse...").clicked() {
                                if let Some(p) = pick_file("SQLite Database") {
                                    c.path = p;
                                }
                            }
                        });
                        ui.end_row();
                    } else {
                        let hint = match c.ssh.trim() {
                            "" if c.kind == Kind::MsSql => "localhost, or server\\instance",
                            "" => "localhost",
                            _ => "localhost (as the SSH server sees it)",
                        };
                        text(ui, "Host:", &mut c.host, hint);
                        text(ui, "Port:", &mut e.port, &c.kind.default_port().to_string());
                        let hint = if c.kind == Kind::MsSql && cfg!(windows) {
                            "empty: your Windows account"
                        } else {
                            ""
                        };
                        text(ui, "User:", &mut c.user, hint);
                        let l = ui.label("Password:");
                        ui.vertical(|ui| {
                            ui.add(
                                TextEdit::singleline(&mut e.password)
                                    .password(true)
                                    .hint_text(if e.had_password { "(saved)" } else { "" })
                                    .desired_width(w),
                            )
                            .labelled_by(l.id);
                            ui.add_enabled(
                                store,
                                egui::Checkbox::new(
                                    &mut e.save_password,
                                    "Save it in the system's credential store",
                                ),
                            )
                            .on_disabled_hover_text(
                                "This system has none (on Linux: secret-tool and a keyring), so the password is asked for in each run and never written to a file.",
                            );
                        });
                        ui.end_row();
                        text(ui, "Database name:", &mut c.database, "");
                        ui.label("Encryption:");
                        egui::ComboBox::from_id_salt("db_tls")
                            .width(w)
                            .selected_text(c.tls.label())
                            .show_ui(ui, |ui| {
                                for t in Tls::ALL {
                                    ui.selectable_value(&mut c.tls, t, t.label());
                                }
                            });
                        ui.end_row();
                        if c.tls() == Tls::Verify {
                            let l = ui.label("CA certificate:");
                            crate::narrow::row(ui, |ui| {
                                ui.add(
                                    TextEdit::singleline(&mut c.ca_file)
                                        .hint_text("only for a private authority (PEM)")
                                        .desired_width(w - 80.0),
                                )
                                .labelled_by(l.id);
                                if ui.button("Browse...").clicked() {
                                    if let Some(p) = pick_file("CA Certificate") {
                                        c.ca_file = p;
                                    }
                                }
                            });
                            ui.end_row();
                        }
                        let l = ui.label("Through SSH:");
                        ui.add(
                            TextEdit::singleline(&mut c.ssh)
                                .hint_text("no, or user@server")
                                .desired_width(w),
                        )
                        .on_hover_text("For a database that only another server can reach: user@server, user@server:port, or a name from ~/.ssh/config. Your SSH keys and agent are used; a password is asked for when the server wants one.")
                        .labelled_by(l.id);
                        ui.end_row();
                    }
                    ui.label("");
                    ui.checkbox(&mut c.read_only, "Read-only")
                        .on_hover_text("Statements that change something fail");
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(&mut c.production, "Production")
                        .on_hover_text("NotepadEX marks the connection, and asks before each statement of a document that changes something");
                    ui.end_row();
                });
            if let Some(m) = &e.error {
                ui.colored_label(ui.visuals().error_fg_color, m);
            }
            ui.add_space(6.0);
            crate::narrow::row(ui, |ui| {
                if ui.button("Connect").clicked() {
                    act = Some(EditAct::Connect);
                }
                if ui.button("Save").clicked() {
                    act = Some(EditAct::Save);
                }
                if ui.button("Cancel").clicked() {
                    act = Some(EditAct::Close);
                }
            });
        });
    if !open {
        act = Some(EditAct::Close);
    }
    act
}

/// Asks for the password of a connection, or of the SSH server it goes
/// through.
pub struct Ask {
    pub conn: String,
    /// The SSH server, and what it said.
    pub ssh: Option<(nex_core::ssh::Server, String)>,
    pub title: String,
    pub password: String,
    pub focus: bool,
}

/// `Some(true)`: connect; `Some(false)`: closed.
pub fn ask(ctx: &Context, a: &mut Ask) -> Option<bool> {
    let mut open = true;
    let mut out = None;
    if crate::os_window::escaped(ctx, egui::Id::unique("db_password")) {
        open = false;
    }
    egui::Window::new("Password")
        .id(egui::Id::unique("db_password"))
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            if let Some((_, said)) = &a.ssh {
                ui.set_max_width(crate::narrow::width(ui.ctx(), 420.0));
                ui.label(format!("The SSH server for {} refused the login:", a.title));
                ui.weak(said);
                ui.add_space(4.0);
            }
            let l = ui.label(match &a.ssh {
                Some((server, _)) => {
                    format!("Password for {server}, or the passphrase of your key:")
                }
                None => crate::said!("Password for {}:", a.title),
            });
            let r = ui
                .add(
                    TextEdit::singleline(&mut a.password)
                        .password(true)
                        .desired_width(crate::narrow::field(ui.ctx(), 300.0)),
                )
                .labelled_by(l.id);
            if a.focus {
                r.request_focus();
                a.focus = false;
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                out = Some(true);
            }
            ui.weak("Kept in memory until NotepadEX is closed.");
            ui.add_space(4.0);
            crate::narrow::row(ui, |ui| {
                if ui.button("Connect").clicked() {
                    out = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    out = Some(false);
                }
            });
        });
    if !open {
        out = Some(false);
    }
    out
}

/// "Remove?": `Some(true)` yes, `Some(false)` no.
pub fn remove(ctx: &Context, title: &str) -> Option<bool> {
    confirm(
        ctx,
        "Remove Connection",
        &format!("Remove \"{title}\" from the list?"),
        "The database itself stays as it is. A saved password is deleted.",
        "Remove",
    )
}

/// "Discard?": `Some(true)` yes, `Some(false)` no.
pub fn discard(ctx: &Context, table: &str, changes: usize) -> Option<bool> {
    let rows = if changes == 1 { "row" } else { "rows" };
    confirm(
        ctx,
        "Discard Changes",
        &format!("Discard the changes to {changes} {rows} of \"{table}\"?"),
        "They are not in the database yet.",
        "Discard",
    )
}

/// A question, with a button that says what is done.
fn confirm(ctx: &Context, title: &str, text: &str, note: &str, yes: &str) -> Option<bool> {
    let mut open = true;
    let mut out = None;
    if crate::os_window::escaped(ctx, egui::Id::unique("db_confirm")) {
        open = false;
    }
    egui::Window::new(title)
        .id(egui::Id::unique("db_confirm"))
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.label(text);
            ui.weak(note);
            ui.add_space(4.0);
            crate::narrow::row(ui, |ui| {
                if ui.button(yes).clicked() {
                    out = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    out = Some(false);
                }
            });
        });
    if !open {
        out = Some(false);
    }
    out
}

/// Statements that wait for a yes, because of what some of them do.
pub struct Risk {
    /// The connection's name.
    pub on: String,
    pub production: bool,
    /// What they do, and the first of them on one line each.
    pub found: Vec<(Harm, String)>,
    /// How many there are of those, and of all that run.
    pub risky: usize,
    pub all: usize,
    /// MySQL commits before it runs one of them.
    pub commits: bool,
}

/// "Run them?": `Some(true)` yes, `Some(false)` no.
pub fn risk(ctx: &Context, r: &Risk, in_transaction: bool) -> Option<bool> {
    let mut open = true;
    let mut out = None;
    if crate::os_window::escaped(ctx, egui::Id::unique("db_risk")) {
        open = false;
    }
    let error = |ui: &egui::Ui| ui.visuals().error_fg_color;
    egui::Window::new("Run This SQL?")
        .id(egui::Id::unique("db_risk"))
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(520.0)
        .show(ctx, |ui| {
            ui.label(match r.risky {
                1 => format!("Look at this statement before it runs on {}:", r.on),
                n => format!("Look at these {n} statements before they run on {}:", r.on),
            });
            if r.production {
                let text = RichText::new("This is a production database.").strong();
                ui.label(text.color(error(ui)));
            }
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .show(ui, |ui| {
                    for (harm, text) in &r.found {
                        ui.add(egui::Label::new(RichText::new(text).monospace()).wrap());
                        ui.colored_label(error(ui), harm.reason());
                        ui.add_space(4.0);
                    }
                    if r.risky > r.found.len() {
                        ui.weak(crate::said!("… and {} more", r.risky - r.found.len()));
                    }
                });
            ui.weak(if in_transaction && !r.commits {
                "A transaction is open: Rollback undoes this until it is committed."
            } else {
                "NotepadEX cannot undo this."
            });
            ui.add_space(4.0);
            crate::narrow::row(ui, |ui| {
                let label = match r.all {
                    1 => crate::native_lang::ui("Run").into_owned(),
                    n => format!("Run All {n} Statements"),
                };
                if ui.button(label).clicked() {
                    out = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    out = Some(false);
                }
            });
        });
    if !open {
        out = Some(false);
    }
    out
}

/// A value of the grid: its column's name and text. False once closed.
pub fn value(ctx: &Context, name: &str, text: &str) -> bool {
    let mut open = true;
    // more than this is slow to lay out; Copy has it all
    const MAX: usize = 100_000;
    let cut = text.char_indices().nth(MAX).map(|(i, _)| i);
    if crate::os_window::escaped(ctx, egui::Id::unique("db_value")) {
        open = false;
    }
    egui::Window::new(crate::said!("Value of {name}"))
        .id(egui::Id::unique("db_value"))
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .open(&mut open)
        .collapsible(false)
        .default_size([460.0, 260.0])
        .show(ctx, |ui| {
            crate::narrow::row(ui, |ui| {
                if ui.button("Copy").clicked() {
                    ui.ctx().copy_text(text.to_string());
                }
                ui.weak(crate::said!("{} characters", text.chars().count()));
            });
            egui::ScrollArea::both()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut part = &text[..cut.unwrap_or(text.len())];
                    ui.add(
                        TextEdit::multiline(&mut part)
                            .code_editor()
                            .desired_width(f32::INFINITY),
                    );
                    if cut.is_some() {
                        ui.label(RichText::new("… Copy has the rest").weak());
                    }
                });
        });
    open
}

/// A value being changed in a window: `Some(true)` takes it, `Some(false)`
/// leaves the cell as it was.
pub fn edit_value(ctx: &Context, name: &str, e: &mut Editing, note: Option<&str>) -> Option<bool> {
    let mut open = true;
    let mut out = None;
    if crate::os_window::escaped(ctx, egui::Id::unique("db_edit_value")) {
        open = false;
    }
    egui::Window::new(crate::said!("Edit {name}"))
        .id(egui::Id::unique("db_edit_value"))
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .open(&mut open)
        .collapsible(false)
        .default_size([460.0, 260.0])
        .show(ctx, |ui| {
            crate::narrow::row(ui, |ui| {
                if ui.button("Apply").clicked() {
                    out = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    out = Some(false);
                }
                ui.weak("Written to the database when you commit the changes.");
            });
            if let Some(m) = note {
                ui.colored_label(ui.visuals().error_fg_color, m);
            }
            egui::ScrollArea::both()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let r = ui.add(
                        TextEdit::multiline(&mut e.text)
                            .code_editor()
                            .desired_width(f32::INFINITY),
                    );
                    if std::mem::take(&mut e.focus) {
                        r.request_focus();
                    }
                });
        });
    if !open {
        out = Some(false);
    }
    out
}

/// The SQL of a table's changes, before it runs.
pub struct Review {
    /// The results tab the changes are from.
    pub tab: u64,
    pub table: String,
    /// The connection's name.
    pub on: String,
    pub sql: Vec<String>,
    /// They become part of the transaction that is open.
    pub in_transaction: bool,
    pub running: bool,
    pub error: Option<String>,
}

impl Review {
    pub fn text(&self) -> String {
        self.sql.iter().map(|s| format!("{s};\n")).collect()
    }
}

pub enum ReviewAct {
    Commit,
    Document,
    Close,
}

pub fn review(ctx: &Context, r: &Review) -> Option<ReviewAct> {
    // laid out in each frame
    const MAX: usize = 100_000;
    let mut open = true;
    let mut out = None;
    if crate::os_window::escaped(ctx, egui::Id::unique("db_review")) {
        open = false;
    }
    egui::Window::new("Commit Changes")
        .id(egui::Id::unique("db_review"))
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .open(&mut open)
        .collapsible(false)
        .default_size([560.0, 300.0])
        .show(ctx, |ui| {
            let n = r.sql.len();
            ui.label(if n == 1 {
                format!("This statement changes \"{}\" on {}:", r.table, r.on)
            } else {
                format!("These {n} statements change \"{}\" on {}:", r.table, r.on)
            });
            let text = r.text();
            let cut = text.char_indices().nth(MAX).map(|(i, _)| i);
            let below = if r.error.is_some() { 130.0 } else { 70.0 };
            egui::ScrollArea::both()
                .max_height((ui.available_height() - below).max(60.0))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut part = &text[..cut.unwrap_or(text.len())];
                    ui.add(
                        TextEdit::multiline(&mut part)
                            .code_editor()
                            .desired_width(f32::INFINITY),
                    );
                    if cut.is_some() {
                        ui.label(RichText::new("… Open as Document has the rest").weak());
                    }
                });
            ui.weak(if r.in_transaction {
                "A transaction is open: the changes become part of it, and stay only once you commit it."
            } else {
                "All of them are made, or none if one fails."
            });
            if let Some(m) = &r.error {
                egui::ScrollArea::vertical()
                    .id_salt("db_review_error")
                    .max_height(60.0)
                    .show(ui, |ui| ui.colored_label(ui.visuals().error_fg_color, m));
            }
            ui.add_space(4.0);
            crate::narrow::row(ui, |ui| {
                let label = if r.in_transaction { "Run" } else { "Commit" };
                if ui.add_enabled(!r.running, egui::Button::new(label)).clicked() {
                    out = Some(ReviewAct::Commit);
                }
                if ui.button("Copy").clicked() {
                    ui.ctx().copy_text(text.clone());
                }
                if ui.button("Open as Document").clicked() {
                    out = Some(ReviewAct::Document);
                }
                if ui.add_enabled(!r.running, egui::Button::new("Cancel")).clicked() {
                    out = Some(ReviewAct::Close);
                }
                if r.running {
                    ui.busy();
                }
            });
        });
    // what runs is stopped with Stop
    if !open && !r.running {
        out = Some(ReviewAct::Close);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ssh_server_is_checked() {
        let mut e = Edit::new();
        e.config.kind = Kind::Postgres;
        e.config.ssh = " ann@bastion ".into();
        assert_eq!(e.checked().unwrap().ssh, "ann@bastion");
        e.config.ssh = "-oProxyCommand=x".into();
        assert!(e.checked().unwrap_err().contains("not an SSH server"));
    }

    #[test]
    fn what_is_typed_is_checked() {
        let mut e = Edit::new();
        assert!(e.checked().is_err());
        e.config.path = " a.db ".into();
        assert_eq!(e.checked().unwrap().path, "a.db");
        e.config.kind = Kind::MySql;
        for bad in ["x", "0", "70000"] {
            e.port = bad.into();
            assert!(e.checked().is_err());
        }
        e.port = " 3307 ".into();
        assert_eq!(e.checked().unwrap().port(), 3307);
        // the saved password is not shown, only that there is one
        let of = Edit::of(&Saved {
            config: e.checked().unwrap(),
            password_saved: true,
        });
        assert!(of.password.is_empty() && of.had_password);
    }
}
