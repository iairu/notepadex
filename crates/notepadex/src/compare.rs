//! Beyond Notepad++: comparing two texts side by side, as Zed's diff view
//! (`zed --diff old new`, "Diff Clipboard with Selection") and VS Code's
//! diff editor do. View > Compare puts a document beside its saved file,
//! another open document, the clipboard, a file, or its last commit; the
//! command line's `--diff old new` (or `-compare`) opens one at start.
//!
//! The tab's editor gives way to two columns, the other text on the left
//! and the document on the right (Swap Sides turns them round), with the
//! lines aligned: removed lines red on the left, added lines green on the
//! right, changed lines on both sides with the changed words picked out,
//! and hatched gaps where one side has no line. A ruler at the right edge
//! marks every change. Next / Previous Change (Alt+Down / Alt+Up) step
//! through them, the arrow between the columns copies a change's lines
//! from the other text into the document, and a double click on a line of
//! the document (or Esc) goes back to editing it there. Ignore Whitespace
//! and Ignore Case change what counts as a change. Comparing with another
//! open document follows both as they are edited.

use crate::app::App;
use egui::{pos2, vec2, Color32, FontId, Rect, Sense, Stroke, Ui};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

pub const CMD_COMPARE_SAVED: i32 = 900_700;
pub const CMD_COMPARE_CLIPBOARD: i32 = 900_701;
pub const CMD_COMPARE_SELECTION_CLIPBOARD: i32 = 900_702;
pub const CMD_COMPARE_FILE: i32 = 900_703;
pub const CMD_COMPARE_HEAD: i32 = 900_704;
pub const CMD_COMPARE_NEXT: i32 = 900_705;
pub const CMD_COMPARE_PREV: i32 = 900_706;
pub const CMD_COMPARE_CLOSE: i32 = 900_707;
pub const CMD_COMPARE_IGNORE_WS: i32 = 900_708;
pub const CMD_COMPARE_IGNORE_CASE: i32 = 900_709;
pub const CMD_COMPARE_SWAP: i32 = 900_710;
pub const CMD_COMPARE_REFRESH: i32 = 900_711;
/// `CMD_COMPARE_DOC + i`: compare with the open document of tab `i`.
pub const CMD_COMPARE_DOC: i32 = 900_750;
const CMD_COMPARE_DOC_END: i32 = 900_999;

pub fn handles(id: i32) -> bool {
    (CMD_COMPARE_SAVED..=CMD_COMPARE_REFRESH).contains(&id)
        || (CMD_COMPARE_DOC..CMD_COMPARE_DOC_END).contains(&id)
}

/// View > Compare: title and command; 0 is a separator.
pub const MENU: &[(&str, i32)] = &[
    ("Compare with Saved File", CMD_COMPARE_SAVED),
    ("Compare with Clipboard", CMD_COMPARE_CLIPBOARD),
    (
        "Compare Selection with Clipboard",
        CMD_COMPARE_SELECTION_CLIPBOARD,
    ),
    ("Compare with File…", CMD_COMPARE_FILE),
    ("Compare with Last Commit", CMD_COMPARE_HEAD),
    (
        "Compare Folders…",
        crate::folder_compare::CMD_COMPARE_FOLDERS,
    ),
    ("Three-Way Merge…", crate::merge::CMD_MERGE_FILES),
    ("", 0),
    ("Next Change", CMD_COMPARE_NEXT),
    ("Previous Change", CMD_COMPARE_PREV),
    ("Ignore Whitespace", CMD_COMPARE_IGNORE_WS),
    ("Ignore Case", CMD_COMPARE_IGNORE_CASE),
    ("Swap Sides", CMD_COMPARE_SWAP),
    ("Refresh", CMD_COMPARE_REFRESH),
    ("Close Compare", CMD_COMPARE_CLOSE),
];

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    MENU.iter()
        .filter(|(_, id)| *id != 0)
        .filter(|(_, id)| available(*id))
        .map(|(t, id)| (format!("Compare: {t}"), *id))
}

/// Whether an entry has its place here: the web app has no files to read.
pub fn available(id: i32) -> bool {
    !crate::platform::IS_WEB
        || !matches!(
            id,
            CMD_COMPARE_HEAD
                | crate::folder_compare::CMD_COMPARE_FOLDERS
                | crate::merge::CMD_MERGE_FILES
        )
}

// ---- the diff --------------------------------------------------------------

/// What counts as a change.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    pub ignore_whitespace: bool,
    pub ignore_case: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Same,
    /// Only on the left.
    Removed,
    /// Only on the right.
    Added,
    /// On both sides, different.
    Changed,
}

/// A row of the view: a line of each side, or a gap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub left: Option<usize>,
    pub right: Option<usize>,
    pub kind: Kind,
    /// The changed parts of a changed line (chars of each line).
    pub left_marks: Vec<Range<usize>>,
    pub right_marks: Vec<Range<usize>>,
}

/// A run of changed rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub rows: Range<usize>,
    /// The lines of each side it spans (empty where that side has none;
    /// then `start` is the line it goes before).
    pub left: Range<usize>,
    pub right: Range<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Diff {
    pub rows: Vec<Row>,
    pub hunks: Vec<Hunk>,
    /// Lines only on the right, and only on the left.
    pub added: usize,
    pub removed: usize,
}

/// The lines of a text, without their line endings.
pub fn lines(text: &str) -> Vec<&str> {
    let mut out: Vec<&str> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    // a final line ending ends the last line rather than starting another
    if out.len() > 1 && out.last() == Some(&"") {
        out.pop();
    }
    out
}

fn normalize(line: &str, o: Options) -> String {
    let mut s: String = if o.ignore_whitespace {
        line.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        line.to_string()
    };
    if o.ignore_case {
        s = s.to_lowercase();
    }
    s
}

/// The rows of `left` against `right`.
pub fn diff(left: &str, right: &str, o: Options) -> Diff {
    let a = lines(left);
    let b = lines(right);
    let na: Vec<String> = a.iter().map(|l| normalize(l, o)).collect();
    let nb: Vec<String> = b.iter().map(|l| normalize(l, o)).collect();
    let ops = similar::capture_diff_slices(similar::Algorithm::Myers, &na, &nb);
    let mut d = Diff::default();
    let mut open: Option<Hunk> = None;
    let row = |left, right, kind| Row {
        left,
        right,
        kind,
        left_marks: Vec::new(),
        right_marks: Vec::new(),
    };
    for op in ops {
        let (tag, ar, br) = op.as_tag_tuple();
        if tag == similar::DiffTag::Equal {
            if let Some(h) = open.take() {
                d.hunks.push(h);
            }
            for (i, j) in ar.zip(br) {
                d.rows.push(row(Some(i), Some(j), Kind::Same));
            }
            continue;
        }
        let first = d.rows.len();
        let pairs = ar.len().min(br.len());
        for k in 0..pairs {
            let (i, j) = (ar.start + k, br.start + k);
            let mut r = row(Some(i), Some(j), Kind::Changed);
            let (lm, rm) = inline(a[i], b[j], o);
            r.left_marks = lm;
            r.right_marks = rm;
            d.rows.push(r);
        }
        for i in ar.start + pairs..ar.end {
            d.rows.push(row(Some(i), None, Kind::Removed));
        }
        for j in br.start + pairs..br.end {
            d.rows.push(row(None, Some(j), Kind::Added));
        }
        d.removed += ar.len();
        d.added += br.len();
        match &mut open {
            Some(h) => {
                h.rows.end = d.rows.len();
                h.left.end = ar.end;
                h.right.end = br.end;
            }
            None => {
                open = Some(Hunk {
                    rows: first..d.rows.len(),
                    left: ar.clone(),
                    right: br.clone(),
                })
            }
        }
    }
    if let Some(h) = open.take() {
        d.hunks.push(h);
    }
    d
}

