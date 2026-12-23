//! draw.io's cells.

use crate::sketch::*;
use crate::Setting;
use base64::Engine;
use nex_diagram::drawio::{deflate, Details, File};
use nex_diagram::excalidraw::sniff;
use nex_diagram::geom::{r, Align, Color, Face, Item, P, R};
use nex_diagram::html;
use nex_diagram::model::Model;
use nex_diagram::style::Style;
use nex_diagram::xml::Node;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

fn align(s: &Style) -> (Align, Align) {
    let one = |k: &str| match s.get(k) {
        Some("left" | "top") => Align::Start,
        Some("right" | "bottom") => Align::End,
        _ => Align::Middle,
    };
    (one("align"), one("verticalAlign"))
}

fn dash(s: &Style) -> Dash {
    if !s.flag("dashed", false) {
        Dash::Solid
    } else if s
        .get("dashPattern")
        .and_then(|d| d.split_whitespace().next()?.parse::<f64>().ok())
        .is_some_and(|d| d < 2.0)
    {
        Dash::Dotted
    } else {
        Dash::Dashed
    }
}

fn head(s: &Style, key: &str, fill: &str, default: &str) -> Head {
    let filled = s.flag(fill, true);
    match s.get(key).unwrap_or(default) {
        "none" | "" => Head::None,
        "classic" | "classicThin" | "block" | "blockThin" | "async" | "doubleBlock" => {
            Head::Triangle(filled)
        }
        "diamond" | "diamondThin" => Head::Diamond(filled),
        "oval" => Head::Circle(filled),
        "circle" | "circlePlus" | "halfCircle" => Head::Circle(false),
        "dash" | "baseDash" => Head::Bar,
        "cross" => Head::Cross,
        "ERone" | "ERmandOne" | "ERzeroToOne" => Head::One,
        "ERmany" | "ERzeroToMany" => Head::Many,
        "ERoneToMany" => Head::OneOrMany,
        _ => Head::Open,
    }
}

/// A class: a stack of rows below a title.
fn is_stack(s: &Style) -> bool {
    s.is("swimlane") && s.get("childLayout") == Some("stackLayout")
}

fn is_frame(s: &Style) -> bool {
    let shape = s.get("shape");
    !is_stack(s)
        && (matches!(shape, Some("swimlane" | "umlFrame"))
            || (s.flag("container", false) && !matches!(shape, Some("table" | "tableRow"))))
}

fn in_table(d: &Details, file: &File) -> bool {
    d.parent
        .and_then(|u| file.details(u))
        .is_some_and(|u| u.style.get("shape") == Some("tableRow"))
}

/// The cells `d` is grouped with, from the innermost group outwards.
fn groups(id: &str, d: &Details, file: &File, parents: &HashSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    if d.vertex && parents.contains(id) && !is_frame(&d.style) && !is_stack(&d.style) {
        out.push(format!("group-{id}"));
    }
    let mut at = d.parent.map(str::to_string);
    for _ in 0..64 {
        let Some(u) = at.take() else { break };
        let Some(c) = file.details(&u) else { break };
        if c.vertex && !is_frame(&c.style) {
            out.push(format!("group-{u}"));
        }
        at = c.parent.map(str::to_string);
    }
    out
}

