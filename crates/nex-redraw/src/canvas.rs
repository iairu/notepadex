//! JSON Canvas: cards, groups and the arrows between them.

use crate::sketch::*;
use nex_diagram::geom::{p, r, Align, Color, P, R};
use nex_diagram::json::{self, J};
use std::collections::{HashMap, HashSet};

const CARD: f64 = 16.0;

/// Obsidian's six colours.
fn color(c: &str) -> Option<Color> {
    Color::parse(match c {
        "1" => "#fb464c",
        "2" => "#e9973f",
        "3" => "#e0de71",
        "4" => "#44cf6e",
        "5" => "#53dfdd",
        "6" => "#a882ff",
        c => c,
    })
}

/// A card's Markdown as plain words.
fn plain(text: &str) -> String {
    let lines = text.lines().map(|l| {
        let t = l.trim_start_matches('#');
        let l = if t.len() < l.len() && t.starts_with(' ') {
            t.trim_start()
        } else {
            l
        };
        l.replace("**", "").replace("==", "").replace('`', "")
    });
    lines.collect::<Vec<_>>().join("\n").trim().to_string()
}

fn side(b: R, name: Option<&str>) -> Option<(P, P)> {
    let c = b.center();
    Some(match name? {
        "top" => (p(c.x, b.y), p(0.0, -1.0)),
        "bottom" => (p(c.x, b.bottom()), p(0.0, 1.0)),
        "left" => (p(b.x, c.y), p(-1.0, 0.0)),
        "right" => (p(b.right(), c.y), p(1.0, 0.0)),
        _ => return None,
    })
}

/// The side of `b` that `q` is nearest to.
fn side_at(b: R, q: P) -> &'static str {
    ["top", "right", "bottom", "left"]
        .into_iter()
        .min_by(|x, y| {
            let d = |s| side(b, Some(s)).map_or(f64::MAX, |v| v.0.dist(q));
            d(*x).total_cmp(&d(*y))
        })
        .unwrap_or("right")
}

pub fn read(source: &str) -> Result<Sketch, String> {
    let mut out = Sketch::default();
    if source.trim().is_empty() {
        return Ok(out);
    }
    let j = json::parse(source.trim_start_matches('\u{feff}'))?;
    let mut boxes: HashMap<&str, R> = HashMap::new();
    let mut frames = Vec::new();
    let mut cards = Vec::new();
    for n in j.list("nodes") {
        let Some(id) = n.str("id") else { continue };
        let v = |k: &str| n.num(k).unwrap_or(0.0);
        let b = r(v("x"), v("y"), v("width").max(1.0), v("height").max(1.0));
        boxes.insert(id, b);
        let mut s = Shape::new(id, Form::Rounded, b);
        s.size = CARD;
        if let Some(c) = n.str("color").and_then(color) {
            s.stroke = Some(c);
            s.fill = Some(on_white(c, 0.12));
        }
        (s.h, s.v) = (Align::Start, Align::Start);
        match n.str("type") {
            Some("group") => {
                s.form = Form::Frame;
                s.fill = None;
                s.text = n.str("label").unwrap_or("").into();
                frames.push(Thing::Shape(s));
                continue;
            }
            Some("file") => {
                let file = n.str("file").unwrap_or("");
                s.text = format!("{file}{}", n.str("subpath").unwrap_or(""));
                (s.h, s.v) = (Align::Middle, Align::Middle);
            }
            Some("link") => {
                s.text = n.str("url").unwrap_or("").into();
                s.link = Some(s.text.clone());
                (s.h, s.v) = (Align::Middle, Align::Middle);
            }
            _ => {
                let text = plain(n.str("text").unwrap_or(""));
                let mut parts = text.split("\n---\n").map(|t| t.trim().to_string());
                s.text = parts.next().unwrap_or_default();
                let below: Vec<String> = parts.collect();
                if !below.is_empty() {
                    s.form = Form::Class(below);
                } else if !s.text.contains('\n') && s.text.chars().count() < 40 {
                    (s.h, s.v) = (Align::Middle, Align::Middle);
                }
            }
        }
        cards.push(Thing::Shape(s));
    }
    out.things = frames;
    out.things.append(&mut cards);
    for (i, e) in j.list("edges").iter().enumerate() {
        let (Some(from), Some(to)) = (e.str("fromNode"), e.str("toNode")) else {
            continue;
        };
        let (Some(&a), Some(&b)) = (boxes.get(from), boxes.get(to)) else {
            continue;
        };
        let d = b.center() - a.center();
        let facing = if d.x.abs() >= d.y.abs() {
            if d.x >= 0.0 {
                ("right", "left")
            } else {
                ("left", "right")
            }
        } else if d.y >= 0.0 {
            ("bottom", "top")
        } else {
            ("top", "bottom")
        };
        let (p0, u) = side(a, e.str("fromSide").or(Some(facing.0))).unwrap_or_default();
        let (p3, v) = side(b, e.str("toSide").or(Some(facing.1))).unwrap_or_default();
        let k = (p0.dist(p3) / 2.0).clamp(20.0, 150.0);
        let (p1, p2) = (p0 + u * k, p3 + v * k);
        let on = |t: f64| {
            let s = 1.0 - t;
            p0 * (s * s * s) + p1 * (3.0 * s * s * t) + p2 * (3.0 * s * t * t) + p3 * (t * t * t)
        };
        let way = vec![p0, on(0.25), on(0.5), on(0.75), p3];
        let points = simpler(&way, 3.0);
        let mut l = Line::new(
            e.str("id").map_or(format!("edge{i}"), str::to_string),
            points,
        );
        l.curved = l.points.len() > 2;
        l.ends = [Some(from.into()), Some(to.into())];
        let head = |k: &str, default: &str| {
            if e.str(k).unwrap_or(default) == "arrow" {
                Head::Triangle(true)
            } else {
                Head::None
            }
        };
        l.heads = [head("fromEnd", "none"), head("toEnd", "arrow")];
        l.label = e.str("label").unwrap_or("").into();
        l.size = 14.0;
        if let Some(c) = e.str("color").and_then(color) {
            l.stroke = c;
        }
        out.things.push(Thing::Line(l));
    }
    Ok(out)
}

