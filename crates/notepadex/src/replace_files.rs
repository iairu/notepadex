//! Replace in Files and Replace in Projects of the Find dialog.
//!
//! Notepad++ asks "Are you sure?" and then rewrites the files. Here a window
//! first lists each change, and only the ticked ones are made. The search
//! and the changes run in the background and can be stopped.
//!
//! * Open documents are changed in the editor, one undo step each, and not
//!   saved. Other files are changed on disk.
//! * A file that was changed after the search is left out, and so is one
//!   that could not be written back byte for byte or whose encoding cannot
//!   hold the new text.
//! * The files of a remote folder are read and changed on its server
//!   (crate::remote), many at a time, under the same rules.
//! * Undo (in the window, and Search > Undo Replace in Files) takes back the
//!   whole replacement, the one before it the next time. It also works
//!   after a restart or a crash (crate::undo_log), and asks first then. In
//!   the web app it works until the page is closed.
//!
//! The same window lists the links of notes that are to follow a renamed or
//! moved file (crate::note_links). Its undo also takes back the rename.
//!
//! What Structural Search and Replace changes (crate::structural) is undone
//! here too, in its turn.

use crate::app::App;
use crate::find::{to_chars, Query};
use crate::motion::UiExt as _;
use crate::note_links::{Links, Move};
use crate::undo_log::{Head, Log};
use egui::{Align2, Color32, FontId, Sense, Ui};
use fancy_regex::Regex;
use nex_core::Encoding;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

pub const TITLE: &str = "Replace in Files";
const LINKS_TITLE: &str = "Update Links";
const STRUCTURAL_TITLE: &str = "Structural Replace";
pub const CMD_UNDO: i32 = 917_310;
pub const UNDO_TITLE: &str = "Undo Replace in Files";

/// Changes listed at most. Those of a file that are not have one tick.
const MAX_LISTED: usize = 20_000;
/// Larger files are not searched, as in Find in Files.
const MAX_BYTES: u64 = 100 * 1024 * 1024;
/// A file of a server larger than this is changed alone, not in a batch.
const LARGE: usize = 1024 * 1024;
/// Lines shown of a match and of what replaces it.
const MAX_LINES: usize = 12;
/// Characters shown before a change, of it and after it.
const SHOWN: (usize, usize, usize) = (80, 2000, 160);
/// Replacements that can be undone.
const MAX_STEPS: usize = 20;

pub fn handles(id: i32) -> bool {
    id == CMD_UNDO
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    std::iter::once((format!("Search: {UNDO_TITLE}"), CMD_UNDO))
}

/// Which files to search.
pub enum Where {
    /// These, and what to call them.
    Files(Vec<PathBuf>, String),
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Folder {
        dir: PathBuf,
        filters: String,
        recursive: bool,
        hidden: bool,
    },
}

/// A replacement in the text of a file: bytes, and what comes there.
type Edit = (Range<usize>, String);

/// What changes in the files.
enum Job {
    Find(Finding),
    Links(Links),
}

impl Job {
    /// Every change in `text`, the file at `path`.
    fn edits(&self, path: &Path, text: &str) -> Result<Vec<Edit>, String> {
        match self {
            Job::Find(f) => f.edits(text),
            Job::Links(l) => Ok(l.edits(path, text)),
        }
    }

    fn links(&self) -> Option<&Links> {
        match self {
            Job::Links(l) => Some(l),
            Job::Find(_) => None,
        }
    }
}

struct Finding {
    query: Query,
    re: Regex,
    with: String,
}

impl Finding {
    /// Every replacement in `text`. An expression that gives up on the text
    /// is an error: half of the changes would be worse than none.
    fn edits(&self, text: &str) -> Result<Vec<Edit>, String> {
        let hard = |_| "the expression is too complex for it".to_string();
        let mut out = Vec::new();
        let mut at = 0;
        while at <= text.len() {
            let Some(m) = self.re.find_from_pos(text, at).map_err(hard)? else {
                break;
            };
            let range = m.start()..m.end();
            let caps = self
                .re
                .captures_from_pos(text, range.start)
                .map_err(hard)?
                .filter(|c| {
                    c.get(0)
                        .is_some_and(|m| (m.start(), m.end()) == (range.start, range.end))
                });
            let Some(caps) = caps else {
                return Err("the expression matches in two ways in it".into());
            };
            out.push((range.clone(), self.query.replacement(&self.with, &caps)));
            at = if range.is_empty() {
                // past an empty match, to the next char
                match text[range.end..].chars().next() {
                    Some(c) => range.end + c.len_utf8(),
                    None => break,
                }
            } else {
                range.end
            };
        }
        Ok(out)
    }
}

/// `text` with `edits` made, and the edits that take them back.
pub(crate) fn make(text: &str, edits: &[Edit]) -> (String, Vec<Edit>) {
    let mut out = String::with_capacity(text.len());
    let mut back = Vec::with_capacity(edits.len());
    let mut last = 0;
    for (range, new) in edits {
        out.push_str(&text[last..range.start]);
        let start = out.len();
        out.push_str(new);
        back.push((start..out.len(), text[range.clone()].to_string()));
        last = range.end;
    }
    out.push_str(&text[last..]);
    (out, back)
}

/// Stands for a text, to see whether a file is still what it was. It is
/// kept on the disk, so it is the same in every version of NotepadEX.
fn stamp(text: &str) -> u64 {
    use sha2::Digest as _;
    let hash = sha2::Sha256::digest(text.as_bytes());
    hash.iter().take(8).fold(0, |n, b| (n << 8) | u64::from(*b))
}

/// An encoding as it is written in [`crate::undo_log`].
mod encoding {
    use nex_core::Encoding;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    const NAMES: [(&str, Encoding); 5] = [
        ("ansi", Encoding::Ansi),
        ("utf8", Encoding::Utf8),
        ("utf8-bom", Encoding::Utf8Bom),
        ("utf16be", Encoding::Utf16BeBom),
        ("utf16le", Encoding::Utf16LeBom),
    ];

    pub fn serialize<S: Serializer>(e: &Option<Encoding>, s: S) -> Result<S::Ok, S::Error> {
        let name = e.map(|e| match e {
            Encoding::CodePage(cp) => cp.to_string(),
            e => NAMES
                .iter()
                .find(|n| n.1 == e)
                .map_or(String::new(), |n| n.0.to_string()),
        });
        name.serialize(s)
    }

    pub fn deserialize<'d, D: Deserializer<'d>>(d: D) -> Result<Option<Encoding>, D::Error> {
        let Some(name) = Option::<String>::deserialize(d)? else {
            return Ok(None);
        };
        let known = NAMES.iter().find(|n| n.0 == name).map(|n| n.1);
        known
            .or_else(|| name.parse().ok().map(Encoding::CodePage))
            .map(Some)
            .ok_or_else(|| serde::de::Error::custom("an unknown encoding"))
    }
}

/// A line of the list: its text, and the bytes of it that change.
#[derive(Debug, Clone, PartialEq)]
struct Piece {
    text: String,
    mark: Range<usize>,
}

/// A change that is listed.
struct Item {
    /// The match, in bytes of the text.
    at: Range<usize>,
    /// Its line, from 0.
    line: usize,
    before: Vec<Piece>,
    after: Vec<Piece>,
}

/// The changes of one file.
struct FileChange {
    path: PathBuf,
    name: String,
    /// The text they were made for.
    stamp: u64,
    /// All of them; `items` has the first ones.
    count: usize,
    items: Vec<Item>,
    /// Items that are not to be made.
    unticked: HashSet<usize>,
    /// Those that are not listed are to be made.
    rest: bool,
    collapsed: bool,
    /// It is changed in the editor (as it was when it was searched).
    open: bool,
    /// Goes to its server alone ([`LARGE`]).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    large: bool,
}

impl FileChange {
    fn hidden(&self) -> usize {
        self.count - self.items.len()
    }

    fn ticked(&self) -> usize {
        self.items.len() - self.unticked.len() + if self.rest { self.hidden() } else { 0 }
    }

    fn tick_all(&mut self, on: bool) {
        self.rest = on;
        self.unticked = match on {
            true => HashSet::new(),
            false => (0..self.items.len()).collect(),
        };
    }

    /// The ticked ones of the edits, made anew for the same text.
    fn chosen(&self, job: &Job, text: &str) -> Result<Vec<Edit>, String> {
        if stamp(text) != self.stamp {
            return Err("it was changed since the search".into());
        }
        let mut edits = job.edits(&self.path, text)?;
        let mut i = 0;
        edits.retain(|_| {
            let on = if i < self.items.len() {
                !self.unticked.contains(&i)
            } else {
                self.rest
            };
            i += 1;
            on
        });
        Ok(edits)
    }
}

/// What takes back the changes of one file.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Undo {
    /// Its number in the [`Log`].
    #[serde(skip)]
    number: u64,
    /// Empty: a document that has no file.
    path: PathBuf,
    name: String,
    /// The encoding of the file on disk; none: it was changed in the editor.
    #[serde(with = "encoding")]
    encoding: Option<Encoding>,
    /// The tab it was changed in, and its revision after that. None after a
    /// restart.
    #[serde(skip)]
    tab: Option<(u64, u64)>,
    edits: Vec<Edit>,
    /// The text before and after.
    before: u64,
    after: u64,
    /// Over 1 MB.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    large: bool,
    /// A document with a password.
    #[serde(skip)]
    protected: bool,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
impl Undo {
    pub fn number(&self) -> u64 {
        self.number
    }

    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn numbered(mut self, number: u64) -> Undo {
        self.number = number;
        self
    }

    /// Numbered, and added to `log`.
    pub fn kept_in(self, log: &Log) -> Undo {
        let undo = self.numbered(log.number());
        log.add(&undo);
        undo
    }

    pub fn is_protected(&self) -> bool {
        self.protected
    }

    pub fn is_untitled(&self) -> bool {
        self.path.as_os_str().is_empty()
    }
}

/// One replacement, to be undone as a whole.
struct Step {
    /// When it was made, in milliseconds since 1970.
    time: u64,
    /// It was made in an earlier run: its undo asks first.
    earlier: bool,
    log: Arc<Log>,
    /// What was searched, or which file was renamed.
    needle: String,
    files: Vec<Undo>,
    /// The renames and moves its links followed: undone with it.
    moves: Vec<Move>,
    /// It is one of Structural Search and Replace, which knows it by this.
    structural: Option<u64>,
}

/// Why a file was left as it is.
struct Fail {
    why: String,
    /// It may work the next time: the disk said no.
    again: bool,
}

impl From<String> for Fail {
    fn from(why: String) -> Fail {
        Fail { why, again: false }
    }
}

enum Msg {
    Found(FileChange),
    LeftOut(String, String),
    Changed(Undo),
    /// The server did not answer: it may be changed, and can be undone.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Unsure(Undo, String),
    Undone,
    /// Can still be undone: the disk said no, or it was stopped before.
    NotUndone(Vec<Undo>, String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Search,
    Replace,
    Undo,
}

/// What is under way in the background.
struct Work {
    kind: Kind,
    stop: Arc<AtomicBool>,
    progress: Arc<Progress>,
    #[cfg(not(target_arch = "wasm32"))]
    rx: std::sync::mpsc::Receiver<Msg>,
}

#[derive(Default)]
struct Progress {
    done: AtomicUsize,
    /// 0 while the folder is being listed.
    total: AtomicUsize,
}

/// A line of the list.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Row {
    File(usize),
    /// File, change, line of it.
    Before(usize, usize, usize),
    After(usize, usize, usize),
    /// The changes of the file that are not listed.
    Rest(usize),
}

