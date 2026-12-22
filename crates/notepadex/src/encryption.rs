//! Beyond Notepad++: password-protected files.
//!
//! File > Password Protection > Set Password… encrypts the document with a
//! password each time it is saved, in the age format (`nex_core::age`), so
//! its plain text never reaches the disk; the file opens in `age -d` and
//! `rage -d` too. Opening an age file (from the File menu, the command
//! line, a dropped file, the last session or the web app's file picker)
//! asks for its password first. Remove Password saves it as plain text
//! again.
//!
//! The text of a protected document is kept out of everything else that
//! writes to the disk or sends it away: the session's backup of unsaved
//! text, cloud sync of the open documents, local history and moving the
//! tab to another window.

use crate::app::App;
use egui::{Align, Layout};
use nex_core::{Document, Encryption};
use std::collections::VecDeque;
use std::path::Path;
use std::path::PathBuf;

pub const CMD_SET_PASSWORD: i32 = 905_500;
pub const CMD_REMOVE_PASSWORD: i32 = 905_501;

pub const MENU_TITLE: &str = "Password Protection";

pub fn handles(id: i32) -> bool {
    (CMD_SET_PASSWORD..=CMD_REMOVE_PASSWORD).contains(&id)
}

/// The menu's items: title and command.
pub fn menu_items() -> [(&'static str, i32); 2] {
    [
        ("Set Password…", CMD_SET_PASSWORD),
        ("Remove Password", CMD_REMOVE_PASSWORD),
    ]
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("Password Protection: Set Password", CMD_SET_PASSWORD),
        ("Password Protection: Remove Password", CMD_REMOVE_PASSWORD),
    ]
    .into_iter()
    .map(|(t, id)| (t.to_string(), id))
}

/// Set Password… is checked on a protected document.
pub fn checked(app: &App, id: i32) -> bool {
    id == CMD_SET_PASSWORD
        && !app.tabs.is_empty()
        && app.tabs[crate::views::document_index(app, app.active.min(app.tabs.len() - 1))]
            .doc
            .is_encrypted()
}

/// Remove Password needs a protected document.
pub fn enabled(app: &App, id: i32) -> bool {
    id != CMD_REMOVE_PASSWORD || checked(app, CMD_SET_PASSWORD)
}

/// A file waiting for its password.
struct Locked {
    /// The file's path (desktop) or name (web app).
    path: PathBuf,
    bytes: Vec<u8>,
    password: String,
    error: Option<String>,
}

/// The password being chosen for a tab.
struct Choosing {
    tab: u64,
    password: String,
    confirm: String,
    armor: bool,
    error: Option<String>,
}

#[derive(Default)]
pub struct State {
    /// Encrypted files to unlock, asked one after the other.
    locked: VecDeque<Locked>,
    choosing: Option<Choosing>,
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    let i = app.active.min(app.tabs.len().saturating_sub(1));
    let Some(tab_id) = app.tabs.get(i).map(|t| t.id) else {
        return;
    };
    let tab = &app.tabs[crate::views::document_index(app, i)];
    match id {
        CMD_SET_PASSWORD => {
            let armor = tab.doc.encryption().is_some_and(|e| e.armor);
            app.encryption.choosing = Some(Choosing {
                tab: tab_id,
                password: String::new(),
                confirm: String::new(),
                armor,
                error: None,
            });
        }
        CMD_REMOVE_PASSWORD if tab.doc.is_encrypted() => {
            let d = crate::views::document_index(app, i);
            app.tabs[d].doc.set_encryption(None);
            app.notify(
                ctx,
                "Password removed: the file is saved as plain text from the next save",
            );
        }
        _ => {}
    }
}

/// How many bytes tell whether a file is an age file.
#[cfg(not(target_arch = "wasm32"))]
const SNIFF: usize = 64;

