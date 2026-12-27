//! The name the Save As box starts with: that of the tab, with the extension
//! of what is edited in it ("new 1.rs", "new 2.csv"), as Notepad++'s
//! "Append extension" does.
//!
//! * A document that has a file keeps the file's name.
//! * A new one gets the extension of the editor it is shown in (a board, a
//!   table, a diagram, a notebook...), else of its language, else `.txt`.
//! * A name typed without an extension gets it too, but for names that have
//!   none by custom (`Makefile`, `LICENSE`) and files that are there already.
//!
//! The box has no list of types: with one, Windows adds the extension of the
//! list to typed ones it does not know ("a.toml.txt").

use crate::app::App;
use nex_core::{lang, LangType};
use std::path::Path;

/// Files that have no extension by custom, beside those that tell a language
/// ([`lang::detect`]).
#[cfg(not(target_arch = "wasm32"))]
const WITHOUT: [&str; 12] = [
    "authors",
    "changelog",
    "codeowners",
    "contributors",
    "copying",
    "copyright",
    "hosts",
    "license",
    "notice",
    "procfile",
    "readme",
    "version",
];

/// Extensions of documents that no language claims.
const OTHERS: [&str; 16] = [
    "txt", "text", "log", "csv", "tsv", "psv", "canvas", "ipynb", "xlsx", "xlsm", "xls", "ods",
    "pdf", "rtf", "png", "jpg",
];

/// The extension of `name`, when what follows the last dot looks like one:
/// not that of "Version 1.2" or "Hello. World".
fn extension(name: &str) -> Option<&str> {
    let (stem, ext) = name.rsplit_once('.')?;
    let fits = !stem.is_empty()
        && ext.len() <= 16
        && ext.chars().any(char::is_alphabetic)
        && ext
            .chars()
            .all(|c| c.is_alphanumeric() || "_-+".contains(c));
    fits.then_some(ext)
}

fn is_known(ext: &str) -> bool {
    OTHERS.iter().any(|o| o.eq_ignore_ascii_case(ext))
        || lang::detect(Path::new(&format!("x.{ext}"))).lang_type != LangType::TEXT
}

/// The extensions of the editor that tab `index` is shown in, the usual one
/// first.
fn of_editor(app: &App, index: usize) -> Option<&'static [&'static str]> {
    let tab = &app.tabs[index];
    if crate::repl::notebook_of(&tab.doc).is_some() {
        return Some(&["ipynb"]);
    }
    if crate::csv_view::excel::of(&tab.doc).is_some() {
        return Some(&["xlsx", "xlsm", "xls", "xlsb", "ods"]);
    }
    if crate::canvas::is_canvas(app, index) {
        return Some(&["canvas"]);
    }
    if crate::umlet::is_diagram(app, index) {
        return Some(&["uxf"]);
    }
    match crate::diagram::is_drawio(app, index) {
        Some(true) => return Some(&["drawio", "dio"]),
        Some(false) => return Some(&["excalidraw"]),
        None => {}
    }
    if crate::kanban::is_board(app, index) || crate::markdown::is_markdown(app, index) {
        return Some(&["md", "markdown", "mdown", "mkd", "mkdn", "mdx"]);
    }
    None
}

/// The extension of plain text that is shown as a table or a log.
fn of_view(app: &App, index: usize) -> &'static str {
    let tab = &app.tabs[index];
    if app.logs.is_log(tab.id) {
        return "log";
    }
    if app.tables.on.contains(&tab.id) || crate::csv_view::is_table(app, index) {
        let lines = tab.doc.len_lines().min(20);
        let head: Vec<String> = (0..lines).map(|l| tab.doc.line_text(l)).collect();
        return match crate::csv_view::sniff(&head.join("\n"), None) {
            '\t' => "tsv",
            _ => "csv",
        };
    }
    "txt"
}

/// The extensions of a language, the usual one first. Empty: it has none.
fn of_language(app: &App, language: &lang::Language) -> Vec<String> {
    if let Some(name) = language.name.strip_prefix("udl:") {
        let own = app.udl.get(name).map_or("", |l| l.ext.as_str());
        return own.split_whitespace().map(String::from).collect();
    }
    if language.name.starts_with("ext:") {
        let store = &app.extensions.store;
        let own = store.languages().find(|l| l.name == language.short_name);
        // (whole names, "Gemfile", are among them)
        let suffixes = own.iter().flat_map(|l| &l.path_suffixes);
        return suffixes
            .filter(|s| !s.starts_with(|c: char| c == '.' || c.is_uppercase()))
            .cloned()
            .collect();
    }
    // where the first of Notepad++'s list is not the usual one
    let usual = match language.name {
        "bash" => Some("sh"),
        "fortran" => Some("f90"),
        "javascript" => Some("js"),
        _ => None,
    };
    let all = usual.iter().chain(language.extensions);
    all.map(|e| e.to_string()).collect()
}

