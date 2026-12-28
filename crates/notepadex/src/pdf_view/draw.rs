//! What is drawn on a page: strokes of a pen, lines, arrows, boxes, circles,
//! text and pictures. They are annotations, as other readers have them too:
//! they lie over the page and can be moved, changed and deleted.

use super::change::{attach, back, note, page, By};
use super::content;
use super::look::{self, Flow, Rgb, Widget};
use super::pages::degrees;
use super::write::{num, nums, reference, text, Update, Val};
use egui::{pos2, vec2, Pos2, Rect};
use hayro::hayro_syntax::object::{Array, Dict, Number, Object, ObjectIdentifier};
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{self, Affine, Point};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape {
    Pen,
    Line,
    Arrow,
    Rectangle,
    Ellipse,
    Text,
    /// A picture, or a stamp of another program. It can only be moved and
    /// made larger or smaller.
    Stamp,
}

impl Shape {
    pub fn name(self) -> &'static str {
        match self {
            Shape::Pen => "Drawing",
            Shape::Line => "Line",
            Shape::Arrow => "Arrow",
            Shape::Rectangle => "Rectangle",
            Shape::Ellipse => "Ellipse",
            Shape::Text => "Text",
            Shape::Stamp => "Picture",
        }
    }

    /// Whether it is given by its points, not by a box.
    pub fn has_points(self) -> bool {
        matches!(self, Shape::Pen | Shape::Line | Shape::Arrow)
    }
}

/// A drawing, in points from the top left corner of its page as shown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Drawing {
    pub shape: Shape,
    /// The strokes of a pen, or the two ends of a line.
    pub strokes: Vec<Vec<Pos2>>,
    /// The box of the others.
    pub rect: Rect,
    /// Of the line, or the text.
    pub colour: Rgb,
    pub fill: Option<Rgb>,
    /// Of the line. 0: a text without a frame.
    pub width: f32,
    /// The size of text.
    pub size: f32,
    pub text: String,
    pub opacity: f32,
}

/// The most points of a drawing.
const MOST: usize = 200_000;

impl Drawing {
    /// Where it is.
    pub fn bounds(&self) -> Rect {
        if !self.shape.has_points() {
            return self.rect;
        }
        let mut r = Rect::NOTHING;
        for p in self.strokes.iter().flatten() {
            r.extend_with(*p);
        }
        r.expand(self.width / 2.0)
    }

    pub fn move_by(&mut self, by: egui::Vec2) {
        self.rect = self.rect.translate(by);
        self.strokes.iter_mut().flatten().for_each(|p| *p += by);
    }

    /// Makes it fill `to`.
    pub fn fit(&mut self, to: Rect) {
        let from = match self.shape.has_points() {
            true => self.bounds().shrink(self.width / 2.0),
            false => self.rect,
        };
        let to = match self.shape.has_points() {
            true => to.shrink(self.width / 2.0),
            false => to,
        };
        let scale = |to: f32, from: f32| if from < 0.01 { 1.0 } else { to / from };
        let k = vec2(
            scale(to.width(), from.width()),
            scale(to.height(), from.height()),
        );
        for p in self.strokes.iter_mut().flatten() {
            *p = to.min + (*p - from.min) * k;
        }
        self.rect = to;
    }

    /// The two lines of an arrow's head.
    pub fn head(from: Pos2, to: Pos2, width: f32) -> [Pos2; 2] {
        let dir = (to - from).normalized();
        let long = (width * 4.0).max(7.0).min((to - from).length().max(1.0));
        let side = vec2(-dir.y, dir.x) * long * 0.5;
        [to - dir * long + side, to - dir * long - side]
    }

