//! Draws the shapes of a diagram on the screen. What a shape looks like is
//! kept as triangles and drawn again as it is: moving around a diagram
//! moves them, and a changed shape or another zoom makes them anew, a few
//! milliseconds' worth in each frame.

use super::fonts::Ready;
use crate::tint::Tint;
use crate::umlet::paint::convex;
use egui::epaint::{TessellationOptions, Tessellator, TextShape};
use egui::{pos2, vec2, Color32, FontId, Mesh, Painter, Pos2, Rect, Shape as EShape, Stroke, Vec2};
use nex_diagram::geom::{dashes, p, Color, Fill, Item, Line, Path, P, R};
use nex_diagram::model::{Fonts, Id, Shape};
use std::collections::HashMap;
use std::sync::Arc;

/// Where a diagram is on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct At {
    /// The diagram's origin.
    pub origin: Pos2,
    /// Screen points per diagram point.
    pub zoom: f32,
}

impl At {
    pub fn pos(&self, q: P) -> Pos2 {
        let z = f64::from(self.zoom);
        self.origin + vec2((q.x * z) as f32, (q.y * z) as f32)
    }

    pub fn rect(&self, b: &R) -> Rect {
        Rect::from_min_max(self.pos(b.min()), self.pos(b.max()))
    }

    /// The diagram point at screen point `s`.
    pub fn back(&self, s: Pos2) -> P {
        let v = (s - self.origin) / self.zoom;
        p(f64::from(v.x), f64::from(v.y))
    }

    pub fn back_rect(&self, r: Rect) -> R {
        R::of(self.back(r.min), self.back(r.max))
    }
}

pub fn color(c: Color, tint: &Tint) -> Color32 {
    tint.color(c.0)
}

/// Text smaller than this on the screen is a bar.
const SMALL: f32 = 3.0;
/// How long the zoom rests before everything is drawn sharp, in seconds.
const REST: f64 = 0.12;
/// How long making triangles may take in one frame.
const BUDGET: std::time::Duration = std::time::Duration::from_millis(6);

enum Piece {
    /// Relative to the shape's `at`, at the zoom it was made for, then
    /// moved to where it is drawn.
    Mesh(Arc<Mesh>),
    Text(TextShape, Option<Rect>),
}

struct Drawn {
    rev: u64,
    /// The zoom the pieces were made for.
    made: f32,
    /// Where the pieces are now.
    zoom: f32,
    at: Pos2,
    /// Without a picture that is still being read.
    waits: bool,
    pieces: Vec<Piece>,
    seen: u64,
}

enum Picture {
    Read(std::sync::mpsc::Receiver<Option<egui::ColorImage>>),
    Ready(egui::TextureHandle),
    Broken,
}

/// The triangles of the shapes, and the pictures in them.
#[derive(Default)]
pub struct Cache {
    drawn: HashMap<Id, Drawn>,
    pictures: HashMap<usize, (Arc<Vec<u8>>, Picture)>,
    seen: crate::textures::Seen,
    /// A text laid out in each frame: when it is another one, egui has
    /// thrown its letters away, and ours with them.
    probe: Option<Arc<egui::Galley>>,
    tint: Option<Tint>,
    ready: Ready,
    scale: f32,
    zoom: f32,
    /// When the zoom changed last.
    zoomed: f64,
    frame: u64,
}

/// How shapes are drawn.
#[derive(Clone, Copy)]
pub struct Look<'a> {
    pub fonts: &'a Fonts,
    /// The theme's colours, or the diagram's own.
    pub tint: Tint,
    /// Their text is not drawn: it is being edited.
    pub hide: &'a [Id],
    /// Drawn faint: about to be erased.
    pub faint: &'a [Id],
}

