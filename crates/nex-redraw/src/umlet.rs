//! UMLet's elements, which are described by text.

use crate::sketch::*;
use crate::Setting;
use nex_diagram::geom::{p, r, Align, Color, Face, Path, P, R};
use nex_umlet::relation::{self, Mark};
use nex_umlet::text::{markup, Fit, Props};
use nex_umlet::{draw, elements, file, pt, Diagram, Element, Look, Rgba};
use std::collections::HashMap;
use std::fmt::Write;

/// How far a relation's end may be off the element it is on.
const TOUCH: f64 = 4.0;
/// UMLet writes text of this size unless told otherwise.
const SIZE: f64 = draw::SIZE;
/// The height of an actor's figure, and where its name begins.
const ACTOR: (f64, f64, f64) = (42.0, 70.0, 80.0);

fn color(c: Rgba) -> Color {
    Color(c)
}

fn area(b: &nex_umlet::Rect) -> R {
    r(b.x, b.y, b.w, b.h)
}

fn align(a: draw::Align) -> Align {
    match a {
        draw::Align::Left => Align::Start,
        draw::Align::Center => Align::Middle,
        draw::Align::Right => Align::End,
    }
}

fn dash(d: draw::Dash) -> Dash {
    match d {
        draw::Dash::Solid => Dash::Solid,
        draw::Dash::Dashed => Dash::Dashed,
        draw::Dash::Dotted => Dash::Dotted,
    }
}

fn is_separator(l: &str) -> bool {
    matches!(l, "--" | "-" | "-." | "-..")
}

fn plain(lines: &[String]) -> String {
    let v: Vec<String> = lines
        .iter()
        .filter(|l| !is_separator(l))
        .map(|l| markup(l).0)
        .collect();
    v.join("\n").trim_matches('\n').trim_end().to_string()
}

fn head(m: Option<Mark>) -> Head {
    match m {
        None | Some(Mark::Socket) => Head::None,
        Some(Mark::Open) => Head::Open,
        Some(Mark::Triangle(f)) => Head::Triangle(f),
        Some(Mark::Diamond(f)) => Head::Diamond(f),
        Some(Mark::Crow | Mark::CrowCircle) => Head::Many,
        Some(Mark::CrowBar) => Head::OneOrMany,
        Some(Mark::ArrowBar) => Head::Open,
        Some(Mark::Bar) => Head::Bar,
        Some(Mark::TwoBars) => Head::One,
        Some(Mark::Cross) => Head::Cross,
        Some(Mark::SmallCircle | Mark::Circle | Mark::Plus) => Head::Circle(false),
    }
}

/// The words and lines `shapes` are drawn with, moved by `at`.
fn drawing(shapes: &[draw::Shape], at: P) -> Drawing {
    let mut out = Drawing::default();
    for s in shapes {
        match s {
            draw::Shape::Text(t) => {
                let b = draw::text_rect(t, Look::PRINT.measure);
                if !t.text.trim().is_empty() {
                    out.parts.push(Part {
                        text: t.text.clone(),
                        rect: area(&b).shift(at),
                        size: t.size,
                        align: align(t.align),
                        color: color(t.color),
                    });
                }
            }
            draw::Shape::Path { segs, fill, stroke } => {
                let mut path = Path::new();
                for s in segs {
                    match *s {
                        draw::Seg::Move(a) => path.m(a.x, a.y),
                        draw::Seg::Line(a) => path.l(a.x, a.y),
                        draw::Seg::Cubic(a, b, c) => path.c(a.x, a.y, b.x, b.y, c.x, c.y),
                        draw::Seg::Close => path.z(),
                    };
                }
                for (points, closed) in path.flatten(0.4) {
                    let moved: Vec<P> = points.iter().map(|q| *q + at).collect();
                    out.strokes.push(Stroke {
                        points: simpler(&moved, 0.3),
                        closed,
                        stroke: stroke.map(|s| color(s.color)),
                        fill: fill.map(|f| on_white(color(f), 1.0)),
                        width: stroke.map_or(1.0, |s| s.width),
                        dash: stroke.map_or(Dash::Solid, |s| dash(s.dash)),
                    });
                }
            }
        }
    }
    out
}

