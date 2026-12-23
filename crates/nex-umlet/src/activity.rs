//! `ActivityDiagramText`: a whole activity diagram from its text, indented
//! with tabs.

use crate::draw::*;
use crate::elements::Drawn;
use crate::sequence::arrow_head;
use crate::text::Props;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Form {
    Action,
    /// `text..`: has actions of its own.
    Sub,
    /// `text>`
    Send,
    /// `>text`
    Receive,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    If,
    Fork,
    While,
}

#[derive(Clone, Debug)]
enum Node {
    Start,
    End,
    /// `[text]` beside the line.
    Guard(Vec<String>),
    /// `|`: only the line.
    Line,
    Act {
        text: Vec<String>,
        form: Form,
        id: Option<String>,
    },
    /// `->id`
    Jump(String),
    Block {
        kind: Kind,
        /// Beside the way back of a `While`.
        label: Vec<String>,
        branches: Vec<Vec<Node>>,
        /// Whether the text closes it.
        closed: bool,
    },
}

/// Between two nodes: the length of an arrow.
const STEP: f64 = 20.0;
const DIAMOND: f64 = 20.0;
const BAR: f64 = 40.0;
const BRANCH: f64 = 30.0;

struct Reader<'a> {
    lines: Vec<(usize, &'a str)>,
    at: usize,
}

fn guard(t: &str) -> Option<Vec<String>> {
    let t = t.strip_prefix('[')?.strip_suffix(']')?;
    Some(split(t))
}

/// `\` is a line break.
fn split(t: &str) -> Vec<String> {
    t.split('\\').map(str::to_string).collect()
}

impl Reader<'_> {
    /// The branches of the block indented by `depth`.
    fn branches(&mut self, depth: usize) -> Vec<Vec<Node>> {
        let mut out = vec![Vec::new()];
        while let Some((d, t)) = self.lines.get(self.at).copied() {
            if t.is_empty() {
                let next = self.lines[self.at..].iter().find(|l| !l.1.is_empty());
                match next {
                    Some((d, _)) if *d == depth => {
                        if depth > 0 && out.last().is_some_and(|b| !b.is_empty()) {
                            out.push(Vec::new());
                        }
                    }
                    Some((d, _)) if *d > depth => {}
                    _ => break,
                }
                self.at += 1;
                continue;
            }
            if d < depth {
                break;
            }
            self.at += 1;
            let nodes = self.node(t, depth);
            if let Some(b) = out.last_mut() {
                b.extend(nodes);
            }
        }
        out
    }

    fn node(&mut self, t: &str, depth: usize) -> Vec<Node> {
        let block = |kind, label, close: Option<&str>, me: &mut Self| {
            let branches = me.branches(depth + 1);
            while me.lines.get(me.at).is_some_and(|l| l.1.is_empty()) {
                me.at += 1;
            }
            let closed = match (close, me.lines.get(me.at)) {
                (None, _) => true,
                (Some(c), Some((d, t))) if *d == depth && *t == c => {
                    me.at += 1;
                    true
                }
                (_, next) => next.is_some(),
            };
            vec![Node::Block {
                kind,
                label,
                branches,
                closed,
            }]
        };
        match t {
            "Start" => return vec![Node::Start],
            "End" => return vec![Node::End],
            "|" => return vec![Node::Line],
            "If" => return block(Kind::If, Vec::new(), Some("EndIf"), self),
            "Fork" => return block(Kind::Fork, Vec::new(), Some("Sync"), self),
            "While" => return block(Kind::While, Vec::new(), None, self),
            _ => {}
        }
        if let Some(l) = t.strip_prefix("While").and_then(guard) {
            return block(Kind::While, l, None, self);
        }
        if let Some(g) = guard(t) {
            return vec![Node::Guard(g)];
        }
        let mut out = Vec::new();
        let (mut text, jump) = match t.rsplit_once("->") {
            Some((a, id)) if !id.trim().is_empty() => (a, Some(id.trim().to_string())),
            _ => (t, None),
        };
        let mut id = None;
        if let Some((a, b)) = text.rsplit_once('~') {
            text = a;
            id = Some(b.trim().to_string());
        }
        let (text, form) = if let Some(a) = text.strip_suffix("..") {
            (a, Form::Sub)
        } else if let Some(a) = text.strip_suffix('>') {
            (a, Form::Send)
        } else if let Some(a) = text.strip_prefix('>') {
            (a, Form::Receive)
        } else {
            (text, Form::Action)
        };
        if !text.trim().is_empty() {
            out.push(Node::Act {
                text: split(text),
                form,
                id,
            });
        }
        out.extend(jump.map(Node::Jump));
        out
    }
}