/// The extension that a new document in tab `index` is saved with, and the
/// others that are as good.
fn extensions(app: &App, index: usize) -> Vec<String> {
    if let Some(own) = of_editor(app, index) {
        return own.iter().map(|e| e.to_string()).collect();
    }
    let language = crate::lsp::language_of(app, index);
    let mut own = match language.lang_type {
        LangType::TEXT => vec![of_view(app, index).to_string()],
        _ => of_language(app, language),
    };
    if own.is_empty() {
        own.push("txt".into());
    }
    own
}

/// The name to save tab `index` with, before the user changes it.
pub fn suggested(app: &App, index: usize) -> String {
    let index = crate::views::document_index(app, index);
    let tab = &app.tabs[index];
    let name = tab.name();
    if tab.doc.path.is_some() {
        return name;
    }
    let editor = of_editor(app, index).is_some();
    let chosen = app.lsp.chosen.get(&tab.id);
    let language = crate::lsp::language_of(app, index);
    // its name tells the language ("Dockerfile")
    if !editor && chosen.is_none() && language.lang_type != LangType::TEXT {
        return name;
    }
    let own = extensions(app, index);
    let mut stem = name.as_str();
    if let Some(ext) = extension(&name) {
        if own.iter().any(|e| e.eq_ignore_ascii_case(ext)) {
            return name;
        }
        let known = is_known(ext);
        if !editor && language.lang_type == LangType::TEXT {
            // the name of a file on another device, or one the user gave;
            // the first line of the text can end in anything ("example.com")
            let first_line = !app.file_prefs.renamed.contains(&tab.id)
                && crate::file_prefs::tab_name_from(&tab.doc.line_text(0)) == name;
            if known || !first_line {
                return name;
            }
        } else if known {
            // another language was chosen since
            stem = &name[..name.len() - ext.len() - 1];
        }
    }
    let stem = stem.trim_end_matches(['.', ' ']);
    format!("{stem}.{}", own[0])
}

/// `path` as it was typed for the new document in tab `index`, with its
/// extension when it lacks one.
#[cfg(not(target_arch = "wasm32"))]
fn completed(app: &App, index: usize, path: &Path) -> Option<std::path::PathBuf> {
    let index = crate::views::document_index(app, index);
    let name = path.file_name()?.to_str()?;
    if app.tabs[index].doc.path.is_some()
        || name.starts_with('.')
        || extension(name).is_some()
        || WITHOUT.iter().any(|w| w.eq_ignore_ascii_case(name))
        || lang::detect(path).lang_type != LangType::TEXT
        // the box has asked whether to replace it
        || crate::app::file_stamp(path).is_some()
    {
        return None;
    }
    let ext = extensions(app, index).swap_remove(0);
    Some(path.with_file_name(format!("{name}.{ext}")))
}

/// Asks where to save tab `index`, or a copy of it.
#[cfg(not(target_arch = "wasm32"))]
pub fn ask(
    app: &App,
    index: usize,
    title: &str,
    folder: Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    let mut dlg = rfd::FileDialog::new()
        .set_title(title)
        .set_file_name(suggested(app, index));
    if let Some(dir) = folder {
        dlg = dlg.set_directory(dir);
    }
    loop {
        let path = dlg.clone().save_file()?;
        let Some(full) = completed(app, index, &path) else {
            return Some(path);
        };
        // the box looked only for the name without the extension
        if crate::app::file_stamp(&full).is_none() || replaces(title, &full) {
            return Some(full);
        }
        dlg = dlg.set_file_name(full.file_name()?.to_string_lossy());
        if let Some(dir) = full.parent() {
            dlg = dlg.set_directory(dir);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn replaces(title: &str, path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Warning)
        .set_title(title)
        .set_description(format!(
            "{name} already exists.\nDo you want to replace it?"
        ))
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes
}

#[cfg(test)]
mod tests {
    use super::extension;

    #[test]
    fn what_is_an_extension() {
        assert_eq!(extension("a.rs"), Some("rs"));
        assert_eq!(extension("a.tar.7z"), Some("7z"));
        for none in [
            "new 1",
            "Version 1.2",
            "Hello. World",
            "The end.",
            ".bashrc",
        ] {
            assert_eq!(extension(none), None, "{none}");
        }
    }
}