/// The changed words of two versions of a line (chars of each).
pub(crate) fn inline(a: &str, b: &str, o: Options) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (la, lb) = if o.ignore_case {
        (a.to_lowercase(), b.to_lowercase())
    } else {
        (a.to_string(), b.to_string())
    };
    // lower-casing can change lengths: then mark the whole lines
    if la.chars().count() != a.chars().count() || lb.chars().count() != b.chars().count() {
        return (whole(a), whole(b));
    }
    let wa = words(&la);
    let wb = words(&lb);
    let ops = similar::capture_diff_slices(similar::Algorithm::Myers, &wa, &wb);
    let (mut ma, mut mb) = (Vec::new(), Vec::new());
    let span = |ws: &[&str], r: Range<usize>| {
        let start: usize = ws[..r.start].iter().map(|w| w.chars().count()).sum();
        let len: usize = ws[r].iter().map(|w| w.chars().count()).sum();
        start..start + len
    };
    for op in ops {
        let (tag, ar, br) = op.as_tag_tuple();
        if tag == similar::DiffTag::Equal {
            continue;
        }
        let skip_ws = |ws: &[&str], r: &Range<usize>| {
            o.ignore_whitespace && ws[r.clone()].iter().all(|w| w.trim().is_empty())
        };
        if !ar.is_empty() && !skip_ws(&wa, &ar) {
            push(&mut ma, span(&wa, ar));
        }
        if !br.is_empty() && !skip_ws(&wb, &br) {
            push(&mut mb, span(&wb, br));
        }
    }
    (ma, mb)
}

fn whole(s: &str) -> Vec<Range<usize>> {
    let n = s.chars().count();
    if n == 0 {
        Vec::new()
    } else {
        std::iter::once(0..n).collect()
    }
}

/// Adds a range, joining it to the last when they touch.
fn push(v: &mut Vec<Range<usize>>, r: Range<usize>) {
    if r.is_empty() {
        return;
    }
    match v.last_mut() {
        Some(last) if last.end >= r.start => last.end = last.end.max(r.end),
        _ => v.push(r),
    }
}

/// A line cut into words, runs of spaces and single other characters.
pub(crate) fn words(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut kind = 0u8;
    for (i, c) in s.char_indices() {
        let k = if c.is_alphanumeric() || c == '_' {
            1
        } else if c.is_whitespace() {
            2
        } else {
            3
        };
        if i > start && (k != kind || k == 3) {
            out.push(&s[start..i]);
            start = i;
        }
        kind = k;
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// The hunk to go to from row `from` (the top of the view): the next one
/// below it, or the previous one above it. Wraps around.
pub fn step(hunks: &[Hunk], current: Option<usize>, forward: bool) -> Option<usize> {
    if hunks.is_empty() {
        return None;
    }
    let n = hunks.len();
    Some(match current {
        None if forward => 0,
        None => n - 1,
        Some(i) if forward => (i + 1) % n,
        Some(i) => (i + n - 1) % n,
    })
}

// ---- a comparison ---------------------------------------------------------

/// What the document is compared with.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// Its file on disk.
    Saved(PathBuf),
    Clipboard,
    /// The selection, compared with the clipboard (the selection is the
    /// left side, frozen).
    Selection,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    File(PathBuf),
    /// Its text in the last commit.
    Head(PathBuf),
    /// Another open document, followed as it changes (its tab id).
    Document(u64),
}

/// A comparison shown in place of a tab's editor.
pub struct Compare {
    pub source: Source,
    /// The other text and its title.
    pub other: String,
    pub other_title: String,
    /// `Some`: the right side is this frozen text (Compare Selection with
    /// Clipboard), not the live document.
    pub frozen_right: Option<(String, String)>,
    /// The other text as a document, for its syntax colours.
    other_doc: nex_core::Document,
    pub options: Options,
    /// The document on the left, the other text on the right.
    pub swapped: bool,
    /// The diff, and what it was made of (document revision, the other
    /// text's length and a hash, options).
    diff: Option<(u64, u64, Options, Arc<Diff>)>,
    pub current: Option<usize>,
    /// Row to scroll to on the next frame.
    scroll_to: Option<usize>,
    /// Horizontal scroll, in points.
    h_off: f32,
    /// The other document's revision last copied (Source::Document).
    other_revision: Option<u64>,
    /// The other text is a file of the user's: changes can go into it.
    writable: bool,
}

impl Compare {
    pub fn new(source: Source, other_title: String, other: String) -> Compare {
        let other_doc = doc_of(&other);
        Compare {
            source,
            other,
            other_title,
            frozen_right: None,
            other_doc,
            options: Options::default(),
            swapped: false,
            diff: None,
            current: None,
            scroll_to: None,
            h_off: 0.0,
            other_revision: None,
            writable: false,
        }
    }

    /// Whether changes can be copied from the document to the other text.
    fn takes_changes(&self) -> bool {
        self.frozen_right.is_none() && (self.writable || matches!(self.source, Source::Document(_)))
    }

    fn set_other(&mut self, text: String) {
        if text != self.other {
            self.other_doc = doc_of(&text);
            self.other = text;
        }
    }
}

pub(crate) fn doc_of(text: &str) -> nex_core::Document {
    let mut d = nex_core::Document::new();
    d.set_text(text);
    d
}

fn hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// The comparison shown in tab `index`, if any.
pub fn of(app: &App, index: usize) -> Option<&Compare> {
    app.compares.get(&app.tabs.get(index)?.id)
}

/// The diff of tab `index`'s comparison, made again when either text or
/// the options changed.
fn current_diff(app: &mut App, index: usize) -> Option<Arc<Diff>> {
    let tab_id = app.tabs[index].id;
    let di = crate::views::document_index(app, index);
    // follow another open document
    if let Some(Source::Document(other)) = app.compares.get(&tab_id).map(|c| c.source.clone()) {
        if let Some(t) = app.tabs.iter().find(|t| t.id == other) {
            let (rev, text) = (t.doc.revision(), t.doc.text());
            let c = app.compares.get_mut(&tab_id)?;
            if c.other_revision != Some(rev) {
                c.other_revision = Some(rev);
                c.set_other(text);
            }
        }
    }
    let rev = app.tabs[di].doc.revision();
    let c = app.compares.get(&tab_id)?;
    let key_other = hash(&c.other);
    if let Some((r, h, o, d)) = &c.diff {
        if *r == rev && *h == key_other && *o == c.options {
            return Some(d.clone());
        }
    }
    let right = match &c.frozen_right {
        Some((_, t)) => t.clone(),
        None => app.tabs[di].doc.text(),
    };
    let d = Arc::new(diff(&c.other, &right, c.options));
    let c = app.compares.get_mut(&tab_id)?;
    c.diff = Some((rev, key_other, c.options, d.clone()));
    if c.current.is_some_and(|i| i >= d.hunks.len()) {
        c.current = None;
    }
    Some(d)
}

/// Starts comparing tab `index` with `other`.
fn start(app: &mut App, index: usize, source: Source, title: String, other: String) {
    let id = app.tabs[index].id;
    let mut c = Compare::new(source, title, other);
    // keep the options of a comparison already open
    if let Some(old) = app.compares.get(&id) {
        c.options = old.options;
        c.swapped = old.swapped;
    }
    app.compares.insert(id, c);
    if let Some(d) = current_diff(app, index) {
        if let Some(c) = app.compares.get_mut(&id) {
            if !d.hunks.is_empty() {
                c.current = Some(0);
                c.scroll_to = Some(d.hunks[0].rows.start);
            }
        }
    }
}

/// Starts comparing the active tab with the text of a file.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn compare_with_file(app: &mut App, path: PathBuf) {
    let title = path.display().to_string();
    let title = title.strip_prefix(r"\\?\").unwrap_or(&title).to_string();
    let source = Source::File(path.clone());
    compare_with_file_titled(app, path, title);
    let id = app.tabs[app.active.min(app.tabs.len() - 1)].id;
    if let Some(c) = app.compares.get_mut(&id).filter(|c| c.source == source) {
        c.writable = true;
    }
}

/// The same, with a title of its own for the other side (a local
/// history version).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn compare_with_file_titled(app: &mut App, path: PathBuf, title: String) {
    let index = app.active.min(app.tabs.len() - 1);
    match read_text(&path) {
        Ok(text) => {
            start(app, index, Source::File(path), title, text);
        }
        Err(e) => app
            .dialogs
            .message("Compare", format!("{}: {e}", path.display())),
    }
}

