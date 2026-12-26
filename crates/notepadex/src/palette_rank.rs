//! The order of the command palette's results, the same in all its modes:
//! how well a result matches what was typed, then what was used before
//! ([`History`]) and how important it is ([`command`], [`symbol`]).
//!
//! The three are added up. The steps between the kinds of matches
//! ([`EXACT`] and below) are chosen so that history and importance decide
//! among matches that are about as good, and cannot lift letters scattered
//! over a name above a name that starts with what was typed.

use crate::palette::{Action, Entry};
use crate::resources::cmd::*;
use std::collections::HashMap;

/// The whole name was typed.
const EXACT: i32 = 130;
/// The same of a setting or command that [`is_special`].
pub const EXACT_SPECIAL: i32 = 95;
/// The name starts with it.
const PREFIX: i32 = 80;
/// A later word of the name starts with it.
const WORD: i32 = 70;
/// [`PREFIX`] or [`WORD`], and the match ends with a word.
const WHOLE_WORD: i32 = 10;
/// Several words of the name start with parts of it ("fsa": File: Save As).
const WORDS: i32 = 60;
/// It is inside of a word.
const INSIDE: i32 = 45;
/// Its letters are here and there.
const SCATTERED: i32 = 25;

/// Found by what stands before the name: the menu of a command, the folder
/// of a file.
pub const IN_PATH: i32 = -20;
/// An open document, next to the files of the workspace.
pub const OPEN: i32 = 15;

/// How well the chars `matched` cover a name: `lower` are its chars and
/// `starts` tells where its words start.
pub fn quality(matched: &[usize], lower: &[char], starts: &[bool]) -> i32 {
    let (Some(&first), Some(&last)) = (matched.first(), matched.last()) else {
        return 0;
    };
    // the pieces, going on over spaces and punctuation, and those of them
    // that do not start with a word
    let (mut pieces, mut inside) = (1, !starts[first] as i32);
    for pair in matched.windows(2) {
        if lower[pair[0] + 1..pair[1]]
            .iter()
            .any(|c| c.is_alphanumeric())
        {
            pieces += 1;
            inside += !starts[pair[1]] as i32;
        }
    }
    let rest = &lower[last + 1..];
    let whole = match rest.first() {
        Some(c) if c.is_alphanumeric() => 0,
        _ => WHOLE_WORD,
    };
    match (pieces, inside) {
        (1, 0) if first == 0 && rest.iter().all(|c| matches!(c, '.' | '…')) => EXACT,
        (1, 0) if first == 0 => PREFIX + whole,
        (1, 0) => WORD + whole,
        (1, _) => INSIDE,
        (_, 0) => (WORDS - 2 * (pieces - 1)).max(INSIDE + 1),
        _ => (SCATTERED - 3 * inside).max(5),
    }
}

/// What something used `times` times is worth, `place` things having been
/// used after it: 12 to 30.
pub fn used(place: usize, times: u32) -> i32 {
    let recency = match place {
        0 => 9,
        1..3 => 7,
        3..10 => 4,
        10..25 => 2,
        _ => 0,
    };
    9 + 3 * times.clamp(1, 4) as i32 + recency
}

/// What was picked in the palette, the latest first, and how often.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct History(Vec<(String, u32)>);

impl History {
    /// It remembers this many.
    pub const MOST: usize = 200;

    pub fn add(&mut self, name: &str) {
        let times = match self.0.iter().position(|(n, _)| n == name) {
            Some(i) => self.0.remove(i).1,
            None => 0,
        };
        self.0
            .insert(0, (name.to_string(), times.saturating_add(1)));
        self.0.truncate(Self::MOST);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Its names, with their place and how often they were used.
    pub fn places(&self) -> HashMap<&str, (usize, u32)> {
        self.0
            .iter()
            .enumerate()
            .map(|(i, (name, times))| (name.as_str(), (i, *times)))
            .collect()
    }

    /// The lines kept in the history file. Commands named after a file or
    /// document are left out: those lists have their own history, which can
    /// be turned off and cleared.
    pub fn lines(&self) -> impl Iterator<Item = String> + '_ {
        self.0
            .iter()
            .filter(|(name, _)| !names_a_document(name) && !name.contains(['\n', '\r']))
            .map(|(name, times)| format!("{times} {name}"))
    }

    /// Takes back one of [`History::lines`], after those read before.
    pub fn read(&mut self, line: &str) {
        if let Some((times, name)) = line.split_once(' ') {
            if let (Ok(times), true) = (times.parse(), self.0.len() < Self::MOST) {
                let name = crate::native_lang::current_label(name);
                self.0.push((name.into_owned(), times));
            }
        }
    }
}

fn names_a_document(label: &str) -> bool {
    [
        "File: Recent Files: ",
        "File: Closed Without Saving: ",
        "Compare: Compare with Document: ",
    ]
    .iter()
    .any(|list| label.starts_with(list))
}

