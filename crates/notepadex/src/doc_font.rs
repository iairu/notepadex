//! Beyond Notepad++: the font of a Markdown document edited live, chosen in
//! the formatting bar (crate::md_bar) for the document as a whole. Code
//! keeps the editor's font.
//!
//! Every Markdown file remembers its font ([`Fonts`], kept in config.xml);
//! the file itself is not changed. Another document has the editor's font
//! until one is chosen for it.
//!
//! The editor draws on a grid of columns as wide as the characters of its
//! own font. Text in the document's font ([`Face`]) is as wide as its
//! letters make it: [`Writer`] sets it, and [`FlowRow`] says where the
//! columns of a row that shows its source ended up.

use crate::app::App;
use egui::text::{CCursor, LayoutJob, LayoutSection, TextFormat};
use egui::FontId;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

// ---- the choice -----------------------------------------------------------

/// The documents whose font is remembered.
const MOST_DOCUMENTS: usize = 500;
const MOST_RECENT: usize = 8;

/// The fonts chosen for Markdown documents.
#[derive(Debug, Default)]
pub struct Fonts {
    /// The font of each file, the one chosen last at the end.
    files: Vec<(String, String)>,
    /// The open documents that have one, by tab id: the file it was last
    /// seen as and its font.
    tabs: HashMap<u64, (Option<String>, String)>,
    /// The fonts chosen lately, the last one first.
    pub recent: Vec<String>,
}

impl Fonts {
    fn set_file(&mut self, file: &str, font: &str) {
        self.files.retain(|(f, _)| f != file);
        if !font.is_empty() {
            self.files.push((file.to_string(), font.to_string()));
            let extra = self.files.len().saturating_sub(MOST_DOCUMENTS);
            self.files.drain(..extra);
        }
    }

    /// The font of the document in tab `id`, now in `file`. One saved under
    /// another name keeps its font.
    fn of(&mut self, id: u64, file: Option<String>) -> Option<String> {
        if let Some((was, font)) = self.tabs.get_mut(&id) {
            let font = font.clone();
            if *was != file {
                *was = file.clone();
                if let Some(f) = &file {
                    self.set_file(f, &font);
                }
            }
            return Some(font).filter(|f| !f.is_empty());
        }
        let file = file?;
        let (_, font) = self.files.iter().find(|(f, _)| *f == file)?;
        let font = font.clone();
        self.tabs.insert(id, (Some(file), font.clone()));
        Some(font)
    }

    /// `font` for the document in tab `id`; empty: the editor's.
    fn choose(&mut self, id: u64, file: Option<String>, font: &str) {
        if let Some(f) = &file {
            self.set_file(f, font);
        }
        self.tabs.insert(id, (file, font.to_string()));
        if !font.is_empty() {
            self.recent.retain(|r| r != font);
            self.recent.insert(0, font.to_string());
            self.recent.truncate(MOST_RECENT);
        }
    }

    /// The settings as they are in config.xml.
    pub fn files_value(&self) -> String {
        match self.files.is_empty() {
            true => String::new(),
            false => serde_json::to_string(&self.files).unwrap_or_default(),
        }
    }

    pub fn read_files(&mut self, value: &str) {
        self.files = serde_json::from_str(value).unwrap_or_default();
    }

    pub fn recent_value(&self) -> String {
        match self.recent.is_empty() {
            true => String::new(),
            false => serde_json::to_string(&self.recent).unwrap_or_default(),
        }
    }

    pub fn read_recent(&mut self, value: &str) {
        self.recent = serde_json::from_str(value).unwrap_or_default();
        self.recent.truncate(MOST_RECENT);
    }
}

fn file_of(app: &App, doc_index: usize) -> Option<String> {
    let path = app.tabs[doc_index].doc.path.as_ref()?;
    Some(path.to_string_lossy().into_owned())
}

/// The font chosen for the document of tab `doc_index`.
pub fn of(app: &mut App, doc_index: usize) -> Option<String> {
    let (id, file) = (app.tabs[doc_index].id, file_of(app, doc_index));
    app.live_markdown.fonts.of(id, file)
}

pub fn choose(app: &mut App, doc_index: usize, font: &str) {
    let (id, file) = (app.tabs[doc_index].id, file_of(app, doc_index));
    app.live_markdown.fonts.choose(id, file, font);
}

