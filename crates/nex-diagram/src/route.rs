//! The routes of connectors: mxGraph's edge styles, which draw.io draws
//! with, in Rust.
//!
//! mxGraph is Copyright (c) 2006-2020 JGraph Ltd, and draw.io is
//! Copyright (c) 2020-2025 JGraph Holdings Ltd, both under the Apache
//! License 2.0 (see LICENSE-drawio.txt in this crate). Changed: written in
//! Rust, without a view to scale by.

use crate::geom::{p, P, R};

pub const WEST: u8 = 1;
pub const NORTH: u8 = 2;
pub const SOUTH: u8 = 4;
pub const EAST: u8 = 8;
pub const ALL: u8 = 15;

/// What a connector runs between.
#[derive(Clone, Debug, Default)]
pub struct Ends<'a> {
    /// The ends that are at a fixed point.
    pub from: Option<P>,
    pub to: Option<P>,
    /// The boxes of the shapes it is tied to, as they stand when turned.
    pub source: Option<R>,
    pub target: Option<R>,
    /// Both ends are at the same shape.
    pub same: bool,
    /// How far it runs straight out of a shape.
    pub jetty: (f64, f64),
    /// The sides it may leave and arrive at.
    pub ports: (u8, u8),
    /// The points it is pulled through.
    pub hints: &'a [P],
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn reverse(d: u8) -> u8 {
    ((d & WEST) << 3) | ((d & NORTH) << 1) | ((d & SOUTH) >> 1) | ((d & EAST) >> 3)
}

/// As mxUtils.contains: the right and bottom edges count.
fn holds(b: &R, x: f64, y: f64) -> bool {
    b.contains(p(x, y))
}

const VECTORS: [[f64; 2]; 4] = [[-1.0, 0.0], [0.0, -1.0], [1.0, 0.0], [0.0, 1.0]];

const PATTERNS: [[&[u16]; 4]; 4] = [
    [
        &[513, 2308, 2081, 2562],
        &[513, 1090, 514, 2184, 2114, 2561],
        &[513, 1090, 514, 2564, 2184, 2562],
        &[513, 2308, 2561, 1090, 514, 2568, 2308],
    ],
    [
        &[514, 1057, 513, 2308, 2081, 2562],
        &[514, 2184, 2114, 2561],
        &[514, 2184, 2562, 1057, 513, 2564, 2184],
        &[514, 1057, 513, 2568, 2308, 2561],
    ],
    [
        &[1090, 514, 1057, 513, 2308, 2081, 2562],
        &[2114, 2561],
        &[1090, 2562, 1057, 513, 2564, 2184],
        &[1090, 514, 1057, 513, 2308, 2561, 2568],
    ],
    [
        &[2081, 2562],
        &[1057, 513, 1090, 514, 2184, 2114, 2561],
        &[1057, 513, 1090, 514, 2184, 2562, 2564],
        &[1057, 2561, 1090, 514, 2568, 2308],
    ],
];

const SIDES: u16 = 480;
const CENTER: u16 = 512;
const SOURCE: u16 = 1024;
const TARGET: u16 = 2048;

