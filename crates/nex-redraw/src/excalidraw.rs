//! Excalidraw's elements.

use crate::sketch::*;
use crate::Setting;
use base64::Engine;
use nex_diagram::excalidraw::{sniff, Scene, EMPTY};
use nex_diagram::geom::{p, r, Align, Color, Face, Item, Span, P, R};
use nex_diagram::json::{self, obj, J};
use nex_diagram::model::{random, End, Model};
use nex_diagram::text;
use std::collections::{HashMap, HashSet};

/// Excalidraw draws lines twice as wide as the others do.
const WIDTH: f64 = 2.0;
/// The pen draws that much wider than a line of the same width.
const PEN: f64 = 4.0;
const FRAME: &str = "#bbb";
/// Its handwriting, and the height of its lines.
const HAND: f64 = 5.0;
const LINE: f64 = 1.25;

fn paint(j: &J, key: &str) -> Option<Color> {
    j.str(key).and_then(Color::parse).filter(|c| c.0[3] > 0)
}

fn align(j: &J) -> (Align, Align) {
    let one = |k: &str| match j.str(k) {
        Some("left" | "top") => Align::Start,
        Some("right" | "bottom") => Align::End,
        _ => Align::Middle,
    };
    (one("textAlign"), one("verticalAlign"))
}

