//! Text in a font whose characters are not all as wide (Arial, Georgia...).
//!
//! The editor counts in columns ([`crate::editor::columns`]), and with a
//! monospaced font column `n` is `n` times the width of a column from the
//! left. With any other font that would put an "i" in the room of an "m". So
//! there each row is laid out by the font itself, as Scintilla does it, and a
//! [`Row`] says where on it each column is. The caret, clicks, selections
//! and all that is drawn over the text ask it.
//!
//! Tabs go to the next multiple of so many spaces, as in Scintilla, which
//! keeps text indented with tabs and with spaces in line.
//!
//! What is off the screen is not laid out: there the widths of the
//! characters are added up ([`Advances`]). That is as good to find the row's
//! end, where to wrap, or the part of a very long line to draw.

use crate::editor::{columns, control_name, emoji_cluster, shaped_word, Cell, Representations};
use crate::editor_font::{bold_of, emoji_of, Style};
use crate::wrap::Layout;
use egui::text::{LayoutJob, LayoutSection, TextFormat};
use egui::{Color32, Context, FontId, Galley, Stroke};
use nex_core::Document;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

// ----- the widths of characters ---------------------------------------------------

/// How wide the characters of a font are, in points.
pub struct Advances {
    id: u32,
    ctx: Context,
    /// What they were measured in.
    key: Key,
    /// The font of text that nothing colours, and its bold.
    font: FontId,
    bold: FontId,
    emoji: Option<FontId>,
    /// Those in ASCII, and how wide they can be: in bold, mostly.
    ascii: [(f32, f32); 128],
    others: Mutex<HashMap<char, (f32, f32)>>,
    /// A space. What is indented or past the end of a line goes by it.
    pub space: f32,
    /// A digit: about the width of a character of text, for all that is said
    /// in columns (the wrap column, the vertical edge, scrolling).
    pub digit: f32,
}

#[derive(Clone, Debug, PartialEq)]
struct Key {
    font: FontId,
    pixels_per_point: f32,
    spacing: f32,
    fonts: u32,
    emoji: bool,
}

impl PartialEq for Advances {
    fn eq(&self, other: &Advances) -> bool {
        self.id == other.id
    }
}

impl Eq for Advances {}

impl std::hash::Hash for Advances {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl std::fmt::Debug for Advances {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Advances({}, {:?})", self.id, self.font)
    }
}

/// How many times the fonts were set: what was measured before may be of
/// another font of the same name.
static FONTS: AtomicU32 = AtomicU32::new(0);

/// The editor's fonts are others from now on.
pub fn fonts_changed() {
    FONTS.fetch_add(1, Ordering::Relaxed);
}

