//! Snippets: a short word and Tab put in a block of text with places to
//! fill in; Tab goes from one place to the next. Settings > Snippets...
//! has the user's own, Zed extensions bring others.
//!
//! The user's are in `snippets.json` of the settings folder, in the format
//! of VS Code's `.code-snippets` files:
//!
//! ```json
//! { "Function": { "prefix": "fn", "scope": "rust", "body": ["fn ${1:name}() {", "\t$0", "}"] } }
//! ```
//!
//! What a body can hold is in [`nex_core::snippet`].

mod own;
mod session;
mod window;

pub use own::Own;
pub use session::{check, insert, jump, paint, Session};
pub use window::frame;
#[cfg(not(target_arch = "wasm32"))]
pub use window::on_exit;

use crate::app::App;
use crate::editor::{EditorSettings, ViewState};
use nex_core::lang::Language;
use nex_core::snippet::Template;
use nex_core::Document;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Arc;

/// Settings > Snippets...
pub const CMD_WINDOW: i32 = 972_000;
/// Snippet `n` of the active document's language is `CMD_INSERT + n`.
const CMD_INSERT: i32 = 972_100;
/// Most that the command palette lists.
const MOST: usize = 5000;
pub const TITLE: &str = "Snippets";

/// LSP `CompletionItemKind::Snippet`.
pub const KIND: u32 = 15;

/// The longest short word, in characters.
const LONGEST: usize = 64;

/// A snippet that can be used in a document.
#[derive(Debug, PartialEq)]
pub struct Ready {
    pub name: String,
    /// What is typed to insert it.
    pub words: Vec<String>,
    pub body: String,
    pub template: Template,
    pub description: String,
    /// The user's, not an extension's.
    own: bool,
    /// For this language, not for all.
    specific: bool,
}

/// What an editor knows about snippets.
#[derive(Debug, Clone, Default)]
pub struct InView {
    /// Those for the document, the first of the same word wins.
    pub list: Arc<Vec<Ready>>,
    /// Places are being filled in.
    pub session: Option<Session>,
    /// The choices of a place were just listed.
    pub choosing: bool,
}

