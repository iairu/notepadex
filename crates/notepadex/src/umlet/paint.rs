//! Draws a diagram's shapes on the screen.

use egui::{pos2, vec2, Color32, FontFamily, FontId, Mesh, Painter, Pos2, Shape as EShape};
use nex_umlet::draw::{Seg, Stroke, Text};
use nex_umlet::export::Layer;
use nex_umlet::{Align, Measure as _, Pt, Rgba, Shape};
use std::sync::Arc;

/// Arial, Helvetica or Liberation Sans: the widths the elements are laid
/// out with, and the fonts the exports use.
const FAMILY: &str = "nex-diagram";
const BOLD_FAMILY: &str = "nex-diagram-bold";

/// The two faces of that font.
pub type Faces = [Arc<egui::FontData>; 2];

pub mod fonts {
    use super::Faces;
    #[cfg(not(target_arch = "wasm32"))]
    static FOUND: std::sync::Mutex<Option<Faces>> = std::sync::Mutex::new(None);

    /// Looks the font up among the installed ones, once.
    pub fn look_up(ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            static ONCE: std::sync::Once = std::sync::Once::new();
            let ctx = ctx.clone();
            ONCE.call_once(|| {
                std::thread::spawn(move || {
                    let mut system = crate::print_pdf::system::System::new();
                    for name in ["Arial", "Helvetica", "Liberation Sans", "Arimo"] {
                        let mut face = |bold| {
                            let f = system.family(name, bold, false)?;
                            let mut data = egui::FontData::from_owned((*f.data).as_ref().to_vec());
                            data.index = f.index;
                            Some(std::sync::Arc::new(data))
                        };
                        if let (Some(regular), Some(bold)) = (face(false), face(true)) {
                            *FOUND.lock().unwrap() = Some([regular, bold]);
                            ctx.request_repaint();
                            return;
                        }
                    }
                });
            });
        }
        #[cfg(target_arch = "wasm32")]
        let _ = ctx;
    }

    /// The font, when it was just found.
    pub fn take() -> Option<Faces> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            FOUND.lock().unwrap().take()
        }
        #[cfg(target_arch = "wasm32")]
        {
            None
        }
    }
}

/// Adds the diagrams' font to egui's.
pub fn add_to(defs: &mut egui::FontDefinitions, faces: &Faces) {
    let rest = defs
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for (family, face) in [FAMILY, BOLD_FAMILY].into_iter().zip(faces) {
        defs.font_data.insert(family.into(), face.clone());
        let list = std::iter::once(family.to_string())
            .chain(rest.iter().cloned())
            .collect();
        defs.families.insert(FontFamily::Name(family.into()), list);
    }
}

/// Where a diagram is on the screen.
#[derive(Clone, Copy)]
pub struct At {
    /// The diagram's origin.
    pub origin: Pos2,
    /// Screen points per diagram point.
    pub zoom: f32,
}

impl At {
    pub fn pos(&self, p: Pt) -> Pos2 {
        self.origin + vec2(p.x as f32, p.y as f32) * self.zoom
    }

    pub fn rect(&self, r: &nex_umlet::Rect) -> egui::Rect {
        egui::Rect::from_min_size(
            self.pos(nex_umlet::pt(r.x, r.y)),
            vec2(r.w as f32, r.h as f32) * self.zoom,
        )
    }

    pub fn back(&self, p: Pos2) -> Pt {
        let v = (p - self.origin) / self.zoom;
        nex_umlet::pt(f64::from(v.x), f64::from(v.y))
    }
}