/// The fonts of the Markdown documents that are edited live now.
pub fn wanted(app: &mut App) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for i in 0..app.tabs.len() {
        if app.tabs[i].view.live_md.is_none() {
            continue;
        }
        let doc_index = crate::views::document_index(app, i);
        out.extend(of(app, doc_index).filter(|f| !out.contains(f)));
    }
    let tabs = &app.tabs;
    let known = &mut app.live_markdown.fonts.tabs;
    known.retain(|id, _| tabs.iter().any(|t| t.id == *id));
    out
}

// ---- the font -------------------------------------------------------------

/// How a character is drawn, as far as its width goes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Cut {
    pub bold: bool,
    /// In the editor's font.
    pub code: bool,
    /// Raised or lowered, and smaller.
    pub small: bool,
}

/// How much smaller raised and lowered text is.
pub const SMALL: f32 = 0.75;

/// The font of a document at a size, and what its letters measure.
pub struct Face {
    pub font: FontId,
    /// The editor's.
    pub code: FontId,
    /// The width of a column.
    pub unit: f32,
    /// The height of its rows.
    pub height: f32,
    /// Another one for another font, size, column or scale.
    pub key: u64,
    ctx: egui::Context,
    widths: Mutex<HashMap<(char, bool), f32>>,
}

impl std::fmt::Debug for Face {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Face({:?})", self.font)
    }
}

/// Writing whose letters join or stack: the font places them, not the
/// columns.
pub fn joined(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x0DFF | 0x0E00..=0x109F | 0x1780..=0x17FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

/// The columns `c` takes whatever the font: a wide character, an emoji, the
/// blanks that keep room for a formula.
fn boxed(c: char) -> Option<f32> {
    let cols = crate::editor::char_cols(c);
    (c == '\u{a0}' || (cols > 1 && !joined(c))).then_some(cols as f32)
}

impl Face {
    /// The face of document font `slot`, `old` when that is still right.
    pub fn new(
        ctx: &egui::Context,
        slot: u16,
        code: &FontId,
        unit: f32,
        old: Option<Arc<Face>>,
    ) -> Arc<Face> {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        slot.hash(&mut h);
        code.hash(&mut h);
        unit.to_bits().hash(&mut h);
        ctx.pixels_per_point().to_bits().hash(&mut h);
        let key = h.finish();
        if let Some(old) = old.filter(|o| o.key == key) {
            return old;
        }
        let font = crate::editor_font::document_font(slot, code.size);
        Arc::new(Face {
            height: ctx.fonts_mut(|f| f.row_height(&font)),
            font,
            code: code.clone(),
            unit,
            key,
            ctx: ctx.clone(),
            widths: Default::default(),
        })
    }

    pub fn font(&self, cut: Cut, scale: f32) -> FontId {
        let mut font = match cut.code {
            true => self.code.clone(),
            false => self.font.clone(),
        };
        font.size *= scale;
        if cut.small {
            font.size *= SMALL;
        }
        match cut.bold {
            true => crate::editor_font::bold_of(&font),
            false => font,
        }
    }

    /// The width of `c`, in columns.
    pub fn width(&self, c: char, cut: Cut) -> f32 {
        let cols = crate::editor::char_cols(c);
        let wide = match boxed(c) {
            Some(w) => w,
            None if cut.code || cols == 0 => cols as f32,
            None => {
                let mut known = self.widths.lock().unwrap();
                *known.entry((c, cut.bold)).or_insert_with(|| {
                    let cut = Cut {
                        small: false,
                        ..cut
                    };
                    let font = self.font(cut, 1.0);
                    self.ctx.fonts_mut(|f| f.glyph_width(&font, c)) / self.unit
                })
            }
        };
        if cut.small {
            wide * SMALL
        } else {
            wide
        }
    }
}

/// Where a line whose characters are `widths` wide breaks for rows of
/// `width` columns, those after the first `indent` narrower. The spaces a row
/// ends with take no room.
pub fn breaks(chars: &[char], widths: &[f32], width: f32, indent: f32) -> Vec<usize> {
    // (the sum of many widths is not exact)
    const ROUNDING: f32 = 0.01;
    let mut out = Vec::new();
    let mut room = width.max(1.0) + ROUNDING;
    let rest = (width - indent).max(1.0) + ROUNDING;
    let (mut start, mut x) = (0, 0.0f32);
    // after the last space of the row, and how far that is
    let mut space: Option<(usize, f32)> = None;
    for (k, (&c, &w)) in chars.iter().zip(widths).enumerate() {
        let blank = matches!(c, ' ' | '\t');
        if !blank && x + w > room && k > start {
            let (at, before) = space.take().unwrap_or((k, x));
            out.push(at);
            (start, x, room) = (at, x - before, rest);
            // the word alone is longer than a row
            if x + w > room && k > start {
                out.push(k);
                (start, x) = (k, 0.0);
            }
        }
        x += w;
        if blank {
            space = Some((k + 1, x));
        }
    }
    out
}

// ---- setting text ---------------------------------------------------------

/// Sets rows of text in a [`Face`]: letters one after the other as the font
/// has them, and what must be somewhere just there.
pub struct Writer<'a> {
    face: &'a Face,
    scale: f32,
    job: LayoutJob,
    run: String,
    format: Option<TextFormat>,
    /// The room before the run.
    gap: f32,
    /// Where the run starts in its row.
    x: f32,
    /// The row has text before the run.
    begun: bool,
}

