//! File > Print, Print Now and Export to PDF: the printed pages.
//!
//! The pages are laid out once, here, the way Notepad++'s `Printer::doPrint`
//! lays them out for Scintilla (`SCI_FORMATRANGEFULL`), and then drawn by a
//! backend: the PDF writer (`print_pdf`, for Export to PDF, the printers of
//! macOS and Linux and the web app) or the printer's own device context on
//! Windows (`print_win`).
//!
//! What the page follows is Preferences > Print: line numbers, the colour
//! option (WYSIWYG, Invert, Black on white, No background colour), the
//! margins (never inside the part of the paper the printer cannot print),
//! formfeed characters as page breaks, and the header and footer with their
//! fonts (Arial 9 when none is chosen) and variables ($(FULL_CURRENT_PATH),
//! $(FILE_NAME), $(CURRENT_PRINTING_PAGE), $(SHORT_DATE), ...), each with a
//! line between it and the text. Long lines wrap at word boundaries, as
//! Scintilla's print wrap mode does by default.

use egui::Color32;

/// Print > Color Options (Scintilla's print colour modes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColourMode {
    /// SC_PRINT_NORMAL: as on screen, background included.
    Wysiwyg,
    /// SC_PRINT_INVERTLIGHT: the lightness of every colour inverted.
    Invert,
    /// SC_PRINT_BLACKONWHITE.
    BlackOnWhite,
    /// SC_PRINT_COLOURONWHITE: the colours, on white (Notepad++'s default).
    #[default]
    NoBackground,
}

/// A font of the printed page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Font {
    /// Empty for the default.
    pub name: String,
    /// Points; 0 for the default.
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
}

/// A piece of a line of the document, as the editor colours it.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub text: String,
    pub colour: Color32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

impl Run {
    #[cfg(test)]
    pub fn plain(text: impl Into<String>, colour: Color32) -> Run {
        Run {
            text: text.into(),
            colour,
            bold: false,
            italic: false,
            underline: false,
        }
    }
}

/// A line of the document: its number (from 1) and its pieces.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub number: usize,
    pub runs: Vec<Run>,
}

/// Lines of plain text, numbered from `first`.
#[cfg(test)]
pub fn plain_lines(text: &str, fg: Color32, first: usize) -> Vec<Line> {
    text.split('\n')
        .enumerate()
        .map(|(i, l)| Line {
            number: first + i,
            runs: vec![Run::plain(l.strip_suffix('\r').unwrap_or(l), fg)],
        })
        .collect()
}

/// What Preferences > Print and the editor ask of the printed page.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub line_numbers: bool,
    /// Top, left, right and bottom margin in millimetres; all 0: none
    /// (the printer's own margins only).
    pub margins_mm: [f32; 4],
    /// Left, middle and right part of the header and of the footer, the
    /// variables replaced but $(CURRENT_PRINTING_PAGE).
    pub header: [String; 3],
    pub footer: [String; 3],
    pub header_font: Font,
    pub footer_font: Font,
    /// The editor's font (Style Configurator > Default Style).
    pub body_font: Font,
    pub tab_width: usize,
    pub colours: ColourMode,
    /// The editor's background (WYSIWYG and Invert print it).
    pub bg: Color32,
    /// A formfeed character (U+000C) starts a new page.
    pub formfeed_breaks: bool,
    /// Every colour as the grey it is as light as.
    pub grey: bool,
}

impl Options {
    /// The colour text of `c` is printed in. On white paper it is dark
    /// enough to be read, whatever the theme is made for.
    pub fn ink(&self, c: Color32) -> Color32 {
        let c = match self.colours {
            ColourMode::Wysiwyg => c,
            ColourMode::Invert => invert_light(c),
            ColourMode::BlackOnWhite => Color32::BLACK,
            ColourMode::NoBackground => readable(c),
        };
        self.tone(c)
    }

    /// The background of the text; None: the paper.
    pub fn ground(&self) -> Option<Color32> {
        match self.colours {
            ColourMode::Wysiwyg => Some(self.tone(self.bg)),
            ColourMode::Invert => Some(self.tone(invert_light(self.bg))),
            _ => None,
        }
    }

    /// `c`, or its grey.
    pub fn tone(&self, c: Color32) -> Color32 {
        if self.grey {
            grey(c)
        } else {
            c
        }
    }

    /// The header's font with Notepad++'s defaults filled in.
    pub fn header_font(&self) -> Font {
        with_defaults(&self.header_font)
    }

