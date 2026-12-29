//! Formatted documents on paper: Markdown as its preview shows it, Word
//! files, EPUB books, web pages, notebooks and tables. A document
//! (`nex_convert::Document`) is laid out on the pages that `print_pdf`
//! draws. The colours are those of paper, whatever theme the editor has.

use crate::print::{area, margins, Area, Goal, Line, Mark, Options, Page, Picture, Sheet, Text};
use crate::print::{ColourMode, Face};
use crate::print_pdf::Fonts;
use crate::print_setup::{Setup, TextFont};
use egui::Color32;
use nex_convert::{plain, Align, Block, Document, Inline, Item, Style, Table};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const TEXT: Color32 = Color32::from_rgb(0x1f, 0x23, 0x28);
const FAINT: Color32 = Color32::from_rgb(0x59, 0x63, 0x6e);
const LINK: Color32 = Color32::from_rgb(0x0b, 0x57, 0xc2);
const LINE: Color32 = Color32::from_rgb(0xd1, 0xd9, 0xe0);
const CODE: Color32 = Color32::from_rgb(0xf3, 0xf5, 0xf7);
const HEAD: Color32 = Color32::from_rgb(0xf0, 0xf2, 0xf5);
const MARKED: Color32 = Color32::from_rgb(0xff, 0xf3, 0xa3);

/// Points in a CSS pixel.
pub const PX: f32 = 0.75;
/// A page no one has: the height of what is laid out before it is placed.
const ENDLESS: f32 = 1e9;
/// Blocks in blocks, at most this deep: more is left out.
const DEEPEST: usize = 24;

/// A picture of the document, and its size in points.
#[derive(Clone)]
pub struct Shown {
    pub picture: Picture,
    pub size: (f32, f32),
}

/// What a document needs besides itself.
pub struct Assets<'a> {
    /// By their address in the document.
    pub pictures: &'a HashMap<String, Shown>,
    /// Code of a language in colours.
    pub code: &'a mut dyn FnMut(&str, &str) -> Vec<Line>,
    /// A Mermaid diagram.
    pub diagram: &'a dyn Fn(&str) -> Result<Shown, String>,
    /// A formula (LaTeX, on its own line, points to the em), and how far its
    /// baseline is from its top.
    pub math: &'a dyn Fn(&str, bool, f32) -> Option<(Shown, f32)>,
}

/// How a piece of text looks.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    bold: bool,
    italic: bool,
    mono: bool,
    strike: bool,
    under: bool,
    size: f32,
    /// Above the line (points).
    up: f32,
    colour: Color32,
    behind: Option<Color32>,
    link: Option<usize>,
}

struct Piece {
    text: String,
    look: Look,
    width: f32,
}

enum Atom {
    Word(Vec<Piece>),
    Space(Piece),
    Break,
    Shown {
        shown: Shown,
        up: f32,
        link: Option<usize>,
    },
    /// The place a link leads to.
    Place(String),
}

impl Atom {
    fn width(&self) -> f32 {
        match self {
            Atom::Word(p) => p.iter().map(|p| p.width).sum(),
            Atom::Space(p) => p.width,
            Atom::Shown { shown, .. } => shown.size.0,
            Atom::Break | Atom::Place(_) => 0.0,
        }
    }
}

/// Where something begins that gets a background.
#[derive(Clone, Copy)]
struct From {
    page: usize,
    y: f32,
    fills: usize,
}

struct Flow<'a, 'b> {
    fonts: &'a mut Fonts,
    options: &'a Options,
    setup: &'a Setup,
    assets: &'a mut Assets<'b>,
    pages: Vec<Page>,
    place: Area,
    y: f32,
    /// Space that is due before the next thing on the page.
    gap: f32,
    /// The size of plain text in points.
    base: f32,
    /// The highest a picture may be.
    tallest: f32,
    goals: Vec<Goal>,
    notes: Vec<String>,
    depth: usize,
    colour: Color32,
    /// Text of the document that is bold, as in the head of a table.
    bold: bool,
}

/// Characters that a line may be broken before and after.
fn alone(c: char) -> bool {
    matches!(c as u32,
        0x2e80..=0x9fff | 0xa000..=0xa4cf | 0xac00..=0xd7af | 0xf900..=0xfaff | 0x20000..=0x3ffff)
}

/// Punctuation that does not begin a line.
fn follows(c: char) -> bool {
    "、。，．：；？！）】」』》〉〕…ー".contains(c)
}

/// Lays `doc` out on pages of `sheet`.
pub fn layout(
    doc: &Document,
    assets: &mut Assets,
    options: &Options,
    setup: &Setup,
    sheet: &Sheet,
    fonts: &mut Fonts,
) -> Vec<Page> {
    let place = area(options, sheet, fonts);
    let mut doc = doc.clone();
    doc.name_headings();
    let base = 10.5 * setup.scale as f32 / 100.0;
    let mut flow = Flow {
        fonts,
        options,
        setup,
        assets,
        pages: vec![Page::default()],
        place,
        y: place.top,
        gap: 0.0,
        base,
        tallest: place.bottom - place.top,
        goals: Vec::new(),
        notes: Vec::new(),
        depth: 0,
        colour: TEXT,
        bold: false,
    };
    let width = place.right - place.left;
    if doc.shows_title() {
        let title = doc.meta.title.clone().unwrap_or_default();
        flow.heading(1, "", &[Inline::Text(title)], place.left, width);
        if !doc.meta.authors.is_empty() {
            let by = Inline::Text(doc.meta.authors.join(", "));
            flow.colour = FAINT;
            flow.para(&[by], place.left, width, Align::None);
            flow.colour = TEXT;
        }
    }
    flow.blocks(&doc.blocks, place.left, width);
    flow.footnotes(&doc.notes, place.left, width);
    let mut pages = std::mem::take(&mut flow.pages);
    if setup.contents {
        // (as many pages as with any other numbers)
        let first = flow.contents(&pages, 0).len();
        let mut all = flow.contents(&pages, first);
        all.append(&mut pages);
        pages = all;
    }
    for (i, p) in pages.iter_mut().enumerate() {
        p.number = i + 1;
    }
    margins(&mut pages, options, &place, fonts);
    pages
}