/// Around both shapes at right angles: the points between the ends.
pub fn orthogonal(e: &Ends) -> Vec<P> {
    let (mut js, mut jt) = e.jetty;
    if e.same && e.source.is_some() {
        jt = js.max(jt);
        js = jt;
    }
    let total = js + jt;
    let short = matches!((e.from, e.to), (Some(a), Some(b)) if a.dist(b) < total);
    if short || !e.hints.is_empty() {
        return segments(e);
    }
    let at = |fixed: Option<P>, b: Option<R>| {
        b.unwrap_or_else(|| {
            let q = fixed.unwrap_or_default();
            crate::geom::r(q.x, q.y, 1.0, 1.0)
        })
    };
    let geo = [at(e.from, e.source), at(e.to, e.target)];
    if geo.iter().any(|b| b.w <= 0.0 || b.h <= 0.0) {
        return Vec::new();
    }
    let ends = [e.source.and(e.from), e.target.and(e.to)];
    let ports = [e.ports.0, e.ports.1].map(|d| if d & ALL == 0 { ALL } else { d & ALL });
    let buffer = [js, jt];
    // the coordinate of a side (1 left, 2 top, 4 right, 8 bottom)
    let limit = |i: usize, side: u16| match side {
        1 => geo[i].x - buffer[i],
        2 => geo[i].y - buffer[i],
        4 => geo[i].right() + buffer[i],
        8 => geo[i].bottom() + buffer[i],
        _ => 0.0,
    };
    let d = geo[0].center() - geo[1].center();
    let quad: usize = if d.x < 0.0 {
        if d.y < 0.0 {
            2
        } else {
            1
        }
    } else if d.y <= 0.0 {
        if d.x == 0.0 {
            2
        } else {
            3
        }
    } else {
        0
    };
    let mut dir = [0u8; 2];
    let mut share = [
        if e.source.is_some() {
            [0.5, 0.5]
        } else {
            [0.0; 2]
        },
        if e.target.is_some() {
            [0.5, 0.5]
        } else {
            [0.0; 2]
        },
    ];
    for i in 0..2 {
        if let Some(q) = ends[i] {
            let b = geo[i];
            share[i] = [(q.x - b.x) / b.w, (q.y - b.y) / b.h];
            if (q.x - b.x).abs() <= 1.0 {
                dir[i] = WEST;
            } else if (q.x - b.right()).abs() <= 1.0 {
                dir[i] = EAST;
            }
            if (q.y - b.y).abs() <= 1.0 {
                dir[i] = NORTH;
            } else if (q.y - b.bottom()).abs() <= 1.0 {
                dir[i] = SOUTH;
            }
        }
    }
    let top = geo[0].y - geo[1].bottom();
    let left = geo[0].x - geo[1].right();
    let bottom = geo[1].y - geo[0].bottom();
    let right = geo[1].x - geo[0].right();
    let gap = |i: usize| match i {
        1 => (left - total).max(0.0),
        2 => (top - total).max(0.0),
        4 => (bottom - total).max(0.0),
        3 => (right - total).max(0.0),
        _ => 0.0,
    };
    let mut hor = [if left >= right { WEST } else { EAST }; 2];
    let mut ver = [if top >= bottom { NORTH } else { SOUTH }; 2];
    hor[1] = reverse(hor[0]);
    ver[1] = reverse(ver[0]);
    let (far_x, far_y) = (left.max(right), top.max(bottom));
    let mut order = [[0u8; 2]; 2];
    for i in 0..2 {
        if dir[i] != 0 {
            continue;
        }
        if hor[i] & ports[i] == 0 {
            hor[i] = reverse(hor[i]);
        }
        if ver[i] & ports[i] == 0 {
            ver[i] = reverse(ver[i]);
        }
        order[i] = [ver[i], hor[i]];
    }
    let mut set = false;
    if far_y > 0.0 && far_x > 0.0 {
        if hor[0] & ports[0] > 0 && ver[1] & ports[1] > 0 {
            order = [[hor[0], ver[0]], [ver[1], hor[1]]];
            set = true;
        } else if ver[0] & ports[0] > 0 && hor[1] & ports[1] > 0 {
            order = [[ver[0], hor[0]], [hor[1], ver[1]]];
            set = true;
        }
    }
    if far_y > 0.0 && !set {
        order = [[ver[0], hor[0]], [ver[1], hor[1]]];
        set = true;
    }
    if far_x > 0.0 && !set {
        order = [[hor[0], ver[0]], [hor[1], ver[1]]];
    }
    for i in 0..2 {
        if dir[i] != 0 {
            continue;
        }
        if order[i][0] & ports[i] == 0 {
            order[i][0] = order[i][1];
        }
        let first = [
            order[i][0],
            order[i][1],
            order[1 - i][i],
            order[1 - i][1 - i],
        ]
        .into_iter()
        .map(|d| d & ports[i])
        .find(|d| *d != 0)
        .unwrap_or(ports[i]);
        dir[i] = first;
        if ports[i].count_ones() == 1 {
            dir[i] = ports[i];
        }
    }
    let number = |d: u8| -> usize {
        match d {
            EAST => 3,
            WEST => 1,
            NORTH => 2,
            _ => 4,
        }
    };
    let index = |d: u8| (number(d) + 4 - quad - 1) % 4;
    let pattern = PATTERNS[index(dir[0])][index(dir[1])];

    let mut way = [[0.0f64; 2]; 14];
    let b = geo[0];
    way[0] = match dir[0] {
        WEST => [b.x - js, b.y + share[0][1] * b.h],
        SOUTH => [b.x + share[0][0] * b.w, b.bottom() + js],
        EAST => [b.right() + js, b.y + share[0][1] * b.h],
        _ => [b.x + share[0][0] * b.w, b.y - js],
    };
    let mut at = 0;
    let across = |d: u8| if d & (EAST | WEST) > 0 { 0 } else { 1 };
    let mut last = across(dir[0]);
    let first = last;
    for &step in pattern {
        let mut turn = number((step & 0xf) as u8) + quad;
        if turn > 4 {
            turn -= 4;
        }
        let v = VECTORS[turn - 1];
        let now = if !turn.is_multiple_of(2) { 0 } else { 1 };
        if now != last {
            at += 1;
            way[at] = way[at - 1];
        }
        let (tar, sou) = (step & TARGET > 0, step & SOURCE > 0);
        let mut side = ((step & SIDES) >> 5) << quad;
        if side > 0xf {
            side >>= 4;
        }
        let center = step & CENTER > 0;
        if (sou || tar) && side < 9 {
            let i = if sou { 0 } else { 1 };
            let to = if center && now == 0 {
                geo[i].x + share[i][0] * geo[i].w
            } else if center {
                geo[i].y + share[i][1] * geo[i].h
            } else {
                limit(i, side)
            };
            let more = (to - way[at][now]) * v[now];
            if more > 0.0 {
                way[at][now] += v[now] * more;
            }
        } else if center {
            way[at][0] += v[0] * gap(turn) / 2.0;
            way[at][1] += v[1] * gap(turn) / 2.0;
        }
        if at > 0 && way[at][now] == way[at - 1][now] {
            at -= 1;
        } else {
            last = now;
        }
    }
    let mut out: Vec<P> = Vec::new();
    for (i, w) in way.iter().enumerate().take(at + 1) {
        if i == at {
            let same = usize::from(across(dir[1]) != first);
            if same != (at + 1) % 2 {
                break;
            }
        }
        let q = p(round1(w[0]), round1(w[1]));
        if out.last() != Some(&q) {
            out.push(q);
        }
    }
    out
}

