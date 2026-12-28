//! How what the viewer adds to a PDF looks: the appearance streams of
//! highlights, comments and filled form fields. They are part of the file,
//! so every PDF reader draws them, and so does the viewer.

use super::retext::Style;
use super::write::{num, nums, Val};
use crate::print_pdf::{face, Fallback, FontFile};
use hayro::kurbo::{Point, Rect};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::fmt::Write as _;

/// Colour parts from 0 to 1.
pub type Rgb = [f64; 3];

/// What the bytes 0x80 to 0x9F are in Windows-1252, a PDF's WinAnsi.
const WIN_ANSI: [char; 32] = [
    '€', '\0', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\0', 'Ž', '\0', '\0', '‘',
    '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\0', 'ž', 'Ÿ',
];

/// `c` in WinAnsi.
pub fn win_ansi(c: char) -> Option<u8> {
    match c {
        ' '..='~' | '\u{a0}'..='\u{ff}' => Some(c as u32 as u8),
        '\0' => None,
        c => WIN_ANSI
            .iter()
            .position(|w| *w == c)
            .map(|i| 0x80 + i as u8),
    }
}

/// The advances of Helvetica from the space to the tilde, in thousandths.
#[rustfmt::skip]
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556,
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778,
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556,
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556,
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

fn helvetica(b: u8) -> f64 {
    let like = match b {
        b' '..=b'~' => b,
        0xC0..=0xC5 => b'A',
        0xC7 => b'C',
        0xC8..=0xCB => b'E',
        0xCC..=0xCF => b'I',
        0xD0 => b'D',
        0xD1 => b'N',
        0xD2..=0xD6 | 0xD8 => b'O',
        0xD9..=0xDC => b'U',
        0xDD | 0x9F => b'Y',
        0x8A => b'S',
        0x8E => b'Z',
        0xE7 | 0x9A | 0x9E => b'c',
        0xEC..=0xEF => b'i',
        0xFD | 0xFF => b'y',
        0xC6 | 0x85 | 0x89 | 0x8C | 0x97 | 0x99 => return 1.0,
        0xE6 => return 0.889,
        0x9C => return 0.944,
        0x82 | 0x91 | 0x92 => return 0.222,
        0x84 | 0x93 | 0x94 => return 0.333,
        // the other small letters and signs
        _ => b'a',
    };
    f64::from(HELVETICA[(like - b' ') as usize]) / 1000.0
}

/// The font of a field: Helvetica or Courier, which every reader has. Text
/// with letters neither has is drawn as outlines.
pub struct Type {
    pub courier: bool,
    files: Vec<FontFile>,
    fallback: Box<dyn Fallback>,
}

thread_local! {
    /// The fonts for what is drawn on this thread, besides the built-in ones.
    static MORE: RefCell<More> = const { RefCell::new(More { fonts: Vec::new(), missing: Vec::new(), like: None }) };
}

struct More {
    fonts: Vec<FontFile>,
    missing: Vec<char>,
    /// What the font for them should look like.
    like: Option<Style>,
}

/// What was looked for in vain.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Lacking {
    pub chars: Vec<char>,
    pub like: Option<Style>,
}

/// The fonts asked for from now on should look like `style`.
pub fn wish(style: &Style) {
    MORE.with_borrow_mut(|more| more.like = Some(style.clone()));
}

/// The font for `c` among those that came with the question.
pub fn given(c: char) -> Option<FontFile> {
    Given.font_for(c)
}

/// One of NotepadEX's own fonts that has `c`.
pub fn built_in(c: char, mono: bool) -> Option<FontFile> {
    let mut files = FontFile::builtin();
    if !mono && files.len() > 1 {
        files.swap(0, 1);
    }
    files
        .into_iter()
        .find(|f| face(f).is_some_and(|f| f.glyph_index(c).is_some()))
}

