//! File menu and tab context menu commands beyond opening, saving and
//! closing: Open Containing Folder, Open in Default Viewer, Rename, Move to
//! Recycle Bin, Load / Save Session, Pin Tab and Close All but Pinned.

use crate::app::App;
use crate::resources::cmd::*;
use egui::{Align, Layout};

/// A question waiting for the user: a name to type or a yes / no.
pub enum Ask {
    /// Rename Current Tab (a document without a file).
    RenameTab { tab: u64, value: String },
    /// Move to Recycle Bin.
    Delete { tab: u64 },
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) -> bool {
    match id {
        IDM_FILE_OPEN_FOLDER => {
            if let Some(path) = app.tab().doc.path.clone() {
                if let Err(e) = crate::platform::reveal_in_file_manager(&path) {
                    app.notify(ctx, format!("Open Containing Folder: {e}"));
                }
            }
        }
        IDM_FILE_OPEN_CMD | IDM_FILE_OPEN_POWERSHELL => {
            let dir = current_dir(app);
            if let Err(e) = crate::platform::open_terminal(&dir, id == IDM_FILE_OPEN_POWERSHELL) {
                app.notify(ctx, format!("Open Containing Folder: {e}"));
            }
        }
        IDM_FILE_OPEN_DEFAULT_VIEWER => {
            if let Some(path) = app.tab().doc.path.clone() {
                if let Err(e) = crate::platform::open_with_system(&path.display().to_string()) {
                    app.dialogs.message(
                        "ShellExecute - ERROR",
                        format!(
                            "{e}\nAn attempt was made to execute the below command.\n\
                             ----------------------------------------------------------\n\
                             Command: {}\n\
                             ----------------------------------------------------------",
                            path.display()
                        ),
                    );
                }
            }
        }
        IDM_FILE_RENAME => rename(app, ctx),
        IDM_FILE_DELETE => {
            let (id, path) = (app.tab().id, app.tab().doc.path.clone());
            if path
                .as_ref()
                .is_some_and(|p| crate::drives::refuses(app, p))
            {
                return true;
            }
            if path.is_some_and(|p| crate::drives::exists(&p) == Some(true)) {
                app.ask = Some(Ask::Delete { tab: id });
            }
        }
        IDM_FILE_CLOSEALL_BUT_PINNED => {
            let ids: Vec<u64> = app
                .tabs
                .iter()
                .filter(|t| !t.pinned)
                .map(|t| t.id)
                .collect();
            app.request_close(ids);
        }
        IDM_PINTAB => {
            let i = app.active;
            toggle_pin(app, i);
        }
        IDM_FILE_LOADSESSION => load_session(app),
        IDM_FILE_SAVESESSION => save_session(app, ctx),
        _ => return false,
    }
    true
}

/// The document's folder, or the working directory.
fn current_dir(app: &mut App) -> std::path::PathBuf {
    app.tab()
        .doc
        .path
        .as_ref()
        .and_then(|p| p.parent())
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default()
}

/// Pins or unpins a tab. Pinned tabs stay at the start of the tab bar,
/// in the order they were pinned.
pub fn toggle_pin(app: &mut App, index: usize) {
    if index >= app.tabs.len() {
        return;
    }
    app.tabs[index].pinned = !app.tabs[index].pinned;
    // pinned ones first, the others after them in the same order
    let after_pinned = app
        .tabs
        .iter()
        .enumerate()
        .filter(|(i, t)| t.pinned && *i != index)
        .count();
    // pinned: the end of the pinned tabs; unpinned: the first unpinned place
    app.move_tab(index, after_pinned.min(app.tabs.len() - 1));
}

fn rename(app: &mut App, ctx: &egui::Context) {
    let path = app.tab().doc.path.clone();
    if path.is_some_and(|p| crate::drives::refuses(app, &p)) {
        return;
    }
    let tab = app.tab();
    let id = tab.id;
    match tab.doc.path.clone() {
        Some(old) if crate::drives::exists(&old) == Some(true) => {
            #[cfg(not(target_arch = "wasm32"))]
            {
                let mut dlg = rfd::FileDialog::new().set_title("Rename");
                if let Some(dir) = old.parent() {
                    dlg = dlg.set_directory(dir);
                }
                if let Some(name) = old.file_name() {
                    dlg = dlg.set_file_name(name.to_string_lossy());
                }
                if let Some(new) = dlg.save_file() {
                    if new == old {
                        return;
                    }
                    let moved = std::fs::rename(&old, &new).or_else(|_| {
                        // another drive: copy, then remove the old file
                        nex_core::safe_write::copy(&old, &new)
                            .and_then(|()| std::fs::remove_file(&old))
                    });
                    match moved {
                        Ok(()) => {
                            crate::folder_ops::moved(app, &old, &new);
                            app.syntax.forget(id);
                        }
                        Err(e) => app.dialogs.message("Rename failed", e.to_string()),
                    }
                }
            }
            let _ = ctx;
        }
        // no file (yet): only the tab gets the new name
        _ => {
            let value = tab.name();
            app.ask = Some(Ask::RenameTab { tab: id, value });
        }
    }
}

// ----- sessions ----------------------------------------------------------

