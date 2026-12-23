//! How draw.io's shapes look: mxGraph's and draw.io's own shape code, in
//! Rust. The icon libraries of draw.io are not part of this.
//!
//! mxGraph is Copyright (c) 2006-2020 JGraph Ltd, and draw.io is
//! Copyright (c) 2020-2025 JGraph Holdings Ltd, both under the Apache
//! License 2.0 (see LICENSE-drawio.txt in this crate). Changed: written in
//! Rust, drawing to a list of paths.

use crate::geom::*;
use crate::rough::{self, FillStyle, Options};
use crate::style::Style;
use std::f64::consts::PI;
use std::sync::Arc;

/// A canvas as the shapes of mxGraph draw on: the path that is being made,
/// and what is drawn so far.
pub struct Pen {
    pub items: Vec<Item>,
    path: Path,
    pub fill: Option<Fill>,
    pub stroke: Option<Color>,
    pub width: f64,
    pub dash: Vec<f64>,
    /// Drawn by hand: the options of rough.js.
    sketch: Option<Options>,
    /// The first closed shape that was filled: the outline.
    pub hull: Option<Path>,
    /// The picture the style links to, once there.
    linked: Option<Arc<Vec<u8>>>,
}

fn over(c: Color, alpha: f64) -> Color {
    c.fade(alpha)
}

impl Pen {
    pub fn new(s: &Style, seed: u64) -> Pen {
        let all = s.or("opacity", 100.0) / 100.0;
        let width = s.or("strokeWidth", 1.0).clamp(0.0, 500.0);
        let stroke = s
            .color("strokeColor")
            .unwrap_or(Some(Color::BLACK))
            .map(|c| over(c, all * s.or("strokeOpacity", 100.0) / 100.0));
        let fill = s
            .color("fillColor")
            .unwrap_or(Some(Color::WHITE))
            .map(|c| over(c, all * s.or("fillOpacity", 100.0) / 100.0).into());
        let dash = if s.flag("dashed", false) {
            let fixed = s.flag("fixDash", false);
            s.get("dashPattern")
                .map(|p| {
                    p.split([' ', ','])
                        .filter_map(|v| v.parse::<f64>().ok())
                        .collect::<Vec<_>>()
                })
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| vec![3.0, 3.0])
                .into_iter()
                .map(|v| if fixed { v } else { v * width.max(0.1) })
                .collect()
        } else {
            Vec::new()
        };
        let sketch = s.flag("sketch", false);
        Pen {
            items: Vec::new(),
            path: Path::new(),
            fill,
            stroke,
            width,
            dash,
            sketch: (sketch || s.flag("comic", false)).then(|| Options {
                seed: (seed % 0x7fff_0000) as i32 + 1,
                roughness: s.or("jiggle", 1.0).clamp(0.0, 10.0),
                gap: s.or("hachureGap", -1.0).max(0.0),
                angle: s.or("hachureAngle", -41.0),
                fill: Some(match s.get("fillStyle") {
                    _ if !sketch => FillStyle::Solid,
                    Some("solid") => FillStyle::Solid,
                    Some("cross-hatch") => FillStyle::CrossHatch,
                    Some("zigzag" | "zigzag-line") => FillStyle::Zigzag,
                    _ => FillStyle::Hachure,
                }),
                ..Default::default()
            }),
            hull: None,
            linked: None,
        }
    }

    pub fn m(&mut self, x: f64, y: f64) -> &mut Self {
        self.path.m(x, y);
        self
    }
    pub fn l(&mut self, x: f64, y: f64) -> &mut Self {
        self.path.l(x, y);
        self
    }
    pub fn q(&mut self, a: f64, b: f64, x: f64, y: f64) -> &mut Self {
        self.path.q(a, b, x, y);
        self
    }
    pub fn c(&mut self, a: f64, b: f64, c: f64, d: f64, x: f64, y: f64) -> &mut Self {
        self.path.c(a, b, c, d, x, y);
        self
    }
    pub fn arc(&mut self, rx: f64, ry: f64, large: bool, sweep: bool, x: f64, y: f64) -> &mut Self {
        self.path.arc(rx, ry, 0.0, large, sweep, x, y);
        self
    }
    pub fn z(&mut self) -> &mut Self {
        self.path.z();
        self
    }
    pub fn put(&mut self, path: Path) -> &mut Self {
        self.path.0.extend(path.0);
        self
    }
    pub fn ellipse(&mut self, x: f64, y: f64, w: f64, h: f64) -> &mut Self {
        self.put(Path::ellipse(r(x, y, w.max(0.0), h.max(0.0))))
    }
    pub fn rect(&mut self, x: f64, y: f64, w: f64, h: f64) -> &mut Self {
        self.put(Path::rect(r(x, y, w.max(0.0), h.max(0.0))))
    }
    pub fn poly(&mut self, points: &[(f64, f64)], round: f64, close: bool) -> &mut Self {
        let v: Vec<P> = points.iter().map(|q| p(q.0, q.1)).collect();
        self.put(round_poly(&v, round, close))
    }

    fn take(&mut self) -> Path {
        std::mem::take(&mut self.path)
    }

    fn line(&self) -> Option<Line> {
        (self.width > 0.0).then_some(())?;
        self.stroke.map(|color| Line {
            color,
            width: self.width,
            dash: self.dash.clone(),
            round: false,
        })
    }

    fn draw(&mut self, fill: bool, stroke: bool) {
        let path = self.take();
        if path.0.is_empty() {
            return;
        }
        if fill && self.hull.is_none() {
            self.hull = Some(path.clone());
        }
        let paint = self.fill.filter(|_| fill);
        let line = self.line().filter(|_| stroke);
        if let Some(o) = &self.sketch {
            let mut o = o.clone();
            if o.gap <= 0.0 {
                o.gap = (self.width * 4.0).max(1.0);
            }
            o.fill = o.fill.filter(|_| paint.is_some());
            let d = rough::path(&path, &o);
            if let Some(f) = paint {
                if let Some(s) = d.solid {
                    self.items.push(Item::Path {
                        path: s,
                        fill: Some(f),
                        line: None,
                    });
                }
                if let Some(lines) = d.hatch {
                    self.items.push(Item::Hatch {
                        lines,
                        shape: path,
                        color: f.color,
                        width: (self.width / 2.0).max(0.5),
                        gap: o.gap,
                    });
                }
            }
            if let Some(l) = line {
                self.items.push(Item::line(d.outline, l));
            }
            return;
        }
        if paint.is_some() || line.is_some() {
            self.items.push(Item::Path {
                path,
                fill: paint,
                line,
            });
        }
    }

    pub fn fill_stroke(&mut self) {
        self.draw(true, true);
    }
    pub fn stroke(&mut self) {
        self.draw(false, true);
    }
    pub fn fill(&mut self) {
        self.draw(true, false);
    }
}

/// A line of points with round corners.
pub fn round_poly(points: &[P], arc: f64, close: bool) -> Path {
    let n = points.len();
    if arc <= 0.0 || n < 3 {
        return Path::poly(points, close);
    }
    let mut path = Path::new();
    let corner = |a: P, b: P, c: P| {
        let i = b + (a - b).unit() * arc.min(a.dist(b) / 2.0);
        let o = b + (c - b).unit() * arc.min(b.dist(c) / 2.0);
        (i, o)
    };
    if close {
        for i in 0..n {
            let (a, b, c) = (points[(i + n - 1) % n], points[i], points[(i + 1) % n]);
            let (f, t) = corner(a, b, c);
            if i == 0 {
                path.m(f.x, f.y);
            } else {
                path.l(f.x, f.y);
            }
            path.q(b.x, b.y, t.x, t.y);
        }
        path.z();
    } else {
        path.m(points[0].x, points[0].y);
        for w in points.windows(3) {
            let (f, t) = corner(w[0], w[1], w[2]);
            path.l(f.x, f.y).q(w[1].x, w[1].y, t.x, t.y);
        }
        path.l(points[n - 1].x, points[n - 1].y);
    }
    path
}

fn round_box(b: R, q: f64) -> Path {
    let q = q.min(b.w / 2.0).min(b.h / 2.0);
    if q <= 0.01 {
        return Path::rect(b);
    }
    let mut path = Path::new();
    let (x, y, w, h) = (b.x, b.y, b.w, b.h);
    path.m(x + q, y)
        .l(x + w - q, y)
        .arc(q, q, 0.0, false, true, x + w, y + q)
        .l(x + w, y + h - q)
        .arc(q, q, 0.0, false, true, x + w - q, y + h)
        .l(x + q, y + h)
        .arc(q, q, 0.0, false, true, x, y + h - q)
        .l(x, y + q)
        .arc(q, q, 0.0, false, true, x + q, y)
        .z();
    path
}

/// The radius of the corners of a rectangle.
fn corner(s: &Style, w: f64, h: f64) -> f64 {
    if !s.flag("rounded", false) {
        return 0.0;
    }
    if s.flag("absoluteArcSize", false) {
        return (s.or("arcSize", 20.0) / 2.0).min(w / 2.0).min(h / 2.0);
    }
    let f = s.or("arcSize", 15.0) / 100.0;
    (w * f).min(h * f)
}

pub struct Drawn {
    pub items: Vec<Item>,
    /// The outline, for clicks and for connectors to end at.
    pub hull: Path,
    /// Where the label goes.
    pub label: R,
    /// Nothing is filled: a click inside goes through.
    pub hollow: bool,
}

/// Which way the shape is drawn: the turn in degrees of its direction.
pub fn direction(s: &Style) -> f64 {
    match s.get("direction") {
        Some("north") => 270.0,
        Some("west") => 180.0,
        Some("south") => 90.0,
        _ => 0.0,
    }
}

/// Lines between the rows and columns of a table.
pub type Grid = Vec<(P, P)>;

/// The web address of the picture of a shape, if it is not in the file.
pub fn linked(s: &Style) -> Option<&str> {
    let url = s.get("image")?;
    let web = |v: &str| {
        url.get(..v.len())
            .is_some_and(|u| u.eq_ignore_ascii_case(v))
    };
    (web("https://") || web("http://")).then_some(url)
}

