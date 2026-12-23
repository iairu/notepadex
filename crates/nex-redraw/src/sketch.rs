//! What the formats have in common.

use nex_diagram::geom::{inside, segment_distance, Align, Color, Face, Item, Span, P, R};
use nex_diagram::model::Fonts;
use nex_diagram::text;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Dash {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

/// A line or an outline of a drawing.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub points: Vec<P>,
    pub closed: bool,
    pub stroke: Option<Color>,
    pub fill: Option<Color>,
    pub width: f64,
    pub dash: Dash,
}

/// Words in a drawing, at their own place.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub text: String,
    pub rect: R,
    pub size: f64,
    pub align: Align,
    pub color: Color,
}

/// A shape only its own format has a name for, as lines.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawing {
    pub strokes: Vec<Stroke>,
    /// Where these are, the text of the shape is only what they say.
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Form {
    Rect,
    Rounded,
    Ellipse,
    Diamond,
    /// Words without a border.
    Text,
    Note,
    /// A stick figure with its name below.
    Actor,
    /// The text is in it, this on its tab.
    Package(String),
    Cube,
    /// It holds what lies in it; the text is its title.
    Frame,
    /// The text is the title, these are below it.
    Class(Vec<String>),
    Image(Arc<Vec<u8>>),
    Drawing(Drawing),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub id: String,
    pub form: Form,
    /// The box before turning.
    pub rect: R,
    pub angle: f64,
    pub text: String,
    pub stroke: Option<Color>,
    pub fill: Option<Color>,
    /// 1 is the width a new shape has in its format.
    pub width: f64,
    pub dash: Dash,
    pub ink: Color,
    pub size: f64,
    pub h: Align,
    pub v: Align,
    pub wrap: bool,
    pub link: Option<String>,
    /// From the innermost to the outermost.
    pub groups: Vec<String>,
    /// 0 to 1.
    pub opacity: f64,
    /// The line these words belong to, beside its label.
    pub of_line: Option<String>,
}

impl Shape {
    pub fn new(id: impl Into<String>, form: Form, rect: R) -> Shape {
        Shape {
            id: id.into(),
            form,
            rect,
            angle: 0.0,
            text: String::new(),
            stroke: Some(Color::BLACK),
            fill: None,
            width: 1.0,
            dash: Dash::Solid,
            ink: Color::BLACK,
            size: 14.0,
            h: Align::Middle,
            v: Align::Middle,
            wrap: true,
            link: None,
            groups: Vec::new(),
            opacity: 1.0,
            of_line: None,
        }
    }

    /// Words alone.
    pub fn words(id: impl Into<String>, text: String, rect: R, size: f64) -> Shape {
        Shape {
            text,
            stroke: None,
            size,
            wrap: false,
            ..Shape::new(id, Form::Text, rect)
        }
    }

    pub fn is_frame(&self) -> bool {
        self.form == Form::Frame
    }

    pub fn is_upright(&self) -> bool {
        self.angle.abs() < 0.01
    }

    /// The outline, turned.
    pub fn outline(&self) -> Vec<P> {
        let b = self.rect;
        if let Form::Drawing(d) = &self.form {
            // its largest closed line, if that is about all of it
            // (what is drawn is turned already)
            let closed = d.strokes.iter().filter(|k| k.closed && k.points.len() > 2);
            let largest = closed
                .filter_map(|k| Some((k, R::around(k.points.iter().copied())?)))
                .filter(|(_, a)| a.w > b.w * 0.8 && a.h > b.h * 0.8)
                .max_by(|(_, a), (_, z)| (a.w * a.h).total_cmp(&(z.w * z.h)));
            if let Some((k, _)) = largest {
                return k.points.clone();
            }
        }
        let c = b.center();
        let mut v: Vec<P> = match &self.form {
            Form::Ellipse => (0..48)
                .map(|i| {
                    let a = f64::from(i) / 48.0 * std::f64::consts::TAU;
                    P {
                        x: c.x + b.w / 2.0 * a.cos(),
                        y: c.y + b.h / 2.0 * a.sin(),
                    }
                })
                .collect(),
            Form::Diamond => vec![
                P { x: c.x, y: b.y },
                P {
                    x: b.right(),
                    y: c.y,
                },
                P {
                    x: c.x,
                    y: b.bottom(),
                },
                P { x: b.x, y: c.y },
            ],
            _ => b.corners().to_vec(),
        };
        for q in &mut v {
            *q = q.rotate(c, self.angle);
        }
        v
    }