    /// As the viewer can rely on it.
    pub fn sound(&self) -> bool {
        let ok = |p: &Pos2| p.x.abs() < 1e6 && p.y.abs() < 1e6;
        let count: usize = self.strokes.iter().map(Vec::len).sum();
        count <= MOST
            && self.strokes.iter().flatten().all(ok)
            && ok(&self.rect.min)
            && ok(&self.rect.max)
            && (0.0..1000.0).contains(&self.width)
            && (0.0..=5000.0).contains(&self.size)
            && (!self.shape.has_points() || count > 0)
            && (!matches!(self.shape, Shape::Line | Shape::Arrow)
                || (self.strokes.len() == 1 && self.strokes[0].len() == 2))
    }
}

/// A picture to put on a page.
#[derive(Clone, Serialize, Deserialize)]
pub struct Picture {
    pub size: [u32; 2],
    pub data: Pixels,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture {:?}", self.size)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub enum Pixels {
    /// A JPEG file with so many colours to a pixel: 1 or 3.
    Jpeg(u8, Vec<u8>),
    /// Four bytes for each pixel, not multiplied by the opacity.
    Rgba(Vec<u8>),
}

/// How a JPEG file can be put into a PDF as it is: its size and colours.
/// None: it has to be read.
pub fn jpeg(b: &[u8]) -> Option<([u32; 2], u8)> {
    if !b.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut i = 2;
    loop {
        while *b.get(i)? == 0xFF && *b.get(i + 1)? == 0xFF {
            i += 1;
        }
        let (mark, kind) = (*b.get(i)?, *b.get(i + 1)?);
        let length = usize::from(u16::from_be_bytes([*b.get(i + 2)?, *b.get(i + 3)?]));
        let part = b.get(i + 4..i + 2 + length)?;
        match (mark, kind) {
            // it may say that it is to be turned
            (0xFF, 0xE1) if part.starts_with(b"Exif") && turned(part) => return None,
            // (other colours than usual)
            (0xFF, 0xEE) if part.starts_with(b"Adobe") && part.get(11) != Some(&1) => return None,
            (0xFF, 0xC0..=0xC2) => {
                let side =
                    |i: usize| Some(u32::from(u16::from_be_bytes([part[i], *part.get(i + 1)?])));
                let count = *part.get(5)?;
                let ok = part[0] == 8 && matches!(count, 1 | 3);
                let size = [side(3)?, side(1)?];
                return (ok && size.iter().all(|s| *s > 0)).then_some((size, count));
            }
            (0xFF, 0xC3..=0xCF) if kind != 0xC4 && kind != 0xC8 && kind != 0xCC => return None,
            (0xFF, 0xDA) => return None,
            (0xFF, _) => i += 2 + length,
            _ => return None,
        }
    }
}

/// Whether Exif data says that a picture is shown turned or mirrored.
fn turned(exif: &[u8]) -> bool {
    let read = || -> Option<bool> {
        let t = exif.get(6..)?;
        let little = t.starts_with(b"II");
        let two = |i: usize| {
            let v = [*t.get(i)?, *t.get(i + 1)?];
            Some(usize::from(match little {
                true => u16::from_le_bytes(v),
                false => u16::from_be_bytes(v),
            }))
        };
        let four = |i: usize| {
            let (a, b) = (two(i)?, two(i + 2)?);
            Some(if little { b << 16 | a } else { a << 16 | b })
        };
        let at = four(4)?;
        for n in 0..two(at)? {
            let entry = at + 2 + n * 12;
            if two(entry)? == 0x112 {
                return Some(two(entry + 8)? != 1);
            }
        }
        Some(false)
    };
    read().unwrap_or(false)
}

// ----- writing ------------------------------------------------------------------

fn points(t: Affine, line: &[Pos2]) -> Vec<Point> {
    line.iter().map(|p| back(t, *p)).collect()
}

fn path(out: &mut String, p: Point, op: &str) {
    let _ = writeln!(out, "{} {} {op}", num(p.x), num(p.y));
}