pub fn read(source: &str, set: &Setting) -> Result<Sketch, String> {
    let scene = Scene::parse(source, set.fonts.clone())?;
    let mut out = Sketch {
        background: scene.background().filter(|c| !is_white(*c)),
        ..Sketch::default()
    };
    for sh in scene.shapes() {
        let id = &*sh.id;
        // the label of a shape comes with it
        if &*scene.owner(id) != id {
            continue;
        }
        let Some(j) = scene.element(id) else { continue };
        let label = j
            .list("boundElements")
            .iter()
            .filter(|b| b.str("type") == Some("text"))
            .find_map(|b| scene.element(b.str("id")?));
        let words = |j: &J| {
            j.str("originalText")
                .or(j.str("text"))
                .unwrap_or("")
                .to_string()
        };
        let dash = match j.str("strokeStyle") {
            Some("dashed") => Dash::Dashed,
            Some("dotted") => Dash::Dotted,
            _ => Dash::Solid,
        };
        let opacity = j.num("opacity").unwrap_or(100.0) / 100.0;
        let groups: Vec<String> = j
            .list("groupIds")
            .iter()
            .filter_map(|g| match g {
                J::Str(s) => Some(s.clone()),
                _ => None,
            })
            .collect();
        let kind = j.str("type").unwrap_or("");
        let pen = if kind == "freedraw" { PEN } else { 1.0 };
        let width = j.num("strokeWidth").unwrap_or(WIDTH) / WIDTH * pen;
        let fill = paint(j, "backgroundColor");
        if matches!(kind, "line" | "arrow" | "freedraw") {
            let mut points = sh.points.clone();
            if kind == "freedraw" {
                points = match j.get("points") {
                    Some(J::Points(v)) => {
                        let at = p(j.num("x").unwrap_or(0.0), j.num("y").unwrap_or(0.0));
                        let c = sh.rect.center();
                        v.iter().map(|q| (*q + at).rotate(c, sh.angle)).collect()
                    }
                    _ => continue,
                };
                points = simpler(&points, 0.8);
            }
            let n = points.len();
            if n < 2 {
                continue;
            }
            let looped = n > 2 && points[0].dist(points[n - 1]) <= 8.0;
            if let Some(fill) = fill.filter(|_| looped && kind != "arrow") {
                points.pop();
                if j.some("roundness").is_some() && kind == "line" {
                    // the curve through them
                    let hull: Vec<P> = sh.hull.iter().map(|q| *q + sh.at).collect();
                    points = simpler(&hull, 0.5);
                }
                let rect = R::around(points.iter().copied()).unwrap_or_default();
                let stroke = Stroke {
                    points,
                    closed: true,
                    stroke: paint(j, "strokeColor"),
                    fill: Some(fill),
                    width,
                    dash,
                };
                let form = Form::Drawing(Drawing {
                    strokes: vec![stroke],
                    parts: Vec::new(),
                });
                out.things.push(Thing::Shape(Shape {
                    stroke: paint(j, "strokeColor"),
                    fill: Some(fill),
                    groups,
                    opacity,
                    ..Shape::new(id, form, rect)
                }));
                continue;
            }
            let head = |k: &str| match j.str(k) {
                None => Head::None,
                Some("triangle") => Head::Triangle(true),
                Some("triangle_outline") => Head::Triangle(false),
                Some("diamond") => Head::Diamond(true),
                Some("diamond_outline") => Head::Diamond(false),
                Some("circle" | "dot") => Head::Circle(true),
                Some("circle_outline") => Head::Circle(false),
                Some("bar") => Head::Bar,
                Some("crowfoot_one") => Head::One,
                Some("crowfoot_many") => Head::Many,
                Some("crowfoot_one_or_many") => Head::OneOrMany,
                Some(_) => Head::Open,
            };
            let tied = |k: &str| {
                let to = j.some(k)?.str("elementId")?;
                Some(scene.owner(to).to_string())
            };
            out.things.push(Thing::Line(Line {
                ends: [tied("startBinding"), tied("endBinding")],
                heads: [head("startArrowhead"), head("endArrowhead")],
                label: label.map(words).unwrap_or_default(),
                size: label.and_then(|l| l.num("fontSize")).unwrap_or(16.0),
                ink: label
                    .and_then(|l| paint(l, "strokeColor"))
                    .unwrap_or(Color::BLACK),
                stroke: paint(j, "strokeColor").unwrap_or(Color::BLACK),
                width,
                dash,
                curved: n > 2 && j.some("roundness").is_some() && !j.flag("elbowed"),
                pen: kind == "freedraw",
                groups,
                opacity,
                ..Line::new(id, points)
            }));
            continue;
        }
        let form = match kind {
            "ellipse" => Form::Ellipse,
            "diamond" => Form::Diamond,
            "text" => Form::Text,
            "frame" | "magicframe" => Form::Frame,
            "image" => {
                let data = sh.items.iter().find_map(|i| match i {
                    Item::Image { data, .. } => Some(data.clone()),
                    _ => None,
                });
                match data {
                    Some(d) => Form::Image(d),
                    None => Form::Rect,
                }
            }
            _ if j.some("roundness").is_some() => Form::Rounded,
            _ => Form::Rect,
        };
        let mut s = Shape {
            angle: sh.angle,
            stroke: paint(j, "strokeColor"),
            fill,
            width,
            dash,
            groups,
            opacity,
            link: scene.link(id).filter(|l| !l.is_empty()),
            ..Shape::new(id, form, sh.rect)
        };
        let from = if kind == "text" { Some(j) } else { label };
        if let Some(t) = from {
            s.text = words(t);
            s.size = t.num("fontSize").unwrap_or(20.0);
            s.ink = paint(t, "strokeColor").unwrap_or(Color::BLACK);
            (s.h, s.v) = align(t);
        }
        match kind {
            "text" => {
                s.stroke = None;
                s.fill = None;
                s.v = Align::Start;
                s.wrap = matches!(j.get("autoResize"), Some(J::Bool(false)));
            }
            "frame" | "magicframe" => {
                s.text = j.str("name").unwrap_or("").into();
                s.fill = None;
                (s.h, s.v) = (Align::Start, Align::Start);
            }
            "image" => (s.stroke, s.fill) = (None, None),
            "embeddable" | "iframe" if s.text.is_empty() => {
                s.text = s.link.clone().unwrap_or_default();
                s.size = 16.0;
            }
            _ => {}
        }
        out.things.push(Thing::Shape(s));
    }
    // what is in a frame is painted over it
    out.things
        .sort_by_key(|t| !matches!(t, Thing::Shape(s) if s.is_frame()));
    Ok(out)
}

fn neat(v: f64) -> f64 {
    let v = (v * 100.0).round() / 100.0;
    if v == 0.0 {
        0.0
    } else {
        v
    }
}

fn ink(c: Option<Color>) -> J {
    match c {
        None => "transparent".into(),
        Some(c) if is_black(c) && c.0[3] == 255 => "#1e1e1e".into(),
        Some(c) => c.hex().into(),
    }
}

struct Writer<'a> {
    set: &'a Setting<'a>,
    els: Vec<J>,
    files: Vec<(String, J)>,
    /// Labels to break and place, once the file is read.
    labels: Vec<(String, String)>,
    frame: Option<String>,
    groups: Vec<String>,
    opacity: f64,
    count: usize,
    /// The ids the sketch has.
    taken: HashSet<String>,
    /// The shapes lines hold on to.
    held: HashSet<String>,
}