impl Cache {
    /// Draws `shapes`. What is outside the painter's clip rectangle costs
    /// nothing.
    pub fn paint(&mut self, painter: &Painter, at: At, shapes: &[Shape], look: Look) {
        let ctx = painter.ctx().clone();
        let now = ctx.input(|i| i.time);
        self.frame += 1;
        let ready = Ready::now(&ctx);
        let scale = ctx.pixels_per_point();
        let probe = ctx.fonts_mut(|f| {
            let id = FontId::proportional(12.0);
            f.layout_no_wrap("x".into(), id, Color32::BLACK)
        });
        let same = self.probe.as_ref().is_some_and(|p| Arc::ptr_eq(p, &probe));
        self.probe = Some(probe);
        if self.seen.lost() {
            self.pictures.clear();
            self.drawn.clear();
        }
        if !same || self.tint != Some(look.tint) || self.ready != ready || self.scale != scale {
            self.drawn.clear();
            (self.tint, self.ready, self.scale) = (Some(look.tint), ready, scale);
        }
        if self.zoom != at.zoom {
            self.zoom = at.zoom;
            self.zoomed = now;
        }
        let rests = now - self.zoomed >= REST;
        let clip = painter.clip_rect();
        let shown = at.back_rect(clip.expand(2.0));
        let start = web_time::Instant::now();
        let mut late = false;
        let mut sharper = false;
        for s in shapes {
            if s.items.is_empty() || !s.extent.shift(s.at).meets(&shown) {
                continue;
            }
            let spot = at.pos(s.at);
            let old = self.drawn.get(&s.id);
            let fresh = old.is_none_or(|d| d.rev != s.rev || d.waits);
            let blurred = old.is_some_and(|d| d.made != at.zoom);
            let far = old.is_some_and(|d| !(0.5..=2.0).contains(&(at.zoom / d.made)));
            sharper |= blurred && !rests;
            if fresh || blurred && (rests || far) {
                // what changed is drawn at once, up to a point
                let limit = if fresh { BUDGET * 5 } else { BUDGET };
                if start.elapsed() > limit {
                    late = true;
                    if old.is_none() {
                        continue;
                    }
                } else {
                    let made = self.make(&ctx, s, at.zoom, look);
                    self.drawn.insert(s.id.clone(), made);
                }
            }
            let Some(d) = self.drawn.get_mut(&s.id) else {
                continue;
            };
            d.seen = self.frame;
            d.place(spot, at.zoom);
            let narrow;
            let own = match &s.clip {
                Some(c) => {
                    narrow = painter.with_clip_rect(at.rect(c).intersect(clip));
                    &narrow
                }
                None => painter,
            };
            let faint = look.faint.contains(&s.id);
            let mute = look.hide.contains(&s.id);
            for piece in &d.pieces {
                match piece {
                    Piece::Mesh(m) if faint => {
                        let mut m = Mesh::clone(m);
                        for v in &mut m.vertices {
                            v.color = v.color.gamma_multiply(0.25);
                        }
                        own.add(EShape::mesh(m));
                    }
                    Piece::Mesh(m) => {
                        own.add(EShape::Mesh(m.clone()));
                    }
                    Piece::Text(..) if mute => {}
                    Piece::Text(t, inside) => {
                        let mut t = t.clone();
                        if faint {
                            t.opacity_factor = 0.25;
                        }
                        match inside {
                            Some(r) => own
                                .with_clip_rect(r.intersect(own.clip_rect()))
                                .add(EShape::Text(t)),
                            None => own.add(EShape::Text(t)),
                        };
                    }
                }
            }
        }
        if late {
            ctx.request_repaint();
        } else if sharper {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(REST));
        }
        // what is gone, now and then
        if self.frame.is_multiple_of(64) {
            let old = self.frame.saturating_sub(600);
            self.drawn.retain(|_, d| d.seen > old);
        }
    }

    /// About how many bytes it takes.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn size(&self) -> usize {
        let pieces = self.drawn.values().flat_map(|d| &d.pieces);
        let triangles: usize = pieces
            .map(|p| match p {
                Piece::Mesh(m) => {
                    m.vertices.capacity() * size_of::<egui::epaint::Vertex>()
                        + m.indices.capacity() * size_of::<u32>()
                }
                // (mostly the letters' triangles)
                Piece::Text(t, _) => 200 * t.galley.job.text.len(),
            })
            .sum();
        let pictures: usize = (self.pictures.values())
            .map(|p| match &p.1 {
                Picture::Ready(t) => 4 * t.resolution()[0] * t.resolution()[1],
                _ => 0,
            })
            .sum();
        triangles + pictures
    }

    /// The colour image of `data`, once it is read.
    fn picture(&mut self, ctx: &egui::Context, data: &Arc<Vec<u8>>) -> &Picture {
        let key = Arc::as_ptr(data) as usize;
        let entry = self
            .pictures
            .entry(key)
            .or_insert_with(|| (data.clone(), read(ctx, data.clone())));
        if let Picture::Read(from) = &entry.1 {
            match from.try_recv() {
                Ok(Some(image)) => {
                    let options = egui::TextureOptions::LINEAR
                        .with_mipmap_mode(Some(egui::TextureFilter::Linear));
                    entry.1 = Picture::Ready(ctx.load_texture("diagram", image, options));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                _ => entry.1 = Picture::Broken,
            }
        }
        &entry.1
    }

    fn make(&mut self, ctx: &egui::Context, s: &Shape, zoom: f32, look: Look) -> Drawn {
        let mut maker = Maker {
            tess: tessellator(ctx),
            zoom,
            tint: look.tint,
            mesh: Mesh::default(),
            pieces: Vec::new(),
        };
        let mut waits = false;
        for item in s.items.iter() {
            match item {
                Item::Path { path, fill, line } => {
                    let flat = maker.flat(path);
                    if let Some(f) = fill {
                        let covered = line.as_ref().is_some_and(|l| l.dash.is_empty());
                        maker.fill(&flat, f, !covered);
                    }
                    if let Some(l) = line {
                        maker.line(&flat, l);
                    }
                }
                Item::Hatch {
                    lines,
                    shape,
                    color: c,
                    width,
                    gap,
                } => {
                    if (*gap as f32) * zoom < 3.0 {
                        // from far away: the tone the lines make
                        let tone = c.fade((width / gap.max(0.1)).clamp(0.1, 1.0));
                        let flat = maker.flat(shape);
                        maker.fill(&flat, &tone.into(), true);
                    } else {
                        let flat = maker.flat(lines);
                        maker.line(&flat, &Line::solid(*c, *width));
                    }
                }
                Item::Text(t) => maker.text(ctx, t, look.fonts, &self.ready),
                Item::Image {
                    area,
                    angle,
                    flip,
                    opacity,
                    crop,
                    data,
                    keep_aspect,
                } => match self.picture(ctx, data) {
                    Picture::Ready(texture) => {
                        maker.flush();
                        let size = texture.resolution_vec2();
                        let mut b = *area;
                        if *keep_aspect && size.x > 0.0 && size.y > 0.0 {
                            let (w, h) = (f64::from(size.x), f64::from(size.y));
                            let k = (b.w / w).min(b.h / h);
                            let c = b.center();
                            b = R {
                                x: c.x - w * k / 2.0,
                                y: c.y - h * k / 2.0,
                                w: w * k,
                                h: h * k,
                            };
                        }
                        let tint = Color32::from_white_alpha((opacity * 255.0).round() as u8);
                        let mut m = Mesh::with_texture(texture.id());
                        for (k, q) in b.corners().into_iter().enumerate() {
                            let (x, y) = ([0.0, 1.0, 1.0, 0.0][k], [0.0, 0.0, 1.0, 1.0][k]);
                            let x = if flip.0 { 1.0 - x } else { x };
                            let y = if flip.1 { 1.0 - y } else { y };
                            m.vertices.push(egui::epaint::Vertex {
                                pos: maker.pos(q.rotate(area.center(), *angle)),
                                uv: pos2(
                                    (crop.x + x * crop.w) as f32,
                                    (crop.y + y * crop.h) as f32,
                                ),
                                color: tint,
                            });
                        }
                        m.add_triangle(0, 1, 2);
                        m.add_triangle(0, 2, 3);
                        maker.pieces.push(Piece::Mesh(Arc::new(m)));
                    }
                    Picture::Read(_) => waits = true,
                    Picture::Broken => {
                        let flat = maker.flat(&Path::rect(*area));
                        let grey = Color([128, 128, 128, 90]);
                        maker.fill(&flat, &grey.into(), true);
                    }
                },
            }
        }
        maker.flush();
        Drawn {
            rev: s.rev,
            made: zoom,
            zoom,
            at: Pos2::ZERO,
            waits,
            pieces: maker.pieces,
            seen: 0,
        }
    }
}