impl Advances {
    /// The widths of the characters of the editor's `font`; `None` when they
    /// are all the same, which the editor's columns are made for.
    pub fn of(ctx: &Context, font: &FontId, style: &Style) -> Option<&'static Advances> {
        if !style.custom {
            return None;
        }
        let differ = ctx.fonts_mut(|f| {
            let m = f.glyph_width(font, 'm');
            let mut some = "iW.0 ".chars().map(|c| f.glyph_width(font, c));
            some.any(|w| (w - m).abs() > 0.02 * font.size)
        });
        if !differ {
            return None;
        }
        let font = match style.plain(Color32::WHITE).bold {
            true => bold_of(font),
            false => font.clone(),
        };
        let emoji = emoji_of(&font);
        let key = Key {
            pixels_per_point: ctx.pixels_per_point(),
            spacing: style.spacing,
            fonts: FONTS.load(Ordering::Relaxed),
            emoji: emoji.is_some(),
            font,
        };
        // Kept as long as the program runs, so that threads and layouts can
        // hold them: a few kilobytes for each size the text is zoomed to.
        type Known = Vec<&'static Advances>;
        let id = egui::Id::unique("notepadex-advances");
        let known = ctx.data(|d| {
            let all = d.get_temp::<Known>(id)?;
            all.into_iter().find(|a| a.key == key)
        });
        if known.is_some() {
            return known;
        }
        let new: &'static Advances = Box::leak(Box::new(Advances::measure(ctx, key, emoji)));
        ctx.data_mut(|d| d.get_temp_mut_or_default::<Known>(id).push(new));
        Some(new)
    }

    fn measure(ctx: &Context, key: Key, emoji: Option<FontId>) -> Advances {
        static IDS: AtomicU32 = AtomicU32::new(1);
        let font = key.font.clone();
        let mut a = Advances {
            id: IDS.fetch_add(1, Ordering::Relaxed),
            ctx: ctx.clone(),
            bold: bold_of(&font),
            font,
            key,
            emoji,
            ascii: [(0.0, 0.0); 128],
            others: Default::default(),
            space: 0.0,
            digit: 0.0,
        };
        a.ascii = std::array::from_fn(|i| a.ask(i as u8 as char));
        a.space = a.ascii[usize::from(b' ')].0;
        a.digit = a.ascii[usize::from(b'0')].0;
        a
    }

    fn ask(&self, c: char) -> (f32, f32) {
        let emoji = self
            .emoji
            .as_ref()
            .filter(|_| egui::epaint::text::has_emoji_presentation(c.encode_utf8(&mut [0; 4])));
        let (w, bold) = self.ctx.fonts_mut(|f| match emoji {
            Some(e) => (f.glyph_width(e, c), 0.0),
            None => (f.glyph_width(&self.font, c), f.glyph_width(&self.bold, c)),
        });
        // never so narrow that the characters pile up
        let spaced = |w: f32| (w + self.key.spacing).max(w * 0.5);
        (spaced(w), spaced(w.max(bold)))
    }

    fn both(&self, c: char) -> (f32, f32) {
        if let Some(w) = self.ascii.get(c as usize) {
            return *w;
        }
        let mut others = self.others.lock().unwrap_or_else(|e| e.into_inner());
        *others.entry(c).or_insert_with(|| self.ask(c))
    }

    /// Where the tab stop after `x` is.
    fn tab_stop(&self, x: f64, tab: usize) -> f64 {
        /// The least a tab takes, as in Scintilla.
        const LEAST: f64 = 2.0;
        let stop = f64::from(self.space).max(0.5) * tab.max(1) as f64;
        (((x + LEAST) / stop).floor() + 1.0) * stop
    }

    /// Where a character ends that begins at `x` and takes `cols` columns.
    /// `widest`: were it bold.
    fn after(&self, x: f64, c: char, cols: usize, tab: usize, widest: bool) -> f64 {
        if c == '\t' {
            return self.tab_stop(x, tab);
        }
        if cols == 0 {
            return x;
        }
        if in_box(c) {
            return x + cols as f64 * f64::from(self.digit);
        }
        let (w, bold) = self.both(c);
        x + f64::from(if widest { bold } else { w })
    }

    /// Puts the left edge and the width of each character of `text` into
    /// `out`, as many as it has. `rows`: the char each row of it starts at,
    /// and its left.
    pub fn place(
        &self,
        text: &str,
        rows: impl Iterator<Item = (usize, f32)>,
        tab: usize,
        out: &mut [(f32, f32)],
    ) {
        let mut rows = rows.peekable();
        let (mut left, mut x) = (0.0, 0.0);
        let cells = columns(text.chars(), 0, tab).enumerate();
        for ((i, (c, a, b)), place) in cells.zip(out) {
            while let Some((_, at)) = rows.next_if(|(first, _)| *first <= i) {
                (left, x) = (at, 0.0);
            }
            let end = self.after(x, c, b - a, tab, false);
            *place = (left + x as f32, (end - x) as f32);
            x = end;
        }
    }

    /// How wide `text` is, from the start of a row on.
    pub fn width(&self, text: &str, tab: usize) -> f64 {
        let end = |x, (c, a, b)| self.after(x, c, b - a, tab, false);
        columns(text.chars(), 0, tab).fold(0.0, end)
    }
}

/// `c` shows as a box with its name, or not at all.
fn in_box(c: char) -> bool {
    if c.is_ascii() && !c.is_ascii_control() {
        return false;
    }
    control_name(c).is_some() || Representations::current().label(c).is_some()
}

// ----- wrapping -------------------------------------------------------------------

/// The room of a wrapped row, for text in such a font.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Fit {
    advances: &'static Advances,
    /// The width of the row, in 64ths of a point.
    room: u32,
}