/// Opens the files of a Notepad++ `session.xml` with their state (see
/// [`crate::session::load_npp_xml`]): how many documents opened.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn open_session(app: &mut App, xml: &str) -> usize {
    crate::session::load_npp_xml(app, xml).unwrap_or(0)
}

#[cfg(not(target_arch = "wasm32"))]
fn load_session(app: &mut App) {
    let Some(path) = rfd::FileDialog::new()
        .set_title("Open Session File")
        .add_filter("All types", &["*"])
        .add_filter("Session file", &[crate::prefs::session_ext(app).as_str()])
        .pick_file()
    else {
        return;
    };
    match std::fs::read_to_string(&path) {
        Ok(xml) => {
            if crate::session::load_npp_xml(app, &xml).is_none() {
                app.dialogs.message(
                    "Could not load session",
                    format!(
                        "Session file is either corrupted or not valid: {}",
                        path.display()
                    ),
                );
            }
        }
        Err(e) => app.dialogs.message("Could not load session", e.to_string()),
    }
}

#[cfg(target_arch = "wasm32")]
fn load_session(app: &mut App) {
    app.dialogs.message(
        "Load Session",
        "A session lists files by their paths on disk, which the web app cannot open.",
    );
}

fn save_session(app: &mut App, ctx: &egui::Context) {
    let xml = crate::session::to_npp_xml(app);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = ctx;
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Save Session File")
            .add_filter("Session file", &[crate::prefs::session_ext(app).as_str()])
            .add_filter("All types", &["*"])
            .save_file()
        {
            if let Err(e) = nex_core::safe_write::write(&path, xml) {
                app.dialogs.message("Save Session", e.to_string());
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ctx;
        crate::platform::download("session.xml", xml.as_bytes());
    }
}

// ----- the questions ---------------------------------------------------------

/// Shows the question that is waiting, if any.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(ask) = app.ask.take() else { return };
    let mut keep = true;
    match ask {
        Ask::RenameTab { tab, mut value } => {
            let mut ok = false;
            crate::a11y::modal(ctx, egui::Id::unique("rename_tab"), |ui| {
                ui.set_min_width(crate::narrow::width(ui.ctx(), 320.0));
                ui.heading("Rename Current Tab");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label("New name");
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut value)
                            .desired_width(crate::narrow::field(ui.ctx(), 220.0)),
                    );
                    r.request_focus();
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        ok = true;
                    }
                });
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_sized([75.0, 22.0], egui::Button::new("Cancel"))
                        .clicked()
                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                    {
                        keep = false;
                    }
                    if ui
                        .add_sized([75.0, 22.0], egui::Button::new("OK"))
                        .clicked()
                    {
                        ok = true;
                    }
                });
            });
            if ok {
                keep = false;
                let name = value.trim().to_string();
                let reserved = |c: char| "\\/:*?\"<>|".contains(c);
                if name.is_empty() {
                    app.dialogs.message(
                        "Rename failed",
                        "The specified name cannot be empty, or it cannot contain only space(s) or TAB(s).",
                    );
                } else if name.contains(reserved) {
                    app.dialogs.message(
                        "Rename failed",
                        "The name cannot contain \\ / : * ? \" < > |",
                    );
                } else if app.tabs.iter().any(|t| t.id != tab && t.name() == name) {
                    app.dialogs.message(
                        "Rename failed",
                        "The specified name is already in use on another tab.",
                    );
                } else if let Some(t) = app.tabs.iter_mut().find(|t| t.id == tab) {
                    if t.doc.path.is_some() {
                        // a document of the web app: its name is its path
                        t.doc.path = Some(std::path::PathBuf::from(&name));
                    } else {
                        t.untitled = name;
                        // its name no longer follows its first line
                        app.file_prefs.renamed.insert(tab);
                    }
                }
            }
            if keep {
                app.ask = Some(Ask::RenameTab { tab, value });
            }
        }
        Ask::Delete { tab } => {
            let path = app
                .tabs
                .iter()
                .find(|t| t.id == tab)
                .and_then(|t| t.doc.path.clone());
            let Some(path) = path else { return };
            let mut answer = None;
            crate::a11y::modal(ctx, egui::Id::unique("delete_file"), |ui| {
                ui.set_min_width(crate::narrow::width(ui.ctx(), 320.0));
                ui.heading("Delete file");
                ui.add_space(8.0);
                ui.label(format!(
                    "The file \"{}\"\nwill be moved to your Recycle Bin and this document will be closed.\nContinue?",
                    path.display()
                ));
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_sized([75.0, 22.0], egui::Button::new("Cancel"))
                        .clicked()
                        || ui.input(|i| i.key_pressed(egui::Key::Escape))
                    {
                        answer = Some(false);
                    }
                    if ui
                        .add_sized([75.0, 22.0], egui::Button::new("OK"))
                        .clicked()
                    {
                        answer = Some(true);
                    }
                });
            });
            match answer {
                Some(true) => {
                    crate::saving::wait_all(app);
                    match crate::platform::move_to_trash(&path) {
                        Ok(()) => app.remove_tab(tab),
                        Err(e) => app
                            .dialogs
                            .message("Delete File", format!("Delete File failed\n{e}")),
                    }
                }
                Some(false) => {}
                None => app.ask = Some(Ask::Delete { tab }),
            }
        }
    }
}