fn tessellator(ctx: &egui::Context) -> Tessellator {
    let options = TessellationOptions {
        coarse_tessellation_culling: false,
        ..ctx.tessellation_options(|o| *o)
    };
    let size = ctx.fonts(|f| f.font_image_resolution());
    Tessellator::new(ctx.pixels_per_point(), options, size, Vec::new())
}

impl Drawn {
    /// Moves the pieces to `at`, larger or smaller for another zoom.
    fn place(&mut self, at: Pos2, zoom: f32) {
        if self.at == at && self.zoom == zoom {
            return;
        }
        let k = zoom / self.zoom;
        let from = self.at;
        let to = |q: Pos2| at + (q - from) * k;
        let by = egui::emath::TSTransform::new(at.to_vec2() - from.to_vec2() * k, k);
        for piece in &mut self.pieces {
            match piece {
                Piece::Mesh(m) => {
                    let m = Arc::make_mut(m);
                    for v in &mut m.vertices {
                        v.pos = to(v.pos);
                    }
                }
                Piece::Text(t, clip) => {
                    if let Some(r) = clip {
                        *r = Rect::from_min_max(to(r.min), to(r.max));
                    }
                    if k == 1.0 {
                        t.pos = to(t.pos);
                    } else {
                        t.transform(by);
                    }
                }
            }
        }
        (self.at, self.zoom) = (at, zoom);
    }
}

