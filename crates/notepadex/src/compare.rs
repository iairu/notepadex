//! Beyond Notepad++: comparing two texts side by side, as Zed's diff view
//! (`zed --diff old new`, "Diff Clipboard with Selection") and VS Code's
//! diff editor do. View > Compare puts a document beside its saved file,
//! another open document, the clipboard, a file, or its last commit; the
//! command line's `--diff old new` (or `-compare`) opens one at start.
//!
//! The tab's editor gives way to two, the other text on the left and the
//! document on the right (Swap Sides turns them round), with the lines
//! aligned: removed lines red on the left, added lines green on the right,
//! changed lines on both sides with the changed words picked out, and
//! hatched gaps where one side has no line. A block that is only somewhere
//! else now is violet on both sides, and says where it went. A ruler at the
//! right edge marks every change. Next / Previous Change (Alt+Down /
//! Alt+Up) step through them, and the arrow between the columns copies a
//! change's lines from the other text into the document. Ignore Whitespace
//! and Ignore Case change what counts as a change.
//!
//! Both sides are ordinary editors ([`crate::editor`]): typing, undo,
//! completion and selecting work in them, and the comparison follows. The
//! document's side is the tab's own editor. The other side edits the other
//! open document; a file that is not open opens in a tab behind the
//! comparison with the first change. What cannot be written to (the saved
//! file, the clipboard, a commit) can be selected and copied. Undo, Save
//! and the rest of the Edit menu go to the side with the keyboard
//! ([`run_beside`]).
//!
//! Two long texts are compared on another thread ([`Job`]). Until it is
//! done the last comparison is shown, brought to the lines the texts have
//! by then ([`Diff::follow`]), so typing never waits and the sides stay
//! lined up.

use crate::app::App;
use crate::editor::ViewState;
use egui::{pos2, vec2, Color32, FontId, Rect, Sense, Stroke, Ui, Vec2};
use nex_core::{Change, Document, FrozenText, TextState};
use std::collections::{BTreeMap, HashMap};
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

/// Whether a command compares with one of the open documents.
pub fn is_document(id: i32) -> bool {
    (CMD_COMPARE_DOC..CMD_COMPARE_DOC_END).contains(&id)
}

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
    /// A removed line that was added elsewhere, or an added one that was
    /// removed elsewhere: its line on the other side.
    pub moved: Option<usize>,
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
    /// Lines that are on both sides, in another place.
    pub moved: usize,
}

impl Diff {
    /// The row of a line of the right side (true) or the left.
    fn row_of(&self, right: bool, line: usize) -> Option<usize> {
        let of = |r: &Row| if right { r.right } else { r.left };
        self.rows.iter().position(|r| of(r) == Some(line))
    }

    fn hunk_at(&self, row: usize) -> Option<usize> {
        self.hunks.iter().position(|h| h.rows.contains(&row))
    }

    /// The hunks and the counts of `rows`.
    fn of(rows: Vec<Row>) -> Diff {
        let mut d = Diff::default();
        let mut open: Option<Hunk> = None;
        // the lines the next row can have
        let (mut left, mut right) = (0, 0);
        for (i, r) in rows.iter().enumerate() {
            let before = (left, right);
            left = r.left.map_or(left, |l| l + 1);
            right = r.right.map_or(right, |l| l + 1);
            if r.kind == Kind::Same {
                d.hunks.extend(open.take());
                continue;
            }
            let one = usize::from(r.moved.is_none());
            if r.left.is_some() {
                d.removed += one;
                d.moved += 1 - one;
            }
            if r.right.is_some() {
                d.added += one;
            }
            let h = open.get_or_insert(Hunk {
                rows: i..i,
                left: before.0..before.0,
                right: before.1..before.1,
            });
            h.rows.end = i + 1;
            h.left.end = left;
            h.right.end = right;
        }
        d.hunks.extend(open);
        d.rows = rows;
        d
    }

    /// The diff for the time until the texts are compared again, after
    /// `change` of the right side (true) or the left: every line keeps its
    /// place beside the other side's, a new one has none there. None when
    /// no line came or went.
    fn follow(&self, right: bool, change: &Change) -> Option<Diff> {
        let (start, old, new) = (
            change.start_point,
            change.old_end_point,
            change.new_end_point,
        );
        // whole lines, or the end of a line and what follows it
        let whole = start.1 == 0 && old.1 == 0 && new.1 == 0;
        let from = start.0 + usize::from(!whole);
        let old_end = old.0 + usize::from(!whole);
        let new_end = new.0 + usize::from(!whole);
        if old_end == new_end {
            return None;
        }
        let kept = old_end.min(new_end);
        let now = |line: usize| {
            if line < kept {
                Some(line)
            } else if line < old_end {
                None
            } else {
                Some(line - old_end + new_end)
            }
        };
        let kind = if right { Kind::Added } else { Kind::Removed };
        let mut fresh = (from.max(kept)..new_end).map(|line| Row {
            left: (!right).then_some(line),
            right: right.then_some(line),
            kind,
            left_marks: Vec::new(),
            right_marks: Vec::new(),
            moved: None,
        });
        let mut rows = Vec::with_capacity(self.rows.len() + fresh.len());
        for row in &self.rows {
            let line = if right { row.right } else { row.left };
            if line.is_some_and(|l| l >= old_end) {
                rows.extend(&mut fresh);
            }
            let mut row = row.clone();
            if line.is_none() {
                // it may have moved to one of these lines
                row.moved = row.moved.and_then(now);
            } else {
                let line = line.and_then(now);
                if right {
                    row.right = line;
                } else {
                    row.left = line;
                }
                if line.is_none() {
                    if row.left.is_none() && row.right.is_none() {
                        continue;
                    }
                    row.kind = if right { Kind::Removed } else { Kind::Added };
                }
            }
            rows.push(row);
        }
        rows.extend(fresh);
        Some(Diff::of(rows))
    }
}

/// The character that ends the lines of a text: `\r` in one that has only
/// those (old Mac files), as [`Document`] has it.
fn line_break(text: &str) -> char {
    if text.contains('\r') && !text.contains('\n') {
        '\r'
    } else {
        '\n'
    }
}