/// Runs `f` with `fonts`. Says also which characters neither they nor the
/// built-in ones have: the fonts of the system are not at hand where PDFs
/// are read.
pub fn with_fonts<R>(fonts: Vec<FontFile>, f: impl FnOnce() -> R) -> (R, Lacking) {
    let with = |fonts| More {
        fonts,
        missing: Vec::new(),
        like: None,
    };
    MORE.set(with(fonts));
    let result = f();
    let more = MORE.replace(with(Vec::new()));
    let lacking = Lacking {
        chars: more.missing,
        like: more.like,
    };
    (result, lacking)
}

struct Given;

impl Fallback for Given {
    fn font_for(&mut self, c: char) -> Option<FontFile> {
        MORE.with_borrow_mut(|more| {
            let has = |f: &&FontFile| face(f).is_some_and(|f| f.glyph_index(c).is_some());
            let found = more.fonts.iter().find(has).cloned();
            if found.is_none() && !more.missing.contains(&c) {
                more.missing.push(c);
            }
            found
        })
    }
}

/// The names a family may have here, from the name of a font in a PDF:
/// "TimesNewRomanPS-BoldMT" is of the family "Times New Roman".
#[cfg_attr(any(test, target_arch = "wasm32"), allow(dead_code))]
fn families(style: &Style) -> Vec<String> {
    let name = style.name.split(['-', ',']).next().unwrap_or("");
    let name = ["PSMT", "MT", "PS"]
        .iter()
        .find_map(|end| name.strip_suffix(end))
        .unwrap_or(name);
    let mut spaced = String::new();
    let mut last = ' ';
    for c in name.chars() {
        if c.is_uppercase() && last.is_lowercase() {
            spaced.push(' ');
        }
        spaced.push(c);
        last = c;
    }
    let mut all = vec![name.to_string(), spaced];
    let others: &[&str] = match (style.mono, style.serif) {
        (true, _) => &[
            "Courier New",
            "Liberation Mono",
            "Menlo",
            "DejaVu Sans Mono",
        ],
        (_, true) => &[
            "Times New Roman",
            "Liberation Serif",
            "Times",
            "DejaVu Serif",
        ],
        _ => &["Arial", "Liberation Sans", "Helvetica", "DejaVu Sans"],
    };
    all.extend(others.iter().map(|s| s.to_string()));
    all.retain(|n| !n.is_empty());
    all.dedup();
    all
}

/// The system's fonts that have what was lacking.
pub fn fonts_for(lacking: &Lacking) -> Vec<FontFile> {
    let has = |f: &FontFile, c: char| face(f).is_some_and(|f| f.glyph_index(c).is_some());
    let mut fonts: Vec<FontFile> = Vec::new();
    #[cfg(any(test, target_arch = "wasm32"))]
    let mut all = crate::print_pdf::NoFallback;
    #[cfg(not(any(test, target_arch = "wasm32")))]
    let mut all = crate::print_pdf::system::System::new();
    #[cfg(not(any(test, target_arch = "wasm32")))]
    if let Some(like) = &lacking.like {
        for name in families(like) {
            if lacking
                .chars
                .iter()
                .all(|c| fonts.iter().any(|f| has(f, *c)))
            {
                break;
            }
            fonts.extend(all.family(&name, like.bold, like.italic));
        }
        fonts.retain(|f| lacking.chars.iter().any(|c| has(f, *c)));
    }
    for c in &lacking.chars {
        if !fonts.iter().any(|f| has(f, *c)) {
            fonts.extend(all.font_for(*c));
        }
    }
    fonts
}

/// Writes an outline as PDF path operators.
struct Pen<'a> {
    out: &'a mut String,
    at: Point,
    scale: f64,
    last: Point,
}