fn read_text(path: &std::path::Path) -> std::io::Result<String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let doc = nex_core::Document::load(path)?;
        Ok(doc.text())
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        Err(std::io::Error::other("files cannot be read here"))
    }
}

/// The clipboard's text: the system's on the desktop, the last text copied
/// in NotepadEX in the web app.
fn clipboard(app: &App) -> Option<String> {
    crate::platform::clipboard_text().or_else(|| app.clipboard_history.latest())
}

/// Runs a View > Compare command.
pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    let index = app.active.min(app.tabs.len() - 1);
    // two folders have these commands too
    if crate::folder_compare::command(app, ctx, index, id) {
        return;
    }
    let di = crate::views::document_index(app, index);
    let tab_id = app.tabs[index].id;
    let name = app.tabs[index].name();
    match id {
        CMD_COMPARE_SAVED => {
            let Some(path) = app.tabs[di].doc.path.clone() else {
                app.notify(ctx, "The document has not been saved yet");
                return;
            };
            match read_text(&path) {
                Ok(text) => start(
                    app,
                    index,
                    Source::Saved(path),
                    format!("{name} (saved)"),
                    text,
                ),
                Err(e) => app.dialogs.message("Compare", e.to_string()),
            }
        }
        CMD_COMPARE_CLIPBOARD => match clipboard(app) {
            Some(text) => start(app, index, Source::Clipboard, "Clipboard".into(), text),
            None => app.notify(ctx, "The clipboard holds no text"),
        },
        CMD_COMPARE_SELECTION_CLIPBOARD => {
            let selection = app.tabs[di].doc.selected_text();
            if selection.is_empty() {
                app.notify(ctx, "Select the text to compare with the clipboard");
                return;
            }
            let Some(text) = clipboard(app) else {
                app.notify(ctx, "The clipboard holds no text");
                return;
            };
            // as Zed: the clipboard on the left, the selection on the right
            start(app, index, Source::Selection, "Clipboard".into(), text);
            if let Some(c) = app.compares.get_mut(&tab_id) {
                c.frozen_right = Some((format!("{name} (selection)"), selection));
                c.diff = None;
            }
            current_diff(app, index);
        }
        CMD_COMPARE_FILE => {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(path) = rfd::FileDialog::new().set_title("Compare with").pick_file() {
                compare_with_file(app, path);
            }
            #[cfg(target_arch = "wasm32")]
            app.notify(ctx, "Open the other file as a document and compare with it");
        }
        CMD_COMPARE_HEAD => {
            let Some(path) = app.tabs[di].doc.path.clone() else {
                app.notify(ctx, "The document has not been saved yet");
                return;
            };
            match crate::git::committed_text(app, &path) {
                Some(text) => start(
                    app,
                    index,
                    Source::Head(path),
                    format!("{name} (HEAD)"),
                    text,
                ),
                None => app.notify(ctx, "The file is not in a git repository"),
            }
        }
        CMD_COMPARE_NEXT | CMD_COMPARE_PREV => {
            let Some(d) = current_diff(app, index) else {
                return;
            };
            let Some(c) = app.compares.get_mut(&tab_id) else {
                return;
            };
            if let Some(i) = step(&d.hunks, c.current, id == CMD_COMPARE_NEXT) {
                c.current = Some(i);
                c.scroll_to = Some(d.hunks[i].rows.start);
            }
        }
        CMD_COMPARE_IGNORE_WS | CMD_COMPARE_IGNORE_CASE | CMD_COMPARE_SWAP => {
            if let Some(c) = app.compares.get_mut(&tab_id) {
                match id {
                    CMD_COMPARE_IGNORE_WS => {
                        c.options.ignore_whitespace = !c.options.ignore_whitespace
                    }
                    CMD_COMPARE_IGNORE_CASE => c.options.ignore_case = !c.options.ignore_case,
                    _ => c.swapped = !c.swapped,
                }
            }
        }
        CMD_COMPARE_REFRESH => {
            let source = app.compares.get(&tab_id).map(|c| c.source.clone());
            let text = match source {
                Some(Source::Saved(p)) | Some(Source::File(p)) => read_text(&p).ok(),
                Some(Source::Head(p)) => crate::git::committed_text(app, &p),
                Some(Source::Clipboard) => clipboard(app),
                _ => None,
            };
            if let (Some(text), Some(c)) = (text, app.compares.get_mut(&tab_id)) {
                c.set_other(text);
            }
        }
        CMD_COMPARE_CLOSE => close(app, index),
        id if (CMD_COMPARE_DOC..CMD_COMPARE_DOC_END).contains(&id) => {
            let other = (id - CMD_COMPARE_DOC) as usize;
            if other >= app.tabs.len() || other == index {
                return;
            }
            let (oid, title, text) = {
                let t = &app.tabs[other];
                (t.id, t.name(), t.doc.text())
            };
            start(app, index, Source::Document(oid), title, text);
        }
        _ => {}
    }
}

