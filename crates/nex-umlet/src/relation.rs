//! Relations: a line through several points, what is at its ends, and the
//! texts along it.

use crate::draw::*;
use crate::file::{Element, GRID};
use crate::text::Props;

/// The points of `additional_attributes`: `x;y;x;y`, from the element's
/// corner.
pub fn parse_points(s: &str) -> Vec<Pt> {
    let n: Vec<f64> = s
        .split(';')
        .filter_map(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .collect();
    n.as_chunks::<2>()
        .0
        .iter()
        .map(|c| pt(c[0], c[1]))
        .collect()
}

pub fn write_points(points: &[Pt], whole: bool) -> String {
    points
        .iter()
        .flat_map(|p| [p.x, p.y])
        .map(|v| {
            if whole {
                format!("{}", v.round() as i64)
            } else {
                format!("{v:?}")
            }
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// The points of relation `e`, in the diagram.
pub fn points(e: &Element) -> Vec<Pt> {
    let at = pt(e.rect.x, e.rect.y);
    let mut p: Vec<Pt> = parse_points(&e.additional)
        .into_iter()
        .map(|p| p + at)
        .collect();
    if p.len() < 2 {
        let c = e.rect.center();
        p = vec![pt(e.rect.x + GRID, c.y), pt(e.rect.right() - GRID, c.y)];
    }
    p
}

/// Lays relation `e` through `points`, and its box around them and its
/// texts.
pub fn set_points(e: &mut Element, points: &[Pt]) {
    let Some(b) = Rect::around(points.iter().copied()) else {
        return;
    };
    let mut b = b.expand(GRID);
    let drawn = draw_through(e, points, &Look::PRINT);
    if let Some(t) = drawn.ok().and_then(|s| bounds(&s, &Helvetica)) {
        b = b.union(&t);
    }
    let x = (b.x / GRID).floor() * GRID;
    let y = (b.y / GRID).floor() * GRID;
    e.rect = Rect::new(
        x,
        y,
        ((b.right() - x) / GRID).ceil() * GRID,
        ((b.bottom() - y) / GRID).ceil() * GRID,
    );
    let local: Vec<Pt> = points.iter().map(|p| *p - pt(x, y)).collect();
    e.additional = write_points(&local, e.is_old());
}

/// What a relation has at one of its ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Open,
    Triangle(bool),
    Diamond(bool),
    /// `>` at the start: opens towards the element (many).
    Crow,
    CrowCircle,
    CrowBar,
    /// `|<` : an arrow that ends at a bar.
    ArrowBar,
    Bar,
    TwoBars,
    Cross,
    SmallCircle,
    Circle,
    Plus,
    /// `)` at the start: a socket.
    Socket,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct End {
    mark: Option<Mark>,
    /// `[text]`: a box, with a text or a sign in it.
    boxed: Option<String>,
}

/// The marks of the start of a line, longest first.
const MARKS: [(&str, Mark); 17] = [
    ("<<<<<", Mark::Diamond(true)),
    ("<<<<", Mark::Diamond(false)),
    ("<<<", Mark::Triangle(true)),
    ("<<", Mark::Triangle(false)),
    ("(+)", Mark::Plus),
    ("()", Mark::Circle),
    ("|<", Mark::ArrowBar),
    ("||", Mark::TwoBars),
    (">o", Mark::CrowCircle),
    (">|", Mark::CrowBar),
    ("<", Mark::Open),
    (">", Mark::Crow),
    ("|", Mark::Bar),
    ("x", Mark::Cross),
    ("o", Mark::SmallCircle),
    (")", Mark::Socket),
    ("", Mark::Open),
];

/// Older versions counted differently.
const OLD_MARKS: [(&str, Mark); 13] = [
    ("<<<<<<", Mark::Triangle(true)),
    ("<<<<<", Mark::Triangle(true)),
    ("<<<<", Mark::Diamond(true)),
    ("<<<", Mark::Diamond(false)),
    ("<<", Mark::Triangle(false)),
    ("<()", Mark::Circle),
    ("()", Mark::Circle),
    ("<x", Mark::Cross),
    ("x", Mark::Cross),
    ("<(+)", Mark::Plus),
    ("<", Mark::Open),
    (")", Mark::Socket),
    ("", Mark::Open),
];

/// The start of a line, read off `s`: returns what follows it.
fn read_end<'a>(s: &'a str, marks: &[(&str, Mark)], old: bool) -> (End, &'a str) {
    let mut end = End::default();
    let mut s = s;
    // (older versions: `<[text]`)
    if old && s.starts_with("<[") {
        s = &s[1..];
    }
    if let Some(r) = s.strip_prefix('[') {
        if let Some(i) = r.find(']') {
            end.boxed = Some(r[..i].to_string());
            s = &r[i + 1..];
        }
    }
    for (m, mark) in marks {
        if !m.is_empty() && s.starts_with(m) {
            end.mark = Some(*mark);
            s = &s[m.len()..];
            break;
        }
    }
    (end, s)
}

/// The mirror image of the end of a line, which reads as a start.
fn mirrored(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    let mut parts: Vec<String> = Vec::new();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('[') {
            if let Some(i) = r.find(']') {
                parts.push(format!("[{}]", &r[..i]));
                rest = &r[i + 1..];
                continue;
            }
        }
        let c = rest.chars().next().unwrap_or(' ');
        parts.push(
            match c {
                '<' => '>',
                '>' => '<',
                '(' => ')',
                ')' => '(',
                c => c,
            }
            .to_string(),
        );
        rest = &rest[c.len_utf8()..];
    }
    for p in parts.iter().rev() {
        out.push_str(p);
    }
    out
}

struct Line {
    start: End,
    end: End,
    dash: Dash,
    double: bool,
}

fn read_line(lt: &str, old: bool) -> Result<Line, String> {
    let marks: &[(&str, Mark)] = if old { &OLD_MARKS } else { &MARKS };
    let bad = || {
        format!(
            "lt={lt}\nA line is - or . or .. between two ends.\n\
             Ends: < << <<< <<<< <<<<< () (+) ) x o | || >o >| [text]"
        )
    };
    let (start, rest) = read_end(lt.trim(), marks, old);
    let (dash, double, rest) = if let Some(r) = rest.strip_prefix("..") {
        (Dash::Dotted, false, r)
    } else if let Some(r) = rest.strip_prefix('.') {
        (Dash::Dashed, false, r)
    } else if let Some(r) = rest.strip_prefix('-') {
        (Dash::Solid, false, r)
    } else if let Some(r) = rest.strip_prefix('=').filter(|_| old) {
        (Dash::Solid, true, r)
    } else if old {
        // words older versions drew on the line (EER diagrams)
        let dash = if rest.contains('.') {
            Dash::Dashed
        } else {
            Dash::Solid
        };
        let tail = rest.trim_start_matches(|c: char| !"-.".contains(c));
        (dash, false, tail.trim_start_matches(['-', '.']))
    } else {
        return Err(bad());
    };
    let tail = mirrored(rest);
    let (end, left) = read_end(&tail, marks, old);
    if !left.is_empty() && !old {
        return Err(bad());
    }
    Ok(Line {
        start,
        end,
        dash,
        double,
    })
}

/// What relation `e` has at its start and its end, and how its line is
/// drawn.
pub fn ends(e: &Element) -> Result<(Option<Mark>, Option<Mark>, Dash), String> {
    let p = Props::parse(&e.text, &KEYS)?;
    let line = read_line(p.value("lt").unwrap_or("-"), e.is_old())?;
    Ok((line.start.mark, line.end.mark, line.dash))
}

pub const KEYS: [&str; 15] = [
    "lt", "m1", "m2", "r1", "r2", "q1", "q2", "m1pos", "m2pos", "r1pos", "r2pos", "p1", "p2",
    "halign", "valign",
];

/// `[-length, height]`: a head like UMLet's, 30 degrees to each side.
const HEAD: (f64, f64) = (11.25, 6.5);

/// Draws relation `e`, in the diagram's points.
pub fn draw(e: &Element, look: &Look) -> Result<Vec<Shape>, String> {
    draw_through(e, &points(e), look)
}

fn over(top: Rgba, under: Rgba) -> Rgba {
    let a = f64::from(top[3]) / 255.0;
    let m = |i: usize| (f64::from(top[i]) * a + f64::from(under[i]) * (1.0 - a)).round() as u8;
    [m(0), m(1), m(2), 255]
}

fn draw_through(e: &Element, points: &[Pt], look: &Look) -> Result<Vec<Shape>, String> {
    let p = Props::parse(&e.text, &KEYS)?;
    let line = read_line(p.value("lt").unwrap_or("-"), e.is_old())?;
    let mut pen = p.pen(look);
    pen.dash = line.dash;
    // an end without a fill hides the line behind it
    let hollow = over(pen.bg, look.paper);
    pen.bg = CLEAR;
    let n = points.len();
    if line.double {
        for w in points.windows(2) {
            let d = unit(w[0], w[1]);
            let side = pt(-d.y, d.x) * 2.5;
            pen.lines(&[w[0] + side, w[1] + side]);
            pen.lines(&[w[0] - side, w[1] - side]);
        }
    } else {
        pen.lines(points);
    }
    pen.solid(|pen| {
        pen.filled(hollow, |pen| {
            let ends = [
                (&line.start, points[0], points[1], p.value("q1")),
                (&line.end, points[n - 1], points[n - 2], p.value("q2")),
            ];
            for (end, at, next, q) in ends {
                draw_end(pen, end, at, next, q);
            }
        });
    });
    labels(&mut pen, &p, points);
    Ok(pen.shapes)
}

/// From `a` towards `b`, one point long.
fn unit(a: Pt, b: Pt) -> Pt {
    let l = a.distance(b);
    if l == 0.0 {
        pt(1.0, 0.0)
    } else {
        (b - a) * (1.0 / l)
    }
}

fn draw_end(pen: &mut Pen, end: &End, at: Pt, next: Pt, qualifier: Option<&str>) {
    let d = unit(at, next);
    let side = pt(-d.y, d.x);
    // `along` the line from the end, `out` to its side
    let mut tip = at;
    let boxed = end.boxed.as_deref().or(qualifier.filter(|q| !q.is_empty()));
    if let Some(text) = boxed {
        let size = std::mem::replace(&mut pen.size, 12.0);
        let sign = matches!(text, "<" | ">" | "^" | "v" | "=");
        let w = if sign || text.is_empty() {
            20.0
        } else {
            (pen.text_width(text) + 9.0).max(20.0)
        };
        pen.rect(Rect::new(at.x - w / 2.0, at.y - 10.0, w, 20.0));
        let ink = pen.fg;
        let tri = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| {
            poly(
                &[at + pt(a.0, a.1), at + pt(b.0, b.1), at + pt(c.0, c.1)],
                true,
            )
        };
        let sign = match text {
            ">" => Some(tri((-4.0, -4.0), (-4.0, 4.0), (4.0, 0.0))),
            "<" => Some(tri((4.0, -4.0), (4.0, 4.0), (-4.0, 0.0))),
            "^" => Some(tri((-4.0, 4.0), (4.0, 4.0), (0.0, -4.0))),
            "v" => Some(tri((-4.0, -4.0), (4.0, -4.0), (0.0, 4.0))),
            _ => None,
        };
        if let Some(s) = sign {
            let stroke = pen.stroke();
            pen.path(s, Some(ink), stroke);
        } else if text == "=" {
            pen.lines(&[at + pt(-6.0, -2.0), at + pt(6.0, -2.0), at + pt(1.0, -6.0)]);
            pen.lines(&[at + pt(6.0, 2.0), at + pt(-6.0, 2.0), at + pt(-1.0, 6.0)]);
        } else {
            pen.text(text, at + pt(0.0, 5.0), Align::Center);
        }
        pen.size = size;
        // the arrow starts where the line leaves the box
        let tx = if d.x == 0.0 {
            f64::INFINITY
        } else {
            w / 2.0 / d.x.abs()
        };
        let ty = if d.y == 0.0 {
            f64::INFINITY
        } else {
            10.0 / d.y.abs()
        };
        tip = at + d * tx.min(ty);
    }
    let Some(mark) = end.mark else {
        return;
    };
    let k = |along: f64, out: f64| tip + d * along + side * out;
    let ink = pen.fg;
    let (len, half) = HEAD;
    let filled = |pen: &mut Pen, black: bool, s: Vec<Seg>| {
        if black {
            pen.filled(ink, |pen| pen.area(s));
        } else {
            pen.area(s);
        }
    };
    match mark {
        Mark::Open => pen.lines(&[k(len, half), k(0.0, 0.0), k(len, -half)]),
        Mark::ArrowBar => {
            pen.lines(&[k(len, half), k(0.0, 0.0), k(len, -half)]);
            pen.lines(&[k(0.0, 10.0), k(0.0, -10.0)]);
        }
        Mark::Triangle(black) => {
            let s = poly(&[k(len, half), k(0.0, 0.0), k(len, -half)], true);
            filled(pen, black, s);
        }
        Mark::Diamond(black) => {
            let s = poly(
                &[k(len, half), k(0.0, 0.0), k(len, -half), k(2.0 * len, 0.0)],
                true,
            );
            filled(pen, black, s);
        }
        Mark::Crow | Mark::CrowCircle | Mark::CrowBar => {
            pen.lines(&[k(0.0, half), k(len, 0.0), k(0.0, -half)]);
            match mark {
                Mark::CrowCircle => pen.circle(k(len + 5.0, 0.0), 5.0),
                Mark::CrowBar => pen.lines(&[k(len, 10.0), k(len, -10.0)]),
                _ => {}
            }
        }
        Mark::Bar => pen.lines(&[k(12.0, 10.0), k(12.0, -10.0)]),
        Mark::TwoBars => {
            pen.lines(&[k(12.0, 10.0), k(12.0, -10.0)]);
            pen.lines(&[k(17.0, 10.0), k(17.0, -10.0)]);
        }
        Mark::Cross => {
            pen.lines(&[k(6.0, 6.0), k(18.0, -6.0)]);
            pen.lines(&[k(6.0, -6.0), k(18.0, 6.0)]);
        }
        Mark::SmallCircle => pen.circle(k(19.0, 0.0), 5.0),
        Mark::Circle => pen.circle(k(0.0, 0.0), 10.0),
        Mark::Plus => {
            pen.circle(k(0.0, 0.0), 10.0);
            let c = k(0.0, 0.0);
            pen.lines(&[c + pt(-5.0, 0.0), c + pt(5.0, 0.0)]);
            pen.lines(&[c + pt(0.0, -5.0), c + pt(0.0, 5.0)]);
        }
        Mark::Socket => {
            let c = k(-15.0, 0.0);
            let angle = (-d.y).atan2(d.x).to_degrees();
            let s = arc(
                Rect::new(c.x - 15.0, c.y - 15.0, 30.0, 30.0),
                angle - 90.0,
                180.0,
            );
            let stroke = pen.stroke();
            pen.path(s, None, stroke);
        }
    }
}

/// The point halfway along the line, and the direction there.
pub fn middle(points: &[Pt]) -> (Pt, Pt) {
    let total: f64 = points.windows(2).map(|w| w[0].distance(w[1])).sum();
    let mut left = total / 2.0;
    for w in points.windows(2) {
        let l = w[0].distance(w[1]);
        if l > 0.0 && left <= l {
            let d = unit(w[0], w[1]);
            return (w[0] + d * left, d);
        }
        left -= l;
    }
    (points[0], pt(1.0, 0.0))
}

fn flat(d: Pt) -> bool {
    d.x.abs() > d.y.abs() + 1e-9
}

/// `teaches to >` points along the line.
fn direction_signs(l: &str) -> String {
    for (mark, sign) in [
        ("<", '\u{25c4}'),
        (">", '\u{25ba}'),
        ("^", '\u{25b2}'),
        ("v", '\u{25bc}'),
    ] {
        if let Some(r) = l.strip_suffix(mark).filter(|r| r.ends_with(' ')) {
            return format!("{r}{sign}");
        }
        if let Some(r) = l.strip_prefix(mark).filter(|r| r.starts_with(' ')) {
            return format!("{sign}{r}");
        }
    }
    l.to_string()
}

fn labels(pen: &mut Pen, p: &Props, points: &[Pt]) {
    let lh = pen.line_height();
    let lines: Vec<String> = p
        .lines
        .iter()
        .map(|l| direction_signs(l))
        .collect::<Vec<_>>();
    let used = lines
        .iter()
        .rposition(|l| !l.is_empty())
        .map_or(0, |i| i + 1);
    let (mid, d) = middle(points);
    for (i, l) in lines[..used].iter().enumerate() {
        if flat(d) {
            // the first above the line, the others below
            let y = mid.y - 4.0 + lh * i as f64;
            pen.text(l, pt(mid.x, y), Align::Center);
        } else {
            let y = mid.y - lh * used as f64 / 2.0 + lh * (i as f64 + 1.0);
            pen.text(l, pt(mid.x + 4.0, y), Align::Left);
        }
    }
    let n = points.len();
    for (end, next, m, r) in [
        (points[0], points[1], "m1", "r1"),
        (points[n - 1], points[n - 2], "m2", "r2"),
    ] {
        let d = unit(end, next);
        let at = end + d * 18.5;
        for (key, first) in [(m, true), (r, false)] {
            let Some(v) = p.value(key).filter(|v| !v.is_empty()) else {
                continue;
            };
            let parts: Vec<&str> = v.split("\\n").collect();
            let moved = p
                .value(&format!("{key}pos"))
                .and_then(|v| {
                    let (x, y) = v.split_once(',')?;
                    Some(pt(x.trim().parse().ok()?, y.trim().parse().ok()?))
                })
                .unwrap_or_default();
            let step = lh - BASELINE;
            let k = parts.len() as f64;
            for (i, part) in parts.iter().enumerate() {
                let i = i as f64;
                let (at, align) = if flat(d) {
                    let y = if first {
                        at.y + lh - 2.5 + step * i
                    } else {
                        at.y - 4.0 - step * (k - 1.0 - i)
                    };
                    let align = if d.x > 0.0 { Align::Left } else { Align::Right };
                    (pt(at.x, y), align)
                } else {
                    let slot = if first { 0.0 } else { lh };
                    let y = if d.y > 0.0 {
                        at.y + 10.0 + slot + step * i
                    } else {
                        at.y + 1.5 - slot - step * (k - 1.0 - i)
                    };
                    (pt(at.x + 4.0, y), Align::Left)
                };
                pen.text(part, at + moved, align);
            }
        }
    }
}

/// How far `p` is from the line through `points`, and after which of them
/// it is nearest.
pub fn nearest(points: &[Pt], p: Pt) -> (f64, usize) {
    let mut best = (f64::INFINITY, 0);
    for (i, w) in points.windows(2).enumerate() {
        let ab = w[1] - w[0];
        let len = ab.x * ab.x + ab.y * ab.y;
        let t = if len == 0.0 {
            0.0
        } else {
            (((p.x - w[0].x) * ab.x + (p.y - w[0].y) * ab.y) / len).clamp(0.0, 1.0)
        };
        let d = p.distance(w[0] + ab * t);
        if d < best.0 {
            best = (d, i);
        }
    }
    best
}