    pub fn footer_font(&self) -> Font {
        with_defaults(&self.footer_font)
    }

    pub fn body_font(&self) -> Font {
        let mut f = self.body_font.clone();
        if f.size <= 0.0 {
            f.size = 10.0;
        }
        f
    }
}

fn with_defaults(f: &Font) -> Font {
    Font {
        name: if f.name.trim().is_empty() {
            "Arial".into()
        } else {
            f.name.clone()
        },
        size: if f.size > 0.0 { f.size } else { 9.0 },
        bold: f.bold,
        italic: f.italic,
    }
}

/// The values of the print variables.
#[derive(Debug, Clone, Default)]
pub struct Vars<'a> {
    pub full_path: &'a str,
    pub name: &'a str,
    pub dir: &'a str,
    pub short_date: &'a str,
    pub long_date: &'a str,
    pub time: &'a str,
}

/// The variable that becomes the number of each printed page.
pub const PAGE: &str = "$(CURRENT_PRINTING_PAGE)";

/// Replaces the Notepad++ print variables in a header or footer part.
/// $(CURRENT_PRINTING_PAGE) stays: each page fills it in.
pub fn expand(part: &str, v: &Vars) -> String {
    part.replace("$(FULL_CURRENT_PATH)", v.full_path)
        .replace("$(FILE_NAME)", v.name)
        .replace("$(CURRENT_DIRECTORY)", v.dir)
        .replace("$(SHORT_DATE)", v.short_date)
        .replace("$(LONG_DATE)", v.long_date)
        .replace("$(TIME)", v.time)
}

/// Paper sizes offered by the Print dialog and Export to PDF.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Paper {
    #[default]
    A4,
    Letter,
    Legal,
    A3,
    A5,
    Tabloid,
}

impl Paper {
    pub const ALL: [Paper; 6] = [
        Paper::A4,
        Paper::Letter,
        Paper::Legal,
        Paper::A3,
        Paper::A5,
        Paper::Tabloid,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Paper::A4 => "A4",
            Paper::Letter => "Letter",
            Paper::Legal => "Legal",
            Paper::A3 => "A3",
            Paper::A5 => "A5",
            Paper::Tabloid => "Tabloid",
        }
    }

    /// The size in points, portrait.
    pub fn points(self) -> (f32, f32) {
        let mm = |w: f32, h: f32| (w * MM, h * MM);
        match self {
            Paper::A4 => mm(210.0, 297.0),
            Paper::A3 => mm(297.0, 420.0),
            Paper::A5 => mm(148.0, 210.0),
            Paper::Letter => (612.0, 792.0),
            Paper::Legal => (612.0, 1008.0),
            Paper::Tabloid => (792.0, 1224.0),
        }
    }

    /// The paper of the user's region: Letter in the United States,
    /// Canada and the countries that follow them, A4 elsewhere.
    #[cfg_attr(windows, allow(dead_code))]
    pub fn of_locale(locale: &str) -> Paper {
        let region = locale
            .split(['.', '@'])
            .next()
            .unwrap_or("")
            .rsplit(['_', '-'])
            .next()
            .unwrap_or("")
            .to_ascii_uppercase();
        match region.as_str() {
            "US" | "CA" | "MX" | "PH" | "CL" | "CO" | "VE" | "PR" | "GT" | "CR" | "PA" | "SV"
            | "DO" | "NI" => Paper::Letter,
            _ => Paper::A4,
        }
    }
}

/// Points in a millimetre.
pub const MM: f32 = 72.0 / 25.4;

/// The sheet the pages are laid out on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sheet {
    /// Width and height in points.
    pub size: (f32, f32),
    /// The part the printer cannot print: top, left, right, bottom, in
    /// points.
    pub unprintable: [f32; 4],
}

impl Sheet {
    /// A sheet of `paper` as a PDF has it: what a typical printer cannot
    /// print (5 mm) left free, as a printer would.
    pub fn pdf(paper: Paper, landscape: bool) -> Sheet {
        let (w, h) = paper.points();
        Sheet {
            size: if landscape { (h, w) } else { (w, h) },
            unprintable: [5.0 * MM; 4],
        }
    }
}

/// The grey as light as `c` is to the eye.
pub fn grey(c: Color32) -> Color32 {
    let [r, g, b] = [c.r(), c.g(), c.b()].map(f32::from);
    let l = (0.299 * r + 0.587 * g + 0.114 * b).round() as u8;
    Color32::from_rgb(l, l, l)
}

