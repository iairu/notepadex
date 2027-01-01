//! The server browser: File > Open from Server (SFTP) and Save to Server
//! (SFTP).

use super::conn::{self, Job};
use super::proto::{self, Entry};
use super::{Server, CMD_OPEN_FOLDER, CMD_SAVE};
use crate::app::App;
use crate::motion::UiExt as _;
use crate::scroll_menu::UiExt as _;
use serde_json::{json, Value};

/// Servers remembered (without passwords), newest first.
const RECENT_FILE: &str = "sftpServers.json";
const MAX_RECENT: usize = 10;

#[derive(Default)]
pub struct Window {
    pub open: bool,
    /// Save to Server: the active document goes to the folder shown.
    save_mode: bool,
    /// Open Remote Folder: the folder shown (or selected) goes in the
    /// Explorer.
    folder_mode: bool,
    server_text: String,
    password: String,
    /// The server listed.
    pub server: Option<Server>,
    /// The folder listed, and what the path box says.
    dir: String,
    path_text: String,
    entries: Vec<Entry>,
    selected: Option<String>,
    file_name: String,
    status: String,
    error: bool,
    /// The server refused the login: the password box is pointed at.
    want_password: bool,
    /// (server, last folder), newest first.
    recent: Option<Vec<(String, String)>>,
}

impl Window {
    pub fn set_status(&mut self, text: String, error: bool) {
        self.status = text;
        self.error = error;
    }

    pub fn failed(&mut self, server: &Server, text: &str, auth: bool) {
        if self.server.as_ref() == Some(server) {
            self.set_status(text.to_string(), true);
            self.want_password |= auth;
        }
    }

    fn recent(&mut self) -> &mut Vec<(String, String)> {
        self.recent.get_or_insert_with(|| {
            let path = crate::app::config_dir().join(RECENT_FILE);
            std::fs::read_to_string(path)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .and_then(|v| v.get("servers").and_then(Value::as_array).cloned())
                .unwrap_or_default()
                .iter()
                .filter_map(|s| {
                    Some((
                        s.get("server")?.as_str()?.to_string(),
                        s.get("dir")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    ))
                })
                .collect()
        })
    }

    fn remember(&mut self, server: &Server, dir: &str) {
        let name = server.to_string();
        let list = self.recent();
        list.retain(|(s, _)| *s != name);
        list.insert(0, (name, dir.to_string()));
        list.truncate(MAX_RECENT);
        let servers: Vec<Value> = list
            .iter()
            .map(|(s, d)| json!({ "server": s, "dir": d }))
            .collect();
        let dir = crate::app::config_dir();
        let _ = std::fs::create_dir_all(&dir);
        let _ = nex_core::safe_write::write(
            dir.join(RECENT_FILE),
            serde_json::to_string_pretty(&json!({ "servers": servers })).unwrap_or_default(),
        );
    }

    fn last_dir(&mut self, server: &Server) -> String {
        let name = server.to_string();
        self.recent()
            .iter()
            .find(|(s, _)| *s == name)
            .map(|(_, d)| d.clone())
            .unwrap_or_default()
    }
}

pub fn run(app: &mut App, _ctx: &egui::Context, id: i32) {
    let w = &mut app.sftp.ui;
    w.open = true;
    w.save_mode = id == CMD_SAVE;
    w.folder_mode = id == CMD_OPEN_FOLDER;
    if app.tabs.is_empty() {
        return;
    }
    let tab = &app.tabs[app.active.min(app.tabs.len() - 1)];
    let remote = tab.doc.path.as_deref().and_then(super::remote_file);
    if w.save_mode {
        w.file_name = remote
            .as_ref()
            .map(|(_, p)| p.rsplit('/').next().unwrap_or("").to_string())
            .unwrap_or_else(|| tab.name());
    }
    // the server and folder of the active document, else the last one
    let target = match remote {
        Some((server, path)) => Some((server, proto::parent(&path))),
        None if w.server.is_none() => w
            .recent()
            .first()
            .cloned()
            .and_then(|(s, d)| Some((Server::parse(&s)?, d))),
        None => None,
    };
    if let Some((server, dir)) = target {
        w.server_text = server.to_string();
        if w.server.as_ref() != Some(&server) || w.dir != dir {
            w.server = Some(server.clone());
            list(app, server, dir);
        }
    }
}