/// Draws a vertex of size `w` by `h`, with its corner at zero, not turned.
/// `picture`: what its [`linked`] address gave.
pub fn vertex(
    s: &Style,
    (w, h): (f64, f64),
    seed: u64,
    grid: &Grid,
    picture: Option<&Arc<Vec<u8>>>,
) -> Drawn {
    let turn = direction(s);
    let across = turn == 90.0 || turn == 270.0;
    let (dw, dh) = if across { (h, w) } else { (w, h) };
    let mut pen = Pen::new(s, seed);
    pen.linked = picture.cloned();
    if let (Some(f), Some(Some(end))) = (&mut pen.fill, s.color("gradientColor")) {
        let end = end.fade(f.color.opacity());
        let (a, b) = match s.get("gradientDirection") {
            Some("north") => (p(0.0, dh), p(0.0, 0.0)),
            Some("east") => (p(0.0, 0.0), p(dw, 0.0)),
            Some("west") => (p(dw, 0.0), p(0.0, 0.0)),
            _ => (p(0.0, 0.0), p(0.0, dh)),
        };
        f.to = Some((end, a, b));
    }
    let hollow = pen.fill.is_none();
    let mut inset = body(s, dw, dh, &mut pen);
    let whole = Path::rect(r(0.0, 0.0, dw, dh));
    let mut hull = pen.hull.take().unwrap_or(whole);
    let mut items = std::mem::take(&mut pen.items);
    // into the box it was given
    let (fx, fy) = (s.flag("flipH", false), s.flag("flipV", false));
    let (fx, fy) = if across { (fy, fx) } else { (fx, fy) };
    if turn != 0.0 || fx || fy {
        let c = p(dw / 2.0, dh / 2.0);
        let to = p(w / 2.0, h / 2.0);
        let f = |q: P| {
            let mut d = q - c;
            if fx {
                d.x = -d.x;
            }
            if fy {
                d.y = -d.y;
            }
            to + d.rotate(P::default(), turn.to_radians())
        };
        hull = hull.map(f);
        for item in &mut items {
            map_item(item, &f);
        }
        let (a, b) = (f(inset.min()), f(inset.max()));
        inset = R::of(a, b);
    }
    for (a, b) in grid {
        if let Some(l) = pen.line() {
            items.push(Item::line(Path::poly(&[*a, *b], false), l));
        }
    }
    if s.flag("shadow", false) {
        let mut under: Vec<Item> = Vec::new();
        for item in &items {
            if let Item::Path { path, fill, line } = item {
                let c = Color([0x80, 0x80, 0x80, 90]);
                under.push(Item::Path {
                    path: path.map(|q| q + p(2.0, 3.0)),
                    fill: fill.map(|_| c.into()),
                    line: line.as_ref().map(|l| Line {
                        color: c,
                        ..l.clone()
                    }),
                });
            }
        }
        under.extend(items);
        items = under;
    }
    Drawn {
        items,
        hull,
        label: inset,
        hollow,
    }
}

pub fn map_item(item: &mut Item, f: &impl Fn(P) -> P) {
    match item {
        Item::Path { path, fill, .. } => {
            *path = path.map(f);
            if let Some(Fill {
                to: Some((_, a, b)),
                ..
            }) = fill
            {
                *a = f(*a);
                *b = f(*b);
            }
        }
        Item::Hatch { lines, shape, .. } => {
            *lines = lines.map(f);
            *shape = shape.map(f);
        }
        Item::Text(t) => {
            let c = f(t.area.center());
            t.area = r(
                c.x - t.area.w / 2.0,
                c.y - t.area.h / 2.0,
                t.area.w,
                t.area.h,
            );
        }
        Item::Image { area, .. } => {
            let c = f(area.center());
            *area = r(c.x - area.w / 2.0, c.y - area.h / 2.0, area.w, area.h);
        }
    }
}

/// The names of draw.io's flowchart library that are shapes we have.
fn alias(name: &str) -> &str {
    match name {
        "mxgraph.bootstrap.rect"
        | "mxgraph.bootstrap.rrect"
        | "mxgraph.aws4.group"
        | "mxgraph.aws4.groupCenter"
        | "mxgraph.gcp2.doubleRect" => return "rectangle",
        "mxgraph.bootstrap.anchor" | "mxgraph.mockup.containers.anchor" => return "transparent",
        "mxgraph.ios7ui.horLines" => return "horLines",
        "mxgraph.bpmn.shape"
        | "mxgraph.bpmn.event"
        | "mxgraph.bpmn.timer_start"
        | "mxgraph.bpmn.gateway2" => return "bpmn",
        "mxgraph.bpmn.task" | "mxgraph.bpmn.task2" => return "rectangle",
        n if n.starts_with("mxgraph.archimate") => {
            return if n.ends_with(".actor") {
                "umlActor"
            } else if n.contains(".tech") {
                "cube"
            } else {
                "rectangle"
            }
        }
        _ => {}
    }
    let Some(n) = name
        .strip_prefix("mxgraph.flowchart.")
        .or(name.strip_prefix("mxgraph.basic."))
    else {
        return name;
    };
    match n {
        "annotation_1" => "annotation",
        "annotation_2" => "annotation",
        "card" => "card",
        "collate" => "collate",
        "data" => "parallelogram",
        "database" => "cylinder",
        "decision" => "rhombus",
        "delay" => "delay",
        "direct_data" => "directData",
        "display" => "display",
        "document" | "document2" => "document",
        "multi-document" | "multi-document2" => "multiDocument",
        "extract_or_measurement" => "extract",
        "merge_or_storage" => "merge",
        "internal_storage" => "internalStorage",
        "loop_limit" => "loopLimit",
        "manual_input" => "manualInput",
        "manual_operation" => "manualOperation",
        "off-page_reference" => "offPageConnector",
        "on-page_reference" | "start_1" | "start_2" | "ellipse" => "ellipse",
        "or" => "orEllipse",
        "summing_function" => "sumEllipse",
        "paper_tape" | "punched_tape" => "tape",
        "predefined_process" => "process",
        "preparation" => "hexagon",
        "process" | "rect" => "rectangle",
        "sequential_data" => "tapeData",
        "sort" => "sortShape",
        "stored_data" => "dataStorage",
        "terminator" => "terminator",
        "cross2" | "x" => "umlDestroy",
        "cloud_rect" | "cloud_callout" => "cloud",
        "4_point_star_2" | "4_point_star" => "star4",
        "star" | "5_point_star" => "star5",
        "6_point_star" => "star6",
        "8_point_star" => "star8",
        "heart" => "heart",
        "acute_triangle" => "extract",
        "pentagon" => "pentagon",
        "octagon2" | "octagon" => "octagon",
        "donut" => "donut",
        "smiley" => "smiley",
        "sun" => "star8",
        "tick" => "tick",
        "drop" => "drop",
        _ => name,
    }
}

pub fn name(s: &Style) -> &str {
    alias(s.get("shape").unwrap_or("rectangle"))
}

/// Whether we know how the shape looks.
pub fn known(s: &Style) -> bool {
    let n = name(s);
    !n.starts_with("mxgraph.") && !n.starts_with("stencil(")
}