impl Pen<'_> {
    fn p(&self, x: f32, y: f32) -> Point {
        Point::new(
            self.at.x + f64::from(x) * self.scale,
            self.at.y + f64::from(y) * self.scale,
        )
    }

    fn op(&mut self, points: &[Point], op: &str) {
        for p in points {
            let _ = write!(self.out, "{} {} ", num(p.x), num(p.y));
        }
        self.out.push_str(op);
        self.out.push('\n');
        if let Some(p) = points.last() {
            self.last = *p;
        }
    }
}

impl rustybuzz::ttf_parser::OutlineBuilder for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.op(&[self.p(x, y)], "m");
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.op(&[self.p(x, y)], "l");
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        // the same curve as a cubic one
        let (a, q, b) = (self.last, self.p(x1, y1), self.p(x, y));
        self.op(&[a.lerp(q, 2.0 / 3.0), b.lerp(q, 2.0 / 3.0), b], "c");
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.op(&[self.p(x1, y1), self.p(x2, y2), self.p(x, y)], "c");
    }
    fn close(&mut self) {
        self.out.push_str("h\n");
    }
}

impl Type {
    pub fn new(courier: bool) -> Type {
        let mut files = FontFile::builtin();
        // the proportional font first
        if !courier && files.len() > 1 {
            files.swap(0, 1);
        }
        Type {
            courier,
            files,
            fallback: Box::new(Given),
        }
    }

    fn plain(text: &str) -> bool {
        text.chars().all(|c| win_ansi(c).is_some())
    }

    /// The font that has `c`.
    fn file(&mut self, c: char) -> Option<usize> {
        let has = |f: &FontFile| face(f).is_some_and(|f| f.glyph_index(c).is_some());
        if let Some(i) = self.files.iter().position(has) {
            return Some(i);
        }
        let more = self.fallback.font_for(c).filter(has)?;
        self.files.push(more);
        Some(self.files.len() - 1)
    }

    fn outline_width(&mut self, c: char) -> f64 {
        let Some(i) = self.file(c) else {
            return 0.5;
        };
        face(&self.files[i])
            .and_then(|f| {
                let a = f.glyph_hor_advance(f.glyph_index(c)?)?;
                Some(f64::from(a) / f64::from(f.units_per_em()))
            })
            .unwrap_or(0.5)
    }

    /// The width of `text` in ems.
    pub fn width(&mut self, text: &str) -> f64 {
        if Type::plain(text) {
            return text
                .chars()
                .filter_map(win_ansi)
                .map(|b| if self.courier { 0.6 } else { helvetica(b) })
                .sum();
        }
        text.chars().map(|c| self.outline_width(c)).sum()
    }

    /// Writes the operators that show `text` with its baseline from `at`.
    pub fn show(&mut self, out: &mut String, text: &str, at: Point, size: f64) {
        if text.is_empty() {
            return;
        }
        if Type::plain(text) {
            let _ = write!(
                out,
                "BT /{} {} Tf {} {} Td (",
                self.resource(),
                num(size),
                num(at.x),
                num(at.y)
            );
            for b in text.chars().filter_map(win_ansi) {
                match b {
                    b'(' | b')' | b'\\' => {
                        out.push('\\');
                        out.push(b as char);
                    }
                    b' '..=b'~' => out.push(b as char),
                    b => {
                        let _ = write!(out, "\\{b:03o}");
                    }
                }
            }
            out.push_str(") Tj ET\n");
            return;
        }
        let mut at = at;
        for c in text.chars() {
            if let Some(i) = self.file(c) {
                if let Some(f) = face(&self.files[i]) {
                    if let Some(g) = f.glyph_index(c) {
                        let mut pen = Pen {
                            out,
                            at,
                            scale: size / f64::from(f.units_per_em()),
                            last: at,
                        };
                        if f.outline_glyph(g, &mut pen).is_some() {
                            out.push_str("f\n");
                        }
                    }
                }
            }
            at.x += self.outline_width(c) * size;
        }
    }