impl Fit {
    pub fn new(advances: &'static Advances, room: f32) -> Fit {
        Fit {
            advances,
            room: (room.max(0.0) * 64.0) as u32,
        }
    }

    /// The room of a row whose text is drawn `scale` times as large.
    pub fn smaller(self, scale: f32) -> Fit {
        Fit {
            room: (self.room as f32 / scale) as u32,
            ..self
        }
    }

    /// Gives `row` where each row starts of the text `chars`, which itself
    /// starts a row at char `from.0` and column `from.1` of its line, until
    /// it says false. The rows after the first of the line begin `indent`
    /// columns further in.
    pub fn break_rows(
        &self,
        chars: impl Iterator<Item = char>,
        from: (usize, usize),
        indent: usize,
        tab: usize,
        row: impl FnMut(usize) -> bool,
    ) {
        let cells = columns(chars, from.1, tab).map(|(c, a, b)| (c, b - a));
        self.break_cells(cells, from.0, indent, tab, row);
    }

    /// Where a line of `text` breaks.
    pub fn breaks(&self, text: &str, indent: usize, tab: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let row = |at| {
            out.push(at);
            true
        };
        // printable ASCII takes a column each
        if text.bytes().all(|b| matches!(b, b' '..=b'~')) {
            let cells = text.bytes().map(|b| (char::from(b), 1));
            self.break_cells(cells, 0, indent, tab, row);
        } else {
            self.break_rows(text.chars(), (0, 0), indent, tab, row);
        }
        out
    }

    fn break_cells(
        &self,
        cells: impl Iterator<Item = (char, usize)>,
        first: usize,
        indent: usize,
        tab: usize,
        mut row: impl FnMut(usize) -> bool,
    ) {
        let a = self.advances;
        let whole = f64::from(self.room) / 64.0;
        let rest = whole - indent as f64 * f64::from(a.space);
        let mut room = if first == 0 { whole } else { rest };
        let mut start = first;
        let mut x = 0.0;
        // just after the last space of the row: the preferred break
        let mut space: Option<(usize, f64)> = None;
        for (i, (c, cols)) in (first..).zip(cells) {
            let mut end = a.after(x, c, cols, tab, true);
            if end > room && i > start && cols > 0 {
                let (at, at_x) = space.take().unwrap_or((i, x));
                if !row(at) {
                    return;
                }
                (start, x, room) = (at, x - at_x, rest);
                end = a.after(x, c, cols, tab, true);
                // the word after the space may not fit either
                if end > room && i > start {
                    if !row(i) {
                        return;
                    }
                    (start, x) = (i, 0.0);
                    end = a.after(x, c, cols, tab, true);
                }
            }
            x = end;
            if c == ' ' || c == '\t' {
                space = Some((i + 1, x));
            }
        }
    }
}

// ----- a part of a line, added up -------------------------------------------------

/// How wide a piece of a line is ([`crate::long_line`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    /// Up to its first tab, or all of it.
    before: f64,
    /// After its first tab, when it has one.
    after: Option<f64>,
}

impl Piece {
    pub fn new(a: &Advances, text: &str, tab: usize) -> Piece {
        match text.split_once('\t') {
            Some((before, after)) => Piece {
                before: a.width(before, tab),
                after: Some(a.width(after, tab)),
            },
            None => Piece {
                before: a.width(text, tab),
                after: None,
            },
        }
    }

    /// Where the piece ends when it begins at `x`.
    pub fn end(&self, a: &Advances, x: f64, tab: usize) -> f64 {
        match self.after {
            Some(after) => a.tab_stop(x + self.before, tab) + after,
            None => x + self.before,
        }
    }
}

/// Where column `col` is in the text `chars`, which begins at column `from.0`
/// and `from.1` points.
pub fn x_in(
    a: &Advances,
    chars: impl Iterator<Item = char>,
    from: (usize, f64),
    col: usize,
    tab: usize,
) -> f64 {
    let (mut last, mut x) = from;
    for (c, at, next) in columns(chars, from.0, tab) {
        if at >= col {
            return x;
        }
        let end = a.after(x, c, next - at, tab, false);
        if next > col {
            return x + (end - x) * (col - at) as f64 / (next - at) as f64;
        }
        (last, x) = (next, end);
    }
    x + col.saturating_sub(last) as f64 * f64::from(a.space)
}