impl Writer<'_> {
    fn name(&mut self, what: &str) -> String {
        loop {
            self.count += 1;
            let id = format!("{what}-{}", self.count);
            if !self.taken.contains(&id) {
                return id;
            }
        }
    }

    fn base(&self, id: &str, kind: &str, b: R) -> J {
        obj([
            ("id", id.into()),
            ("type", kind.into()),
            ("x", neat(b.x).into()),
            ("y", neat(b.y).into()),
            ("width", neat(b.w).into()),
            ("height", neat(b.h).into()),
            ("angle", 0.0.into()),
            ("strokeColor", "#1e1e1e".into()),
            ("backgroundColor", "transparent".into()),
            ("fillStyle", "solid".into()),
            ("strokeWidth", WIDTH.into()),
            ("strokeStyle", "solid".into()),
            ("roughness", 1.0.into()),
            ("opacity", (self.opacity * 100.0).round().into()),
            (
                "groupIds",
                J::Arr(self.groups.iter().map(|g| J::from(&**g)).collect()),
            ),
            (
                "frameId",
                self.frame.as_deref().map_or(J::Null, |f| f.into()),
            ),
            ("index", J::Null),
            ("roundness", J::Null),
            ("seed", ((random() >> 33) as f64).into()),
            ("version", 1.0.into()),
            ("versionNonce", 0.0.into()),
            ("isDeleted", false.into()),
            ("boundElements", J::Null),
            ("updated", self.set.now.round().into()),
            ("link", J::Null),
            ("locked", false.into()),
        ])
    }

    fn text(&self, id: &str, words: &str, b: R, size: f64, h: Align, color: Color) -> J {
        let mut j = self.base(id, "text", b);
        j.set("strokeColor", ink(Some(color)));
        j.set("text", words);
        j.set("fontSize", size);
        j.set("fontFamily", HAND);
        j.set(
            "textAlign",
            match h {
                Align::Start => "left",
                Align::Middle => "center",
                Align::End => "right",
            },
        );
        j.set("verticalAlign", "top");
        j.set("containerId", J::Null);
        j.set("originalText", words);
        j.set("autoResize", true);
        j.set("lineHeight", LINE);
        j
    }

    /// Words alone, in the place `b` they had.
    fn words(&mut self, id: &str, s: &Shape) {
        let span = Span {
            text: s.text.clone(),
            size: s.size,
            face: Face::Hand,
            ..Span::default()
        };
        let fonts = &**self.set.fonts;
        let b = s.rect;
        let (shown, w) = if s.wrap && b.w > s.size {
            (text::wrapped(&span, b.w, fonts), b.w)
        } else {
            (s.text.clone(), text::measure(&span, LINE, None, fonts).0)
        };
        let h = text::measure(
            &Span {
                text: shown.clone(),
                ..span
            },
            LINE,
            None,
            fonts,
        )
        .1;
        let put = |a: Align, from: f64, room: f64, need: f64| match a {
            Align::Start => from,
            Align::Middle => from + (room - need) / 2.0,
            Align::End => from + room - need,
        };
        let at = r(put(s.h, b.x, b.w, w), put(s.v, b.y, b.h, h), w, h);
        let mut j = self.text(id, &shown, at, s.size, s.h, s.ink);
        j.set("originalText", &*s.text);
        j.set("angle", s.angle);
        if s.wrap && b.w > s.size {
            j.set("autoResize", false);
        }
        if let Some(l) = &s.link {
            j.set("link", &**l);
        }
        self.els.push(j);
    }

    fn stroke(&mut self, s: &Stroke) {
        let mut v = s.points.clone();
        let Some(&at) = v.first() else {
            return;
        };
        if s.closed && v.last() != Some(&at) {
            v.push(at);
        }
        let b = R::around(v.iter().copied()).unwrap_or_default();
        let id = self.name("line");
        let mut j = self.base(&id, "line", r(at.x, at.y, b.w, b.h));
        j.set("strokeColor", ink(s.stroke));
        j.set("backgroundColor", ink(s.fill));
        j.set("strokeWidth", neat(s.width * WIDTH).max(0.5));
        j.set("strokeStyle", dashed(s.dash));
        j.set("points", points(&v, at));
        for k in [
            "lastCommittedPoint",
            "startBinding",
            "endBinding",
            "startArrowhead",
            "endArrowhead",
        ] {
            j.set(k, J::Null);
        }
        self.els.push(j);
    }

    /// The element other shapes and labels hold on to.
    fn body(&self, s: &Shape, kind: &str) -> J {
        let mut j = self.base(&s.id, kind, s.rect);
        j.set("angle", s.angle);
        j.set("strokeColor", ink(s.stroke));
        j.set("backgroundColor", ink(s.fill));
        j.set("strokeWidth", neat(s.width * WIDTH).max(0.5));
        j.set("strokeStyle", dashed(s.dash));
        if let Some(l) = &s.link {
            j.set("link", &**l);
        }
        j
    }

    /// Gives the last element, `s`, its label.
    fn label(&mut self, s: &Shape) {
        if s.text.trim().is_empty() {
            return;
        }
        let id = self.name("label");
        let mut t = self.text(&id, "", s.rect, s.size, s.h, s.ink);
        t.set("containerId", &*s.id);
        t.set(
            "verticalAlign",
            match s.v {
                Align::Start => "top",
                Align::Middle => "middle",
                Align::End => "bottom",
            },
        );
        self.hold(&id);
        self.els.push(t);
        self.labels.push((s.id.clone(), s.text.clone()));
    }

    fn hold(&mut self, label: &str) {
        let entry = obj([("type", "text".into()), ("id", label.into())]);
        if let Some(e) = self.els.last_mut() {
            e.set("boundElements", J::Arr(vec![entry]));
        }
    }

    fn shape(&mut self, s: &Shape) {
        let round = |j: &mut J, k: f64| j.set("roundness", obj([("type", k.into())]));
        match &s.form {
            Form::Text => return self.words(&s.id, s),
            Form::Rect | Form::Rounded | Form::Ellipse | Form::Diamond => {
                let kind = match s.form {
                    Form::Ellipse => "ellipse",
                    Form::Diamond => "diamond",
                    _ => "rectangle",
                };
                let mut j = self.body(s, kind);
                if s.form == Form::Rounded {
                    round(&mut j, 3.0);
                }
                self.els.push(j);
                return self.label(s);
            }
            Form::Image(data) => {
                let file = self.name("file");
                let mime = sniff(data);
                let url = format!(
                    "data:{mime};base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(&**data)
                );
                self.files.push((
                    file.clone(),
                    obj([
                        ("mimeType", mime.into()),
                        ("id", file.clone().into()),
                        ("dataURL", url.into()),
                        ("created", self.set.now.round().into()),
                    ]),
                ));
                let mut j = self.body(s, "image");
                j.set("strokeColor", "transparent");
                j.set("status", "saved");
                j.set("fileId", file);
                j.set("scale", J::Nums(vec![1.0, 1.0]));
                j.set("crop", J::Null);
                self.els.push(j);
                if !s.text.is_empty() {
                    self.below(s);
                }
                return;
            }
            Form::Frame => {
                // one with a colour, or in another one
                let mut j = self.body(s, "rectangle");
                j.set("roughness", 0.0);
                self.els.push(j);
                return self.label(&Shape {
                    v: Align::Start,
                    ..s.clone()
                });
            }
            _ => {}
        }
        // several elements, grouped, around a box without a border that
        // arrows and words hold on to
        let group = self.name("group");
        self.groups.insert(0, group);
        match &s.form {
            Form::Class(below) => {
                let j = self.body(s, "rectangle");
                self.els.push(j);
                let rows = s.rows();
                let mut y = s.rect.y;
                for (i, (h, text)) in rows
                    .iter()
                    .zip(std::iter::once(&s.text).chain(below))
                    .enumerate()
                {
                    if i > 0 {
                        let ends = vec![p(s.rect.x, y), p(s.rect.right(), y)];
                        self.stroke(&Stroke {
                            points: ends,
                            closed: false,
                            stroke: s.stroke,
                            fill: None,
                            width: s.width,
                            dash: Dash::Solid,
                        });
                    }
                    if !text.is_empty() {
                        let id = self.name("text");
                        let b = r(s.rect.x + 5.0, y + 4.0, s.rect.w - 10.0, h - 8.0);
                        let row = Shape {
                            h: if i == 0 { Align::Middle } else { Align::Start },
                            v: Align::Start,
                            wrap: false,
                            ink: s.ink,
                            ..Shape::words(id.clone(), text.clone(), b, s.size)
                        };
                        self.words(&id, &row);
                    }
                    y += h;
                }
            }
            form => {
                let mut hold = self.body(s, "rectangle");
                hold.set("strokeColor", "transparent");
                hold.set("backgroundColor", "transparent");
                let strokes = s.strokes();
                for k in &strokes {
                    self.stroke(k);
                }
                if strokes.len() != 1 || !s.text.is_empty() || self.held.contains(&s.id) {
                    self.els.push(hold);
                }
                match form {
                    Form::Drawing(d) if !d.parts.is_empty() => {
                        for t in &d.parts {
                            let id = self.name("text");
                            let row = Shape {
                                h: t.align,
                                ink: t.color,
                                ..Shape::words(id.clone(), t.text.clone(), t.rect, t.size)
                            };
                            self.words(&id, &row);
                        }
                    }
                    Form::Actor => self.below(s),
                    Form::Package(title) => {
                        self.label(s);
                        if !title.is_empty() {
                            let (w, h) = s.tab();
                            let id = self.name("text");
                            let row = Shape {
                                h: Align::Start,
                                ink: s.ink,
                                ..Shape::words(
                                    id.clone(),
                                    title.clone(),
                                    r(s.rect.x + 5.0, s.rect.y, w, h),
                                    s.size,
                                )
                            };
                            self.words(&id, &row);
                        }
                    }
                    // (below the lid)
                    Form::Cube => self.label(&Shape {
                        v: Align::Middle,
                        ..s.clone()
                    }),
                    _ => self.label(s),
                }
            }
        }
        self.groups.remove(0);
    }

    fn below(&mut self, s: &Shape) {
        if s.text.is_empty() {
            return;
        }
        let id = self.name("text");
        let b = r(s.rect.x, s.rect.bottom() + 4.0, s.rect.w, s.size * LINE);
        let row = Shape {
            v: Align::Start,
            ink: s.ink,
            ..Shape::words(id.clone(), s.text.clone(), b, s.size)
        };
        self.words(&id, &row);
    }

    fn line(&mut self, l: &Line) {
        let plain = l.heads == [Head::None; 2] && !l.is_tied() && l.label.is_empty();
        let at = l.points[0];
        let b = R::around(l.points.iter().copied()).unwrap_or_default();
        let kind = if l.pen {
            "freedraw"
        } else if plain {
            "line"
        } else {
            "arrow"
        };
        let mut j = self.base(&l.id, kind, r(at.x, at.y, b.w, b.h));
        j.set("strokeColor", ink(Some(l.stroke)));
        let pen = if l.pen { PEN } else { 1.0 };
        j.set("strokeWidth", neat(l.width * WIDTH / pen).max(0.5));
        j.set("strokeStyle", dashed(l.dash));
        j.set("points", points(&l.points, at));
        if l.pen {
            j.set("pressures", J::Arr(Vec::new()));
            j.set("simulatePressure", true);
            j.set("lastCommittedPoint", J::Null);
            self.els.push(j);
            return;
        }
        if l.curved {
            j.set("roundness", obj([("type", 2.0.into())]));
        }
        j.set("lastCommittedPoint", J::Null);
        j.set("startBinding", J::Null);
        j.set("endBinding", J::Null);
        for (key, h) in ["startArrowhead", "endArrowhead"].into_iter().zip(l.heads) {
            j.set(key, head(h));
        }
        if kind == "arrow" {
            j.set("elbowed", false);
        }
        self.els.push(j);
        if !l.label.trim().is_empty() {
            let id = self.name("label");
            let mut t = self.text(&id, "", b, l.size, Align::Middle, l.ink);
            t.set("containerId", &*l.id);
            t.set("verticalAlign", "middle");
            self.hold(&id);
            self.els.push(t);
            self.labels.push((l.id.clone(), l.label.clone()));
        }
    }
}