/// Straight parts at right angles through the hints.
pub fn segments(e: &Ends) -> Vec<P> {
    let tol = 1.0;
    let mut temp: Vec<P> = Vec::new();
    let mut horizontal = true;
    let start = e.from.or(e.source.map(|b| b.center()));
    let mut hint = start;
    if let (false, Some(mut pt)) = (e.hints.is_empty(), start) {
        let mut hints = e.hints.to_vec();
        let near = |h: &mut P, q: P| {
            if (h.x - q.x).abs() < tol {
                h.x = q.x;
            }
            if (h.y - q.y).abs() < tol {
                h.y = q.y;
            }
        };
        near(&mut hints[0], pt);
        if let (Some(q), Some(h)) = (e.to, hints.last_mut()) {
            near(h, q);
        }
        let mut h = hints[0];
        let mut term = (e.source, e.from);
        let mut current = h;
        for i in 0..2 {
            let (area, fixed) = term;
            let area = if fixed.is_some() { None } else { area };
            let ver_fixed = fixed.is_some_and(|q| q.x == current.x);
            let hor_fixed = fixed.is_some_and(|q| q.y == current.y);
            let in_hor = area.is_some_and(|b| current.y >= b.y && current.y <= b.bottom());
            let in_ver = area.is_some_and(|b| current.x >= b.x && current.x <= b.right());
            let hor = hor_fixed || (fixed.is_none() && in_hor);
            let ver = ver_fixed || (fixed.is_none() && in_ver);
            if !(i == 0 && hor && ver) && (hor || ver) {
                horizontal = hor;
                if i == 1 {
                    horizontal = if hints.len().is_multiple_of(2) {
                        hor
                    } else {
                        ver
                    };
                }
                break;
            }
            term = (e.target, e.to);
            current = *hints.last().unwrap_or(&h);
            if ver_fixed && hor_fixed && hints.len() > 1 {
                hints.remove(0);
            }
        }
        let off = |v: f64, fixed: Option<f64>, side: Option<(f64, f64)>| match (fixed, side) {
            (Some(q), _) => q != v,
            (None, Some((lo, hi))) => v < lo || v > hi,
            _ => false,
        };
        let ys = e.source.map(|b| (b.y, b.bottom()));
        let xs = e.source.map(|b| (b.x, b.right()));
        if horizontal && off(h.y, e.from.map(|q| q.y), ys) {
            temp.push(p(pt.x, h.y));
        } else if !horizontal && off(h.x, e.from.map(|q| q.x), xs) {
            temp.push(p(h.x, pt.y));
        }
        if horizontal {
            pt.y = h.y;
        } else {
            pt.x = h.x;
        }
        for q in hints {
            horizontal = !horizontal;
            h = q;
            if horizontal {
                pt.y = h.y;
            } else {
                pt.x = h.x;
            }
            temp.push(pt);
        }
        hint = Some(h);
        let ys = e.target.map(|b| (b.y, b.bottom()));
        let xs = e.target.map(|b| (b.x, b.right()));
        if let Some(end) = e.to.or(e.target.map(|b| b.center())) {
            if horizontal && off(h.y, e.to.map(|q| q.y), ys) {
                temp.push(p(end.x, h.y));
            } else if !horizontal && off(h.x, e.to.map(|q| q.x), xs) {
                temp.push(p(h.x, end.y));
            }
        }
    } else if let (Some(h), Some(end)) = (hint, e.to.or(e.target.map(|b| b.center()))) {
        let out = match (e.to, e.target) {
            (Some(q), _) => q.y != h.y,
            (None, Some(b)) => h.y < b.y || h.y > b.bottom(),
            _ => false,
        };
        if out {
            temp.push(p(end.x, h.y));
        }
    }
    let _ = hint;
    if let (None, Some(b)) = (e.from, e.source) {
        while temp.first().is_some_and(|q| holds(&b, q.x, q.y)) {
            temp.remove(0);
        }
    }
    if let (None, Some(b)) = (e.to, e.target) {
        while temp.last().is_some_and(|q| holds(&b, q.x, q.y)) {
            temp.pop();
        }
    }
    let mut out: Vec<P> = Vec::new();
    let mut last = None;
    for q in temp {
        let q = p(round1(q.x), round1(q.y));
        if last.is_none_or(|l: P| (l.x - q.x).abs() >= tol || (l.y - q.y).abs() >= tol) {
            out.push(q);
            last = Some(q);
        }
    }
    if let (Some(to), Some(l)) = (e.to, out.last()) {
        if (to.x - l.x).abs() <= tol && (to.y - l.y).abs() <= tol {
            out.pop();
            if let Some(l) = out.last_mut() {
                if (l.x - to.x).abs() < tol {
                    l.x = to.x;
                }
                if (l.y - to.y).abs() < tol {
                    l.y = to.y;
                }
            }
        }
    }
    out
}