/// The column at `x` in such a text, with how far into it that is.
pub fn col_in(
    a: &Advances,
    chars: impl Iterator<Item = char>,
    from: (usize, f64),
    x: f64,
    tab: usize,
) -> f64 {
    let (mut last, mut at_x) = from;
    for (c, at, next) in columns(chars, from.0, tab) {
        let end = a.after(at_x, c, next - at, tab, false);
        if end > x && end > at_x {
            return at as f64 + (next - at) as f64 * ((x - at_x) / (end - at_x)).max(0.0);
        }
        (last, at_x) = (next, end);
    }
    last as f64 + (x - at_x).max(0.0) / f64::from(a.space.max(0.5))
}

/// Where a column of a row is that is not laid out (`col` as
/// [`Layout::locate`] gives it).
fn x_of_row(
    a: &'static Advances,
    lay: &Layout,
    doc: &Document,
    row: usize,
    col: usize,
    tab: usize,
) -> f32 {
    let (line, seg) = lay.line_of_row(row);
    let indent = lay.indent(line, seg);
    if col < indent {
        return col as f32 * a.space;
    }
    let col = col - indent;
    let x = if seg == 0 {
        crate::long_line::x_at(doc, line, col, tab, a)
    } else {
        let (from, c0) = start_of(lay, doc, (line, seg), tab);
        let chars = doc.rope().chars_at(doc.char_to_offset(from));
        let len = doc.line_end(line) - from;
        // (from here on a tab stop is where it is in the row)
        x_in(a, chars.take(len), (c0, 0.0), c0 + col, tab)
    };
    indent as f32 * a.space + x as f32
}

/// The column at `x` of a row that is not laid out.
fn col_of_row(
    a: &'static Advances,
    lay: &Layout,
    doc: &Document,
    row: usize,
    x: f32,
    tab: usize,
) -> f32 {
    let (line, seg) = lay.line_of_row(row);
    let indent = lay.indent(line, seg);
    let left = indent as f32 * a.space;
    if x < left {
        return x / a.space.max(0.5);
    }
    let x = f64::from(x - left);
    let col = if seg == 0 {
        crate::long_line::col_at(doc, line, x, tab, a)
    } else {
        let (from, c0) = start_of(lay, doc, (line, seg), tab);
        let chars = doc.rope().chars_at(doc.char_to_offset(from));
        let len = doc.line_end(line) - from;
        col_in(a, chars.take(len), (c0, 0.0), x, tab) - c0 as f64
    };
    indent as f32 + col as f32
}

/// The position a row starts at, and its column in the line.
fn start_of(lay: &Layout, doc: &Document, at: (usize, usize), tab: usize) -> (usize, usize) {
    let (line, seg) = at;
    let (s0, _) = lay.segment(line, seg, crate::long_line::len(doc, line));
    let col = crate::long_line::col(doc, line, s0, tab);
    (doc.line_start(line) + s0, col)
}

// ----- a row laid out -------------------------------------------------------------

/// A row as the font lays it out, or the part of it that is drawn.
#[derive(Debug, Default)]
pub struct Row {
    /// The columns it is moved in by (a wrapped line's second row).
    indent: usize,
    /// The first column of `xs`, counted from the start of the row.
    first: usize,
    /// Where each column begins, and where the last one ends, in points from
    /// the start of the row.
    xs: Vec<f32>,
    /// A column past the end of the text.
    space: f32,
    /// A part of a very long line: how much larger than the font it is drawn.
    /// The rest of it is added up.
    part: Option<f32>,
    /// The text, each piece with its place.
    pub text: Vec<(f32, Arc<Galley>)>,
}

/// What a row is laid out with.
pub struct Look<'a> {
    pub ctx: &'a Context,
    pub advances: &'static Advances,
    /// The font, `scale` times as large as that of `advances`.
    pub font: &'a FontId,
    pub scale: f32,
    /// The height of the font, for all of the text.
    pub font_h: f32,
    pub spacing: f32,
    pub tab: usize,
    /// The whole view is right to left.
    pub rtl: bool,
}

