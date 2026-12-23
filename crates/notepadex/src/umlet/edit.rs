//! What the diagram editor does to a diagram: finding elements, moving and
//! resizing them with the relations that hold on to them, bending
//! relations, lining up, and the properties an element can have.

use nex_umlet::file::{snap_pt, GRID};
use nex_umlet::{pt, relation, Diagram, Element, Look, Pt, Rect};

/// How close (in diagram points) the end of a relation is to an element's
/// border to hold on to it.
const STICK: f64 = 5.0;

/// Whether `p` is on the border of `r`.
pub fn on_border(r: &Rect, p: Pt) -> bool {
    let inner = r.expand(-STICK);
    r.expand(STICK).contains(p) && !(inner.w > 0.0 && inner.h > 0.0 && inner.contains(p))
}

/// The element at `p`, the top one first. An element drawn over another
/// one it surrounds (a package over its classes) gives way to it.
pub fn hit(d: &Diagram, p: Pt, tolerance: f64) -> Option<usize> {
    let mut found: Option<usize> = None;
    for i in d.order().into_iter().rev() {
        let e = &d.elements[i];
        if e.is_relation() {
            if found.is_none() && relation::nearest(&relation::points(e), p).0 <= tolerance {
                return Some(i);
            }
        } else if e.rect.contains(p) {
            match found {
                None => found = Some(i),
                Some(f) => {
                    let outer = d.elements[f].rect;
                    if outer != e.rect && outer.contains_rect(&e.rect) {
                        found = Some(i);
                    }
                }
            }
        }
    }
    found
}

/// Elements about to be moved or resized, as they were, and the relations
/// that hold on to them.
#[derive(Clone, Debug, Default)]
pub struct Held {
    pub start: Vec<(usize, Element)>,
    ends: Vec<Ends>,
}

#[derive(Clone, Debug)]
struct Ends {
    relation: usize,
    before: Element,
    points: Vec<Pt>,
    /// Which of `start` its first and last point are on.
    on: [Option<usize>; 2],
}

impl Held {
    pub fn new(d: &Diagram, ids: &[usize]) -> Held {
        let start: Vec<(usize, Element)> = ids
            .iter()
            .filter_map(|i| Some((*i, d.elements.get(*i)?.clone())))
            .collect();
        let on = |p: Pt| {
            start
                .iter()
                .position(|(_, e)| !e.is_relation() && on_border(&e.rect, p))
        };
        let ends = d
            .elements
            .iter()
            .enumerate()
            .filter(|(i, e)| e.is_relation() && !ids.contains(i))
            .filter_map(|(i, e)| {
                let points = relation::points(e);
                let on = [on(*points.first()?), on(*points.last()?)];
                (on != [None, None]).then(|| Ends {
                    relation: i,
                    before: e.clone(),
                    points,
                    on,
                })
            })
            .collect();
        Held { start, ends }
    }

    /// Gives the elements the boxes `rect` says (from the ones they had);
    /// the relations on them follow with `stick`.
    pub fn apply(&self, d: &mut Diagram, stick: bool, rect: impl Fn(&Element) -> Rect) {
        for (i, e) in &self.start {
            d.elements[*i].rect = rect(e);
        }
        self.follow(d, stick);
    }

    /// Moves the ends of the relations with the elements they are on,
    /// wherever those are now.
    pub fn follow(&self, d: &mut Diagram, stick: bool) {
        for h in &self.ends {
            let mut e = h.before.clone();
            if stick {
                let mut points = h.points.clone();
                let new = |k: usize, p: Pt| {
                    let (i, was) = &self.start[k];
                    carried(&was.rect, &d.elements[*i].rect, p)
                };
                let last = points.len() - 1;
                let ends = [
                    h.on[0].map(|k| new(k, points[0])),
                    h.on[1].map(|k| new(k, points[last])),
                ];
                let by = |i: usize, p: Pt| ends[i].map(|n| (n.x - p.x, n.y - p.y));
                match (by(0, points[0]), by(1, points[last])) {
                    // both ends the same way: all of it
                    (Some(a), Some(b)) if a == b => {
                        for p in &mut points {
                            *p = pt(p.x + a.0, p.y + a.1);
                        }
                    }
                    _ => {
                        if let Some(p) = ends[0] {
                            points[0] = p;
                        }
                        if let Some(p) = ends[1] {
                            points[last] = p;
                        }
                    }
                }
                if points != h.points {
                    relation::set_points(&mut e, &points);
                }
            }
            d.elements[h.relation] = e;
        }
    }
}

