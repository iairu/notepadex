//! `.excalidraw` files: read, drawn, changed and written.
//!
//! How shapes are drawn and connectors tied follows Excalidraw 0.18.1,
//! Copyright (c) 2020 Excalidraw, MIT License (see LICENSE-excalidraw.txt
//! in this crate).

use crate::geom::*;
use crate::json::{self, obj, J};
use crate::model::*;
use crate::rough::{self, FillStyle, Options};
use crate::route::{self, Ends};
use crate::text;
use base64::Engine;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

const PADDING: f64 = 5.0;
/// How far elbow arrows stay off the shape they are tied to.
const ELBOW_GAP: f64 = 5.0;
/// How far an elbow arrow whose part was moved goes straight out of a shape.
const STUB: f64 = 40.0;

const STROKES: &[&str] = &["#1e1e1e", "#e03131", "#2f9e44", "#1971c2", "#f08c00"];
const FILLS: &[&str] = &["transparent", "#ffc9c9", "#b2f2bb", "#a5d8ff", "#ffec99"];
const HEADS: &[(&str, &str)] = &[
    ("none", "None"),
    ("arrow", "Arrow"),
    ("bar", "Bar"),
    ("circle", "Circle"),
    ("circle_outline", "Circle (outline)"),
    ("triangle", "Triangle"),
    ("triangle_outline", "Triangle (outline)"),
    ("diamond", "Diamond"),
    ("diamond_outline", "Diamond (outline)"),
    ("crowfoot_one", "Crow's foot (one)"),
    ("crowfoot_many", "Crow's foot (many)"),
    ("crowfoot_one_or_many", "Crow's foot (one or many)"),
];

struct El {
    j: J,
    id: Id,
    /// Where it stands in the file.
    span: Range<usize>,
    dirty: bool,
}

impl El {
    fn kind(&self) -> &str {
        self.j.str("type").unwrap_or("")
    }
    fn n(&self, key: &str) -> f64 {
        self.j.num(key).unwrap_or(0.0)
    }
    fn at(&self) -> P {
        p(self.n("x"), self.n("y"))
    }
    fn points(&self) -> &[P] {
        match self.j.get("points") {
            Some(J::Points(v)) => v,
            _ => &[],
        }
    }
    fn is_line(&self) -> bool {
        matches!(self.kind(), "line" | "arrow")
    }
    fn is_frame(&self) -> bool {
        matches!(self.kind(), "frame" | "magicframe")
    }
    fn elbowed(&self) -> bool {
        self.kind() == "arrow" && self.j.flag("elbowed")
    }
    fn bindable(&self) -> bool {
        matches!(
            self.kind(),
            "rectangle"
                | "diamond"
                | "ellipse"
                | "image"
                | "iframe"
                | "embeddable"
                | "frame"
                | "magicframe"
        ) || (self.kind() == "text" && self.j.str("containerId").is_none())
    }
    /// The box before turning, relative to `at`.
    fn area(&self) -> R {
        match self.kind() {
            "line" | "arrow" | "freedraw" => {
                R::around(self.points().iter().copied()).unwrap_or_default()
            }
            _ => r(
                0.0,
                0.0,
                self.n("width").max(0.0),
                self.n("height").max(0.0),
            ),
        }
    }
    fn rect(&self) -> R {
        self.area().shift(self.at())
    }
    fn angle(&self) -> f64 {
        self.n("angle")
    }
    fn stroke(&self) -> f64 {
        self.j.num("strokeWidth").unwrap_or(2.0).clamp(0.0, 200.0)
    }
    fn set_rect(&mut self, b: R) {
        self.j.set("x", b.x);
        self.j.set("y", b.y);
        self.j.set("width", b.w);
        self.j.set("height", b.h);
    }
}

pub struct Scene {
    source: String,
    /// It is written over several lines.
    pretty: bool,
    /// Its lines end in `\r\n` (in `source` they do not).
    crlf: bool,
    /// Where the lists of elements and pictures stand in the file.
    at_elements: Range<usize>,
    at_files: Option<Range<usize>>,
    els: Vec<El>,
    files: J,
    files_changed: bool,
    pictures: HashMap<String, Arc<Vec<u8>>>,
    state: J,
    at_state: Option<Range<usize>>,
    state_changed: bool,
    shapes: Vec<Shape>,
    index: HashMap<Id, usize>,
    fonts: Fonts,
    /// How the next shape looks: the fields of an element.
    next: J,
}

pub const EMPTY: &str = r##"{
  "type": "excalidraw",
  "version": 2,
  "source": "https://excalidraw.com",
  "elements": [],
  "appState": {
    "gridSize": 20,
    "gridStep": 5,
    "gridModeEnabled": false,
    "viewBackgroundColor": "#ffffff"
  },
  "files": {}
}"##;

/// The size of its text, for how a number is written: whole where it is.
fn neat(v: f64) -> f64 {
    let r = (v * 1e6).round() / 1e6;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

fn font(face: f64) -> Face {
    match face as i64 {
        2 | 6 | 7 | 9 => Face::Sans,
        3 | 8 => Face::Mono,
        _ => Face::Hand,
    }
}

fn line_height(face: f64) -> f64 {
    match face as i64 {
        2 | 7 | 9 => 1.15,
        3 => 1.2,
        6 => 1.35,
        _ => 1.25,
    }
}

fn radius(e: &J, side: f64) -> f64 {
    let Some(round) = e.some("roundness") else {
        return 0.0;
    };
    match round.num("type").unwrap_or(3.0) as i64 {
        1 | 2 => side * 0.25,
        _ => {
            let fixed = round.num("value").unwrap_or(32.0);
            if side <= fixed / 0.25 {
                side * 0.25
            } else {
                fixed
            }
        }
    }
}

fn looped(points: &[P]) -> bool {
    points.len() >= 3 && points[0].dist(points[points.len() - 1]) <= 8.0
}

/// The outline of a closed shape, relative to its corner. `grow` moves it
/// outwards.
fn outline(e: &El, grow: f64) -> Path {
    let b = e.area();
    let g = b.grow(grow);
    match e.kind() {
        "ellipse" => Path::ellipse(g),
        "diamond" => {
            let c = b.center();
            // the sides move out by `grow`
            let d = (b.w / 2.0).hypot(b.h / 2.0).max(1e-6);
            let (gx, gy) = if b.w > 0.0 && b.h > 0.0 {
                (grow * d / (b.h / 2.0), grow * d / (b.w / 2.0))
            } else {
                (grow, grow)
            };
            Path::poly(
                &[
                    p(c.x, b.y - gy),
                    p(b.right() + gx, c.y),
                    p(c.x, b.bottom() + gy),
                    p(b.x - gx, c.y),
                ],
                true,
            )
        }
        _ => {
            let q = radius(&e.j, b.w.min(b.h));
            if q > 0.0 && b.w > 0.0 && b.h > 0.0 && !e.is_frame() {
                Path::round_rect(g, q + grow, q + grow)
            } else {
                Path::rect(g)
            }
        }
    }
}

fn flat(path: &Path) -> Vec<P> {
    path.flatten(0.3)
        .into_iter()
        .next()
        .map_or(Vec::new(), |v| v.0)
}

/// The path of an elbow arrow, with round corners.
fn elbow_path(points: &[P], corner: f64) -> Path {
    let mut path = Path::new();
    let Some(first) = points.first() else {
        return path;
    };
    path.m(first.x, first.y);
    for w in points.windows(3) {
        let (a, b, c) = (w[0], w[1], w[2]);
        let k = corner.min(a.dist(b) / 2.0).min(b.dist(c) / 2.0);
        let (i, o) = (b + (a - b).unit() * k, b + (c - b).unit() * k);
        path.l(i.x, i.y).q(b.x, b.y, o.x, o.y);
    }
    if let Some(l) = points.last() {
        path.l(l.x, l.y);
    }
    path
}

/// The middle of the line of an arrow, where its label is.
fn label_place(points: &[P], round: bool) -> P {
    let n = points.len();
    if n == 0 {
        return P::default();
    }
    if n % 2 == 1 {
        return points[n / 2];
    }
    let i = n / 2 - 1;
    if round && n > 2 {
        let path = rough::curve(
            points,
            &Options {
                roughness: 0.0,
                single: true,
                ..Default::default()
            },
        )
        .outline;
        let mut from = P::default();
        let mut k = 0;
        for s in &path.0 {
            match *s {
                Seg::M(a) => from = a,
                Seg::C(b, c, d) => {
                    if k == i {
                        return (from + b * 3.0 + c * 3.0 + d) * 0.125;
                    }
                    k += 1;
                    from = d;
                }
                _ => {}
            }
        }
    }
    points[i].lerp(points[i + 1], 0.5)
}

/// The rough.js options of an element.
fn options(e: &El, keep: bool) -> Options {
    let j = &e.j;
    let solid = j.str("strokeStyle").unwrap_or("solid") == "solid";
    let sw = e.stroke();
    let mut roughness = j.num("roughness").unwrap_or(1.0).clamp(0.0, 10.0);
    let area = e.area();
    let (lo, hi) = (area.w.min(area.h), area.w.max(area.h));
    let round = j.some("roundness").is_some();
    let can_round = matches!(
        e.kind(),
        "rectangle" | "iframe" | "embeddable" | "line" | "arrow" | "diamond" | "image"
    );
    let line = e.is_line();
    if !((lo >= 20.0 && hi >= 50.0) || (lo >= 15.0 && round && can_round) || (line && hi >= 50.0)) {
        roughness = (roughness / if hi < 10.0 { 3.0 } else { 2.0 }).min(2.5);
    }
    let closed = !line && e.kind() != "freedraw" || looped(e.points());
    let filled = closed && e.kind() != "arrow" && color(j, "backgroundColor").is_some();
    Options {
        seed: j.num("seed").unwrap_or(1.0) as i32,
        roughness,
        single: !solid,
        keep_vertices: keep || roughness < 2.0,
        curve_fitting: if e.kind() == "ellipse" { 1.0 } else { 0.95 },
        fill: filled.then(|| match j.str("fillStyle") {
            Some("solid") => FillStyle::Solid,
            Some("cross-hatch") => FillStyle::CrossHatch,
            Some("zigzag") => FillStyle::Zigzag,
            _ => FillStyle::Hachure,
        }),
        gap: (sw * 4.0).max(0.1),
        ..Default::default()
    }
}

fn color(j: &J, key: &str) -> Option<Color> {
    let c = Color::parse(j.str(key)?)?;
    let c = c.fade(j.num("opacity").unwrap_or(100.0) / 100.0);
    (c.0[3] > 0).then_some(c)
}

fn pen(e: &El) -> Option<Line> {
    let sw = e.stroke();
    let (extra, dash) = match e.j.str("strokeStyle") {
        Some("dashed") => (0.5, vec![8.0, 8.0 + sw]),
        Some("dotted") => (0.5, vec![1.5, 6.0 + sw]),
        _ => (0.0, Vec::new()),
    };
    color(&e.j, "strokeColor").map(|color| Line {
        color,
        width: sw + extra,
        dash,
        round: true,
    })
}

/// The items of an arrowhead. `way` is the line as drawn.
fn arrowhead(
    e: &El,
    way: &Path,
    start: bool,
    head: &str,
    o: &Options,
    back: Color,
    out: &mut Vec<Item>,
) {
    let Some(color) = color(&e.j, "strokeColor") else {
        return;
    };
    let points = e.points();
    // the first or last curve of the line
    let mut ops: Vec<(P, Option<[P; 3]>)> = Vec::new();
    let mut at = P::default();
    for s in &way.0 {
        match *s {
            Seg::M(a) => {
                ops.push((a, None));
                at = a;
            }
            Seg::C(a, b, c) => {
                ops.push((at, Some([a, b, c])));
                at = c;
            }
            Seg::L(a) => {
                ops.push((at, Some([at.lerp(a, 1.0 / 3.0), at.lerp(a, 2.0 / 3.0), a])));
                at = a;
            }
            _ => {}
        }
    }
    let curve = if start {
        ops.iter().find(|x| x.1.is_some())
    } else {
        ops.iter().rfind(|x| x.1.is_some())
    };
    let Some(&(p0, Some([p1, p2, p3]))) = curve else {
        return;
    };
    // as Excalidraw does it, from the far end towards the start of the curve
    let t: f64 = 0.3;
    let u = 1.0 - t;
    let on = p3 * (u * u * u) + p2 * (3.0 * t * u * u) + p1 * (3.0 * t * t * u) + p0 * (t * t * t);
    let tip = if start { p0 } else { p3 };
    let dir = (tip - on).unit();
    let size = match head {
        "arrow" => 25.0,
        "diamond" | "diamond_outline" => 12.0,
        "crowfoot_many" | "crowfoot_one" | "crowfoot_one_or_many" => 20.0,
        _ => 15.0,
    };
    let n = points.len();
    let length = match n {
        0 => return,
        1 => points[0].len(),
        _ if start => points[0].dist(points[1]),
        _ => points[n - 1].dist(points[n - 2]),
    };
    let share = if head.starts_with("diamond") {
        0.25
    } else {
        0.5
    };
    let size = f64::min(size, length * share);
    let base = tip - dir * size;
    let mut pen = Line {
        color,
        width: e.stroke()
            + if e.j.str("strokeStyle").unwrap_or("solid") == "solid" {
                0.0
            } else {
                0.5
            },
        dash: Vec::new(),
        round: true,
    };
    let mut o = o.clone();
    o.fill = None;
    let mut closed = |d: rough::Drawing, fill: Color, pen: &Line| {
        if let Some(s) = d.solid {
            out.push(Item::fill(s, fill));
        }
        out.push(Item::line(d.outline, pen.clone()));
    };
    let inner = |outlined: bool| if outlined { back } else { color };
    match head {
        "dot" | "circle" | "circle_outline" => {
            let d = base.dist(tip) + e.stroke() - 2.0;
            o.fill = Some(FillStyle::Solid);
            o.roughness = o.roughness.min(0.5);
            closed(
                rough::ellipse(tip, d, d, &o),
                inner(head == "circle_outline"),
                &pen,
            );
        }
        "triangle" | "triangle_outline" | "diamond" | "diamond_outline" => {
            let a = 25f64.to_radians();
            let (l, rr) = (base.rotate(tip, -a), base.rotate(tip, a));
            o.fill = Some(FillStyle::Solid);
            o.roughness = o.roughness.min(1.0);
            let poly = if head.starts_with("triangle") {
                vec![tip, l, rr, tip]
            } else {
                let near = if n > 1 {
                    points[if start { 1 } else { n - 2 }]
                } else {
                    P::default()
                };
                let far = tip + (near - tip).unit() * (size * 2.0);
                vec![tip, l, far, rr, tip]
            };
            closed(
                rough::polygon(&poly, &o),
                inner(head.ends_with("_outline")),
                &pen,
            );
        }
        _ => {
            if e.j.str("strokeStyle") == Some("dotted") {
                pen.dash = vec![1.5, 6.0 + e.stroke() - 2.0];
            }
            o.roughness = o.roughness.min(1.0);
            let crow = |a: f64| {
                let a = a.to_radians();
                (tip.rotate(base, -a), tip.rotate(base, a))
            };
            let fan = |a: f64| {
                let a = a.to_radians();
                (base.rotate(tip, -a), base.rotate(tip, a))
            };
            let mut lines: Vec<(P, P)> = Vec::new();
            match head {
                "crowfoot_many" | "crowfoot_one_or_many" => {
                    let (a, b) = crow(25.0);
                    lines.extend([(a, base), (b, base)]);
                }
                "crowfoot_one" => {}
                "bar" => {
                    let (a, b) = fan(90.0);
                    lines.extend([(a, tip), (b, tip)]);
                }
                "arrow" => {
                    let (a, b) = fan(20.0);
                    lines.extend([(a, tip), (b, tip)]);
                }
                _ => {
                    let (a, b) = fan(25.0);
                    lines.extend([(a, tip), (b, tip)]);
                }
            }
            if matches!(head, "crowfoot_one" | "crowfoot_one_or_many") {
                lines.push(fan(25.0));
            }
            for (a, b) in lines {
                out.push(Item::line(rough::line(a, b, &o).outline, pen.clone()));
            }
        }
    }
}

/// What a picture file is, by its first bytes.
pub fn sniff(data: &[u8]) -> &'static str {
    match data {
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [0xff, 0xd8, ..] => "image/jpeg",
        [b'G', b'I', b'F', ..] => "image/gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
        [b'B', b'M', ..] => "image/bmp",
        _ => "image/svg+xml",
    }
}

