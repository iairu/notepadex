//! Changing what a page has on it already: its lines of text and its
//! pictures.
//!
//! A page is a program: operators that move, choose a font and show letters
//! by their codes in that font. [`read`] finds the lines a reader sees in it,
//! and which letters of which operators they are. A change rewrites only the
//! operators of that line, so that everything else stays where it is, and the
//! page gets the new program (the old one stays in the file, see
//! [`super::write`]). Letters that are new are shown in the font of the
//! line where it has them, else in one like it ([`super::embed`]).

use super::embed;
use super::look::{self, Rgb};
use super::write::{name_of, num, reference, Update, Val};
use egui::{pos2, vec2, Pos2, Rect, Vec2};
use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::hayro_cmap::{BfString, WritingMode};
use hayro::hayro_interpret::{
    interpret, BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterCache, InterpreterSettings, Paint, SoftMask,
};
use hayro::hayro_syntax::content::{TypedIter, UntypedIter};
use hayro::hayro_syntax::object::{Array, Dict, FromBytes, MaybeRef, Name, Object};
use hayro::hayro_syntax::page::{Page, Resources};
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{Affine, BezPath, Point};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::ops::Range;

/// The most lines and pictures of a page that can be changed.
const MOST: usize = 20_000;

/// What a font looks like, to find one like it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Style {
    /// "TimesNewRomanPS-BoldMT".
    pub name: String,
    pub bold: bool,
    pub italic: bool,
    pub serif: bool,
    pub mono: bool,
}

/// A line of text of a page, as shown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub text: String,
    pub rect: Rect,
    /// The height of its letters, in points.
    pub size: f32,
    pub colour: Rgb,
    pub style: Style,
    /// It runs from left to right, not up or down the page.
    pub level: bool,
}

/// What can be changed on a page.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Things {
    pub lines: Vec<Line>,
    /// Where its pictures are.
    pub pictures: Vec<Rect>,
}

/// What becomes of a line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewLine {
    pub text: String,
    /// How far it moves, in points as shown.
    pub by: Vec2,
    /// The new size of its letters.
    pub size: Option<f32>,
    pub colour: Option<Rgb>,
}

// ----- the program of a page ----------------------------------------------------

/// An operator, with what is before it.
struct Op {
    /// All of it, in the program.
    at: Range<usize>,
    name: Range<usize>,
}

fn is_white(c: u8) -> bool {
    matches!(c, 0 | b'\t' | b'\n' | 0x0C | b'\r' | b' ')
}

fn is_regular(c: u8) -> bool {
    !is_white(c) && !b"()<>[]{}/%".contains(&c)
}

fn skip_white(d: &[u8], mut i: usize) -> usize {
    while let Some(&c) = d.get(i) {
        if c == b'%' {
            while d.get(i).is_some_and(|c| !matches!(c, b'\n' | b'\r')) {
                i += 1;
            }
        } else if is_white(c) {
            i += 1;
        } else {
            break;
        }
    }
    i
}

/// The end of the operand at `i`. None: there is an operator, or something
/// damaged.
fn operand(d: &[u8], i: usize, depth: usize) -> Option<usize> {
    if depth > 32 {
        return None;
    }
    let regular = |mut i: usize| {
        while d.get(i).is_some_and(|c| is_regular(*c)) {
            i += 1;
        }
        i
    };
    let list = |mut i: usize, end: &[u8]| loop {
        i = skip_white(d, i);
        if d[i..].starts_with(end) {
            return Some(i + end.len());
        }
        i = match operand(d, i, depth + 1) {
            Some(n) => n,
            // "true", "null" within a list
            None => Some(regular(i)).filter(|n| *n > i)?,
        };
    };
    match *d.get(i)? {
        b'(' => {
            let (mut i, mut open) = (i + 1, 1);
            while open > 0 {
                match *d.get(i)? {
                    b'\\' => i += 1,
                    b'(' => open += 1,
                    b')' => open -= 1,
                    _ => {}
                }
                i += 1;
            }
            Some(i)
        }
        b'<' if d.get(i + 1) == Some(&b'<') => list(i + 2, b">>"),
        b'<' => Some(i + memchr::memchr(b'>', &d[i..])? + 1),
        b'[' => list(i + 1, b"]"),
        b'/' => Some(regular(i + 1)),
        b'0'..=b'9' | b'+' | b'-' | b'.' => Some(regular(i)),
        _ => None,
    }
}

/// The end of the picture whose "BI" ends at `i`.
fn inline_picture(d: &[u8], mut i: usize) -> Option<usize> {
    loop {
        i = skip_white(d, i);
        if d[i..].starts_with(b"ID") {
            i += 3;
            break;
        }
        i = operand(d, i, 0).or_else(|| {
            let n = d[i..].iter().take_while(|c| is_regular(**c)).count();
            (n > 0).then_some(i + n)
        })?;
    }
    let data = d.get(i..)?;
    for p in memchr::memmem::find_iter(data, b"EI") {
        let before = p == 0 || is_white(data[p - 1]);
        let after = &data[p + 2..];
        let ends = after.first().is_none_or(|c| is_white(*c));
        let words = after.iter().take(12);
        if before && ends && words.copied().all(|c| is_white(c) || c.is_ascii_graphic()) {
            return Some(i + p + 2);
        }
    }
    None
}

