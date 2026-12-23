//! The elements: classes, use cases, states, packages and the rest.

use crate::draw::*;
use crate::file::Element;
use crate::text::{size_of, Fit, Flow, Props, MARGIN};

/// An element, drawn from its own corner.
#[derive(Clone, Debug, Default)]
pub struct Drawn {
    pub shapes: Vec<Shape>,
    /// The size the element has for its text, when it follows from it.
    pub size: Option<(f64, f64)>,
    /// What is drawn beyond the element's box is cut off.
    pub clip: bool,
    /// What is wrong with the text; then `shapes` say so.
    pub error: Option<String>,
}

/// Draws `e`. A relation too is drawn from the corner of its box.
pub fn draw(e: &Element, look: &Look) -> Drawn {
    let (w, h) = (e.rect.w.max(1.0), e.rect.h.max(1.0));
    let result = if e.is_relation() {
        let mut local = e.clone();
        local.rect = Rect::new(0.0, 0.0, w, h);
        crate::relation::draw(&local, look).map(|shapes| Drawn {
            shapes,
            ..Drawn::default()
        })
    } else if let Some(code) = &e.code {
        crate::custom::java(code, &e.text, w, h, look)
    } else {
        match e.kind() {
            "SequenceDiagram" => crate::sequence_old::draw(&e.text, w, h, look),
            "ActivityDiagramText" => crate::activity::draw(&e.text, look),
            "UMLSequenceAllInOne" => crate::sequence::draw(&e.text, look),
            "PlotGrid" => crate::plot::draw(&e.text, w, h, look),
            _ if e.is_old() => crate::legacy::draw(e.kind(), &e.text, w, h, look),
            kind => element(kind, &e.text, w, h, look),
        }
    };
    result.unwrap_or_else(|error| failed(error, w, h))
}

/// The box shown in place of an element whose text is wrong.
fn failed(error: String, w: f64, h: f64) -> Drawn {
    const RED: Rgba = [230, 40, 40, 255];
    let look = Look {
        ink: RED,
        ..Look::PRINT
    };
    let mut pen = Pen::new(&look);
    pen.bg = [255, 0, 0, 24];
    pen.rect(Rect::new(0.0, 0.0, w, h));
    let mut lines = vec!["*Invalid value:*".to_string()];
    lines.extend(error.lines().map(str::to_string));
    let lh = pen.line_height();
    let mut y = ((h - lh * lines.len() as f64) / 2.0).max(0.0);
    for l in &lines {
        y += lh;
        let (text, style) = if l.starts_with('*') {
            crate::text::markup(l)
        } else {
            (l.clone(), Style::default())
        };
        pen.plain(text, pt(3.0, y - BASELINE), Align::Left, style);
    }
    Drawn {
        shapes: pen.shapes,
        clip: true,
        error: Some(error),
        ..Drawn::default()
    }
}

/// The elements of today's UMLet, by their ids.
pub const IDS: [&str; 19] = [
    "Relation",
    "Text",
    "UMLClass",
    "UMLObject",
    "UMLInterface",
    "UMLUseCase",
    "UMLActor",
    "UMLNote",
    "UMLPackage",
    "UMLGeneric",
    "UMLState",
    "UMLSpecialState",
    "UMLSyncBarHorizontal",
    "UMLSyncBarVertical",
    "UMLTimer",
    "UMLFrame",
    "UMLDeployment",
    "UMLHierarchy",
    "UMLSequenceAllInOne",
];

/// The settings only some elements have.
pub fn keys(kind: &str) -> &'static [&'static str] {
    match kind {
        "UMLClass" => &["type", "template"],
        "UMLGeneric" | "UMLObject" => &["symbol"],
        "UMLState" => &["type", "symbol"],
        "UMLSpecialState" | "UMLHierarchy" => &["type"],
        _ => &[],
    }
}

fn choice<'a>(p: &'a Props, key: &str, valid: &[&str]) -> Result<Option<&'a str>, String> {
    match p.value(key) {
        None => Ok(None),
        Some(v) if valid.iter().any(|k| k.eq_ignore_ascii_case(v)) => Ok(Some(v)),
        Some(v) => Err(format!("{key}={v}\nValid are: {}", valid.join(", "))),
    }
}

/// How an element aligns its text, and the room around it.
struct Body {
    halign: Align,
    after: Align,
    valign: Align,
    /// Left, top, right, bottom.
    room: [f64; 4],
    /// The narrowest it gets when it follows its text.
    min: (f64, f64),
}