/// Whether `data` is a picture, and not a page that says there is none.
pub fn is_picture(data: &[u8]) -> bool {
    let head = &data[..data.len().min(4096)];
    sniff(data) != "image/svg+xml"
        || String::from_utf8_lossy(head).contains("<svg")
            && !String::from_utf8_lossy(head)
                .to_ascii_lowercase()
                .contains("<html")
}

/// The bytes of a `data:` address.
pub fn data_url(url: &str) -> Option<Vec<u8>> {
    let rest = url.strip_prefix("data:")?;
    let (head, body) = rest.split_once(',')?;
    // draw.io leaves "base64" out, as its styles cannot hold a semicolon
    if head.contains("base64")
        || (head.starts_with("image/") && !body.trim_start().starts_with(['<', '%']))
    {
        let clean: String = body.chars().filter(|c| !c.is_whitespace()).collect();
        base64::engine::general_purpose::STANDARD
            .decode(clean.trim_end_matches('='))
            .or_else(|_| {
                base64::engine::general_purpose::STANDARD_NO_PAD.decode(clean.trim_end_matches('='))
            })
            .ok()
    } else {
        Some(percent(body))
    }
}

/// Undoes URL encoding.
pub fn percent(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

impl Scene {
    pub fn parse(source: &str, fonts: Fonts) -> Result<Scene, String> {
        let (source, crlf) = crate::unix_lines(source);
        let text = if source.trim().is_empty() {
            EMPTY
        } else {
            &source
        };
        let mut els: Vec<El> = Vec::new();
        let mut at_elements = 0..0;
        let (mut files, mut at_files) = (J::Obj(Vec::new()), None);
        let (mut state, mut at_state) = (J::Obj(Vec::new()), None);
        let mut kind = None;
        let mut parser = json::Parser::new(text);
        parser.fields(|me, key| {
            match key.as_str() {
                "elements" => {
                    let from = me.at;
                    me.items(|me| {
                        let (j, span) = me.spanned()?;
                        let id = j.str("id").unwrap_or("").to_string();
                        if matches!(j, J::Obj(_)) && !j.flag("isDeleted") {
                            els.push(El {
                                id: id.into(),
                                j,
                                span,
                                dirty: false,
                            });
                        }
                        Ok(())
                    })?;
                    at_elements = from..me.at;
                }
                "files" => {
                    let (j, span) = me.spanned()?;
                    files = j;
                    at_files = Some(span);
                }
                "appState" => {
                    let (j, span) = me.spanned()?;
                    state = j;
                    at_state = Some(span);
                }
                _ => {
                    let v = me.value(1)?;
                    if key == "type" {
                        kind = Some(v);
                    }
                }
            }
            Ok(())
        })?;
        parser.space();
        if at_elements.is_empty() || kind.is_some_and(|k| k != J::from("excalidraw")) {
            return Err("This is not an Excalidraw file.".into());
        }
        // an id that is missing or taken gets a new one
        let mut seen: HashSet<Id> = HashSet::new();
        for e in &mut els {
            if e.id.is_empty() || !seen.insert(e.id.clone()) {
                e.id = random_id(21).into();
                e.j.set("id", e.id.to_string());
                e.dirty = true;
                seen.insert(e.id.clone());
            }
            e.is_line().then(|| {
                // a line has two points at least
                if e.points().is_empty() {
                    let to = p(e.n("width"), e.n("height"));
                    e.j.set("points", J::Points(vec![P::default(), to]));
                }
            });
        }
        let mut scene = Scene {
            pretty: text[at_elements.start..].starts_with("[\n")
                || text.starts_with("{\n")
                || text.starts_with("{\r"),
            crlf,
            source: text.into(),
            at_elements,
            at_files,
            els,
            files: if matches!(files, J::Obj(_)) {
                files
            } else {
                J::Obj(Vec::new())
            },
            files_changed: false,
            pictures: HashMap::new(),
            state: if matches!(state, J::Obj(_)) {
                state
            } else {
                J::Obj(Vec::new())
            },
            at_state,
            state_changed: false,
            shapes: Vec::new(),
            index: HashMap::new(),
            fonts,
            next: obj([
                ("strokeColor", "#1e1e1e".into()),
                ("backgroundColor", "transparent".into()),
                ("fillStyle", "solid".into()),
                ("strokeWidth", 2.0.into()),
                ("strokeStyle", "solid".into()),
                ("roughness", 1.0.into()),
                ("opacity", 100.0.into()),
                ("round", true.into()),
                ("arrow", "round".into()),
                ("startArrowhead", J::Null),
                ("endArrowhead", "arrow".into()),
                ("fontSize", 20.0.into()),
                ("fontFamily", 5.0.into()),
                ("textAlign", "left".into()),
                ("verticalAlign", "middle".into()),
            ]),
        };
        scene.rebuild();
        Ok(scene)
    }

    /// The look of the next shape, to carry over to another reading of the
    /// file.
    /// The fields of an element.
    pub fn element(&self, id: &str) -> Option<&J> {
        self.index.get(id).map(|i| &self.els[*i].j)
    }

    /// How the next shape looks.
    pub fn next(&self) -> &J {
        &self.next
    }

    pub fn set_next(&mut self, next: J) {
        self.next = next;
    }

    fn rebuild(&mut self) {
        let mut old: HashMap<Id, Shape> =
            self.shapes.drain(..).map(|s| (s.id.clone(), s)).collect();
        self.index = self
            .els
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id.clone(), i))
            .collect();
        for i in 0..self.els.len() {
            let shape = match old.remove(&self.els[i].id) {
                Some(s) => s,
                None => self.build(i),
            };
            self.shapes.push(shape);
        }
    }

    fn redraw(&mut self, i: usize) {
        self.els[i].dirty = true;
        self.shapes[i] = self.build(i);
    }

    fn moved(&mut self, i: usize, by: P) {
        let e = &mut self.els[i];
        let at = e.at() + by;
        e.j.set("x", neat(at.x));
        e.j.set("y", neat(at.y));
        e.dirty = true;
        let at = e.at();
        let s = &mut self.shapes[i];
        let by = at - s.at;
        s.at = at;
        s.rect = s.rect.shift(by);
        for q in &mut s.points {
            *q = *q + by;
        }
        if let Some(id) = self.els[i].j.str("frameId") {
            if let Some(&f) = self.index.get(id) {
                self.shapes[i].clip = Some(self.els[f].rect());
            }
        }
    }

    fn picture(&mut self, id: &str) -> Option<Arc<Vec<u8>>> {
        if let Some(p) = self.pictures.get(id) {
            return Some(p.clone());
        }
        let data = Arc::new(data_url(self.files.get(id)?.str("dataURL")?)?);
        self.pictures.insert(id.into(), data.clone());
        Some(data)
    }

    fn build(&mut self, i: usize) -> Shape {
        let picture = match self.els[i].kind() {
            "image" => {
                let id = self.els[i].j.str("fileId").unwrap_or("").to_string();
                self.picture(&id)
            }
            _ => None,
        };
        let back = self.background().unwrap_or(Color::WHITE);
        let e = &self.els[i];
        let j = &e.j;
        let at = e.at();
        let area = e.area();
        let angle = e.angle();
        let center = area.center();
        let line = pen(e);
        let under = color(j, "backgroundColor");
        let mut items: Vec<Item> = Vec::new();
        let mut hull: Vec<P>;
        let mut solid = under.is_some()
            || j.list("boundElements")
                .iter()
                .any(|b| b.str("type") == Some("text"));
        let round = j.some("roundness").is_some();
        let drawn = |d: rough::Drawing, shape: &Path, line: Option<Line>, items: &mut Vec<Item>| {
            if let (Some(s), Some(c)) = (d.solid, under) {
                items.push(Item::fill(s, c));
            }
            if let (Some(lines), Some(c)) = (d.hatch, under) {
                items.push(Item::Hatch {
                    lines,
                    shape: shape.clone(),
                    color: c,
                    width: e.stroke() / 2.0,
                    gap: e.stroke() * 4.0,
                });
            }
            if let Some(l) = line {
                items.push(Item::line(d.outline, l));
            }
        };
        match e.kind() {
            "rectangle" | "iframe" | "embeddable" => {
                let shape = outline(e, 0.0);
                hull = flat(&shape);
                let q = radius(j, area.w.min(area.h));
                let d = if q > 0.0 {
                    let (w, h) = (area.w, area.h);
                    let mut path = Path::new();
                    path.m(q, 0.0)
                        .l(w - q, 0.0)
                        .q(w, 0.0, w, q)
                        .l(w, h - q)
                        .q(w, h, w - q, h)
                        .l(q, h)
                        .q(0.0, h, 0.0, h - q)
                        .l(0.0, q)
                        .q(0.0, 0.0, q, 0.0);
                    rough::path(&path, &options(e, true))
                } else {
                    rough::polygon(&area.corners(), &options(e, false))
                };
                drawn(d, &shape, line, &mut items);
                if e.kind() != "rectangle" {
                    solid = true;
                    let c = color(j, "strokeColor").unwrap_or(Color::BLACK);
                    items.push(Item::Text(Text {
                        spans: vec![Span {
                            text: j.str("link").unwrap_or("").into(),
                            size: 16.0,
                            ..Default::default()
                        }],
                        color: c,
                        area,
                        h: Align::Middle,
                        v: Align::Middle,
                        wrap: true,
                        clip: true,
                        line_height: 1.2,
                        angle: 0.0,
                        pivot: center,
                        background: None,
                    }));
                }
            }
            "diamond" => {
                let (w, h) = (area.w, area.h);
                let tx = (w / 2.0).floor() + 1.0;
                let ry = (h / 2.0).floor() + 1.0;
                let pts = [p(tx, 0.0), p(w, ry), p(tx, h), p(0.0, ry)];
                let shape = Path::poly(&pts, true);
                let d = if round {
                    let v = radius(j, tx);
                    let u = radius(j, ry);
                    let mut path = Path::new();
                    path.m(tx + v, u)
                        .l(w - v, ry - u)
                        .c(w, ry, w, ry, w - v, ry + u)
                        .l(tx + v, h - u)
                        .c(tx, h, tx, h, tx - v, h - u)
                        .l(v, ry + u)
                        .c(0.0, ry, 0.0, ry, v, ry - u)
                        .l(tx - v, u)
                        .c(tx, 0.0, tx, 0.0, tx + v, u);
                    hull = flat(&path);
                    rough::path(&path, &options(e, true))
                } else {
                    hull = pts.to_vec();
                    rough::polygon(&pts, &options(e, false))
                };
                drawn(d, &shape, line, &mut items);
            }
            "ellipse" => {
                let shape = Path::ellipse(area);
                hull = flat(&shape);
                let d = rough::ellipse(center, area.w, area.h, &options(e, false));
                drawn(d, &shape, line, &mut items);
            }
            "line" | "arrow" => {
                let points = e.points();
                let o = options(e, false);
                let calm = Options {
                    roughness: 0.0,
                    single: true,
                    fill: None,
                    ..o.clone()
                };
                let d;
                if e.elbowed() {
                    let path = elbow_path(points, 16.0);
                    hull = flat(&path);
                    d = rough::path(&path, &options(e, true));
                } else if round {
                    hull = if points.len() > 2 {
                        flat(&rough::curve(points, &calm).outline)
                    } else {
                        points.to_vec()
                    };
                    d = rough::curve(points, &o);
                } else {
                    hull = points.to_vec();
                    d = if o.fill.is_some() {
                        rough::polygon(points, &o)
                    } else {
                        rough::linear_path(points, &o)
                    };
                }
                solid = o.fill.is_some();
                let way = d.outline.clone();
                drawn(d, &Path::poly(&hull, true), line, &mut items);
                if e.kind() == "arrow" {
                    let heads = [
                        (true, j.str("startArrowhead")),
                        (
                            false,
                            match j.get("endArrowhead") {
                                None => Some("arrow"),
                                _ => j.str("endArrowhead"),
                            },
                        ),
                    ];
                    for (start, head) in heads {
                        if let Some(head) = head {
                            arrowhead(e, &way, start, head, &o, back, &mut items);
                        }
                    }
                }
            }
            "freedraw" => {
                let points = e.points();
                hull = points.to_vec();
                solid = looped(points) && under.is_some();
                if solid {
                    let few = rough::simplify(points, 0.75);
                    let d = rough::curve(&few, &options(e, false));
                    drawn(d, &Path::poly(points, true), None, &mut items);
                }
                let press = match j.get("pressures") {
                    Some(J::Nums(v)) if !j.flag("simulatePressure") => v.as_slice(),
                    _ => &[],
                };
                if let Some(c) = color(j, "strokeColor") {
                    let edge = crate::freehand::outline(points, press, e.stroke() * 4.25, true);
                    items.push(Item::fill(crate::freehand::smooth(&edge), c));
                }
            }
            "text" => {
                solid = true;
                hull = area.corners().to_vec();
                let boxed = j
                    .str("containerId")
                    .and_then(|c| self.index.get(c))
                    .is_some_and(|c| self.els[*c].kind() == "arrow");
                items.push(Item::Text(Text {
                    background: boxed.then_some(back),
                    ..self.words_of(e, j.str("text").unwrap_or("").into())
                }));
            }
            "image" => {
                solid = true;
                let shape = outline(e, 0.0);
                hull = flat(&shape);
                let crop = j.some("crop").and_then(|c| {
                    let (w, h) = (c.num("naturalWidth")?, c.num("naturalHeight")?);
                    (w > 0.0 && h > 0.0).then(|| {
                        r(
                            c.num("x").unwrap_or(0.0) / w,
                            c.num("y").unwrap_or(0.0) / h,
                            c.num("width").unwrap_or(w) / w,
                            c.num("height").unwrap_or(h) / h,
                        )
                    })
                });
                let flip = match j.get("scale") {
                    Some(J::Nums(v)) if v.len() == 2 => (v[0] < 0.0, v[1] < 0.0),
                    _ => (false, false),
                };
                match picture {
                    Some(data) => items.push(Item::Image {
                        area,
                        angle: 0.0,
                        flip,
                        opacity: j.num("opacity").unwrap_or(100.0) / 100.0,
                        crop: crop.unwrap_or(r(0.0, 0.0, 1.0, 1.0)),
                        data,
                        keep_aspect: false,
                    }),
                    None => items.push(Item::Path {
                        path: shape,
                        fill: Some(Color([0xe7, 0xe7, 0xe7, 255]).into()),
                        line: None,
                    }),
                }
            }
            "frame" | "magicframe" => {
                solid = false;
                hull = area.corners().to_vec();
                let c = Color([0xbb, 0xbb, 0xbb, 255]);
                items.push(Item::line(
                    Path::round_rect(area, 8.0, 8.0),
                    Line::solid(c, 2.0),
                ));
                items.push(Item::Text(Text {
                    spans: vec![Span {
                        text: j
                            .str("name")
                            .filter(|n| !n.is_empty())
                            .unwrap_or("Frame")
                            .into(),
                        size: 14.0,
                        ..Default::default()
                    }],
                    color: Color([0x99, 0x99, 0x99, 255]),
                    area: r(0.0, -21.0, area.w, 18.0),
                    h: Align::Start,
                    v: Align::Start,
                    wrap: false,
                    clip: true,
                    line_height: 1.25,
                    angle: 0.0,
                    pivot: center,
                    background: None,
                }));
            }
            _ => {
                hull = area.corners().to_vec();
            }
        }
        let extent = turn_items(&mut items, center, angle, &*self.fonts)
            .map_or(area, |b| b.union(&area.turned(angle)));
        for q in &mut hull {
            *q = q.rotate(center, angle);
        }
        let clip = j
            .str("frameId")
            .and_then(|f| self.index.get(f))
            .map(|f| self.els[*f].rect());
        Shape {
            id: e.id.clone(),
            kind: if e.is_line() {
                Kind::Line
            } else if e.is_frame() {
                Kind::Frame
            } else {
                Kind::Box
            },
            at,
            rect: area.shift(at),
            angle,
            points: if e.is_line() {
                e.points()
                    .iter()
                    .map(|q| q.rotate(center, angle) + at)
                    .collect()
            } else {
                Vec::new()
            },
            hull,
            solid,
            extent,
            items: Arc::new(items),
            rev: fresh(),
            locked: j.flag("locked"),
            connectable: e.bindable(),
            resizable: !e.elbowed(),
            rotatable: !e.is_frame() && !e.elbowed(),
            clip,
        }
    }

    /// The text of a text element, relative to its corner.
    fn words_of(&self, e: &El, text: String) -> Text {
        let j = &e.j;
        let family = j.num("fontFamily").unwrap_or(5.0);
        Text {
            spans: vec![Span {
                text,
                size: j.num("fontSize").unwrap_or(20.0).clamp(0.1, 2000.0),
                face: font(family),
                ..Default::default()
            }],
            color: color(j, "strokeColor").unwrap_or(Color([0; 4])),
            area: e.area(),
            h: match j.str("textAlign") {
                Some("center") => Align::Middle,
                Some("right") => Align::End,
                _ => Align::Start,
            },
            v: Align::Start,
            wrap: false,
            clip: false,
            line_height: j
                .num("lineHeight")
                .filter(|v| (0.1..20.0).contains(v))
                .unwrap_or(line_height(family)),
            angle: 0.0,
            pivot: e.area().center(),
            background: None,
        }
    }

    fn label_of(&self, i: usize) -> Option<usize> {
        self.els[i]
            .j
            .list("boundElements")
            .iter()
            .filter(|b| b.str("type") == Some("text"))
            .find_map(|b| self.index.get(b.str("id")?).copied())
            .filter(|t| self.els[*t].j.str("containerId") == Some(&*self.els[i].id))
    }

    /// The arrows tied to element `i`.
    fn arrows_of(&self, i: usize) -> Vec<usize> {
        self.els[i]
            .j
            .list("boundElements")
            .iter()
            .filter(|b| b.str("type") == Some("arrow"))
            .filter_map(|b| self.index.get(b.str("id")?).copied())
            .collect()
    }

    /// The width a label may have in its container.
    fn room(&self, c: &El, size: f64) -> f64 {
        let b = c.area();
        match c.kind() {
            "arrow" => (0.7 * b.w).max(size * 11.0),
            "ellipse" => (b.w / 2.0 * std::f64::consts::SQRT_2).round() - 2.0 * PADDING,
            "diamond" => (b.w / 2.0).round() - 2.0 * PADDING,
            _ => b.w - 2.0 * PADDING,
        }
        .max(1.0)
    }

    /// Breaks and places the text of element `t` anew, and makes room for it
    /// in its container.
    fn refit(&mut self, t: usize) {
        let e = &self.els[t];
        let j = &e.j;
        let original = j
            .str("originalText")
            .or(j.str("text"))
            .unwrap_or("")
            .to_string();
        let style = self.words_of(e, original.clone());
        let span = &style.spans[0];
        let container = j
            .str("containerId")
            .and_then(|c| self.index.get(c))
            .copied();
        let old = e.rect();
        let fixed = !matches!(j.get("autoResize"), Some(J::Bool(false)));
        let limit = match container {
            Some(c) => Some(self.room(&self.els[c], span.size)),
            None if !fixed => Some(old.w.max(1.0)),
            None => None,
        };
        let text = match limit {
            Some(w) => text::wrapped(span, w, &*self.fonts),
            None => original,
        };
        let shown = Span {
            text: text.clone(),
            ..span.clone()
        };
        let (mut w, h) = text::measure(&shown, style.line_height, None, &*self.fonts);
        if container.is_none() && !fixed {
            w = old.w;
        }
        let align = style.h;
        self.els[t].j.set("text", text);
        let mut grown = None;
        let to = match container {
            None => {
                let x = match align {
                    Align::Start => old.x,
                    Align::Middle => old.x + (old.w - w) / 2.0,
                    Align::End => old.right() - w,
                };
                r(x, old.y, w, h)
            }
            Some(c) if self.els[c].is_line() => {
                let e = &self.els[c];
                let round = e.j.some("roundness").is_some();
                let q = label_place(&self.shapes[c].points, round);
                r(q.x - w / 2.0, q.y - h / 2.0, w, h)
            }
            Some(c) => {
                let e = &self.els[c];
                let mut b = e.rect();
                let (pad, full) = match e.kind() {
                    "ellipse" => {
                        let k = 1.0 - std::f64::consts::FRAC_1_SQRT_2;
                        (
                            p(b.w / 2.0 * k, b.h / 2.0 * k),
                            (h.ceil() + 2.0 * PADDING) * std::f64::consts::SQRT_2,
                        )
                    }
                    "diamond" => (p(b.w / 4.0, b.h / 4.0), 2.0 * (h.ceil() + 2.0 * PADDING)),
                    _ => (p(0.0, 0.0), h.ceil() + 2.0 * PADDING),
                };
                let mut pad = pad;
                if b.h + 0.5 < full {
                    let full = full.round();
                    pad.y *= full / b.h.max(1.0);
                    b.h = full;
                    grown = Some((c, b));
                }
                let inner = r(
                    b.x + pad.x + PADDING,
                    b.y + pad.y + PADDING,
                    b.w - 2.0 * (pad.x + PADDING),
                    b.h - 2.0 * (pad.y + PADDING),
                );
                let x = match align {
                    Align::Start => inner.x,
                    Align::Middle => inner.x + (inner.w - w) / 2.0,
                    Align::End => inner.right() - w,
                };
                let y = match self.els[t].j.str("verticalAlign") {
                    Some("top") => inner.y,
                    Some("bottom") => inner.bottom() - h,
                    _ => inner.y + (inner.h - h) / 2.0,
                };
                let angle = e.angle();
                let mid = p(x + w / 2.0, y + h / 2.0).rotate(b.center(), angle);
                self.els[t].j.set("angle", angle);
                r(mid.x - w / 2.0, mid.y - h / 2.0, w, h)
            }
        };
        self.els[t].set_rect(r(neat(to.x), neat(to.y), neat(to.w), neat(to.h)));
        self.redraw(t);
        if let Some((c, b)) = grown {
            self.els[c].set_rect(b);
            self.redraw(c);
            self.follow(&[c], &HashSet::new());
        }
    }

    /// Moves the arrows tied to `changed`, except those in `not`.
    fn follow(&mut self, changed: &[usize], not: &HashSet<usize>) {
        let mut arrows: Vec<usize> = Vec::new();
        for &i in changed {
            for a in self.arrows_of(i) {
                if !not.contains(&a) && !arrows.contains(&a) {
                    arrows.push(a);
                }
            }
        }
        for a in arrows {
            self.retie(a);
        }
    }

    /// The point an arrow's end sits at on element `s`, coming from `near`.
    fn tied_point(&self, s: usize, binding: &J, near: P) -> P {
        let e = &self.els[s];
        let b = e.rect();
        let c = b.center();
        let angle = e.angle();
        if let Some(J::Nums(f)) = binding
            .get("fixedPoint")
            .filter(|_| binding.num("focus").is_none() || binding.str("mode").is_some())
        {
            if f.len() == 2 {
                let q = b.at(p(f[0], f[1])).rotate(c, angle);
                if binding.str("mode") != Some("orbit") {
                    return q;
                }
                return self.on_outline(s, near, q, 5.0).unwrap_or(q);
            }
        }
        let aim = focus_point(e, binding.num("focus").unwrap_or(0.0), near);
        let gap = binding.num("gap").unwrap_or(1.0).clamp(0.0, 200.0);
        if gap == 0.0 {
            return aim;
        }
        self.on_outline(s, near, aim, gap).unwrap_or(aim)
    }

    /// Where the line from `near` through `aim` first meets the outline of
    /// element `s`, `gap` off.
    fn on_outline(&self, s: usize, near: P, aim: P, gap: f64) -> Option<P> {
        let e = &self.els[s];
        let b = e.rect();
        let hull: Vec<P> = flat(&outline(e, gap))
            .into_iter()
            .map(|q| (q + e.at()).rotate(b.center(), e.angle()))
            .collect();
        let far = near
            + (aim - near).unit() * (near.dist(aim) + near.dist(b.center()) + 2.0 * b.w.max(b.h));
        let n = hull.len();
        (0..n)
            .filter_map(|i| crossing(near, far, hull[i], hull[(i + 1) % n]))
            .min_by(|a, b| near.dist(*a).total_cmp(&near.dist(*b)))
    }

    /// Puts the ends of arrow `a` where the shapes they are tied to are.
    fn retie(&mut self, a: usize) {
        let mut points = self.shapes[a].points.clone();
        let n = points.len();
        if n < 2 {
            return;
        }
        let ends = ["startBinding", "endBinding"].map(|k| {
            let b = self.els[a].j.some(k)?;
            let s = *self.index.get(b.str("elementId")?)?;
            Some((s, b.clone()))
        });
        if self.els[a].elbowed() {
            let mut out = [None, None];
            let mut e = Ends {
                jetty: (30.0, 30.0),
                ports: (route::ALL, route::ALL),
                ..Default::default()
            };
            let place = |end: &Option<(usize, J)>, q: P| match end {
                Some((s, b)) => {
                    let el = &self.els[*s];
                    let rect = el.rect();
                    let q = match b.get("fixedPoint") {
                        Some(J::Nums(f)) if f.len() == 2 => {
                            rect.at(p(f[0], f[1])).rotate(rect.center(), el.angle())
                        }
                        _ => q,
                    };
                    // the box that has the end on its side
                    let mut area = rect.turned(el.angle()).grow(ELBOW_GAP);
                    if q.x > area.x && q.x < area.right() && q.y > area.y && q.y < area.bottom() {
                        area = snug(area, q);
                    }
                    (q, Some(area))
                }
                None => (q, None),
            };
            let (from, source) = place(&ends[0], points[0]);
            let (to, target) = place(&ends[1], points[n - 1]);
            e.from = Some(from);
            e.to = Some(to);
            e.source = source;
            e.target = target;
            for (out, (q, area)) in out.iter_mut().zip([(from, source), (to, target)]) {
                *out = area.map(|b| {
                    let d = q - b.center();
                    if (d.x / b.w.max(1.0)).abs() > (d.y / b.h.max(1.0)).abs() {
                        p(d.x.signum(), 0.0)
                    } else {
                        p(0.0, d.y.signum())
                    }
                });
            }
            if !self.fixed(a).is_empty() && self.stretch(a, (from, to), out) {
                return;
            }
            if from.dist(to) < 60.0 {
                let k = (from.dist(to) / 2.5).max(1.0);
                e.jetty = (k, k);
            }
            let mut way = vec![from];
            way.extend(route::orthogonal(&e));
            way.push(to);
            self.put_points(a, straighten(way));
            return;
        }
        // both ends first look at where the other one is
        for _ in 0..2 {
            for (k, end) in ends.iter().enumerate() {
                if let Some((s, b)) = end {
                    let (i, near) = if k == 0 { (0, 1) } else { (n - 1, n - 2) };
                    let mut from = points[near];
                    if n == 2 {
                        // two shapes that are tied: from the middle of the other
                        if let Some((o, _)) = &ends[1 - k] {
                            if self.shapes[*s].rect.contains(from) {
                                from = self.shapes[*o].rect.center();
                            }
                        }
                    }
                    points[i] = self.tied_point(*s, b, from);
                }
            }
        }
        self.put_points(a, points);
    }

    /// The parts of an elbow arrow that were put where they are, each by the
    /// point it ends at.
    fn fixed(&self, i: usize) -> Vec<usize> {
        self.els[i]
            .j
            .list("fixedSegments")
            .iter()
            .filter_map(|s| s.num("index"))
            .map(|n| n.max(0.0) as usize)
            .collect()
    }

    /// Keeps the `fixed` parts in the file, as `points` has them.
    fn fix(&mut self, i: usize, fixed: &[usize], special: [bool; 2]) {
        let e = &mut self.els[i];
        let points = e.points().to_vec();
        let pair = |q: P| J::Nums(vec![q.x, q.y]);
        let list: Vec<J> = fixed
            .iter()
            .filter(|k| (1..points.len()).contains(*k))
            .map(|k| {
                obj([
                    ("index", (*k as f64).into()),
                    ("start", pair(points[k - 1])),
                    ("end", pair(points[*k])),
                ])
            })
            .collect();
        e.j.set(
            "fixedSegments",
            if list.is_empty() {
                J::Null
            } else {
                J::Arr(list)
            },
        );
        for (key, on) in ["startIsSpecial", "endIsSpecial"].into_iter().zip(special) {
            e.j.set(key, on);
        }
        e.dirty = true;
    }

    /// Moves the ends of an elbow arrow that has fixed parts: only the parts
    /// next to the ends change (Excalidraw's `handleEndpointDrag`). `out`:
    /// where the arrow leaves what it is tied to. Whether that was possible.
    fn stretch(&mut self, i: usize, (from, to): (P, P), out: [Option<P>; 2]) -> bool {
        let v = self.shapes[i].points.clone();
        let n = v.len();
        let mut fixed = self.fixed(i);
        let mut special = ["startIsSpecial", "endIsSpecial"].map(|k| self.els[i].j.flag(k));
        let skip = special.map(usize::from);
        if n < 4 + skip[0] + skip[1] || fixed.iter().any(|k| *k < 2 || *k + 2 > n) {
            return false;
        }
        let level = |a: P, b: P| (a.x - b.x).abs() > (a.y - b.y).abs();
        // the points from an end to the first part that stays
        let way = |end: P, near: P, next: P, out: Option<P>| -> (Vec<P>, bool) {
            let across = level(near, next);
            match out {
                Some(u) if (u.x != 0.0) == across => {
                    let stub = end + u * STUB;
                    let turn = if across {
                        p(stub.x, next.y)
                    } else {
                        p(next.x, stub.y)
                    };
                    (vec![end, stub, turn], true)
                }
                _ => {
                    let turn = if across {
                        p(end.x, near.y)
                    } else {
                        p(near.x, end.y)
                    };
                    (vec![end, turn], false)
                }
            }
        };
        let (mut points, stub) = way(from, v[1 + skip[0]], v[2 + skip[0]], out[0]);
        if stub != special[0] {
            for k in fixed.iter_mut() {
                *k = if stub { *k + 1 } else { *k - 1 };
            }
            special[0] = stub;
        }
        points.extend(&v[2 + skip[0]..n - 2 - skip[1]]);
        let (tail, stub) = way(to, v[n - 2 - skip[1]], v[n - 3 - skip[1]], out[1]);
        special[1] = stub;
        points.extend(tail.into_iter().rev());
        self.put_points(i, points);
        self.fix(i, &fixed, special);
        true
    }

    /// Gives a line new points and places its label.
    fn put_points(&mut self, i: usize, points: Vec<P>) {
        let Some(&first) = points.first() else { return };
        let rel: Vec<P> = points
            .iter()
            .map(|q| p(neat(q.x - first.x), neat(q.y - first.y)))
            .collect();
        let size = R::around(rel.iter().copied()).unwrap_or_default();
        let e = &mut self.els[i];
        e.j.set("x", neat(first.x));
        e.j.set("y", neat(first.y));
        e.j.set("width", neat(size.w));
        e.j.set("height", neat(size.h));
        e.j.set("angle", 0.0);
        e.j.set("points", J::Points(rel));
        if e.j.some("fixedSegments").is_some() {
            e.j.set("fixedSegments", J::Null);
        }
        self.redraw(i);
        if let Some(t) = self.label_of(i) {
            self.refit(t);
        }
    }

    fn at_ids(&self, ids: &[Id]) -> Vec<usize> {
        ids.iter()
            .filter_map(|id| self.index.get(id).copied())
            .collect()
    }

    /// The elements `ids`, their labels, and what is in the frames.
    fn with_parts(&self, ids: &[Id]) -> Vec<usize> {
        let mut out = self.at_ids(ids);
        let frames: HashSet<&str> = out
            .iter()
            .filter(|i| self.els[**i].is_frame())
            .map(|i| &*self.els[*i].id)
            .collect();
        if !frames.is_empty() {
            for (i, e) in self.els.iter().enumerate() {
                if e.j.str("frameId").is_some_and(|f| frames.contains(f)) {
                    out.push(i);
                }
            }
        }
        for i in out.clone() {
            out.extend(self.label_of(i));
        }
        let mut seen = HashSet::new();
        out.retain(|i| seen.insert(*i));
        out
    }

    fn base(&self, kind: &str, b: R) -> J {
        let n = &self.next;
        let get = |k: &str| n.get(k).cloned().unwrap_or(J::Null);
        let round = match kind {
            "rectangle" | "image" if n.flag("round") => obj([("type", 3.0.into())]),
            "diamond" if n.flag("round") => obj([("type", 2.0.into())]),
            "line" if n.flag("round") => obj([("type", 2.0.into())]),
            "arrow" if n.str("arrow") == Some("round") => obj([("type", 2.0.into())]),
            _ => J::Null,
        };
        let plain = matches!(kind, "image" | "frame");
        obj([
            ("id", random_id(21).into()),
            ("type", kind.into()),
            ("x", neat(b.x).into()),
            ("y", neat(b.y).into()),
            ("width", neat(b.w).into()),
            ("height", neat(b.h).into()),
            ("angle", 0.0.into()),
            (
                "strokeColor",
                if kind == "frame" {
                    "#bbb".into()
                } else {
                    get("strokeColor")
                },
            ),
            (
                "backgroundColor",
                if plain || matches!(kind, "text") {
                    "transparent".into()
                } else {
                    get("backgroundColor")
                },
            ),
            ("fillStyle", get("fillStyle")),
            ("strokeWidth", get("strokeWidth")),
            (
                "strokeStyle",
                if plain {
                    "solid".into()
                } else {
                    get("strokeStyle")
                },
            ),
            (
                "roughness",
                if kind == "frame" {
                    0.0.into()
                } else {
                    get("roughness")
                },
            ),
            ("opacity", get("opacity")),
            ("groupIds", J::Arr(Vec::new())),
            ("frameId", J::Null),
            ("index", J::Null),
            ("roundness", if plain { J::Null } else { round }),
            ("seed", ((random() >> 33) as f64).into()),
            ("version", 1.0.into()),
            ("versionNonce", 0.0.into()),
            ("isDeleted", false.into()),
            ("boundElements", J::Null),
            ("updated", 1.0.into()),
            ("link", J::Null),
            ("locked", false.into()),
        ])
    }

    fn insert(&mut self, at: usize, j: J) -> usize {
        let id: Id = j.str("id").unwrap_or("").into();
        self.els.insert(
            at,
            El {
                id: id.clone(),
                j,
                span: 0..0,
                dirty: true,
            },
        );
        self.rebuild();
        self.index[&id]
    }

    fn frame_at(&self, b: R) -> Option<Id> {
        let c = b.center();
        self.els
            .iter()
            .rev()
            .find(|e| e.is_frame() && e.rect().contains(c))
            .map(|e| e.id.clone())
    }

    /// Adds `id` to the list of what is tied to element `i`.
    fn tie(&mut self, i: usize, id: &str, kind: &str) {
        let entry = obj([("id", id.into()), ("type", kind.into())]);
        let e = &mut self.els[i];
        let mut list = e.j.list("boundElements").to_vec();
        if !list.iter().any(|b| b.str("id") == Some(id)) {
            list.push(entry);
            e.j.set("boundElements", J::Arr(list));
            self.redraw(i);
        }
    }

    fn untie(&mut self, i: usize, id: &str) {
        let e = &mut self.els[i];
        let mut list = e.j.list("boundElements").to_vec();
        let n = list.len();
        list.retain(|b| b.str("id") != Some(id));
        if list.len() < n {
            e.j.set("boundElements", J::Arr(list));
            self.redraw(i);
        }
    }

    fn new_text(&self, at: P, container: Option<&El>) -> J {
        let mut j = self.base("text", r(at.x, at.y, 0.0, 0.0));
        let n = &self.next;
        let get = |k: &str| n.get(k).cloned().unwrap_or(J::Null);
        let family = n.num("fontFamily").unwrap_or(5.0);
        j.set("text", "");
        j.set("fontSize", get("fontSize"));
        j.set("fontFamily", get("fontFamily"));
        match container {
            Some(c) => {
                j.set("textAlign", "center");
                j.set("verticalAlign", "middle");
                j.set("containerId", c.id.to_string());
                j.set(
                    "strokeColor",
                    c.j.get("strokeColor").cloned().unwrap_or(J::Null),
                );
                j.set("groupIds", J::Arr(c.j.list("groupIds").to_vec()));
                j.set("frameId", c.j.get("frameId").cloned().unwrap_or(J::Null));
                j.set(
                    "opacity",
                    c.j.get("opacity").cloned().unwrap_or(J::Num(100.0)),
                );
            }
            None => {
                j.set("textAlign", get("textAlign"));
                j.set("verticalAlign", "top");
                j.set("containerId", J::Null);
            }
        }
        j.set("originalText", "");
        j.set("autoResize", true);
        j.set("lineHeight", line_height(family));
        j
    }

    fn outermost(&self, i: usize) -> Option<&str> {
        match self.els[i].j.list("groupIds").last() {
            Some(J::Str(s)) => Some(s),
            _ => None,
        }
    }
}