/// The operators of the program `d`. None: it is damaged, or written in a way
/// that hayro reads otherwise.
fn operators(d: &[u8]) -> Option<Vec<Op>> {
    let mut out = Vec::new();
    let mut same = UntypedIter::new(d);
    let mut i = skip_white(d, 0);
    let mut from = i;
    while i < d.len() {
        if let Some(end) = operand(d, i, 0) {
            i = skip_white(d, end);
            continue;
        }
        let mut end = i;
        while d.get(end).is_some_and(|c| is_regular(*c)) {
            end += 1;
        }
        let name = i..end;
        if name.is_empty() {
            return None;
        }
        if &d[name.clone()] == b"BI" {
            end = inline_picture(d, end)?;
        }
        if **same.next()?.operator != d[name.clone()] {
            return None;
        }
        out.push(Op {
            at: from..end,
            name,
        });
        i = skip_white(d, end);
        from = i;
    }
    same.next().is_none().then_some(out)
}

/// The state that matters to text, as the program goes on.
#[derive(Clone)]
struct State {
    ctm: Affine,
    font: Option<Vec<u8>>,
    size: f64,
    /// Between letters, and more at spaces.
    letters: f64,
    words: f64,
    rise: f64,
    /// The operators that choose the colour text is filled with.
    space: Vec<u8>,
    colour: Vec<u8>,
}

/// A letter that an operator shows.
#[derive(Clone, Debug)]
struct Glyph {
    text: String,
    code: Vec<u8>,
    /// As shown: where it begins, an em along the line and one up from it.
    at: Pos2,
    along: Vec2,
    up: Vec2,
    /// Its width in ems.
    width: f64,
}

/// An operator that shows text.
struct Shown {
    op: usize,
    state: State,
    glyphs: Vec<Glyph>,
    colour: Rgb,
    /// Before the first letter and after the last one, in ems.
    lead: f64,
    trail: f64,
}

impl Shown {
    /// How long a unit of the text's own space is as shown.
    fn unit(&self) -> f64 {
        f64::from(self.glyphs[0].along.length()) / self.state.size
    }

    /// How far a letter of `width` ems and this code moves on, in ems of
    /// `size` times the size of the text.
    fn advance(&self, width: f64, code: &[u8], size: f64) -> f64 {
        let words = if code == b" " { self.state.words } else { 0.0 };
        width + (self.state.letters + words) / (self.state.size * size)
    }
}

/// A piece of a line.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Piece {
    /// A letter: of which of the operators that show text, and its number.
    Letter(usize, usize),
    /// Empty space that reads as a blank.
    Gap,
}

struct Found {
    ops: Vec<Op>,
    shown: Vec<Shown>,
    lines: Vec<Vec<Piece>>,
    /// The operators that draw pictures, and by which matrix.
    pictures: Vec<(usize, Affine)>,
}

/// Follows which letters are shown by which operator: each is within a mark.
struct Marks {
    shown: usize,
    within: bool,
    runs: Vec<Option<(Vec<Glyph>, Rgb)>>,
}

const MARK: &[u8] = b"NexShown";

impl<'a> Device<'a> for Marks {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        use hayro::hayro_interpret::font::Glyph as Kind;
        if !self.within || matches!(mode, DrawMode::Invisible) {
            return;
        }
        let Some(place) = self.shown.checked_sub(1).and_then(|i| self.runs.get_mut(i)) else {
            return;
        };
        // (text that is filled and outlined comes twice)
        if place.is_some() || run.writing_mode() != WritingMode::Horizontal {
            return;
        }
        let mut out = Vec::new();
        for g in run.glyphs() {
            let Kind::Outline(o) = &**g else {
                return;
            };
            let t = props.transform * g.transform();
            let p = |x: f64, y: f64| t * Point::new(x, y);
            let (at, x, y) = (p(0.0, 0.0), p(1000.0, 0.0), p(0.0, 1000.0));
            let v = |p: Point| vec2((p.x - at.x) as f32, (p.y - at.y) as f32);
            out.push(Glyph {
                text: text_of(o.as_unicode()),
                code: o.char_code().to_be_bytes().to_vec(),
                at: pos2(at.x as f32, at.y as f32),
                along: v(x),
                up: v(y),
                width: f64::from(o.advance_width().unwrap_or(0.0)) / 1000.0,
            });
        }
        let colour = match &props.paint {
            Paint::Color(c) => {
                let [r, g, b, _] = c.to_rgba().to_rgba8();
                [r, g, b].map(|v| f64::from(v) / 255.0)
            }
            Paint::Pattern(_) => [0.0; 3],
        };
        *place = Some((out, colour));
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
    fn begin_marked_content(&mut self, tag: &[u8], _: Option<&Dict<'_>>) {
        if tag == MARK {
            self.shown += 1;
            self.within = true;
        }
    }
    fn end_marked_content(&mut self) {
        self.within = false;
    }
}

/// What a letter without a known meaning reads as.
const UNKNOWN: char = '\u{fffd}';

fn text_of(u: Option<BfString>) -> String {
    let s = match u {
        Some(BfString::Char(c)) => c.to_string(),
        Some(BfString::String(s)) => s,
        None => String::new(),
    };
    match s.is_empty() || s.chars().any(char::is_control) {
        true => UNKNOWN.to_string(),
        false => s.replace('\u{a0}', " "),
    }
}

/// The strings an operator shows, and the numbers between them.
fn strings(d: &[u8], op: &Op) -> Option<(Vec<u8>, f64, f64)> {
    let args = &d[op.at.start..op.name.start];
    let mut bytes = Vec::new();
    match &d[op.name.clone()] {
        b"TJ" => {
            let list = Array::from_bytes(args)?;
            let (mut lead, mut trail) = (0.0, 0.0);
            for o in list.iter::<Object<'_>>() {
                match o {
                    Object::String(s) if !s.as_bytes().is_empty() => {
                        bytes.extend_from_slice(s.as_bytes());
                        trail = 0.0;
                    }
                    Object::Number(n) if bytes.is_empty() => lead += n.as_f64(),
                    Object::Number(n) => trail += n.as_f64(),
                    _ => {}
                }
            }
            Some((bytes, lead / -1000.0, trail / -1000.0))
        }
        _ => {
            // (the last operand of the operator ")
            let mut i = skip_white(args, 0);
            let mut last = i;
            while i < args.len() {
                last = i;
                i = skip_white(args, operand(args, i, 0)?);
            }
            let s = hayro::hayro_syntax::object::String::from_bytes(&args[last..])?;
            bytes.extend_from_slice(s.as_bytes());
            Some((bytes, 0.0, 0.0))
        }
    }
}