/// Room for text that is not in the document yet, as an input method's: the
/// column it is at, how many it takes and how wide it is.
pub type Gap = (usize, usize, f32);

impl Row {
    /// Lays out `cells`, columns `c0..c1` of a line, which are at the start
    /// of a row.
    pub fn new(look: &Look, cells: &[Cell], (c0, c1): (usize, usize), gap: Option<Gap>) -> Row {
        Row::make(look, cells, (c0, c1), gap, None)
    }

    /// Lays out `cells`, columns `c0..c1` of a very long line, of which
    /// `c0` is at `x` when all characters before it are added up. Its words
    /// are where that puts them, whatever part of the line is drawn, or they
    /// would tremble as the text is scrolled. (So none is bold.)
    pub fn part(look: &Look, cells: &[Cell], (c0, c1): (usize, usize), x: f32) -> Row {
        let mut row = Row::make(look, cells, (c0, c1), None, Some(f64::from(x)));
        row.first = c0;
        row.part = Some(look.scale);
        row
    }

    /// Moves the row in by so many columns.
    pub fn indented(mut self, cols: usize) -> Row {
        self.indent = cols;
        let by = cols as f32 * self.space;
        self.xs.iter_mut().for_each(|x| *x += by);
        self.text.iter_mut().for_each(|(x, _)| *x += by);
        self
    }

    fn make(
        look: &Look,
        cells: &[Cell],
        (c0, c1): (usize, usize),
        gap: Option<Gap>,
        added: Option<f64>,
    ) -> Row {
        let a = look.advances;
        let scale = f64::from(look.scale);
        let n = c1.saturating_sub(c0) + gap.map_or(0, |g| g.1);
        let mut w = Writer {
            look,
            c0,
            xs: vec![f32::NAN; n + 1],
            x: added.unwrap_or(0.0),
            text: Vec::new(),
            run: Vec::new(),
            run_x: 0.0,
            added: added.is_some(),
        };
        let mut gap = gap;
        let mut i = 0;
        while i < cells.len() {
            let cell = &cells[i];
            if let Some((at, cols, wide)) = gap.filter(|g| cell.col >= g.0) {
                w.flush();
                w.span(at, cols, w.x + f64::from(wide));
                gap = None;
            }
            if let Some(blank) = cell.blank {
                w.flush();
                // (a tab is a cell for each of its columns)
                let same = cells[i..]
                    .iter()
                    .take_while(|c| c.blank.is_some() && c.at == cell.at);
                let (mut many, mut cols) = (0, 0);
                for c in same {
                    many += 1;
                    cols += c.cols;
                }
                let end = match blank {
                    '\t' => a.tab_stop(w.x / scale, look.tab) * scale,
                    _ => w.x + cols as f64 * f64::from(a.digit) * scale,
                };
                w.span(cell.col, cols, end);
                i += many;
                continue;
            }
            w.push(*cell);
            i += 1;
        }
        w.flush();
        if let Some((at, cols, wide)) = gap {
            w.span(at, cols, w.x + f64::from(wide));
        }
        let space = a.space * look.scale;
        // what no character is at (nothing, but for a hidden one)
        let mut last = added.unwrap_or(0.0) as f32;
        for x in &mut w.xs {
            if x.is_nan() {
                *x = last;
            }
            *x = x.max(last);
            last = *x;
        }
        Row {
            indent: 0,
            first: 0,
            xs: w.xs,
            space,
            part: None,
            text: w.text,
        }
    }