/// The commands most people need, the most important first. They are listed
/// right after the recently used ones while nothing is typed.
pub const IMPORTANT: &[i32] = &[
    IDM_FILE_SAVE,
    IDM_FILE_OPEN,
    IDM_FILE_NEW,
    IDM_SEARCH_FIND,
    IDM_SEARCH_REPLACE,
    IDM_SEARCH_FINDINFILES,
    IDM_FILE_SAVEAS,
    IDM_FILE_SAVEALL,
    IDM_FILE_CLOSE,
    IDM_SETTING_PREFERENCE,
    IDM_FILE_OPENFOLDERASWORKSPACE,
    crate::file_finder::CMD_GO_TO_FILE,
    IDM_SEARCH_GOTOLINE,
    IDM_VIEW_WRAP,
    IDM_EDIT_BLOCK_COMMENT,
    crate::formatters::CMD_FORMAT,
    IDM_FILE_RELOAD,
    IDM_FILE_CLOSEALL,
    IDM_EDIT_UNDO,
    IDM_EDIT_REDO,
    IDM_EDIT_CUT,
    IDM_EDIT_COPY,
    IDM_EDIT_PASTE,
    IDM_EDIT_SELECTALL,
    IDM_EDIT_DUP_LINE,
    IDM_EDIT_TRIMTRAILING,
    IDM_FORMAT_CONV2_AS_UTF_8,
    IDM_VIEW_FULLSCREENTOGGLE,
    IDM_VIEW_FUNC_LIST,
    IDM_VIEW_DOC_MAP,
    IDM_LANGSTYLE_CONFIG_DLG,
    IDM_SETTING_SHORTCUT_MAPPER,
    IDM_FILE_RENAME,
    IDM_FILE_PRINT,
    IDM_ABOUT,
];

/// Its place in [`IMPORTANT`]; `None` for its copies in the context menus.
pub fn important(e: &Entry) -> Option<usize> {
    let at = |id: &i32| e.action == Action::Command(*id);
    IMPORTANT
        .iter()
        .position(at)
        .filter(|_| !in_context_menu(e))
}

/// The menus of commands for one kind of document, and of the plugins.
const SPECIAL_MENUS: &[&str] = &[
    "Canvas",
    "Diagram",
    "Graph",
    "HEX-Editor",
    "Huge File",
    "Image",
    "Kanban",
    "Log Viewer",
    "Markdown Table",
    "Plugins",
    "PDF",
    "Structured Data",
    "UMLet",
];

fn menu(e: &Entry) -> &str {
    e.label.split(": ").next().unwrap_or_default()
}

/// Whether its name says little without the page or menu it is in.
pub fn is_special(e: &Entry) -> bool {
    match &e.action {
        Action::Setting { control, .. } => control.is_some(),
        _ => SPECIAL_MENUS.contains(&menu(e)),
    }
}

fn in_context_menu(e: &Entry) -> bool {
    let menu = menu(e);
    menu.ends_with("Context Menu") || menu == "Tray Icon Menu"
}

/// How important a command is, -14 to 20. Those of [`IMPORTANT`] come
/// first, then the ones high up in the menus or with a keyboard shortcut;
/// commands for special documents, lists of documents, settings and the copies of commands in the context
/// menus come last.
pub fn command(e: &Entry, shortcut: bool) -> i32 {
    match &e.action {
        Action::Command(_) => {}
        Action::Setting { control: None, .. } => return -4,
        Action::Setting { .. } => return -14,
        _ => return 0,
    }
    if in_context_menu(e) {
        return -12;
    }
    if names_a_document(&e.label) {
        return -8;
    }
    if let Some(i) = important(e) {
        return 20 - i as i32 / 4;
    }
    if is_special(e) {
        return -4;
    }
    let depth = match e.label.matches(": ").count() {
        0 | 1 => 6,
        2 => 3,
        _ => 0,
    };
    depth + if shortcut { 4 } else { 0 }
}

/// How important a symbol is: types, then functions, and the outer ones
/// before those inside of others. `label` is indented by its depth, and
/// `detail` starts with its kind when a language server found it.
pub fn symbol(label: &str, detail: &str) -> i32 {
    let kind = detail.split("  ").next().unwrap_or_default();
    let kind = match kind {
        "class" | "struct" | "interface" | "enum" | "module" | "namespace" | "package" => 8,
        "function" | "method" | "constructor" => 6,
        "constant" | "type parameter" => 2,
        _ => 0,
    };
    let depth = label.chars().take_while(|c| *c == ' ').count() / 2;
    kind - 2 * depth.min(4) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_keeps_order_and_counts() {
        let mut h = History::default();
        for name in ["a", "b", "a", "File: Recent Files: /secret.txt", "c: d"] {
            h.add(name);
        }
        assert_eq!(h.places()["c: d"], (0, 1));
        assert_eq!(h.places()["a"], (2, 2));
        // files are not written down
        let lines: Vec<String> = h.lines().collect();
        assert_eq!(lines, ["1 c: d", "2 a", "1 b"]);
        let mut back = History::default();
        lines.iter().for_each(|l| back.read(l));
        back.read("nonsense");
        assert_eq!(back.places()["a"], (1, 2));
        assert_eq!(back.places().len(), 3);
        for i in 0..500 {
            h.add(&i.to_string());
        }
        assert_eq!(h.places().len(), History::MOST);
    }

    #[test]
    fn more_and_later_use_is_worth_more() {
        assert!(used(0, 1) > used(1, 1) && used(1, 1) > used(30, 1));
        assert!(used(5, 4) > used(5, 1));
        // the step between a scattered match and the start of a word is
        // more than a single use
        assert!(SCATTERED - 3 + used(0, 1) < WORD);
    }
}