/// The codes in `bytes`, which are those of `glyphs`: how many bytes each
/// takes.
fn code_length(bytes: &[u8], glyphs: &[Glyph]) -> Option<usize> {
    (1..=2).find(|n| {
        bytes.len() == n * glyphs.len()
            && bytes
                .chunks(*n)
                .zip(glyphs)
                .all(|(b, g)| g.code.ends_with(b) && g.code[..4 - n].iter().all(|z| *z == 0))
    })
}

fn settings() -> InterpreterSettings {
    InterpreterSettings::default()
}

fn find(pdf: &Pdf, page: &Page<'_>) -> Option<Found> {
    let d = page.page_stream()?;
    let ops = operators(d)?;
    let resources = page.resources();

    // the state at each operator that shows something
    let mut now = State {
        ctm: Affine::IDENTITY,
        font: None,
        size: 0.0,
        letters: 0.0,
        words: 0.0,
        rise: 0.0,
        space: Vec::new(),
        colour: b"0 g".to_vec(),
    };
    let mut before: Vec<State> = Vec::new();
    let mut marked = Vec::with_capacity(d.len() + 1024);
    let mut texts: Vec<(usize, State)> = Vec::new();
    let mut pictures = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        let args = &d[op.at.start..op.name.start];
        let numbers = || -> Vec<f64> {
            args.split(|c| is_white(*c))
                .filter_map(|s| std::str::from_utf8(s).ok()?.parse().ok())
                .collect()
        };
        let number = || numbers().last().copied();
        let whole = || d[op.at.clone()].to_vec();
        let mut shows = false;
        match &d[op.name.clone()] {
            b"q" => before.push(now.clone()),
            b"Q" => {
                if let Some(s) = before.pop() {
                    now = s;
                }
            }
            b"cm" => {
                if let Ok(m) = <[f64; 6]>::try_from(numbers()) {
                    now.ctm *= Affine::new(m);
                }
            }
            b"Tf" => {
                now.font = Name::from_bytes(args).map(|n| n.as_ref().to_vec());
                now.size = number().unwrap_or(0.0);
            }
            // (it may choose a font too: then it is not known here)
            b"gs" => {
                let state = Name::from_bytes(args).and_then(|n| resources.get_ext_g_state(&n));
                if state.is_some_and(|s| s.contains_key("Font")) {
                    now.font = None;
                }
            }
            b"Tc" => now.letters = number().unwrap_or(0.0),
            b"Tw" => now.words = number().unwrap_or(0.0),
            b"Ts" => now.rise = number().unwrap_or(0.0),
            b"g" | b"rg" | b"k" => (now.space, now.colour) = (Vec::new(), whole()),
            b"cs" => (now.space, now.colour) = (whole(), Vec::new()),
            b"sc" | b"scn" => now.colour = whole(),
            b"\"" => {
                if let [w, l, ..] = numbers()[..] {
                    (now.words, now.letters) = (w, l);
                }
                shows = true;
            }
            b"Tj" | b"TJ" | b"'" => shows = true,
            b"Do" => {
                let object = Name::from_bytes(args).and_then(|n| resources.get_x_object(&n));
                let kind = object.and_then(|o| name_of(o.dict(), "Subtype"));
                if kind.as_deref() == Some("Image") {
                    pictures.push((i, now.ctm));
                }
            }
            b"BI" => pictures.push((i, now.ctm)),
            _ => {}
        }
        if shows {
            texts.push((i, now.clone()));
            marked.push(b'/');
            marked.extend_from_slice(MARK);
            marked.extend_from_slice(b" BMC ");
        }
        marked.extend_from_slice(&d[op.at.clone()]);
        marked.extend_from_slice(if shows { b" EMC\n" } else { b"\n" });
    }

    let (w, h) = page.render_dimensions();
    let cache = InterpreterCache::new();
    let mut ctx = Context::new(
        super::content::geometry(page),
        hayro::kurbo::Rect::new(0.0, 0.0, f64::from(w), f64::from(h)),
        &cache,
        pdf.xref(),
        settings(),
    );
    let mut marks = Marks {
        shown: 0,
        within: false,
        runs: vec![None; texts.len()],
    };
    let done = nex_core::panics::quietly(std::panic::AssertUnwindSafe(|| {
        interpret(TypedIter::new(&marked), resources, &mut ctx, &mut marks);
    }));
    done?;

    let mut shown = Vec::new();
    for ((op, state), run) in texts.into_iter().zip(marks.runs) {
        let Some((mut glyphs, colour)) = run else {
            continue;
        };
        let Some((bytes, lead, trail)) = strings(d, &ops[op]) else {
            continue;
        };
        let Some(n) = code_length(&bytes, &glyphs).filter(|_| !glyphs.is_empty()) else {
            continue;
        };
        let flat = |g: &Glyph| {
            let area = g.along.x * g.up.y - g.along.y * g.up.x;
            !area.is_finite() || area.abs() < 1e-3
        };
        if state.font.is_none() || state.size == 0.0 || glyphs.iter().any(flat) {
            continue;
        }
        for g in &mut glyphs {
            g.code.drain(..4 - n);
        }
        shown.push(Shown {
            op,
            state,
            glyphs,
            colour,
            lead,
            trail,
        });
    }
    let lines = lines(&shown);
    Some(Found {
        ops,
        shown,
        lines,
        pictures,
    })
}