    /// Where column `col` of the row (`line` of the document) is, in points
    /// from the left of the text.
    pub fn x(
        &self,
        doc: &Document,
        line: usize,
        col: usize,
        look: (&'static Advances, usize),
    ) -> f32 {
        if col < self.indent {
            return col as f32 * self.space;
        }
        let at = col - self.indent;
        if let Some(x) = at.checked_sub(self.first).and_then(|i| self.xs.get(i)) {
            return *x;
        }
        if let Some(scale) = self.part {
            return crate::long_line::x_at(doc, line, at, look.1, look.0) as f32 * scale;
        }
        let end = self.xs.last().copied().unwrap_or(0.0);
        end + (at + 1 - self.xs.len().max(1)) as f32 * self.space
    }

    /// The column at `x`, with how far into it that is.
    pub fn col(
        &self,
        doc: &Document,
        line: usize,
        x: f32,
        look: (&'static Advances, usize),
    ) -> f32 {
        let (Some(&start), Some(&end)) = (self.xs.first(), self.xs.last()) else {
            return 0.0;
        };
        let space = self.space.max(0.5);
        if (x < start || x >= end) && self.part.is_some() {
            let x = f64::from(x / self.part.unwrap_or(1.0));
            return crate::long_line::col_at(doc, line, x, look.1, look.0) as f32;
        }
        if x < start {
            return (x / space).clamp(0.0, self.indent as f32);
        }
        let first = (self.indent + self.first) as f32;
        if x >= end {
            return first + (self.xs.len() - 1) as f32 + (x - end) / space;
        }
        let i = self.xs.partition_point(|at| *at <= x) - 1;
        let (a, b) = (self.xs[i], self.xs[i + 1]);
        first + i as f32 + (x - a) / (b - a)
    }
}

/// A row in the making.
struct Writer<'a> {
    look: &'a Look<'a>,
    c0: usize,
    xs: Vec<f32>,
    /// Where the next character begins.
    x: f64,
    text: Vec<(f32, Arc<Galley>)>,
    /// The characters that are laid out next, and where they begin.
    run: Vec<Cell>,
    run_x: f64,
    /// The places are those of the widths added up.
    added: bool,
}

/// Some characters that are laid out together: their columns, and the chars
/// of the run they are.
struct Group {
    cols: std::ops::Range<usize>,
    chars: std::ops::Range<usize>,
}

impl Writer<'_> {
    /// Columns `col..col + cols` from here to `end`, without text.
    fn span(&mut self, col: usize, cols: usize, end: f64) {
        self.set(col..col + cols, self.x as f32, end as f32);
        self.x = end;
    }

    /// Puts columns next to each other between `from` and `to`.
    fn set(&mut self, cols: std::ops::Range<usize>, from: f32, to: f32) {
        let n = cols.len();
        for i in 0..=n {
            let at = (cols.start + i).checked_sub(self.c0);
            if let Some(x) = at.and_then(|at| self.xs.get_mut(at)) {
                *x = from + (to - from) * i as f32 / n.max(1) as f32;
            }
        }
    }

    fn push(&mut self, cell: Cell) {
        if self.added {
            // a word, or a piece of a very long one
            let ends = self.run.last().is_some_and(|c| c.c == ' ');
            if cell.cols > 0 && (ends || cell.at.is_multiple_of(64)) {
                self.flush();
            }
        }
        if self.run.is_empty() {
            self.run_x = self.x;
        }
        self.run.push(cell);
        if self.added {
            let (l, a) = (self.look, self.look.advances);
            let wide = a.after(0.0, cell.c, cell.cols, l.tab, false) * f64::from(l.scale);
            self.span(cell.col, cell.cols, self.x + wide);
        }
    }

    /// Lays out the run.
    fn flush(&mut self) {
        let run = std::mem::take(&mut self.run);
        if run.is_empty() {
            return;
        }
        let look = self.look;
        let order: Vec<&Cell> = match look.rtl {
            true => run.iter().rev().collect(),
            false => run.iter().collect(),
        };
        let (job, groups) = self.job(&order);
        let galley = look.ctx.fonts_mut(|f| f.layout_job(job));
        let left = self.run_x as f32;
        if self.added {
            self.text.push((left, galley));
            return;
        }
        let glyphs = galley.rows.first().map_or(&[][..], |r| &r.glyphs[..]);
        let wide = glyphs.last().map_or(0.0, |g| g.pos.x + g.advance_width);
        // (each character has a glyph; one drawn by the glyph before it, as
        // in a ligature, has one without a width)
        let begins = |g: &Group| match glyphs.get(g.chars.start) {
            Some(first) if first.advance_width > 0.0 || g.chars.start == 0 => Some(first.pos.x),
            _ => None,
        };
        let mut i = 0;
        while i < groups.len() {
            let from = begins(&groups[i]).unwrap_or(wide);
            let mut to = wide;
            let mut n = i + 1;
            while n < groups.len() {
                if let Some(x) = begins(&groups[n]) {
                    to = x;
                    break;
                }
                n += 1;
            }
            // a ligature: its letters share its width
            let lo = groups[i..n].iter().map(|g| g.cols.start).min();
            let hi = groups[i..n].iter().map(|g| g.cols.end).max();
            let cols = lo.unwrap_or(0)..hi.unwrap_or(0);
            match look.rtl {
                true => self.set(cols, left + wide - to, left + wide - from),
                false => self.set(cols, left + from, left + to),
            }
            i = n;
        }
        // (the run is mirrored as a whole: by the width egui gives it)
        let at = match look.rtl {
            true => left + wide - galley.size().x,
            false => left,
        };
        self.text.push((at, galley));
        self.x = self.run_x + f64::from(wide);
    }