const BODY: Body = Body {
    halign: Align::Center,
    after: Align::Center,
    valign: Align::Left,
    room: [0.0, 0.0, 0.0, 0.0],
    min: (0.0, 0.0),
};

const CENTERED: Body = Body {
    valign: Align::Center,
    ..BODY
};

/// The lines, without the empty ones at the end when they would push the
/// others off the middle or the bottom.
fn text_lines(p: &Props, valign: Align) -> Vec<String> {
    let mut lines = p.lines.clone();
    if valign != Align::Left {
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
    }
    lines
}

/// The size of an element that follows its text.
fn follow(p: &Props, pen: &Pen, b: &Body) -> Option<(f64, f64)> {
    if p.fit != Fit::Resize {
        return None;
    }
    let (tw, th) = size_of(pen, &p.lines, false);
    let up = |v: f64| ((v - 0.01) / 10.0).ceil() * 10.0;
    Some((
        up((tw + 30.0 + b.room[0] + b.room[2]).max(b.min.0)),
        up((th + 20.0 + b.room[1] + b.room[3]).max(b.min.1)),
    ))
}

fn write(p: &Props, pen: &mut Pen, b: &Body, w: f64, h: f64) {
    let valign = p.valign.unwrap_or(b.valign);
    let [l, t, r, d] = b.room;
    Flow {
        area: Rect::new(l, t + MARGIN, w - l - r, h - t - d - 2.0 * MARGIN),
        edges: &|_| (l, w - r),
        halign: p.halign.unwrap_or(b.halign),
        after: p.halign.unwrap_or(b.after),
        valign,
        wrap: p.fit == Fit::Wrap,
        inner: true,
    }
    .write(pen, &text_lines(p, valign));
}

