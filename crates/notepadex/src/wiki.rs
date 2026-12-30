//! Beyond Notepad++: `[[wiki links]]` between notes and their backlinks,
//! as in Obsidian, Logseq and Foam.
//!
//! In a Markdown or text document, `[[Name]]` links to the note `Name.md`
//! (or any file named `Name` with a note extension, or a file named exactly
//! `Name` when it has an extension of its own, such as `[[diagram.png]]`)
//! anywhere in the Folder as Workspace folders or among the open documents.
//! `[[folder/Name]]` picks one of several notes of the same name,
//! `[[Name#Heading]]` goes to a heading and `[[Name|text]]` shows other
//! text. When several files match, the one in the linking note's folder
//! wins, then the one with the shortest path.
//!
//! Links written the Markdown way, `[text](folder/Name.md)`, count too: they
//! go from the linking note's folder. Neither kind counts inside code.
//!
//! A double-click on a link (or a Ctrl+click when multi-editing is off, or
//! Notes: Follow Link at Caret) opens the note, and creates it next to the
//! linking note when there is none yet. View > Backlinks lists the notes
//! that link to the current document, with the line of each link, and the
//! links going out of it.
//!
//! The desktop app reads the notes of the workspace folders in the
//! background; the open documents are read as they are typed, so a link
//! shows up in the backlinks before it is saved. The web app reads the
//! notes of the folder opened in it a few at a time; without one it links
//! between its open documents.

use crate::app::App;
use crate::note_meta::NoteMeta;
use egui::{vec2, Sense, Ui};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const CMD_BACKLINKS: i32 = 904_600;
pub const CMD_FOLLOW_LINK: i32 = 904_601;
/// View > Tags (crate::notes_graph).
pub const CMD_TAGS: i32 = 904_603;

pub const TITLE: &str = "Backlinks";

/// The extensions of notes: the files whose links are read, and the
/// extension a link may leave out.
pub(crate) const NOTE_EXTS: &[&str] = &[
    "md", "markdown", "mdown", "mkd", "mkdn", "mdx", "txt", "org", "wiki",
];
/// Notes larger than this are not read for links.
const MAX_NOTE_BYTES: u64 = 2 * 1024 * 1024;
/// The workspace's notes are read again after this long while the panel
/// is open.
const RESCAN_SECONDS: f64 = 10.0;
/// The most characters of a line shown in the panel.
const SNIPPET_CHARS: usize = 120;

pub fn handles(id: i32) -> bool {
    matches!(id, CMD_BACKLINKS | CMD_FOLLOW_LINK | CMD_TAGS) || crate::notes_graph::handles(id)
}

pub fn palette_entries() -> Vec<(String, i32)> {
    let mut out = vec![
        (format!("View: {TITLE}"), CMD_BACKLINKS),
        ("Notes: Follow Link at Caret".to_string(), CMD_FOLLOW_LINK),
        (
            format!("View: {}", crate::notes_graph::TAGS_TITLE),
            CMD_TAGS,
        ),
    ];
    out.extend(crate::notes_graph::palette_entries());
    out
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_BACKLINKS => app.panels.toggle(crate::panels::Panel::Backlinks),
        CMD_TAGS => app.panels.toggle(crate::panels::Panel::Tags),
        CMD_FOLLOW_LINK => {
            let tab = app.tab();
            let pos = tab.doc.sel.caret;
            if link_at(&tab.doc, pos).is_some() {
                follow_at(app, ctx, pos);
            } else {
                app.notify(ctx, "There is no [[link]] at the caret");
            }
        }
        _ => crate::notes_graph::run(app, ctx, id),
    }
}

// ----- parsing ---------------------------------------------------------------

/// A `[[link]]` in a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikiLink {
    /// Where `[[` starts and `]]` ends, in chars of the line.
    pub start: usize,
    pub end: usize,
    /// Where the note's name is as it is written, in chars of the line.
    pub name: std::ops::Range<usize>,
    /// The note: `Name` of `[[Name#Heading|text]]`.
    pub target: String,
    /// `Heading` of `[[Name#Heading]]`.
    pub heading: Option<String>,
}

/// The `[[links]]` of a line. A link stays on its line, and `[[]]` or a
/// link to only a heading of the same note (`[[#Heading]]`) is no link.
pub fn parse_line(chars: &[char]) -> Vec<WikiLink> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < chars.len() {
        if chars[i] == '[' && chars[i + 1] == '[' {
            // `[[[x]]`: the link starts at the last `[[`
            let mut s = i;
            while s + 2 < chars.len() && chars[s + 2] == '[' {
                s += 1;
            }
            let inner = s + 2;
            let mut j = inner;
            let mut close = None;
            while j + 1 < chars.len() {
                if chars[j] == ']' && chars[j + 1] == ']' {
                    close = Some(j);
                    break;
                }
                if chars[j] == '[' && chars[j + 1] == '[' {
                    break;
                }
                j += 1;
            }
            if let Some(c) = close {
                let body: String = chars[inner..c].iter().collect();
                let link = match body.split_once('|') {
                    // (in a table the `|` is written `\|`)
                    Some((l, _)) => l.strip_suffix('\\').unwrap_or(l),
                    None => &body,
                };
                let (name, heading) = match link.split_once('#') {
                    Some((n, h)) => (n, Some(h.trim().to_string()).filter(|h| !h.is_empty())),
                    None => (link, None),
                };
                let at = inner + name.chars().take_while(|c| c.is_whitespace()).count();
                let name = name.trim();
                if !name.is_empty() {
                    out.push(WikiLink {
                        start: s,
                        end: c + 2,
                        name: at..at + name.chars().count(),
                        target: name.to_string(),
                        heading,
                    });
                }
                i = c + 2;
                continue;
            }
            i = j.max(i + 1);
            continue;
        }
        i += 1;
    }
    out
}

/// The link at char `pos` of `doc`.
pub fn link_at(doc: &nex_core::Document, pos: usize) -> Option<WikiLink> {
    let line = doc.line_of(pos);
    let col = pos - doc.line_start(line);
    let chars: Vec<char> = doc.line_text(line).chars().collect();
    parse_line(&chars)
        .into_iter()
        .find(|l| l.start <= col && col < l.end)
}

/// A link of a note: where it is and the line it is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ref {
    pub line: usize,
    /// The char column of `[[`.
    pub col: usize,
    pub target: String,
    pub heading: Option<String>,
    /// The line, trimmed and cut short.
    pub snippet: String,
    /// A Markdown link, `[text](folder/Name.md)`: `target` is a path from
    /// the note's folder rather than a name.
    pub path: bool,
}

/// Whether a text can have links: most files have none, and are not gone
/// through line by line.
fn may_link(text: &str) -> bool {
    text.contains("[[") || text.contains("](")
}

/// The links of a note's text, those in code left out.
pub fn refs(text: &str) -> Vec<Ref> {
    let mut out = Vec::new();
    if may_link(text) {
        each_line(text, |line, _, raw| {
            for (l, path) in links_of(raw) {
                out.push(Ref {
                    line,
                    col: l.start,
                    target: l.target,
                    heading: l.heading,
                    snippet: snippet(raw),
                    path,
                });
            }
        });
    }
    out
}

