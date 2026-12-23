//! What a diagram is drawn with: points, paths, colours, and the pictures
//! ([`Item`]) both formats turn their shapes into.

use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct P {
    pub x: f64,
    pub y: f64,
}

pub const fn p(x: f64, y: f64) -> P {
    P { x, y }
}

impl std::ops::Add for P {
    type Output = P;
    fn add(self, o: P) -> P {
        p(self.x + o.x, self.y + o.y)
    }
}

impl std::ops::Sub for P {
    type Output = P;
    fn sub(self, o: P) -> P {
        p(self.x - o.x, self.y - o.y)
    }
}

impl std::ops::Mul<f64> for P {
    type Output = P;
    fn mul(self, k: f64) -> P {
        p(self.x * k, self.y * k)
    }
}

impl P {
    pub fn len(self) -> f64 {
        self.x.hypot(self.y)
    }

    pub fn is_zero(self) -> bool {
        self.x == 0.0 && self.y == 0.0
    }

    pub fn dist(self, o: P) -> f64 {
        (self - o).len()
    }

    pub fn dot(self, o: P) -> f64 {
        self.x * o.x + self.y * o.y
    }

    pub fn cross(self, o: P) -> f64 {
        self.x * o.y - self.y * o.x
    }

    pub fn unit(self) -> P {
        let l = self.len();
        if l < 1e-12 {
            p(0.0, 0.0)
        } else {
            self * (1.0 / l)
        }
    }

    pub fn lerp(self, o: P, t: f64) -> P {
        self + (o - self) * t
    }

    /// Turned by `angle` radians around `c`.
    pub fn rotate(self, c: P, angle: f64) -> P {
        if angle == 0.0 {
            return self;
        }
        let (s, k) = angle.sin_cos();
        let d = self - c;
        p(d.x * k - d.y * s + c.x, d.x * s + d.y * k + c.y)
    }
}

/// A rectangle; the width and height are never negative.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct R {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub const fn r(x: f64, y: f64, w: f64, h: f64) -> R {
    R { x, y, w, h }
}

impl R {
    pub fn of(a: P, b: P) -> R {
        r(
            a.x.min(b.x),
            a.y.min(b.y),
            (a.x - b.x).abs(),
            (a.y - b.y).abs(),
        )
    }

    pub fn around(points: impl IntoIterator<Item = P>) -> Option<R> {
        let mut it = points.into_iter();
        let first = it.next()?;
        let (mut lo, mut hi) = (first, first);
        for q in it {
            lo = p(lo.x.min(q.x), lo.y.min(q.y));
            hi = p(hi.x.max(q.x), hi.y.max(q.y));
        }
        Some(R::of(lo, hi))
    }

    pub fn min(&self) -> P {
        p(self.x, self.y)
    }