impl<'a> Writer<'a> {
    pub fn new(face: &'a Face, scale: f32) -> Self {
        let mut job = LayoutJob::default();
        job.wrap.max_width = f32::INFINITY;
        Writer {
            face,
            scale,
            job,
            run: String::new(),
            format: None,
            gap: 0.0,
            x: 0.0,
            begun: false,
        }
    }

    /// The width of a column.
    fn unit(&self) -> f32 {
        self.face.unit * self.scale
    }

    fn flush(&mut self) {
        let Some(format) = self.format.take().filter(|_| !self.run.is_empty()) else {
            return;
        };
        let ctx = &self.face.ctx;
        let mut chars = self.run.chars();
        let natural = match (chars.next(), chars.next()) {
            (Some(c), None) => ctx.fonts_mut(|f| f.glyph_width(&format.font_id, c)),
            _ => {
                let mut alone = LayoutJob::default();
                alone.wrap.max_width = f32::INFINITY;
                alone.append(&self.run, 0.0, format.clone());
                ctx.fonts_mut(|f| f.layout_job(alone)).size().x
            }
        };
        // (the spacing stands before every character but a row's first)
        let before = if self.begun {
            format.extra_letter_spacing
        } else {
            0.0
        };
        self.x += self.gap + before + natural;
        self.begun = true;
        // a section of its own, never joined to the one before
        let from = self.job.text.len();
        self.job.text.push_str(&self.run);
        self.job.sections.push(LayoutSection {
            leading_space: self.gap,
            ..LayoutSection::new(from.into()..self.job.text.len().into(), format)
        });
        self.run.clear();
        self.gap = 0.0;
    }

    /// The next text is `columns` further on.
    pub fn skip(&mut self, columns: f32) {
        self.flush();
        self.gap += columns * self.unit();
    }

    /// Adds `c`, in `cut` and otherwise as `format` says. `at`: the column
    /// it is to stand in the middle of, on the grid.
    pub fn put(&mut self, c: char, cut: Cut, mut format: TextFormat, at: Option<Place>) {
        format.font_id = self.face.font(cut, self.scale);
        let ctx = &self.face.ctx;
        if cut.code && !joined(c) {
            let advance = ctx.fonts_mut(|f| f.glyph_width(&format.font_id, 'm'));
            let wide = if cut.small { SMALL } else { 1.0 };
            format.extra_letter_spacing = self.unit() * wide - advance;
        }
        let cols = crate::editor::char_cols(c) as f32;
        let place = match at {
            None => boxed(c).map(|w| (None, w)),
            Some(Place::Cell(col)) => Some((Some(col), cols)),
            Some(Place::From(col)) => {
                self.flush();
                self.gap = col * self.unit() - self.x;
                boxed(c).map(|w| (None, w))
            }
        };
        let Some((col, wide)) = place else {
            if self.format.as_ref().is_some_and(|f| *f != format) {
                self.flush();
            }
            self.format = Some(format);
            self.run.push(c);
            return;
        };
        // a character in a box of its own
        self.flush();
        if let Some(e) = crate::editor_font::emoji_of(&format.font_id) {
            if egui::epaint::text::has_emoji_presentation(c.encode_utf8(&mut [0; 4])) {
                format.font_id = e;
                format.italics = false;
            }
        }
        format.extra_letter_spacing = 0.0;
        let from = match col {
            Some(col) => col * self.unit(),
            None => self.x + self.gap,
        };
        let room = wide * self.unit();
        let mut natural = ctx.fonts_mut(|f| f.glyph_width(&format.font_id, c));
        if natural > room + 0.5 && room > 0.0 {
            format.font_id.size *= room / natural;
            natural = room;
        }
        self.gap = from + (room - natural) / 2.0 - self.x;
        self.format = Some(format);
        self.run.push(c);
        self.flush();
        self.gap = from + room - self.x;
    }

