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
//! All of that is the Classic Look. The Modern Look ([`Look`]) has quieter
//! colours, a bar along the changed lines, and the changes joined across the
//! middle. In it the comparison can also be one column (Unified View: the
//! lines that went stand above those that came), and leave out what did not
//! change (Hide Unchanged Lines). [`Plan`] says which row is where on the
//! screen. It is also how the marks of a Notepad++ plugin that compares
//! (ComparePlus) are drawn ([`modernise`]).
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
use crate::roles::roles;
use crate::wrap_bar::Bar;
use egui::{pos2, vec2, Color32, FontId, Rect, Sense, Stroke, Ui, Vec2};
use nex_core::{Change, Document, FrozenText, TextState};
use serde::{Deserialize, Serialize};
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
pub const CMD_COMPARE_CLASSIC: i32 = 900_712;
pub const CMD_COMPARE_MODERN: i32 = 900_713;
pub const CMD_COMPARE_UNIFIED: i32 = 900_714;
pub const CMD_COMPARE_HIDE_SAME: i32 = 900_715;
/// `CMD_COMPARE_DOC + i`: compare with the open document of tab `i`.
pub const CMD_COMPARE_DOC: i32 = 900_750;
const CMD_COMPARE_DOC_END: i32 = 900_999;

/// Whether a command compares with one of the open documents.
pub fn is_document(id: i32) -> bool {
    (CMD_COMPARE_DOC..CMD_COMPARE_DOC_END).contains(&id)
}

pub fn handles(id: i32) -> bool {
    (CMD_COMPARE_SAVED..=CMD_COMPARE_HIDE_SAME).contains(&id)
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
    ("", 0),
    ("Classic Look", CMD_COMPARE_CLASSIC),
    ("Modern Look", CMD_COMPARE_MODERN),
    ("Unified View", CMD_COMPARE_UNIFIED),
    ("Hide Unchanged Lines", CMD_COMPARE_HIDE_SAME),
];

/// How comparisons look: the last entries of View > Compare, kept in
/// config.xml.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    pub modern: bool,
    /// One column instead of two, in the Modern Look.
    pub unified: bool,
    /// Without the lines far from a change, in the Modern Look.
    pub hide_same: bool,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            modern: true,
            unified: false,
            hide_same: false,
        }
    }
}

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
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Options {
    pub ignore_whitespace: bool,
    pub ignore_case: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    /// Most of a changed line is other text: its colour says so, and the
    /// Modern Look does not pick out the words.
    pub rewritten: bool,
}

/// A run of changed rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    pub rows: Range<usize>,
    /// The lines of each side it spans (empty where that side has none;
    /// then `start` is the line it goes before).
    pub left: Range<usize>,
    pub right: Range<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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

    /// The lines of the left side in unchanged rows.
    fn left_lines(&self, rows: &Range<usize>) -> Range<usize> {
        let of = |row: usize| self.rows.get(row).and_then(|r| r.left);
        let start = of(rows.start).unwrap_or_default();
        start
            ..rows
                .end
                .checked_sub(1)
                .and_then(of)
                .map_or(start, |l| l + 1)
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
            rewritten: false,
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
        rewritten: false,
    };
    let mut steps = PAIRS;
    for op in ops {
        let (tag, ar, br) = op.as_tag_tuple();
        if tag == similar::DiffTag::Equal {
            for (i, j) in ar.zip(br) {
                rows.push(row(Some(i), Some(j), Kind::Same));
            }
            continue;
        }
        // the lines that became one another side by side, and between them as
        // far as both have some; the moved ones stand by themselves
        let mut pairs = alike(
            ar.clone().map(|i| (i, !moved_to.contains_key(&i))),
            br.clone().map(|j| (j, !moved_from.contains_key(&j))),
            (&na, &nb),
            &mut steps,
        );
        pairs.push((ar.end, br.end));
        let (mut i, mut j) = (ar.start, br.start);
        for (end_i, end_j) in pairs {
            while i < end_i || j < end_j {
                let to = moved_to.get(&i).filter(|_| i < end_i);
                let from = moved_from.get(&j).filter(|_| j < end_j);
                let mut r = match (to, from) {
                    (Some(_), _) => row(Some(i), None, Kind::Removed),
                    (None, Some(_)) => row(None, Some(j), Kind::Added),
                    _ if i < end_i && j < end_j => row(Some(i), Some(j), Kind::Changed),
                    _ if i < end_i => row(Some(i), None, Kind::Removed),
                    _ => row(None, Some(j), Kind::Added),
                };
                r.moved = to.or(from).copied();
                i += usize::from(r.left.is_some());
                j += usize::from(r.right.is_some());
                rows.push(r);
            }
            // (the last one is the end of both)
            if i < ar.end && j < br.end {
                rows.push(row(Some(i), Some(j), Kind::Changed));
                (i, j) = (i + 1, j + 1);
            }
        }
    }
    for r in rows.iter_mut().filter(|r| r.kind == Kind::Changed) {
        let (Some(i), Some(j)) = (r.left, r.right) else {
            continue;
        };
        (r.left_marks, r.right_marks) = inline(a[i], b[j], o);
        let most = |marks: &[Range<usize>], line: &str| {
            let changed = marks.iter().map(|m| m.len()).sum::<usize>();
            changed * 5 > line.trim().chars().count() * 3
        };
        r.rewritten = most(&r.left_marks, a[i]) || most(&r.right_marks, b[j]);
    }
    Diff::of(rows)
}

/// How many pairs of lines [`alike`] may look at in one comparison: it is
/// made again while typing.
const PAIRS: usize = 40_000;