    fn resource(&self) -> &'static str {
        match self.courier {
            true => "Cour",
            false => "Helv",
        }
    }

    /// `/Resources` with the font.
    pub fn resources(&self) -> Val {
        let base = match self.courier {
            true => "/Courier",
            false => "/Helvetica",
        };
        let font = Val::dict([
            ("Type", Val::raw("/Font")),
            ("Subtype", Val::raw("/Type1")),
            ("BaseFont", Val::raw(base)),
            ("Encoding", Val::raw("/WinAnsiEncoding")),
        ]);
        Val::dict([("Font", Val::dict([(self.resource(), font)]))])
    }
}

/// The dictionary of an appearance stream that covers `bbox`.
pub fn form(bbox: Rect, matrix: Option<[f64; 6]>, resources: Val) -> Val {
    let mut d = Val::dict([
        ("Type", Val::raw("/XObject")),
        ("Subtype", Val::raw("/Form")),
        ("BBox", nums(&[bbox.x0, bbox.y0, bbox.x1, bbox.y1])),
        ("Resources", resources),
    ]);
    if let Some(m) = matrix {
        d.set("Matrix", nums(&m));
    }
    d
}

/// The matrix that turns an appearance by `degrees`, counterclockwise. The
/// place does not matter: readers fit the result into the annotation.
pub fn turned(degrees: i32) -> Option<[f64; 6]> {
    match degrees.rem_euclid(360) {
        90 => Some([0.0, 1.0, -1.0, 0.0, 0.0, 0.0]),
        180 => Some([-1.0, 0.0, 0.0, -1.0, 0.0, 0.0]),
        270 => Some([0.0, -1.0, 1.0, 0.0, 0.0, 0.0]),
        _ => None,
    }
}

pub fn colour(c: Rgb, op: &str) -> String {
    format!("{} {} {} {op}\n", num(c[0]), num(c[1]), num(c[2]))
}

/// A mark over text.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Serialize, Deserialize)]
pub enum Markup {
    Highlight,
    Underline,
    Strikeout,
    Squiggly,
}

/// The corners of a piece of marked text, as `/QuadPoints` has them: top
/// left, top right, bottom left, bottom right.
pub type Quad = [Point; 4];

/// The rectangle around `quads`, with room for lines.
pub fn around(quads: &[Quad]) -> Rect {
    let mut points = quads.iter().flatten();
    let first = points.next().copied().unwrap_or_default();
    points
        .fold(Rect::from_points(first, first), |r, p| r.union_pt(*p))
        .inflate(1.0, 1.0)
}

/// The operators that mark `quads`, and what they need.
pub fn markup(kind: Markup, quads: &[Quad], c: Rgb) -> (String, Val) {
    let mut s = String::new();
    let p = |p: Point| format!("{} {}", num(p.x), num(p.y));
    if kind == Markup::Highlight {
        s.push_str("/Mark gs\n");
        s.push_str(&colour(c, "rg"));
        for [tl, tr, bl, br] in quads {
            let _ = writeln!(s, "{} m {} l {} l {} l h f", p(*tl), p(*tr), p(*br), p(*bl));
        }
        let gs = Val::dict([
            ("Type", Val::raw("/ExtGState")),
            // the text stays black under the colour
            ("BM", Val::raw("/Multiply")),
        ]);
        let resources = Val::dict([("ExtGState", Val::dict([("Mark", gs)]))]);
        return (s, resources);
    }
    s.push_str(&colour(c, "RG"));
    for [tl, tr, bl, br] in quads {
        let up = *tl - *bl;
        let height = up.hypot();
        let along = |t: f64| (bl.lerp(*tl, t), br.lerp(*tr, t));
        let _ = writeln!(s, "{} w", num((height / 14.0).clamp(0.5, 3.0)));
        match kind {
            Markup::Squiggly => {
                let (a, b) = along(0.06);
                let steps = ((b - a).hypot() / (height / 8.0).max(1.0)).ceil().max(1.0) as usize;
                let _ = write!(s, "{} m ", p(a));
                for i in 1..=steps {
                    let q = a.lerp(b, i as f64 / steps as f64) + up * (0.07 * (i % 2) as f64);
                    let _ = write!(s, "{} l ", p(q));
                }
                s.push_str("S\n");
            }
            _ => {
                let (a, b) = along(if kind == Markup::Underline {
                    0.06
                } else {
                    0.42
                });
                let _ = writeln!(s, "{} m {} l S", p(a), p(b));
            }
        }
    }
    (s, Val::Dict(Vec::new()))
}