pub fn read(source: &str) -> Result<Sketch, String> {
    let d = file::parse(source)?;
    let look = Look {
        size: d.font_size(),
        ..Look::PRINT
    };
    let mut out = Sketch::default();
    for i in d.order() {
        let e = &d.elements[i];
        let id = format!("e{i}");
        let groups: Vec<String> = e.group().map(|g| format!("group{g}")).into_iter().collect();
        if e.is_relation() {
            for t in relation_of(e, &id, &look) {
                out.things.push(match t {
                    Thing::Line(l) => Thing::Line(Line {
                        groups: groups.clone(),
                        ..l
                    }),
                    Thing::Shape(s) => Thing::Shape(Shape {
                        groups: groups.clone(),
                        ..s
                    }),
                });
            }
            continue;
        }
        let s = simple(e, &id, &look).unwrap_or_else(|| {
            let at = p(e.rect.x, e.rect.y);
            let drawn = elements::draw(e, &look);
            let d = drawing(&drawn.shapes, at);
            let text = Props::parse(&e.text, elements::keys(e.kind()))
                .map_or(e.text.clone(), |p| {
                    p.lines.join("\n").trim_end().to_string()
                });
            let mut s = Shape::new(id.as_str(), Form::Drawing(d), area(&e.rect));
            s.text = text;
            s.size = look.size;
            s
        });
        out.things.push(Thing::Shape(Shape { groups, ..s }));
    }
    // frames and packages are behind what is in them
    out.things
        .sort_by_key(|t| !matches!(t, Thing::Shape(s) if s.is_frame()));
    out.tie(TOUCH);
    Ok(out)
}

/// An element that is a common shape with text in it.
fn simple(e: &Element, id: &str, look: &Look) -> Option<Shape> {
    if e.code.is_some() {
        return None;
    }
    let kind = match e.kind() {
        "Class" | "SimpleClass" => "UMLClass",
        "Note" => "UMLNote",
        "UseCase" => "UMLUseCase",
        "Package" => "UMLPackage",
        "Actor" => "UMLActor",
        "State" => "UMLState",
        k => k,
    };
    let props = Props::parse(&e.text, elements::keys(kind)).ok()?;
    if props.commands.is_some() || props.script.is_some() {
        return None;
    }
    let b = area(&e.rect);
    let mut s = Shape::new(id, Form::Rect, b);
    let fg = props.fg.map(color).filter(|c| c.0[3] > 0);
    s.stroke = Some(fg.unwrap_or(Color::BLACK));
    s.ink = fg.unwrap_or(Color::BLACK);
    s.fill = props
        .bg
        .filter(|c| c[3] > 0)
        .map(|c| on_white(color(c), 1.0));
    s.width = props.width.unwrap_or(1.0);
    if s.width == 0.0 {
        s.stroke = None;
        s.width = 1.0;
    }
    s.dash = props.dash.map_or(Dash::Solid, dash);
    s.size = props.size.unwrap_or(look.size);
    s.wrap = props.fit == Fit::Wrap;
    s.text = plain(&props.lines);
    let (mut h, mut v) = (Align::Middle, Align::Start);
    let special = props.value("type").filter(|t| !t.is_empty());
    match kind {
        "UMLClass" | "UMLGeneric" | "UMLObject"
            if special.is_none() && props.value("template").is_none_or(str::is_empty) =>
        {
            let mut parts = props.lines.split(|l| is_separator(l));
            let title = parts.next().unwrap_or_default();
            let below: Vec<String> = parts.map(plain).collect();
            if !below.is_empty() {
                s.text = plain(title);
                s.form = Form::Class(below);
            }
            if kind == "UMLObject" {
                v = Align::Middle;
            }
        }
        "UMLUseCase" => (s.form, v) = (Form::Ellipse, Align::Middle),
        "UMLState" if special.is_none() => (s.form, v) = (Form::Rounded, Align::Middle),
        "UMLNote" => (s.form, h) = (Form::Note, Align::Start),
        "Text" => {
            (s.form, h) = (Form::Text, Align::Start);
            s.stroke = None;
        }
        "UMLDeployment" => s.form = Form::Cube,
        "UMLFrame" => (s.form, h) = (Form::Frame, Align::Start),
        "UMLPackage" => {
            let (title, rest) = props.split_title();
            s.form = Form::Package(plain(&title));
            s.text = plain(&rest);
            v = Align::Middle;
        }
        "UMLActor" => {
            let k = s.size / 14.0;
            s.form = Form::Actor;
            s.rect = r(
                b.center().x - ACTOR.0 * k / 2.0,
                b.y,
                ACTOR.0 * k,
                ACTOR.1 * k,
            );
        }
        "UMLSpecialState" => match special.unwrap_or("decision") {
            "decision" => (s.form, v) = (Form::Diamond, Align::Middle),
            "initial" => {
                s.form = Form::Ellipse;
                s.text = String::new();
                s.fill = s.stroke;
            }
            _ => return None,
        },
        _ => return None,
    }
    s.h = props.halign.map_or(h, align);
    s.v = props.valign.map_or(v, align);
    Some(s)
}

