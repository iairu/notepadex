//! A diagram as an SVG picture.

use crate::excalidraw::sniff;
use crate::geom::*;
use crate::model::{bounds, Shape};
use crate::text::{layout, Measure};
use base64::Engine;
use std::fmt::Write;

pub struct Look<'a> {
    /// Behind the shapes; none for a transparent picture.
    pub background: Option<Color>,
    pub margin: f64,
    /// The colours of a dark canvas.
    pub dark: bool,
    /// The names of the fonts by [`Face`]: hand, sans, serif, mono.
    pub fonts: [&'a str; 4],
    /// Put into a `<style>`: the fonts themselves, say.
    pub css: &'a str,
}

impl Default for Look<'_> {
    fn default() -> Self {
        Look {
            background: Some(Color::WHITE),
            margin: 10.0,
            dark: false,
            fonts: [
                "Excalifont, cursive",
                "Helvetica, Arial, sans-serif",
                "Georgia, serif",
                "Cascadia Code, Consolas, monospace",
            ],
            css: "",
        }
    }
}

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // not allowed in XML at all
            c if (c as u32) < 32 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

fn n(v: f64) -> f64 {
    let v = (v * 100.0).round() / 100.0;
    if v == 0.0 {
        0.0
    } else {
        v
    }
}

/// The picture and its size, or none when there is nothing to draw.
pub fn write<'a>(
    shapes: impl Iterator<Item = &'a Shape> + Clone,
    fonts: &dyn Measure,
    look: &Look,
) -> Option<(String, f64, f64)> {
    let b = bounds(shapes.clone())?.grow(look.margin);
    let (w, h) = (b.w.max(1.0), b.h.max(1.0));
    let mut out = String::new();
    let mut defs = String::new();
    let tone = |c: Color| if look.dark { c.dark() } else { c };
    let mut count = 0;
    for s in shapes {
        let mut body = String::new();
        for item in s.items.iter() {
            item_svg(item, fonts, look, &tone, &mut body, &mut defs, &mut count);
        }
        if body.is_empty() {
            continue;
        }
        if let Some(c) = s.clip {
            count += 1;
            let _ = write!(
                defs,
                "<clipPath id=\"c{count}\"><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/></clipPath>",
                n(c.x), n(c.y), n(c.w), n(c.h)
            );
            let _ = write!(out, "<g clip-path=\"url(#c{count})\">");
        }
        let _ = writeln!(
            out,
            "<g transform=\"translate({} {})\">{body}</g>",
            n(s.at.x),
            n(s.at.y)
        );
        if s.clip.is_some() {
            out.push_str("</g>\n");
        }
    }
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"{}\" height=\"{}\" viewBox=\"{} {} {} {}\">\n",
        n(w), n(h), n(b.x), n(b.y), n(w), n(h)
    );
    if !look.css.is_empty() {
        let _ = writeln!(svg, "<style>{}</style>", look.css);
    }
    if !defs.is_empty() {
        let _ = writeln!(svg, "<defs>{defs}</defs>");
    }
    if let Some(c) = look.background {
        let _ = writeln!(
            svg,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"{}/>",
            n(b.x),
            n(b.y),
            n(w),
            n(h),
            paint("fill", tone(c))
        );
    }
    svg.push_str(&out);
    svg.push_str("</svg>\n");
    Some((svg, w, h))
}

fn paint(what: &str, c: Color) -> String {
    let mut s = format!(" {what}=\"{}\"", c.hex());
    if c.0[3] < 255 {
        let _ = write!(s, " {what}-opacity=\"{}\"", n(c.opacity()));
    }
    s
}