/// The lines of a text, without their line endings.
pub fn lines(text: &str) -> Vec<&str> {
    let mut out: Vec<&str> = text
        .split(line_break(text))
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

/// How long a diff may look for the shortest answer.
const DEADLINE: std::time::Duration = std::time::Duration::from_millis(200);

/// Letters and digits a block needs to count as moved, as `git diff
/// --color-moved` asks: a lone `}` or `return;` is anywhere.
const MOVED_CHARS: usize = 20;

/// The blocks of removed lines that were added elsewhere: each removed line
/// with the added one, and the other way round. `ids` say which lines are
/// equal, `text` is the left side's.
fn moves(
    ops: &[similar::DiffOp],
    text: &[String],
    left: &[u32],
    right: &[u32],
) -> (HashMap<usize, usize>, HashMap<usize, usize>) {
    let (mut to, mut from) = (HashMap::new(), HashMap::new());
    let mut removed = vec![false; left.len()];
    let mut added = vec![false; right.len()];
    let mut places: HashMap<u32, Vec<usize>> = HashMap::new();
    for op in ops {
        let (tag, l, r) = op.as_tag_tuple();
        if tag == similar::DiffTag::Equal {
            continue;
        }
        removed[l].fill(true);
        added[r.clone()].fill(true);
        for j in r {
            places.entry(right[j]).or_default().push(j);
        }
    }
    let weight = |i: usize| text[i].chars().filter(|c| c.is_alphanumeric()).count();
    // enough for any real text; the same line over and over is not one
    let mut steps = 4_000_000usize;
    let mut i = 0;
    while i < left.len() && steps > 0 {
        let mut best = (0, 0);
        let start = removed[i] && !text[i].trim().is_empty();
        for &j in places.get(&left[i]).filter(|_| start).into_iter().flatten() {
            let n = (0..left.len() - i)
                .take_while(|&k| {
                    let r = j + k;
                    r < right.len() && removed[i + k] && added[r] && left[i + k] == right[r]
                })
                .count();
            steps = steps.saturating_sub(n + 1);
            if n > best.1 {
                best = (j, n);
            }
            if steps == 0 {
                break;
            }
        }
        let (j, n) = best;
        if n > 0 && (i..i + n).map(weight).sum::<usize>() >= MOVED_CHARS {
            for k in 0..n {
                to.insert(i + k, j + k);
                from.insert(j + k, i + k);
                added[j + k] = false;
            }
            // the `}` that ends a moved function is often paired with
            // another one: the lines at both ends belong to it too
            let below = |k: usize| Some((i + n + k, j + n + k));
            let above = |k: usize| i.checked_sub(k + 1).zip(j.checked_sub(k + 1));
            for at in [&below as &dyn Fn(usize) -> Option<(usize, usize)>, &above] {
                for (l, r) in (0..3).map_while(at) {
                    let (out, in_) = (removed.get(l), added.get(r));
                    let (Some(&out), Some(&in_)) = (out, in_) else {
                        break;
                    };
                    let free = !to.contains_key(&l) && !from.contains_key(&r);
                    let other = left[l] != right[r] || text[l].trim().is_empty();
                    if !free || !(out || in_) || other {
                        break;
                    }
                    if out {
                        to.insert(l, r);
                    }
                    if in_ {
                        from.insert(r, l);
                        added[r] = false;
                    }
                }
            }
            i += n;
            while to.contains_key(&i) {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    (to, from)
}

/// The rows of `left` against `right`.
pub fn diff(left: &str, right: &str, o: Options) -> Diff {
    let a = lines(left);
    let b = lines(right);
    let na: Vec<String> = a.iter().map(|l| normalize(l, o)).collect();
    let nb: Vec<String> = b.iter().map(|l| normalize(l, o)).collect();
    // equal lines as equal numbers: quicker to compare
    let mut known: HashMap<&str, u32> = HashMap::new();
    let mut ids: [Vec<u32>; 2] = Default::default();
    for (ids, lines) in ids.iter_mut().zip([&na, &nb]) {
        for l in lines {
            let next = known.len() as u32;
            ids.push(*known.entry(l).or_insert(next));
        }
    }
    let [ia, ib] = &ids;
    // it is made again while typing: two long texts with little in common
    // are not worth waiting for the shortest answer
    let deadline = similar::Instant::now().checked_add(DEADLINE);
    let ops = similar::capture_diff_slices_deadline(similar::Algorithm::Myers, ia, ib, deadline);
    let (moved_to, moved_from) = moves(&ops, &na, ia, ib);
    let mut rows = Vec::with_capacity(a.len().max(b.len()));
    let row = |left, right, kind| Row {
        left,
        right,
        kind,
        left_marks: Vec::new(),
        right_marks: Vec::new(),
        moved: None,
    };
    for op in ops {
        let (tag, ar, br) = op.as_tag_tuple();
        if tag == similar::DiffTag::Equal {
            for (i, j) in ar.zip(br) {
                rows.push(row(Some(i), Some(j), Kind::Same));
            }
            continue;
        }
        // lines side by side as far as both have some; the moved ones stand
        // by themselves
        let (mut i, mut j) = (ar.start, br.start);
        while i < ar.end || j < br.end {
            let to = moved_to.get(&i).filter(|_| i < ar.end);
            let from = moved_from.get(&j).filter(|_| j < br.end);
            let mut r = match (to, from) {
                (Some(_), _) => row(Some(i), None, Kind::Removed),
                (None, Some(_)) => row(None, Some(j), Kind::Added),
                _ if i < ar.end && j < br.end => row(Some(i), Some(j), Kind::Changed),
                _ if i < ar.end => row(Some(i), None, Kind::Removed),
                _ => row(None, Some(j), Kind::Added),
            };
            r.moved = to.or(from).copied();
            if r.kind == Kind::Changed {
                (r.left_marks, r.right_marks) = inline(a[i], b[j], o);
            }
            i += usize::from(r.left.is_some());
            j += usize::from(r.right.is_some());
            rows.push(r);
        }
    }
    Diff::of(rows)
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

/// What the header says of the changes.
fn summary(d: &Diff, current: Option<usize>, o: Options) -> String {
    if d.hunks.is_empty() {
        return if o.ignore_whitespace || o.ignore_case {
            "No differences (with what is ignored)".to_string()
        } else {
            "No differences".to_string()
        };
    }
    let n = d.hunks.len();
    let at = current
        .map(|i| format!("{} of ", i + 1))
        .unwrap_or_default();
    let s = |n: usize| if n == 1 { "" } else { "s" };
    let mut out = format!("{at}{n} change{}  +{} −{}", s(n), d.added, d.removed);
    if d.moved > 0 {
        out += &format!("  {} line{} moved", d.moved, s(d.moved));
    }
    out
}

/// The colour of moved blocks in the ruler.
const MOVED: Color32 = Color32::from_rgb(0x8A, 0x63, 0xD2);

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

/// A side of a comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// The tab's document, in the tab's own editor.
    Document,
    /// The text it is compared with.
    Other,
    /// The selection, in place of the document (Compare Selection with
    /// Clipboard).
    Frozen,
}

/// The editor of a side that is not the tab's own. `doc` is its text,
/// unless that is another open document's.
struct Pane {
    doc: Document,
    view: ViewState,
}

impl Pane {
    fn of(text: &str) -> Pane {
        Pane {
            doc: unchanged(text),
            view: ViewState::default(),
        }
    }
}

/// Texts up to this size together (bytes) are compared at once: that takes
/// less than a frame.
const AT_ONCE: usize = 48 << 10;

/// What a diff is of: the states of the other text and of the right side.
#[derive(Debug, Clone)]
struct Of {
    texts: [TextState; 2],
    options: Options,
}

/// The diff shown.
#[derive(Clone)]
struct Shown {
    of: Of,
    diff: Arc<Diff>,
    /// It is what comparing the texts gives, not the last one brought to
    /// the lines they have now.
    exact: bool,
}

/// Two texts being compared on another thread.
struct Job {
    of: Of,
    done: std::sync::mpsc::Receiver<Decorated>,
}

impl Job {
    fn start(of: Of, docs: [&Document; 2], dark: bool, wake: egui::Context) -> Job {
        let (send, done) = std::sync::mpsc::channel();
        let texts = docs.map(Document::frozen_text);
        let lens = docs.map(Document::len_lines);
        let options = of.options;
        // without a thread `done` says that nobody will send
        let _ = std::thread::Builder::new()
            .name("compare".into())
            .spawn(move || {
                let d = diff_of(texts, options);
                let _ = send.send(decorated(d, lens, dark));
                wake.request_repaint();
            });
        Job { of, done }
    }
}

fn diff_of(texts: [FrozenText; 2], o: Options) -> Arc<Diff> {
    let [left, right] = texts.map(FrozenText::into_text);
    Arc::new(diff(&left, &right, o))
}

/// The diff a side's decoration was made of, the lines of both texts, dark
/// or light, and the decoration of the left and the right side.
type Decorated = (Arc<Diff>, [usize; 2], bool, [Arc<Decor>; 2]);

/// A comparison shown in place of a tab's editor.
pub struct Compare {
    pub source: Source,
    /// The other text and its title. Another open document has its text
    /// itself, and this may be an old one.
    pub other: String,
    pub other_title: String,
    /// `Some`: the right side is this frozen text (Compare Selection with
    /// Clipboard), not the live document.
    pub frozen_right: Option<(String, String)>,
    frozen: Option<Pane>,
    /// The other side's editor, and the revision its text had when it was
    /// put there: it is typed in when that changes.
    pane: Pane,
    pane_revision: u64,
    /// The side with the keyboard, or the last one that had it.
    side: Side,
    /// Where the caret was last seen (side and line), and its row.
    caret_at: Option<(Side, usize)>,
    caret_row: Option<usize>,
    decor: Option<Decorated>,
    pub options: Options,
    /// The document on the left, the other text on the right.
    pub swapped: bool,
    shown: Option<Shown>,
    job: Option<Job>,
    /// The first comparison is not there yet: go to its first change.
    first: bool,
    /// A change to copy into the document (false) or the other text (true)
    /// when the comparison is up to date: its lines on both sides.
    copy: Option<(bool, Range<usize>, Range<usize>)>,
    pub current: Option<usize>,
    /// Row to scroll to on the next frame.
    scroll_to: Option<usize>,
    /// The other document's last text (Source::Document), for when it
    /// closes.
    last: Option<FrozenText>,
    /// The other text is a file of the user's: changes can go into it.
    writable: bool,
}

impl Compare {
    pub fn new(source: Source, other_title: String, other: String) -> Compare {
        let pane = Pane::of(&other);
        Compare {
            source,
            other,
            other_title,
            frozen_right: None,
            frozen: None,
            pane_revision: pane.doc.revision(),
            pane,
            side: Side::Document,
            caret_at: None,
            caret_row: None,
            decor: None,
            options: Options::default(),
            swapped: false,
            shown: None,
            job: None,
            first: true,
            copy: None,
            current: None,
            scroll_to: None,
            last: None,
            writable: false,
        }
    }

    /// Whether the texts are being compared on another thread.
    #[cfg(test)]
    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    /// Whether the diff shown is that of the texts as they are.
    fn is_exact(&self) -> bool {
        self.shown.as_ref().is_some_and(|s| s.exact)
    }

    /// Whether changes can be copied from the document to the other text.
    fn takes_changes(&self) -> bool {
        self.frozen_right.is_none() && (self.writable || matches!(self.source, Source::Document(_)))
    }

    /// The side beside the other text.
    fn right(&self) -> Side {
        if self.frozen.is_some() {
            Side::Frozen
        } else {
            Side::Document
        }
    }

    fn set_other(&mut self, text: String) {
        if text != self.other {
            self.other = text;
            if !matches!(self.source, Source::Document(_)) {
                self.own_text();
            }
        }
    }

    /// The other side shows `other` itself, no open document.
    fn own_text(&mut self) {
        self.pane.doc = unchanged(&self.other);
        self.pane_revision = self.pane.doc.revision();
    }
}

pub(crate) fn doc_of(text: &str) -> nex_core::Document {
    let mut d = nex_core::Document::new();
    d.set_text(text);
    d
}

/// A document with `text` as it was loaded, without a change to undo or to
/// mark in the margin.
fn unchanged(text: &str) -> Document {
    Document::from_bytes_as(text.as_bytes(), Some(nex_core::Encoding::Utf8))
}

/// The comparison shown in tab `index`, if any.
pub fn of(app: &App, index: usize) -> Option<&Compare> {
    app.compares.get(&app.tabs.get(index)?.id)
}

/// The diff of tab `index`'s comparison. When a text or the options changed
/// it is made again: at once for short texts, on another thread for long
/// ones. That one starts with `wake`, to draw the window again after it;
/// meanwhile this is the last one, for the lines there are now.
fn current_diff(app: &mut App, index: usize, wake: Option<&egui::Context>) -> Option<Arc<Diff>> {
    let _doing = crate::freeze::doing("comparing");
    let tab_id = app.tabs[index].id;
    let c = app.compares.get_mut(&tab_id)?;
    let (options, right) = (c.options, c.right());
    let mut shown = c.shown.take();
    let mut job = c.job.take();
    let mut decor = None;
    if let Some(j) = &job {
        use std::sync::mpsc::TryRecvError;
        match j.done.try_recv() {
            Ok(made) => {
                if j.of.options == options {
                    shown = Some(Shown {
                        of: j.of.clone(),
                        diff: made.0.clone(),
                        exact: true,
                    });
                    decor = Some(made);
                }
                job = None;
            }
            // it failed: not again before the next change
            Err(TryRecvError::Disconnected) => {
                let last = shown.take().map(|s| s.diff);
                shown = Some(Shown {
                    of: j.of.clone(),
                    diff: last.unwrap_or_default(),
                    exact: true,
                });
                job = None;
            }
            Err(TryRecvError::Empty) => {}
        }
    }

    let sides = [Side::Other, right].map(|s| side_of(app, index, s).map(|(doc, _)| doc));
    let mut last = None;
    if let [Some(left), Some(right)] = sides {
        let docs = [left, right];
        last = Some(left.frozen_text());
        if let Some(s) = &mut shown {
            for (i, doc) in docs.into_iter().enumerate() {
                let then = &mut s.of.texts[i];
                if doc.is_state(then) {
                    continue;
                }
                let change = doc.change_since(then);
                if let Some(d) = change.and_then(|c| s.diff.follow(i == 1, &c)) {
                    s.diff = Arc::new(d);
                }
                *then = doc.text_state();
                s.exact = false;
            }
            s.exact &= s.of.options == options;
        }
        if !shown.as_ref().is_some_and(|s| s.exact) {
            let of = Of {
                texts: docs.map(Document::text_state),
                options,
            };
            let size: usize = docs.iter().map(|d| d.len_bytes()).sum();
            if size <= AT_ONCE || cfg!(target_arch = "wasm32") {
                shown = Some(Shown {
                    of,
                    diff: diff_of(docs.map(Document::frozen_text), options),
                    exact: true,
                });
                job = None;
            } else if let (None, Some(ctx)) = (&job, wake) {
                job = Some(Job::start(of, docs, app.theme.is_dark(), ctx.clone()));
            }
        }
    }

    let c = app.compares.get_mut(&tab_id)?;
    if matches!(c.source, Source::Document(_)) && last.is_some() {
        c.last = last;
    }
    if decor.is_some() {
        c.decor = decor;
    }
    c.shown = shown;
    c.job = job;
    let Some(s) = &c.shown else {
        return Some(Arc::default());
    };
    let d = s.diff.clone();
    if s.exact && std::mem::take(&mut c.first) && !d.hunks.is_empty() {
        c.current = Some(0);
        c.scroll_to = Some(d.hunks[0].rows.start);
    }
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
    app.syntax.forget(left_syntax_id(id));
    app.tabs[index].view.focus = true;
    current_diff(app, index, None);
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
    let _doing = crate::freeze::doing("comparing");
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

/// The same with the text the file has, which the web app has read already.
#[cfg(target_arch = "wasm32")]
pub fn compare_with_file_text(app: &mut App, path: PathBuf, text: String) {
    let index = app.active.min(app.tabs.len() - 1);
    let title = path.display().to_string();
    start(app, index, Source::File(path), title, text);
}

fn read_text(path: &std::path::Path) -> std::io::Result<String> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::drives::check(path).map_err(std::io::Error::other)?;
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
                c.frozen = Some(Pane::of(&selection));
                c.frozen_right = Some((format!("{name} (selection)"), selection));
                c.side = Side::Frozen;
                c.shown = None;
                c.first = true;
            }
            current_diff(app, index, Some(ctx));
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
            let Some(d) = current_diff(app, index, Some(ctx)) else {
                return;
            };
            let Some(c) = app.compares.get_mut(&tab_id) else {
                return;
            };
            let forward = id == CMD_COMPARE_NEXT;
            // from the change shown, or from the caret between two
            let near = c.caret_row.filter(|_| c.current.is_none()).and_then(|r| {
                if forward {
                    d.hunks.iter().position(|h| h.rows.start > r)
                } else {
                    d.hunks.iter().rposition(|h| h.rows.end <= r)
                }
            });
            if let Some(i) = near.or_else(|| step(&d.hunks, c.current, forward)) {
                let h = &d.hunks[i];
                c.current = Some(i);
                c.scroll_to = Some(h.rows.start);
                let (side, line) = match c.side {
                    Side::Other => (Side::Other, h.left.start),
                    side => (side, h.right.start),
                };
                place(app, index, side, line);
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
            let (oid, title) = (app.tabs[other].id, app.tabs[other].name());
            start(app, index, Source::Document(oid), title, String::new());
        }
        _ => {}
    }
}

/// Goes back to editing tab `index`.
pub fn close(app: &mut App, index: usize) {
    let id = app.tabs[index].id;
    app.compares.remove(&id);
    app.syntax.forget(left_syntax_id(id));
    app.syntax.forget(frozen_syntax_id(id));
    app.tabs[index].view.focus = true;
    app.tabs[index].view.reveal_caret = true;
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

/// And the frozen selection.
fn frozen_syntax_id(tab_id: u64) -> u64 {
    u64::MAX / 2 - tab_id
}

/// The text and the view a command of the Edit menu, or Save, goes to when
/// that is not the document's: the side of a comparison with the keyboard.
pub fn beside(app: &App, id: i32) -> Option<(&Document, &ViewState)> {
    use crate::resources::cmd::IDM_FILE_SAVE;
    let index = app.active.min(app.tabs.len().checked_sub(1)?);
    let c = of(app, index)?;
    let open = matches!(c.source, Source::Document(_)) && c.side == Side::Other;
    let goes = EDIT_COMMANDS.contains(&id) || (id == IDM_FILE_SAVE && open);
    if !goes || c.side == Side::Document {
        return None;
    }
    side_of(app, index, c.side)
}

/// The commands of the Edit menu (IDM_EDIT).
const EDIT_COMMANDS: Range<i32> = 42_000..43_000;

/// Runs a command on the side with the keyboard, when that is not the
/// document (see [`beside`]). False: it is the document's.
pub fn run_beside(app: &mut App, ctx: &egui::Context, id: i32) -> bool {
    if beside(app, id).is_none() {
        return false;
    }
    let tab_id = app.tabs[app.active.min(app.tabs.len() - 1)].id;
    let Some(c) = app.compares.get_mut(&tab_id) else {
        return false;
    };
    // while it runs, the side is what the active tab shows
    let side = std::mem::replace(&mut c.side, Side::Document);
    let place = |app: &App, id: u64| app.tabs.iter().position(|t| t.id == id);
    let other = match (c.source.clone(), side) {
        (Source::Document(o), Side::Other) => {
            let i = place(app, o).map(|i| crate::views::document_index(app, i));
            i.map(|i| app.tabs[i].id)
        }
        _ => None,
    };
    swap_side(app, tab_id, side, other);
    if let Some(i) = other.and_then(|o| place(app, o)) {
        app.active = i;
    }
    app.run_command(ctx, id);
    swap_side(app, tab_id, side, other);
    if let Some(oi) = other.and_then(|o| place(app, o)) {
        // Read-Only belongs to the document
        if let Some(c) = app.compares.get(&tab_id) {
            let view = &mut app.tabs[oi].view;
            view.read_only = c.pane.view.read_only;
            view.monitoring = c.pane.view.monitoring;
        }
        if app.active == oi {
            app.active = place(app, tab_id).unwrap_or(oi);
        }
    }
    if let Some(c) = app.compares.get_mut(&tab_id) {
        c.side = side;
    }
    true
}

/// Puts a side's view into the tab of the open document `other`, or its
/// view and text into the comparison's own tab, and takes them back out.
fn swap_side(app: &mut App, tab_id: u64, side: Side, other: Option<u64>) {
    let into = other.unwrap_or(tab_id);
    let Some(tab) = app.tabs.iter_mut().find(|t| t.id == into) else {
        return;
    };
    let Some(c) = app.compares.get_mut(&tab_id) else {
        return;
    };
    let pane = match (side, &mut c.frozen) {
        (Side::Frozen, Some(p)) => p,
        _ => &mut c.pane,
    };
    std::mem::swap(&mut tab.view, &mut pane.view);
    if other.is_none() {
        std::mem::swap(&mut tab.doc, &mut pane.doc);
    }
}

/// The tab whose document tab `id` is compared with.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn other_document(app: &App, id: u64) -> Option<u64> {
    match app.compares.get(&id)?.source {
        Source::Document(other) => Some(other),
        _ => None,
    }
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
        app.syntax.forget(frozen_syntax_id(id));
    }
    for c in app.compares.values_mut() {
        if let Source::Document(o) = c.source {
            if !ids.contains(&o) {
                // the other document closed: keep its last text
                c.source = Source::Clipboard;
                if let Some(text) = c.last.take() {
                    c.other = text.into_text();
                }
                c.own_text();
                c.other_title = format!("{} (closed)", c.other_title);
            }
        }
    }
}

// ---- the view -------------------------------------------------------------

/// How a line of a comparison is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tint {
    Removed,
    Added,
    Moved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineLook {
    pub kind: Tint,
    /// The changed words (chars of the line).
    pub marks: Vec<Range<usize>>,
}

/// What a comparison adds to the editor of a side.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Decor {
    /// Empty rows above the first line, and under lines: the lines only
    /// the other side has.
    pub above: usize,
    pub gaps: BTreeMap<usize, usize>,
    pub lines: BTreeMap<usize, LineLook>,
    pub dark: bool,
}