/// The side of the sign of a comment, in PDF points.
pub const SIGN: f64 = 20.0;

/// A speech bubble with lines of writing.
pub fn sign(c: Rgb) -> String {
    let mut s = String::from("0.25 G 1 w 1 j\n");
    s.push_str(&colour(c, "rg"));
    s.push_str("2 6 m 2 18 l 18 18 l 18 6 l 10 6 l 6 2 l 6 6 l h B\n");
    s.push_str("5 14.5 m 15 14.5 l 5 12 m 15 12 l 5 9.5 m 11 9.5 l S\n");
    s
}

/// What the look of a form field's widget comes from.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Widget {
    pub width: f64,
    pub height: f64,
    pub fill: Option<Rgb>,
    pub border: Option<Rgb>,
    pub border_width: f64,
    pub underlined: bool,
    /// From `/DA`: 0 fits the text to the field.
    pub size: f64,
    /// The operators of the text's colour.
    pub colour: String,
    pub courier: bool,
    /// 0 left, 1 centred, 2 right.
    pub align: u8,
    /// How the widget is turned.
    pub rotation: i32,
}

/// The size of the text of `w` and how it is spread.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Flow {
    Line,
    Lines,
    /// One character in each of this many cells.
    Comb(usize),
}

const LEADING: f64 = 1.15;
/// Of Helvetica, in ems.
const ASCENT: f64 = 0.75;
const DESCENT: f64 = 0.21;

/// `text` in lines at most `width` ems wide.
pub fn wrap(t: &mut Type, text: &str, width: f64) -> Vec<String> {
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split_inclusive(' ') {
            let longer = format!("{line}{word}");
            if line.is_empty() || t.width(longer.trim_end()) <= width {
                line = longer;
            } else {
                out.push(std::mem::replace(&mut line, word.to_string()));
            }
            // a word wider than the field
            while t.width(line.trim_end()) > width && line.chars().count() > 1 {
                let mut n = line.chars().count() - 1;
                let head = |n: usize| line.chars().take(n).collect::<String>();
                while n > 1 && t.width(&head(n)) > width {
                    n -= 1;
                }
                let (a, b) = (head(n), line.chars().skip(n).collect::<String>());
                out.push(a);
                line = b;
            }
        }
        out.push(line);
    }
    out
}

impl Widget {
    /// Its size as the text sees it.
    fn inner(&self) -> (f64, f64) {
        match self.rotation.rem_euclid(180) {
            90 => (self.height, self.width),
            _ => (self.width, self.height),
        }
    }

    pub fn dict(&self, resources: Val) -> Val {
        let (w, h) = self.inner();
        form(Rect::new(0.0, 0.0, w, h), turned(self.rotation), resources)
    }

    fn pad(&self) -> f64 {
        (self.border_width * 2.0).max(2.0)
    }

    /// The background and the border.
    fn frame(&self) -> String {
        let (w, h) = self.inner();
        let mut s = String::new();
        if let Some(c) = self.fill {
            s.push_str(&colour(c, "rg"));
            let _ = writeln!(s, "0 0 {} {} re f", num(w), num(h));
        }
        if let Some(c) = self.border.filter(|_| self.border_width > 0.0) {
            let b = self.border_width;
            s.push_str(&colour(c, "RG"));
            let _ = writeln!(s, "{} w", num(b));
            if self.underlined {
                let _ = writeln!(s, "0 {0} m {1} {0} l S", num(b / 2.0), num(w));
            } else {
                let _ = writeln!(
                    s,
                    "{0} {0} {1} {2} re S",
                    num(b / 2.0),
                    num(w - b),
                    num(h - b)
                );
            }
        }
        s
    }