/// Goes back to editing tab `index`.
pub fn close(app: &mut App, index: usize) {
    let id = app.tabs[index].id;
    app.compares.remove(&id);
    app.syntax.forget(left_syntax_id(id));
    app.tabs[index].view.focus = true;
}

/// Alt+Down and Alt+Up in a comparison, of files or folders, or a merge: to
/// its next and previous change. Taken before the menus' shortcuts, since a
/// keymap may move lines with them.
pub fn take_keys(app: &App, ctx: &egui::Context, commands: &mut Vec<i32>) {
    let index = app.active.min(app.tabs.len() - 1);
    let merge = crate::merge::shows(app, index);
    if !merge && of(app, index).is_none() && !crate::folder_compare::shows(app, index) {
        return;
    }
    let (next, prev) = if merge {
        (crate::merge::CMD_NEXT, crate::merge::CMD_PREV)
    } else {
        (CMD_COMPARE_NEXT, CMD_COMPARE_PREV)
    };
    for (key, id) in [(egui::Key::ArrowDown, next), (egui::Key::ArrowUp, prev)] {
        let shortcut = egui::KeyboardShortcut::new(egui::Modifiers::ALT, key);
        if ctx.input_mut(|i| crate::app::consume_shortcut(i, &shortcut)) {
            commands.push(id);
        }
    }
}

/// Whether a menu entry of View > Compare can be used now.
pub fn enabled(app: &App, id: i32) -> bool {
    let index = app.active.min(app.tabs.len() - 1);
    let di = crate::views::document_index(app, index);
    let open = of(app, index).is_some();
    if crate::folder_compare::shows(app, index) {
        return !handles(id)
            || matches!(
                id,
                CMD_COMPARE_NEXT
                    | CMD_COMPARE_PREV
                    | CMD_COMPARE_CLOSE
                    | CMD_COMPARE_SWAP
                    | CMD_COMPARE_REFRESH
            );
    }
    match id {
        CMD_COMPARE_NEXT
        | CMD_COMPARE_PREV
        | CMD_COMPARE_CLOSE
        | CMD_COMPARE_IGNORE_WS
        | CMD_COMPARE_IGNORE_CASE
        | CMD_COMPARE_SWAP
        | CMD_COMPARE_REFRESH => open,
        CMD_COMPARE_SAVED | CMD_COMPARE_HEAD => app.tabs[di].doc.path.is_some(),
        CMD_COMPARE_SELECTION_CLIPBOARD => !app.tabs[di].doc.sel.is_empty(),
        _ => true,
    }
}

/// Whether a menu entry of View > Compare shows a check mark.
pub fn checked(app: &App, id: i32) -> bool {
    let index = app.active.min(app.tabs.len() - 1);
    let Some(c) = of(app, index) else {
        return false;
    };
    match id {
        CMD_COMPARE_IGNORE_WS => c.options.ignore_whitespace,
        CMD_COMPARE_IGNORE_CASE => c.options.ignore_case,
        CMD_COMPARE_SWAP => c.swapped,
        _ => false,
    }
}

/// The tab the other text is highlighted as (a tab id no tab has).
fn left_syntax_id(tab_id: u64) -> u64 {
    u64::MAX - tab_id
}

/// Forgets the comparisons of tabs that closed, and stops following a
/// document that closed.
pub fn frame(app: &mut App) {
    if app.compares.is_empty() {
        return;
    }
    let ids: Vec<u64> = app.tabs.iter().map(|t| t.id).collect();
    let gone: Vec<u64> = app
        .compares
        .keys()
        .filter(|k| !ids.contains(k))
        .copied()
        .collect();
    for id in gone {
        app.compares.remove(&id);
        app.syntax.forget(left_syntax_id(id));
    }
    for c in app.compares.values_mut() {
        if let Source::Document(o) = c.source {
            if !ids.contains(&o) {
                // the other document closed: keep its last text
                c.source = Source::Clipboard;
                c.other_title = format!("{} (closed)", c.other_title);
            }
        }
    }
}

// ---- the view -------------------------------------------------------------

/// What the view asks for.
enum Ask {
    Command(i32),
    /// Copy hunk `i` from the other text into the document.
    Revert(usize),
    /// Copy hunk `i` from the document into the other text.
    Push(usize),
    /// Edit the document at this line.
    Edit(usize),
}

const HEADER_H: f32 = 28.0;
const RULER_W: f32 = 12.0;
const ARROW_W: f32 = 22.0;