/// How far something goes to the left and right of its line, and its
/// height.
#[derive(Clone, Copy, Debug, Default)]
struct Size {
    left: f64,
    right: f64,
    h: f64,
}

struct Plan<'p, 'a> {
    pen: &'p mut Pen<'a>,
    /// Where the named actions are.
    named: HashMap<String, Rect>,
    jumps: Vec<(Rect, String)>,
    /// What the next action is joined from.
    last: Rect,
}

fn ended(nodes: &[Node]) -> bool {
    matches!(nodes.last(), Some(Node::End | Node::Jump(_)))
}

impl Plan<'_, '_> {
    fn text(&self, lines: &[String]) -> (f64, f64) {
        let w = lines
            .iter()
            .map(|l| self.pen.text_width(l))
            .fold(0.0, f64::max);
        (w, self.pen.line_height() * lines.len() as f64)
    }

    fn size(&self, n: &Node) -> Size {
        let even = |w: f64, h: f64| Size {
            left: w / 2.0,
            right: w / 2.0,
            h,
        };
        match n {
            Node::Start | Node::End => even(20.0, 20.0),
            Node::Line => even(0.0, 26.0),
            Node::Jump(_) => even(0.0, 0.0),
            Node::Guard(t) => {
                let (w, h) = self.text(t);
                Size {
                    left: 0.0,
                    right: w + 14.0,
                    h: h + 12.0,
                }
            }
            Node::Act { text, form, .. } => {
                let (w, h) = self.text(text);
                match form {
                    Form::Action => even((w + 10.0).max(18.0), h + 10.0),
                    Form::Sub => even((w + 10.0).max(120.0), h + 30.0),
                    _ => even(w + 25.0, h + 10.0),
                }
            }
            Node::Block { kind, branches, .. } => {
                let (at, h) = self.columns(*kind, branches);
                let left = at.iter().map(|(x, s)| s.left - x).fold(DIAMOND, f64::max);
                let right = at.iter().map(|(x, s)| s.right + x).fold(DIAMOND, f64::max);
                match kind {
                    Kind::Fork => Size {
                        left: left.max(BAR),
                        right: right.max(BAR),
                        h: h + 2.0 * (4.0 + 2.0 * STEP),
                    },
                    Kind::If => Size {
                        left,
                        right,
                        h: h + 4.0 * DIAMOND + 2.0 * STEP,
                    },
                    Kind::While => {
                        let Node::Block { label, .. } = n else {
                            return Size::default();
                        };
                        let label = self.text(label).0;
                        Size {
                            left: (left + STEP).max(80.0) + label.max(0.0),
                            right,
                            h: h + 4.0 * DIAMOND + 2.0 * STEP,
                        }
                    }
                }
            }
        }
    }

    fn seq_size(&self, nodes: &[Node]) -> Size {
        let mut s = Size::default();
        for (i, n) in nodes.iter().enumerate() {
            let k = self.size(n);
            s.left = s.left.max(k.left);
            s.right = s.right.max(k.right);
            if matches!(n, Node::Jump(_)) {
                s.left += 12.0;
                s.right += 12.0;
            } else {
                s.h += k.h + if i > 0 { STEP } else { 0.0 };
            }
        }
        s
    }

