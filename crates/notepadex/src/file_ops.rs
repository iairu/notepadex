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
            let tab = app.tab();
            if tab.doc.path.as_ref().is_some_and(|p| p.exists()) {
                let id = tab.id;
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
    let tab = app.tab();
    let id = tab.id;
    match tab.doc.path.clone() {
        Some(old) if old.exists() => {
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
                        std::fs::copy(&old, &new).and_then(|_| std::fs::remove_file(&old))
                    });
                    match moved {
                        Ok(()) => {
                            let tab = app.tab();
                            tab.doc.path = Some(new);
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

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn xml_unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Notepad++'s `session.xml` for the open documents that have files.
pub fn session_xml(app: &App) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<NotepadPlus>\n    <Session activeView=\"0\">\n",
    );
    let files: Vec<&crate::app::Tab> = app.tabs.iter().filter(|t| t.doc.path.is_some()).collect();
    let active = files
        .iter()
        .position(|t| std::ptr::eq(*t, &app.tabs[app.active.min(app.tabs.len() - 1)]))
        .unwrap_or(0);
    out.push_str(&format!("        <mainView activeIndex=\"{active}\">\n"));
    for t in files {
        let doc = &t.doc;
        let lang =
            crate::lsp::language_of(app, app.tabs.iter().position(|x| x.id == t.id).unwrap_or(0));
        let encoding = match doc.encoding {
            nex_core::Encoding::Utf8Bom => 4,
            nex_core::Encoding::Utf16BeBom => 2,
            nex_core::Encoding::Utf16LeBom => 3,
            nex_core::Encoding::Utf8 => -1,
            _ => -1,
        };
        let caret_line = doc.line_of(doc.sel.caret);
        out.push_str(&format!(
            "            <File firstVisibleLine=\"{}\" xOffset=\"0\" scrollWidth=\"1\" startPos=\"{}\" endPos=\"{}\" selMode=\"0\" offset=\"0\" wrapCount=\"1\" lang=\"{}\" encoding=\"{encoding}\" userReadOnly=\"{}\" filename=\"{}\" backupFilePath=\"\" originalFileLastModifTimestamp=\"0\" originalFileLastModifTimestampHigh=\"0\" tabColourId=\"{}\" tabPinned=\"{}\" mapFirstVisibleDisplayLine=\"-1\" mapFirstVisibleDocLine=\"-1\" mapLastVisibleDocLine=\"-1\" mapNbLine=\"-1\" mapHigherPos=\"-1\" mapWidth=\"-1\" mapHeight=\"-1\" mapKByteInDoc=\"512\" mapWrapIndentMode=\"-1\" mapIsWrap=\"no\">\n",
            t.view.visible_lines.0.min(caret_line),
            doc.sel.anchor,
            doc.sel.caret,
            xml_escape(lang.short_name),
            if t.view.read_only { "yes" } else { "no" },
            xml_escape(&doc.path.as_ref().unwrap().display().to_string()),
            t.colour.map_or(-1, |c| c as i32),
            if t.pinned { "yes" } else { "no" },
        ));
        for line in doc.bookmarks() {
            out.push_str(&format!("                <Mark line=\"{line}\" />\n"));
        }
        out.push_str("            </File>\n");
    }
    out.push_str("        </mainView>\n        <subView activeIndex=\"0\" />\n    </Session>\n</NotepadPlus>\n");
    out
}

/// One `<File>` of a `session.xml`.
#[derive(Debug, Default, PartialEq)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub struct SessionFile {
    pub path: String,
    pub caret: Option<(usize, usize)>,
    pub marks: Vec<usize>,
    pub pinned: bool,
    pub colour: Option<u8>,
    pub read_only: bool,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
fn attr(tag: &str, name: &str) -> Option<String> {
    let key = format!(" {name}=\"");
    let i = tag.find(&key)? + key.len();
    let j = tag[i..].find('"')? + i;
    Some(xml_unescape(&tag[i..j]))
}

/// The files of a `session.xml` (main view, then sub view).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn parse_session(xml: &str) -> Vec<SessionFile> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find("<File ") {
        let after = &rest[i..];
        let end = after.find('>').unwrap_or(after.len());
        let tag = &after[..end];
        let self_closing = tag.ends_with('/');
        let body_end = if self_closing {
            end
        } else {
            after.find("</File>").unwrap_or(end)
        };
        let body = &after[end.min(body_end)..body_end];
        if let Some(path) = attr(tag, "filename") {
            let num = |n: &str| attr(tag, n).and_then(|v| v.parse::<usize>().ok());
            let mut marks = Vec::new();
            let mut b = body;
            while let Some(k) = b.find("<Mark ") {
                let m = &b[k..];
                let e = m.find('>').unwrap_or(m.len());
                if let Some(l) = attr(&m[..e], "line").and_then(|v| v.parse().ok()) {
                    marks.push(l);
                }
                b = &m[e..];
            }
            out.push(SessionFile {
                path,
                caret: num("startPos").zip(num("endPos")),
                marks,
                pinned: attr(tag, "tabPinned").as_deref() == Some("yes"),
                colour: attr(tag, "tabColourId")
                    .and_then(|v| v.parse::<i32>().ok())
                    .filter(|v| (0..5).contains(v))
                    .map(|v| v as u8),
                read_only: attr(tag, "userReadOnly").as_deref() == Some("yes"),
            });
        }
        rest = &after[body_end.max(1)..];
    }
    out
}