/// One part across, halfway or through the first hint.
pub fn elbow(e: &Ends, prefer_vertical: bool) -> Vec<P> {
    let hint = e.hints.first().copied();
    let (mut ver, mut hor) = (false, false);
    if let (Some(s), Some(t)) = (e.source, e.target) {
        if let Some(q) = hint {
            let u = s.union(&t);
            ver = q.y < u.y || q.y > u.bottom();
            hor = q.x < u.x || q.x > u.right();
        } else {
            ver = s.x.max(t.x) == s.right().min(t.right());
            if !ver {
                hor = s.y.max(t.y) == s.bottom().min(t.bottom());
            }
        }
    }
    let vertical = !hor && (ver || prefer_vertical);
    // worked out sideways, with x and y swapped for the vertical one
    let flip = |q: P| if vertical { p(q.y, q.x) } else { q };
    let turn = |b: R| {
        if vertical {
            crate::geom::r(b.y, b.x, b.h, b.w)
        } else {
            b
        }
    };
    let side = |fixed: Option<P>, b: Option<R>| -> Option<R> {
        fixed
            .map(|q| crate::geom::r(flip(q).x, flip(q).y, 0.0, 0.0))
            .or(b.map(turn))
    };
    let (Some(s), Some(t)) = (side(e.from, e.source), side(e.to, e.target)) else {
        return Vec::new();
    };
    let hint = hint.map(flip);
    let l = s.x.max(t.x);
    let rr = s.right().min(t.right());
    let x = hint.map_or((rr + (l - rr) / 2.0).round(), |h| h.x);
    let mut y1 = s.center().y;
    let mut y2 = t.center().y;
    if let Some(h) = hint {
        if h.y >= s.y && h.y <= s.bottom() {
            y1 = h.y;
        }
        if h.y >= t.y && h.y <= t.bottom() {
            y2 = h.y;
        }
    }
    let free = |y: f64| !holds(&s, x, y) && !holds(&t, x, y);
    let mut out = Vec::new();
    if free(y1) {
        out.push(p(x, y1));
    }
    if free(y2) {
        out.push(p(x, y2));
    }
    if out.len() == 1 {
        match hint {
            Some(h) => {
                if free(h.y) {
                    out.push(p(x, h.y));
                }
            }
            None => {
                let top = s.y.max(t.y);
                let bottom = s.bottom().min(t.bottom());
                out.push(p(x, top + (bottom - top) / 2.0));
            }
        }
    }
    out.into_iter().map(flip).collect()
}