/// What the window is about.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum About {
    #[default]
    Files,
    Links,
    /// Only its undo.
    Structural,
}

impl About {
    fn title(self) -> &'static str {
        match self {
            About::Files => TITLE,
            About::Links => LINKS_TITLE,
            About::Structural => STRUCTURAL_TITLE,
        }
    }
}

#[derive(Default)]
pub struct ReplaceFiles {
    open: bool,
    job: Option<Arc<Job>>,
    /// What is searched, for the heading.
    place: String,
    files: Vec<FileChange>,
    rows: Vec<Row>,
    listed: usize,
    left_out: Vec<(String, String)>,
    searched: usize,
    stopped: bool,
    /// What was done last: nothing is listed then.
    done: Option<String>,
    work: Option<Work>,
    /// How many files and matches the work under way has changed.
    changed: (usize, usize),
    /// Documents among them, which are not saved.
    in_editor: usize,
    steps: Vec<Step>,
    /// Those of earlier runs arrive here.
    #[cfg(not(target_arch = "wasm32"))]
    kept: Option<std::sync::mpsc::Receiver<crate::undo_log::Found>>,
    /// The window asks whether to undo the last one, of an earlier run.
    asks: bool,
    /// Renames and moves whose links are still to be looked at.
    moves: Vec<Move>,
    about: About,
    /// How many structural replacements there were.
    structural: u64,
    /// The button that listed the changes, for the macro being recorded.
    pub step: Option<crate::find_macro::FindStep>,
}

impl ReplaceFiles {
    pub fn can_undo(&self) -> bool {
        self.work.is_none() && !self.steps.is_empty()
    }

    /// Whether something is under way or about to be.
    #[cfg(test)]
    pub fn busy(&self) -> bool {
        self.work.is_some() || !self.moves.is_empty()
    }

    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// What the Search menu calls the undo.
    pub fn undo_title(&self) -> &'static str {
        match self.steps.last() {
            Some(s) if !s.moves.is_empty() => "Undo Rename and Its Links",
            Some(s) if s.structural.is_some() => "Undo Structural Replace",
            _ => UNDO_TITLE,
        }
    }

    /// Whether files are being changed: nothing else may change some then.
    pub fn changing(&self) -> bool {
        matches!(&self.work, Some(w) if w.kind != Kind::Search)
    }

    /// Whether the structural replacement `id` is the next one undone.
    pub fn undoes(&self, id: u64) -> bool {
        self.can_undo() && self.steps.last().is_some_and(|s| s.structural == Some(id))
    }

    /// Whether the structural replacement `id` can still be undone, now or
    /// after those that came later.
    pub fn remembers(&self, id: u64) -> bool {
        self.steps.iter().any(|s| s.structural == Some(id))
    }

    /// Keeps a structural replacement of `needle` to be undone. Not while
    /// files are being changed. Returns its id, and what to add to the text
    /// that tells of it.
    pub fn keep_structural(&mut self, needle: String, files: Vec<Undo>, log: Log) -> (u64, String) {
        self.structural += 1;
        let not_kept = not_kept(log.done());
        self.steps.push(Step {
            time: crate::cloud::now_ms(),
            earlier: false,
            log: Arc::new(log),
            needle,
            files,
            moves: Vec::new(),
            structural: Some(self.structural),
        });
        self.forget_oldest();
        (self.structural, not_kept)
    }

    fn forget_oldest(&mut self) {
        while self.steps.len() > MAX_STEPS {
            self.steps.remove(0).log.remove();
        }
    }

    fn links(&self) -> Option<&Links> {
        self.job.as_ref().and_then(|j| j.links())
    }

    /// Whether changes are listed (or being searched) that nobody has made
    /// or closed.
    fn unanswered(&self) -> bool {
        self.job.is_some()
            && self.done.is_none()
            && self.work.as_ref().is_none_or(|w| w.kind == Kind::Search)
    }

    fn add_rows(&mut self, k: usize) {
        self.rows.push(Row::File(k));
        let f = &self.files[k];
        if f.collapsed {
            return;
        }
        for (i, item) in f.items.iter().enumerate() {
            let before = (0..item.before.len()).map(|l| Row::Before(k, i, l));
            let after = (0..item.after.len()).map(|l| Row::After(k, i, l));
            self.rows.extend(before.chain(after));
        }
        if f.hidden() > 0 {
            self.rows.push(Row::Rest(k));
        }
    }

    fn relist(&mut self) {
        self.rows.clear();
        for k in 0..self.files.len() {
            self.add_rows(k);
        }
    }

    /// The ticked changes and their files.
    fn ticked(&self) -> (usize, usize) {
        self.files
            .iter()
            .map(FileChange::ticked)
            .filter(|n| *n > 0)
            .fold((0, 0), |(n, files), more| (n + more, files + 1))
    }

    fn forget_list(&mut self) {
        self.files = Vec::new();
        self.rows = Vec::new();
        self.listed = 0;
        self.left_out.clear();
        self.searched = 0;
        self.stopped = false;
        self.done = None;
        self.asks = false;
    }
}

// ----- one file -------------------------------------------------------------

/// The end of `text`, at most `max` characters of it.
fn tail(text: &str, max: usize) -> String {
    match text.char_indices().rev().nth(max) {
        Some((i, c)) => format!("…{}", &text[i + c.len_utf8()..]),
        None => text.to_string(),
    }
}

/// The start of `text`, at most `max` characters of it.
fn head(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_string(),
    }
}

/// The lines to show of `middle`, which is what changes, between what is
/// left of it and right of it on its lines.
fn pieces(left: &str, middle: &str, right: &str, nl: char) -> Vec<Piece> {
    let whole = format!("{left}{middle}{right}");
    let mark = left.len()..left.len() + middle.len();
    let count = whole.split(nl).count();
    let mut out = Vec::new();
    let mut at = 0;
    for (i, line) in whole.split(nl).enumerate() {
        if i + 1 == MAX_LINES && count > MAX_LINES {
            out.push(Piece {
                text: crate::said!("… {} more lines", count - i),
                mark: 0..0,
            });
            break;
        }
        let end = at + line.len();
        let (a, b) = (mark.start.clamp(at, end), mark.end.clamp(at, end));
        let shown = |t: &str| t.trim_end_matches('\r').replace('\t', "    ");
        let mut text = shown(&whole[at..a]);
        let start = text.len();
        text += &shown(&whole[a..b]);
        let stop = text.len();
        text += &shown(&whole[b..end]);
        out.push(Piece {
            text,
            mark: start..stop,
        });
        at = end + nl.len_utf8();
    }
    out
}

/// The first `room` of the edits, as they are listed.
fn items(text: &str, edits: &[Edit], room: usize) -> Vec<Item> {
    // files with lone CRs, of the old Mac OS
    let nl = if text.contains('\n') { '\n' } else { '\r' };
    let (mut line, mut counted) = (0, 0);
    edits
        .iter()
        .take(room)
        .map(|(at, new)| {
            line += text[counted..at.start].matches(nl).count();
            counted = at.start;
            let start = text[..at.start].rfind(nl).map_or(0, |i| i + 1);
            let end = text[at.end..].find(nl).map_or(text.len(), |i| at.end + i);
            let left = tail(&text[start..at.start], SHOWN.0);
            let right = head(&text[at.end..end], SHOWN.2);
            let show = |middle: &str| pieces(&left, &head(middle, SHOWN.1), &right, nl);
            Item {
                at: at.clone(),
                line,
                before: show(&text[at.clone()]),
                after: show(new),
            }
        })
        .collect()
}

/// The text of a file on disk and its encoding. None: a binary or
/// password-protected file, which is passed over as in Find in Files.
fn text_of(bytes: &[u8]) -> Option<(String, Encoding)> {
    if nex_core::is_binary(bytes) || nex_core::age::is_encrypted(bytes) {
        return None;
    }
    Some(nex_core::decode(bytes))
}

fn real(path: &Path) -> PathBuf {
    let path = nex_core::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    nex_core::wsl::normalize(&path)
}

/// Whether the file's attributes or permissions forbid changing it.
fn write_protected(path: &Path) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly());
    #[cfg(target_arch = "wasm32")]
    return !nex_core::fs::writable(path);
}