/// Opening `path`: when it is an encrypted file, it waits for its password
/// and true is returned; the caller opens other files as usual.
#[cfg(target_arch = "wasm32")]
pub fn intercept_path(app: &mut App, path: &Path) -> bool {
    match nex_core::fs::read(path) {
        Ok(bytes) if nex_core::age::is_encrypted(&bytes) => {
            queue(app, path.to_path_buf(), bytes);
            true
        }
        _ => false,
    }
}

/// The desktop reads the start of the file only, unless it looks encrypted.
#[cfg(not(target_arch = "wasm32"))]
pub fn intercept_path(app: &mut App, path: &Path) -> bool {
    use std::io::Read;
    let mut head = Vec::with_capacity(SNIFF);
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    if file.take(SNIFF as u64).read_to_end(&mut head).is_err() || !looks_encrypted(&head) {
        return false;
    }
    match std::fs::read(path) {
        Ok(bytes) if nex_core::age::is_encrypted(&bytes) => {
            queue(app, path.to_path_buf(), bytes);
            true
        }
        _ => false,
    }
}

/// The web app opened `name` with these bytes: true when they are
/// encrypted and wait for their password.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn intercept_bytes(app: &mut App, name: &str, bytes: &[u8]) -> bool {
    if !nex_core::age::is_encrypted(bytes) {
        return false;
    }
    queue(app, PathBuf::from(name), bytes.to_vec());
    true
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn looks_encrypted(head: &[u8]) -> bool {
    let trimmed = head
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map_or(&head[..0], |i| &head[i..]);
    head.starts_with(b"age-encryption.org/v1\n")
        || trimmed.starts_with(b"-----BEGIN AGE ENCRYPTED FILE-----")
}

fn queue(app: &mut App, path: PathBuf, bytes: Vec<u8>) {
    if app.encryption.locked.iter().any(|l| l.path == path) {
        return;
    }
    app.encryption.locked.push_back(Locked {
        path,
        bytes,
        password: String::new(),
        error: None,
    });
}

/// Opens a file that was unlocked.
fn open_unlocked(app: &mut App, path: PathBuf, mut doc: Document) {
    doc.path = Some(path.clone());
    if crate::platform::IS_WEB {
        app.push_opened(doc);
        return;
    }
    crate::file_prefs::opened_encoding(app, &mut doc);
    crate::file_prefs::opened(app, &path);
    app.push_opened(doc);
    let index = app.active;
    crate::cmdline::opened(app, index);
}

/// The password windows.
pub fn show(app: &mut App, ctx: &egui::Context) {
    if app.encryption.choosing.is_some() {
        show_choose(app, ctx);
    } else if !app.encryption.locked.is_empty() {
        show_unlock(app, ctx);
    }
}

fn buttons(ui: &mut egui::Ui, ok: &mut bool, cancel: &mut bool) {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if ui
            .add_sized([75.0, 22.0], egui::Button::new("Cancel"))
            .clicked()
            || ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            *cancel = true;
        }
        if ui
            .add_sized([75.0, 22.0], egui::Button::new("OK"))
            .clicked()
        {
            *ok = true;
        }
    });
}

fn password_field(ui: &mut egui::Ui, value: &mut String, focus: bool, ok: &mut bool) {
    let r = ui.add(
        egui::TextEdit::singleline(value)
            .password(true)
            .desired_width(220.0),
    );
    if focus && !r.has_focus() && ui.memory(|m| m.focused().is_none()) {
        r.request_focus();
    }
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        *ok = true;
    }
}