    fn clipped(&self, inside: &str) -> String {
        let (w, h) = self.inner();
        let b = self.border_width.max(1.0);
        format!(
            "/Tx BMC\nq\n{0} {0} {1} {2} re W n\n{3}{4}Q\nEMC\n",
            num(b),
            num((w - 2.0 * b).max(0.0)),
            num((h - 2.0 * b).max(0.0)),
            self.colour,
            inside
        )
    }

    /// The operators of a field that shows `text`.
    pub fn text(&self, text: &str, flow: Flow) -> (String, Val) {
        let mut t = Type::new(self.courier);
        let (w, h) = self.inner();
        let pad = self.pad();
        let room = (w - 2.0 * pad).max(1.0);
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut s = String::new();
        let x = |width: f64| match self.align {
            1 => (w - width) / 2.0,
            2 => w - pad - width,
            _ => pad,
        };
        // the baseline of a line in the middle
        let middle = |size: f64| (h - size * (ASCENT + DESCENT)) / 2.0 + DESCENT * size;
        let line_size = ((h - 2.0 * self.border_width) / LEADING).clamp(4.0, 12.0);
        match flow {
            Flow::Line => {
                let text = text.replace('\n', " ");
                let width = t.width(&text);
                let size = match self.size > 0.0 {
                    true => self.size,
                    false => line_size.min(room / width.max(0.01)).max(4.0),
                };
                t.show(
                    &mut s,
                    &text,
                    Point::new(x(width * size), middle(size)),
                    size,
                );
            }
            Flow::Lines => {
                let mut size = if self.size > 0.0 { self.size } else { 12.0 };
                let mut lines = wrap(&mut t, &text, room / size);
                while self.size <= 0.0
                    && size > 4.0
                    && lines.len() as f64 * size * LEADING > h - 2.0 * pad
                {
                    size -= 0.5;
                    lines = wrap(&mut t, &text, room / size);
                }
                let mut y = h - pad - ASCENT * size;
                for l in &lines {
                    let l = l.trim_end();
                    let width = t.width(l) * size;
                    t.show(&mut s, l, Point::new(x(width), y), size);
                    y -= size * LEADING;
                }
            }
            Flow::Comb(cells) => {
                let cell = w / cells.max(1) as f64;
                let size = if self.size > 0.0 {
                    self.size
                } else {
                    line_size
                };
                for (i, c) in text.chars().take(cells).enumerate() {
                    let c = c.to_string();
                    let at = cell * (i as f64 + 0.5) - t.width(&c) * size / 2.0;
                    t.show(&mut s, &c, Point::new(at, middle(size)), size);
                }
            }
        }
        (self.frame() + &self.clipped(&s), t.resources())
    }

    /// The operators of a list: its rows, and which are chosen.
    pub fn list(&self, rows: &[(String, bool)], top: usize) -> (String, Val) {
        let mut t = Type::new(self.courier);
        let (w, h) = self.inner();
        let pad = self.pad();
        let size = self.row_size();
        let mut s = String::new();
        let mut y = h - pad;
        for (text, chosen) in rows.iter().skip(top) {
            if y < 0.0 {
                break;
            }
            let below = y - size * LEADING;
            if *chosen {
                let _ = writeln!(
                    s,
                    "q 0.6 0.757 0.855 rg {} {} {} {} re f Q",
                    num(pad / 2.0),
                    num(below),
                    num(w - pad),
                    num(size * LEADING)
                );
            }
            t.show(&mut s, text, Point::new(pad, below + DESCENT * size), size);
            y = below;
        }
        (self.frame() + &self.clipped(&s), t.resources())
    }