/// Where point `p` of the border of `old` is when the box is `new`.
fn carried(old: &Rect, new: &Rect, p: Pt) -> Pt {
    let axis = |p: f64, a: f64, b: f64, na: f64, nb: f64| {
        let (low, high) = (na - a, nb - b);
        if low == high || (p - a).abs() <= STICK {
            p + low
        } else if (p - b).abs() <= STICK {
            p + high
        } else {
            p.clamp(na.min(nb), nb.max(na))
        }
    };
    pt(
        axis(p.x, old.x, old.right(), new.x, new.right()),
        axis(p.y, old.y, old.bottom(), new.y, new.bottom()),
    )
}

/// `r` with the edges `side` says (-1, 0 or 1 across and down) moved by
/// `by`, on the grid.
pub fn resized(r: &Rect, side: (i8, i8), by: Pt) -> Rect {
    let axis = |a: f64, len: f64, side: i8, by: f64| {
        let by = nex_umlet::file::snap(by);
        match side {
            -1 => {
                let by = by.min(len - GRID);
                (a + by, len - by)
            }
            1 => (a, (len + by).max(GRID)),
            _ => (a, len),
        }
    };
    let (x, w) = axis(r.x, r.w, side.0, by.x);
    let (y, h) = axis(r.y, r.h, side.1, by.y);
    Rect::new(x, y, w, h)
}

/// A bend that lies on the line between its neighbours is none.
pub fn straighten(points: &mut Vec<Pt>, k: usize) -> bool {
    if k == 0 || k + 1 >= points.len() || points.len() < 3 {
        return false;
    }
    let (d, _) = relation::nearest(&[points[k - 1], points[k + 1]], points[k]);
    if d < STICK {
        points.remove(k);
        return true;
    }
    false
}

/// Changes the text of element `i`: its box follows, and the relations on
/// it follow the box.
pub fn set_text(d: &mut Diagram, i: usize, text: &str) {
    change(d, &[i], |e| e.text = text.to_string());
}

/// Changes elements `ids`; what their size is and what holds on to them
/// follows.
pub fn change(d: &mut Diagram, ids: &[usize], f: impl Fn(&mut Element)) {
    let held = Held::new(d, ids);
    let look = Look {
        size: d.font_size(),
        ..Look::PRINT
    };
    for i in ids {
        let e = &mut d.elements[*i];
        let points = e.is_relation().then(|| relation::points(e));
        f(e);
        match points {
            // the box of a relation has room for its texts
            Some(points) => relation::set_points(e, &points),
            None => e.fit(&look),
        }
    }
    held.follow(d, true);
}