    /// Where the lines of the branches are, from the middle, and the height
    /// of the highest.
    fn columns(&self, kind: Kind, branches: &[Vec<Node>]) -> (Vec<(f64, Size)>, f64) {
        let sizes: Vec<Size> = branches.iter().map(|b| self.seq_size(b)).collect();
        let h = sizes.iter().map(|s| s.h).fold(0.0, f64::max);
        let mut x = 0.0;
        let mut out: Vec<(f64, Size)> = Vec::new();
        for s in sizes {
            let at = if out.is_empty() { 0.0 } else { x + s.left };
            x = at + s.right + BRANCH;
            out.push((at, s));
        }
        // a loop goes on under its first branch, the others part to both
        // sides
        if kind != Kind::While && out.len() > 1 {
            let end = out.last().map_or(0.0, |(x, s)| x + s.right);
            let middle = if out.len() % 2 == 1 {
                out[out.len() / 2].0
            } else {
                (end - out[0].1.left) / 2.0
            };
            for (x, _) in &mut out {
                *x -= middle;
            }
            if out.len() == 2 {
                // far enough for the corners of the diamond
                let far = DIAMOND + 4.0;
                let push = (far + out[0].0).max(0.0);
                out[0].0 -= push;
                let push = (far - out[1].0).max(0.0);
                out[1].0 += push;
            }
        }
        (out, h)
    }

    fn arrow(&mut self, points: &[Pt]) {
        self.pen.lines(points);
        if let [.., a, b] = points {
            arrow_head(self.pen, *a, *b, None);
        }
    }

    fn diamond(&mut self, x: f64, y: f64) {
        self.pen.area(poly(
            &[
                pt(x, y),
                pt(x + DIAMOND, y + DIAMOND),
                pt(x, y + 2.0 * DIAMOND),
                pt(x - DIAMOND, y + DIAMOND),
            ],
            true,
        ));
    }

    /// Draws `nodes` from `y` on; returns where they end. The first is
    /// reached by the caller.
    fn seq(&mut self, nodes: &[Node], x: f64, mut y: f64) -> f64 {
        let mut first = true;
        let mut before: Option<&Node> = None;
        for n in nodes {
            if let Node::Jump(id) = n {
                self.jumps.push((self.last, id.clone()));
                before = Some(n);
                continue;
            }
            if !first {
                let (a, b) = (pt(x, y), pt(x, y + STEP));
                let parted = matches!(before, Some(Node::End | Node::Jump(_)));
                if matches!(
                    n,
                    Node::Act {
                        form: Form::Receive,
                        ..
                    }
                ) || parted
                {
                    // nothing leads to it
                } else if matches!(n, Node::Guard(_) | Node::Line) {
                    self.pen.line(a, b);
                } else {
                    self.arrow(&[a, b]);
                }
                y += STEP;
            }
            first = false;
            y = self.node(n, x, y);
            before = Some(n);
        }
        y
    }