/// The lines of a note that are not in a code block: their number, the byte
/// they start at, and their text.
pub(crate) fn each_line(text: &str, mut f: impl FnMut(usize, usize, &str)) {
    let mut fence: Option<(char, usize)> = None;
    let mut next = 0;
    for (line, whole) in text.split_inclusive('\n').enumerate() {
        let at = next;
        next += whole.len();
        let raw = whole.strip_suffix('\n').unwrap_or(whole);
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let t = raw.trim_start();
        let mark = t.chars().next().filter(|c| matches!(c, '`' | '~'));
        let run = mark.map_or(0, |m| t.chars().take_while(|c| *c == m).count());
        if let Some((open, len)) = fence {
            if mark == Some(open) && run >= len && t[run..].trim().is_empty() {
                fence = None;
            }
            continue;
        }
        // (```code``` on one line opens nothing)
        if let Some(m) = mark.filter(|m| run >= 3 && !(*m == '`' && t[run..].contains('`'))) {
            fence = Some((m, run));
            continue;
        }
        f(line, at, raw);
    }
}

/// The links of a line in their order, and whether each is a Markdown link.
pub(crate) fn links_of(raw: &str) -> Vec<(WikiLink, bool)> {
    if !may_link(raw) {
        return Vec::new();
    }
    let mut chars: Vec<char> = raw.chars().collect();
    blank_code(&mut chars);
    let wiki = parse_line(&chars).into_iter().map(|l| (l, false));
    let mut found: Vec<(WikiLink, bool)> = wiki.collect();
    found.extend(parse_paths(&chars).into_iter().map(|l| (l, true)));
    found.sort_by_key(|(l, _)| l.start);
    found
}

/// Spaces in place of the `code` of a line.
fn blank_code(chars: &mut [char]) {
    let run_at = |chars: &[char], i: usize| chars[i..].iter().take_while(|c| **c == '`').count();
    let mut i = 0;
    while i < chars.len() {
        let open = run_at(chars, i);
        if open == 0 {
            i += 1;
            continue;
        }
        let mut j = i + open;
        let close = loop {
            if j >= chars.len() {
                break None;
            }
            match run_at(chars, j) {
                0 => j += 1,
                n if n == open => break Some(j + n),
                n => j += n,
            }
        };
        i = match close {
            Some(end) => {
                chars[i..end].fill(' ');
                end
            }
            None => i + open,
        };
    }
}

/// The Markdown links of a line that go to a file: `[text](dir/a.md)`,
/// `![](picture.png)`, `[text](<a b.md#Heading> "title")`. Addresses
/// (`https:`, `mailto:`) and links within the note (`#heading`) are none.
fn parse_paths(chars: &[char]) -> Vec<WikiLink> {
    let mut out = Vec::new();
    let mut from = 0;
    let mut i = 0;
    while i + 1 < chars.len() {
        if chars[i] != ']' || chars[i + 1] != '(' {
            i += 1;
            continue;
        }
        // the `[` that goes with it: the text can have brackets of its own
        let mut depth = 0;
        let start = (from..=i).rev().find(|&k| {
            match chars[k] {
                ']' => depth += 1,
                '[' => depth -= 1,
                _ => {}
            }
            depth == 0
        });
        let mut j = i + 2;
        let angle = chars.get(j) == Some(&'<');
        if angle {
            j += 1;
        }
        let begin = j;
        let mut parens = 0;
        while j < chars.len() {
            match chars[j] {
                '>' if angle => break,
                _ if angle => {}
                '(' => parens += 1,
                ')' if parens == 0 => break,
                ')' => parens -= 1,
                ' ' | '\t' => break,
                _ => {}
            }
            j += 1;
        }
        let dest: String = chars[begin..j].iter().collect();
        let end = (j..chars.len()).find(|&k| chars[k] == ')');
        let (Some(start), Some(end)) = (start, end) else {
            i += 2;
            continue;
        };
        i = end + 1;
        from = i;
        let scheme = dest.split_once(':').is_some_and(|(s, _)| {
            s.len() > 1
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        });
        if scheme || dest.starts_with("//") {
            continue;
        }
        let (path, heading) = match dest.split_once('#') {
            Some((p, h)) => (p, Some(h)),
            None => (dest.as_str(), None),
        };
        let decode = |s: &str| crate::md_images::percent_decode(s).trim().to_string();
        let target = decode(path);
        if !target.is_empty() {
            out.push(WikiLink {
                start,
                end: end + 1,
                name: begin..begin + path.chars().count(),
                target,
                heading: heading.map(decode).filter(|h| !h.is_empty()),
            });
        }
    }
    out
}

fn snippet(line: &str) -> String {
    let t = line.trim();
    if t.chars().count() > SNIPPET_CHARS {
        let cut: String = t.chars().take(SNIPPET_CHARS).collect();
        format!("{cut}…")
    } else {
        t.to_string()
    }
}

// ----- resolving -------------------------------------------------------------

pub(crate) fn ext_of(name: &str) -> Option<String> {
    let file = name.rsplit('/').next().unwrap_or(name);
    file.rsplit_once('.')
        .filter(|(stem, ext)| !stem.is_empty() && !ext.is_empty() && !ext.contains(' '))
        .map(|(_, e)| e.to_ascii_lowercase())
}

/// Whether `path` is a note: its links are read.
pub fn is_note_path(path: &Path) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| NOTE_EXTS.contains(&e.as_str()))
}

/// A link's name as the keys of [`Resolver`] spell it: lower case, `/`
/// between folders, no `./` in front.
pub(crate) fn normalize(name: &str) -> String {
    let n = name.trim().replace('\\', "/").to_lowercase();
    let n = n.trim_start_matches("./").trim_start_matches('/');
    n.to_string()
}

/// The keys a file answers to: its path from the workspace and every
/// tail of it ("notes/a/b.md", "a/b.md", "b.md"), and the same without the
/// extension for notes.
fn keys(rel: &str) -> Vec<String> {
    let rel = normalize(rel);
    let mut out = Vec::new();
    let mut tail = rel.as_str();
    loop {
        out.push(tail.to_string());
        if let Some(e) = ext_of(tail).filter(|e| NOTE_EXTS.contains(&e.as_str())) {
            out.push(tail[..tail.len() - e.len() - 1].to_string());
        }
        match tail.find('/') {
            Some(i) => tail = &tail[i + 1..],
            None => break,
        }
    }
    out
}

/// A file a link can go to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub path: PathBuf,
    /// Its path from the workspace folder ("notes/a.md"), or its name.
    pub rel: String,
}

/// Finds the file of a link among the workspace's files and the open
/// documents.
#[derive(Debug, Default)]
pub struct Resolver {
    pub targets: Vec<Target>,
    paths: HashMap<PathBuf, usize>,
    by_key: HashMap<String, Vec<usize>>,
}

impl Resolver {
    pub fn new(targets: Vec<Target>) -> Self {
        let mut r = Resolver::default();
        for t in targets {
            r.add(t);
        }
        r
    }

    pub fn add(&mut self, t: Target) {
        if self.paths.contains_key(&t.path) {
            return;
        }
        let i = self.targets.len();
        self.paths.insert(t.path.clone(), i);
        for k in keys(&t.rel) {
            let list = self.by_key.entry(k).or_default();
            if !list.contains(&i) {
                list.push(i);
            }
        }
        self.targets.push(t);
    }

    pub(crate) fn has(&self, path: &Path) -> bool {
        self.paths.contains_key(path)
    }

    /// The file the link `r` of the note at `from` goes to.
    pub fn resolve_ref(&self, r: &Ref, from: Option<&Path>) -> Option<&Target> {
        if r.path {
            self.resolve_path(&r.target, from)
        } else {
            self.resolve(&r.target, from)
        }
    }

    /// The file the Markdown link to `target` goes to from the note at
    /// `from`.
    pub(crate) fn resolve_path(&self, target: &str, from: Option<&Path>) -> Option<&Target> {
        if let Some(dir) = from.and_then(Path::parent) {
            let path = join(dir, target);
            if let Some(&i) = self.paths.get(&path) {
                return Some(&self.targets[i]);
            }
        }
        // as Obsidian does: from the workspace's folder, or by its name
        let name = target.replace('\\', "/");
        self.resolve(name.trim_start_matches("../"), from)
    }