/// The open documents, by path: their text, or why they cannot be changed.
struct Opened {
    docs: HashMap<PathBuf, Result<String, (&'static str, String)>>,
    /// Their file names in lower case, to ask the disk for few real paths.
    names: HashSet<String>,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

impl Opened {
    fn new(app: &App) -> Opened {
        let docs: HashMap<_, _> = app
            .tabs
            .iter()
            .filter(|t| !t.split.shadow)
            .filter_map(|t| {
                let text = if t.doc.is_outside() {
                    Err(("it is open as a huge file", String::new()))
                } else if t.view.read_only {
                    Err(("it is read-only in the editor", t.doc.text()))
                } else {
                    Ok(t.doc.text())
                };
                Some((t.doc.path.clone()?, text))
            })
            .collect();
        let names = docs.keys().map(|p| file_name(p)).collect();
        Opened { docs, names }
    }
}

/// The search through the files, one after the other.
struct Search {
    job: Arc<Job>,
    opened: Opened,
    listed: usize,
    /// Files with matches: a link to one of them is not a second one.
    seen: HashSet<PathBuf>,
    /// Where the copies of servers' files are.
    copies: PathBuf,
}

impl Search {
    fn new(app: &App, job: Job) -> Search {
        Search {
            job: Arc::new(job),
            opened: Opened::new(app),
            listed: 0,
            seen: HashSet::new(),
            copies: nex_core::ssh::cache_root(),
        }
    }

    fn file(
        &mut self,
        path: &Path,
        read: impl FnOnce() -> std::io::Result<Vec<u8>>,
    ) -> Option<Msg> {
        #[cfg(not(target_arch = "wasm32"))]
        let name = crate::devcontainer::plain_path(path);
        #[cfg(target_arch = "wasm32")]
        let name = path.display().to_string();
        let links = self.job.links().is_some();
        // a project's file: changing the copy here would not reach it
        if path.starts_with(&self.copies) {
            let why = "it is on a server: use Replace in Files in its remote folder";
            return Some(Msg::LeftOut(crate::remote::shown(path), why.into()));
        }
        let left_out = |why: &str| Some(Msg::LeftOut(name.clone(), why.to_string()));
        if self.opened.names.contains(&file_name(path)) {
            let real = real(path);
            if self.opened.docs.contains_key(&real) {
                return self.document(&real, name);
            }
        }
        if nex_core::fs::metadata(path).is_ok_and(|m| m.len > MAX_BYTES) {
            return left_out("it is larger than 100 MB").filter(|_| !links);
        }
        let Ok(bytes) = read() else {
            return left_out("it cannot be read").filter(|_| !links);
        };
        self.content(path, name, &bytes, |opened| {
            let real = real(path);
            if opened.docs.contains_key(&real) {
                return Ok((real, true));
            }
            match write_protected(path) {
                true => Err("it is write-protected"),
                false => Ok((real, false)),
            }
        })
    }

    /// A file that has `bytes`. `place` is asked when there is something to
    /// change: its real path and whether it is open, or why it is left out.
    fn content(
        &mut self,
        path: &Path,
        name: String,
        bytes: &[u8],
        place: impl FnOnce(&Opened) -> Result<(PathBuf, bool), &'static str>,
    ) -> Option<Msg> {
        let left_out = |why: &str| Some(Msg::LeftOut(name.clone(), why.to_string()));
        let (text, encoding) = text_of(bytes)?;
        let edits = match self.job.edits(path, &text) {
            Ok(edits) if edits.is_empty() => return None,
            Ok(edits) => edits,
            Err(e) => return left_out(&e),
        };
        let real = match place(&self.opened) {
            Ok((real, true)) => return self.document(&real, name),
            Ok((real, false)) => real,
            Err(why) => return left_out(why),
        };
        if nex_core::encode(&text, encoding) != bytes {
            return left_out("it has bytes that are no text, which would be lost");
        }
        let large = bytes.len() > LARGE;
        self.found(real, name, &text, &edits, false, large)
    }

    fn document(&mut self, real: &Path, name: String) -> Option<Msg> {
        let text = match &self.opened.docs[real] {
            Ok(text) => text.clone(),
            // (only links that would have changed are missed)
            Err((_, text))
                if self.job.links().is_some()
                    && self.job.edits(real, text).is_ok_and(|e| e.is_empty()) =>
            {
                return None
            }
            Err((why, _)) => return Some(Msg::LeftOut(name, why.to_string())),
        };
        match self.job.edits(real, &text) {
            Ok(edits) if edits.is_empty() => None,
            Ok(edits) => self.found(real.to_path_buf(), name, &text, &edits, true, false),
            Err(e) => Some(Msg::LeftOut(name, e)),
        }
    }

    fn found(
        &mut self,
        path: PathBuf,
        name: String,
        text: &str,
        edits: &[Edit],
        open: bool,
        large: bool,
    ) -> Option<Msg> {
        if !self.seen.insert(path.clone()) {
            return None;
        }
        let items = items(text, edits, MAX_LISTED - self.listed);
        self.listed += items.len();
        Some(Msg::Found(FileChange {
            path,
            name,
            stamp: stamp(text),
            count: edits.len(),
            items,
            unticked: HashSet::new(),
            rest: true,
            collapsed: false,
            open,
            large,
        }))
    }
}

/// The bytes of a file with the ticked changes made, and their undo.
fn changed(f: &FileChange, job: &Job, bytes: &[u8]) -> Result<(Vec<u8>, Undo), String> {
    let (text, encoding) = text_of(bytes).ok_or("it was changed since the search")?;
    let edits = f.chosen(job, &text)?;
    if nex_core::encode(&text, encoding) != bytes {
        return Err("it was changed since the search".into());
    }
    rewritten(&f.path, &f.name, &text, encoding, &edits)
}

/// The bytes of a file that has `text`, with `edits` made, and their undo.
fn rewritten(
    path: &Path,
    name: &str,
    text: &str,
    encoding: Encoding,
    edits: &[Edit],
) -> Result<(Vec<u8>, Undo), String> {
    let (new, back) = make(text, edits);
    let out = nex_core::encode(&new, encoding);
    if nex_core::decode_as(&out, encoding).0 != new {
        return Err("its encoding cannot hold the new text".into());
    }
    let undo = Undo {
        number: 0,
        path: path.to_path_buf(),
        name: name.to_string(),
        encoding: Some(encoding),
        tab: None,
        edits: back,
        before: stamp(text),
        after: stamp(&new),
        large: out.len() > LARGE,
        protected: false,
    };
    Ok((out, undo))
}

/// Writes the new bytes of a file; before, what takes that back goes to
/// `log`.
fn write_logged(new: Vec<u8>, undo: Undo, log: Option<&Log>) -> Result<Undo, String> {
    let undo = match log {
        Some(log) => {
            let undo = undo.kept_in(log);
            log.flush();
            undo
        }
        None => undo,
    };
    if let Err(e) = nex_core::safe_write::write_quick(&undo.path, new) {
        if let Some(log) = log {
            log.not_changed(undo.number);
        }
        return Err(e.to_string());
    }
    Ok(undo)
}

/// Changes a file that is not open.
fn change_file(
    f: &FileChange,
    job: &Job,
    bytes: std::io::Result<Vec<u8>>,
    log: Option<&Log>,
) -> Result<Undo, String> {
    let bytes = bytes.map_err(|e| e.to_string())?;
    let (new, undo) = changed(f, job, &bytes)?;
    write_logged(new, undo, log)
}

/// Makes `edits` in a file on this computer that is not open, if it still
/// has the text `was`.
pub(crate) fn edit_file(
    path: &Path,
    name: &str,
    was: &str,
    edits: &[Edit],
    log: Option<&Log>,
) -> Result<Undo, String> {
    let bytes = nex_core::fs::read(path).map_err(|e| e.to_string())?;
    let (text, encoding) = text_of(&bytes)
        .filter(|(text, _)| text == was)
        .ok_or("it was changed since the search")?;
    if nex_core::encode(&text, encoding) != bytes {
        return Err("it has bytes that are no text, which would be lost".into());
    }
    if write_protected(path) {
        return Err(crate::native_lang::ui("it is write-protected").into_owned());
    }
    let (new, undo) = rewritten(&real(path), name, &text, encoding, edits)?;
    write_logged(new, undo, log)
}

/// The bytes of a file with its changes taken back; none: they are already.
fn taken_back(u: &Undo, bytes: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let text = match u.encoding {
        Some(e) => nex_core::decode_as(bytes, e).0,
        None => nex_core::decode(bytes).0,
    };
    match stamp(&text) {
        s if s == u.after => {}
        s if s == u.before => return Ok(None),
        _ => return Err("it was changed since".into()),
    }
    let encoding = u.encoding.unwrap_or_else(|| nex_core::decode(bytes).1);
    let out = nex_core::encode(&make(&text, &u.edits).0, encoding);
    if stamp(&nex_core::decode_as(&out, encoding).0) != u.before {
        return Err("its encoding cannot hold the earlier text".into());
    }
    Ok(Some(out))
}

fn undo_file(u: &Undo, bytes: std::io::Result<Vec<u8>>) -> Result<(), Fail> {
    let disk = |e: std::io::Error| Fail {
        why: e.to_string(),
        again: true,
    };
    if let Some(old) = taken_back(u, &bytes.map_err(disk)?)? {
        nex_core::safe_write::write_quick(&u.path, old).map_err(disk)?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn take_back(u: &Undo) -> Result<(), String> {
    undo_file(u, nex_core::fs::read(&u.path)).map_err(|e| e.why)
}

/// Takes back the changes of a file on this computer, and tells how it went.
fn undone(u: Undo, bytes: std::io::Result<Vec<u8>>) -> Msg {
    match undo_file(&u, bytes) {
        Ok(()) => Msg::Undone,
        Err(e) if e.again => Msg::NotUndone(vec![u], e.why),
        Err(e) => Msg::LeftOut(u.name, e.why),
    }
}

// ----- open documents -------------------------------------------------------

fn tab_with<'a>(app: &'a mut App, path: &Path) -> Option<&'a mut crate::app::Tab> {
    app.tabs
        .iter_mut()
        .find(|t| !t.split.shadow && t.doc.path.as_deref() == Some(path))
}

/// The tab where `u` is to be taken back.
fn tab_of<'a>(app: &'a mut App, u: &Undo) -> Option<&'a mut crate::app::Tab> {
    if !u.path.as_os_str().is_empty() {
        return tab_with(app, &u.path);
    }
    let Some((id, _)) = u.tab else {
        // after a restart it is known by its text
        return app.tabs.iter_mut().find(|t| {
            !t.split.shadow
                && t.doc.path.is_none()
                && !t.doc.is_outside()
                && stamp(&t.doc.text()) == u.after
        });
    };
    app.tabs.iter_mut().find(|t| !t.split.shadow && t.id == id)
}

fn change_tab(tab: &mut crate::app::Tab, f: &FileChange, job: &Job) -> Result<Undo, String> {
    let chosen = |text: &str| f.chosen(job, text);
    edit_tab(tab, f.name.clone(), chosen)
}

/// Makes the edits that `edits` gives for the text of a document, as one
/// undo step.
pub(crate) fn edit_tab(
    tab: &mut crate::app::Tab,
    name: String,
    edits: impl FnOnce(&str) -> Result<Vec<Edit>, String>,
) -> Result<Undo, String> {
    if tab.view.read_only || tab.doc.is_outside() {
        return Err("it is read-only in the editor".into());
    }
    let text = tab.doc.text();
    let edits = edits(&text)?;
    tab.doc.replace_many(&edits);
    Ok(Undo {
        number: 0,
        path: tab.doc.path.clone().unwrap_or_default(),
        name,
        encoding: None,
        tab: Some((tab.id, tab.doc.revision())),
        edits: make(&text, &edits).1,
        before: stamp(&text),
        after: stamp(&tab.doc.text()),
        large: text.len() > LARGE,
        protected: tab.doc.is_encrypted(),
    })
}

fn undo_tab(tab: &mut crate::app::Tab, u: &Undo) -> Result<(), String> {
    let text = tab.doc.text();
    match stamp(&text) {
        s if s == u.before => return Ok(()),
        s if s == u.after => {}
        _ => return Err("it was changed since".into()),
    }
    if tab.view.read_only || tab.doc.is_outside() {
        return Err("it is read-only in the editor".into());
    }
    // nothing came after it: the document's own undo, which also knows
    // whether it was saved
    if u.tab == Some((tab.id, tab.doc.revision())) && tab.doc.undo() {
        if stamp(&tab.doc.text()) == u.before {
            return Ok(());
        }
        tab.doc.redo();
    }
    tab.doc.replace_many(&u.edits);
    Ok(())
}

// ----- the work -------------------------------------------------------------

/// Runs `run` in the background: it is given whether to stop, its progress,
/// and where to send what it does (false: nobody listens any more).
#[cfg(not(target_arch = "wasm32"))]
fn launch(
    app: &mut App,
    ctx: &egui::Context,
    kind: Kind,
    run: impl FnOnce(&AtomicBool, &Progress, &dyn Fn(Msg) -> bool) + Send + 'static,
) {
    let (tx, rx) = std::sync::mpsc::channel();
    let stop: Arc<AtomicBool> = Arc::default();
    let progress: Arc<Progress> = Arc::default();
    app.replace_files.work = Some(Work {
        kind,
        stop: stop.clone(),
        progress: progress.clone(),
        rx,
    });
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        run(&stop, &progress, &|msg| tx.send(msg).is_ok());
        // that is how the window learns of the end
        drop(tx);
        ctx.request_repaint();
    });
}

