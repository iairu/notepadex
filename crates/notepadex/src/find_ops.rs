//! The buttons of the Find dialog (Find, Replace, Find in Files, Find in
//! Projects and Mark tabs), the Search results window with Search > Next/
//! Previous Search Result and Search Results Window, and Search >
//! Incremental Search.

use crate::app::App;
use crate::find::{find_chars, replace_in, replacement_at, Query};
use crate::resources::cmd::*;
use crate::search_ops::FIND_MARK_STYLE;
use egui::{vec2, Align2, Color32, FontId, Sense, Stroke, Ui};
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
use std::path::PathBuf;

// ----- search results -------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// Line (from 0) and the char columns of the match in it.
    pub line: usize,
    pub cols: (usize, usize),
    /// The line's text.
    pub text: String,
    /// More matches on the same line, when Preferences > Searching shows
    /// one entry per found line.
    pub more: Vec<(usize, usize)>,
}

impl Hit {
    /// Matches this entry stands for.
    pub fn count(&self) -> usize {
        1 + self.more.len()
    }
}

impl FileHits {
    pub fn count(&self) -> usize {
        self.hits.iter().map(Hit::count).sum()
    }
}

/// Preferences > Searching > "Search Result window: show only one entry
/// per found line if possible": hits on one line become one entry.
pub fn one_entry_per_line(hits: Vec<Hit>) -> Vec<Hit> {
    let mut out: Vec<Hit> = Vec::with_capacity(hits.len());
    for h in hits {
        match out.last_mut() {
            Some(last) if last.line == h.line => last.more.push(h.cols),
            _ => out.push(h),
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileHits {
    /// The file's path, or the tab's name for a document without a file.
    pub name: String,
    pub path: Option<PathBuf>,
    pub tab: Option<u64>,
    pub hits: Vec<Hit>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Search {
    /// The header, when it is not a search's (language-server lists).
    pub title: Option<String>,
    pub needle: String,
    pub files: Vec<FileHits>,
    pub searched: usize,
    pub collapsed: bool,
}

impl Search {
    pub fn hits(&self) -> usize {
        self.files.iter().map(FileHits::count).sum()
    }

    /// `Search "x" (3 hits in 1 file of 2 searched)`, as Notepad++ heads it.
    pub fn header(&self) -> String {
        if let Some(t) = &self.title {
            return t.clone();
        }
        let hits = self.hits();
        let files = self.files.len();
        format!(
            "Search \"{}\" ({} hit{} in {} file{} of {} searched)",
            self.needle,
            hits,
            if hits == 1 { "" } else { "s" },
            files,
            if files == 1 { "" } else { "s" },
            self.searched
        )
    }
}

#[derive(Debug, Default)]
pub struct Results {
    pub searches: Vec<Search>,
    pub open: bool,
    /// The hit last gone to: search, file, hit.
    pub current: Option<(usize, usize, usize)>,
    /// Find in Files at work in the background.
    #[cfg(not(target_arch = "wasm32"))]
    running: Option<std::sync::mpsc::Receiver<Search>>,
    /// Replace in Files waits for "Are you sure?".
    confirm: Option<Confirm>,
    /// Search > Incremental Search.
    pub incremental: Option<Incremental>,
}

#[derive(Debug, Clone)]
enum Confirm {
    ReplaceInFiles(Vec<PathBuf>),
    ReplaceInOpened,
}

#[derive(Debug, Clone, Default)]
pub struct Incremental {
    pub text: String,
    pub match_case: bool,
    pub highlight_all: bool,
    /// Where the caret was when the search began.
    start: usize,
    not_found: bool,
    focus: bool,
}

fn hits_of(doc: &nex_core::Document, ranges: &[(usize, usize)]) -> Vec<Hit> {
    ranges
        .iter()
        .map(|&(a, b)| {
            let line = doc.line_of(a);
            let start = doc.line_start(line);
            Hit {
                line,
                cols: (a - start, b.min(doc.line_end(line).max(a)) - start),
                text: doc
                    .line_text(line)
                    .trim_end_matches(['\r', '\n'])
                    .to_string(),
                more: Vec::new(),
            }
        })
        .collect()
}

/// Hits of `q` in a text read from a file.
#[cfg(not(target_arch = "wasm32"))]
fn hits_in_text(q: &Query, text: &str) -> Vec<Hit> {
    let Ok(found) = find_chars(q, text, 0, text.chars().count()) else {
        return Vec::new();
    };
    let doc = nex_core::Document::from_bytes(text.as_bytes());
    hits_of(&doc, &found)
}

/// Lists places a language server found (references, calls, problems) in
/// the Search results panel, as a search would.
pub fn show_results(app: &mut App, title: String, files: Vec<FileHits>) {
    let searched = files.len();
    let r = &mut app.find_results;
    for s in &mut r.searches {
        s.collapsed = true;
    }
    r.searches.insert(
        0,
        Search {
            title: Some(title),
            needle: String::new(),
            files,
            searched,
            collapsed: false,
        },
    );
    r.searches.truncate(20);
    r.current = None;
    r.open = true;
}

fn add_search(app: &mut App, mut search: Search) {
    if crate::prefs::searching(app).one_entry_per_line {
        for f in &mut search.files {
            f.hits = one_entry_per_line(std::mem::take(&mut f.hits));
        }
    }
    // "Find dialog remains open after search that outputs to results
    // window": else the dialog closes once something was found
    if search.hits() > 0 && !crate::prefs::searching(app).keep_find_open {
        app.dialogs.find_open = false;
    }
    let r = &mut app.find_results;
    for s in &mut r.searches {
        s.collapsed = true;
    }
    r.searches.insert(0, search);
    r.searches.truncate(20);
    r.current = None;
    r.open = true;
}

// ----- the Find dialog --------------------------------------------------------

fn query(app: &App) -> Query {
    Query::from_dialog(&app.dialogs.find)
}

/// The char range searched: the selection with "In selection", else all.
fn range(app: &mut App) -> (usize, usize, bool) {
    let in_sel = app.dialogs.find.checked("IDC_IN_SELECTION_CHECK");
    let doc = app.doc();
    if in_sel && !doc.sel.is_empty() {
        (doc.sel.start(), doc.sel.end(), true)
    } else {
        (0, doc.len_chars(), false)
    }
}

fn matches(
    app: &mut App,
    ctx: &egui::Context,
    lo: usize,
    hi: usize,
) -> Option<Vec<(usize, usize)>> {
    let q = query(app);
    if q.text.is_empty() {
        return None;
    }
    let text = app.doc().text();
    match find_chars(&q, &text, lo, hi) {
        Ok(m) => Some(m),
        Err(_) => {
            app.notify(ctx, "Find: Invalid Regular Expression");
            None
        }
    }
}

/// Finds the next match from the selection and selects it.
pub fn find_next(app: &mut App, ctx: &egui::Context, reverse: bool) -> bool {
    let needle = app.dialogs.find.text("IDFINDWHAT").to_string();
    let backward = app.dialogs.find.checked("IDC_BACKWARDDIRECTION") != reverse;
    let wrap = app.dialogs.find.checked("IDWRAP");
    let len = app.doc().len_chars();
    let Some(all) = matches(app, ctx, 0, len) else {
        return false;
    };
    let doc = app.doc();
    let sel = (doc.sel.start(), doc.sel.end());
    let found = if backward {
        all.iter()
            .rev()
            .find(|m| m.1 <= sel.0 && **m != sel && m.0 < sel.0.max(1))
    } else {
        all.iter().find(|m| m.0 >= sel.1 && **m != sel)
    };
    let (found, wrapped) = match found {
        Some(m) => (Some(*m), false),
        None if wrap => {
            let m = if backward { all.last() } else { all.first() };
            (m.copied(), true)
        }
        None => (None, false),
    };
    match found {
        Some((a, b)) => {
            let tab = app.tab();
            tab.doc.select(a, b);
            tab.view.reveal_caret = true;
            tab.view.desired_col = None;
            if wrapped {
                let text = if backward {
                    "Find: Found the 1st occurrence from the bottom. The beginning of the document has been reached."
                } else {
                    "Find: Found the 1st occurrence from the top. The end of the document has been reached."
                };
                app.notify(ctx, text);
            }
            true
        }
        None => {
            app.notify(ctx, format!("Find: Can't find the text \"{needle}\""));
            false
        }
    }
}

pub fn count(app: &mut App, ctx: &egui::Context) {
    let (lo, hi, in_sel) = range(app);
    let Some(m) = matches(app, ctx, lo, hi) else {
        return;
    };
    let n = m.len();
    let place = if in_sel { "selection" } else { "entire file" };
    let text = if n == 1 {
        format!("Count: 1 match in {place}")
    } else {
        format!("Count: {n} matches in {place}")
    };
    app.notify(ctx, text);
}

pub fn replace_current(app: &mut App, ctx: &egui::Context) {
    let q = query(app);
    if q.text.is_empty() {
        return;
    }
    let with = app.dialogs.find.text("IDREPLACEWITH").to_string();
    let stop = app.dialogs.find.checked("IDC_REPLACEANDSTOP");
    let doc = app.doc();
    let (a, b) = (doc.sel.start(), doc.sel.end());
    let text = doc.text();
    if let Some(r) = replacement_at(&q, &with, &text, a, b) {
        doc.replace_range(a, b, &r);
        let end = a + r.chars().count();
        doc.select(end, end);
        if stop {
            doc.select(a, end);
            return;
        }
    }
    find_next(app, ctx, false);
}

/// Replaces every match in the range of tab `index`; the count.
fn replace_all_in(
    app: &mut App,
    index: usize,
    q: &Query,
    with: &str,
    lo: usize,
    hi: usize,
) -> Result<usize, String> {
    let doc = &mut app.tabs[index].doc;
    let text = doc.text();
    let found = find_chars(q, &text, lo, hi)?;
    if found.is_empty() {
        return Ok(0);
    }
    // each match by itself, from the end, so that marks and bookmarks stay
    let mut edits = Vec::with_capacity(found.len());
    for &(a, b) in &found {
        let (r, _) = replace_in(q, with, &text, a, b)?;
        // a match on its own may not match the same way (lookarounds): use
        // the replacement made in place
        let r = replacement_at(q, with, &text, a, b).unwrap_or(r);
        edits.push((a, b, r));
    }
    doc.begin_undo_group();
    for (a, b, r) in edits.iter().rev() {
        doc.replace_range(*a, *b, r);
    }
    doc.end_undo_group();
    Ok(found.len())
}

pub fn replace_all(app: &mut App, ctx: &egui::Context) {
    let q = query(app);
    if q.text.is_empty() {
        return;
    }
    if app.tab().view.read_only {
        app.notify(
            ctx,
            "Replace All: Cannot replace text. The current document is read only.",
        );
        return;
    }
    let with = app.dialogs.find.text("IDREPLACEWITH").to_string();
    let (lo, hi, in_sel) = range(app);
    let index = app.active.min(app.tabs.len() - 1);
    let place = if in_sel { "selection" } else { "entire file" };
    match replace_all_in(app, index, &q, &with, lo, hi) {
        Ok(1) => app.notify(
            ctx,
            format!("Replace All: 1 occurrence was replaced in {place}"),
        ),
        Ok(n) => app.notify(
            ctx,
            format!("Replace All: {n} occurrences were replaced in {place}"),
        ),
        Err(_) => app.notify(ctx, "Replace All: Invalid Regular Expression"),
    }
}

fn replace_in_opened(app: &mut App, ctx: &egui::Context) {
    let q = query(app);
    let with = app.dialogs.find.text("IDREPLACEWITH").to_string();
    let mut total = 0;
    for i in 0..app.tabs.len() {
        if app.tabs[i].view.read_only || app.tabs[i].split.shadow {
            continue;
        }
        let len = app.tabs[i].doc.len_chars();
        total += replace_all_in(app, i, &q, &with, 0, len).unwrap_or(0);
    }
    app.notify(
        ctx,
        format!(
            "Replace in Opened Files: {total} occurrence{} replaced",
            if total == 1 { " was" } else { "s were" }
        ),
    );
}

/// Find All in Current Document / in All Opened Documents.
fn find_all(app: &mut App, ctx: &egui::Context, all_tabs: bool) {
    let q = query(app);
    if q.text.is_empty() {
        return;
    }
    if q.regex().is_err() {
        app.notify(ctx, "Find: Invalid Regular Expression");
        return;
    }
    let indices: Vec<usize> = if all_tabs {
        (0..app.tabs.len())
            .filter(|&i| !app.tabs[i].split.shadow)
            .collect()
    } else {
        vec![app.active.min(app.tabs.len() - 1)]
    };
    let (lo, hi, in_sel) = range(app);
    let mut files = Vec::new();
    for &i in &indices {
        let tab = &app.tabs[i];
        let text = tab.doc.text();
        let (lo, hi) = if in_sel && !all_tabs {
            (lo, hi)
        } else {
            (0, tab.doc.len_chars())
        };
        let found = find_chars(&q, &text, lo, hi).unwrap_or_default();
        if found.is_empty() {
            continue;
        }
        files.push(FileHits {
            name: tab.full_name(),
            path: tab.doc.path.clone(),
            tab: Some(tab.id),
            hits: hits_of(&tab.doc, &found),
        });
    }
    let search = Search {
        title: None,
        needle: q.text.clone(),
        files,
        searched: indices.len(),
        collapsed: false,
    };
    add_search(app, search);
}

pub fn mark_all(app: &mut App, ctx: &egui::Context) {
    let (lo, hi, _) = range(app);
    let Some(found) = matches(app, ctx, lo, hi) else {
        return;
    };
    let bookmark = app.dialogs.find.checked("IDC_MARKLINE_CHECK");
    let purge = app.dialogs.find.checked("IDC_PURGE_CHECK");
    let doc = app.doc();
    if purge {
        doc.clear_marks(Some(FIND_MARK_STYLE));
        if bookmark {
            doc.clear_bookmarks();
        }
    }
    for &(a, b) in &found {
        doc.add_mark(FIND_MARK_STYLE, a, b);
        let line = doc.line_of(a);
        if bookmark && !doc.has_bookmark(line) {
            doc.toggle_bookmark(line);
        }
    }
    let n = found.len();
    app.notify(
        ctx,
        format!("Mark: {n} match{}", if n == 1 { "" } else { "es" }),
    );
}

fn copy_marked(app: &mut App, ctx: &egui::Context) {
    let doc = app.doc();
    let eol = doc.eol.as_str();
    let text: Vec<String> = doc
        .marks(FIND_MARK_STYLE)
        .into_iter()
        .map(|(a, b)| doc.slice(a, b))
        .collect();
    if !text.is_empty() {
        ctx.copy_text(text.join(eol));
    }
}

/// The files Find in Files searches: under `dir`, matching `filters`.
#[cfg(not(target_arch = "wasm32"))]
pub fn files_in(dir: &Path, filters: &str, recursive: bool, hidden: bool) -> Vec<PathBuf> {
    let mut include = Vec::new();
    let mut exclude = Vec::new();
    let mut exclude_dirs = Vec::new();
    for f in filters.split([' ', ';']).filter(|f| !f.is_empty()) {
        if let Some(d) = f
            .strip_prefix("!+\\")
            .or(f.strip_prefix("!\\"))
            .or(f.strip_prefix("!+/"))
            .or(f.strip_prefix("!/"))
        {
            exclude_dirs.push(d.to_lowercase());
        } else if let Some(x) = f.strip_prefix('!') {
            exclude.push(x.to_lowercase());
        } else {
            include.push(f.to_lowercase());
        }
    }
    if include.is_empty() {
        include.push("*.*".into());
    }
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let path = e.path();
            let name = e.file_name().to_string_lossy().to_lowercase();
            let is_hidden = name.starts_with('.');
            if path.is_dir() {
                if recursive
                    && (hidden || !is_hidden)
                    && !exclude_dirs.iter().any(|x| wildcard(x, &name))
                {
                    stack.push(path);
                }
            } else if include.iter().any(|p| wildcard(p, &name))
                && !exclude.iter().any(|p| wildcard(p, &name))
            {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// `*` and `?` wildcards; `*.*` matches names without a dot too.
pub fn wildcard(pattern: &str, name: &str) -> bool {
    if pattern == "*.*" || pattern == "*" {
        return true;
    }
    fn go(p: &[char], n: &[char]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some('*'), _) => go(&p[1..], n) || (!n.is_empty() && go(p, &n[1..])),
            (Some('?'), Some(_)) => go(&p[1..], &n[1..]),
            (Some(a), Some(b)) => a == b && go(&p[1..], &n[1..]),
            _ => false,
        }
    }
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    go(&p, &n)
}

/// The files of the project panels checked in Find in Projects.
fn project_files(app: &App) -> Vec<PathBuf> {
    fn walk(n: &crate::tool_panels::Node, out: &mut Vec<PathBuf>) {
        match n {
            crate::tool_panels::Node::File { path } => out.push(path.clone()),
            crate::tool_panels::Node::Project { children, .. }
            | crate::tool_panels::Node::Folder { children, .. } => {
                for c in children {
                    walk(c, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    for (i, p) in app.project_panels.iter().enumerate() {
        if app
            .dialogs
            .find
            .checked(&format!("IDD_FINDINFILES_PROJECT{}_CHECK", i + 1))
        {
            for n in &p.projects {
                walk(n, &mut out);
            }
        }
    }
    out
}

fn filtered(app: &App, files: Vec<PathBuf>) -> Vec<PathBuf> {
    let filters = app
        .dialogs
        .find
        .text("IDD_FINDINFILES_FILTERS_COMBO")
        .to_lowercase();
    let pats: Vec<&str> = filters
        .split([' ', ';'])
        .filter(|f| !f.is_empty() && !f.starts_with('!'))
        .collect();
    files
        .into_iter()
        .filter(|p| {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            pats.is_empty() || pats.iter().any(|f| wildcard(f, &name))
        })
        .collect()
}

/// The files of the Find in Files tab (or Find in Projects).
fn target_files(app: &App, projects: bool) -> Vec<PathBuf> {
    if projects {
        return filtered(app, project_files(app));
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = app
            .dialogs
            .find
            .text("IDD_FINDINFILES_DIR_COMBO")
            .to_string();
        if dir.is_empty() {
            return Vec::new();
        }
        files_in(
            Path::new(&dir),
            app.dialogs.find.text("IDD_FINDINFILES_FILTERS_COMBO"),
            app.dialogs.find.checked("IDD_FINDINFILES_RECURSIVE_CHECK"),
            app.dialogs
                .find
                .checked("IDD_FINDINFILES_INHIDDENDIR_CHECK"),
        )
    }
    #[cfg(target_arch = "wasm32")]
    Vec::new()
}

#[cfg(not(target_arch = "wasm32"))]
fn read_text(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    // binary files are left out, as Notepad++ does
    if bytes.len() > 100 * 1024 * 1024 || bytes.iter().take(8000).any(|b| *b == 0) {
        return None;
    }
    Some(nex_core::decode(&bytes).0)
}

/// Find in Files / Find in Projects: in the background, the documents
/// already open searched as they are in the editor.
fn find_in_files(app: &mut App, ctx: &egui::Context, projects: bool) {
    let q = query(app);
    if q.text.is_empty() {
        return;
    }
    if q.regex().is_err() {
        app.notify(ctx, "Find: Invalid Regular Expression");
        return;
    }
    let files = target_files(app, projects);
    if files.is_empty() && !crate::platform::IS_WEB {
        app.notify(ctx, "Find in Files: no file to search");
        return;
    }
    // open documents: their text in the editor, unless Preferences >
    // Searching prefers what is on disk
    let on_disk = crate::prefs::searching(app).prefer_disk;
    let open: Vec<(PathBuf, u64, String)> = app
        .tabs
        .iter()
        .filter(|t| !t.split.shadow)
        .filter_map(|t| Some((t.doc.path.clone()?, t.id, t.doc.text())))
        .collect();
    #[cfg(not(target_arch = "wasm32"))]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            for path in &files {
                let in_editor = open.iter().find(|(p, _, _)| p == path);
                let text = match in_editor {
                    Some((_, _, t)) if !on_disk => Some(t.clone()),
                    _ => read_text(path),
                };
                let Some(text) = text else { continue };
                let hits = hits_in_text(&q, &text);
                if !hits.is_empty() {
                    out.push(FileHits {
                        name: path.display().to_string(),
                        path: Some(path.clone()),
                        tab: in_editor.map(|(_, id, _)| *id),
                        hits,
                    });
                }
            }
            let _ = tx.send(Search {
                title: None,
                needle: q.text.clone(),
                files: out,
                searched: files.len(),
                collapsed: false,
            });
            ctx2.request_repaint();
        });
        app.find_results.running = Some(rx);
        app.notify(ctx, "Find in Files: searching...");
    }
    #[cfg(target_arch = "wasm32")]
    {
        // no folders on the web: the open documents are what there is
        let _ = (files, open);
        find_all(app, ctx, true);
    }
}

fn replace_in_files(app: &mut App, ctx: &egui::Context, files: &[PathBuf]) {
    let q = query(app);
    let with = app.dialogs.find.text("IDREPLACEWITH").to_string();
    let mut total = 0;
    let mut changed = 0;
    for path in files {
        // an open document is changed in the editor
        if let Some(i) = app
            .tabs
            .iter()
            .position(|t| t.doc.path.as_deref() == Some(path) && !t.split.shadow)
        {
            let len = app.tabs[i].doc.len_chars();
            let n = replace_all_in(app, i, &q, &with, 0, len).unwrap_or(0);
            total += n;
            changed += usize::from(n > 0);
            continue;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            if bytes.iter().take(8000).any(|b| *b == 0) {
                continue;
            }
            let (text, encoding) = nex_core::decode(&bytes);
            let len = text.chars().count();
            if let Ok((new, n)) = replace_in(&q, &with, &text, 0, len) {
                if n > 0 && std::fs::write(path, nex_core::encode(&new, encoding)).is_ok() {
                    total += n;
                    changed += 1;
                }
            }
        }
    }
    app.notify(
        ctx,
        format!(
            "Replace in Files: {total} occurrence{} replaced in {changed} file{}",
            if total == 1 { " was" } else { "s were" },
            if changed == 1 { "" } else { "s" }
        ),
    );
}

/// A button of the Find dialog. False when it is not one this module does.
pub fn dialog_button(app: &mut App, ctx: &egui::Context, id: &str) -> bool {
    match id {
        "IDOK" | "IDC_FINDNEXT" => {
            find_next(app, ctx, false);
        }
        "IDC_FINDPREV" => {
            find_next(app, ctx, true);
        }
        "IDCCOUNTALL" => count(app, ctx),
        "IDREPLACE" => replace_current(app, ctx),
        "IDREPLACEALL" => replace_all(app, ctx),
        "IDC_FINDALL_CURRENTFILE" => find_all(app, ctx, false),
        "IDC_FINDALL_OPENEDFILES" => find_all(app, ctx, true),
        "IDC_REPLACE_OPENEDFILES" => {
            if app.dialogs.find.checked("IDC_CONFIRMREPLACEOPENDOCS") {
                replace_in_opened(app, ctx);
            } else {
                app.find_results.confirm = Some(Confirm::ReplaceInOpened);
            }
        }
        "IDD_FINDREPLACE_SWAP_BUTTON" => {
            let f = app.dialogs.find.text("IDFINDWHAT").to_string();
            let r = app.dialogs.find.text("IDREPLACEWITH").to_string();
            app.dialogs.find.set_text("IDFINDWHAT", r);
            app.dialogs.find.set_text("IDREPLACEWITH", f);
        }
        "IDD_FINDINFILES_BROWSE_BUTTON" => {
            if let Some(dir) = crate::platform::pick_folder() {
                app.dialogs
                    .find
                    .set_text("IDD_FINDINFILES_DIR_COMBO", dir.display().to_string());
            }
        }
        "IDD_FINDINFILES_SETDIRFROMDOC_BUTTON" => {
            if let Some(dir) = app.tab().doc.path.as_ref().and_then(|p| p.parent()) {
                let dir = dir.display().to_string();
                app.dialogs.find.set_text("IDD_FINDINFILES_DIR_COMBO", dir);
            }
        }
        "IDD_FINDINFILES_FIND_BUTTON" => {
            let projects = app.dialogs.find_tab == 3;
            find_in_files(app, ctx, projects);
        }
        "IDD_FINDINFILES_REPLACEINFILES" | "IDD_FINDINFILES_REPLACEINPROJECTS" => {
            let files = target_files(app, id == "IDD_FINDINFILES_REPLACEINPROJECTS");
            if !query(app).text.is_empty() {
                app.find_results.confirm = Some(Confirm::ReplaceInFiles(files));
            }
        }
        "IDCMARKALL" => mark_all(app, ctx),
        "IDC_CLEAR_ALL" => {
            let doc = app.doc();
            doc.clear_marks(Some(FIND_MARK_STYLE));
            if app.dialogs.find.checked("IDC_MARKLINE_CHECK") {
                app.doc().clear_bookmarks();
            }
        }
        "IDC_COPY_MARKED_TEXT" => copy_marked(app, ctx),
        "IDD_RESIZE_TOGGLE_BUTTON" => {
            let small = app.dialogs.find.checked("#compact");
            app.dialogs.find.set_checked("#compact", !small);
        }
        _ => return false,
    }
    true
}

// ----- going through the results ----------------------------------------------

/// Opens the file of a hit and selects the match.
fn go_to(app: &mut App, s: usize, f: usize, h: usize) {
    let Some(file) = app
        .find_results
        .searches
        .get(s)
        .and_then(|x| x.files.get(f))
        .cloned()
    else {
        return;
    };
    let Some(hit) = file.hits.get(h).cloned() else {
        return;
    };
    let index = file
        .tab
        .and_then(|id| app.tabs.iter().position(|t| t.id == id))
        .or_else(|| {
            let p = file.path.as_ref()?;
            app.open_path(p);
            app.tabs.iter().position(|t| t.doc.path.as_ref() == Some(p))
        });
    let Some(i) = index else {
        return;
    };
    app.activate(i);
    let tab = app.tab();
    let line = hit.line.min(tab.doc.len_lines().saturating_sub(1));
    let start = tab.doc.line_start(line);
    let end = tab.doc.line_end(line);
    tab.doc
        .select((start + hit.cols.0).min(end), (start + hit.cols.1).min(end));
    tab.view.reveal_caret = true;
    tab.view.focus = true;
    app.find_results.current = Some((s, f, h));
}

/// Search > Next / Previous Search Result: through the hits of the latest
/// search.
fn step(app: &mut App, forward: bool) {
    let Some(search) = app.find_results.searches.first() else {
        return;
    };
    let flat: Vec<(usize, usize)> = search
        .files
        .iter()
        .enumerate()
        .flat_map(|(f, file)| (0..file.hits.len()).map(move |h| (f, h)))
        .collect();
    if flat.is_empty() {
        return;
    }
    let at = match app.find_results.current {
        Some((0, f, h)) => flat.iter().position(|x| *x == (f, h)),
        _ => None,
    };
    let next = match at {
        Some(i) if forward => (i + 1) % flat.len(),
        Some(i) => (i + flat.len() - 1) % flat.len(),
        None if forward => 0,
        None => flat.len() - 1,
    };
    let (f, h) = flat[next];
    go_to(app, 0, f, h);
}

/// The Search menu's commands of this module. False for any other.
pub fn run(app: &mut App, id: i32) -> bool {
    match id {
        IDM_SEARCH_GOTONEXTFOUND => step(app, true),
        IDM_SEARCH_GOTOPREVFOUND => step(app, false),
        IDM_FOCUS_ON_FOUND_RESULTS => {
            app.find_results.open = true;
        }
        IDM_SEARCH_FINDINCREMENT => {
            let caret = app.doc().sel.start();
            let seed = {
                let doc = app.doc();
                if doc.sel.is_empty() || doc.selected_text().contains('\n') {
                    String::new()
                } else {
                    doc.selected_text()
                }
            };
            app.find_results.incremental = Some(Incremental {
                text: seed,
                start: caret,
                focus: true,
                ..Default::default()
            });
        }
        _ => return false,
    }
    true
}

// ----- drawing -------------------------------------------------------------------

/// The work of each frame: Find in Files results, the confirmation of
/// Replace in Files.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(rx) = &app.find_results.running {
        if let Ok(search) = rx.try_recv() {
            app.find_results.running = None;
            let header = search.header();
            add_search(app, search);
            app.notify(ctx, header);
        }
    }
    if let Some(confirm) = app.find_results.confirm.clone() {
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("replace_confirm")).show(ctx, |ui| {
            ui.set_max_width(360.0);
            let text = match &confirm {
                Confirm::ReplaceInFiles(files) => format!(
                    "Are you sure you want to replace all occurrences in :\n{} file{}?",
                    files.len(),
                    if files.len() == 1 { "" } else { "s" }
                ),
                Confirm::ReplaceInOpened => {
                    "Are you sure you want to replace all occurrences in all open documents?"
                        .to_string()
                }
            };
            ui.label(text);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Yes").clicked() {
                    answer = Some(true);
                }
                if ui.button("No").clicked() {
                    answer = Some(false);
                }
            });
        });
        if let Some(yes) = answer {
            app.find_results.confirm = None;
            if yes {
                match confirm {
                    Confirm::ReplaceInFiles(files) => replace_in_files(app, ctx, &files),
                    Confirm::ReplaceInOpened => replace_in_opened(app, ctx),
                }
            }
        }
    }
}