/// Out of the left or right side and into one, as between tables.
/// `lefts`: the sides that are given by where the ends are on their shape.
pub fn entity(e: &Ends, segment: f64, lefts: (Option<bool>, Option<bool>)) -> Vec<P> {
    let mut left = lefts.0.unwrap_or_else(|| match (e.source, e.target) {
        (Some(s), Some(t)) => e.to.map_or(t.right(), |q| q.x) < e.from.map_or(s.x, |q| q.x),
        _ => false,
    });
    let from = e.from.map(|q| q.x).or(e.source.map(|s| s.right()));
    let mut left2 = lefts.1.unwrap_or_else(|| match (from, e.target) {
        (Some(x), Some(t)) => x < e.to.map_or(t.x, |q| q.x),
        _ => true,
    });
    if e.from.is_none() && (e.ports.0 == WEST || e.ports.0 == EAST) {
        left = e.ports.0 == WEST;
    }
    if e.to.is_none() && (e.ports.1 == WEST || e.ports.1 == EAST) {
        left2 = e.ports.1 == WEST;
    }
    let point = |fixed: Option<P>, b: Option<R>, left: bool| {
        fixed.or(b.map(|b| p(if left { b.x } else { b.right() }, b.center().y)))
    };
    let (Some(a), Some(b)) = (point(e.from, e.source, left), point(e.to, e.target, left2)) else {
        return Vec::new();
    };
    let out = p(a.x + if left { -segment } else { segment }, a.y);
    let inn = p(b.x + if left2 { -segment } else { segment }, b.y);
    if left == left2 {
        let x = if left {
            a.x.min(b.x) - segment
        } else {
            a.x.max(b.x) + segment
        };
        vec![p(x, a.y), p(x, b.y)]
    } else if (out.x < inn.x) == left {
        let y = (a.y + b.y) / 2.0;
        vec![out, p(out.x, y), p(inn.x, y), inn]
    } else {
        vec![out, inn]
    }
}

/// From a shape back to itself.
pub fn round_trip(b: R, hint: Option<P>, segment: f64, dir: u8) -> Vec<P> {
    let hint = hint.filter(|q| !b.contains(*q));
    let c = b.center();
    let sideways = dir != NORTH && dir != SOUTH;
    let (mut x, mut y) = (0.0, 0.0);
    let (mut dx, mut dy) = (0.0, 0.0);
    if sideways {
        y = c.y;
        dy = segment;
    } else {
        x = c.x;
        dx = segment;
    }
    match hint {
        Some(q) if q.x >= b.x && q.x <= b.right() => {
            x = c.x;
            dx = (x - q.x).abs().max(dy);
            y = q.y;
            dy = 0.0;
        }
        Some(q) => {
            x = q.x;
            dy = (y - q.y).abs().max(dy);
        }
        None => match dir {
            NORTH => y = b.y - 2.0 * dx,
            SOUTH => y = b.bottom() + 2.0 * dx,
            EAST => x = b.x - 2.0 * dy,
            _ => x = b.right() + 2.0 * dy,
        },
    }
    vec![p(x - dx, y - dy), p(x + dx, y + dy)]
}

