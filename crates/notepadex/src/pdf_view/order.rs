//! The order in which the text of a page is read.
//!
//! A PDF paints its text in any order. Nearly every program writes it as it
//! is read, columns too, and that is kept. When it goes back up the page
//! without starting a column to the right (a header drawn last, a page put
//! together from boxes), the lines are put in order by where they are: from
//! top to bottom, and one column after the other where there are columns.
//!
//! The selection, Copy, the search and screen readers all go by this order.

use super::Glyph;
use egui::Rect;
use std::ops::Range;

/// A page of more lines is no page of text.
const MOST: usize = 1500;

struct Line {
    glyphs: Range<usize>,
    rect: Rect,
}

fn lines_of(glyphs: &[Glyph]) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for (i, g) in glyphs.iter().enumerate() {
        match out.last_mut().filter(|_| g.before != "\n") {
            Some(line) => {
                line.glyphs.end = i + 1;
                line.rect = line.rect.union(g.rect);
            }
            None => out.push(Line {
                glyphs: i..i + 1,
                rect: g.rect,
            }),
        }
    }
    out
}

/// Whether `next` does not follow `line` as it is read.
fn goes_back(line: &Rect, next: &Rect) -> bool {
    let up = next.bottom() <= line.top() + 0.2 * line.height();
    up && next.left() < line.right()
}

fn median(mut all: Vec<f32>) -> f32 {
    all.sort_by(f32::total_cmp);
    all.get(all.len() / 2).copied().unwrap_or(0.0)
}

/// The lines as they are read when their order says nothing.
struct Page<'a> {
    lines: &'a [Line],
    /// How high a line of text is.
    height: f32,
    out: Vec<usize>,
}

impl Page<'_> {
    fn rect(&self, i: usize) -> Rect {
        self.lines[i].rect
    }

    /// Between which of `all` (from the top) two columns stand side by
    /// side, and where they are cut.
    fn columns(&self, all: &[usize]) -> Option<(Range<usize>, f32)> {
        let mut best: Option<(usize, Range<usize>, f32)> = None;
        for from in 0..all.len() {
            // no longer than the best one
            if best.as_ref().is_some_and(|b| b.1.len() >= all.len() - from) {
                break;
            }
            // what no line has covered so far, from left to right
            let mut free = vec![(f32::NEG_INFINITY, f32::INFINITY)];
            for to in from..all.len() {
                let r = self.rect(all[to]);
                free = free
                    .into_iter()
                    .flat_map(|(a, b)| [(a, b.min(r.left())), (a.max(r.right()), b)])
                    .filter(|(a, b)| a < b)
                    .collect();
                free.dedup();
                let band = from..to + 1;
                if best.as_ref().is_some_and(|b| b.1.len() >= band.len()) {
                    continue;
                }
                let gaps = free
                    .iter()
                    .filter(|(a, b)| a.is_finite() && b.is_finite() && b - a >= 0.8 * self.height);
                for (a, b) in gaps {
                    let at = (a + b) / 2.0;
                    if let Some(size) = self.stand_apart(&all[band.clone()], at) {
                        if best
                            .as_ref()
                            .is_none_or(|b| (band.len(), size) > (b.1.len(), b.0))
                        {
                            best = Some((size, band.clone(), at));
                        }
                    }
                }
            }
        }
        best.map(|(_, band, at)| (band, at))
    }

    /// Whether what is left and right of `at` are two columns of text, and
    /// not the cells of a table: how many lines the shorter one has.
    fn stand_apart(&self, band: &[usize], at: f32) -> Option<usize> {
        let widths = |left: bool| -> Vec<f32> {
            let rects = band.iter().map(|i| self.rect(*i));
            rects
                .filter(|r| (r.center().x < at) == left)
                .map(|r| r.width())
                .collect()
        };
        let (a, b) = (widths(true), widths(false));
        let least = a.len().min(b.len());
        let wide = |w: Vec<f32>| median(w) >= 10.0 * self.height;
        (least >= 3 && wide(a) && wide(b)).then_some(least)
    }

    /// Reads `all`, sorted from the top.
    fn read(&mut self, all: &[usize], deep: usize) {
        let columns = match deep {
            0 => None,
            _ => self.columns(all),
        };
        let Some((band, at)) = columns else {
            return self.rows(all);
        };
        let (left, right): (Vec<usize>, Vec<usize>) = all[band.clone()]
            .iter()
            .partition(|i| self.rect(**i).center().x < at);
        self.read(&all[..band.start], deep - 1);
        self.read(&left, deep - 1);
        self.read(&right, deep - 1);
        self.read(&all[band.end..], deep - 1);
    }

    /// Row by row, and each from left to right.
    fn rows(&mut self, all: &[usize]) {
        let mut row: Vec<usize> = Vec::new();
        let mut end = f32::NEG_INFINITY;
        for &i in all {
            let r = self.rect(i);
            if r.center().y > end && !row.is_empty() {
                self.row(std::mem::take(&mut row));
            }
            if row.is_empty() {
                end = r.bottom();
            }
            row.push(i);
        }
        self.row(row);
    }

    fn row(&mut self, mut row: Vec<usize>) {
        row.sort_by(|a, b| self.rect(*a).left().total_cmp(&self.rect(*b).left()));
        self.out.extend(row);
    }
}