/// Reads a picture, on a thread where there are some.
fn read(ctx: &egui::Context, data: Arc<Vec<u8>>) -> Picture {
    let (to, from) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    let job = move || {
        let _ = to.send(decode(&data));
        ctx.request_repaint();
    };
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(job);
    #[cfg(target_arch = "wasm32")]
    job();
    Picture::Read(from)
}

/// The picture in the file `data`, no larger than a texture can be.
fn decode(data: &[u8]) -> Option<egui::ColorImage> {
    use crate::apart::{picture, How, Scale};
    let how = match nex_diagram::excalidraw::sniff(data) {
        "image/svg+xml" => How::svg(Scale::Sharp {
            side: 1024.0,
            least: 2.0,
        }),
        _ => How::within(crate::md_images::MAX_SIDE),
    };
    Some(picture(data, how).ok()?.colours())
}

/// Lines on the screen, and whether each is closed.
type Flat = Vec<(Vec<Pos2>, bool)>;

struct Maker {
    tess: Tessellator,
    zoom: f32,
    tint: Tint,
    mesh: Mesh,
    pieces: Vec<Piece>,
}

impl Maker {
    fn pos(&self, q: P) -> Pos2 {
        pos2(q.x as f32, q.y as f32) * self.zoom
    }

    fn flush(&mut self) {
        if !self.mesh.is_empty() {
            let m = std::mem::take(&mut self.mesh);
            self.pieces.push(Piece::Mesh(Arc::new(m)));
        }
    }

    fn flat(&self, path: &Path) -> Flat {
        path.flatten(0.15 / f64::from(self.zoom))
            .into_iter()
            .map(|(l, closed)| {
                let mut l: Vec<Pos2> = l.into_iter().map(|q| self.pos(q)).collect();
                l.dedup();
                if closed && l.len() > 2 && l.first() == l.last() {
                    l.pop();
                }
                (l, closed)
            })
            .collect()
    }

    /// `edge`: nothing is drawn over the edge, so it is made smooth.
    fn fill(&mut self, flat: &Flat, fill: &Fill, edge: bool) {
        let from = color(fill.color, &self.tint);
        if from.a() == 0 && fill.to.is_none() {
            return;
        }
        if let ([(l, _)], None) = (&flat[..], &fill.to) {
            if l.len() > 2 && convex(l) {
                let shape = EShape::convex_polygon(l.clone(), from, Stroke::NONE);
                self.tess.tessellate_shape(shape, &mut self.mesh);
                return;
            }
        }
        let first = self.mesh.vertices.len();
        area(flat, from, &mut self.mesh);
        if let Some((to, a, b)) = &fill.to {
            let (a, b) = (self.pos(*a), self.pos(*b));
            let along = b - a;
            let long = along.length_sq().max(1e-6);
            let to = color(*to, &self.tint);
            let (from, to) = (egui::Rgba::from(from), egui::Rgba::from(to));
            // (as sRGB values, as every other program mixes them)
            let mix = |t: f32| {
                let (x, y) = (Color32::from(from), Color32::from(to));
                x.lerp_to_gamma(y, t)
            };
            for v in &mut self.mesh.vertices[first..] {
                v.color = mix(((v.pos - a).dot(along) / long).clamp(0.0, 1.0));
            }
        } else if edge && from.a() == 255 {
            for (l, _) in flat.iter().filter(|(l, _)| l.len() > 2) {
                self.stroke(l, true, Stroke::new(0.6, from));
            }
        }
    }