/// Opens the files of a session.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn open_session(app: &mut App, xml: &str) -> usize {
    let mut opened = 0;
    for f in parse_session(xml) {
        // a file on a network share asks first (Network Path Warning)
        match crate::netpath::verdict(&f.path, false) {
            crate::netpath::Verdict::Load => {}
            crate::netpath::Verdict::Skip => continue,
            crate::netpath::Verdict::Ask => {
                let path = f.path.clone();
                crate::netpath::ask(
                    &path,
                    crate::netpath::Origin::Session,
                    move |app, _, load| {
                        if load {
                            open_session_file(app, f);
                        }
                    },
                );
                opened += 1;
                continue;
            }
        }
        if open_session_file(app, f) {
            opened += 1;
        }
    }
    opened
}

/// Opens one file of a session with its caret, bookmarks, colour,
/// read-only state and pin.
fn open_session_file(app: &mut App, f: SessionFile) -> bool {
    let path = std::path::PathBuf::from(&f.path);
    if !path.exists() {
        return false;
    }
    app.open_path(&path);
    let i = app.active;
    let tab = &mut app.tabs[i];
    if let Some((a, c)) = f.caret {
        let len = tab.doc.len_chars();
        tab.doc.select(a.min(len), c.min(len));
        tab.view.reveal_caret = true;
    }
    for line in f.marks {
        if !tab.doc.has_bookmark(line) {
            tab.doc.toggle_bookmark(line);
        }
    }
    tab.colour = f.colour;
    tab.view.read_only |= f.read_only;
    if f.pinned && !tab.pinned {
        toggle_pin(app, i);
    }
    true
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
            if open_session(app, &xml) == 0 && parse_session(&xml).is_empty() {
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
    let xml = session_xml(app);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = ctx;
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Save Session File")
            .add_filter("Session file", &[crate::prefs::session_ext(app).as_str()])
            .add_filter("All types", &["*"])
            .save_file()
        {
            if let Err(e) = std::fs::write(&path, xml) {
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
            egui::Modal::new(egui::Id::unique("rename_tab")).show(ctx, |ui| {
                ui.set_min_width(320.0);
                ui.heading("Rename Current Tab");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label("New name");
                    let r = ui.add(egui::TextEdit::singleline(&mut value).desired_width(220.0));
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
            egui::Modal::new(egui::Id::unique("delete_file")).show(ctx, |ui| {
                ui.set_min_width(320.0);
                ui.heading("Delete file");
                ui.add_space(8.0);
                ui.label(format!(
                    "The file \"{}\"\nwill be moved to your Recycle Bin and this document will be closed.\nContinue?",
                    path.display()
                ));
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_sized([75.0, 22.0], egui::Button::new("Cancel")).clicked() {
                        answer = Some(false);
                    }
                    if ui.add_sized([75.0, 22.0], egui::Button::new("OK")).clicked() {
                        answer = Some(true);
                    }
                });
            });
            match answer {
                Some(true) => match crate::platform::move_to_trash(&path) {
                    Ok(()) => app.remove_tab(tab),
                    Err(e) => app
                        .dialogs
                        .message("Delete File", format!("Delete File failed\n{e}")),
                },
                Some(false) => {}
                None => app.ask = Some(Ask::Delete { tab }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_sessions() {
        let xml = r#"<NotepadPlus><Session activeView="0"><mainView activeIndex="0">
            <File firstVisibleLine="0" startPos="3" endPos="5" filename="C:\a &amp; b.txt" tabColourId="2" tabPinned="yes">
                <Mark line="4" />
            </File>
            <File filename="/tmp/x.rs" userReadOnly="yes" />
        </mainView><subView activeIndex="0" /></Session></NotepadPlus>"#;
        let files = parse_session(xml);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "C:\\a & b.txt");
        assert_eq!(files[0].caret, Some((3, 5)));
        assert_eq!(files[0].marks, vec![4]);
        assert_eq!(files[0].colour, Some(2));
        assert!(files[0].pinned);
        assert!(files[1].read_only);
        assert_eq!(files[1].path, "/tmp/x.rs");
    }
}
