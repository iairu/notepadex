//! Scintilla windows that plugins make for themselves: AnalysePlugin's
//! results, Python Script's console. NotepadEX draws the two editors
//! itself, but these are windows in a plugin's panel, so they paint
//! themselves ([`super::own_window`]): the text in the colours of the
//! default style, a scroll bar, and clicks. A plugin's styles are not kept,
//! so there is one colour.
//!
//! The window may be in the process of its plugin, the document is always in
//! NotepadEX: what the window needs of it are questions, answered here.

use super::msgs::STYLE_DEFAULT;
use super::wire::{Reader, Writer};
use super::NppPlugins;
use nex_core::Document;

/// The number of the first of these views: 0 and 1 are the user's.
pub const FIRST: usize = 2;
/// Pixels left of the text.
pub const MARGIN: i32 = 4;
/// No window shows more columns. (ExtTextOutW takes 8192 UTF-16 units.)
const MAX_COLUMNS: usize = 4000;

// The questions, each about a view.
/// What to paint: the rows and columns there is room for, and the pixels of
/// a character ([`Page`]).
const PAGE: isize = 0;
/// Scrolls: by lines, by pages, and to a line (or -1).
const SCROLL: isize = 1;
/// The caret goes to a place in the window. Answers its position and line.
const CLICK: isize = 2;

pub fn page_question(view: usize, rows: usize, cols: usize, cell: (i32, i32)) -> Writer {
    let q = Writer::default().number(PAGE).number(view as isize);
    q.number(rows as isize)
        .number(cols as isize)
        .number(cell.0 as isize)
        .number(cell.1 as isize)
}

pub fn scroll_question(view: usize, lines: isize, pages: isize, to: Option<usize>) -> Writer {
    let q = Writer::default().number(SCROLL).number(view as isize);
    q.number(lines)
        .number(pages)
        .number(to.map_or(-1, |to| to as isize))
}

pub fn click_question(view: usize, x: i32, y: i32) -> Writer {
    let q = Writer::default().number(CLICK).number(view as isize);
    q.number(x as isize).number(y as isize)
}

/// Answers a question; None when there is no such view, or question.
pub fn answer(npp: &mut NppPlugins, r: &mut Reader) -> Option<Vec<u8>> {
    let (what, view) = (r.number()?, usize::try_from(r.number()?).ok()?);
    npp.extra.get(view.checked_sub(FIRST)?)?;
    let size = |n: isize| usize::try_from(n).ok();
    let out = match what {
        PAGE => {
            let (rows, cols) = (size(r.number()?)?, size(r.number()?)?);
            let cell = (r.number()? as i32, r.number()? as i32);
            page(npp, view, rows, cols, cell).write()
        }
        SCROLL => {
            let (lines, pages, to) = (r.number()?, r.number()?, size(r.number()?));
            let view = &mut npp.extra[view - FIRST].0.view;
            let (top, end) = view.visible_lines;
            let rows = end.saturating_sub(top) as isize;
            // from where the last step goes, painted or not
            let top = to.or(view.scroll_to_line).unwrap_or(top) as isize;
            let top = top.saturating_add(lines.saturating_add(pages.saturating_mul(rows)));
            view.scroll_to_line = Some(top.max(0) as usize);
            Writer::default().number(1)
        }
        CLICK => {
            let (x, y) = (r.number()? as i32, r.number()? as i32);
            click(npp, view, x, y);
            let doc = &npp.extra[view - FIRST].0.doc;
            let (caret, line) = (doc.sel.caret, doc.line_of(doc.sel.caret));
            // (positions are bytes)
            let at = doc.char_to_offset(caret);
            Writer::default().number(at as isize).number(line as isize)
        }
        _ => return None,
    };
    Some(out.0)
}

/// The characters of a line with the column each starts at and the one
/// after it: tabs go to the next stop, wide characters take two. Not those
/// far beyond the window: a line can be megabytes long.
fn columns(doc: &Document, line: usize, tab: usize) -> Vec<(char, usize, usize)> {
    let start = doc.line_start(line);
    let text = doc.slice(start, doc.line_end(line).min(start + MAX_COLUMNS));
    crate::editor::columns(text.chars(), 0, tab.min(100)).collect()
}

