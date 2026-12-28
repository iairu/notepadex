//! A change that is offered but not made yet, shown in the text it changes:
//! the lines it takes away on red, and the ones it puts there on green, in
//! rows of their own under them. The document stays as it is until the
//! change is accepted (crate::agent::inline).

use crate::compare::{Decor, Diff, Kind, Tint};
use crate::syntax::Paint;
use egui::{pos2, vec2, Color32, FontId, Painter, Rect};
use std::collections::BTreeMap;
use std::ops::Range;

/// A piece of a new line in one look.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub text: String,
    /// None: the colour of the text.
    pub colour: Option<Color32>,
    /// One of the changed words of the line.
    pub changed: bool,
}

/// A row of a new line.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewRow {
    pub pieces: Vec<Piece>,
    /// The line goes on from the row above.
    pub wrapped: bool,
}

/// What an editor shows of a change that is offered.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Proposal {
    /// The lines that go, and their changed words (chars of the line).
    pub removed: BTreeMap<usize, Vec<Range<usize>>>,
    /// The new rows under a line, and those above the first one.
    pub under: BTreeMap<usize, Vec<NewRow>>,
    pub above: Vec<NewRow>,
    /// The widest new row, in columns.
    pub cols: usize,
    /// How many lines come, and the first line of each changed place.
    pub added: usize,
    pub places: Vec<usize>,
    /// The selection the change is for (in chars): not drawn, for the
    /// colours of the change to be seen.
    pub selection: (usize, usize),
    /// Room under a line, in points, for what asks to accept it.
    pub room: Option<(usize, f32)>,
    pub dark: bool,
}

/// How the new rows are written.
#[derive(Debug, Clone)]
pub struct Look {
    pub row_h: f32,
    /// The room above the letters in a row.
    pub lead: f32,
    pub font: FontId,
    pub ink: Color32,
}

/// What a [`Proposal`] is made of.
pub struct Change<'a> {
    /// The first of the lines that are written anew.
    pub first: usize,
    /// These lines as they are and as they would be.
    pub old: &'a str,
    pub new: &'a str,
    /// `new` as it is shown (secrets masked), with as many lines.
    pub shown: &'a str,
    /// The new text is still being written: the lines it has not come to
    /// yet are not gone.
    pub partial: bool,
    /// The colours of `new`, by its bytes.
    pub paint: &'a [(Range<usize>, Paint)],
    pub tab: usize,
    /// The columns of a row, when lines wrap.
    pub wrap: Option<usize>,
    pub dark: bool,
}