/// How much the colours stand out from each other (WCAG): 1 to 21.
fn contrast(a: Color32, b: Color32) -> f32 {
    let light = |c: Color32| {
        let [r, g, b] = [c.r(), c.g(), c.b()].map(|v| {
            let v = f32::from(v) / 255.0;
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    };
    let (a, b) = (light(a), light(b));
    a.max(b) / a.min(b)
}

/// `c`, as much darker as it takes to be read on white paper (WCAG AA).
pub fn readable(c: Color32) -> Color32 {
    let c = Color32::from_rgb(c.r(), c.g(), c.b());
    let dark = |by: u32| {
        let part = |v: u8| (u32::from(v) * (20 - by) / 20) as u8;
        Color32::from_rgb(part(c.r()), part(c.g()), part(c.b()))
    };
    (0..=20)
        .map(dark)
        .find(|c| contrast(*c, Color32::WHITE) >= 4.5)
        .unwrap_or(Color32::BLACK)
}

/// Which of the backend's fonts draws a piece of text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    Body {
        bold: bool,
        italic: bool,
    },
    /// The text of a formatted document (print_flow).
    Prose {
        bold: bool,
        italic: bool,
    },
    Header,
    Footer,
}

/// How wide a backend draws text, in points.
pub trait Measure {
    fn width(&mut self, face: Face, text: &str) -> f32;
    /// Height of a line of the face (the cell height and external leading,
    /// as GetTextMetrics gives them).
    fn line_height(&mut self, face: Face) -> f32;
    /// From the top of a line to its baseline.
    fn ascent(&mut self, face: Face) -> f32;
}

/// A piece of text placed on a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    /// Left end of the baseline, in points from the top left of the sheet.
    pub x: f32,
    pub y: f32,
    pub text: String,
    pub colour: Color32,
    pub face: Face,
    pub underline: bool,
    pub strike: bool,
    /// Points; None for the size of the face.
    pub size: Option<f32>,
}

/// A picture on a page.
#[derive(Debug, Clone, PartialEq)]
pub enum Picture {
    /// A PNG file.
    Png(std::sync::Arc<Vec<u8>>),
    /// A drawing of NotepadEX's own.
    Svg(std::sync::Arc<String>),
}

impl Picture {
    /// The bytes of the PNG file, if it is one.
    pub fn png(self) -> Option<std::sync::Arc<Vec<u8>>> {
        match self {
            Picture::Png(bytes) => Some(bytes),
            Picture::Svg(_) => None,
        }
    }
}

/// Where a link on a page leads.
#[derive(Debug, Clone, PartialEq)]
pub enum Goal {
    Web(String),
    /// The place of this name ([`Page::places`]).
    Place(String),
}

/// A heading, for the bookmarks of a PDF.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub level: u8,
    pub text: String,
    pub y: f32,
}

/// A printed page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    /// Its number, as $(CURRENT_PRINTING_PAGE) gives it.
    pub number: usize,
    /// Rectangles to fill first: (x, y, width, height, colour).
    pub fills: Vec<(f32, f32, f32, f32, Color32)>,
    /// Lines of 1 device unit (or ½ point): (x1, y, x2).
    pub rules: Vec<(f32, f32, f32)>,
    pub texts: Vec<Text>,
    /// Pictures, over the fills: (x, y, width, height, picture).
    pub pictures: Vec<(f32, f32, f32, f32, Picture)>,
    /// (x, y, width, height, goal)
    pub links: Vec<(f32, f32, f32, f32, Goal)>,
    pub marks: Vec<Mark>,
    /// Names links lead to, and how far down they are.
    pub places: Vec<(String, f32)>,
}

/// Pages to print: inclusive ranges of page numbers; empty for all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageRanges(pub Vec<(usize, usize)>);

impl PageRanges {
    /// Parses "1-3, 5, 8-" (an open end runs to the last page). None when
    /// it is not such a list.
    pub fn parse(s: &str) -> Option<PageRanges> {
        let mut out = Vec::new();
        for part in s.split([',', ';']) {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let (a, b) = match part.split_once('-') {
                Some((a, b)) => (a.trim(), b.trim()),
                None => (part, part),
            };
            let a: usize = if a.is_empty() { 1 } else { a.parse().ok()? };
            let b: usize = if b.is_empty() {
                usize::MAX
            } else {
                b.parse().ok()?
            };
            if a == 0 || b < a {
                return None;
            }
            out.push((a, b));
        }
        (!out.is_empty()).then_some(PageRanges(out))
    }