    pub fn max(&self) -> P {
        p(self.x + self.w, self.y + self.h)
    }

    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    pub fn center(&self) -> P {
        p(self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn corners(&self) -> [P; 4] {
        [
            p(self.x, self.y),
            p(self.right(), self.y),
            p(self.right(), self.bottom()),
            p(self.x, self.bottom()),
        ]
    }

    /// The point at `t` of the width and height.
    pub fn at(&self, t: P) -> P {
        p(self.x + self.w * t.x, self.y + self.h * t.y)
    }

    pub fn grow(&self, d: f64) -> R {
        r(
            self.x - d,
            self.y - d,
            (self.w + 2.0 * d).max(0.0),
            (self.h + 2.0 * d).max(0.0),
        )
    }

    pub fn shift(&self, d: P) -> R {
        r(self.x + d.x, self.y + d.y, self.w, self.h)
    }

    pub fn contains(&self, q: P) -> bool {
        q.x >= self.x && q.x <= self.right() && q.y >= self.y && q.y <= self.bottom()
    }

    pub fn holds(&self, o: &R) -> bool {
        o.x >= self.x && o.y >= self.y && o.right() <= self.right() && o.bottom() <= self.bottom()
    }

    pub fn meets(&self, o: &R) -> bool {
        self.x <= o.right() && o.x <= self.right() && self.y <= o.bottom() && o.y <= self.bottom()
    }

    pub fn union(&self, o: &R) -> R {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        r(
            x,
            y,
            self.right().max(o.right()) - x,
            self.bottom().max(o.bottom()) - y,
        )
    }

    /// What it covers when turned by `angle` around its middle.
    pub fn turned(&self, angle: f64) -> R {
        if angle == 0.0 {
            return *self;
        }
        let c = self.center();
        R::around(self.corners().map(|q| q.rotate(c, angle))).unwrap_or(*self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    M(P),
    L(P),
    Q(P, P),
    C(P, P, P),
    Z,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path(pub Vec<Seg>);

impl Path {
    pub fn new() -> Path {
        Path::default()
    }

    pub fn m(&mut self, x: f64, y: f64) -> &mut Path {
        self.0.push(Seg::M(p(x, y)));
        self
    }

    pub fn l(&mut self, x: f64, y: f64) -> &mut Path {
        self.0.push(Seg::L(p(x, y)));
        self
    }

    pub fn q(&mut self, x1: f64, y1: f64, x: f64, y: f64) -> &mut Path {
        self.0.push(Seg::Q(p(x1, y1), p(x, y)));
        self
    }

    pub fn c(&mut self, x1: f64, y1: f64, x2: f64, y2: f64, x: f64, y: f64) -> &mut Path {
        self.0.push(Seg::C(p(x1, y1), p(x2, y2), p(x, y)));
        self
    }

    pub fn z(&mut self) -> &mut Path {
        self.0.push(Seg::Z);
        self
    }

    fn last(&self) -> P {
        let mut start = P::default();
        let mut at = P::default();
        for s in &self.0 {
            match *s {
                Seg::M(a) => {
                    start = a;
                    at = a;
                }
                Seg::L(a) | Seg::Q(_, a) | Seg::C(_, _, a) => at = a,
                Seg::Z => at = start,
            }
        }
        at
    }

    /// The arc of an SVG path (`A`), as curves. `turn` is in degrees.
    #[allow(clippy::too_many_arguments)]
    pub fn arc(
        &mut self,
        rx: f64,
        ry: f64,
        turn: f64,
        large: bool,
        sweep: bool,
        x: f64,
        y: f64,
    ) -> &mut Path {
        let from = self.last();
        let to = p(x, y);
        let (mut rx, mut ry) = (rx.abs(), ry.abs());
        if rx < 1e-9 || ry < 1e-9 || from.dist(to) < 1e-9 {
            return self.l(x, y);
        }
        let phi = turn.to_radians();
        let d = ((from - to) * 0.5).rotate(P::default(), -phi);
        let lambda = (d.x / rx).powi(2) + (d.y / ry).powi(2);
        if lambda > 1.0 {
            rx *= lambda.sqrt();
            ry *= lambda.sqrt();
        }
        let num = (rx * ry).powi(2) - (rx * d.y).powi(2) - (ry * d.x).powi(2);
        let den = (rx * d.y).powi(2) + (ry * d.x).powi(2);
        let k = (num / den).max(0.0).sqrt() * if large == sweep { -1.0 } else { 1.0 };
        let c1 = p(k * rx * d.y / ry, -k * ry * d.x / rx);
        let c = c1.rotate(P::default(), phi) + (from + to) * 0.5;
        let a0 = ((d.y - c1.y) / ry).atan2((d.x - c1.x) / rx);
        let a1 = ((-d.y - c1.y) / ry).atan2((-d.x - c1.x) / rx);
        let mut da = a1 - a0;
        let full = std::f64::consts::TAU;
        if sweep && da < 0.0 {
            da += full;
        } else if !sweep && da > 0.0 {
            da -= full;
        }
        let n = (da.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0) as usize;
        let step = da / n as f64;
        let h = 4.0 / 3.0 * (step / 4.0).tan();
        let on = |a: f64| c + p(rx * a.cos(), ry * a.sin()).rotate(P::default(), phi);
        let tan = |a: f64| p(-rx * a.sin(), ry * a.cos()).rotate(P::default(), phi);
        for i in 0..n {
            let (s, e) = (a0 + step * i as f64, a0 + step * (i + 1) as f64);
            let end = if i + 1 == n { to } else { on(e) };
            self.0
                .push(Seg::C(on(s) + tan(s) * h, end - tan(e) * h, end));
        }
        self
    }

    pub fn rect(b: R) -> Path {
        Path::poly(&b.corners(), true)
    }

    pub fn poly(points: &[P], close: bool) -> Path {
        let mut path = Path::new();
        for (i, q) in points.iter().enumerate() {
            path.0.push(if i == 0 { Seg::M(*q) } else { Seg::L(*q) });
        }
        if close {
            path.z();
        }
        path
    }

    pub fn ellipse(b: R) -> Path {
        const K: f64 = 0.552_284_749_8;
        let c = b.center();
        let (rx, ry) = (b.w / 2.0, b.h / 2.0);
        let mut path = Path::new();
        path.m(c.x + rx, c.y)
            .c(
                c.x + rx,
                c.y + ry * K,
                c.x + rx * K,
                c.y + ry,
                c.x,
                c.y + ry,
            )
            .c(
                c.x - rx * K,
                c.y + ry,
                c.x - rx,
                c.y + ry * K,
                c.x - rx,
                c.y,
            )
            .c(
                c.x - rx,
                c.y - ry * K,
                c.x - rx * K,
                c.y - ry,
                c.x,
                c.y - ry,
            )
            .c(
                c.x + rx * K,
                c.y - ry,
                c.x + rx,
                c.y - ry * K,
                c.x + rx,
                c.y,
            )
            .z();
        path
    }

    pub fn round_rect(b: R, rx: f64, ry: f64) -> Path {
        let (rx, ry) = (rx.min(b.w / 2.0).max(0.0), ry.min(b.h / 2.0).max(0.0));
        if rx < 1e-6 || ry < 1e-6 {
            return Path::rect(b);
        }
        let mut path = Path::new();
        path.m(b.x + rx, b.y)
            .l(b.right() - rx, b.y)
            .q(b.right(), b.y, b.right(), b.y + ry)
            .l(b.right(), b.bottom() - ry)
            .q(b.right(), b.bottom(), b.right() - rx, b.bottom())
            .l(b.x + rx, b.bottom())
            .q(b.x, b.bottom(), b.x, b.bottom() - ry)
            .l(b.x, b.y + ry)
            .q(b.x, b.y, b.x + rx, b.y)
            .z();
        path
    }

    pub fn map(&self, f: impl Fn(P) -> P) -> Path {
        Path(
            self.0
                .iter()
                .map(|s| match *s {
                    Seg::M(a) => Seg::M(f(a)),
                    Seg::L(a) => Seg::L(f(a)),
                    Seg::Q(a, b) => Seg::Q(f(a), f(b)),
                    Seg::C(a, b, c) => Seg::C(f(a), f(b), f(c)),
                    Seg::Z => Seg::Z,
                })
                .collect(),
        )
    }

    /// As lines no further than `tolerance` from the curves: each part with
    /// whether it is closed.
    pub fn flatten(&self, tolerance: f64) -> Vec<(Vec<P>, bool)> {
        let mut out: Vec<(Vec<P>, bool)> = Vec::new();
        let mut cur: Vec<P> = Vec::new();
        let mut start = P::default();
        let curve = |cur: &mut Vec<P>, a: P, b: P, c: P, d: P| {
            // the deviation from a chord falls with the square of the steps
            let dev = ((a - b * 2.0 + c).len()).max((b - c * 2.0 + d).len());
            let n = ((0.75 * dev / tolerance).sqrt().ceil()).clamp(1.0, 64.0) as usize;
            for i in 1..=n {
                let t = i as f64 / n as f64;
                let u = 1.0 - t;
                cur.push(
                    a * (u * u * u)
                        + b * (3.0 * u * u * t)
                        + c * (3.0 * u * t * t)
                        + d * (t * t * t),
                );
            }
        };
        for s in &self.0 {
            match *s {
                Seg::M(a) => {
                    if cur.len() > 1 {
                        out.push((std::mem::take(&mut cur), false));
                    }
                    cur.clear();
                    cur.push(a);
                    start = a;
                }
                Seg::Z => {
                    if cur.len() > 1 {
                        if cur.len() > 2 && cur[0].dist(cur[cur.len() - 1]) < 1e-9 {
                            cur.pop();
                        }
                        out.push((std::mem::take(&mut cur), true));
                    }
                    cur.clear();
                    cur.push(start);
                }
                Seg::L(a) => {
                    if cur.is_empty() {
                        cur.push(start);
                    }
                    cur.push(a);
                }
                Seg::Q(b, c) => {
                    let a = cur.last().copied().unwrap_or(start);
                    if cur.is_empty() {
                        cur.push(a);
                    }
                    curve(&mut cur, a, a.lerp(b, 2.0 / 3.0), c.lerp(b, 2.0 / 3.0), c);
                }
                Seg::C(b, c, d) => {
                    let a = cur.last().copied().unwrap_or(start);
                    if cur.is_empty() {
                        cur.push(a);
                    }
                    curve(&mut cur, a, b, c, d);
                }
            }
        }
        if cur.len() > 1 {
            out.push((cur, false));
        }
        out
    }

    pub fn bounds(&self) -> Option<R> {
        R::around(self.flatten(0.5).into_iter().flat_map(|(v, _)| v))
    }

    /// The `d` of an SVG path.
    pub fn svg(&self) -> String {
        use std::fmt::Write;
        let n = |v: f64| -> String {
            let v = (v * 100.0).round() / 100.0;
            if v == 0.0 {
                "0".into()
            } else {
                format!("{v}")
            }
        };
        let mut s = String::new();
        for seg in &self.0 {
            let _ = match *seg {
                Seg::M(a) => write!(s, "M{} {}", n(a.x), n(a.y)),
                Seg::L(a) => write!(s, "L{} {}", n(a.x), n(a.y)),
                Seg::Q(a, b) => write!(s, "Q{} {} {} {}", n(a.x), n(a.y), n(b.x), n(b.y)),
                Seg::C(a, b, c) => write!(
                    s,
                    "C{} {} {} {} {} {}",
                    n(a.x),
                    n(a.y),
                    n(b.x),
                    n(b.y),
                    n(c.x),
                    n(c.y)
                ),
                Seg::Z => write!(s, "Z"),
            };
        }
        s
    }
}

/// Red, green, blue and opacity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color(pub [u8; 4]);

impl Color {
    pub const BLACK: Color = Color([0, 0, 0, 255]);
    pub const WHITE: Color = Color([255, 255, 255, 255]);

    /// A CSS colour; `None` for "none", "transparent" and what is not one.
    pub fn parse(s: &str) -> Option<Color> {
        let s = s.trim();
        if let Some(h) = s.strip_prefix('#') {
            if !h.is_ascii() {
                return None;
            }
            let v = |i: usize, n: usize| -> Option<u8> {
                let part = h.get(i * n..(i + 1) * n)?;
                let x = u8::from_str_radix(part, 16).ok()?;
                Some(if n == 1 { x * 17 } else { x })
            };
            return match h.len() {
                3 => Some(Color([v(0, 1)?, v(1, 1)?, v(2, 1)?, 255])),
                4 => Some(Color([v(0, 1)?, v(1, 1)?, v(2, 1)?, v(3, 1)?])),
                6 => Some(Color([v(0, 2)?, v(1, 2)?, v(2, 2)?, 255])),
                8 => Some(Color([v(0, 2)?, v(1, 2)?, v(2, 2)?, v(3, 2)?])),
                _ => None,
            };
        }
        let low = s.to_ascii_lowercase();
        if let Some(args) = low
            .strip_prefix("rgba(")
            .or_else(|| low.strip_prefix("rgb("))
            .and_then(|a| a.strip_suffix(')'))
        {
            let part = |t: &str, full: f64| -> Option<f64> {
                match t.strip_suffix('%') {
                    Some(t) => Some(t.trim().parse::<f64>().ok()? / 100.0 * full),
                    None => t.parse().ok(),
                }
            };
            let v: Vec<&str> = args
                .split([',', ' ', '/'])
                .filter(|t| !t.is_empty())
                .collect();
            if v.len() < 3 {
                return None;
            }
            let a = match v.get(3) {
                Some(t) => part(t, 1.0)? * 255.0,
                None => 255.0,
            };
            return Some(Color([
                part(v[0], 255.0)?.round() as u8,
                part(v[1], 255.0)?.round() as u8,
                part(v[2], 255.0)?.round() as u8,
                a.round() as u8,
            ]));
        }
        let hex = match low.as_str() {
            "black" => 0x000000,
            "white" => 0xffffff,
            "red" => 0xff0000,
            "green" => 0x008000,
            "lime" => 0x00ff00,
            "blue" => 0x0000ff,
            "yellow" => 0xffff00,
            "orange" => 0xffa500,
            "purple" => 0x800080,
            "gray" | "grey" => 0x808080,
            "lightgray" | "lightgrey" => 0xd3d3d3,
            "darkgray" | "darkgrey" => 0xa9a9a9,
            "silver" => 0xc0c0c0,
            "maroon" => 0x800000,
            "navy" => 0x000080,
            "teal" => 0x008080,
            "olive" => 0x808000,
            "aqua" | "cyan" => 0x00ffff,
            "fuchsia" | "magenta" => 0xff00ff,
            "pink" => 0xffc0cb,
            "brown" => 0xa52a2a,
            "gold" => 0xffd700,
            "violet" => 0xee82ee,
            "indigo" => 0x4b0082,
            "crimson" => 0xdc143c,
            "tomato" => 0xff6347,
            "salmon" => 0xfa8072,
            "coral" => 0xff7f50,
            "khaki" => 0xf0e68c,
            "beige" => 0xf5f5dc,
            "ivory" => 0xfffff0,
            "lavender" => 0xe6e6fa,
            "turquoise" => 0x40e0d0,
            "skyblue" => 0x87ceeb,
            "lightblue" => 0xadd8e6,
            "lightgreen" => 0x90ee90,
            "lightyellow" => 0xffffe0,
            "darkblue" => 0x00008b,
            "darkgreen" => 0x006400,
            "darkred" => 0x8b0000,
            "steelblue" => 0x4682b4,
            "royalblue" => 0x4169e1,
            "dodgerblue" => 0x1e90ff,
            "whitesmoke" => 0xf5f5f5,
            _ => return None,
        };
        Some(Color([(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255]))
    }

    pub fn fade(self, opacity: f64) -> Color {
        let mut c = self;
        c.0[3] = (c.0[3] as f64 * opacity.clamp(0.0, 1.0)).round() as u8;
        c
    }

    /// `#rrggbb`, without the opacity.
    pub fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.0[0], self.0[1], self.0[2])
    }

    pub fn opacity(self) -> f64 {
        self.0[3] as f64 / 255.0
    }

    /// For a dark canvas, as Excalidraw and draw.io show a diagram there:
    /// `invert(93%) hue-rotate(180deg)`.
    pub fn dark(self) -> Color {
        let inv = |v: u8| {
            let v = v as f64 / 255.0;
            v * (1.0 - 0.93) + (1.0 - v) * 0.93
        };
        let (r, g, b) = (inv(self.0[0]), inv(self.0[1]), inv(self.0[2]));
        // the matrix of hue-rotate(180deg)
        let nr = -0.574 * r + 1.43 * g + 0.144 * b;
        let ng = 0.426 * r + 0.43 * g + 0.144 * b;
        let nb = 0.426 * r + 1.43 * g - 0.856 * b;
        let q = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Color([q(nr), q(ng), q(nb), self.0[3]])
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fill {
    pub color: Color,
    /// The colour at the end of a gradient, and the points it runs between.
    pub to: Option<(Color, P, P)>,
}

impl From<Color> for Fill {
    fn from(color: Color) -> Fill {
        Fill { color, to: None }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub color: Color,
    pub width: f64,
    /// Lengths of dashes and gaps in turn; none for a solid line.
    pub dash: Vec<f64>,
    /// The ends are round, those of the dashes too.
    pub round: bool,
}

impl Line {
    pub fn solid(color: Color, width: f64) -> Line {
        Line {
            color,
            width,
            dash: Vec::new(),
            round: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Align {
    Start,
    #[default]
    Middle,
    End,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Face {
    /// Excalidraw's handwriting.
    Hand,
    #[default]
    Sans,
    Serif,
    Mono,
}

/// Text in one style. A line ends at `\n`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub size: f64,
    pub face: Face,
    pub color: Option<Color>,
    pub background: Option<Color>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// How its line is aligned, when not as the whole text.
    pub align: Option<Align>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub spans: Vec<Span>,
    pub color: Color,
    /// The box the text is aligned in, before turning.
    pub area: R,
    pub h: Align,
    pub v: Align,
    /// Lines wrap at the width of the box.
    pub wrap: bool,
    /// Nothing is drawn outside the box.
    pub clip: bool,
    /// The height of a line, times the size of its text.
    pub line_height: f64,
    /// Turned by this (radians) around `pivot`.
    pub angle: f64,
    pub pivot: P,
    /// Behind the text.
    pub background: Option<Color>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Path {
        path: Path,
        fill: Option<Fill>,
        line: Option<Line>,
    },
    /// The lines of a hand-drawn fill, and the shape they fill: from far
    /// away the shape is drawn in a lighter colour instead.
    Hatch {
        lines: Path,
        shape: Path,
        color: Color,
        width: f64,
        gap: f64,
    },
    Text(Text),
    Image {
        area: R,
        angle: f64,
        flip: (bool, bool),
        opacity: f64,
        /// The part of the picture that shows, as shares of its size.
        crop: R,
        /// The file of the picture: PNG, JPEG, GIF, WebP or SVG.
        data: Arc<Vec<u8>>,
        keep_aspect: bool,
    },
}

impl Item {
    pub fn fill(path: Path, color: Color) -> Item {
        Item::Path {
            path,
            fill: Some(color.into()),
            line: None,
        }
    }

    pub fn line(path: Path, line: Line) -> Item {
        Item::Path {
            path,
            fill: None,
            line: Some(line),
        }
    }
}

/// The distance from `q` to the line from `a` to `b`.
pub fn segment_distance(q: P, a: P, b: P) -> f64 {
    let d = b - a;
    let l = d.dot(d);
    let t = if l < 1e-12 {
        0.0
    } else {
        ((q - a).dot(d) / l).clamp(0.0, 1.0)
    };
    q.dist(a + d * t)
}

/// Whether `q` is inside the polygon (even-odd).
pub fn inside(q: P, poly: &[P]) -> bool {
    let mut odd = false;
    let mut j = poly.len().wrapping_sub(1);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a.y > q.y) != (b.y > q.y) && q.x < (b.x - a.x) * (q.y - a.y) / (b.y - a.y) + a.x {
            odd = !odd;
        }
        j = i;
    }
    odd
}

/// Where the lines `a`-`b` and `c`-`d` cross, within both.
pub fn crossing(a: P, b: P, c: P, d: P) -> Option<P> {
    let (u, v) = (b - a, d - c);
    let den = u.cross(v);
    if den.abs() < 1e-12 {
        return None;
    }
    let s = (c - a).cross(v) / den;
    let t = (c - a).cross(u) / den;
    let ok = -1e-9..=1.0 + 1e-9;
    (ok.contains(&s) && ok.contains(&t)).then(|| a + u * s)
}

/// The point halfway along a line of several points, and the part it is on.
pub fn halfway(points: &[P]) -> (P, usize) {
    along(points, 0.5)
}

/// The point at share `t` of the length of `points`, and the part it is on.
pub fn along(points: &[P], t: f64) -> (P, usize) {
    let total: f64 = points.windows(2).map(|w| w[0].dist(w[1])).sum();
    let mut left = total * t;
    for (i, w) in points.windows(2).enumerate() {
        let d = w[0].dist(w[1]);
        if left <= d && d > 0.0 {
            return (w[0].lerp(w[1], left / d), i);
        }
        left -= d;
    }
    (
        points.last().copied().unwrap_or_default(),
        points.len().saturating_sub(2),
    )
}

/// Cuts a line into dashes.
pub fn dashes(points: &[P], closed: bool, pattern: &[f64]) -> Vec<Vec<P>> {
    let total: f64 = pattern.iter().sum();
    if pattern.is_empty() || !total.is_finite() || total <= 1e-3 {
        return vec![points.to_vec()];
    }
    let mut out = Vec::new();
    let mut i = 0;
    let mut left = pattern[0].max(0.0);
    let mut on = true;
    let mut cur = points.first().map(|q| vec![*q]).unwrap_or_default();
    let ends = if closed {
        points.first().copied()
    } else {
        None
    };
    let mut last = match points.first() {
        Some(q) => *q,
        None => return out,
    };
    for &q in points[1..].iter().chain(ends.iter()) {
        let mut d = last.dist(q);
        while d > left {
            let at = last.lerp(q, left / d);
            if on {
                cur.push(at);
                out.push(std::mem::take(&mut cur));
                if out.len() > 20_000 {
                    return out;
                }
            } else {
                cur = vec![at];
            }
            on = !on;
            d -= left;
            last = at;
            i = (i + 1) % pattern.len();
            left = pattern[i].max(1e-3);
        }
        left -= d;
        last = q;
        if on {
            cur.push(q);
        }
    }
    if on && cur.len() > 1 {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours() {
        assert_eq!(Color::parse("#f80"), Some(Color([255, 136, 0, 255])));
        assert_eq!(Color::parse("#11223380"), Some(Color([17, 34, 51, 128])));
        assert_eq!(Color::parse("rgb(1, 2,3)"), Some(Color([1, 2, 3, 255])));
        assert_eq!(
            Color::parse("rgba(1 2 3 / 50%)"),
            Some(Color([1, 2, 3, 128]))
        );
        assert_eq!(Color::parse("none"), None);
        assert_eq!(Color::parse("#žž"), None);
        // the near-black of Excalidraw is near white on a dark canvas
        assert!(Color::parse("#1e1e1e").unwrap().dark().0[0] > 200);
    }

    #[test]
    fn arcs_end_where_they_should() {
        let mut path = Path::new();
        path.m(0.0, 10.0)
            .arc(10.0, 10.0, 0.0, false, true, 10.0, 0.0)
            .arc(10.0, 10.0, 0.0, false, true, 20.0, 10.0);
        let b = path.bounds().unwrap();
        assert!((b.y).abs() < 0.1 && (b.h - 10.0).abs() < 0.1, "{b:?}");
        assert!((b.w - 20.0).abs() < 0.1);
    }

    #[test]
    fn dashes_cover_the_line() {
        let d = dashes(&[p(0.0, 0.0), p(10.0, 0.0)], false, &[3.0, 2.0]);
        assert_eq!(d.len(), 2);
        assert_eq!(d[1], vec![p(5.0, 0.0), p(8.0, 0.0)]);
        assert_eq!(dashes(&[p(0.0, 0.0), p(1.0, 0.0)], false, &[0.0]).len(), 1);
    }
}