/// The box `b` cut so that `q`, which is inside it, is on its nearest side.
fn snug(b: R, q: P) -> R {
    let d = [q.x - b.x, b.right() - q.x, q.y - b.y, b.bottom() - q.y];
    let k = (0..4).min_by(|a, b| d[*a].total_cmp(&d[*b])).unwrap_or(0);
    match k {
        0 => r(q.x, b.y, b.right() - q.x, b.h),
        1 => r(b.x, b.y, q.x - b.x, b.h),
        2 => r(b.x, q.y, b.w, b.bottom() - q.y),
        _ => r(b.x, b.y, b.w, q.y - b.y),
    }
}

/// Without the points in the middle of a straight line.
pub fn straighten(points: Vec<P>) -> Vec<P> {
    let mut out: Vec<P> = Vec::with_capacity(points.len());
    for q in points {
        while out.len() >= 2 {
            let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
            let flat = ((a.x - b.x).abs() < 0.05 && (b.x - q.x).abs() < 0.05)
                || ((a.y - b.y).abs() < 0.05 && (b.y - q.y).abs() < 0.05);
            if !flat {
                break;
            }
            out.pop();
        }
        if out.last().is_none_or(|l| l.dist(q) > 0.01) {
            out.push(q);
        }
    }
    if out.len() == 1 {
        out.push(out[0]);
    }
    out
}

