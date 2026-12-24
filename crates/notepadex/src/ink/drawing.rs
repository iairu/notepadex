//! A handwritten drawing: its strokes, and the SVG picture it is kept as.
//!
//! The picture shows in every program that shows SVG. Each stroke is a path
//! that also says what the pen did (`data-ink`), so that the drawing can be
//! gone on with.

use base64::Engine;
use egui::{pos2, vec2, Pos2, Vec2};
use nex_diagram::freehand;
use nex_diagram::geom::{p, P};
use std::fmt::Write;

/// The colour of the text: dark on light, and the other way around.
pub const TEXT: &str = "#1a1a1a";
/// [`TEXT`] on a dark page.
pub const TEXT_DARK: &str = "#ececec";

/// The start of the picture, by which it is known.
const MARK: &str = "data-ink-size=\"";

/// The narrowest a drawing is made, and the tallest it grows: at twice the
/// size it still fits a texture.
pub const MIN_WIDTH: f32 = 240.0;
pub const MAX_HEIGHT: f32 = 2000.0;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Pen {
    #[default]
    Ink,
    /// Wide and see-through.
    Marker,
}

/// A point of a stroke, and how hard the pen was pressed (0 to 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub at: Pos2,
    pub force: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    pub pen: Pen,
    /// `#rrggbb`; [`TEXT`] goes with the page.
    pub color: String,
    pub width: f32,
    pub points: Vec<Point>,
}

/// How much of the marker's colour covers what is under it.
pub const MARKER: f32 = 0.4;

impl Stroke {
    /// The outline of the stroke.
    pub fn outline(&self, complete: bool) -> Vec<Pos2> {
        let points: Vec<P> = self
            .points
            .iter()
            .map(|q| p(f64::from(q.at.x), f64::from(q.at.y)))
            .collect();
        let forces: Vec<f64> = match self.pen {
            Pen::Marker => vec![0.5; points.len()],
            // only a pen says how hard it is pressed
            Pen::Ink if self.points.iter().all(|q| q.force.is_some()) => self
                .points
                .iter()
                .map(|q| f64::from(q.force.unwrap_or(0.5)))
                .collect(),
            Pen::Ink => Vec::new(),
        };
        freehand::outline(&points, &forces, f64::from(self.width), complete)
            .into_iter()
            .map(|q| pos2(q.x as f32, q.y as f32))
            .collect()
    }