/// A relation, and the words at its ends.
fn relation_of(e: &Element, id: &str, look: &Look) -> Vec<Thing> {
    let points: Vec<P> = relation::points(e).iter().map(|q| p(q.x, q.y)).collect();
    let mut l = Line::new(id, points);
    let (Ok((a, b, d)), Ok(props)) = (relation::ends(e), Props::parse(&e.text, &relation::KEYS))
    else {
        return vec![Thing::Line(l)];
    };
    l.heads = [head(a), head(b)];
    l.dash = dash(d);
    l.label = plain(&props.lines);
    l.width = props.width.unwrap_or(1.0);
    l.size = props.size.unwrap_or(look.size);
    if let Some(c) = props.fg.map(color).filter(|c| c.0[3] > 0) {
        l.stroke = c;
        l.ink = c;
    }
    let mut out = Vec::new();
    if let Ok(shapes) = relation::draw(e, look) {
        let words = drawing(&shapes, P::default()).parts;
        let own: Vec<&str> = l.label.lines().map(str::trim).collect();
        for (k, t) in words.into_iter().enumerate() {
            if !own.contains(&t.text.trim()) {
                out.push(Thing::Shape(Shape {
                    of_line: Some(id.into()),
                    ink: t.color,
                    ..Shape::words(format!("{id}-{k}"), t.text, t.rect, t.size)
                }));
            }
        }
    }
    out.insert(0, Thing::Line(l));
    out
}

/// A line of text, so that UMLet does not take it for a setting.
fn safe(line: &str) -> String {
    let setting = line.split_once('=').is_some_and(|(k, _)| {
        !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    });
    if setting || line.starts_with("//") || is_separator(line) {
        format!(" {line}")
    } else {
        line.to_string()
    }
}

fn lines(text: &str) -> String {
    text.lines().map(safe).collect::<Vec<_>>().join("\n")
}

fn whole(b: R) -> nex_umlet::Rect {
    nex_umlet::Rect::new(
        b.x.round(),
        b.y.round(),
        b.w.round().max(1.0),
        b.h.round().max(1.0),
    )
}

fn num(v: f64) -> String {
    ((v * 10.0).round() / 10.0).to_string()
}

/// The area inside a closed line.
fn surface(v: &[P]) -> f64 {
    let next = v.iter().cycle().skip(1);
    let sum: f64 = v.iter().zip(next).map(|(a, b)| a.x * b.y - b.x * a.y).sum();
    sum.abs() / 2.0
}

fn dash_name(d: Dash) -> Option<&'static str> {
    match d {
        Dash::Solid => None,
        Dash::Dashed => Some("."),
        Dash::Dotted => Some(".."),
    }
}

struct Writer<'a> {
    set: &'a Setting<'a>,
    /// From the bottom to the top.
    elements: Vec<Element>,
    groups: HashMap<String, usize>,
    extra: usize,
}