/// Joins parts of an elbow arrow that are in line now, and drops those with
/// no length to speak of. Parts at the ends are not fixed.
fn tidy(mut v: Vec<P>, mut fixed: Vec<usize>) -> (Vec<P>, Vec<usize>) {
    let way = |a: P, b: P| {
        let d = b - a;
        if d.x.abs() > d.y.abs() {
            p(d.x.signum(), 0.0)
        } else {
            p(0.0, d.y.signum())
        }
    };
    let mut k = 1;
    while k + 1 < v.len() {
        let (a, b, c) = (v[k - 1], v[k], v[k + 1]);
        if a.dist(b) < 0.01 || b.dist(c) < 0.01 || way(a, b) == way(b, c) {
            // parts k and k + 1 are one
            v.remove(k);
            for f in fixed.iter_mut().filter(|f| **f > k) {
                *f -= 1;
            }
            k = k.saturating_sub(1).max(1);
        } else if k >= 2 && a.dist(b) < 1.0 {
            // a step too short to see: what is before and after it is one
            let level = way(b, c).x != 0.0;
            let fits = |q: &mut P, to: P| {
                if level {
                    q.y = to.y;
                } else {
                    q.x = to.x;
                }
            };
            if k + 2 < v.len() {
                fits(&mut v[k + 1], a);
            } else if k > 2 {
                fits(&mut v[k - 2], c);
            }
            v.drain(k - 1..=k);
            fixed.retain(|f| *f != k);
            for f in fixed.iter_mut().filter(|f| **f > k) {
                *f -= 2;
            }
            k = 1;
        } else {
            k += 1;
        }
    }
    let n = v.len();
    fixed.retain(|f| *f > 1 && *f + 1 < n);
    fixed.sort_unstable();
    fixed.dedup();
    (v, fixed)
}

