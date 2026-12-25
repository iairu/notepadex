//! What each tab is shown as, for the session: a log in the log viewer, the
//! bytes in hex, Markdown edited live, a drawing or a picture as its text...
//! A document comes back the way it was seen last, whatever the setting for
//! documents opened from now on says.
//!
//! The names are kept in the session (`TabState::shown_as`): one that is not
//! known, from a later version, is left out.

use crate::app::App;
use std::collections::HashSet;
use std::path::Path;

const LOG: &str = "log";
const HEX: &str = "hex";
const TABLE: &str = "table";
/// A workbook, which is a table by itself, as the text of its sheet.
const NO_TABLE: &str = "text:table";
const LIVE: &str = "live-markdown";
const SOURCE: &str = "markdown-source";
const DRAWIO: &str = "drawio";
const EXCALIDRAW: &str = "excalidraw";
const ON_DEMAND: &str = "on-demand";
const IN_EDITOR: &str = "in-editor";

/// The tabs whose file has a view of its own, but which are shown as text.
fn as_text(app: &App) -> [(&'static str, &HashSet<u64>); 6] {
    [
        ("text:canvas", &app.canvas.as_text),
        ("text:diagram", &app.diagram.as_text),
        ("text:umlet", &app.umlet.as_text),
        ("text:kanban", &app.kanban.as_text),
        ("text:image", &app.images.as_text),
        ("text:pdf", &app.pdfs.as_text),
    ]
}

fn as_text_mut(app: &mut App) -> [(&'static str, &mut HashSet<u64>); 6] {
    [
        ("text:canvas", &mut app.canvas.as_text),
        ("text:diagram", &mut app.diagram.as_text),
        ("text:umlet", &mut app.umlet.as_text),
        ("text:kanban", &mut app.kanban.as_text),
        ("text:image", &mut app.images.as_text),
        ("text:pdf", &mut app.pdfs.as_text),
    ]
}

fn is_workbook(app: &App, i: usize) -> bool {
    let doc = crate::views::document_index(app, i);
    crate::csv_view::excel::of(&app.tabs[doc].doc).is_some()
}

/// What tab `i` is shown as. Empty: the way its file is by itself.
pub fn of(app: &App, i: usize) -> Vec<&'static str> {
    let tab = &app.tabs[i];
    let id = tab.id;
    let mut names: Vec<&'static str> = as_text(app)
        .into_iter()
        .filter(|(_, tabs)| tabs.contains(&id))
        .map(|(name, _)| name)
        .collect();
    if app.logs.is_log(id) {
        names.push(LOG);
    }
    if app.hex.on.contains(&id) {
        names.push(HEX);
    }
    if app.tables.on.contains(&id) {
        names.push(TABLE);
    } else if is_workbook(app, i) {
        names.push(NO_TABLE);
    }
    if let Some(live) = app.live_markdown.tabs.get(&id) {
        names.push(if *live { LIVE } else { SOURCE });
    }
    if let Some(drawio) = app.diagram.forced.get(&id) {
        names.push(if *drawio { DRAWIO } else { EXCALIDRAW });
    }
    if let Some(on_demand) = tab.doc.path.as_deref().and_then(|p| app.huge.choice(p)) {
        names.push(if on_demand { ON_DEMAND } else { IN_EDITOR });
    }
    names
}

/// Before the files of a session are read: how the large ones are.
pub fn before_reading(app: &mut App, path: &Path, names: &[String]) {
    for name in names {
        match name.as_str() {
            ON_DEMAND => app.huge.choose(path, true),
            IN_EDITOR => app.huge.choose(path, false),
            _ => {}
        }
    }
}

/// Shows tab `i` as the session had it.
pub fn restore(app: &mut App, i: usize, names: &[String]) {
    let id = app.tabs[i].id;
    let has = |name: &str| names.iter().any(|n| n == name);
    for (name, tabs) in as_text_mut(app) {
        if has(name) {
            tabs.insert(id);
        } else {
            tabs.remove(&id);
        }
    }
    app.logs.restore(id, has(LOG));
    app.hex.restore(id, has(HEX));
    if has(TABLE) || (is_workbook(app, i) && !has(NO_TABLE)) {
        app.tables.on.insert(id);
    } else {
        app.tables.on.remove(&id);
    }
    if has(LIVE) || has(SOURCE) {
        app.live_markdown.tabs.insert(id, has(LIVE));
    }
    if has(DRAWIO) || has(EXCALIDRAW) {
        app.diagram.forced.insert(id, has(DRAWIO));
    }
}