    /// Whether the eraser, moved from `a` to `b`, touches it.
    pub fn touched(&self, a: Pos2, b: Pos2, radius: f32) -> bool {
        let reach = radius + self.width / 2.0;
        let near = |q: Pos2, a: Pos2, b: Pos2| {
            let along = b - a;
            let t = (q - a).dot(along) / along.length_sq().max(1e-6);
            q.distance(a + along * t.clamp(0.0, 1.0)) <= reach
        };
        let one = |q: &Point| near(q.at, a, b);
        // the ways cross: the ends of each are on both sides of the other
        let side = |q: Pos2, a: Pos2, b: Pos2| (b - a).rot90().dot(q - a);
        let cross = |c: Pos2, d: Pos2| {
            side(a, c, d) * side(b, c, d) < 0.0 && side(c, a, b) * side(d, a, b) < 0.0
        };
        // (points can be far apart: the way between them counts too)
        self.points.iter().any(one)
            || self
                .points
                .windows(2)
                .map(|w| (w[0].at, w[1].at))
                .any(|(c, d)| near(a, c, d) || near(b, c, d) || cross(c, d))
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Drawing {
    pub size: Vec2,
    pub strokes: Vec<Stroke>,
}

impl Drawing {
    /// The lowest point that is drawn.
    pub fn bottom(&self) -> f32 {
        let all = self.strokes.iter();
        all.flat_map(|s| s.points.iter().map(move |q| q.at.y + s.width))
            .fold(0.0, f32::max)
    }

    /// The drawing without the empty room below it.
    pub fn trimmed(&self) -> Drawing {
        let mut d = self.clone();
        d.size.y = (self.bottom() + 12.0).ceil().clamp(40.0, MAX_HEIGHT);
        d
    }

    pub fn to_svg(&self) -> String {
        let (w, h) = (self.size.x.round(), self.size.y.round());
        let mut out = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" \
             viewBox=\"0 0 {w} {h}\" {MARK}{w} {h}\">\n\
             <title>Handwriting</title>\n\
             <style>@media (prefers-color-scheme: dark) {{ .text {{ fill: {TEXT_DARK} }} }}</style>\n"
        );
        for s in &self.strokes {
            let class = if s.color == TEXT {
                " class=\"text\""
            } else {
                ""
            };
            let faint = match s.pen {
                Pen::Ink => String::new(),
                Pen::Marker => format!(" fill-opacity=\"{MARKER}\""),
            };
            let pen = match s.pen {
                Pen::Ink => "pen",
                Pen::Marker => "marker",
            };
            let _ = write!(
                out,
                "<path{class} fill=\"{}\"{faint} d=\"{}\" data-ink=\"{pen} {}",
                s.color,
                path(&s.outline(true)),
                short(s.width)
            );
            for q in &s.points {
                let _ = write!(out, " {},{}", short(q.at.x), short(q.at.y));
                if let Some(f) = q.force {
                    let _ = write!(out, ",{}", (f * 100.0).round() / 100.0);
                }
            }
            out.push_str("\"/>\n");
        }
        out + "</svg>\n"
    }

    /// The drawing in a picture that [`Drawing::to_svg`] made.
    pub fn from_svg(svg: &str) -> Option<Drawing> {
        let xml = roxmltree::Document::parse(svg).ok()?;
        let root = xml.root_element();
        let (w, h) = root.attribute("data-ink-size")?.split_once(' ')?;
        let mut d = Drawing {
            size: vec2(w.parse().ok()?, h.parse().ok()?),
            strokes: Vec::new(),
        };
        for node in root.descendants() {
            let Some(ink) = node.attribute("data-ink") else {
                continue;
            };
            let mut words = ink.split_ascii_whitespace();
            let pen = match words.next()? {
                "marker" => Pen::Marker,
                _ => Pen::Ink,
            };
            let width = words.next()?.parse().ok()?;
            let points: Vec<Point> = words.filter_map(point).collect();
            if points.is_empty() {
                continue;
            }
            d.strokes.push(Stroke {
                pen,
                color: node.attribute("fill").unwrap_or(TEXT).to_string(),
                width,
                points,
            });
        }
        (d.size.is_finite() && d.size.x >= 1.0 && d.size.y >= 1.0).then_some(d)
    }

    /// The picture as an address that holds it.
    pub fn to_data_url(&self) -> String {
        let svg = self.to_svg();
        let data = base64::engine::general_purpose::STANDARD.encode(svg);
        format!("data:image/svg+xml;base64,{data}")
    }
}

fn point(word: &str) -> Option<Point> {
    let mut n = word.split(',').map(|n| n.parse::<f32>().ok());
    let at = pos2(n.next()??, n.next()??);
    let force = n.next().flatten();
    at.is_finite().then_some(Point { at, force })
}

/// A number with one digit after the point at most.
fn short(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

/// The outline as a path, its corners rounded off.
fn path(outline: &[Pos2]) -> String {
    let Some(first) = outline.first() else {
        return String::new();
    };
    let mut out = format!("M{} {}Q", short(first.x), short(first.y));
    let n = outline.len();
    for (i, a) in outline.iter().enumerate() {
        let b = outline[(i + 1) % n];
        let mid = *a + (b - *a) / 2.0;
        let _ = write!(
            out,
            "{}{} {} {} {}",
            if i == 0 { "" } else { " " },
            short(a.x),
            short(a.y),
            short(mid.x),
            short(mid.y)
        );
    }
    out + "Z"
}

/// Whether a picture is a drawing that can be gone on with.
pub fn is_drawing(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(300)];
    head.windows(MARK.len()).any(|w| w == MARK.as_bytes())
}

/// The picture for a dark page: programs that show it follow the page by
/// themselves, NotepadEX does it here.
pub fn for_dark(svg: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(svg);
    text.replace(
        &format!("fill=\"{TEXT}\""),
        &format!("fill=\"{TEXT_DARK}\""),
    )
    .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wave(pen: Pen, force: Option<f32>) -> Stroke {
        Stroke {
            pen,
            color: if pen == Pen::Ink { TEXT } else { "#ffd43b" }.into(),
            width: 3.0,
            points: (0..40)
                .map(|i| Point {
                    at: pos2(20.0 + i as f32 * 4.0, 50.0 + (i as f32 * 0.4).sin() * 20.0),
                    force,
                })
                .collect(),
        }
    }

    fn drawing() -> Drawing {
        let mut below = wave(Pen::Marker, None);
        for p in &mut below.points {
            p.at.y += 90.0;
        }
        Drawing {
            size: vec2(600.0, 200.0),
            strokes: vec![wave(Pen::Ink, Some(0.62)), below],
        }
    }

    #[test]
    fn a_picture_holds_the_drawing() {
        let d = drawing();
        let svg = d.to_svg();
        assert!(is_drawing(svg.as_bytes()));
        assert!(!is_drawing(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"));
        let back = Drawing::from_svg(&svg).unwrap();
        assert_eq!(back.size, d.size);
        assert_eq!(back.strokes.len(), 2);
        assert_eq!(back.strokes[1].pen, Pen::Marker);
        assert_eq!(back.strokes[0].points[7].force, Some(0.62));
        // written again it is the same, however often
        assert_eq!(Drawing::from_svg(&back.to_svg()), Some(back));
        assert_eq!(Drawing::from_svg("<svg/>"), None);
        assert_eq!(Drawing::from_svg("no"), None);
    }

    #[test]
    fn the_picture_can_be_drawn_on_light_and_dark() {
        let svg = drawing().to_svg();
        let shade = |svg: &[u8]| {
            let tree = crate::md_images::parse_svg(svg).unwrap();
            let image = crate::md_images::rasterize_svg(&tree, 1.0).unwrap();
            assert_eq!(image.resolution(), [600, 200]);
            // what covers the paper most
            let solid = image.pixels().iter().filter(|c| c.a() > 250);
            let all: Vec<u32> = solid.map(|c| u32::from(c.r())).collect();
            assert!(all.len() > 200, "{}", all.len());
            all.iter().sum::<u32>() / all.len() as u32
        };
        assert!(shade(svg.as_bytes()) < 100);
        assert!(shade(&for_dark(svg.as_bytes())) > 200);
    }

    #[test]
    fn the_eraser_touches_what_it_moves_over() {
        let s = wave(Pen::Ink, None);
        assert!(s.touched(pos2(60.0, 0.0), pos2(60.0, 100.0), 4.0));
        assert!(!s.touched(pos2(60.0, 120.0), pos2(90.0, 130.0), 4.0));
        // between two points that are far apart
        let line = Stroke {
            points: vec![
                Point {
                    at: pos2(0.0, 0.0),
                    force: None,
                },
                Point {
                    at: pos2(100.0, 0.0),
                    force: None,
                },
            ],
            ..s
        };
        assert!(line.touched(pos2(50.0, 2.0), pos2(50.0, 2.0), 3.0));
        // a quick move across it
        assert!(line.touched(pos2(40.0, -90.0), pos2(60.0, 80.0), 3.0));
        assert!(!line.touched(pos2(140.0, -90.0), pos2(160.0, 80.0), 3.0));
    }

    #[test]
    fn empty_room_goes() {
        let d = drawing().trimmed();
        assert!(d.size.y < 190.0 && d.size.y > 160.0, "{}", d.size.y);
        assert_eq!(Drawing::default().trimmed().size.y, 40.0);
    }
}
