//! The outline of a line drawn with a pen: perfect-freehand 1.2.0, which
//! Excalidraw's Draw tool uses, in Rust.
//!
//! perfect-freehand is Copyright (c) 2021 Stephen Ruiz Ltd, MIT License
//! (see LICENSE-freehand.txt in this crate).

use crate::geom::{p, P};
use std::f64::consts::PI;

const TURN: f64 = PI + 0.0001;

struct Point {
    at: P,
    pressure: f64,
    vector: P,
    distance: f64,
    running: f64,
}

/// `size` is the width of the pen. `pressures` is empty for a mouse: the
/// pressure then follows from the speed.
pub fn outline(points: &[P], pressures: &[f64], size: f64, complete: bool) -> Vec<P> {
    let points = stroke_points(points, pressures, size, complete);
    if points.is_empty() || size <= 0.0 {
        return Vec::new();
    }
    outline_of(&points, size, pressures.is_empty(), complete)
}

fn stroke_points(points: &[P], pressures: &[f64], size: f64, complete: bool) -> Vec<Point> {
    let mut pts: Vec<(P, Option<f64>)> = points
        .iter()
        .enumerate()
        .map(|(i, q)| (*q, pressures.get(i).copied().filter(|v| *v >= 0.0)))
        .collect();
    if pts.is_empty() {
        return Vec::new();
    }
    const T: f64 = 0.15 + 0.5 * 0.85;
    if pts.len() == 2 {
        let last = pts[1].0;
        pts.truncate(1);
        for i in 1..5 {
            pts.push((pts[0].0.lerp(last, i as f64 / 4.0), None));
        }
    }
    if pts.len() == 1 {
        pts.push((pts[0].0 + p(1.0, 1.0), pts[0].1));
    }
    let mut out = vec![Point {
        at: pts[0].0,
        pressure: pts[0].1.unwrap_or(0.25),
        vector: p(1.0, 1.0),
        distance: 0.0,
        running: 0.0,
    }];
    let mut reached = false;
    let mut running = 0.0;
    let max = pts.len() - 1;
    for (i, (q, pressure)) in pts.iter().enumerate().skip(1) {
        let prev = out[out.len() - 1].at;
        let at = if complete && i == max {
            *q
        } else {
            prev.lerp(*q, T)
        };
        if at == prev {
            continue;
        }
        let distance = at.dist(prev);
        running += distance;
        if i < max && !reached {
            if running < size {
                continue;
            }
            reached = true;
        }
        out.push(Point {
            at,
            pressure: pressure.unwrap_or(0.5),
            vector: (prev - at).unit(),
            distance,
            running,
        });
    }
    out[0].vector = out.get(1).map(|q| q.vector).unwrap_or_default();
    out
}

fn per(a: P) -> P {
    p(a.y, -a.x)
}

fn radius_of(size: f64, pressure: f64) -> f64 {
    size * ((0.5 - 0.6 * (0.5 - pressure)) * PI / 2.0).sin()
}

fn simulate(prev: f64, distance: f64, size: f64) -> f64 {
    let sp = (distance / size).min(1.0);
    let rp = (1.0 - sp).min(1.0);
    (prev + (rp - prev) * (sp * 0.275)).min(1.0)
}

fn outline_of(points: &[Point], size: f64, simulated: bool, complete: bool) -> Vec<P> {
    let last = &points[points.len() - 1];
    let total = last.running;
    let min_sq = (size * 0.5).powi(2);
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let mut prev_pressure = points.iter().take(10).fold(points[0].pressure, |acc, q| {
        let v = if simulated {
            simulate(acc, q.distance, size)
        } else {
            q.pressure
        };
        (acc + v) / 2.0
    });
    let mut radius = radius_of(size, last.pressure);
    let mut first_radius = None;
    let mut prev_vector = points[0].vector;
    let (mut pl, mut pr) = (points[0].at, points[0].at);
    let mut was_corner = false;
    for (i, q) in points.iter().enumerate() {
        let is_last = i == points.len() - 1;
        if !is_last && total - q.running < 3.0 {
            continue;
        }
        let pressure = if simulated {
            simulate(prev_pressure, q.distance, size)
        } else {
            q.pressure
        };
        radius = radius_of(size, pressure);
        first_radius.get_or_insert(radius);
        radius = radius.max(0.01);
        let next = if is_last { q } else { &points[i + 1] }.vector;
        let next_dpr = if is_last { 1.0 } else { q.vector.dot(next) };
        let corner = q.vector.dot(prev_vector) < 0.0 && !was_corner;
        let next_corner = next_dpr < 0.0;
        if corner || next_corner {
            let off = per(prev_vector) * radius;
            let step = 1.0 / 13.0;
            let mut t = 0.0;
            while t <= 1.0 {
                pl = (q.at - off).rotate(q.at, TURN * t);
                left.push(pl);
                pr = (q.at + off).rotate(q.at, TURN * -t);
                right.push(pr);
                t += step;
            }
            if next_corner {
                was_corner = true;
            }
            continue;
        }
        was_corner = false;
        if is_last {
            let off = per(q.vector) * radius;
            left.push(q.at - off);
            right.push(q.at + off);
            continue;
        }
        let off = per(next.lerp(q.vector, next_dpr)) * radius;
        let sq = |a: P, b: P| (a - b).dot(a - b);
        let l = q.at - off;
        if i <= 1 || sq(pl, l) > min_sq {
            left.push(l);
            pl = l;
        }
        let r = q.at + off;
        if i <= 1 || sq(pr, r) > min_sq {
            right.push(r);
            pr = r;
        }
        prev_pressure = pressure;
        prev_vector = q.vector;
    }
    let first = points[0].at;
    if points.len() == 1 {
        if complete || total == 0.0 {
            // a dot
            let start = first + per(p(-1.0, -1.0)).unit() * -first_radius.unwrap_or(radius);
            return (1..=13)
                .map(|i| start.rotate(first, TURN * 2.0 * i as f64 / 13.0))
                .collect();
        }
        return left;
    }
    let mut out = left;
    let start = last.at + per(last.vector * -1.0) * radius;
    let step = 1.0 / 29.0;
    let mut t = step;
    while t < 1.0 {
        out.push(start.rotate(last.at, TURN * 3.0 * t));
        t += step;
    }
    let r0 = right.first().copied().unwrap_or(first);
    out.extend(right.into_iter().rev());
    let step = 1.0 / 13.0;
    let mut t = step;
    while t <= 1.0 {
        out.push(r0.rotate(first, TURN * t));
        t += step;
    }
    out
}

/// The outline as smooth curves through the middles of its points.
pub fn smooth(points: &[P]) -> crate::geom::Path {
    use crate::geom::Seg;
    let mut path = crate::geom::Path::new();
    let Some(first) = points.first() else {
        return path;
    };
    path.0.push(Seg::M(*first));
    for (i, q) in points.iter().enumerate() {
        let next = points.get(i + 1).unwrap_or(first);
        path.0.push(Seg::Q(*q, q.lerp(*next, 0.5)));
    }
    path.0.push(Seg::L(*first));
    path.z();
    path
}