/// Puts letters that follow each other on a line together.
fn lines(shown: &[Shown]) -> Vec<Vec<Piece>> {
    let mut out: Vec<Vec<Piece>> = Vec::new();
    // the last letter, and where it ends
    let mut last: Option<(&Glyph, Pos2)> = None;
    for (s, show) in shown.iter().enumerate() {
        for (i, g) in show.glyphs.iter().enumerate() {
            let em = g.along.length();
            let dir = g.along / em;
            let mut new = true;
            let mut gap = false;
            if let Some((l, end)) = last {
                let other = l.along.length();
                let ahead = (g.at - end).dot(dir);
                let across = (g.at - l.at).dot(vec2(-dir.y, dir.x)).abs();
                let least = em.min(other);
                new = dir.dot(l.along / other) < 0.999
                    || across > 0.3 * least
                    || !(-0.6 * least..=1.0 * em.max(other)).contains(&ahead)
                    || em.max(other) > 2.5 * least;
                gap = ahead > 0.15 * least && !g.text.starts_with(' ') && !l.text.ends_with(' ');
            }
            // blanks somewhere else, for a line under the text: they do not
            // part it
            if new && i == 0 && show.glyphs.iter().all(|g| g.text.trim().is_empty()) {
                break;
            }
            if new {
                out.push(Vec::new());
            }
            let line = out.last_mut().unwrap();
            if gap && !new {
                line.push(Piece::Gap);
            }
            line.push(Piece::Letter(s, i));
            let ahead = show.advance(g.width, &g.code, 1.0) as f32;
            last = Some((g, g.at + g.along * ahead));
        }
    }
    let letters = |l: &Vec<Piece>| {
        l.iter().any(|p| match p {
            Piece::Letter(s, i) => !shown[*s].glyphs[*i].text.trim().is_empty(),
            Piece::Gap => false,
        })
    };
    out.retain(letters);
    out.truncate(MOST);
    out
}

impl Found {
    fn glyph(&self, p: Piece) -> Option<(&Shown, &Glyph)> {
        match p {
            Piece::Letter(s, i) => Some((&self.shown[s], &self.shown[s].glyphs[i])),
            Piece::Gap => None,
        }
    }

    fn text(&self, line: &[Piece]) -> String {
        line.iter()
            .map(|p| self.glyph(*p).map_or(" ", |(_, g)| &g.text))
            .collect()
    }
}

/// How the font `name` of the page looks.
fn style(resources: &Resources<'_>, name: &[u8]) -> Style {
    let Some(d) = resources.get_font(&Name::new_unescaped(name)) else {
        return Style::default();
    };
    let below = d
        .get::<Array<'_>>("DescendantFonts")
        .and_then(|a| a.iter::<Dict<'_>>().next());
    let descriptor = below
        .as_ref()
        .unwrap_or(&d)
        .get::<Dict<'_>>("FontDescriptor");
    let flags = (descriptor.as_ref())
        .and_then(|d| d.get::<u32>("Flags"))
        .unwrap_or(0);
    let name = name_of(&d, "BaseFont").unwrap_or_default();
    // "ABCDEF+Name": a part of a font
    let name = match name.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 => rest.to_string(),
        _ => name,
    };
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    let mono = flags & 1 != 0 || has(&["Cour", "Mono", "Consol"]);
    Style {
        bold: flags & (1 << 18) != 0 || has(&["Bold", "Black", "Heavy", "Demi"]),
        italic: flags & 64 != 0 || has(&["Italic", "Oblique"]),
        serif: !mono && (flags & 2 != 0 || has(&["Times", "Serif", "Roman", "Georgia"])),
        mono,
        name,
    }
}

/// The lines and pictures of page `index` that can be changed.
pub fn read(pdf: &Pdf, index: usize) -> Things {
    let Some(page) = pdf.pages().get(index) else {
        return Things::default();
    };
    let Some(found) = find(pdf, page) else {
        return Things::default();
    };
    let mut styles: HashMap<&[u8], Style> = HashMap::new();
    let lines = found
        .lines
        .iter()
        .map(|line| {
            let mut points = Vec::new();
            for (s, g) in line.iter().filter_map(|p| found.glyph(*p)) {
                let end = g.at + g.along * s.advance(g.width, &g.code, 1.0) as f32;
                for p in [g.at, end] {
                    points.extend([p + g.up * 0.8, p - g.up * 0.22]);
                }
            }
            let (s, g) = line.iter().find_map(|p| found.glyph(*p)).unwrap();
            let font = s.state.font.as_deref().unwrap_or_default();
            let style = styles
                .entry(font)
                .or_insert_with(|| style(page.resources(), font));
            Line {
                text: found.text(line),
                rect: Rect::from_points(&points),
                size: g.up.length(),
                colour: s.colour,
                style: style.clone(),
                level: g.along.y.abs() < 0.01 * g.along.x,
            }
        })
        .collect();
    let t = super::content::geometry(page);
    let pictures = found
        .pictures
        .iter()
        .take(MOST)
        .map(|(_, m)| place(t * *m))
        .collect();
    Things { lines, pictures }
}

/// Where a picture drawn by the matrix `m` is.
fn place(m: Affine) -> Rect {
    let corner = |x: f64, y: f64| {
        let p = m * Point::new(x, y);
        pos2(p.x as f32, p.y as f32)
    };
    Rect::from_points(&[
        corner(0.0, 0.0),
        corner(1.0, 0.0),
        corner(0.0, 1.0),
        corner(1.0, 1.0),
    ])
}

