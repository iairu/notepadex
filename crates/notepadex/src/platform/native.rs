//! The desktop side: native dialogs and the file system.

use crate::app::App;

/// True in the web app.
pub const IS_WEB: bool = false;

/// File > Open: asks for files and opens them.
pub fn open_dialog(app: &mut App) {
    let mut dlg = rfd::FileDialog::new().set_title("Open");
    if let Some(dir) = app.tab().doc.path.as_ref().and_then(|p| p.parent()) {
        dlg = dlg.set_directory(dir);
    }
    for path in dlg.pick_files().unwrap_or_default() {
        app.open_path(&path);
    }
}

/// Opens the files that were dropped onto the window.
pub fn open_dropped(app: &mut App, _ctx: &egui::Context, files: Vec<egui::DroppedFileHandle>) {
    for file in files {
        app.open_path(file.path());
    }
}

/// Saves a document, asking for a file name when it has none or when `ask`
/// is set. Returns false when the user cancelled or it failed.
pub fn save_tab(app: &mut App, index: usize, ask: bool) -> bool {
    let tab = &mut app.tabs[index];
    let result = if tab.doc.path.is_none() || ask {
        let mut dlg = rfd::FileDialog::new()
            .set_title("Save As")
            .set_file_name(tab.name());
        if let Some(dir) = tab.doc.path.as_ref().and_then(|p| p.parent()) {
            dlg = dlg.set_directory(dir);
        }
        match dlg.save_file() {
            Some(path) => tab.doc.save_as(&path),
            None => return false,
        }
    } else {
        tab.doc.save()
    };
    match result {
        Ok(()) => true,
        Err(e) => {
            let name = app.tabs[index].full_name();
            app.dialogs
                .message("Save failed", format!("Cannot save file \"{name}\".\n{e}"));
            false
        }
    }
}

/// File > Save a Copy As.
pub fn save_copy(app: &mut App) {
    let name = app.tab().name();
    if let Some(path) = rfd::FileDialog::new()
        .set_title("Save a Copy As")
        .set_file_name(name)
        .save_file()
    {
        if let Err(e) = app.tab().doc.write_to(&path) {
            app.dialogs.message("Save failed", e.to_string());
        }
    }
}

/// Seconds since 1970-01-01 (UTC until local time zones are wired in).
pub fn clock_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Called once when the program starts, after the command line files were
/// opened.
pub fn startup(_app: &mut App, _ctx: &egui::Context) {}

/// Called once per frame.
pub fn poll(_app: &mut App, _ctx: &egui::Context) {}