    fn line(&mut self, flat: &Flat, line: &Line) {
        let ink = color(line.color, &self.tint);
        if ink.a() == 0 || line.width <= 0.0 {
            return;
        }
        let width = (line.width as f32 * self.zoom).max(0.6);
        let stroke = Stroke::new(width, ink);
        let round = line.round && width > 2.0 && ink.a() == 255;
        let pattern: Vec<f64> = line
            .dash
            .iter()
            .map(|d| (d * f64::from(self.zoom)).max(0.7))
            .collect();
        for (points, closed) in flat {
            if points.len() < 2 {
                if let Some(q) = points.first().filter(|_| line.round) {
                    self.dot(*q, width / 2.0, ink);
                }
                continue;
            }
            if pattern.is_empty() {
                self.stroke(points, *closed, stroke);
                if round && !closed {
                    self.dot(points[0], width / 2.0, ink);
                    self.dot(points[points.len() - 1], width / 2.0, ink);
                }
                continue;
            }
            let whole: Vec<P> = points
                .iter()
                .map(|q| p(f64::from(q.x), f64::from(q.y)))
                .collect();
            for dash in dashes(&whole, *closed, &pattern) {
                let dash: Vec<Pos2> = dash.iter().map(|q| pos2(q.x as f32, q.y as f32)).collect();
                let (Some(a), Some(b)) = (dash.first().copied(), dash.last().copied()) else {
                    continue;
                };
                if dash.len() > 1 && a.distance(b) > 0.05 {
                    self.tess
                        .tessellate_shape(EShape::line(dash, stroke), &mut self.mesh);
                }
                if round {
                    self.dot(a, width / 2.0, ink);
                    self.dot(b, width / 2.0, ink);
                }
            }
        }
    }

    /// A line in pieces, cut where it turns back sharply: egui would draw a
    /// long spike there.
    fn stroke(&mut self, l: &[Pos2], closed: bool, stroke: Stroke) {
        let n = l.len();
        let sharp = |k: usize| {
            let (a, b, c) = (l[(k + n - 1) % n], l[k], l[(k + 1) % n]);
            (b - a).normalized().dot((c - b).normalized()) < -0.3
        };
        let cuts: Vec<usize> = if closed {
            (0..n).filter(|k| sharp(*k)).collect()
        } else {
            (1..n.max(2) - 1).filter(|k| sharp(*k)).collect()
        };
        let mut add = |shape| self.tess.tessellate_shape(shape, &mut self.mesh);
        if cuts.is_empty() {
            add(if closed {
                EShape::closed_line(l.to_vec(), stroke)
            } else {
                EShape::line(l.to_vec(), stroke)
            });
        } else if closed {
            for (i, &from) in cuts.iter().enumerate() {
                let to = cuts.get(i + 1).copied().unwrap_or(cuts[0] + n);
                let part = (from..=to).map(|k| l[k % n]).collect();
                add(EShape::line(part, stroke));
            }
        } else {
            let ends = cuts.iter().copied().chain([n - 1]);
            let mut from = 0;
            for to in ends {
                add(EShape::line(l[from..=to].to_vec(), stroke));
                from = to;
            }
        }
    }

    fn dot(&mut self, at: Pos2, radius: f32, ink: Color32) {
        let shape = EShape::circle_filled(at, radius, ink);
        self.tess.tessellate_shape(shape, &mut self.mesh);
    }

    fn bar(&mut self, at: Pos2, size: Vec2, c: Color32, turn: egui::emath::Rot2, pivot: Pos2) {
        let r = Rect::from_min_size(at, size);
        let l = [
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
        ]
        .map(|q| pivot + turn * (q - pivot));
        let shape = EShape::convex_polygon(l.to_vec(), c, Stroke::NONE);
        self.tess.tessellate_shape(shape, &mut self.mesh);
    }