// ----- the letters a font has ---------------------------------------------------

/// The code and the width in ems of each letter a font has.
type Letters = HashMap<char, (Vec<u8>, f64)>;

struct Probe {
    wanted: Vec<char>,
    length: usize,
    letters: Letters,
}

impl<'a> Device<'a> for Probe {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, _: DrawProps<'a>, _: &DrawMode) {
        use hayro::hayro_interpret::font::Glyph as Kind;
        for g in run.glyphs() {
            let Kind::Outline(o) = &**g else {
                return;
            };
            let text = text_of(o.as_unicode());
            let mut chars = text.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else {
                continue;
            };
            if !self.wanted.contains(&c) || self.letters.contains_key(&c) {
                continue;
            }
            let width = f64::from(o.advance_width().unwrap_or(0.0)) / 1000.0;
            // a part of a font has only the letters that were used
            let drawn = || o.glyph_id().to_u32() != 0 && !o.outline().elements().is_empty();
            if width > 0.0 && (c == ' ' || drawn()) {
                let code = o.char_code().to_be_bytes()[4 - self.length..].to_vec();
                self.letters.insert(c, (code, width));
            }
        }
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// Which of `wanted` the font `name` has. Its codes have `length` bytes.
fn letters(
    pdf: &Pdf,
    resources: &Resources<'_>,
    name: &[u8],
    length: usize,
    wanted: Vec<char>,
) -> Letters {
    let mut program = format!("BT /{} 1 Tf ", super::write::name(name));
    let last = if length == 1 { 0xFF } else { 0xFFFF };
    // (an operator at a time: a damaged code does not end them all)
    for from in (0..=last).step_by(256) {
        program.push('<');
        for code in from..from + 256 {
            let _ = write!(program, "{code:0width$X}", width = 2 * length);
        }
        program.push_str("> Tj ");
    }
    program.push_str("ET");
    let cache = InterpreterCache::new();
    let area = hayro::kurbo::Rect::new(0.0, 0.0, 1e6, 1e6);
    let mut ctx = Context::new(Affine::IDENTITY, area, &cache, pdf.xref(), settings());
    let mut probe = Probe {
        wanted,
        length,
        letters: HashMap::new(),
    };
    nex_core::panics::quietly(std::panic::AssertUnwindSafe(|| {
        interpret(
            TypedIter::new(program.as_bytes()),
            resources,
            &mut ctx,
            &mut probe,
        );
    }));
    probe.letters
}

/// Text in one font: the name of the font (none: that of the line), and the
/// code and width of each letter.
struct Part {
    font: Option<String>,
    codes: Vec<(Vec<u8>, f64)>,
}

/// Finds a font for each of `text`, first that of `like`. `fonts` gets those
/// that are added to the page.
fn write_text(
    u: &mut Update<'_>,
    page: &Page<'_>,
    like: &Shown,
    text: &str,
    fonts: &mut Vec<(String, Val)>,
) -> Result<Vec<Part>, String> {
    let mut wanted: Vec<char> = text.chars().collect();
    wanted.sort();
    wanted.dedup();
    let name = like.state.font.as_deref().unwrap_or_default();
    let length = like.glyphs[0].code.len();
    let own = letters(u.pdf, page.resources(), name, length, wanted.clone());
    let missing: Vec<char> = wanted
        .into_iter()
        .filter(|c| !own.contains_key(c) && *c != ' ')
        .collect();
    let mut others: HashMap<char, (String, Vec<u8>, f64)> = HashMap::new();
    if !missing.is_empty() {
        let style = style(page.resources(), name);
        look::wish(&style);
        // a font of the system like it, if they were asked for already
        let mut left = Vec::new();
        let mut by_font: Vec<(crate::print_pdf::FontFile, Vec<char>)> = Vec::new();
        for c in missing {
            match look::given(c) {
                Some(f) => {
                    let same = |g: &crate::print_pdf::FontFile| {
                        std::sync::Arc::ptr_eq(&g.data, &f.data) && g.index == f.index
                    };
                    match by_font.iter_mut().find(|(g, _)| same(g)) {
                        Some((_, chars)) => chars.push(c),
                        None => by_font.push((f, vec![c])),
                    }
                }
                None => left.push(c),
            }
        }
        // the fonts every reader has
        let ansi: Vec<char> = left
            .iter()
            .copied()
            .filter(|c| look::win_ansi(*c).is_some())
            .collect();
        left.retain(|c| !ansi.contains(c));
        if !ansi.is_empty() {
            let val = standard(&style);
            let widths = standard_widths(&val, ansi);
            let name = format!("NxS{}", fonts.len());
            for (c, (code, width)) in widths {
                others.insert(c, (name.clone(), code, width));
            }
            fonts.push((name, val));
        }
        // and those of NotepadEX
        for c in left {
            let file = look::built_in(c, style.mono)
                .ok_or_else(|| format!("no font was found that has the letter {c}"))?;
            match by_font
                .iter_mut()
                .find(|(g, _)| std::sync::Arc::ptr_eq(&g.data, &file.data))
            {
                Some((_, chars)) => chars.push(c),
                None => by_font.push((file, vec![c])),
            }
        }
        for (file, chars) in by_font {
            let made = embed::embed(u, &file, &chars).ok_or("a font could not be added to it")?;
            let name = format!("Nx{}", made.font.obj_number);
            for (c, (code, width)) in made.letters {
                others.insert(c, (name.clone(), code.to_be_bytes().to_vec(), width));
            }
            fonts.push((name, reference(made.font)));
        }
    }
    let mut out: Vec<Part> = Vec::new();
    for c in text.chars() {
        let (font, code, width) = match (own.get(&c), others.get(&c)) {
            (Some((code, width)), _) => (None, code.clone(), *width),
            (None, Some((name, code, width))) => (Some(name.clone()), code.clone(), *width),
            // a font without a blank: empty space
            (None, None) => (None, Vec::new(), 0.25),
        };
        match out.last_mut().filter(|p| p.font == font) {
            Some(p) => p.codes.push((code, width)),
            None => out.push(Part {
                font,
                codes: vec![(code, width)],
            }),
        }
    }
    Ok(out)
}

/// The one of the fonts every reader has that looks most like `s`.
fn standard(s: &Style) -> Val {
    let base = match (s.mono, s.serif, s.bold, s.italic) {
        (true, _, false, false) => "Courier",
        (true, _, true, false) => "Courier-Bold",
        (true, _, false, true) => "Courier-Oblique",
        (true, _, true, true) => "Courier-BoldOblique",
        (_, true, false, false) => "Times-Roman",
        (_, true, true, false) => "Times-Bold",
        (_, true, false, true) => "Times-Italic",
        (_, true, true, true) => "Times-BoldItalic",
        (_, _, false, false) => "Helvetica",
        (_, _, true, false) => "Helvetica-Bold",
        (_, _, false, true) => "Helvetica-Oblique",
        (_, _, true, true) => "Helvetica-BoldOblique",
    };
    Val::dict([
        ("Type", Val::raw("/Font")),
        ("Subtype", Val::raw("/Type1")),
        ("BaseFont", Val::raw(format!("/{base}"))),
        ("Encoding", Val::raw("/WinAnsiEncoding")),
    ])
}

/// The letters `wanted` of a font from [`standard`].
fn standard_widths(font: &Val, wanted: Vec<char>) -> Letters {
    let mut dict = String::new();
    Val::dict([("Font", Val::dict([("S", font.clone())]))]).write(&mut dict);
    let Some(dict) = Dict::from_bytes(dict.as_bytes()) else {
        return Letters::new();
    };
    // (it refers to nothing of a file)
    let Ok(empty) = Pdf::new(EMPTY.to_vec()) else {
        return Letters::new();
    };
    letters(&empty, &Resources::new(dict), b"S", 1, wanted)
}

const EMPTY: &[u8] = b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] >>\nendobj\n\
trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n0\n%%EOF\n";