pub fn read(source: &str, set: &Setting) -> Result<Sketch, String> {
    let mut file = File::parse(source, set.fonts.clone())?;
    file.show_page(set.page);
    let file = file;
    let mut out = Sketch {
        background: file.background().filter(|c| !is_white(*c)),
        ..Sketch::default()
    };
    let others = file.pages().len() - 1;
    out.lose(others, "other page", "other pages");
    // what is inside what
    let mut kids: HashMap<String, Vec<String>> = HashMap::new();
    for sh in file.shapes() {
        if let Some(up) = file
            .details(&sh.id)
            .and_then(|d| d.parent.map(str::to_string))
        {
            kids.entry(up).or_default().push(sh.id.to_string());
        }
    }
    let parents: HashSet<String> = kids.keys().cloned().collect();
    // the rows of a class are read with it
    let mut rows: HashMap<String, String> = HashMap::new();
    for (up, list) in &kids {
        let stack = file
            .details(up)
            .is_some_and(|d| d.vertex && is_stack(&d.style));
        if stack && list.iter().all(|k| !parents.contains(k)) {
            for k in list {
                rows.insert(k.clone(), up.clone());
            }
        }
    }
    for sh in file.shapes() {
        let id = &*sh.id;
        let Some(d) = file.details(id) else { continue };
        if rows.contains_key(id) {
            continue;
        }
        let s = &d.style;
        let mut words = sh.items.iter().filter_map(|i| match i {
            Item::Text(t) => Some(t),
            _ => None,
        });
        let size = s.or("fontSize", 12.0);
        let ink = s.color("fontColor").flatten().unwrap_or(Color::BLACK);
        let opacity = (s.or("opacity", 100.0) / 100.0).clamp(0.0, 1.0);
        let width = s.or("strokeWidth", 1.0);
        let text = d.text.trim_matches('\n').trim_end().to_string();
        let on_edge = d
            .parent
            .and_then(|u| file.details(u))
            .is_some_and(|u| u.edge);
        if d.edge {
            let tied = |id: Option<&str>| {
                let id = id?;
                Some(rows.get(id).map_or(id, |u| u).to_string())
            };
            let curved = s.flag("curved", false) && sh.points.len() > 2;
            let points = if curved {
                // the corners are not on the line; these are
                let hull: Vec<P> = sh.hull.iter().map(|q| *q + sh.at).collect();
                let mut on: Vec<P> = (0..=4)
                    .map(|i| nex_diagram::geom::along(&hull, f64::from(i) / 4.0).0)
                    .collect();
                // that one ends where its heads begin
                (on[0], on[4]) = (sh.points[0], sh.points[sh.points.len() - 1]);
                on
            } else {
                simpler(&sh.points, 0.3)
            };
            let mut l = Line {
                ends: [tied(d.source), tied(d.target)],
                heads: [
                    head(s, "startArrow", "startFill", "none"),
                    head(s, "endArrow", "endFill", "classic"),
                ],
                label: text,
                size: s.or("fontSize", 11.0),
                ink,
                stroke: s.color("strokeColor").flatten().unwrap_or(Color::BLACK),
                width,
                dash: dash(s),
                curved,
                groups: groups(id, &d, &file, &HashSet::new()),
                opacity,
                ..Line::new(id, points)
            };
            // a label of its own in the middle of the line is its label
            if l.label.is_empty() {
                let label = kids.get(id).into_iter().flatten().find_map(|k| {
                    let d = file.details(k).filter(|d| !d.text.trim().is_empty())?;
                    Some((k.clone(), d))
                });
                if let Some((k, d)) = label {
                    l.label = d.text.trim().into();
                    l.size = d.style.or("fontSize", 11.0);
                    rows.insert(k, id.into());
                }
            }
            out.things.push(Thing::Line(l));
            continue;
        }
        if on_edge {
            if !text.is_empty() {
                let (w, h) = text_size(&text, size, Face::Sans, set.fonts);
                let c = words
                    .next()
                    .map_or(sh.rect.center(), |t| t.area.center() + sh.at);
                let b = r(c.x - w / 2.0, c.y - h / 2.0, w, h);
                out.things.push(Thing::Shape(Shape {
                    of_line: d.parent.map(str::to_string),
                    ink,
                    ..Shape::words(id, text, b, size)
                }));
            }
            continue;
        }
        let shape = s.get("shape").unwrap_or("rectangle");
        // what a cell of a table looks like is said by the table
        let cell = in_table(&d, &file);
        let default = |c: Option<Option<Color>>, or: Color| match c {
            Some(c) => c.filter(|c| c.0[3] > 0),
            None => Some(or),
        };
        let mut stroke = default(s.color("strokeColor"), Color::BLACK);
        let fill = default(s.color("fillColor"), Color::WHITE);
        if cell {
            stroke = stroke.or(Some(Color::BLACK));
        }
        let bare = stroke.is_none() && fill.is_none();
        let picture = sh.items.iter().find_map(|i| match i {
            Item::Image { data, .. } => Some(data.clone()),
            _ => None,
        });
        let turned = sh.angle.abs() > 0.01;
        let mut angle = sh.angle;
        let mut rect = sh.rect;
        let as_lines = || {
            Form::Drawing(Drawing {
                strokes: strokes_of(&sh.items, sh.at),
                parts: Vec::new(),
            })
        };
        let form = match shape {
            _ if is_stack(s) => {
                let mut below = vec![String::new()];
                for k in kids.get(id).into_iter().flatten() {
                    let Some(k) = file.details(k) else { continue };
                    if k.style.is("line") || k.style.get("shape") == Some("line") {
                        below.push(String::new());
                    } else if let Some(last) = below.last_mut() {
                        if !last.is_empty() {
                            last.push('\n');
                        }
                        last.push_str(k.text.trim_end());
                    }
                }
                Form::Class(below)
            }
            "tableRow" => continue,
            "group" => continue,
            _ if s.is("group") && bare && text.is_empty() => continue,
            _ if bare && text.is_empty() && picture.is_none() && parents.contains(id) => continue,
            _ if is_frame(s) => Form::Frame,
            _ if cell || shape == "table" => Form::Rect,
            _ if picture.is_some() && matches!(shape, "image" | "label") => {
                Form::Image(picture.unwrap_or_default())
            }
            "text" | "rectangle" | "label" | "partialRectangle" if bare => Form::Text,
            _ if s.is("text") && bare => Form::Text,
            "rectangle" | "label" | "text" => {
                if s.flag("rounded", false) {
                    Form::Rounded
                } else {
                    Form::Rect
                }
            }
            "ellipse" => Form::Ellipse,
            "rhombus" => Form::Diamond,
            "note" | "note2" if !turned => Form::Note,
            "umlActor" if !turned => Form::Actor,
            "cube" if !turned => Form::Cube,
            "folder" if !turned => Form::Package(String::new()),
            _ => {
                rect = rect.turned(angle);
                angle = 0.0;
                as_lines()
            }
        };
        let (mut h, mut v) = align(s);
        let mut sketched = Shape {
            angle,
            stroke,
            fill,
            width,
            dash: dash(s),
            ink,
            size,
            wrap: s.get("whiteSpace") == Some("wrap"),
            link: file.link(id),
            groups: groups(id, &d, &file, &parents),
            opacity,
            ..Shape::new(id, form, rect)
        };
        match &sketched.form {
            Form::Actor => {
                sketched.text = text;
                (h, v) = (Align::Middle, Align::Start);
            }
            _ if text.is_empty() => {}
            // a label beside its shape is words of their own
            _ => {
                let label = words.next_back();
                let (w, tall) = text_size(&text, size, Face::Sans, set.fonts);
                // where it is in the room it has
                let c = label.map_or(rect.center(), |t| {
                    let a = t.area.shift(sh.at);
                    let put = |h: Align, from: f64, room: f64, need: f64| match h {
                        Align::Start => from + need / 2.0,
                        Align::Middle => from + room / 2.0,
                        Align::End => from + room - need / 2.0,
                    };
                    P {
                        x: put(t.h, a.x, a.w, w),
                        y: put(t.v, a.y, a.h, tall),
                    }
                });
                let beside = s
                    .get("verticalLabelPosition")
                    .is_some_and(|v| v != "middle")
                    || s.get("labelPosition").is_some_and(|v| v != "center");
                if beside && !rect.contains(c) {
                    let b = r(c.x - w / 2.0, c.y - tall / 2.0, w, tall);
                    let mut t = Shape::words(format!("{id}-label"), text, b, size);
                    t.ink = ink;
                    let group = format!("group-{id}");
                    if !sketched.groups.contains(&group) {
                        sketched.groups.insert(0, group);
                    }
                    t.groups.clone_from(&sketched.groups);
                    out.things.push(Thing::Shape(t));
                } else {
                    sketched.text = text;
                }
            }
        }
        if sketched.is_frame() && !s.is("swimlane") {
            // a white ground says nothing
            sketched.fill = sketched.fill.filter(|c| !is_white(*c));
        }
        if shape == "umlFrame" {
            (h, v) = (Align::Start, Align::Start);
        }
        (sketched.h, sketched.v) = (h, v);
        out.things.push(Thing::Shape(sketched));
    }
    // a label that became its line's was perhaps met before the line
    out.things
        .retain(|t| !matches!(t, Thing::Shape(s) if rows.contains_key(&s.id)));
    Ok(out)
}