    /// The box around it, turned.
    pub fn bounds(&self) -> R {
        self.rect.turned(self.angle)
    }

    /// The distance from `q` to the outline.
    pub fn off(&self, q: P) -> f64 {
        let o = self.outline();
        (0..o.len())
            .map(|i| segment_distance(q, o[i], o[(i + 1) % o.len()]))
            .fold(f64::MAX, f64::min)
    }

    /// Where a line that comes from `near` and ends at `at` meets the
    /// outline.
    pub fn border(&self, near: P, at: P) -> P {
        let o = self.outline();
        let n = o.len();
        let sides = || (0..n).map(|i| (o[i], o[(i + 1) % n]));
        let nearest = sides()
            .map(|(a, b)| {
                let d = b - a;
                let t = ((at - a).dot(d) / d.dot(d).max(1e-9)).clamp(0.0, 1.0);
                a.lerp(b, t)
            })
            .min_by(|a, b| at.dist(*a).total_cmp(&at.dist(*b)))
            .unwrap_or(at);
        if nearest.dist(at) <= 2.0 {
            return nearest;
        }
        let reach = self.rect.w + self.rect.h + near.dist(at);
        let far = at + (at - near).unit() * reach;
        if !inside(near, &o) {
            let hit = sides()
                .filter_map(|(a, b)| nex_diagram::geom::crossing(near, far, a, b))
                .min_by(|a, b| near.dist(*a).total_cmp(&near.dist(*b)));
            // (a line that only grazes a corner far from its end is no use)
            if let Some(q) = hit.filter(|q| q.dist(at) < reach / 2.0) {
                return q;
            }
        }
        nearest
    }

    /// What this shape looks like, as lines.
    pub fn strokes(&self) -> Vec<Stroke> {
        let b = self.rect;
        let q = |x: f64, y: f64| P {
            x: b.x + x,
            y: b.y + y,
        };
        let line = |points: Vec<P>, closed: bool| Stroke {
            points,
            closed,
            stroke: self.stroke,
            fill: self.fill.filter(|_| closed),
            width: self.width,
            dash: self.dash,
        };
        let mut out = match &self.form {
            Form::Text | Form::Image(_) => Vec::new(),
            Form::Drawing(d) => return d.strokes.clone(),
            Form::Note => {
                let k = 12f64.min(b.w).min(b.h);
                vec![
                    line(
                        vec![
                            q(0.0, 0.0),
                            q(b.w - k, 0.0),
                            q(b.w, k),
                            q(b.w, b.h),
                            q(0.0, b.h),
                        ],
                        true,
                    ),
                    line(vec![q(b.w - k, 0.0), q(b.w - k, k), q(b.w, k)], false),
                ]
            }
            Form::Actor => {
                let (x, y) = (b.w / 30.0, b.h / 50.0);
                let at = |u: f64, v: f64| q(u * x, v * y);
                let head = (0..20)
                    .map(|i| {
                        let a = f64::from(i) / 20.0 * std::f64::consts::TAU;
                        at(15.0 + 5.0 * a.cos(), 5.0 + 5.0 * a.sin())
                    })
                    .collect();
                vec![
                    line(head, true),
                    line(vec![at(0.0, 15.0), at(30.0, 15.0)], false),
                    line(vec![at(15.0, 10.0), at(15.0, 30.0)], false),
                    line(vec![at(5.0, 50.0), at(15.0, 30.0), at(25.0, 50.0)], false),
                ]
            }
            Form::Package(_) => {
                let (w, h) = self.tab();
                vec![
                    line(
                        vec![
                            q(0.0, 0.0),
                            q(w, 0.0),
                            q(w, h),
                            q(b.w, h),
                            q(b.w, b.h),
                            q(0.0, b.h),
                        ],
                        true,
                    ),
                    line(vec![q(0.0, h), q(w, h)], false),
                ]
            }
            Form::Cube => {
                let k = 10f64.min(b.w).min(b.h);
                vec![
                    line(
                        vec![
                            q(0.0, k),
                            q(k, 0.0),
                            q(b.w, 0.0),
                            q(b.w, b.h - k),
                            q(b.w - k, b.h),
                            q(0.0, b.h),
                        ],
                        true,
                    ),
                    line(vec![q(0.0, k), q(b.w - k, k), q(b.w - k, b.h)], false),
                    line(vec![q(b.w - k, k), q(b.w, 0.0)], false),
                ]
            }
            _ => return vec![line(self.outline(), true)],
        };
        for q in out.iter_mut().flat_map(|s| &mut s.points) {
            *q = q.rotate(b.center(), self.angle);
        }
        out
    }