impl Writer<'_> {
    fn group(&mut self, groups: &[String]) -> Option<usize> {
        // UMLet has one group for an element: the outermost
        let g = groups.last()?;
        let n = self.groups.len() + 1;
        Some(*self.groups.entry(g.clone()).or_insert(n))
    }

    fn push(&mut self, id: &str, b: R, text: String, group: Option<usize>) {
        let mut e = Element::new(id, whole(b), &text);
        if let Some(g) = group {
            e.set_value("group", Some(&g.to_string()));
        }
        self.elements.push(e);
    }

    /// The settings of a shape, after its text.
    fn look(&self, s: &Shape, aligned: (Align, Align)) -> String {
        let mut t = String::new();
        let names = |a: Align, n: [&'static str; 3]| match a {
            Align::Start => n[0],
            Align::Middle => n[1],
            Align::End => n[2],
        };
        if s.h != aligned.0 {
            let _ = write!(t, "\nhalign={}", names(s.h, ["left", "center", "right"]));
        }
        if s.v != aligned.1 {
            let _ = write!(t, "\nvalign={}", names(s.v, ["top", "center", "bottom"]));
        }
        if s.wrap && !s.text.is_empty() {
            t.push_str("\nstyle=wordwrap");
        }
        // lines and words have one colour: where the ground has the colour
        // of the lines too, that of the words, which are to be read
        let words = !s.text.is_empty() && s.fill.is_some_and(|c| !is_white(c));
        let fg = if words { Some(s.ink) } else { s.stroke };
        let fg = fg.or(Some(s.ink)).filter(|c| !is_black(*c));
        if let Some(c) = fg {
            let _ = write!(t, "\nfg={}", c.hex());
        }
        if let Some(c) = s.fill.filter(|c| !is_white(*c)) {
            let _ = write!(t, "\nbg={}\ntransparency=0", on_white(c, 1.0).hex());
        }
        if s.form != Form::Text {
            if s.stroke.is_none() {
                t.push_str("\nlw=0");
            } else if (s.width - 1.0).abs() > 0.05 {
                let _ = write!(t, "\nlw={}", num(s.width));
            }
            if let Some(d) = dash_name(s.dash) {
                let _ = write!(t, "\nlt={d}");
            }
        }
        if (s.size - SIZE).abs() > 0.05 {
            let _ = write!(t, "\nfontsize={}", num(s.size));
        }
        t
    }

    fn words(&mut self, s: &Shape, group: Option<usize>) {
        let mut b = s.rect;
        let (w, h) = text_size(&s.text, s.size, Face::Sans, self.set.fonts);
        // UMLet leaves a margin around the words
        let (w, h) = (w + 14.0, h + 8.0);
        if !s.wrap && b.w < w {
            b.x -= match s.h {
                Align::Start => 5.0,
                Align::Middle => (w - b.w) / 2.0,
                Align::End => w - b.w - 5.0,
            };
            b.w = w;
        }
        if b.h < h {
            b.y -= (h - b.h) / 2.0;
            b.h = h;
        }
        let text = format!(
            "{}{}",
            lines(&s.text),
            self.look(s, (Align::Start, Align::Start))
        );
        self.push("Text", b, text, group);
    }

    fn shape(&mut self, s: &Shape) {
        let mut group = self.group(&s.groups);
        let centered = (Align::Middle, Align::Middle);
        let top = (Align::Middle, Align::Start);
        if !s.is_upright() && s.form != Form::Text {
            return self.lines(s, group);
        }
        let (id, aligned) = match &s.form {
            Form::Text => return self.words(s, group),
            Form::Rect | Form::Image(_) => ("UMLClass", top),
            Form::Rounded => ("UMLState", centered),
            Form::Ellipse => ("UMLUseCase", centered),
            Form::Diamond => ("UMLSpecialState", centered),
            Form::Note => ("UMLNote", (Align::Start, Align::Start)),
            Form::Cube => ("UMLDeployment", top),
            Form::Frame => {
                let plain = Shape {
                    h: Align::Middle,
                    v: Align::Start,
                    wrap: false,
                    ..s.clone()
                };
                let look = self.look(&plain, top);
                let title = lines(&s.text.replace('\n', " "));
                self.push("UMLFrame", s.rect, format!("{title}{look}"), group);
                return;
            }
            Form::Class(below) => {
                let mut t = lines(&s.text);
                for b in below {
                    t.push_str("\n--\n");
                    t.push_str(&lines(b));
                }
                let plain = Shape {
                    h: Align::Middle,
                    v: Align::Start,
                    wrap: false,
                    ..s.clone()
                };
                let look = self.look(&plain, top);
                self.push("UMLClass", s.rect, format!("{t}{look}"), group);
                return;
            }
            Form::Package(title) => {
                let t = format!("{}\n--\n{}", lines(title), lines(&s.text));
                let look = self.look(s, centered);
                self.push("UMLPackage", s.rect, format!("{t}{look}"), group);
                return;
            }
            Form::Actor => {
                // the figure is as large as its text says
                let k = s.size / 14.0;
                let (w, h) = text_size(&s.text, s.size, Face::Sans, self.set.fonts);
                let wide = (w + 20.0).max(ACTOR.0 * k + 8.0);
                let c = s.rect.center();
                let y = s.rect.bottom() - ACTOR.1 * k;
                let b = r(c.x - wide / 2.0, y, wide, ACTOR.2 * k + h + 8.0);
                let plain = Shape {
                    h: Align::Middle,
                    v: Align::Start,
                    wrap: false,
                    ..s.clone()
                };
                let look = self.look(&plain, top);
                self.push("UMLActor", b, format!("{}{look}", lines(&s.text)), group);
                return;
            }
            Form::Drawing(d) => {
                let words = !d.parts.is_empty() || !s.text.is_empty();
                if words && group.is_none() {
                    self.extra += 1;
                    group = self.group(&[format!("drawing {}", self.extra)]);
                }
                self.lines(s, group);
                for t in &d.parts {
                    let part = Shape {
                        h: t.align,
                        ink: t.color,
                        ..Shape::words("", t.text.clone(), t.rect, t.size)
                    };
                    self.words(&part, group);
                }
                return;
            }
        };
        let mut text = lines(&s.text);
        if s.form == Form::Diamond {
            text.push_str("\ntype=decision");
        }
        if text.is_empty() && matches!(s.form, Form::Image(_)) {
            text = "(picture)".into();
        }
        text.push_str(&self.look(s, aligned));
        self.push(id, s.rect, text, group);
    }

    /// A shape as drawing commands, and its words above it.
    fn lines(&mut self, s: &Shape, group: Option<usize>) {
        let strokes = s.strokes();
        let all = strokes.iter().flat_map(|k| k.points.iter().copied());
        let b = R::around(all).map_or(s.bounds(), |a| a.union(&s.bounds()));
        let b = area(&whole(b));
        let mut t = String::from("customelement=");
        for k in &strokes {
            let n = k.points.len();
            let q = |i: usize| k.points[i % n] - b.min();
            let mut look = String::new();
            // a white edge around a colour is not to be seen on paper
            let edge = k.stroke.filter(|c| !is_white(*c)).or(k.fill);
            let edge = edge.or(k.stroke).unwrap_or(Color::BLACK);
            if !is_black(edge) {
                let _ = write!(look, " fg={}", edge.hex());
            }
            if (k.width - 1.0).abs() > 0.05 {
                let _ = write!(look, " lw={}", num(k.width));
            }
            if let Some(d) = dash_name(k.dash) {
                let _ = write!(look, " lt={d}");
            }
            // UMLet fills boxes and ellipses, no other outlines
            let own = R::around(k.points.iter().copied()).unwrap_or_default();
            let corner = |q: &P| {
                let near = |a: f64, b: f64| (a - b).abs() < 0.6;
                (near(q.x, own.x) || near(q.x, own.right()))
                    && (near(q.y, own.y) || near(q.y, own.bottom()))
            };
            let cut = own.w * own.h - surface(&k.points);
            let boxed = k.closed
                && (n == 4 && k.points.iter().all(corner)
                    // corners that are hardly round
                    || k.fill.is_some() && cut < own.w * own.h * 0.04);
            let c = own.center();
            let round = k.closed
                && n > 8
                && k.points.iter().all(|q| {
                    let u = (q.x - c.x) / (own.w / 2.0).max(1e-6);
                    let v = (q.y - c.y) / (own.h / 2.0).max(1e-6);
                    (u.hypot(v) - 1.0).abs() < 0.08
                });
            if boxed || round {
                if let Some(f) = k.fill {
                    let _ = write!(look, " bg={} transparency=0", on_white(f, 1.0).hex());
                }
                let _ = write!(
                    t,
                    "\n{}({},{},{},{}){look}",
                    if boxed {
                        "drawRectangle"
                    } else {
                        "drawEllipse"
                    },
                    num(own.x - b.x),
                    num(own.y - b.y),
                    num(own.w),
                    num(own.h)
                );
                continue;
            }
            for i in 0..if k.closed { n } else { n - 1 } {
                let (a, z) = (q(i), q(i + 1));
                let _ = write!(
                    t,
                    "\ndrawLine({},{},{},{}){look}",
                    num(a.x),
                    num(a.y),
                    num(z.x),
                    num(z.y)
                );
            }
        }
        self.push("Text", b, t, group);
        let parts = matches!(&s.form, Form::Drawing(d) if !d.parts.is_empty());
        if !s.text.is_empty() && !parts {
            let words = Shape {
                form: Form::Text,
                stroke: None,
                fill: None,
                angle: 0.0,
                rect: s.bounds(),
                ..s.clone()
            };
            self.words(&words, group);
        }
    }

    fn line(&mut self, l: &Line, s: &Sketch) {
        let n = l.points.len();
        let mut points = l.points.clone();
        for k in 0..2 {
            let Some(shape) = l.ends[k].as_ref().and_then(|id| s.shape(id)) else {
                continue;
            };
            // UMLet has no other ties than that the end is on the element
            let (at, near) = l.end(k);
            points[if k == 0 { 0 } else { n - 1 }] = shape.border(near, at);
        }
        let line = dash_name(l.dash).unwrap_or("-");
        let mut text = lines(&l.label);
        let _ = write!(
            text,
            "{}lt={}{line}{}",
            if text.is_empty() { "" } else { "\n" },
            mark(l.heads[0], true),
            mark(l.heads[1], false)
        );
        if !is_black(l.stroke) {
            let _ = write!(text, "\nfg={}", l.stroke.hex());
        }
        if (l.width - 1.0).abs() > 0.05 {
            let _ = write!(text, "\nlw={}", num(l.width));
        }
        if !l.label.is_empty() && (l.size - SIZE).abs() > 0.05 {
            let _ = write!(text, "\nfontsize={}", num(l.size));
        }
        if let Some(g) = self.group(&l.groups) {
            let _ = write!(text, "\ngroup={g}");
        }
        let points: Vec<nex_umlet::Pt> = points
            .iter()
            .map(|q| pt(q.x.round(), q.y.round()))
            .collect();
        self.elements.push(Element::relation(&text, &points));
    }
}