/// Turns what is drawn around `c`, and gives the box it covers.
pub fn turn_items(items: &mut [Item], c: P, angle: f64, fonts: &dyn text::Measure) -> Option<R> {
    let turn = |path: &mut Path| {
        if angle != 0.0 {
            *path = path.map(|q| q.rotate(c, angle));
        }
    };
    let mut all: Option<R> = None;
    for item in items {
        let b = match item {
            Item::Path { path, fill, line } => {
                turn(path);
                if let Some(Fill {
                    to: Some((_, a, b)),
                    ..
                }) = fill
                {
                    *a = a.rotate(c, angle);
                    *b = b.rotate(c, angle);
                }
                let w = line.as_ref().map_or(0.0, |l| l.width / 2.0);
                path.bounds().map(|b| b.grow(w))
            }
            Item::Hatch {
                lines,
                shape,
                width,
                ..
            } => {
                turn(lines);
                turn(shape);
                lines.bounds().map(|b| b.grow(*width / 2.0))
            }
            Item::Text(t) => {
                if angle != 0.0 {
                    if t.angle == 0.0 {
                        t.pivot = c;
                    } else {
                        // turned already: its middle goes around
                        let m = t.area.center().rotate(t.pivot, t.angle).rotate(c, angle);
                        t.area = r(
                            m.x - t.area.w / 2.0,
                            m.y - t.area.h / 2.0,
                            t.area.w,
                            t.area.h,
                        );
                        t.pivot = m;
                    }
                    t.angle += angle;
                }
                let b = if t.clip {
                    t.area
                } else {
                    text::layout(t, fonts).area
                };
                R::around(b.corners().map(|q| q.rotate(t.pivot, t.angle)))
            }
            Item::Image { area, angle: a, .. } => {
                let m = area.center().rotate(c, angle);
                *area = r(m.x - area.w / 2.0, m.y - area.h / 2.0, area.w, area.h);
                *a += angle;
                Some(area.turned(*a))
            }
        };
        all = match (all, b) {
            (Some(a), Some(b)) => Some(a.union(&b)),
            (a, b) => a.or(b),
        };
    }
    all
}

/// How far off its middle the line from `a` to `b` passes shape `e`.
fn focus_distance(e: &El, a: P, b: P) -> f64 {
    let area = e.rect();
    let c = area.center();
    if a.dist(b) < 1e-6 {
        return 0.0;
    }
    let ra = a.rotate(c, -e.angle());
    let rb = b.rotate(c, -e.angle());
    let sign = -(rb - a).cross(rb - c).signum();
    let far = rb + (rb - ra).unit() * (area.w * 2.0).max(area.h * 2.0);
    let diamond = e.kind() == "diamond";
    let lines = if diamond {
        [
            (p(c.x, area.y - area.h), p(c.x, area.y + area.h * 2.0)),
            (p(area.x - area.w, c.y), p(area.x + area.w * 2.0, c.y)),
        ]
    } else {
        [
            (
                p(area.x - area.w, area.y - area.h),
                p(area.x + area.w * 2.0, area.y + area.h * 2.0),
            ),
            (
                p(area.x + area.w * 2.0, area.y - area.h),
                p(area.x - area.w, area.y + area.h * 2.0),
            ),
        ]
    };
    let mut hits: Vec<P> = lines
        .iter()
        .filter_map(|(f, t)| crossing(rb, far, *f, *t))
        .collect();
    hits.sort_by(|g, h| g.dist(rb).total_cmp(&h.dist(rb)));
    hits.iter()
        .enumerate()
        .map(|(i, q)| {
            let half = if diamond {
                if i == 0 {
                    area.h / 2.0
                } else {
                    area.w / 2.0
                }
            } else {
                area.w.hypot(area.h) / 2.0
            };
            sign * c.dist(*q) / half.max(1e-6)
        })
        .min_by(|a, b| a.abs().total_cmp(&b.abs()))
        .unwrap_or(0.0)
}

fn focus_point(e: &El, focus: f64, near: P) -> P {
    let b = e.rect();
    let c = b.center();
    if focus == 0.0 {
        return c;
    }
    let base = if e.kind() == "diamond" {
        [
            p(b.x, c.y),
            p(c.x, b.y),
            p(b.right(), c.y),
            p(c.x, b.bottom()),
        ]
    } else {
        b.corners()
    };
    let k = base.map(|q| (c + (q - c) * focus.abs()).rotate(c, e.angle()));
    let side = |i: usize, j: usize| (near - k[i]).cross(k[j] - k[i]);
    let up = focus > 0.0;
    for i in 0..4 {
        let (next, prev) = ((i + 1) % 4, (i + 3) % 4);
        let after = (i + 2) % 4;
        if side(i, next) > 0.0
            && (if up {
                side(next, after) < 0.0
            } else {
                side(prev, i) < 0.0
            })
        {
            return if up { k[next] } else { k[i] };
        }
    }
    if up {
        k[0]
    } else {
        k[3]
    }
}

/// The distance from `q` to the outline of `e`; negative inside.
fn off_outline(e: &El, q: P) -> f64 {
    let b = e.rect();
    let hull = flat(&outline(e, 0.0));
    let q = q.rotate(b.center(), -e.angle()) - e.at();
    let n = hull.len();
    let d = (0..n)
        .map(|i| segment_distance(q, hull[i], hull[(i + 1) % n]))
        .fold(f64::MAX, f64::min);
    if inside(q, &hull) {
        -d
    } else {
        d
    }
}

fn swatch(j: &J, key: &str) -> Value {
    Value::Color(j.str(key).and_then(Color::parse).filter(|c| c.0[3] > 0))
}

impl Model for Scene {
    fn shapes(&self) -> &[Shape] {
        &self.shapes
    }

    fn index(&self, id: &str) -> Option<usize> {
        self.index.get(id).copied()
    }

    fn owner(&self, id: &str) -> Id {
        self.index(id)
            .and_then(|i| self.els[i].j.str("containerId"))
            .and_then(|c| self.index(c))
            .map_or_else(|| id.into(), |c| self.els[c].id.clone())
    }

    fn group_of(&self, id: &str) -> Vec<Id> {
        let id = self.owner(id);
        let Some(g) = self.index(&id).and_then(|i| self.outermost(i)) else {
            return vec![id];
        };
        (0..self.els.len())
            .filter(|i| self.outermost(*i) == Some(g))
            .map(|i| self.els[i].id.clone())
            .filter(|i| self.owner(i) == *i)
            .collect()
    }

    fn translate(&mut self, ids: &[Id], by: P) {
        let all = self.with_parts(ids);
        let set: HashSet<usize> = all.iter().copied().collect();
        // an arrow that moves without what it is tied to lets go of it
        for &i in &all {
            for key in ["startBinding", "endBinding"] {
                let other = self.els[i]
                    .j
                    .some(key)
                    .and_then(|b| b.str("elementId"))
                    .and_then(|id| self.index.get(id))
                    .copied();
                if let Some(o) = other.filter(|o| !set.contains(o)) {
                    let id = self.els[i].id.clone();
                    self.els[i].j.set(key, J::Null);
                    let tail = if key == "startBinding" {
                        "endBinding"
                    } else {
                        "startBinding"
                    };
                    let still = self.els[i].j.some(tail).and_then(|b| b.str("elementId"))
                        == Some(&*self.els[o].id);
                    if !still {
                        self.untie(o, &id);
                    }
                }
            }
        }
        for &i in &all {
            self.moved(i, by);
        }
        self.follow(&all, &set);
    }