/// Every element with one of `ids` in a group, `ids` themselves included.
pub fn with_groups(d: &Diagram, ids: impl IntoIterator<Item = usize>) -> Vec<usize> {
    let mut out: Vec<usize> = ids.into_iter().flat_map(|i| d.grouped(i)).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Removes elements `ids`.
pub fn remove(d: &mut Diagram, ids: &[usize]) {
    let mut i = 0;
    d.elements.retain(|_| {
        i += 1;
        !ids.contains(&(i - 1))
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Left,
    Center,
    Right,
    Top,
    Middle,
    Bottom,
}

/// Lines elements `ids` up at the edge or middle of the box around them.
pub fn line_up(d: &mut Diagram, ids: &[usize], line: Line) -> bool {
    let ids: Vec<usize> = ids
        .iter()
        .copied()
        .filter(|i| !d.elements[*i].is_relation())
        .collect();
    let Some(all) = ids
        .iter()
        .map(|i| d.elements[*i].rect)
        .reduce(|a, b| a.union(&b))
        .filter(|_| ids.len() > 1)
    else {
        return false;
    };
    Held::new(d, &ids).apply(d, true, |e| {
        let mut r = e.rect;
        match line {
            Line::Left => r.x = all.x,
            Line::Center => r.x = (all.center().x - r.w / 2.0).round(),
            Line::Right => r.x = all.right() - r.w,
            Line::Top => r.y = all.y,
            Line::Middle => r.y = (all.center().y - r.h / 2.0).round(),
            Line::Bottom => r.y = all.bottom() - r.h,
        }
        r
    });
    true
}

/// By how much to move what is around `from` to have it around `to`, on
/// the grid.
pub fn offset(from: Pt, to: Pt) -> Pt {
    snap_pt(pt(to.x - from.x, to.y - from.y))
}

/// The elements whose text has `needle` in it (any case), in reading order.
pub fn find(d: &Diagram, needle: &str) -> Vec<usize> {
    let needle = needle.to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<usize> = (0..d.elements.len())
        .filter(|i| d.elements[*i].text.to_lowercase().contains(&needle))
        .collect();
    out.sort_by(|a, b| {
        let (a, b) = (d.elements[*a].rect, d.elements[*b].rect);
        a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))
    });
    out
}

/// A property, what it does, and values to choose from.
pub struct Property {
    pub key: &'static str,
    pub what: &'static str,
    pub values: &'static [&'static str],
}

const fn p(key: &'static str, what: &'static str, values: &'static [&'static str]) -> Property {
    Property { key, what, values }
}

const COLORS: &[&str] = &nex_umlet::draw::COLORS;

const COMMON: &[Property] = &[
    p("bg", "Background colour", COLORS),
    p("fg", "Colour of lines and text", COLORS),
    p("lt", "Line type", &["-", ".", ".."]),
    p("lw", "Line width", &["0", "1", "2", "3", "5"]),
    p("fontsize", "Text size", &["10", "12", "14", "18", "24"]),
    p("halign", "Text across", &["left", "center", "right"]),
    p("valign", "Text up and down", &["top", "center", "bottom"]),
    p(
        "style",
        "Size by the text, fixed, or text wrapped to it",
        &["autoresize", "noresize", "wordwrap"],
    ),
    p(
        "transparency",
        "Background, 0 (opaque) to 100",
        &["0", "50", "100"],
    ),
    p(
        "layer",
        "Higher layers are on top",
        &["-1", "0", "1", "2", "3"],
    ),
    p("group", "Elements with one number move together", &["1"]),
];

const RELATION: &[Property] = &[
    p(
        "lt",
        "Line type and its ends",
        &[
            "-", "<-", "->", "<->", "<.", ".>", "<.>", "<<-", "->>", "<<.", "<<<-", "<<<<-",
            "<<<<<-", "()-", "-()", ")-", "(+)-", "x-", ">o-", ">|-", "[text]<-", ".", "..",
        ],
    ),
    p(
        "m1",
        "Multiplicity at the start",
        &["1", "0..1", "0..n", "1..n"],
    ),
    p(
        "m2",
        "Multiplicity at the end",
        &["1", "0..1", "0..n", "1..n"],
    ),
    p("r1", "Role at the start", &["role"]),
    p("r2", "Role at the end", &["role"]),
    p("q1", "Qualifier at the start", &["key"]),
    p("q2", "Qualifier at the end", &["key"]),
    p("m1pos", "Moves m1: across,down", &["10,0"]),
    p("m2pos", "Moves m2: across,down", &["10,0"]),
    p("r1pos", "Moves r1: across,down", &["10,0"]),
    p("r2pos", "Moves r2: across,down", &["10,0"]),
    p("bg", "Colour behind the text", COLORS),
    p("fg", "Colour of the line and text", COLORS),
    p("lw", "Line width", &["1", "2", "3", "5"]),
    p("fontsize", "Text size", &["10", "12", "14", "18", "24"]),
    p(
        "layer",
        "Higher layers are on top",
        &["-1", "0", "1", "2", "3"],
    ),
    p("group", "Elements with one number move together", &["1"]),
];

