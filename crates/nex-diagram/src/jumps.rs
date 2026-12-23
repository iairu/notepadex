//! Line jumps: the small bridges draw.io draws where a connector crosses
//! one that was painted before it (ported from its `Graph.js`).
//!
//! draw.io is Copyright (c) JGraph Ltd, licensed under the Apache License,
//! Version 2.0.

use crate::geom::{crossing, segment_distance, Path, P};
use crate::shapes::round_poly;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Arc,
    Gap,
    Sharp,
    Line,
}

impl Kind {
    pub fn named(name: &str) -> Option<Kind> {
        Some(match name {
            "arc" => Kind::Arc,
            "gap" => Kind::Gap,
            "sharp" => Kind::Sharp,
            "line" => Kind::Line,
            _ => return None,
        })
    }
}

/// A connector as others cross it.
pub struct Track {
    pub points: Vec<P>,
    /// It is the painted curve, in many short parts.
    pub curved: bool,
}

/// Where a connector jumps: the part of its line (by the point it begins
/// at), and the crossing.
pub type Jump = (usize, P);

/// Points on a straight line between their neighbours are none.
pub fn bare(points: &[P]) -> Vec<P> {
    let mut out: Vec<P> = Vec::with_capacity(points.len());
    for (i, q) in points.iter().enumerate() {
        if let (Some(a), Some(b)) = (out.last(), points.get(i + 1)) {
            if segment_distance(*q, *a, *b) < 1.0 {
                continue;
            }
        }
        out.push(*q);
    }
    out
}

/// Where `me` crosses `others`. `work` is what may still be spent.
pub fn find(me: &Track, others: &[&Track], work: &mut usize) -> Vec<Jump> {
    let mut out: Vec<Jump> = Vec::new();
    let v = &me.points;
    let near = |a: P, b: P| (a.x - b.x).abs() <= 0.5 && (a.y - b.y).abs() <= 0.5;
    let (Some(first), Some(last)) = (v.first(), v.last()) else {
        return out;
    };
    for (i, w) in v.windows(2).enumerate() {
        let (a, b) = (w[0], w[1]);
        let (low, high) = (p_min(a, b), p_max(a, b));
        let mut here: Vec<P> = Vec::new();
        for o in others {
            let u = &o.points;
            if *work < u.len() {
                return out;
            }
            *work -= u.len();
            for k in 1..u.len() {
                let (c, d) = (u[k - 1], u[k]);
                let (l, h) = (p_min(c, d), p_max(c, d));
                if l.x > high.x || h.x < low.x || l.y > high.y || h.y < low.y {
                    continue;
                }
                let Some(q) = crossing(a, b, c, d) else {
                    continue;
                };
                let at_end = if me.curved {
                    near(q, *first) || near(q, *last)
                } else {
                    near(q, a) || near(q, b)
                };
                if at_end {
                    continue;
                }
                // two that only touch, or run along each other, do not cross
                let along = |from: Option<P>, at: P| {
                    !o.curved
                        && from.is_some_and(|f| {
                            segment_distance(f, a, b) <= 0.5 && segment_distance(at, a, b) <= 0.5
                        })
                };
                let before = k.checked_sub(2).map(|k| u[k]);
                if along(before, c) || along(u.get(k + 1).copied(), d) {
                    continue;
                }
                here.push(q);
            }
        }
        here.sort_by(|x, y| x.dist(a).total_cmp(&y.dist(a)));
        for q in here {
            if !out.last().is_some_and(|l| near(l.1, q)) {
                out.push((i, q));
            }
        }
    }
    out
}

fn p_min(a: P, b: P) -> P {
    P {
        x: a.x.min(b.x),
        y: a.y.min(b.y),
    }
}

fn p_max(a: P, b: P) -> P {
    P {
        x: a.x.max(b.x),
        y: a.y.max(b.y),
    }
}

/// How a line jumps.
pub struct Look {
    pub kind: Kind,
    /// Half the length of a jump.
    pub size: f64,
    /// The radius of the corners.
    pub arc: f64,
}