pub fn element(kind: &str, text: &str, w: f64, h: f64, look: &Look) -> Result<Drawn, String> {
    let p = Props::parse(text, keys(kind))?;
    let mut pen = p.pen(look);
    let pen = &mut pen;
    let resized = |b: &Body, pen: &Pen| follow(&p, pen, b);
    let mut size = None;
    let (mut w, mut h) = (w, h);
    macro_rules! fit {
        ($b:expr) => {
            size = resized(&$b, pen);
            (w, h) = size.unwrap_or((w, h));
        };
    }
    match kind {
        "UMLClass" => {
            let active = choice(&p, "type", &["actclass"])?.is_some();
            let mut b = Body {
                after: Align::Left,
                ..BODY
            };
            if active {
                b.room = [6.0, 0.0, 6.0, 0.0];
            }
            let template = p.value("template").filter(|t| !t.is_empty());
            let tab = template.map(|t| (pen.text_width(t) + 14.0, pen.line_height() + 3.0));
            let mut top = 0.0;
            if let Some((tw, th)) = tab {
                top = th / 2.0;
                b.room[1] = th;
                b.room[2] += tw / 2.0 + 5.0;
            }
            fit!(b);
            let inside = b.room[2] - if active { 6.0 } else { 0.0 };
            pen.rect(Rect::new(0.0, top, w - inside, h - top));
            if active {
                pen.line(pt(6.0, top), pt(6.0, h));
                pen.line(pt(w - inside - 6.0, top), pt(w - inside - 6.0, h));
            }
            write(&p, pen, &b, w, h);
            if let (Some((tw, th)), Some(t)) = (tab, template) {
                let paper = pen.paper;
                let r = Rect::new(w - tw, 0.0, tw, th);
                pen.path(
                    poly(
                        &[
                            pt(r.x, 0.0),
                            pt(r.right(), 0.0),
                            pt(r.right(), r.h),
                            pt(r.x, r.h),
                        ],
                        true,
                    ),
                    Some(paper),
                    None,
                );
                pen.dashed(Dash::Dashed, |pen| pen.rect(r));
                pen.text(t, pt(w - tw / 2.0, th - BASELINE - 0.5), Align::Center);
            }
        }
        "UMLGeneric" | "UMLObject" => {
            let symbol = choice(&p, "symbol", &["usecase", "artifact", "component"])?;
            let mut b = Body {
                after: Align::Left,
                ..BODY
            };
            if kind == "UMLObject" {
                b.valign = Align::Center;
                b.after = Align::Center;
            }
            let k = pen.size / 14.0;
            b.room[1] = match symbol {
                Some("usecase") => 5.0 * k,
                Some(_) => 9.2 * k,
                None => 0.0,
            };
            fit!(b);
            pen.rect(Rect::new(0.0, 0.0, w, h));
            if let Some(s) = symbol {
                corner_symbol(pen, &s.to_ascii_lowercase(), w, k);
            }
            write(&p, pen, &b, w, h);
        }
        "UMLNote" => {
            let b = Body {
                halign: Align::Left,
                after: Align::Left,
                ..BODY
            };
            fit!(b);
            let (cx, cy) = (10.5f64.min(w), 12f64.min(h));
            pen.area(poly(
                &[
                    pt(0.0, 0.0),
                    pt(w - cx, 0.0),
                    pt(w, cy),
                    pt(w, h),
                    pt(0.0, h),
                ],
                true,
            ));
            pen.lines(&[pt(w - cx, 0.0), pt(w - cx, cy), pt(w, cy)]);
            write(&p, pen, &b, w, h);
        }
        "Text" => {
            let b = Body {
                halign: Align::Left,
                after: Align::Left,
                ..BODY
            };
            fit!(b);
            write(&p, pen, &b, w, h);
        }
        "UMLUseCase" => {
            fit!(Body {
                room: [15.0, 5.0, 15.0, 5.0],
                ..BODY
            });
            pen.ellipse(Rect::new(0.0, 0.0, w, h));
            let valign = p.valign.unwrap_or(Align::Center);
            let edges = |y: f64| {
                let t = ((y - h / 2.0) / (h / 2.0)).clamp(-1.0, 1.0);
                let half = w / 2.0 * (1.0 - t * t).sqrt();
                (w / 2.0 - half, w / 2.0 + half)
            };
            let halign = p.halign.unwrap_or(Align::Center);
            let top = MARGIN;
            Flow {
                area: Rect::new(0.0, top, w, h - 2.0 * top),
                edges: &edges,
                halign,
                after: halign,
                valign,
                wrap: p.fit == Fit::Wrap,
                inner: false,
            }
            .write(pen, &text_lines(&p, valign));
        }
        "UMLState" => {
            let ty = choice(&p, "type", &["sender", "receiver"])?.map(str::to_ascii_lowercase);
            let sub = choice(&p, "symbol", &["substate"])?.is_some();
            let mut b = Body {
                after: Align::Left,
                ..CENTERED
            };
            fit!(b);
            let point = w / 5.0;
            match ty.as_deref() {
                Some("sender") => {
                    pen.area(poly(
                        &[
                            pt(0.0, 0.0),
                            pt(w - point, 0.0),
                            pt(w, h / 2.0),
                            pt(w - point, h),
                            pt(0.0, h),
                        ],
                        true,
                    ));
                    b.room[2] = point * 0.2;
                }
                Some(_) => {
                    pen.area(poly(
                        &[
                            pt(0.0, 0.0),
                            pt(w, 0.0),
                            pt(w, h),
                            pt(0.0, h),
                            pt(point, h / 2.0),
                        ],
                        true,
                    ));
                    b.room[0] = point * 0.75;
                }
                None => pen.area(round_rect(
                    Rect::new(0.0, 0.0, w, h),
                    (w.min(h) / 5.0).min(20.0),
                )),
            }
            if sub {
                substates(pen, w, h);
            }
            write(&p, pen, &b, w, h);
        }
        "UMLSpecialState" => {
            let ty = choice(
                &p,
                "type",
                &[
                    "initial",
                    "final",
                    "flow_final",
                    "history_shallow",
                    "history_deep",
                    "termination",
                    "decision",
                ],
            )?
            .unwrap_or("decision")
            .to_ascii_lowercase();
            special_state(pen, &ty, w, h);
            if ty == "decision" {
                write(&p, pen, &CENTERED, w, h);
            }
        }
        "UMLSyncBarHorizontal" | "UMLSyncBarVertical" => {
            pen.width = p.width.unwrap_or(5.0);
            pen.dash = Dash::Solid;
            if kind.ends_with("Horizontal") {
                pen.line(pt(0.0, h / 2.0), pt(w, h / 2.0));
            } else {
                pen.line(pt(w / 2.0, 0.0), pt(w / 2.0, h));
            }
        }
        "UMLFrame" => {
            pen.rect(Rect::new(0.0, 0.0, w, h));
            let (title, rest) = p.split_title();
            let (tw, th) = title_corner(pen, &title);
            let cut = th * 0.4;
            pen.lines(&[pt(tw, 0.0), pt(tw, th - cut), pt(tw - cut, th), pt(0.0, th)]);
            let halign = p.halign.unwrap_or(Align::Center);
            Flow {
                area: Rect::new(0.0, th + MARGIN, w, h - th - 2.0 * MARGIN),
                edges: &|_| (0.0, w),
                halign,
                after: halign,
                valign: p.valign.unwrap_or(Align::Left),
                wrap: p.fit == Fit::Wrap,
                inner: false,
            }
            .write(pen, &rest);
        }
        "UMLPackage" => {
            let (title, rest) = p.split_title();
            let (mut tw, mut th) = size_of(pen, &title, false);
            if title.iter().all(|l| l.trim().is_empty()) {
                tw = 0.0;
                th = pen.line_height();
            }
            if p.fit == Fit::Resize {
                let (rw, rh) = size_of(pen, &rest, false);
                let up = |v: f64| (v / 10.0).ceil() * 10.0;
                (w, h) = (up(tw.max(rw) + 30.0), up(th + rh + 30.0));
                size = Some((w, h));
            }
            let tab = (tw + 2.0 * MARGIN).max(w * 0.4).min(w);
            let top = th + 5.0;
            pen.area(poly(
                &[
                    pt(0.0, 0.0),
                    pt(tab, 0.0),
                    pt(tab, top),
                    pt(w, top),
                    pt(w, h),
                    pt(0.0, h),
                ],
                true,
            ));
            pen.line(pt(0.0, top), pt(tab, top));
            let lh = pen.line_height();
            for (i, l) in title.iter().enumerate() {
                let y = 3.0 + lh * (i as f64 + 1.0) - BASELINE;
                pen.text(l, pt(MARGIN, y), Align::Left);
            }
            let halign = p.halign.unwrap_or(Align::Center);
            Flow {
                area: Rect::new(0.0, top, w, h - top),
                edges: &|_| (0.0, w),
                halign,
                after: halign,
                valign: p.valign.unwrap_or(Align::Center),
                wrap: p.fit == Fit::Wrap,
                inner: false,
            }
            .write(pen, &rest);
        }
        "UMLInterface" => {
            let b = under(40.0, 40.0);
            fit!(b);
            pen.circle(pt(w / 2.0, 20.0), 10.0);
            write_under(&p, pen, 40.0, w, h);
        }
        "UMLActor" => {
            let k = pen.size / 14.0;
            let b = under(80.0 * k, 42.0 * k);
            fit!(b);
            actor(pen, pt(w / 2.0, 0.0), k * 1.4);
            write_under(&p, pen, 80.0 * k, w, h);
        }
        "UMLTimer" => {
            let b = under(49.0, 40.0);
            fit!(b);
            let c = w / 2.0;
            pen.area(poly(
                &[
                    pt(c - 20.0, 0.0),
                    pt(c + 20.0, 0.0),
                    pt(c - 20.0, 40.0),
                    pt(c + 20.0, 40.0),
                ],
                true,
            ));
            write_under(&p, pen, 49.0, w, h);
        }
        "UMLDeployment" => {
            let b = Body {
                room: [0.0, 10.0, 9.0, 0.0],
                ..BODY
            };
            fit!(b);
            let front = w - 9.0;
            let side = if pen.bg == CLEAR {
                [175, 175, 175, 125]
            } else {
                let [r, g, b, a] = pen.bg;
                let d = |c: u8| (u16::from(c) * 7 / 10) as u8;
                [d(r), d(g), d(b), a]
            };
            pen.filled(side, |pen| {
                pen.area(poly(
                    &[
                        pt(0.0, 10.0),
                        pt(10.0, 0.0),
                        pt(w, 0.0),
                        pt(w, h - 9.0),
                        pt(front, h),
                        pt(front, 10.0),
                    ],
                    true,
                ));
            });
            pen.line(pt(front, 10.0), pt(w, 0.0));
            pen.rect(Rect::new(0.0, 10.0, front, h - 10.0));
            write(&p, pen, &b, w, h);
        }
        "UMLHierarchy" => {
            let ty = choice(&p, "type", &["Actor", "Package", "WorkProcess"])?.unwrap_or("Actor");
            pen.rect(Rect::new(0.0, 0.0, w, h));
            hierarchy(pen, &ty.to_ascii_lowercase(), &p.lines);
        }
        _ => {
            return Err(format!(
                "{kind}\nThis kind of element is not known. It is kept in the file."
            ))
        }
    }
    let mut shapes = std::mem::take(&mut pen.shapes);
    if let Some(c) = &p.commands {
        shapes.extend(crate::custom::commands(c, &p, w, h, look)?);
    }
    if let Some(s) = &p.script {
        shapes.extend(crate::custom::script(s, &p, w, h, look)?);
    }
    Ok(Drawn {
        shapes,
        size,
        clip: true,
        error: None,
    })
}

