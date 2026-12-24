//! A chart as shapes: drawn in the panel, or written as SVG.

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, FontId, Mesh, Painter, Pos2, Rect, Shape, Stroke,
};
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq)]
pub enum Round {
    None,
    Top,
    Bottom,
    Left,
    Right,
}

pub enum Mark {
    Bar(Rect, Color32, Round),
    Line(Vec<Pos2>, f32, Color32),
    /// The points of its upper and its lower edge, one above the other.
    Area(Vec<(Pos2, f32)>, Color32),
    Dot(Pos2, f32, Color32),
    /// A slice of a circle: its middle, the inner and outer radius, and
    /// from where to where, clockwise from the top.
    Slice(Pos2, (f32, f32), (f32, f32), Color32),
    Text(Pos2, Align2, String, f32, Color32),
}

pub struct Scene {
    pub size: egui::Vec2,
    pub ground: Color32,
    pub marks: Vec<Mark>,
}

const RADIUS: f32 = 4.0;
/// The space between slices, in points.
const GAP: f32 = 2.0;

/// The point at `angle` of a circle.
fn on_circle(c: Pos2, r: f32, angle: f32) -> Pos2 {
    c + vec2(angle.sin(), -angle.cos()) * r
}

fn corners(rect: Rect, round: Round) -> [f32; 4] {
    let r = RADIUS
        .min(rect.width() / 2.0)
        .min(rect.height() / 2.0)
        .max(0.0);
    // nw, ne, se, sw
    match round {
        Round::None => [0.0; 4],
        Round::Top => [r, r, 0.0, 0.0],
        Round::Right => [0.0, r, r, 0.0],
        Round::Bottom => [0.0, 0.0, r, r],
        Round::Left => [r, 0.0, 0.0, r],
    }
}

/// The edges of a slice, a little apart from its neighbours.
fn slice_points(c: Pos2, (r0, r1): (f32, f32), (a, b): (f32, f32)) -> Vec<(Pos2, Pos2)> {
    let whole = b - a > std::f32::consts::TAU - 0.001;
    let steps = (((b - a) * r1 / 3.0).ceil() as usize).clamp(1, 240);
    let edge = |r: f32, k: usize| {
        let apart = if whole || r < 1.0 { 0.0 } else { GAP / 2.0 / r };
        let (from, to) = (a + apart, b - apart);
        let middle = (a + b) / 2.0;
        let (from, to) = (from.min(middle), to.max(middle));
        on_circle(c, r, from + (to - from) * k as f32 / steps as f32)
    };
    (0..=steps).map(|k| (edge(r0, k), edge(r1, k))).collect()
}

impl Scene {
    pub fn text(
        &mut self,
        at: Pos2,
        align: Align2,
        text: impl Into<String>,
        size: f32,
        c: Color32,
    ) {
        self.marks.push(Mark::Text(at, align, text.into(), size, c));
    }

    pub fn line(&mut self, a: Pos2, b: Pos2, width: f32, c: Color32) {
        self.marks.push(Mark::Line(vec![a, b], width, c));
    }

    pub fn paint(&self, p: &Painter, at: Pos2) {
        let by = at.to_vec2();
        p.rect_filled(Rect::from_min_size(at, self.size), 0.0, self.ground);
        for m in &self.marks {
            match m {
                Mark::Bar(r, c, round) => {
                    let [nw, ne, se, sw] = corners(*r, *round).map(|r| r as u8);
                    p.rect_filled(r.translate(by), CornerRadius { nw, ne, sw, se }, *c);
                }
                Mark::Line(points, w, c) => {
                    let points = points.iter().map(|p| *p + by).collect();
                    p.add(Shape::line(points, Stroke::new(*w, *c)));
                }
                Mark::Area(points, c) => {
                    let mut mesh = Mesh::default();
                    for (i, (top, bottom)) in points.iter().enumerate() {
                        mesh.colored_vertex(*top + by, *c);
                        mesh.colored_vertex(pos2(top.x, *bottom) + by, *c);
                        if i > 0 {
                            let n = 2 * i as u32;
                            mesh.add_triangle(n - 2, n - 1, n);
                            mesh.add_triangle(n - 1, n, n + 1);
                        }
                    }
                    p.add(Shape::mesh(mesh));
                }
                Mark::Dot(at, r, c) => {
                    p.circle_filled(*at + by, *r, *c);
                }
                Mark::Slice(at, radii, angles, c) => {
                    for w in slice_points(*at, *radii, *angles).windows(2) {
                        let quad = vec![w[0].0 + by, w[0].1 + by, w[1].1 + by, w[1].0 + by];
                        // (a hairline of its own colour closes the seams)
                        p.add(Shape::convex_polygon(quad, *c, Stroke::new(0.5, *c)));
                    }
                }
                Mark::Text(at, align, text, size, c) => {
                    p.text(*at + by, *align, text, FontId::proportional(*size), *c);
                }
            }
        }
    }