impl Flow<'_, '_> {
    // ----- the page -----------------------------------------------------------

    fn page(&mut self) -> &mut Page {
        self.pages.last_mut().expect("there is a first one")
    }

    fn turn(&mut self) {
        self.pages.push(Page::default());
        self.y = self.place.top;
        self.gap = 0.0;
    }

    /// Makes place for something `height` high: with what is due before it,
    /// or on the next page.
    fn room(&mut self, height: f32) {
        let top = self.y <= self.place.top + 0.01;
        if !top && self.y + self.gap + height > self.place.bottom + 0.01 {
            self.turn();
        } else if !top {
            self.y += self.gap;
        }
        self.gap = 0.0;
    }

    fn due(&mut self, gap: f32) {
        self.gap = self.gap.max(gap);
    }

    fn here(&mut self) -> From {
        From {
            page: self.pages.len() - 1,
            y: self.y,
            fills: self.page().fills.len(),
        }
    }

    /// Fills what is between `from` and here, under what is there.
    fn behind(&mut self, from: From, x: f32, width: f32, colour: Color32) {
        let colour = self.fill(colour);
        let (top, bottom, y) = (self.place.top, self.place.bottom, self.y);
        let last = self.pages.len() - 1;
        for i in from.page..=last {
            let begin = if i == from.page { from.y } else { top };
            let end = if i == last { y } else { bottom };
            let at = if i == from.page { from.fills } else { 0 };
            if end > begin {
                self.pages[i]
                    .fills
                    .insert(at, (x, begin, width, end - begin, colour));
            }
        }
    }

    fn ink(&self, c: Color32) -> Color32 {
        match self.options.colours {
            ColourMode::BlackOnWhite => Color32::BLACK,
            _ => self.options.tone(c),
        }
    }

    fn fill(&self, c: Color32) -> Color32 {
        match self.options.colours {
            ColourMode::BlackOnWhite => crate::print::grey(c),
            _ => self.options.tone(c),
        }
    }

    // ----- text ---------------------------------------------------------------

    fn look(&self) -> Look {
        Look {
            bold: self.bold,
            italic: false,
            mono: false,
            strike: false,
            under: false,
            size: self.base,
            up: 0.0,
            colour: self.colour,
            behind: None,
            link: None,
        }
    }

    fn face(&self, l: &Look) -> Face {
        let (bold, italic) = (l.bold, l.italic);
        if l.mono || self.setup.text_font == TextFont::Editor {
            Face::Body { bold, italic }
        } else {
            Face::Prose { bold, italic }
        }
    }

    fn piece(&mut self, text: String, look: Look) -> Piece {
        let face = self.face(&look);
        let width = self.fonts.width_at(face, &text, look.size);
        Piece { text, look, width }
    }

    /// Adds `text` to `out`, in words.
    fn words(&mut self, text: &str, look: Look, out: &mut Vec<Atom>) {
        let mut word = String::new();
        let mut open = matches!(out.last(), Some(Atom::Word(w)) if w
            .last()
            .and_then(|p| p.text.chars().last())
            .is_some_and(|c| !alone(c)));
        let end = |flow: &mut Self, word: &mut String, open: &mut bool, out: &mut Vec<Atom>| {
            if word.is_empty() {
                return;
            }
            let piece = flow.piece(std::mem::take(word), look);
            match out.last_mut() {
                Some(Atom::Word(w)) if *open => w.push(piece),
                _ => out.push(Atom::Word(vec![piece])),
            }
            *open = true;
        };
        for c in text.chars() {
            if c == '\u{a0}' {
                word.push(c);
            } else if c.is_whitespace() {
                end(self, &mut word, &mut open, out);
                if look.mono || !matches!(out.last(), Some(Atom::Space(_)) | None) {
                    let space = self.piece(" ".into(), look);
                    out.push(Atom::Space(space));
                }
                open = false;
            } else if alone(c) && !follows(c) {
                end(self, &mut word, &mut open, out);
                open = false;
                word.push(c);
            } else {
                if word.chars().last().is_some_and(alone) && !follows(c) {
                    end(self, &mut word, &mut open, out);
                    open = false;
                }
                word.push(c);
            }
        }
        end(self, &mut word, &mut open, out);
    }

    fn goal(&mut self, url: &str) -> usize {
        let goal = match url.strip_prefix('#') {
            Some(name) => Goal::Place(name.to_string()),
            None => Goal::Web(url.to_string()),
        };
        self.goals.push(goal);
        self.goals.len() - 1
    }