    pub fn contains(&self, page: usize) -> bool {
        self.0.is_empty() || self.0.iter().any(|(a, b)| (*a..=*b).contains(&page))
    }

    /// The last page asked for; None for no end.
    fn last(&self) -> Option<usize> {
        if self.0.is_empty() {
            return None;
        }
        let max = self.0.iter().map(|r| r.1).max().unwrap_or(usize::MAX);
        (max != usize::MAX).then_some(max)
    }
}

/// HSL lightness turned around, hue and saturation kept.
pub fn invert_light(c: Color32) -> Color32 {
    let [r, g, b] = [c.r(), c.g(), c.b()].map(|v| f32::from(v) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        let v = ((1.0 - l) * 255.0).round() as u8;
        return Color32::from_rgb(v, v, v);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } / 6.0;
    let l = 1.0 - l;
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue = |mut t: f32| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        let v = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (v * 255.0).round() as u8
    };
    Color32::from_rgb(hue(h + 1.0 / 3.0), hue(h), hue(h - 1.0 / 3.0))
}

/// One character of a line with how it is drawn.
#[derive(Clone, Copy)]
struct Cell {
    c: char,
    run: usize,
}

/// Tabs turned into spaces up to the next tab stop, and the line split at
/// formfeeds when they break pages (else a formfeed shows as "FF", as
/// Scintilla names control characters).
fn cells(line: &Line, tab: usize, breaks: bool) -> Vec<Vec<Cell>> {
    let tab = tab.max(1);
    let mut parts = vec![Vec::new()];
    let mut col = 0;
    for (r, run) in line.runs.iter().enumerate() {
        for c in run.text.chars() {
            match c {
                '\t' => {
                    let n = tab - col % tab;
                    for _ in 0..n {
                        parts.last_mut().unwrap().push(Cell { c: ' ', run: r });
                    }
                    col += n;
                }
                '\u{c}' if breaks => parts.push(Vec::new()),
                '\u{c}' => {
                    for c in ['F', 'F'] {
                        parts.last_mut().unwrap().push(Cell { c, run: r });
                    }
                    col += 2;
                }
                '\r' | '\n' => {}
                c => {
                    parts.last_mut().unwrap().push(Cell { c, run: r });
                    col += 1;
                }
            }
        }
    }
    parts
}

/// Breaks `cells` into rows no wider than `width`: at the last space when
/// there is one in the row, else between characters.
fn wrap(cells: &[Cell], widths: &[f32], width: f32) -> Vec<(usize, usize)> {
    let mut rows = Vec::new();
    let mut start = 0;
    while start < cells.len() {
        let mut x = 0.0;
        let mut end = start;
        let mut last_space = None;
        while end < cells.len() {
            let cw = widths[end];
            if x + cw > width && end > start {
                break;
            }
            x += cw;
            if cells[end].c == ' ' {
                last_space = Some(end);
            }
            end += 1;
        }
        if end < cells.len() {
            if let Some(s) = last_space.filter(|s| *s > start) {
                end = s + 1;
            }
        }
        rows.push((start, end));
        start = end;
    }
    if rows.is_empty() {
        rows.push((0, 0));
    }
    rows
}

/// The part of a sheet the text is on, between the header and the footer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// Where the text of `o` goes on `sheet`.
pub fn area(o: &Options, sheet: &Sheet, m: &mut dyn Measure) -> Area {
    let (page_w, page_h) = sheet.size;
    let [ut, ul, ur, ub] = sheet.unprintable;
    let user = o.margins_mm.map(|v| v.max(0.0) * MM);
    let has_user = o.margins_mm.iter().any(|v| *v > 0.0);
    let pick = |phys: f32, user: f32| if has_user { phys.max(user) } else { phys };
    let (mut top, mut left, mut right, mut bottom) = (
        pick(ut, user[0]),
        pick(ul, user[1]),
        page_w - pick(ur, user[2]),
        page_h - pick(ub, user[3]),
    );
    let header_h = m.line_height(Face::Header);
    let footer_h = m.line_height(Face::Footer);
    // Notepad++'s printMarge: a line and a half of the footer's font
    let marge = footer_h * 1.5;
    top += marge;
    bottom -= marge;
    left += marge;
    right -= marge;
    if o.header.iter().any(|p| !p.is_empty()) {
        top += header_h * 1.5;
    }
    if o.footer.iter().any(|p| !p.is_empty()) {
        bottom -= footer_h * 1.5;
    }
    Area {
        left,
        top,
        right: right.max(left + 36.0),
        bottom: bottom.max(top + 36.0),
    }
}