// ----- changes ------------------------------------------------------------------

/// Puts the program of page `index` together again, with `new` in place of
/// some of its operators.
fn put(
    u: &mut Update<'_>,
    index: usize,
    ops: &[Op],
    mut new: Vec<(usize, Vec<u8>)>,
) -> Result<(), String> {
    let page = &u.pdf.pages()[index];
    let d = page.page_stream().ok_or("the page cannot be read")?;
    new.sort_by_key(|n| n.0);
    let mut out = Vec::with_capacity(d.len() + 256);
    let mut from = 0;
    for (op, bytes) in new {
        let at = &ops[op].at;
        out.extend_from_slice(&d[from..at.start]);
        out.extend_from_slice(&bytes);
        from = at.end;
    }
    out.extend_from_slice(&d[from..]);
    let id = page.raw().obj_id().ok_or("the page cannot be changed")?;
    let content = u.add_bytes(Val::Dict(Vec::new()), &out);
    u.object(id)?.set("Contents", reference(content));
    Ok(())
}

/// Adds `fonts` to the resources of page `index`.
fn add_fonts(u: &mut Update<'_>, index: usize, fonts: Vec<(String, Val)>) -> Result<(), String> {
    if fonts.is_empty() {
        return Ok(());
    }
    let raw = u.pdf.pages()[index].raw().clone();
    let id = raw.obj_id().ok_or("the page cannot be changed")?;
    // its own, or those of the pages it is among
    let mut from = Some(raw.clone());
    let mut found = None;
    for depth in 0..32 {
        let Some(d) = from else {
            break;
        };
        if let Some(r) = d.get_raw::<Dict<'_>>("Resources") {
            found = Some(match r {
                MaybeRef::Ref(r) => reference(r.into()),
                MaybeRef::NotRef(r) => Val::from_dict(&r),
            });
            if depth > 0 {
                let val = found.clone().unwrap();
                u.object(id)?.set("Resources", val);
            }
            break;
        }
        from = d.get::<Dict<'_>>("Parent");
    }
    if found.is_none() {
        u.object(id)?.set("Resources", Val::Dict(Vec::new()));
    }
    let shared = found.as_ref().and_then(Val::target);
    let list = {
        let resources = match shared {
            Some(r) => u.object(r)?,
            None => u.object(id)?.get_mut("Resources").unwrap(),
        };
        if resources.get("Font").is_none() {
            resources.set("Font", Val::Dict(Vec::new()));
        }
        resources.get("Font").and_then(Val::target)
    };
    let list = match (list, shared) {
        (Some(list), _) => u.object(list)?,
        (None, Some(r)) => u.object(r)?.get_mut("Font").unwrap(),
        (None, None) => {
            let resources = u.object(id)?.get_mut("Resources").unwrap();
            resources.get_mut("Font").unwrap()
        }
    };
    for (name, val) in fonts {
        // (a name that is taken by an earlier change is the same font)
        list.set(&name, val);
    }
    Ok(())
}

/// A letter of an operator as it is written anew.
struct Put<'a> {
    font: Option<&'a str>,
    code: &'a [u8],
    width: f64,
    /// How far along the line.
    at: f64,
}