pub fn dev_open(app: &mut App, server: &str) {
    app.sftp.ui.open = true;
    app.sftp.ui.server_text = server.to_string();
    if let Some(s) = Server::parse(server) {
        app.sftp.ui.server_text = s.to_string();
        let dir = super::parse_url(server).map(|(_, p)| p).unwrap_or_default();
        list(app, s, dir);
    }
}

pub fn dev_folder_mode(app: &mut App) {
    app.sftp.ui.folder_mode = true;
}

fn list(app: &mut App, server: Server, dir: String) {
    let w = &mut app.sftp.ui;
    w.set_status(crate::said!("Listing {}...", server.url(&dir)), false);
    w.server = Some(server.clone());
    app.sftp.conns.send(&server, Job::List(dir));
}

/// A folder listing came.
pub fn listed(app: &mut App, server: &Server, dir: String, mut entries: Vec<Entry>) {
    entries.sort_by(|a, b| {
        b.attrs
            .is_dir()
            .cmp(&a.attrs.is_dir())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let w = &mut app.sftp.ui;
    w.remember(server, &dir);
    w.path_text = dir.clone();
    w.dir = dir;
    w.entries = entries;
    w.selected = None;
    w.want_password = false;
    w.set_status(String::new(), false);
}

fn size_text(n: u64) -> String {
    match n {
        n if n < 1024 => format!("{n} B"),
        n if n < 1024 * 1024 => format!("{:.1} KB", n as f64 / 1024.0),
        n => format!("{:.1} MB", n as f64 / (1024.0 * 1024.0)),
    }
}

enum Action {
    Connect,
    Go(String),
    Open(String),
    SaveHere,
    OpenFolder(String),
}

/// How far the large files on their way are.
pub fn transfers(app: &App, ctx: &egui::Context) {
    let list = app.sftp.conns.transfers();
    if list.is_empty() {
        return;
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(200));
    crate::tab_order::by_itself(ctx, egui::Id::unique("sftp_transfers"));
    egui::Window::new("File transfers")
        .id(egui::Id::unique("sftp_transfers"))
        .anchor(egui::Align2::RIGHT_BOTTOM, [-24.0, -40.0])
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.set_width(crate::narrow::width(ui.ctx(), 340.0));
            for t in list {
                let (done, size) = t.progress();
                let what = if t.upload { "Saving" } else { "Opening" };
                let name = t.name.rsplit('/').next().unwrap_or(&t.name);
                ui.add(egui::Label::new(format!("{what} {name}")).truncate())
                    .on_hover_text(&t.name);
                ui.horizontal(|ui| {
                    // a save cut short would leave half a file there
                    let room = if t.upload { 0.0 } else { 70.0 };
                    ui.add(
                        egui::ProgressBar::new(done as f32 / size.max(1) as f32)
                            .desired_width(ui.available_width() - room)
                            .fill(app.theme.accent.gamma_multiply(0.6))
                            .text(format!("{} of {}", size_text(done), size_text(size))),
                    );
                    if !t.upload && ui.button("Cancel").clicked() {
                        t.cancel();
                    }
                });
            }
        });
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    if !app.sftp.ui.open {
        return;
    }
    let mut open = true;
    let mut action = None;
    let busy = app.sftp.conns.busy > 0;
    let title = if app.sftp.ui.save_mode {
        "Save to Server (SFTP)"
    } else if app.sftp.ui.folder_mode {
        "Open Remote Folder (SSH)"
    } else {
        "Open from Server (SFTP)"
    };
    let w = &mut app.sftp.ui;
    if crate::os_window::escaped(ctx, egui::Id::unique("sftp_browser")) {
        open = false;
    }
    egui::Window::new(title)
        .id(egui::Id::unique("sftp_browser"))
        .open(&mut open)
        .default_size([620.0, 460.0])
        .collapsible(false)
        .show(ctx, |ui| {
            egui::Grid::new("sftp_login").num_columns(2).show(ui, |ui| {
                ui.label("Server:");
                ui.horizontal(|ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut w.server_text)
                            .hint_text("user@host:port, or a Host of ~/.ssh/config")
                            .desired_width(crate::narrow::field(ui.ctx(), 300.0)),
                    );
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        action = Some(Action::Connect);
                    }
                    let recent = w.recent().clone();
                    ui.add_enabled_ui(!recent.is_empty(), |ui| {
                        ui.scroll_menu_button("Recent ⏷", |ui| {
                            for (s, _) in &recent {
                                if ui.button(s).clicked() {
                                    w.server_text = s.clone();
                                    action = Some(Action::Connect);
                                    ui.close();
                                }
                            }
                        });
                    });
                });
                ui.end_row();
                ui.label("Password:");
                ui.horizontal(|ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut w.password)
                            .password(true)
                            .hint_text("only if keys and the SSH agent are not enough")
                            .desired_width(crate::narrow::field(ui.ctx(), 300.0)),
                    );
                    if w.want_password {
                        r.request_focus();
                        w.want_password = false;
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        action = Some(Action::Connect);
                    }
                    if ui.button("Connect").clicked() {
                        action = Some(Action::Connect);
                    }
                    if busy {
                        ui.busy();
                    }
                });
                ui.end_row();
            });
            ui.separator();
            let connected = w.server.is_some() && !w.dir.is_empty();
            ui.add_enabled_ui(connected, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("⬆").on_hover_text("Up one folder").clicked() {
                        action = Some(Action::Go(proto::parent(&w.dir)));
                    }
                    if ui.button("⟳").on_hover_text("Refresh").clicked() {
                        action = Some(Action::Go(w.dir.clone()));
                    }
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut w.path_text)
                            .desired_width(ui.available_width()),
                    );
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        action = Some(Action::Go(w.path_text.clone()));
                    }
                });
                let list_height = (ui.available_height() - 70.0).max(120.0);
                egui::ScrollArea::vertical()
                    .max_height(list_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Grid::new("sftp_entries")
                            .num_columns(3)
                            .striped(true)
                            .min_col_width(60.0)
                            .show(ui, |ui| {
                                for e in &w.entries {
                                    let dir = e.attrs.is_dir();
                                    let icon = if dir { "🗀" } else { "🗋" };
                                    let selected = w.selected.as_deref() == Some(&e.name);
                                    let r = ui.selectable_label(selected, format!("{icon} {}", e.name));
                                    if r.clicked() {
                                        w.selected = Some(e.name.clone());
                                        if !dir {
                                            w.file_name = e.name.clone();
                                        }
                                    }
                                    if r.double_clicked() && (dir || !w.folder_mode) {
                                        let path = proto::join(&w.dir, &e.name);
                                        action = Some(if dir {
                                            Action::Go(path)

                                        } else if w.save_mode {
                                            w.file_name = e.name.clone();
                                            Action::SaveHere
                                        } else {
                                            Action::Open(path)
                                        });
                                    }
                                    ui.label(if dir {
                                        String::new()
                                    } else {
                                        e.attrs.size.map(size_text).unwrap_or_default()
                                    });
                                    ui.label(
                                        e.attrs
                                            .mtime
                                            .map(|t| crate::file_prefs::when(i64::from(t) * 1000))
                                            .unwrap_or_default(),
                                    );
                                    ui.end_row();
                                }
                            });
                    });
                ui.separator();
                if w.folder_mode {
                    // the folder selected, else the one shown
                    let folder = w
                        .selected
                        .as_ref()
                        .filter(|n| w.entries.iter().any(|e| &e.name == *n && e.attrs.is_dir()))
                        .map(|n| proto::join(&w.dir, n))
                        .unwrap_or_else(|| w.dir.clone());
                    ui.horizontal(|ui| {
                        ui.label("Folder:");
                        ui.monospace(&folder);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .button("Open Folder")
                                .on_hover_text("Opens it in the Explorer; the terminal, git and language servers of its files run on the server")
                                .clicked()
                            {
                                action = Some(Action::OpenFolder(folder.clone()));
                            }
                        });
                    });
                    return;
                }
                ui.horizontal(|ui| {
                    ui.label("File name:");
                    let r = ui.add(egui::TextEdit::singleline(&mut w.file_name).desired_width(crate::narrow::field(ui.ctx(), 240.0)));
                    let name = w.file_name.trim().to_string();
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let can = !name.is_empty() && !name.contains('/') || name.starts_with('/');
                    if w.save_mode {
                        if ui.add_enabled(can, egui::Button::new("Save Here")).clicked() || (enter && can) {
                            action = Some(Action::SaveHere);
                        }
                    } else if ui.add_enabled(can, egui::Button::new("Open")).clicked() || (enter && can) {
                        let path = if name.starts_with('/') {
                            name.clone()
                        } else {
                            proto::join(&w.dir, &name)
                        };
                        action = Some(Action::Open(path));
                    }
                });
            });
            if !w.status.is_empty() {
                let colour = if w.error {
                    ui.visuals().error_fg_color
                } else {
                    ui.visuals().weak_text_color()
                };
                ui.colored_label(colour, &w.status);
            } else if !connected {
                ui.label(
                    "Files are opened over the system's ssh: keys, the SSH agent and ~/.ssh/config work as in a terminal.",
                );
            }
        });
    if !open {
        app.sftp.ui.open = false;
        app.sftp.ui.password.clear();
    }
    match action {
        Some(Action::Connect) => {
            let w = &mut app.sftp.ui;
            match Server::parse(&w.server_text) {
                Some(server) => {
                    let password = w.password.clone();
                    app.sftp.conns.connect(&server, &password);
                    // a URL with a path goes to that folder
                    let dir = super::parse_url(&w.server_text)
                        .map(|(_, p)| p)
                        .unwrap_or_else(|| w.last_dir(&server));
                    w.server_text = server.to_string();
                    w.entries.clear();
                    w.dir.clear();
                    list(app, server, dir);
                }
                None => w.set_status(
                    "Type a server: user@host, user@host:port or a Host of ~/.ssh/config".into(),
                    true,
                ),
            }
        }
        Some(Action::Go(dir)) => {
            if let Some(server) = app.sftp.ui.server.clone() {
                list(app, server, dir);
            }
        }
        Some(Action::Open(path)) => {
            if let Some(server) = app.sftp.ui.server.clone() {
                conn::download(app, server, path, true);
            }
        }
        Some(Action::SaveHere) => save_here(app, ctx),
        Some(Action::OpenFolder(path)) => {
            if let Some(server) = app.sftp.ui.server.clone() {
                crate::remote::open_folder(app, &server, &path);
                app.notify(ctx, format!("Opened {} in the Explorer", server.url(&path)));
                app.sftp.ui.open = false;
                app.sftp.ui.password.clear();
            }
        }
        None => {}
    }
}