    fn dropped(&mut self, ids: &[Id]) {
        for i in self.at_ids(ids) {
            if self.els[i].is_frame() {
                continue;
            }
            let frame = self.frame_at(self.els[i].rect());
            // a frame that moves along keeps what it holds
            if frame.as_deref() == self.els[i].j.str("frameId") {
                continue;
            }
            for k in [Some(i), self.label_of(i)].into_iter().flatten() {
                let v = frame.as_ref().map_or(J::Null, |f| f.to_string().into());
                self.els[k].j.set("frameId", v);
                self.redraw(k);
            }
        }
    }

    fn set_rect(&mut self, id: &str, to: R, scale: bool) {
        let Some(i) = self.index(id) else { return };
        let from = self.els[i].rect();
        let to = r(
            neat(to.x),
            neat(to.y),
            neat(to.w.max(1.0)),
            neat(to.h.max(1.0)),
        );
        let k = p(
            if from.w > 1e-6 { to.w / from.w } else { 1.0 },
            if from.h > 1e-6 { to.h / from.h } else { 1.0 },
        );
        match self.els[i].kind() {
            "line" | "arrow" | "freedraw" => {
                let area = self.els[i].area();
                let pts: Vec<P> = self.els[i]
                    .points()
                    .iter()
                    .map(|q| p((q.x - area.x) * k.x, (q.y - area.y) * k.y))
                    .collect();
                let first = pts.first().copied().unwrap_or_default();
                let e = &mut self.els[i];
                e.j.set(
                    "points",
                    J::Points(
                        pts.iter()
                            .map(|q| p(neat(q.x - first.x), neat(q.y - first.y)))
                            .collect(),
                    ),
                );
                e.set_rect(r(neat(to.x + first.x), neat(to.y + first.y), to.w, to.h));
                let special = ["startIsSpecial", "endIsSpecial"].map(|k| e.j.flag(k));
                let fixed = self.fixed(i);
                if !fixed.is_empty() {
                    self.fix(i, &fixed, special);
                }
            }
            "text" => {
                let e = &mut self.els[i];
                if scale {
                    let size = (e.n("fontSize") * k.y).clamp(1.0, 2000.0);
                    e.j.set("fontSize", neat(size));
                    e.set_rect(to);
                } else {
                    e.j.set("autoResize", false);
                    e.set_rect(r(to.x, from.y, to.w, from.h));
                }
                self.refit(i);
                self.follow(&[i], &HashSet::new());
                return;
            }
            _ => self.els[i].set_rect(to),
        }
        self.redraw(i);
        if self.els[i].is_frame() {
            let kids: Vec<usize> = (0..self.els.len())
                .filter(|k| self.els[*k].j.str("frameId") == Some(id))
                .collect();
            for k in kids {
                self.shapes[k].clip = Some(to);
            }
        }
        if let Some(t) = self.label_of(i) {
            self.refit(t);
        }
        self.follow(&[i], &HashSet::new());
    }

    fn set_angle(&mut self, id: &str, angle: f64) {
        let Some(i) = self.index(id) else { return };
        let turn = angle.rem_euclid(std::f64::consts::TAU);
        self.els[i].j.set("angle", turn);
        self.redraw(i);
        if let Some(t) = self.label_of(i) {
            self.refit(t);
        }
        self.follow(&[i], &HashSet::new());
    }

    fn set_points(&mut self, id: &str, points: Vec<P>) {
        let Some(i) = self.index(id) else { return };
        if self.els[i].is_line() && points.len() >= 2 {
            if self.els[i].elbowed() && !self.fixed(i).is_empty() {
                // the ends: the parts that were moved stay
                let last = self.shapes[i].points.len() - 1;
                self.shapes[i].points[0] = points[0];
                self.shapes[i].points[last] = points[points.len() - 1];
                self.retie(i);
                return;
            }
            self.put_points(i, points);
            if self.els[i].elbowed() {
                self.retie(i);
            }
        }
    }

    fn hold_part(&self, id: &str, k: usize) -> Option<Part> {
        let i = self.index(id)?;
        let mut points = self.shapes[i].points.clone();
        let mut k = k;
        if k == 0 || k >= points.len() || !self.els[i].elbowed() {
            return None;
        }
        let mut fixed = self.fixed(i);
        if !fixed.contains(&k) {
            fixed.push(k);
        }
        // a part at an end gets a corner of its own; at a shape, the arrow
        // first goes straight out
        let stub = |end: P, next: P| {
            let far = end.dist(next);
            let by = if far < STUB + 5.0 { far / 2.0 } else { STUB };
            end + (next - end).unit() * by
        };
        if k + 1 == points.len() {
            let end = points[k];
            if self.attached(id, End::Finish).is_some() {
                let q = stub(end, points[k - 1]);
                points.splice(k..k, [q, q]);
            } else {
                points.insert(k, end);
            }
        }
        if k == 1 {
            let more = if self.attached(id, End::Start).is_some() {
                let q = stub(points[0], points[1]);
                points.splice(1..1, [q, q]);
                2
            } else {
                points.insert(1, points[0]);
                1
            };
            k += more;
            fixed.iter_mut().for_each(|f| *f += more);
        }
        fixed.sort_unstable();
        Some(Part { points, k, fixed })
    }

    fn set_part(&mut self, id: &str, part: &Part) {
        let Some(i) = self.index(id).filter(|i| self.els[*i].elbowed()) else {
            return;
        };
        self.put_points(i, part.points.clone());
        self.fix(i, &part.fixed, [false, false]);
    }

    fn settle(&mut self, id: &str) {
        let Some(i) = self.index(id).filter(|i| self.els[*i].elbowed()) else {
            return;
        };
        let fixed = self.fixed(i);
        if fixed.is_empty() {
            return;
        }
        let (points, fixed) = tidy(self.shapes[i].points.clone(), fixed);
        let special = ["startIsSpecial", "endIsSpecial"].map(|k| self.els[i].j.flag(k));
        self.put_points(i, points);
        if fixed.is_empty() {
            self.retie(i);
        } else {
            self.fix(i, &fixed, special);
        }
    }

    fn straighten(&mut self, id: &str) -> bool {
        let Some(i) = self.index(id) else {
            return false;
        };
        if self.fixed(i).is_empty() {
            return false;
        }
        self.fix(i, &[], [false, false]);
        self.retie(i);
        true
    }

    fn attach(&mut self, id: &str, end: End, to: Option<(&str, P)>) {
        let Some(i) = self.index(id) else { return };
        if self.els[i].kind() != "arrow" {
            return;
        }
        let key = match end {
            End::Start => "startBinding",
            End::Finish => "endBinding",
        };
        let other = match end {
            End::Start => "endBinding",
            End::Finish => "startBinding",
        };
        let was = self.els[i]
            .j
            .some(key)
            .and_then(|b| b.str("elementId"))
            .map(str::to_string);
        if let Some(o) = was.as_deref().and_then(|w| self.index(w)) {
            let both = self.els[i].j.some(other).and_then(|b| b.str("elementId")) == was.as_deref();
            if !both && to.map(|t| t.0) != was.as_deref() {
                self.untie(o, id);
            }
        }
        let Some((target, at)) = to else {
            if was.is_some() {
                self.els[i].j.set(key, J::Null);
                self.els[i].dirty = true;
            }
            return;
        };
        let Some(s) = self.index(target).filter(|s| *s != i) else {
            return;
        };
        let points = &self.shapes[i].points;
        let near = match end {
            End::Start => points.get(1),
            End::Finish => points.len().checked_sub(2).and_then(|k| points.get(k)),
        }
        .copied()
        .unwrap_or(at);
        let e = &self.els[s];
        let b = e.rect();
        let binding = if self.els[i].elbowed() {
            // out of the middle of the side it is nearest to
            let area = b.turned(e.angle());
            let sides = [
                p(area.x - ELBOW_GAP, area.center().y),
                p(area.right() + ELBOW_GAP, area.center().y),
                p(area.center().x, area.y - ELBOW_GAP),
                p(area.center().x, area.bottom() + ELBOW_GAP),
            ];
            let from = if area.grow(-area.w.min(area.h) * 0.25).contains(at) {
                near
            } else {
                at
            };
            let q = sides
                .into_iter()
                .min_by(|a, b| a.dist(from).total_cmp(&b.dist(from)))
                .unwrap_or(at)
                .rotate(b.center(), -e.angle());
            let f = p((q.x - b.x) / b.w.max(1.0), (q.y - b.y) / b.h.max(1.0));
            obj([
                ("elementId", target.into()),
                ("focus", 0.0.into()),
                ("gap", ELBOW_GAP.into()),
                ("fixedPoint", J::Nums(vec![neat(f.x), neat(f.y)])),
            ])
        } else {
            let most = 16f64.max((0.25 * b.w.min(b.h)).min(32.0));
            obj([
                ("elementId", target.into()),
                ("focus", neat(focus_distance(e, near, at)).into()),
                ("gap", neat(off_outline(e, at).clamp(1.0, most)).into()),
            ])
        };
        self.els[i].j.set(key, binding);
        self.tie(s, id, "arrow");
        self.retie(i);
    }

    fn attached(&self, id: &str, end: End) -> Option<Id> {
        let key = match end {
            End::Start => "startBinding",
            End::Finish => "endBinding",
        };
        let e = &self.els[self.index(id)?];
        let s = self.index(e.j.some(key)?.str("elementId")?)?;
        Some(self.els[s].id.clone())
    }

    fn target(&self, at: P, zoom: f64, not: &str) -> Option<Id> {
        self.els
            .iter()
            .rev()
            .filter(|e| e.bindable() && &*e.id != not && !e.j.flag("locked"))
            .find(|e| {
                let b = e.rect();
                let reach = 16f64
                    .max((0.25 * b.w.min(b.h)).min(32.0))
                    .min(16.0 / zoom.max(0.1) + 16.0);
                if !b.turned(e.angle()).grow(reach).contains(at) {
                    return false;
                }
                let d = off_outline(e, at);
                d <= reach && (!e.is_frame() || d >= -reach)
            })
            .map(|e| e.id.clone())
    }

    fn add(&mut self, new: New) -> Option<Id> {
        let end = self.els.len();
        let i = match new {
            New::Shape(kind, b) => {
                let kind = match kind.as_str() {
                    k @ ("rectangle" | "diamond" | "ellipse" | "frame") => k,
                    _ => return None,
                };
                let mut j = self.base(kind, b);
                if kind == "frame" {
                    j.set("name", J::Null);
                    let i = self.insert(end, j);
                    let id = self.els[i].id.clone();
                    // what is inside belongs to it now
                    for k in 0..self.els.len() {
                        let e = &self.els[k];
                        if k != i && !e.is_frame() && b.holds(&e.rect()) {
                            self.els[k].j.set("frameId", id.to_string());
                            self.redraw(k);
                        }
                    }
                    i
                } else {
                    if let Some(f) = self.frame_at(b) {
                        j.set("frameId", f.to_string());
                    }
                    self.insert(end, j)
                }
            }
            New::Line(kind, points) => {
                let first = *points.first()?;
                let size = R::around(points.iter().copied())?;
                let arrow = kind != "line";
                let mut j = self.base(
                    if arrow { "arrow" } else { "line" },
                    r(first.x, first.y, size.w, size.h),
                );
                if let Some(f) = self.frame_at(size) {
                    j.set("frameId", f.to_string());
                }
                j.set(
                    "points",
                    J::Points(points.iter().map(|q| *q - first).collect()),
                );
                j.set("lastCommittedPoint", J::Null);
                j.set("startBinding", J::Null);
                j.set("endBinding", J::Null);
                for k in ["startArrowhead", "endArrowhead"] {
                    let v = self.next.get(k).cloned().unwrap_or(J::Null);
                    j.set(k, if arrow { v } else { J::Null });
                }
                if arrow {
                    j.set("elbowed", self.next.str("arrow") == Some("elbow"));
                } else {
                    j.set("polygon", false);
                }
                self.insert(end, j)
            }
            New::Pen(points, pressures) => {
                let first = *points.first()?;
                let size = R::around(points.iter().copied())?;
                let mut j = self.base("freedraw", r(first.x, first.y, size.w, size.h));
                if let Some(f) = self.frame_at(size) {
                    j.set("frameId", f.to_string());
                }
                j.set(
                    "points",
                    J::Points(
                        points
                            .iter()
                            .map(|q| p(neat(q.x - first.x), neat(q.y - first.y)))
                            .collect(),
                    ),
                );
                j.set("simulatePressure", pressures.is_empty());
                j.set("pressures", J::Nums(pressures));
                self.insert(end, j)
            }
            New::Text(at) => {
                let size = self.next.num("fontSize").unwrap_or(20.0);
                let h = size * line_height(self.next.num("fontFamily").unwrap_or(5.0));
                let mut j = self.new_text(p(at.x, at.y - h / 2.0), None);
                if let Some(f) = self.frame_at(r(at.x, at.y, 0.0, 0.0)) {
                    j.set("frameId", f.to_string());
                }
                let i = self.insert(end, j);
                self.refit(i);
                i
            }
            New::Image(data, mime, b) => {
                let file = random_id(40);
                let url = format!(
                    "data:{mime};base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(&*data)
                );
                self.files.set(
                    &file,
                    obj([
                        ("mimeType", mime.into()),
                        ("id", file.clone().into()),
                        ("dataURL", url.into()),
                        ("created", 1.0.into()),
                    ]),
                );
                self.files_changed = true;
                self.pictures.insert(file.clone(), data);
                let mut j = self.base("image", b);
                j.set("strokeColor", "transparent");
                j.set("status", "saved");
                j.set("fileId", file);
                j.set("scale", J::Nums(vec![1.0, 1.0]));
                j.set("crop", J::Null);
                self.insert(end, j)
            }
        };
        Some(self.els[i].id.clone())
    }

