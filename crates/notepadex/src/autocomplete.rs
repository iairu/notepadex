//! Edit > Auto-Completion without a language server: Function Completion
//! (the language's functions and keywords, crate::api_list), Word Completion (the words of the
//! document), Path Completion, and the Function Parameters Hint with its
//! previous/next signature. The functions the built-in language engine
//! does not know come from here too ([`add_functions`]). Preferences > Auto-Completion decides what
//! opens on its own while typing.

use crate::api_list::{ApiList, Signature};
use crate::app::App;
use crate::lsp::is_word_char;
use crate::lsp_ui::{CallTip, CompletionEntry, CompletionList, LocalTip};
use crate::resources::cmd::*;
use crate::workers::Making;
use nex_core::Document;

/// Where the entries of the list come from.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Source {
    /// The functions and keywords of the language (Notepad++'s function completion).
    #[default]
    Functions,
    Words,
    Both,
    Path,
    /// The choices of a place in a snippet: typing closes the list.
    Choices,
}

#[derive(Debug, Default)]
pub struct AutoComplete {
    pub source: Source,
    /// The tab, revision and caret the hint was last brought up to date
    /// for.
    hinted: Option<(u64, u64, usize)>,
    /// The definitions of the functions around the caret in a long
    /// document.
    defined: Option<Defined>,
    /// The same for the list.
    listed: Option<(u64, u64, usize)>,
    /// The words of a long document, for the word being typed.
    scan: Option<Scan>,
    /// The tab, revision and caret whose list lacks the words that are
    /// still looked for.
    lacks_words: Option<(u64, u64, usize)>,
}

/// From this many bytes on the words of a document are looked for on
/// another thread: the typing does not wait for them.
const LONG: usize = crate::workers::SMALL;