/// A line through `p`, without corners.
fn smooth(out: &mut String, p: &[Point]) {
    let Some(first) = p.first() else {
        return;
    };
    path(out, *first, "m");
    match p {
        // a dot
        [one] => path(out, *one, "l"),
        [_, to] => path(out, *to, "l"),
        _ => {
            // (Catmull-Rom, as Bézier curves)
            for i in 0..p.len() - 1 {
                let before = p[i.saturating_sub(1)];
                let after = p[(i + 2).min(p.len() - 1)];
                let a = p[i] + (p[i + 1] - before) / 6.0;
                let b = p[i + 1] - (after - p[i]) / 6.0;
                for q in [a, b] {
                    let _ = write!(out, "{} {} ", num(q.x), num(q.y));
                }
                path(out, p[i + 1], "c");
            }
        }
    }
}

fn ellipse(out: &mut String, r: kurbo::Rect) {
    const K: f64 = 0.552_284_75;
    let (c, w, h) = (r.center(), r.width() / 2.0, r.height() / 2.0);
    path(out, Point::new(c.x + w, c.y), "m");
    for (a, b, to) in [
        ((1.0, K), (K, 1.0), (0.0, 1.0)),
        ((-K, 1.0), (-1.0, K), (-1.0, 0.0)),
        ((-1.0, -K), (-K, -1.0), (0.0, -1.0)),
        ((K, -1.0), (1.0, -K), (1.0, 0.0)),
    ] {
        let p = |(x, y): (f64, f64)| Point::new(c.x + x * w, c.y + y * h);
        for q in [p(a), p(b)] {
            let _ = write!(out, "{} {} ", num(q.x), num(q.y));
        }
        path(out, p(to), "c");
    }
    out.push_str("h ");
}

