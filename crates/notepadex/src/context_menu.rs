//! The default context menus of Notepad++: the editor's (contextMenu.xml)
//! and the tab bar's. Both are data in `tables.rs`, generated from the
//! Notepad++ sources.

use crate::resources;
use crate::tables;
use nex_rc::{strip_mnemonic, MenuItem};

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Sub-menu the entry sits in; empty for the top level.
    pub folder: String,
    pub title: String,
    /// Command identifier; 0 is a separator.
    pub id: i32,
}

fn normalized(name: &str) -> String {
    strip_mnemonic(name)
        .trim()
        .trim_end_matches("...")
        .to_lowercase()
}

fn find_item(items: &[MenuItem], wanted: &str) -> Option<(String, i32)> {
    for item in items {
        match item {
            MenuItem::Item { text, id, .. } if normalized(text) == wanted => {
                return Some((strip_mnemonic(text), *id));
            }
            MenuItem::Popup { items, .. } => {
                if let Some(found) = find_item(items, wanted) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn title_of(items: &[MenuItem], wanted: i32) -> Option<String> {
    items.iter().find_map(|item| match item {
        MenuItem::Item { text, id, .. } if *id == wanted => Some(strip_mnemonic(text)),
        MenuItem::Popup { items, .. } => title_of(items, wanted),
        _ => None,
    })
}

/// Drops separators at the ends and repeated ones.
fn tidy(entries: Vec<Entry>) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for e in entries {
        let duplicate = e.id == 0 && out.last().is_none_or(|l| l.id == 0 && l.folder == e.folder);
        if !duplicate {
            out.push(e);
        }
    }
    while out.last().is_some_and(|l| l.id == 0) {
        out.pop();
    }
    out
}

/// The editor's context menu. Entries are named by main-menu path or by
/// command identifier and resolved against the main menu, as Notepad++
/// does; plugin commands are left out until plugins exist.
pub fn editor_menu() -> Vec<Entry> {
    let menu = &resources::menu("IDR_M30_MENU").items;
    let mut out = Vec::new();
    for (folder, id, entry, item, plugin, _plugin_command) in tables::EDIT_CONTEXT_MENU {
        if !plugin.is_empty() {
            continue;
        }
        let resolved = if !entry.is_empty() {
            menu.iter().find_map(|top| match top {
                MenuItem::Popup { text, items } if normalized(text) == normalized(entry) => {
                    find_item(items, &normalized(item))
                }
                _ => None,
            })
        } else if *id != 0 {
            title_of(menu, *id).map(|t| (t, *id))
        } else {
            Some((String::new(), 0))
        };
        if let Some((title, id)) = resolved {
            out.push(Entry {
                folder: folder.to_string(),
                title,
                id,
            });
        }
    }
    tidy(out)
}

/// The tab bar's context menu.
pub fn tab_menu() -> Vec<Entry> {
    let out = tables::TAB_CONTEXT_MENU
        .iter()
        .map(|(command, title, folder)| Entry {
            folder: folder.to_string(),
            // the program's own name where Notepad++ names itself
            title: title.replace("Notepad++", crate::app::APP_NAME),
            id: resources::command_id(command).unwrap_or(0),
        })
        .collect();
    tidy(out)
}

/// Shows a context menu; entries of one sub-menu are gathered where its
/// first entry stands. Returns the chosen command.
pub fn show(ui: &mut egui::Ui, entries: &[Entry], enabled: &dyn Fn(i32) -> bool) -> Option<i32> {
    let mut clicked = None;
    let mut item = |ui: &mut egui::Ui, e: &Entry| {
        if e.id == 0 {
            ui.separator();
        } else if ui
            .add_enabled(enabled(e.id), egui::Button::new(e.title.as_str()))
            .clicked()
        {
            clicked = Some(e.id);
        }
    };
    let mut done: Vec<&str> = Vec::new();
    for e in entries {
        if e.folder.is_empty() {
            item(ui, e);
        } else if !done.contains(&e.folder.as_str()) {
            done.push(e.folder.as_str());
            ui.menu_button(e.folder.as_str(), |ui| {
                for sub in entries.iter().filter(|s| s.folder == e.folder) {
                    item(ui, sub);
                }
            });
        }
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::cmd::*;

    #[test]
    fn editor_menu_resolves_against_the_main_menu() {
        let m = editor_menu();
        let ids: Vec<i32> = m.iter().map(|e| e.id).collect();
        assert_eq!(
            &ids[..8],
            &[
                IDM_EDIT_CUT,
                IDM_EDIT_COPY,
                IDM_EDIT_PASTE,
                IDM_EDIT_DELETE,
                IDM_EDIT_SELECTALL,
                IDM_EDIT_BEGINENDSELECT,
                IDM_EDIT_BEGINENDSELECT_COLUMNMODE,
                0,
            ]
        );
        // every named or numbered entry of the default file was found
        let wanted = tables::EDIT_CONTEXT_MENU
            .iter()
            .filter(|(_, id, entry, _, plugin, _)| {
                plugin.is_empty() && (*id != 0 || !entry.is_empty())
            })
            .count();
        assert_eq!(m.iter().filter(|e| e.id != 0).count(), wanted);
        let styled = m.iter().find(|e| e.id == 43022).unwrap();
        assert_eq!(styled.folder, "Style all occurrences of token");
        assert_eq!(styled.title, "Using 1st Style");
        assert_eq!(m.last().unwrap().id, IDM_VIEW_HIDELINES);
    }

    #[test]
    fn tab_menu_has_every_command() {
        let m = tab_menu();
        assert_eq!(m[0].id, IDM_FILE_CLOSE);
        assert_eq!(m.iter().filter(|e| e.id != 0).count(), 35);
        assert!(m.iter().any(|e| e.title == "Read-Only in NotepadEX"));
        for (command, ..) in tables::TAB_CONTEXT_MENU.iter().filter(|t| !t.0.is_empty()) {
            assert!(resources::command_id(command).is_some(), "{command}");
        }
    }
}