    /// The size of a package's tab.
    pub fn tab(&self) -> (f64, f64) {
        let lines = match &self.form {
            Form::Package(t) => t.lines().count().max(1),
            _ => 1,
        };
        let h = (lines as f64 * self.size * 1.25 + 5.0).min(self.rect.h / 2.0);
        (self.rect.w * 0.5, h)
    }

    /// The heights of a class's title and of what is below it.
    pub fn rows(&self) -> Vec<f64> {
        let Form::Class(below) = &self.form else {
            return vec![self.rect.h];
        };
        let need = |t: &str| t.lines().count().max(1) as f64 * self.size * 1.25 + 8.0;
        let mut v: Vec<f64> = std::iter::once(&self.text)
            .chain(below)
            .map(|t| need(t))
            .collect();
        let sum: f64 = v.iter().sum();
        if sum > self.rect.h {
            for h in &mut v {
                *h *= self.rect.h / sum;
            }
        } else if let Some(last) = v.last_mut() {
            *last += self.rect.h - sum;
        }
        v
    }

    /// All its words, one part below the other.
    pub fn all_text(&self) -> String {
        let mut out = self.text.clone();
        match &self.form {
            Form::Class(below) => {
                for s in below {
                    out.push_str("\n---\n");
                    out.push_str(s);
                }
            }
            Form::Package(title) if out.is_empty() => out.clone_from(title),
            Form::Package(title) if !title.is_empty() => out = format!("{title}\n---\n{out}"),
            _ => {}
        }
        out
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Head {
    #[default]
    None,
    Open,
    /// Filled or not.
    Triangle(bool),
    Diamond(bool),
    Circle(bool),
    Bar,
    Cross,
    One,
    Many,
    OneOrMany,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub id: String,
    pub points: Vec<P>,
    /// The shapes its ends are tied to.
    pub ends: [Option<String>; 2],
    pub heads: [Head; 2],
    pub label: String,
    pub size: f64,
    pub ink: Color,
    pub stroke: Color,
    pub width: f64,
    pub dash: Dash,
    /// Round through its points.
    pub curved: bool,
    /// A stroke of the pen.
    pub pen: bool,
    pub groups: Vec<String>,
    pub opacity: f64,
}

impl Line {
    pub fn new(id: impl Into<String>, points: Vec<P>) -> Line {
        Line {
            id: id.into(),
            points,
            ends: [None, None],
            heads: [Head::None, Head::None],
            label: String::new(),
            size: 12.0,
            ink: Color::BLACK,
            stroke: Color::BLACK,
            width: 1.0,
            dash: Dash::Solid,
            curved: false,
            pen: false,
            groups: Vec::new(),
            opacity: 1.0,
        }
    }

    pub fn is_tied(&self) -> bool {
        self.ends.iter().any(Option::is_some)
    }

    /// The first (or last) point and the one beside it.
    pub fn end(&self, k: usize) -> (P, P) {
        let n = self.points.len();
        if k == 0 {
            (self.points[0], self.points[1])
        } else {
            (self.points[n - 1], self.points[n - 2])
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Thing {
    Shape(Shape),
    Line(Line),
}

impl Thing {
    pub fn id(&self) -> &str {
        match self {
            Thing::Shape(s) => &s.id,
            Thing::Line(l) => &l.id,
        }
    }
}

/// A diagram, whichever format it is in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sketch {
    /// In the order they are painted.
    pub things: Vec<Thing>,
    /// When it is not white.
    pub background: Option<Color>,
    pub lost: Vec<String>,
}

impl Sketch {
    pub fn shapes(&self) -> impl Iterator<Item = &Shape> {
        self.things.iter().filter_map(|t| match t {
            Thing::Shape(s) => Some(s),
            Thing::Line(_) => None,
        })
    }

    pub fn lines(&self) -> impl Iterator<Item = &Line> {
        self.things.iter().filter_map(|t| match t {
            Thing::Line(l) => Some(l),
            Thing::Shape(_) => None,
        })
    }

    pub fn shape(&self, id: &str) -> Option<&Shape> {
        self.shapes().find(|s| s.id == id)
    }

    /// Notes that `n` things were left out.
    pub fn lose(&mut self, n: usize, one: &str, many: &str) {
        if n > 0 {
            self.lost
                .push(format!("{n} {}", if n == 1 { one } else { many }));
        }
    }

    /// Drops what cannot be drawn, and ties to shapes that are not there.
    pub(crate) fn tidy(&mut self) {
        self.things.retain(|t| match t {
            Thing::Shape(_) => true,
            Thing::Line(l) => l.points.len() > 1,
        });
        // draw.io keeps two ids for itself, and a line may have the id of a
        // shape in a canvas
        let new = |id: &str| matches!(id, "0" | "1").then(|| format!("shape-{id}"));
        let mut shapes = HashSet::new();
        for t in &mut self.things {
            if let Thing::Shape(s) = t {
                s.id = new(&s.id).unwrap_or(std::mem::take(&mut s.id));
                while !shapes.insert(s.id.clone()) {
                    s.id.push('+');
                }
            }
        }
        let mut lines = HashSet::new();
        let mut renamed = HashMap::new();
        for t in &mut self.things {
            if let Thing::Line(l) = t {
                let was = l.id.clone();
                for e in l.ends.iter_mut().flatten() {
                    *e = new(e).unwrap_or(std::mem::take(e));
                }
                while matches!(&*l.id, "0" | "1")
                    || shapes.contains(&l.id)
                    || !lines.insert(l.id.clone())
                {
                    l.id.push_str("-line");
                }
                renamed.insert(was, l.id.clone());
            }
        }
        for t in &mut self.things {
            if let Thing::Shape(s) = t {
                s.of_line = s.of_line.take().and_then(|l| renamed.get(&l).cloned());
            }
        }
        let ids: HashSet<String> = self.shapes().map(|s| s.id.clone()).collect();
        let lone: HashSet<String> = {
            let mut n = HashMap::<&String, usize>::new();
            for g in self.things.iter().flat_map(|t| match t {
                Thing::Shape(s) => &s.groups,
                Thing::Line(l) => &l.groups,
            }) {
                *n.entry(g).or_default() += 1;
            }
            let lone = n.into_iter().filter(|(_, n)| *n < 2);
            lone.map(|(g, _)| g.clone()).collect()
        };
        for t in &mut self.things {
            let groups = match t {
                Thing::Shape(s) => &mut s.groups,
                Thing::Line(l) => {
                    for e in &mut l.ends {
                        if e.as_ref().is_some_and(|e| !ids.contains(e)) {
                            *e = None;
                        }
                    }
                    &mut l.groups
                }
            };
            groups.retain(|g| !lone.contains(g));
        }
    }

    /// A shape that was taken apart for a format that has no name for it is
    /// a group: lines and words on a box without any. Puts the words into
    /// the box and drops the lines. Returns the boxes.
    pub(crate) fn gather(&mut self) -> HashSet<String> {
        let mut groups: HashMap<String, Vec<&Shape>> = HashMap::new();
        for s in self.shapes() {
            if let Some(g) = s.groups.first() {
                groups.entry(g.clone()).or_default().push(s);
            }
        }
        // what becomes part of which box, and the words of the boxes
        let mut part_of: HashMap<String, String> = HashMap::new();
        let mut texts: HashMap<String, String> = HashMap::new();
        let mut boxes: HashMap<String, (String, R)> = HashMap::new();
        for (g, all) in groups {
            let (mut words, rest): (Vec<&Shape>, Vec<&Shape>) =
                all.into_iter().partition(|s| s.form == Form::Text);
            let area = |s: &Shape| s.rect.w * s.rect.h;
            let largest = rest.iter().max_by(|a, b| area(a).total_cmp(&area(b)));
            let Some(body) = largest.filter(|_| !words.is_empty()) else {
                continue;
            };
            let b = body.bounds();
            let near = b.grow(30.0);
            let apart = rest.iter().any(|s| !s.text.is_empty() || s.is_frame())
                || rest.iter().any(|s| !near.contains(s.bounds().center()))
                || words.iter().any(|w| !near.contains(w.bounds().center()));
            if apart {
                continue;
            }
            words.sort_by(|a, b| {
                let y = (a.rect.y / 4.0)
                    .round()
                    .total_cmp(&(b.rect.y / 4.0).round());
                y.then(a.rect.x.total_cmp(&b.rect.x))
            });
            let lines: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
            texts.insert(body.id.clone(), lines.join("\n"));
            for s in words.iter().chain(&rest).filter(|s| s.id != body.id) {
                part_of.insert(s.id.clone(), body.id.clone());
            }
            boxes.insert(g, (body.id.clone(), near));
        }
        self.things.retain(|t| match t {
            Thing::Shape(s) => !part_of.contains_key(&s.id),
            Thing::Line(l) => {
                let on = l.groups.first().and_then(|g| boxes.get(g));
                let inside = |r: &R| l.points.iter().all(|q| r.contains(*q));
                l.heads != [Head::None; 2]
                    || !l.label.is_empty()
                    || !on.is_some_and(|(_, r)| inside(r))
            }
        });
        for t in &mut self.things {
            match t {
                Thing::Shape(s) => {
                    if let Some(text) = texts.get(&s.id) {
                        s.text = text.clone();
                    }
                }
                Thing::Line(l) => {
                    for e in l.ends.iter_mut().flatten() {
                        if let Some(b) = part_of.get(e) {
                            *e = b.clone();
                        }
                    }
                }
            }
        }
        texts.into_keys().collect()
    }

    /// Ties the loose ends of connectors to shapes no further than `reach`
    /// from them.
    pub(crate) fn tie(&mut self, reach: f64) {
        let shapes: Vec<Shape> = self.shapes().cloned().collect();
        for t in &mut self.things {
            let Thing::Line(l) = t else { continue };
            if l.pen {
                continue;
            }
            let was = l.ends.clone();
            for k in 0..2 {
                if l.ends[k].is_some() {
                    continue;
                }
                let at = l.end(k).0;
                l.ends[k] = shapes
                    .iter()
                    .filter(|s| s.bounds().grow(reach).contains(at))
                    .map(|s| (s.off(at), s.rect.w * s.rect.h, s))
                    .filter(|(d, ..)| *d <= reach)
                    // the nearest, and of those as near the smallest
                    .min_by(|a, b| {
                        a.0.round()
                            .total_cmp(&b.0.round())
                            .then(a.1.total_cmp(&b.1))
                    })
                    .map(|(.., s)| s.id.clone());
            }
            // a line across a shape is not a connector of it with itself
            let bare = l.heads == [Head::None; 2] && l.label.is_empty();
            if bare && l.ends[0].is_some() && l.ends[0] == l.ends[1] {
                l.ends = was;
            }
        }
    }

    /// The innermost frame around each thing: its place in `things`.
    pub(crate) fn frames(&self) -> Vec<Option<usize>> {
        let frames: Vec<(usize, R)> = self
            .things
            .iter()
            .enumerate()
            .filter_map(|(i, t)| match t {
                Thing::Shape(s) if s.is_frame() => Some((i, s.bounds())),
                _ => None,
            })
            .collect();
        self.things
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let b = match t {
                    Thing::Shape(s) => s.bounds(),
                    Thing::Line(l) => R::around(l.points.iter().copied()).unwrap_or_default(),
                };
                let area = |r: &R| r.w * r.h;
                frames
                    .iter()
                    .filter(|(k, f)| *k != i && f.grow(0.5).holds(&b))
                    // of two frames of one size, the later one is in the other
                    .filter(|(k, f)| area(f) > area(&b) || *k < i)
                    .min_by(|a, b| area(&a.1).total_cmp(&area(&b.1)).then(b.0.cmp(&a.0)))
                    .map(|(k, _)| *k)
            })
            .collect()
    }

    /// Makes text smaller where the font of the other format is wider, or
    /// its room is smaller, so that it stays in its shape.
    pub(crate) fn fit_text(&mut self, face: Face, line_height: f64, pad: f64, fonts: &Fonts) {
        for t in &mut self.things {
            let Thing::Shape(s) = t else { continue };
            let (kw, kh) = match s.form {
                Form::Rect | Form::Rounded | Form::Note | Form::Cube => (1.0, 1.0),
                Form::Ellipse => (0.7, 0.7),
                Form::Diamond => (0.5, 0.5),
                _ => continue,
            };
            if s.text.is_empty() {
                continue;
            }
            let room = (
                (s.rect.w * kw - 2.0 * pad).max(1.0),
                s.rect.h * kh - 2.0 * pad,
            );
            let least = s.size * 0.5;
            let mut size = s.size;
            while size > least {
                let span = Span {
                    text: s.text.clone(),
                    size,
                    face,
                    ..Span::default()
                };
                let wide = s
                    .text
                    .split_whitespace()
                    .map(|w| fonts.width(w, &span))
                    .fold(0.0, f64::max);
                let tall = text::measure(&span, line_height, Some(room.0), &**fonts).1;
                if tall <= room.1 + 0.5 && wide <= room.0 {
                    break;
                }
                size -= (s.size * 0.05).max(0.5);
            }
            if size > least {
                s.size = (size * 2.0).round() / 2.0;
            } else {
                s.size = least.max(8.0).min(s.size).round();
            }
        }
    }
}

/// The size of plain text.
pub fn text_size(text: &str, size: f64, face: Face, fonts: &Fonts) -> (f64, f64) {
    let span = Span {
        text: text.into(),
        size,
        face,
        ..Span::default()
    };
    text::measure(&span, 1.25, None, &**fonts)
}

/// A line with fewer points, no further than `off` from the first.
pub fn simpler(points: &[P], off: f64) -> Vec<P> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut todo = vec![(0, points.len() - 1)];
    while let Some((a, b)) = todo.pop() {
        let far = (a + 1..b)
            .map(|i| (segment_distance(points[i], points[a], points[b]), i))
            .max_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((_, i)) = far.filter(|(d, _)| *d > off) {
            keep[i] = true;
            todo.push((a, i));
            todo.push((i, b));
        }
    }
    let kept = points.iter().zip(keep).filter(|(_, k)| *k);
    kept.map(|(p, _)| *p).collect()
}

/// The lines of what draw.io draws, moved by `at`.
pub fn strokes_of(items: &[Item], at: P) -> Vec<Stroke> {
    let mut out = Vec::new();
    for item in items {
        let (path, fill, line) = match item {
            Item::Path { path, fill, line } => (path, fill.as_ref().map(|f| f.color), line),
            Item::Hatch { shape, color, .. } => (shape, Some(*color), &None),
            _ => continue,
        };
        for (points, closed) in path.flatten(0.5) {
            let moved: Vec<P> = points.iter().map(|q| *q + at).collect();
            out.push(Stroke {
                points: simpler(&moved, 0.4),
                closed,
                stroke: line.as_ref().map(|l| l.color),
                fill,
                width: line.as_ref().map_or(1.0, |l| l.width),
                dash: match line.as_ref().and_then(|l| Some((l.dash.first()?, l.width))) {
                    None => Dash::Solid,
                    Some((d, w)) if *d <= w * 1.5 => Dash::Dotted,
                    Some(_) => Dash::Dashed,
                },
            });
        }
    }
    out
}

/// Near black, the colour every format has its own of for a new shape.
pub fn is_black(c: Color) -> bool {
    c.0[..3].iter().all(|v| *v <= 0x22)
}

pub fn is_white(c: Color) -> bool {
    c.0[..3].iter().all(|v| *v >= 0xfe)
}

/// A colour that is neither grey, black nor white.
pub fn is_colorful(c: Color) -> bool {
    let v = &c.0[..3];
    let (lo, hi) = (v.iter().min(), v.iter().max());
    hi.zip(lo).is_some_and(|(h, l)| h - l > 12)
}

/// `c` on white paper, `share` of it.
pub fn on_white(c: Color, share: f64) -> Color {
    let a = share * c.opacity();
    let m = |v: u8| (f64::from(v) * a + 255.0 * (1.0 - a)).round() as u8;
    Color([m(c.0[0]), m(c.0[1]), m(c.0[2]), 255])
}