fn body(s: &Style, w: f64, h: f64, c: &mut Pen) -> R {
    let all = r(0.0, 0.0, w, h);
    let round = s.flag("rounded", false);
    let arc = if round {
        s.or("arcSize", 20.0) / 2.0
    } else {
        0.0
    };
    let fixed = s.flag("fixedSize", false);
    // a size that is a share of the width, or fixed
    let share = |d: f64, most: f64| {
        if fixed {
            s.or("size", 20.0).clamp(0.0, w * most)
        } else {
            w * s.or("size", d).clamp(0.0, most)
        }
    };
    let bounded = s.flag("boundedLbl", false);
    let sw = c.width;
    match name(s) {
        "ellipse" | "startState" => {
            if s.get("shape") == Some("startState") {
                c.fill = c.stroke.map(Fill::from);
            }
            c.ellipse(0.0, 0.0, w, h).fill_stroke();
        }
        "doubleEllipse" | "endState" => {
            if s.get("shape") == Some("endState") {
                let i = 4f64.min(w / 5.0).min(h / 5.0);
                let was = c.fill;
                c.ellipse(0.0, 0.0, w, h).fill_stroke();
                c.fill = c.stroke.map(Fill::from).or(was);
                c.ellipse(i, i, w - 2.0 * i, h - 2.0 * i).fill_stroke();
            } else {
                c.ellipse(0.0, 0.0, w, h).fill_stroke();
                let i = s.or("margin", (3.0 + sw).min((w / 5.0).min(h / 5.0)));
                if w > 2.0 * i && h > 2.0 * i {
                    c.ellipse(i, i, w - 2.0 * i, h - 2.0 * i).stroke();
                }
            }
        }
        "rhombus" | "sortShape" | "associativeEntity" => {
            if name(s) == "associativeEntity" {
                c.rect(0.0, 0.0, w, h).fill_stroke();
            }
            c.poly(
                &[(w / 2.0, 0.0), (w, h / 2.0), (w / 2.0, h), (0.0, h / 2.0)],
                arc,
                true,
            );
            if name(s) == "associativeEntity" {
                c.stroke();
            } else {
                c.fill_stroke();
            }
            if name(s) == "sortShape" {
                c.m(0.0, h / 2.0).l(w, h / 2.0).stroke();
            }
            if s.flag("double", false) {
                let i = (2.0f64.max(sw + 1.0) * 2.0 + s.or("margin", 0.0)).min(w / 4.0);
                let k = i * h / w.max(1.0);
                c.poly(
                    &[
                        (w / 2.0, k),
                        (w - i, h / 2.0),
                        (w / 2.0, h - k),
                        (i, h / 2.0),
                    ],
                    arc,
                    true,
                )
                .stroke();
            }
        }
        "triangle" => {
            c.poly(&[(0.0, 0.0), (w, h / 2.0), (0.0, h)], arc, true)
                .fill_stroke();
        }
        "extract" => {
            c.poly(&[(w / 2.0, 0.0), (w, h), (0.0, h)], arc, true)
                .fill_stroke();
            return r(0.0, h / 3.0, w, h * 2.0 / 3.0);
        }
        "merge" => {
            c.poly(&[(0.0, 0.0), (w, 0.0), (w / 2.0, h)], arc, true)
                .fill_stroke();
            return r(0.0, 0.0, w, h * 2.0 / 3.0);
        }
        "hexagon" => {
            let d = share(0.25, if fixed { 0.5 } else { 1.0 });
            c.poly(
                &[
                    (d, 0.0),
                    (w - d, 0.0),
                    (w, h / 2.0),
                    (w - d, h),
                    (d, h),
                    (0.0, h / 2.0),
                ],
                arc,
                true,
            )
            .fill_stroke();
        }
        "octagon" => {
            let d = w.min(h) * 0.29;
            c.poly(
                &[
                    (d, 0.0),
                    (w - d, 0.0),
                    (w, d),
                    (w, h - d),
                    (w - d, h),
                    (d, h),
                    (0.0, h - d),
                    (0.0, d),
                ],
                arc,
                true,
            )
            .fill_stroke();
        }
        "pentagon" => {
            c.poly(
                &[
                    (w / 2.0, 0.0),
                    (w, h * 0.38),
                    (w * 0.81, h),
                    (w * 0.19, h),
                    (0.0, h * 0.38),
                ],
                arc,
                true,
            )
            .fill_stroke();
        }
        n @ ("star4" | "star5" | "star6" | "star8") => {
            let k: usize = n[4..].parse().unwrap_or(5);
            let deep = [0.0, 0.0, 0.0, 0.0, 0.4, 0.382, 0.577, 0.0, 0.6][k];
            let v: Vec<(f64, f64)> = (0..2 * k)
                .map(|i| {
                    let a = PI * i as f64 / k as f64 - PI / 2.0;
                    let q = if i % 2 == 0 { 1.0 } else { deep };
                    (w / 2.0 * (1.0 + q * a.cos()), h / 2.0 * (1.0 + q * a.sin()))
                })
                .collect();
            c.poly(&v, arc, true).fill_stroke();
        }
        "heart" => {
            c.m(w / 2.0, h)
                .l(w * 0.07, h * 0.53)
                .c(-w * 0.08, h * 0.3, w * 0.02, 0.0, w * 0.25, 0.0)
                .c(w * 0.4, 0.0, w * 0.47, h * 0.1, w * 0.5, h * 0.2)
                .c(w * 0.53, h * 0.1, w * 0.6, 0.0, w * 0.75, 0.0)
                .c(w * 0.98, 0.0, w * 1.08, h * 0.3, w * 0.93, h * 0.53)
                .z()
                .fill_stroke();
        }
        "drop" => {
            c.m(w / 2.0, 0.0)
                .c(w * 0.7, h * 0.3, w, h * 0.45, w, h * 0.66)
                .c(w, h * 0.85, w * 0.78, h, w / 2.0, h)
                .c(w * 0.22, h, 0.0, h * 0.85, 0.0, h * 0.66)
                .c(0.0, h * 0.45, w * 0.3, h * 0.3, w / 2.0, 0.0)
                .z()
                .fill_stroke();
        }
        "donut" => {
            let d = s.or("dx", 25.0).min(w / 2.0).min(h / 2.0);
            c.ellipse(0.0, 0.0, w, h);
            // the hole runs the other way around
            let (iw, ih) = (w / 2.0 - d, h / 2.0 - d);
            c.m(w / 2.0 + iw, h / 2.0)
                .arc(iw, ih, false, false, w / 2.0, h / 2.0 - ih)
                .arc(iw, ih, false, false, w / 2.0 - iw, h / 2.0)
                .arc(iw, ih, false, false, w / 2.0, h / 2.0 + ih)
                .arc(iw, ih, false, false, w / 2.0 + iw, h / 2.0)
                .z()
                .fill_stroke();
            c.hull = Some(Path::ellipse(all));
        }
        "smiley" => {
            c.ellipse(0.0, 0.0, w, h).fill_stroke();
            c.ellipse(w * 0.25, h * 0.28, w * 0.1, h * 0.12).stroke();
            c.ellipse(w * 0.65, h * 0.28, w * 0.1, h * 0.12).stroke();
            c.m(w * 0.22, h * 0.65)
                .q(w / 2.0, h * 0.95, w * 0.78, h * 0.65)
                .stroke();
        }
        "tick" => {
            c.m(0.0, h * 0.55).l(w * 0.35, h).l(w, 0.0).stroke();
        }
        "terminator" => {
            c.put(round_box(all, h / 2.0)).fill_stroke();
        }
        "manualOperation" => {
            let d = w * 0.2;
            c.poly(&[(0.0, 0.0), (w, 0.0), (w - d, h), (d, h)], arc, true)
                .fill_stroke();
        }
        "directData" => {
            let d = (h * 0.15).min(w / 3.0);
            c.m(d, 0.0)
                .l(w - d, 0.0)
                .c(w + d / 3.0, 0.0, w + d / 3.0, h, w - d, h)
                .l(d, h)
                .c(-d / 3.0, h, -d / 3.0, 0.0, d, 0.0)
                .z()
                .fill_stroke();
            c.m(w - d, 0.0)
                .c(w - 2.0 * d, 0.0, w - 2.0 * d, h, w - d, h)
                .stroke();
        }
        "multiDocument" => {
            let d = 10f64.min(w / 6.0).min(h / 6.0);
            for i in [2.0, 1.0, 0.0] {
                let (x, y) = (d * i, d * (2.0 - i));
                let (bw, bh) = (w - 2.0 * d, h - 2.0 * d);
                let dy = bh * 0.2;
                c.m(x, y)
                    .l(x + bw, y)
                    .l(x + bw, y + bh - dy / 2.0)
                    .q(
                        x + bw * 0.75,
                        y + bh - dy * 1.4,
                        x + bw / 2.0,
                        y + bh - dy / 2.0,
                    )
                    .q(x + bw * 0.25, y + bh + dy * 0.4, x, y + bh - dy / 2.0)
                    .z()
                    .fill_stroke();
            }
            c.hull = None;
            return r(0.0, 2.0 * d, w - 2.0 * d, h - 3.0 * d);
        }
        "annotation" => {
            let d = 10f64.min(w / 2.0);
            c.m(d, 0.0).l(0.0, 0.0).l(0.0, h).l(d, h).stroke();
        }
        "parallelogram" => {
            let d = share(0.2, 1.0);
            c.poly(&[(0.0, h), (d, 0.0), (w, 0.0), (w - d, h)], arc, true)
                .fill_stroke();
        }
        "trapezoid" => {
            let d = share(0.2, 0.5);
            c.poly(&[(0.0, h), (d, 0.0), (w - d, 0.0), (w, h)], arc, true)
                .fill_stroke();
        }
        "step" => {
            let d = share(0.2, 1.0);
            c.poly(
                &[
                    (0.0, 0.0),
                    (w - d, 0.0),
                    (w, h / 2.0),
                    (w - d, h),
                    (0.0, h),
                    (d, h / 2.0),
                ],
                arc,
                true,
            )
            .fill_stroke();
        }
        "card" => {
            let d = s.or("size", 30.0).clamp(0.0, w.min(h));
            c.poly(&[(d, 0.0), (w, 0.0), (w, h), (0.0, h), (0.0, d)], arc, true)
                .fill_stroke();
        }
        "manualInput" => {
            let d = s.or("size", 30.0).clamp(0.0, h);
            c.poly(&[(0.0, h), (0.0, d), (w, 0.0), (w, h)], arc, true)
                .fill_stroke();
            if bounded {
                return r(0.0, d, w, h - d);
            }
        }
        "loopLimit" => {
            let d = s.or("size", 20.0).clamp(0.0, (w / 2.0).min(h));
            c.poly(
                &[
                    (d, 0.0),
                    (w - d, 0.0),
                    (w, d * 0.8),
                    (w, h),
                    (0.0, h),
                    (0.0, d * 0.8),
                ],
                arc,
                true,
            )
            .fill_stroke();
        }
        "offPageConnector" => {
            let d = h * s.or("size", 0.375).clamp(0.0, 1.0);
            c.poly(
                &[(0.0, 0.0), (w, 0.0), (w, h - d), (w / 2.0, h), (0.0, h - d)],
                arc,
                true,
            )
            .fill_stroke();
        }
        "corner" => {
            let dx = s.or("dx", 20.0).clamp(0.0, w);
            let dy = s.or("dy", 20.0).clamp(0.0, h);
            c.poly(
                &[(0.0, 0.0), (w, 0.0), (w, dy), (dx, dy), (dx, h), (0.0, h)],
                arc,
                true,
            )
            .fill_stroke();
        }
        "tee" => {
            let dx = s.or("dx", 20.0).clamp(0.0, w);
            let dy = s.or("dy", 20.0).clamp(0.0, h);
            c.poly(
                &[
                    (0.0, 0.0),
                    (w, 0.0),
                    (w, dy),
                    ((w + dx) / 2.0, dy),
                    ((w + dx) / 2.0, h),
                    ((w - dx) / 2.0, h),
                    ((w - dx) / 2.0, dy),
                    (0.0, dy),
                ],
                arc,
                true,
            )
            .fill_stroke();
        }
        "singleArrow" => {
            let a = h * s.or("arrowWidth", 0.3).clamp(0.0, 1.0);
            let d = w * s.or("arrowSize", 0.2).clamp(0.0, 1.0);
            let (t, b) = ((h - a) / 2.0, (h + a) / 2.0);
            c.poly(
                &[
                    (0.0, t),
                    (w - d, t),
                    (w - d, 0.0),
                    (w, h / 2.0),
                    (w - d, h),
                    (w - d, b),
                    (0.0, b),
                ],
                arc,
                true,
            )
            .fill_stroke();
        }
        "doubleArrow" => {
            let a = h * s.or("arrowWidth", 0.3).clamp(0.0, 1.0);
            let d = w * s.or("arrowSize", 0.2).clamp(0.0, 1.0);
            let (t, b) = ((h - a) / 2.0, (h + a) / 2.0);
            c.poly(
                &[
                    (0.0, h / 2.0),
                    (d, 0.0),
                    (d, t),
                    (w - d, t),
                    (w - d, 0.0),
                    (w, h / 2.0),
                    (w - d, h),
                    (w - d, b),
                    (d, b),
                    (d, h),
                ],
                arc,
                true,
            )
            .fill_stroke();
        }
        "cross" => {
            let d = w.min(h) * s.or("size", 0.2).clamp(0.0, 1.0);
            let (t, b) = ((h - d) / 2.0, (h + d) / 2.0);
            let (l, q) = ((w - d) / 2.0, (w + d) / 2.0);
            c.poly(
                &[
                    (0.0, t),
                    (l, t),
                    (l, 0.0),
                    (q, 0.0),
                    (q, t),
                    (w, t),
                    (w, b),
                    (q, b),
                    (q, h),
                    (l, h),
                    (l, b),
                    (0.0, b),
                ],
                0.0,
                true,
            )
            .fill_stroke();
        }
        "document" => {
            let dy = h * s.or("size", 0.3).clamp(0.0, 1.0);
            let f = 1.4;
            c.m(0.0, 0.0)
                .l(w, 0.0)
                .l(w, h - dy / 2.0)
                .q(w * 0.75, h - dy * f, w / 2.0, h - dy / 2.0)
                .q(w / 4.0, h - dy * (1.0 - f), 0.0, h - dy / 2.0)
                .z()
                .fill_stroke();
            if bounded {
                return r(0.0, 0.0, w, h - dy);
            }
        }
        "tape" => {
            let dy = h * s.or("size", 0.4).clamp(0.0, 1.0);
            let f = 1.4;
            c.m(0.0, dy / 2.0)
                .q(w / 4.0, dy * f, w / 2.0, dy / 2.0)
                .q(w * 0.75, dy * (1.0 - f), w, dy / 2.0)
                .l(w, h - dy / 2.0)
                .q(w * 0.75, h - dy * f, w / 2.0, h - dy / 2.0)
                .q(w / 4.0, h - dy * (1.0 - f), 0.0, h - dy / 2.0)
                .z()
                .fill_stroke();
            if bounded {
                return r(0.0, dy, w, h - 2.0 * dy);
            }
        }
        "horLines" => {
            let stroke = c.stroke.take();
            c.rect(0.0, 0.0, w, h).fill();
            c.stroke = stroke;
            c.m(0.0, 0.0).l(w, 0.0).m(0.0, h).l(w, h).stroke();
        }
        "bpmn" => bpmn(s, w, h, c),
        "delay" => {
            let d = w.min(h / 2.0);
            c.m(0.0, 0.0)
                .l(w - d, 0.0)
                .q(w, 0.0, w, h / 2.0)
                .q(w, h, w - d, h)
                .l(0.0, h)
                .z()
                .fill_stroke();
        }
        "display" => {
            let d = w.min(h / 2.0);
            let q = (s.or("size", 0.25).max(0.0) * w).min(w - d);
            c.m(0.0, h / 2.0)
                .l(q, 0.0)
                .l(w - d, 0.0)
                .q(w, 0.0, w, h / 2.0)
                .q(w, h, w - d, h)
                .l(q, h)
                .z()
                .fill_stroke();
        }
        "dataStorage" => {
            let d = if fixed {
                s.or("size", 20.0).clamp(0.0, w)
            } else {
                w * s.or("size", 0.1).clamp(0.0, 1.0)
            };
            c.m(d, 0.0)
                .l(w, 0.0)
                .q(w - 2.0 * d, h / 2.0, w, h)
                .l(d, h)
                .q(-d, h / 2.0, d, 0.0)
                .z()
                .fill_stroke();
        }
        "or" => {
            c.m(0.0, 0.0)
                .q(w, 0.0, w, h / 2.0)
                .q(w, h, 0.0, h)
                .z()
                .fill_stroke();
        }
        "xor" => {
            c.m(0.0, 0.0)
                .q(w, 0.0, w, h / 2.0)
                .q(w, h, 0.0, h)
                .q(w / 2.0, h / 2.0, 0.0, 0.0)
                .z()
                .fill_stroke();
        }
        "switch" => {
            c.m(0.0, 0.0)
                .q(w / 2.0, h / 2.0, w, 0.0)
                .q(w / 2.0, h / 2.0, w, h)
                .q(w / 2.0, h / 2.0, 0.0, h)
                .q(w / 2.0, h / 2.0, 0.0, 0.0)
                .z()
                .fill_stroke();
        }
        "tapeData" => {
            c.ellipse(0.0, 0.0, w, h).fill_stroke();
            c.m(w / 2.0, h).l(w, h).stroke();
        }
        "orEllipse" => {
            c.ellipse(0.0, 0.0, w, h).fill_stroke();
            c.m(0.0, h / 2.0)
                .l(w, h / 2.0)
                .m(w / 2.0, 0.0)
                .l(w / 2.0, h)
                .stroke();
        }
        "sumEllipse" => {
            let k = 0.145;
            c.ellipse(0.0, 0.0, w, h).fill_stroke();
            c.m(w * k, h * k)
                .l(w * (1.0 - k), h * (1.0 - k))
                .m(w * (1.0 - k), h * k)
                .l(w * k, h * (1.0 - k))
                .stroke();
        }
        "lineEllipse" => {
            c.ellipse(0.0, 0.0, w, h).fill_stroke();
            if s.get("line") == Some("vertical") {
                c.m(w / 2.0, 0.0).l(w / 2.0, h).stroke();
            } else {
                c.m(0.0, h / 2.0).l(w, h / 2.0).stroke();
            }
        }
        "collate" => {
            c.m(0.0, 0.0)
                .l(w, 0.0)
                .l(w / 2.0, h / 2.0)
                .z()
                .fill_stroke();
            c.m(0.0, h).l(w, h).l(w / 2.0, h / 2.0).z().fill_stroke();
            c.hull = None;
        }
        "crossbar" => {
            c.m(0.0, 0.0)
                .l(0.0, h)
                .m(w, 0.0)
                .l(w, h)
                .m(0.0, h / 2.0)
                .l(w, h / 2.0)
                .stroke();
        }
        "dimension" => {
            let k = sw / 2.0;
            let al = 10.0 + 2.0 * k;
            let y = h - al / 2.0;
            c.m(0.0, 0.0)
                .l(0.0, h)
                .m(k, y)
                .l(k + al, y - al / 2.0)
                .m(k, y)
                .l(k + al, y + al / 2.0)
                .m(k, y)
                .l(w - k, y)
                .m(w, 0.0)
                .l(w, h)
                .m(w - k, y)
                .l(w - al - k, y - al / 2.0)
                .m(w - k, y)
                .l(w - al - k, y + al / 2.0)
                .stroke();
        }
        "line" => {
            c.m(0.0, h / 2.0).l(w, h / 2.0).stroke();
        }
        "curlyBracket" => {
            let d = w * s.or("size", 0.5).clamp(0.0, 1.0);
            c.poly(
                &[(w, 0.0), (d, 0.0), (d, h / 2.0), (0.0, h / 2.0)],
                arc,
                false,
            )
            .poly(&[(0.0, h / 2.0), (d, h / 2.0), (d, h), (w, h)], arc, false)
            .stroke();
        }
        "parallelMarker" => {
            c.fill = c.stroke.map(Fill::from);
            c.width = 1.0;
            for i in [0.0, 2.0, 4.0] {
                c.rect(i * w / 5.0, 0.0, w / 5.0, h).fill_stroke();
            }
            c.hull = None;
        }
        "callout" => {
            let d = s.or("size", 30.0).clamp(0.0, h);
            let a = w * s.or("position", 0.5).clamp(0.0, 1.0);
            let b = w * s.or("position2", 0.5).clamp(0.0, 1.0);
            let base = s.or("base", 20.0).clamp(0.0, w);
            c.poly(
                &[
                    (0.0, 0.0),
                    (w, 0.0),
                    (w, h - d),
                    ((a + base).min(w), h - d),
                    (b, h),
                    (a, h - d),
                    (0.0, h - d),
                ],
                arc.min((h - d) / 2.0),
                true,
            )
            .fill_stroke();
            return r(0.0, 0.0, w, h - d);
        }
        "cloud" => {
            c.m(0.25 * w, 0.25 * h)
                .c(0.05 * w, 0.25 * h, 0.0, 0.5 * h, 0.16 * w, 0.55 * h)
                .c(0.0, 0.66 * h, 0.18 * w, 0.9 * h, 0.31 * w, 0.8 * h)
                .c(0.4 * w, h, 0.7 * w, h, 0.8 * w, 0.8 * h)
                .c(w, 0.8 * h, w, 0.6 * h, 0.875 * w, 0.5 * h)
                .c(w, 0.3 * h, 0.8 * w, 0.1 * h, 0.625 * w, 0.2 * h)
                .c(0.5 * w, 0.05 * h, 0.3 * w, 0.05 * h, 0.25 * w, 0.25 * h)
                .z()
                .fill_stroke();
        }
        "actor" => {
            let k = w / 3.0;
            c.m(0.0, h)
                .c(0.0, 0.6 * h, 0.0, 0.4 * h, w / 2.0, 0.4 * h)
                .c(w / 2.0 - k, 0.4 * h, w / 2.0 - k, 0.0, w / 2.0, 0.0)
                .c(w / 2.0 + k, 0.0, w / 2.0 + k, 0.4 * h, w / 2.0, 0.4 * h)
                .c(w, 0.4 * h, w, 0.6 * h, w, h)
                .z()
                .fill_stroke();
        }
        "cylinder" => {
            let d = 40f64.min((h / 5.0).round());
            c.m(0.0, d)
                .c(0.0, -d / 3.0, w, -d / 3.0, w, d)
                .l(w, h - d)
                .c(w, h + d / 3.0, 0.0, h + d / 3.0, 0.0, h - d)
                .z()
                .fill_stroke();
            c.m(0.0, d).c(0.0, 2.0 * d, w, 2.0 * d, w, d).stroke();
            return r(0.0, 2.0 * d, w, (h - 2.0 * d).max(0.0));
        }
        n @ ("cylinder2" | "cylinder3") => {
            let d = s.or("size", 15.0).clamp(0.0, h * 0.5);
            let lid = n == "cylinder2" || s.flag("lid", true);
            if d == 0.0 {
                c.rect(0.0, 0.0, w, h).fill_stroke();
            } else {
                if lid {
                    c.m(0.0, d).arc(w / 2.0, d, false, true, w / 2.0, 0.0).arc(
                        w / 2.0,
                        d,
                        false,
                        true,
                        w,
                        d,
                    );
                } else {
                    c.m(0.0, 0.0).arc(w / 2.0, d, false, false, w / 2.0, d).arc(
                        w / 2.0,
                        d,
                        false,
                        false,
                        w,
                        0.0,
                    );
                }
                c.l(w, h - d)
                    .arc(w / 2.0, d, false, true, w / 2.0, h)
                    .arc(w / 2.0, d, false, true, 0.0, h - d)
                    .z()
                    .fill_stroke();
                if lid {
                    c.m(w, d)
                        .arc(w / 2.0, d, false, true, w / 2.0, 2.0 * d)
                        .arc(w / 2.0, d, false, true, 0.0, d)
                        .stroke();
                }
            }
            if bounded {
                let top = if lid { 2.0 } else { 1.0 };
                return r(0.0, d * top, w, (h - d * top).max(0.0));
            }
        }
        "datastore" => {
            let d = (h / 2.0).min((h / 8.0).round() + sw - 1.0);
            c.m(0.0, d)
                .c(0.0, -d / 3.0, w, -d / 3.0, w, d)
                .l(w, h - d)
                .c(w, h + d / 3.0, 0.0, h + d / 3.0, 0.0, h - d)
                .z()
                .fill_stroke();
            for i in 0..3 {
                let y = d + d / 2.0 * i as f64;
                c.m(0.0, y).c(0.0, y + d, w, y + d, w, y).stroke();
            }
            return r(0.0, 2.5 * d, w, (h - 2.5 * d).max(0.0));
        }
        "cube" => {
            let d = s.or("size", 20.0).clamp(0.0, w.min(h));
            c.poly(
                &[
                    (0.0, 0.0),
                    (w - d, 0.0),
                    (w, d),
                    (w, h),
                    (d, h),
                    (0.0, h - d),
                ],
                0.0,
                true,
            )
            .fill_stroke();
            shade(
                c,
                s.or("darkOpacity", 0.0),
                &[(0.0, 0.0), (w - d, 0.0), (w, d), (d, d)],
            );
            shade(
                c,
                s.or("darkOpacity2", 0.0),
                &[(0.0, 0.0), (d, d), (d, h), (0.0, h - d)],
            );
            c.m(d, h).l(d, d).l(0.0, 0.0).m(d, d).l(w, d).stroke();
            if bounded {
                return r(d, d, w - d, h - d);
            }
        }
        "isoCube2" | "isoCube" => {
            let a = s.or("isoAngle", 15.0).clamp(0.01, 94.0) * PI / 200.0;
            let i = (w * a.tan()).min(h * 0.5);
            c.poly(
                &[
                    (w / 2.0, 0.0),
                    (w, i),
                    (w, h - i),
                    (w / 2.0, h),
                    (0.0, h - i),
                    (0.0, i),
                ],
                0.0,
                true,
            )
            .fill_stroke();
            c.m(0.0, i)
                .l(w / 2.0, 2.0 * i)
                .l(w, i)
                .m(w / 2.0, 2.0 * i)
                .l(w / 2.0, h)
                .stroke();
        }
        "note" | "note2" => {
            let d = s
                .or("size", if name(s) == "note" { 30.0 } else { 15.0 })
                .clamp(0.0, w.min(h));
            c.poly(
                &[(0.0, 0.0), (w - d, 0.0), (w, d), (w, h), (0.0, h)],
                0.0,
                true,
            )
            .fill_stroke();
            shade(
                c,
                s.or("darkOpacity", 0.0),
                &[(w - d, 0.0), (w - d, d), (w, d)],
            );
            c.m(w - d, 0.0).l(w - d, d).l(w, d).stroke();
            if bounded {
                return r(0.0, d, w, h - d);
            }
        }
        "folder" => {
            let tw = s.or("tabWidth", 60.0).clamp(0.0, w);
            let th = s.or("tabHeight", 20.0).clamp(0.0, h);
            let left = s.get("tabPosition") == Some("left");
            c.m(0.0, th);
            if left {
                c.l(0.0, 0.0).l(tw, 0.0).l(tw, th);
            } else {
                c.l(w - tw, th).l(w - tw, 0.0).l(w, 0.0);
            }
            c.l(w, th).l(w, h).l(0.0, h).z().fill_stroke();
            if left {
                c.m(0.0, th).l(tw, th).stroke();
            } else {
                c.m(w - tw, th).l(w, th).stroke();
            }
            if bounded {
                return if s.flag("labelInHeader", false) {
                    if left {
                        r(0.0, 0.0, tw, th)
                    } else {
                        r(w - tw, 0.0, tw, th)
                    }
                } else {
                    r(0.0, th, w, h - th)
                };
            }
            return r(0.0, th, w, h - th);
        }
        n @ ("module" | "component") => {
            let (dw, dh) = if n == "module" {
                (20.0, 10.0)
            } else {
                (32.0, 12.0)
            };
            let dx = s.or("jettyWidth", dw);
            let dy = s.or("jettyHeight", dh);
            let (x0, x1) = (dx / 2.0, dx);
            let (y0, y1) = if n == "module" {
                let y0 = dy.min(h - dy);
                (y0, (y0 + 2.0 * dy).min(h - dy))
            } else {
                (0.3 * h - dy / 2.0, 0.7 * h - dy / 2.0)
            };
            c.poly(
                &[
                    (x0, 0.0),
                    (w, 0.0),
                    (w, h),
                    (x0, h),
                    (x0, y1 + dy),
                    (0.0, y1 + dy),
                    (0.0, y1),
                    (x0, y1),
                    (x0, y0 + dy),
                    (0.0, y0 + dy),
                    (0.0, y0),
                    (x0, y0),
                ],
                0.0,
                true,
            )
            .fill_stroke();
            for y in [y0, y1] {
                c.m(x0, y).l(x1, y).l(x1, y + dy).l(x0, y + dy).stroke();
            }
        }
        "message" => {
            c.rect(0.0, 0.0, w, h).fill_stroke();
            c.m(0.0, 0.0).l(w / 2.0, h / 2.0).l(w, 0.0).stroke();
        }
        "umlActor" => {
            c.ellipse(w / 4.0, 0.0, w / 2.0, h / 4.0).fill_stroke();
            c.m(w / 2.0, h / 4.0)
                .l(w / 2.0, 2.0 * h / 3.0)
                .m(w / 2.0, h / 3.0)
                .l(0.0, h / 3.0)
                .m(w / 2.0, h / 3.0)
                .l(w, h / 3.0)
                .m(w / 2.0, 2.0 * h / 3.0)
                .l(0.0, h)
                .m(w / 2.0, 2.0 * h / 3.0)
                .l(w, h)
                .stroke();
            c.hull = None;
        }
        "umlBoundary" => {
            c.m(0.0, h / 4.0)
                .l(0.0, h * 0.75)
                .m(0.0, h / 2.0)
                .l(w / 6.0, h / 2.0)
                .stroke();
            c.ellipse(w / 6.0, 0.0, w * 5.0 / 6.0, h).fill_stroke();
            c.hull = None;
            return r(w / 6.0, 0.0, w * 5.0 / 6.0, h);
        }
        "umlEntity" => {
            c.ellipse(0.0, 0.0, w, h).fill_stroke();
            c.m(w / 8.0, h).l(w * 0.875, h).stroke();
        }
        "umlDestroy" => {
            c.m(w, 0.0).l(0.0, h).m(0.0, 0.0).l(w, h).stroke();
        }
        "umlControl" => {
            c.m(w * 0.375, h / 8.0 * 1.1).l(w * 0.625, 0.0).stroke();
            c.ellipse(0.0, h / 8.0, w, h * 0.875).fill_stroke();
            c.m(w * 0.375, h / 8.0 * 1.1).l(w * 0.625, h / 4.0).stroke();
            c.hull = None;
            return r(0.0, h / 8.0, w, h * 0.875);
        }
        "umlLifeline" => {
            let d = s.or("size", 40.0).clamp(0.0, h);
            match s.get("participant") {
                Some(kind) if kind != "umlLifeline" => {
                    let mut t = s.clone();
                    t.set("shape", Some(kind));
                    t.set("size", None);
                    body(&t, w, d, c);
                }
                _ => {
                    c.put(round_box(r(0.0, 0.0, w, d), corner(s, w, d)))
                        .fill_stroke();
                }
            }
            if d < h {
                let was = c.dash.clone();
                if s.flag("lifelineDashed", true) && was.is_empty() {
                    c.dash = vec![3.0 * sw.max(0.1); 2];
                }
                c.m(w / 2.0, d).l(w / 2.0, h).stroke();
                c.dash = was;
            }
            c.hull = None;
            return r(0.0, 0.0, w, d);
        }
        "umlFrame" => {
            let k = 10.0;
            let w0 = s.or("width", 60.0).max(k).min(w);
            let h0 = s.or("height", 30.0).max(k * 1.5).min(h);
            let was = c.fill;
            if let Some(Some(f)) = s.color("swimlaneFillColor") {
                c.fill = Some(f.into());
                c.rect(0.0, 0.0, w, h).fill();
            }
            c.fill = was;
            c.m(0.0, 0.0)
                .l(w0, 0.0)
                .l(w0, (h0 - k * 1.5).max(0.0))
                .l((w0 - k).max(0.0), h0)
                .l(0.0, h0)
                .z()
                .fill_stroke();
            c.m(w0, 0.0).l(w, 0.0).l(w, h).l(0.0, h).l(0.0, h0).stroke();
            c.hull = None;
            return r(0.0, 0.0, w0, h0);
        }
        "requires" | "requiredInterface" => {
            c.m(0.0, 0.0).q(w, 0.0, w, h / 2.0).q(w, h, 0.0, h).stroke();
        }
        "providedRequiredInterface" => {
            let i = s.or("inset", 2.0) + sw;
            c.ellipse(0.0, i, w - 2.0 * i, h - 2.0 * i).fill_stroke();
            c.m(w / 2.0, 0.0)
                .q(w, 0.0, w, h / 2.0)
                .q(w, h, w / 2.0, h)
                .stroke();
            c.hull = None;
        }
        "lollipop" => {
            let d = s.or("size", 10.0);
            c.ellipse((w - d) / 2.0, 0.0, d, d).fill_stroke();
            c.m(w / 2.0, d).l(w / 2.0, h).stroke();
            c.hull = None;
        }
        "waypoint" => {
            let d = (s.or("size", 6.0) - 2.0).max(0.0) + 2.0 * sw;
            c.fill = c.stroke.map(Fill::from);
            c.ellipse((w - d) / 2.0, (h - d) / 2.0, d, d).fill();
        }
        "partialRectangle" | "tableRow" if s.get("shape") != Some("tableRow") => {
            let stroke = c.stroke.take();
            c.rect(0.0, 0.0, w, h).fill();
            c.stroke = stroke;
            for (key, a, b) in [
                ("top", (0.0, 0.0), (w, 0.0)),
                ("right", (w, 0.0), (w, h)),
                ("bottom", (w, h), (0.0, h)),
                ("left", (0.0, h), (0.0, 0.0)),
            ] {
                if s.flag(key, true) {
                    c.m(a.0, a.1).l(b.0, b.1);
                }
            }
            c.stroke();
        }
        "tableRow" => {
            let stroke = c.stroke.take();
            c.rect(0.0, 0.0, w, h).fill();
            c.stroke = stroke;
            let start = s.or("startSize", 40.0).max(0.0);
            if start > 0.0 {
                return if s.flag("horizontal", true) {
                    r(0.0, 0.0, w, start.min(h))
                } else {
                    r(0.0, 0.0, start.min(w), h)
                };
            }
        }
        "swimlane" | "table" => {
            let table = name(s) == "table";
            let start = s.or("startSize", if table { 0.0 } else { 40.0 }).max(0.0);
            let level = s.flag("horizontal", true);
            let start = start.min(if level { h } else { w });
            if start == 0.0 {
                let q = corner(s, w, h);
                c.put(round_box(all, q)).fill_stroke();
                return all;
            }
            let q = if !round {
                0.0
            } else if s.flag("absoluteArcSize", false) {
                (s.or("arcSize", 20.0) / 2.0).min(w / 2.0).min(h / 2.0)
            } else {
                (start * s.or("arcSize", 15.0) / 100.0 * 3.0)
                    .min(start)
                    .min(w / 2.0)
                    .min(h / 2.0)
            };
            let head = s.flag("swimlaneHead", true);
            let foot = s.flag("swimlaneBody", true);
            // drawn standing up; a lane on its side is the same with x and y
            // swapped
            let (lw, lh) = if level { (w, h) } else { (h, w) };
            let at = |x: f64, y: f64| if level { (x, y) } else { (y, x) };
            let path = |pts: &[(char, f64, f64, f64, f64)]| {
                let mut path = Path::new();
                for &(k, a, b, x, y) in pts {
                    let (x, y) = at(x, y);
                    let (a, b) = at(a, b);
                    match k {
                        'm' => path.m(x, y),
                        'q' => path.q(a, b, x, y),
                        _ => path.l(x, y),
                    };
                }
                path
            };
            let top = path(&[
                ('m', 0.0, 0.0, lw, start),
                ('l', 0.0, 0.0, lw, q),
                ('q', lw, 0.0, lw - q, 0.0),
                ('l', 0.0, 0.0, q, 0.0),
                ('q', 0.0, 0.0, 0.0, q),
                ('l', 0.0, 0.0, 0.0, start),
            ]);
            c.put(top);
            if head {
                c.fill_stroke();
            } else {
                c.fill();
            }
            let title = c.fill;
            c.fill = s
                .color("swimlaneFillColor")
                .flatten()
                .map(|f| f.fade(s.or("opacity", 100.0) / 100.0).into());
            let low = path(&[
                ('m', 0.0, 0.0, 0.0, start),
                ('l', 0.0, 0.0, 0.0, lh - q),
                ('q', 0.0, lh, q, lh),
                ('l', 0.0, 0.0, lw - q, lh),
                ('q', lw, lh, lw, lh - q),
                ('l', 0.0, 0.0, lw, start),
            ]);
            if start < lh {
                c.put(low);
                if foot {
                    c.fill_stroke();
                } else {
                    c.fill();
                }
            }
            c.fill = title;
            if s.flag("swimlaneLine", true) {
                c.put(path(&[
                    ('m', 0.0, 0.0, 0.0, start),
                    ('l', 0.0, 0.0, lw, start),
                ]))
                .stroke();
            }
            if let Some(Some(line)) = s.color("separatorColor") {
                let was = c.stroke.replace(line);
                c.put(path(&[('m', 0.0, 0.0, lw, start), ('l', 0.0, 0.0, lw, lh)]))
                    .stroke();
                c.stroke = was;
            }
            c.hull = Some(round_box(all, q));
            return if level {
                r(0.0, 0.0, w, start)
            } else {
                r(0.0, 0.0, start, h)
            };
        }
        "image" | "label" | "transparent" => {
            if s.get("shape") == Some("label") {
                c.put(round_box(all, corner(s, w, h))).fill_stroke();
            } else {
                // the frame of a picture has its own colours
                c.fill = s.color("imageBackground").flatten().map(Fill::from);
                c.stroke = s.color("imageBorder").flatten();
                c.rect(0.0, 0.0, w, h).fill_stroke();
            }
            c.hull = None;
            if let Some(url) = s.get("image") {
                let area = if s.get("shape") == Some("label") {
                    let iw = s.or("imageWidth", 24.0).min(w);
                    let ih = s.or("imageHeight", 24.0).min(h);
                    let gap = s.or("spacing", 2.0) + 5.0;
                    let x = match s.get("imageAlign") {
                        Some("center") => (w - iw) / 2.0,
                        Some("right") => w - iw - gap,
                        _ => gap,
                    };
                    let y = match s.get("imageVerticalAlign") {
                        Some("top") => gap,
                        Some("bottom") => h - ih - gap,
                        _ => (h - ih) / 2.0,
                    };
                    r(x, y, iw, ih)
                } else {
                    all
                };
                let inside = crate::excalidraw::data_url(url).filter(|d| !d.is_empty());
                match inside.map(Arc::new).or_else(|| c.linked.clone()) {
                    Some(data) => c.items.push(Item::Image {
                        area,
                        angle: 0.0,
                        flip: (false, false),
                        opacity: s.or("opacity", 100.0) / 100.0,
                        crop: r(0.0, 0.0, 1.0, 1.0),
                        data,
                        keep_aspect: s.flag("imageAspect", true),
                    }),
                    None => placeholder(c, area, url.rsplit('/').next().unwrap_or("")),
                }
            }
        }
        "isoRectangle" => {
            let t = PI / 6.0;
            let m = w.min(h / t.tan());
            let (x, y) = ((w - m) / 2.0, (h - m) / 2.0 + m / 4.0);
            let d = (0.5 - t.tan()) / 2.0;
            c.poly(
                &[
                    (x, y + 0.25 * m),
                    (x + 0.5 * m, y + m * d),
                    (x + m, y + 0.25 * m),
                    (x + 0.5 * m, y + (0.5 - d) * m),
                ],
                0.0,
                true,
            )
            .fill_stroke();
        }
        n if n.starts_with("stencil(") => {
            if !stencil(n, s, w, h, c) {
                placeholder(c, all, "");
            }
            c.hull = None;
        }
        n if n.starts_with("mxgraph.") => {
            // an icon library: its name in a box of its colour
            let what = s
                .get("resIcon")
                .or(s.get("grIcon"))
                .or(s.get("prIcon"))
                .unwrap_or(n);
            let what = what.rsplit('.').next().unwrap_or("").replace('_', " ");
            c.put(round_box(all, 4f64.min(w / 8.0))).fill_stroke();
            placeholder(c, all.grow(-2.0), &what);
        }
        // rectangles, and all that has a rectangle for its body
        n => {
            let q = corner(s, w, h);
            c.put(round_box(all, q)).fill_stroke();
            match n {
                "process" | "process2" => {
                    let i = if s.flag("fixedSize", n == "process2") {
                        s.or("size", 10.0).clamp(0.0, w)
                    } else {
                        w * s.or("size", 0.1).clamp(0.0, 1.0)
                    };
                    let i = i.max(q).round();
                    c.m(i, 0.0).l(i, h).m(w - i, 0.0).l(w - i, h).stroke();
                    return r(i, 0.0, (w - 2.0 * i).max(0.0), h);
                }
                "internalStorage" => {
                    let dx = s.or("dx", 20.0).min(w).max(q);
                    let dy = s.or("dy", 20.0).min(h).max(q);
                    c.m(0.0, dy).l(w, dy).m(dx, 0.0).l(dx, h).stroke();
                }
                "plus" => {
                    let i = (w / 5.0).min(h / 5.0) + 1.0;
                    c.m(w / 2.0, i)
                        .l(w / 2.0, h - i)
                        .m(i, h / 2.0)
                        .l(w - i, h / 2.0)
                        .stroke();
                }
                _ => {}
            }
            if s.flag("double", false) {
                let i = 2f64.max(sw + 1.0) + s.or("margin", 0.0);
                if w > 2.0 * i && h > 2.0 * i {
                    c.put(round_box(all.grow(-i), (q - i).max(0.0))).stroke();
                    return all.grow(-i);
                }
            }
            if s.flag("glass", false) && c.fill.is_some() {
                let was = c.fill.replace(Color([255, 255, 255, 70]).into());
                let h2 = h * 0.4;
                c.m(0.0, 0.0)
                    .l(0.0, h2)
                    .q(w / 2.0, h * 0.7, w, h2)
                    .l(w, 0.0)
                    .z()
                    .fill();
                c.fill = was;
            }
        }
    }
    all
}