/// Where the line from `next` into a box turned by `angle` around its
/// middle meets the outline `hull` (absolute points, already turned).
/// `straight`: at a right angle where possible.
pub fn meet(hull: &[P], b: R, next: P, straight: bool) -> P {
    let c = b.center();
    let mut from = next;
    let mut aim = c;
    if straight {
        // straight in, when the next point is beside or above the box
        let across = next.x >= b.x && next.x <= b.right();
        let along = next.y >= b.y && next.y <= b.bottom();
        if across && !along {
            aim = p(next.x, c.y);
        } else if along && !across {
            aim = p(c.x, next.y);
        }
    }
    if from.dist(aim) < 1e-9 {
        return aim;
    }
    // from far outside, so that a point inside finds the side it looks at
    from = aim + (from - aim).unit() * (from.dist(aim) + b.w + b.h + 10.0);
    let n = hull.len();
    let mut best: Option<(f64, P)> = None;
    for i in 0..n {
        if let Some(q) = crate::geom::crossing(from, aim, hull[i], hull[(i + 1) % n]) {
            let d = from.dist(q);
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, q));
            }
        }
    }
    match best {
        Some((_, q)) => q,
        // the outline has a hole there: go for the middle instead
        None if aim != c => meet(hull, b, next, false),
        None => aim,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::r;

    fn ends(s: R, t: R) -> Ends<'static> {
        Ends {
            source: Some(s),
            target: Some(t),
            jetty: (20.0, 20.0),
            ports: (ALL, ALL),
            ..Default::default()
        }
    }

    /// Every part runs along an axis and the inner ones stay out of the
    /// shapes.
    fn right_angles(e: &Ends, way: &[P]) {
        for w in way.windows(2) {
            assert!(
                (w[0].x - w[1].x).abs() < 0.2 || (w[0].y - w[1].y).abs() < 0.2,
                "{way:?}"
            );
        }
        for q in way {
            for b in [e.source, e.target].into_iter().flatten() {
                assert!(!b.grow(-1.0).contains(*q), "{q:?} in {b:?}");
            }
        }
    }

    #[test]
    fn goes_around_the_shapes() {
        let s = r(0.0, 0.0, 120.0, 60.0);
        for (dx, dy) in [
            (300.0, 0.0),
            (-300.0, 0.0),
            (0.0, 200.0),
            (0.0, -200.0),
            (300.0, 200.0),
            (-300.0, 200.0),
            (300.0, -200.0),
            (-300.0, -200.0),
            (140.0, 20.0),
        ] {
            let e = ends(s, s.shift(p(dx, dy)));
            let way = orthogonal(&e);
            right_angles(&e, &way);
            // from and to fixed sides
            for a in [p(0.0, 0.5), p(1.0, 0.5), p(0.5, 0.0), p(0.5, 1.0)] {
                for b in [p(0.0, 0.5), p(1.0, 0.5), p(0.5, 0.0), p(0.5, 1.0)] {
                    let mut e = e.clone();
                    e.from = Some(s.at(a));
                    e.to = Some(e.target.unwrap().at(b));
                    let way = orthogonal(&e);
                    if e.from.unwrap().dist(e.to.unwrap()) >= 40.0 {
                        right_angles(&e, &way);
                        let mut all = vec![e.from.unwrap()];
                        all.extend(way);
                        all.push(e.to.unwrap());
                        for w in all.windows(2) {
                            assert!(
                                (w[0].x - w[1].x).abs() < 0.2 || (w[0].y - w[1].y).abs() < 0.2,
                                "{a:?} {b:?} {dx} {dy}: {all:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn as_drawio_routes() {
        // right of each other: out of the right side, up or down halfway
        let e = ends(r(0.0, 0.0, 100.0, 40.0), r(200.0, 100.0, 100.0, 40.0));
        assert_eq!(orthogonal(&e), vec![p(250.0, 20.0)]);
        let mut e2 = e.clone();
        e2.from = Some(p(100.0, 20.0));
        e2.to = Some(p(200.0, 120.0));
        assert_eq!(orthogonal(&e2), vec![p(150.0, 20.0), p(150.0, 120.0)]);
        assert_eq!(elbow(&e, false), vec![p(150.0, 20.0), p(150.0, 120.0)]);
        assert_eq!(elbow(&e, true), vec![p(50.0, 70.0), p(250.0, 70.0)]);
        assert_eq!(
            entity(&e, 30.0, (None, None)),
            vec![p(130.0, 20.0), p(170.0, 120.0)]
        );
    }

    #[test]
    fn meets_the_outline() {
        let b = r(0.0, 0.0, 100.0, 40.0);
        let hull = b.corners();
        assert_eq!(meet(&hull, b, p(200.0, 20.0), false), p(100.0, 20.0));
        assert_eq!(meet(&hull, b, p(20.0, 200.0), true), p(20.0, 40.0));
        assert_eq!(meet(&hull, b, b.center(), false), b.center());
    }
}