const CLASS: &[Property] = &[
    p("template", "A template's parameter", &["T"]),
    p("type", "An active class", &["actclass"]),
];
const STATE: &[Property] = &[
    p(
        "type",
        "Sends or receives a signal",
        &["sender", "receiver"],
    ),
    p("symbol", "A sign in the corner", &["substate"]),
];
const SPECIAL: &[Property] = &[p(
    "type",
    "Which one",
    &[
        "initial",
        "final",
        "flow_final",
        "termination",
        "decision",
        "history_shallow",
        "history_deep",
    ],
)];
const HIERARCHY: &[Property] = &[p("type", "Which one", &["Actor", "Package", "WorkProcess"])];
const SYMBOL: &[Property] = &[p(
    "symbol",
    "A sign in the corner",
    &["component", "artifact", "usecase"],
)];
const NOTES: &[Property] = &[p(
    "fontsize",
    "Text size of the whole diagram",
    &["10", "12", "14", "18", "24"],
)];

/// The properties of an element; those of the diagram for None.
pub fn properties(e: Option<&Element>) -> impl Iterator<Item = &'static Property> {
    let (own, rest): (&[Property], &[Property]) = match e {
        None => (NOTES, &[]),
        Some(e) if e.is_relation() => (RELATION, &[]),
        Some(e) => (
            match e.kind() {
                "UMLClass" => CLASS,
                "UMLState" => STATE,
                "UMLSpecialState" => SPECIAL,
                "UMLHierarchy" => HIERARCHY,
                "UMLGeneric" | "UMLObject" => SYMBOL,
                _ => &[],
            },
            COMMON,
        ),
    };
    own.iter().chain(rest)
}

