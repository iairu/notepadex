//! Beyond Notepad++: Folder as Workspace makes, renames and deletes files
//! and folders, as Zed's project panel does, and colours them by their
//! git status. Notepad++'s panel only browses.

use crate::app::App;
use egui::{Align, Color32, Layout, Ui};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// What a context menu of the tree asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    NewFile(PathBuf),
    NewFolder(PathBuf),
    Rename(PathBuf),
    Delete(PathBuf),
    CopyPath(PathBuf),
    CopyName(PathBuf),
    Terminal(PathBuf),
    Reveal(PathBuf),
}

/// The question a file operation asks: a name, or whether to delete.
#[derive(Debug, Clone)]
pub struct Edit {
    action: Action,
    text: String,
    error: Option<String>,
    focus: bool,
}

/// The context menu of a file or folder (`dir`) of the tree.
pub fn context_menu(ui: &mut Ui, path: &Path, dir: bool, out: &mut Option<Action>) {
    let mut pick = |ui: &mut Ui, label: &str, a: Action| {
        if ui.button(label).clicked() {
            *out = Some(a);
            ui.close();
        }
    };
    let folder = if dir {
        path.to_path_buf()
    } else {
        path.parent().unwrap_or(path).to_path_buf()
    };
    pick(ui, "New File...", Action::NewFile(folder.clone()));
    pick(ui, "New Folder...", Action::NewFolder(folder.clone()));
    ui.separator();
    pick(ui, "Rename...", Action::Rename(path.to_path_buf()));
    pick(ui, "Delete", Action::Delete(path.to_path_buf()));
    ui.separator();
    pick(ui, "Copy Path", Action::CopyPath(path.to_path_buf()));
    pick(ui, "Copy File Name", Action::CopyName(path.to_path_buf()));
    ui.separator();
    pick(ui, "Open Terminal Here", Action::Terminal(folder.clone()));
    pick(ui, "Reveal in File Manager", Action::Reveal(folder));
}

/// Starts what a context menu asked for.
pub fn start(app: &mut App, ctx: &egui::Context, action: Action) {
    match action {
        Action::CopyPath(p) => ctx.copy_text(p.display().to_string()),
        Action::CopyName(p) => ctx.copy_text(file_name(&p)),
        Action::Terminal(dir) => crate::terminal::open_in(app, ctx, dir),
        Action::Reveal(dir) => {
            if let Err(e) = crate::platform::open_with_system(&dir.display().to_string()) {
                app.notify(ctx, e.to_string());
            }
        }
        a => {
            let text = match &a {
                Action::Rename(p) => file_name(p),
                _ => String::new(),
            };
            app.panels.fs_edit = Some(Edit {
                action: a,
                text,
                error: None,
                focus: true,
            });
        }
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// Whether `name` can name a file in a folder.
pub fn valid_name(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." {
        return Err("Type a name.".into());
    }
    if name
        .chars()
        .any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') || c < ' ')
    {
        return Err("A name cannot hold < > : \" | ? * or control characters.".into());
    }
    Ok(())
}

/// Carries out a file operation; returns the file to open, if any.
pub fn apply(action: &Action, text: &str) -> Result<Option<PathBuf>, String> {
    let text = text.trim();
    match action {
        Action::NewFile(dir) | Action::NewFolder(dir) => {
            // "a/b/c.txt" makes the folders on the way
            for part in text.split(['/', '\\']) {
                valid_name(part)?;
            }
            let path = dir.join(text);
            if path.exists() {
                return Err(format!("\"{text}\" already exists."));
            }
            if matches!(action, Action::NewFolder(_)) {
                std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
                Ok(None)
            } else {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                    .map_err(|e| e.to_string())?;
                Ok(Some(path))
            }
        }
        Action::Rename(from) => {
            valid_name(text)?;
            let to = from.with_file_name(text);
            if to == *from {
                return Ok(None);
            }
            // a change of case alone is a rename on Windows and macOS too
            let same_but_case = file_name(from).eq_ignore_ascii_case(text);
            if to.exists() && !same_but_case {
                return Err(format!("\"{text}\" already exists."));
            }
            std::fs::rename(from, &to).map_err(|e| e.to_string())?;
            Ok(None)
        }
        Action::Delete(path) => {
            #[cfg(not(target_arch = "wasm32"))]
            trash::delete(path).map_err(|e| e.to_string())?;
            #[cfg(target_arch = "wasm32")]
            let _ = path;
            Ok(None)
        }
        _ => Ok(None),
    }
}

/// The dialog of the file operation going on.
pub fn dialog_ui(app: &mut App, ctx: &egui::Context) {
    let Some(mut edit) = app.panels.fs_edit.take() else {
        return;
    };
    let (title, prompt, ok) = match &edit.action {
        Action::NewFile(d) => (
            "New File",
            format!("Name of the new file in {}:", d.display()),
            "Create",
        ),
        Action::NewFolder(d) => (
            "New Folder",
            format!("Name of the new folder in {}:", d.display()),
            "Create",
        ),
        Action::Rename(p) => (
            "Rename",
            format!("New name of \"{}\":", file_name(p)),
            "Rename",
        ),
        Action::Delete(p) => (
            "Delete",
            format!(
                "Move \"{}\"{} to the {}?",
                file_name(p),
                if p.is_dir() {
                    " and everything in it"
                } else {
                    ""
                },
                if cfg!(windows) {
                    "Recycle Bin"
                } else {
                    "trash"
                }
            ),
            "Delete",
        ),
        _ => return,
    };
    let asks_name = !matches!(edit.action, Action::Delete(_));
    let mut done = false;
    let mut cancel = false;
    egui::Modal::new(egui::Id::unique("folder_op")).show(ctx, |ui| {
        ui.set_min_width(360.0);
        ui.heading(title);
        ui.add_space(8.0);
        ui.label(prompt);
        if asks_name {
            let resp =
                ui.add(egui::TextEdit::singleline(&mut edit.text).desired_width(f32::INFINITY));
            if std::mem::take(&mut edit.focus) {
                resp.request_focus();
            }
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                done = true;
            }
        }
        if let Some(e) = &edit.error {
            ui.colored_label(Color32::from_rgb(0xD0, 0x30, 0x30), e);
        }
        ui.add_space(12.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add_sized([75.0, 22.0], egui::Button::new("Cancel"))
                .clicked()
            {
                cancel = true;
            }
            if ui.add_sized([75.0, 22.0], egui::Button::new(ok)).clicked() {
                done = true;
            }
        });
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            cancel = true;
        }
    });
    if cancel {
        return;
    }
    if !done {
        app.panels.fs_edit = Some(edit);
        return;
    }
    match apply(&edit.action, &edit.text) {
        Ok(open) => {
            app.panels.watch.invalidate();
            // open documents follow their file
            if let Action::Rename(from) = &edit.action {
                follow(app, from, &from.with_file_name(edit.text.trim()));
            }
            if let Some(p) = open {
                app.open_path(&p);
            }
        }
        Err(e) => {
            edit.error = Some(e);
            app.panels.fs_edit = Some(edit);
        }
    }
}