    fn text(
        &mut self,
        ctx: &egui::Context,
        t: &nex_diagram::geom::Text,
        fonts: &Fonts,
        ready: &Ready,
    ) {
        let laid = nex_diagram::text::layout(t, &**fonts);
        let z = self.zoom;
        let turn = egui::emath::Rot2::from_angle(t.angle as f32);
        let pivot = self.pos(t.pivot);
        let size = |w: f64, h: f64| vec2(w as f32, h as f32) * z;
        if let Some(c) = t.background.filter(|_| !laid.runs.is_empty()) {
            let a = laid.area;
            let c = color(c, &self.tint);
            self.bar(self.pos(a.min()), size(a.w, a.h), c, turn, pivot);
        }
        for (a, w) in &laid.rules {
            let c = color(t.color, &self.tint);
            let thick = z.max(0.7);
            self.bar(self.pos(*a), vec2(*w as f32 * z, thick), c, turn, pivot);
        }
        let inside = (t.clip && t.angle == 0.0 && !t.area.grow(0.5).holds(&laid.area))
            .then(|| Rect::from_min_size(self.pos(t.area.min()), size(t.area.w, t.area.h)));
        let mut texts = Vec::new();
        for run in &laid.runs {
            let ink = color(run.color, &self.tint);
            if let Some(c) = run.background {
                let at = self.pos(p(run.at.x, run.line.0));
                let c = color(c, &self.tint);
                self.bar(at, size(run.width, run.line.1), c, turn, pivot);
            }
            for (a, b, w) in run.marks() {
                let thick = (w as f32 * z).max(0.7);
                let at = self.pos(a) - vec2(0.0, thick / 2.0);
                self.bar(at, vec2((b.x - a.x) as f32 * z, thick), ink, turn, pivot);
            }
            let px = run.size as f32 * z;
            if px < SMALL {
                if px > 0.8 && inside.is_none() {
                    let at = self.pos(run.at) - vec2(0.0, px * 0.5);
                    let c = ink.gamma_multiply(0.35);
                    self.bar(at, vec2(run.width as f32 * z, px * 0.45), c, turn, pivot);
                }
                continue;
            }
            let (family, is_bold) = ready.family(run.face, run.bold);
            // sizes in steps: each has letters of its own
            let step = if px < 24.0 { 0.25 } else { 1.0 };
            let near = (px / step).round() * step;
            let mut format = egui::text::TextFormat::simple(FontId::new(near, family), ink);
            format.italics = run.italic;
            let job = egui::text::LayoutJob::single_section(run.text.clone(), format);
            let galley = ctx.fonts_mut(|f| f.layout_job(job));
            let base = galley
                .rows
                .first()
                .and_then(|r| Some(r.pos.y + r.row.glyphs.first()?.pos.y))
                .unwrap_or(near * 0.8);
            let at = self.pos(run.at) - vec2(0.0, base);
            let at = pivot + turn * (at - pivot);
            let shape = TextShape::new(at, galley, ink).with_angle(t.angle as f32);
            if run.bold && !is_bold {
                // no bold face: drawn twice
                let mut again = shape.clone();
                again.pos += turn * vec2((px * 0.04).max(0.4), 0.0);
                texts.push(Piece::Text(again, inside));
            }
            texts.push(Piece::Text(shape, inside));
        }
        if !texts.is_empty() {
            self.flush();
            self.pieces.append(&mut texts);
        }
    }
}

/// The triangles of the area inside `edge` (crate::ink).
pub fn filled(edge: &[Pos2], c: Color32) -> Mesh {
    let mut mesh = Mesh::default();
    area(&vec![(edge.to_vec(), true)], c, &mut mesh);
    mesh
}