/// The text below a figure, in its middle.
fn under(top: f64, width: f64) -> Body {
    Body {
        room: [0.0, top - MARGIN, 0.0, 0.0],
        min: (width, 0.0),
        ..BODY
    }
}

fn write_under(p: &Props, pen: &mut Pen, top: f64, w: f64, h: f64) {
    let (tw, _) = size_of(pen, &p.lines, false);
    // separators are a little wider than the text
    let half = ((tw + 25.0) / 2.0).min(w / 2.0);
    let halign = p.halign.unwrap_or(Align::Center);
    Flow {
        area: Rect::new(0.0, top, w, h - top),
        edges: &|_| (w / 2.0 - half, w / 2.0 + half),
        halign,
        after: halign,
        valign: Align::Left,
        wrap: p.fit == Fit::Wrap,
        inner: false,
    }
    .write(pen, &p.lines);
}

/// A title in the top left corner: writes it and returns the size of the
/// corner.
fn title_corner(pen: &mut Pen, title: &[String]) -> (f64, f64) {
    let (tw, th) = size_of(pen, title, false);
    let lh = pen.line_height();
    for (i, l) in title.iter().enumerate() {
        let y = MARGIN + lh * (i as f64 + 1.0) - BASELINE;
        pen.text(l, pt(MARGIN, y), Align::Left);
    }
    (tw.max(20.0) + 14.4, th.max(lh) + 7.0)
}