/// What the line `typed` can go on as: `b` as `bg=`, `bg=r` as `bg=red`.
pub fn suggestions(e: Option<&Element>, typed: &str) -> Vec<String> {
    if typed.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for p in properties(e) {
        match typed.strip_prefix(p.key).and_then(|r| r.strip_prefix('=')) {
            Some(v) => out.extend(
                p.values
                    .iter()
                    .filter(|o| o.starts_with(v) && **o != v)
                    .map(|o| format!("{}={o}", p.key)),
            ),
            None if p.key.starts_with(typed) => out.push(format!("{}=", p.key)),
            None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_classes() -> Diagram {
        let mut d = Diagram::default();
        d.elements = vec![
            Element::relation(
                "lt=<-",
                &[pt(100.0, 20.0), pt(150.0, 50.0), pt(200.0, 20.0)],
            ),
            Element::new("UMLClass", Rect::new(0.0, 0.0, 100.0, 40.0), "A"),
            Element::new("UMLClass", Rect::new(200.0, 0.0, 100.0, 40.0), "B"),
        ];
        d
    }

    fn by(x: f64, y: f64) -> impl Fn(&Element) -> Rect {
        move |e| e.rect.moved(pt(x, y))
    }

    #[test]
    fn relations_follow_what_they_are_on() {
        let mut d = two_classes();
        let before = d.clone();
        let held = Held::new(&d, &[1]);
        held.apply(&mut d, true, by(-20.0, 30.0));
        assert_eq!(
            relation::points(&d.elements[0]),
            [pt(80.0, 50.0), pt(150.0, 50.0), pt(200.0, 20.0)]
        );
        held.apply(&mut d, false, by(-20.0, 30.0));
        assert_eq!(d.elements[0], before.elements[0], "without sticking");
        held.apply(&mut d, true, by(0.0, 0.0));
        assert_eq!(d, before, "and back");
        // both classes: its bend too
        Held::new(&d, &[1, 2]).apply(&mut d, true, by(10.0, 10.0));
        assert_eq!(
            relation::points(&d.elements[0]),
            [pt(110.0, 30.0), pt(160.0, 60.0), pt(210.0, 30.0)]
        );
    }

    #[test]
    fn resizing_carries_the_ends() {
        let mut d = two_classes();
        Held::new(&d, &[1]).apply(&mut d, true, |e| resized(&e.rect, (1, 1), pt(-22.0, 41.0)));
        assert_eq!(d.elements[1].rect, Rect::new(0.0, 0.0, 80.0, 80.0));
        assert_eq!(relation::points(&d.elements[0])[0], pt(80.0, 20.0));
        let r = Rect::new(0.0, 0.0, 100.0, 40.0);
        assert_eq!(
            resized(&r, (-1, 0), pt(500.0, 9.0)),
            Rect::new(90.0, 0.0, 10.0, 40.0),
            "never less than a grid step"
        );
    }

    #[test]
    fn picks_what_is_inside() {
        let mut d = two_classes();
        d.elements.insert(
            0,
            Element::new("UMLPackage", Rect::new(-20.0, -40.0, 400.0, 200.0), "p"),
        );
        assert_eq!(hit(&d, pt(50.0, 20.0), 5.0), Some(2));
        assert_eq!(hit(&d, pt(150.0, 52.0), 5.0), Some(1), "the relation");
        assert_eq!(hit(&d, pt(150.0, 100.0), 5.0), Some(0));
        assert_eq!(hit(&d, pt(150.0, 300.0), 5.0), None);
    }

    #[test]
    fn bends_go_when_straight() {
        let mut p = vec![pt(0.0, 0.0), pt(50.0, 2.0), pt(100.0, 0.0)];
        assert!(!straighten(&mut p, 0));
        assert!(straighten(&mut p, 1));
        assert_eq!(p.len(), 2);
    }

    #[test]
    fn suggests_properties_and_values() {
        let class = Element::new("UMLClass", Rect::default(), "");
        assert_eq!(suggestions(Some(&class), "bg=r"), ["bg=red"]);
        assert!(suggestions(Some(&class), "t").contains(&"template=".to_string()));
        assert!(suggestions(Some(&class), "").is_empty());
        let line = Element::relation("lt=-", &[pt(0.0, 0.0), pt(10.0, 0.0)]);
        assert!(suggestions(Some(&line), "lt=<<<").contains(&"lt=<<<<-".to_string()));
        // every value offered is one the renderer takes
        for kind in [
            "UMLClass",
            "UMLState",
            "UMLSpecialState",
            "UMLHierarchy",
            "UMLObject",
        ] {
            let e = Element::new(kind, Rect::new(0.0, 0.0, 100.0, 60.0), "");
            for p in properties(Some(&e)) {
                for v in p.values {
                    let mut e = e.clone();
                    e.text = format!("x\n{}={v}", p.key);
                    let error = nex_umlet::draw(&e, &Look::PRINT).error;
                    assert_eq!(error, None, "{kind} {}={v}", p.key);
                }
            }
        }
        for p in properties(Some(&line)) {
            for v in p.values {
                let mut e = line.clone();
                e.text = format!("{}={v}", p.key);
                assert_eq!(
                    nex_umlet::draw(&e, &Look::PRINT).error,
                    None,
                    "{}={v}",
                    p.key
                );
            }
        }
    }

    #[test]
    fn lines_up() {
        let mut d = two_classes();
        d.elements[2].rect.y = 70.0;
        assert!(line_up(&mut d, &[0, 1, 2], Line::Top));
        assert_eq!(d.elements[2].rect.y, 0.0);
        assert!(!line_up(&mut d, &[1], Line::Top));
    }
}