/// Fills the area inside `flat`, whatever its shape.
fn area(flat: &Flat, c: Color32, mesh: &mut Mesh) {
    use lyon_tessellation::math::point;
    use lyon_tessellation::{
        geometry_builder::simple_builder, path::Path, FillOptions, FillRule, FillTessellator,
        VertexBuffers,
    };
    let mut path = Path::builder();
    for (l, _) in flat.iter().filter(|(l, _)| l.len() > 2) {
        if l.iter().any(|q| !q.is_finite()) {
            return;
        }
        path.begin(point(l[0].x, l[0].y));
        for q in &l[1..] {
            path.line_to(point(q.x, q.y));
        }
        path.end(true);
    }
    let mut out: VertexBuffers<lyon_tessellation::math::Point, u16> = VertexBuffers::new();
    let mut wide: VertexBuffers<lyon_tessellation::math::Point, u32> = VertexBuffers::new();
    let options = FillOptions::tolerance(0.1).with_fill_rule(FillRule::NonZero);
    let path = path.build();
    let first = mesh.vertices.len() as u32;
    let few = flat.iter().map(|l| l.0.len()).sum::<usize>() < 10_000;
    let mut tess = FillTessellator::new();
    let ok = if few {
        tess.tessellate_path(&path, &options, &mut simple_builder(&mut out))
    } else {
        tess.tessellate_path(
            &path,
            &options,
            &mut lyon_tessellation::BuffersBuilder::new(
                &mut wide,
                lyon_tessellation::geometry_builder::Positions,
            ),
        )
    };
    if ok.is_err() {
        return;
    }
    let vertices = out.vertices.iter().chain(&wide.vertices);
    for q in vertices {
        mesh.colored_vertex(pos2(q.x, q.y), c);
    }
    let indices = out.indices.iter().map(|i| u32::from(*i));
    mesh.indices.extend(
        indices
            .chain(wide.indices.iter().copied())
            .map(|i| i + first),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn covered(m: &Mesh) -> f32 {
        m.indices
            .chunks(3)
            .map(|t| {
                let [a, b, c] = [0, 1, 2].map(|k| m.vertices[t[k] as usize].pos);
                ((b - a).rot90().dot(c - a) / 2.0).abs()
            })
            .sum()
    }

    #[test]
    fn fills_shapes_with_dents_and_holes() {
        let square = |a: f32, b: f32| vec![pos2(a, a), pos2(b, a), pos2(b, b), pos2(a, b)];
        let mut m = Mesh::default();
        area(&vec![(square(0.0, 40.0), true)], Color32::RED, &mut m);
        assert!((covered(&m) - 1600.0).abs() < 1.0);
        // a hole runs the other way around
        let mut hole = square(10.0, 30.0);
        hole.reverse();
        let mut m = Mesh::default();
        let flat = vec![(square(0.0, 40.0), true), (hole, true)];
        area(&flat, Color32::RED, &mut m);
        assert!((covered(&m) - 1200.0).abs() < 1.0);
    }

    /// The outline of a short stroke folds back on itself: its smooth edge
    /// once shot out in long spikes.
    #[test]
    fn short_strokes_have_no_spikes() {
        let strokes = [
            [p(11.0, -6.0), p(26.0, -11.0)],
            [p(4.0, 0.0), p(12.0, 1.0)],
            [p(5.0, 7.0), p(17.0, 16.0)],
            [p(-2.0, 12.0), p(-2.0, 16.0)],
            [p(-7.0, -4.0), p(-14.0, -6.0)],
        ];
        for k in 0..2000_u32 {
            let from = p(f64::from(k * 37 % 600), f64::from(k * 53 % 400));
            let [a, b] = strokes[k as usize % strokes.len()];
            let points = [from, from + a, from + b];
            let edge = nex_diagram::freehand::outline(&points, &[], 8.5, k % 2 == 0);
            let path = nex_diagram::freehand::smooth(&edge);
            let mut maker = Maker {
                tess: Tessellator::new(1.0, Default::default(), [64, 64], Vec::new()),
                zoom: 1.0,
                tint: Tint::OWN,
                mesh: Mesh::default(),
                pieces: Vec::new(),
            };
            let flat = maker.flat(&path);
            maker.fill(&flat, &Color([200, 100, 120, 255]).into(), true);
            let room = Rect::from_points(&flat[0].0).expand(2.0);
            assert!(!maker.mesh.is_empty());
            for v in &maker.mesh.vertices {
                assert!(room.contains(v.pos), "{points:?}: {:?}", v.pos);
            }
        }
    }
}