    /// The file `name` links to from the note at `from`.
    pub fn resolve(&self, name: &str, from: Option<&Path>) -> Option<&Target> {
        let list = self.by_key.get(&normalize(name))?;
        let dir = from.and_then(Path::parent);
        list.iter().map(|&i| &self.targets[i]).min_by(|a, b| {
            let near = |t: &Target| dir.is_some_and(|d| t.path.parent() == Some(d));
            near(b)
                .cmp(&near(a))
                .then(a.rel.len().cmp(&b.rel.len()))
                .then(a.rel.cmp(&b.rel))
        })
    }
}

/// `rel` from the folder `dir`, its `.` and `..` followed.
pub(crate) fn join(dir: &Path, rel: &str) -> PathBuf {
    let mut out = dir.to_path_buf();
    for part in rel.replace('\\', "/").split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            p => out.push(p),
        }
    }
    out
}

// ----- the index ---------------------------------------------------------------

/// What the file system says of a note.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stat {
    pub size: Option<u64>,
    /// Local seconds since 1970.
    pub modified: Option<i64>,
    pub created: Option<i64>,
}

impl Stat {
    /// (Browsers do not tell when a file was made.)
    #[cfg(target_arch = "wasm32")]
    fn of_file(m: &nex_core::fs::Meta) -> Stat {
        let modified = m.modified.and_then(|t| {
            let t = t.duration_since(std::time::UNIX_EPOCH).ok()?;
            let zone = js_sys::Date::new(&(t.as_millis() as f64).into()).get_timezone_offset();
            Some(t.as_secs() as i64 - (zone * 60.0) as i64)
        });
        Stat {
            size: Some(m.len),
            modified,
            created: modified,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn of(m: &std::fs::Metadata, utc_offset: i64) -> Stat {
        let secs = |t: std::io::Result<std::time::SystemTime>| {
            let t = t.ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
            Some(t.as_secs() as i64 + utc_offset)
        };
        let modified = secs(m.modified());
        Stat {
            size: Some(m.len()),
            modified,
            // not every file system keeps when a file was made
            created: secs(m.created()).or(modified),
        }
    }
}

/// A note and its links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub path: PathBuf,
    pub rel: String,
    pub refs: Arc<Vec<Ref>>,
    /// Its tags and front matter (crate::note_meta).
    pub meta: Arc<NoteMeta>,
    pub stat: Stat,
}

/// The workspace's files, and the links of its notes, as on disk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Index {
    pub roots: Vec<PathBuf>,
    /// `roots` as the paths of tabs have them ([`tab_path`]).
    pub real_roots: Vec<PathBuf>,
    pub files: Vec<Target>,
    pub notes: Vec<Note>,
}

/// The path a tab opened at `path` gets (`App::open_path`): links are
/// followed. Folders keep the path
/// they were opened with, which may be another one for the same place.
pub(crate) fn tab_path(path: &Path) -> PathBuf {
    // a remote folder is no folder here
    if nex_core::ssh::locate(path).is_some() {
        return path.to_path_buf();
    }
    let real = nex_core::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    nex_core::wsl::normalize(&real)
}

/// The files of `roots`, under the paths their tabs have.
pub(crate) fn files_of(
    roots: &[PathBuf],
    real_roots: &[PathBuf],
) -> Vec<crate::palette::FileEntry> {
    let mut files = crate::file_finder::list_files(roots);
    for f in &mut files {
        let real = roots
            .iter()
            .zip(real_roots)
            .find_map(|(root, real)| Some(real.join(f.path.strip_prefix(root).ok()?)));
        if let Some(real) = real {
            f.path = real;
        }
    }
    files
}

/// Reads the files of `roots` and the links of their notes. The files have
/// the paths their tabs have, so that an open note is not taken for another.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn scan(roots: &[PathBuf]) -> Index {
    let real_roots: Vec<PathBuf> = roots.iter().map(|r| tab_path(r)).collect();
    let files = files_of(roots, &real_roots);
    let mut notes = Vec::new();
    #[cfg(not(target_arch = "wasm32"))]
    let utc_offset = crate::platform::utc_offset_secs();
    for f in &files {
        if !is_note_path(&f.path) {
            continue;
        }
        let Ok(m) = std::fs::metadata(&f.path) else {
            continue;
        };
        if m.len() > MAX_NOTE_BYTES {
            continue;
        }
        #[cfg(not(target_arch = "wasm32"))]
        let stat = Stat::of(&m, utc_offset);
        #[cfg(target_arch = "wasm32")]
        let stat = Stat::default();
        let Ok(bytes) = std::fs::read(&f.path) else {
            continue;
        };
        notes.push(note_of(f.path.clone(), f.rel.clone(), &bytes, stat));
    }
    Index {
        roots: roots.to_vec(),
        real_roots,
        files: targets(files),
        notes,
    }
}

fn targets(files: Vec<crate::palette::FileEntry>) -> Vec<Target> {
    files
        .into_iter()
        .map(|f| Target {
            path: f.path,
            rel: f.rel,
        })
        .collect()
}

/// The links, tags and properties of the note `bytes`.
fn note_of(path: PathBuf, rel: String, bytes: &[u8], stat: Stat) -> Note {
    let text = String::from_utf8_lossy(bytes);
    let refs = refs(&text);
    Note {
        path,
        rel,
        refs: Arc::new(refs),
        meta: Arc::new(crate::note_meta::parse(&text)),
        stat,
    }
}

/// A link to the current document, for the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backlink {
    pub path: PathBuf,
    pub rel: String,
    pub refs: Vec<Ref>,
}

/// A link going out of the current document, for the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    pub r: Ref,
    /// The file it goes to; none yet when it would be created.
    pub to: Option<Target>,
}

/// What the panel shows, made again when a document or the index changes.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    pub name: String,
    pub backlinks: Vec<Backlink>,
    pub outgoing: Vec<Outgoing>,
}

/// The active tab, the open notes' (tab, revision) and the index
/// generation the panel was made from.
type ShownFor = (u64, Vec<(u64, u64)>, usize);

/// An open document's revision, links, and tags and properties.
type TabNote = (u64, Arc<Vec<Ref>>, Arc<NoteMeta>);

/// An open note the vault was made from: its path, links and tags.
type TabSource = (PathBuf, Arc<Vec<Ref>>, Arc<NoteMeta>);

/// A note the vault is made from: its path, rel, links, and tags and
/// properties.
pub type Source = (PathBuf, String, Arc<Vec<Ref>>, Arc<NoteMeta>);

/// The web app's reading of the workspace's notes.
#[cfg(target_arch = "wasm32")]
#[derive(Default)]
struct WebNotes {
    /// Path -> size and time, and the note.
    read: HashMap<PathBuf, (Option<nex_core::fs::Meta>, Note)>,
    /// The folders whose notes are being read.
    reading: Option<Vec<PathBuf>>,
}