#[derive(Default)]
pub struct Snippets {
    pub own: Vec<Own>,
    loaded: bool,
    /// Counts the changes of `own`.
    revision: u64,
    window: window::Window,
    /// The lists made, by language and file type, and what they were made
    /// from.
    made: std::collections::HashMap<(&'static str, String), Arc<Vec<Ready>>>,
    made_from: u64,
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [(format!("Settings: {TITLE}..."), CMD_WINDOW)].into_iter()
}

/// The snippets for the active document, for the command palette.
pub fn live_entries(app: &App) -> Vec<(String, i32)> {
    let Some(tab) = app.tabs.get(app.active) else {
        return Vec::new();
    };
    let list = tab.view.snippets.list.iter().take(MOST);
    (list.zip(CMD_INSERT..))
        .map(|(s, id)| {
            let word = s.words.first().map(|w| format!(" ({w})"));
            (
                format!("Snippet: {}{}", s.name, word.unwrap_or_default()),
                id,
            )
        })
        .collect()
}

pub fn handles(id: i32) -> bool {
    id == CMD_WINDOW || (CMD_INSERT..CMD_INSERT + MOST as i32).contains(&id)
}

pub fn run(app: &mut App, id: i32) {
    if id == CMD_WINDOW {
        window::open(app);
        return;
    }
    let index = app.active.min(app.tabs.len() - 1);
    if app.tabs[index].view.read_only {
        return;
    }
    let list = app.tabs[index].view.snippets.list.clone();
    let Some(s) = list.get((id - CMD_INSERT) as usize) else {
        return;
    };
    let (indent, _) = crate::lang_prefs::active_indent_and_tab(app);
    let di = crate::views::document_index(app, index);
    let (view, doc) = crate::vim::view_and_doc(app, index, di);
    let at = (doc.sel.start(), doc.sel.end());
    insert(doc, view, at, &s.template, indent);
    view.focus = true;
}

/// Whether a snippet for `scope` (a language as VS Code, Zed or Notepad++
/// calls it) is for a document in `language`.
fn fits(scope: &str, language: &Language, path: Option<&Path>) -> bool {
    let is = |name: &str| !name.is_empty() && name.eq_ignore_ascii_case(scope);
    if is(language.name) || is(language.short_name) || is(language.lsp_id) {
        return true;
    }
    // languages that are only a kind of another one here
    let ext = path.and_then(Path::extension).and_then(|e| e.to_str());
    let kind = match ext.unwrap_or_default().to_ascii_lowercase().as_str() {
        "tsx" => ["tsx", "typescriptreact"],
        "jsx" => ["jsx", "javascriptreact"],
        "scss" => ["scss", "scss"],
        "less" => ["less", "less"],
        _ => ["", ""],
    };
    kind.into_iter().any(is)
        || scope.eq_ignore_ascii_case("plain text") && language.name == "normal"
        || scope.eq_ignore_ascii_case("shell script") && language.name == "bash"
        || scope.eq_ignore_ascii_case("make") && language.name == "makefile"
        || nex_core::lang::by_zed_name(scope).is_some_and(|l| l.name == language.name)
            // (Notepad++ calls the one inside HTML so)
            && !scope.eq_ignore_ascii_case("javascript")
}

/// The snippets for the document of tab `index`.
fn list_for(app: &mut App, index: usize, language: &'static Language) -> Arc<Vec<Ready>> {
    load(app);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    app.snippets.revision.hash(&mut h);
    for e in app.extensions.store.enabled() {
        if !e.snippets.is_empty() {
            (&e.manifest.id, &e.manifest.version, e.snippets.len()).hash(&mut h);
            // one that is worked on is loaded again under the same version
            (e.snippets.as_ptr() as usize).hash(&mut h);
        }
    }
    let from = h.finish();
    if app.snippets.made_from != from {
        app.snippets.made_from = from;
        app.snippets.made.clear();
    }
    let path = app.tabs[index].doc.path.as_deref();
    let ext = path.and_then(Path::extension);
    let ext = ext.map(|e| e.to_string_lossy().to_ascii_lowercase());
    let key = (language.name, ext.unwrap_or_default());
    if let Some(list) = app.snippets.made.get(&key) {
        return list.clone();
    }
    let mut list: Vec<Ready> = Vec::new();
    for s in &app.snippets.own {
        let specific = !s.languages.is_empty();
        if s.body.is_empty() || specific && !s.languages.iter().any(|l| fits(l, language, path)) {
            continue;
        }
        list.push(Ready {
            name: s.title().to_string(),
            words: s.words().map(str::to_string).collect(),
            body: s.body.clone(),
            template: Template::parse(&s.body),
            description: s.description.clone(),
            own: true,
            specific,
        });
    }
    for s in app.extensions.store.enabled().flat_map(|e| &e.snippets) {
        let scope = s.language.as_deref();
        if s.body.is_empty() || scope.is_some_and(|l| !fits(l, language, path)) {
            continue;
        }
        list.push(Ready {
            name: s.name.clone(),
            words: s.prefixes.clone(),
            body: s.body.clone(),
            template: Template::parse(&s.body),
            description: s.description.clone().unwrap_or_default(),
            own: false,
            specific: scope.is_some(),
        });
    }
    list.sort_by_cached_key(|s| (!s.own, !s.specific, s.name.to_lowercase()));
    let list = Arc::new(list);
    // (languages and file types come and go, never many at once)
    if app.snippets.made.len() > 200 {
        app.snippets.made.clear();
    }
    app.snippets.made.insert(key, list.clone());
    list
}

fn load(app: &mut App) {
    if !app.snippets.loaded {
        app.snippets.loaded = true;
        app.snippets.own = own::load();
    }
}

/// Another `snippets.json` took the place of the one read (Settings Sync,
/// a restored backup).
pub fn reload(app: &mut App) {
    app.snippets.own = own::load();
    app.snippets.loaded = true;
    app.snippets.revision += 1;
    app.snippets.window.replaced();
}

/// Before the editor of tab `index` is shown, with its document in tab
/// `doc_index`.
pub fn prepare(app: &mut App, index: usize, doc_index: usize, language: &'static Language) {
    let list = list_for(app, doc_index, language);
    app.tabs[index].view.snippets.list = list;
}

/// The snippet whose word ends `before`, the text before the caret, and the
/// length of the word: the longest word, and of the same the first snippet.
fn ending<'a>(list: &'a [Ready], before: &str) -> Option<(&'a Ready, usize)> {
    let mut best: Option<(&Ready, usize)> = None;
    for s in list {
        for w in s.words.iter().filter(|w| before.ends_with(w.as_str())) {
            let n = w.chars().count();
            if n == 0 || best.is_some_and(|(_, m)| m >= n) {
                continue;
            }
            let rest = &before[..before.len() - w.len()];
            let inside =
                w.starts_with(nex_core::is_word_char) && rest.ends_with(nex_core::is_word_char);
            if !inside {
                best = Some((s, n));
            }
        }
    }
    best
}

