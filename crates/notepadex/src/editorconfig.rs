//! EditorConfig support: the `.editorconfig` files above an open file
//! decide its indentation, tab width, line endings and encoding, and what
//! saving does to trailing whitespace and the final line break. They win
//! over Preferences > Indentation and New Document for that file.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use nex_core::editorconfig::{self, EditorConfig};
use nex_core::Document;
use nex_core::Eol;

use crate::app::App;
use crate::typing::Indent;

/// The settings read for each file so far. Saving an `.editorconfig` file
/// from the editor forgets them all.
#[derive(Default)]
pub struct Cache {
    files: RefCell<HashMap<PathBuf, Rc<EditorConfig>>>,
}

impl Cache {
    pub fn get(&self, path: &Path) -> Rc<EditorConfig> {
        if crate::platform::IS_WEB && !nex_core::fs::covers(path) {
            return Rc::default();
        }
        if let Some(c) = self.files.borrow().get(path) {
            return c.clone();
        }
        let file = path.to_path_buf();
        let Some(config) = crate::drives::ask(path, move || EditorConfig::for_path(&file)) else {
            // (looked for again once the drive answers)
            return Rc::default();
        };
        let config = Rc::new(config);
        self.files
            .borrow_mut()
            .insert(path.to_path_buf(), config.clone());
        config
    }

    /// The settings of `path`, if they were read already.
    pub fn known(&self, path: &Path) -> Option<EditorConfig> {
        self.files.borrow().get(path).map(|c| (**c).clone())
    }

    /// Another thread read the settings of `path`.
    pub fn learn(&self, path: &Path, config: EditorConfig) {
        let mut files = self.files.borrow_mut();
        files
            .entry(path.to_path_buf())
            .or_insert_with(|| Rc::new(config));
    }

    pub fn clear(&self) {
        self.files.borrow_mut().clear();
    }
}

/// The settings of the document of tab `index`; empty for a new document.
pub fn of_tab(app: &App, index: usize) -> Rc<EditorConfig> {
    match app.tabs.get(index).and_then(|t| t.doc.path.as_deref()) {
        Some(path) if crate::platform::IS_WEB && !nex_core::fs::covers(path) => {
            Rc::new(in_browser(app, path))
        }
        Some(path) => app.editorconfig.get(path),
        None => Rc::default(),
    }
}

/// In the browser, files have no folder: an `.editorconfig` opened in a
/// tab applies to the other open documents, as one in their folder would.
fn in_browser(app: &App, path: &Path) -> EditorConfig {
    let open = |p: &Path| {
        app.tabs
            .iter()
            .find(|t| t.doc.path.as_deref() == Some(p))
            .map(|t| t.doc.text())
    };
    let name = Path::new(editorconfig::FILE_NAME);
    if open(name).is_none() {
        return EditorConfig::default();
    }
    // every document is in the one folder of the open tabs
    let file = match path.file_name() {
        Some(f) => Path::new(f),
        None => return EditorConfig::default(),
    };
    editorconfig::resolve(file, |p| {
        (p.file_name().map(Path::new) == Some(name))
            .then(|| open(name))
            .flatten()
    })
}

/// The column the tab's EditorConfig `max_line_length` wraps at and draws
/// a ruler at (View > Word Wrap Column).
pub fn max_line_length(app: &App, index: usize) -> Option<u16> {
    of_tab(app, index)
        .max_line_length
        .map(|n| n.min(crate::wrap_column::MAX_COLUMN as usize) as u16)
}

/// `base` (Preferences > Indentation for the document's language) with
/// what the tab's EditorConfig sets, and the tab width to show tabs with.
pub fn indent(app: &App, index: usize, base: Indent) -> (Indent, usize) {
    apply_indent(&of_tab(app, index), base)
}

fn apply_indent(config: &EditorConfig, base: Indent) -> (Indent, usize) {
    let mut indent = base;
    if let Some(spaces) = config.indent_spaces {
        indent.spaces = spaces;
    }
    let tab_width = config.tab_columns().unwrap_or(base.size);
    // Notepad++ has one setting for the tab width and the indent size:
    // indenting with tabs goes by the tab width, with spaces by indent_size
    indent.size = if indent.spaces {
        config.indent_columns().unwrap_or(tab_width)
    } else {
        tab_width
    };
    (indent, tab_width)
}

/// Reads a file in the encoding its EditorConfig `charset` names, with the
/// line ending its `end_of_line` names for new lines.
pub fn load(config: &EditorConfig, path: &Path) -> std::io::Result<Document> {
    let mut doc = match config.charset {
        None => Document::load(path)?,
        charset => {
            let bytes = nex_core::fs::read(path)?;
            let mut doc = Document::from_bytes_as(&bytes, charset);
            doc.path = Some(path.to_path_buf());
            doc
        }
    };
    if let Some(eol) = config.end_of_line {
        doc.eol = eol;
    }
    Ok(doc)
}

/// Before tab `index` is written to its file: line endings converted to
/// `end_of_line`, trailing whitespace trimmed and the final line break
/// added, as its EditorConfig asks. `path` is where it is going (a Save As
/// target can be in another folder than the file).
pub fn before_save(app: &mut App, index: usize, path: &Path) {
    tidy(app, index, path, false);
}