impl Decor {
    /// The left or the right side of `d`, whose text has `lines` lines.
    /// `total` is how many rows both sides take.
    fn new(d: &Diff, right: bool, lines: usize, total: usize, dark: bool) -> Decor {
        let mut out = Decor {
            dark,
            ..Default::default()
        };
        let gap = |out: &mut Decor, last: Option<usize>, n: usize| match last {
            Some(l) => *out.gaps.entry(l).or_default() += n,
            None => out.above += n,
        };
        let mut last = None;
        for row in &d.rows {
            let (line, marks) = if right {
                (row.right, &row.right_marks)
            } else {
                (row.left, &row.left_marks)
            };
            let Some(line) = line else {
                gap(&mut out, last, 1);
                continue;
            };
            last = Some(line);
            if row.kind != Kind::Same {
                let kind = match (row.moved, right) {
                    (Some(_), _) => Tint::Moved,
                    (None, true) => Tint::Added,
                    (None, false) => Tint::Removed,
                };
                let marks = marks.clone();
                out.lines.insert(line, LineLook { kind, marks });
            }
        }
        // the empty line after a final line ending has no row of its own
        let shown = last.map_or(0, |l| l + 1);
        let rows = d.rows.len() + lines.saturating_sub(shown);
        if rows < total {
            gap(&mut out, lines.checked_sub(1), total - rows);
        }
        out
    }