/// Tab and Shift+Tab: to the next or the previous place, or a short word
/// becomes its snippet. False when the key is for others.
pub fn tab_key(doc: &mut Document, view: &mut ViewState, back: bool, s: &EditorSettings) -> bool {
    // an entry the user went to in the completion list is taken; the first
    // one, which is there by itself, is not what a whole word means
    let list = view.lsp.completion.as_ref();
    if list.is_some_and(|c| c.selected > 0) || view.rect.is_some() || view.read_only {
        return false;
    }
    if jump(doc, view, back) {
        return true;
    }
    if back || doc.has_multiple() || !doc.sel.is_empty() || view.snippets.list.is_empty() {
        return false;
    }
    let caret = doc.sel.caret;
    let line = doc.line_start(doc.line_of(caret));
    let before = doc.slice(line.max(caret.saturating_sub(LONGEST + 1)), caret);
    let list = view.snippets.list.clone();
    let Some((snippet, n)) = ending(&list, &before) else {
        return false;
    };
    let indent = crate::typing::Indent {
        size: s.tab_width.max(1),
        ..s.indent
    };
    insert(doc, view, (caret - n, caret), &snippet.template, indent);
    true
}

/// The words that go on from `typed`, with the names of their snippets.
fn going_on<'a>(
    list: &'a [Ready],
    typed: &'a str,
) -> impl Iterator<Item = (&'a String, &'a Ready)> {
    let typed = typed.to_lowercase();
    list.iter()
        .flat_map(|s| s.words.iter().map(move |w| (w, s)))
        .filter(move |(w, _)| w.to_lowercase().starts_with(&typed))
}

/// The entries of the completion list for the word `typed`.
pub fn entries(view: &ViewState, typed: &str) -> Vec<(String, Option<u32>, Option<String>)> {
    going_on(&view.snippets.list, typed)
        .map(|(w, s)| (w.clone(), Some(KIND), Some(s.name.clone())))
        .collect()
}

/// Adds the snippets to what a language server offers for the word at
/// `start` of the active document.
pub fn add_to(app: &App, start: usize, items: &mut Vec<nex_lsp::CompletionItem>) {
    let Some(tab) = app.tabs.get(app.active) else {
        return;
    };
    let di = crate::views::document_index(app, app.active);
    let doc = &app.tabs[di].doc;
    if start >= doc.sel.caret {
        return;
    }
    let typed = doc.slice(start, doc.sel.caret);
    for (word, s) in going_on(&tab.view.snippets.list, &typed) {
        let (insert_text, caret) = nex_lsp::expand_snippet(&s.body);
        items.push(nex_lsp::CompletionItem {
            label: word.clone(),
            detail: Some(s.name.clone()),
            kind: Some(KIND),
            documentation: Some(match s.description.is_empty() {
                true => insert_text.clone(),
                false => format!("{}\n\n{insert_text}", s.description),
            }),
            insert_text,
            caret,
            snippet: Some(s.body.clone()),
            filter_text: word.clone(),
            sort_text: word.clone(),
            ..Default::default()
        });
    }
}