fn color(c: Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

/// Draws `layers`, from the bottom up.
pub fn draw(p: &Painter, mut at: At, layers: &[Layer]) {
    // thin lines on the grid fill one row of pixels, not half of two
    let ppp = p.ctx().pixels_per_point();
    at.origin = ((at.origin * ppp).floor() + vec2(0.5, 0.5)) / ppp;
    let named = p.ctx().fonts(|f| {
        f.definitions()
            .families
            .contains_key(&FontFamily::Name(BOLD_FAMILY.into()))
    });
    for l in layers {
        let clipped;
        let p = match &l.clip {
            Some(r) => {
                clipped = p.with_clip_rect(at.rect(r).intersect(p.clip_rect()));
                &clipped
            }
            None => p,
        };
        for s in &l.shapes {
            match s {
                Shape::Path { segs, fill, stroke } => path(p, at, segs, *fill, *stroke),
                Shape::Text(t) => text(p, at, t, named),
            }
        }
    }
}

fn path(p: &Painter, at: At, segs: &[Seg], fill: Option<Rgba>, stroke: Option<Stroke>) {
    let lines = flatten(at, segs);
    if let Some(c) = fill.filter(|c| c[3] > 0) {
        for (points, _) in &lines {
            area(p, points, color(c));
        }
    }
    let Some(s) = stroke.filter(|s| s.color[3] > 0 && s.width > 0.0) else {
        return;
    };
    let width = (s.width as f32 * at.zoom).max(0.75);
    let stroke = egui::Stroke::new(width, color(s.color));
    for (mut points, closed) in lines {
        if points.len() < 2 {
            continue;
        }
        match s.dash.pattern() {
            Some([on, off]) => {
                if closed {
                    points.push(points[0]);
                }
                let on = (on as f32 * at.zoom).max(1.0);
                let off = (off as f32 * at.zoom).max(1.5);
                p.extend(EShape::dashed_line(&points, stroke, on, off));
            }
            None if closed => {
                p.add(EShape::closed_line(points, stroke));
            }
            None => {
                p.add(EShape::line(points, stroke));
            }
        }
    }
}

/// The path as straight lines on the screen, and whether each is closed.
fn flatten(at: At, segs: &[Seg]) -> Vec<(Vec<Pos2>, bool)> {
    let mut out: Vec<(Vec<Pos2>, bool)> = Vec::new();
    for s in segs {
        match *s {
            Seg::Move(p) => out.push((vec![at.pos(p)], false)),
            Seg::Line(p) => {
                if let Some((l, _)) = out.last_mut() {
                    l.push(at.pos(p));
                }
            }
            Seg::Cubic(a, b, c) => {
                if let Some((l, _)) = out.last_mut() {
                    let Some(from) = l.last().copied() else {
                        continue;
                    };
                    let c = egui::epaint::CubicBezierShape::from_points_stroke(
                        [from, at.pos(a), at.pos(b), at.pos(c)],
                        false,
                        Color32::TRANSPARENT,
                        egui::Stroke::NONE,
                    );
                    l.extend(c.flatten(Some(0.1)).into_iter().skip(1));
                }
            }
            Seg::Close => {
                if let Some((l, closed)) = out.last_mut() {
                    *closed = true;
                    if l.len() > 2 && l.first() == l.last() {
                        l.pop();
                    }
                }
            }
        }
    }
    for (l, _) in &mut out {
        l.dedup();
    }
    out
}

/// Fills the polygon `points`, whatever its shape.
fn area(p: &Painter, points: &[Pos2], c: Color32) {
    if points.len() < 3 {
        return;
    }
    if convex(points) {
        p.add(EShape::convex_polygon(
            points.to_vec(),
            c,
            egui::Stroke::NONE,
        ));
        return;
    }
    let mut mesh = Mesh::default();
    for q in points {
        mesh.colored_vertex(*q, c);
    }
    for [a, b, d] in triangles(points) {
        mesh.add_triangle(a as u32, b as u32, d as u32);
    }
    p.add(EShape::mesh(mesh));
}

fn cross(a: Pos2, b: Pos2, c: Pos2) -> f32 {
    (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x)
}

/// Turns one way only, once around, and never (almost) straight back: egui
/// makes the edge of a convex shape smooth, and draws a long spike where it
/// folds back on itself.
pub fn convex(p: &[Pos2]) -> bool {
    let n = p.len();
    let mut sign = 0.0f32;
    let mut turned = 0.0f32;
    for i in 0..n {
        let (a, b, c) = (p[i], p[(i + 1) % n], p[(i + 2) % n]);
        let k = cross(a, b, c);
        if (b - a).normalized().dot((c - b).normalized()) < -0.98 {
            return false;
        }
        turned += k.atan2((b - a).dot(c - b));
        if k.abs() < 1e-4 {
            continue;
        }
        if sign * k < 0.0 {
            return false;
        }
        sign = k;
    }
    turned.abs() < 7.0
}

/// Cuts ears off the polygon until nothing is left.
fn triangles(p: &[Pos2]) -> Vec<[usize; 3]> {
    let n = p.len();
    let turn: f32 = (0..n)
        .map(|i| p[i].x * p[(i + 1) % n].y - p[(i + 1) % n].x * p[i].y)
        .sum();
    let side = if turn < 0.0 { -1.0 } else { 1.0 };
    let mut left: Vec<usize> = (0..n).collect();
    let mut out = Vec::new();
    while left.len() > 3 {
        let m = left.len();
        let ear = (0..m).find(|&i| {
            let t = [left[(i + m - 1) % m], left[i], left[(i + 1) % m]];
            let [a, b, c] = t.map(|k| p[k]);
            if cross(a, b, c) * side <= 0.0 {
                return false;
            }
            !left.iter().any(|&k| {
                let q = p[k];
                !t.contains(&k)
                    && ![a, b, c].contains(&q)
                    && cross(a, b, q) * side >= 0.0
                    && cross(b, c, q) * side >= 0.0
                    && cross(c, a, q) * side >= 0.0
            })
        });
        // (lines that cross have none: any corner then)
        let i = ear.unwrap_or(0);
        if ear.is_some() {
            out.push([left[(i + m - 1) % m], left[i], left[(i + 1) % m]]);
        }
        left.remove(i);
    }
    if let [a, b, c] = left[..] {
        out.push([a, b, c]);
    }
    out
}

fn text(p: &Painter, at: At, t: &Text, named: bool) {
    let px = t.size as f32 * at.zoom;
    if px < 2.0 || t.text.is_empty() {
        return;
    }
    let ink = color(t.color);
    let family = match (named, t.style.bold) {
        (true, true) => FontFamily::Name(BOLD_FAMILY.into()),
        (true, false) => FontFamily::Name(FAMILY.into()),
        _ => crate::dialog::content_font(p.ctx(), px).family,
    };
    let lay = |px: f32| {
        let mut f = egui::text::TextFormat::simple(FontId::new(px, family.clone()), ink);
        f.italics = t.style.italic;
        p.ctx().fonts_mut(|fonts| {
            fonts.layout_job(egui::text::LayoutJob::single_section(t.text.clone(), f))
        })
    };
    // another font than the one the elements were laid out with keeps
    // within the room that one has
    let room = nex_umlet::draw::Helvetica.width(&t.text, t.size, t.style.bold) as f32 * at.zoom;
    let mut galley = lay(px);
    let mut width = galley.size().x;
    if width > room * 1.03 + 1.0 {
        galley = lay(px * room / width);
        width = galley.size().x;
    }
    let from = at.pos(t.at);
    let x = match t.align {
        Align::Left => from.x,
        Align::Center => from.x - width / 2.0,
        Align::Right => from.x - width,
    };
    let baseline = galley
        .rows
        .first()
        .and_then(|r| Some(r.pos.y + r.row.glyphs.first()?.pos.y))
        .unwrap_or(px * 0.8);
    let min = pos2(x, from.y - baseline);
    p.galley(min, galley.clone(), ink);
    if t.style.bold && !named {
        // no bold face: drawn twice
        p.galley(min + vec2((px * 0.04).max(0.4), 0.0), galley, ink);
    }
    if t.style.underline {
        let y = from.y + (px * 0.1).max(1.0);
        p.line_segment(
            [pos2(x, y), pos2(x + width, y)],
            egui::Stroke::new((px * 0.06).max(1.0), ink),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_shapes_with_dents() {
        let l = [
            pos2(0.0, 0.0),
            pos2(40.0, 0.0),
            pos2(40.0, 10.0),
            pos2(10.0, 10.0),
            pos2(10.0, 40.0),
            pos2(0.0, 40.0),
        ];
        assert!(!convex(&l));
        for turned in [false, true] {
            let mut l = l.to_vec();
            if turned {
                l.reverse();
            }
            let area: f32 = triangles(&l)
                .iter()
                .map(|[a, b, c]| cross(l[*a], l[*b], l[*c]).abs() / 2.0)
                .sum();
            assert_eq!(area, 700.0);
        }
        assert!(convex(&l[..3]));
        // a star turns one way, but twice around
        let star: Vec<Pos2> = (0..5)
            .map(|i| {
                let a = i as f32 * 2.0 * std::f32::consts::TAU / 5.0;
                pos2(a.cos() * 10.0, a.sin() * 10.0)
            })
            .collect();
        assert!(!convex(&star));
        // there and back again
        let fold = [
            pos2(0.0, 0.0),
            pos2(10.0, 0.0),
            pos2(20.0, 0.0),
            pos2(10.0, 0.0001),
        ];
        assert!(!convex(&fold));
    }
}