    /// The colours of a line and of its changed words.
    pub fn colours(&self, tint: Tint) -> (Color32, Color32) {
        let c = Color32::from_rgba_unmultiplied;
        match (tint, self.dark) {
            (Tint::Removed, true) => (c(0xE0, 0x50, 0x50, 0x38), c(0xF0, 0x60, 0x60, 0x80)),
            (Tint::Removed, false) => (c(0xE0, 0x30, 0x30, 0x26), c(0xE0, 0x30, 0x30, 0x60)),
            (Tint::Added, true) => (c(0x40, 0xC0, 0x60, 0x30), c(0x50, 0xD0, 0x70, 0x70)),
            (Tint::Added, false) => (c(0x20, 0xA0, 0x40, 0x22), c(0x20, 0xA0, 0x40, 0x55)),
            (Tint::Moved, true) => (c(0x9A, 0x7C, 0xF0, 0x38), c(0x9A, 0x7C, 0xF0, 0x80)),
            (Tint::Moved, false) => (c(0x7A, 0x50, 0xD8, 0x24), c(0x7A, 0x50, 0xD8, 0x60)),
        }
    }
}

/// What an editor that is a side of a comparison knows of it.
#[derive(Debug, Clone, Default)]
pub struct SideView {
    pub decor: Arc<Decor>,
    /// Scroll there in the next frame, with the other side.
    pub scroll_to: Option<Vec2>,
    /// The last frame scrolled to `scroll_to`.
    pub followed: bool,
    /// Where the wheel or the caret takes this side in the next frame: the
    /// other one goes along in the same.
    pub next: Option<Vec2>,
    /// How far this side was scrolled before the last frame, and how far the
    /// next one is.
    pub before: Vec2,
    pub scrolled: Vec2,
    /// The place of the first row in the last frame.
    pub top: f32,
}

impl SideView {
    /// The user, or the caret, scrolled this side.
    fn moved(&self) -> bool {
        !self.followed && (self.scrolled - self.before).length() > 0.01
    }
}

/// What the editors leave out in a comparison: a row is a line, and
/// nothing covers one.
pub fn settings(s: &mut crate::editor::EditorSettings) {
    s.word_wrap = false;
    s.sticky_scroll = false;
    s.minimap = false;
    s.scroll_marks = false;
    s.cats.look = crate::pixel_cats::Look::Off;
    s.power.on = false;
    s.prefs.fold_style = crate::editing_prefs::FoldStyle::None;
    s.prefs.scroll_beyond_last_line = false;
    s.prefs.border = 0;
    s.prefs.edge_line = false;
    s.prefs.distraction_free = false;
    s.prefs.zen = false;
    s.typewriter = false;
}

/// A gap: rows the side has no line for.
pub fn hatch(painter: &egui::Painter, gap: Rect, row_h: f32, colour: Color32) {
    let clip = painter.clip_rect();
    let from = ((clip.top() - gap.top()) / row_h).floor().max(0.0) as usize;
    for n in from.. {
        let top = gap.top() + n as f32 * row_h;
        if top >= gap.bottom() - 0.5 || top > clip.bottom() {
            break;
        }
        let mut x = gap.left() - row_h;
        while x < gap.right() {
            painter.line_segment(
                [pos2(x, top + row_h), pos2(x + row_h, top)],
                Stroke::new(1.0, colour),
            );
            x += 6.0;
        }
    }
}