#[derive(Default)]
pub struct Wiki {
    index: Arc<Index>,
    asked_at: Option<f64>,
    #[cfg(not(target_arch = "wasm32"))]
    pending: Option<(Vec<PathBuf>, std::sync::mpsc::Receiver<Index>)>,
    /// The notes read (web app), with the size and time they had.
    #[cfg(target_arch = "wasm32")]
    web: WebNotes,
    /// The links and tags of the open documents: tab id -> (revision,
    /// links, tags and properties).
    tab_refs: HashMap<u64, TabNote>,
    /// What [`Shown`] was made from.
    shown_for: Option<ShownFor>,
    index_generation: usize,
    pub shown: Shown,
    /// Every note and the links between them, for the graph and the Tags
    /// panel, and what it was made from.
    vault: Arc<Vault>,
    vault_for: Option<(Vec<(u64, u64)>, usize)>,
    /// The files links go to, and the index generation and the open
    /// documents it was made from.
    resolver: Arc<Resolver>,
    resolver_for: Option<(usize, Vec<PathBuf>)>,
    /// The links and tags of the open notes the vault was made from.
    vault_open: Vec<TabSource>,
    /// View > Graph View.
    pub graph: crate::notes_graph::GraphState,
    /// View > Tags.
    pub tags: crate::notes_graph::TagsState,
}

/// The name a document goes by in a link: its file name without a note
/// extension.
fn note_name(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if is_note_path(path) {
        path.file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or(name)
    } else {
        name
    }
}

/// Whether tab `i` shows its `[[links]]`: Markdown and text notes.
fn tab_is_note(app: &App, i: usize) -> bool {
    is_note_path(app.tabs[i].kind_path()) || crate::markdown::is_markdown(app, i)
}

/// The open documents' rel: from the workspace folder when inside it,
/// else the file name.
pub(crate) fn rel_of(app: &App, path: &Path) -> String {
    let roots = &app.panels.folders;
    let index = &app.wiki.index;
    for (i, root) in roots.iter().enumerate() {
        let real = index.real_roots.get(i).filter(|_| index.roots == *roots);
        let inside = path
            .strip_prefix(root)
            .ok()
            .or_else(|| path.strip_prefix(real?).ok());
        if let Some(r) = inside {
            let r = r.to_string_lossy().replace('\\', "/");
            if roots.len() > 1 {
                let name = root
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                return format!("{name}/{r}");
            }
            return r;
        }
    }
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The resolver over the index and the open documents, made again when
/// the files changed.
pub(crate) fn resolver(app: &mut App) -> Arc<Resolver> {
    let open: Vec<PathBuf> = app.tabs.iter().filter_map(|t| t.doc.path.clone()).collect();
    let key = (app.wiki.index_generation, open);
    if app.wiki.resolver_for.as_ref() != Some(&key) {
        let mut r = Resolver::new(app.wiki.index.files.clone());
        for p in &key.1 {
            r.add(Target {
                path: p.clone(),
                rel: rel_of(app, p),
            });
        }
        app.wiki.resolver = Arc::new(r);
        app.wiki.resolver_for = Some(key);
    }
    app.wiki.resolver.clone()
}

/// Once a frame: marks the notes' links in the editor, follows a link
/// that was clicked, and keeps the index and the panel up to date.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if app.tabs.is_empty() {
        return;
    }
    for i in 0..app.tabs.len() {
        let on = tab_is_note(app, i);
        app.tabs[i].view.wiki_links = on;
    }
    let index = app.active.min(app.tabs.len() - 1);
    // a link double-clicked, or Ctrl+clicked (Go to Definition)
    let clicked = app.tabs[index].view.wiki_clicked.take();
    let defn =
        app.tabs[index].view.lsp.definition_at.filter(|&p| {
            app.tabs[index].view.wiki_links && link_at(&app.tabs[index].doc, p).is_some()
        });
    if defn.is_some() {
        app.tabs[index].view.lsp.definition_at = None;
    }
    if let Some(pos) = clicked.or(defn) {
        follow_at(app, ctx, pos);
    }
    crate::notes_graph::frame(app, ctx);
    if app.tabs.is_empty() {
        return;
    }
    if app.panels.is_open(crate::panels::Panel::Backlinks) {
        refresh_index(app, ctx);
        refresh_shown(app);
    }
    if app.panels.is_open(crate::panels::Panel::Graph)
        || app.panels.is_open(crate::panels::Panel::Tags)
        || app.panels.is_open(crate::panels::Panel::Properties)
        || crate::note_query::ui::wanted(app)
    {
        refresh_index(app, ctx);
        refresh_vault(app);
    }
}

/// Whether the notes of the workspace are being read.
pub(crate) fn reading(app: &App) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    let now = app.wiki.pending.is_some();
    #[cfg(target_arch = "wasm32")]
    let now = app.wiki.web.reading.is_some() || nex_core::fs::scanning();
    now || app.wiki.index.roots != app.panels.folders
}

fn refresh_index(app: &mut App, ctx: &egui::Context) {
    let roots = app.panels.folders.clone();
    #[cfg(not(target_arch = "wasm32"))]
    {
        let now = ctx.input(|i| i.time);
        if let Some((for_roots, rx)) = &app.wiki.pending {
            match rx.try_recv() {
                Ok(index) => {
                    let ok = *for_roots == roots;
                    app.wiki.pending = None;
                    if ok {
                        set_index(app, index);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    if *for_roots == roots {
                        return;
                    }
                    app.wiki.pending = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => app.wiki.pending = None,
            }
        }
        if roots.is_empty() {
            if !app.wiki.index.roots.is_empty() {
                set_index(app, Index::default());
            }
            return;
        }
        let stale = app.wiki.index.roots != roots
            || app
                .wiki
                .asked_at
                .is_none_or(|t| now - t > RESCAN_SECONDS || now < t);
        if !stale {
            return;
        }
        app.wiki.asked_at = Some(now);
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        let list = roots.clone();
        std::thread::spawn(move || {
            let _ = tx.send(scan(&list));
            ctx.request_repaint();
        });
        app.wiki.pending = Some((roots, rx));
    }
    #[cfg(target_arch = "wasm32")]
    {
        refresh_in_browser(app, ctx, roots);
    }
}

/// The web app's look at the notes: only those that changed are read, a
/// few at a time.
#[cfg(target_arch = "wasm32")]
fn refresh_in_browser(app: &mut App, ctx: &egui::Context, roots: Vec<PathBuf>) {
    use nex_core::fs;
    if app.wiki.web.reading.as_ref() == Some(&roots) {
        return;
    }
    if roots.is_empty() {
        if !app.wiki.index.roots.is_empty() {
            app.wiki.web.read.clear();
            set_index(app, Index::default());
        }
        return;
    }
    let now = ctx.input(|i| i.time);
    // a big folder is looked at less often
    let every = RESCAN_SECONDS.max(app.wiki.index.notes.len() as f64 / 200.0);
    let stale = app.wiki.index.roots != roots
        || app.wiki.asked_at.is_none_or(|t| now - t > every || now < t);
    // (the page wakes us when the folders are listed)
    if !stale || fs::scanning() || roots.iter().any(|r| crate::platform::web_fs::locked(r)) {
        return;
    }
    app.wiki.asked_at = Some(now);
    let files = crate::file_finder::list_files(&roots);
    let mut old = std::mem::take(&mut app.wiki.web.read);
    let mut rels = HashMap::new();
    for f in files.iter().filter(|f| is_note_path(&f.path)) {
        let meta = fs::metadata(&f.path).ok();
        if meta.is_some_and(|m| m.len > MAX_NOTE_BYTES) {
            continue;
        }
        match old.remove(&f.path) {
            Some((m, note)) if m.is_some() && m == meta && note.rel == f.rel => {
                app.wiki.web.read.insert(f.path.clone(), (m, note));
            }
            _ => {
                rels.insert(f.path.clone(), f.rel.clone());
            }
        }
    }
    let files = targets(files);
    if rels.is_empty() && old.is_empty() && app.wiki.index.files == files {
        return;
    }
    app.wiki.web.reading = Some(roots.clone());
    let paths = rels.keys().cloned().collect();
    crate::platform::web_fs::for_each_file(
        paths,
        move |app, path, bytes| {
            if let (Ok(bytes), Some(rel)) = (bytes, rels.remove(path)) {
                if bytes.len() as u64 <= MAX_NOTE_BYTES {
                    let meta = fs::metadata(path).ok();
                    let stat = meta.as_ref().map(Stat::of_file).unwrap_or_default();
                    let note = note_of(path.to_path_buf(), rel, &bytes, stat);
                    app.wiki.web.read.insert(path.to_path_buf(), (meta, note));
                }
            }
        },
        move |app| {
            // (other folders were opened in the meantime)
            if app.wiki.web.reading.as_ref() != Some(&roots) {
                return;
            }
            app.wiki.web.reading = None;
            let mut notes: Vec<Note> = app.wiki.web.read.values().map(|(_, n)| n.clone()).collect();
            notes.sort_by(|a, b| a.rel.cmp(&b.rel));
            set_index(
                app,
                Index {
                    real_roots: roots.clone(),
                    roots,
                    files,
                    notes,
                },
            );
        },
    );
}

fn set_index(app: &mut App, index: Index) {
    // read again and nothing changed: what was made from it stays
    if *app.wiki.index == index {
        return;
    }
    app.wiki.index = Arc::new(index);
    app.wiki.index_generation += 1;
}

/// Asks for the workspace to be read again (a note was created or moved).
pub(crate) fn rescan_soon(app: &mut App) {
    app.wiki.asked_at = None;
}

/// A note was written to disk by the app: its tags and properties are
/// taken over at once, and the workspace is read again.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn note_written(app: &mut App, path: &Path, text: &str) {
    let mut index = (*app.wiki.index).clone();
    if let Some(n) = index.notes.iter_mut().find(|n| n.path == path) {
        n.meta = Arc::new(crate::note_meta::parse(text));
        n.refs = Arc::new(refs(text));
        set_index(app, index);
    }
    // a scan under way may have read the note as it was
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.wiki.pending = None;
    }
    rescan_soon(app);
}

