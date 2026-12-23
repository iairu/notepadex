//! Diagrams as pictures: SVG and Encapsulated PostScript. The other
//! formats are made from the SVG.

use crate::draw::*;
use crate::elements::Drawn;
use crate::file::{escape, Diagram, Element};
use std::fmt::Write as _;

/// The space around an exported diagram.
pub const BORDER: f64 = 10.0;

/// One element's shapes, in the diagram's points.
pub struct Layer {
    pub shapes: Vec<Shape>,
    /// What is drawn outside is cut off.
    pub clip: Option<Rect>,
}

/// Everything of `d`, from the bottom up.
pub fn layers(d: &Diagram, look: &Look) -> Vec<Layer> {
    let look = &Look {
        size: d.font_size(),
        ..*look
    };
    d.order()
        .into_iter()
        .map(|i| {
            let e = &d.elements[i];
            let drawn = crate::elements::draw(e, look);
            let by = pt(e.rect.x, e.rect.y);
            // (its border is on the edge)
            let clip = drawn.clip.then(|| area_of(e, &drawn).expand(1.0));
            Layer {
                shapes: drawn
                    .shapes
                    .into_iter()
                    .map(|s| crate::legacy::moved(s, by))
                    .collect(),
                clip,
            }
        })
        .collect()
}

/// The box of `e`: some follow from their text.
fn area_of(e: &Element, drawn: &Drawn) -> Rect {
    match drawn.size {
        Some((w, h)) => Rect::new(e.rect.x, e.rect.y, w, h),
        None => e.rect,
    }
}

/// The box an export of `d` shows.
pub fn area(d: &Diagram) -> Rect {
    let mut r = d.bounds().unwrap_or(Rect::new(0.0, 0.0, 10.0, 10.0));
    for l in layers(d, &Look::PRINT) {
        if l.clip.is_none() {
            if let Some(b) = bounds(&l.shapes, &Helvetica) {
                r = r.union(&b);
            }
        }
    }
    let r = r.expand(BORDER);
    let (x, y) = (r.x.floor(), r.y.floor());
    Rect::new(x, y, (r.right() - x).ceil(), (r.bottom() - y).ceil())
}

fn n(v: f64) -> String {
    let v = (v * 100.0).round() / 100.0;
    format!("{}", if v == 0.0 { 0.0 } else { v })
}

fn paint(out: &mut String, what: &str, c: Option<Rgba>) {
    match c {
        Some([r, g, b, a]) => {
            let _ = write!(out, " {what}=\"#{r:02x}{g:02x}{b:02x}\"");
            if a < 255 {
                let _ = write!(out, " {what}-opacity=\"{}\"", n(f64::from(a) / 255.0));
            }
        }
        None => {
            let _ = write!(out, " {what}=\"none\"");
        }
    }
}

/// `d` as an SVG picture, on a white ground unless `clear`.
pub fn svg(d: &Diagram, clear: bool) -> String {
    let view = area(d);
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" \
         viewBox=\"{x} {y} {w} {h}\" font-family=\"Helvetica, Arial, 'Liberation Sans', \
         sans-serif\">\n",
        x = n(view.x),
        y = n(view.y),
        w = n(view.w),
        h = n(view.h)
    );
    if !clear {
        let _ = writeln!(
            out,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#ffffff\"/>",
            n(view.x),
            n(view.y),
            n(view.w),
            n(view.h)
        );
    }
    for (i, l) in layers(d, &Look::PRINT).iter().enumerate() {
        match l.clip {
            Some(c) => {
                let _ = writeln!(
                    out,
                    "<clipPath id=\"c{i}\"><rect x=\"{}\" y=\"{}\" width=\"{}\" \
                     height=\"{}\"/></clipPath>\n<g clip-path=\"url(#c{i})\">",
                    n(c.x),
                    n(c.y),
                    n(c.w),
                    n(c.h)
                );
            }
            None => out.push_str("<g>\n"),
        }
        for s in &l.shapes {
            svg_shape(&mut out, s);
        }
        out.push_str("</g>\n");
    }
    out.push_str("</svg>\n");
    out
}

fn svg_shape(out: &mut String, s: &Shape) {
    match s {
        Shape::Path { segs, fill, stroke } => {
            out.push_str("<path d=\"");
            for s in segs {
                let _ = match s {
                    Seg::Move(p) => write!(out, "M{} {}", n(p.x), n(p.y)),
                    Seg::Line(p) => write!(out, "L{} {}", n(p.x), n(p.y)),
                    Seg::Cubic(a, b, c) => write!(
                        out,
                        "C{} {} {} {} {} {}",
                        n(a.x),
                        n(a.y),
                        n(b.x),
                        n(b.y),
                        n(c.x),
                        n(c.y)
                    ),
                    Seg::Close => write!(out, "Z"),
                };
            }
            out.push('"');
            paint(out, "fill", *fill);
            if let Some(s) = stroke {
                paint(out, "stroke", Some(s.color));
                if s.width != 1.0 {
                    let _ = write!(out, " stroke-width=\"{}\"", n(s.width));
                }
                if let Some([a, b]) = s.dash.pattern() {
                    let _ = write!(out, " stroke-dasharray=\"{a} {b}\"");
                }
            }
            out.push_str("/>\n");
        }
        Shape::Text(t) => {
            let _ = write!(
                out,
                "<text x=\"{}\" y=\"{}\" font-size=\"{}\"",
                n(t.at.x),
                n(t.at.y),
                n(t.size)
            );
            match t.align {
                Align::Left => {}
                Align::Center => out.push_str(" text-anchor=\"middle\""),
                Align::Right => out.push_str(" text-anchor=\"end\""),
            }
            if t.style.bold {
                out.push_str(" font-weight=\"bold\"");
            }
            if t.style.italic {
                out.push_str(" font-style=\"italic\"");
            }
            if t.style.underline {
                out.push_str(" text-decoration=\"underline\"");
            }
            if t.text.starts_with(' ') || t.text.contains("  ") {
                out.push_str(" xml:space=\"preserve\"");
            }
            paint(out, "fill", Some(t.color));
            let _ = writeln!(out, ">{}</text>", escape(&t.text));
        }
    }
}