impl Proposal {
    pub fn new(c: &Change) -> Proposal {
        let mut out = Proposal {
            dark: c.dark,
            ..Default::default()
        };
        let new = crate::compare::lines(c.new);
        let shown = crate::compare::lines(c.shown);
        let old = crate::compare::lines(c.old);
        let reached = match c.partial {
            true => new.len().min(old.len()),
            false => old.len(),
        };
        let old = &old[..reached];
        let d = crate::compare::diff(&old.join("\n"), &new.join("\n"), Default::default());
        // where the lines of the new text begin, in bytes
        let starts: Vec<usize> = new
            .iter()
            .map(|l| l.as_ptr() as usize - c.new.as_ptr() as usize)
            .collect();
        for h in &d.hunks {
            let mut gone = h.left.clone();
            if c.partial && gone.end == reached {
                // these may still come
                gone.end = gone.end.min(gone.start + h.right.len());
            }
            if gone.is_empty() && h.right.is_empty() {
                continue;
            }
            let (left, right) = marks(&d, h.rows.clone(), old, &new);
            for l in gone.clone() {
                let marks = left.get(&l).cloned().unwrap_or_default();
                out.removed.insert(c.first + l, marks);
            }
            let mut rows = Vec::new();
            for r in h.right.clone() {
                // (a secret of several lines is masked as one)
                let all = "*".repeat(new[r].len());
                let line = match shown.len() == new.len() {
                    true => shown[r],
                    false => all.as_str(),
                };
                let masked = line != new[r];
                let bytes = starts[r]..starts[r] + new[r].len();
                let marks = right.get(&r).filter(|_| !masked);
                let from = c.paint.partition_point(|p| p.0.end <= bytes.start);
                let paint = match masked {
                    true => &[][..],
                    false => &c.paint[from..],
                };
                let marks = marks.map_or(&[][..], |m| &m[..]);
                rows.extend(new_rows(line, bytes, paint, marks, c.tab, c.wrap));
            }
            out.added += h.right.len();
            for r in &rows {
                let cols = r.pieces.iter().map(|p| p.text.chars().count()).sum();
                out.cols = out.cols.max(cols);
            }
            // under the lines they are for, or the line before
            let last = (c.first + gone.end).checked_sub(1);
            out.places
                .push(last.map_or(0, |l| l.min(c.first + gone.start)));
            match last {
                _ if rows.is_empty() => {}
                Some(l) => out.under.entry(l).or_default().extend(rows),
                None => out.above.extend(rows),
            }
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.added == 0
    }

    /// The rows it needs under each line, besides the line's own.
    pub fn rows(&self, row_h: f32) -> BTreeMap<usize, usize> {
        let mut out: BTreeMap<usize, usize> =
            self.under.iter().map(|(&l, r)| (l, r.len())).collect();
        if let Some((line, _)) = self.room {
            *out.entry(line).or_default() += self.room_rows(row_h);
        }
        out
    }

    /// The rows of the room under a line.
    fn room_rows(&self, row_h: f32) -> usize {
        self.room
            .map_or(0, |r| (r.1 / row_h.max(1.0)).ceil() as usize)
    }

    /// How many rows it has under `line`, after all else that is there.
    pub fn rows_under(&self, line: usize, row_h: f32) -> usize {
        let room = match self.room {
            Some((l, _)) if l == line => self.room_rows(row_h),
            _ => 0,
        };
        self.under.get(&line).map_or(0, Vec::len) + room
    }

    /// The colours of a line that goes (or comes) and of its changed words.
    pub fn colours(&self, comes: bool) -> (Color32, Color32) {
        let d = Decor {
            dark: self.dark,
            ..Default::default()
        };
        d.colours(if comes { Tint::Added } else { Tint::Removed })
    }

    /// Draws new rows, the first at `at` (the left of the text), over the
    /// whole width of the painter's clip.
    pub fn paint(&self, painter: &Painter, rows: &[NewRow], at: egui::Pos2, look: &Look) {
        let (row_h, font) = (look.row_h, &look.font);
        let clip = painter.clip_rect();
        let (tint, strong) = self.colours(true);
        for (y, r) in seen(rows, at.y, row_h, clip) {
            let band = Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), y + row_h));
            painter.rect_filled(band, 0.0, tint);
            let mut x = at.x;
            for p in &r.pieces {
                let ink = p.colour.unwrap_or(look.ink);
                let g = painter.layout_no_wrap(p.text.clone(), font.clone(), ink);
                let w = g.size().x;
                if p.changed {
                    let r = Rect::from_min_size(pos2(x, y), vec2(w, row_h));
                    painter.rect_filled(r, 1.0, strong);
                }
                painter.galley(pos2(x, y + look.lead), g, ink);
                x += w;
            }
        }
    }

    /// Their part of the margin: green too, with a plus sign for whoever
    /// does not tell the colours apart.
    pub fn paint_margin(
        &self,
        painter: &Painter,
        rows: &[NewRow],
        margin: egui::Rangef,
        top: f32,
        look: &Look,
    ) {
        let row_h = look.row_h;
        let (tint, _) = self.colours(true);
        for (y, r) in seen(rows, top, row_h, painter.clip_rect()) {
            let band = Rect::from_x_y_ranges(margin, y..=y + row_h);
            painter.rect_filled(band, 0.0, tint);
            if !r.wrapped {
                let at = band.center();
                let sign = egui::Align2::CENTER_CENTER;
                painter.text(at, sign, "+", look.font.clone(), look.ink);
            }
        }
    }

    /// What it changes in words, for who cannot see it.
    pub fn told(&self, old: impl Fn(usize) -> String) -> String {
        let mut out = String::new();
        for &l in self.removed.keys() {
            out.push_str(&format!("Removed: {}\n", old(l).trim()));
        }
        for r in self.above.iter().chain(self.under.values().flatten()) {
            let text: String = r.pieces.iter().map(|p| p.text.as_str()).collect();
            if r.wrapped {
                out.pop();
                out.push_str(&format!("{}\n", text.trim_end()));
            } else {
                out.push_str(&format!("Added: {}\n", text.trim()));
            }
        }
        out
    }
}

/// The rows of `rows` on screen, with where each is.
fn seen(rows: &[NewRow], top: f32, row_h: f32, clip: Rect) -> impl Iterator<Item = (f32, &NewRow)> {
    let from = ((clip.top() - top) / row_h).floor().max(0.0) as usize;
    let y = move |i: usize| top + i as f32 * row_h;
    let rows = rows.iter().enumerate().skip(from);
    rows.map(move |(i, r)| (y(i), r))
        .take_while(move |(y, _)| *y < clip.bottom())
}

type Marks = std::collections::HashMap<usize, Vec<Range<usize>>>;

/// The changed words of the lines of each side. None where most of the line
/// changed: that is another line, and its colour says so.
fn marks(d: &Diff, rows: Range<usize>, old: &[&str], new: &[&str]) -> (Marks, Marks) {
    let (mut left, mut right) = (Marks::new(), Marks::new());
    for r in d.rows[rows].iter().filter(|r| r.kind == Kind::Changed) {
        let most = |m: &[Range<usize>], line: &str| {
            let changed = m.iter().map(|r| r.len()).sum::<usize>();
            changed * 5 > line.trim().chars().count() * 3
        };
        let (Some(a), Some(b)) = (r.left, r.right) else {
            continue;
        };
        if most(&r.left_marks, old[a]) || most(&r.right_marks, new[b]) {
            continue;
        }
        left.insert(a, r.left_marks.clone());
        right.insert(b, r.right_marks.clone());
    }
    (left, right)
}