    /// Adds `c` in a box of `columns` columns, after what is there.
    pub fn put_wide(&mut self, c: char, cut: Cut, format: TextFormat, columns: f32) {
        self.flush();
        let from = self.x + self.gap;
        self.put(c, cut, format, None);
        if !self.run.is_empty() {
            self.flush();
            // the letter to the middle of its box
            let spare = columns * self.unit() - (self.x - from);
            if let Some(s) = self.job.sections.last_mut() {
                s.leading_space += spare / 2.0;
            }
            self.x += spare / 2.0;
            self.gap = spare / 2.0;
        }
    }

    /// `c` belongs to the character before it (an accent, a part of an
    /// emoji).
    pub fn join(&mut self, c: char, cut: Cut, format: TextFormat) {
        if !self.run.is_empty() {
            self.run.push(c);
        } else if let Some(s) = self.job.sections.last_mut() {
            self.job.text.push(c);
            s.byte_range.end = self.job.text.len().into();
        } else {
            self.put(c, cut, format, None);
        }
    }

    pub fn new_row(&mut self, format: TextFormat) {
        self.flush();
        self.format = Some(format);
        self.gap = 0.0;
        self.run.push('\n');
        let format = self.format.take().unwrap_or_default();
        let from = self.job.text.len();
        self.job.text.push_str(&self.run);
        let section = LayoutSection::new(from.into()..self.job.text.len().into(), format);
        self.job.sections.push(section);
        self.run.clear();
        (self.x, self.begun) = (0.0, false);
    }

    pub fn finish(mut self) -> LayoutJob {
        self.flush();
        self.job
    }
}

/// Where a character is to stand, in columns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    /// In the middle of this column.
    Cell(f32),
    /// The text goes on from here.
    From(f32),
}

/// A row that shows its source, set in the document's font.
pub struct FlowRow {
    pub galley: Arc<egui::Galley>,
    /// The columns the row starts after (a wrapped line's).
    pub indent: usize,
    /// Where each column starts, from the row's first, and how it is drawn.
    xs: Vec<f32>,
    cuts: Vec<Cut>,
    unit: f32,
    pub scale: f32,
}

impl FlowRow {
    /// `cells`: the first column of each character set, the columns it has
    /// and its look, in the order of `galley`'s text.
    pub fn new(
        galley: Arc<egui::Galley>,
        cells: &[(usize, usize, Cut)],
        indent: usize,
        face: &Face,
        scale: f32,
    ) -> FlowRow {
        let (mut xs, mut cuts) = (Vec::new(), Vec::new());
        let at = |k: usize| galley.pos_from_cursor(CCursor::new(k)).min.x;
        let mut end = 0.0f32;
        for (k, &(col, cols, cut)) in cells.iter().enumerate() {
            if cols == 0 {
                continue;
            }
            // up to what comes after it and its marks
            let marks = cells[k + 1..].iter().take_while(|c| c.1 == 0).count();
            let (a, b) = (at(k), at(k + 1 + marks));
            let a = if xs.is_empty() {
                a.min(0.0)
            } else {
                a.max(end)
            };
            // columns nothing stands in (room for what is being composed)
            while xs.len() < col {
                xs.push(end);
                cuts.push(Cut::default());
            }
            let wide = (b - a).max(0.0) / cols as f32;
            for n in 0..cols {
                xs.push(a + n as f32 * wide);
                cuts.push(cut);
            }
            end = b.max(a);
        }
        xs.push(end);
        FlowRow {
            galley,
            indent,
            xs,
            cuts,
            unit: face.unit * scale,
            scale,
        }
    }