/// The line through `points` with its `jumps`.
pub fn path(points: &[P], curved: bool, jumps: &[Jump], look: &Look) -> Path {
    // each jump: the part, where it begins and where it ends
    let mut cuts: Vec<(usize, P, usize, P)> = Vec::new();
    if curved {
        let mut far = vec![0.0];
        for w in points.windows(2) {
            far.push(far[far.len() - 1] + w[0].dist(w[1]));
        }
        let whole = far[far.len() - 1];
        let at = |d: f64| {
            let k = far.partition_point(|f| *f <= d).clamp(1, points.len() - 1);
            let part = (far[k] - far[k - 1]).max(1e-9);
            (
                k - 1,
                points[k - 1].lerp(points[k], (d - far[k - 1]) / part),
            )
        };
        let mut last = 0.0;
        for (i, q) in jumps {
            let d = far[*i] + points[*i].dist(*q);
            if d - look.size > last && d + look.size < whole {
                last = d + look.size;
                let ((i, a), (k, b)) = (at(d - look.size), at(last));
                cuts.push((i, a, k, b));
            }
        }
    } else {
        for (n, (i, q)) in jumps.iter().enumerate() {
            let side = |j: Option<&Jump>, corner: P| match j {
                Some((k, q)) if k == i => *q,
                _ => corner,
            };
            let before = side(n.checked_sub(1).map(|n| &jumps[n]), points[*i]);
            let after = side(jumps.get(n + 1), points[i + 1]);
            if q.dist(before) > look.size && q.dist(after) > look.size {
                let d = (points[i + 1] - points[*i]).unit() * look.size;
                cuts.push((*i, *q - d, *i, *q + d));
            }
        }
    }
    let mut out = Path::new();
    let mut run = vec![points[0]];
    let mut from = 0;
    let mut joined = false;
    let flush = |out: &mut Path, run: &[P], joined: bool| {
        let part = round_poly(run, look.arc, false);
        out.0.extend(part.0.into_iter().skip(usize::from(joined)));
    };
    for (i, a, k, b) in cuts {
        run.extend(&points[from + 1..=i]);
        run.push(a);
        flush(&mut out, &run, joined);
        from = k;
        run = vec![b];
        joined = matches!(look.kind, Kind::Arc | Kind::Sharp);
        let n = (b - a) * 0.5;
        let f = if n.x.round() < 0.0 || (n.x.round() == 0.0 && n.y.round() <= 0.0) {
            1.0
        } else {
            -1.0
        };
        let up = P {
            x: -n.y * f,
            y: n.x * f,
        };
        match look.kind {
            Kind::Sharp => {
                let (c, d) = (a + up, b + up);
                out.l(c.x, c.y).l(d.x, d.y).l(b.x, b.y);
            }
            Kind::Arc => {
                let (c, d) = (a + up * 1.3, b + up * 1.3);
                out.c(c.x, c.y, d.x, d.y, b.x, b.y);
            }
            Kind::Line => {
                for q in [a, b] {
                    let (c, d) = (q - up, q + up);
                    out.m(c.x, c.y).l(d.x, d.y);
                }
            }
            Kind::Gap => {}
        }
    }
    run.extend(&points[from + 1..]);
    flush(&mut out, &run, joined);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{p, Seg};

    fn track(points: &[(f64, f64)]) -> Track {
        Track {
            points: points.iter().map(|q| p(q.0, q.1)).collect(),
            curved: false,
        }
    }

    #[test]
    fn a_line_jumps_over_what_it_crosses() {
        let me = track(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)]);
        let across = track(&[(50.0, -50.0), (50.0, 50.0)]);
        let low = track(&[(0.0, 60.0), (200.0, 60.0)]);
        let shares = track(&[(100.0, 0.0), (200.0, 0.0)]);
        let mut work = 1000;
        let jumps = find(&me, &[&low, &across, &shares], &mut work);
        assert_eq!(jumps, [(0, p(50.0, 0.0)), (1, p(100.0, 60.0))]);
        let look = |kind| Look {
            kind,
            size: 4.0,
            arc: 0.0,
        };
        let arc = path(&me.points, false, &jumps, &look(Kind::Arc));
        assert_eq!(arc.0.iter().filter(|s| matches!(s, Seg::C(..))).count(), 2);
        assert_eq!(arc.0.iter().filter(|s| matches!(s, Seg::M(_))).count(), 1);
        // it jumps up
        assert!(matches!(arc.0[2], Seg::C(c, ..) if c.y < -4.0));
        let gap = path(&me.points, false, &jumps, &look(Kind::Gap));
        assert_eq!(
            gap.0[..3],
            [
                Seg::M(p(0.0, 0.0)),
                Seg::L(p(46.0, 0.0)),
                Seg::M(p(54.0, 0.0))
            ]
        );
        let line = path(&me.points, false, &jumps, &look(Kind::Line));
        assert_eq!(line.0.iter().filter(|s| matches!(s, Seg::M(_))).count(), 7);
        // no room
        let wide = Look {
            size: 60.0,
            ..look(Kind::Arc)
        };
        assert_eq!(path(&me.points, false, &jumps, &wide).0.len(), 3);
        // nothing left to spend
        assert!(find(&me, &[&low], &mut 1).is_empty());
    }

    #[test]
    fn a_curve_jumps_along_itself() {
        let n = 40;
        let me = Track {
            points: (0..=n)
                .map(|k| {
                    let t = f64::from(k) / f64::from(n) * std::f64::consts::PI;
                    p(100.0 * (1.0 - t.cos()), -100.0 * t.sin())
                })
                .collect(),
            curved: true,
        };
        let across = track(&[(100.0, -150.0), (100.0, 0.0)]);
        let jumps = find(&me, &[&across], &mut 1000);
        assert_eq!(jumps.len(), 1);
        let look = Look {
            kind: Kind::Gap,
            size: 10.0,
            arc: 0.0,
        };
        let cut = path(&me.points, true, &jumps, &look);
        let moves: Vec<P> = cut
            .0
            .iter()
            .filter_map(|s| match s {
                Seg::M(q) => Some(*q),
                _ => None,
            })
            .collect();
        assert_eq!(moves.len(), 2);
        assert!((moves[1].x - 110.0).abs() < 0.5, "{moves:?}");
    }
}