/// Runs `step` for each of `list` in the background. In the web app, which
/// has no threads, a few files a frame.
#[cfg(not(target_arch = "wasm32"))]
fn work<T: Send + 'static>(
    app: &mut App,
    ctx: &egui::Context,
    kind: Kind,
    list: impl FnOnce() -> Vec<T> + Send + 'static,
    path: impl Fn(&T) -> &Path + Send + 'static,
    mut step: impl FnMut(T, &mut dyn FnMut() -> std::io::Result<Vec<u8>>) -> Option<Msg>
        + Send
        + 'static,
    stopped: impl FnOnce(Vec<T>) -> Option<Msg> + Send + 'static,
) {
    launch(app, ctx, kind, move |stop, progress, send| {
        let list = list();
        progress.total.store(list.len(), Ordering::Relaxed);
        let mut list = list.into_iter();
        while !stop.load(Ordering::Relaxed) {
            let Some(one) = list.next() else { break };
            let file = path(&one).to_path_buf();
            let msg = step(one, &mut || nex_core::fs::read(&file));
            progress.done.fetch_add(1, Ordering::Relaxed);
            if let Some(msg) = msg {
                if !send(msg) {
                    break;
                }
            }
        }
        let left: Vec<T> = list.collect();
        if let Some(msg) = (!left.is_empty()).then(|| stopped(left)).flatten() {
            send(msg);
        }
    });
}

/// As [`work`], several files at a time: each waits for the disk, which
/// takes them faster together. What they did is sent in the order of `list`.
#[cfg(not(target_arch = "wasm32"))]
fn work_at_once<T: Send + 'static>(
    app: &mut App,
    ctx: &egui::Context,
    kind: Kind,
    list: impl FnOnce() -> Vec<T> + Send + 'static,
    path: impl Fn(&T) -> &Path + Send + Sync + 'static,
    step: impl Fn(T, &mut dyn FnMut() -> std::io::Result<Vec<u8>>) -> Option<Msg>
        + Send
        + Sync
        + 'static,
    stopped: impl FnOnce(Vec<T>) -> Option<Msg> + Send + 'static,
) {
    const AT_ONCE: usize = 8;
    launch(app, ctx, kind, move |stop, progress, send| {
        let list = list();
        progress.total.store(list.len(), Ordering::Relaxed);
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get());
        let threads = threads.clamp(2, AT_ONCE).min(list.len());
        let list = std::sync::Mutex::new(list.into_iter().enumerate());
        let next = || list.lock().unwrap_or_else(|e| e.into_inner()).next();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            for _ in 0..threads {
                let tx = tx.clone();
                let (next, path, step) = (&next, &path, &step);
                scope.spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let Some((n, one)) = next() else { break };
                        let file = path(&one).to_path_buf();
                        let msg = step(one, &mut || nex_core::fs::read(&file));
                        progress.done.fetch_add(1, Ordering::Relaxed);
                        let _ = tx.send((n, msg));
                    }
                });
            }
            drop(tx);
            // those that came before an earlier one
            let mut early = std::collections::BTreeMap::new();
            let mut sent = 0;
            for (n, msg) in rx {
                early.insert(n, msg);
                while let Some(msg) = early.remove(&sent) {
                    sent += 1;
                    // (nobody listens any more)
                    if msg.is_some_and(|msg| !send(msg)) {
                        stop.store(true, Ordering::Relaxed);
                    }
                }
            }
        });
        let left = list.into_inner().unwrap_or_else(|e| e.into_inner());
        let left: Vec<T> = left.map(|(_, one)| one).collect();
        if let Some(msg) = (!left.is_empty()).then(|| stopped(left)).flatten() {
            send(msg);
        }
    });
}

#[cfg(target_arch = "wasm32")]
use work as work_at_once;

// ----- a server's files -----------------------------------------------------

/// The same work for the files of a remote folder: what is read or written
/// goes in one connection for many files.
#[cfg(not(target_arch = "wasm32"))]
mod there {
    use super::*;
    use crate::remote::{Change, Tree, Written};
    use nex_core::ssh::{locate, Server};

    /// Files changed at a time: between them it can be stopped.
    const BATCH: usize = 50;

    pub fn is(path: &Path) -> bool {
        locate(path).is_some()
    }

    pub fn search(
        mut s: Search,
        query: &Query,
        tree: Tree,
        stop: &AtomicBool,
        progress: &Progress,
        send: &dyn Fn(Msg) -> bool,
    ) {
        // as the documents that are open name their files
        let tree = Tree {
            dir: real(&tree.dir),
            ..tree
        };
        let failed = |e: String| {
            send(Msg::LeftOut(crate::remote::shown(&tree.dir), e));
        };
        let (files, mut fetched) = match tree.fetch_bytes(query) {
            Ok(found) => found,
            Err(e) => return failed(e),
        };
        progress.total.store(files.len(), Ordering::Relaxed);
        let mut found = Vec::new();
        for path in files {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let name = crate::remote::shown(&path);
            // an open one may have a match only in the editor
            let msg = if s.opened.docs.contains_key(&path) {
                s.document(&path, name)
            } else {
                fetched
                    .remove(&path)
                    .and_then(|bytes| s.content(&path.clone(), name, &bytes, |_| Ok((path, false))))
            };
            found.extend(msg);
            progress.done.fetch_add(1, Ordering::Relaxed);
        }
        let paths: Vec<String> = found
            .iter()
            .filter_map(|m| match m {
                Msg::Found(f) if !f.open => Some(locate(&f.path)?.1),
                _ => None,
            })
            .collect();
        let protected = match crate::remote::write_protected(&tree.server, &paths) {
            Ok(p) => p,
            Err(e) => return failed(e),
        };
        for msg in found {
            let msg = match msg {
                Msg::Found(f)
                    if !f.open && locate(&f.path).is_some_and(|(_, p)| protected.contains(&p)) =>
                {
                    Msg::LeftOut(
                        f.name,
                        crate::native_lang::ui("it is write-protected").into_owned(),
                    )
                }
                m => m,
            };
            if !send(msg) {
                return;
            }
        }
    }

    /// Something to do with a file of a server.
    pub trait Task: Send + 'static {
        fn path(&self) -> &Path;
        fn large(&self) -> bool;
        /// Its new content and what tells of it, or what to tell at once.
        fn make(self, bytes: std::io::Result<Vec<u8>>) -> Result<Made, Box<Msg>>;
        fn stopped(left: Vec<Self>) -> Msg
        where
            Self: Sized;
    }

    /// The content a file is to get.
    pub struct Made {
        old: Vec<u8>,
        new: Vec<u8>,
        path: PathBuf,
        /// What to tell, by how it went; an error is one of the connection.
        tell: Box<dyn FnOnce(Result<Written, String>) -> Msg + Send>,
    }

    pub struct Replacing {
        pub file: FileChange,
        pub job: Arc<Job>,
        pub log: Arc<Log>,
    }

    impl Task for Replacing {
        fn path(&self) -> &Path {
            &self.file.path
        }

        fn large(&self) -> bool {
            self.file.large
        }

        fn make(self, bytes: std::io::Result<Vec<u8>>) -> Result<Made, Box<Msg>> {
            let f = self.file;
            let made = bytes.map_err(|e| e.to_string()).and_then(|old| {
                let (new, undo) = changed(&f, &self.job, &old)?;
                Ok((old, new, undo.kept_in(&self.log)))
            });
            let (old, new, undo) = match made {
                Ok(m) => m,
                Err(why) => return Err(Box::new(Msg::LeftOut(f.name, why))),
            };
            let log = self.log;
            Ok(Made {
                old,
                new,
                path: f.path,
                tell: Box::new(move |how| match how {
                    Ok(Written::Done) => Msg::Changed(undo),
                    Ok(Written::Changed) => {
                        log.not_changed(undo.number);
                        Msg::LeftOut(undo.name, "it was changed since the search".into())
                    }
                    Ok(Written::Failed(why)) => {
                        log.not_changed(undo.number);
                        Msg::LeftOut(undo.name, why)
                    }
                    Err(e) => Msg::Unsure(
                        undo,
                        format!("{e}. If it was changed all the same, Undo takes that back"),
                    ),
                }),
            })
        }

        fn stopped(left: Vec<Self>) -> Msg {
            Msg::LeftOut(files_text(left.len()), STOPPED.into())
        }
    }

    impl Task for Undo {
        fn path(&self) -> &Path {
            &self.path
        }

        fn large(&self) -> bool {
            self.large
        }

        fn make(self, bytes: std::io::Result<Vec<u8>>) -> Result<Made, Box<Msg>> {
            let old = match bytes {
                Ok(b) => b,
                Err(e) => return Err(Box::new(Msg::NotUndone(vec![self], e.to_string()))),
            };
            match taken_back(&self, &old) {
                Ok(None) => Err(Box::new(Msg::Undone)),
                Err(why) => Err(Box::new(Msg::LeftOut(self.name, why))),
                Ok(Some(new)) => Ok(Made {
                    old,
                    new,
                    path: self.path.clone(),
                    tell: Box::new(|how| match how {
                        Ok(Written::Done) => Msg::Undone,
                        Ok(Written::Changed) => {
                            Msg::LeftOut(self.name, "it was changed since".into())
                        }
                        Ok(Written::Failed(why)) | Err(why) => Msg::NotUndone(vec![self], why),
                    }),
                }),
            }
        }

        fn stopped(left: Vec<Self>) -> Msg {
            Msg::NotUndone(left, STOPPED.into())
        }
    }

    /// Does `tasks`, a batch at a time.
    pub fn change<T: Task>(
        tasks: Vec<T>,
        stop: &AtomicBool,
        progress: &Progress,
        send: &dyn Fn(Msg) -> bool,
    ) {
        progress.total.store(tasks.len(), Ordering::Relaxed);
        let mut tasks = tasks.into_iter().peekable();
        while !stop.load(Ordering::Relaxed) {
            let mut batch: Vec<(String, T)> = Vec::new();
            let mut of: Option<Server> = None;
            while let Some(next) = tasks.peek() {
                let Some((server, path)) = locate(next.path()) else {
                    break; // the callers give files of servers only
                };
                // a large file goes alone
                let full = batch.len() == BATCH || next.large();
                if of.as_ref().is_some_and(|s| *s != server) || (full && !batch.is_empty()) {
                    break;
                }
                let alone = next.large();
                of = Some(server);
                batch.extend(tasks.next().map(|t| (path, t)));
                if alone {
                    break;
                }
            }
            let Some(server) = of else { break };
            let count = batch.len();
            for msg in change_batch(&server, batch) {
                send(msg);
            }
            progress.done.fetch_add(count, Ordering::Relaxed);
        }
        let left: Vec<T> = tasks.collect();
        if !left.is_empty() {
            send(T::stopped(left));
        }
    }

    fn change_batch<T: Task>(server: &Server, batch: Vec<(String, T)>) -> Vec<Msg> {
        let paths: Vec<String> = batch.iter().map(|(p, _)| p.clone()).collect();
        let mut read = crate::remote::read_files(server, &paths);
        let mut out = Vec::new();
        let (mut changes, mut made) = (Vec::new(), Vec::new());
        for (path, task) in batch {
            let bytes = match &mut read {
                Ok(files) => files
                    .remove(&path)
                    .ok_or_else(|| std::io::Error::other("it cannot be read")),
                Err(e) => Err(std::io::Error::other(e.clone())),
            };
            match task.make(bytes) {
                Err(msg) => out.push(*msg),
                Ok(m) => {
                    changes.push(Change {
                        path,
                        old: m.old,
                        new: m.new,
                    });
                    made.push((m.path, m.tell));
                }
            }
        }
        if changes.is_empty() {
            return out;
        }
        let done = crate::remote::write_files(server, &changes);
        for (i, (copy, tell)) in made.into_iter().enumerate() {
            let how = done.clone().map(|d| d[i].clone());
            // a copy from before would be opened, or sent, as the file
            if how == Ok(Written::Done) && copy.exists() {
                let _ = nex_core::safe_write::write_quick(&copy, &changes[i].new);
            }
            out.push(tell(how));
        }
        out
    }
}