/// Open documents follow a file (or the files of a folder) moved from
/// `from` to `to`.
pub fn follow(app: &mut App, from: &Path, to: &Path) {
    for tab in &mut app.tabs {
        if let Some(p) = &tab.doc.path {
            if let Ok(rest) = p.strip_prefix(from) {
                tab.doc.path = Some(if rest.as_os_str().is_empty() {
                    to.to_path_buf()
                } else {
                    to.join(rest)
                });
            }
        }
    }
}

/// Moves `from` into the folder `to_dir` (copies it, with `copy`), as a
/// drag and drop in the tree does; returns where it went, or `None` when
/// it is there already.
pub fn move_into(from: &Path, to_dir: &Path, copy: bool) -> Result<Option<PathBuf>, String> {
    let name = from
        .file_name()
        .ok_or_else(|| format!("\"{}\" cannot be moved.", from.display()))?;
    let to = to_dir.join(name);
    if to == from {
        if !copy {
            return Ok(None);
        }
    } else if to_dir.starts_with(from) {
        return Err(format!(
            "\"{}\" cannot be moved into itself.",
            file_name(from)
        ));
    }
    if to.exists() || to.symlink_metadata().is_ok() {
        return Err(format!(
            "\"{}\" already exists in {}.",
            name.to_string_lossy(),
            to_dir.display()
        ));
    }
    if copy {
        copy_all(from, &to).map_err(|e| e.to_string())?;
        return Ok(Some(to));
    }
    match std::fs::rename(from, &to) {
        Ok(()) => Ok(Some(to)),
        // another drive: copied, then the original removed
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
            if let Err(e) = copy_all(from, &to) {
                // leave the original whole, and no half copy
                let _ = remove_all(&to);
                return Err(e.to_string());
            }
            remove_all(from).map_err(|e| e.to_string())?;
            Ok(Some(to))
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Copies a file, or a folder and everything in it (links to folders are
/// made again as links, not followed).
fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(from)?;
    if meta.file_type().is_symlink() && from.is_dir() {
        let target = std::fs::read_link(from)?;
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, to);
        #[cfg(windows)]
        return std::os::windows::fs::symlink_dir(target, to);
        #[cfg(not(any(unix, windows)))]
        return Err(std::io::Error::other(format!(
            "{}: a link",
            target.display()
        )));
    }
    if meta.is_dir() {
        std::fs::create_dir(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_all(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

fn remove_all(p: &Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(p)?.is_dir() {
        std::fs::remove_dir_all(p)
    } else {
        std::fs::remove_file(p)
    }
}

/// What the tree's drag and drop carries: the file or folder dragged.
#[derive(Debug, Clone, PartialEq)]
pub struct Dragged(pub PathBuf);

/// A drop in the tree: what, into which folder, and whether to copy.
#[derive(Debug, Clone, PartialEq)]
pub struct Drop {
    pub from: PathBuf,
    pub to_dir: PathBuf,
    pub copy: bool,
}

/// Carries out a drop and says what it did.
pub fn drop(app: &mut App, ctx: &egui::Context, d: Drop) {
    match move_into(&d.from, &d.to_dir, d.copy) {
        Ok(Some(to)) => {
            if !d.copy {
                follow(app, &d.from, &to);
            }
            app.panels.watch.invalidate();
            let verb = if d.copy { "Copied" } else { "Moved" };
            app.notify(
                ctx,
                format!(
                    "{verb} \"{}\" to {}",
                    file_name(&d.from),
                    d.to_dir.display()
                ),
            );
        }
        Ok(None) => {}
        Err(e) => app.notify(ctx, e),
    }
}

/// The git status of the files under the workspace folders, and of the
/// folders holding changes: `M` changed, `A` new, `?` untracked, `!`
/// conflicted.
pub fn git_colours(app: &App) -> HashMap<PathBuf, char> {
    let mut out = HashMap::new();
    for (root, status) in &app.git.repos {
        for f in &status.files {
            let code = match (f.index, f.worktree) {
                ('U', _) | (_, 'U') => '!',
                ('?', _) => '?',
                ('A', _) => 'A',
                (_, 'D') | ('D', _) => 'D',
                _ => 'M',
            };
            let path = root.join(&f.path);
            let mut dir = path.parent();
            while let Some(d) = dir.filter(|d| d.starts_with(root) && *d != root.as_path()) {
                out.entry(d.to_path_buf()).or_insert('M');
                dir = d.parent();
            }
            out.insert(path, code);
        }
    }
    out
}

pub fn colour_of(code: Option<&char>) -> Option<Color32> {
    Some(match code? {
        'A' | '?' => Color32::from_rgb(0x2E, 0xA0, 0x43),
        'D' => Color32::from_rgb(0xD0, 0x40, 0x40),
        '!' => Color32::from_rgb(0xE0, 0x60, 0x00),
        _ => Color32::from_rgb(0xC8, 0x90, 0x10),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(valid_name("a.txt").is_ok());
        assert!(valid_name("").is_err());
        assert!(valid_name("..").is_err());
        assert!(valid_name("a?b").is_err());
    }

    #[test]
    fn create_rename() {
        let dir = std::env::temp_dir().join(format!("nex_folder_ops_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let made = apply(&Action::NewFile(dir.clone()), "sub/a.txt").unwrap();
        assert_eq!(made, Some(dir.join("sub").join("a.txt")));
        assert!(dir.join("sub/a.txt").is_file());
        assert!(apply(&Action::NewFile(dir.clone()), "sub/a.txt").is_err());
        apply(&Action::NewFolder(dir.clone()), "empty").unwrap();
        assert!(dir.join("empty").is_dir());
        apply(&Action::Rename(dir.join("sub/a.txt")), "b.txt").unwrap();
        assert!(dir.join("sub/b.txt").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn moves() {
        let dir = std::env::temp_dir().join(format!("nex_folder_move_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/inner")).unwrap();
        std::fs::create_dir_all(dir.join("dest")).unwrap();
        std::fs::write(dir.join("src/inner/a.txt"), "a").unwrap();
        std::fs::write(dir.join("b.txt"), "b").unwrap();
        // a file into a folder
        let to = move_into(&dir.join("b.txt"), &dir.join("dest"), false).unwrap();
        assert_eq!(to, Some(dir.join("dest/b.txt")));
        assert!(!dir.join("b.txt").exists());
        // where it is already: nothing
        assert_eq!(
            move_into(&dir.join("dest/b.txt"), &dir.join("dest"), false),
            Ok(None)
        );
        // not into itself, nor over a file of the same name
        assert!(move_into(&dir.join("src"), &dir.join("src/inner"), false).is_err());
        std::fs::write(dir.join("src/b.txt"), "other").unwrap();
        assert!(move_into(&dir.join("dest/b.txt"), &dir.join("src"), false).is_err());
        // a copy of a folder, with what it holds
        move_into(&dir.join("src"), &dir.join("dest"), true).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("dest/src/inner/a.txt")).unwrap(),
            "a"
        );
        assert!(dir.join("src/inner/a.txt").is_file());
        // a folder moved
        std::fs::remove_dir_all(dir.join("dest/src")).unwrap();
        move_into(&dir.join("src"), &dir.join("dest"), false).unwrap();
        assert!(dir.join("dest/src/inner/a.txt").is_file());
        assert!(!dir.join("src").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