/// What the view asks for.
enum Ask {
    Command(i32),
    /// Copy hunk `i` from the other text into the document.
    Revert(usize),
    /// Copy hunk `i` from the document into the other text.
    Push(usize),
    /// Go to a line of the right side (true) or the left: where a moved
    /// block went, or came from.
    Go(bool, usize),
}

const HEADER_H: f32 = 28.0;
const RULER_W: f32 = 12.0;
const ARROW_W: f32 = 22.0;

/// The text and the view of a side.
pub(crate) fn side_of(app: &App, index: usize, side: Side) -> Option<(&Document, &ViewState)> {
    let c = of(app, index)?;
    match side {
        Side::Document => {
            let di = crate::views::document_index(app, index);
            Some((&app.tabs[di].doc, &app.tabs[index].view))
        }
        Side::Frozen => c.frozen.as_ref().map(|p| (&p.doc, &p.view)),
        Side::Other => match c.source {
            Source::Document(id) => {
                let i = app.tabs.iter().position(|t| t.id == id)?;
                let i = crate::views::document_index(app, i);
                Some((&app.tabs[i].doc, &c.pane.view))
            }
            _ => Some((&c.pane.doc, &c.pane.view)),
        },
    }
}

fn side_mut(app: &mut App, index: usize, side: Side) -> Option<(&mut Document, &mut ViewState)> {
    let tab_id = app.tabs.get(index)?.id;
    // the tab with the text, when it is an open document's
    let open = match (side, &app.compares.get(&tab_id)?.source) {
        (Side::Document, _) => Some(index),
        (Side::Other, Source::Document(id)) => Some(app.tabs.iter().position(|t| t.id == *id)?),
        _ => None,
    };
    let open = open.map(|i| crate::views::document_index(app, i));
    let c = app.compares.get_mut(&tab_id)?;
    match (side, open) {
        (Side::Document, Some(i)) if i != index => {
            // a clone: its view, over the text its twin has
            let [text, view] = app.tabs.get_disjoint_mut([i, index]).ok()?;
            Some((&mut text.doc, &mut view.view))
        }
        (Side::Document, _) => {
            let t = &mut app.tabs[index];
            Some((&mut t.doc, &mut t.view))
        }
        (Side::Frozen, _) => c.frozen.as_mut().map(|p| (&mut p.doc, &mut p.view)),
        (Side::Other, Some(i)) => Some((&mut app.tabs[i].doc, &mut c.pane.view)),
        (Side::Other, None) => Some((&mut c.pane.doc, &mut c.pane.view)),
    }
}

/// The caret to the start of `line` of a side, which gets the keyboard.
fn place(app: &mut App, index: usize, side: Side, line: usize) {
    if let Some((doc, view)) = side_mut(app, index, side) {
        doc.set_caret(doc.line_start(line), false);
        view.rect = None;
        view.virtual_space = None;
        view.desired_col = None;
        view.focus = true;
    }
    let tab_id = app.tabs[index].id;
    if let Some(c) = app.compares.get_mut(&tab_id) {
        c.side = side;
        // the change it goes to stays the current one
        c.caret_at = Some((side, line));
    }
}

fn editor_id(tab_id: u64, side: Side) -> egui::Id {
    match side {
        Side::Document => egui::Id::unique(("editor", tab_id)),
        _ => egui::Id::unique(("compare_editor", tab_id, side)),
    }
}

/// The gaps and the colours of both sides, whose texts have `lens` lines.
fn decorated(d: Arc<Diff>, lens: [usize; 2], dark: bool) -> Decorated {
    let shown = |right: bool| {
        d.rows
            .iter()
            .rev()
            .find_map(|r| if right { r.right } else { r.left })
            .map_or(0, |l| l + 1)
    };
    let extra = |n: usize, right: bool| n.saturating_sub(shown(right));
    let total = d.rows.len() + extra(lens[0], false).max(extra(lens[1], true));
    let of = |right: bool| Arc::new(Decor::new(&d, right, lens[right as usize], total, dark));
    let both = [of(false), of(true)];
    (d, lens, dark, both)
}

/// Gives each side its gaps and colours, and where to scroll to.
fn decorate(app: &mut App, index: usize, d: &Arc<Diff>, right: Side, jump: Option<f32>) {
    let dark = app.theme.is_dark();
    let count = |s: Side| side_of(app, index, s).map_or(1, |(doc, _)| doc.len_lines());
    let lens = [count(Side::Other), count(right)];
    let tab_id = app.tabs[index].id;
    let Some(c) = app.compares.get_mut(&tab_id) else {
        return;
    };
    let fresh = c
        .decor
        .as_ref()
        .is_some_and(|(of, l, k, _)| Arc::ptr_eq(of, d) && *l == lens && *k == dark);
    if !fresh {
        c.decor = Some(decorated(d.clone(), lens, dark));
    }
    let Some((_, _, _, [left_decor, right_decor])) = c.decor.clone() else {
        return;
    };
    for (side, decor) in [(Side::Other, left_decor), (right, right_decor)] {
        if let Some((_, view)) = side_mut(app, index, side) {
            let v = view.compare.get_or_insert_default();
            v.decor = decor;
            if let Some(y) = jump {
                v.scroll_to = Some(vec2(v.scrolled.x, y));
            }
        }
    }
}

/// Draws a side other than the document: its own editor, over the other
/// open document or over the text compared with.
fn pane(app: &mut App, ui: &mut Ui, index: usize, side: Side, commands: &mut Vec<i32>) {
    let tab_id = app.tabs[index].id;
    let di = crate::views::document_index(app, index);
    let language = crate::lsp::language_of(app, di);
    let mut s = app.settings;
    let p = app.dialogs.preference_page("Editing 2");
    s.multi_editing = p.checked("IDC_CHECK_MULTISELECTION");
    s.column_to_multi = s.multi_editing && p.checked("IDC_CHECK_COLUMN2MULTIEDITING");
    s.prefs = crate::editing_prefs::read(&app.dialogs);
    crate::lang_prefs::editor_settings(app, di, language, &mut s);
    settings(&mut s);
    let c = &app.compares[&tab_id];
    let read_only = match c.source {
        _ if side == Side::Frozen => true,
        Source::Document(id) => app
            .tabs
            .iter()
            .find(|t| t.id == id)
            .is_none_or(|t| t.view.read_only || t.doc.is_outside()),
        _ => !c.takes_changes(),
    };
    let zoom = ui
        .rect_contains_pointer(ui.available_rect_before_wrap())
        .then(|| crate::app::wheel_turned(ui));
    if let Some(steps) = zoom {
        app.zoom_wheel = crate::app::wheel_zoom_steps(app.zoom_wheel + steps, commands);
    }
    let entries = app.editor_menu.clone();
    let enabled: Vec<bool> = entries.iter().map(|e| app.command_enabled(e.id)).collect();
    // its view, out of the program while it is drawn
    let Some((_, view)) = side_mut(app, index, side) else {
        return;
    };
    let mut view = std::mem::take(view);
    view.read_only = read_only;
    view.touch = app.touch;
    let syntax_id = match side {
        Side::Frozen => frozen_syntax_id(tab_id),
        _ => left_syntax_id(tab_id),
    };
    let open = match app.compares[&tab_id].source {
        Source::Document(id) if side == Side::Other => app
            .tabs
            .iter()
            .position(|t| t.id == id)
            .map(|i| crate::views::document_index(app, i)),
        _ => None,
    };
    if let Some(c) = app.compares.get_mut(&tab_id) {
        let doc = match (open, side, &mut c.frozen) {
            (Some(i), ..) => &mut app.tabs[i].doc,
            (None, Side::Frozen, Some(p)) => &mut p.doc,
            _ => &mut c.pane.doc,
        };
        let extension_theme = app.extensions.store.theme();
        let (syntax, udl) = (&mut app.syntax, &mut app.udl);
        let mut highlight = |doc: &Document,
                             first: usize,
                             last: usize,
                             shown: &crate::syntax::Shown| {
            match language.name.strip_prefix("udl:") {
                Some(name) => udl.lines(syntax_id, name, doc, first, last),
                None => syntax.lines_soon(
                    syntax_id,
                    language,
                    doc,
                    extension_theme,
                    first,
                    last,
                    shown,
                ),
            }
        };
        let id = editor_id(tab_id, side);
        crate::editor::show(ui, doc, &mut view, &s, id, &mut highlight, |ui, _| {
            let on = |id: i32| {
                entries
                    .iter()
                    .position(|e| e.id == id)
                    .is_none_or(|i| enabled[i])
            };
            commands.extend(crate::context_menu::show(ui, &entries, &on));
        });
    }
    if let Some((_, v)) = side_mut(app, index, side) {
        *v = view;
    }
}