/// Draws tab `index`'s comparison in place of its editor.
pub fn show(app: &mut App, ui: &mut Ui, index: usize) {
    let Some(d) = current_diff(app, index) else {
        return;
    };
    let tab_id = app.tabs[index].id;
    let di = crate::views::document_index(app, index);
    let t = app.theme;
    let colors = app.settings.colors;
    let font = app.settings.font_style.font(app.settings.font_size, false);
    let dark = t.is_dark();
    let red = if dark {
        Color32::from_rgba_unmultiplied(0xE0, 0x50, 0x50, 0x38)
    } else {
        Color32::from_rgba_unmultiplied(0xE0, 0x30, 0x30, 0x26)
    };
    let red_strong = if dark {
        Color32::from_rgba_unmultiplied(0xF0, 0x60, 0x60, 0x80)
    } else {
        Color32::from_rgba_unmultiplied(0xE0, 0x30, 0x30, 0x60)
    };
    let green = if dark {
        Color32::from_rgba_unmultiplied(0x40, 0xC0, 0x60, 0x30)
    } else {
        Color32::from_rgba_unmultiplied(0x20, 0xA0, 0x40, 0x22)
    };
    let green_strong = if dark {
        Color32::from_rgba_unmultiplied(0x50, 0xD0, 0x70, 0x70)
    } else {
        Color32::from_rgba_unmultiplied(0x20, 0xA0, 0x40, 0x55)
    };

    let mut ask: Option<Ask> = None;
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let painter = ui.painter_at(full);
    painter.rect_filled(full, 0.0, colors.bg);

    // the header: what is compared, the count and the buttons
    let header = Rect::from_min_size(full.min, vec2(full.width(), HEADER_H));
    painter.rect_filled(header, 0.0, t.bg);
    painter.line_segment(
        [header.left_bottom(), header.right_bottom()],
        Stroke::new(1.0, t.line),
    );
    let (doc_title, other_title, current, swapped, options) = {
        let c = &app.compares[&tab_id];
        let doc_title = match &c.frozen_right {
            Some((title, _)) => title.clone(),
            None => app.tabs[index].name(),
        };
        (
            doc_title,
            c.other_title.clone(),
            c.current,
            c.swapped,
            c.options,
        )
    };
    let (left_title, right_title) = if swapped {
        (doc_title.clone(), other_title.clone())
    } else {
        (other_title.clone(), doc_title.clone())
    };
    {
        let mut hui = ui.new_child(egui::UiBuilder::new().max_rect(header.shrink2(vec2(8.0, 2.0))));
        hui.horizontal_centered(|ui| {
            ui.label(egui::RichText::new(&left_title).strong());
            ui.weak("↔");
            ui.label(egui::RichText::new(&right_title).strong());
            ui.add_space(12.0);
            let summary = if d.hunks.is_empty() {
                if options.ignore_whitespace || options.ignore_case {
                    "No differences (with what is ignored)".to_string()
                } else {
                    "No differences".to_string()
                }
            } else {
                let n = d.hunks.len();
                let at = current
                    .map(|i| format!("{} of ", i + 1))
                    .unwrap_or_default();
                format!(
                    "{at}{n} change{}  +{} −{}",
                    if n == 1 { "" } else { "s" },
                    d.added,
                    d.removed
                )
            };
            ui.weak(summary);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("✕")
                    .on_hover_text("Close Compare (Esc): edit the document")
                    .clicked()
                {
                    ask = Some(Ask::Command(CMD_COMPARE_CLOSE));
                }
                if ui
                    .selectable_label(swapped, "⇄")
                    .on_hover_text("Swap Sides")
                    .clicked()
                {
                    ask = Some(Ask::Command(CMD_COMPARE_SWAP));
                }
                if ui
                    .selectable_label(options.ignore_case, "Aa")
                    .on_hover_text("Ignore Case")
                    .clicked()
                {
                    ask = Some(Ask::Command(CMD_COMPARE_IGNORE_CASE));
                }
                if ui
                    .selectable_label(options.ignore_whitespace, "␣")
                    .on_hover_text("Ignore Whitespace")
                    .clicked()
                {
                    ask = Some(Ask::Command(CMD_COMPARE_IGNORE_WS));
                }
                if ui
                    .button("↻")
                    .on_hover_text("Refresh: read the other text again")
                    .clicked()
                {
                    ask = Some(Ask::Command(CMD_COMPARE_REFRESH));
                }
                let any = !d.hunks.is_empty();
                if ui
                    .add_enabled(any, egui::Button::new("↓"))
                    .on_hover_text("Next Change (Alt+Down)")
                    .clicked()
                {
                    ask = Some(Ask::Command(CMD_COMPARE_NEXT));
                }
                if ui
                    .add_enabled(any, egui::Button::new("↑"))
                    .on_hover_text("Previous Change (Alt+Up)")
                    .clicked()
                {
                    ask = Some(Ask::Command(CMD_COMPARE_PREV));
                }
            });
        });
    }

    // keys: the view has the keyboard while it is shown
    let focused = index == app.active && !app.palette.open;
    if focused {
        ui.input_mut(|i| {
            if i.consume_key(egui::Modifiers::SHIFT, egui::Key::F7) {
                ask = Some(Ask::Command(CMD_COMPARE_PREV));
            }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::F7) {
                ask = Some(Ask::Command(CMD_COMPARE_NEXT));
            }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
                ask = Some(Ask::Command(CMD_COMPARE_CLOSE));
            }
        });
    }

    // the two columns, the arrows between them, and the ruler
    let body = Rect::from_min_max(pos2(full.left(), header.bottom()), full.max);
    let content = Rect::from_min_max(body.min, pos2(body.right() - RULER_W, body.bottom()));
    // two arrows where the other text can take changes too
    let both_ways = app.compares[&tab_id].takes_changes();
    let middle_w = if both_ways { 2.0 * ARROW_W } else { ARROW_W };
    let half = (content.width() - middle_w) / 2.0;
    let left_col = Rect::from_min_size(content.min, vec2(half, content.height()));
    let mid = Rect::from_min_size(
        pos2(left_col.right(), content.top()),
        vec2(middle_w, content.height()),
    );
    let right_col = Rect::from_min_max(pos2(mid.right(), content.top()), content.max);
    let row_h = ui.fonts_mut(|f| f.row_height(&font)).ceil() + 2.0;
    let char_w = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
    let digits = (d.rows.len().max(1) as f32).log10().floor() as usize + 1;
    let gutter_w = (digits.max(3) as f32 + 1.5) * char_w;

    // syntax colours of both texts
    let language = crate::lsp::language_of(app, di);
    let ext_theme = app.extensions.store.theme();

    let scroll_to = app
        .compares
        .get_mut(&tab_id)
        .and_then(|c| c.scroll_to.take());
    let mut h_off = app.compares[&tab_id].h_off;
    let mut body_ui = ui.new_child(egui::UiBuilder::new().max_rect(content));
    body_ui.set_clip_rect(content);
    let mut area = egui::ScrollArea::vertical()
        .id_salt(("compare", tab_id))
        .auto_shrink([false, false]);
    if let Some(r) = scroll_to {
        // the change a few rows below the top
        area = area.vertical_scroll_offset((r.saturating_sub(3)) as f32 * row_h);
    }
    let rows = &d.rows;
    let mut visible = 0..0;
    let out = area.show_rows(&mut body_ui, row_h, rows.len(), |ui, range| {
        visible = range.clone();
        let top = ui.min_rect().top();
        let painter = ui.painter().clone();
        // the lines of each side that show, for their colours
        let side_lines = |side: bool| -> (usize, usize) {
            let mut lines =
                rows[range.clone()]
                    .iter()
                    .filter_map(|r| if side { r.right } else { r.left });
            let first = lines.next();
            let last = lines.next_back().or(first);
            match (first, last) {
                (Some(a), Some(b)) => (a, b + 1),
                _ => (0, 0),
            }
        };
        let (rf, rl) = side_lines(true);
        let (lf, ll) = side_lines(false);
        let frozen = app.compares[&tab_id].frozen_right.is_some();
        let right_runs = if rl > rf && !frozen {
            app.syntax
                .lines(tab_id, language, &app.tabs[di].doc, ext_theme, rf, rl)
        } else {
            Vec::new()
        };
        let left_runs = if ll > lf {
            let other_doc = &app.compares[&tab_id].other_doc;
            app.syntax.lines(
                left_syntax_id(tab_id),
                language,
                other_doc,
                ext_theme,
                lf,
                ll,
            )
        } else {
            Vec::new()
        };
        let c = &app.compares[&tab_id];
        let right_text: Vec<&str> = match &c.frozen_right {
            Some((_, t)) => lines(t),
            None => Vec::new(),
        };
        let doc = &app.tabs[di].doc;
        let other_lines = lines(&c.other);
        let right_line = |j: usize| -> String {
            if c.frozen_right.is_some() {
                right_text.get(j).map(|s| s.to_string()).unwrap_or_default()
            } else if j < doc.len_lines() {
                doc.line_text(j)
            } else {
                String::new()
            }
        };
        for (k, ri) in range.clone().enumerate() {
            let row = &rows[ri];
            let y = top + k as f32 * row_h;
            let in_current = current
                .and_then(|h| d.hunks.get(h))
                .is_some_and(|h| h.rows.contains(&ri));
            // (other side, document side) as drawn left and right
            let cells = [
                (
                    left_col,
                    row.left,
                    &row.left_marks,
                    false,
                    if row.kind == Kind::Same {
                        None
                    } else {
                        Some((red, red_strong))
                    },
                ),
                (
                    right_col,
                    row.right,
                    &row.right_marks,
                    true,
                    if row.kind == Kind::Same {
                        None
                    } else {
                        Some((green, green_strong))
                    },
                ),
            ];
            for (col_i, (col, line, marks, is_doc, tint)) in cells.into_iter().enumerate() {
                // with Swap Sides the document is drawn on the left
                let col = if swapped {
                    if col_i == 0 {
                        right_col
                    } else {
                        left_col
                    }
                } else {
                    col
                };
                let r = Rect::from_min_size(pos2(col.left(), y), vec2(col.width(), row_h));
                let gut = Rect::from_min_size(r.min, vec2(gutter_w, row_h));
                let text_x = gut.right() + 6.0;
                painter.rect_filled(gut, 0.0, colors.margin_bg);
                let Some(line) = line else {
                    // a gap: hatched
                    let p = painter.with_clip_rect(r.intersect(content));
                    let hatch = colors.margin_bg;
                    let mut x = r.left() - row_h;
                    while x < r.right() {
                        p.line_segment(
                            [pos2(x, r.bottom()), pos2(x + row_h, r.top())],
                            Stroke::new(1.0, hatch),
                        );
                        x += 6.0;
                    }
                    continue;
                };
                if let Some((bg, _)) = tint {
                    painter.rect_filled(
                        Rect::from_min_max(pos2(gut.right(), r.top()), r.max),
                        0.0,
                        bg,
                    );
                }
                painter.text(
                    pos2(gut.right() - char_w * 0.5, r.center().y),
                    egui::Align2::RIGHT_CENTER,
                    (line + 1).to_string(),
                    font.clone(),
                    if in_current {
                        colors.fg
                    } else {
                        colors.margin_fg
                    },
                );
                let text = if is_doc {
                    right_line(line)
                } else {
                    other_lines
                        .get(line)
                        .map(|s| s.to_string())
                        .unwrap_or_default()
                };
                let runs = if is_doc {
                    line.checked_sub(rf).and_then(|i| right_runs.get(i))
                } else {
                    line.checked_sub(lf).and_then(|i| left_runs.get(i))
                };
                let job = line_job(&text, runs.map(|v| v.as_slice()), &font, colors.fg);
                let galley = ui.fonts_mut(|f| f.layout_job(job));
                let clip =
                    Rect::from_min_max(pos2(gut.right() + 1.0, r.top()), r.max).intersect(content);
                let p = painter.with_clip_rect(clip);
                let x0 = text_x - h_off;
                // the changed words, stronger
                if let Some((_, strong)) = tint {
                    for m in marks {
                        let a = galley
                            .pos_from_cursor(egui::text::CCursor::new(m.start))
                            .min
                            .x;
                        let b = galley
                            .pos_from_cursor(egui::text::CCursor::new(m.end))
                            .min
                            .x;
                        p.rect_filled(
                            Rect::from_min_max(
                                pos2(x0 + a, r.top()),
                                pos2(x0 + b.max(a + 2.0), r.bottom()),
                            ),
                            1.0,
                            strong,
                        );
                    }
                }
                p.galley(
                    pos2(x0, r.center().y - galley.size().y / 2.0),
                    galley,
                    colors.fg,
                );
                // a double click on the document's line edits it there
                if is_doc && c.frozen_right.is_none() {
                    let resp = ui.interact(
                        r,
                        ui.scope_id().with(("compare_line", ri, col_i)),
                        Sense::click(),
                    );
                    crate::a11y::item(&resp, &format!("Line {}", line + 1), false);
                    if resp.double_clicked() {
                        ask = Some(Ask::Edit(line));
                    }
                }
            }
            if in_current {
                painter.line_segment(
                    [pos2(content.left(), y), pos2(content.right(), y)],
                    Stroke::new(0.0, Color32::TRANSPARENT),
                );
            }
        }
        // the middle: an arrow on the first row of each change copies it
        // into the document
        let mid_rect = Rect::from_min_max(
            pos2(mid.left(), top),
            pos2(mid.right(), top + range.len() as f32 * row_h),
        );
        painter.rect_filled(mid_rect, 0.0, colors.margin_bg);
        if c.frozen_right.is_none() {
            for (hi, h) in d.hunks.iter().enumerate() {
                if !range.contains(&h.rows.start) {
                    continue;
                }
                let y = top + (h.rows.start - range.start) as f32 * row_h;
                // into the text on the left, then the one on the right
                if both_ways {
                    let x = if swapped { mid.left() + ARROW_W } else { mid.left() };
                    let r = Rect::from_min_size(pos2(x, y), vec2(ARROW_W, row_h));
                    let resp = ui.interact(
                        r,
                        ui.scope_id().with(("compare_push", hi)),
                        Sense::click(),
                    );
                    crate::a11y::button(&resp, "Copy this change to the other file");
                    painter.text(
                        r.center(),
                        egui::Align2::CENTER_CENTER,
                        if swapped { "→" } else { "←" },
                        FontId::proportional(app.settings.font_size),
                        if resp.hovered() { t.accent } else { t.dim_text },
                    );
                    if resp
                        .on_hover_text("Copy this change to the other file (it opens in a tab, to save or undo)")
                        .clicked()
                    {
                        ask = Some(Ask::Push(hi));
                    }
                }
                let x = if both_ways && !swapped { mid.left() + ARROW_W } else { mid.left() };
                let r = Rect::from_min_size(pos2(x, y), vec2(ARROW_W, row_h));
                let resp = ui.interact(
                    r,
                    ui.scope_id().with(("compare_revert", hi)),
                    Sense::click(),
                );
                crate::a11y::button(&resp, "Copy this change to the document");
                let arrow = if swapped { "←" } else { "→" };
                painter.text(
                    r.center(),
                    egui::Align2::CENTER_CENTER,
                    arrow,
                    FontId::proportional(app.settings.font_size),
                    if resp.hovered() { t.accent } else { t.dim_text },
                );
                if resp
                    .on_hover_text("Revert this change: copy these lines into the document")
                    .clicked()
                {
                    ask = Some(Ask::Revert(hi));
                }
            }
        }
    });
    let _ = out;
    // shift + wheel, or a sideways wheel: both columns scroll sideways
    if ui.rect_contains_pointer(content) {
        let dx = ui.input(|i| {
            let d = i.smooth_scroll_delta;
            if i.modifiers.shift && d.x == 0.0 {
                d.y
            } else {
                d.x
            }
        });
        if dx != 0.0 {
            h_off = (h_off - dx).max(0.0);
        }
    }
    if let Some(c) = app.compares.get_mut(&tab_id) {
        c.h_off = h_off;
    }

    // the ruler: every change, and where the view is
    let ruler = Rect::from_min_max(pos2(content.right(), body.top()), body.max);
    painter.rect_filled(ruler, 0.0, colors.margin_bg);
    let n = d.rows.len().max(1) as f32;
    let ry = |row: usize| ruler.top() + ruler.height() * row as f32 / n;
    for h in &d.hunks {
        let kinds: Vec<Kind> = d.rows[h.rows.clone()].iter().map(|r| r.kind).collect();
        let colour = if kinds.iter().all(|k| *k == Kind::Removed) {
            Color32::from_rgb(0xD0, 0x40, 0x40)
        } else if kinds.iter().all(|k| *k == Kind::Added) {
            Color32::from_rgb(0x2E, 0xA0, 0x43)
        } else {
            Color32::from_rgb(0x3B, 0x82, 0xD6)
        };
        let a = ry(h.rows.start);
        let b = ry(h.rows.end).max(a + 2.0);
        painter.rect_filled(
            Rect::from_min_max(pos2(ruler.left() + 2.0, a), pos2(ruler.right() - 2.0, b)),
            0.0,
            colour,
        );
    }
    if !visible.is_empty() {
        painter.rect_stroke(
            Rect::from_min_max(
                pos2(ruler.left(), ry(visible.start)),
                pos2(ruler.right(), ry(visible.end)),
            ),
            0.0,
            Stroke::new(1.0, t.dim_text),
            egui::StrokeKind::Inside,
        );
    }
    let resp = ui.interact(
        ruler,
        ui.scope_id().with(("compare_ruler", tab_id)),
        Sense::click_and_drag(),
    );
    if let Some(p) = resp
        .interact_pointer_pos()
        .filter(|_| resp.clicked() || resp.dragged())
    {
        let row = (((p.y - ruler.top()) / ruler.height()) * n) as usize;
        if let Some(c) = app.compares.get_mut(&tab_id) {
            c.scroll_to = Some(row.saturating_add(3).min(d.rows.len()));
        }
    }
    // the gap between the columns
    painter.line_segment(
        [
            pos2(mid.left(), body.top()),
            pos2(mid.left(), body.bottom()),
        ],
        Stroke::new(1.0, t.line),
    );
    painter.line_segment(
        [
            pos2(mid.right(), body.top()),
            pos2(mid.right(), body.bottom()),
        ],
        Stroke::new(1.0, t.line),
    );
    // the column titles stand in the header; a focus ring marks the view
    if focused {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(250));
    }

    match ask {
        Some(Ask::Command(id)) => {
            if index != app.active {
                app.activate(index);
            }
            app.pending_commands.push(id);
        }
        Some(Ask::Revert(hi)) => revert(app, index, &d, hi),
        Some(Ask::Push(hi)) => push_hunk(app, index, &d, hi),
        Some(Ask::Edit(line)) => {
            close(app, index);
            let tab = &mut app.tabs[di];
            let pos = tab
                .doc
                .line_start(line.min(tab.doc.len_lines().saturating_sub(1)));
            tab.doc.set_caret(pos, false);
            tab.view.reveal_caret = true;
            tab.view.desired_col = None;
            tab.view.focus = true;
        }
        None => {}
    }
}