#[cfg(target_arch = "wasm32")]
fn work<T: 'static>(
    app: &mut App,
    ctx: &egui::Context,
    kind: Kind,
    list: impl FnOnce() -> Vec<T>,
    path: impl Fn(&T) -> &Path,
    mut step: impl FnMut(T, &mut dyn FnMut() -> std::io::Result<Vec<u8>>) -> Option<Msg> + 'static,
    stopped: impl FnOnce(Vec<T>) -> Option<Msg> + 'static,
) {
    use std::cell::RefCell;
    use std::rc::Rc;
    let stop: Arc<AtomicBool> = Arc::default();
    let progress: Arc<Progress> = Arc::default();
    let list: Vec<(PathBuf, T)> = list()
        .into_iter()
        .map(|t| (path(&t).to_path_buf(), t))
        .collect();
    progress.total.store(list.len(), Ordering::Relaxed);
    app.replace_files.work = Some(Work {
        kind,
        stop: stop.clone(),
        progress: progress.clone(),
    });
    let paths = list.iter().map(|(p, _)| p.clone()).collect();
    let left: Rc<RefCell<HashMap<PathBuf, T>>> = Rc::new(RefCell::new(list.into_iter().collect()));
    let (rest, ended) = (left.clone(), stop.clone());
    let ctx = ctx.clone();
    crate::platform::web_fs::for_each_file(
        paths,
        move |app, path, bytes| {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let Some(one) = left.borrow_mut().remove(path) else {
                return;
            };
            let mut bytes = Some(bytes);
            let mut read = || {
                bytes
                    .take()
                    .unwrap_or_else(|| Err(std::io::Error::other("read twice")))
            };
            let msg = step(one, &mut read);
            progress.done.fetch_add(1, Ordering::Relaxed);
            if let Some(msg) = msg {
                handle(&mut app.replace_files, msg);
            }
        },
        move |app| {
            // another search has taken its place
            let ours = |w: &Work| Arc::ptr_eq(&w.stop, &ended);
            if !app.replace_files.work.as_ref().is_some_and(ours) {
                return;
            }
            let left: Vec<T> = rest.take().into_values().collect();
            if let Some(msg) = (!left.is_empty()).then(|| stopped(left)).flatten() {
                handle(&mut app.replace_files, msg);
            }
            finish(app, &ctx);
        },
    );
}

/// The button Replace in Files (or in Projects): searches, and shows the
/// changes to be made.
pub fn start(app: &mut App, ctx: &egui::Context, with: String, files: Where) {
    if !matches!(
        &app.replace_files.work,
        None | Some(Work {
            kind: Kind::Search,
            ..
        })
    ) {
        // files are being changed: that first
        app.replace_files.open = true;
        return;
    }
    let query = Query::from_dialog(&app.dialogs.find);
    if query.text.is_empty() {
        return;
    }
    let Ok(re) = query.regex() else {
        app.notify(ctx, "Replace in Files: Invalid Regular Expression");
        return;
    };
    stop(app);
    // links nobody has answered for are listed again after this
    keep_moves(&mut app.replace_files);
    let mut search = Search::new(app, Job::Find(Finding { query, re, with }));
    let job = search.job.clone();
    let s = &mut app.replace_files;
    s.forget_list();
    s.about = About::Files;
    s.open = true;
    s.job = Some(job);
    s.place = match &files {
        Where::Files(_, place) => place.clone(),
        Where::Folder { dir, filters, .. } if filters.trim().is_empty() => {
            crate::remote::shown(dir)
        }
        Where::Folder { dir, filters, .. } => {
            format!("{} ({})", crate::remote::shown(dir), filters.trim())
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    if let Where::Folder {
        dir,
        filters,
        recursive,
        hidden,
    } = &files
    {
        if let Some((server, path)) = nex_core::ssh::locate(dir) {
            let tree = crate::remote::Tree {
                server,
                path,
                dir: dir.clone(),
                filters: filters.clone(),
                recursive: *recursive,
                hidden: *hidden,
            };
            let query = Query::from_dialog(&app.dialogs.find);
            launch(app, ctx, Kind::Search, move |stop, progress, send| {
                there::search(search, &query, tree, stop, progress, send);
            });
            return;
        }
    }
    let list = move || match files {
        Where::Files(files, _) => files,
        Where::Folder {
            dir,
            filters,
            recursive,
            hidden,
        } => crate::find_ops::files_in(&dir, &filters, recursive, hidden),
    };
    work(
        app,
        ctx,
        Kind::Search,
        list,
        |p: &PathBuf| p.as_path(),
        move |path, read| search.file(&path, read),
        |_| None,
    );
}

/// Paths of replacements that can be undone follow a file or folder moved
/// from `from` to `to`.
pub fn follow(app: &mut App, from: &Path, to: &Path) {
    for step in &mut app.replace_files.steps {
        if follow_in(&mut step.files, &mut step.moves, from, to) {
            step.log.moved(from, to);
        }
    }
}

/// The same for one replacement; true when it has such paths.
pub(crate) fn follow_in<'a>(
    files: &mut [Undo],
    moves: impl IntoIterator<Item = &'a mut Move>,
    from: &Path,
    to: &Path,
) -> bool {
    let mut any = false;
    let files = files.iter_mut().map(|u| &mut u.path);
    for p in files.chain(moves.into_iter().map(|(_, now)| now)) {
        if let Some(moved) = crate::note_links::moved_path(p, from, to) {
            *p = moved;
            any = true;
        }
    }
    any
}

/// `from` was renamed or moved to `to`: looks for links that are to follow
/// it, and lists them if there are any.
pub fn update_links(app: &mut App, from: &Path, to: &Path) {
    crate::wiki::rescan_soon(app);
    // the notes of a server are not read
    if from == to
        || [from, to]
            .iter()
            .any(|p| nex_core::ssh::locate(p).is_some())
    {
        return;
    }
    let moved = (crate::note_links::before(from), crate::wiki::tab_path(to));
    app.replace_files.moves.push(moved);
}

/// The moves of links that are listed and not answered yet go back to those
/// to be looked at.
fn keep_moves(s: &mut ReplaceFiles) {
    if !s.unanswered() {
        return;
    }
    if let Some(l) = s.links() {
        let moves = l.moves.clone();
        s.moves.splice(0..0, moves);
        s.job = None;
    }
}

/// Looks for the links that follow the moves there are, unless something
/// else is listed or changed.
fn start_links(app: &mut App, ctx: &egui::Context) {
    let s = &app.replace_files;
    if s.moves.is_empty() {
        return;
    }
    let busy = s.work.as_ref().is_some_and(|w| w.kind != Kind::Search);
    if busy || (s.open && s.unanswered() && s.links().is_none()) {
        return;
    }
    // one more file moved: all of it is looked at again
    keep_moves(&mut app.replace_files);
    stop(app);
    let moves = std::mem::take(&mut app.replace_files.moves);
    let links = Links::new(moves, &app.panels.folders);
    let mut search = Search::new(app, Job::Links(links));
    let job = search.job.clone();
    let open: Vec<PathBuf> = search.opened.docs.keys().cloned().collect();
    let s = &mut app.replace_files;
    s.forget_list();
    s.about = About::Links;
    s.job = Some(job.clone());
    s.step = None;
    // it opens when there are links to change
    s.open = false;
    work(
        app,
        ctx,
        Kind::Search,
        move || job.links().map(|l| l.list(&open)).unwrap_or_default(),
        |p: &PathBuf| p.as_path(),
        move |path, read| search.file(&path, read),
        |_| None,
    );
}

/// Replaces every match at once and waits for it: the next step of a macro
/// must find what it did. It is undone like any other.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_now(app: &mut App, ctx: &egui::Context, with: String, files: Where) {
    if app.replace_files.changing() {
        wait(app, ctx);
    }
    stop(app);
    start(app, ctx, with, files);
    if app.replace_files.work.is_none() {
        return;
    }
    wait(app, ctx);
    let s = &mut app.replace_files;
    s.open = false;
    let left_out = std::mem::take(&mut s.left_out);
    replace(app, ctx);
    // the window opens when there are some
    app.replace_files.left_out.extend(left_out);
    wait(app, ctx);
}

/// Waits until the work under way has ended.
#[cfg(not(target_arch = "wasm32"))]
fn wait(app: &mut App, ctx: &egui::Context) {
    while let Some(work) = &app.replace_files.work {
        match work.rx.recv() {
            Ok(msg) => handle(&mut app.replace_files, msg),
            Err(_) => finish(app, ctx),
        }
    }
}

/// Stops what is under way. A search is given up; of changes, those made
/// so far are kept, and can be undone.
fn stop(app: &mut App) {
    let s = &mut app.replace_files;
    if let Some(w) = &s.work {
        w.stop.store(true, Ordering::Relaxed);
        if w.kind == Kind::Search {
            s.work = None;
            s.stopped = true;
        }
    }
}

fn replace(app: &mut App, ctx: &egui::Context) {
    let untitled = crate::file_prefs::snapshot_mode(app);
    let s = &mut app.replace_files;
    let Some(job) = s.job.clone().filter(|_| s.work.is_none()) else {
        return;
    };
    let files = std::mem::take(&mut s.files);
    s.forget_list();
    s.changed = (0, 0);
    s.in_editor = 0;
    let (needle, moves) = match &*job {
        Job::Find(f) => (f.query.text.clone(), Vec::new()),
        Job::Links(l) => (l.title(), l.moves.clone()),
    };
    let head = Head {
        time: crate::cloud::now_ms(),
        needle: needle.clone(),
        moves: moves.clone(),
        structural: false,
    };
    let time = head.time;
    let log = Arc::new(Log::new(head, untitled));
    s.steps.push(Step {
        time,
        earlier: false,
        log: log.clone(),
        needle,
        files: Vec::new(),
        moves,
        structural: None,
    });
    let mut on_disk = Vec::new();
    // the log may wait for the credential store: in the background
    let mut in_tabs = Vec::new();
    for f in files.into_iter().filter(|f| f.ticked() > 0) {
        // it may have been opened or closed since the search
        match tab_with(app, &f.path).map(|tab| change_tab(tab, &f, &job)) {
            Some(Ok(undo)) => {
                let undo = undo.numbered(log.number());
                in_tabs.push(undo.clone());
                app.replace_files.in_editor += 1;
                handle(&mut app.replace_files, Msg::Changed(undo));
            }
            Some(Err(e)) => app.replace_files.left_out.push((f.name, e)),
            // it was closed without being saved, or its file is as it was
            None => on_disk.push(f),
        }
    }
    // they are all of the one folder that was searched
    #[cfg(not(target_arch = "wasm32"))]
    if on_disk.iter().any(|f: &FileChange| there::is(&f.path)) {
        let task = |file| there::Replacing {
            file,
            job: job.clone(),
            log: log.clone(),
        };
        let tasks = on_disk.into_iter().map(task).collect();
        let log = log.clone();
        launch(app, ctx, Kind::Replace, move |stop, progress, send| {
            in_tabs.iter().for_each(|u| log.add(u));
            there::change::<there::Replacing>(tasks, stop, progress, send);
        });
        return;
    }
    let first = log.clone();
    work_at_once(
        app,
        ctx,
        Kind::Replace,
        move || {
            in_tabs.iter().for_each(|u| first.add(u));
            on_disk
        },
        |f: &FileChange| f.path.as_path(),
        move |f: FileChange, read| {
            Some(match change_file(&f, &job, read(), Some(&log)) {
                Ok(undo) => Msg::Changed(undo),
                Err(e) => Msg::LeftOut(f.name, e),
            })
        },
        |left| Some(Msg::LeftOut(files_text(left.len()), STOPPED.into())),
    );
}

