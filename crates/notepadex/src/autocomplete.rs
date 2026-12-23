//! Edit > Auto-Completion without a language server: Function Completion
//! (the language's keywords), Word Completion (the words of the
//! document), Path Completion, and the Function Parameters Hint with its
//! previous/next signature. Preferences > Auto-Completion decides what
//! opens on its own while typing.

use crate::app::App;
use crate::lsp::is_word_char;
use crate::lsp_ui::{CallTip, CompletionEntry, CompletionList};
use crate::resources::cmd::*;
use nex_core::Document;

/// Where the entries of the list come from.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Source {
    /// The keywords of the language (Notepad++'s function completion).
    #[default]
    Keywords,
    Words,
    Both,
    Path,
}

#[derive(Debug, Default)]
pub struct AutoComplete {
    pub source: Source,
}

const PAGE: &str = "Auto-Completion";
const MAX_ENTRIES: usize = 500;

/// The keywords of a language, from langs.model.xml.
fn keywords(app: &App) -> Vec<String> {
    let index = app.active.min(app.tabs.len() - 1);
    let lang = crate::lsp::language_of(app, index);
    let mut out: Vec<String> = crate::styler::language_model(lang.name)
        .map(|(_, lists)| {
            lists
                .iter()
                .flat_map(|(_, words)| words.split_whitespace().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out.dedup();
    out
}

/// The words of `doc` that start with `prefix` (and are longer).
pub fn words(doc: &Document, prefix: &str, ignore_numbers: bool) -> Vec<String> {
    let text = doc.text();
    let mut found: std::collections::HashSet<&str> = Default::default();
    let wanted = |word: &str| {
        word.len() > prefix.len() && !(ignore_numbers && word.chars().all(|c| c.is_ascii_digit()))
    };
    let end_of = |from: usize| {
        let rest = text[from..].char_indices();
        rest.skip_while(|(_, c)| is_word_char(*c))
            .map(|(i, _)| from + i)
            .next()
            .unwrap_or(text.len())
    };
    // where the prefix is, most of a long text is passed over at once
    let mut from = 0;
    while let Some(i) = memchr::memmem::find(&text.as_bytes()[from..], prefix.as_bytes()) {
        let at = from + i;
        let end = end_of(at + prefix.len());
        let starts = text[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !is_word_char(c));
        if starts && wanted(&text[at..end]) {
            found.insert(&text[at..end]);
        }
        // (the rest of the word starts no other one)
        let step = text[at..].chars().next().map_or(1, char::len_utf8);
        from = end.max(at + step);
        if from >= text.len() {
            break;
        }
    }
    let mut out: Vec<String> = found.into_iter().map(String::from).collect();
    out.sort();
    out.truncate(MAX_ENTRIES);
    out
}

/// The text before `caret` that may be a path: back to a space, quote or
/// bracket. Returns the start of the name being typed and the directory.
fn path_before(doc: &Document, caret: usize) -> Option<(usize, String, String)> {
    let line_start = doc.line_start(doc.line_of(caret));
    let before = doc.slice(line_start, caret);
    let start = before
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace() || "\"'<>|(),;=".contains(*c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    let candidate = &before[start..];
    let sep = candidate.rfind(['/', '\\'])?;
    let dir = candidate[..=sep].to_string();
    let partial = candidate[sep + 1..].to_string();
    let name_start = caret - partial.chars().count();
    Some((name_start, dir, partial))
}

#[cfg(not(target_arch = "wasm32"))]
fn path_entries(doc: &Document, dir: &str, partial: &str) -> Vec<String> {
    let mut path = std::path::PathBuf::from(dir);
    if path.is_relative() {
        if let Some(base) = doc.path.as_ref().and_then(|p| p.parent()) {
            path = base.join(path);
        }
    }
    let lower = partial.to_lowercase();
    let mut out: Vec<String> = std::fs::read_dir(&path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.to_lowercase().starts_with(&lower))
        .collect();
    out.sort_by_key(|n| n.to_lowercase());
    out
}

#[cfg(target_arch = "wasm32")]
fn path_entries(_doc: &Document, _dir: &str, _partial: &str) -> Vec<String> {
    Vec::new()
}

/// The entries of `source` for the word before the caret, and its start.
fn entries(app: &App, source: Source) -> (usize, Vec<String>) {
    let tab = &app.tabs[app.active.min(app.tabs.len() - 1)];
    let doc = &tab.doc;
    let caret = doc.sel.caret;
    let page = app.dialogs.preference_page(PAGE);
    let ignore_numbers = page.checked("IDD_AUTOC_IGNORENUMBERS");
    if source == Source::Path {
        return match path_before(doc, caret) {
            Some((start, dir, partial)) => (start, path_entries(doc, &dir, &partial)),
            None => (caret, Vec::new()),
        };
    }
    let start = crate::lsp::word_start(doc, caret);
    let prefix = doc.slice(start, caret);
    let mut list = Vec::new();
    if matches!(source, Source::Keywords | Source::Both) {
        let lower = prefix.to_lowercase();
        list.extend(
            keywords(app)
                .into_iter()
                .filter(|k| k.to_lowercase().starts_with(&lower) && *k != prefix),
        );
    }
    if matches!(source, Source::Words | Source::Both) {
        list.extend(words(doc, &prefix, ignore_numbers));
    }
    list.sort_by_key(|w| w.to_lowercase());
    list.dedup();
    (start, list)
}

/// Shows the list of `source`. `insert_single`: one entry is inserted at
/// once (Word Completion does so). False when there was nothing to show.
fn show(app: &mut App, source: Source, insert_single: bool) -> bool {
    let (start, list) = entries(app, source);
    let tab = app.tab();
    if list.is_empty() {
        tab.view.lsp.completion = None;
        return false;
    }
    if insert_single && list.len() == 1 {
        let caret = tab.doc.sel.caret;
        tab.doc.replace_range(start, caret, &list[0]);
        let to = start + list[0].chars().count();
        tab.doc.set_caret(to, false);
        tab.view.lsp.completion = None;
        return true;
    }
    app.autocomplete.source = source;
    let tab = app.tab();
    tab.view.lsp.completion = Some(CompletionList {
        entries: list
            .into_iter()
            .map(|label| CompletionEntry {
                label,
                detail: None,
                kind: None,
                styled: None,
                deprecated: false,
            })
            .collect(),
        selected: 0,
        word_start: start,
        local: true,
        doc: None,
    });
    tab.view.focus = true;
    true
}

/// What the editor asked of the list this frame: before the language
/// servers see it.
pub fn frame(app: &mut App) {
    if app.tabs.is_empty() {
        return;
    }
    let index = app.active.min(app.tabs.len() - 1);
    // Preferences > Performance > "Allow Auto-Completion" in a large file
    if crate::prefs::large_file(app, index).is_some_and(|l| !l.auto_completion) {
        return;
    }
    let tab_id = app.tabs[index].id;
    let local = app.tabs[index]
        .view
        .lsp
        .completion
        .as_ref()
        .is_some_and(|c| c.local);
    let page = app.dialogs.preference_page(PAGE);
    let hint_on_input = page.checked("IDD_FUNC_CHECK");
    let auto = page.checked("IDD_AUTOC_ENABLECHECK");
    let from = page
        .sliders
        .get("IDC_AUTOC_CHAR_SLIDER")
        .copied()
        .unwrap_or(1.0)
        .max(1.0) as usize;
    let source = match page
        .texts
        .get("radio:IDD_AUTOC_FUNCRADIO")
        .map(String::as_str)
    {
        Some("IDD_AUTOC_WORDRADIO") => Source::Words,
        Some("IDD_AUTOC_FUNCRADIO") => Source::Keywords,
        _ => Source::Both,
    };
    let typed = app.tabs[index].view.lsp.typed;
    // the call tip follows the caret
    if let Some(tip) = &app.tabs[index].view.lsp.calltip {
        let doc = &app.tabs[index].doc;
        if doc.sel.caret <= tip.open || typed == Some(')') {
            app.tabs[index].view.lsp.calltip = None;
        }
    }
    if hint_on_input && typed == Some('(') {
        calltip(app);
    }
    let index = app.active.min(app.tabs.len() - 1);
    // a Notepad++ plugin's list is open: it is the one that completes
    if app.tabs[index].view.popups.list.is_some() {
        return;
    }
    if local {
        let view = &mut app.tabs[index].view.lsp;
        if let Some(i) = view.accept.take() {
            accept(app, i);
            return;
        }
        if let Some(c) = view.typed.take() {
            let src = app.autocomplete.source;
            if is_word_char(c) || (src == Source::Path && c != ' ') {
                show(app, src, false);
            } else {
                app.tabs[index].view.lsp.completion = None;
            }
        }
        return;
    }
    // on each input, when no language server completes
    if let Some(c) = typed {
        if auto && is_word_char(c) && !crate::lsp::server_running(app, tab_id) {
            let doc = &app.tabs[index].doc;
            let caret = doc.sel.caret;
            let typed_len = caret - crate::lsp::word_start(doc, caret);
            if typed_len >= from {
                show(app, source, false);
            }
        }
    }
}

fn accept(app: &mut App, i: usize) {
    let tab = app.tab();
    let Some(list) = tab.view.lsp.completion.take() else {
        return;
    };
    let Some(entry) = list.entries.get(i) else {
        return;
    };
    let caret = tab.doc.sel.caret;
    let start = list.word_start.min(caret);
    tab.doc.replace_range(start, caret, &entry.label);
    let to = start + entry.label.chars().count();
    tab.doc.set_caret(to, false);
    tab.view.reveal_caret = true;
}

// ----- Function Parameters Hint --------------------------------------------------

/// The `(` of the call the caret is in, and the function's name.
fn call_at(doc: &Document, caret: usize) -> Option<(usize, String)> {
    let from = caret.saturating_sub(2000);
    let before: Vec<char> = doc.slice(from, caret).chars().collect();
    let mut depth = 0;
    let mut i = before.len();
    while i > 0 {
        i -= 1;
        match before[i] {
            ')' => depth += 1,
            '(' if depth > 0 => depth -= 1,
            '(' => {
                let mut j = i;
                while j > 0 && before[j - 1] == ' ' {
                    j -= 1;
                }
                let end = j;
                while j > 0 && is_word_char(before[j - 1]) {
                    j -= 1;
                }
                if j == end {
                    return None;
                }
                let name: String = before[j..end].iter().collect();
                return Some((from + i, name));
            }
            ';' | '{' | '}' if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

/// Signatures of function `name` defined in `text`: `name(...)` after a
/// definition keyword or a type, its parameters up to the matching `)`.
pub fn signatures(text: &str, name: &str) -> Vec<String> {
    const DEFINE: [&str; 8] = [
        "fn", "def", "function", "func", "sub", "proc", "void", "static",
    ];
    let mut out = Vec::new();
    let mut search = 0;
    while let Some(found) = text[search..].find(name) {
        let at = search + found;
        search = at + name.len();
        let before = &text[..at];
        if before.chars().next_back().is_some_and(is_word_char) {
            continue;
        }
        let after = text[at + name.len()..].trim_start_matches(' ');
        if !after.starts_with('(') {
            continue;
        }
        // what comes before the name on its line: a keyword or a type
        let line = before.rsplit('\n').next().unwrap_or("").trim();
        let last = line.split_whitespace().last().unwrap_or("");
        let defines = DEFINE.contains(&last)
            || (!line.is_empty()
                && last
                    .chars()
                    .all(|c| is_word_char(c) || "*&<>:,[]".contains(c))
                && !matches!(
                    last,
                    "return" | "new" | "else" | "await" | "yield" | "throw" | "case"
                )
                && !line.ends_with('=')
                && !line.contains('('));
        if !defines {
            continue;
        }
        let open = text.len() - after.len();
        let mut depth = 0;
        let mut end = None;
        for (k, c) in text[open..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(open + k + 1);
                        break;
                    }
                }
                _ => {}
            }
            if k > 600 {
                break;
            }
        }
        let Some(end) = end else {
            continue;
        };
        let sig: String = format!("{name}{}", &text[open..end])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !out.contains(&sig) {
            out.push(sig);
        }
    }
    out
}

/// Edit > Auto-Completion > Function Parameters Hint.
fn calltip(app: &mut App) {
    let tab = app.tab();
    let caret = tab.doc.sel.caret;
    let Some((open, name)) = call_at(&tab.doc, caret) else {
        tab.view.lsp.calltip = None;
        return;
    };
    let signatures = signatures(&tab.doc.text(), &name);
    tab.view.lsp.calltip = (!signatures.is_empty()).then_some(CallTip {
        open,
        signatures,
        current: 0,
        param: None,
    });
}

/// The Auto-Completion commands. False for any other command.
pub fn run(app: &mut App, id: i32) -> bool {
    match id {
        IDM_EDIT_AUTOCOMPLETE => {
            // the language's keywords, or the words when it has none
            if !show(app, Source::Keywords, false) {
                show(app, Source::Words, false);
            }
        }
        IDM_EDIT_AUTOCOMPLETE_CURRENTFILE => {
            show(app, Source::Words, true);
        }
        IDM_EDIT_AUTOCOMPLETE_PATH => {
            show(app, Source::Path, false);
        }
        IDM_EDIT_FUNCCALLTIP => calltip(app),
        IDM_EDIT_FUNCCALLTIP_PREVIOUS | IDM_EDIT_FUNCCALLTIP_NEXT => {
            if let Some(tip) = app.tab().view.lsp.calltip.as_mut() {
                let n = tip.signatures.len();
                tip.current = if id == IDM_EDIT_FUNCCALLTIP_NEXT {
                    (tip.current + 1) % n
                } else {
                    (tip.current + n - 1) % n
                };
            }
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_list() {
        let doc = Document::from_bytes(b"alpha alphabet beta alpha 123 al");
        assert_eq!(words(&doc, "al", false), ["alpha", "alphabet"]);
        assert!(!words(&doc, "", true).contains(&"123".to_string()));
    }

    #[test]
    fn signatures_of_definitions() {
        let text =
            "fn add(a: i32, b: i32) -> i32 {}\nlet x = add(1, 2);\nint add(int a,\n    int b);\n";
        assert_eq!(
            signatures(text, "add"),
            ["add(a: i32, b: i32)", "add(int a, int b)"]
        );
        let doc = Document::from_bytes(b"x = add(1, f(2), ");
        assert_eq!(call_at(&doc, doc.len_chars()), Some((7, "add".to_string())));
    }

    #[test]
    fn paths() {
        let doc = Document::from_bytes(b"open \"src/ma");
        let (start, dir, partial) = path_before(&doc, doc.len_chars()).unwrap();
        assert_eq!((start, dir.as_str(), partial.as_str()), (10, "src/", "ma"));
    }
}