fn dashed(d: Dash) -> &'static str {
    match d {
        Dash::Solid => "solid",
        Dash::Dashed => "dashed",
        Dash::Dotted => "dotted",
    }
}

fn points(v: &[P], at: P) -> J {
    let local = v.iter().map(|q| p(neat(q.x - at.x), neat(q.y - at.y)));
    J::Points(local.collect())
}

fn head(h: Head) -> J {
    match h {
        Head::None => return J::Null,
        Head::Open => "arrow",
        Head::Triangle(true) => "triangle",
        Head::Triangle(false) => "triangle_outline",
        Head::Diamond(true) => "diamond",
        Head::Diamond(false) => "diamond_outline",
        Head::Circle(true) => "circle",
        Head::Circle(false) => "circle_outline",
        Head::Bar | Head::Cross => "bar",
        Head::One => "crowfoot_one",
        Head::Many => "crowfoot_many",
        Head::OneOrMany => "crowfoot_one_or_many",
    }
    .into()
}

pub fn write(s: &mut Sketch, set: &Setting) -> Result<String, String> {
    s.fit_text(Face::Hand, LINE, 5.0, set.fonts);
    let frames = s.frames();
    // Excalidraw's frames have no colour, and hold no other frames
    let real: Vec<bool> = s
        .things
        .iter()
        .zip(&frames)
        .map(|(t, up)| {
            matches!(t, Thing::Shape(s) if s.is_frame() && up.is_none()
                && s.is_upright() && s.fill.is_none_or(is_white))
        })
        .collect();
    let top = |i: usize| {
        let mut at = frames[i];
        while let Some(f) = at {
            if real[f] {
                return Some(f);
            }
            at = frames[f];
        }
        None
    };
    let lines = s.things.iter().filter_map(|t| match t {
        Thing::Line(l) => Some(l),
        Thing::Shape(_) => None,
    });
    let mut w = Writer {
        set,
        els: Vec::new(),
        files: Vec::new(),
        labels: Vec::new(),
        frame: None,
        groups: Vec::new(),
        opacity: 1.0,
        count: 0,
        taken: s.things.iter().map(|t| t.id().to_string()).collect(),
        held: lines
            .flat_map(|l| l.ends.iter().flatten().cloned())
            .collect(),
    };
    // a frame comes after all that is in it
    let mut inside: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut order = Vec::new();
    for i in 0..s.things.len() {
        match top(i) {
            Some(f) => inside.entry(f).or_default().push(i),
            None => order.push(i),
        }
    }
    let all: Vec<(usize, Option<usize>)> = order
        .into_iter()
        .flat_map(|i| {
            let mut v: Vec<(usize, Option<usize>)> = inside
                .remove(&i)
                .unwrap_or_default()
                .into_iter()
                .map(|k| (k, Some(i)))
                .collect();
            v.push((i, None));
            v
        })
        .collect();
    for (i, frame) in all {
        w.frame = frame.and_then(|f| match &s.things[f] {
            Thing::Shape(f) => Some(f.id.clone()),
            Thing::Line(_) => None,
        });
        match &s.things[i] {
            Thing::Shape(sh) if real[i] => {
                w.groups.clone_from(&sh.groups);
                w.opacity = 1.0;
                let mut j = w.base(&sh.id, "frame", sh.rect);
                j.set("strokeColor", FRAME);
                j.set("roughness", 0.0);
                j.set(
                    "name",
                    if sh.text.is_empty() {
                        J::Null
                    } else {
                        sh.text.replace('\n', " ").into()
                    },
                );
                w.els.push(j);
            }
            Thing::Shape(sh) => {
                w.groups.clone_from(&sh.groups);
                w.opacity = sh.opacity;
                w.shape(sh);
            }
            Thing::Line(l) => {
                w.groups.clone_from(&l.groups);
                w.opacity = l.opacity;
                w.line(l);
            }
        }
    }
    let mut j = json::parse(EMPTY)?;
    j.set("elements", J::Arr(w.els));
    j.set("files", J::Obj(w.files));
    if let (Some(c), Some(state)) = (s.background, j.get_mut("appState")) {
        state.set("viewBackgroundColor", c.hex());
    }
    let mut scene = Scene::parse(&j.text(Some(0)), set.fonts.clone())?;
    for (id, words) in &w.labels {
        scene.set_text(id, words);
    }
    for l in s.lines().filter(|l| !l.pen) {
        for (k, end) in [End::Start, End::Finish].into_iter().enumerate() {
            if let Some(to) = &l.ends[k] {
                scene.attach(&l.id, end, Some((to, l.end(k).0)));
            }
        }
    }
    Ok(scene.write(set.now))
}