/// The links of open tab `i`, read again when it changed.
fn tab_refs(app: &mut App, i: usize) -> Arc<Vec<Ref>> {
    tab_note(app, i).0
}

/// The links, tags and properties of open tab `i`, read again when it
/// changed.
fn tab_note(app: &mut App, i: usize) -> (Arc<Vec<Ref>>, Arc<NoteMeta>) {
    let (id, rev) = (app.tabs[i].id, app.tabs[i].doc.revision());
    if let Some((r, refs, meta)) = app.wiki.tab_refs.get(&id) {
        if *r == rev {
            return (refs.clone(), meta.clone());
        }
    }
    // (as of a file on the disk, a very long text is not read for links)
    let doc = &app.tabs[i].doc;
    let text = match doc.len_bytes() as u64 <= MAX_NOTE_BYTES {
        true => doc.text(),
        false => String::new(),
    };
    let refs = Arc::new(refs(&text));
    let meta = Arc::new(crate::note_meta::parse(&text));
    app.wiki
        .tab_refs
        .insert(id, (rev, refs.clone(), meta.clone()));
    (refs, meta)
}

/// The key that says whether what was made from the notes is still up to
/// date: the open notes' (tab, revision).
fn open_notes_key(app: &App) -> Vec<(u64, u64)> {
    (0..app.tabs.len())
        .filter(|&i| app.tabs[i].doc.path.is_some() && app.tabs[i].view.wiki_links)
        .map(|i| (app.tabs[i].id, app.tabs[i].doc.revision()))
        .collect()
}

// ----- the vault: every note, for the graph and the Tags panel ----------------

/// A note of the [`Vault`], or a file that a note links to.
#[derive(Debug, Clone)]
pub struct VaultNote {
    pub path: PathBuf,
    pub rel: String,
    /// Its name in a link.
    pub name: String,
    pub meta: Arc<NoteMeta>,
    /// Not a note (a picture, say): it has no links or tags of its own.
    pub attachment: bool,
    pub stat: Stat,
}

/// Every note of the workspace and the open documents, and the links
/// between them.
#[derive(Debug, Default)]
pub struct Vault {
    pub notes: Vec<VaultNote>,
    /// The links between notes: (from, to), each once, none to itself.
    pub links: Vec<(usize, usize)>,
    /// The links to notes that do not exist yet: (from, name), each once.
    pub missing: Vec<(usize, String)>,
    /// Counts up when the vault is made again.
    pub generation: u64,
}

impl Vault {
    pub fn find(&self, path: &Path) -> Option<usize> {
        self.notes.iter().position(|n| n.path == path)
    }
}

/// Makes the vault from the notes and their links.
pub fn build_vault(sources: Vec<Source>, resolver: &Resolver, generation: u64) -> Vault {
    let mut notes: Vec<VaultNote> = sources
        .iter()
        .map(|(path, rel, _, meta)| VaultNote {
            path: path.clone(),
            rel: rel.clone(),
            name: note_name(path),
            meta: meta.clone(),
            attachment: false,
            stat: Stat::default(),
        })
        .collect();
    let mut by_path: HashMap<PathBuf, usize> = notes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.path.clone(), i))
        .collect();
    let mut links = Vec::new();
    let mut missing: Vec<(usize, String)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (from, (path, _, refs, _)) in sources.iter().enumerate() {
        for r in refs.iter() {
            match resolver.resolve_ref(r, Some(path)) {
                Some(t) => {
                    let to = match by_path.get(&t.path) {
                        Some(&i) => i,
                        None => {
                            let i = notes.len();
                            notes.push(VaultNote {
                                path: t.path.clone(),
                                rel: t.rel.clone(),
                                name: note_name(&t.path),
                                meta: Arc::new(NoteMeta::default()),
                                attachment: !is_note_path(&t.path),
                                stat: Stat::default(),
                            });
                            by_path.insert(t.path.clone(), i);
                            i
                        }
                    };
                    if to != from && seen.insert((from, to)) {
                        links.push((from, to));
                    }
                }
                // a Markdown link to anything but a note next to this one or
                // below is no note to write yet
                None if r.path
                    && (!is_note_path(Path::new(&r.target)) || r.target.contains("..")) => {}
                None => {
                    let name = r.target.trim();
                    let name = name.strip_suffix(".md").unwrap_or(name).to_string();
                    if !missing
                        .iter()
                        .any(|(f, n)| *f == from && n.eq_ignore_ascii_case(&name))
                    {
                        missing.push((from, name));
                    }
                }
            }
        }
    }
    Vault {
        notes,
        links,
        missing,
        generation,
    }
}

/// The vault as it is now.
pub fn vault(app: &App) -> Arc<Vault> {
    app.wiki.vault.clone()
}