    fn node(&mut self, n: &Node, x: f64, y: f64) -> f64 {
        let s = self.size(n);
        let ink = self.pen.fg;
        let lh = self.pen.line_height();
        let r = Rect::new(x - s.left, y, s.left + s.right, s.h);
        match n {
            Node::Start => self.pen.dot(r.center(), 10.0, ink),
            Node::End => {
                self.pen.circle(r.center(), 10.0);
                self.pen.dot(r.center(), 6.5, ink);
            }
            Node::Line => self.pen.line(pt(x, y), pt(x, r.bottom())),
            Node::Jump(_) => {}
            Node::Guard(t) => {
                self.pen.line(pt(x, y), pt(x, r.bottom()));
                let (l, e) = (x + 3.0, r.right() - 1.0);
                for (x, d) in [(l, 5.0), (e, -5.0)] {
                    self.pen.lines(&[
                        pt(x + d, y),
                        pt(x, y),
                        pt(x, r.bottom()),
                        pt(x + d, r.bottom()),
                    ]);
                }
                for (i, l) in t.iter().enumerate() {
                    let y = y + 6.0 + lh * (i as f64 + 1.0) - BASELINE;
                    self.pen.text(l, pt(x + 7.0, y), Align::Left);
                }
            }
            Node::Act { text, form, id } => {
                let tip = 15f64.min(r.h / 2.0 + 2.0);
                let c = r.center().y;
                match form {
                    Form::Action | Form::Sub => self.pen.area(round_rect(r, 10.0)),
                    Form::Send => self.pen.area(poly(
                        &[
                            pt(r.x, y),
                            pt(r.right() - tip, y),
                            pt(r.right(), c),
                            pt(r.right() - tip, r.bottom()),
                            pt(r.x, r.bottom()),
                        ],
                        true,
                    )),
                    Form::Receive => self.pen.area(poly(
                        &[
                            pt(r.x, y),
                            pt(r.right(), y),
                            pt(r.right(), r.bottom()),
                            pt(r.x, r.bottom()),
                            pt(r.x + tip, c),
                        ],
                        true,
                    )),
                }
                let (w, _) = self.text(text);
                let left = match form {
                    Form::Receive => r.x + 20.0,
                    Form::Send => r.x + 5.0,
                    _ => x - w / 2.0,
                };
                for (i, l) in text.iter().enumerate() {
                    let y = y + 5.0 + lh * (i as f64 + 1.0) - BASELINE;
                    self.pen.text(l, pt(left, y), Align::Left);
                }
                if *form == Form::Sub {
                    let y = r.bottom() - 15.0;
                    for x in [x - 30.0, x + 15.0] {
                        self.pen.area(round_rect(Rect::new(x, y, 30.0, 10.0), 5.0));
                    }
                    self.pen.line(pt(x, y + 5.0), pt(x + 15.0, y + 5.0));
                }
                if let Some(id) = id {
                    self.named.insert(id.clone(), r);
                }
                self.last = r;
            }
            Node::Block {
                kind,
                label,
                branches,
                closed,
            } => {
                let (at, high) = self.columns(*kind, branches);
                if *kind == Kind::Fork {
                    self.fork(branches, &at, high, x, y, *closed);
                } else {
                    self.branch(branches, &at, high, x, y, *closed);
                }
                if *kind == Kind::While {
                    let low = y + s.h - DIAMOND;
                    let far = r.x + 1.0;
                    self.arrow(&[
                        pt(x - DIAMOND, low),
                        pt(far, low),
                        pt(far, y + DIAMOND),
                        pt(x - DIAMOND, y + DIAMOND),
                    ]);
                    if !label.is_empty() {
                        // the way back, with its text beside it
                        let shapes = std::mem::take(&mut self.pen.shapes);
                        self.node(&Node::Guard(label.clone()), far, y + 3.0 * DIAMOND);
                        let text = std::mem::replace(&mut self.pen.shapes, shapes);
                        // (without its piece of the line)
                        self.pen.shapes.extend(text.into_iter().skip(1));
                    }
                }
            }
        }
        r.bottom()
    }

    fn branch(
        &mut self,
        branches: &[Vec<Node>],
        at: &[(f64, Size)],
        high: f64,
        x: f64,
        y: f64,
        closed: bool,
    ) {
        self.diamond(x, y);
        let top = y + 2.0 * DIAMOND + STEP;
        let low = top + high + STEP;
        for (b, (dx, _)) in branches.iter().zip(at) {
            let (bx, corner) = (x + dx, x + DIAMOND * dx.signum());
            let straight = dx.abs() < 1.0;
            let mut line = if straight {
                vec![pt(x, y + 2.0 * DIAMOND)]
            } else {
                vec![pt(corner, y + DIAMOND), pt(bx, y + DIAMOND)]
            };
            line.push(pt(bx, top));
            if matches!(b.first(), Some(Node::Guard(_) | Node::Line) | None) {
                self.pen.lines(&line);
            } else {
                self.arrow(&line);
            }
            let end = self.seq(b, bx, top);
            if ended(b) || !closed {
                continue;
            }
            if straight {
                self.arrow(&[pt(x, end), pt(x, low)]);
            } else {
                self.arrow(&[
                    pt(bx, end),
                    pt(bx, low + DIAMOND),
                    pt(corner, low + DIAMOND),
                ]);
            }
        }
        if closed {
            self.diamond(x, low);
        }
    }