fn mark(h: Head, start: bool) -> &'static str {
    let (a, b) = match h {
        Head::None => ("", ""),
        Head::Open => ("<", ">"),
        Head::Triangle(false) => ("<<", ">>"),
        Head::Triangle(true) => ("<<<", ">>>"),
        Head::Diamond(false) => ("<<<<", ">>>>"),
        Head::Diamond(true) => ("<<<<<", ">>>>>"),
        Head::Circle(_) => ("()", "()"),
        Head::Bar => ("|", "|"),
        Head::Cross => ("x", "x"),
        Head::One => ("||", "||"),
        Head::Many => (">", "<"),
        Head::OneOrMany => (">|", "|<"),
    };
    if start {
        a
    } else {
        b
    }
}

pub fn write(s: &mut Sketch, set: &Setting) -> String {
    s.fit_text(Face::Sans, 1.25, 4.0, set.fonts);
    let mut w = Writer {
        set,
        elements: Vec::new(),
        groups: HashMap::new(),
        extra: 0,
    };
    let mut pictures = 0;
    for t in &s.things {
        match t {
            Thing::Shape(sh) => {
                pictures += usize::from(matches!(sh.form, Form::Image(_)));
                w.shape(sh);
            }
            Thing::Line(l) => w.line(l, s),
        }
    }
    let links = s.shapes().filter(|s| s.link.is_some()).count();
    s.lose(pictures, "picture", "pictures");
    s.lose(links, "link", "links");
    // the first element of a file is on top
    w.elements.reverse();
    let mut d = Diagram::default();
    d.elements = w.elements;
    d.to_xml()
}