fn refresh_vault(app: &mut App) {
    let key = (open_notes_key(app), app.wiki.index_generation);
    if app.wiki.vault_for.as_ref() == Some(&key) {
        return;
    }
    let ids: Vec<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.wiki.tab_refs.retain(|id, _| ids.contains(id));
    let mut open: Vec<TabSource> = Vec::new();
    for i in 0..app.tabs.len() {
        // a document in two views counts once
        if !app.tabs[i].view.wiki_links || crate::views::document_index(app, i) != i {
            continue;
        }
        if let Some(p) = app.tabs[i].doc.path.clone() {
            if !open.iter().any(|(o, _, _)| *o == p) {
                let (r, m) = tab_note(app, i);
                open.push((p, r, m));
            }
        }
    }
    // typing that changes no link, tag or property leaves it as it is
    let same = |a: &TabSource, b: &TabSource| {
        a.0 == b.0
            && a.2 == b.2
            && a.1.len() == b.1.len()
            && a.1
                .iter()
                .zip(b.1.iter())
                .all(|(x, y)| x.target == y.target && x.path == y.path)
    };
    let old = &app.wiki.vault_open;
    let unchanged = app.wiki.vault_for.as_ref().is_some_and(|k| k.1 == key.1)
        && old.len() == open.len()
        && old.iter().zip(&open).all(|(a, b)| same(a, b));
    if unchanged {
        app.wiki.vault_for = Some(key);
        return;
    }
    let resolver = resolver(app);
    let index = app.wiki.index.clone();
    let shown: std::collections::HashSet<&Path> =
        open.iter().map(|(p, _, _)| p.as_path()).collect();
    let mut sources: Vec<Source> = open
        .iter()
        .map(|(p, r, m)| (p.clone(), rel_of(app, p), r.clone(), m.clone()))
        .collect();
    for n in &index.notes {
        if !shown.contains(n.path.as_path()) {
            sources.push((
                n.path.clone(),
                n.rel.clone(),
                n.refs.clone(),
                n.meta.clone(),
            ));
        }
    }
    sources.sort_by_key(|s| s.1.to_lowercase());
    let generation = app.wiki.vault.generation + 1;
    let mut vault = build_vault(sources, &resolver, generation);
    let stats: HashMap<&Path, Stat> = index
        .notes
        .iter()
        .map(|n| (n.path.as_path(), n.stat))
        .collect();
    for n in &mut vault.notes {
        if let Some(s) = stats.get(n.path.as_path()) {
            n.stat = *s;
        }
    }
    app.wiki.vault = Arc::new(vault);
    app.wiki.vault_for = Some(key);
    app.wiki.vault_open = open;
}

fn refresh_shown(app: &mut App) {
    let index = app.active.min(app.tabs.len() - 1);
    // the open notes and their revisions: a change makes the panel again
    let open = open_notes_key(app);
    let key = (app.tabs[index].id, open, app.wiki.index_generation);
    if app.wiki.shown_for.as_ref() == Some(&key) {
        return;
    }
    let ids: Vec<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.wiki.tab_refs.retain(|id, _| ids.contains(id));
    let resolver = resolver(app);
    let current = app.tabs[index].doc.path.clone();
    // the notes: the open ones as typed, the others as on disk
    let mut sources: Vec<(PathBuf, String, Arc<Vec<Ref>>)> = Vec::new();
    for i in 0..app.tabs.len() {
        if !app.tabs[i].view.wiki_links {
            continue;
        }
        if let Some(p) = app.tabs[i].doc.path.clone() {
            let r = tab_refs(app, i);
            let rel = rel_of(app, &p);
            sources.push((p, rel, r));
        }
    }
    let index_arc = app.wiki.index.clone();
    for n in &index_arc.notes {
        if !sources.iter().any(|(p, _, _)| *p == n.path) {
            sources.push((n.path.clone(), n.rel.clone(), n.refs.clone()));
        }
    }
    let mut backlinks = Vec::new();
    if let Some(cur) = &current {
        for (path, rel, r) in &sources {
            if path == cur {
                continue;
            }
            let hits: Vec<Ref> = r
                .iter()
                .filter(|x| {
                    resolver
                        .resolve_ref(x, Some(path))
                        .is_some_and(|t| t.path == *cur)
                })
                .cloned()
                .collect();
            if !hits.is_empty() {
                backlinks.push(Backlink {
                    path: path.clone(),
                    rel: rel.clone(),
                    refs: hits,
                });
            }
        }
    }
    backlinks.sort_by_key(|b| b.rel.to_lowercase());
    let outgoing = if app.tabs[index].view.wiki_links {
        tab_refs(app, index)
            .iter()
            .map(|r| Outgoing {
                r: r.clone(),
                to: resolver.resolve_ref(r, current.as_deref()).cloned(),
            })
            .collect()
    } else {
        Vec::new()
    };
    app.wiki.shown = Shown {
        name: app.tabs[index].name(),
        backlinks,
        outgoing,
    };
    app.wiki.shown_for = Some(key);
}

// ----- following -------------------------------------------------------------

/// Follows the link at `pos` of the active document.
pub fn follow_at(app: &mut App, ctx: &egui::Context, pos: usize) {
    let Some(link) = link_at(&app.tab().doc, pos) else {
        return;
    };
    follow(app, ctx, &link.target, link.heading.as_deref());
}

/// Follows a link of the Markdown Preview; one without a name goes to a
/// heading of the note itself.
pub fn follow_shown(app: &mut App, ctx: &egui::Context, name: &str, heading: Option<&str>) {
    match heading {
        Some(h) if name.is_empty() => go_to_heading(app, h),
        _ if name.is_empty() => {}
        _ => follow(app, ctx, name, heading),
    }
}

/// Opens the note `name` links to from the active document, at `heading`;
/// creates it when there is none.
pub fn follow(app: &mut App, ctx: &egui::Context, name: &str, heading: Option<&str>) {
    let from = app.tab().doc.path.clone();
    // the workspace is read now when it never was
    #[cfg(not(target_arch = "wasm32"))]
    if app.wiki.index.roots != app.panels.folders && !app.panels.folders.is_empty() {
        let index = scan(&app.panels.folders);
        set_index(app, index);
    }
    // (the web app: the files there are; what they hold is not needed)
    #[cfg(target_arch = "wasm32")]
    if app.wiki.index.roots != app.panels.folders && !app.panels.folders.is_empty() {
        let files = targets(crate::file_finder::list_files(&app.panels.folders));
        set_index(
            app,
            Index {
                files,
                ..Default::default()
            },
        );
    }
    let found = resolver(app)
        .resolve(name, from.as_deref())
        .map(|t| t.path.clone());
    let path = match found {
        Some(p) => p,
        None => match create(app, ctx, name, from.as_deref()) {
            Some(p) => p,
            None => return,
        },
    };
    let heading = heading.map(str::to_string);
    open_then(app, &path, move |app| {
        if let Some(h) = heading {
            go_to_heading(app, &h);
        }
    });
}

/// Opens `path` (or goes to its tab) and does `then` with it in front, which
/// can be a little later; nothing when it cannot be opened.
pub(crate) fn open_then(app: &mut App, path: &Path, then: impl FnOnce(&mut App) + 'static) {
    let own = path.to_path_buf();
    let tab = move |app: &App| {
        let is_it = |t: &crate::app::Tab| t.doc.path.as_ref() == Some(&own);
        app.tabs.iter().position(is_it)
    };
    if let Some(i) = tab(app) {
        app.activate(i);
        then(app);
    } else if !crate::platform::IS_WEB {
        app.open_path_then(path, then);
    } else if nex_core::fs::covers(path) {
        app.open_path_then(path, move |app| {
            if tab(app).is_some() {
                then(app);
            }
        });
    }
}

/// Activates the tab of `path`, or opens it.
pub(crate) fn open(app: &mut App, path: &Path) {
    open_then(app, path, |_| ());
}