/// A line's text in its syntax colours.
pub(crate) fn line_job(
    text: &str,
    runs: Option<&[crate::syntax::Run]>,
    font: &FontId,
    fg: Color32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let byte = |c: usize| chars.get(c).map(|(b, _)| *b).unwrap_or(text.len());
    let fmt = |color: Color32, italic: bool| egui::TextFormat {
        font_id: font.clone(),
        color,
        italics: italic,
        ..Default::default()
    };
    let mut at = 0;
    for r in runs.unwrap_or(&[]) {
        if r.start < at || r.start >= chars.len() {
            continue;
        }
        if r.start > at {
            job.append(&text[byte(at)..byte(r.start)], 0.0, fmt(fg, false));
        }
        let end = r.end.min(chars.len());
        job.append(
            &text[byte(r.start)..byte(end)],
            0.0,
            fmt(r.paint.color, r.paint.italic),
        );
        at = end;
    }
    if at < chars.len() || job.sections.is_empty() {
        job.append(&text[byte(at)..], 0.0, fmt(fg, false));
    }
    // tabs as four spaces wide
    job.wrap.max_width = f32::INFINITY;
    job
}

/// Copies hunk `hi` from the other text into the document (one undo step).
fn revert(app: &mut App, index: usize, d: &Diff, hi: usize) {
    let Some(h) = d.hunks.get(hi) else {
        return;
    };
    let tab_id = app.tabs[index].id;
    let di = crate::views::document_index(app, index);
    let Some(c) = app.compares.get(&tab_id) else {
        return;
    };
    let other = c.other.clone();
    let doc = &mut app.tabs[di].doc;
    let right = doc.text();
    let Some((start, end, text)) = revert_edit(&other, &right, h, doc.eol.as_str()) else {
        return;
    };
    doc.begin_undo_group();
    doc.replace_range(start, end, &text);
    doc.end_undo_group();
}