    fn atoms(&mut self, v: &[Inline], look: Look, width: f32, out: &mut Vec<Atom>) {
        self.depth += 1;
        let deep = self.depth > 4 * DEEPEST;
        for i in v.iter().filter(|_| !deep) {
            match i {
                Inline::Text(t) => self.words(t, look, out),
                Inline::Code(t) => {
                    let look = Look {
                        mono: true,
                        size: look.size * 0.9,
                        behind: Some(CODE),
                        ..look
                    };
                    self.words(t, look, out);
                }
                Inline::Style(style, v) => {
                    let mut l = look;
                    match style {
                        Style::Strong => l.bold = true,
                        Style::Emph => l.italic = true,
                        Style::Strike => l.strike = true,
                        Style::Under => l.under = true,
                        Style::Sup => {
                            l.up += look.size * 0.35;
                            l.size *= 0.7;
                        }
                        Style::Sub => {
                            l.up -= look.size * 0.15;
                            l.size *= 0.7;
                        }
                        Style::Mark => l.behind = Some(MARKED),
                        Style::Kbd => {
                            l.mono = true;
                            l.size *= 0.85;
                            l.behind = Some(LINE);
                        }
                        Style::Tag => {
                            l.colour = LINK;
                            l.behind = Some(CODE);
                        }
                    }
                    self.atoms(v, l, width, out);
                }
                Inline::Link { url, text, .. } => {
                    let link = Some(self.goal(url));
                    let l = Look {
                        colour: LINK,
                        under: true,
                        link,
                        ..look
                    };
                    self.atoms(text, l, width, out);
                    let known = plain(text);
                    let web = url.contains("://") && known.trim() != url.trim();
                    if self.setup.addresses && web {
                        let l = Look {
                            colour: FAINT,
                            size: look.size * 0.85,
                            link,
                            ..look
                        };
                        self.words(&format!(" ({url})"), l, out);
                    }
                }
                Inline::Image(image) => {
                    let known = self.assets.pictures.get(&image.src).cloned();
                    let shown = known.filter(|_| self.setup.pictures);
                    let Some(mut shown) = shown else {
                        let alt = image.alt.trim();
                        let name = if alt.is_empty() { "picture" } else { alt };
                        let l = Look {
                            colour: FAINT,
                            italic: true,
                            ..look
                        };
                        self.words(&format!("[{name}]"), l, out);
                        continue;
                    };
                    let (w, h) = shown.size;
                    let asked = image.width.map_or(1.0, |v| v * PX / w.max(0.01));
                    let scale = asked * self.setup.scale as f32 / 100.0;
                    // (room for the text of its line is left)
                    let most = (self.tallest - look.size * 1.6).max(10.0);
                    let scale = scale.min(width / w.max(0.01)).min(most / h.max(0.01));
                    shown.size = (w * scale, h * scale);
                    out.push(Atom::Shown {
                        up: shown.size.1,
                        shown,
                        link: look.link,
                    });
                }
                Inline::Math { tex, display } => {
                    match (self.assets.math)(tex, *display, look.size * 1.15) {
                        Some((mut shown, mut up)) => {
                            let fit = (width / shown.size.0.max(0.01)).min(1.0);
                            shown.size = (shown.size.0 * fit, shown.size.1 * fit);
                            up *= fit;
                            out.push(Atom::Shown {
                                shown,
                                up,
                                link: look.link,
                            });
                        }
                        None => self.words(tex, Look { mono: true, ..look }, out),
                    }
                }
                Inline::Break => out.push(Atom::Break),
                Inline::Note(name) => {
                    let known = self.notes.iter().position(|n| n == name);
                    let n = known.unwrap_or_else(|| {
                        self.notes.push(name.clone());
                        self.notes.len() - 1
                    });
                    self.goals.push(Goal::Place(format!("note:{name}")));
                    let l = Look {
                        colour: LINK,
                        up: look.up + look.size * 0.35,
                        size: look.size * 0.7,
                        link: Some(self.goals.len() - 1),
                        ..look
                    };
                    self.words(&(n + 1).to_string(), l, out);
                }
                Inline::Anchor(name) => out.push(Atom::Place(name.clone())),
            }
        }
        self.depth -= 1;
    }

    /// Cuts the words that are wider than a line.
    fn cut_long(&mut self, atoms: Vec<Atom>, width: f32) -> Vec<Atom> {
        let mut out = Vec::with_capacity(atoms.len());
        for a in atoms {
            let long = a.width() > width;
            match a {
                Atom::Word(pieces) if long => {
                    let mut line: Vec<Piece> = Vec::new();
                    let mut used = 0.0;
                    for p in pieces {
                        let face = self.face(&p.look);
                        let mut text = String::new();
                        let mut wide = 0.0;
                        for c in p.text.chars() {
                            let one = c.encode_utf8(&mut [0; 4]).to_string();
                            let w = self.fonts.width_at(face, &one, p.look.size);
                            if used + w > width && used > 0.0 {
                                let text = std::mem::take(&mut text);
                                line.push(Piece {
                                    text,
                                    look: p.look,
                                    width: std::mem::take(&mut wide),
                                });
                                out.push(Atom::Word(std::mem::take(&mut line)));
                                used = 0.0;
                            }
                            text.push(c);
                            wide += w;
                            used += w;
                        }
                        line.push(Piece {
                            text,
                            look: p.look,
                            width: wide,
                        });
                    }
                    out.push(Atom::Word(line));
                }
                a => out.push(a),
            }
        }
        out
    }

    /// Writes `atoms` between `x` and `x + width`, broken into lines.
    fn write(&mut self, atoms: Vec<Atom>, x: f32, width: f32, align: Align, size: f32) {
        let atoms = self.cut_long(atoms, width + 0.01);
        let mut start = 0;
        while start < atoms.len() {
            let mut end = start;
            let mut used = 0.0;
            let mut broken = false;
            while end < atoms.len() {
                if matches!(atoms[end], Atom::Break) {
                    broken = true;
                    break;
                }
                let w = atoms[end].width();
                let space = matches!(atoms[end], Atom::Space(_));
                if !space && used + w > width + 0.01 && used > 0.0 {
                    break;
                }
                used += w;
                end += 1;
            }
            self.line(&atoms[start..end], x, width, align, size);
            start = end + usize::from(broken);
            while !broken && matches!(atoms.get(start), Some(Atom::Space(_))) {
                start += 1;
            }
        }
    }

    fn line(&mut self, atoms: &[Atom], x: f32, width: f32, align: Align, size: f32) {
        let trailing = |a: &&Atom| matches!(a, Atom::Space(_));
        let used: f32 = atoms
            .iter()
            .rev()
            .skip_while(trailing)
            .map(Atom::width)
            .sum();
        let (mut up, mut down) = (size * 1.08, size * 0.42);
        for a in atoms {
            if let Atom::Shown { shown, up: u, .. } = a {
                up = up.max(*u + size * 0.15);
                down = down.max(shown.size.1 - u + size * 0.15);
            }
        }
        self.room(up + down);
        let base = self.y + up;
        let mut at = x + match align {
            Align::Center => (width - used).max(0.0) / 2.0,
            Align::Right => (width - used).max(0.0),
            _ => 0.0,
        };
        for a in atoms {
            match a {
                Atom::Word(pieces) => {
                    for p in pieces {
                        self.put(p, &mut at, base);
                    }
                }
                Atom::Space(p) => self.put(p, &mut at, base),
                Atom::Shown { shown, up, link } => {
                    let (w, h) = shown.size;
                    let top = base - up;
                    self.page()
                        .pictures
                        .push((at, top, w, h, shown.picture.clone()));
                    self.link(*link, (at, top, w, h));
                    at += w;
                }
                Atom::Place(name) => {
                    let top = self.y;
                    self.page().places.push((name.clone(), top));
                }
                Atom::Break => {}
            }
        }
        self.y += up + down;
    }