/// Writes an operator that shows text anew. `size`: how many times larger.
/// `end`: how far along the line the text goes on after it.
#[allow(clippy::too_many_arguments)]
fn show(
    d: &[u8],
    op: &Op,
    s: &Shown,
    letters: &[Put<'_>],
    start: f64,
    end: f64,
    size: f64,
    rise: f64,
    colour: Option<Rgb>,
) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut put = |s: &str| out.extend_from_slice(s.as_bytes());
    match &d[op.name.clone()] {
        b"'" => put("T* "),
        b"\"" => {
            let (w, l) = (num5(s.state.words), num5(s.state.letters));
            put(&format!("{w} Tw {l} Tc T* "));
        }
        _ => {}
    }
    let em = s.unit() * s.state.size;
    let own = super::write::name(s.state.font.as_deref().unwrap_or_default());
    let font = |name: &str, size: f64| format!("/{name} {} Tf ", num5(size));
    let large = s.state.size * size;
    if let Some(c) = colour {
        put(look::colour(c, "rg ").trim_end_matches('\n'));
    }
    if size != 1.0 {
        put(&font(&own, large));
    }
    if rise != 0.0 {
        put(&format!("{} Ts ", num5(s.state.rise + rise)));
    }
    let mut at = start;
    let mut now: Option<&str> = None;
    let mut text = false;
    put("[");
    for l in letters {
        if l.font != now {
            put(if text { ">] TJ " } else { "] TJ " });
            text = false;
            put(&font(l.font.unwrap_or(&own), large));
            put("[");
            now = l.font;
        }
        // (an empty code is a blank that the font does not have)
        if l.code.is_empty() {
            continue;
        }
        let gap = (at - l.at) / (em * size) * 1000.0;
        if gap.abs() >= 0.5 {
            if text {
                put(">");
                text = false;
            }
            put(&num(gap));
            at = l.at;
        }
        if !text {
            put("<");
            text = true;
        }
        for b in l.code {
            put(&format!("{b:02X}"));
        }
        at += s.advance(l.width, l.code, size) * em * size;
    }
    put(if text { ">] TJ" } else { "] TJ" });
    if size != 1.0 || now.is_some() {
        put(" ");
        put(font(&own, s.state.size).trim_end());
    }
    if rise != 0.0 {
        put(&format!(" {} Ts", num5(s.state.rise)));
    }
    let gap = (at - end) / em * 1000.0;
    if gap.abs() >= 0.01 {
        put(&format!(" [{}] TJ", num(gap)));
    }
    if colour.is_some() {
        for part in [&s.state.space, &s.state.colour] {
            if !part.is_empty() {
                out.push(b' ');
                out.extend_from_slice(part);
            }
        }
    }
    out.push(b'\n');
    out
}