/// Events and gateways of BPMN, with the signs that are used most.
fn bpmn(s: &Style, w: f64, h: f64, c: &mut Pen) {
    let gate = s.get("background") == Some("gateway")
        || s.get("shape") == Some("mxgraph.bpmn.gateway2")
        || s.get("perimeter") == Some("rhombusPerimeter");
    let whole = r(0.0, 0.0, w, h);
    let outline = s.get("outline").unwrap_or("none");
    let width = c.width;
    if gate {
        c.poly(
            &[(w / 2.0, 0.0), (w, h / 2.0), (w / 2.0, h), (0.0, h / 2.0)],
            0.0,
            true,
        )
        .fill_stroke();
    }
    let area = if gate {
        whole.grow(-w.min(h) * 0.25)
    } else {
        whole
    };
    let ring = |c: &mut Pen, i: f64| {
        let b = area.grow(-i);
        c.ellipse(b.x, b.y, b.w, b.h);
    };
    if !gate || !matches!(outline, "none" | "") {
        c.width = if outline == "end" { width * 3.0 } else { width };
        if outline.starts_with("eventNonint") || outline.starts_with("boundNonint") {
            c.dash = vec![3.0, 3.0];
        }
        ring(c, 0.0);
        c.fill_stroke();
        if matches!(outline, "throwing" | "catching")
            || outline.starts_with("boundInt")
            || outline.starts_with("boundNonint")
        {
            ring(c, area.w * 0.08);
            c.stroke();
        }
        c.width = width;
        c.dash = Vec::new();
    }
    let m = area.center();
    let k = area.w.min(area.h) / 2.0;
    let solid = matches!(outline, "throwing" | "end");
    let was = c.fill;
    let sign = if s.get("shape") == Some("mxgraph.bpmn.timer_start") {
        "timer"
    } else {
        s.get("symbol").or(s.get("gwType")).unwrap_or("none")
    };
    match sign {
        "message" => {
            let (a, b) = (k * 0.55, k * 0.4);
            if solid {
                c.fill = c.stroke.map(Fill::from);
            }
            c.rect(m.x - a, m.y - b, 2.0 * a, 2.0 * b).fill_stroke();
            if solid {
                c.stroke = was.map(|f| f.color).or(Some(Color::WHITE));
            }
            c.m(m.x - a, m.y - b)
                .l(m.x, m.y)
                .l(m.x + a, m.y - b)
                .stroke();
        }
        "timer" => {
            c.ellipse(m.x - k * 0.65, m.y - k * 0.65, k * 1.3, k * 1.3)
                .stroke();
            c.m(m.x + k * 0.1, m.y - k * 0.5)
                .l(m.x, m.y)
                .l(m.x + k * 0.4, m.y)
                .stroke();
        }
        "terminate" | "terminate2" => {
            c.fill = c.stroke.map(Fill::from);
            c.ellipse(m.x - k * 0.6, m.y - k * 0.6, k * 1.2, k * 1.2)
                .fill();
        }
        "exclusiveGw" | "exclusive" => {
            c.width = width * 3.0;
            let d = k * 0.45;
            c.m(m.x - d, m.y - d)
                .l(m.x + d, m.y + d)
                .m(m.x + d, m.y - d)
                .l(m.x - d, m.y + d)
                .stroke();
        }
        "parallelGw" | "parallel" | "parallelMultiple" => {
            c.width = width * 3.0;
            let d = k * 0.8;
            c.m(m.x - d, m.y)
                .l(m.x + d, m.y)
                .m(m.x, m.y - d)
                .l(m.x, m.y + d)
                .stroke();
        }
        "inclusiveGw" | "inclusive" => {
            c.width = width * 2.0;
            c.ellipse(m.x - k * 0.7, m.y - k * 0.7, k * 1.4, k * 1.4)
                .stroke();
        }
        "signal" => {
            if solid {
                c.fill = c.stroke.map(Fill::from);
            }
            c.poly(
                &[
                    (m.x, m.y - k * 0.6),
                    (m.x + k * 0.55, m.y + k * 0.4),
                    (m.x - k * 0.55, m.y + k * 0.4),
                ],
                0.0,
                true,
            )
            .fill_stroke();
        }
        _ => {}
    }
    c.fill = was;
    c.width = width;
}