    fn remove(&mut self, ids: &[Id]) {
        let gone: HashSet<usize> = self.with_parts(ids).into_iter().collect();
        let names: HashSet<Id> = gone.iter().map(|i| self.els[*i].id.clone()).collect();
        let named = |v: Option<&str>| v.is_some_and(|v| names.contains(v));
        for i in 0..self.els.len() {
            if gone.contains(&i) {
                continue;
            }
            let j = &mut self.els[i].j;
            let mut touched = false;
            for key in ["startBinding", "endBinding"] {
                if named(j.some(key).and_then(|b| b.str("elementId"))) {
                    j.set(key, J::Null);
                    touched = true;
                }
            }
            if j.list("boundElements").iter().any(|b| named(b.str("id"))) {
                let mut list = j.list("boundElements").to_vec();
                list.retain(|b| !named(b.str("id")));
                j.set("boundElements", J::Arr(list));
                touched = true;
            }
            if named(j.str("frameId")) {
                j.set("frameId", J::Null);
                touched = true;
            }
            if touched {
                self.redraw(i);
            }
        }
        let mut k = 0;
        self.els.retain(|_| {
            k += 1;
            !gone.contains(&(k - 1))
        });
        self.rebuild();
    }

    fn order(&mut self, ids: &[Id], to: Order) {
        let chosen: HashSet<usize> = self.with_parts(ids).into_iter().collect();
        if chosen.is_empty() {
            return;
        }
        let n = self.els.len();
        let mut place: Vec<usize> = (0..n).collect();
        match to {
            Order::Front => place.sort_by_key(|i| chosen.contains(i)),
            Order::Back => place.sort_by_key(|i| !chosen.contains(i)),
            Order::Forward => {
                for k in (0..n.saturating_sub(1)).rev() {
                    if chosen.contains(&place[k]) && !chosen.contains(&place[k + 1]) {
                        place.swap(k, k + 1);
                    }
                }
            }
            Order::Backward => {
                for k in 1..n {
                    if chosen.contains(&place[k]) && !chosen.contains(&place[k - 1]) {
                        place.swap(k, k - 1);
                    }
                }
            }
        }
        let mut old: Vec<Option<El>> = std::mem::take(&mut self.els)
            .into_iter()
            .map(Some)
            .collect();
        for (k, i) in place.into_iter().enumerate() {
            if let Some(mut e) = old[i].take() {
                if k != i && chosen.contains(&i) {
                    e.j.set("index", J::Null);
                    e.dirty = true;
                }
                self.els.push(e);
            }
        }
        self.rebuild();
    }

    fn group(&mut self, ids: &[Id]) {
        let name = random_id(21);
        for i in self.with_parts(ids) {
            let e = &mut self.els[i];
            let mut list = e.j.list("groupIds").to_vec();
            list.push(name.clone().into());
            e.j.set("groupIds", J::Arr(list));
            e.dirty = true;
        }
    }

    fn ungroup(&mut self, ids: &[Id]) -> Vec<Id> {
        let names: HashSet<String> = self
            .at_ids(ids)
            .into_iter()
            .filter_map(|i| self.outermost(i).map(str::to_string))
            .collect();
        for e in &mut self.els {
            let last = match e.j.list("groupIds").last() {
                Some(J::Str(s)) => names.contains(s),
                _ => false,
            };
            if last {
                let mut list = e.j.list("groupIds").to_vec();
                list.pop();
                e.j.set("groupIds", J::Arr(list));
                e.dirty = true;
            }
        }
        ids.to_vec()
    }

    fn grouped(&self, ids: &[Id]) -> bool {
        self.at_ids(ids)
            .into_iter()
            .any(|i| self.outermost(i).is_some())
    }

    fn lock(&mut self, ids: &[Id], on: bool) {
        for i in self.with_parts(ids) {
            self.els[i].j.set("locked", on);
            self.els[i].dirty = true;
            self.shapes[i].locked = on;
        }
    }

    fn copy(&self, ids: &[Id]) -> String {
        let mut at = self.with_parts(ids);
        at.sort_unstable();
        let mut files = Vec::new();
        for &i in &at {
            if let Some(id) = self.els[i].j.str("fileId") {
                if let Some(f) = self.files.get(id) {
                    files.push((id.to_string(), f.clone()));
                }
            }
        }
        obj([
            ("type", "excalidraw/clipboard".into()),
            (
                "elements",
                J::Arr(at.iter().map(|i| self.els[*i].j.clone()).collect()),
            ),
            ("files", J::Obj(files)),
        ])
        .text(Some(0))
    }

    fn paste(&mut self, text: &str, at: Option<P>) -> Option<Vec<Id>> {
        if !text.trim_start().starts_with('{') {
            return None;
        }
        let j = json::parse(text).ok()?;
        if !matches!(j.str("type"), Some("excalidraw/clipboard" | "excalidraw")) {
            return None;
        }
        let mut els: Vec<El> = j
            .list("elements")
            .iter()
            .filter(|e| !e.flag("isDeleted") && e.str("id").is_some())
            .map(|e| El {
                id: random_id(21).into(),
                j: e.clone(),
                span: 0..0,
                dirty: true,
            })
            .collect();
        if els.is_empty() {
            return None;
        }
        let names: HashMap<String, Id> = els
            .iter()
            .map(|e| (e.j.str("id").unwrap_or("").to_string(), e.id.clone()))
            .collect();
        let mut groups: HashMap<String, String> = HashMap::new();
        let b = els.iter().map(El::rect).reduce(|a, b| a.union(&b))?;
        let by = match at {
            Some(q) => q - b.center(),
            None => p(10.0, 10.0),
        };
        for e in &mut els {
            let new = |v: Option<&str>| -> J {
                match v.and_then(|v| names.get(v)) {
                    Some(id) => id.to_string().into(),
                    None => J::Null,
                }
            };
            let j = &mut e.j;
            j.set("id", e.id.to_string());
            j.set("index", J::Null);
            j.set("seed", (random() >> 33) as f64);
            let (x, y) = (j.num("x").unwrap_or(0.0), j.num("y").unwrap_or(0.0));
            j.set("x", neat(x + by.x));
            j.set("y", neat(y + by.y));
            let frame = new(j.str("frameId"));
            j.set("frameId", frame);
            if j.get("containerId").is_some() {
                let c = new(j.str("containerId"));
                j.set("containerId", c);
            }
            for key in ["startBinding", "endBinding"] {
                if let Some(b) = j.some(key).cloned() {
                    let id = new(b.str("elementId"));
                    if id == J::Null {
                        j.set(key, J::Null);
                    } else {
                        let mut b = b;
                        b.set("elementId", id);
                        j.set(key, b);
                    }
                }
            }
            let mut list = Vec::new();
            for b in j.list("boundElements") {
                let id = new(b.str("id"));
                if id != J::Null {
                    let mut b = b.clone();
                    b.set("id", id);
                    list.push(b);
                }
            }
            j.set("boundElements", J::Arr(list));
            let list = j
                .list("groupIds")
                .iter()
                .filter_map(|g| match g {
                    J::Str(s) => Some(
                        groups
                            .entry(s.clone())
                            .or_insert_with(|| random_id(21))
                            .clone()
                            .into(),
                    ),
                    _ => None,
                })
                .collect();
            j.set("groupIds", J::Arr(list));
        }
        if let Some(J::Obj(files)) = j.get("files") {
            for (id, f) in files {
                if self.files.get(id).is_none() {
                    self.files.set(id, f.clone());
                    self.files_changed = true;
                }
            }
        }
        let ids: Vec<Id> = els.iter().map(|e| e.id.clone()).collect();
        self.els.extend(els);
        self.rebuild();
        Some(ids.into_iter().filter(|id| self.owner(id) == *id).collect())
    }

    fn editing(&self, id: &str) -> Option<Editing> {
        let i = self.index(id)?;
        let e = &self.els[i];
        let make = |t: &El, area: R, v: Align, wrap: bool| {
            let mut style = self.words_of(t, String::new());
            style.area = area;
            style.v = v;
            style.wrap = wrap;
            style.angle = t.angle();
            style.pivot = area.center();
            Editing {
                text: t
                    .j
                    .str("originalText")
                    .or(t.j.str("text"))
                    .unwrap_or("")
                    .into(),
                id: e.id.clone(),
                style,
                html: false,
            }
        };
        match e.kind() {
            "text" => Some(make(
                e,
                e.rect(),
                Align::Start,
                matches!(e.j.get("autoResize"), Some(J::Bool(false))),
            )),
            "rectangle" | "ellipse" | "diamond" | "arrow" => {
                let fresh;
                let t = match self.label_of(i) {
                    Some(t) => &self.els[t],
                    None => {
                        fresh = El {
                            j: self.new_text(P::default(), Some(e)),
                            id: "".into(),
                            span: 0..0,
                            dirty: false,
                        };
                        &fresh
                    }
                };
                let w = self.room(e, t.n("fontSize"));
                let c = if e.is_line() {
                    label_place(&self.shapes[i].points, e.j.some("roundness").is_some())
                } else {
                    e.rect().center()
                };
                let h = if e.is_line() {
                    0.0
                } else {
                    e.rect().h - 2.0 * PADDING
                };
                let v = match t.j.str("verticalAlign") {
                    Some("top") => Align::Start,
                    Some("bottom") => Align::End,
                    _ => Align::Middle,
                };
                Some(make(t, r(c.x - w / 2.0, c.y - h / 2.0, w, h), v, true))
            }
            "frame" | "magicframe" => {
                let b = e.rect();
                let mut style = self.words_of(e, String::new());
                style.spans[0].size = 14.0;
                style.spans[0].face = Face::Sans;
                style.color = Color([0x99, 0x99, 0x99, 255]);
                style.area = r(b.x, b.y - 21.0, b.w, 18.0);
                Some(Editing {
                    text: e.j.str("name").unwrap_or("").into(),
                    id: e.id.clone(),
                    style,
                    html: false,
                })
            }
            _ => None,
        }
    }

    fn set_text(&mut self, id: &str, words: &str) {
        let Some(i) = self.index(id) else { return };
        if self.els[i].is_frame() {
            let name = if words.is_empty() {
                J::Null
            } else {
                words.into()
            };
            self.els[i].j.set("name", name);
            self.redraw(i);
            return;
        }
        let empty = words.trim().is_empty();
        let t = if self.els[i].kind() == "text" {
            if empty {
                self.remove(&[id.into()]);
                return;
            }
            i
        } else {
            match self.label_of(i) {
                Some(t) if empty => {
                    let gone = self.els[t].id.clone();
                    self.remove(&[gone]);
                    return;
                }
                Some(t) => t,
                None if empty => return,
                None => {
                    let j = self.new_text(self.els[i].at(), Some(&self.els[i]));
                    let name = j.str("id").unwrap_or("").to_string();
                    let t = self.insert(i + 1, j);
                    self.tie(i, &name, "text");
                    t
                }
            }
        };
        if self.els[t].j.str("originalText") == Some(words) {
            return;
        }
        self.els[t].j.set("originalText", words);
        self.refit(t);
        if self.els[t].j.str("containerId").is_none() {
            self.follow(&[t], &HashSet::new());
        }
    }

    fn words(&self, id: &str) -> String {
        self.editing(id).map(|e| e.text).unwrap_or_default()
    }