    fn link(&mut self, link: Option<usize>, (x, y, w, h): (f32, f32, f32, f32)) {
        if let Some(goal) = link.and_then(|l| self.goals.get(l)).cloned() {
            self.page().links.push((x, y, w, h, goal));
        }
    }

    fn put(&mut self, p: &Piece, at: &mut f32, base: f32) {
        let l = &p.look;
        let (x, y) = (*at, base - l.up);
        *at += p.width;
        if let Some(c) = l.behind {
            let c = self.fill(c);
            let box_ = (x, y - l.size * 0.95, p.width, l.size * 1.25, c);
            self.page().fills.push(box_);
        }
        self.link(l.link, (x, y - l.size, p.width, l.size * 1.3));
        if p.text.trim().is_empty() && !l.under && !l.strike {
            return;
        }
        let text = Text {
            x,
            y,
            text: p.text.clone(),
            colour: self.ink(l.colour),
            face: self.face(l),
            underline: l.under,
            strike: l.strike,
            size: Some(l.size),
        };
        self.page().texts.push(text);
    }

    // ----- blocks -------------------------------------------------------------

    fn para(&mut self, v: &[Inline], x: f32, width: f32, align: Align) {
        let mut atoms = Vec::new();
        let look = self.look();
        self.atoms(v, look, width, &mut atoms);
        if atoms.is_empty() {
            return;
        }
        // a space between two highlighted words is highlighted too
        // (`==a **b**==`)
        let marked = |p: Option<&Piece>| p.is_some_and(|p| p.look.behind == Some(MARKED));
        for i in 1..atoms.len().saturating_sub(1) {
            let within = match (&atoms[i - 1], &atoms[i + 1]) {
                (Atom::Word(a), Atom::Word(b)) => marked(a.last()) && marked(b.first()),
                _ => false,
            };
            if let (true, Atom::Space(p)) = (within, &mut atoms[i]) {
                p.look.behind = Some(MARKED);
            }
        }
        self.write(atoms, x, width, align, self.base);
    }

    fn heading(&mut self, level: u8, id: &str, text: &[Inline], x: f32, width: f32) {
        let level = level.clamp(1, 6);
        let size = self.base * [1.9, 1.5, 1.25, 1.1, 1.0, 0.92][usize::from(level) - 1];
        if level == 1 && self.setup.break_at_headings && self.y > self.place.top + 0.01 {
            self.turn();
        }
        self.due(self.base * if level < 3 { 1.7 } else { 1.3 });
        // not the last thing on a page
        self.room(size * 1.5 + self.base * 3.6);
        let (page, top) = (self.pages.len() - 1, self.y);
        let look = Look {
            bold: true,
            size,
            colour: if level == 6 { FAINT } else { TEXT },
            ..self.look()
        };
        let mut atoms = Vec::new();
        self.atoms(text, look, width, &mut atoms);
        self.write(atoms, x, width, Align::None, size);
        let (y, c) = (self.y + self.base * 0.2, self.fill(LINE));
        self.page().fills.push((x, y, width, 0.75, c));
        self.y = y + 0.75;
        if !id.is_empty() {
            self.pages[page].places.push((id.to_string(), top));
        }
        let text = plain(text).trim().to_string();
        if !text.is_empty() {
            let mark = Mark {
                level,
                text,
                y: top,
            };
            self.pages[page].marks.push(mark);
        }
        self.due(self.base * 0.7);
    }

    fn blocks(&mut self, blocks: &[Block], x: f32, width: f32) {
        self.blocks_in(blocks, x, width, Align::None);
    }

    fn blocks_in(&mut self, blocks: &[Block], x: f32, width: f32, align: Align) {
        if self.depth >= DEEPEST {
            return;
        }
        self.depth += 1;
        let width = width.max(self.base * 2.0);
        for b in blocks {
            self.block(b, x, width, align);
        }
        self.depth -= 1;
    }

    fn block(&mut self, b: &Block, x: f32, width: f32, align: Align) {
        let em = self.base;
        match b {
            Block::Heading { level, id, text } => self.heading(*level, id, text, x, width),
            Block::Para(v) => {
                self.para(v, x, width, align);
                self.due(em * 0.75);
            }
            Block::Code { lang, text } => self.code(lang, text, x, width),
            Block::Quote { alert, blocks } => self.quote(alert.as_deref(), blocks, x, width),
            Block::List {
                start,
                tight,
                items,
            } => self.list(*start, *tight, items, x, width),
            Block::Table(t) => self.table(t, x, width),
            Block::Math(tex) => {
                let made = (self.assets.math)(tex, true, em * 1.2);
                let atom = match made {
                    Some((mut shown, up)) => {
                        let fit = (width / shown.size.0.max(0.01))
                            .min((self.tallest - em * 2.0) / shown.size.1.max(0.01))
                            .min(1.0);
                        shown.size = (shown.size.0 * fit, shown.size.1 * fit);
                        Atom::Shown {
                            shown,
                            up: up * fit,
                            link: None,
                        }
                    }
                    None => return self.code("latex", tex, x, width),
                };
                self.write(vec![atom], x, width, Align::Center, em);
                self.due(em * 0.75);
            }
            Block::Diagram(source) => match (self.assets.diagram)(source) {
                Ok(mut shown) => {
                    let (w, h) = shown.size;
                    let fit = (width / w.max(0.01))
                        .min((self.tallest - em * 2.0) / h.max(0.01))
                        .min(self.setup.scale as f32 / 100.0);
                    shown.size = (w * fit, h * fit);
                    let up = shown.size.1;
                    let atom = Atom::Shown {
                        shown,
                        up,
                        link: None,
                    };
                    self.write(vec![atom], x, width, Align::Center, em);
                    self.due(em * 0.75);
                }
                Err(_) => self.code("", source, x, width),
            },
            Block::Rule => {
                self.due(em * 1.2);
                self.room(2.0);
                let (y, c) = (self.y, self.fill(LINE));
                self.page().fills.push((x, y, width, 1.5, c));
                self.y += 1.5;
                self.due(em * 1.2);
            }
            Block::Defs(defs) => {
                for (term, texts) in defs {
                    let old = std::mem::replace(&mut self.bold, true);
                    self.para(term, x, width, Align::None);
                    self.bold = old;
                    self.due(em * 0.2);
                    for t in texts {
                        self.blocks(t, x + em * 2.0, width - em * 2.0);
                    }
                    self.due(em * 0.75);
                }
            }
            Block::Center(blocks) => self.blocks_in(blocks, x, width, Align::Center),
        }
    }

