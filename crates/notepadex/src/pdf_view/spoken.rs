//! The text of a PDF for a screen reader: all pages as one text to read,
//! each below a heading with its number, in the order they are read. And
//! the text cursor (Ctrl+F7), with which the arrow keys go
//! through that text: a screen reader says what the cursor comes to.

use super::{Spot, Target, View};
use crate::a11y::EditorRequest;
use crate::a11y_text::{Found, Headings, Placed, Places, Spot as Place};
use egui::{pos2, vec2, Color32, EventFilter, Key, Modifiers, Rect, Response, Stroke, Ui};
use nex_core::Document;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// How long the pages are read in a frame, in milliseconds.
const READING: u128 = 6;
/// What is said of a page that is a picture.
const NO_TEXT: &str = "This page has no text.";

/// A page in the text.
#[derive(Debug)]
struct Page {
    /// Where its glyphs are kept: others when it was read again.
    of: (usize, usize),
    /// Where its heading is.
    start: usize,
    /// Where its own text is, and each glyph in that (and the end of it).
    body: usize,
    at: Vec<u32>,
}

/// The text of the pages read so far.
#[derive(Default)]
pub struct Spoken {
    doc: Document,
    pages: Vec<Page>,
    headings: Headings,
    /// The selection of the pages that the one in `doc` stands for.
    selection: Option<(Spot, Spot)>,
    /// The page shown when the cursor was last brought along, and for how
    /// many frames pages come into view because of the cursor.
    page: usize,
    led: u8,
    /// The frame it was shown in last.
    frame: u64,
}

/// How the pages are shown.
pub struct Shown<'a> {
    pub path: &'a Path,
    /// Where the pages on screen are.
    pub pages: &'a HashMap<usize, Rect>,
    pub area: Rect,
    /// Screen points per PDF point.
    pub scale: f32,
    /// The keys are the pages'.
    pub keys: bool,
    pub cursor: bool,
    pub color: Color32,
}

fn plain(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().map(|c| if c.is_control() { ' ' } else { c })
}

impl Spoken {
    /// Takes in the pages that were read, and reads some more. Returns
    /// whether that goes on.
    fn read(&mut self, v: &mut super::View) -> bool {
        let count = v.page_count();
        let key = |v: &View, i: usize| {
            let t = v.text.get(i)?.as_ref()?;
            Some((t.glyphs.as_ptr() as usize, t.glyphs.len()))
        };
        // from the first page that is another one now
        let same = (0..self.pages.len().min(count))
            .take_while(|i| key(v, *i) == Some(self.pages[*i].of))
            .count();
        let mut changed = false;
        if let Some(first) = self.pages.get(same) {
            // (with the line break before it)
            let start = first.start.saturating_sub(1);
            let end = self.doc.len_chars();
            self.doc.replace_range(start, end, "");
            self.pages.truncate(same);
            changed = true;
        }
        let began = web_time::Instant::now();
        while self.pages.len() < count && began.elapsed().as_millis() < READING {
            let i = self.pages.len();
            v.read_text(i);
            let (Some(Some(t)), Some(of)) = (v.text.get(i), key(v, i)) else {
                break;
            };
            let mut text = format!("{}Page {}\n", if i > 0 { "\n" } else { "" }, i + 1);
            let body = self.doc.len_chars() + text.len();
            let start = self.doc.len_chars() + usize::from(i > 0);
            let mut at = Vec::with_capacity(t.glyphs.len() + 1);
            let mut len = 0;
            for (k, g) in t.glyphs.iter().enumerate() {
                if k > 0 {
                    text.push_str(g.before);
                    len += g.before.len() as u32;
                }
                at.push(len);
                for c in plain(&g.text) {
                    text.push(c);
                    len += 1;
                }
            }
            at.push(len);
            if t.glyphs.is_empty() {
                text.push_str(NO_TEXT);
            }
            let end = self.doc.len_chars();
            let sel = self.doc.sel;
            self.doc.replace_range(end, end, &text);
            self.doc.sel = sel;
            self.pages.push(Page {
                of,
                start,
                body,
                at,
            });
            changed = true;
        }
        if changed {
            let line = |p: &Page| (self.doc.line_of(p.start), 1);
            self.headings = Headings {
                levels: self.pages.iter().map(line).collect(),
                found: Found {
                    revision: self.doc.revision(),
                    ..Found::default()
                },
            };
        }
        self.pages.len() < count
    }