/// The words of a long document that go on from what was typed of a word,
/// as they were when the search began. They serve the rest of the word too.
#[derive(Debug)]
struct Scan {
    tab: u64,
    at: nex_core::TextState,
    /// Where the word starts: the character and the byte.
    start: (usize, usize),
    prefix: String,
    ignore_numbers: bool,
    /// Sorted, once they are found.
    found: std::sync::Arc<std::sync::OnceLock<Vec<String>>>,
    /// Set when nobody needs them any more.
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// What a long document defines of the functions whose call the caret is
/// in. It is looked for once for them, not at every key in their arguments.
#[derive(Debug)]
struct Defined {
    tab: u64,
    lineage: u64,
    /// The names of the calls, and whether only what a keyword defines
    /// counts.
    names: Vec<(String, bool)>,
    /// The signatures of each, once they are found.
    found: Option<Vec<Vec<String>>>,
    making: Option<Making<Vec<Vec<String>>>>,
}

impl Defined {
    /// Takes what was found. True when that is new.
    fn receive(&mut self) -> bool {
        let Some(made) = self.making.as_ref().and_then(Making::take) else {
            return false;
        };
        self.making = None;
        self.found = made;
        true
    }
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Scan {
    fn start(
        tab: u64,
        doc: &Document,
        start: usize,
        prefix: &str,
        ignore_numbers: bool,
        wake: egui::Context,
    ) -> Scan {
        let scan = Scan {
            tab,
            at: doc.text_state(),
            start: (start, doc.char_to_offset(start)),
            prefix: prefix.to_string(),
            ignore_numbers,
            found: Default::default(),
            stop: Default::default(),
        };
        let (found, stop) = (scan.found.clone(), scan.stop.clone());
        let (rope, prefix) = (doc.rope().clone(), scan.prefix.clone());
        crate::platform::on_thread(move || {
            let text = rope.to_string();
            drop(rope);
            if let Some(words) = words_in(&text, &prefix, ignore_numbers, &stop) {
                let _ = found.set(words);
                wake.request_repaint();
            }
        });
        scan
    }

    /// Whether these are the words for `prefix`, typed at `start`: nothing
    /// but that word changed since.
    fn serves(
        &self,
        tab: u64,
        doc: &Document,
        start: usize,
        prefix: &str,
        ignore_numbers: bool,
    ) -> bool {
        let word = self.start.1..=self.start.1 + self.prefix.len();
        self.tab == tab
            && self.start.0 == start
            && self.ignore_numbers == ignore_numbers
            && prefix.starts_with(&self.prefix)
            && (doc.is_state(&self.at)
                || doc
                    .change_since(&self.at)
                    .is_some_and(|c| word.contains(&c.start) && word.contains(&c.old_end)))
    }

    /// The words that go on from `prefix`, once they are found.
    fn words(&self, prefix: &str) -> Option<Vec<String>> {
        let found = self.found.get()?;
        let from = found.partition_point(|w| w.as_str() < prefix);
        Some(
            found[from..]
                .iter()
                .take_while(|w| w.starts_with(prefix))
                .filter(|w| w.len() > prefix.len())
                .take(MAX_ENTRIES)
                .cloned()
                .collect(),
        )
    }
}

const PAGE: &str = "Auto-Completion";
const MAX_ENTRIES: usize = 500;

/// LSP `CompletionItemKind`s.
const FUNCTION: u32 = 3;
const KEYWORD: u32 = 14;

fn api_of(app: &App) -> std::sync::Arc<ApiList> {
    let index = app.active.min(app.tabs.len() - 1);
    crate::api_list::of(crate::lsp::language_of(app, index))
}

fn starts_with(name: &str, prefix: &str, ignore_case: bool) -> bool {
    match name.get(..prefix.len()) {
        Some(head) => head == prefix || (ignore_case && head.eq_ignore_ascii_case(prefix)),
        None => false,
    }
}

/// The names of `api` that go on from `before`, the line up to the caret,
/// whose last word starts at byte `word`. A name can start before the word
/// (`string.format`, `#define`): only its part from the word on is
/// returned, with whether it is a function.
fn functions<'a>(api: &'a ApiList, before: &str, word: usize) -> Vec<(&'a str, bool)> {
    let mut starts: Vec<usize> = Vec::new();
    let mut next_is_word = before[word..].chars().next().is_some_and(is_word_char);
    for (i, c) in before[..word].char_indices().rev() {
        if c.is_whitespace() || word - i > 80 {
            break;
        }
        let is_word = is_word_char(c);
        if !(is_word && next_is_word) {
            // the character after this one starts a name
            starts.push(i + c.len_utf8());
        }
        next_is_word = is_word;
        let first = before[..i].chars().next_back();
        if first.is_none_or(char::is_whitespace) {
            starts.push(i);
        }
    }
    starts.retain(|s| *s < word);
    // the longest qualifier first
    starts.sort();
    starts.dedup();
    let matching = |start: usize| {
        let (prefix, skip) = (&before[start..], word - start);
        api.names
            .iter()
            .filter(move |n| n.name.len() > prefix.len() && starts_with(&n.name, prefix, true))
            .map(move |n| (&n.name[skip..], n.function))
    };
    let mut out = Vec::new();
    for start in starts {
        out.extend(matching(start));
        if !out.is_empty() {
            // `string.` belongs to the name; a `-` or `:` may not
            if before[start..word].contains(is_word_char) {
                return out;
            }
            break;
        }
    }
    out.extend(matching(word));
    out
}

/// [`functions`] at the caret of the active document.
fn functions_at(api: &ApiList, doc: &Document, start: usize, caret: usize) -> Vec<(String, bool)> {
    let line = doc.line_start(doc.line_of(caret));
    // (a line can be very long)
    let from = line.max(start.saturating_sub(100));
    let before = doc.slice(from, caret);
    let word = before
        .char_indices()
        .nth(start - from)
        .map_or(before.len(), |(i, _)| i);
    functions(api, &before, word)
        .into_iter()
        .map(|(n, f)| (n.to_string(), f))
        .collect()
}

/// Adds the language's functions to what the built-in language engine
/// offers for the word at `start`: it knows the language, but fewer
/// functions.
pub fn add_functions(app: &App, start: usize, items: &mut Vec<nex_lsp::CompletionItem>) {
    let api = api_of(app);
    let doc = &app.tabs[app.active.min(app.tabs.len() - 1)].doc;
    let caret = doc.sel.caret;
    if start > caret {
        return;
    }
    let known: std::collections::HashSet<String> =
        items.iter().map(|i| i.label.to_lowercase()).collect();
    for (name, function) in functions_at(&api, doc, start, caret) {
        // (the engine's `#include` is `include` here)
        let lower = name.to_lowercase();
        if known.contains(&lower) || known.contains(&format!("#{lower}")) {
            continue;
        }
        items.push(nex_lsp::CompletionItem {
            label: name.clone(),
            kind: Some(if function { FUNCTION } else { KEYWORD }),
            insert_text: name.clone(),
            filter_text: name.clone(),
            sort_text: name,
            ..Default::default()
        });
    }
}

/// The words of `doc` that start with `prefix` (and are longer).
pub fn words(doc: &Document, prefix: &str, ignore_numbers: bool) -> Vec<String> {
    let mut out = words_in(&doc.text(), prefix, ignore_numbers, &Default::default())
        .expect("nobody stops it");
    out.truncate(MAX_ENTRIES);
    out
}

/// All the words of `text` that start with `prefix` (and are longer),
/// sorted. `None` when it was told to `stop`.
fn words_in(
    text: &str,
    prefix: &str,
    ignore_numbers: bool,
    stop: &std::sync::atomic::AtomicBool,
) -> Option<Vec<String>> {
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
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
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
    Some(out)
}

/// The words of the active document for `prefix`, typed at `start`. Those
/// of a long one are looked for in the background: `None` until then.
fn typed_words(
    app: &mut App,
    start: usize,
    prefix: &str,
    ignore_numbers: bool,
) -> Option<Vec<String>> {
    let index = app.active.min(app.tabs.len() - 1);
    let tab = &app.tabs[index];
    let wake = tab
        .view
        .fold_wake
        .clone()
        .filter(|_| cfg!(not(target_arch = "wasm32")) && tab.doc.len_bytes() >= LONG);
    let Some(wake) = wake else {
        return Some(words(&tab.doc, prefix, ignore_numbers));
    };
    let scan = &mut app.autocomplete.scan;
    if !scan
        .as_ref()
        .is_some_and(|s| s.serves(tab.id, &tab.doc, start, prefix, ignore_numbers))
    {
        *scan = Some(Scan::start(
            tab.id,
            &tab.doc,
            start,
            prefix,
            ignore_numbers,
            wake,
        ));
    }
    scan.as_ref()?.words(prefix)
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
    let folder = path.clone();
    let list = move || {
        let mut out: Vec<String> = std::fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        out.sort_by_key(|n| n.to_lowercase());
        out
    };
    let mut out = crate::drives::ask(&path, list).unwrap_or_default();
    out.retain(|n| n.to_lowercase().starts_with(&lower));
    out
}

#[cfg(target_arch = "wasm32")]
fn path_entries(_doc: &Document, _dir: &str, _partial: &str) -> Vec<String> {
    Vec::new()
}

/// An entry of the list: its text, its LSP kind and what is said about it.
type Entry = (String, Option<u32>, Option<String>);

/// The entries of `source` for the word before the caret, with the kind of
/// those the language knows, and the word's start. In a SQL document the
/// names of the connected database come first. `wait`: those of a
/// long document are waited for too.
fn entries(app: &mut App, source: Source, wait: bool) -> (usize, Vec<Entry>) {
    app.autocomplete.lacks_words = None;
    let tab = &app.tabs[app.active.min(app.tabs.len() - 1)];
    let doc = &tab.doc;
    let caret = doc.sel.caret;
    let page = app.dialogs.preference_page(PAGE);
    let ignore_numbers = page.checked("IDD_AUTOC_IGNORENUMBERS");
    if source == Source::Path {
        return match path_before(doc, caret) {
            Some((start, dir, partial)) => {
                let found = path_entries(doc, &dir, &partial);
                (start, found.into_iter().map(|e| (e, None, None)).collect())
            }
            None => (caret, Vec::new()),
        };
    }
    if source == Source::Choices {
        return (caret, Vec::new());
    }
    let start = crate::lsp::word_start(doc, caret);
    let prefix = doc.slice(start, caret);
    let names = crate::database::suggest(app);
    if let Some(n) = names.as_ref().filter(|n| n.only) {
        return (n.start, n.entries());
    }
    let doc = &app.tabs[app.active.min(app.tabs.len() - 1)].doc;
    let mut list: Vec<Entry> = Vec::new();
    if matches!(source, Source::Functions | Source::Both) {
        let known = functions_at(&api_of(app), doc, start, caret);
        list.extend(
            known
                .into_iter()
                .map(|(n, f)| (n, Some(if f { FUNCTION } else { KEYWORD }), None)),
        );
    }
    if matches!(source, Source::Words | Source::Both) {
        let words = if wait {
            Some(words(doc, &prefix, ignore_numbers))
        } else {
            typed_words(app, start, &prefix, ignore_numbers)
        };
        if words.is_none() {
            app.autocomplete.lacks_words = Some(state_of(app));
        }
        let words = words.unwrap_or_default();
        list.extend(words.into_iter().map(|w| (w, None, None)));
    }
    // of a word and a function the function stays
    list.sort_by_cached_key(|(w, kind, _)| (w.to_lowercase(), w.clone(), kind.unwrap_or(u32::MAX)));
    list.dedup_by(|b, a| a.0 == b.0);
    if source != Source::Words
        && !app.tabs[app.active.min(app.tabs.len() - 1)]
            .doc
            .has_multiple()
    {
        // after a function of the same name
        let view = &app.tabs[app.active.min(app.tabs.len() - 1)].view;
        list.extend(crate::snippets::entries(view, &prefix));
        list.sort_by_cached_key(|e| e.0.to_lowercase());
    }
    if let Some(n) = names.filter(|n| n.start == start) {
        let mut all = n.entries();
        let known: std::collections::HashSet<String> =
            all.iter().map(|e| e.0.to_lowercase()).collect();
        list.retain(|e| !known.contains(&e.0.to_lowercase()));
        all.append(&mut list);
        list = all;
    }
    (start, list)
}

/// Shows the list of `source`. `insert_single`: one entry is inserted at
/// once (Word Completion does so). False when there was nothing to show.
fn show(app: &mut App, source: Source, insert_single: bool) -> bool {
    let (start, list) = entries(app, source, insert_single);
    app.autocomplete.source = source;
    let tab = app.tab();
    if list.is_empty() {
        tab.view.lsp.completion = None;
        return false;
    }
    if insert_single && list.len() == 1 {
        let caret = tab.doc.sel.caret;
        tab.doc.replace_range(start, caret, &list[0].0);
        let to = start + list[0].0.chars().count();
        tab.doc.set_caret(to, false);
        tab.view.lsp.completion = None;
        return true;
    }
    let tab = app.tab();
    tab.view.lsp.completion = Some(CompletionList {
        entries: list
            .into_iter()
            .map(|(label, kind, detail)| CompletionEntry {
                label,
                detail,
                kind,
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
    app.autocomplete.listed = Some(state_of(app));
    true
}

/// The active tab, its revision and its caret.
fn state_of(app: &mut App) -> (u64, u64, usize) {
    let tab = app.tab();
    (tab.id, tab.doc.revision(), tab.doc.sel.caret)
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
    if std::mem::take(&mut app.tabs[index].view.snippets.choosing) {
        app.autocomplete.source = Source::Choices;
        app.autocomplete.listed = Some(state_of(app));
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
    let from = crate::lang_prefs::from_nth(page);
    let source = match page
        .texts
        .get("radio:IDD_AUTOC_FUNCRADIO")
        .map(String::as_str)
    {
        Some("IDD_AUTOC_WORDRADIO") => Source::Words,
        Some("IDD_AUTOC_FUNCRADIO") => Source::Functions,
        _ => Source::Both,
    };
    let typed = app.tabs[index].view.lsp.typed;
    // a server's call tip closes with the call; ours follows the caret
    if let Some(tip) = &app.tabs[index].view.lsp.calltip {
        let doc = &app.tabs[index].doc;
        if tip.local.is_none() && (doc.sel.caret <= tip.open || typed == Some(')')) {
            app.tabs[index].view.lsp.calltip = None;
        }
    }
    let api = api_of(app);
    // (a server that knows the parameters is asked on the separator itself)
    let opens = typed == Some(api.start)
        || (typed == Some(api.separator) && !crate::lsp::server_running(app, tab_id));
    if hint_on_input && opens {
        calltip(app);
    } else if (app.autocomplete.defined.as_mut()).is_some_and(|d| d.receive() && d.tab == tab_id) {
        // the definitions of a long document were found
        calltip(app);
    } else {
        follow(app);
    }
    let index = app.active.min(app.tabs.len() - 1);
    // a Notepad++ plugin's list is open: it is the one that completes
    if app.tabs[index].view.popups.list.is_some() {
        return;
    }
    // the words of a long document were found: the list gets them, unless
    // the caret moved on
    let found = app
        .autocomplete
        .scan
        .as_ref()
        .is_some_and(|s| s.found.get().is_some());
    if found && typed.is_none() {
        let now = state_of(app);
        if app.autocomplete.lacks_words.take() == Some(now) {
            let chosen = app.tabs[index].view.lsp.completion.as_ref().map(|c| {
                let label = c.entries.get(c.selected).map(|e| e.label.clone());
                (c.selected > 0).then_some(label).flatten()
            });
            show(app, app.autocomplete.source, false);
            // what was selected in the shorter list stays so
            if let (Some(Some(label)), Some(c)) = (chosen, &mut app.tabs[index].view.lsp.completion)
            {
                c.selected = c.entries.iter().position(|e| e.label == label).unwrap_or(0);
            }
            return;
        }
    }
    if local {
        let view = &mut app.tabs[index].view.lsp;
        if let Some(i) = view.accept.take() {
            accept(app, i);
            return;
        }
        if let Some(c) = view.typed.take() {
            let src = app.autocomplete.source;
            if is_word_char(c) || (src == Source::Path && c != ' ') || names_after(app, c) {
                show(app, src, false);
            } else {
                app.tabs[index].view.lsp.completion = None;
            }
            return;
        }
        // the caret moved away: the list closes, unless a character of the
        // word was deleted
        let now = state_of(app);
        let Some(then) = app.autocomplete.listed.filter(|l| *l != now) else {
            return;
        };
        let start = app.tabs[index].view.lsp.completion.as_ref();
        let in_word = start.is_some_and(|l| now.2 > l.word_start);
        if now.0 == then.0 && now.1 != then.1 && now.2 < then.2 && in_word {
            show(app, app.autocomplete.source, false);
        } else {
            app.tabs[index].view.lsp.completion = None;
        }
        return;
    }
    // on each input, when no language server completes
    if let Some(c) = typed {
        if auto && !crate::lsp::server_running(app, tab_id) && names_after(app, c) {
            show(app, source, false);
        } else if auto && is_word_char(c) && !crate::lsp::server_running(app, tab_id) {
            let doc = &app.tabs[index].doc;
            let caret = doc.sel.caret;
            let typed_len = caret - crate::lsp::word_start(doc, caret);
            if typed_len >= from {
                show(app, source, false);
            }
        }
    }
}

/// Whether names of the connected database come after `c`, just typed:
/// `orders.`.
fn names_after(app: &mut App, c: char) -> bool {
    c == '.' && crate::database::suggest(app).is_some_and(|n| n.only)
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
    if entry.kind == Some(crate::snippets::KIND) {
        let name = entry.detail.as_deref();
        if let Some(t) = crate::snippets::chosen(&tab.view, &entry.label, name) {
            let (indent, _) = crate::lang_prefs::active_indent_and_tab(app);
            let tab = app.tab();
            crate::snippets::insert(&mut tab.doc, &mut tab.view, (start, caret), &t, indent);
        }
        return;
    }
    // a name in quotes brings its closing one, which may be there already
    let mut end = caret;
    let quoted = entry.label.starts_with(['"', '`']);
    let close = match tab.doc.slice(start, caret).chars().next() {
        Some('[') => Some(']'),
        c => c,
    };
    if quoted && start < caret && close.is_some_and(|c| !is_word_char(c)) {
        let next = tab.doc.slice(caret, (caret + 1).min(tab.doc.len_chars()));
        if next.chars().next() == close {
            end += 1;
        }
    }
    crate::snippets::replace_word(&mut tab.doc, start, end, &entry.label);
    tab.view.reveal_caret = true;
}

// ----- Function Parameters Hint --------------------------------------------------

/// A call the caret is in.
#[derive(Debug, Clone, PartialEq)]
struct Call {
    /// Where its `(` is.
    open: usize,
    /// The word before the `(`.
    name: String,
    /// The same with what it belongs to (`string.format`).
    full: String,
    /// The number of the parameter the caret is in.
    arg: usize,
}

/// The calls around the caret, the innermost first.
fn calls_at(doc: &Document, caret: usize, api: &ApiList) -> Vec<Call> {
    enum Open {
        Call(Call),
        Bracket,
        Brace,
    }
    const BACK: usize = 2000;
    // from the start of a line, so as not to start inside a string
    let from = caret.saturating_sub(BACK);
    let line = doc.line_start(doc.line_of(from));
    let from = if from - line <= BACK { line } else { from };
    let text: Vec<char> = doc.slice(from, caret).chars().collect();
    let mut open: Vec<Open> = Vec::new();
    // closes the last `is`, and what is still open in it
    let close = |open: &mut Vec<Open>, is: fn(&Open) -> bool, through_braces: bool| {
        for i in (0..open.len()).rev() {
            if is(&open[i]) {
                open.truncate(i);
                return;
            }
            if matches!(open[i], Open::Brace) && !through_braces {
                return;
            }
        }
    };
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        if c == '"' || c == '\'' {
            // a string: over it, or to the end of its line
            let mut j = i + 1;
            while j < text.len() && text[j] != c && text[j] != '\n' {
                j += if text[j] == '\\' { 2 } else { 1 };
            }
            let closed = text.get(j) == Some(&c);
            // an apostrophe or a lifetime is none
            let word = i > 0 && (is_word_char(text[i - 1]) || "<&".contains(text[i - 1]));
            if closed || c == '"' || !word {
                i = j + 1;
                continue;
            }
        } else if c == api.start {
            let mut end = i;
            while end > 0 && text[end - 1] == ' ' {
                end -= 1;
            }
            let mut a = end;
            while a > 0 && is_word_char(text[a - 1]) {
                a -= 1;
            }
            let mut b = end;
            while b > 0 && (is_word_char(text[b - 1]) || api.word_chars.contains(text[b - 1])) {
                b -= 1;
            }
            open.push(Open::Call(Call {
                open: from + i,
                name: text[a..end].iter().collect(),
                full: text[b..end].iter().collect(),
                arg: 0,
            }));
        } else if c == api.stop {
            close(&mut open, |o| matches!(o, Open::Call(_)), false);
        } else if c == api.separator {
            if let Some(Open::Call(call)) = open.last_mut() {
                call.arg += 1;
            }
        } else if c == api.terminal {
            // the statement ended, not the block it is in
            while !matches!(open.last(), None | Some(Open::Brace)) {
                open.pop();
            }
        } else {
            match c {
                '[' => open.push(Open::Bracket),
                '{' => open.push(Open::Brace),
                ']' => close(&mut open, |o| matches!(o, Open::Bracket), false),
                '}' => close(&mut open, |o| matches!(o, Open::Brace), true),
                _ => {}
            }
        }
        i += 1;
    }
    let mut out = Vec::new();
    for o in open.into_iter().rev() {
        match o {
            Open::Call(call) if !call.name.is_empty() => out.push(call),
            // in a block inside the call
            Open::Brace => break,
            _ => {}
        }
    }
    out
}

/// The signatures of a call in the language's function list.
fn listed_of(call: &Call, api: &ApiList) -> Vec<Signature> {
    let mut listed = api.signatures(&call.full);
    if listed.is_empty() && !api.qualified() {
        listed = api.signatures(&call.name);
    }
    listed.to_vec()
}

/// What the document defines of `names`, each with whether only what a
/// keyword defines counts: of tab `tab`, which in a long document is found
/// in the background. Empty until then.
fn defined(app: &mut App, names: Vec<(String, bool)>) -> Vec<Vec<String>> {
    let index = app.active.min(app.tabs.len() - 1);
    let tab = &app.tabs[index];
    let all = |text: &str, names: &[(String, bool)]| -> Vec<Vec<String>> {
        let one = |(name, keyword): &(String, bool)| signatures(text, name, *keyword);
        names.iter().map(one).collect()
    };
    let wake = tab.view.fold_wake.as_ref();
    let Some(ctx) = wake.filter(|_| tab.doc.len_bytes() >= LONG) else {
        return all(&tab.doc.text(), &names);
    };
    let (id, lineage) = (tab.id, tab.doc.lineage());
    let old = app.autocomplete.defined.take();
    let mut d = old
        .filter(|d| d.tab == id && d.lineage == lineage && d.names == names)
        .unwrap_or_else(|| {
            let (text, names) = (tab.doc.frozen_text(), names.clone());
            let work = move || all(&text.into_text(), &names);
            Defined {
                tab: id,
                lineage,
                names: Vec::new(),
                found: None,
                making: Some(Making::start(ctx, work)),
            }
        });
    d.receive();
    let none = || vec![Vec::new(); names.len()];
    let found = d.found.clone().unwrap_or_else(none);
    d.names = names;
    app.autocomplete.defined = Some(d);
    found
}

/// What the hint says about a call: the definitions in the document, then
/// the language's function list.
fn signatures_of(defined: Vec<String>, listed: Vec<Signature>) -> Vec<Signature> {
    let mut out: Vec<Signature> = defined
        .into_iter()
        .map(|text| Signature {
            params: crate::api_list::parameters(&text, '(', ')', ','),
            text,
        })
        .collect();
    out.extend(listed);
    out
}

/// Signatures of function `name` defined in `text`: `name(...)` after a
/// definition keyword or, unless `keyword_only`, a type, its parameters up
/// to the matching `)`.
pub fn signatures(text: &str, name: &str, keyword_only: bool) -> Vec<String> {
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
            || (!keyword_only
                && !line.is_empty()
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

/// Edit > Auto-Completion > Function Parameters Hint: of the innermost call
/// around the caret whose function is known.
pub fn calltip(app: &mut App) {
    let api = api_of(app);
    let tab = app.tab();
    let caret = tab.doc.sel.caret;
    let state = (tab.id, tab.doc.revision(), caret);
    let calls = calls_at(&tab.doc, caret, &api);
    let old = tab.view.lsp.calltip.take();
    if !calls.is_empty() {
        let listed: Vec<Vec<Signature>> = calls.iter().map(|c| listed_of(c, &api)).collect();
        // a call can look like a definition ("then print(x)"): of a known
        // function only what surely defines it counts
        let names = calls.iter().zip(&listed);
        let names = names.map(|(c, l)| (c.name.clone(), !l.is_empty()));
        let defined = defined(app, names.collect());
        let mut known: Vec<Vec<Signature>> = defined
            .into_iter()
            .zip(listed)
            .map(|(d, l)| signatures_of(d, l))
            .collect();
        app.tab().view.lsp.calltip = calls.iter().zip(&mut known).find_map(|(call, found)| {
            let found = std::mem::take(found);
            if found.is_empty() {
                return None;
            }
            let (signatures, params): (Vec<_>, Vec<_>) =
                found.into_iter().map(|s| (s.text, s.params)).unzip();
            // the signature chosen stays
            let same = old
                .as_ref()
                .filter(|o| o.open == call.open && o.signatures == signatures);
            let mut tip = CallTip {
                open: call.open,
                current: same.map_or(0, |o| o.current),
                signatures,
                param: None,
                local: Some(LocalTip {
                    arg: call.arg,
                    params,
                }),
            };
            let moved = same
                .and_then(|o| o.local.as_ref())
                .is_none_or(|l| l.arg != call.arg);
            show_parameter(&mut tip, moved);
            Some(tip)
        });
    }
    app.autocomplete.hinted = Some(state);
}

/// Marks the parameter the caret is in. With `fit`, a signature with too
/// few parameters gives way to one that has enough.
fn show_parameter(tip: &mut CallTip, fit: bool) {
    let Some(local) = &tip.local else {
        return;
    };
    let has = |p: &Vec<(usize, usize)>| p.len() > local.arg;
    if fit && local.arg > 0 && !local.params.get(tip.current).is_some_and(has) {
        if let Some(i) = local.params.iter().position(has) {
            tip.current = i;
        }
    }
    tip.param = local
        .params
        .get(tip.current)
        .and_then(|p| p.get(local.arg))
        .copied();
}

/// Brings an open hint of ours up to date after the caret or the text
/// moved: another parameter, the call around, or no call any more.
fn follow(app: &mut App) {
    let tab = app.tab();
    if !matches!(&tab.view.lsp.calltip, Some(tip) if tip.local.is_some()) {
        return;
    }
    let now = state_of(app);
    if app.autocomplete.hinted != Some(now) {
        calltip(app);
    }
}

/// The Auto-Completion commands. False for any other command.
pub fn run(app: &mut App, id: i32) -> bool {
    match id {
        IDM_EDIT_AUTOCOMPLETE => {
            // the language's functions, or the words when it has none
            if !show(app, Source::Functions, false) {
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
                show_parameter(tip, false);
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
            signatures(text, "add", false),
            ["add(a: i32, b: i32)", "add(int a, int b)"]
        );
        assert_eq!(signatures(text, "add", true), ["add(a: i32, b: i32)"]);
    }

    fn api(name: &str) -> std::sync::Arc<ApiList> {
        let mut all = nex_core::lang::LANGUAGES.iter();
        crate::api_list::of(all.find(|l| l.name == name).unwrap())
    }

    /// The calls around the end of `text`: `(name, parameter)`.
    fn calls(language: &str, text: &str) -> Vec<(String, usize)> {
        let doc = Document::from_bytes(text.as_bytes());
        calls_at(&doc, doc.len_chars(), &api(language))
            .into_iter()
            .map(|c| (c.full, c.arg))
            .collect()
    }

    #[test]
    fn calls_around_the_caret() {
        let one = |n: &str, a: usize| vec![(n.to_string(), a)];
        assert_eq!(calls("c", "x = add(1, f(2), "), one("add", 2));
        assert_eq!(calls("c", "f(\"a, (b\", 'x', \"\\\", "), one("f", 2));
        assert_eq!(calls("c", "f(a[1, 2], (b, c"), one("f", 1));
        assert_eq!(
            calls("c", "// don't\nvoid g() {\n f(a,\n  b, "),
            one("f", 2)
        );
        assert_eq!(calls("c", "f(a); "), []);
        assert_eq!(calls("c", "f(a) "), []);
        assert_eq!(calls("javascript.js", "f(function() { x"), []);
        assert_eq!(
            calls("lua", "string.format('%d', "),
            one("string.format", 1)
        );
        let nested = calls("c", "f(1, g(");
        assert_eq!(nested, [("g".to_string(), 0), ("f".to_string(), 1)]);
    }

    #[test]
    fn function_names() {
        let names = |language: &str, before: &str, word: &str| -> Vec<(String, bool)> {
            functions(&api(language), before, before.len() - word.len())
                .into_iter()
                .map(|(n, f)| (n.to_string(), f))
                .collect()
        };
        let has = |l: &[(String, bool)], n: &str, f: bool| l.contains(&(n.to_string(), f));
        assert!(has(&names("c", "x = str", "str"), "strlen", true));
        assert!(has(&names("c", "whi", "whi"), "while", false));
        // the part of the name from the word on
        let lua = names("lua", "x = string.fo", "fo");
        assert_eq!(lua, [("format".to_string(), true)]);
        assert!(has(&names("lua", "string.", ""), "format", true));
        assert!(has(&names("c", "#def", "def"), "define", false));
        let css = names("css", " background-co", "co");
        assert!(has(&css, "color", false) && !has(&css, "content", false));
        // not what another word ends with
        assert!(!has(&names("lua", "mystring.fo", "fo"), "format", true));
    }

    #[test]
    fn paths() {
        let doc = Document::from_bytes(b"open \"src/ma");
        let (start, dir, partial) = path_before(&doc, doc.len_chars()).unwrap();
        assert_eq!((start, dir.as_str(), partial.as_str()), (10, "src/", "ma"));
    }
}