/// `d` as Encapsulated PostScript.
pub fn eps(d: &Diagram) -> String {
    let view = area(d);
    let (w, h) = (view.w.ceil(), view.h.ceil());
    let mut out = format!(
        "%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 {w} {h}\n%%Creator: NotepadEX\n\
         %%LanguageLevel: 2\n%%EndComments\n\
         /latin {{ findfont dup length dict begin {{ 1 index /FID ne {{ def }} {{ pop pop }} \
         ifelse }} forall /Encoding ISOLatin1Encoding def currentdict end definefont pop }} \
         bind def\n"
    );
    for f in ["", "-Bold", "-Oblique", "-BoldOblique"] {
        let _ = writeln!(out, "/L{f} /Helvetica{f} latin");
    }
    let _ = writeln!(
        out,
        "gsave\n0 {h} translate 1 -1 scale {} {} translate",
        n(-view.x),
        n(-view.y)
    );
    for l in layers(d, &Look::PRINT) {
        out.push_str("gsave\n");
        if let Some(c) = l.clip {
            let _ = writeln!(out, "{} {} {} {} rectclip", n(c.x), n(c.y), n(c.w), n(c.h));
        }
        for s in &l.shapes {
            eps_shape(&mut out, s);
        }
        out.push_str("grestore\n");
    }
    out.push_str("grestore\nshowpage\n%%EOF\n");
    out
}

/// PostScript has no opacity: the colour it gives on white.
fn eps_color(out: &mut String, c: Rgba) {
    let a = f64::from(c[3]) / 255.0;
    let v = |c: u8| n((f64::from(c) * a + 255.0 * (1.0 - a)) / 255.0);
    let _ = writeln!(out, "{} {} {} setrgbcolor", v(c[0]), v(c[1]), v(c[2]));
}

fn eps_shape(out: &mut String, s: &Shape) {
    match s {
        Shape::Path { segs, fill, stroke } => {
            out.push_str("newpath\n");
            for s in segs {
                let _ = match s {
                    Seg::Move(p) => writeln!(out, "{} {} moveto", n(p.x), n(p.y)),
                    Seg::Line(p) => writeln!(out, "{} {} lineto", n(p.x), n(p.y)),
                    Seg::Cubic(a, b, c) => writeln!(
                        out,
                        "{} {} {} {} {} {} curveto",
                        n(a.x),
                        n(a.y),
                        n(b.x),
                        n(b.y),
                        n(c.x),
                        n(c.y)
                    ),
                    Seg::Close => writeln!(out, "closepath"),
                };
            }
            if let Some(c) = fill {
                out.push_str("gsave ");
                eps_color(out, *c);
                out.push_str("fill grestore\n");
            }
            if let Some(s) = stroke {
                eps_color(out, s.color);
                let dash = match s.dash.pattern() {
                    Some([a, b]) => format!("[{a} {b}]"),
                    None => "[]".into(),
                };
                let _ = writeln!(out, "{} setlinewidth {dash} 0 setdash stroke", n(s.width));
            }
        }
        Shape::Text(t) => {
            let font = match (t.style.bold, t.style.italic) {
                (true, true) => "-BoldOblique",
                (true, false) => "-Bold",
                (false, true) => "-Oblique",
                _ => "",
            };
            let w = Helvetica.width(&t.text, t.size, t.style.bold);
            let r = text_rect(t, &Helvetica);
            let mut s = String::new();
            for c in t.text.chars() {
                match c {
                    '(' | ')' | '\\' => {
                        s.push('\\');
                        s.push(c);
                    }
                    ' '..='~' => s.push(c),
                    '\u{a0}'..='\u{ff}' => {
                        let _ = write!(s, "\\{:03o}", c as u32);
                    }
                    _ => s.push('?'),
                }
            }
            eps_color(out, t.color);
            let _ = writeln!(
                out,
                "gsave {} {} translate 1 -1 scale /L{font} {} selectfont 0 0 moveto ({s}) show",
                n(r.x),
                n(t.at.y),
                n(t.size)
            );
            if t.style.underline {
                let _ = writeln!(
                    out,
                    "[] 0 setdash 0.7 setlinewidth 0 -1.5 moveto {} -1.5 lineto stroke",
                    n(w)
                );
            }
            out.push_str("grestore\n");
        }
    }
}