    /// A quote, or a callout: in its colour, with its sign and title, as
    /// Live Markdown Editing shows it.
    fn quote(&mut self, alert: Option<&str>, blocks: &[Block], x: f32, width: f32) {
        use crate::live_blocks::Callout;
        let em = self.base;
        let (callout, rest, blocks) = match (alert, blocks) {
            (Some(name), _) => {
                let title = vec![Inline::Text(crate::md_rich::titled(name))];
                (Some((Callout::of(name), title)), None, blocks)
            }
            (None, [Block::Para(first), more @ ..]) => match crate::md_rich::callout(first) {
                Some((what, title, rest)) => {
                    let rest = (!rest.is_empty()).then_some(Block::Para(rest));
                    (Some((what, title)), rest, more)
                }
                None => (None, None, blocks),
            },
            _ => (None, None, blocks),
        };
        let paper = Color32::WHITE;
        let colour = callout
            .as_ref()
            .map(|c| crate::live_markdown::callout_colour(c.0, paper));
        let within = (
            x + em * 1.2,
            width - em * if colour.is_some() { 2.0 } else { 1.2 },
        );
        self.room(em * if colour.is_some() { 4.0 } else { 1.5 });
        let from = self.here();
        let old = self.colour;
        if let (Some((what, mut title)), Some(colour)) = (callout, colour) {
            self.y += em * 0.5;
            let sign = crate::live_markdown::icon_of(what);
            title.insert(0, Inline::Text(format!("{sign}\u{a0} ")));
            self.colour = colour;
            let bold = Inline::Style(Style::Strong, title);
            self.para(&[bold], within.0, within.1, Align::None);
            self.due(em * 0.3);
            self.colour = old;
        } else {
            self.colour = FAINT;
        }
        if let Some(rest) = &rest {
            self.blocks(std::slice::from_ref(rest), within.0, within.1);
        }
        self.blocks(blocks, within.0, within.1);
        self.colour = old;
        self.gap = 0.0;
        if let Some(colour) = colour {
            self.y = (self.y + em * 0.5).min(self.place.bottom.max(self.y));
            self.behind(from, x, em * 0.25, colour);
            // (under the bar)
            let band = crate::live_markdown::mix(paper, colour, 0.09);
            self.behind(from, x, width, band);
        } else {
            self.behind(from, x, em * 0.25, LINE);
        }
        self.due(em * 0.75);
    }

    fn list(&mut self, start: Option<u64>, tight: bool, items: &[Item], x: f32, width: f32) {
        let em = self.base;
        let look = self.look();
        let last = start.map(|s| s.saturating_add(items.len() as u64));
        let digits = last.map_or(1, |n| n.to_string().len());
        let indent = em * (1.3 + 0.55 * digits as f32);
        for (i, item) in items.iter().enumerate() {
            let after = em * if tight { 0.25 } else { 0.7 };
            self.room(em * 1.5);
            let (page, y) = (self.pages.len() - 1, self.y);
            let before = self.pages[page].texts.len();
            self.blocks(&item.blocks, x + indent, width - indent);
            // the marker is on the line of the first text
            let first = self.pages[page].texts.get(before).map(|t| t.y);
            let base = first.filter(|f| *f < y + em * 3.0).unwrap_or(y + em * 1.08);
            if let Some(done) = item.task {
                let side = em * 0.85;
                let (left, top) = (x + indent - side - em * 0.45, base - side * 0.9);
                let (edge, inside) = if done {
                    (self.fill(LINK), self.fill(LINK))
                } else {
                    (self.fill(FAINT), Color32::WHITE)
                };
                let fills = &mut self.pages[page].fills;
                fills.push((left, top, side, side, edge));
                let thin = em * 0.07;
                let within = side - 2.0 * thin;
                fills.push((left + thin, top + thin, within, within, inside));
                if done {
                    let mut p = self.piece("✓".into(), Look { bold: true, ..look });
                    p.look.colour = Color32::WHITE;
                    let text = Text {
                        x: left + (side - p.width) / 2.0,
                        y: base - em * 0.02,
                        text: p.text,
                        colour: Color32::WHITE,
                        face: self.face(&look),
                        underline: false,
                        strike: false,
                        size: Some(em),
                    };
                    self.pages[page].texts.push(text);
                }
            } else {
                let marker = match start {
                    Some(s) => format!("{}.", s.saturating_add(i as u64)),
                    None => ["•", "◦", "▪"][(self.depth / 2) % 3].to_string(),
                };
                let p = self.piece(marker, look);
                let text = Text {
                    x: x + indent - em * 0.45 - p.width,
                    y: base,
                    text: p.text,
                    colour: self.ink(look.colour),
                    face: self.face(&look),
                    underline: false,
                    strike: false,
                    size: Some(em),
                };
                self.pages[page].texts.push(text);
            }
            if self.pages.len() - 1 == page && self.y <= y {
                // an item with nothing in it
                self.y = y + em * 1.5;
            }
            self.gap = after;
        }
        self.due(em * 0.75);
    }