fn shade(c: &mut Pen, opacity: f64, points: &[(f64, f64)]) {
    if opacity != 0.0 {
        let base = if opacity < 0.0 {
            Color::WHITE
        } else {
            Color::BLACK
        };
        let was = c.fill.replace(base.fade(opacity.abs().min(1.0)).into());
        c.poly(points, 0.0, true).fill();
        c.fill = was;
    }
}

fn placeholder(c: &mut Pen, area: R, what: &str) {
    let ink = match (c.fill, c.stroke) {
        (Some(f), _) if f.color.0[3] > 0 => {
            let [r, g, b, _] = f.color.0;
            let light = r as f64 * 0.3 + g as f64 * 0.59 + b as f64 * 0.11 > 140.0;
            if light {
                Color([0x55, 0x55, 0x55, 255])
            } else {
                Color::WHITE
            }
        }
        _ => {
            c.items.push(Item::line(
                Path::rect(area),
                Line {
                    color: Color([0x99, 0x99, 0x99, 255]),
                    width: 1.0,
                    dash: vec![3.0, 3.0],
                    round: false,
                },
            ));
            Color([0x77, 0x77, 0x77, 255])
        }
    };
    if !what.is_empty() {
        c.items.push(Item::Text(Text {
            spans: vec![Span {
                text: what.into(),
                size: (area.w / 6.0).clamp(4.0, 11.0),
                ..Default::default()
            }],
            color: ink,
            area,
            h: Align::Middle,
            v: Align::Middle,
            wrap: true,
            clip: true,
            line_height: 1.1,
            angle: 0.0,
            pivot: area.center(),
            background: None,
        }));
    }
}