/// The file a new note `name` goes to: next to the note linking to it,
/// else in the first workspace folder. A name without an extension gets
/// `.md`.
fn new_note_path(name: &str, from: Option<&Path>, roots: &[PathBuf]) -> Option<PathBuf> {
    let name = name.trim().replace('\\', "/");
    let name = name.trim_start_matches("./").trim_start_matches('/');
    if name.is_empty() || name.split('/').any(|p| p == "..") {
        return None;
    }
    let file = if ext_of(name).is_some() {
        name.to_string()
    } else {
        format!("{name}.md")
    };
    let clean: String = file
        .chars()
        .map(|c| {
            if ":*?\"<>|".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let dir = from
        .and_then(Path::parent)
        .filter(|d| !d.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| roots.first().cloned())?;
    Some(dir.join(clean))
}

/// Creates the note `name` links to. None when it can't be.
fn create(app: &mut App, ctx: &egui::Context, name: &str, from: Option<&Path>) -> Option<PathBuf> {
    let title = name.rsplit('/').next().unwrap_or(name).trim().to_string();
    let place = new_note_path(name, from, &app.panels.folders);
    if crate::platform::IS_WEB && !place.as_deref().is_some_and(nex_core::fs::writable) {
        // no folder to put it in: a new document of that name
        let file = if ext_of(&title).is_some() {
            title.clone()
        } else {
            format!("{title}.md")
        };
        app.open_bytes(&file, format!("# {title}\n\n").as_bytes());
        let tab = app.tab();
        tab.doc.set_caret(tab.doc.len_chars(), false);
        tab.view.reveal_caret = true;
        app.notify(ctx, crate::said!("New note \"{file}\""));
        return None;
    }
    let Some(path) = place else {
        app.notify(
            ctx,
            "Save this document or open a folder as workspace to create the notes it links to",
        );
        return None;
    };
    if crate::drives::refuses(app, &path) {
        return None;
    }
    if nex_core::fs::exists(&path) {
        return Some(path);
    }
    let made = path
        .parent()
        .map_or(Ok(()), nex_core::fs::create_dir_all)
        .and_then(|_| {
            let text = if is_note_path(&path) {
                format!("# {title}\n\n")
            } else {
                String::new()
            };
            nex_core::fs::write(&path, text.as_bytes())
        });
    match made {
        Ok(()) => {
            rescan_soon(app);
            app.notify(ctx, crate::said!("Created \"{}\"", path.display()));
            Some(path)
        }
        Err(e) => {
            app.dialogs.message(
                "Create note failed",
                crate::said!("Cannot create \"{}\".\n{e}", path.display()),
            );
            None
        }
    }
}

/// Puts the caret on the heading `heading` of the active document (a
/// Markdown `#` heading, or any line that is the heading's text).
fn go_to_heading(app: &mut App, heading: &str) {
    let want = heading.trim().to_lowercase();
    let doc = &app.tab().doc;
    let line = (0..doc.len_lines()).find(|&l| {
        let t = doc.line_text(l);
        let t = t.trim();
        let h = t.trim_start_matches('#');
        h.len() < t.len() && h.trim().to_lowercase() == want
    });
    if let Some(line) = line {
        go_to_line(app, line, 0);
    }
}

pub(crate) fn go_to_line(app: &mut App, line: usize, col: usize) {
    let tab = app.tab();
    let line = line.min(tab.doc.len_lines().saturating_sub(1));
    let start = tab.doc.line_start(line);
    let len = tab.doc.line_text(line).chars().count();
    tab.doc.set_caret(start + col.min(len), false);
    tab.view.reveal_caret = true;
    tab.view.focus = true;
}

// ----- the panel ---------------------------------------------------------------

/// View > Backlinks: the notes linking to the current document, and the
/// links going out of it.
pub fn panel_ui(app: &mut App, ui: &mut Ui) {
    let t = app.theme;
    let shown = app.wiki.shown.clone();
    let mut go: Option<(PathBuf, usize, usize)> = None;
    let mut follow_link: Option<Outgoing> = None;
    let small = egui::FontId::proportional(11.5);
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 2.0);
                    let has_path = app.tab().doc.path.is_some();
                    ui.label(
                        egui::RichText::new(crate::said!(
                            "Linked mentions ({})",
                            shown.backlinks.iter().map(|b| b.refs.len()).sum::<usize>()
                        ))
                        .strong(),
                    );
                    if !has_path {
                        ui.label(
                            egui::RichText::new("Save this document to see the notes linking to it.")
                                .color(t.dim_text)
                                .font(small.clone()),
                        );
                    } else if shown.backlinks.is_empty() {
                        ui.label(
                            egui::RichText::new(format!(
                                "No notes link to [[{}]].",
                                note_name(Path::new(&shown.name))
                            ))
                            .color(t.dim_text)
                            .font(small.clone()),
                        );
                    }
                    for b in &shown.backlinks {
                        let head = ui
                            .add(
                                egui::Label::new(egui::RichText::new(&b.rel).color(t.text))
                                    .sense(Sense::click())
                                    .truncate(),
                            )
                            .on_hover_text(b.path.display().to_string());
                        if head.clicked() {
                            let r = &b.refs[0];
                            go = Some((b.path.clone(), r.line, r.col));
                        }
                        for r in &b.refs {
                            let resp = ui
                                .add(
                                    egui::Label::new(
                                        egui::RichText::new(format!("  {}: {}", r.line + 1, r.snippet))
                                            .color(t.dim_text)
                                            .font(small.clone()),
                                    )
                                    .sense(Sense::click())
                                    .truncate(),
                                )
                                .on_hover_text(&r.snippet);
                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if resp.clicked() {
                                go = Some((b.path.clone(), r.line, r.col));
                            }
                        }
                    }
                    ui.add_space(8.0);
                    ui.separator();
                    ui.label(
                        egui::RichText::new(crate::said!("Outgoing links ({})", shown.outgoing.len()))
                            .strong(),
                    );
                    if shown.outgoing.is_empty() {
                        ui.label(
                            egui::RichText::new("Type [[Note name]] to link to another note.")
                                .color(t.dim_text)
                                .font(small.clone()),
                        );
                    }
                    for o in &shown.outgoing {
                        let (text, tip) = match &o.to {
                            Some(to) => (format!("{}{} → {}", o.r.target, hash(&o.r.heading), to.rel), to.path.display().to_string()),
                            None => (
                                format!("{}{} (new)", o.r.target, hash(&o.r.heading)),
                                "No such note yet: click to create it".to_string(),
                            ),
                        };
                        let colour = if o.to.is_some() {
                            ui.visuals().hyperlink_color
                        } else {
                            t.dim_text
                        };
                        let resp = ui
                            .add(
                                egui::Label::new(
                                    egui::RichText::new(text).color(colour).font(small.clone()),
                                )
                                .sense(Sense::click())
                                .truncate(),
                            )
                            .on_hover_text(tip);
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            follow_link = Some(o.clone());
                        }
                    }
                    if crate::platform::has_folders() && app.panels.folders.is_empty() {
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(
                                "Only the open documents are searched. Open a folder as workspace to find links in all its notes.",
                            )
                            .color(t.dim_text)
                            .font(small.clone()),
                        );
                    }
                });
        });
    let ctx = ui.ctx().clone();
    if let Some((path, line, col)) = go {
        open_then(app, &path, move |app| go_to_line(app, line, col));
    }
    match follow_link {
        Some(Outgoing { r, to: Some(to) }) => open_then(app, &to.path, move |app| {
            if let Some(h) = r.heading {
                go_to_heading(app, &h);
            }
        }),
        Some(Outgoing { r, to: None }) => follow(app, &ctx, &r.target, r.heading.as_deref()),
        None => {}
    }
}