/// Takes back the last replacement, in all of its files.
fn undo(app: &mut App, ctx: &egui::Context) {
    let s = &mut app.replace_files;
    if s.work.is_some() {
        s.open = true;
        return;
    }
    let Some(step) = s.steps.pop() else {
        app.notify(ctx, "There is no replacement to undo");
        return;
    };
    let taken = |(from, _): &&Move| {
        nex_core::fs::exists(from) && !step.moves.iter().any(|(_, to)| same_but_case(from, to))
    };
    if let Some((from, _)) = step.moves.iter().find(taken) {
        let text = format!("Cannot undo the rename: there is a new {}", from.display());
        s.steps.push(step);
        app.notify(ctx, text);
        return;
    }
    let asked = std::mem::take(&mut s.asks);
    // what is listed and not answered yet comes after it
    keep_moves(s);
    s.about = match step.structural {
        Some(_) => About::Structural,
        None if step.moves.is_empty() => About::Files,
        None => About::Links,
    };
    s.open = true;
    s.forget_list();
    if step.earlier && !asked {
        s.done = Some(question(&step));
        s.asks = true;
        s.job = None;
        s.steps.push(step);
        return;
    }
    s.changed = (0, 0);
    s.in_editor = 0;
    // what is left to undo when it is stopped or the disk says no
    s.steps.push(Step {
        time: step.time,
        earlier: step.earlier,
        log: step.log,
        needle: step.needle,
        files: Vec::new(),
        moves: step.moves,
        structural: step.structural,
    });
    let mut on_disk = Vec::new();
    for u in step.files {
        match tab_of(app, &u).map(|tab| undo_tab(tab, &u)) {
            Some(Ok(())) => {
                app.replace_files.in_editor += 1;
                handle(&mut app.replace_files, Msg::Undone);
            }
            Some(Err(e)) => app.replace_files.left_out.push((u.name, e)),
            None if u.path.as_os_str().is_empty() => {
                let why = match u.tab {
                    Some(_) => "it was closed",
                    None => "it was closed or changed since",
                };
                app.replace_files.left_out.push((u.name, why.into()));
            }
            None => on_disk.push(u),
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    if on_disk.iter().any(|u: &Undo| there::is(&u.path)) {
        launch(app, ctx, Kind::Undo, move |stop, progress, send| {
            // documents of a server and others, which were open together
            let (on_server, here): (Vec<_>, Vec<_>) =
                on_disk.into_iter().partition(|u| there::is(&u.path));
            for u in here {
                let bytes = nex_core::fs::read(&u.path);
                send(undone(u, bytes));
            }
            there::change(on_server, stop, progress, send);
        });
        return;
    }
    work_at_once(
        app,
        ctx,
        Kind::Undo,
        move || on_disk,
        |u: &Undo| u.path.as_path(),
        |u, read| Some(undone(u, read())),
        |left| Some(Msg::NotUndone(left, STOPPED.into())),
    );
}

/// What the window asks before it undoes what an earlier run did.
fn question(step: &Step) -> String {
    let what = match step.moves.is_empty() {
        true => format!("the replacement of \"{}\"", head(&step.needle, 60)),
        false => format!("the rename of {} and its links", head(&step.needle, 60)),
    };
    format!(
        "Undo {what} in {}, made {}?",
        files_text(step.files.len()),
        crate::cloud::ago(step.time)
    )
}

/// What to add to the text about a replacement whose [`Log`] failed.
fn not_kept(why: Option<String>) -> String {
    why.map_or(String::new(), |why| {
        format!(". Undo it before you close NotepadEX if you need to: what is needed for that could not be stored ({why})")
    })
}

/// The log of a structural replacement that is about to be made.
pub(crate) fn structural_log(app: &App, needle: &str) -> Log {
    let head = Head {
        time: crate::cloud::now_ms(),
        needle: needle.to_string(),
        moves: Vec::new(),
        structural: true,
    };
    Log::new(head, crate::file_prefs::snapshot_mode(app))
}

/// Looks for the replacements of earlier runs, in the background.
#[cfg(not(target_arch = "wasm32"))]
pub fn startup(app: &mut App, ctx: &egui::Context) {
    let (tx, rx) = std::sync::mpsc::channel();
    app.replace_files.kept = Some(rx);
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        // the window that started this one may still be closing
        for wait in [0, 2, 5] {
            std::thread::sleep(std::time::Duration::from_secs(wait));
            let (found, held) = crate::undo_log::take_over();
            let any = !found.is_empty();
            for one in found {
                if tx.send(one).is_err() {
                    return;
                }
            }
            if any {
                ctx.request_repaint();
            }
            if !held {
                break;
            }
        }
    });
}

/// Takes the replacements of earlier runs that were found.
#[cfg(not(target_arch = "wasm32"))]
fn receive_kept(app: &mut App) {
    use std::sync::mpsc::TryRecvError;
    let s = &mut app.replace_files;
    // the work under way is about the last step, and so is a question
    if s.work.is_some() || s.asks {
        return;
    }
    let Some(rx) = &s.kept else { return };
    let mut cut_short = Vec::new();
    let mut any = false;
    loop {
        let found = match rx.try_recv() {
            Ok(found) => found,
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                s.kept = None;
                break;
            }
        };
        any = true;
        if found.cut_short {
            // told once
            let _ = found.log.done();
            cut_short.push(format!(
                "\"{}\" in {}",
                head(&found.head.needle, 60),
                files_text(found.files.len())
            ));
        }
        s.structural += u64::from(found.head.structural);
        s.steps.push(Step {
            time: found.head.time,
            earlier: true,
            log: Arc::new(found.log),
            needle: found.head.needle,
            files: found.files,
            moves: found.head.moves,
            structural: found.head.structural.then_some(s.structural),
        });
    }
    if any {
        s.steps.sort_by_key(|t| t.time);
        s.forget_oldest();
    }
    if !cut_short.is_empty() {
        app.dialogs.message(
            TITLE,
            format!(
                "NotepadEX was closed in the middle of a replacement, so only some of the files may be changed: {}. \
                 To take it back, choose Undo Replace in Files in the Search menu.",
                cut_short.join(", ")
            ),
        );
    }
}

fn handle(s: &mut ReplaceFiles, msg: Msg) {
    match msg {
        Msg::Found(f) => {
            s.listed += f.items.len();
            s.files.push(f);
            s.add_rows(s.files.len() - 1);
        }
        Msg::LeftOut(name, why) => s.left_out.push((name, why)),
        Msg::Changed(undo) => {
            s.changed.0 += undo.edits.len();
            s.changed.1 += 1;
            if let Some(step) = s.steps.last_mut() {
                step.files.push(undo);
            }
        }
        Msg::Unsure(undo, why) => {
            s.left_out.push((undo.name.clone(), why));
            if let Some(step) = s.steps.last_mut() {
                step.files.push(undo);
            }
        }
        Msg::Undone => s.changed.1 += 1,
        Msg::NotUndone(files, why) => {
            let name = match &files[..] {
                [one] => one.name.clone(),
                many => files_text(many.len()),
            };
            s.left_out.push((name, why));
            if let Some(step) = s.steps.last_mut() {
                step.files.extend(files);
            }
        }
    }
}

/// The work under way has ended.
fn finish(app: &mut App, ctx: &egui::Context) {
    let s = &mut app.replace_files;
    let Some(work) = s.work.take() else { return };
    let mut failed = None;
    if let Some(t) = s.steps.last() {
        let left = || t.files.iter().map(|u| u.number).collect();
        match work.kind {
            Kind::Search => {}
            _ if t.files.is_empty() => t.log.remove(),
            Kind::Undo => t.log.left(left()),
            Kind::Replace => failed = t.log.done(),
        }
    }
    // the links are as they were: so are the names
    let back = match s.steps.last_mut() {
        Some(t) if work.kind == Kind::Undo && t.files.is_empty() => std::mem::take(&mut t.moves),
        _ => Vec::new(),
    };
    let renamed = !back.is_empty();
    if renamed {
        move_back(app, back);
    }
    let s = &mut app.replace_files;
    let (matches, files) = s.changed;
    let links = renamed || s.steps.last().is_some_and(|t| !t.moves.is_empty());
    let needle = head(s.steps.last().map_or("", |t| &t.needle), 40);
    if work.kind != Kind::Search {
        if s.steps.last().is_some_and(|t| t.files.is_empty()) {
            s.steps.pop();
        }
        s.forget_oldest();
    }
    let mut text = match work.kind {
        Kind::Search => {
            s.searched = work.progress.done.load(Ordering::Relaxed);
            if s.links().is_some() {
                s.open = !s.files.is_empty() || !s.left_out.is_empty();
                if !s.open {
                    s.job = None;
                }
            }
            return;
        }
        Kind::Replace if links => {
            crate::said!("Updated {} in {}", links_text(matches), files_text(files))
        }
        Kind::Undo if renamed => {
            format!("Undid the rename and its links in {}", files_text(files))
        }
        Kind::Undo if links => format!(
            "Undid the links in {}. The new name stays until the rest is undone",
            files_text(files)
        ),
        Kind::Replace => crate::said!(
            "Replaced {} in {}",
            matches_text(matches),
            files_text(files)
        ),
        Kind::Undo => format!(
            "Undid the replacement of \"{needle}\" in {}",
            files_text(files)
        ),
    };
    text += &match s.in_editor {
        0 => String::new(),
        n if n == files => ". Not saved yet: open documents are changed in the editor".into(),
        1 => ". 1 of them is open and not saved yet".into(),
        n => format!(". {n} of them are open and not saved yet"),
    };
    text += &not_kept(failed);
    let title = if links { LINKS_TITLE } else { s.about.title() };
    s.done = Some(text.clone());
    if !s.left_out.is_empty() {
        text += ". Some files were left out";
        // that is not to be missed
        s.open = true;
    }
    app.notify(ctx, format!("{title}: {text}"));
}