    fn code(&mut self, lang: &str, text: &str, x: f32, width: f32) {
        let em = self.base;
        let size = em * 0.87;
        let lines = (self.assets.code)(lang, text.trim_end_matches('\n'));
        let (pad, step) = (em * 0.8, size * 1.45);
        self.room((step * lines.len().min(3) as f32) + pad * 2.0);
        let from = self.here();
        self.y += pad;
        let face = |bold, italic| Face::Body { bold, italic };
        let one = self.fonts.width_at(face(false, false), "0", size).max(0.1);
        let columns = (((width - 2.0 * pad) / one).floor() as usize).max(4);
        for line in &lines {
            // (row, column) of each run, a wide line going on below
            let mut at = x + pad;
            let mut column = 0;
            self.room(step);
            for run in &line.runs {
                let mut text = String::new();
                let mut wide = 0.0;
                let f = face(run.bold, run.italic);
                let begin = |flow: &mut Self, text: &mut String, wide: &mut f32, at: &mut f32| {
                    if !text.trim().is_empty() {
                        let put = Text {
                            x: *at,
                            y: flow.y + size * 1.05,
                            text: text.clone(),
                            colour: flow.ink(crate::print::readable(run.colour)),
                            face: f,
                            underline: run.underline,
                            strike: false,
                            size: Some(size),
                        };
                        flow.page().texts.push(put);
                    }
                    *at += *wide;
                    *wide = 0.0;
                    text.clear();
                };
                for c in run.text.chars().filter(|c| !matches!(c, '\r' | '\n')) {
                    let (c, times) = match c {
                        '\t' => (' ', 4 - column % 4),
                        c => (c, 1),
                    };
                    for _ in 0..times {
                        let w = self.fonts.width_at(f, c.encode_utf8(&mut [0; 4]), size);
                        let end = x + width - pad;
                        if column >= columns || at + wide + w > end + 0.1 {
                            begin(self, &mut text, &mut wide, &mut at);
                            self.y += step;
                            self.room(step);
                            at = x + pad;
                            column = 0;
                        }
                        text.push(c);
                        wide += w;
                        column += 1;
                    }
                }
                begin(self, &mut text, &mut wide, &mut at);
            }
            self.y += step;
        }
        self.y = (self.y + pad).min(self.place.bottom.max(self.y));
        self.behind(from, x, width, CODE);
        self.due(em * 0.9);
    }

    // ----- tables -------------------------------------------------------------

    /// Lays out what `write` writes in `width`, on a page as long as it takes.
    fn aside(&mut self, width: f32, write: impl FnOnce(&mut Self)) -> (Page, f32) {
        let place = Area {
            left: 0.0,
            top: 0.0,
            right: width,
            bottom: ENDLESS,
        };
        let pages = std::mem::replace(&mut self.pages, vec![Page::default()]);
        let place = std::mem::replace(&mut self.place, place);
        let (y, gap) = (self.y, self.gap);
        (self.y, self.gap) = (0.0, 0.0);
        write(self);
        let height = self.y;
        (self.y, self.gap, self.place) = (y, gap, place);
        let mut made = std::mem::replace(&mut self.pages, pages);
        (made.swap_remove(0), height)
    }

    /// Puts what [`Flow::aside`] made on the page.
    fn place_at(&mut self, part: Page, dx: f32, dy: f32) {
        let page = self.page();
        page.fills.extend(
            part.fills
                .into_iter()
                .map(|(x, y, w, h, c)| (x + dx, y + dy, w, h, c)),
        );
        page.texts.extend(part.texts.into_iter().map(|mut t| {
            t.x += dx;
            t.y += dy;
            t
        }));
        let pictures = part.pictures.into_iter();
        page.pictures
            .extend(pictures.map(|(x, y, w, h, p)| (x + dx, y + dy, w, h, p)));
        let links = part.links.into_iter();
        page.links
            .extend(links.map(|(x, y, w, h, g)| (x + dx, y + dy, w, h, g)));
        page.marks.extend(part.marks.into_iter().map(|mut m| {
            m.y += dy;
            m
        }));
        page.places
            .extend(part.places.into_iter().map(|(n, y)| (n, y + dy)));
    }

    /// The least and the natural width of a cell.
    fn cell_width(&mut self, cell: &[Block]) -> (f32, f32) {
        let em = self.base;
        let (mut least, mut most) = (em, em);
        for b in cell {
            match b {
                Block::Para(v) | Block::Heading { text: v, .. } => {
                    let mut atoms = Vec::new();
                    let look = self.look();
                    let goals = self.goals.len();
                    self.atoms(v, look, 1e6, &mut atoms);
                    self.goals.truncate(goals);
                    let mut line = 0.0;
                    for a in &atoms {
                        let w = a.width();
                        line = if matches!(a, Atom::Break) {
                            0.0
                        } else {
                            line + w
                        };
                        most = most.max(line);
                        least = least.max(match a {
                            Atom::Shown { .. } => w.min(em * 4.0),
                            _ => w,
                        });
                    }
                }
                _ => {
                    least = least.max(em * 6.0);
                    most = most.max(em * 24.0);
                }
            }
        }
        (least, most)
    }