/// Draws a shape that is written out in the style itself:
/// `shape=stencil(…)`.
fn stencil(name: &str, s: &Style, w: f64, h: f64, c: &mut Pen) -> bool {
    let Some(code) = name
        .strip_prefix("stencil(")
        .and_then(|n| n.strip_suffix(')'))
        .and_then(crate::drawio::inflate)
    else {
        return false;
    };
    let Ok(doc) = roxmltree::Document::parse(&code) else {
        return false;
    };
    let root = doc.root_element();
    let num = |n: roxmltree::Node, k: &str| -> f64 {
        n.attribute(k)
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
    };
    let (w0, h0) = (num(root, "w"), num(root, "h"));
    let (w0, h0) = (
        if w0 > 0.0 { w0 } else { 100.0 },
        if h0 > 0.0 { h0 } else { 100.0 },
    );
    let (mut kx, mut ky) = (w / w0, h / h0);
    let (mut ox, mut oy) = (0.0, 0.0);
    if root.attribute("aspect") == Some("fixed") {
        let k = kx.min(ky);
        ox = (w - w0 * k) / 2.0;
        oy = (h - h0 * k) / 2.0;
        kx = k;
        ky = k;
    }
    let thin = kx.min(ky);
    if root
        .attribute("strokewidth")
        .is_some_and(|v| v != "inherit")
    {
        c.width = num(root, "strokewidth") * thin;
    }
    let mut saved = Vec::new();
    let mut shape = Path::new();
    let x = |v: f64| ox + v * kx;
    let y = |v: f64| oy + v * ky;
    for part in root.children().filter(|n| n.is_element()) {
        if !matches!(part.tag_name().name(), "background" | "foreground") {
            continue;
        }
        for op in part.children().filter(|n| n.is_element()) {
            match op.tag_name().name() {
                "path" => {
                    shape = Path::new();
                    for q in op.children().filter(|n| n.is_element()) {
                        let n = |k| num(q, k);
                        match q.tag_name().name() {
                            "move" => shape.m(x(n("x")), y(n("y"))),
                            "line" => shape.l(x(n("x")), y(n("y"))),
                            "quad" => shape.q(x(n("x1")), y(n("y1")), x(n("x2")), y(n("y2"))),
                            "curve" => shape.c(
                                x(n("x1")),
                                y(n("y1")),
                                x(n("x2")),
                                y(n("y2")),
                                x(n("x3")),
                                y(n("y3")),
                            ),
                            "arc" => shape.arc(
                                n("rx") * kx,
                                n("ry") * ky,
                                n("x-axis-rotation"),
                                n("large-arc-flag") != 0.0,
                                n("sweep-flag") != 0.0,
                                x(n("x")),
                                y(n("y")),
                            ),
                            "close" => shape.z(),
                            _ => &mut shape,
                        };
                    }
                }
                "rect" => {
                    shape = Path::rect(r(
                        x(num(op, "x")),
                        y(num(op, "y")),
                        num(op, "w") * kx,
                        num(op, "h") * ky,
                    ))
                }
                "roundrect" => {
                    let (rw, rh) = (num(op, "w") * kx, num(op, "h") * ky);
                    let a = num(op, "arcsize");
                    let a = if a == 0.0 { 15.0 } else { a } / 100.0;
                    shape = round_box(
                        r(x(num(op, "x")), y(num(op, "y")), rw, rh),
                        (rw * a).min(rh * a),
                    );
                }
                "ellipse" => {
                    shape = Path::ellipse(r(
                        x(num(op, "x")),
                        y(num(op, "y")),
                        num(op, "w") * kx,
                        num(op, "h") * ky,
                    ))
                }
                "fillstroke" => c.put(shape.clone()).fill_stroke(),
                "fill" => c.put(shape.clone()).fill(),
                "stroke" => c.put(shape.clone()).stroke(),
                "strokecolor" => c.stroke = own(op.attribute("color"), s),
                "fillcolor" => c.fill = own(op.attribute("color"), s).map(Fill::from),
                "strokewidth" => {
                    let k = if op.attribute("fixed") == Some("1") {
                        1.0
                    } else {
                        thin
                    };
                    c.width = num(op, "width") * k;
                }
                "dashed" => {
                    c.dash = if op.attribute("dashed") == Some("1") {
                        vec![3.0 * c.width.max(0.1); 2]
                    } else {
                        Vec::new()
                    }
                }
                "save" => saved.push((c.fill, c.stroke, c.width, c.dash.clone())),
                "restore" => {
                    if let Some(t) = saved.pop() {
                        (c.fill, c.stroke, c.width, c.dash) = t;
                    }
                }
                _ => {}
            }
        }
    }
    true
}