    fn row_size(&self) -> f64 {
        if self.size > 0.0 {
            self.size
        } else {
            12.0
        }
    }

    /// A check box or radio button, on or off.
    pub fn check(&self, radio: bool, on: bool) -> String {
        let (w, h) = self.inner();
        let side = w.min(h);
        let (x, y) = ((w - side) / 2.0, (h - side) / 2.0);
        let mut s = match radio {
            true => String::new(),
            false => self.frame(),
        };
        // a circle of four curves
        let circle = |r: f64| {
            let (cx, cy, k) = (w / 2.0, h / 2.0, r * 0.5523);
            let c = |a: [f64; 6]| {
                let [x1, y1, x2, y2, x, y] = a;
                format!(
                    "{} {} {} {} {} {} c ",
                    num(cx + x1),
                    num(cy + y1),
                    num(cx + x2),
                    num(cy + y2),
                    num(cx + x),
                    num(cy + y)
                )
            };
            format!("{} {} m ", num(cx + r), num(cy))
                + &c([r, k, k, r, 0.0, r])
                + &c([-k, r, -r, k, -r, 0.0])
                + &c([-r, -k, -k, -r, 0.0, -r])
                + &c([k, -r, r, -k, r, 0.0])
        };
        if radio {
            if let Some(c) = self.fill {
                s.push_str(&colour(c, "rg"));
                s.push_str(&circle(side / 2.0));
                s.push_str("f\n");
            }
            if let Some(c) = self.border.filter(|_| self.border_width > 0.0) {
                s.push_str(&colour(c, "RG"));
                let _ = writeln!(s, "{} w", num(self.border_width));
                s.push_str(&circle((side - self.border_width) / 2.0));
                s.push_str("S\n");
            }
        }
        if on {
            s.push_str("q\n");
            s.push_str(&self.colour);
            if radio {
                s.push_str(&circle(side * 0.25));
                s.push_str("f\n");
            } else {
                for (i, (px, py)) in [
                    (0.2, 0.48),
                    (0.3, 0.58),
                    (0.43, 0.42),
                    (0.72, 0.8),
                    (0.82, 0.7),
                    (0.44, 0.2),
                ]
                .into_iter()
                .enumerate()
                {
                    let op = if i == 0 { "m" } else { "l" };
                    let _ = write!(s, "{} {} {op} ", num(x + px * side), num(y + py * side));
                }
                s.push_str("h f\n");
            }
            s.push_str("Q\n");
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_measured_and_written() {
        let mut t = Type::new(false);
        assert!((t.width("Hi") - (0.722 + 0.222)).abs() < 1e-9);
        let mut s = String::new();
        t.show(&mut s, "a(é", Point::new(1.0, 2.0), 10.0);
        assert_eq!(s, "BT /Helv 10 Tf 1 2 Td (a\\(\\351) Tj ET\n");
        // Helvetica has no ľ: outlines
        s.clear();
        t.show(&mut s, "ľ", Point::new(0.0, 0.0), 10.0);
        assert!(s.contains(" c\n") && s.ends_with("h\nf\n"), "{s}");
        assert!(s.is_ascii());
    }

    #[test]
    fn families_by_the_name_of_a_font() {
        let of = |name: &str| {
            families(&Style {
                name: name.into(),
                ..Default::default()
            })
        };
        assert_eq!(
            of("TimesNewRomanPS-BoldMT")[..2],
            ["TimesNewRoman", "Times New Roman"]
        );
        assert_eq!(of("Calibri,Bold")[..2], ["Calibri", "Arial"]);
    }

    #[test]
    fn long_text_wraps() {
        let mut t = Type::new(true);
        // Courier: 0.6 em a letter, so ten letters to the line
        let lines = wrap(&mut t, "one two three\nabcdefghijklmno", 6.0);
        assert_eq!(lines, ["one two ", "three", "abcdefghij", "klmno"]);
    }
}