/// Copies hunk `hi` from the document into the other text: an edit of the
/// other document (one undo step). A file that is not open is opened for it,
/// behind the comparison.
fn push_hunk(app: &mut App, index: usize, d: &Diff, hi: usize) {
    let Some(h) = d.hunks.get(hi) else {
        return;
    };
    let tab_id = app.tabs[index].id;
    let Some(c) = app.compares.get(&tab_id) else {
        return;
    };
    let other = match c.source.clone() {
        Source::Document(id) => id,
        Source::File(path) => {
            let focus = app.tabs[app.active.min(app.tabs.len() - 1)].id;
            app.open_path(&path);
            let opened = app.tab().id;
            if let Some(i) = app.tabs.iter().position(|t| t.id == focus) {
                app.activate(i);
            }
            // it could not be opened
            if opened == tab_id || opened == focus {
                return;
            }
            opened
        }
        _ => return,
    };
    let Some(oi) = app.tabs.iter().position(|t| t.id == other) else {
        return;
    };
    let oi = crate::views::document_index(app, oi);
    // open with changes the comparison does not show: those are followed
    // first, and the change is copied with another click
    let c = app.compares.get_mut(&tab_id).expect("compared");
    let followed = c.source == Source::Document(other);
    c.source = Source::Document(other);
    let now = app.tabs[oi].doc.text();
    if !followed && lines(&now) != lines(&c.other) {
        return;
    }
    let index = app.tabs.iter().position(|t| t.id == tab_id);
    let Some(index) = index else {
        return;
    };
    let di = crate::views::document_index(app, index);
    let text = app.tabs[di].doc.text();
    let back = Hunk {
        rows: h.rows.clone(),
        left: h.right.clone(),
        right: h.left.clone(),
    };
    let doc = &mut app.tabs[oi].doc;
    if let Some((start, end, text)) = revert_edit(&text, &now, &back, doc.eol.as_str()) {
        doc.begin_undo_group();
        doc.replace_range(start, end, &text);
        doc.end_undo_group();
    }
}