pub fn in_reading_order(glyphs: Vec<Glyph>) -> Vec<Glyph> {
    let lines = lines_of(&glyphs);
    let back = |w: &[Line]| goes_back(&w[0].rect, &w[1].rect);
    if lines.len() > MOST || !lines.windows(2).any(back) {
        return glyphs;
    }
    let mut all: Vec<usize> = (0..lines.len()).collect();
    all.sort_by(|a, b| lines[*a].rect.top().total_cmp(&lines[*b].rect.top()));
    let mut page = Page {
        lines: &lines,
        height: median(lines.iter().map(|l| l.rect.height()).collect()),
        out: Vec::with_capacity(lines.len()),
    };
    page.read(&all, 6);
    let mut out = Vec::with_capacity(glyphs.len());
    for i in page.out {
        let from = out.len();
        out.extend_from_slice(&glyphs[lines[i].glyphs.clone()]);
        out[from].before = "\n";
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    /// A page of lines: the text, where it starts and how wide it is.
    fn read(lines: &[(&str, f32, f32, f32)]) -> Vec<String> {
        let mut glyphs = Vec::new();
        for (text, x, y, w) in lines {
            let each = w / text.chars().count() as f32;
            for (k, c) in text.chars().enumerate() {
                glyphs.push(Glyph {
                    text: c.to_string(),
                    rect: Rect::from_min_size(pos2(x + k as f32 * each, *y), vec2(each, 10.0)),
                    before: if k == 0 { "\n" } else { "" },
                });
            }
        }
        let mut out = String::new();
        for g in in_reading_order(glyphs) {
            out.push_str(g.before);
            out.push_str(&g.text);
        }
        out.lines().skip(1).map(str::to_string).collect()
    }

    #[test]
    fn text_that_is_in_order_stays_so() {
        // two columns, and a table written column by column
        let two = [
            ("a1", 50.0, 100.0, 200.0),
            ("a2", 50.0, 120.0, 180.0),
            ("b1", 300.0, 100.0, 200.0),
            ("b2", 300.0, 120.0, 200.0),
        ];
        assert_eq!(read(&two), ["a1", "a2", "b1", "b2"]);
    }

    #[test]
    fn a_header_drawn_last_is_read_first_and_columns_one_by_one() {
        let mut page = vec![("page 7", 250.0, 780.0, 60.0)];
        let (a, b) = (["a1", "a2", "a3", "a4"], ["b1", "b2", "b3", "b4"]);
        for k in 0..4 {
            let y = 100.0 + 15.0 * k as f32;
            page.push((a[k], 50.0, y, 220.0));
            page.push((b[k], 300.0, y, 220.0));
        }
        page.push(("title", 50.0, 40.0, 470.0));
        assert_eq!(
            read(&page),
            ["title", "a1", "a2", "a3", "a4", "b1", "b2", "b3", "b4", "page 7"]
        );
    }

    #[test]
    fn a_table_is_read_row_by_row() {
        let mut page = Vec::new();
        let cells = [["n1", "p1"], ["n2", "p2"], ["n3", "p3"], ["n4", "p4"]];
        for (k, [n, p]) in cells.iter().enumerate().rev() {
            let y = 100.0 + 15.0 * k as f32;
            page.push((*n, 50.0, y, 40.0));
            page.push((*p, 200.0, y + 1.0, 30.0));
        }
        assert_eq!(
            read(&page),
            ["n1", "p1", "n2", "p2", "n3", "p3", "n4", "p4"]
        );
    }
}