/// Text and background of the default style, 0xBBGGRR.
fn colours(npp: &NppPlugins, view: usize) -> [u32; 2] {
    let extra = &npp.extra[view - FIRST].1;
    [(false, extra.default_fore), (true, extra.default_back)].map(|(back, default)| {
        *extra
            .style_colours
            .get(&(STYLE_DEFAULT, back))
            .unwrap_or(&default)
    })
}

/// What the window of view `view` shows, as far as messages change it: it is
/// to be painted again when that is another one. None for the user's views.
pub fn look(npp: &NppPlugins, view: usize) -> Option<impl PartialEq> {
    let (tab, extra) = npp.extra.get(view.checked_sub(FIRST)?)?;
    Some((
        extra.tab_width,
        tab.doc.revision(),
        tab.view.scroll_to_line,
        tab.view.reveal_caret,
        colours(npp, view),
    ))
}

/// What to paint.
#[derive(Debug, PartialEq)]
pub struct Page {
    /// The lines in UTF-16, with spaces for tabs.
    pub lines: Vec<Vec<u16>>,
    pub top: usize,
    pub total: usize,
    pub colours: [u32; 2],
}

impl Page {
    fn write(&self) -> Writer {
        let mut w = Writer::default()
            .number(self.top as isize)
            .number(self.total as isize)
            .number(self.colours[0] as isize)
            .number(self.colours[1] as isize);
        for line in &self.lines {
            let bytes: Vec<u8> = line.iter().flat_map(|c| c.to_le_bytes()).collect();
            w = w.bytes(&bytes);
        }
        w
    }

    pub fn read(bytes: &[u8]) -> Option<Page> {
        let mut r = Reader(bytes);
        let (top, total) = (r.number()? as usize, r.number()? as usize);
        let colours = [r.number()? as u32, r.number()? as u32];
        let lines = std::iter::from_fn(|| r.bytes())
            .map(|b| {
                let units = b.chunks_exact(2);
                units.map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
            })
            .collect();
        Some(Page {
            lines,
            top,
            total,
            colours,
        })
    }
}

/// The page of `rows` lines and `cols` columns that view `view` shows, with
/// characters of `cell` pixels.
fn page(npp: &mut NppPlugins, view: usize, rows: usize, cols: usize, cell: (i32, i32)) -> Page {
    let colours = colours(npp, view);
    let (tab, extra) = &mut npp.extra[view - FIRST];
    (extra.char_width, extra.line_height) = cell;
    // (no screen has more)
    let rows = rows.clamp(1, 10_000);
    let total = tab.doc.len_lines();
    let scrolled = tab.view.scroll_to_line.take();
    let mut top = scrolled.unwrap_or(tab.view.visible_lines.0);
    // a console goes to its last line
    if std::mem::take(&mut tab.view.reveal_caret) {
        let line = tab.doc.line_of(tab.doc.sel.caret);
        top = top.clamp((line + 1).saturating_sub(rows), line);
    }
    let top = top.min(total.saturating_sub(rows));
    tab.view.visible_lines = (top, (top + rows).min(total));
    let lines = (top..(top + rows + 1).min(total))
        .map(|line| {
            let mut out = Vec::new();
            for (c, from, to) in columns(&tab.doc, line, extra.tab_width) {
                if from >= cols.min(MAX_COLUMNS) || out.len() >= 2 * MAX_COLUMNS {
                    break;
                }
                if c == '\t' {
                    out.resize(out.len() + to - from, ' ' as u16);
                } else {
                    out.extend_from_slice(c.encode_utf16(&mut [0; 2]));
                }
            }
            out
        })
        .collect();
    Page {
        lines,
        top,
        total,
        colours,
    }
}