/// The revisions of both sides.
fn texts_at(app: &App, index: usize, right: Side) -> [Option<u64>; 2] {
    [Side::Other, right].map(|s| side_of(app, index, s).map(|(doc, _)| doc.revision()))
}

/// The two sides scroll together: when one was scrolled, the other goes
/// along in the next frame, which draws both there. Returns how far this
/// frame was scrolled down.
fn follow(app: &mut App, ctx: &egui::Context, index: usize, right: Side) -> f32 {
    // as wide as the wider one, so that both can scroll as far
    let wide = [Side::Other, right]
        .iter()
        .filter_map(|s| side_of(app, index, *s))
        .map(|(_, v)| (v.max_cols, v.max_x))
        .reduce(|a, b| (a.0.max(b.0), a.1.max(b.1)))
        .unwrap_or_default();
    let mut drawn = 0.0;
    let mut lead: Option<(Side, Vec2)> = None;
    let keyboard = of(app, index).map(|c| c.side);
    for side in [Side::Other, right] {
        let Some((_, view)) = side_mut(app, index, side) else {
            continue;
        };
        (view.max_cols, view.max_x) = wide;
        if let Some(c) = &view.compare {
            drawn = c.top;
            if c.moved() && (lead.is_none() || keyboard == Some(side)) {
                lead = Some((side, c.scrolled));
            }
        }
    }
    if let Some((side, to)) = lead {
        let follower = if side == right { Side::Other } else { right };
        if let Some((_, view)) = side_mut(app, index, follower) {
            if let Some(c) = &mut view.compare {
                c.scroll_to = Some(to);
            }
        }
        ctx.request_repaint();
    }
    drawn
}

/// The change the caret went to is the current one.
fn note_caret(app: &mut App, index: usize, d: &Diff) {
    let Some(side) = of(app, index).map(|c| c.side) else {
        return;
    };
    let Some((doc, _)) = side_of(app, index, side) else {
        return;
    };
    let at = Some((side, doc.line_of(doc.sel.caret)));
    let tab_id = app.tabs[index].id;
    let Some(c) = app.compares.get_mut(&tab_id) else {
        return;
    };
    let before = std::mem::replace(&mut c.caret_at, at);
    if before.is_none() || before == at {
        return;
    }
    c.caret_row = at.and_then(|(side, line)| d.row_of(side != Side::Other, line));
    c.current = c.caret_row.and_then(|r| d.hunk_at(r));
}

/// The other text was typed in, and it is a file that is not open: it opens
/// in a tab behind the comparison, with what was typed, to save or undo.
fn open_edited(app: &mut App, ctx: &egui::Context, tab_id: u64) {
    let Some(c) = app.compares.get(&tab_id) else {
        return;
    };
    if matches!(c.source, Source::Document(_)) || c.pane.doc.revision() == c.pane_revision {
        return;
    }
    let (text, sel) = (c.pane.doc.text(), c.pane.doc.sel);
    let opened = open_other(app, tab_id);
    if let Some(oi) = opened {
        let doc = &mut app.tabs[oi].doc;
        doc.set_text(&text);
        doc.select(sel.anchor, sel.caret);
        return;
    }
    if let Some(c) = app.compares.get_mut(&tab_id) {
        // back to the text as it was
        c.pane.doc = unchanged(&c.other);
        c.pane_revision = c.pane.doc.revision();
        app.notify(
            ctx,
            "The file is open with other changes, or could not be opened",
        );
    }
}