/// A colour of a stencil: its own, or one of the style's.
fn own(v: Option<&str>, s: &Style) -> Option<Color> {
    match v? {
        "stroke" | "strokeColor" => s.color("strokeColor").unwrap_or(Some(Color::BLACK)),
        "fill" | "fillColor" => s.color("fillColor").unwrap_or(Some(Color::WHITE)),
        c => Color::parse(c),
    }
}

/// The names of the line ends, for a list to choose from.
pub const MARKERS: &[(&str, &str)] = &[
    ("none", "None"),
    ("classic", "Classic"),
    ("classicThin", "Classic (thin)"),
    ("block", "Block"),
    ("blockThin", "Block (thin)"),
    ("open", "Open"),
    ("openThin", "Open (thin)"),
    ("oval", "Oval"),
    ("diamond", "Diamond"),
    ("diamondThin", "Diamond (thin)"),
    ("async", "Async"),
    ("openAsync", "Open async"),
    ("dash", "Dash"),
    ("cross", "Cross"),
    ("box", "Box"),
    ("circle", "Circle"),
    ("circlePlus", "Circle and plus"),
    ("halfCircle", "Half circle"),
    ("baseDash", "Base dash"),
    ("doubleBlock", "Double block"),
    ("ERone", "ER one"),
    ("ERmandOne", "ER mandatory one"),
    ("ERmany", "ER many"),
    ("ERoneToMany", "ER one to many"),
    ("ERzeroToOne", "ER zero to one"),
    ("ERzeroToMany", "ER zero to many"),
];