fn neat(v: f64) -> String {
    let v = (v * 100.0).round() / 100.0;
    if v == 0.0 {
        "0".into()
    } else {
        v.to_string()
    }
}

fn side(a: Align, names: [&'static str; 3]) -> &'static str {
    match a {
        Align::Start => names[0],
        Align::Middle => names[1],
        Align::End => names[2],
    }
}

fn color(c: Option<Color>) -> String {
    c.map_or("none".into(), Color::hex)
}

/// What is common to shapes and lines.
fn common(s: &mut String, width: f64, dash: Dash, size: f64, ink: Color, opacity: f64) {
    if (width - 1.0).abs() > 0.01 {
        let _ = write!(s, "strokeWidth={};", neat(width));
    }
    match dash {
        Dash::Solid => {}
        Dash::Dashed => s.push_str("dashed=1;"),
        Dash::Dotted => s.push_str("dashed=1;dashPattern=1 2;"),
    }
    let _ = write!(s, "fontSize={};", neat(size));
    if !is_black(ink) {
        let _ = write!(s, "fontColor={};", ink.hex());
    }
    if opacity < 0.995 {
        let _ = write!(s, "opacity={};", neat(opacity * 100.0));
    }
}

struct Writer {
    cells: Vec<Node>,
    /// Where the things in each cell count from.
    origin: HashMap<String, P>,
}

impl Writer {
    #[allow(clippy::too_many_arguments)]
    fn vertex(
        &mut self,
        id: &str,
        text: &str,
        style: String,
        b: R,
        parent: &str,
        link: Option<&str>,
    ) {
        let o = self.origin.get(parent).copied().unwrap_or_default();
        let geo = Node::new("mxGeometry")
            .with("x", neat(b.x - o.x))
            .with("y", neat(b.y - o.y))
            .with("width", neat(b.w))
            .with("height", neat(b.h))
            .with("as", "geometry");
        let value = html::escape(text);
        let mut cell = Node::new("mxCell");
        if link.is_none() {
            cell = cell.with("id", id).with("value", value.clone());
        }
        cell = cell
            .with("style", style)
            .with("vertex", "1")
            .with("parent", parent);
        cell.kids.push(geo);
        if let Some(l) = link {
            let mut o = Node::new("UserObject")
                .with("label", value)
                .with("link", l)
                .with("id", id);
            o.kids.push(cell);
            cell = o;
        }
        self.cells.push(cell);
    }

    fn shape(&mut self, s: &Shape, parent: &str) {
        let mut st = String::new();
        let mut text = s.text.as_str();
        let mut b = s.rect;
        match &s.form {
            Form::Rect => st.push_str("rounded=0;"),
            Form::Rounded => st.push_str("rounded=1;"),
            Form::Ellipse => st.push_str("ellipse;"),
            Form::Diamond => st.push_str("rhombus;"),
            Form::Text => st.push_str("text;"),
            Form::Note => st.push_str("shape=note;size=12;backgroundOutline=1;"),
            Form::Actor => {
                st.push_str("shape=umlActor;verticalLabelPosition=bottom;outlineConnect=0;")
            }
            Form::Package(title) => {
                let (w, h) = s.tab();
                let _ = write!(
                    st,
                    "shape=folder;tabWidth={};tabHeight={};tabPosition=left;",
                    neat(w),
                    neat(h)
                );
                if text.is_empty() {
                    text = title;
                }
            }
            // (draw.io has the thick sides at the left)
            Form::Cube => st.push_str("shape=cube;size=10;darkOpacity=0.05;darkOpacity2=0.1;"),
            Form::Frame => st
                .push_str("rounded=0;container=1;collapsible=0;pointerEvents=0;recursiveResize=0;"),
            Form::Class(_) => {
                let _ = write!(
                    st,
                    "swimlane;fontStyle=1;childLayout=stackLayout;horizontal=1;startSize={};\
                     horizontalStack=0;resizeParent=1;resizeParentMax=0;resizeLast=0;\
                     collapsible=0;marginBottom=0;",
                    neat(s.rows()[0])
                );
                if let Some(c) = s.fill {
                    let _ = write!(st, "swimlaneFillColor={};", c.hex());
                }
            }
            Form::Image(data) => {
                let _ = write!(
                    st,
                    "shape=image;verticalLabelPosition=bottom;verticalAlign=top;aspect=fixed;\
                     imageAspect=0;image=data:{},{};",
                    sniff(data),
                    base64::engine::general_purpose::STANDARD.encode(&**data)
                );
            }
            Form::Drawing(d) => {
                let all = d.strokes.iter().flat_map(|s| s.points.iter().copied());
                // (a level line has no height, which draw.io cannot scale)
                b = R::around(all).map_or(b, |a| b.union(&a));
                b = r(b.x, b.y, b.w.max(1.0), b.h.max(1.0));
                let _ = write!(st, "shape=stencil({});", deflate(&stencil(d, b)));
                if !d.parts.is_empty() {
                    text = "";
                }
            }
        }
        st.push_str("html=1;");
        if s.wrap && !matches!(s.form, Form::Actor | Form::Image(_)) {
            st.push_str("whiteSpace=wrap;");
        }
        let (h, v) = match s.form {
            Form::Actor | Form::Image(_) => (Align::Middle, Align::Start),
            Form::Class(_) => (Align::Middle, Align::Middle),
            Form::Cube => (s.h, Align::Middle),
            _ => (s.h, s.v),
        };
        let _ = write!(
            st,
            "align={};verticalAlign={};",
            side(h, ["left", "center", "right"]),
            side(v, ["top", "middle", "bottom"])
        );
        if h == Align::Start && s.form != Form::Text {
            st.push_str("spacingLeft=6;");
        }
        let _ = write!(st, "fillColor={};", color(s.fill));
        let _ = write!(st, "strokeColor={};", color(s.stroke));
        if !s.is_upright() {
            let _ = write!(st, "rotation={};", neat(s.angle.to_degrees()));
        }
        common(&mut st, s.width, s.dash, s.size, s.ink, s.opacity);
        self.vertex(&s.id, text, st, b, parent, s.link.as_deref());
        self.origin.insert(s.id.clone(), b.min());
        match &s.form {
            Form::Class(below) => {
                let rows = s.rows();
                let mut y = s.rect.y + rows[0];
                for (i, (t, h)) in below.iter().zip(&rows[1..]).enumerate() {
                    let mut h = *h;
                    if i > 0 {
                        self.vertex(
                            &format!("{}-line-{i}", s.id),
                            "",
                            format!(
                                "line;strokeWidth={};fillColor=none;align=left;verticalAlign=middle;\
                                 rotatable=0;points=[];portConstraint=eastwest;strokeColor={};",
                                neat(s.width),
                                color(s.stroke)
                            ),
                            r(s.rect.x, y, s.rect.w, 4.0),
                            &s.id,
                            None,
                        );
                        y += 4.0;
                        h = (h - 4.0).max(1.0);
                    }
                    let mut st = "text;html=1;strokeColor=none;fillColor=none;align=left;\
                                  verticalAlign=top;spacingLeft=4;spacingRight=4;\
                                  rotatable=0;points=[[0,0.5],[1,0.5]];portConstraint=eastwest;"
                        .to_string();
                    common(&mut st, 1.0, Dash::Solid, s.size, s.ink, s.opacity);
                    let at = r(s.rect.x, y, s.rect.w, h);
                    self.vertex(&format!("{}-row-{i}", s.id), t, st, at, &s.id, None);
                    y += h;
                }
            }
            Form::Package(title) if !title.is_empty() && !s.text.is_empty() => {
                let (w, h) = s.tab();
                let at = r(s.rect.x, s.rect.y, w, h);
                self.words(
                    &format!("{}-title", s.id),
                    title,
                    at,
                    s.size,
                    Align::Start,
                    s.ink,
                    &s.id,
                );
            }
            Form::Drawing(d) => {
                for (i, t) in d.parts.iter().enumerate() {
                    let id = format!("{}-text-{i}", s.id);
                    self.words(&id, &t.text, t.rect, t.size, t.align, t.color, &s.id);
                }
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn words(&mut self, id: &str, text: &str, b: R, size: f64, h: Align, ink: Color, parent: &str) {
        let mut st = format!(
            "text;html=1;align={};verticalAlign=middle;fillColor=none;strokeColor=none;",
            side(h, ["left", "center", "right"])
        );
        common(&mut st, 1.0, Dash::Solid, size, ink, 1.0);
        self.vertex(id, text, st, b, parent, None);
    }

    fn line(&mut self, l: &Line, s: &Sketch, parent: &str) {
        let n = l.points.len();
        let mut st = String::from("html=1;");
        let level = |w: &[P]| (w[0].x - w[1].x).abs() < 0.6 || (w[0].y - w[1].y).abs() < 0.6;
        if l.curved {
            st.push_str("curved=1;");
        } else if n > 2 && !l.pen && l.points.windows(2).all(level) {
            st.push_str("edgeStyle=orthogonalEdgeStyle;");
        }
        st.push_str("rounded=0;");
        for (k, name) in ["start", "end"].into_iter().enumerate() {
            let (kind, fill) = marker(l.heads[k]);
            let _ = write!(st, "{name}Arrow={kind};");
            if kind != "none" {
                let _ = write!(st, "{name}Fill={};", u8::from(fill));
                if matches!(l.heads[k], Head::Diamond(_) | Head::Triangle(false)) {
                    let _ = write!(st, "{name}Size=12;");
                }
            }
        }
        let _ = write!(st, "strokeColor={};", l.stroke.hex());
        common(&mut st, l.width, l.dash, l.size, l.ink, l.opacity);
        let mut cell = Node::new("mxCell")
            .with("id", &*l.id)
            .with("value", html::escape(&l.label));
        for (k, (name, key)) in [("exit", "source"), ("entry", "target")]
            .into_iter()
            .enumerate()
        {
            let Some(shape) = l.ends[k].as_ref().and_then(|id| s.shape(id)) else {
                continue;
            };
            cell.set(key, &*shape.id);
            // where the line from the middle would not come out
            let (at, near) = l.end(k);
            let c = shape.rect.center();
            let aim = if n == 2 {
                l.ends[1 - k]
                    .as_ref()
                    .and_then(|id| s.shape(id))
                    .map_or(near, |o| o.rect.center())
            } else {
                near
            };
            let own = shape.border(aim, c);
            if own.dist(at) > 2.5 && shape.rect.w > 0.0 && shape.rect.h > 0.0 {
                let q = shape.border(near, at).rotate(c, -shape.angle);
                let u = ((q.x - shape.rect.x) / shape.rect.w).clamp(0.0, 1.0);
                let v = ((q.y - shape.rect.y) / shape.rect.h).clamp(0.0, 1.0);
                let _ = write!(
                    st,
                    "{name}X={};{name}Y={};{name}Dx=0;{name}Dy=0;",
                    (u * 1000.0).round() / 1000.0,
                    (v * 1000.0).round() / 1000.0
                );
            }
        }
        cell = cell
            .with("style", st)
            .with("edge", "1")
            .with("parent", parent);
        let o = self.origin.get(parent).copied().unwrap_or_default();
        let point = |q: P| {
            Node::new("mxPoint")
                .with("x", neat(q.x - o.x))
                .with("y", neat(q.y - o.y))
        };
        let mut geo = Node::new("mxGeometry")
            .with("relative", "1")
            .with("as", "geometry");
        geo.kids.push(point(l.points[0]).with("as", "sourcePoint"));
        geo.kids
            .push(point(l.points[n - 1]).with("as", "targetPoint"));
        if n > 2 {
            let mut list = Node::new("Array").with("as", "points");
            list.kids = l.points[1..n - 1].iter().map(|q| point(*q)).collect();
            geo.kids.push(list);
        }
        cell.kids.push(geo);
        self.cells.push(cell);
    }
}

fn marker(h: Head) -> (&'static str, bool) {
    match h {
        Head::None => ("none", false),
        Head::Open => ("open", false),
        Head::Triangle(f) => (if f { "classic" } else { "block" }, f),
        Head::Diamond(f) => ("diamondThin", f),
        Head::Circle(f) => ("oval", f),
        Head::Bar => ("dash", false),
        Head::Cross => ("cross", false),
        Head::One => ("ERone", false),
        Head::Many => ("ERmany", false),
        Head::OneOrMany => ("ERoneToMany", false),
    }
}

fn stencil(d: &Drawing, b: R) -> String {
    let mut x = format!(
        "<shape w=\"{}\" h=\"{}\" aspect=\"variable\" strokewidth=\"inherit\"><connections/><foreground>",
        neat(b.w),
        neat(b.h)
    );
    for s in &d.strokes {
        x.push_str("<save/>");
        if let Some(c) = s.stroke {
            let _ = write!(x, "<strokecolor color=\"{}\"/>", c.hex());
        }
        if let Some(c) = s.fill {
            let _ = write!(x, "<fillcolor color=\"{}\"/>", c.hex());
        }
        if s.dash != Dash::Solid {
            x.push_str("<dashed dashed=\"1\"/>");
        }
        x.push_str("<path>");
        for (i, q) in s.points.iter().enumerate() {
            let _ = write!(
                x,
                "<{} x=\"{}\" y=\"{}\"/>",
                if i == 0 { "move" } else { "line" },
                neat(q.x - b.x),
                neat(q.y - b.y)
            );
        }
        if s.closed {
            x.push_str("<close/>");
        }
        x.push_str("</path>");
        x.push_str(match (s.fill.is_some(), s.stroke.is_some()) {
            (true, true) => "<fillstroke/>",
            (true, false) => "<fill/>",
            _ => "<stroke/>",
        });
        x.push_str("<restore/>");
    }
    x.push_str("</foreground></shape>");
    x
}

pub fn write(s: &mut Sketch, set: &Setting) -> String {
    s.fit_text(Face::Sans, 1.2, 2.0, set.fonts);
    let frames = s.frames();
    let mut w = Writer {
        cells: vec![
            Node::new("mxCell").with("id", "0"),
            Node::new("mxCell").with("id", "1").with("parent", "0"),
        ],
        origin: HashMap::new(),
    };
    let groups_of = |t: &Thing| match t {
        Thing::Shape(s) => s.groups.clone(),
        Thing::Line(l) => l.groups.clone(),
    };
    let id_of = |i: usize| match &s.things[i] {
        Thing::Shape(s) => s.id.clone(),
        Thing::Line(l) => l.id.clone(),
    };
    // the box of each group, and the frame all of it is in
    let mut boxes: HashMap<String, (R, Option<usize>, Vec<String>)> = HashMap::new();
    for (i, t) in s.things.iter().enumerate() {
        let b = match t {
            Thing::Shape(s) => s.bounds(),
            Thing::Line(l) => R::around(l.points.iter().copied()).unwrap_or_default(),
        };
        let groups = groups_of(t);
        for (k, g) in groups.iter().enumerate() {
            boxes
                .entry(g.clone())
                .and_modify(|(all, frame, _)| {
                    *all = all.union(&b);
                    if *frame != frames[i] {
                        *frame = None;
                    }
                })
                .or_insert((b, frames[i], groups[k + 1..].to_vec()));
        }
    }
    // frames first: what is in them comes after them
    let mut order: Vec<usize> = (0..s.things.len()).collect();
    let depth = |i: usize| {
        let (mut n, mut at) = (0, frames[i]);
        while let Some(f) = at {
            n += 1;
            at = frames[f];
        }
        n
    };
    let is_frame = |i: usize| matches!(&s.things[i], Thing::Shape(s) if s.is_frame());
    order.sort_by_key(|i| if is_frame(*i) { (0, depth(*i)) } else { (1, 0) });
    for i in order {
        let groups = groups_of(&s.things[i]);
        let in_frame = |f: usize| groups.iter().all(|g| groups_of(&s.things[f]).contains(g));
        let mut parent = match frames[i] {
            Some(f) if in_frame(f) => id_of(f),
            _ => "1".into(),
        };
        if parent == "1" {
            for g in groups.iter().rev() {
                let Some((b, frame, _)) = boxes.get(g) else {
                    continue;
                };
                let id = format!("g-{g}");
                if !w.origin.contains_key(&id) {
                    if parent == "1" {
                        if let Some(f) = frame {
                            parent = id_of(*f);
                        }
                    }
                    w.vertex(&id, "", "group".into(), *b, &parent, None);
                    w.origin.insert(id.clone(), b.min());
                }
                parent = id;
            }
        }
        match &s.things[i] {
            Thing::Shape(sh) => w.shape(sh, &parent),
            Thing::Line(l) => w.line(l, s, &parent),
        }
    }
    let mut out = String::from(
        "<mxfile host=\"NotepadEX\">\n  <diagram id=\"page-1\" name=\"Page-1\">\n    \
         <mxGraphModel dx=\"800\" dy=\"600\" grid=\"1\" gridSize=\"10\" guides=\"1\" tooltips=\"1\" \
         connect=\"1\" arrows=\"1\" fold=\"1\" page=\"1\" pageScale=\"1\" pageWidth=\"850\" \
         pageHeight=\"1100\" math=\"0\" shadow=\"0\"",
    );
    if let Some(c) = s.background {
        let _ = write!(out, " background=\"{}\"", c.hex());
    }
    out.push_str(">\n      <root>");
    for c in &w.cells {
        out.push_str("\n        ");
        c.write(&mut out, "\n        ");
    }
    out.push_str("\n      </root>\n    </mxGraphModel>\n  </diagram>\n</mxfile>\n");
    out
}
