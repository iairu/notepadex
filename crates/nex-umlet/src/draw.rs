//! What a diagram is drawn with: lines, areas and text, in the diagram's
//! own points. The editor paints them, the exports write them.

/// Red, green, blue, opacity.
pub type Rgba = [u8; 4];

pub const CLEAR: Rgba = [0, 0, 0, 0];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pt {
    pub x: f64,
    pub y: f64,
}

pub const fn pt(x: f64, y: f64) -> Pt {
    Pt { x, y }
}

impl Pt {
    pub fn distance(self, o: Pt) -> f64 {
        (self.x - o.x).hypot(self.y - o.y)
    }
}

impl std::ops::Add for Pt {
    type Output = Pt;
    fn add(self, o: Pt) -> Pt {
        pt(self.x + o.x, self.y + o.y)
    }
}

impl std::ops::Sub for Pt {
    type Output = Pt;
    fn sub(self, o: Pt) -> Pt {
        pt(self.x - o.x, self.y - o.y)
    }
}

impl std::ops::Mul<f64> for Pt {
    type Output = Pt;
    fn mul(self, k: f64) -> Pt {
        pt(self.x * k, self.y * k)
    }
}

/// A box: its corner, its width and its height.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn around(points: impl IntoIterator<Item = Pt>) -> Option<Rect> {
        let mut it = points.into_iter();
        let p = it.next()?;
        let (mut a, mut b) = (p, p);
        for p in it {
            a = pt(a.x.min(p.x), a.y.min(p.y));
            b = pt(b.x.max(p.x), b.y.max(p.y));
        }
        Some(Rect::new(a.x, a.y, b.x - a.x, b.y - a.y))
    }

    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    pub fn center(&self) -> Pt {
        pt(self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn contains(&self, p: Pt) -> bool {
        p.x >= self.x && p.x <= self.right() && p.y >= self.y && p.y <= self.bottom()
    }

    pub fn contains_rect(&self, o: &Rect) -> bool {
        o.x >= self.x && o.y >= self.y && o.right() <= self.right() && o.bottom() <= self.bottom()
    }

    pub fn intersects(&self, o: &Rect) -> bool {
        o.x <= self.right() && self.x <= o.right() && o.y <= self.bottom() && self.y <= o.bottom()
    }

    pub fn union(&self, o: &Rect) -> Rect {
        let x = self.x.min(o.x);
        let y = self.y.min(o.y);
        Rect::new(
            x,
            y,
            self.right().max(o.right()) - x,
            self.bottom().max(o.bottom()) - y,
        )
    }

    pub fn expand(&self, by: f64) -> Rect {
        Rect::new(
            self.x - by,
            self.y - by,
            self.w + 2.0 * by,
            self.h + 2.0 * by,
        )
    }

    pub fn moved(&self, d: Pt) -> Rect {
        Rect::new(self.x + d.x, self.y + d.y, self.w, self.h)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Dash {
    #[default]
    Solid,
    /// `lt=.`
    Dashed,
    /// `lt=..`
    Dotted,
}

impl Dash {
    /// The lengths drawn and left out.
    pub fn pattern(self) -> Option<[f64; 2]> {
        match self {
            Dash::Solid => None,
            Dash::Dashed => Some([8.0, 5.0]),
            Dash::Dotted => Some([1.0, 2.0]),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub color: Rgba,
    pub width: f64,
    pub dash: Dash,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(Pt),
    Line(Pt),
    Cubic(Pt, Pt, Pt),
    Close,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    /// Where the text starts, is centred or ends, on its baseline.
    pub at: Pt,
    pub text: String,
    pub size: f64,
    pub align: Align,
    pub style: Style,
    pub color: Rgba,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Path {
        segs: Vec<Seg>,
        fill: Option<Rgba>,
        stroke: Option<Stroke>,
    },
    Text(Text),
}

/// Measures text, in the font it will be drawn with.
pub trait Measure {
    fn width(&self, text: &str, size: f64, bold: bool) -> f64;
}

/// Helvetica, Arial or Liberation Sans, which have the same widths: the
/// exports use them.
pub struct Helvetica;

impl Measure for Helvetica {
    fn width(&self, text: &str, size: f64, bold: bool) -> f64 {
        let table = if bold {
            &crate::widths::BOLD
        } else {
            &crate::widths::REGULAR
        };
        let sum: u32 = text
            .chars()
            .map(|c| match c as u32 {
                c @ 32..=255 => u32::from(table[c as usize - 32]),
                // Chinese, Japanese and Korean are square
                0x1100..=0x11ff | 0x2e80..=0xd7ff | 0xf900..=0xfaff | 0xff00..=0xff60 => 1000,
                0x2190..=0x2bff => 990,
                0..=31 => 0,
                _ => 556,
            })
            .sum();
        f64::from(sum) * size / 1000.0
    }
}

/// The height of a line of text of size `size`.
pub fn line_height(size: f64) -> f64 {
    size * 1.149
}

/// How far a baseline is above the bottom of its line.
pub const BASELINE: f64 = 3.0;

/// The four curves of an ellipse in `r`.
pub fn ellipse(r: Rect) -> Vec<Seg> {
    let mut s = arc(r, 0.0, 360.0);
    s.push(Seg::Close);
    s
}

/// The arc of the ellipse in `r` from `start` degrees on, `extent` degrees
/// anticlockwise, 0 being on the right.
pub fn arc(r: Rect, start: f64, extent: f64) -> Vec<Seg> {
    let c = r.center();
    let (rx, ry) = (r.w / 2.0, r.h / 2.0);
    let extent = extent.clamp(-360.0, 360.0);
    let n = (extent.abs() / 90.0).ceil().max(1.0);
    let step = (extent / n).to_radians();
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let at = |a: f64| pt(c.x + rx * a.cos(), c.y - ry * a.sin());
    let tangent = |a: f64| pt(-rx * a.sin(), -ry * a.cos());
    let mut a = start.to_radians();
    let mut out = vec![Seg::Move(at(a))];
    for _ in 0..n as usize {
        let b = a + step;
        out.push(Seg::Cubic(
            at(a) + tangent(a) * k,
            at(b) - tangent(b) * k,
            at(b),
        ));
        a = b;
    }
    out
}

pub fn round_rect(r: Rect, radius: f64) -> Vec<Seg> {
    let q = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
    let k = q * 0.4477;
    let (l, t, e, b) = (r.x, r.y, r.right(), r.bottom());
    vec![
        Seg::Move(pt(l + q, t)),
        Seg::Line(pt(e - q, t)),
        Seg::Cubic(pt(e - k, t), pt(e, t + k), pt(e, t + q)),
        Seg::Line(pt(e, b - q)),
        Seg::Cubic(pt(e, b - k), pt(e - k, b), pt(e - q, b)),
        Seg::Line(pt(l + q, b)),
        Seg::Cubic(pt(l + k, b), pt(l, b - k), pt(l, b - q)),
        Seg::Line(pt(l, t + q)),
        Seg::Cubic(pt(l, t + k), pt(l + k, t), pt(l + q, t)),
        Seg::Close,
    ]
}

pub fn poly(points: &[Pt], close: bool) -> Vec<Seg> {
    let mut out: Vec<Seg> = points
        .iter()
        .enumerate()
        .map(|(i, p)| if i == 0 { Seg::Move(*p) } else { Seg::Line(*p) })
        .collect();
    if close {
        out.push(Seg::Close);
    }
    out
}

/// Collects shapes, with the colours and lines in force.
pub struct Pen<'a> {
    pub measure: &'a dyn Measure,
    pub shapes: Vec<Shape>,
    pub fg: Rgba,
    pub bg: Rgba,
    /// What is under the diagram: behind an arrow head.
    pub paper: Rgba,
    pub dash: Dash,
    pub width: f64,
    pub size: f64,
}

impl<'a> Pen<'a> {
    pub fn new(look: &Look<'a>) -> Pen<'a> {
        Pen {
            measure: look.measure,
            shapes: Vec::new(),
            fg: look.ink,
            bg: CLEAR,
            paper: look.paper,
            dash: Dash::Solid,
            width: 1.0,
            size: look.size,
        }
    }

    pub fn stroke(&self) -> Option<Stroke> {
        (self.width > 0.0 && self.fg[3] > 0).then_some(Stroke {
            color: self.fg,
            width: self.width,
            dash: self.dash,
        })
    }

    pub fn fill(&self) -> Option<Rgba> {
        (self.bg[3] > 0).then_some(self.bg)
    }

    pub fn path(&mut self, segs: Vec<Seg>, fill: Option<Rgba>, stroke: Option<Stroke>) {
        if fill.is_some() || stroke.is_some() {
            self.shapes.push(Shape::Path { segs, fill, stroke });
        }
    }

    /// An area in the background colour, with its border.
    pub fn area(&mut self, segs: Vec<Seg>) {
        self.path(segs, self.fill(), self.stroke());
    }

    pub fn rect(&mut self, r: Rect) {
        self.area(poly(
            &[
                pt(r.x, r.y),
                pt(r.right(), r.y),
                pt(r.right(), r.bottom()),
                pt(r.x, r.bottom()),
            ],
            true,
        ));
    }

    pub fn ellipse(&mut self, r: Rect) {
        self.area(ellipse(r));
    }

    pub fn circle(&mut self, c: Pt, r: f64) {
        self.ellipse(Rect::new(c.x - r, c.y - r, 2.0 * r, 2.0 * r));
    }

    pub fn dot(&mut self, c: Pt, r: f64, color: Rgba) {
        self.path(
            ellipse(Rect::new(c.x - r, c.y - r, 2.0 * r, 2.0 * r)),
            Some(color),
            None,
        );
    }

    pub fn line(&mut self, a: Pt, b: Pt) {
        self.lines(&[a, b]);
    }

    pub fn lines(&mut self, points: &[Pt]) {
        self.path(poly(points, false), None, self.stroke());
    }

    /// `f` with solid lines.
    pub fn solid(&mut self, f: impl FnOnce(&mut Self)) {
        self.dashed(Dash::Solid, f);
    }

    pub fn dashed(&mut self, dash: Dash, f: impl FnOnce(&mut Self)) {
        let old = std::mem::replace(&mut self.dash, dash);
        f(self);
        self.dash = old;
    }

    /// `f` with areas filled with `bg`.
    pub fn filled(&mut self, bg: Rgba, f: impl FnOnce(&mut Self)) {
        let old = std::mem::replace(&mut self.bg, bg);
        f(self);
        self.bg = old;
    }

    pub fn line_height(&self) -> f64 {
        line_height(self.size)
    }

    /// The width of a line of markup.
    pub fn text_width(&self, line: &str) -> f64 {
        let (text, style) = crate::text::markup(line);
        self.measure.width(&text, self.size, style.bold)
    }

    /// A line of markup, on the baseline `at`.
    pub fn text(&mut self, line: &str, at: Pt, align: Align) {
        let (text, style) = crate::text::markup(line);
        self.plain(text, at, align, style);
    }

    pub fn plain(&mut self, text: String, at: Pt, align: Align, style: Style) {
        if text.trim().is_empty() {
            return;
        }
        self.shapes.push(Shape::Text(Text {
            at,
            text,
            size: self.size,
            align,
            style,
            color: self.fg,
        }));
    }
}

/// How a diagram is drawn: with which font, on what.
#[derive(Clone, Copy)]
pub struct Look<'a> {
    pub measure: &'a dyn Measure,
    /// The colour of lines and text without `fg=`.
    pub ink: Rgba,
    /// The colour under the diagram.
    pub paper: Rgba,
    /// The size of text without `fontsize=`.
    pub size: f64,
}

/// The size of text, unless the diagram or the element says otherwise.
pub const SIZE: f64 = 14.0;

impl Look<'static> {
    /// Black on white, as exported and printed.
    pub const PRINT: Look<'static> = Look {
        measure: &Helvetica,
        ink: [0, 0, 0, 255],
        paper: [255, 255, 255, 255],
        size: SIZE,
    };
}

/// The box around `shapes`, without the width of their lines.
pub fn bounds(shapes: &[Shape], measure: &dyn Measure) -> Option<Rect> {
    shapes
        .iter()
        .filter_map(|s| match s {
            Shape::Path { segs, .. } => Rect::around(segs.iter().flat_map(|s| match s {
                Seg::Move(p) | Seg::Line(p) => vec![*p],
                Seg::Cubic(a, b, c) => vec![*a, *b, *c],
                Seg::Close => vec![],
            })),
            Shape::Text(t) => Some(text_rect(t, measure)),
        })
        .reduce(|a, b| a.union(&b))
}

pub fn text_rect(t: &Text, measure: &dyn Measure) -> Rect {
    let w = measure.width(&t.text, t.size, t.style.bold);
    let x = match t.align {
        Align::Left => t.at.x,
        Align::Center => t.at.x - w / 2.0,
        Align::Right => t.at.x - w,
    };
    let h = line_height(t.size);
    Rect::new(x, t.at.y + BASELINE - h, w, h)
}

/// A colour by UMLet's name for it, or `#RRGGBB`.
pub fn color(name: &str) -> Option<[u8; 3]> {
    Some(match name.trim().to_ascii_lowercase().as_str() {
        "red" => [255, 0, 0],
        "green" => [0, 255, 0],
        "blue" => [0, 0, 255],
        "yellow" => [255, 255, 0],
        "white" => [255, 255, 255],
        "black" => [0, 0, 0],
        "gray" | "grey" => [120, 120, 120],
        "light_gray" => [200, 200, 200],
        "dark_gray" => [70, 70, 70],
        "orange" => [255, 165, 0],
        "pink" => [255, 175, 175],
        "magenta" => [255, 0, 255],
        "cyan" => [0, 255, 255],
        hex => {
            let hex = hex.strip_prefix('#').filter(|h| h.len() == 6)?;
            let v = u32::from_str_radix(hex, 16).ok()?;
            [(v >> 16) as u8, (v >> 8) as u8, v as u8]
        }
    })
}

/// The names [`color`] knows, in the order menus show them.
pub const COLORS: [&str; 13] = [
    "red",
    "green",
    "blue",
    "yellow",
    "orange",
    "pink",
    "magenta",
    "cyan",
    "white",
    "light_gray",
    "gray",
    "dark_gray",
    "black",
];