/// Draws tab `index`'s comparison in place of its editor.
pub fn show(app: &mut App, ui: &mut Ui, index: usize, commands: &mut Vec<i32>) {
    let Some(d) = current_diff(app, index, Some(ui.ctx())) else {
        return;
    };
    let tab_id = app.tabs[index].id;
    let di = crate::views::document_index(app, index);
    let t = app.theme;
    let colors = app.settings.colors;
    let font = app.settings.font_style.font(app.settings.font_size, false);

    let mut ask: Option<Ask> = None;
    let c = app.compares.get_mut(&tab_id);
    if let Some(c) = c.filter(|c| c.is_exact()) {
        // the change whose arrow was clicked, if it is still one
        if let Some((push, left, right)) = c.copy.take() {
            let same = |h: &Hunk| h.left == left && h.right == right;
            ask =
                d.hunks
                    .iter()
                    .position(same)
                    .map(|i| if push { Ask::Push(i) } else { Ask::Revert(i) });
        }
    }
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
    // a star: changes that are not saved
    let star = |title: &str, dirty: bool| format!("{title}{}", if dirty { " *" } else { "" });
    let (doc_title, other_title, current, swapped, options, right) = {
        let c = &app.compares[&tab_id];
        let doc_title = match &c.frozen_right {
            Some((title, _)) => title.clone(),
            None => star(&app.tabs[index].name(), app.tabs[di].doc.is_dirty()),
        };
        let dirty = matches!(c.source, Source::Document(_))
            && side_of(app, index, Side::Other).is_some_and(|(doc, _)| doc.is_dirty());
        (
            doc_title,
            star(&c.other_title, dirty),
            c.current,
            c.swapped,
            c.options,
            c.right(),
        )
    };
    let (left_title, right_title) = if swapped {
        (doc_title, other_title)
    } else {
        (other_title, doc_title)
    };
    {
        let mut hui = ui.new_child(egui::UiBuilder::new().max_rect(header.shrink2(vec2(8.0, 2.0))));
        hui.horizontal_centered(|ui| {
            ui.label(egui::RichText::new(&left_title).strong());
            ui.weak("↔");
            ui.label(egui::RichText::new(&right_title).strong());
            ui.add_space(12.0);
            if app.compares[&tab_id].shown.is_none() {
                ui.weak("Comparing…");
            } else {
                ui.weak(summary(&d, current, options));
            }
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

    // keys: Esc is the editors' first, to close a list or drop a selection
    let on_side = app.compares[&tab_id].side;
    let ours = |id: egui::Id| {
        [Side::Other, right]
            .iter()
            .any(|s| editor_id(tab_id, *s) == id)
    };
    let has_keys = ui.memory(|m| m.focused()).is_none_or(ours);
    let focused = index == app.active && !app.palette.open && has_keys;
    if focused {
        let modal =
            on_side == Side::Document && (crate::vim::enabled(app) || crate::helix::enabled(app));
        let busy = side_of(app, index, on_side).is_some_and(|(doc, view)| {
            view.lsp.completion.is_some()
                || view.lsp.calltip.is_some()
                || view.ghost.is_some()
                || view.rect.is_some()
                || !view.preedit.is_empty()
                || doc.has_multiple()
        });
        ui.input_mut(|i| {
            if i.consume_key(egui::Modifiers::SHIFT, egui::Key::F7) {
                ask = Some(Ask::Command(CMD_COMPARE_PREV));
            }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::F7) {
                ask = Some(Ask::Command(CMD_COMPARE_NEXT));
            }
            if !modal && !busy && i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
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
    // with Swap Sides the document is drawn on the left
    let (other_col, doc_col) = if swapped {
        (right_col, left_col)
    } else {
        (left_col, right_col)
    };
    // as the editors have it
    let row_h = ui.fonts_mut(|f| f.row_height(&font)).ceil();

    let jump = app
        .compares
        .get_mut(&tab_id)
        .and_then(|c| c.scroll_to.take())
        // the change a few rows below the top
        .map(|r| r.saturating_sub(3) as f32 * row_h);
    decorate(app, index, &d, right, jump);
    let before = texts_at(app, index, right);
    for (side, col) in [(Side::Other, other_col), (right, doc_col)] {
        // a press gives a side the menus' commands (a right click too)
        let pressed = ui.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| col.contains(p))
        });
        if pressed && ui.rect_contains_pointer(col) {
            if let Some(c) = app.compares.get_mut(&tab_id) {
                c.side = side;
            }
            ui.memory_mut(|m| m.request_focus(editor_id(tab_id, side)));
        }
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(side).max_rect(col));
        child.set_clip_rect(col.intersect(ui.clip_rect()));
        if side == Side::Document {
            app.text_editor(&mut child, index, commands);
        } else {
            pane(app, &mut child, index, side, commands);
        }
        if ui.memory(|m| m.has_focus(editor_id(tab_id, side))) {
            if let Some(c) = app.compares.get_mut(&tab_id) {
                c.side = side;
            }
        }
    }
    let drawn = follow(app, ui.ctx(), index, right);
    if texts_at(app, index, right) != before {
        // line the sides up again at once
        ui.ctx().request_repaint();
    }
    note_caret(app, index, &d);

    // the first row shown, and the one after the last
    let top = content.top() - drawn;
    let first = (drawn / row_h).floor().max(0.0) as usize;
    let last = ((drawn + content.height()) / row_h).ceil().max(0.0) as usize;
    let visible = first.min(d.rows.len())..last.min(d.rows.len());
    let row_y = |row: usize| top + row as f32 * row_h;

    // where a moved block went to, or came from
    for ri in visible.clone() {
        let row = &d.rows[ri];
        let Some(there) = row.moved else {
            continue;
        };
        let is_right = row.right.is_some();
        let continues = ri.checked_sub(1).map(|p| &d.rows[p]).is_some_and(|p| {
            p.right.is_some() == is_right && p.moved.is_some_and(|m| m + 1 == there)
        });
        if continues && ri != visible.start {
            continue;
        }
        let col = if is_right { doc_col } else { other_col };
        let from = if is_right { "from" } else { "to" };
        let text = format!("Moved {from} line {}", there + 1);
        let clip = painter.with_clip_rect(col);
        let small = FontId::proportional((app.settings.font_size * 0.8).max(9.0));
        let galley = clip.layout_no_wrap(text.clone(), small, t.text);
        let size = galley.size() + vec2(10.0, 0.0);
        let r = Rect::from_min_size(
            pos2(
                col.right() - size.x - 16.0,
                row_y(ri) + (row_h - size.y) / 2.0,
            ),
            size,
        );
        let id = ui.scope_id().with(("compare_moved", tab_id, ri));
        let resp = ui.interact(r.intersect(col), id, Sense::click());
        crate::a11y::button(&resp, &text);
        let edge = if resp.hovered() { t.accent } else { MOVED };
        clip.rect(
            r,
            3.0,
            t.bg,
            Stroke::new(1.0, edge),
            egui::StrokeKind::Inside,
        );
        clip.galley(r.min + vec2(5.0, 0.0), galley, t.text);
        if resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Go to the other place of this block")
            .clicked()
        {
            ask = Some(Ask::Go(!is_right, there));
        }
    }

    // the middle: an arrow on the first row of each change copies it
    painter.rect_filled(mid, 0.0, colors.margin_bg);
    if right != Side::Frozen {
        let mid_painter = painter.with_clip_rect(mid);
        for (hi, h) in d.hunks.iter().enumerate() {
            if h.rows.end <= visible.start || h.rows.start >= visible.end {
                continue;
            }
            let y = row_y(h.rows.start);
            if current == Some(hi) {
                let band = Rect::from_x_y_ranges(mid.x_range(), y..=row_y(h.rows.end));
                mid_painter.rect_filled(band, 0.0, t.accent.gamma_multiply(0.18));
            }
            if h.rows.start < visible.start {
                continue;
            }
            let arrow = |x: f32, name: &str, says: &str, tip: &str, sign: &str| {
                let r = Rect::from_min_size(pos2(x, y), vec2(ARROW_W, row_h));
                let id = ui.scope_id().with((name, tab_id, hi));
                let resp = ui.interact(r.intersect(mid), id, Sense::click());
                crate::a11y::button(&resp, says);
                mid_painter.text(
                    r.center(),
                    egui::Align2::CENTER_CENTER,
                    sign,
                    FontId::proportional(app.settings.font_size),
                    if resp.hovered() { t.accent } else { t.dim_text },
                );
                resp.on_hover_text(tip).clicked()
            };
            // into the text on the left, then the one on the right
            let (to_left, to_right) = (mid.left(), mid.right() - ARROW_W);
            if both_ways
                && arrow(
                    if swapped { to_right } else { to_left },
                    "compare_push",
                    "Copy this change to the other file",
                    "Copy this change to the other file (it opens in a tab, to save or undo)",
                    if swapped { "→" } else { "←" },
                )
            {
                ask = Some(Ask::Push(hi));
            }
            if arrow(
                if swapped { to_left } else { to_right },
                "compare_revert",
                "Copy this change to the document",
                "Revert this change: copy these lines into the document",
                if swapped { "←" } else { "→" },
            ) {
                ask = Some(Ask::Revert(hi));
            }
        }
    }

    // the ruler: every change, and where the view is
    let ruler = Rect::from_min_max(pos2(content.right(), body.top()), body.max);
    painter.rect_filled(ruler, 0.0, colors.margin_bg);
    let n = d.rows.len().max(1) as f32;
    let ry = |row: usize| ruler.top() + ruler.height() * row as f32 / n;
    let mut painted = f32::MIN;
    for h in &d.hunks {
        // thousands of changes are not thousands of marks
        let a = ry(h.rows.start);
        let b = ry(h.rows.end).max(a + 2.0);
        if b < painted + 0.5 {
            continue;
        }
        painted = b;
        let rows = &d.rows[h.rows.clone()];
        let moved = rows.iter().filter(|r| r.moved.is_some()).count();
        let colour = if moved * 2 > rows.len() {
            MOVED
        } else if rows.iter().all(|r| r.kind == Kind::Removed) {
            Color32::from_rgb(0xD0, 0x40, 0x40)
        } else if rows.iter().all(|r| r.kind == Kind::Added) {
            Color32::from_rgb(0x2E, 0xA0, 0x43)
        } else {
            Color32::from_rgb(0x3B, 0x82, 0xD6)
        };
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
            ui.ctx().request_repaint();
        }
    }
    // the gap between the columns
    for x in [mid.left(), mid.right()] {
        painter.vline(x, body.y_range(), Stroke::new(1.0, t.line));
    }

    // lines are only copied by a diff of the texts as they are
    let exact = app.compares.get(&tab_id).is_some_and(Compare::is_exact);
    if let (false, Some(Ask::Revert(hi) | Ask::Push(hi))) = (exact, &ask) {
        let h = &d.hunks[*hi];
        let push = matches!(ask, Some(Ask::Push(_)));
        if let Some(c) = app.compares.get_mut(&tab_id) {
            c.copy = Some((push, h.left.clone(), h.right.clone()));
        }
        ask = None;
    }
    match ask {
        Some(Ask::Command(id)) => {
            if index != app.active {
                app.activate(index);
            }
            app.pending_commands.push(id);
            ui.ctx().request_repaint();
        }
        Some(Ask::Revert(hi)) => revert(app, index, &d, hi),
        Some(Ask::Push(hi)) => push_hunk(app, index, &d, hi),
        Some(Ask::Go(to_right, line)) => {
            let side = if to_right { right } else { Side::Other };
            let row = d.row_of(to_right, line);
            place(app, index, side, line);
            if let Some(c) = app.compares.get_mut(&tab_id) {
                c.scroll_to = row;
                c.current = row.and_then(|r| d.hunk_at(r));
            }
        }
        None => {}
    }
    if texts_at(app, index, right) != before {
        ui.ctx().request_repaint();
    }
    let ctx = ui.ctx().clone();
    open_edited(app, &ctx, tab_id);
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
    let di = crate::views::document_index(app, index);
    let Some((other, _)) = side_of(app, index, Side::Other) else {
        return;
    };
    let other = other.text();
    let doc = &mut app.tabs[di].doc;
    let right = doc.text();
    let Some((start, end, text)) = revert_edit(&other, &right, h, doc.eol.as_str()) else {
        return;
    };
    doc.begin_undo_group();
    doc.replace_range(start, end, &text);
    doc.end_undo_group();
}

