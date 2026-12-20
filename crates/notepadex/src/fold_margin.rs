//! The fold margin, drawn as Scintilla draws Notepad++'s four folder
//! styles (Preferences > Margins/Border/Edge > Folder Margin Style):
//!
//! | marker      | Simple | Arrow | Circle tree         | Box tree            |
//! |-------------|--------|-------|---------------------|---------------------|
//! | open header | minus  | down  | circle minus        | box minus           |
//! | folded      | plus   | right | circle plus         | box plus            |
//! | inside      |        |       | line                | line                |
//! | fold end    |        |       | rounded corner      | corner              |
//! | nested end  |        |       | rounded T           | T                   |
//! | nested hdr  |        |       | connected circle    | connected box       |
//!
//! The markers of the fold that holds the caret take the Fold active
//! colour (`SCI_MARKERENABLEHIGHLIGHT`), lines and signs the Fold
//! foreground, and the inside of boxes and circles the Fold background.

use crate::editing_prefs::FoldStyle;
use crate::fold::Levels;
use egui::{pos2, vec2, Color32, Painter, Rect, Stroke};
use std::collections::BTreeSet;

/// Where and how to draw the margin.
pub struct Margin {
    /// The left edge of the fold margin.
    pub left: f32,
    /// Its width.
    pub width: f32,
    /// The height of one row of text.
    pub row_h: f32,
    pub style: FoldStyle,
    pub fg: Color32,
    pub fill: Color32,
    pub active: Color32,
    /// The line under a folded header (`SC_FOLDFLAG_LINEAFTER_CONTRACTED`):
    /// from `text_left` to `right`, in this colour.
    pub text_left: f32,
    pub right: f32,
    pub fold_line: Color32,
}

/// What a fold margin row shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Empty,
    /// A header whose fold is open; `connected` when it is inside
    /// another fold (the line above goes into it).
    Open {
        connected: bool,
    },
    /// A folded header; `down` when the fold it is in goes on below.
    Folded {
        connected: bool,
        down: bool,
    },
    /// A line inside a fold.
    Body,
    /// The last line of a fold that is in no other (a corner).
    Tail,
    /// The last line of a fold inside another (a T).
    MidTail,
}

/// The line shown after `line`: past its fold when it is folded, and
/// past lines View > Hide Lines hides.
pub fn next_visible(
    levels: &Levels,
    folded: &BTreeSet<usize>,
    hidden_ranges: &[(usize, usize)],
    line: usize,
) -> usize {
    let mut next = if folded.contains(&line) && levels.is_header(line) {
        levels.last_child(line) + 1
    } else {
        line + 1
    };
    loop {
        match hidden_ranges.iter().find(|&&(a, b)| a <= next && next <= b) {
            Some(&(_, b)) => next = b + 1,
            None => return next,
        }
    }
}

/// The marker of `line`, given the line shown after it.
pub fn part(levels: &Levels, folded: &BTreeSet<usize>, line: usize, next: usize) -> Part {
    let level = levels.level.get(line).copied().unwrap_or(0);
    let next_level = levels.level.get(next).copied().unwrap_or(0);
    if levels.is_header(line) {
        if folded.contains(&line) {
            Part::Folded {
                connected: level > 0,
                down: next_level > 0,
            }
        } else {
            Part::Open {
                connected: level > 0,
            }
        }
    } else if level == 0 {
        Part::Empty
    } else if next_level < level {
        if next_level == 0 {
            Part::Tail
        } else {
            Part::MidTail
        }
    } else {
        Part::Body
    }
}

/// The fold whose markers are highlighted: the one `caret_line` heads
/// or is in, as its first and last line.
pub fn active_block(levels: &Levels, caret_line: usize) -> Option<(usize, usize)> {
    let h = levels.parent(caret_line)?;
    Some((h, levels.last_child(h)))
}

/// Draws the margin for the rows on screen: (top, line, height of the
/// line's rows).
#[allow(clippy::too_many_arguments)]
pub fn paint(
    painter: &Painter,
    m: &Margin,
    levels: &Levels,
    rows: &[(f32, usize, f32)],
    folded: &BTreeSet<usize>,
    hidden_ranges: &[(usize, usize)],
    caret_line: usize,
) {
    if m.style == FoldStyle::None {
        return;
    }
    let tree = matches!(m.style, FoldStyle::Box | FoldStyle::Circle);
    let round = m.style == FoldStyle::Circle;
    let block = active_block(levels, caret_line);
    let x = (m.left + m.width / 2.0).floor() + 0.5;
    let right = m.left + m.width - 1.0;
    for &(top, line, height) in rows {
        let next = next_visible(levels, folded, hidden_ranges, line);
        let part = part(levels, folded, line, next);
        let in_block = block.is_some_and(|(a, b)| a <= line && line <= b);
        let up_active = block.is_some_and(|(a, b)| a < line && line <= b);
        let down_active = block.is_some_and(|(a, b)| a <= line && line <= b && next <= b);
        let colour = |active: bool| if active { m.active } else { m.fg };
        let ink = Stroke::new(1.0, colour(in_block));
        let up = Stroke::new(1.0, colour(up_active));
        let down = Stroke::new(1.0, colour(down_active));
        let mid = top + m.row_h / 2.0;
        let bottom = top + height.max(m.row_h);
        let c = pos2(x, mid.floor() + 0.5);
        match part {
            Part::Empty => {}
            Part::Body if tree => {
                painter.line_segment([pos2(x, top), pos2(x, bottom)], up);
            }
            Part::Tail if tree => {
                if round {
                    painter.line_segment([pos2(x, top), pos2(x, c.y - 3.0)], up);
                    painter.line_segment([pos2(x, c.y - 3.0), pos2(x + 3.0, c.y)], ink);
                    painter.line_segment([pos2(x + 3.0, c.y), pos2(right, c.y)], ink);
                } else {
                    painter.line_segment([pos2(x, top), pos2(x, c.y)], up);
                    painter.line_segment([pos2(x, c.y), pos2(right, c.y)], ink);
                }
            }
            Part::MidTail if tree => {
                painter.line_segment([pos2(x, top), pos2(x, c.y)], up);
                painter.line_segment([pos2(x, c.y), pos2(x, bottom)], down);
                if round {
                    painter.line_segment([pos2(x, c.y - 3.0), pos2(x + 3.0, c.y)], ink);
                    painter.line_segment([pos2(x + 3.0, c.y), pos2(right, c.y)], ink);
                } else {
                    painter.line_segment([pos2(x, c.y), pos2(right, c.y)], ink);
                }
            }
            Part::Body | Part::Tail | Part::MidTail => {}
            Part::Open { connected } | Part::Folded { connected, .. } => {
                let is_folded = matches!(part, Part::Folded { .. });
                if tree {
                    let half = if round { 4.5 } else { 4.0 };
                    if connected {
                        painter.line_segment([pos2(x, top), pos2(x, c.y - half)], up);
                    }
                    let below = match part {
                        Part::Folded { down, .. } => down,
                        _ => true,
                    };
                    if below {
                        painter.line_segment([pos2(x, c.y + half), pos2(x, bottom)], down);
                    }
                }
                marker(painter, m, c, is_folded, ink);
                if is_folded {
                    let y = top + m.row_h - 0.5;
                    painter.line_segment(
                        [pos2(m.text_left, y), pos2(m.right, y)],
                        Stroke::new(1.0, m.fold_line),
                    );
                }
            }
        }
    }
}