    pub fn svg(&self) -> String {
        let colour = |c: Color32| {
            let [r, g, b, a] = c.to_srgba_unmultiplied();
            let hex = format!("#{r:02x}{g:02x}{b:02x}");
            match a {
                255 => format!("fill=\"{hex}\""),
                a => format!(
                    "fill=\"{hex}\" fill-opacity=\"{:.3}\"",
                    f32::from(a) / 255.0
                ),
            }
        };
        let (w, h) = (self.size.x, self.size.y);
        let mut s = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.0}\" height=\"{h:.0}\" viewBox=\"0 0 {w:.0} {h:.0}\" font-family=\"Segoe UI, Helvetica, Arial, sans-serif\">\n<rect width=\"100%\" height=\"100%\" {}/>\n",
            colour(self.ground)
        );
        let path = |points: &mut dyn Iterator<Item = Pos2>| {
            let mut d = String::new();
            for (i, p) in points.enumerate() {
                let _ = write!(d, "{}{:.2} {:.2}", if i == 0 { "M" } else { "L" }, p.x, p.y);
            }
            d
        };
        for m in &self.marks {
            let _ = match m {
                Mark::Bar(r, c, round) => {
                    let [nw, ne, se, sw] = corners(*r, *round);
                    let (x0, y0, x1, y1) = (r.left(), r.top(), r.right(), r.bottom());
                    writeln!(
                        s,
                        "<path d=\"M{:.2} {y0:.2}H{:.2}A{ne:.2} {ne:.2} 0 0 1 {x1:.2} {:.2}V{:.2}A{se:.2} {se:.2} 0 0 1 {:.2} {y1:.2}H{:.2}A{sw:.2} {sw:.2} 0 0 1 {x0:.2} {:.2}V{:.2}A{nw:.2} {nw:.2} 0 0 1 {:.2} {y0:.2}Z\" {}/>",
                        x0 + nw,
                        x1 - ne,
                        y0 + ne,
                        y1 - se,
                        x1 - se,
                        x0 + sw,
                        y1 - sw,
                        y0 + nw,
                        x0 + nw,
                        colour(*c)
                    )
                }
                Mark::Line(points, w, c) => writeln!(
                    s,
                    "<path d=\"{}\" fill=\"none\" stroke-width=\"{w}\" stroke-linejoin=\"round\" stroke-linecap=\"round\" {}/>",
                    path(&mut points.iter().copied()),
                    colour(*c).replace("fill", "stroke")
                ),
                Mark::Area(points, c) => {
                    let top = points.iter().map(|p| p.0);
                    let bottom = points.iter().rev().map(|p| pos2(p.0.x, p.1));
                    writeln!(
                        s,
                        "<path d=\"{}Z\" {}/>",
                        path(&mut top.chain(bottom)),
                        colour(*c)
                    )
                }
                Mark::Dot(at, r, c) => writeln!(
                    s,
                    "<circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"{r}\" {}/>",
                    at.x,
                    at.y,
                    colour(*c)
                ),
                Mark::Slice(at, radii, angles, c) => {
                    let edges = slice_points(*at, *radii, *angles);
                    let outer = edges.iter().map(|e| e.1);
                    let inner = edges.iter().rev().map(|e| e.0);
                    writeln!(
                        s,
                        "<path d=\"{}Z\" {}/>",
                        path(&mut outer.chain(inner)),
                        colour(*c)
                    )
                }
                Mark::Text(at, align, text, size, c) => {
                    let anchor = match align.x() {
                        egui::Align::Min => "start",
                        egui::Align::Center => "middle",
                        egui::Align::Max => "end",
                    };
                    // from the baseline
                    let y = at.y
                        + size
                            * match align.y() {
                                egui::Align::Min => 0.95,
                                egui::Align::Center => 0.35,
                                egui::Align::Max => -0.25,
                            };
                    writeln!(
                        s,
                        "<text x=\"{:.2}\" y=\"{y:.2}\" font-size=\"{size}\" text-anchor=\"{anchor}\" {}>{}</text>",
                        at.x,
                        colour(*c),
                        escape(text)
                    )
                }
            };
        }
        s.push_str("</svg>\n");
        s
    }
}

fn escape(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