/// The keys of the annotation, and what draws it.
fn describe(
    u: &mut Update<'_>,
    index: usize,
    d: &Drawing,
) -> Result<Vec<(&'static str, Val)>, String> {
    let page = page(u.pdf, index)?;
    let t = content::geometry(page);
    let turn = degrees(page);
    let area = d.bounds();
    let corner = |r: Rect| kurbo::Rect::from_points(back(t, r.min), back(t, r.max));
    let width = f64::from(d.width);
    let mut content = String::new();
    let mut keys: Vec<(&'static str, Val)> = Vec::new();
    let opacity = f64::from(d.opacity.clamp(0.05, 1.0));
    let mut resources = Val::Dict(Vec::new());
    if opacity < 1.0 {
        let state = Val::dict([
            ("ca", Val::raw(num(opacity))),
            ("CA", Val::raw(num(opacity))),
        ]);
        resources.set("ExtGState", Val::dict([("G", state)]));
        content.push_str("/G gs\n");
    }
    content.push_str(&look::colour(d.colour, "RG"));
    if let Some(c) = d.fill {
        content.push_str(&look::colour(c, "rg"));
    }
    let _ = writeln!(content, "{} w 1 J 1 j", num(width));
    let paint = match (d.fill.is_some(), d.width > 0.0) {
        (true, true) => "B\n",
        (true, false) => "f\n",
        (false, true) => "S\n",
        (false, false) => "n\n",
    };
    // the head of an arrow is wider than its line
    let mut rect = corner(area);
    match d.shape {
        Shape::Pen => {
            let mut list = Vec::new();
            for s in &d.strokes {
                let p = points(t, s);
                smooth(&mut content, &p);
                content.push_str("S\n");
                list.push(nums(&p.iter().flat_map(|p| [p.x, p.y]).collect::<Vec<_>>()));
            }
            keys.push(("Subtype", Val::raw("/Ink")));
            keys.push(("InkList", Val::Array(list)));
            // (a curve can go a little beyond its points)
            rect = rect.inflate(1.0, 1.0);
        }
        Shape::Line | Shape::Arrow => {
            let [from, to] = d.strokes[0][..] else {
                return Err("a line has two ends".into());
            };
            let (a, b) = (back(t, from), back(t, to));
            path(&mut content, a, "m");
            path(&mut content, b, "l S");
            keys.push(("Subtype", Val::raw("/Line")));
            keys.push(("L", nums(&[a.x, a.y, b.x, b.y])));
            if d.shape == Shape::Arrow {
                let [l, r] = Drawing::head(from, to, d.width);
                path(&mut content, back(t, l), "m");
                path(&mut content, b, "l");
                path(&mut content, back(t, r), "l S");
                keys.push(("LE", Val::raw("[/None /OpenArrow]")));
                rect = rect.union(corner(Rect::from_two_pos(l, r).expand(d.width)));
            } else {
                keys.push(("LE", Val::raw("[/None /None]")));
            }
        }
        Shape::Rectangle | Shape::Ellipse => {
            let r = rect.inset(-width / 2.0);
            if d.shape == Shape::Rectangle {
                let _ = writeln!(
                    content,
                    "0 j {} {} {} {} re",
                    num(r.x0),
                    num(r.y0),
                    num(r.width()),
                    num(r.height())
                );
                keys.push(("Subtype", Val::raw("/Square")));
            } else {
                ellipse(&mut content, r);
                keys.push(("Subtype", Val::raw("/Circle")));
            }
            content.push_str(paint);
        }
        Shape::Text => {
            let widget = Widget {
                width: rect.width(),
                height: rect.height(),
                fill: d.fill,
                border: (d.width > 0.0).then_some(d.colour),
                border_width: width,
                underlined: false,
                size: f64::from(d.size),
                colour: look::colour(d.colour, "rg"),
                courier: false,
                align: 0,
                rotation: turn,
            };
            let (drawn, fonts) = widget.text(&d.text, Flow::Lines);
            let state = match opacity < 1.0 {
                true => "/G gs\n",
                false => "",
            };
            if let Some(f) = fonts.get("Font") {
                resources.set("Font", f.clone());
            }
            let form = widget.dict(std::mem::replace(&mut resources, Val::Dict(Vec::new())));
            let id = u.add_stream(form, format!("{state}{drawn}"));
            let c = d.colour.map(num).join(" ");
            keys.extend([
                ("Subtype", Val::raw("/FreeText")),
                (
                    "DA",
                    text(&format!("/Helv {} Tf {c} rg", num(d.size.into()))),
                ),
                ("Contents", text(&d.text)),
                ("Q", Val::raw("0")),
                ("AP", Val::dict([("N", reference(id))])),
            ]);
            if turn != 0 {
                keys.push(("Rotate", Val::raw(turn.to_string())));
            }
        }
        Shape::Stamp => {}
    }
    if !matches!(d.shape, Shape::Text | Shape::Stamp) {
        let id = u.add_stream(look::form(rect, None, resources), content);
        keys.push(("AP", Val::dict([("N", reference(id))])));
    }
    keys.push(("Rect", nums(&[rect.x0, rect.y0, rect.x1, rect.y1])));
    if d.shape != Shape::Stamp {
        let fill = d.fill.map(|c| nums(&c));
        // (the C of a text is what is behind it)
        if d.shape == Shape::Text {
            keys.push(("C", fill.unwrap_or(Val::Array(Vec::new()))));
        } else {
            keys.push(("C", nums(&d.colour)));
            if let Some(fill) = fill {
                keys.push(("IC", fill));
            }
        }
        let style = Val::dict([("W", Val::raw(num(width))), ("S", Val::raw("/S"))]);
        keys.push(("BS", style));
        keys.push(("CA", Val::raw(num(opacity))));
    }
    Ok(keys)
}

/// Draws `d` on page `index`.
pub fn add(pdf: &Pdf, index: usize, d: &Drawing, by: &By) -> Result<String, String> {
    if !d.sound() || d.shape == Shape::Stamp {
        return Err("it cannot be drawn".into());
    }
    let mut u = Update::new(pdf)?;
    let keys = describe(&mut u, index, d)?;
    let mut val = note("Ink", kurbo::Rect::ZERO, d.colour, "", by);
    for (key, v) in keys {
        val.set(key, v);
    }
    let id = u.add(val);
    attach(&mut u, index, id)?;
    Ok(u.finish())
}

/// Changes the drawing `id` of page `index` to `d`.
pub fn change(
    pdf: &Pdf,
    index: usize,
    id: ObjectIdentifier,
    d: &Drawing,
    by: &By,
) -> Result<String, String> {
    if !d.sound() {
        return Err("it cannot be drawn".into());
    }
    let mut u = Update::new(pdf)?;
    let keys = describe(&mut u, index, d)?;
    let val = u.object(id)?;
    // what would say otherwise: formatted text, dashes, clouds, callouts
    for key in ["RC", "DS", "IC", "BE", "RD", "CL", "Border", "Vertices"] {
        if d.shape != Shape::Stamp {
            val.remove(key);
        }
    }
    for (key, v) in keys {
        val.set(key, v);
    }
    val.set("M", text(&by.date));
    Ok(u.finish())
}

/// Puts a picture on page `index`.
pub fn picture(pdf: &Pdf, index: usize, at: Rect, p: &Picture, by: &By) -> Result<String, String> {
    let mut u = Update::new(pdf)?;
    let page = page(pdf, index)?;
    let t = content::geometry(page);
    let turn = degrees(page);
    let [w, h] = p.size;
    let mut dict = Val::dict([
        ("Type", Val::raw("/XObject")),
        ("Subtype", Val::raw("/Image")),
        ("Width", Val::raw(w.to_string())),
        ("Height", Val::raw(h.to_string())),
        ("BitsPerComponent", Val::raw("8")),
    ]);
    let image = match &p.data {
        Pixels::Jpeg(colours, bytes) => {
            let space = if *colours == 1 {
                "/DeviceGray"
            } else {
                "/DeviceRGB"
            };
            dict.set("ColorSpace", Val::raw(space));
            dict.set("Filter", Val::raw("/DCTDecode"));
            let id = u.reserve();
            u.fill(id, dict, Some(bytes));
            id
        }
        Pixels::Rgba(pixels) => {
            if pixels.len() as u64 != u64::from(w) * u64::from(h) * 4 {
                return Err("the picture is damaged".into());
            }
            let (pixels, _) = pixels.as_chunks::<4>();
            if pixels.iter().any(|p| p[3] != 255) {
                let mut mask = dict.clone();
                mask.set("ColorSpace", Val::raw("/DeviceGray"));
                let alpha: Vec<u8> = pixels.iter().map(|p| p[3]).collect();
                let id = u.add_bytes(mask, &alpha);
                dict.set("SMask", reference(id));
            }
            dict.set("ColorSpace", Val::raw("/DeviceRGB"));
            let rgb: Vec<u8> = pixels.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
            u.add_bytes(dict, &rgb)
        }
    };
    let resources = Val::dict([("XObject", Val::dict([("P", reference(image))]))]);
    let (wide, high) = (f64::from(at.width()), f64::from(at.height()));
    let area = kurbo::Rect::new(0.0, 0.0, wide, high);
    let form = look::form(area, look::turned(turn), resources);
    let form = u.add_stream(
        form,
        format!("q {} 0 0 {} 0 0 cm /P Do Q\n", num(wide), num(high)),
    );
    let rect = kurbo::Rect::from_points(back(t, at.min), back(t, at.max));
    let mut val = note("Stamp", rect, [0.0; 3], "", by);
    val.remove("C");
    val.set("AP", Val::dict([("N", reference(form))]));
    let id = u.add(val);
    attach(&mut u, index, id)?;
    Ok(u.finish())
}

// ----- reading ------------------------------------------------------------------

/// The size and the colour of text, from "/Helv 12 Tf 0 0 1 rg".
fn text_look(d: &Dict<'_>) -> (f32, Rgb) {
    let da = content::text_of(d, "DA").unwrap_or_default();
    let words: Vec<&str> = da.split_whitespace().collect();
    let before = |op: &str, n: usize| -> Option<Vec<f64>> {
        let at = words.iter().rposition(|w| *w == op)?;
        words[at.checked_sub(n)?..at]
            .iter()
            .map(|w| w.parse().ok())
            .collect()
    };
    let size = before("Tf", 1).map_or(12.0, |s| s[0] as f32);
    let colour = before("rg", 3)
        .or_else(|| before("g", 1))
        .or_else(|| before("k", 4))
        .and_then(|c| content::colour_of(&c));
    let size = if size > 0.0 { size } else { 12.0 };
    (size, colour.unwrap_or([0.0; 3]))
}

/// The annotation `d`, which calls itself `kind`, as a drawing.
pub fn read(d: &Dict<'_>, kind: &str, t: Affine, rect: Rect) -> Option<Drawing> {
    let show = |p: &[f64]| {
        let p = t * Point::new(p[0], p[1]);
        pos2(p.x as f32, p.y as f32)
    };
    let mut strokes = Vec::new();
    let shape = match kind {
        "Ink" => {
            for s in d.get::<Array<'_>>("InkList")?.iter::<Array<'_>>() {
                let n: Vec<f64> = s.iter::<Number>().map(|n| n.as_f64()).collect();
                let line: Vec<Pos2> = n.chunks_exact(2).map(show).collect();
                if !line.is_empty() {
                    strokes.push(line);
                }
            }
            Shape::Pen
        }
        "Line" => {
            let ends = content::numbers(d, "L");
            if ends.len() != 4 {
                return None;
            }
            strokes.push(vec![show(&ends[..2]), show(&ends[2..])]);
            let heads: Vec<String> = d
                .get::<Array<'_>>("LE")
                .iter()
                .flat_map(|a| a.iter::<Object<'_>>())
                .filter_map(|o| Some(String::from_utf8_lossy(o.into_name()?.as_ref()).into_owned()))
                .collect();
            let arrow = |i: usize| heads.get(i).is_some_and(|h| h.contains("Arrow"));
            if arrow(0) && !arrow(1) {
                strokes[0].reverse();
            }
            match arrow(0) || arrow(1) {
                true => Shape::Arrow,
                false => Shape::Line,
            }
        }
        "Square" => Shape::Rectangle,
        "Circle" => Shape::Ellipse,
        "FreeText" => Shape::Text,
        "Stamp" => Shape::Stamp,
        _ => return None,
    };
    let border = content::numbers(d, "Border");
    let width = d
        .get::<Dict<'_>>("BS")
        .and_then(|b| b.get::<f64>("W"))
        .or(border.get(2).copied())
        .unwrap_or(1.0) as f32;
    let own = content::colour_of(&content::numbers(d, "C"));
    let (size, written) = match shape {
        Shape::Text => text_look(d),
        _ => (12.0, own.unwrap_or([0.0; 3])),
    };
    let fill = match shape {
        Shape::Text => own,
        _ => content::colour_of(&content::numbers(d, "IC")),
    };
    let drawing = Drawing {
        shape,
        strokes,
        rect,
        colour: written,
        fill,
        width,
        size,
        text: match shape {
            Shape::Text => content::text_of(d, "Contents")
                .unwrap_or_default()
                .replace("\r\n", "\n")
                .replace('\r', "\n"),
            _ => String::new(),
        },
        opacity: d.get::<f64>("CA").unwrap_or(1.0) as f32,
    };
    drawing.sound().then_some(drawing)
}

/// How many lines `text` takes in a box so wide, whose frame has a line of
/// that width.
pub fn rows(text: &str, size: f32, wide: f32, frame: f32) -> usize {
    let pad = f64::from(frame * 2.0).max(2.0);
    let size = f64::from(size.max(1.0));
    let room = (f64::from(wide) - 2.0 * pad).max(1.0) / size;
    look::wrap(&mut look::Type::new(false), text, room)
        .len()
        .max(1)
}