/// A header's marker, centred on `c`.
fn marker(painter: &Painter, m: &Margin, c: egui::Pos2, is_folded: bool, ink: Stroke) {
    let minus = [pos2(c.x - 2.5, c.y), pos2(c.x + 2.5, c.y)];
    let bar = [pos2(c.x, c.y - 2.5), pos2(c.x, c.y + 2.5)];
    match m.style {
        // a boxed minus, or a plus when folded
        FoldStyle::Box => {
            let r = Rect::from_center_size(c, vec2(9.0, 9.0));
            painter.rect_filled(r, 0.0, m.fill);
            painter.rect_stroke(r, 0.0, ink, egui::StrokeKind::Inside);
            painter.line_segment(minus, ink);
            if is_folded {
                painter.line_segment(bar, ink);
            }
        }
        // the same in a circle
        FoldStyle::Circle => {
            painter.circle_filled(c, 4.5, m.fill);
            painter.circle_stroke(c, 4.5, ink);
            painter.line_segment(minus, ink);
            if is_folded {
                painter.line_segment(bar, ink);
            }
        }
        // a bare minus or plus
        FoldStyle::Simple => {
            let wide = Stroke::new(1.5, ink.color);
            painter.line_segment([pos2(c.x - 3.5, c.y), pos2(c.x + 3.5, c.y)], wide);
            if is_folded {
                painter.line_segment([pos2(c.x, c.y - 3.5), pos2(c.x, c.y + 3.5)], wide);
            }
        }
        // an arrow down, or right when folded
        FoldStyle::Arrow => {
            let points = if is_folded {
                vec![
                    pos2(c.x - 2.0, c.y - 4.0),
                    pos2(c.x + 3.0, c.y),
                    pos2(c.x - 2.0, c.y + 4.0),
                ]
            } else {
                vec![
                    pos2(c.x - 4.0, c.y - 2.0),
                    pos2(c.x + 4.0, c.y - 2.0),
                    pos2(c.x, c.y + 3.0),
                ]
            };
            painter.add(egui::Shape::convex_polygon(points, ink.color, Stroke::NONE));
        }
        FoldStyle::None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 0 fn a() {        open
    // 1   if x {        open, connected
    // 2     y();        body
    // 3   }             mid tail
    // 4   z();          body
    // 5 }               tail
    // 6                 empty
    fn levels() -> Levels {
        Levels {
            level: vec![0, 1, 2, 2, 1, 1, 0],
            header: vec![true, true, false, false, false, false, false],
        }
    }

    #[test]
    fn parts_of_a_tree() {
        let lv = levels();
        let none = BTreeSet::new();
        let parts: Vec<Part> = (0..7)
            .map(|l| part(&lv, &none, l, next_visible(&lv, &none, &[], l)))
            .collect();
        assert_eq!(
            parts,
            [
                Part::Open { connected: false },
                Part::Open { connected: true },
                Part::Body,
                Part::MidTail,
                Part::Body,
                Part::Tail,
                Part::Empty,
            ]
        );
    }

    #[test]
    fn folded_nested_header_connects_down() {
        let lv = levels();
        let folded: BTreeSet<usize> = [1].into_iter().collect();
        let next = next_visible(&lv, &folded, &[], 1);
        assert_eq!(next, 4);
        assert_eq!(
            part(&lv, &folded, 1, next),
            Part::Folded {
                connected: true,
                down: true
            }
        );
        // hidden lines are skipped too
        assert_eq!(next_visible(&lv, &BTreeSet::new(), &[(2, 3)], 1), 4);
    }

    #[test]
    fn caret_block() {
        let lv = levels();
        assert_eq!(active_block(&lv, 2), Some((1, 3)));
        assert_eq!(active_block(&lv, 4), Some((0, 5)));
        assert_eq!(active_block(&lv, 1), Some((1, 3)));
        assert_eq!(active_block(&lv, 6), None);
    }
}