/// Save to Server: the active document becomes the local copy of a file
/// in the folder shown, and is sent.
fn save_here(app: &mut App, ctx: &egui::Context) {
    let w = &app.sftp.ui;
    let (Some(server), false) = (w.server.clone(), app.tabs.is_empty()) else {
        return;
    };
    let name = w.file_name.trim().to_string();
    let remote = if name.starts_with('/') {
        name.clone()
    } else {
        proto::join(&w.dir, &name)
    };
    let exists = w
        .entries
        .iter()
        .any(|e| e.name == name && !e.attrs.is_dir());
    if exists {
        let yes = rfd::MessageDialog::new()
            .set_title("Save to Server")
            .set_description(format!(
                "{}\nalready exists.\n\nDo you want to replace it?",
                server.url(&remote)
            ))
            .set_level(rfd::MessageLevel::Warning)
            .set_buttons(rfd::MessageButtons::YesNo)
            .show();
        if yes != rfd::MessageDialogResult::Yes {
            return;
        }
    }
    crate::saving::wait_all(app);
    let local = super::local_path(&super::cache_root(), &server, &remote);
    let index = app.active.min(app.tabs.len() - 1);
    let result = local
        .parent()
        .map(std::fs::create_dir_all)
        .unwrap_or(Ok(()))
        .and_then(|_| {
            crate::csv_view::excel::saved_to(app, index, &local, |doc| doc.save_as(&local))
        });
    if result.is_ok() {
        crate::csv_view::excel::became(app, index);
    }
    if let Err(e) = result {
        app.dialogs.message(
            "Save to server failed",
            format!("Cannot write the copy \"{}\".\n{e}", local.display()),
        );
        return;
    }
    let id = app.tabs[index].id;
    app.watch.synced(id, local.clone());
    app.sftp.kept.set_stamp(&local, None);
    conn::upload(app, server, remote, local, true);
    app.sftp.ui.open = false;
    app.sftp.ui.password.clear();
    ctx.request_repaint();
}