fn item_svg(
    item: &Item,
    fonts: &dyn Measure,
    look: &Look,
    tone: &dyn Fn(Color) -> Color,
    out: &mut String,
    defs: &mut String,
    count: &mut usize,
) {
    match item {
        Item::Path { path, fill, line } => {
            let fill = match fill {
                None => " fill=\"none\"".to_string(),
                Some(Fill { color, to: None }) => paint("fill", tone(*color)),
                Some(Fill {
                    color,
                    to: Some((end, a, b)),
                }) => {
                    *count += 1;
                    let _ = write!(
                        defs,
                        "<linearGradient id=\"g{count}\" gradientUnits=\"userSpaceOnUse\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"><stop offset=\"0\"{}/><stop offset=\"1\"{}/></linearGradient>",
                        n(a.x), n(a.y), n(b.x), n(b.y),
                        paint("stop", tone(*color)).replace("stop=", "stop-color="),
                        paint("stop", tone(*end)).replace("stop=", "stop-color="),
                    );
                    format!(" fill=\"url(#g{count})\"")
                }
            };
            let line = match line {
                None => String::new(),
                Some(l) => {
                    let mut s = paint("stroke", tone(l.color));
                    let _ = write!(
                        s,
                        " stroke-width=\"{}\" stroke-linecap=\"{}\" stroke-linejoin=\"{}\"",
                        n(l.width),
                        if l.round { "round" } else { "butt" },
                        if l.round { "round" } else { "miter" },
                    );
                    if !l.dash.is_empty() {
                        let v: Vec<String> = l.dash.iter().map(|d| n(*d).to_string()).collect();
                        let _ = write!(s, " stroke-dasharray=\"{}\"", v.join(" "));
                    }
                    s
                }
            };
            let _ = write!(out, "<path d=\"{}\"{fill}{line}/>", path.svg());
        }
        Item::Hatch {
            lines,
            color,
            width,
            ..
        } => {
            let _ = write!(
                out,
                "<path d=\"{}\" fill=\"none\"{} stroke-width=\"{}\" stroke-linecap=\"round\"/>",
                lines.svg(),
                paint("stroke", tone(*color)),
                n(*width)
            );
        }
        Item::Text(t) => {
            let laid = layout(t, fonts);
            if laid.runs.is_empty() {
                return;
            }
            let turned = t.angle != 0.0;
            if turned {
                let _ = write!(
                    out,
                    "<g transform=\"rotate({} {} {})\">",
                    n(t.angle.to_degrees()),
                    n(t.pivot.x),
                    n(t.pivot.y)
                );
            }
            let clip = t.clip && !t.area.grow(0.5).holds(&laid.area);
            if clip {
                *count += 1;
                let _ = write!(
                    defs,
                    "<clipPath id=\"c{count}\"><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/></clipPath>",
                    n(t.area.x), n(t.area.y), n(t.area.w), n(t.area.h)
                );
                let _ = write!(out, "<g clip-path=\"url(#c{count})\">");
            }
            let block = |x: f64, y: f64, w: f64, h: f64, c: Color, out: &mut String| {
                let _ = write!(
                    out,
                    "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"{}/>",
                    n(x),
                    n(y),
                    n(w),
                    n(h),
                    paint("fill", tone(c))
                );
            };
            if let Some(c) = t.background {
                let a = laid.area;
                block(a.x, a.y, a.w, a.h, c, out);
            }
            for (a, w) in &laid.rules {
                block(a.x, a.y - 0.5, *w, 1.0, t.color, out);
            }
            for run in &laid.runs {
                if let Some(c) = run.background {
                    block(run.at.x, run.line.0, run.width, run.line.1, c, out);
                }
                let face = match run.face {
                    Face::Hand => 0,
                    Face::Sans => 1,
                    Face::Serif => 2,
                    Face::Mono => 3,
                };
                let _ = write!(
                    out,
                    "<text x=\"{}\" y=\"{}\" font-family=\"{}\" font-size=\"{}\"{}",
                    n(run.at.x),
                    n(run.at.y),
                    escape(look.fonts[face]),
                    n(run.size),
                    paint("fill", tone(run.color)),
                );
                if run.bold {
                    out.push_str(" font-weight=\"bold\"");
                }
                if run.italic {
                    out.push_str(" font-style=\"italic\"");
                }
                let _ = write!(out, " xml:space=\"preserve\">{}</text>", escape(&run.text));
                for (a, b, w) in run.marks() {
                    block(a.x, a.y - w / 2.0, b.x - a.x, w, run.color, out);
                }
            }
            if clip {
                out.push_str("</g>");
            }
            if turned {
                out.push_str("</g>");
            }
        }
        Item::Image {
            area,
            angle,
            flip,
            opacity,
            crop,
            data,
            keep_aspect,
        } => {
            let c = area.center();
            let mut turn = String::new();
            if *angle != 0.0 {
                let _ = write!(
                    turn,
                    "rotate({} {} {}) ",
                    n(angle.to_degrees()),
                    n(c.x),
                    n(c.y)
                );
            }
            if flip.0 || flip.1 {
                let (x, y) = (if flip.0 { -1 } else { 1 }, if flip.1 { -1 } else { 1 });
                let _ = write!(
                    turn,
                    "translate({} {}) scale({x} {y}) translate({} {})",
                    n(c.x),
                    n(c.y),
                    n(-c.x),
                    n(-c.y)
                );
            }
            let whole = *crop == r(0.0, 0.0, 1.0, 1.0);
            let _ = write!(out, "<g transform=\"{turn}\" opacity=\"{}\">", n(*opacity));
            let mut b = *area;
            if !whole && crop.w > 1e-6 && crop.h > 1e-6 {
                *count += 1;
                let _ = write!(
                    defs,
                    "<clipPath id=\"c{count}\"><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/></clipPath>",
                    n(area.x), n(area.y), n(area.w), n(area.h)
                );
                let _ = write!(out, "<g clip-path=\"url(#c{count})\">");
                b = r(
                    area.x - crop.x * area.w / crop.w,
                    area.y - crop.y * area.h / crop.h,
                    area.w / crop.w,
                    area.h / crop.h,
                );
            }
            let _ = write!(
                out,
                "<image x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"{} xlink:href=\"data:{};base64,{}\"/>",
                n(b.x), n(b.y), n(b.w), n(b.h),
                if *keep_aspect { "" } else { " preserveAspectRatio=\"none\"" },
                sniff(data),
                base64::engine::general_purpose::STANDARD.encode(&**data)
            );
            if !whole && crop.w > 1e-6 && crop.h > 1e-6 {
                out.push_str("</g>");
            }
            out.push_str("</g>");
        }
    }
}