/// A number with more places than coordinates need.
fn num5(v: f64) -> String {
    let s = format!("{v:.5}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}

/// Changes line `which` of page `index`, which reads `old`. Nothing left of
/// its text takes it away.
pub fn change(
    pdf: &Pdf,
    index: usize,
    which: usize,
    old: &str,
    new: &NewLine,
) -> Result<String, String> {
    let gone = || "the text is not there any more".to_string();
    let page = pdf.pages().get(index).ok_or_else(gone)?;
    let found = find(pdf, page).ok_or_else(gone)?;
    let line = found.lines.get(which).ok_or_else(gone)?;
    if found.text(line) != old {
        return Err(gone());
    }
    let d = page.page_stream().ok_or_else(gone)?;
    let mut u = Update::new(pdf)?;

    // what stays at its beginning and at its end
    let reads = |p: &Piece| found.glyph(*p).map_or(" ", |(_, g)| g.text.as_str());
    let typed: String = new
        .text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut middle = typed.as_str();
    let mut head = 0;
    while let Some(rest) = line.get(head).and_then(|p| middle.strip_prefix(reads(p))) {
        middle = rest;
        head += 1;
    }
    let mut tail = line.len();
    while tail > head {
        let Some(rest) = middle.strip_suffix(reads(&line[tail - 1])) else {
            break;
        };
        middle = rest;
        tail -= 1;
    }
    if middle.contains(UNKNOWN) {
        return Err("it has letters that the file does not name. Leave them as they are".into());
    }

    // places along the line, from its first letter
    let (first, g0) = line.iter().find_map(|p| found.glyph(*p)).unwrap();
    let dir = g0.along.normalized();
    let along = |p: Pos2| f64::from((p - g0.at).dot(dir));
    let starts = |i: usize| match line[i] {
        Piece::Letter(s, n) => along(found.shown[s].glyphs[n].at),
        Piece::Gap => {
            let (s, g) = found.glyph(line[i - 1]).unwrap();
            along(g.at) + s.advance(g.width, &g.code, 1.0) * f64::from(g.along.length())
        }
    };
    let ends = |i: usize| match found.glyph(line[i]) {
        Some((s, g)) => {
            along(g.at) + s.advance(g.width, &g.code, 1.0) * f64::from(g.along.length())
        }
        None => starts(i + 1),
    };
    let from = if head < line.len() {
        starts(head)
    } else {
        ends(line.len() - 1)
    };

    // the new letters go along with those they replace, or follow
    let near = |range: Range<usize>| -> Option<usize> {
        range.into_iter().find_map(|i| match line[i] {
            Piece::Letter(s, _) => Some(s),
            Piece::Gap => None,
        })
    };
    let host = near(head..tail)
        .or_else(|| (0..head).rev().find_map(|i| near(i..i + 1)))
        .or_else(|| near(tail..line.len()))
        .ok_or_else(gone)?;
    let like = &found.shown[host];
    let em = f64::from(like.glyphs[0].along.length());
    let mut fonts = Vec::new();
    let parts = match middle.is_empty() {
        true => Vec::new(),
        false => write_text(&mut u, page, like, middle, &mut fonts)?,
    };
    let mut at = from;
    let mut added: Vec<Put<'_>> = Vec::new();
    for p in &parts {
        for (code, width) in &p.codes {
            added.push(Put {
                font: p.font.as_deref(),
                code,
                width: *width,
                at,
            });
            at += like.advance(*width, code, 1.0) * em;
        }
    }
    // what follows moves along with the new end
    let shift = match tail < line.len() {
        true => at - starts(tail),
        false => 0.0,
    };

    // where to, in ems along and up
    let (x, y) = (g0.along, g0.up);
    let area = x.x * y.y - x.y * y.x;
    let right = f64::from((new.by.x * y.y - new.by.y * y.x) / area) * f64::from(x.length());
    let up = f64::from((x.x * new.by.y - x.y * new.by.x) / area);
    let size = match new.size {
        Some(s) => (f64::from(s) / f64::from(y.length())).clamp(0.02, 50.0),
        None => 1.0,
    };

    let mut used: Vec<usize> = Vec::new();
    for p in line {
        if let Piece::Letter(s, _) = p {
            if !used.contains(s) {
                used.push(*s);
            }
        }
    }
    let mut changed = Vec::new();
    for s in used {
        let shown = &found.shown[s];
        // the letters of the operator, in this line and in others
        let mut letters: Vec<Put<'_>> = Vec::new();
        let mut same = size == 1.0 && new.by == Vec2::ZERO && new.colour.is_none();
        let in_line = |n: usize| line.iter().position(|p| *p == Piece::Letter(s, n));
        let whole = (0..shown.glyphs.len()).all(|n| in_line(n).is_some());
        if !whole && !same {
            return Err("the line belongs together with others and can only be typed over".into());
        }
        let mut waits = s == host;
        for (n, g) in shown.glyphs.iter().enumerate() {
            let i = in_line(n);
            if waits && i.is_some_and(|i| i >= head) {
                letters.append(&mut added);
                waits = false;
            }
            let moved = match i {
                Some(i) if (head..tail).contains(&i) => {
                    same = false;
                    continue;
                }
                Some(i) if i >= tail => shift,
                _ => 0.0,
            };
            same &= moved.abs() < 1e-6;
            letters.push(Put {
                font: None,
                code: &g.code,
                width: g.width,
                at: along(g.at) + moved,
            });
            // after the last letter that stays before them
            let last_of_line = i.is_some_and(|i| i + 1 == line.len());
            if waits && last_of_line {
                letters.append(&mut added);
                waits = false;
            }
        }
        if waits {
            letters.append(&mut added);
        }
        if s == host && !middle.is_empty() {
            same = false;
        }
        if same {
            continue;
        }
        for l in &mut letters {
            l.at = l.at * size + right;
        }
        let em = f64::from(shown.glyphs[0].along.length());
        let last = shown.glyphs.last().unwrap();
        let start = along(shown.glyphs[0].at) - shown.lead * em;
        let end = along(last.at) + (shown.advance(last.width, &last.code, 1.0) + shown.trail) * em;
        let rise = up * f64::from(first.glyphs[0].up.length())
            / f64::from(shown.glyphs[0].up.length())
            * shown.state.size;
        let bytes = show(
            d,
            &found.ops[shown.op],
            shown,
            &letters,
            start,
            end,
            size,
            rise,
            new.colour,
        );
        changed.push((shown.op, bytes));
    }
    if changed.is_empty() {
        return Err("nothing is different".into());
    }
    add_fonts(&mut u, index, fonts)?;
    put(&mut u, index, &found.ops, changed)?;
    Ok(u.finish())
}

/// Moves the picture `which` of page `index`, which is at `old`, to `new`, or
/// takes it away.
pub fn picture(
    pdf: &Pdf,
    index: usize,
    which: usize,
    old: Rect,
    new: Option<Rect>,
) -> Result<String, String> {
    let gone = || "the picture is not there any more".to_string();
    let page = pdf.pages().get(index).ok_or_else(gone)?;
    let found = find(pdf, page).ok_or_else(gone)?;
    let t = super::content::geometry(page);
    let (op, ctm) = *found.pictures.get(which).ok_or_else(gone)?;
    let now = place(t * ctm);
    if (now.min - old.min).length() > 0.1 || (now.max - old.max).length() > 0.1 {
        return Err(gone());
    }
    let d = page.page_stream().ok_or_else(gone)?;
    let bytes = match new {
        None => Vec::new(),
        Some(to) => {
            if now.width() < 1e-3 || now.height() < 1e-3 || ctm.determinant().abs() < 1e-9 {
                return Err("it is too thin".into());
            }
            let f = f64::from;
            let (sx, sy) = (
                f(to.width().max(1.0)) / f(now.width()),
                f(to.height().max(1.0)) / f(now.height()),
            );
            let shown = Affine::new([
                sx,
                0.0,
                0.0,
                sy,
                f(to.min.x) - f(now.min.x) * sx,
                f(to.min.y) - f(now.min.y) * sy,
            ]);
            // the same, before the matrix there is
            let m = (t * ctm).inverse() * shown * (t * ctm);
            let m = m.as_coeffs().map(|v| format!("{v:.7}")).join(" ");
            let mut out = format!("q {m} cm ").into_bytes();
            out.extend_from_slice(&d[found.ops[op].at.clone()]);
            out.extend_from_slice(b" Q\n");
            out
        }
    };
    let mut u = Update::new(pdf)?;
    put(&mut u, index, &found.ops, vec![(op, bytes)])?;
    Ok(u.finish())
}