    fn fork(
        &mut self,
        branches: &[Vec<Node>],
        at: &[(f64, Size)],
        high: f64,
        x: f64,
        y: f64,
        closed: bool,
    ) {
        let ink = self.pen.fg;
        let bar = |pen: &mut Pen, y: f64| {
            let r = Rect::new(x - BAR, y, 2.0 * BAR, 4.0);
            pen.path(
                poly(
                    &[
                        pt(r.x, r.y),
                        pt(r.right(), r.y),
                        pt(r.right(), r.bottom()),
                        pt(r.x, r.bottom()),
                    ],
                    true,
                ),
                Some(ink),
                None,
            );
        };
        bar(self.pen, y);
        let top = y + 4.0 + 2.0 * STEP;
        let low = top + high + 2.0 * STEP;
        for (b, (dx, _)) in branches.iter().zip(at) {
            let bx = x + dx;
            let near = x + (dx / 4.0).clamp(-BAR + 4.0, BAR - 4.0);
            let line = [pt(near, y + 4.0), pt(bx, y + 4.0 + STEP), pt(bx, top)];
            if matches!(b.first(), Some(Node::Guard(_) | Node::Line) | None) {
                self.pen.lines(&line);
            } else {
                self.arrow(&line);
            }
            let end = self.seq(b, bx, top);
            if !ended(b) && closed {
                self.arrow(&[pt(bx, end), pt(bx, low - STEP), pt(near, low)]);
            }
        }
        if closed {
            bar(self.pen, low);
        }
    }
}

pub fn draw(text: &str, look: &Look) -> Result<Drawn, String> {
    let p = Props::parse(text, &[])?;
    let mut title = None;
    let mut lines = Vec::new();
    for l in &p.lines {
        if let Some(t) = l.strip_prefix("title:") {
            title = Some(t.trim());
            continue;
        }
        let t = l.trim_start_matches('\t');
        lines.push((l.len() - t.len(), t.trim_end()));
    }
    let mut reader = Reader { lines, at: 0 };
    let mut nodes = Vec::new();
    while reader.at < reader.lines.len() {
        let before = reader.at;
        nodes.extend(reader.branches(0).into_iter().flatten());
        if reader.at == before {
            break;
        }
    }
    let mut pen = p.pen(look);
    let ground = pen.bg;
    let lh = pen.line_height();
    let mut plan = Plan {
        pen: &mut pen,
        named: HashMap::new(),
        jumps: Vec::new(),
        last: Rect::default(),
    };
    let s = plan.seq_size(&nodes);
    let (tab, top) = match title {
        Some(t) => (plan.pen.text_width(t) + 20.0, lh + 9.0),
        None => (0.0, 0.0),
    };
    let up = |v: f64| (v / 10.0).ceil() * 10.0;
    let w = up((s.left + s.right + 20.0).max(80.0).max(tab + 30.0));
    let h = up(top + s.h + 20.0);
    plan.pen.rect(Rect::new(0.0, 0.0, w, h));
    // the frame has the background, the nodes on it have none of their own
    plan.pen.bg = CLEAR;
    if let Some(t) = title {
        plan.pen.text(t, pt(10.0, lh + 1.0), Align::Left);
        plan.pen
            .lines(&[pt(0.0, top), pt(tab, top), pt(tab + top, 0.0)]);
    }
    let x = ((w - s.left - s.right) / 2.0 + s.left).round();
    plan.seq(&nodes, x, top + 10.0);
    for (from, id) in std::mem::take(&mut plan.jumps) {
        let Some(to) = plan.named.get(&id).copied() else {
            return Err(format!(
                "->{id}\nNo action is called {id}. Name one with ~{id}."
            ));
        };
        let level = to.center().y;
        if (from.right() < to.x || to.right() < from.x) && level > from.y && level < from.bottom() {
            let (a, b) = if from.x > to.x {
                (from.x, to.right())
            } else {
                (from.right(), to.x)
            };
            plan.arrow(&[pt(a, level), pt(b, level)]);
            continue;
        }
        let right = from.center().x >= to.center().x;
        let (a, b, far) = if right {
            (
                from.right(),
                to.right(),
                from.right().max(to.right()) + 11.0,
            )
        } else {
            (from.x, to.x, from.x.min(to.x) - 11.0)
        };
        let (y1, y2) = (from.center().y, to.center().y);
        plan.arrow(&[pt(a, y1), pt(far, y1), pt(far, y2), pt(b, y2)]);
    }
    pen.bg = ground;
    Ok(Drawn {
        shapes: pen.shapes,
        size: Some((w, h)),
        ..Drawn::default()
    })
}