/// The lines of a changed block that are the same line in two versions, in
/// order: a line put in at the top of the block does not set every other one
/// beside the wrong one. `left` and `right` are the block's lines, and whether
/// each can be paired; `steps` is how many pairs may still be looked at.
fn alike(
    left: impl Iterator<Item = (usize, bool)>,
    right: impl Iterator<Item = (usize, bool)>,
    (a, b): (&[String], &[String]),
    steps: &mut usize,
) -> Vec<(usize, usize)> {
    let (left, right): (Vec<_>, Vec<_>) = (left.collect(), right.collect());
    let (n, m) = (left.len(), right.len());
    // one line each: they are beside each other anyway
    if n * m <= 1 || n.saturating_mul(m) > *steps {
        return Vec::new();
    }
    *steps -= n * m;
    // the words of a line, sorted, and how many letters they have
    let bag = |line: &String, free: bool| {
        let mut w: Vec<String> = words(line)
            .into_iter()
            .filter(|w| free && !w.trim().is_empty())
            .take(200)
            .map(str::to_string)
            .collect();
        w.sort_unstable();
        let size: usize = w.iter().map(String::len).sum();
        (w, size)
    };
    let la: Vec<_> = left.iter().map(|&(i, free)| bag(&a[i], free)).collect();
    let lb: Vec<_> = right.iter().map(|&(j, free)| bag(&b[j], free)).collect();
    // out of 1000; 0 for two lines that have less than half in common
    let score = |(x, nx): &(Vec<String>, usize), (y, ny): &(Vec<String>, usize)| {
        if (nx.min(ny) * 4) < nx + ny {
            return 0;
        }
        let (mut i, mut j, mut same) = (0, 0, 0);
        while i < x.len() && j < y.len() {
            match x[i].cmp(&y[j]) {
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
                std::cmp::Ordering::Equal => {
                    same += x[i].len();
                    (i, j) = (i + 1, j + 1);
                }
            }
        }
        let s = 2000 * same / (nx + ny).max(1);
        if s >= 500 {
            s
        } else {
            0
        }
    };
    let scores: Vec<usize> = la
        .iter()
        .flat_map(|x| lb.iter().map(move |y| score(x, y)))
        .collect();
    // the best that lines i.. and j.. can do
    let mut best = vec![0; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let one = scores[i * m + j];
            let with = if one > 0 {
                one + best[at(i + 1, j + 1)]
            } else {
                0
            };
            best[at(i, j)] = with.max(best[at(i + 1, j)]).max(best[at(i, j + 1)]);
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < n && j < m {
        let one = scores[i * m + j];
        if one > 0 && best[at(i, j)] == one + best[at(i + 1, j + 1)] {
            out.push((left[i].0, right[j].0));
            (i, j) = (i + 1, j + 1);
        } else if best[at(i, j)] == best[at(i + 1, j)] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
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
            crate::native_lang::ui("No differences (with what is ignored)").into_owned()
        } else {
            crate::native_lang::ui("No differences").into_owned()
        };
    }
    let n = d.hunks.len();
    let at = current
        .map(|i| format!("{} of ", i + 1))
        .unwrap_or_default();
    let s = |n: usize| if n == 1 { "" } else { "s" };
    let mut out = format!("{at}{n} change{}  +{} −{}", s(n), d.added, d.removed);
    if d.moved > 0 {
        out += &crate::said!("  {} line{} moved", d.moved, s(d.moved));
    }
    out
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
    /// A version of the file that git has (crate::git::versions).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    Version,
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

/// Two texts being compared on another thread, or in a worker in the web app.
struct Job {
    of: Of,
    done: std::sync::mpsc::Receiver<Decorated>,
    #[cfg(target_arch = "wasm32")]
    _ticket: crate::platform::web_work::Ticket,
}

impl Job {
    #[cfg(target_arch = "wasm32")]
    fn start(of: Of, docs: [&Document; 2], style: Style, wake: egui::Context) -> Job {
        use crate::platform::web_work::{behind, COMPARE};
        let lens = docs.map(Document::len_lines);
        let options = of.options;
        let texts = docs.map(Document::frozen_text);
        let [left, right] = texts.clone().map(FrozenText::into_text);
        let (ticket, done) = behind(
            COMPARE,
            &(left, right, options),
            None,
            move || diff_of(texts, options).as_ref().clone(),
            move |d| decorated(Arc::new(d), lens, style),
            move || wake.request_repaint(),
        );
        Job {
            of,
            done,
            _ticket: ticket,
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start(of: Of, docs: [&Document; 2], style: Style, wake: egui::Context) -> Job {
        let (send, done) = std::sync::mpsc::channel();
        let texts = docs.map(Document::frozen_text);
        let lens = docs.map(Document::len_lines);
        let options = of.options;
        // without a thread `done` says that nobody will send
        let _ = std::thread::Builder::new()
            .name("compare".into())
            .spawn(move || {
                let d = diff_of(texts, options);
                let _ = send.send(decorated(d, lens, style));
                wake.request_repaint();
            });
        Job { of, done }
    }
}

fn diff_of(texts: [FrozenText; 2], o: Options) -> Arc<Diff> {
    let [left, right] = texts.map(FrozenText::into_text);
    Arc::new(diff(&left, &right, o))
}

/// In a worker of the web app: compares two texts for the page.
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn serve(head: &[u8]) -> Vec<u8> {
    let Ok((left, right, options)) = postcard::from_bytes::<(String, String, Options)>(head) else {
        return Vec::new();
    };
    postcard::to_stdvec(&diff(&left, &right, options)).unwrap_or_default()
}

/// What the decoration of the sides depends on, besides the diff.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Style {
    look: Look,
    dark: bool,
    /// Unchanged lines that were asked for (of the left side).
    open: Vec<Range<usize>>,
}

/// What a diff looks like: made of `diff` for texts of `lens` lines in
/// `style`.
#[derive(Clone)]
struct Decorated {
    diff: Arc<Diff>,
    lens: [usize; 2],
    style: Style,
    plan: Arc<Plan>,
    /// The left and the right side.
    sides: [Arc<Decor>; 2],
}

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
    /// Unchanged lines that Hide Unchanged Lines shows after all.
    open: Vec<Range<usize>>,
    /// The row at the top of the view.
    top_row: usize,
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
            open: Vec::new(),
            top_row: 0,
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
/// it is made again: at once for short texts, on another thread (in a worker
/// in the web app) for long ones. That one starts with `wake`, to draw the window again after it;
/// meanwhile this is the last one, for the lines there are now.
fn current_diff(app: &mut App, index: usize, wake: Option<&egui::Context>) -> Option<Arc<Diff>> {
    let _doing = crate::freeze::doing("comparing");
    let style = style_of(app, index)?;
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
                        diff: made.diff.clone(),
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
            if size <= AT_ONCE || !crate::quick_find::can_wait() {
                shown = Some(Shown {
                    of,
                    diff: diff_of(docs.map(Document::frozen_text), options),
                    exact: true,
                });
                job = None;
            } else if let (None, Some(ctx)) = (&job, wake) {
                job = Some(Job::start(of, docs, style, ctx.clone()));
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

/// Compares tab `index` with a version of its file that git has. The
/// comparison with another version goes on with this one.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn compare_with_version(app: &mut App, index: usize, title: String, text: String) {
    let id = app.tabs[index].id;
    match app.compares.get_mut(&id) {
        Some(c) if c.source == Source::Version && c.other_title == title => {
            if c.other != text {
                c.set_other(text);
            }
        }
        _ => start(app, index, Source::Version, title, text),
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
            Some(text) => start(
                app,
                index,
                Source::Clipboard,
                crate::native_lang::ui("Clipboard").into_owned(),
                text,
            ),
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
            start(
                app,
                index,
                Source::Selection,
                crate::native_lang::ui("Clipboard").into_owned(),
                text,
            );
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
        CMD_COMPARE_CLASSIC | CMD_COMPARE_MODERN | CMD_COMPARE_UNIFIED | CMD_COMPARE_HIDE_SAME => {
            let look = &mut app.compare_look;
            match id {
                CMD_COMPARE_UNIFIED => look.unified = !look.unified,
                CMD_COMPARE_HIDE_SAME => look.hide_same = !look.hide_same,
                _ => look.modern = id == CMD_COMPARE_MODERN,
            }
            for c in app.compares.values_mut() {
                // (what was unfolded folds again the next time)
                c.open.clear();
                // what is on screen stays there
                c.scroll_to = Some(match c.top_row {
                    0 => 0,
                    row => row + ABOVE,
                });
            }
        }
        CMD_COMPARE_REFRESH => {
            let source = app.compares.get(&tab_id).map(|c| c.source.clone());
            #[cfg(not(target_arch = "wasm32"))]
            if source == Some(Source::Version) {
                crate::git::versions::refresh(app, ctx, tab_id);
            }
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
                    | CMD_COMPARE_CLASSIC
                    | CMD_COMPARE_MODERN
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
        CMD_COMPARE_UNIFIED | CMD_COMPARE_HIDE_SAME => app.compare_look.modern,
        CMD_COMPARE_SAVED | CMD_COMPARE_HEAD => app.tabs[di].doc.path.is_some(),
        CMD_COMPARE_SELECTION_CLIPBOARD => !app.tabs[di].doc.sel.is_empty(),
        _ => true,
    }
}

/// Whether a menu entry of View > Compare shows a check mark.
pub fn checked(app: &App, id: i32) -> bool {
    let look = app.compare_look;
    match id {
        CMD_COMPARE_CLASSIC => return !look.modern,
        CMD_COMPARE_MODERN => return look.modern,
        CMD_COMPARE_UNIFIED => return look.modern && look.unified,
        CMD_COMPARE_HIDE_SAME => return look.modern && look.hide_same,
        _ => {}
    }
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
    /// A line that is another one now, where a plugin has one colour for
    /// both sides.
    Changed,
}

impl Tint {
    /// The full colour, of a bar in the Modern Look.
    fn bar(self, dark: bool) -> Color32 {
        let r = roles();
        if crate::roles::high() {
            return match self {
                Tint::Removed => r.bad,
                Tint::Added => r.good,
                Tint::Moved => r.special,
                Tint::Changed => r.warn,
            };
        }
        let c = Color32::from_rgb;
        match (self, dark) {
            (Tint::Removed, true) => c(0xF8, 0x51, 0x49),
            (Tint::Removed, false) => c(0xD1, 0x24, 0x2F),
            (Tint::Added, true) => c(0x3F, 0xB9, 0x50),
            (Tint::Added, false) => c(0x1A, 0x7F, 0x37),
            (Tint::Moved, true) => c(0xA3, 0x71, 0xF7),
            (Tint::Moved, false) => c(0x82, 0x50, 0xDF),
            (Tint::Changed, true) => c(0xD2, 0x99, 0x22),
            (Tint::Changed, false) => c(0xB0, 0x78, 0x00),
        }
    }

    /// What a colour of a plugin means: red, green, yellow and blue. None
    /// for a grey.
    fn like(c: Color32) -> Option<Tint> {
        let [r, g, b, _] = c.to_srgba_unmultiplied().map(i32::from);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let spread = max - min;
        if spread < 12 {
            return None;
        }
        let hue = if max == r {
            60 * (g - b) / spread
        } else if max == g {
            120 + 60 * (b - r) / spread
        } else {
            240 + 60 * (r - g) / spread
        };
        Some(match hue {
            ..25 | 320.. => Tint::Removed,
            25..75 => Tint::Changed,
            75..170 => Tint::Added,
            _ => Tint::Moved,
        })
    }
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
    /// The lines that are left out (Hide Unchanged Lines). Empty: none.
    pub hidden: Vec<bool>,
    pub dark: bool,
    pub modern: bool,
    /// The rows under and above lines hold the lines of the other side,
    /// which [`show`] writes there.
    pub unified: bool,
}

/// Unchanged lines that Hide Unchanged Lines keeps beside a change, and how
/// many it has to save to leave any out.
const CONTEXT: usize = 3;
const WORTH_HIDING: usize = 3;

/// The rows above a change when it is gone to.
const ABOVE: usize = 3;

/// The rows of a comparison that are on the screen. (Rows of the [`Diff`]
/// are "rows" here, those on the screen "places".)
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// How many places there are.
    total: usize,
    /// The place of each row. A row that is left out has that of the strip
    /// in its stead, and one of a [`unified`](Self::unified) view with a
    /// line of both sides that of the right one.
    at: Vec<usize>,
    /// The places of each change.
    hunks: Vec<Range<usize>>,
    /// The rows left out, each with one place that says so.
    strips: Vec<(usize, Range<usize>)>,
    /// In a unified view, the places of the lines of the left side, and
    /// their rows.
    old: Vec<(usize, usize)>,
    unified: bool,
}

impl Plan {
    fn new(d: &Diff, style: &Style) -> Plan {
        let mut out = Plan {
            unified: style.look.modern && style.look.unified,
            at: Vec::with_capacity(d.rows.len()),
            ..Default::default()
        };
        let folds = match style.look.modern && style.look.hide_same {
            true => unchanged_rows(d, &style.open),
            false => Vec::new(),
        };
        let mut folds = folds.into_iter().peekable();
        let mut hunks = d.hunks.iter().peekable();
        while out.at.len() < d.rows.len() {
            let row = out.at.len();
            let y = out.total;
            if let Some(f) = folds.next_if(|f| f.start == row) {
                out.at.resize(f.end, y);
                out.strips.push((y, f));
                out.total += 1;
            } else if let Some(h) = hunks.next_if(|h| h.rows.start == row) {
                if out.unified {
                    let (mut old, mut new) = (y, y + h.left.len());
                    for (i, r) in h.rows.clone().zip(&d.rows[h.rows.clone()]) {
                        let mut place = old;
                        if r.left.is_some() {
                            out.old.push((old, i));
                            old += 1;
                        }
                        if r.right.is_some() {
                            place = new;
                            new += 1;
                        }
                        out.at.push(place);
                    }
                    out.total = new;
                } else {
                    out.at.extend((0..h.rows.len()).map(|n| y + n));
                    out.total += h.rows.len();
                }
                out.hunks.push(y..out.total);
            } else {
                out.at.push(y);
                out.total += 1;
            }
        }
        out
    }

    /// The place of a row, or the one after the last.
    fn place(&self, row: usize) -> usize {
        self.at.get(row).copied().unwrap_or(self.total)
    }

    /// The first row at a place or after it.
    fn row_at(&self, place: usize) -> usize {
        let at = self.at.iter().position(|&p| p >= place);
        at.unwrap_or(self.at.len())
    }
}

/// The unchanged rows of `d` that are left out: not those near a change, and
/// not the ones whose left lines are in `open`.
fn unchanged_rows(d: &Diff, open: &[Range<usize>]) -> Vec<Range<usize>> {
    if d.hunks.is_empty() {
        return Vec::new();
    }
    let starts = std::iter::once(0).chain(d.hunks.iter().map(|h| h.rows.end + CONTEXT));
    let ends = d.hunks.iter().map(|h| h.rows.start.saturating_sub(CONTEXT));
    starts
        .zip(ends.chain([d.rows.len()]))
        .map(|(a, b)| a..b)
        .filter(|r| r.start + WORTH_HIDING < r.end)
        .filter(|r| {
            let left = d.left_lines(r);
            !open
                .iter()
                .any(|o| o.start < left.end && left.start < o.end)
        })
        .collect()
}

impl Decor {
    /// The left or the right side of `d`, whose text has `lines` lines.
    /// `total` is how many rows both sides take.
    fn new(d: &Diff, plan: &Plan, right: bool, lines: usize, total: usize, style: &Style) -> Decor {
        let mut out = Decor {
            dark: style.dark,
            modern: style.look.modern,
            unified: plan.unified,
            ..Default::default()
        };
        let gap = |out: &mut Decor, last: Option<usize>, n: usize| match last {
            Some(l) => *out.gaps.entry(l).or_default() += n,
            None => out.above += n,
        };
        // the last line, and the last one that is not left out
        let (mut last, mut seen) = (None, None);
        let mut strips = plan.strips.iter().peekable();
        let mut hunks = d.hunks.iter().peekable();
        for (i, row) in d.rows.iter().enumerate() {
            let (line, marks) = if right {
                (row.right, &row.right_marks)
            } else {
                (row.left, &row.left_marks)
            };
            while strips.next_if(|s| s.1.end <= i).is_some() {}
            if let Some((_, rows)) = strips.peek().filter(|s| s.1.contains(&i)) {
                if rows.start == i {
                    gap(&mut out, seen, 1);
                }
                if let Some(line) = line {
                    out.hidden.resize(lines.max(line + 1), false);
                    out.hidden[line] = true;
                    last = Some(line);
                }
                continue;
            }
            // the lines that went, above those that came
            if let Some(h) = hunks.next_if(|h| h.rows.start == i) {
                if plan.unified && !h.left.is_empty() {
                    gap(&mut out, seen, h.left.len());
                }
            }
            let Some(line) = line else {
                if !plan.unified {
                    gap(&mut out, seen, 1);
                }
                continue;
            };
            last = Some(line);
            seen = last;
            if row.kind != Kind::Same {
                let kind = match (row.moved, right) {
                    (Some(_), _) => Tint::Moved,
                    (None, true) => Tint::Added,
                    (None, false) => Tint::Removed,
                };
                let marks = match out.modern && row.rewritten {
                    true => Vec::new(),
                    false => marks.clone(),
                };
                out.lines.insert(line, LineLook { kind, marks });
            }
        }
        // the empty line after a final line ending has no row of its own
        let shown = last.map_or(0, |l| l + 1);
        let more = lines.saturating_sub(shown);
        let rows = plan.total + more;
        if rows < total {
            let end = if more > 0 { lines.checked_sub(1) } else { seen };
            gap(&mut out, end, total - rows);
        }
        out
    }

    /// The colours of a line and of its changed words.
    pub fn colours(&self, tint: Tint) -> (Color32, Color32) {
        let c = Color32::from_rgba_unmultiplied;
        if self.modern && !crate::roles::high() {
            let bar = tint.bar(self.dark);
            let of = |alpha| c(bar.r(), bar.g(), bar.b(), alpha);
            return match self.dark {
                true => (of(0x30), of(0x70)),
                false => (of(0x1C), of(0x48)),
            };
        }
        let r = crate::roles::roles_on(self.dark);
        match tint {
            Tint::Removed => (r.removed, r.removed_word),
            Tint::Added => (r.added, r.added_word),
            Tint::Moved => (r.moved, r.moved_word),
            Tint::Changed => (r.edited, r.edited_word),
        }
    }

    /// The corners of what is behind a changed word.
    pub fn rounding(&self) -> f32 {
        if self.modern {
            3.0
        } else {
            1.0
        }
    }

    /// The rows a side has no line for: hatched, or a little darker in the
    /// Modern Look. (In a unified view the other side's lines are there.)
    pub fn paint_gap(&self, painter: &egui::Painter, gap: Rect, row_h: f32, ink: Color32) {
        if self.unified {
            return;
        }
        if self.modern {
            painter.rect_filled(gap, 0.0, ink.gamma_multiply(0.10));
        } else {
            hatch(painter, gap, row_h, ink.gamma_multiply(0.3));
        }
    }
}

/// The marks of a plugin that compares documents (ComparePlus) in the Modern
/// Look: its colours of whole lines become ours, and its icons bars. A line
/// is one of its when it has both a colour and a picture in the margin, as no
/// other known plugin draws them.
pub fn modernise(decor: &mut crate::editor::PluginDecor, dark: bool) {
    let ours = Decor {
        dark,
        modern: true,
        ..Default::default()
    };
    for look in decor.lines.values_mut() {
        let (Some(back), Some(_)) = (look.background, look.image) else {
            continue;
        };
        let Some(tint) = Tint::like(back) else {
            continue;
        };
        look.background = Some(ours.colours(tint).0);
        look.bar = Some(tint.bar(dark));
        (look.symbol, look.image) = (None, None);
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
    /// Show these unchanged rows that are left out.
    Unfold(Range<usize>),
}

const HEADER_H: f32 = 28.0;
const RULER_W: f32 = 12.0;
const ARROW_W: f32 = 22.0;
/// The bar along changed lines in the Modern Look.
const BAR_W: f32 = 3.0;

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

/// How tab `index`'s comparison is drawn.
fn style_of(app: &App, index: usize) -> Option<Style> {
    let c = of(app, index)?;
    let mut look = app.compare_look;
    // (text from right to left has its margin on the other side)
    look.unified &= !side_of(app, index, c.right()).is_some_and(|(_, v)| v.rtl);
    Some(Style {
        look,
        dark: app.theme.is_dark(),
        open: c.open.clone(),
    })
}

/// The gaps and the colours of both sides, whose texts have `lens` lines.
fn decorated(d: Arc<Diff>, lens: [usize; 2], style: Style) -> Decorated {
    let plan = Plan::new(&d, &style);
    let shown = |right: bool| {
        d.rows
            .iter()
            .rev()
            .find_map(|r| if right { r.right } else { r.left })
            .map_or(0, |l| l + 1)
    };
    let extra = |right: bool| match right || !plan.unified {
        true => lens[right as usize].saturating_sub(shown(right)),
        // (only the right side is there)
        false => 0,
    };
    let total = plan.total + extra(false).max(extra(true));
    let of = |right: bool| {
        let lines = lens[right as usize];
        Arc::new(Decor::new(&d, &plan, right, lines, total, &style))
    };
    let sides = [of(false), of(true)];
    Decorated {
        diff: d,
        lens,
        style,
        plan: Arc::new(plan),
        sides,
    }
}

/// Gives each side its gaps and colours, and where to scroll to: a row that
/// comes near the top.
fn decorate(
    app: &mut App,
    index: usize,
    d: &Arc<Diff>,
    right: Side,
    jump: Option<usize>,
    row_h: f32,
) -> Arc<Plan> {
    let count = |s: Side| side_of(app, index, s).map_or(1, |(doc, _)| doc.len_lines());
    let lens = [count(Side::Other), count(right)];
    let tab_id = app.tabs[index].id;
    let Some(style) = style_of(app, index) else {
        return Arc::default();
    };
    let Some(c) = app.compares.get_mut(&tab_id) else {
        return Arc::default();
    };
    let fresh = c
        .decor
        .as_ref()
        .is_some_and(|m| Arc::ptr_eq(&m.diff, d) && m.lens == lens && m.style == style);
    if !fresh {
        c.decor = Some(decorated(d.clone(), lens, style));
    }
    let Some(Decorated { plan, sides, .. }) = c.decor.clone() else {
        return Arc::default();
    };
    let jump = jump.map(|row| plan.place(row).saturating_sub(ABOVE) as f32 * row_h);
    for (side, decor) in [Side::Other, right].into_iter().zip(sides) {
        if let Some((_, view)) = side_mut(app, index, side) {
            let v = view.compare.get_or_insert_default();
            v.decor = decor;
            if let Some(y) = jump {
                v.scroll_to = Some(vec2(v.scrolled.x, y));
            }
        }
    }
    plan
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
    let entries = if crate::context_menu::opening(ui.ctx()) {
        crate::context_menu::editor_menu().entries(app)
    } else {
        Vec::new()
    };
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
            commands.extend(crate::context_menu::show(ui, &entries));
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
    // it went to lines that are left out: here they are
    let strips = c.decor.iter().flat_map(|m| &m.plan.strips);
    let strip = c
        .caret_row
        .and_then(|row| strips.map(|s| &s.1).find(|rows| rows.contains(&row)));
    if let Some(rows) = strip {
        c.open.push(d.left_lines(rows));
    }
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
    let mut bar = Bar::new(ui, "compare", full.min, full.width(), HEADER_H, 2.0);
    let header = bar.rect;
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
        bar.left(ui, |ui| {
            ui.label(egui::RichText::new(&left_title).strong());
            ui.weak("↔");
            ui.label(egui::RichText::new(&right_title).strong());
            ui.add_space(12.0);
            if app.compares[&tab_id].shown.is_none() {
                ui.weak("Comparing…");
            } else {
                ui.weak(summary(&d, current, options));
            }
        });
        bar.right(ui, |ui| {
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
            let look = app.compare_look;
            if ui
                .selectable_label(look.modern, "◐")
                .on_hover_text("Modern Look (off: the Classic Look)")
                .clicked()
            {
                ask = Some(Ask::Command(match look.modern {
                    true => CMD_COMPARE_CLASSIC,
                    false => CMD_COMPARE_MODERN,
                }));
            }
            if look.modern {
                if ui
                    .selectable_label(look.unified, "☰")
                    .on_hover_text("Unified View: one column, without two sides")
                    .clicked()
                {
                    ask = Some(Ask::Command(CMD_COMPARE_UNIFIED));
                }
                if ui
                    .selectable_label(look.hide_same, "⋯")
                    .on_hover_text("Hide Unchanged Lines")
                    .clicked()
                {
                    ask = Some(Ask::Command(CMD_COMPARE_HIDE_SAME));
                }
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
        bar.done(ui);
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

    // as the editors have it
    let row_h = ui.fonts_mut(|f| f.row_height(&font)).ceil();
    let jump = app
        .compares
        .get_mut(&tab_id)
        .and_then(|c| c.scroll_to.take());
    let plan = decorate(app, index, &d, right, jump, row_h);
    let modern = app.compare_look.modern;
    let unified = plan.unified;
    if unified {
        // the other side is not there to type in
        if let Some(c) = app.compares.get_mut(&tab_id) {
            c.side = right;
        }
    }

    // the two columns, the arrows between them, and the ruler
    let body = Rect::from_min_max(pos2(full.left(), header.bottom()), full.max);
    let content = Rect::from_min_max(body.min, pos2(body.right() - RULER_W, body.bottom()));
    // two arrows where the other text can take changes too
    let both_ways = app.compares[&tab_id].takes_changes();
    let middle_w = match (unified, both_ways) {
        (true, _) => 0.0,
        (_, true) => 2.0 * ARROW_W,
        _ => ARROW_W,
    };
    let half = match unified {
        true => 0.0,
        false => (content.width() - middle_w) / 2.0,
    };
    let left_col = Rect::from_min_size(content.min, vec2(half, content.height()));
    let mid = Rect::from_min_size(
        pos2(left_col.right(), content.top()),
        vec2(middle_w, content.height()),
    );
    let right_col = Rect::from_min_max(pos2(mid.right(), content.top()), content.max);
    // with Swap Sides the document is drawn on the left
    let (other_col, doc_col) = if swapped && !unified {
        (right_col, left_col)
    } else {
        (left_col, right_col)
    };
    let before = texts_at(app, index, right);
    for (side, col) in [(Side::Other, other_col), (right, doc_col)] {
        if unified && side == Side::Other {
            continue;
        }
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
    let drawn = match unified {
        true => side_of(app, index, right)
            .and_then(|(_, v)| v.compare.as_ref())
            .map_or(0.0, |c| c.top),
        false => follow(app, ui.ctx(), index, right),
    };
    if texts_at(app, index, right) != before {
        // line the sides up again at once
        ui.ctx().request_repaint();
    }
    note_caret(app, index, &d);

    // the first place shown, and the one after the last
    let top = content.top() - drawn;
    let first = (drawn / row_h).floor().max(0.0) as usize;
    let last = ((drawn + content.height()) / row_h).ceil().max(0.0) as usize;
    let visible = first.min(plan.total)..last.min(plan.total);
    let row_y = |place: usize| top + place as f32 * row_h;
    if let Some(c) = app.compares.get_mut(&tab_id) {
        c.top_row = plan.row_at(first);
    }
    // the changes on screen
    let on_screen = |h: &usize| {
        let places = &plan.hunks[*h];
        places.start < visible.end && places.end > visible.start
    };
    let seen: Vec<usize> = (0..d.hunks.len()).filter(on_screen).collect();
    if modern {
        if unified {
            old_lines(app, ui, index, right, &d, &plan, doc_col, (row_y(0), row_h));
        }
        for (side, col) in [(Side::Other, other_col), (right, doc_col)] {
            if unified && side == Side::Other {
                continue;
            }
            let Some((_, view)) = side_of(app, index, side) else {
                continue;
            };
            let margin = Margin {
                area: view.text_area.filter(|_| !view.rtl),
                col,
                font: &font,
                dark: t.is_dark(),
            };
            let clip = painter.with_clip_rect(col);
            for h in &seen {
                let rows = d.hunks[*h].rows.clone();
                margin.paint(
                    &clip,
                    &d,
                    &plan,
                    rows,
                    side != Side::Other,
                    &visible,
                    row_y,
                    row_h,
                );
            }
        }
    }

    // where a moved block went to, or came from
    let small = FontId::proportional((app.settings.font_size * 0.8).max(9.0));
    let moved = seen.iter().flat_map(|h| d.hunks[*h].rows.clone());
    for ri in moved.filter(|ri| visible.contains(&plan.at[*ri])) {
        let row = &d.rows[ri];
        let Some(there) = row.moved else {
            continue;
        };
        let is_right = row.right.is_some();
        let continues = ri.checked_sub(1).map(|p| &d.rows[p]).is_some_and(|p| {
            p.right.is_some() == is_right && p.moved.is_some_and(|m| m + 1 == there)
        });
        if continues && visible.contains(&plan.at[ri - 1]) {
            continue;
        }
        let col = if is_right { doc_col } else { other_col };
        let from = if is_right { "from" } else { "to" };
        let text = crate::said!("Moved {from} line {}", there + 1);
        let clip = painter.with_clip_rect(col);
        let galley = clip.layout_no_wrap(text.clone(), small.clone(), t.text);
        let size = galley.size() + vec2(10.0, 0.0);
        let r = Rect::from_min_size(
            pos2(
                // (left of the button to revert a change)
                col.right() - size.x - if unified { 86.0 } else { 16.0 },
                row_y(plan.at[ri]) + (row_h - size.y) / 2.0,
            ),
            size,
        );
        let id = ui.scope_id().with(("compare_moved", tab_id, ri));
        let resp = ui.interact(r.intersect(col), id, Sense::click());
        crate::a11y::button(&resp, &text);
        let edge = if resp.hovered() {
            t.accent
        } else {
            roles().special
        };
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

    // one column: a button on the first line of each change takes it back
    // (not into an old version of a file, which is shown as it was)
    let fixed = app.tabs[di].view.read_only && app.compares[&tab_id].source == Source::Version;
    if unified && right != Side::Frozen && !fixed {
        let clip = painter.with_clip_rect(doc_col);
        for &hi in seen
            .iter()
            .filter(|h| plan.hunks[**h].start >= visible.start)
        {
            let galley = clip.layout_no_wrap(
                crate::native_lang::ui("Revert").into_owned(),
                small.clone(),
                t.text,
            );
            let size = galley.size() + vec2(12.0, 0.0);
            let y = row_y(plan.hunks[hi].start) + (row_h - size.y) / 2.0;
            let r = Rect::from_min_size(pos2(doc_col.right() - size.x - 16.0, y), size);
            let id = ui.scope_id().with(("compare_revert", tab_id, hi));
            let resp = ui.interact(r.intersect(doc_col), id, Sense::click());
            crate::a11y::button(&resp, "Copy this change to the document");
            let on = resp.hovered() || current == Some(hi);
            let edge = Stroke::new(1.0, if on { t.accent } else { t.line });
            clip.rect(r, 3.0, t.bg, edge, egui::StrokeKind::Inside);
            clip.galley(r.min + vec2(6.0, 0.0), galley, t.text);
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Revert this change: put the lines that went back")
                .clicked()
            {
                ask = Some(Ask::Revert(hi));
            }
        }
    }

    // the middle: an arrow on the first row of each change copies it
    painter.rect_filled(mid, 0.0, colors.margin_bg);
    let mid_painter = painter.with_clip_rect(mid);
    if modern && !unified {
        // the colours of the two sides, one into the other
        let ink = Decor {
            dark: t.is_dark(),
            modern,
            ..Default::default()
        };
        for ri in seen.iter().flat_map(|h| d.hunks[*h].rows.clone()) {
            let y = row_y(plan.at[ri]);
            if !visible.contains(&plan.at[ri]) {
                continue;
            }
            let row = &d.rows[ri];
            let tint = |there: Option<usize>, tint| match (there, row.moved) {
                (None, _) => Color32::TRANSPARENT,
                (_, Some(_)) => ink.colours(Tint::Moved).0,
                _ => ink.colours(tint).0,
            };
            let mut sides = [tint(row.left, Tint::Removed), tint(row.right, Tint::Added)];
            if swapped {
                sides.reverse();
            }
            let band = Rect::from_x_y_ranges(mid.x_range(), y..=y + row_h);
            blend(&mid_painter, band, sides);
        }
    }
    if right != Side::Frozen && !unified && !fixed {
        for &hi in &seen {
            let places = &plan.hunks[hi];
            let y = row_y(places.start);
            if current == Some(hi) {
                let band = Rect::from_x_y_ranges(mid.x_range(), y..=row_y(places.end));
                if modern {
                    let edge = Stroke::new(1.0, t.accent);
                    mid_painter.rect_stroke(band, 2.0, edge, egui::StrokeKind::Inside);
                } else {
                    mid_painter.rect_filled(band, 0.0, t.accent.gamma_multiply(0.18));
                }
            }
            if places.start < visible.start {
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

    // unchanged lines that are left out: a strip that brings them back
    for (place, rows) in plan.strips.iter().filter(|s| visible.contains(&s.0)) {
        let y = row_y(*place);
        let strip = Rect::from_x_y_ranges(content.x_range(), y..=y + row_h);
        let strip = strip.intersect(content);
        let id = ui.scope_id().with(("compare_strip", tab_id, rows.start));
        let resp = ui.interact(strip, id, Sense::click());
        let text = format!("Show {} unchanged lines", rows.len());
        crate::a11y::button(&resp, &text);
        painter.rect_filled(strip, 0.0, t.bg);
        let ink = if resp.hovered() { t.accent } else { t.dim_text };
        painter.with_clip_rect(content).text(
            pos2(content.center().x, y + row_h / 2.0),
            egui::Align2::CENTER_CENTER,
            crate::said!("⋯  {} unchanged lines  ⋯", rows.len()),
            small.clone(),
            ink,
        );
        if resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(text)
            .clicked()
        {
            ask = Some(Ask::Unfold(rows.clone()));
        }
    }

    // the ruler: every change, and where the view is
    let ruler = Rect::from_min_max(pos2(content.right(), body.top()), body.max);
    painter.rect_filled(ruler, 0.0, colors.margin_bg);
    let n = plan.total.max(1) as f32;
    let ry = |place: usize| ruler.top() + ruler.height() * place as f32 / n;
    let mut painted = f32::MIN;
    for (h, places) in d.hunks.iter().zip(&plan.hunks) {
        // thousands of changes are not thousands of marks
        let a = ry(places.start);
        let b = ry(places.end).max(a + 2.0);
        if b < painted + 0.5 {
            continue;
        }
        painted = b;
        let rows = &d.rows[h.rows.clone()];
        let moved = rows.iter().filter(|r| r.moved.is_some()).count();
        let colour = if moved * 2 > rows.len() {
            roles().special
        } else if rows.iter().all(|r| r.kind == Kind::Removed) {
            roles().bad
        } else if rows.iter().all(|r| r.kind == Kind::Added) {
            roles().good
        } else {
            roles().changed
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
        let place = (((p.y - ruler.top()) / ruler.height()) * n) as usize;
        let row = plan.row_at(place);
        if let Some(c) = app.compares.get_mut(&tab_id) {
            c.scroll_to = Some(row.saturating_add(ABOVE).min(d.rows.len()));
            ui.ctx().request_repaint();
        }
    }
    // the gap between the columns
    for x in [mid.left(), mid.right()].into_iter().filter(|_| !unified) {
        painter.vline(x, body.y_range(), Stroke::new(1.0, t.line));
    }

    // a click on these takes the keyboard from the editor: back to it
    if let Some(Ask::Revert(_) | Ask::Push(_) | Ask::Unfold(_)) = &ask {
        let side = app.compares.get(&tab_id).map(|c| c.side);
        if let Some((_, view)) = side.and_then(|s| side_mut(app, index, s)) {
            view.focus = true;
        }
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
        Some(Ask::Unfold(rows)) => {
            if let Some(c) = app.compares.get_mut(&tab_id) {
                c.open.push(d.left_lines(&rows));
            }
            ui.ctx().request_repaint();
        }
        None => {}
    }
    if texts_at(app, index, right) != before {
        ui.ctx().request_repaint();
    }
    let ctx = ui.ctx().clone();
    open_edited(app, &ctx, tab_id);
}

/// A colour going over into another, from left to right.
fn blend(painter: &egui::Painter, r: Rect, [left, right]: [Color32; 2]) {
    let mut mesh = egui::Mesh::default();
    for (at, colour) in [
        (r.left_top(), left),
        (r.right_top(), right),
        (r.right_bottom(), right),
        (r.left_bottom(), left),
    ] {
        mesh.colored_vertex(at, colour);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

/// The margin of a side in the Modern Look.
struct Margin<'a> {
    /// None: only the bar is drawn.
    area: Option<crate::editor::TextArea>,
    col: Rect,
    font: &'a FontId,
    dark: bool,
}

impl Margin<'_> {
    /// The changed rows of a side: the line's colour goes on behind its
    /// number, with a bar at the edge. In a unified view they also have a
    /// sign, and the lines of the left side their number.
    #[allow(clippy::too_many_arguments)]
    fn paint(
        &self,
        painter: &egui::Painter,
        d: &Diff,
        plan: &Plan,
        rows: Range<usize>,
        right: bool,
        visible: &Range<usize>,
        row_y: impl Fn(usize) -> f32,
        row_h: f32,
    ) {
        let ours = Decor {
            dark: self.dark,
            modern: true,
            ..Default::default()
        };
        let widths = self.area.as_ref().map_or([0.0; 4], |a| a.margins);
        let x = self.col.left();
        let one = |place: usize, line: usize, tint: Tint, comes: bool| {
            if !visible.contains(&place) {
                return;
            }
            let y = row_y(place);
            let rows = y..=y + row_h;
            let all = Rect::from_x_y_ranges(x..=x + widths.iter().sum::<f32>(), rows.clone());
            painter.rect_filled(all, 0.0, ours.colours(tint).0);
            let bar = tint.bar(self.dark);
            painter.rect_filled(Rect::from_x_y_ranges(x..=x + BAR_W, rows), 0.0, bar);
            if !plan.unified || widths[1] <= 0.0 {
                return;
            }
            let mid = y + row_h / 2.0;
            painter.text(
                pos2(x + widths[0] + widths[1] / 2.0, mid),
                egui::Align2::CENTER_CENTER,
                if comes { "+" } else { "−" },
                self.font.clone(),
                bar,
            );
            if !comes && widths[0] > 0.0 {
                painter.text(
                    pos2(x + widths[0] - 4.0, mid),
                    egui::Align2::RIGHT_CENTER,
                    line + 1,
                    self.font.clone(),
                    bar,
                );
            }
        };
        let of = |row: usize, tint: Tint| match d.rows[row].moved {
            Some(_) => Tint::Moved,
            None => tint,
        };
        if plan.unified {
            let from = plan.old.partition_point(|o| o.1 < rows.start);
            for &(place, row) in plan.old[from..].iter().take_while(|o| o.1 < rows.end) {
                if let Some(line) = d.rows[row].left {
                    one(place, line, of(row, Tint::Removed), false);
                }
            }
        }
        for row in rows {
            let r = &d.rows[row];
            let (line, tint) = match right {
                true => (r.right, Tint::Added),
                false => (r.left, Tint::Removed),
            };
            if let Some(line) = line {
                one(plan.at[row], line, of(row, tint), right);
            }
        }
    }
}

/// Writes the lines of the other text into the rows that a unified view
/// keeps for them. `top` is where the first place is, with the height of one.
#[allow(clippy::too_many_arguments)]
fn old_lines(
    app: &mut App,
    ui: &Ui,
    index: usize,
    right: Side,
    d: &Diff,
    plan: &Plan,
    col: Rect,
    (top, row_h): (f32, f32),
) {
    let y_of = |place: usize| top + place as f32 * row_h;
    let from = plan.old.partition_point(|o| y_of(o.0 + 1) <= col.top());
    let seen: Vec<(usize, usize)> = plan.old[from..]
        .iter()
        .take_while(|o| y_of(o.0) < col.bottom())
        .copied()
        .collect();
    let of = |row: usize| d.rows[row].left;
    let ends = seen.first().zip(seen.last());
    let Some((first, last)) = ends.and_then(|(a, b)| of(a.1).zip(of(b.1))) else {
        return;
    };
    let Some((_, view)) = side_of(app, index, right) else {
        return;
    };
    let (Some(area), Some(on)) = (view.text_area, view.screen_rect) else {
        return;
    };
    let tab_id = app.tabs[index].id;
    let di = crate::views::document_index(app, index);
    let language = crate::lsp::language_of(app, di);
    let open = match app.compares[&tab_id].source {
        Source::Document(id) => match app.tabs.iter().position(|t| t.id == id) {
            Some(i) => Some(crate::views::document_index(app, i)),
            None => return,
        },
        _ => None,
    };
    let doc = match open {
        Some(i) => &app.tabs[i].doc,
        None => &app.compares[&tab_id].pane.doc,
    };
    // (for this moment the diff can be of a longer text)
    let last = last.min(doc.len_lines().saturating_sub(1));
    // as far as the window goes, also with letters narrower than a column
    let x = area.origin.x + on.left();
    let chars = ((col.right() - x) / area.cell.x).max(0.0) as usize * 4 + 8;
    let id = left_syntax_id(tab_id);
    let colours = app.extensions.store.theme();
    let shown = |_: usize| 0..chars;
    let runs = match language.name.strip_prefix("udl:") {
        Some(name) => app.udl.lines(id, name, doc, first, last + 1),
        None => app
            .syntax
            .lines_soon(id, language, doc, colours, first, last + 1, &shown),
    };
    let ink = app.settings.colors.fg;
    let font = app.settings.font_style.font(app.settings.font_size, false);
    let ours = Decor {
        dark: app.theme.is_dark(),
        modern: true,
        ..Default::default()
    };
    let text_left = col.left() + area.margins.iter().sum::<f32>();
    let clip = Rect::from_min_max(pos2(text_left, col.top()), col.max);
    let painter = ui.painter().with_clip_rect(clip.intersect(ui.clip_rect()));
    let mut widest = 0;
    for (place, row) in seen {
        let r = &d.rows[row];
        let Some(line) = r.left.filter(|l| *l <= last) else {
            continue;
        };
        let text = doc.line_text(line);
        widest = widest.max(crate::editor::col_of(&text, usize::MAX, area.tab));
        let y = y_of(place);
        let tint = match r.moved {
            Some(_) => Tint::Moved,
            None => Tint::Removed,
        };
        let (whole, strong) = ours.colours(tint);
        let band = Rect::from_x_y_ranges(clip.x_range(), y..=y + row_h);
        painter.rect_filled(band, 0.0, whole);
        // tabs as the editor has them: where each char is in the text drawn
        let mut drawn = String::new();
        let mut at = vec![0];
        for (c, from, to) in crate::editor::columns(text.chars().take(chars), 0, area.tab) {
            let n = match c {
                '\t' => to - from,
                _ => 1,
            };
            drawn.extend(std::iter::repeat_n(if c == '\t' { ' ' } else { c }, n));
            at.push(at.last().map_or(0, |a| a + n));
        }
        let place_of = |c: usize| at[c.min(at.len() - 1)];
        let runs: Vec<crate::syntax::Run> = runs
            .get(line - first)
            .into_iter()
            .flatten()
            .map(|run| crate::syntax::Run {
                start: place_of(run.start),
                end: place_of(run.end),
                ..*run
            })
            .collect();
        let galley = painter.layout_job(line_job(&drawn, Some(&runs), &font, ink));
        let x_at = |c: usize| {
            let cursor = egui::text::CCursor::new(place_of(c));
            x + galley.pos_from_cursor(cursor).min.x
        };
        for m in r.left_marks.iter().filter(|_| !r.rewritten) {
            let word = Rect::from_x_y_ranges(x_at(m.start)..=x_at(m.end), y..=y + row_h);
            painter.rect_filled(word, ours.rounding(), strong);
        }
        let lead = (row_h - galley.size().y) / 2.0;
        painter.galley(pos2(x, y + lead), galley, ink);
    }
    // a line longer than those of the document can be scrolled to as well
    if let Some((_, view)) = side_mut(app, index, right) {
        view.max_cols = view.max_cols.max(widest);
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

    fn plain() -> Style {
        Style {
            look: Look::default(),
            dark: false,
            open: Vec::new(),
        }
    }

    #[test]
    fn lines_drop_the_final_line_ending() {
        assert_eq!(lines("a\nb\n"), ["a", "b"]);
        assert_eq!(lines("a\r\nb"), ["a", "b"]);
        assert_eq!(lines(""), [""]);
        assert_eq!(lines("\n"), [""]);
    }

    /// A worker of the web app gives the diff the page would make.
    #[test]
    fn a_worker_compares_the_same() {
        let (a, b) = ("a\nb é\nc\nd\n", "A\nb e\nc\nx\nd\na\n");
        for ignore_case in [false, true] {
            let o = Options {
                ignore_case,
                ..Default::default()
            };
            let head = postcard::to_stdvec(&(a, b, o)).unwrap();
            assert_eq!(postcard::from_bytes(&serve(&head)), Ok(diff(a, b, o)));
        }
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

    /// A line put in at the top of a changed block does not set the others
    /// beside the wrong ones.
    #[test]
    fn changed_lines_are_beside_what_they_were() {
        let left = "let first = one(1);\nlet second = two(2);\n";
        let right = "// new\nlet first = one(10);\nlet second = two(20);\n";
        use Kind::*;
        assert_eq!(
            kinds(&diff(left, right, Options::default())),
            [
                (None, Some(0), Added),
                (Some(0), Some(1), Changed),
                (Some(1), Some(2), Changed),
            ]
        );
        // nothing alike: in order, as far as both have some
        assert_eq!(
            kinds(&diff("aaa\nbbb\n", "x\ny\nz\n", Options::default())),
            [
                (Some(0), Some(0), Changed),
                (Some(1), Some(1), Changed),
                (None, Some(2), Added),
            ]
        );
        assert!(diff("aaa\n", "x\n", Options::default()).rows[0].rewritten);
    }

    #[test]
    fn unified_rows_and_hidden_lines() {
        let line = |i: usize| format!("line {i}\n");
        let left: String = (0..30).map(line).collect();
        let right = left.replace("line 15\n", "changed 15\nmore\n");
        let d = diff(&left, &right, Options::default());
        let mut style = plain();
        style.look.unified = true;
        style.look.hide_same = true;
        let made = decorated(Arc::new(d.clone()), [31, 32], style.clone());
        // a strip, 3 lines, the change (1 went, 2 came), 3 lines, a strip
        let plan = &made.plan;
        assert_eq!(plan.strips, [(0, 0..12), (10, 20..31)]);
        assert_eq!(plan.hunks, std::slice::from_ref(&(4..7)));
        assert_eq!((plan.old.clone(), plan.total), (vec![(4, 15)], 11));
        let right = &made.sides[1];
        // the first strip is above, the other one under the last line seen,
        // and the line that went above those that came
        assert_eq!(right.above, 1);
        let gaps: Vec<_> = right.gaps.clone().into_iter().collect();
        assert_eq!(gaps, [(14, 1), (19, 1)]);
        let shown = |l: &usize| !right.hidden[*l];
        assert_eq!(
            (0..31).filter(shown).collect::<Vec<_>>(),
            Vec::from_iter(12..20)
        );

        // two columns: as many rows on both sides
        style.look.unified = false;
        let made = decorated(Arc::new(d.clone()), [31, 32], style.clone());
        assert_eq!(made.plan.total, 10);
        for (side, lines) in made.sides.iter().zip([31, 32]) {
            let hidden = side.hidden.iter().filter(|h| **h).count();
            let rows = side.above + lines - hidden + side.gaps.values().sum::<usize>();
            assert_eq!(rows, 11);
        }
        // one that was asked for is there again
        style.open.push(d.left_lines(&(0..12)));
        assert_eq!(Plan::new(&d, &style).strips.len(), 1);
        // and the Classic Look has none of it
        style.look.modern = false;
        assert_eq!(Plan::new(&d, &style).total, d.rows.len());
    }

    /// ComparePlus's own colours, light and dark.
    #[test]
    fn colours_of_a_plugin() {
        let of = |r, g, b| Tint::like(Color32::from_rgb(r, g, b));
        assert_eq!(of(0xE0, 0xFF, 0xE0), Some(Tint::Added));
        assert_eq!(of(0x05, 0x40, 0x05), Some(Tint::Added));
        assert_eq!(of(0xFF, 0xE0, 0xE0), Some(Tint::Removed));
        assert_eq!(of(0x4F, 0x16, 0x16), Some(Tint::Removed));
        assert_eq!(of(0xFF, 0xFF, 0xD0), Some(Tint::Changed));
        assert_eq!(of(0xE6, 0xF0, 0xFF), Some(Tint::Moved));
        assert_eq!(of(0x30, 0x30, 0x30), None);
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
            let style = plain();
            let plan = Plan::new(&d, &style);
            let total = plan.total + extra(0).max(extra(1));
            let mut tops = Vec::new();
            for (i, &lines) in lens.iter().enumerate() {
                let decor = Decor::new(&d, &plan, i == 1, lines, total, &style);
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