    fn table(&mut self, t: &Table, x: f32, width: f32) {
        let columns = t.columns();
        if columns == 0 {
            return;
        }
        let base = self.base;
        let mut widths = Vec::new();
        // smaller letters, as long as words have to be broken otherwise
        loop {
            let pad = self.base * 0.55;
            let mut least = vec![0.0f32; columns];
            let mut most = vec![0.0f32; columns];
            // (the widest cells of a long table are among its first ones, or
            // are broken)
            let rows = [&t.head].into_iter().chain(t.rows.iter().take(2000));
            for (r, row) in rows.enumerate() {
                self.bold = r == 0;
                for (c, cell) in row.iter().enumerate() {
                    let (a, b) = self.cell_width(cell);
                    least[c] = least[c].max(a + 2.0 * pad);
                    most[c] = most[c].max(b + 2.0 * pad);
                }
            }
            self.bold = false;
            let (sum_least, sum_most): (f32, f32) = (least.iter().sum(), most.iter().sum());
            if sum_least > width && self.base > base * 0.55 && self.base > 5.0 {
                self.base *= 0.9;
                continue;
            }
            widths.extend(if sum_most <= width {
                most
            } else if sum_least >= width {
                least.iter().map(|w| w * width / sum_least).collect()
            } else {
                let share = (width - sum_least) / (sum_most - sum_least);
                let both = least.iter().zip(&most);
                both.map(|(a, b)| a + (b - a) * share).collect::<Vec<_>>()
            });
            break;
        }
        self.room(self.base * 4.0);
        self.row(&t.head, &t.align, &widths, x, true);
        for row in &t.rows {
            let turned = self.pages.len();
            let made = self.cells(row, &t.align, &widths, false);
            let height = made.1;
            if self.y + height > self.place.bottom && self.y > self.place.top {
                self.turn();
                if !t.head.is_empty() {
                    self.row(&t.head, &t.align, &widths, x, true);
                }
            }
            debug_assert!(self.pages.len() >= turned);
            self.put_row(made, &widths, x, false);
        }
        self.base = base;
        self.due(self.base * 0.9);
    }

    fn row(&mut self, row: &[Vec<Block>], align: &[Align], widths: &[f32], x: f32, head: bool) {
        if row.is_empty() {
            return;
        }
        let made = self.cells(row, align, widths, head);
        self.put_row(made, widths, x, head);
    }

    /// The cells of a row, and how high it is.
    fn cells(
        &mut self,
        row: &[Vec<Block>],
        align: &[Align],
        widths: &[f32],
        head: bool,
    ) -> (Vec<Page>, f32) {
        let (across, down) = (self.base * 0.55, self.base * 0.3);
        let old = self.bold;
        self.bold |= head;
        let mut height = self.base * 1.5;
        let made = widths
            .iter()
            .enumerate()
            .map(|(c, w)| {
                let Some(cell) = row.get(c) else {
                    return Page::default();
                };
                let align = align.get(c).copied().unwrap_or_default();
                let inside = w - 2.0 * across;
                let (page, h) = self.aside(inside, |f| f.blocks_in(cell, 0.0, inside, align));
                height = height.max(h);
                page
            })
            .collect();
        self.bold = old;
        (made, height + 2.0 * down)
    }

    fn put_row(&mut self, made: (Vec<Page>, f32), widths: &[f32], x: f32, head: bool) {
        let (mut cells, mut height) = made;
        let (across, down) = (self.base * 0.55, self.base * 0.3);
        let whole = self.place.bottom - self.place.top;
        // a row higher than a page goes on on the next
        while height > whole && self.y <= self.place.top + 0.01 {
            let cut = cut(&cells, whole - 2.0 * down);
            let rest: Vec<Page> = cells.iter_mut().map(|c| split(c, cut)).collect();
            self.boxes(cells, widths, x, cut + 2.0 * down, head);
            self.turn();
            cells = rest;
            height -= cut;
        }
        if self.y + height > self.place.bottom + 0.01 && self.y > self.place.top {
            self.turn();
        }
        let _ = across;
        self.boxes(cells, widths, x, height, head);
    }

    fn boxes(&mut self, cells: Vec<Page>, widths: &[f32], x: f32, height: f32, head: bool) {
        let (across, down) = (self.base * 0.55, self.base * 0.3);
        let total: f32 = widths.iter().sum();
        let (y, line) = (self.y, self.fill(LINE));
        if head {
            let c = self.fill(HEAD);
            self.page().fills.push((x, y, total, height, c));
        }
        let mut at = x;
        for (cell, w) in cells.into_iter().zip(widths) {
            self.place_at(cell, at + across, y + down);
            self.page().fills.push((at, y, 0.5, height, line));
            at += w;
        }
        let fills = &mut self.page().fills;
        fills.push((at, y, 0.5, height, line));
        fills.push((x, y, total + 0.5, 0.5, line));
        fills.push((x, y + height, total + 0.5, 0.5, line));
        self.y += height;
    }

    // ----- the ends -----------------------------------------------------------

    fn footnotes(&mut self, notes: &[(String, Vec<Block>)], x: f32, width: f32) {
        let mut done = HashSet::new();
        let mut at = 0;
        // a note can name another one
        while let Some(name) = self.notes.get(at).cloned() {
            at += 1;
            let known = notes.iter().find(|(n, _)| *n == name);
            let Some((_, blocks)) = known.filter(|_| done.insert(name.clone())) else {
                continue;
            };
            let base = self.base;
            if at == 1 {
                self.due(base * 1.5);
                self.room(base * 3.0);
                let (y, c) = (self.y, self.fill(LINE));
                self.page().fills.push((x, y, width / 3.0, 0.75, c));
                self.due(base * 0.6);
            }
            self.base = base * 0.87;
            self.room(self.base * 1.5);
            let (page, y) = (self.pages.len() - 1, self.y);
            self.pages[page].places.push((format!("note:{name}"), y));
            let p = self.piece(format!("{at}."), self.look());
            self.put(&p, &mut { x }, y + self.base * 1.08);
            let indent = self.base * 2.0;
            self.blocks(blocks, x + indent, width - indent);
            self.gap = self.base * 0.3;
            self.base = base;
        }
    }