    fn position(&self, (page, glyph): Spot) -> Option<usize> {
        let p = self.pages.get(page)?;
        let at = p.at.get(glyph).or(p.at.last())?;
        Some(p.body + *at as usize)
    }

    /// The place on the pages of a position in the text.
    fn spot(&self, pos: usize) -> Option<Spot> {
        let page = self.page_of(pos)?;
        let p = &self.pages[page];
        let within = pos.saturating_sub(p.body) as u32;
        let glyph = p.at.partition_point(|a| *a < within);
        Some((page, glyph.min(p.at.len() - 1)))
    }

    fn page_of(&self, pos: usize) -> Option<usize> {
        let after = self.pages.partition_point(|p| p.start <= pos);
        after.checked_sub(1)
    }

    /// Brings the cursor to where the pages are now, or have a selection.
    fn follow(&mut self, v: &View, shown: &Shown) {
        if v.selection != self.selection {
            let to = v.selection;
            let ends = to.map(|(a, b)| Some((self.position(a)?, self.position(b)?)));
            match ends {
                Some(Some((a, b))) => {
                    self.doc.select(a, b);
                    self.page = v.current;
                }
                // a page that is not read yet
                Some(None) => return,
                None => {
                    let at = self.doc.sel.caret;
                    self.doc.select(at, at);
                }
            }
            self.selection = to;
        }
        if v.current != self.page {
            let Some(p) = self.pages.get(v.current) else {
                return;
            };
            let on = self.page_of(self.doc.sel.caret);
            let led = self.led > 0 && on.is_some_and(|p| shown.pages.contains_key(&p));
            if !led && on != Some(v.current) {
                self.doc.select(p.start, p.start);
                self.selection = None;
            }
            self.page = v.current;
        }
        self.led = self.led.saturating_sub(1);
    }

    /// The cursor was moved: the pages show its place, and what it selects.
    fn show_cursor(&mut self, v: &mut View, shown: &Shown) {
        let sel = self.doc.sel;
        let ends = self.spot(sel.anchor).zip(self.spot(sel.caret));
        v.selection = ends.filter(|(a, b)| a != b);
        self.selection = v.selection;
        self.led = 3;
        let Some(page) = self.page_of(sel.caret) else {
            return;
        };
        if sel.caret < self.pages[page].body {
            v.go_to_page(page);
            return;
        }
        let Some((page, at)) = self.cursor(v) else {
            return;
        };
        let seen = shown.pages.get(&page).is_some_and(|r| {
            let top = r.top() + at.top() * shown.scale;
            let bottom = r.top() + at.bottom() * shown.scale;
            top >= shown.area.top() && bottom <= shown.area.bottom()
        });
        if !seen {
            v.scroll_to = Some(Target::Match(page, at));
        }
    }

    /// Where the cursor is: the page, and in its points.
    fn cursor(&self, v: &View) -> Option<(usize, Rect)> {
        let (page, glyph) = self.spot(self.doc.sel.caret)?;
        let glyphs = &v.text.get(page)?.as_ref()?.glyphs;
        let p = &self.pages[page];
        let at_end = self.doc.sel.caret < p.body + p.at[glyph] as usize;
        // after the last letter of a line, not before the first of the next
        let rect = match (glyphs.get(glyph), glyph.checked_sub(1)) {
            (Some(g), _) if !at_end => {
                Rect::from_min_max(g.rect.left_top(), pos2(g.rect.left(), g.rect.bottom()))
            }
            (_, Some(before)) => {
                let g = glyphs.get(before)?;
                Rect::from_min_max(pos2(g.rect.right(), g.rect.top()), g.rect.right_bottom())
            }
            (Some(g), None) => g.rect,
            (None, None) => return None,
        };
        Some((page, rect))
    }