/// A stick figure with the top of its head at `at`; `k` 1 is 50 high.
pub(crate) fn actor(pen: &mut Pen, at: Pt, k: f64) {
    let p = |x: f64, y: f64| at + pt(x * k, y * k);
    pen.circle(p(0.0, 5.0), 5.0 * k);
    pen.line(p(-15.0, 15.0), p(15.0, 15.0));
    pen.line(p(0.0, 10.0), p(0.0, 30.0));
    pen.line(p(0.0, 30.0), p(-10.0, 50.0));
    pen.line(p(0.0, 30.0), p(10.0, 50.0));
}

/// The two joined states that say a state has states of its own.
fn substates(pen: &mut Pen, w: f64, h: f64) {
    let k = pen.size / 14.0;
    let (y, bw, bh) = (h - 13.5 * k, 22.4 * k, 9.0 * k);
    let (a, b) = (w - 68.3 * k, w - 36.9 * k);
    for x in [a, b] {
        pen.area(round_rect(Rect::new(x, y, bw, bh), 3.4 * k));
    }
    pen.line(pt(a + bw, y + bh / 2.0), pt(b, y + bh / 2.0));
}

/// The sign in the top right corner of a component, artifact or use case.
pub(crate) fn corner_symbol(pen: &mut Pen, symbol: &str, w: f64, k: f64) {
    let p = |x: f64, y: f64| pt(w - x * k, y * k);
    match symbol {
        "component" => {
            pen.lines(&[
                p(23.5, 9.5),
                p(23.5, 5.0),
                p(4.5, 5.0),
                p(4.5, 28.8),
                p(23.5, 28.8),
                p(23.5, 24.6),
            ]);
            pen.lines(&[p(23.5, 14.8), p(23.5, 19.0)]);
            for y in [9.2, 19.0] {
                let c = p(29.1, y);
                pen.rect(Rect::new(c.x, c.y, 11.2 * k, 5.6 * k));
            }
        }
        "artifact" => {
            pen.area(poly(
                &[
                    p(25.5, 5.0),
                    p(11.5, 5.0),
                    p(4.5, 12.0),
                    p(4.5, 30.2),
                    p(25.5, 30.2),
                ],
                true,
            ));
            pen.lines(&[p(11.5, 5.0), p(11.5, 12.0), p(4.5, 12.0)]);
        }
        _ => {
            let c = p(39.5, 5.0);
            pen.ellipse(Rect::new(c.x, c.y, 35.0 * k, 14.0 * k));
        }
    }
}