/// `#Heading` of a link, for the panel.
fn hash(heading: &Option<String>) -> String {
    heading
        .as_ref()
        .map(|h| format!("#{h}"))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Vec<(String, Option<String>)> {
        let chars: Vec<char> = s.chars().collect();
        parse_line(&chars)
            .into_iter()
            .map(|l| (l.target, l.heading))
            .collect()
    }

    #[test]
    fn parses_links() {
        assert_eq!(parse("see [[Note]] now"), vec![("Note".into(), None)]);
        assert_eq!(
            parse("[[a/b#Head|shown]] and [[ c ]]"),
            vec![("a/b".into(), Some("Head".into())), ("c".into(), None)]
        );
        assert!(parse("[[]] [[#only heading]] [[ unclosed").is_empty());
        // in a table
        assert_eq!(parse("| [[a\\|b]] |"), vec![("a".into(), None)]);
        assert_eq!(parse("[[[x]]]"), vec![("x".into(), None)]);
        assert_eq!(parse("[[a [[b]]"), vec![("b".into(), None)]);
        let chars: Vec<char> = "ab [[Cé]] z".chars().collect();
        let l = &parse_line(&chars)[0];
        assert_eq!((l.start, l.end, l.name.clone()), (3, 9, 5..7));
    }

    #[test]
    fn refs_have_lines() {
        let r = refs("# T\n\nsee [[One]]\nand [[Two#H]] too\n");
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].line, r[0].col, r[0].target.as_str()), (2, 4, "One"));
        assert_eq!((r[1].line, r[1].heading.as_deref()), (3, Some("H")));
        assert_eq!(r[1].snippet, "and [[Two#H]] too");
    }

    #[test]
    fn refs_of_markdown_links() {
        let r = refs(
            "[a](x.md) ![p [1]](img/p.png \"t\") [[W]] [u](https://e.x/a.md) [m](mailto:a@b)\n\
             [s](<a b.md#Top>) [e](../c%20d.md) [h](#here) [n](f(1).md) `[c](c.md) [[c]]`\n\
             ```\n[no](no.md) [[no]]\n```\n``` one ``` [[yes]]\n~~~~\n~~~\n[[no]]\n~~~~\n[[end]]\n",
        );
        let got: Vec<(usize, &str, Option<&str>, bool)> = r
            .iter()
            .map(|r| (r.line, r.target.as_str(), r.heading.as_deref(), r.path))
            .collect();
        assert_eq!(
            got,
            vec![
                (0, "x.md", None, true),
                (0, "img/p.png", None, true),
                (0, "W", None, false),
                (1, "a b.md", Some("Top"), true),
                (1, "../c d.md", None, true),
                (1, "f(1).md", None, true),
                (5, "yes", None, false),
                (10, "end", None, false),
            ]
        );
        assert_eq!(r[1].col, 11);
    }

    #[test]
    fn markdown_links_go_from_the_notes_folder() {
        let r = Resolver::new(vec![t("a/One.md"), t("b/One.md"), t("Top.md")]);
        let to = |text: &str| {
            let from = Path::new("/w/a/x.md");
            r.resolve_ref(&refs(text)[0], Some(from))
                .map(|t| t.rel.clone())
        };
        assert_eq!(to("[x](../b/One.md)").as_deref(), Some("b/One.md"));
        assert_eq!(to("[x](./One.md)").as_deref(), Some("a/One.md"));
        assert_eq!(to("[x](../Top.md)").as_deref(), Some("Top.md"));
        assert_eq!(to("[x](Top.md)").as_deref(), Some("Top.md"));
        assert_eq!(to("[x](Nope.md)"), None);
    }

    fn t(path: &str) -> Target {
        Target {
            path: PathBuf::from(format!("/w/{path}")),
            rel: path.to_string(),
        }
    }

    #[test]
    fn resolves_names() {
        let r = Resolver::new(vec![
            t("Ideas.md"),
            t("journal/Ideas.md"),
            t("journal/2026-12-18.md"),
            t("img/diagram.png"),
            t("src/main.rs"),
            t("todo.txt"),
        ]);
        let res = |n: &str, from: &str| {
            r.resolve(n, Some(Path::new(&format!("/w/{from}"))))
                .map(|t| t.rel.clone())
        };
        // the shortest path, unless one is next to the linking note
        assert_eq!(res("ideas", "x.md").as_deref(), Some("Ideas.md"));
        assert_eq!(
            res("Ideas", "journal/x.md").as_deref(),
            Some("journal/Ideas.md")
        );
        assert_eq!(
            res("journal/ideas", "x.md").as_deref(),
            Some("journal/Ideas.md")
        );
        assert_eq!(res("Ideas.md", "x.md").as_deref(), Some("Ideas.md"));
        assert_eq!(
            res("2026-12-18", "x.md").as_deref(),
            Some("journal/2026-12-18.md")
        );
        assert_eq!(
            res("diagram.png", "x.md").as_deref(),
            Some("img/diagram.png")
        );
        assert_eq!(res("todo", "x.md").as_deref(), Some("todo.txt"));
        // a file that is not a note needs its extension
        assert_eq!(res("diagram", "x.md"), None);
        assert_eq!(res("main", "x.md"), None);
        assert_eq!(res("Missing", "x.md"), None);
        assert_eq!(
            res(".\\journal\\Ideas", "x.md").as_deref(),
            Some("journal/Ideas.md")
        );
    }

    #[test]
    fn new_notes_go_next_to_the_linking_note() {
        let roots = vec![PathBuf::from("/w")];
        let from = Path::new("/w/journal/today.md");
        assert_eq!(
            new_note_path("Idea", Some(from), &roots),
            Some(PathBuf::from("/w/journal/Idea.md"))
        );
        assert_eq!(
            new_note_path("sub/Idea.txt", None, &roots),
            Some(PathBuf::from("/w/sub/Idea.txt"))
        );
        assert_eq!(new_note_path("../escape", Some(from), &roots), None);
        assert_eq!(new_note_path("x", None, &[]), None);
        assert_eq!(
            new_note_path("What? Now", Some(from), &roots),
            Some(PathBuf::from("/w/journal/What_ Now.md"))
        );
    }

    #[test]
    fn scans_a_workspace() {
        let dir = std::env::temp_dir().join(format!("nex_wiki_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        std::fs::write(
            dir.join("Home.md"),
            "Start at [[Plan]] and [[notes/Log#Today]]\n",
        )
        .unwrap();
        std::fs::write(dir.join("notes/Plan.md"), "Back to [[home]]\n").unwrap();
        std::fs::write(dir.join("notes/Log.md"), "# Today\nnothing\n").unwrap();
        std::fs::write(dir.join("code.rs"), "// [[Home]] is not read here\n").unwrap();
        let index = scan(std::slice::from_ref(&dir));
        assert_eq!(index.files.len(), 4);
        assert_eq!(index.notes.len(), 3);
        let r = Resolver::new(index.files.clone());
        let home = index.notes.iter().find(|n| n.rel == "Home.md").unwrap();
        let to: Vec<String> = home
            .refs
            .iter()
            .map(|x| r.resolve(&x.target, Some(&home.path)).unwrap().rel.clone())
            .collect();
        assert_eq!(to, vec!["notes/Plan.md", "notes/Log.md"]);
        // the backlinks of Home.md: Plan.md only (code.rs is no note)
        let back: Vec<&str> = index
            .notes
            .iter()
            .filter(|n| {
                n.refs.iter().any(|x| {
                    r.resolve(&x.target, Some(&n.path))
                        .is_some_and(|t| t.path == home.path)
                })
            })
            .map(|n| n.rel.as_str())
            .collect();
        assert_eq!(back, vec!["notes/Plan.md"]);
        // a folder opened by another path: the notes have their tabs' paths
        let real = nex_core::fs::canonicalize(&dir).unwrap();
        for root in [dir.clone(), dir.join("notes").join("..")] {
            let index = scan(std::slice::from_ref(&root));
            assert_eq!((&index.roots[0], &index.real_roots[0]), (&root, &real));
            let home = index.notes.iter().find(|n| n.rel == "Home.md").unwrap();
            assert_eq!(home.path, real.join("Home.md"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