/// The snippet of an entry of [`entries`].
pub fn chosen(view: &ViewState, word: &str, name: Option<&str>) -> Option<Template> {
    let mut list = view.snippets.list.iter();
    let s = list.find(|s| Some(s.name.as_str()) == name && s.words.iter().any(|w| w == word));
    s.map(|s| s.template.clone())
}

/// Puts `text` in place of `start..end`, which ends at or after the caret
/// and is the end of the same word at every caret: a completion chosen
/// while a repeated place is filled in.
pub fn replace_word(doc: &mut Document, start: usize, end: usize, text: &str) {
    let caret = doc.sel.caret;
    if !doc.has_multiple() || start > caret || end < caret {
        doc.replace_range(start, end, text);
        return;
    }
    let (back, on) = (caret - start, end - caret);
    let word = doc.slice(start, end);
    doc.for_each_selection(|d| {
        let at = d.sel.caret;
        if at >= back && d.slice(at - back, at + on) == word {
            d.replace_range(at - back, at + on, text);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(word: &str, name: &str) -> Ready {
        Ready {
            name: name.into(),
            words: vec![word.into()],
            body: String::new(),
            template: Template::default(),
            description: String::new(),
            own: true,
            specific: false,
        }
    }

    #[test]
    fn the_word_before_the_caret() {
        let list = [
            ready("fn", "a"),
            ready("fn", "b"),
            ready("!", "bang"),
            ready("#fn", "hash"),
            ready("", "none"),
        ];
        let name = |t: &str| ending(&list, t).map(|(s, n)| (s.name.as_str(), n));
        assert_eq!(name("  fn"), Some(("a", 2)));
        assert_eq!(name("x.fn"), Some(("a", 2)));
        assert_eq!(name("#fn"), Some(("hash", 3)));
        assert_eq!(name("wow!"), Some(("bang", 1)));
        assert_eq!(name("xfn"), None);
        assert_eq!(name("éfn"), None);
        assert_eq!(name("fn "), None);
        assert_eq!(name(""), None);
    }

    #[test]
    fn languages() {
        let fit = |scope: &str, file: &str| {
            let p = Path::new(file);
            fits(scope, nex_core::lang::detect(p), Some(p))
        };
        assert!(fit("rust", "a.rs") && fit("Rust", "a.rs") && !fit("c", "a.rs"));
        assert!(fit("c++", "a.cpp") && fit("cpp", "a.cpp"));
        assert!(fit("c#", "a.cs") && fit("csharp", "a.cs"));
        assert!(fit("javascript", "a.js") && !fit("javascript", "a.html"));
        assert!(fit("tsx", "a.tsx") && !fit("tsx", "a.ts"));
        assert!(fit("typescript", "a.ts") && fit("shellscript", "a.sh"));
        assert!(fit("shell script", "a.sh") && fit("plain text", "a.txt"));
        assert!(fit("markdown", "a.md") && fit("html", "a.html") && !fit("", "a.txt"));
    }

    #[test]
    fn a_word_at_every_caret() {
        let mut d = Document::from_bytes("na = na".as_bytes());
        let sel = |p| nex_core::Selection {
            anchor: p,
            caret: p,
        };
        d.set_selections(sel(2), vec![sel(7)]);
        replace_word(&mut d, 0, 2, "name");
        assert_eq!(d.text(), "name = name");
    }
}