/// Lays `lines` out on pages of `sheet`. Only the pages `ranges` asks for
/// are returned, numbered as in the whole document.
pub fn layout(
    lines: &[Line],
    o: &Options,
    sheet: &Sheet,
    ranges: &PageRanges,
    m: &mut dyn Measure,
) -> Vec<Page> {
    let place = area(o, sheet, m);
    let Area {
        left,
        top,
        right,
        bottom,
    } = place;
    let bg = o.ground();
    let number_colour = o.ink(Color32::from_rgb(0x80, 0x80, 0x80));
    let plain = Face::Body {
        bold: false,
        italic: false,
    };
    let row_h = m.line_height(plain).max(1.0);
    let ascent = m.ascent(plain);
    let digits = lines
        .iter()
        .map(|l| l.number)
        .max()
        .unwrap_or(1)
        .to_string()
        .len()
        .max(1);
    let number_w = if o.line_numbers {
        m.width(plain, &"9".repeat(digits + 1))
    } else {
        0.0
    };
    let text_left = left + number_w;
    let text_w = (right - text_left).max(m.width(plain, "W"));

    let mut pages: Vec<Page> = Vec::new();
    let mut number = 1;
    let mut y = top;
    let mut page = Page {
        number,
        ..Default::default()
    };
    let last = ranges.last();
    let finish = |page: Page, pages: &mut Vec<Page>| {
        if ranges.contains(page.number) {
            pages.push(page);
        }
    };
    let new_page = |page: &mut Page, y: &mut f32, number: &mut usize, pages: &mut Vec<Page>| {
        *number += 1;
        let done = std::mem::replace(
            page,
            Page {
                number: *number,
                ..Default::default()
            },
        );
        finish(done, pages);
        *y = top;
    };
    let mut cache: std::collections::HashMap<(char, bool, bool), f32> = Default::default();
    let mut char_w = |m: &mut dyn Measure, c: char, run: &Run| -> f32 {
        *cache.entry((c, run.bold, run.italic)).or_insert_with(|| {
            let face = Face::Body {
                bold: run.bold,
                italic: run.italic,
            };
            m.width(face, c.encode_utf8(&mut [0; 4]))
        })
    };
    'lines: for line in lines {
        let parts = cells(line, o.tab_width, o.formfeed_breaks);
        for (pi, part) in parts.iter().enumerate() {
            if pi > 0 {
                new_page(&mut page, &mut y, &mut number, &mut pages);
            }
            let widths: Vec<f32> = part
                .iter()
                .map(|cell| char_w(m, cell.c, &line.runs[cell.run]))
                .collect();
            for (ri, (a, b)) in wrap(part, &widths, text_w).into_iter().enumerate() {
                if y + row_h > bottom + 0.01 && y > top {
                    new_page(&mut page, &mut y, &mut number, &mut pages);
                }
                if last.is_some_and(|l| number > l) {
                    break 'lines;
                }
                let baseline = y + ascent;
                if let Some(bg) = bg {
                    page.fills.push((left, y, right - left, row_h, bg));
                }
                if o.line_numbers && ri == 0 && pi == 0 {
                    let n = line.number.to_string();
                    let nw = m.width(plain, &format!("{n}9"));
                    page.texts.push(Text {
                        x: text_left - nw,
                        y: baseline,
                        text: n,
                        colour: number_colour,
                        face: plain,
                        underline: false,
                        strike: false,
                        size: None,
                    });
                }
                let mut x = text_left;
                let mut i = a;
                while i < b {
                    let run = part[i].run;
                    let mut j = i;
                    let mut text = String::new();
                    let mut w = 0.0;
                    while j < b && part[j].run == run {
                        text.push(part[j].c);
                        w += widths[j];
                        j += 1;
                    }
                    let r = &line.runs[run];
                    if !text.trim().is_empty() || r.underline {
                        page.texts.push(Text {
                            x,
                            y: baseline,
                            text,
                            colour: o.ink(r.colour),
                            face: Face::Body {
                                bold: r.bold,
                                italic: r.italic,
                            },
                            underline: r.underline,
                            strike: false,
                            size: None,
                        });
                    }
                    x += w;
                    i = j;
                }
                y += row_h;
            }
        }
    }
    finish(page, &mut pages);
    margins(&mut pages, o, &place, m);
    pages
}