    /// The headings of `pages` with their pages, which `first` others precede.
    fn contents(&mut self, pages: &[Page], first: usize) -> Vec<Page> {
        self.pages = vec![Page::default()];
        self.y = self.place.top;
        self.gap = 0.0;
        let Area { left, right, .. } = self.place;
        let em = self.base;
        let look = Look {
            bold: true,
            size: em * 1.5,
            ..self.look()
        };
        let title = self.piece("Contents".into(), look);
        let y = self.y + em * 1.7;
        self.put(&title, &mut { left }, y);
        self.y += em * 3.0;
        let marks = pages.iter().enumerate();
        let marks: Vec<(usize, Mark)> = marks
            .flat_map(|(i, p)| p.marks.iter().map(move |m| (i, m.clone())))
            .filter(|(_, m)| m.level <= 3)
            .collect();
        for (n, (page, mark)) in marks.iter().enumerate() {
            let step = em * 1.6;
            self.room(step);
            let y = self.y + em * 1.1;
            let look = Look {
                bold: mark.level == 1,
                ..self.look()
            };
            let number = self.piece((first + page + 1).to_string(), look);
            let begin = left + em * 1.4 * f32::from(mark.level - 1);
            let end = right - number.width;
            let mut text = mark.text.clone();
            let mut p = self.piece(text.clone(), look);
            while p.width > end - begin - em && text.pop().is_some() {
                p = self.piece(format!("{}…", text.trim_end()), look);
            }
            self.put(&p, &mut { begin }, y);
            self.put(&number, &mut { end }, y);
            let (dots, dotted) = (begin + p.width + em * 0.4, self.fill(LINE));
            if end - em * 0.4 > dots {
                let w = end - em * 0.4 - dots;
                self.page().fills.push((dots, y, w, 0.5, dotted));
            }
            let goal = Goal::Place(format!("mark:{n}"));
            let top = self.y;
            self.page()
                .links
                .push((left, top, right - left, step, goal));
            self.y += step;
        }
        std::mem::replace(&mut self.pages, vec![Page::default()])
    }
}

/// The name that [`Flow::contents`] gives the `n`th heading, for the headings
/// it lists.
pub fn name_marks(pages: &mut [Page]) {
    let mut n = 0;
    for p in pages {
        let marks = p.marks.iter().filter(|m| m.level <= 3);
        for m in marks {
            p.places.push((format!("mark:{n}"), m.y));
            n += 1;
        }
    }
}

/// The top and the bottom of each thing in `page`.
fn spans(page: &Page) -> impl Iterator<Item = (f32, f32)> + '_ {
    let text = page.texts.iter().map(|t| {
        let size = t.size.unwrap_or(10.0);
        (t.y - size * 1.08, t.y + size * 0.42)
    });
    text.chain(page.pictures.iter().map(|p| (p.1, p.1 + p.3)))
}

/// Where the cells of a row can be cut, at `most` from the top.
fn cut(cells: &[Page], most: f32) -> f32 {
    let mut at = most;
    loop {
        let crossed = cells
            .iter()
            .flat_map(spans)
            .filter(|(top, bottom)| *top < at - 0.01 && *bottom > at + 0.01)
            .map(|s| s.0)
            .fold(at, f32::min);
        if crossed <= 1.0 {
            return most;
        }
        if crossed >= at {
            return at;
        }
        at = crossed;
    }
}

/// Takes what is below `at` out of `page`.
fn split(page: &mut Page, at: f32) -> Page {
    let mut rest = Page::default();
    let (stay, go) = std::mem::take(&mut page.texts)
        .into_iter()
        .partition(|t| t.y - t.size.unwrap_or(10.0) * 1.08 < at - 0.01);
    page.texts = stay;
    rest.texts = go;
    rest.texts.iter_mut().for_each(|t: &mut Text| t.y -= at);
    for (x, y, w, h, p) in std::mem::take(&mut page.pictures) {
        if y < at - 0.01 {
            page.pictures.push((x, y, w, h, p));
        } else {
            rest.pictures.push((x, y - at, w, h, p));
        }
    }
    for (x, y, w, h, g) in std::mem::take(&mut page.links) {
        if y < at - 0.01 {
            page.links.push((x, y, w, h, g));
        } else {
            rest.links.push((x, y - at, w, h, g));
        }
    }
    for (x, y, w, h, c) in std::mem::take(&mut page.fills) {
        if y < at {
            page.fills.push((x, y, w, h.min(at - y), c));
        }
        if y + h > at {
            let top = (y - at).max(0.0);
            rest.fills.push((x, top, w, y + h - at - top, c));
        }
    }
    let (stay, go) = std::mem::take(&mut page.marks)
        .into_iter()
        .partition(|m| m.y < at);
    page.marks = stay;
    rest.marks = go;
    rest.marks.iter_mut().for_each(|m: &mut Mark| m.y -= at);
    let (stay, go) = std::mem::take(&mut page.places)
        .into_iter()
        .partition(|p| p.1 < at);
    page.places = stay;
    rest.places = go;
    rest.places
        .iter_mut()
        .for_each(|p: &mut (String, f32)| p.1 -= at);
    rest
}

/// `rows` as a document with a table; the first is its head. Columns of
/// numbers are on the right.
pub fn table_document(rows: Vec<Vec<String>>) -> Document {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let number = |s: &str| {
        let s = s.trim().trim_end_matches('%');
        !s.is_empty() && s.replace([',', ' ', '\u{a0}'], "").parse::<f64>().is_ok()
    };
    let align = (0..columns)
        .map(|c| {
            let mut cells = rows.iter().skip(1).filter_map(|r| r.get(c));
            let mut cells = cells.by_ref().filter(|s| !s.trim().is_empty()).peekable();
            if cells.peek().is_some() && cells.all(|s| number(s)) {
                Align::Right
            } else {
                Align::None
            }
        })
        .collect();
    let cell = |s: String| {
        let mut out = Vec::new();
        for (i, l) in s.lines().enumerate() {
            if i > 0 {
                out.push(Inline::Break);
            }
            out.push(Inline::Text(l.to_string()));
        }
        vec![Block::Para(out)]
    };
    let mut rows = rows
        .into_iter()
        .map(|r| r.into_iter().map(cell).collect::<Vec<_>>());
    let head = rows.next().unwrap_or_default();
    Document {
        blocks: vec![Block::Table(Table {
            align,
            head,
            rows: rows.collect(),
        })],
        ..Document::default()
    }
}

/// A picture as the bytes of a PNG file.
pub fn png(bytes: Vec<u8>, points_per_pixel: f32) -> Option<Shown> {
    // the size is at the start of the file
    let side = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let (w, h) = (side(16)?, side(20)?);
    (w > 0 && h > 0).then(|| Shown {
        size: (w as f32 * points_per_pixel, h as f32 * points_per_pixel),
        picture: Picture::Png(Arc::new(bytes)),
    })
}