/// The rows of a new line: `bytes` of the text `paint` is of.
fn new_rows(
    line: &str,
    bytes: Range<usize>,
    paint: &[(Range<usize>, Paint)],
    marks: &[Range<usize>],
    tab: usize,
    wrap: Option<usize>,
) -> Vec<NewRow> {
    let wrap = wrap.unwrap_or(usize::MAX).max(8);
    let mut rows = vec![NewRow::default()];
    let mut paint = paint.iter().peekable();
    let (mut col, mut mark) = (0, 0);
    for (n, (at, c)) in line.char_indices().enumerate() {
        let at = bytes.start + at;
        while paint.next_if(|p| p.0.end <= at).is_some() {}
        let colour = paint.peek().filter(|p| p.0.start <= at).map(|p| p.1.color);
        while marks.get(mark).is_some_and(|m| m.end <= n) {
            mark += 1;
        }
        let changed = marks.get(mark).is_some_and(|m| m.start <= n);
        let cols = match c {
            '\t' => tab - col % tab,
            _ => 1,
        };
        if col > 0 && col + cols > wrap {
            rows.push(NewRow {
                wrapped: true,
                ..Default::default()
            });
            col = 0;
        }
        let row = &mut rows.last_mut().expect("never empty").pieces;
        if row
            .last()
            .is_none_or(|p| (p.colour, p.changed) != (colour, changed))
        {
            row.push(Piece {
                text: String::new(),
                colour,
                changed,
            });
        }
        let text = &mut row.last_mut().expect("just made").text;
        match c {
            '\t' => text.extend(std::iter::repeat_n(' ', cols)),
            // (a control character has no picture of its own)
            c if c.is_control() => text.push('\u{FFFD}'),
            c => text.push(c),
        }
        col += cols;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change<'a>(old: &'a str, new: &'a str) -> Change<'a> {
        Change {
            first: 5,
            old,
            new,
            shown: new,
            partial: false,
            paint: &[],
            tab: 4,
            wrap: None,
            dark: false,
        }
    }

    fn texts(rows: &[NewRow]) -> Vec<String> {
        let text = |r: &NewRow| r.pieces.iter().map(|p| p.text.as_str()).collect();
        rows.iter().map(text).collect()
    }

    #[test]
    fn new_lines_are_under_the_ones_they_replace() {
        let p = Proposal::new(&change("a\nb = 1\nc\nd", "a\nb = 2\nc\nnew\nd"));
        assert_eq!(p.removed.len(), 1);
        assert_eq!(p.removed[&6].first(), Some(&(4..5)));
        assert_eq!(texts(&p.under[&6]), ["b = 2"]);
        assert!(p.under[&6][0].pieces[1].changed);
        assert_eq!(texts(&p.under[&7]), ["new"]);
        assert_eq!((p.added, p.places.clone()), (2, vec![6, 7]));
        assert!(Proposal::new(&change("a\nb", "a\nb")).is_empty());
        // before the first line of a document
        let c = Change {
            first: 0,
            ..change("a", "new\na")
        };
        let p = Proposal::new(&c);
        assert_eq!(texts(&p.above), ["new"]);
        assert!(p.removed.is_empty() && p.under.is_empty());
    }

    #[test]
    fn what_is_still_to_come_is_not_gone() {
        let c = |new| Change {
            partial: true,
            ..change("a\nb\nc\nd", new)
        };
        assert!(Proposal::new(&c("a\nb")).is_empty());
        let p = Proposal::new(&c("a\nB"));
        assert_eq!(p.removed.keys().copied().collect::<Vec<_>>(), [6]);
        let p = Proposal::new(&c("x\ny\na"));
        assert!(p.removed.is_empty());
        assert_eq!(texts(&p.under[&4]), ["x", "y"]);
    }

    #[test]
    fn tabs_and_long_lines_take_their_room() {
        let c = Change {
            wrap: Some(10),
            ..change("", "\tab\tcdefgh")
        };
        let p = Proposal::new(&c);
        assert_eq!(texts(&p.under[&5]), ["    ab  cd", "efgh"]);
        assert!(p.under[&5][1].wrapped);
        assert_eq!(p.cols, 10);
        assert_eq!(p.rows_under(5, 16.0), 2);
    }

    #[test]
    fn a_masked_secret_stays_masked() {
        let c = Change {
            shown: "key ***",
            ..change("key", "key abc")
        };
        assert_eq!(texts(&Proposal::new(&c).under[&5]), ["key ***"]);
        // several lines that are masked as one
        let c = Change {
            shown: "*******",
            ..change("", "abc\ndef")
        };
        assert_eq!(texts(&Proposal::new(&c).under[&5]), ["***", "***"]);
    }
}