impl App {
    /// The docked windows at the bottom: Incremental Search and the Search
    /// results.
    pub fn find_panels_ui(&mut self, ui: &mut Ui) {
        if self.find_results.incremental.is_some() {
            egui::Panel::bottom("incremental_search")
                .frame(egui::Frame::new().fill(self.theme.bg).inner_margin(4))
                .show(ui, |ui| self.incremental_ui(ui));
        }
        if !self.find_results.open {
            return;
        }
        let t = self.theme;
        let mut close = false;
        let mut go = None;
        egui::Panel::bottom("search_results")
            .resizable(true)
            .default_size(180.0)
            .size_range(60.0..=600.0)
            .frame(egui::Frame::new().fill(t.bg))
            .show(ui, |ui| {
                let total: usize = self.find_results.searches.first().map_or(0, |s| s.hits());
                let (bar, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
                ui.painter().rect_filled(bar, 0.0, t.soft_bg);
                ui.painter().text(
                    bar.left_center() + vec2(6.0, 0.0),
                    Align2::LEFT_CENTER,
                    format!("Search results - ({total} hits)"),
                    FontId::proportional(12.0),
                    t.text,
                );
                let x = egui::Rect::from_center_size(
                    bar.right_center() - vec2(12.0, 0.0),
                    vec2(16.0, 16.0),
                );
                let resp = ui.interact(x, ui.scope_id().with("results_close"), Sense::click());
                ui.painter().text(
                    x.center(),
                    Align2::CENTER_CENTER,
                    "×",
                    FontId::proportional(14.0),
                    t.text,
                );
                if resp.clicked() {
                    close = true;
                }
                let font = FontId::monospace(12.0);
                let current = self.find_results.current;
                egui::ScrollArea::both()
                    .id_salt("search_results")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for (s, search) in self.find_results.searches.iter_mut().enumerate() {
                            let head =
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "{} {}",
                                            if search.collapsed { "⊞" } else { "⊟" },
                                            search.header()
                                        ))
                                        .font(font.clone())
                                        .color(Color32::from_rgb(0x00, 0x80, 0xFF))
                                        .background_color(if t.is_dark() {
                                            Color32::from_rgb(0x30, 0x30, 0x48)
                                        } else {
                                            Color32::from_rgb(0xBB, 0xBB, 0xFF)
                                        }),
                                    )
                                    .sense(Sense::click()),
                                );
                            if head.clicked() {
                                search.collapsed = !search.collapsed;
                            }
                            if search.collapsed {
                                continue;
                            }
                            for (f, file) in search.files.iter().enumerate() {
                                let n = file.count();
                                ui.label(
                                    egui::RichText::new(format!(
                                        "  {} ({} hit{})",
                                        file.name,
                                        n,
                                        if n == 1 { "" } else { "s" }
                                    ))
                                    .font(font.clone())
                                    .color(Color32::from_rgb(0x00, 0xA0, 0x00)),
                                );
                                for (h, hit) in file.hits.iter().enumerate() {
                                    let prefix = format!("\tLine {}: ", hit.line + 1);
                                    let mut job = egui::text::LayoutJob::default();
                                    let fmt = |c: Color32, bg: Color32| egui::TextFormat {
                                        font_id: font.clone(),
                                        color: c,
                                        background: bg,
                                        ..Default::default()
                                    };
                                    let chars: Vec<char> = hit.text.chars().collect();
                                    job.append(&prefix, 0.0, fmt(t.dim_text, Color32::TRANSPARENT));
                                    let mut ranges: Vec<(usize, usize)> = std::iter::once(hit.cols)
                                        .chain(hit.more.iter().copied())
                                        .collect();
                                    ranges.sort_unstable();
                                    let mut at = 0;
                                    for (a, b) in ranges {
                                        let a = a.clamp(at, chars.len());
                                        let b = b.clamp(a, chars.len());
                                        job.append(
                                            &chars[at..a].iter().collect::<String>(),
                                            0.0,
                                            fmt(t.text, Color32::TRANSPARENT),
                                        );
                                        job.append(
                                            &chars[a..b].iter().collect::<String>(),
                                            0.0,
                                            fmt(
                                                Color32::from_rgb(0xFF, 0x00, 0x00),
                                                Color32::from_rgb(0xFF, 0xFF, 0xBF),
                                            ),
                                        );
                                        at = b;
                                    }
                                    job.append(
                                        &chars[at..].iter().collect::<String>(),
                                        0.0,
                                        fmt(t.text, Color32::TRANSPARENT),
                                    );
                                    let selected = current == Some((s, f, h));
                                    let resp = ui.add(egui::Label::new(job).sense(Sense::click()));
                                    if selected {
                                        ui.painter().rect_stroke(
                                            resp.rect,
                                            0.0,
                                            Stroke::new(1.0, t.text),
                                            egui::StrokeKind::Outside,
                                        );
                                    }
                                    if resp.double_clicked() {
                                        go = Some((s, f, h));
                                    }
                                }
                            }
                        }
                    });
            });
        if close {
            self.find_results.open = false;
        }
        if let Some((s, f, h)) = go {
            go_to(self, s, f, h);
        }
    }

    fn incremental_ui(&mut self, ui: &mut Ui) {
        let Some(mut inc) = self.find_results.incremental.take() else {
            return;
        };
        let mut close = false;
        let mut step: Option<bool> = None;
        let mut changed = false;
        ui.horizontal(|ui| {
            if ui.button("✕").on_hover_text("Close").clicked() {
                close = true;
            }
            ui.label("Find :");
            let mut edit = egui::TextEdit::singleline(&mut inc.text).desired_width(220.0);
            if inc.not_found {
                edit = edit.background_color(Color32::from_rgb(0xFF, 0x66, 0x66));
            }
            let resp = ui.add(edit);
            if inc.focus {
                resp.request_focus();
                inc.focus = false;
            }
            changed |= resp.changed();
            if resp.has_focus() || resp.lost_focus() {
                let (enter, shift, esc) = ui.input(|i| {
                    (
                        i.key_pressed(egui::Key::Enter),
                        i.modifiers.shift,
                        i.key_pressed(egui::Key::Escape),
                    )
                });
                if esc {
                    close = true;
                } else if enter {
                    step = Some(!shift);
                    resp.request_focus();
                }
            }
            if ui.button("<").on_hover_text("Find Previous").clicked() {
                step = Some(false);
            }
            if ui.button(">").on_hover_text("Find Next").clicked() {
                step = Some(true);
            }
            changed |= ui
                .checkbox(&mut inc.highlight_all, "Highlight all")
                .changed();
            changed |= ui.checkbox(&mut inc.match_case, "Match case").changed();
        });
        if close {
            self.doc().clear_marks(Some(FIND_MARK_STYLE));
            self.tab().view.focus = true;
            return;
        }
        if changed || step.is_some() {
            let q = Query::plain(&inc.text, inc.match_case, false);
            let doc = self.doc();
            let text = doc.text();
            let found = if inc.text.is_empty() {
                Vec::new()
            } else {
                find_chars(&q, &text, 0, doc.len_chars()).unwrap_or_default()
            };
            doc.clear_marks(Some(FIND_MARK_STYLE));
            if inc.highlight_all {
                for &(a, b) in &found {
                    doc.add_mark(FIND_MARK_STYLE, a, b);
                }
            }
            let sel = (doc.sel.start(), doc.sel.end());
            let pick = match step {
                // typing: from where the search began
                None => found.iter().find(|m| m.0 >= inc.start).or(found.first()),
                Some(true) => found.iter().find(|m| m.0 > sel.0).or(found.first()),
                Some(false) => found.iter().rev().find(|m| m.0 < sel.0).or(found.last()),
            };
            inc.not_found = !inc.text.is_empty() && pick.is_none();
            if let Some(&(a, b)) = pick {
                doc.select(a, b);
                self.tab().view.reveal_caret = true;
            } else if inc.text.is_empty() {
                let s = inc.start;
                self.doc().select(s, s);
            }
        }
        self.find_results.incremental = Some(inc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards() {
        assert!(wildcard("*.rs", "main.rs"));
        assert!(!wildcard("*.rs", "main.rsx"));
        assert!(wildcard("*.*", "Makefile"));
        assert!(wildcard("ma?n.*", "main.c"));
    }

    #[test]
    fn header_counts() {
        let s = Search {
            title: None,
            needle: "x".into(),
            files: vec![FileHits {
                name: "a".into(),
                path: None,
                tab: None,
                hits: vec![
                    Hit {
                        line: 0,
                        cols: (0, 1),
                        text: "x".into(),
                        more: Vec::new(),
                    },
                    Hit {
                        line: 1,
                        cols: (0, 1),
                        text: "x".into(),
                        more: Vec::new(),
                    },
                ],
            }],
            searched: 3,
            collapsed: false,
        };
        assert_eq!(s.header(), "Search \"x\" (2 hits in 1 file of 3 searched)");
        let doc = nex_core::Document::from_bytes(b"ab\ncxd");
        assert_eq!(
            hits_of(&doc, &[(4, 5)]),
            vec![Hit {
                line: 1,
                cols: (1, 2),
                text: "cxd".into(),
                more: Vec::new(),
            }]
        );
        // one entry per found line keeps the count of matches
        let doc = nex_core::Document::from_bytes(
            b"x x
x",
        );
        let merged = one_entry_per_line(hits_of(&doc, &[(0, 1), (2, 3), (4, 5)]));
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].more, vec![(2, 3)]);
        assert_eq!(merged.iter().map(Hit::count).sum::<usize>(), 3);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn files_with_filters() {
        let dir = std::env::temp_dir().join(format!("nex_fif_{}", std::process::id()));
        let _ = std::fs::create_dir_all(dir.join("sub"));
        let _ = std::fs::create_dir_all(dir.join(".hid"));
        for f in ["a.rs", "b.txt", "sub/c.rs", ".hid/d.rs"] {
            let _ = std::fs::write(dir.join(f), "x");
        }
        let names = |v: Vec<PathBuf>| -> Vec<String> {
            v.iter()
                .map(|p| {
                    p.strip_prefix(&dir)
                        .unwrap()
                        .display()
                        .to_string()
                        .replace('\\', "/")
                })
                .collect()
        };
        assert_eq!(names(files_in(&dir, "*.rs", false, false)), ["a.rs"]);
        assert_eq!(
            names(files_in(&dir, "*.rs", true, false)),
            ["a.rs", "sub/c.rs"]
        );
        assert_eq!(names(files_in(&dir, "*.* !*.txt", true, true)).len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