/// Draws the end of a line at `tip`, which comes from the direction `-u`,
/// and gives the point where the line itself ends.
pub fn marker(kind: &str, tip: P, u: P, size: f64, filled: bool, start: bool, c: &mut Pen) -> P {
    let sw = c.width;
    // to the left of the line
    let side = p(-u.y, u.x);
    let was = (c.fill, c.dash.clone());
    c.dash = Vec::new();
    c.fill = c.stroke.filter(|_| filled).map(Fill::from);
    let long = u * (size + sw);
    let wide = side * (size + sw);
    let long1 = u * (size + sw + 1.0);
    let wide1 = side * (size + sw + 1.0);
    let go = |c: &mut Pen, pts: &[P], close: bool| {
        c.put(Path::poly(pts, close));
    };
    let end;
    match kind {
        "classic" | "classicThin" | "block" | "blockThin" => {
            let f = if kind.ends_with("Thin") { 3.0 } else { 2.0 };
            let off = u * (sw * 1.118);
            let t = tip - off;
            let mut v = vec![t, t - long + wide * (1.0 / f)];
            let classic = kind.starts_with("classic");
            if classic {
                v.push(t - long * 0.75);
            }
            v.push(t - long - wide * (1.0 / f));
            go(c, &v, true);
            end = tip - long * if classic { 0.75 } else { 1.0 } - off;
        }
        "doubleBlock" => {
            let off = u * (sw * 1.118);
            let t = tip - off;
            for k in [0.0, 1.0] {
                let t = t - long * k;
                go(c, &[t, t - long + wide * 0.5, t - long - wide * 0.5], true);
            }
            end = tip - long * 2.0 - off;
        }
        "open" | "openThin" => {
            let f = if kind.ends_with("Thin") { 3.0 } else { 2.0 };
            let off = u * (sw * 1.118);
            let t = tip - off;
            go(
                c,
                &[t - long + wide * (1.0 / f), t, t - long - wide * (1.0 / f)],
                false,
            );
            c.stroke();
            end = tip - off * 2.0;
        }
        "async" | "openAsync" => {
            let off = u * (sw * 1.118);
            let t = tip - off;
            let hand = if start { wide * 0.5 } else { wide * -0.5 };
            if kind == "async" {
                go(c, &[t, t - long + hand, t - long], true);
                end = tip - long - off;
            } else {
                go(c, &[t - long + hand, t], false);
                c.stroke();
                end = tip - off * 2.0;
            }
        }
        "oval" => {
            let a = size / 2.0;
            c.ellipse(tip.x - a, tip.y - a, size, size);
            end = tip - u * a;
        }
        "diamond" | "diamondThin" => {
            let thin = kind.ends_with("Thin");
            let off = u
                * (sw
                    * if thin {
                        0.9862
                    } else {
                        std::f64::consts::FRAC_1_SQRT_2
                    });
            let t = tip - off;
            let k = 1.0 / if thin { 3.4 } else { 2.0 };
            go(
                c,
                &[
                    t,
                    t - long * 0.5 + wide * k,
                    t - long,
                    t - long * 0.5 - wide * k,
                ],
                true,
            );
            end = tip - long - off;
        }
        "dash" => {
            go(
                c,
                &[
                    tip - long1 * 0.5 + wide1 * 0.5,
                    tip - long1 * 1.5 - wide1 * 0.5,
                ],
                false,
            );
            c.stroke();
            end = tip;
        }
        "cross" => {
            for k in [0.5, -0.5] {
                go(
                    c,
                    &[tip - long1 * 0.5 + wide1 * k, tip - long1 * 1.5 - wide1 * k],
                    false,
                );
            }
            c.stroke();
            end = tip;
        }
        "box" => {
            let (a, b) = (wide1 * 0.5, long1);
            go(c, &[tip + a, tip - a, tip - b - a, tip - b + a], true);
            end = tip - long1;
        }
        "circle" | "circlePlus" => {
            let a = size / 2.0 + sw;
            let mid = tip - u * a;
            let q = size / 2.0 + sw / 2.0;
            c.ellipse(mid.x - q, mid.y - q, 2.0 * q, 2.0 * q);
            if kind == "circlePlus" {
                c.fill_stroke();
                go(c, &[mid + u * q, mid - u * q], false);
                go(c, &[mid + side * q, mid - side * q], false);
                c.stroke();
            }
            end = tip - u * (2.0 * a);
        }
        "halfCircle" => {
            let far = tip - long1;
            c.m((tip + wide1).x, (tip + wide1).y);
            let a = far + wide1;
            c.q(a.x, a.y, far.x, far.y);
            let (a, b) = (far - wide1, tip - wide1);
            c.q(a.x, a.y, b.x, b.y);
            c.stroke();
            end = far;
        }
        "baseDash" => {
            go(c, &[tip + wide1 * 0.5, tip - wide1 * 0.5], false);
            c.stroke();
            end = tip;
        }
        "ERone" | "ERmandOne" => {
            go(
                c,
                &[
                    tip - long1 * 0.5 + wide1 * 0.5,
                    tip - long1 * 0.5 - wide1 * 0.5,
                ],
                false,
            );
            if kind == "ERmandOne" {
                go(
                    c,
                    &[tip - long1 + wide1 * 0.5, tip - long1 - wide1 * 0.5],
                    false,
                );
            }
            c.stroke();
            end = tip;
        }
        "ERmany" | "ERoneToMany" | "ERzeroToMany" | "ERzeroToOne" | "manyOptional" => {
            let zero = kind.starts_with("ERzero") || kind == "manyOptional";
            if zero {
                let a = size / 2.0;
                let mid = tip - long1 * 1.5;
                if filled {
                    c.fill = Some(Color::WHITE.into());
                }
                c.ellipse(mid.x - a, mid.y - a, size, size);
                if filled {
                    c.fill_stroke();
                } else {
                    c.stroke();
                }
            }
            if kind == "ERzeroToOne" {
                go(
                    c,
                    &[
                        tip - long1 * 0.5 + wide1 * 0.5,
                        tip - long1 * 0.5 - wide1 * 0.5,
                    ],
                    false,
                );
            } else {
                go(
                    c,
                    &[tip - wide1 * 0.5, tip - long1, tip + wide1 * 0.5],
                    false,
                );
            }
            if kind == "ERoneToMany" {
                go(
                    c,
                    &[tip - long1 + wide1 * 0.5, tip - long1 - wide1 * 0.5],
                    false,
                );
            }
            if zero && !filled {
                go(c, &[tip - long1, tip], false);
            }
            c.stroke();
            end = if zero && !filled {
                tip - long1 * 2.0 + u * (sw / 2.0)
            } else {
                tip
            };
        }
        _ => {
            end = tip;
        }
    }
    if !c.path.0.is_empty() {
        c.fill_stroke();
    }
    c.hull = None;
    (c.fill, c.dash) = was;
    end
}

/// The broad arrows `shape=flexArrow` and `shape=arrow`, and the double line
/// `shape=link`.
pub fn broad(s: &Style, pts: &[P], c: &mut Pen) {
    let link = s.get("shape") == Some("link");
    let sw = c.width;
    let body = if link {
        s.or("width", 4.0)
    } else {
        s.or("width", 10.0)
    } + (sw - 1.0).max(0.0);
    let n = pts.len();
    if n < 2 {
        return;
    }
    // the two sides of the line, mitred at the corners
    let mut left = Vec::new();
    let mut right = Vec::new();
    let heads = |key: &str| {
        !link
            && s.get(key)
                .unwrap_or(if key == "endArrow" { "block" } else { "none" })
                != "none"
    };
    let size = |key: &str| s.or(key, 6.0) + sw;
    let mut line = pts.to_vec();
    let (tip0, tip1) = (pts[0], pts[n - 1]);
    let (u0, u1) = ((pts[1] - pts[0]).unit(), (pts[n - 1] - pts[n - 2]).unit());
    let (h0, h1) = (heads("startArrow"), heads("endArrow"));
    let long = pts.windows(2).map(|w| w[0].dist(w[1])).sum::<f64>();
    let cut = |v: f64| (v * 2.0).min(long / 2.0).max(1.0);
    let (l0, l1) = (cut(size("startSize")), cut(size("endSize")));
    if h0 {
        line[0] = tip0 + u0 * l0;
    }
    if h1 {
        line[n - 1] = tip1 - u1 * l1;
    }
    for i in 0..n {
        let a = if i > 0 {
            (line[i] - line[i - 1]).unit()
        } else {
            u0
        };
        let b = if i + 1 < n {
            (line[i + 1] - line[i]).unit()
        } else {
            u1
        };
        let m = (a + b).unit();
        let m = if m.is_zero() { a } else { m };
        let k = (m.dot(a)).abs().max(0.25);
        let o = p(-m.y, m.x) * (body / 2.0 / k);
        left.push(line[i] + o);
        right.push(line[i] - o);
    }
    if link {
        c.put(Path::poly(&left, false));
        c.put(Path::poly(&right, false));
        c.stroke();
        return;
    }
    let mut v: Vec<P> = left;
    let half = |key: &str| (body + s.or(key, 20.0)) / 2.0;
    if h1 {
        let o = p(-u1.y, u1.x) * half("endWidth");
        v.extend([line[n - 1] + o, tip1, line[n - 1] - o]);
    }
    v.extend(right.into_iter().rev());
    if h0 {
        let o = p(-u0.y, u0.x) * half("startWidth");
        v.extend([line[0] - o, tip0, line[0] + o]);
    }
    c.put(Path::poly(&v, true));
    c.fill_stroke();
}