    /// Where the lines of the pages on screen are.
    fn lines(&self, v: &View, shown: &Shown) -> Lines {
        let mut lines = BTreeMap::new();
        for (page, r) in shown.pages {
            let Some((p, Some(Some(t)))) = self.pages.get(*page).zip(Some(v.text.get(*page)))
            else {
                continue;
            };
            // the number is told at the top of the page
            let head = self.doc.line_of(p.start);
            let top = Rect::from_min_size(r.min, vec2(8.0, 14.0));
            let name = self.doc.line_text(head).chars().count();
            let cells = (0..name).map(|k| top.translate(vec2(8.0 * k as f32, 0.0)));
            lines.insert(head, cells.collect::<Vec<Rect>>());
            let mut line = head + 1;
            let mut cells: Vec<Rect> = Vec::new();
            for (k, g) in t.glyphs.iter().enumerate() {
                let g_at = Rect::from_min_max(
                    r.min + g.rect.min.to_vec2() * shown.scale,
                    r.min + g.rect.max.to_vec2() * shown.scale,
                );
                match g.before {
                    "\n" if k > 0 => {
                        lines.insert(line, std::mem::take(&mut cells));
                        line += 1;
                    }
                    " " if k > 0 => {
                        let from = cells.last().map_or(g_at.left(), |c| c.right());
                        let (a, b) = (from.min(g_at.left()), g_at.left());
                        cells.push(Rect::from_x_y_ranges(a..=b, g_at.y_range()));
                    }
                    _ => {}
                }
                let n = g.text.chars().count();
                let each = g_at.width() / n.max(1) as f32;
                cells.extend((0..n).map(|c| {
                    let left = g_at.left() + c as f32 * each;
                    Rect::from_x_y_ranges(left..=left + each, g_at.y_range())
                }));
            }
            if !t.glyphs.is_empty() {
                lines.insert(line, cells);
            }
        }
        Lines(lines)
    }
}

/// The lines on screen: where each of their characters is.
struct Lines(BTreeMap<usize, Vec<Rect>>);

impl Places for Lines {
    fn shows(&self, line: usize) -> bool {
        self.0.contains_key(&line)
    }

    fn spot(&self, line: usize) -> Place {
        let cells = self.0.get(&line).map_or(&[][..], |c| c);
        let (a, b) = (cells.first(), cells.last());
        let bits = |r: Option<&Rect>| {
            r.map_or([0; 3], |r| {
                [r.left().to_bits(), r.top().to_bits(), r.right().to_bits()]
            })
        };
        let ([a, b, c], [d, e, f]) = (bits(a), bits(b));
        [a, b, c, d, e, f, cells.len() as u32]
    }

    fn place(&self, line: usize, _text: &str) -> Placed {
        let cells = self.0.get(&line).map_or(&[][..], |c| c);
        let all = cells.iter().fold(Rect::NOTHING, |a, r| a.union(*r));
        let all = if cells.is_empty() { Rect::ZERO } else { all };
        let mut x: Vec<(f32, f32)> = cells.iter().map(|r| (r.left(), r.width())).collect();
        // the break after the line
        x.push((cells.last().map_or(0.0, |r| r.right()), 0.0));
        Placed {
            x,
            top: all.top(),
            bottom: all.bottom(),
        }
    }
}

/// Moves the cursor of `doc` as the arrow keys do in a text. Returns
/// whether one was pressed.
fn keys(i: &mut egui::InputState, doc: &mut Document) -> bool {
    let word = if cfg!(target_os = "macos") {
        Modifiers::ALT
    } else {
        Modifiers::COMMAND
    };
    let mut moved = false;
    for (shift, extend) in [(Modifiers::SHIFT, true), (Modifiers::NONE, false)] {
        let mut on =
            |doc: &mut Document, m: Modifiers, key, to: &dyn Fn(&Document, usize) -> usize| {
                if i.consume_key(m | shift, key) {
                    let pos = to(doc, doc.sel.caret);
                    doc.set_caret(pos, extend);
                    moved = true;
                }
            };
        let row = |doc: &Document, pos: usize, down: bool| {
            let line = doc.line_of(pos);
            let col = pos - doc.line_start(line);
            let to = match down {
                true if line + 1 < doc.len_lines() => line + 1,
                false if line > 0 => line - 1,
                _ => return pos,
            };
            (doc.line_start(to) + col).min(doc.line_end(to))
        };
        on(doc, word, Key::ArrowLeft, &|d, p| d.word_left(p));
        on(doc, word, Key::ArrowRight, &|d, p| d.word_right(p));
        on(doc, Modifiers::COMMAND, Key::Home, &|_, _| 0);
        on(doc, Modifiers::COMMAND, Key::End, &|d, _| d.len_chars());
        on(doc, Modifiers::NONE, Key::ArrowLeft, &|_, p| {
            p.saturating_sub(1)
        });
        on(doc, Modifiers::NONE, Key::ArrowRight, &|_, p| p + 1);
        on(doc, Modifiers::NONE, Key::ArrowUp, &|d, p| row(d, p, false));
        on(doc, Modifiers::NONE, Key::ArrowDown, &|d, p| {
            row(d, p, true)
        });
        on(doc, Modifiers::NONE, Key::Home, &|d, p| {
            d.line_start(d.line_of(p))
        });
        on(doc, Modifiers::NONE, Key::End, &|d, p| {
            d.line_end(d.line_of(p))
        });
    }
    moved
}