pub(crate) fn special_state(pen: &mut Pen, ty: &str, w: f64, h: f64) {
    let r = Rect::new(0.0, 0.0, w, h);
    let c = r.center();
    let inside = |f: f64| {
        Rect::new(
            c.x - w * f / 2.0,
            c.y - h * f / 2.0,
            w * f,
            h * f,
        )
    };
    let ink = pen.fg;
    match ty {
        "initial" => pen.path(ellipse(inside(0.94)), Some(ink), None),
        "final" => {
            pen.ellipse(inside(0.96));
            let by = w.min(h) * -0.19;
            pen.path(ellipse(r.expand(by)), Some(ink), None);
        }
        "flow_final" => {
            pen.ellipse(inside(0.96));
            let d = pt(w, h) * (0.48 * std::f64::consts::FRAC_1_SQRT_2);
            pen.line(c - d, c + d);
            pen.line(c + pt(d.x, -d.y), c + pt(-d.x, d.y));
        }
        "history_shallow" | "history_deep" => {
            pen.ellipse(inside(0.96));
            let text = if ty.ends_with("deep") { "H*" } else { "H" };
            let bold = Style {
                bold: true,
                ..Style::default()
            };
            let y = c.y + pen.size * 0.35;
            pen.plain(text.into(), pt(c.x, y), Align::Center, bold);
        }
        "termination" => {
            pen.line(pt(0.0, 0.0), pt(w, h));
            pen.line(pt(w, 0.0), pt(0.0, h));
        }
        _ => pen.area(poly(
            &[
                pt(c.x, 1.0),
                pt(w - 1.0, c.y),
                pt(c.x, h - 1.0),
                pt(1.0, c.y),
            ],
            true,
        )),
    }
}

/// Lines indented with tabs, as a tree of actors, packages or work
/// processes.
pub(crate) fn hierarchy(pen: &mut Pen, ty: &str, lines: &[String]) {
    struct Look {
        /// From one line to the next, and to a child.
        row: f64,
        step: f64,
        /// From the corner of a node to where its children join it, and
        /// where a child is joined.
        join: Pt,
        child: Pt,
    }
    let l = match ty {
        "package" => Look {
            row: 32.0,
            step: 42.0,
            join: pt(9.0, 20.0),
            child: pt(0.0, 10.0),
        },
        "workprocess" => Look {
            row: 48.0,
            step: 140.0,
            join: pt(70.0, 40.0),
            child: pt(0.0, 20.0),
        },
        _ => Look {
            row: 60.0,
            step: 50.0,
            join: pt(15.0, 55.0),
            child: pt(-5.0, 25.0),
        },
    };
    let origin = match ty {
        "actor" => pt(5.0, 10.0),
        _ => pt(10.0, 10.0),
    };
    // the nodes above the current line, by depth
    let mut above: Vec<(Pt, bool)> = Vec::new();
    let mut row = 0.0;
    for line in lines {
        let name = line.trim_start_matches('\t');
        if name.trim().is_empty() {
            continue;
        }
        let depth = (line.len() - name.len()).min(above.len());
        above.truncate(depth);
        let at = origin + pt(l.step * depth as f64, l.row * row);
        row += 1.0;
        match ty {
            "package" => {
                pen.area(poly(
                    &[
                        at,
                        at + pt(10.0, 0.0),
                        at + pt(10.0, 5.0),
                        at + pt(30.0, 5.0),
                        at + pt(30.0, 20.0),
                        at + pt(0.0, 20.0),
                    ],
                    true,
                ));
                pen.line(at + pt(0.0, 5.0), at + pt(10.0, 5.0));
                pen.text(name, at + pt(34.0, 15.5), Align::Left);
            }
            "workprocess" => {
                pen.ellipse(Rect::new(at.x, at.y, 140.0, 40.0));
                pen.text(name, at + pt(70.0, 25.5), Align::Center);
            }
            _ => {
                actor(pen, at + pt(15.0, 0.0), 1.0);
                pen.text(name, at + pt(35.0, 29.5), Align::Left);
            }
        }
        if let Some((parent, joined)) = above.last_mut() {
            let j = *parent + l.join;
            let c = at + l.child;
            let foot = if ty == "package" { 10.0 } else { 12.0 };
            pen.lines(&[c, pt(j.x, c.y), pt(j.x, j.y + foot)]);
            if !*joined {
                *joined = true;
                if ty == "package" {
                    let m = j + pt(0.0, 5.0);
                    pen.circle(m, 5.0);
                    pen.line(m - pt(3.0, 0.0), m + pt(3.0, 0.0));
                    pen.line(m - pt(0.0, 3.0), m + pt(0.0, 3.0));
                } else {
                    pen.area(poly(&[j, j + pt(-6.0, 12.0), j + pt(6.0, 12.0)], true));
                }
            }
        }
        above.push((at, false));
    }
}
