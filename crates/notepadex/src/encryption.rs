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
//! writes to the disk or sends it away: cloud sync of the open documents and
//! moving the tab to another window. Only the session keeps its unsaved text,
//! encrypted with the document's own password ([`Encryption::seal`]). After a
//! restart it waits in the session until that password is entered here; Unlock
//! Unsaved Changes… asks for it again.

use crate::app::App;
use egui::{Align, Layout};
use nex_core::{Document, Encryption};
use nex_session::TabState;
use std::collections::VecDeque;
use std::path::Path;
use std::path::PathBuf;

pub const CMD_SET_PASSWORD: i32 = 905_500;
pub const CMD_REMOVE_PASSWORD: i32 = 905_501;
pub const CMD_UNLOCK_UNSAVED: i32 = 905_502;

pub const MENU_TITLE: &str = "Password Protection";

pub fn handles(id: i32) -> bool {
    (CMD_SET_PASSWORD..=CMD_UNLOCK_UNSAVED).contains(&id)
}

/// The menu's items: title and command.
pub fn menu_items() -> [(&'static str, i32); 3] {
    [
        ("Set Password…", CMD_SET_PASSWORD),
        ("Remove Password", CMD_REMOVE_PASSWORD),
        ("Unlock Unsaved Changes…", CMD_UNLOCK_UNSAVED),
    ]
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("Password Protection: Set Password", CMD_SET_PASSWORD),
        ("Password Protection: Remove Password", CMD_REMOVE_PASSWORD),
        (
            "Password Protection: Unlock Unsaved Changes",
            CMD_UNLOCK_UNSAVED,
        ),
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

/// Remove Password needs a protected document, and Unlock Unsaved Changes…
/// one whose password was not entered.
pub fn enabled(app: &App, id: i32) -> bool {
    match id {
        CMD_REMOVE_PASSWORD => checked(app, CMD_SET_PASSWORD),
        CMD_UNLOCK_UNSAVED => crate::session::waits_for_password(app),
        _ => true,
    }
}

/// A file waiting for its password.
struct Locked {
    /// The file's path (desktop) or name (web app).
    path: PathBuf,
    bytes: Vec<u8>,
    password: String,
    error: Option<String>,
    /// Not the file but its unsaved changes, which the session kept.
    kept: Option<Box<TabState>>,
    /// Asks whether to delete those.
    deleting: bool,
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
    /// A window was open in the last frame: the text gets the keyboard back.
    was_open: bool,
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if id == CMD_UNLOCK_UNSAVED {
        let kept: Vec<TabState> = crate::session::sealed(app).cloned().collect();
        kept.into_iter().for_each(|t| queue_kept(app, t));
        return;
    }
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

/// The bytes of `path` when it is a password-protected file.
#[cfg(target_arch = "wasm32")]
pub fn locked_bytes(path: &Path) -> Option<Vec<u8>> {
    let bytes = nex_core::fs::read(path).ok()?;
    nex_core::age::is_encrypted(&bytes).then_some(bytes)
}

/// The desktop reads the start of the file only, unless it looks encrypted.
#[cfg(not(target_arch = "wasm32"))]
pub fn locked_bytes(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut head = Vec::with_capacity(SNIFF);
    let file = std::fs::File::open(path).ok()?;
    file.take(SNIFF as u64).read_to_end(&mut head).ok()?;
    if !looks_encrypted(&head) {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    nex_core::age::is_encrypted(&bytes).then_some(bytes)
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

/// Asks the password of a file with these bytes, to open it: of its unsaved
/// changes, when the session still has some.
pub fn queue(app: &mut App, path: PathBuf, bytes: Vec<u8>) {
    if app.encryption.locked.iter().any(|l| l.path == path) {
        return;
    }
    let is_it = |t: &&TabState| t.name.as_deref().map(Path::new) == Some(path.as_path());
    let kept = crate::session::sealed(app).find(is_it).cloned();
    if let Some(kept) = kept {
        return queue_kept(app, kept);
    }
    app.encryption.locked.push_back(Locked {
        path,
        bytes,
        password: String::new(),
        error: None,
        kept: None,
        deleting: false,
    });
}

/// Asks the password of unsaved text that the session kept.
pub fn queue_kept(app: &mut App, t: TabState) {
    let is_it = |l: &Locked| l.kept.as_deref() == Some(&t);
    if app.encryption.locked.iter().any(is_it) {
        return;
    }
    app.encryption.locked.push_back(Locked {
        path: PathBuf::from(t.name.as_ref().unwrap_or(&t.untitled)),
        bytes: t.text.clone().unwrap_or_default().into_bytes(),
        password: String::new(),
        error: None,
        kept: Some(Box::new(t)),
        deleting: false,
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
        app.encryption.was_open = true;
        show_choose(app, ctx);
    } else if !app.encryption.locked.is_empty() {
        app.encryption.was_open = true;
        show_unlock(app, ctx);
    } else if app.encryption.was_open {
        // (egui takes the focus from what is behind a modal box)
        if ctx.memory(|m| m.top_modal_layer().is_none()) {
            app.encryption.was_open = false;
            if let Some(tab) = app.tabs.get_mut(app.active) {
                tab.view.focus = true;
            }
        }
        ctx.request_repaint();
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
            .desired_width(crate::narrow::field(ui.ctx(), 220.0)),
    );
    if focus && !r.has_focus() && ui.memory(|m| m.focused().is_none()) {
        r.request_focus();
    }
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        *ok = true;
    }
}

/// What was chosen for unsaved text that the session kept.
enum Choice {
    Open,
    Later,
    /// Asks first.
    Delete,
    DeleteNow,
    Back,
}

fn show_unlock_kept(app: &mut App, ctx: &egui::Context, mut locked: Locked, kept: Box<TabState>) {
    let name = locked.path.file_name().unwrap_or(locked.path.as_os_str());
    let name = name.to_string_lossy().into_owned();
    let mut choice = None;
    egui::Modal::new(egui::Id::unique("nex_unlock_unsaved")).show(ctx, |ui| {
        ui.set_min_width(crate::narrow::width(ui.ctx(), 400.0));
        ui.set_max_width(crate::narrow::width(ui.ctx(), 400.0));
        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let button = |ui: &mut egui::Ui, text: &str| {
            ui.add_sized([75.0, 22.0], egui::Button::new(text))
                .clicked()
        };
        if locked.deleting {
            ui.heading("Delete Unsaved Changes");
            ui.add_space(8.0);
            let mut text =
                format!("The unsaved changes to \"{name}\" cannot be brought back after this.");
            if kept.name.is_some() {
                text.push_str(" The file itself stays as it was saved last.");
            }
            ui.label(text);
            ui.add_space(12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, "Cancel") || escape {
                    choice = Some(Choice::Back);
                }
                if button(ui, "Delete") {
                    choice = Some(Choice::DeleteNow);
                }
            });
            return;
        }
        ui.heading("Unsaved Changes");
        ui.add_space(8.0);
        ui.label(format!(
            "\"{name}\" has unsaved changes, which were kept encrypted. \
             Enter the password it had last to bring them back."
        ));
        ui.add_space(8.0);
        let mut ok = false;
        ui.horizontal(|ui| {
            ui.label("Password");
            password_field(ui, &mut locked.password, true, &mut ok);
        });
        if let Some(e) = &locked.error {
            ui.add_space(4.0);
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.button("Delete Changes…").clicked() {
                choice = Some(Choice::Delete);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, "Later") || escape {
                    choice = Some(Choice::Later);
                }
                ok |= button(ui, "OK");
            });
        });
        if ok && choice.is_none() {
            choice = Some(Choice::Open);
        }
    });
    match choice {
        Some(Choice::Open) if !locked.password.is_empty() => {
            match nex_core::age::decrypt(&locked.bytes, &locked.password) {
                Ok(plain) => {
                    let armor = kept.protected.unwrap_or(false);
                    let encryption = Encryption::new(locked.password.as_str(), armor);
                    wipe(&mut locked.password);
                    crate::session::open_sealed(app, &kept, plain, encryption);
                    return;
                }
                Err(e) => locked.error = Some(e.to_string()),
            }
            wipe(&mut locked.password);
        }
        Some(Choice::Later) => {
            wipe(&mut locked.password);
            app.notify(
                ctx,
                "The changes stay stored. File > Password Protection > Unlock Unsaved Changes brings them back",
            );
            return;
        }
        Some(Choice::Delete) => locked.deleting = true,
        Some(Choice::Back) => locked.deleting = false,
        Some(Choice::DeleteNow) => {
            wipe(&mut locked.password);
            crate::session::forget_sealed(app, &kept);
            // what was saved is still there
            if let (Some(name), false) = (&kept.name, crate::platform::IS_WEB) {
                app.open_path(Path::new(name));
            }
            return;
        }
        Some(Choice::Open) | None => {}
    }
    locked.kept = Some(kept);
    app.encryption.locked.push_front(locked);
}

fn show_unlock(app: &mut App, ctx: &egui::Context) {
    let Some(mut locked) = app.encryption.locked.pop_front() else {
        return;
    };
    if let Some(kept) = locked.kept.take() {
        return show_unlock_kept(app, ctx, locked, kept);
    }
    let name = locked
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| locked.path.display().to_string());
    let (mut ok, mut cancel) = (false, false);
    egui::Modal::new(egui::Id::unique("nex_unlock_file")).show(ctx, |ui| {
        ui.set_min_width(crate::narrow::width(ui.ctx(), 340.0));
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
        ui.set_min_width(crate::narrow::width(ui.ctx(), 380.0));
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
pub(crate) fn wipe(s: &mut String) {
    // SAFETY: zero bytes are valid UTF-8
    for b in unsafe { s.as_bytes_mut() } {
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    s.clear();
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