/// Whether they are one file where case does not count.
fn same_but_case(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// Gives moved files their earlier names. Links that could not be undone
/// (their note was changed since) are then listed.
fn move_back(app: &mut App, moves: Vec<Move>) {
    crate::saving::wait_all(app);
    let missed = !app.replace_files.left_out.is_empty();
    for (i, (from, to)) in moves.iter().enumerate().rev() {
        match nex_core::fs::rename(to, from) {
            Ok(()) if missed => crate::folder_ops::moved(app, to, from),
            Ok(()) => crate::folder_ops::follow(app, to, from),
            Err(e) => {
                let s = &mut app.replace_files;
                s.left_out.push((to.display().to_string(), e.to_string()));
                // its links are those of the old name now
                s.moves.extend_from_slice(&moves[..=i]);
                break;
            }
        }
    }
    app.panels.watch.invalidate();
    crate::wiki::rescan_soon(app);
}

const STOPPED: &str = "you stopped before";

fn plural(n: usize, one: &str, many: &str) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    format!("{out} {}", if n == 1 { one } else { many })
}

fn matches_text(n: usize) -> String {
    plural(n, "match", "matches")
}

fn links_text(n: usize) -> String {
    plural(n, "link", "links")
}

fn files_text(n: usize) -> String {
    plural(n, "file", "files")
}

/// Takes what the background has sent, for a few milliseconds a frame.
#[cfg(not(target_arch = "wasm32"))]
fn receive(app: &mut App, ctx: &egui::Context) {
    use std::sync::mpsc::TryRecvError;
    let started = std::time::Instant::now();
    loop {
        let s = &mut app.replace_files;
        let Some(work) = &s.work else { return };
        match work.rx.try_recv() {
            Err(TryRecvError::Disconnected) => {
                finish(app, ctx);
                return;
            }
            Ok(msg) => handle(s, msg),
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
        }
        if started.elapsed().as_millis() > 8 {
            ctx.request_repaint();
            return;
        }
    }
}

/// Opens the file of a change and selects the match.
fn go_to(app: &mut App, file: usize, item: usize) {
    let Some(f) = app.replace_files.files.get(file) else {
        return;
    };
    let Some(i) = f.items.get(item) else { return };
    let (path, at, line, was) = (f.path.clone(), i.at.clone(), i.line, f.stamp);
    let target = path.clone();
    app.open_path_then(&path, move |app| {
        if app.tab().doc.path.as_deref() != Some(&target) {
            return;
        }
        let tab = app.tab();
        let text = tab.doc.text();
        if stamp(&text) == was {
            let at = to_chars(&text, &[at.start, at.end]);
            tab.doc.select(at[0], at[1]);
        } else {
            let start = tab
                .doc
                .line_start(line.min(tab.doc.len_lines().saturating_sub(1)));
            tab.doc.select(start, start);
        }
        tab.view.reveal_caret = true;
    });
}

// ----- the window -----------------------------------------------------------

enum Act {
    Replace,
    Stop,
    Undo,
    Close,
    GoTo(usize, usize),
    Relist,
}

struct Look {
    font: FontId,
    dark: bool,
    dim: Color32,
    text: Color32,
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if id == CMD_UNDO {
        // a question is asked again, not answered by the command
        app.replace_files.asks = false;
        undo(app, ctx);
    }
}

pub fn frame(app: &mut App, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        receive(app, ctx);
        receive_kept(app);
    }
    start_links(app, ctx);
    if !app.replace_files.open {
        return;
    }
    let look = Look {
        font: app.settings.font_style.font(
            ctx.global_style().text_styles[&egui::TextStyle::Body].size,
            false,
        ),
        dark: app.theme.is_dark(),
        dim: app.theme.dim_text,
        text: app.theme.text,
    };
    let mut s = std::mem::take(&mut app.replace_files);
    let mut open = true;
    let mut act = None;
    let style = ctx.global_style();
    let frame = if crate::os_window::native(ctx) {
        egui::Frame::central_panel(&style)
            .fill(style.visuals.window_fill)
            .inner_margin(10)
    } else {
        egui::Frame::window(&style)
    };
    let title = s.about.title();
    let mut spec = crate::os_window::Spec::new("replace-files", title, egui::vec2(760.0, 520.0));
    spec.resizable = true;
    let (_, shown) = crate::os_window::show(ctx, spec, &mut open, frame, |ui| {
        window(ui, &mut s, &look, &mut act)
    });
    app.replace_files = s;
    if shown.escape || matches!(act, Some(Act::Close)) {
        open = false;
    }
    match act {
        Some(Act::Replace) => {
            if let Some(step) = app.replace_files.step.take() {
                app.macros.record_find(step);
            }
            replace(app, ctx);
        }
        Some(Act::Stop) => stop(app),
        Some(Act::Undo) => undo(app, ctx),
        Some(Act::GoTo(f, i)) => go_to(app, f, i),
        Some(Act::Relist) => app.replace_files.relist(),
        Some(Act::Close) | None => {}
    }
    if !open {
        let s = &mut app.replace_files;
        s.open = false;
        // changes under way go on, and the status bar tells how they went
        if !s.changing() {
            stop(app);
            app.replace_files.forget_list();
            app.replace_files.job = None;
        }
    }
}

fn window(ui: &mut Ui, s: &mut ReplaceFiles, look: &Look, act: &mut Option<Act>) {
    let kind = s.work.as_ref().map(|w| w.kind);
    let listing = kind == Some(Kind::Search) || (kind.is_none() && s.done.is_none());
    if let Some(job) = s.job.as_ref().filter(|_| listing) {
        let quoted = |t: &str| format!("\"{}\"", head(t, 60));
        let what = match &**job {
            Job::Links(l) => format!("Update the links to {}", l.title()),
            Job::Find(f) if f.with.is_empty() => {
                crate::said!("Delete {} in {}", quoted(&f.query.text), s.place)
            }
            Job::Find(f) => format!(
                "Replace {} with {} in {}",
                quoted(&f.query.text),
                quoted(&f.with),
                s.place
            ),
        };
        ui.add(egui::Label::new(egui::RichText::new(what).strong()).truncate());
    }
    let total: usize = s.files.iter().map(|f| f.count).sum();
    let links = s.links().is_some();
    let count = if links { links_text } else { matches_text };
    let found = format!("{} in {}", count(total), files_text(s.files.len()));
    ui.horizontal(|ui| {
        if let Some(w) = &s.work {
            ui.busy();
            let done = w.progress.done.load(Ordering::Relaxed);
            let of = match w.progress.total.load(Ordering::Relaxed) {
                0 => String::new(),
                total => format!(" {} of {}", plural(done, "", "").trim(), files_text(total)),
            };
            ui.label(match w.kind {
                Kind::Search if of.is_empty() => "Listing the files...".to_string(),
                Kind::Search => crate::said!("Searching...{of}, {found}"),
                Kind::Replace => crate::said!("Replacing...{of}"),
                Kind::Undo => crate::said!("Undoing...{of}"),
            });
        } else {
            let text = match &s.done {
                Some(done) => done.clone(),
                None if s.stopped => {
                    format!("Stopped. {found} so far: files after them are not listed")
                }
                None => format!("{found} ({} searched)", files_text(s.searched)),
            };
            crate::a11y::announce_change(ui.ctx(), "replace-files", &text);
            ui.add(egui::Label::new(text).wrap());
        }
    });
    let (n, files) = s.ticked();
    ui.horizontal(|ui| {
        if s.done.is_none() && kind.is_none_or(|k| k == Kind::Search) {
            let verb = if links { "Update" } else { "Replace" };
            let text = match n {
                0 => verb.to_string(),
                n => format!("{verb} {} in {}", count(n), files_text(files)),
            };
            let ready = n > 0 && kind.is_none();
            if ui
                .add_enabled(ready, egui::Button::new(text))
                .on_hover_text("Make the ticked changes")
                .clicked()
            {
                *act = Some(Act::Replace);
            }
        }
        if s.done.is_some() && s.can_undo() {
            let what = match s.steps.last() {
                Some(t) if !t.moves.is_empty() => {
                    "Take back the links and the new name or place of the file".to_string()
                }
                t => format!(
                    "Take back the replacement of \"{}\" in all its files",
                    head(t.map_or("", |t| &t.needle), 40)
                ),
            };
            if ui
                .button("Undo")
                .on_hover_text(format!("{what}. Also: Search > {}", s.undo_title()))
                .clicked()
            {
                *act = Some(Act::Undo);
            }
        }
        if kind.is_some() && ui.button("Stop").clicked() {
            *act = Some(Act::Stop);
        }
        let leave = links && listing;
        let close = if leave { "Leave Links" } else { "Close" };
        if ui.button(close).clicked() {
            *act = Some(Act::Close);
        }
    });
    if s.done.is_none() && !s.files.is_empty() {
        let mut note = String::new();
        if s.files.iter().any(|f| !f.open) {
            note += if crate::platform::IS_WEB {
                "Files that are not open are saved at once. You can undo this until NotepadEX is closed."
            } else {
                "Files that are not open are saved at once. You can undo this for 30 days, also after a restart."
            };
        }
        if s.files.iter().any(|f| f.open) {
            note += " Open documents are changed in the editor and not saved.";
        }
        ui.add(egui::Label::new(egui::RichText::new(note.trim()).weak()).wrap());
    }
    if !s.left_out.is_empty() {
        let title = crate::said!("Left out ({})", s.left_out.len());
        egui::CollapsingHeader::new(title)
            .id_salt("replace-files-left-out")
            .default_open(s.done.is_some())
            .show(ui, |ui| {
                let height = ui.text_style_height(&egui::TextStyle::Body);
                egui::ScrollArea::both()
                    .id_salt("replace-files-left-out-list")
                    .max_height(110.0)
                    .auto_shrink([false, true])
                    .show_rows(ui, height, s.left_out.len(), |ui, rows| {
                        for (name, why) in &s.left_out[rows] {
                            ui.add(egui::Label::new(format!("{name}: {why}")).extend());
                        }
                    });
            });
    }
    if listing {
        ui.separator();
        list(ui, s, look, act);
    }
}