/// Gives a screen reader the text of the pages, whose widget is `body`, and
/// moves the cursor through it.
pub fn show(ui: &Ui, v: &mut View, body: &Response, shown: &Shown) {
    let ctx = ui.ctx().clone();
    let reader = crate::a11y::enabled(&ctx);
    if !(reader || shown.cursor) || v.doc.is_err() {
        return;
    }
    let mut s = std::mem::take(&mut v.spoken);
    if s.read(v) {
        ctx.request_repaint();
    }
    s.follow(v, shown);
    // the pages have the keyboard as soon as they are shown
    let frame = ctx.cumulative_frame_nr();
    let new = s.frame + 1 < frame || s.frame == 0;
    s.frame = frame;
    if shown.keys && (new || shown.cursor) && ctx.memory(|m| m.focused().is_none()) {
        body.request_focus();
    }
    let mut moved = false;
    if shown.keys && shown.cursor {
        let filter = EventFilter {
            horizontal_arrows: true,
            vertical_arrows: true,
            ..Default::default()
        };
        ctx.memory_mut(|m| m.set_focus_lock_filter(body.id, filter));
        moved = ctx.input_mut(|i| keys(i, &mut s.doc));
    }
    for request in crate::a11y::editor_requests(&ctx, body.id, &s.doc) {
        match request {
            EditorRequest::Select { anchor, caret } => {
                s.doc.select(anchor, caret);
                body.request_focus();
                moved = true;
            }
            EditorRequest::Show { line } => {
                let at = s.doc.line_start(line.min(s.doc.len_lines() - 1));
                if let Some(page) = s.page_of(at).filter(|p| !shown.pages.contains_key(p)) {
                    s.led = 3;
                    v.scroll_to = Some(Target::Page(page));
                    ctx.request_repaint();
                }
            }
            // it is only read
            EditorRequest::Replace(_) => {}
        }
    }
    if moved {
        s.show_cursor(v, shown);
        ctx.request_repaint();
    }
    if shown.cursor {
        let at = s.cursor(v).and_then(|(page, at)| {
            let r = shown.pages.get(&page)?;
            Some((
                r.min + at.min.to_vec2() * shown.scale,
                at.height() * shown.scale,
            ))
        });
        if let Some((top, height)) = at {
            let line = [top, top + vec2(0.0, height)];
            // (the paper is light or dark whatever the theme)
            let painter = ui.painter_at(shown.area);
            painter.line_segment(line, Stroke::new(3.0, Color32::from_white_alpha(160)));
            painter.line_segment(line, Stroke::new(1.5, shown.color));
        }
    }
    if reader {
        s.doc.path = Some(shown.path.to_path_buf());
        let lines = s.lines(v, shown);
        let first = lines.0.first_key_value().map_or(0, |l| *l.0);
        let last = lines.0.last_key_value().map_or(0, |l| *l.0 + 1);
        let headings = Some(&s.headings);
        crate::a11y::editor(ui, body, &s.doc, (first, last), &lines, headings, true);
        ctx.accesskit_node_builder(body.id, |node| {
            node.set_description(crate::native_lang::ui(match shown.cursor {
                true => "PDF, with the text cursor",
                false => "PDF, Ctrl F7 for the text cursor",
            }));
        });
    }
    v.spoken = s;
}