    fn props(&self, ids: &[Id]) -> Vec<Prop> {
        let at = self.at_ids(ids);
        let labels: Vec<usize> = at.iter().filter_map(|i| self.label_of(*i)).collect();
        let none = at.is_empty();
        let any = |f: &dyn Fn(&El) -> bool| none || at.iter().any(|i| f(&self.els[*i]));
        let mut out = Vec::new();
        let same = |key: &str, read: &dyn Fn(&J) -> Option<Value>, from: &[usize]| {
            if none {
                return read(&self.next);
            }
            let mut v = from.iter().filter_map(|i| {
                self.els[*i].j.get(key)?;
                read(&self.els[*i].j)
            });
            let first = v.next()?;
            v.all(|x| x == first).then_some(first)
        };
        let mut push = |key, label, field, value| {
            out.push(Prop {
                key,
                label,
                field,
                value,
            })
        };
        let word = |key: &'static str| {
            move |j: &J| {
                Some(Value::Text(match j.get(key) {
                    Some(J::Num(n)) => format!("{n}"),
                    Some(J::Str(s)) => s.clone(),
                    _ => "none".into(),
                }))
            }
        };
        let num = |key: &'static str| move |j: &J| j.num(key).map(Value::Num);
        let drawn = |e: &El| !matches!(e.kind(), "image" | "frame" | "magicframe");
        if any(&drawn) {
            push(
                "strokeColor",
                "Stroke",
                Field::Color(STROKES),
                same("strokeColor", &|j| Some(swatch(j, "strokeColor")), &at),
            );
        }
        let filled = |e: &El| {
            matches!(
                e.kind(),
                "rectangle" | "ellipse" | "diamond" | "line" | "freedraw" | "iframe" | "embeddable"
            )
        };
        if any(&filled) {
            push(
                "backgroundColor",
                "Background",
                Field::Color(FILLS),
                same(
                    "backgroundColor",
                    &|j| Some(swatch(j, "backgroundColor")),
                    &at,
                ),
            );
            push(
                "fillStyle",
                "Fill",
                Field::Choice(&[
                    ("hachure", "Hachure"),
                    ("cross-hatch", "Cross-hatch"),
                    ("solid", "Solid"),
                    ("zigzag", "Zigzag"),
                ]),
                same("fillStyle", &word("fillStyle"), &at),
            );
        }
        if any(&|e| drawn(e) && e.kind() != "text") {
            push(
                "strokeWidth",
                "Stroke width",
                Field::Num(0.5, 20.0, 0.5),
                same("strokeWidth", &num("strokeWidth"), &at),
            );
            push(
                "strokeStyle",
                "Stroke style",
                Field::Choice(&[
                    ("solid", "Solid"),
                    ("dashed", "Dashed"),
                    ("dotted", "Dotted"),
                ]),
                same("strokeStyle", &word("strokeStyle"), &at),
            );
            push(
                "roughness",
                "Sloppiness",
                Field::Choice(&[("0", "Architect"), ("1", "Artist"), ("2", "Cartoonist")]),
                same("roughness", &word("roughness"), &at),
            );
        }
        if any(&|e| matches!(e.kind(), "rectangle" | "diamond" | "line" | "image")) {
            let read = |j: &J| {
                Some(Value::Text(
                    if j.flag("round") || j.some("roundness").is_some() {
                        "round"
                    } else {
                        "sharp"
                    }
                    .into(),
                ))
            };
            push(
                "round",
                "Edges",
                Field::Choice(&[("sharp", "Sharp"), ("round", "Round")]),
                same("roundness", &read, &at),
            );
        }
        if any(&|e| e.kind() == "arrow") {
            let read = |j: &J| {
                Some(Value::Text(match j.str("arrow") {
                    Some(s) => s.into(),
                    None if j.flag("elbowed") => "elbow".into(),
                    None if j.some("roundness").is_some() => "round".into(),
                    None => "sharp".into(),
                }))
            };
            push(
                "arrow",
                "Arrow type",
                Field::Choice(&[("sharp", "Sharp"), ("round", "Curved"), ("elbow", "Elbow")]),
                same("roundness", &read, &at),
            );
            push(
                "startArrowhead",
                "Start",
                Field::Choice(HEADS),
                same("startArrowhead", &word("startArrowhead"), &at),
            );
            push(
                "endArrowhead",
                "End",
                Field::Choice(HEADS),
                same("endArrowhead", &word("endArrowhead"), &at),
            );
        }
        let texts: Vec<usize> = at
            .iter()
            .copied()
            .filter(|i| self.els[*i].kind() == "text")
            .chain(labels.iter().copied())
            .collect();
        if none || !texts.is_empty() {
            push(
                "fontFamily",
                "Font",
                Field::Choice(&[("5", "Hand-drawn"), ("2", "Normal"), ("3", "Code")]),
                same(
                    "fontFamily",
                    &|j| {
                        Some(Value::Text(
                            match font(j.num("fontFamily")?) {
                                Face::Hand => "5",
                                Face::Mono => "3",
                                _ => "2",
                            }
                            .into(),
                        ))
                    },
                    &texts,
                ),
            );
            push(
                "fontSize",
                "Font size",
                Field::Num(4.0, 400.0, 1.0),
                same("fontSize", &num("fontSize"), &texts),
            );
            push(
                "textAlign",
                "Text align",
                Field::Choice(&[("left", "Left"), ("center", "Center"), ("right", "Right")]),
                same("textAlign", &word("textAlign"), &texts),
            );
        }
        if !labels.is_empty() {
            push(
                "verticalAlign",
                "Vertical align",
                Field::Choice(&[("top", "Top"), ("middle", "Middle"), ("bottom", "Bottom")]),
                same("verticalAlign", &word("verticalAlign"), &labels),
            );
        }
        push(
            "opacity",
            "Opacity",
            Field::Num(0.0, 100.0, 5.0),
            same("opacity", &num("opacity"), &at),
        );
        if at.len() == 1 {
            let link = self.els[at[0]].j.str("link").unwrap_or("").to_string();
            push("link", "Link", Field::Text, Some(Value::Text(link)));
        }
        if none {
            push(
                "viewBackgroundColor",
                "Canvas background",
                Field::Color(&["#ffffff", "#f8f9fa", "#f5faff", "#fffce8", "#fdf8f6"]),
                Some(swatch(&self.state, "viewBackgroundColor")),
            );
        }
        out
    }

    fn set_prop(&mut self, ids: &[Id], key: &str, value: Value) {
        let j: J = match &value {
            Value::Color(None) => "transparent".into(),
            Value::Color(Some(c)) => c.hex().into(),
            Value::Num(n) => neat(*n).into(),
            Value::Flag(b) => (*b).into(),
            Value::Text(s) => match key {
                "roughness" | "fontFamily" => s.parse::<f64>().unwrap_or(1.0).into(),
                "startArrowhead" | "endArrowhead" if s == "none" => J::Null,
                "link" if s.is_empty() => J::Null,
                _ => s.clone().into(),
            },
        };
        if key == "viewBackgroundColor" {
            self.state.set(key, j);
            self.state_changed = true;
            // labels of arrows cover the line with the background
            for i in 0..self.els.len() {
                if self.els[i].j.str("containerId").is_some() {
                    self.shapes[i] = self.build(i);
                }
            }
            return;
        }
        // what is chosen for one shape is also used for the next
        match key {
            "round" => self.next.set("round", j == J::from("round")),
            "link" => {}
            _ => self.next.set(key, j.clone()),
        }
        let mut at = self.at_ids(ids);
        let labels: Vec<usize> = at.iter().filter_map(|i| self.label_of(*i)).collect();
        if matches!(
            key,
            "strokeColor" | "opacity" | "fontFamily" | "fontSize" | "textAlign" | "verticalAlign"
        ) {
            at.extend(labels);
        }
        for i in at {
            let e = &mut self.els[i];
            let kind = e.kind().to_string();
            match key {
                "round" => {
                    let round = match kind.as_str() {
                        "rectangle" | "image" => 3.0,
                        "diamond" | "line" => 2.0,
                        _ => continue,
                    };
                    let on = j == J::from("round");
                    e.j.set(
                        "roundness",
                        if on {
                            obj([("type", round.into())])
                        } else {
                            J::Null
                        },
                    );
                }
                "arrow" => {
                    if kind != "arrow" {
                        continue;
                    }
                    let to = j.clone();
                    let was = e.elbowed();
                    let elbow = to == J::from("elbow");
                    e.j.set("elbowed", elbow);
                    e.j.set(
                        "roundness",
                        if to == J::from("round") {
                            obj([("type", 2.0.into())])
                        } else {
                            J::Null
                        },
                    );
                    let points = self.shapes[i].points.clone();
                    if elbow != was && points.len() >= 2 {
                        let ends = [points[0], points[points.len() - 1]];
                        self.put_points(i, ends.to_vec());
                        let id = self.els[i].id.clone();
                        for (end, q) in [(End::Start, ends[0]), (End::Finish, ends[1])] {
                            if let Some(t) = self.attached(&id, end) {
                                self.attach(&id, end, Some((&t, q)));
                            }
                        }
                        self.retie(i);
                    }
                }
                "fontFamily" | "fontSize" | "textAlign" | "verticalAlign" => {
                    if kind != "text" {
                        continue;
                    }
                    e.j.set(key, j.clone());
                    if key == "fontFamily" {
                        let lh = line_height(e.n("fontFamily"));
                        e.j.set("lineHeight", lh);
                    }
                    self.refit(i);
                    continue;
                }
                "startArrowhead" | "endArrowhead" if kind != "arrow" => continue,
                "backgroundColor" | "fillStyle"
                    if matches!(kind.as_str(), "text" | "arrow" | "image") =>
                {
                    continue
                }
                "strokeColor" if matches!(kind.as_str(), "image" | "frame") => continue,
                _ => e.j.set(key, j.clone()),
            }
            self.redraw(i);
        }
    }

    fn link(&self, id: &str) -> Option<String> {
        let e = &self.els[self.index(id)?];
        e.j.str("link")
            .filter(|l| !l.is_empty())
            .map(str::to_string)
    }

    fn background(&self) -> Option<Color> {
        match self.state.str("viewBackgroundColor") {
            Some(c) => Color::parse(c),
            None => Some(Color::WHITE),
        }
    }

    fn grid(&self) -> f64 {
        self.state
            .num("gridSize")
            .filter(|g| *g >= 1.0)
            .unwrap_or(20.0)
    }

    fn write(&mut self, now: f64) -> String {
        let mut list = String::new();
        let mut spans: Vec<Range<usize>> = Vec::with_capacity(self.els.len());
        let (open, next, close) = if self.pretty {
            ("[\n    ", ",\n    ", "\n  ]")
        } else {
            ("[", ",", "]")
        };
        list.push_str(if self.els.is_empty() { "[" } else { open });
        for (i, e) in self.els.iter_mut().enumerate() {
            if i > 0 {
                list.push_str(next);
            }
            let from = list.len();
            if e.dirty {
                let v = e.j.num("version").unwrap_or(0.0) + 1.0;
                e.j.set("version", v);
                e.j.set("versionNonce", (random() >> 33) as f64);
                e.j.set("updated", now.round());
                e.j.write(&mut list, self.pretty.then_some(2));
                e.dirty = false;
            } else {
                list.push_str(&self.source[e.span.clone()]);
            }
            spans.push(from..list.len());
        }
        list.push_str(if self.els.is_empty() { "]" } else { close });
        let depth = self.pretty.then_some(1);
        // the parts that changed, in the order they stand in the file
        let mut parts: Vec<(Range<usize>, String, u8)> = vec![(self.at_elements.clone(), list, 0)];
        let mut missing = String::new();
        for (changed, at, j, k) in [
            (self.files_changed, &self.at_files, &self.files, 1u8),
            (self.state_changed, &self.at_state, &self.state, 2),
        ] {
            if !changed {
                continue;
            }
            match at {
                Some(at) => parts.push((at.clone(), j.text(depth), k)),
                None => {
                    let key = if k == 1 { "files" } else { "appState" };
                    missing.push_str(if self.pretty { ",\n  \"" } else { ",\"" });
                    missing.push_str(key);
                    missing.push_str(if self.pretty { "\": " } else { "\":" });
                    missing.push_str(&j.text(depth));
                }
            }
        }
        parts.sort_by_key(|x| x.0.start);
        let mut out = String::with_capacity(self.source.len() + 1024);
        let mut done = 0;
        for (at, text, k) in parts {
            out.push_str(&self.source[done..at.start]);
            let from = out.len();
            out.push_str(&text);
            done = at.end;
            if k == 0 {
                out.push_str(&missing);
                for (e, s) in self.els.iter_mut().zip(&spans) {
                    e.span = from + s.start..from + s.end;
                }
            }
        }
        out.push_str(&self.source[done..]);
        self.source = out.clone();
        // where the parts stand now
        if let Ok((a, f, s)) = places(&out) {
            self.at_elements = a;
            self.at_files = f;
            self.at_state = s;
        }
        self.files_changed = false;
        self.state_changed = false;
        if self.crlf {
            return out.replace('\n', "\r\n");
        }
        out
    }
}

type Places = (Range<usize>, Option<Range<usize>>, Option<Range<usize>>);

fn places(text: &str) -> Result<Places, String> {
    let mut found = (0..0, None, None);
    let mut parser = json::Parser::new(text);
    parser.fields(|me, key| {
        me.space();
        let from = me.at;
        me.skip()?;
        match key.as_str() {
            "elements" => found.0 = from..me.at,
            "files" => found.1 = Some(from..me.at),
            "appState" => found.2 = Some(from..me.at),
            _ => {}
        }
        Ok(())
    })?;
    Ok(found)
}