fn show_unlock(app: &mut App, ctx: &egui::Context) {
    let Some(mut locked) = app.encryption.locked.pop_front() else {
        return;
    };
    let name = locked
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| locked.path.display().to_string());
    let (mut ok, mut cancel) = (false, false);
    egui::Modal::new(egui::Id::unique("nex_unlock_file")).show(ctx, |ui| {
        ui.set_min_width(340.0);
        ui.heading("Password Protected File");
        ui.add_space(8.0);
        ui.label(format!(
            "\"{name}\" is encrypted. Enter its password to open it."
        ));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label("Password");
            password_field(ui, &mut locked.password, true, &mut ok);
        });
        if let Some(e) = &locked.error {
            ui.add_space(4.0);
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        ui.add_space(12.0);
        buttons(ui, &mut ok, &mut cancel);
    });
    if cancel {
        // the next file, if any, is asked for
        return;
    }
    if ok && !locked.password.is_empty() {
        match Document::from_encrypted(&locked.bytes, &locked.password) {
            Ok(doc) => {
                let path = std::mem::take(&mut locked.path);
                open_unlocked(app, path, doc);
                wipe(&mut locked.password);
                return;
            }
            Err(e) => {
                locked.error = Some(e.to_string());
                wipe(&mut locked.password);
            }
        }
    }
    app.encryption.locked.push_front(locked);
}

fn show_choose(app: &mut App, ctx: &egui::Context) {
    let Some(mut c) = app.encryption.choosing.take() else {
        return;
    };
    let Some(index) = app.tabs.iter().position(|t| t.id == c.tab) else {
        return;
    };
    let protected = app.tabs[crate::views::document_index(app, index)]
        .doc
        .is_encrypted();
    let name = app.tabs[index].name();
    let (mut ok, mut cancel) = (false, false);
    egui::Modal::new(egui::Id::unique("nex_set_password")).show(ctx, |ui| {
        ui.set_min_width(380.0);
        ui.heading(if protected {
            "Change Password"
        } else {
            "Set Password"
        });
        ui.add_space(8.0);
        ui.label(format!(
            "\"{name}\" will be saved encrypted with this password (age format). \
             Without the password the file cannot be opened again."
        ));
        ui.add_space(8.0);
        egui::Grid::new("nex_set_password_grid")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label("Password");
                password_field(ui, &mut c.password, true, &mut ok);
                ui.end_row();
                ui.label("Confirm");
                password_field(ui, &mut c.confirm, false, &mut ok);
                ui.end_row();
            });
        ui.add_space(4.0);
        ui.checkbox(&mut c.armor, "Save as text (ASCII armor)");
        if let Some(e) = &c.error {
            ui.add_space(4.0);
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        ui.add_space(12.0);
        buttons(ui, &mut ok, &mut cancel);
    });
    if cancel {
        wipe(&mut c.password);
        wipe(&mut c.confirm);
        return;
    }
    if ok {
        if c.password.is_empty() {
            c.error = Some("The password cannot be empty.".into());
        } else if c.password != c.confirm {
            c.error = Some("The passwords do not match.".into());
            wipe(&mut c.confirm);
        } else {
            let d = crate::views::document_index(app, index);
            app.tabs[d]
                .doc
                .set_encryption(Some(Encryption::new(c.password.as_str(), c.armor)));
            wipe(&mut c.password);
            wipe(&mut c.confirm);
            app.notify(ctx, "Password set: the file is encrypted when it is saved");
            return;
        }
    }
    app.encryption.choosing = Some(c);
}

/// Overwrites a password typed into a field before it is dropped.
fn wipe(s: &mut String) {
    // SAFETY: zero bytes are valid UTF-8
    for b in unsafe { s.as_bytes_mut() } {
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    s.clear();
}

/// Restoring the last session: a protected file asks for its password
/// instead of opening. True when `name` waits for it.
#[cfg(not(target_arch = "wasm32"))]
pub fn intercept_session(app: &mut App, name: &str) -> bool {
    intercept_path(app, Path::new(name))
}

#[cfg(target_arch = "wasm32")]
pub fn intercept_session(_app: &mut App, _name: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_age_files() {
        assert!(looks_encrypted(b"age-encryption.org/v1\n-> scrypt"));
        assert!(looks_encrypted(
            b"\n  -----BEGIN AGE ENCRYPTED FILE-----\nYWdl"
        ));
        assert!(!looks_encrypted(b"hello age-encryption.org/v1\n"));
        assert!(!looks_encrypted(b""));
    }
}