/// Puts the caret where the mouse is.
fn click(npp: &mut NppPlugins, view: usize, x: i32, y: i32) {
    let (tab, extra) = &mut npp.extra[view - FIRST];
    let row = (y / extra.line_height.max(1)).max(0) as usize;
    let line = (tab.view.visible_lines.0 + row).min(tab.doc.len_lines().saturating_sub(1));
    let col = (x.saturating_sub(MARGIN) / extra.char_width.max(1)).max(0) as usize;
    let chars = columns(&tab.doc, line, extra.tab_width)
        .into_iter()
        .take_while(|(_, _, to)| *to <= col)
        .count();
    let pos = tab.doc.line_start(line) + chars;
    tab.doc.set_caret(pos, false);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::npp::msgs::*;

    fn message(npp: &mut NppPlugins, msg: u32, w: usize, text: &[u8]) -> (isize, bool) {
        let l = text.as_ptr() as isize;
        let before = look(npp, FIRST).unwrap();
        let (tab, extra) = &mut npp.extra[0];
        let mut sci = crate::npp::sci::Sci {
            doc: &mut tab.doc,
            view: &mut tab.view,
            extra,
            data: &mut Default::default(),
        };
        // SAFETY: messages that take a text with a NUL, or nothing.
        let r = unsafe { sci.message(msg, w, l, &mut Vec::new()) };
        (r, before != look(npp, FIRST).unwrap())
    }

    fn ask(npp: &mut NppPlugins, q: Writer) -> Vec<u8> {
        answer(npp, &mut Reader(&q.0)).unwrap()
    }

    #[test]
    fn a_plugins_window_shows_its_text() {
        let mut npp = NppPlugins::default();
        let none = page_question(FIRST, 3, 20, (8, 16));
        assert_eq!(answer(&mut npp, &mut Reader(&none.0)), None, "no such view");
        let blank = crate::npp::blank_tab(u64::MAX - 1);
        npp.extra.push((blank, Default::default()));

        let text = "a\té日\none\ntwo\nthree\nfour";
        let c = [text.as_bytes(), b"\0"].concat();
        assert!(message(&mut npp, SCI_SETTEXT, 0, &c).1, "to be painted");
        assert!(!message(&mut npp, SCI_GETLENGTH, 0, b"\0").1);
        let show = |npp: &mut NppPlugins| {
            let bytes = ask(npp, page_question(FIRST, 3, 20, (8, 16)));
            let p = Page::read(&bytes).unwrap();
            let lines = p.lines.iter().map(|l| String::from_utf16(l).unwrap());
            assert_eq!((p.total, p.colours), (5, [0, 0xFF_FFFF]));
            (p.top, lines.collect::<Vec<_>>())
        };
        // one line more than there is room for: it may be cut off
        let first = ["a   é日", "one", "two", "three"]
            .map(String::from)
            .to_vec();
        assert_eq!(show(&mut npp), (0, first));

        // by a line, by a page and to the end, never beyond it
        ask(&mut npp, scroll_question(FIRST, 1, 0, None));
        assert_eq!(show(&mut npp).0, 1);
        ask(&mut npp, scroll_question(FIRST, 0, 1, None));
        assert_eq!(show(&mut npp).0, 2);
        ask(&mut npp, scroll_question(FIRST, 0, -1, None));
        assert_eq!(show(&mut npp).0, 0);
        ask(&mut npp, scroll_question(FIRST, 0, 0, Some(usize::MAX / 2)));
        assert_eq!(show(&mut npp).0, 2);

        // the second row now is "three"; in the first line after the tab
        let at = ask(&mut npp, click_question(FIRST, MARGIN + 8 * 2 + 1, 17));
        let mut r = Reader(&at);
        let line = text.find("three").unwrap() as isize;
        assert_eq!((r.number(), r.number()), (Some(line + 2), Some(3)));
        ask(&mut npp, scroll_question(FIRST, 0, 0, Some(0)));
        show(&mut npp);
        let at = ask(&mut npp, click_question(FIRST, MARGIN + 8 * 5 + 1, 0));
        assert_eq!(Reader(&at).number(), Some(4), "after é, in bytes");
        assert_eq!(message(&mut npp, SCI_GETCURRENTPOS, 0, b"\0").0, 4);

        // a console goes to its last line
        assert!(message(&mut npp, SCI_GOTOPOS, c.len() - 1, b"\0").1);
        assert_eq!(show(&mut npp).0, 2);
        // a plugin in a process of its own can send any numbers
        let (big, small) = (isize::MAX, isize::MIN);
        ask(&mut npp, scroll_question(FIRST, big, big, Some(usize::MAX)));
        ask(
            &mut npp,
            page_question(FIRST, usize::MAX / 2, usize::MAX / 2, (i32::MIN, 0)),
        );
        ask(&mut npp, scroll_question(FIRST, small, small, None));
        assert_eq!(show(&mut npp).0, 0);
        ask(&mut npp, click_question(FIRST, i32::MIN, i32::MIN));
        ask(&mut npp, click_question(FIRST, i32::MAX, i32::MAX));
        // the user's own documents are not shown this way
        let q = page_question(0, 3, 20, (8, 16));
        assert_eq!(answer(&mut npp, &mut Reader(&q.0)), None);
    }
}
