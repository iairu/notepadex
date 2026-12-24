//! Hand-drawn lines and fills: rough.js 4.6.4, which Excalidraw and draw.io
//! draw with, in Rust. The same seed gives the same lines as there.
//!
//! rough.js and its hachure-fill, points-on-curve, points-on-path and
//! path-data-parser are Copyright (c) 2019-2023 Preet Shihn, MIT License
//! (see LICENSE-rough.txt in this crate).

use crate::geom::{p, Path, Seg, P};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillStyle {
    Hachure,
    CrossHatch,
    Zigzag,
    Solid,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub seed: i32,
    pub roughness: f64,
    pub bowing: f64,
    pub offset: f64,
    pub curve_fitting: f64,
    pub curve_steps: f64,
    /// One stroke instead of two over each other.
    pub single: bool,
    pub keep_vertices: bool,
    /// `None`: not filled.
    pub fill: Option<FillStyle>,
    pub gap: f64,
    pub angle: f64,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            seed: 1,
            roughness: 1.0,
            bowing: 1.0,
            offset: 2.0,
            curve_fitting: 0.95,
            curve_steps: 9.0,
            single: false,
            keep_vertices: false,
            fill: None,
            gap: 4.0,
            angle: -41.0,
        }
    }
}

/// What a shape is drawn with, in this order.
#[derive(Clone, Debug, Default)]
pub struct Drawing {
    /// Filled with the fill colour.
    pub solid: Option<Path>,
    /// Lines in the fill colour.
    pub hatch: Option<Path>,
    pub outline: Path,
}

/// The random numbers of rough.js: they only depend on the seed.
struct Rng(i32);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(48271);
        (self.0 & 0x7fff_ffff) as f64 / 2_147_483_648.0
    }
}

struct Pen<'a> {
    o: &'a Options,
    rng: Rng,
    roughness: f64,
}