fn tint(stroke: Option<Color>, fill: Option<Color>) -> Option<String> {
    let c = [stroke, fill]
        .into_iter()
        .flatten()
        .find(|c| is_colorful(*c));
    c.map(Color::hex)
}

fn is_url(t: &str) -> bool {
    (t.starts_with("https://") || t.starts_with("http://")) && !t.contains(char::is_whitespace)
}

pub fn write(s: &mut Sketch) -> String {
    let gathered = s.gather();
    s.tie(30.0);
    // cards have text of one size: the diagram grows until it fits
    let mut sizes: Vec<f64> = s
        .shapes()
        .filter(|s| !s.text.is_empty() && !s.is_frame())
        .map(|s| s.size)
        .collect();
    sizes.sort_by(f64::total_cmp);
    let k = sizes
        .get(sizes.len() / 2)
        .map_or(1.0, |m| (CARD / m).clamp(1.0, 2.0));
    let tied: HashSet<&str> = s
        .lines()
        .filter(|l| l.ends.iter().all(Option::is_some))
        .flat_map(|l| l.ends.iter().flatten().map(String::as_str))
        .collect();
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut boxes: HashMap<&str, R> = HashMap::new();
    let (mut pictures, mut drawings, mut loose, mut strokes) = (0, 0, 0, 0);
    for sh in s.shapes() {
        if sh.of_line.is_some() {
            continue;
        }
        let q = sh.bounds();
        let mut q = r(q.x * k, q.y * k, q.w * k, q.h * k);
        if matches!(sh.form, Form::Text | Form::Actor) || gathered.contains(&sh.id) {
            // a card has room around its text
            let wide = sh.text.lines().map(|l| l.chars().count()).max();
            let w = (wide.unwrap_or(0) as f64 * CARD * 0.55).min(320.0) + 40.0;
            let h = sh.text.lines().count() as f64 * CARD * 1.5 + 24.0;
            q = r(
                q.x - (w - q.w).max(0.0) / 2.0,
                q.y - (h - q.h).max(0.0) / 2.0,
                q.w.max(w),
                q.h.max(h),
            );
        }
        let b = r(
            q.x.round(),
            q.y.round(),
            q.w.round().max(20.0),
            q.h.round().max(20.0),
        );
        let mut text = sh.all_text();
        match &sh.form {
            Form::Image(_) => {
                pictures += 1;
                if text.is_empty() && !tied.contains(&*sh.id) {
                    continue;
                }
            }
            Form::Drawing(d) if text.is_empty() && !tied.contains(&*sh.id) => {
                drawings += usize::from(!d.strokes.is_empty());
                continue;
            }
            Form::Class(_) => text = format!("**{}**{}", sh.text, &text[sh.text.len()..]),
            _ => {}
        }
        // a line under a line of text would make it a heading
        text = text.replace("\n---\n", "\n\n---\n");
        boxes.insert(&sh.id, b);
        let mut n = vec![("id".to_string(), J::from(&*sh.id))];
        let mut put = |key: &str, v: J| n.push((key.into(), v));
        let link = sh.link.as_deref().filter(|l| is_url(l));
        if sh.is_frame() {
            put("type", "group".into());
        } else if let Some(l) = link.filter(|l| text.is_empty() || text == *l) {
            put("type", "link".into());
            put("url", l.into());
        } else {
            put("type", "text".into());
            let linked = link.map(|l| {
                let one = text.replace('\n', " ");
                format!("[{one}]({l})")
            });
            put("text", linked.unwrap_or(text.clone()).into());
        }
        put("x", b.x.into());
        put("y", b.y.into());
        put("width", b.w.into());
        put("height", b.h.into());
        if let Some(c) = tint(sh.stroke, sh.fill) {
            put("color", c.into());
        }
        if sh.is_frame() && !text.is_empty() {
            put("label", text.replace('\n', " ").into());
        }
        // groups are below what is in them
        nodes.push((sh.is_frame(), J::Obj(n)));
    }
    nodes.sort_by_key(|n| !n.0);
    for l in s.lines() {
        let ends = [0, 1].map(|k| {
            let id = l.ends[k].as_deref()?;
            Some((id, *boxes.get(id)?))
        });
        let [Some((a, ab)), Some((b, bb))] = ends else {
            if l.pen {
                strokes += 1;
            } else {
                loose += 1;
            }
            continue;
        };
        let mut e = vec![
            ("id".to_string(), J::from(&*l.id)),
            ("fromNode".into(), a.into()),
            ("fromSide".into(), side_at(ab, l.end(0).0 * k).into()),
        ];
        if l.heads[0] != Head::None {
            e.push(("fromEnd".into(), "arrow".into()));
        }
        e.push(("toNode".into(), b.into()));
        e.push(("toSide".into(), side_at(bb, l.end(1).0 * k).into()));
        if l.heads[1] == Head::None {
            e.push(("toEnd".into(), "none".into()));
        }
        if let Some(c) = tint(Some(l.stroke), None) {
            e.push(("color".into(), c.into()));
        }
        // the words at its ends too
        let more: Vec<&str> = s
            .shapes()
            .filter(|w| w.of_line.as_ref() == Some(&l.id))
            .map(|w| w.text.as_str())
            .collect();
        let mut label = l.label.clone();
        if !more.is_empty() {
            let more = more.join(", ");
            label = if label.is_empty() {
                more
            } else {
                format!("{label} ({more})")
            };
        }
        if !label.is_empty() {
            e.push(("label".into(), label.replace('\n', " ").into()));
        }
        edges.push(J::Obj(e));
    }
    let list = |v: Vec<J>| {
        let lines: Vec<String> = v.iter().map(|j| format!("\t\t{}", j.text(None))).collect();
        if lines.is_empty() {
            "[]".to_string()
        } else {
            format!("[\n{}\n\t]", lines.join(",\n"))
        }
    };
    let text = format!(
        "{{\n\t\"nodes\":{},\n\t\"edges\":{}\n}}",
        list(nodes.into_iter().map(|n| n.1).collect()),
        list(edges)
    );
    s.lose(pictures, "picture", "pictures");
    s.lose(drawings, "drawn shape", "drawn shapes");
    s.lose(strokes, "pen stroke", "pen strokes");
    s.lose(
        loose,
        "line that does not join two shapes",
        "lines that do not join two shapes",
    );
    text
}