    /// Where column `col` of the row starts. Past its end the columns are
    /// the editor's.
    pub fn x(&self, col: usize) -> f32 {
        let last = self.xs.len() - 1;
        match self.xs.get(col) {
            Some(x) => *x,
            None => self.xs[last] + (col - last) as f32 * self.unit,
        }
    }

    pub fn end(&self) -> f32 {
        self.xs[self.xs.len() - 1]
    }

    /// The column whose start is nearest to `x`.
    pub fn column_at(&self, x: f32) -> usize {
        let last = self.xs.len() - 1;
        if x >= self.xs[last] {
            return last + ((x - self.xs[last]) / self.unit).round() as usize;
        }
        let k = self.xs.partition_point(|v| *v <= x);
        if k == 0 {
            return 0;
        }
        match x - self.xs[k - 1] < self.xs[k] - x {
            true => k - 1,
            false => k,
        }
    }

    pub fn cut(&self, col: usize) -> Cut {
        self.cuts.get(col).copied().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_keeps_its_font() {
        let mut f = Fonts::default();
        let a = || Some("a.md".to_string());
        assert_eq!(f.of(1, a()), None);
        f.choose(1, a(), "Georgia");
        f.choose(2, None, "Inter");
        assert_eq!(f.of(1, a()).as_deref(), Some("Georgia"));
        assert_eq!(f.of(3, Some("b.md".into())), None);
        // opened again, also after the program was started anew
        let mut g = Fonts::default();
        g.read_files(&f.files_value());
        g.read_recent(&f.recent_value());
        assert_eq!(g.of(9, a()).as_deref(), Some("Georgia"));
        assert_eq!(g.recent, ["Inter", "Georgia"]);
        // a new document that is saved, and one saved under another name
        assert_eq!(f.of(2, Some("new.md".into())).as_deref(), Some("Inter"));
        assert_eq!(f.of(1, Some("c.md".into())).as_deref(), Some("Georgia"));
        g.read_files(&f.files_value());
        assert_eq!(g.of(10, Some("new.md".into())).as_deref(), Some("Inter"));
        assert_eq!(g.of(11, Some("c.md".into())).as_deref(), Some("Georgia"));
        // the editor's font again
        f.choose(1, a(), "");
        assert_eq!(f.of(1, a()), None);
        assert_eq!(f.recent, ["Inter", "Georgia"]);
        g.read_files("nonsense");
        assert!(g.files.is_empty() && Fonts::default().files_value().is_empty());
    }

    #[test]
    fn recent_fonts_are_few_and_each_there_once() {
        let mut f = Fonts::default();
        for n in 0..20 {
            f.choose(1, None, &format!("Font {}", n % 10));
        }
        assert_eq!(f.recent.len(), MOST_RECENT);
        assert_eq!(f.recent[0], "Font 9");
        f.choose(1, None, "Font 5");
        assert_eq!(f.recent[..2], ["Font 5", "Font 9"]);
        assert_eq!(f.recent.len(), MOST_RECENT);
    }

    #[test]
    fn rows_break_by_the_width_of_their_letters() {
        let at = |text: &str, width: f32, indent: f32| {
            let chars: Vec<char> = text.chars().collect();
            let wide = |c: &char| if *c == 'i' { 0.5 } else { 1.0 };
            let widths: Vec<f32> = chars.iter().map(wide).collect();
            breaks(&chars, &widths, width, indent)
        };
        assert_eq!(at("iiii iiii mm", 6.0, 0.0), [10]);
        assert_eq!(at("mmmm mmmm mm", 6.0, 0.0), [5, 10]);
        // the space at the end of a row needs no room
        assert_eq!(at("mmmm mm", 4.0, 0.0), [5]);
        // a word longer than a row, and rows further in
        assert_eq!(at("mmmmmmmmmm", 4.0, 0.0), [4, 8]);
        assert_eq!(at("mmmmmmmmmm", 4.0, 2.0), [4, 6, 8]);
        assert!(at("", 4.0, 0.0).is_empty());
    }
}