    /// The characters `order`, in the order they are drawn, as the font is
    /// to lay them out.
    fn job(&self, order: &[&Cell]) -> (LayoutJob, Vec<Group>) {
        let look = self.look;
        let bold = bold_of(look.font);
        let emoji = emoji_of(look.font);
        let mut job = LayoutJob::default();
        job.wrap.max_width = f32::INFINITY;
        let mut groups: Vec<Group> = Vec::new();
        let mut chars = 0;
        // what the last section is drawn in, unless it stands alone
        let mut current: Option<crate::syntax::Paint> = None;
        let mut k = 0;
        while k < order.len() {
            let cell = order[k];
            let mut paint = cell.paint;
            paint.bold &= !self.added;
            // An emoji, or a word of Arabic, Hebrew or an Indic script: laid
            // out as one
            let one = emoji_cluster(&order[k..])
                .map(|(n, base, s)| (n, base.col..base.col + base.cols, s, base.paint, true))
                .or_else(|| {
                    let mut word = shaped_word(&order[k..])?;
                    let n = word.len();
                    let spaced = || word.iter().filter(|c| c.cols > 0);
                    let lo = spaced().map(|c| c.col).min().unwrap_or(word[0].col);
                    let hi = spaced().map(|c| c.col + c.cols).max().unwrap_or(lo);
                    word.sort_by_key(|c| c.at);
                    let s = word.iter().map(|c| c.c).collect();
                    let paint = word.iter().find(|c| c.cols > 0).unwrap_or(&word[0]).paint;
                    Some((n, lo..hi, s, paint, false))
                });
            let (n, cols, text, drawn, colour) = match one {
                Some(one) => one,
                None => {
                    let cols = cell.col..cell.col + cell.cols;
                    (1, cols, cell.c.to_string(), paint, false)
                }
            };
            let many = text.chars().count();
            let marks = cell.cols == 0 && n == 1;
            match groups.last_mut() {
                // a mark on the letter before it
                Some(last) if marks => last.chars.end += many,
                _ => groups.push(Group {
                    cols,
                    chars: chars..chars + many,
                }),
            }
            chars += many;
            let alone = n > 1 || colour || cell.alone;
            let from = job.text.len();
            job.text.push_str(&text);
            if current == Some(drawn) && !alone || marks && !job.sections.is_empty() {
                if let Some(s) = job.sections.last_mut() {
                    s.byte_range.end = job.text.len().into();
                }
            } else {
                let font = match &emoji {
                    Some(e) if colour => e,
                    _ if drawn.bold && !self.added => &bold,
                    // (the font of the widths added up)
                    _ if self.added && look.advances.font.family == bold.family => &bold,
                    _ => look.font,
                };
                let mut format = TextFormat::simple(font.clone(), drawn.color);
                format.italics = drawn.italic && !colour;
                format.extra_letter_spacing = if colour { 0.0 } else { look.spacing };
                format.line_height = Some(look.font_h);
                if drawn.underline {
                    format.underline = Stroke::new(1.0, drawn.color);
                }
                let range = from.into()..job.text.len().into();
                job.sections.push(LayoutSection::new(range, format));
            }
            current = (!alone).then_some(drawn);
            k += n;
        }
        (job, groups)
    }
}

// ----- the rows on screen ---------------------------------------------------------

/// The rows a view drew last, for what asks between two frames.
struct Drawn {
    /// Of which layout, document and font.
    of: (usize, u64, u64, u32),
    rows: HashMap<usize, Arc<Row>>,
}