/// Lines with their line endings; one empty line for an empty text.
fn segments(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return vec![""];
    }
    text.split_inclusive('\n').collect()
}

fn ending(seg: &str) -> &str {
    if seg.ends_with("\r\n") {
        "\r\n"
    } else if seg.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}

/// The edit that turns hunk `h` of `right` into what `left` has there:
/// chars `start..end` of `right` and the text to put there, with `eol`
/// line endings.
fn revert_edit(left: &str, right: &str, h: &Hunk, eol: &str) -> Option<(usize, usize, String)> {
    let r = segments(right);
    let l = segments(left);
    if h.right.end > r.len() || h.left.end > l.len() {
        return None;
    }
    let chars = |segs: &[&str]| segs.iter().map(|s| s.chars().count()).sum::<usize>();
    let mut start = chars(&r[..h.right.start]);
    let end = chars(&r[..h.right.end]);
    let mut text = String::new();
    for seg in &l[h.left.clone()] {
        let e = ending(seg);
        text.push_str(&seg[..seg.len() - e.len()]);
        if !e.is_empty() {
            text.push_str(eol);
        }
    }
    let more_after = h.right.end < r.len();
    if !text.is_empty() {
        if more_after && !text.ends_with('\n') {
            text.push_str(eol);
        }
        // added after a last line that has no line ending
        if h.right.start == r.len() || (h.right.is_empty() && !more_after) {
            if let Some(prev) = h.right.start.checked_sub(1).map(|i| r[i]) {
                if ending(prev).is_empty() && !prev.is_empty() {
                    text.insert_str(0, eol);
                }
            }
        }
    } else if !more_after && h.right.start > 0 {
        // the last lines go: so does the line ending before them, when
        // the other text ends without one
        let left_ends_bare = h
            .left
            .start
            .checked_sub(1)
            .is_some_and(|i| ending(l[i]).is_empty());
        if left_ends_bare {
            start -= ending(r[h.right.start - 1]).chars().count();
        }
    }
    Some((start, end, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(d: &Diff) -> Vec<(Option<usize>, Option<usize>, Kind)> {
        d.rows.iter().map(|r| (r.left, r.right, r.kind)).collect()
    }

    #[test]
    fn lines_drop_the_final_line_ending() {
        assert_eq!(lines("a\nb\n"), ["a", "b"]);
        assert_eq!(lines("a\r\nb"), ["a", "b"]);
        assert_eq!(lines(""), [""]);
        assert_eq!(lines("\n"), [""]);
    }

    #[test]
    fn rows_align_both_sides() {
        let d = diff("a\nb\nc\nd\n", "a\nB\nc\nx\nd\n", Options::default());
        use Kind::*;
        assert_eq!(
            kinds(&d),
            [
                (Some(0), Some(0), Same),
                (Some(1), Some(1), Changed),
                (Some(2), Some(2), Same),
                (None, Some(3), Added),
                (Some(3), Some(4), Same),
            ]
        );
        assert_eq!(d.hunks.len(), 2);
        assert_eq!(d.hunks[0].rows, 1..2);
        assert_eq!(d.hunks[1].left, 3..3);
        assert_eq!(d.hunks[1].right, 3..4);
        assert_eq!((d.added, d.removed), (2, 1));
    }

    #[test]
    fn removed_and_more_removed_than_added() {
        let d = diff("a\nb\nc\nz\n", "a\nX\nz\n", Options::default());
        use Kind::*;
        assert_eq!(
            kinds(&d),
            [
                (Some(0), Some(0), Same),
                (Some(1), Some(1), Changed),
                (Some(2), None, Removed),
                (Some(3), Some(2), Same),
            ]
        );
        assert_eq!(d.hunks.len(), 1);
        assert_eq!(d.hunks[0].left, 1..3);
        assert_eq!(d.hunks[0].right, 1..2);
    }

    #[test]
    fn changed_words_are_marked() {
        let d = diff("let x = 1;\n", "let y = 1;\n", Options::default());
        assert_eq!(
            d.rows[0].left_marks,
            std::iter::once(4..5).collect::<Vec<_>>()
        );
        assert_eq!(
            d.rows[0].right_marks,
            std::iter::once(4..5).collect::<Vec<_>>()
        );
        let d = diff("foo(a, b)\n", "foo(a, b, c)\n", Options::default());
        assert!(d.rows[0].left_marks.is_empty());
        assert_eq!(
            d.rows[0].right_marks,
            std::iter::once(8..11).collect::<Vec<_>>()
        );
    }

    #[test]
    fn options_ignore_whitespace_and_case() {
        let ws = Options {
            ignore_whitespace: true,
            ..Default::default()
        };
        assert!(diff("a  b\n\tc\n", "a b\nc  \n", ws).hunks.is_empty());
        assert_eq!(diff("a  b\n", "a b\n", Options::default()).hunks.len(), 1);
        let case = Options {
            ignore_case: true,
            ..Default::default()
        };
        assert!(diff("Hello\n", "hELLO\n", case).hunks.is_empty());
    }

    #[test]
    fn line_endings_do_not_count() {
        assert!(diff("a\r\nb\r\n", "a\nb\n", Options::default())
            .hunks
            .is_empty());
    }

    #[test]
    fn stepping_wraps_around() {
        let h = |s| Hunk {
            rows: s..s + 1,
            left: 0..0,
            right: 0..0,
        };
        let hunks = [h(1), h(5), h(9)];
        assert_eq!(step(&hunks, None, true), Some(0));
        assert_eq!(step(&hunks, None, false), Some(2));
        assert_eq!(step(&hunks, Some(2), true), Some(0));
        assert_eq!(step(&hunks, Some(0), false), Some(2));
        assert_eq!(step(&[], Some(0), true), None);
    }

    fn reverted(left: &str, right: &str, hunk: usize) -> String {
        let d = diff(left, right, Options::default());
        let (a, b, text) = revert_edit(left, right, &d.hunks[hunk], "\n").unwrap();
        let chars: Vec<char> = right.chars().collect();
        let mut out: String = chars[..a].iter().collect();
        out.push_str(&text);
        out.extend(&chars[b..]);
        out
    }

    #[test]
    fn revert_copies_a_change_into_the_document() {
        // changed line
        assert_eq!(reverted("a\nb\nc\n", "a\nB\nc\n", 0), "a\nb\nc\n");
        // added line taken out
        assert_eq!(reverted("a\nc\n", "a\nb\nc\n", 0), "a\nc\n");
        // removed line put back
        assert_eq!(reverted("a\nb\nc\n", "a\nc\n", 0), "a\nb\nc\n");
        // at the end, without a final line ending
        assert_eq!(reverted("a\nb", "a", 0), "a\nb");
        assert_eq!(reverted("a", "a\nb", 0), "a");
        // the second of two changes only
        assert_eq!(reverted("1\n2\n3\n4\n", "1\nX\n3\nY\n", 1), "1\nX\n3\n4\n");
    }
}