fn list(ui: &mut Ui, s: &mut ReplaceFiles, look: &Look, act: &mut Option<Act>) {
    let height = ui.fonts_mut(|f| f.row_height(&look.font)).max(16.0) + 2.0;
    let widest = s
        .files
        .iter()
        .filter_map(|f| f.items.last())
        .map(|i| i.line);
    let digits = (widest.max().unwrap_or(0) + 1).to_string().len().max(3);
    let char_width = ui.fonts_mut(|f| f.glyph_width(&look.font, '0'));
    let gutter = 26.0 + char_width * (digits + 1) as f32;
    // the line, and what changes in it
    let tint = |after: bool, strong: bool| {
        let (r, g, b, a) = match (after, look.dark) {
            (false, true) => (0xE0, 0x50, 0x50, 0x30),
            (false, false) => (0xE0, 0x30, 0x30, 0x1C),
            (true, true) => (0x40, 0xC0, 0x60, 0x28),
            (true, false) => (0x20, 0xA0, 0x40, 0x1A),
        };
        Color32::from_rgba_unmultiplied(r, g, b, if strong { a * 2 } else { a })
    };
    let links = s.links().is_some();
    let count = if links { links_text } else { matches_text };
    let verb = if links { "Update" } else { "Replace" };
    let ReplaceFiles { files, rows, .. } = s;
    egui::ScrollArea::both()
        .id_salt("replace-files-list")
        .auto_shrink([false, false])
        .show_rows(ui, height, rows.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for row in &rows[range] {
                let (file, item, line, after) = match *row {
                    Row::File(k) => {
                        file_row(ui, &mut files[k], height, count, act);
                        continue;
                    }
                    Row::Rest(k) => {
                        let f = &mut files[k];
                        let more = plural(f.hidden(), "more change", "more changes");
                        ui.horizontal(|ui| {
                            ui.set_height(height);
                            ui.add_space(4.0);
                            ui.checkbox(&mut f.rest, format!("{more} in this file, not listed"));
                        });
                        continue;
                    }
                    Row::Before(k, i, l) => (k, i, l, false),
                    Row::After(k, i, l) => (k, i, l, true),
                };
                let f = &mut files[file];
                let it = &f.items[item];
                let piece = &if after { &it.after } else { &it.before }[line];
                let galley = {
                    let format = |background| egui::TextFormat {
                        font_id: look.font.clone(),
                        color: look.text,
                        background,
                        ..Default::default()
                    };
                    let mut job = egui::text::LayoutJob::default();
                    let Range { start, end } = piece.mark;
                    job.append(&piece.text[..start], 0.0, format(Color32::TRANSPARENT));
                    job.append(&piece.text[start..end], 0.0, format(tint(after, true)));
                    job.append(&piece.text[end..], 0.0, format(Color32::TRANSPARENT));
                    job.wrap.max_width = f32::INFINITY;
                    ui.fonts_mut(|f| f.layout_job(job))
                };
                let width = (gutter + 16.0 + galley.size().x).max(ui.available_width());
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
                let p = ui.painter();
                p.rect_filled(rect, 0.0, tint(after, false));
                if resp.hovered() {
                    p.rect_filled(rect, 0.0, look.dim.gamma_multiply(0.15));
                }
                let y = rect.center().y;
                let x = rect.left() + gutter;
                let number = it.line + line + 1;
                if !after {
                    p.text(
                        egui::pos2(x, y),
                        Align2::RIGHT_CENTER,
                        number,
                        look.font.clone(),
                        look.dim,
                    );
                }
                let sign = if after { "+" } else { "-" };
                p.text(
                    egui::pos2(x + 4.0, y),
                    Align2::LEFT_CENTER,
                    sign,
                    look.font.clone(),
                    look.text,
                );
                p.galley(
                    egui::pos2(x + 16.0, y - galley.size().y / 2.0),
                    galley,
                    look.text,
                );
                crate::a11y::item(&resp, &format!("{number}: {sign} {}", piece.text), false);
                let mut on_box = false;
                if !after && line == 0 {
                    let mut on = !f.unticked.contains(&item);
                    let place = egui::Rect::from_min_size(
                        rect.min + egui::vec2(4.0, 0.0),
                        egui::vec2(20.0, height),
                    );
                    let r = ui.place(place, egui::Checkbox::without_text(&mut on));
                    crate::a11y::rename(&r, &crate::said!("{verb} in line {number}"));
                    on_box = r.hovered();
                    if r.changed() {
                        if on {
                            f.unticked.remove(&item);
                        } else {
                            f.unticked.insert(item);
                        }
                    }
                }
                if resp.clicked() && !on_box {
                    *act = Some(Act::GoTo(file, item));
                }
            }
        });
}

fn file_row(
    ui: &mut Ui,
    f: &mut FileChange,
    height: f32,
    count: fn(usize) -> String,
    act: &mut Option<Act>,
) {
    ui.horizontal(|ui| {
        ui.set_height(height);
        let arrow = if f.collapsed { "▶" } else { "▼" };
        let r = ui.add(egui::Button::new(arrow).frame(false).small());
        crate::a11y::button(&r, "Fold");
        if r.clicked() {
            f.collapsed = !f.collapsed;
            *act = Some(Act::Relist);
        }
        let ticked = f.ticked();
        let mut all = ticked == f.count;
        let some = !all && ticked > 0;
        let r = ui.add(egui::Checkbox::without_text(&mut all).indeterminate(some));
        crate::a11y::rename(&r, &f.name);
        if r.changed() {
            f.tick_all(all);
        }
        let open = if f.open { ", open" } else { "" };
        let text = format!("{} ({}{open})", f.name, count(f.count));
        ui.add(egui::Label::new(egui::RichText::new(text).strong()).extend());
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::find::Mode;

    fn job(text: &str, with: &str, mode: Mode) -> Arc<Job> {
        let query = Query {
            text: text.into(),
            mode,
            match_case: true,
            ..Default::default()
        };
        Arc::new(Job::Find(Finding {
            re: query.regex().unwrap(),
            query,
            with: with.into(),
        }))
    }

    fn search(job: &Arc<Job>) -> Search {
        Search {
            job: job.clone(),
            opened: Opened {
                docs: HashMap::new(),
                names: HashSet::new(),
            },
            listed: 0,
            seen: HashSet::new(),
            copies: PathBuf::from("/no copies"),
        }
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nex-replace-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        nex_core::fs::canonicalize(&dir).unwrap()
    }

    fn find(s: &mut Search, path: &Path) -> Option<FileChange> {
        match s.file(path, || std::fs::read(path)) {
            Some(Msg::Found(f)) => Some(f),
            _ => None,
        }
    }

    fn why(m: Option<Msg>) -> String {
        match m {
            Some(Msg::LeftOut(_, why)) => why,
            _ => panic!("not left out"),
        }
    }

    #[test]
    fn edits_go_there_and_back() {
        for (find, with, mode, text, new) in [
            ("ab", "é", Mode::Normal, "ab xx abab", "é xx éé"),
            (r"(\w)=(\w)", "$2=$1", Mode::Regex, "a=b, é=c", "b=a, c=é"),
            ("^", "> ", Mode::Regex, "a\r\nb", "> a\r\n> b"),
            (r"\n", "", Mode::Extended, "a\nb\n", "ab"),
        ] {
            let edits = job(find, with, mode).edits(Path::new(""), text).unwrap();
            let (out, back) = make(text, &edits);
            assert_eq!(out, new);
            assert_eq!(make(&out, &back).0, text);
        }
    }

    #[test]
    fn an_expression_that_gives_up_is_an_error() {
        let j = job(r"(a+)+(?=b)\1c", "", Mode::Regex);
        assert!(j.edits(Path::new(""), &"a".repeat(60)).is_err());
    }

    #[test]
    fn lists_the_lines_that_change() {
        let j = job(r"b\r?\nc", "X\\nY", Mode::Regex);
        let text = "one\n\ta b\r\nc d\nb\nc";
        let list = items(text, &j.edits(Path::new(""), text).unwrap(), 10);
        let show = |p: &[Piece]| -> Vec<String> {
            p.iter()
                .map(|p| {
                    let (a, b) = (p.mark.start, p.mark.end);
                    format!("{}[{}]{}", &p.text[..a], &p.text[a..b], &p.text[b..])
                })
                .collect()
        };
        assert_eq!(list.len(), 2);
        assert_eq!((list[0].line, list[1].line), (1, 3));
        assert_eq!(show(&list[0].before), ["    a [b]", "[c] d"]);
        assert_eq!(show(&list[0].after), ["    a [X]", "[Y] d"]);
        // a long line is cut around the match
        let long = format!("{}b\nc{}", "é".repeat(500), "x".repeat(500));
        let list = items(&long, &j.edits(Path::new(""), &long).unwrap(), 10);
        assert_eq!(list[0].before[0].text.chars().count(), SHOWN.0 + 2);
        assert_eq!(list[0].before[1].text.chars().count(), SHOWN.2 + 2);
    }

    #[test]
    fn only_ticked_changes_and_byte_for_byte_undo() {
        let dir = folder("undo");
        let j = job("cat", "dog", Mode::Normal);
        let files: [(&str, &[u8], &[u8]); 3] = [
            (
                "bom.txt",
                b"\xEF\xBB\xBFcat\r\ncat\ncat",
                b"\xEF\xBB\xBFdog\r\ncat\ndog",
            ),
            ("ansi.txt", b"caf\xE9 cat cat cat", b"caf\xE9 dog cat dog"),
            ("plain.txt", b"cat cat cat\n", b"dog cat dog\n"),
        ];
        for (name, old, new) in files {
            let path = dir.join(name);
            std::fs::write(&path, old).unwrap();
            let mut f = find(&mut search(&j), &path).unwrap();
            assert_eq!(f.ticked(), 3);
            f.unticked.insert(1);
            assert_eq!(f.ticked(), 2);
            let undo = change_file(&f, &j, std::fs::read(&path), None).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), new, "{name}");
            assert!(undo_file(&undo, std::fs::read(&path)).is_ok());
            assert_eq!(std::fs::read(&path).unwrap(), old, "{name}");
            // again: nothing to do
            assert!(undo_file(&undo, std::fs::read(&path)).is_ok());
            assert_eq!(std::fs::read(&path).unwrap(), old, "{name}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn what_changed_since_is_left_alone() {
        let dir = folder("since");
        let path = dir.join("a.txt");
        std::fs::write(&path, "cat").unwrap();
        let j = job("cat", "dog", Mode::Normal);
        let f = find(&mut search(&j), &path).unwrap();
        std::fs::write(&path, "cat, mine").unwrap();
        assert!(change_file(&f, &j, std::fs::read(&path), None).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"cat, mine");
        std::fs::write(&path, "cat").unwrap();
        let undo = change_file(&f, &j, std::fs::read(&path), None).unwrap();
        std::fs::write(&path, "dog, mine").unwrap();
        let e = undo_file(&undo, std::fs::read(&path)).unwrap_err();
        assert!(!e.again);
        assert_eq!(std::fs::read(&path).unwrap(), b"dog, mine");
        // a file that is gone may come back
        std::fs::remove_file(&path).unwrap();
        assert!(undo_file(&undo, std::fs::read(&path)).unwrap_err().again);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn what_would_be_lost_is_left_out() {
        let dir = folder("lost");
        let write = |n: &str, b: &[u8]| {
            let p = dir.join(n);
            std::fs::write(&p, b).unwrap();
            p
        };
        let j = job("cat", "\u{732B}", Mode::Normal);
        let mut s = search(&j);
        // UTF-8 with a BOM and a byte that is none
        let broken = write("broken.txt", b"\xEF\xBB\xBFcat \xFF");
        assert!(why(s.file(&broken, || std::fs::read(&broken))).contains("no text"));
        // a cat that ANSI cannot write
        let ansi = write("ansi.txt", b"caf\xE9 cat");
        let f = find(&mut s, &ansi).unwrap();
        let e = change_file(&f, &j, std::fs::read(&ansi), None)
            .err()
            .unwrap();
        assert!(e.contains("encoding"), "{e}");
        assert_eq!(std::fs::read(&ansi).unwrap(), b"caf\xE9 cat");
        // passed over without a word
        let binary = write("a.bin", b"cat\0");
        assert!(s.file(&binary, || std::fs::read(&binary)).is_none());
        let locked = write("locked.txt", b"cat");
        let mut p = std::fs::metadata(&locked).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(&locked, p.clone()).unwrap();
        assert!(why(s.file(&locked, || std::fs::read(&locked))).contains("protected"));
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(false);
        std::fs::set_permissions(&locked, p).unwrap();
        // the same file by another name
        #[cfg(unix)]
        {
            let link = dir.join("link.txt");
            std::os::unix::fs::symlink(&ansi, &link).unwrap();
            assert!(s.file(&link, || std::fs::read(&link)).is_none());
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