thread_local! {
    static DRAWN: RefCell<Vec<Drawn>> = const { RefCell::new(Vec::new()) };
}

fn name(a: &Advances, lay: &Layout, doc: &Document) -> (usize, u64, u64, u32) {
    (
        std::ptr::from_ref(lay) as usize,
        doc.lineage(),
        doc.revision(),
        a.id,
    )
}

/// Remembers the rows a view draws.
pub fn keep(a: &Advances, lay: &Layout, doc: &Document, rows: HashMap<usize, Arc<Row>>) {
    /// Views on screen at once, about.
    const KEPT: usize = 6;
    let of = name(a, lay, doc);
    DRAWN.with_borrow_mut(|all| {
        all.retain(|d| d.of != of);
        if all.len() >= KEPT {
            all.remove(0);
        }
        all.push(Drawn { of, rows });
    });
}

fn drawn(a: &Advances, lay: &Layout, doc: &Document, row: usize) -> Option<Arc<Row>> {
    let of = name(a, lay, doc);
    DRAWN.with_borrow(|all| {
        let d = all.iter().find(|d| d.of == of)?;
        d.rows.get(&row).cloned()
    })
}

/// Where column `col` of `row` is, in points from the left of the text: as it
/// was drawn, or as the widths of the characters add up.
pub fn x_of(
    a: &'static Advances,
    lay: &Layout,
    doc: &Document,
    at: (usize, usize),
    tab: usize,
) -> f32 {
    let (row, col) = at;
    match drawn(a, lay, doc, row) {
        Some(r) => r.x(doc, lay.line_of_row(row).0, col, (a, tab)),
        None => x_of_row(a, lay, doc, row, col, tab),
    }
}

/// The column at `x` of `row`, with how far into it that is.
pub fn col_of(
    a: &'static Advances,
    lay: &Layout,
    doc: &Document,
    row: usize,
    x: f32,
    tab: usize,
) -> f32 {
    match drawn(a, lay, doc, row) {
        Some(r) => r.col(doc, lay.line_of_row(row).0, x, (a, tab)),
        None => col_of_row(a, lay, doc, row, x, tab),
    }
}

/// The widths of a font that is not monospaced, for tests.
#[cfg(test)]
pub fn some_font() -> &'static Advances {
    let ctx = Context::default();
    let mut out = ctx.run_ui(Default::default(), |_| {});
    out.textures_delta.clear();
    let style = Style {
        custom: true,
        ..Default::default()
    };
    Advances::of(&ctx, &FontId::proportional(13.0), &style).expect("it is not monospaced")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_as_wide_as_their_text() {
        let a = some_font();
        assert!(a.width("iiii", 4) * 2.0 < a.width("WWWW", 4));
        // a tab goes to where so many spaces go
        assert!((a.width("\t", 4) - a.width("    ", 4)).abs() < 0.001);
        assert!((a.width(" \t", 4) - a.width("\t", 4)).abs() < 0.001);
        let text = "Illegible little words, and WIDE ONES in between; \t a tab. ".repeat(20);
        for (room, indent) in [(100.0, 0), (333.0, 0), (333.0, 8), (4.0, 0)] {
            let breaks = Fit::new(a, room).breaks(&text, indent, 4);
            let chars: Vec<char> = text.chars().collect();
            let left = |start: usize| {
                if start == 0 {
                    0.0
                } else {
                    indent as f64 * f64::from(a.space)
                }
            };
            let mut start = 0;
            for &end in &breaks {
                assert!(end > start, "an empty row");
                let row: String = chars[start..end].iter().collect();
                let wide = a.width(row.trim_end(), 4) + left(start);
                assert!(
                    end == start + 1 || wide <= f64::from(room) + 0.1,
                    "{row:?} is {wide}"
                );
                // the next word had no room
                let next: String = chars[start..].iter().collect();
                let word = next[row.len()..].split_inclusive(' ').next().unwrap_or("");
                let more = a.width(&format!("{row}{word}"), 4) + left(start);
                assert!(
                    more > f64::from(room) - 0.1,
                    "{row:?} had room for {word:?}"
                );
                start = end;
            }
        }
    }
}
