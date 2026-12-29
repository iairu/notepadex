//! The commands of the palette that come and go while the program runs:
//! the menu entries made from lists (recent files, saved macros and Run
//! commands, user defined languages, templates, open documents, spell check dictionaries, the themes
//! of extensions, the plugins, Lua scripts). Gathered when the palette opens.

use crate::app::App;
use crate::palette::{Action, Entry};
use crate::resources::cmd;

pub fn update(app: &mut App) {
    crate::file_prefs::load(app);
    crate::closed_unsaved::look_again(app);
    app.palette.live = entries(app);
    // what the results are sorted by
    if app.palette.history.is_empty() {
        app.palette.history = app.file_prefs.palette.clone();
    }
    app.palette.recent_files = app.file_prefs.recent.clone();
    app.palette.documents_shown = crate::switcher::by_use(app)
        .into_iter()
        .filter_map(|id| Some(app.tabs.iter().find(|t| t.id == id)?.full_name()))
        .collect();
}

/// `name` was picked: it comes sooner from now on.
pub fn used(app: &mut App, name: &str) {
    app.palette.history.add(name);
    app.file_prefs.palette = app.palette.history.clone();
    crate::file_prefs::store(app);
}

pub fn entries(app: &App) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut add = |label: String, id: i32| {
        out.push(Entry {
            label,
            action: Action::Command(id),
        })
    };
    for (label, id) in crate::spell::palette_languages(&app.spell) {
        add(label, id);
    }
    for (id, (name, _)) in (crate::macros::ID_MACRO..).zip(&app.macros.saved) {
        add(format!("Macro: {name}"), id);
    }
    for (id, (name, _)) in (crate::dialog_ops::ID_USER_CMD..).zip(&app.user_commands) {
        add(format!("Run: {name}"), id);
    }
    // the first is the "User-Defined" entry of the menu itself
    for (id, lang) in (cmd::IDM_LANG_USER..).zip(&app.udl.langs).skip(1) {
        add(format!("Language: {}", lang.name), id);
    }
    for (label, id) in crate::extensions::palette_themes(app) {
        add(label, id);
    }
    for (label, id) in crate::npp::palette_entries(app) {
        add(label, id);
    }
    for (label, id) in crate::nexplugins::palette_entries(app) {
        add(label, id);
    }
    for (id, name) in app.scripts.entries() {
        add(format!("Lua Scripts: {name}"), id);
    }
    for (id, path) in (crate::notes::ID_TEMPLATE..).zip(crate::notes::templates()) {
        let name = crate::notes::template_label(&path);
        add(format!("File: New from Template: {name}"), id);
    }
    // as many as the menu lists
    for (i, tab) in app.tabs.iter().enumerate().take(200) {
        if i != app.active {
            let id = crate::compare::CMD_COMPARE_DOC + i as i32;
            add(
                format!("Compare: Compare with Document: {}", tab.name()),
                id,
            );
        }
    }
    for (id, path) in (crate::file_prefs::ID_RECENT..).zip(&app.file_prefs.recent) {
        add(format!("File: Recent Files: {}", path.display()), id);
    }
    for (id, name) in crate::closed_unsaved::entries(app) {
        add(format!("File: Closed Without Saving: {name}"), id);
    }
    for (id, label) in crate::saved_workspaces::entries(app) {
        add(label, id);
    }
    for (label, id) in crate::snippets::live_entries(app) {
        add(label, id);
    }
    out
}