impl<'a> Pen<'a> {
    fn new(o: &'a Options) -> Pen<'a> {
        Pen {
            o,
            // a seed of 0 is "any" in rough.js
            rng: Rng(if o.seed == 0 { 1 } else { o.seed }),
            roughness: o.roughness,
        }
    }

    fn range(&mut self, min: f64, max: f64, gain: f64) -> f64 {
        self.roughness * gain * (self.rng.next() * (max - min) + min)
    }

    fn jitter(&mut self, x: f64) -> f64 {
        self.range(-x, x, 1.0)
    }

    fn near(&mut self, q: P, x: f64) -> P {
        let dx = self.jitter(x);
        let dy = self.jitter(x);
        p(q.x + dx, q.y + dy)
    }

    fn double_line(&mut self, out: &mut Vec<Seg>, a: P, b: P, filling: bool) {
        self.line(out, a, b, false);
        if filling || !self.o.single {
            self.line(out, a, b, true);
        }
    }

    fn line(&mut self, out: &mut Vec<Seg>, a: P, b: P, overlay: bool) {
        let d = b - a;
        let len_sq = d.dot(d);
        let len = len_sq.sqrt();
        let gain = if len < 200.0 {
            1.0
        } else if len > 500.0 {
            0.4
        } else {
            -0.001_666_8 * len + 1.233_334
        };
        let mut off = self.o.offset;
        if off * off * 100.0 > len_sq {
            off = len / 10.0;
        }
        let diverge = 0.2 + self.rng.next() * 0.2;
        let mx = self.o.bowing * self.o.offset * d.y / 200.0;
        let my = self.o.bowing * self.o.offset * -d.x / 200.0;
        let mx = self.range(-mx, mx, gain);
        let my = self.range(-my, my, gain);
        let keep = self.o.keep_vertices;
        let by = if overlay { off / 2.0 } else { off };
        let end = |pen: &mut Self, q: P| {
            if keep {
                q
            } else {
                let dx = pen.range(-by, by, gain);
                let dy = pen.range(-by, by, gain);
                p(q.x + dx, q.y + dy)
            }
        };
        let from = end(self, a);
        out.push(Seg::M(from));
        let mid = |pen: &mut Self, k: f64| {
            let dx = pen.range(-by, by, gain);
            let x = mx + a.x + k * d.x * diverge + dx;
            let dy = pen.range(-by, by, gain);
            p(x, my + a.y + k * d.y * diverge + dy)
        };
        let c1 = mid(self, 1.0);
        let c2 = mid(self, 2.0);
        let to = end(self, b);
        out.push(Seg::C(c1, c2, to));
    }

    fn linear(&mut self, points: &[P], close: bool) -> Vec<Seg> {
        let mut out = Vec::new();
        if points.len() > 2 {
            for w in points.windows(2) {
                self.double_line(&mut out, w[0], w[1], false);
            }
            if close {
                self.double_line(&mut out, points[points.len() - 1], points[0], false);
            }
        } else if points.len() == 2 {
            self.double_line(&mut out, points[0], points[1], false);
        }
        out
    }

    fn curve(&mut self, points: &[P]) -> Vec<Seg> {
        let mut out = Vec::new();
        let n = points.len();
        if n > 3 {
            out.push(Seg::M(points[1]));
            for i in 1..n - 2 {
                let b1 = points[i] + (points[i + 1] - points[i - 1]) * (1.0 / 6.0);
                let b2 = points[i + 1] + (points[i] - points[i + 2]) * (1.0 / 6.0);
                out.push(Seg::C(b1, b2, points[i + 1]));
            }
        } else if n == 3 {
            out.push(Seg::M(points[1]));
            out.push(Seg::C(points[1], points[2], points[2]));
        } else if n == 2 {
            self.line(&mut out, points[0], points[1], true);
        }
        out
    }

    fn curve_near(&mut self, points: &[P], by: f64) -> Vec<Seg> {
        let mut ps = Vec::with_capacity(points.len() + 2);
        for (i, q) in points.iter().enumerate() {
            ps.push(self.near(*q, by));
            if i == 0 {
                ps.push(self.near(*q, by));
            }
            if i > 0 && i == points.len() - 1 {
                ps.push(self.near(*q, by));
            }
        }
        self.curve(&ps)
    }

    fn bezier(&mut self, out: &mut Vec<Seg>, a: P, b: P, c: P, d: P) {
        let keep = self.o.keep_vertices;
        for (i, by) in [self.o.offset, self.o.offset + 0.3].into_iter().enumerate() {
            if i == 1 && self.o.single {
                break;
            }
            let from = if i == 0 || keep {
                a
            } else {
                self.near(a, self.o.offset)
            };
            out.push(Seg::M(from));
            let to = if keep { d } else { self.near(d, by) };
            let b = self.near(b, by);
            let c = self.near(c, by);
            out.push(Seg::C(b, c, to));
        }
    }

    fn path(&mut self, path: &Path) -> Vec<Seg> {
        let mut out = Vec::new();
        let mut first = P::default();
        let mut at = P::default();
        for s in &path.0 {
            match *s {
                Seg::M(a) => {
                    first = a;
                    at = a;
                }
                Seg::L(a) => {
                    self.double_line(&mut out, at, a, false);
                    at = a;
                }
                Seg::Q(b, c) => {
                    let (c1, c2) = (at.lerp(b, 2.0 / 3.0), c.lerp(b, 2.0 / 3.0));
                    self.bezier(&mut out, at, c1, c2, c);
                    at = c;
                }
                Seg::C(b, c, d) => {
                    self.bezier(&mut out, at, b, c, d);
                    at = d;
                }
                Seg::Z => {
                    self.double_line(&mut out, at, first, false);
                    at = first;
                }
            }
        }
        out
    }

    fn solid_polygon(&mut self, parts: &[Vec<P>]) -> Path {
        let mut out = Vec::new();
        for points in parts {
            if points.len() > 2 {
                for (i, q) in points.iter().enumerate() {
                    let q = self.near(*q, self.o.offset);
                    out.push(if i == 0 { Seg::M(q) } else { Seg::L(q) });
                }
            }
        }
        Path(out)
    }

    fn hatch(&mut self, parts: &[Vec<P>], style: FillStyle) -> Path {
        let mut out = Vec::new();
        match style {
            FillStyle::Zigzag => {
                let a = self.o.angle.to_radians();
                let d = p(self.o.gap * 0.5 * a.cos(), self.o.gap * 0.5 * a.sin());
                for (a, b) in self.hachure(parts, self.o.angle) {
                    if a.dist(b) > 0.0 {
                        self.double_line(&mut out, p(a.x - d.x, a.y + d.y), b, true);
                        self.double_line(&mut out, p(a.x + d.x, a.y - d.y), b, true);
                    }
                }
            }
            _ => {
                for (a, b) in self.hachure(parts, self.o.angle) {
                    self.double_line(&mut out, a, b, true);
                }
                if style == FillStyle::CrossHatch {
                    for (a, b) in self.hachure(parts, self.o.angle + 90.0) {
                        self.double_line(&mut out, a, b, true);
                    }
                }
            }
        }
        Path(out)
    }

    fn hachure(&mut self, parts: &[Vec<P>], angle: f64) -> Vec<(P, P)> {
        let gap = self.o.gap.max(0.1);
        let mut step = 1.0;
        if self.roughness >= 1.0 && self.rng.next() > 0.7 {
            step = gap;
        }
        hachure_lines(parts, gap, angle + 90.0, step)
    }
}

/// The lines `gap` apart that fill the polygons, at `angle` degrees.
fn hachure_lines(parts: &[Vec<P>], gap: f64, angle: f64, step: f64) -> Vec<(P, P)> {
    struct Edge {
        ymin: f64,
        ymax: f64,
        x: f64,
        slope: f64,
    }
    let origin = P::default();
    let a = angle.to_radians();
    let mut edges = Vec::new();
    for part in parts {
        let mut v: Vec<P> = part.iter().map(|q| q.rotate(origin, a)).collect();
        if v.is_empty() {
            continue;
        }
        if v[0] != v[v.len() - 1] {
            v.push(v[0]);
        }
        if v.len() < 3 {
            continue;
        }
        for w in v.windows(2) {
            if w[0].y != w[1].y {
                let top = if w[0].y < w[1].y { w[0] } else { w[1] };
                edges.push(Edge {
                    ymin: top.y,
                    ymax: w[0].y.max(w[1].y),
                    x: top.x,
                    slope: (w[1].x - w[0].x) / (w[1].y - w[0].y),
                });
            }
        }
    }
    edges.sort_by(|a, b| {
        a.ymin
            .total_cmp(&b.ymin)
            .then(a.x.total_cmp(&b.x))
            .then(a.ymax.total_cmp(&b.ymax))
    });
    let mut lines = Vec::new();
    let Some(first) = edges.first() else {
        return lines;
    };
    let mut y = first.ymin;
    let height = edges.iter().map(|e| e.ymax).fold(y, f64::max) - y;
    // (so far away, a step is too small to change `y`)
    let stuck = y + step == y || y + height + step == y + height;
    if !height.is_finite() || height / step > 200_000.0 || stuck {
        return lines;
    }
    let mut edges = edges.into_iter().peekable();
    let mut active: Vec<Edge> = Vec::new();
    let mut i = 0u64;
    while !active.is_empty() || edges.peek().is_some() {
        while edges.peek().is_some_and(|e| e.ymin <= y) {
            active.extend(edges.next());
        }
        active.retain(|e| e.ymax > y);
        active.sort_by(|a, b| a.x.total_cmp(&b.x));
        if step != 1.0 || i as f64 % gap == 0.0 {
            for pair in active.as_chunks::<2>().0 {
                // Math.round rounds halves up
                let (x0, x1) = ((pair[0].x + 0.5).floor(), (pair[1].x + 0.5).floor());
                lines.push((p(x0, y).rotate(origin, -a), p(x1, y).rotate(origin, -a)));
            }
        }
        y += step;
        for e in &mut active {
            e.x += step * e.slope;
        }
        i += 1;
    }
    lines
}

fn segment_distance_sq(q: P, v: P, w: P) -> f64 {
    let d = crate::geom::segment_distance(q, v, w);
    d * d
}

/// Ramer-Douglas-Peucker.
pub fn simplify(points: &[P], epsilon: f64) -> Vec<P> {
    fn go(points: &[P], epsilon: f64, out: &mut Vec<P>) {
        let (s, e) = (points[0], points[points.len() - 1]);
        let (mut far, mut at) = (0.0, 1);
        for (i, q) in points.iter().enumerate().take(points.len() - 1).skip(1) {
            let d = segment_distance_sq(*q, s, e);
            if d > far {
                far = d;
                at = i;
            }
        }
        if far.sqrt() > epsilon {
            go(&points[..=at], epsilon, out);
            go(&points[at..], epsilon, out);
        } else {
            if out.is_empty() {
                out.push(s);
            }
            out.push(e);
        }
    }
    if points.len() < 2 {
        return points.to_vec();
    }
    let mut out = Vec::new();
    go(points, epsilon, &mut out);
    out
}

/// The points of a chain of curves (each three points after the first).
fn on_beziers(points: &[P], tolerance: f64) -> Vec<P> {
    fn flat(q: [P; 4]) -> f64 {
        let u = q[1] * 3.0 - q[0] * 2.0 - q[3];
        let v = q[2] * 3.0 - q[3] * 2.0 - q[0];
        (u.x * u.x).max(v.x * v.x) + (u.y * u.y).max(v.y * v.y)
    }
    fn go(q: [P; 4], tolerance: f64, out: &mut Vec<P>, depth: u32) {
        // (the curves of a gigantic shape are never flat enough)
        if flat(q) < tolerance || depth > 16 || out.len() > 20_000 {
            match out.last() {
                Some(l) if l.dist(q[0]) <= 1.0 => {}
                _ => out.push(q[0]),
            }
            out.push(q[3]);
            return;
        }
        let (a, b, c) = (
            q[0].lerp(q[1], 0.5),
            q[1].lerp(q[2], 0.5),
            q[2].lerp(q[3], 0.5),
        );
        let (d, e) = (a.lerp(b, 0.5), b.lerp(c, 0.5));
        let m = d.lerp(e, 0.5);
        go([q[0], a, d, m], tolerance, out, depth + 1);
        go([m, e, c, q[3]], tolerance, out, depth + 1);
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i + 3 < points.len() {
        go(
            [points[i], points[i + 1], points[i + 2], points[i + 3]],
            tolerance,
            &mut out,
            0,
        );
        i += 3;
    }
    out
}

fn curve_to_bezier(points: &[P]) -> Vec<P> {
    if points.len() == 3 {
        return vec![points[0], points[1], points[2], points[2]];
    }
    let mut v = vec![points[0]];
    v.extend_from_slice(points);
    v.push(points[points.len() - 1]);
    let mut out = vec![v[0]];
    for i in 1..v.len() - 2 {
        out.push(v[i] + (v[i + 1] - v[i - 1]) * (1.0 / 6.0));
        out.push(v[i + 1] + (v[i] - v[i + 2]) * (1.0 / 6.0));
        out.push(v[i + 1]);
    }
    out
}

fn on_path(path: &Path, distance: f64) -> Vec<Vec<P>> {
    let mut sets: Vec<Vec<P>> = Vec::new();
    let mut cur: Vec<P> = Vec::new();
    let mut pending: Vec<P> = Vec::new();
    let mut start = P::default();
    fn flush(pending: &mut Vec<P>, cur: &mut Vec<P>) {
        if pending.len() >= 4 {
            cur.extend(on_beziers(pending, 1.0));
        }
        pending.clear();
    }
    for s in &path.0 {
        match *s {
            Seg::M(a) => {
                flush(&mut pending, &mut cur);
                if !cur.is_empty() {
                    sets.push(std::mem::take(&mut cur));
                }
                start = a;
                cur.push(a);
            }
            Seg::L(a) => {
                flush(&mut pending, &mut cur);
                cur.push(a);
            }
            Seg::Q(..) | Seg::C(..) => {
                if pending.is_empty() {
                    pending.push(cur.last().copied().unwrap_or(start));
                }
                match *s {
                    Seg::Q(b, c) => {
                        let a = pending[pending.len() - 1];
                        pending.extend([a.lerp(b, 2.0 / 3.0), c.lerp(b, 2.0 / 3.0), c]);
                    }
                    Seg::C(b, c, d) => pending.extend([b, c, d]),
                    _ => {}
                }
            }
            Seg::Z => {
                flush(&mut pending, &mut cur);
                cur.push(start);
            }
        }
    }
    flush(&mut pending, &mut cur);
    if !cur.is_empty() {
        sets.push(cur);
    }
    sets.iter().map(|s| simplify(s, distance)).collect()
}

/// One shape of several strokes: only the first `M` stays.
fn merged(segs: Vec<Seg>) -> Path {
    Path(
        segs.into_iter()
            .enumerate()
            .filter(|(i, s)| *i == 0 || !matches!(s, Seg::M(_)))
            .map(|(_, s)| s)
            .collect(),
    )
}

/// The options of the solid fill under a curve.
fn fill_options(o: &Options) -> Options {
    Options {
        single: true,
        roughness: if o.roughness == 0.0 {
            0.0
        } else {
            o.roughness + 0.8
        },
        ..o.clone()
    }
}

pub fn line(a: P, b: P, o: &Options) -> Drawing {
    let mut out = Vec::new();
    Pen::new(o).double_line(&mut out, a, b, false);
    Drawing {
        outline: Path(out),
        ..Drawing::default()
    }
}

pub fn linear_path(points: &[P], o: &Options) -> Drawing {
    Drawing {
        outline: Path(Pen::new(o).linear(points, false)),
        ..Drawing::default()
    }
}

pub fn polygon(points: &[P], o: &Options) -> Drawing {
    let mut pen = Pen::new(o);
    let outline = Path(pen.linear(points, true));
    let mut d = Drawing {
        outline,
        ..Drawing::default()
    };
    let parts = [points.to_vec()];
    match o.fill {
        Some(FillStyle::Solid) => d.solid = Some(pen.solid_polygon(&parts)),
        Some(style) => d.hatch = Some(pen.hatch(&parts, style)),
        None => {}
    }
    d
}

pub fn path(shape: &Path, o: &Options) -> Drawing {
    let sets = on_path(shape, (1.0 + o.roughness) / 2.0);
    let mut pen = Pen::new(o);
    let mut d = Drawing {
        outline: Path(pen.path(shape)),
        ..Drawing::default()
    };
    match o.fill {
        Some(FillStyle::Solid) if sets.len() == 1 => {
            // goes on with the same random numbers
            let fo = fill_options(o);
            let mut fill = Pen {
                o: &fo,
                rng: Rng(pen.rng.0),
                roughness: fo.roughness,
            };
            d.solid = Some(merged(fill.path(shape)));
        }
        Some(FillStyle::Solid) => d.solid = Some(pen.solid_polygon(&sets)),
        Some(style) => d.hatch = Some(pen.hatch(&sets, style)),
        None => {}
    }
    d
}

pub fn curve(points: &[P], o: &Options) -> Drawing {
    let mut d = Drawing::default();
    if points.is_empty() {
        return d;
    }
    let mut pen = Pen::new(o);
    let mut out = pen.curve_near(points, 1.0 + o.roughness * 0.2);
    if !o.single {
        let second = Options {
            seed: if o.seed == 0 {
                0
            } else {
                o.seed.wrapping_add(1)
            },
            ..o.clone()
        };
        out.extend(Pen::new(&second).curve_near(points, 1.5 * (1.0 + o.roughness * 0.22)));
    }
    d.outline = Path(out);
    match o.fill {
        Some(FillStyle::Solid) => {
            let fo = fill_options(o);
            let mut fill = Pen {
                o: &fo,
                rng: Rng(pen.rng.0),
                roughness: fo.roughness,
            };
            let segs = fill.curve_near(points, 1.0 + fo.roughness * 0.2);
            d.solid = Some(merged(segs));
        }
        Some(style) => {
            let poly = match points.len() {
                0..=2 => points.to_vec(),
                3 => curve_to_bezier(&[points[0], points[0], points[1], points[2]]),
                _ => curve_to_bezier(points),
            };
            let poly = if points.len() < 3 {
                poly
            } else {
                simplify(&on_beziers(&poly, 10.0), (1.0 + o.roughness) / 2.0)
            };
            if !poly.is_empty() {
                d.hatch = Some(pen.hatch(&[poly], style));
            }
        }
        None => {}
    }
    d
}

pub fn ellipse(c: P, w: f64, h: f64, o: &Options) -> Drawing {
    use std::f64::consts::{FRAC_PI_2, TAU};
    let mut pen = Pen::new(o);
    let psq = (TAU * (((w / 2.0).powi(2) + (h / 2.0).powi(2)) / 2.0).sqrt()).sqrt();
    let steps = o
        .curve_steps
        .max(o.curve_steps / 200f64.sqrt() * psq)
        .ceil()
        // (a damaged file can have an ellipse of any size)
        .min(10_000.0);
    let inc = TAU / steps;
    let fit = 1.0 - o.curve_fitting;
    let (mut rx, mut ry) = ((w / 2.0).abs(), (h / 2.0).abs());
    rx += pen.jitter(rx * fit);
    ry += pen.jitter(ry * fit);

    fn points(
        pen: &mut Pen,
        inc: f64,
        c: P,
        rx: f64,
        ry: f64,
        by: f64,
        overlap: f64,
    ) -> (Vec<P>, Vec<P>) {
        let mut core = Vec::new();
        let mut all = Vec::new();
        let on = |a: f64, k: f64| p(c.x + k * rx * a.cos(), c.y + k * ry * a.sin());
        if pen.roughness == 0.0 {
            let inc = inc / 4.0;
            all.push(on(-inc, 1.0));
            let mut a = 0.0;
            while a <= TAU {
                core.push(on(a, 1.0));
                all.push(on(a, 1.0));
                a += inc;
            }
            all.push(on(0.0, 1.0));
            all.push(on(inc, 1.0));
        } else {
            let start = pen.jitter(0.5) - FRAC_PI_2;
            let q = pen.near(on(start - inc, 0.9), by);
            all.push(q);
            let end = TAU + start - 0.01;
            let mut a = start;
            while a < end {
                let q = pen.near(on(a, 1.0), by);
                core.push(q);
                all.push(q);
                a += inc;
            }
            for (a, k) in [
                (start + TAU + overlap * 0.5, 1.0),
                (start + overlap, 0.98),
                (start + overlap * 0.5, 0.9),
            ] {
                let q = pen.near(on(a, k), by);
                all.push(q);
            }
        }
        (all, core)
    }
    fn stroke(pen: &mut Pen, inc: f64, c: P, rx: f64, ry: f64) -> (Vec<Seg>, Vec<P>) {
        let max = pen.range(0.4, 1.0, 1.0);
        let overlap = inc * pen.range(0.1, max, 1.0);
        let (all, core) = points(pen, inc, c, rx, ry, 1.0, overlap);
        let mut out = pen.curve(&all);
        if !pen.o.single && pen.roughness != 0.0 {
            let (all, _) = points(pen, inc, c, rx, ry, 1.5, 0.0);
            out.extend(pen.curve(&all));
        }
        (out, core)
    }
    let (outline, core) = stroke(&mut pen, inc, c, rx, ry);
    let mut d = Drawing {
        outline: Path(outline),
        ..Drawing::default()
    };
    match o.fill {
        Some(FillStyle::Solid) => {
            d.solid = Some(Path(stroke(&mut pen, inc, c, rx, ry).0));
        }
        Some(style) => d.hatch = Some(pen.hatch(&[core], style)),
        None => {}
    }
    d
}