/// The tab of the other text's document. A file that is not open is opened
/// for it, behind the comparison. None when there is none, or when it is
/// open with changes the comparison did not show: those are followed first.
fn open_other(app: &mut App, tab_id: u64) -> Option<usize> {
    let place = |app: &App, id: u64| app.tabs.iter().position(|t| t.id == id);
    let other = match app.compares.get(&tab_id)?.source.clone() {
        Source::Document(id) => id,
        Source::File(path) => {
            let focus = app.tabs[app.active.min(app.tabs.len() - 1)].id;
            crate::opening::open_now(app, &path);
            let opened = app.tab().id;
            if let Some(i) = place(app, focus) {
                app.activate(i);
                // the keyboard and the text stay where they were
                app.tabs[i].view.focus = false;
                app.tabs[i].view.reveal_caret = false;
            }
            // it could not be opened
            if opened == tab_id || opened == focus {
                return None;
            }
            opened
        }
        _ => return None,
    };
    let oi = crate::views::document_index(app, place(app, other)?);
    let now = app.tabs[oi].doc.text();
    let c = app.compares.get_mut(&tab_id)?;
    let followed = c.source == Source::Document(other);
    c.source = Source::Document(other);
    app.syntax.forget(left_syntax_id(tab_id));
    (followed || lines(&now) == lines(&c.other)).then_some(oi)
}

/// Copies hunk `hi` from the document into the other text: an edit of the
/// other document (one undo step). A file that is not open is opened for it,
/// behind the comparison.
fn push_hunk(app: &mut App, index: usize, d: &Diff, hi: usize) {
    let Some(h) = d.hunks.get(hi) else {
        return;
    };
    let tab_id = app.tabs[index].id;
    let Some(oi) = open_other(app, tab_id) else {
        return;
    };
    let now = app.tabs[oi].doc.text();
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
    text.split_inclusive(line_break(text)).collect()
}

fn ending(seg: &str) -> &str {
    if seg.ends_with("\r\n") {
        "\r\n"
    } else if seg.ends_with('\n') {
        "\n"
    } else if seg.ends_with('\r') {
        "\r"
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
        if more_after && !text.ends_with(['\n', '\r']) {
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

    /// Two functions that changed places: one block moved.
    #[test]
    fn a_moved_block_is_not_deleted_and_added() {
        let one = "fn first() {\n    call_the_first_thing();\n}\n";
        let two = "fn second() {\n    call_the_second_thing();\n    and_one_more();\n}\n";
        let d = diff(
            &format!("{one}{two}end\n"),
            &format!("{two}{one}end\n"),
            Options::default(),
        );
        assert_eq!((d.added, d.removed, d.moved), (0, 0, 3), "{d:?}");
        let moved: Vec<_> = d.rows.iter().filter(|r| r.moved.is_some()).collect();
        assert_eq!(moved.len(), 6);
        assert_eq!((moved[0].left, moved[0].moved), (Some(0), Some(4)));
        assert_eq!((moved[3].right, moved[3].moved), (Some(4), Some(0)));
        assert_eq!(
            summary(&d, None, Options::default()),
            "2 changes  +0 −0  3 lines moved"
        );
    }

    /// The `}` of a function moved to the end is paired with the one that
    /// was last before: it still goes with the function.
    #[test]
    fn a_moved_function_keeps_its_last_line() {
        let f = "fn moved() {\n    does_something_long();\n    and_more();\n}\n";
        let main = "fn main() {\n    a();\n    b();\n    c();\n    moved();\n}\n";
        let changed = main.replace("moved();", "moved(1);\n    moved(2);");
        let d = diff(
            &format!("{f}\n{main}"),
            &format!("{changed}\n{f}"),
            Options::default(),
        );
        for line in 0..4 {
            let row = &d.rows[d.row_of(false, line).unwrap()];
            assert_eq!(row.moved, Some(8 + line), "{d:?}");
        }
    }

    /// Short lines are anywhere, and an edited line is not a moved one.
    #[test]
    fn little_blocks_do_not_move() {
        let d = diff("}\na\nb\n", "a\nb\n}\n", Options::default());
        assert_eq!((d.added, d.removed, d.moved), (1, 1, 0));
        // a moved line beside a changed one leaves the pair together
        let d = diff(
            "the line that moves to the end\nold value\nx\ny\nz\n",
            "new value\nx\ny\nz\nthe line that moves to the end\n",
            Options::default(),
        );
        use Kind::*;
        assert_eq!(
            kinds(&d),
            [
                (Some(0), None, Removed),
                (Some(1), Some(0), Changed),
                (Some(2), Some(1), Same),
                (Some(3), Some(2), Same),
                (Some(4), Some(3), Same),
                (None, Some(4), Added),
            ]
        );
        assert_eq!(d.moved, 1);
    }

    /// Both editors take as many rows, with every pair on the same one.
    #[test]
    fn gaps_line_the_sides_up() {
        for (left, right) in [
            ("a\nb\n", "new\nnew\na\nb"),
            ("a\nb\nc\nd", "a\nx\n"),
            ("", "a\nb\n"),
            ("a\rb\r", "a\nb\nc\n"),
        ] {
            let d = diff(left, right, Options::default());
            let docs = [
                Document::from_bytes(left.as_bytes()),
                Document::from_bytes(right.as_bytes()),
            ];
            let lens = [docs[0].len_lines(), docs[1].len_lines()];
            let extra = |i: usize| lens[i] - lines([left, right][i]).len();
            let total = d.rows.len() + extra(0).max(extra(1));
            let mut tops = Vec::new();
            for (i, &lines) in lens.iter().enumerate() {
                let decor = Decor::new(&d, i == 1, lines, total, false);
                let mut row = decor.above;
                let mut top = Vec::new();
                for l in 0..lines {
                    top.push(row);
                    row += 1 + decor.gaps.get(&l).copied().unwrap_or(0);
                }
                assert_eq!(row, total, "{left:?} {right:?}");
                tops.push(top);
            }
            for r in &d.rows {
                if let (Some(a), Some(b)) = (r.left, r.right) {
                    assert_eq!(tops[0][a], tops[1][b], "{left:?} {right:?}");
                }
            }
        }
    }

    /// Until the texts are compared again, every line has one row, in
    /// order, and lines away from the edit stay beside the same ones.
    #[test]
    fn the_last_diff_follows_edits() {
        let left = "one\ntwo\nthree\nfour\nfive\nsix\n";
        let right = "zero\none\nTWO\nthree\nfive\nsix\nseven\n";
        let was = diff(left, right, Options::default());
        let len = right.len();
        // chars replaced, and by what
        for (start, end, text) in [
            (0, 0, "new\n"),
            (4, 4, "\n"),
            (7, 7, "\n"),
            (7, 7, "\nmore\nlines"),
            (len, len, "end\n"),
            (len, len, "\n"),
            (4, 8, ""),
            (7, 8, ""),
            (2, 14, "x"),
            (6, 20, "a\nb\nc\nd\ne"),
            (0, len, ""),
            (0, len, "all\nnew\n"),
            (5, 6, "same line"),
        ] {
            for is_right in [true, false] {
                let was = match is_right {
                    true => was.clone(),
                    false => diff(right, left, Options::default()),
                };
                let mut doc = Document::from_bytes(right.as_bytes());
                let then = doc.text_state();
                doc.replace_range(start, end, text);
                let change = doc.change_since(&then).unwrap();
                let case = format!("{start}..{end} {text:?} {is_right}");
                let before = lines(right).len() as isize;
                let Some(d) = was.follow(is_right, &change) else {
                    assert_eq!(lines(&doc.text()).len() as isize, before, "{case}");
                    continue;
                };
                let of = |r: &Row, right: bool| if right { r.right } else { r.left };
                let edited: Vec<_> = d.rows.iter().filter_map(|r| of(r, is_right)).collect();
                let grown = doc.len_lines() as isize - 8;
                let all: Vec<_> = (0..(before + grown) as usize).collect();
                assert_eq!(edited, all, "{case}");
                let still: Vec<_> = d.rows.iter().filter_map(|r| of(r, !is_right)).collect();
                assert_eq!(still, (0..6).collect::<Vec<_>>(), "{case}");
                for r in &was.rows {
                    let Some(now) = of(r, is_right).and_then(|l| change.line_now(l)) else {
                        continue;
                    };
                    let there = d.rows.iter().find(|r| of(r, is_right) == Some(now));
                    assert_eq!(
                        there.and_then(|x| of(x, !is_right)),
                        of(r, !is_right),
                        "{case}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_long_text_with_the_same_line_over_and_over() {
        let left = "the very same line of the text\n".repeat(20_000);
        let right = format!(
            "another\n{}",
            "the very same line of the text\nand\n".repeat(9_000)
        );
        let start = std::time::Instant::now();
        diff(&left, &right, Options::default());
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }
}