/// The same for a save in the middle of the typing: the lines that have a
/// caret stay as they are.
#[cfg(not(target_arch = "wasm32"))]
pub fn before_save_while_typing(app: &mut App, index: usize, path: &Path) {
    tidy(app, index, path, true);
}

fn tidy(app: &mut App, index: usize, path: &Path, typing: bool) {
    // the bytes of a PDF are at places written down in it, and those of a
    // picture are its pixels
    // (and spaces in the cells of a workbook are its own)
    if crate::pdf_view::is_pdf(path)
        || crate::image_view::is_raster(path)
        || crate::csv_view::excel::is_excel(path)
    {
        return;
    }
    let config = app.editorconfig.get(path);
    // settings.json's remove_trailing_whitespace_on_save and
    // ensure_final_newline_on_save, where the EditorConfig says nothing
    let language = crate::lsp::language_of(app, index);
    let json = crate::settings_json::for_tab(app, index, language);
    let trim = config
        .trim_trailing_whitespace
        .or(json.remove_trailing_whitespace_on_save)
        == Some(true);
    let final_newline = config
        .insert_final_newline
        .or(json.ensure_final_newline_on_save)
        == Some(true);
    if config.is_empty() {
        if trim || final_newline {
            app.tabs[index]
                .doc
                .tidy_for_save(trim, final_newline, typing);
        }
        return;
    }
    let doc = &mut app.tabs[index].doc;
    // the encoding was chosen when the file was opened (and can be changed
    // from the Encoding menu since); a new file starts in `charset`
    if doc.path.as_deref() != Some(path) {
        if let Some(charset) = config.charset {
            doc.encoding = charset;
        }
    }
    if let Some(eol) = config.end_of_line {
        if has_other_breaks(&doc.text(), eol) {
            // keep the caret where it was, by line and column
            let caret = doc.sel.caret;
            let line = doc.line_of(caret);
            let col = caret - doc.line_start(line);
            doc.convert_eol(eol);
            let at = (doc.line_start(line) + col).min(doc.line_end(line));
            doc.set_caret(at, false);
        } else {
            doc.eol = eol;
        }
    }
    doc.tidy_for_save(trim, final_newline, typing);
}

/// After a file was saved: an `.editorconfig` written from the editor
/// takes effect at once.
pub fn saved(app: &mut App, index: usize) {
    if let Some(path) = app.tabs[index].doc.path.clone() {
        crate::settings_json::saved(app, &path);
    }
    let is_config = app.tabs[index]
        .doc
        .path
        .as_deref()
        .and_then(Path::file_name)
        .is_some_and(|n| n == editorconfig::FILE_NAME);
    if is_config {
        app.editorconfig.clear();
    }
}

/// Whether `text` has a line break other than `eol`.
fn has_other_breaks(text: &str, eol: Eol) -> bool {
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let found = match b[i] {
            b'\r' if b.get(i + 1) == Some(&b'\n') => {
                i += 1;
                Some(Eol::Windows)
            }
            b'\r' => Some(Eol::Mac),
            b'\n' => Some(Eol::Unix),
            _ => None,
        };
        if found.is_some_and(|f| f != eol) {
            return true;
        }
        i += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use nex_core::editorconfig::IndentSize;

    #[test]
    fn other_breaks() {
        assert!(!has_other_breaks("a\nb\n", Eol::Unix));
        assert!(has_other_breaks("a\r\nb\n", Eol::Unix));
        assert!(!has_other_breaks("a\r\nb\r\n", Eol::Windows));
        assert!(has_other_breaks("a\rb", Eol::Windows));
        assert!(!has_other_breaks("", Eol::Mac));
    }

    #[test]
    fn indentation() {
        let base = Indent {
            size: 4,
            spaces: false,
            backspace_unindents: true,
        };
        // nothing set: Preferences > Indentation
        assert_eq!(apply_indent(&EditorConfig::default(), base), (base, 4));
        // spaces, 2 wide; tabs still shown 8 wide
        let c = EditorConfig {
            indent_spaces: Some(true),
            indent_size: Some(IndentSize::Columns(2)),
            tab_width: Some(8),
            ..Default::default()
        };
        let (i, tab) = apply_indent(&c, base);
        assert!(i.spaces && i.backspace_unindents);
        assert_eq!((i.size, tab), (2, 8));
        // tabs: one tab per level
        let c = EditorConfig {
            indent_spaces: Some(false),
            indent_size: Some(IndentSize::Tab),
            tab_width: Some(3),
            ..Default::default()
        };
        let (i, tab) = apply_indent(&c, base);
        assert!(!i.spaces);
        assert_eq!((i.size, tab), (3, 3));
        // only indent_size: also the tab width
        let c = EditorConfig {
            indent_size: Some(IndentSize::Columns(6)),
            ..Default::default()
        };
        assert_eq!(apply_indent(&c, base).0.size, 6);
        assert_eq!(apply_indent(&c, base).1, 6);
    }
}