/// Puts the headers, the footers and their lines on `pages`.
pub fn margins(pages: &mut [Page], o: &Options, place: &Area, m: &mut dyn Measure) {
    let Area {
        left,
        top,
        right,
        bottom,
    } = *place;
    let has_header = o.header.iter().any(|p| !p.is_empty());
    let has_footer = o.footer.iter().any(|p| !p.is_empty());
    let header_h = m.line_height(Face::Header);
    let footer_h = m.line_height(Face::Footer);
    let header_descent = header_h - m.ascent(Face::Header);
    let footer_ascent = m.ascent(Face::Footer);
    for page in pages {
        let n = page.number.to_string();
        let mut parts = |parts: &[String; 3], face: Face, baseline: f32| {
            for (k, part) in parts.iter().enumerate() {
                if part.is_empty() {
                    continue;
                }
                let text = part.replace(PAGE, &n);
                let w = m.width(face, &text);
                let x = match k {
                    0 => left + 1.0,
                    1 => left + (right - left) / 2.0 - w / 2.0,
                    _ => right - w,
                };
                page.texts.push(Text {
                    x,
                    y: baseline,
                    text,
                    colour: Color32::BLACK,
                    face,
                    underline: false,
                    strike: false,
                    size: None,
                });
            }
        };
        if has_header {
            // the text ends half a line above the text area
            let bottom_of_text = top - header_h / 2.0;
            parts(&o.header, Face::Header, bottom_of_text - header_descent);
            page.rules.push((left, top - header_h / 4.0, right));
        }
        if has_footer {
            let top_of_text = bottom + footer_h / 2.0;
            parts(&o.footer, Face::Footer, top_of_text + footer_ascent);
            page.rules.push((left, bottom + footer_h / 4.0, right));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every character 6 points wide, lines 12 high.
    struct Mono;
    impl Measure for Mono {
        fn width(&mut self, _: Face, text: &str) -> f32 {
            text.chars().count() as f32 * 6.0
        }
        fn line_height(&mut self, _: Face) -> f32 {
            12.0
        }
        fn ascent(&mut self, _: Face) -> f32 {
            9.0
        }
    }

    fn sheet() -> Sheet {
        // 300 x 200 points, nothing unprintable
        Sheet {
            size: (300.0, 200.0),
            unprintable: [0.0; 4],
        }
    }

    fn texts(p: &Page) -> Vec<&str> {
        p.texts.iter().map(|t| t.text.as_str()).collect()
    }

    #[test]
    fn lines_fill_pages_and_number() {
        let o = Options {
            line_numbers: true,
            ..Default::default()
        };
        let text: Vec<String> = (1..=30).map(|i| format!("line {i}")).collect();
        let lines = plain_lines(&text.join("\n"), Color32::BLACK, 1);
        let pages = layout(&lines, &o, &sheet(), &PageRanges::default(), &mut Mono);
        // 200 - 2 * 18 of margins: 13 rows of 12 points a page
        assert_eq!(pages.len(), 3);
        assert_eq!(pages[0].number, 1);
        assert_eq!(texts(&pages[0])[..2], ["1", "line 1"]);
        let first = &pages[0].texts[1];
        // margin 18, numbers "999" wide
        assert_eq!((first.x, first.y), (18.0 + 18.0, 18.0 + 9.0));
        assert_eq!(texts(&pages[2]).last(), Some(&"line 30"));
    }

    #[test]
    fn long_lines_wrap_at_spaces() {
        let o = Options::default();
        // 300 - 36: 44 characters a row
        let words = "word ".repeat(20);
        let lines = plain_lines(words.trim_end(), Color32::BLACK, 1);
        let pages = layout(&lines, &o, &sheet(), &PageRanges::default(), &mut Mono);
        let rows = texts(&pages[0]);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], "word ".repeat(8));
        // no space: between characters
        let lines = plain_lines(&"x".repeat(100), Color32::BLACK, 1);
        let pages = layout(&lines, &o, &sheet(), &PageRanges::default(), &mut Mono);
        assert_eq!(texts(&pages[0])[0].len(), 44);
    }

    #[test]
    fn header_footer_and_page_numbers() {
        let o = Options {
            header: ["a.txt".into(), String::new(), String::new()],
            footer: [String::new(), format!("Page {PAGE}"), String::new()],
            ..Default::default()
        };
        let lines = plain_lines(&"x\n".repeat(20), Color32::BLACK, 1);
        let pages = layout(&lines, &o, &sheet(), &PageRanges::default(), &mut Mono);
        assert!(pages.len() > 1);
        let p2 = &pages[1];
        assert!(texts(p2).contains(&"Page 2"));
        assert!(texts(p2).contains(&"a.txt"));
        assert_eq!(p2.rules.len(), 2);
        let page = p2.texts.iter().find(|t| t.text == "Page 2").unwrap();
        // centred
        assert_eq!(page.x, 150.0 - 18.0);
    }

    #[test]
    fn ranges_and_formfeeds() {
        assert_eq!(
            PageRanges::parse("1-3, 5,8-"),
            Some(PageRanges(vec![(1, 3), (5, 5), (8, usize::MAX)]))
        );
        assert_eq!(PageRanges::parse("3-1"), None);
        assert_eq!(PageRanges::parse("x"), None);
        let o = Options {
            formfeed_breaks: true,
            ..Default::default()
        };
        let lines = plain_lines("a\u{c}b\u{c}c", Color32::BLACK, 1);
        let all = layout(&lines, &o, &sheet(), &PageRanges::default(), &mut Mono);
        assert_eq!(all.len(), 3);
        let two = layout(
            &lines,
            &o,
            &sheet(),
            &PageRanges::parse("2").unwrap(),
            &mut Mono,
        );
        assert_eq!(two.len(), 1);
        assert_eq!((two[0].number, texts(&two[0])), (2, vec!["b"]));
    }

    #[test]
    fn margins_never_inside_the_unprintable_part() {
        let mut s = sheet();
        s.unprintable = [10.0; 4];
        let o = Options {
            margins_mm: [1.0, 1.0, 1.0, 1.0],
            ..Default::default()
        };
        let pages = layout(
            &plain_lines("x", Color32::BLACK, 1),
            &o,
            &s,
            &Default::default(),
            &mut Mono,
        );
        assert_eq!(pages[0].texts[0].x, 10.0 + 18.0);
        let o = Options {
            margins_mm: [20.0, 20.0, 20.0, 20.0],
            ..Default::default()
        };
        let pages = layout(
            &plain_lines("x", Color32::BLACK, 1),
            &o,
            &s,
            &Default::default(),
            &mut Mono,
        );
        assert!((pages[0].texts[0].x - (20.0 * MM + 18.0)).abs() < 0.01);
    }

    #[test]
    fn colour_modes() {
        let red = Color32::from_rgb(0xFF, 0, 0);
        let lines = vec![Line {
            number: 1,
            runs: vec![Run::plain("x", red)],
        }];
        let bw = Options {
            colours: ColourMode::BlackOnWhite,
            ..Default::default()
        };
        let p = layout(&lines, &bw, &sheet(), &Default::default(), &mut Mono);
        assert_eq!(p[0].texts[0].colour, Color32::BLACK);
        assert!(p[0].fills.is_empty());
        let wys = Options {
            colours: ColourMode::Wysiwyg,
            bg: Color32::from_rgb(0x10, 0x20, 0x30),
            ..Default::default()
        };
        let p = layout(&lines, &wys, &sheet(), &Default::default(), &mut Mono);
        assert_eq!(p[0].texts[0].colour, red);
        assert_eq!(p[0].fills[0].4, Color32::from_rgb(0x10, 0x20, 0x30));
        assert_eq!(invert_light(Color32::WHITE), Color32::BLACK);
        assert_eq!(invert_light(red), red, "pure red keeps lightness 0.5");
        assert_eq!(
            invert_light(Color32::from_rgb(0, 0, 0x80)),
            Color32::from_rgb(0x7F, 0x7F, 0xFF)
        );
    }

    #[test]
    fn paper_of_the_region() {
        assert_eq!(Paper::of_locale("en_US.UTF-8"), Paper::Letter);
        assert_eq!(Paper::of_locale("fr-CA"), Paper::Letter);
        assert_eq!(Paper::of_locale("sk_SK.UTF-8"), Paper::A4);
        assert_eq!(Paper::of_locale("C"), Paper::A4);
    }
}
