//! `UMLSequenceAllInOne`: a whole sequence diagram from its text.

use crate::draw::*;
use crate::elements::{actor, Drawn};
use crate::text::{wrap, Props};
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
struct Lifeline {
    title: String,
    actor: bool,
    active: bool,
    running: bool,
    /// When a message creates it.
    created: Option<usize>,
    later: bool,
    destroyed: Option<usize>,
    /// Executions: when they start and end.
    runs: Vec<(usize, Option<usize>)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Line(usize),
    /// `gate`: the frame.
    Gate,
    /// `found` and `lost`: a dot beside the other lifeline.
    Dot,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Head {
    Open,
    Hollow,
    Filled,
}

#[derive(Clone, Debug)]
struct Message {
    from: Place,
    to: Place,
    sent: usize,
    got: usize,
    head: Head,
    dash: Dash,
    text: String,
}

#[derive(Clone, Debug)]
struct Fragment {
    id: String,
    name: String,
    lines: (usize, usize),
    start: usize,
    end: Option<usize>,
    /// Where another operand starts.
    parts: Vec<usize>,
}

/// What a lifeline or several of them say at a tick.
#[derive(Clone, Debug)]
enum Note {
    /// `a:[guard]`
    Plain,
    State,
    /// `ref=`
    Ref,
    /// `continuation=`
    Continue,
}

#[derive(Default)]
struct Model {
    title: Option<String>,
    desc: Option<String>,
    lifelines: Vec<Lifeline>,
    ids: HashMap<String, usize>,
    messages: Vec<Message>,
    fragments: Vec<Fragment>,
    notes: Vec<(Note, (usize, usize), usize, String)>,
    /// Lifeline, tick, whether it is the start.
    coregions: Vec<(usize, usize, bool)>,
    orders: Vec<(String, String)>,
    /// Named ends of messages.
    events: HashMap<String, (usize, usize)>,
    /// The tick the text ends at.
    last: usize,
}

/// `\n` is a line break, `\\` a backslash.
pub(crate) fn breaks(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match (c, it.peek()) {
            ('\\', Some('n')) => {
                it.next();
                out.push('\n');
            }
            ('\\', Some('\\')) => {
                it.next();
                out.push('\\');
            }
            _ => out.push(c),
        }
    }
    out
}

impl Model {
    fn parse(lines: &[String]) -> Result<Model, String> {
        let mut m = Model::default();
        let mut tick = 0;
        let mut auto = true;
        let mut open: Vec<usize> = Vec::new();
        // the lifelines come first, wherever they are in the text
        for l in lines {
            if let Some(v) = l.trim().strip_prefix("obj=") {
                for v in v.split('|').filter(|v| !v.trim().is_empty()) {
                    m.lifeline(v)?;
                }
            }
        }
        for l in lines {
            let mut placed = false;
            for s in l.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                let bad = |why: &str| format!("{s}\n{why}");
                if let Some((key, v)) = s.split_once('=').filter(|(k, _)| {
                    k.chars().all(|c| c.is_ascii_alphabetic()) || matches!(*k, ".." | "--")
                }) {
                    let v = v.trim();
                    match key {
                        "title" => m.title = Some(breaks(v)),
                        "desc" => m.desc = Some(breaks(v)),
                        "obj" => {}
                        "autoTick" => auto = v != "false",
                        "overrideIds" | "lifelineWidth" => {}
                        "tick" => {
                            tick += if v.is_empty() {
                                1
                            } else {
                                v.parse::<usize>()
                                    .ok()
                                    .filter(|n| *n <= 1000)
                                    .ok_or_else(|| bad("a number of ticks"))?
                            };
                        }
                        "on" | "off" => {
                            for i in m.lines(v, s)? {
                                let runs = &mut m.lifelines[i].runs;
                                if key == "on" {
                                    runs.push((tick, None));
                                } else if let Some(r) =
                                    runs.iter_mut().rev().find(|r| r.1.is_none())
                                {
                                    r.1 = Some(tick);
                                }
                            }
                            placed = true;
                        }
                        "offAll" => {
                            for r in m.lifelines.iter_mut().flat_map(|l| &mut l.runs) {
                                r.1.get_or_insert(tick);
                            }
                            placed = true;
                        }
                        "destroy" | "destroyAll" => {
                            let which = if key == "destroy" {
                                m.lines(v, s)?
                            } else {
                                (0..m.lifelines.len()).collect()
                            };
                            for i in which {
                                let l = &mut m.lifelines[i];
                                l.destroyed.get_or_insert(tick);
                                for r in &mut l.runs {
                                    r.1.get_or_insert(tick);
                                }
                            }
                            placed = true;
                        }
                        "coregionStart" | "coregionEnd" => {
                            for i in m.lines(v, s)? {
                                m.coregions.push((i, tick, key.ends_with("Start")));
                            }
                            placed = true;
                        }
                        "stateInvariant" | "invariant" => {
                            let (id, text) =
                                v.split_once(':').ok_or_else(|| bad("lifeline:text"))?;
                            let i = m.id(id, s)?;
                            m.notes.push((Note::State, (i, i), tick, breaks(text)));
                            placed = true;
                        }
                        "ref" | "continuation" => {
                            let (ids, text) =
                                v.split_once(':').ok_or_else(|| bad("lifelines : text"))?;
                            let span = m.span(ids, s)?;
                            let note = if key == "ref" {
                                Note::Ref
                            } else {
                                Note::Continue
                            };
                            m.notes.push((note, span, tick, breaks(text)));
                            placed = true;
                        }
                        "combinedFragment" => {
                            let (name, rest) = v.split_once('~').unwrap_or((v, ""));
                            let (id, ids) = if rest.starts_with(char::is_whitespace) {
                                ("", rest)
                            } else {
                                rest.split_once(char::is_whitespace).unwrap_or((rest, ""))
                            };
                            let lines = m.span(ids, s)?;
                            open.push(m.fragments.len());
                            m.fragments.push(Fragment {
                                id: id.to_string(),
                                name: breaks(name),
                                lines,
                                start: tick,
                                end: None,
                                parts: Vec::new(),
                            });
                            placed = true;
                        }
                        ".." | "--" => {
                            m.fragment(&mut open, key, v, tick)
                                .ok_or_else(|| bad("There is no open fragment of this name."))?;
                            placed = true;
                        }
                        _ => return Err(bad("This is not a part of a sequence diagram.")),
                    }
                    continue;
                }
                placed = true;
                if s == ".." || s == "--" {
                    m.fragment(&mut open, s, "", tick)
                        .ok_or_else(|| bad("There is no open fragment."))?;
                } else if let Some(n) = m.guard(s, tick) {
                    m.notes.push(n);
                } else {
                    m.message(s, tick)?;
                }
            }
            if placed && auto {
                tick += 1;
            }
        }
        m.last = tick;
        for i in open {
            m.fragments[i].end = Some(tick);
        }
        for (a, b) in &m.orders {
            for e in [a, b] {
                if !m.events.contains_key(e) {
                    return Err(format!("{e}\nNo message has an end of this name."));
                }
            }
        }
        Ok(m)
    }

    fn lifeline(&mut self, v: &str) -> Result<(), String> {
        const FLAGS: [&str; 4] = ["ACTOR", "ACTIVE", "EXECUTION", "CREATED_LATER"];
        let mut l = Lifeline::default();
        let mut rest = v.trim_end();
        while let Some(f) = FLAGS.iter().find(|f| {
            rest.strip_suffix(**f)
                .is_some_and(|r| r.is_empty() || r.ends_with(char::is_whitespace))
        }) {
            match *f {
                "ACTOR" => l.actor = true,
                "ACTIVE" => l.active = true,
                "EXECUTION" => l.running = true,
                _ => l.later = true,
            }
            rest = rest[..rest.len() - f.len()].trim_end();
        }
        let (title, id) = rest.split_once('~').unwrap_or((rest, ""));
        let i = self.lifelines.len();
        if l.running {
            l.runs.push((0, None));
        }
        l.title = breaks(title.trim());
        for id in [id.trim(), title.trim()] {
            if !id.is_empty() {
                self.ids.insert(id.to_string(), i);
            }
        }
        self.ids.entry(format!("id{}", i + 1)).or_insert(i);
        self.lifelines.push(l);
        Ok(())
    }

    fn id(&self, id: &str, of: &str) -> Result<usize, String> {
        self.ids
            .get(id.trim())
            .copied()
            .ok_or_else(|| format!("{of}\nThere is no lifeline {}.", id.trim()))
    }

    fn lines(&self, ids: &str, of: &str) -> Result<Vec<usize>, String> {
        ids.split([' ', ',', '\t'])
            .filter(|s| !s.is_empty())
            .map(|s| self.id(s, of))
            .collect()
    }

    /// The first and last of `ids`; all lifelines if there are none.
    fn span(&self, ids: &str, of: &str) -> Result<(usize, usize), String> {
        let l = self.lines(ids, of)?;
        let end = self.lifelines.len().saturating_sub(1);
        Ok((
            l.iter().min().copied().unwrap_or(0),
            l.iter().max().copied().unwrap_or(end),
        ))
    }

    fn fragment(&mut self, open: &mut Vec<usize>, op: &str, id: &str, tick: usize) -> Option<()> {
        let at = if id.is_empty() {
            open.len().checked_sub(1)?
        } else {
            open.iter().rposition(|i| self.fragments[*i].id == id)?
        };
        let f = &mut self.fragments[open[at]];
        if op == ".." {
            f.parts.push(tick);
        } else {
            f.end = Some(tick);
            open.remove(at);
        }
        Some(())
    }

    /// `a:{invariant}` or `a:[guard]`.
    fn guard(&self, s: &str, tick: usize) -> Option<(Note, (usize, usize), usize, String)> {
        let (id, text) = s.split_once(':')?;
        let i = self.id(id, s).ok()?;
        let t = text.trim();
        ((t.starts_with('{') && t.ends_with('}')) || (t.starts_with('[') && t.ends_with(']')))
            .then(|| (Note::Plain, (i, i), tick, breaks(t)))
    }

    fn message(&mut self, s: &str, tick: usize) -> Result<(), String> {
        let bad = || {
            format!(
                "{s}\nA message is a->b : text. Arrows: -> ->> ->>> .> .>> .>>> and to the left"
            )
        };
        let (line, text) = match s.split_once(':') {
            Some((l, t)) => (l.trim(), t.trim()),
            None => (s, ""),
        };
        // the arrow: the first run of -.<> with a < or > in it
        let marks: Vec<(usize, char)> = line.char_indices().collect();
        let mut arrow = None;
        for (k, (i, c)) in marks.iter().enumerate() {
            let found = match c {
                '-' | '.' if matches!(marks.get(k + 1), Some((_, '>'))) => true,
                '<' | '>' => true,
                _ => false,
            };
            if found {
                let len = line[*i..]
                    .chars()
                    .enumerate()
                    .take_while(|(n, c)| {
                        "<>".contains(*c)
                            || (*n == 0 || !line[*i..].starts_with(['-', '.'])) && "-.".contains(*c)
                    })
                    .count();
                arrow = Some((*i, len));
                break;
            }
        }
        let (at, len) = arrow.ok_or_else(bad)?;
        let sign = &line[at..at + len];
        let (left, right) = (line[..at].trim(), line[at + len..].trim());
        if sign == "<" || sign == ">" {
            let (a, b) = if sign == ">" {
                (left, right)
            } else {
                (right, left)
            };
            self.orders.push((a.to_string(), b.to_string()));
            return Ok(());
        }
        let (right, late) = match right.find([' ', '+']).or_else(|| right.find('-')) {
            Some(i) => {
                let d = right[i..].trim();
                let n = match d {
                    "" => 0,
                    "+" => 1,
                    "-" => -1,
                    "++" => 2,
                    "--" => -2,
                    d => d.parse::<i64>().map_err(|_| bad())?,
                };
                (right[..i].trim(), n.clamp(-1000, 1000))
            }
            None => (right, 0),
        };
        let body = sign.trim_matches(['<', '>']);
        let dash = match body {
            "-" => Dash::Solid,
            "." => Dash::Dashed,
            _ => return Err(bad()),
        };
        let head = match sign.len() - 1 {
            1 => Head::Open,
            2 => Head::Hollow,
            _ => Head::Filled,
        };
        let (from, to) = if sign.ends_with('>') {
            (left, right)
        } else {
            (right, left)
        };
        let place = |id: &str| -> Result<(Place, Option<String>), String> {
            Ok(match id {
                "gate" => (Place::Gate, None),
                "found" | "lost" => (Place::Dot, None),
                _ => match self.id(id, s) {
                    Ok(i) => (Place::Line(i), None),
                    Err(e) => match id.split_once('.') {
                        Some((id, _)) => (Place::Line(self.id(id, s)?), Some(e)),
                        None => return Err(e),
                    },
                },
            })
        };
        let ((a, name_a), (b, name_b)) = (place(from)?, place(to)?);
        // a message to oneself takes time
        let late = if a == b && late == 0 { 1 } else { late };
        let got = tick as i64 + late;
        if got < 0 {
            return Err(format!(
                "{s}\nThe message would arrive before the diagram starts."
            ));
        }
        let got = got as usize;
        if let (Place::Line(i), Some(_)) = (a, name_a) {
            self.events.insert(from.to_string(), (i, tick));
        }
        if let (Place::Line(i), Some(_)) = (b, name_b) {
            self.events.insert(to.to_string(), (i, got));
        }
        if let Place::Line(i) = b {
            let l = &mut self.lifelines[i];
            if l.later && l.created.is_none() {
                l.created = Some(got);
                if let Some(r) = l.runs.first_mut().filter(|_| l.running) {
                    r.0 = got;
                }
            }
        }
        self.messages.push(Message {
            from: a,
            to: b,
            sent: tick,
            got,
            head,
            dash,
            text: breaks(text),
        });
        Ok(())
    }
}

/// The distance of the heads, and of the diagram from its border.
const GAP: f64 = 40.0;
/// Heads do not get wider than this for their texts.
const WIDEST: f64 = 400.0;
/// Half the width of an execution, and how far the next one is moved.
const RUN: f64 = 10.0;
const NESTED: f64 = 12.0;

fn wrapped(pen: &Pen, text: &str, room: f64) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    text.lines()
        .flat_map(|l| wrap(l.trim(), room, &|s| pen.text_width(s)))
        .collect()
}

/// Draws the lines `text` with the baseline of the last at `y`.
fn write_up(pen: &mut Pen, text: &[String], x: f64, y: f64, align: Align) {
    let lh = pen.line_height();
    for (i, l) in text.iter().rev().enumerate() {
        pen.text(l, pt(x, y - lh * i as f64), align);
    }
}

/// The name of a frame in its corner, as wide as it needs. Returns its size.
fn corner(pen: &mut Pen, at: Pt, name: &[String]) -> (f64, f64) {
    let lh = pen.line_height();
    let w = name.iter().map(|l| pen.text_width(l)).fold(10.0, f64::max) + 10.0 + 10.0;
    let h = lh * name.len().max(1) as f64 + 6.0;
    for (i, l) in name.iter().enumerate() {
        pen.text(l, at + pt(4.5, lh * (i as f64 + 1.0) - 0.5), Align::Left);
    }
    pen.lines(&[
        at + pt(0.0, h),
        at + pt(w - 15.0, h),
        at + pt(w, h * 0.6),
        at + pt(w, 0.0),
    ]);
    (w, h)
}

pub(crate) fn arrow_head(pen: &mut Pen, from: Pt, tip: Pt, head: Option<bool>) {
    let l = from.distance(tip);
    if l == 0.0 {
        return;
    }
    let d = (from - tip) * (1.0 / l);
    let s = pt(-d.y, d.x);
    let (a, b) = (tip + d * 11.25 + s * 6.5, tip + d * 11.25 - s * 6.5);
    let ink = pen.fg;
    let paper = pen.paper;
    pen.solid(|pen| match head {
        None => pen.lines(&[a, tip, b]),
        Some(filled) => pen.filled(if filled { ink } else { paper }, |pen| {
            pen.area(poly(&[a, tip, b], true));
        }),
    });
}

pub fn draw(text: &str, look: &Look) -> Result<Drawn, String> {
    let p = Props::parse(text, &[])?;
    let m = Model::parse(&p.lines)?;
    let mut pen = p.pen(look);
    let ground = std::mem::replace(&mut pen.bg, CLEAR);
    let lh = pen.line_height();
    let n = m.lifelines.len();

    // how wide the heads have to be for the texts
    let mut head_w = 100.0f64;
    let mut widen = |crowded: &dyn Fn(f64) -> bool| {
        // (what is too much for the widest is not measured for each width)
        if head_w < WIDEST && crowded(WIDEST) {
            head_w = WIDEST;
        }
        while head_w < WIDEST && crowded(head_w) {
            head_w += 4.0;
        }
    };
    for l in &m.lifelines {
        let words = l.title.split_whitespace().count();
        let most = 3.max(l.title.lines().count()).min(words);
        widen(&|w| wrapped(&pen, &l.title, w - 10.0).len() > most);
    }
    let room = |a: Place, b: Place, head_w: f64| match (a, b) {
        (Place::Line(a), Place::Line(b)) if a != b => {
            a.abs_diff(b) as f64 * (head_w + GAP) - 2.0 * RUN - 16.0
        }
        (Place::Line(_), Place::Line(_)) => head_w / 2.0 + GAP - 44.0,
        _ => head_w / 2.0 + 10.0,
    };
    for m in &m.messages {
        let most = 2.max(m.text.lines().count());
        widen(&|w| wrapped(&pen, &m.text, room(m.from, m.to, w)).len() > most);
    }
    let all = n as f64 * head_w + n.saturating_sub(1) as f64 * GAP + 2.0 * GAP;
    let title: Vec<String> = m
        .title
        .iter()
        .flat_map(|t| t.lines().map(str::to_string))
        .collect();
    let widest = title.iter().map(|l| pen.text_width(l)).fold(0.0, f64::max) + 40.0;
    let width = (all.max(widest) / 10.0).ceil() * 10.0;
    let left = (width - all) / 2.0 + GAP;
    let head_x = |i: usize| left + i as f64 * (head_w + GAP);
    let axis = |i: usize| head_x(i) + head_w / 2.0;

    let mut y = 0.0;
    if !title.is_empty() {
        y = lh * title.len() as f64 + 6.0;
    }
    let desc: Vec<String> = m
        .desc
        .iter()
        .flat_map(|t| t.lines().map(str::to_string))
        .collect();
    let desc_y = y + 10.0;
    if !desc.is_empty() {
        y = desc_y + lh * desc.len() as f64 - 10.0;
    }
    let heads_y = y + GAP;
    let titles: Vec<Vec<String>> = m
        .lifelines
        .iter()
        .map(|l| wrapped(&pen, &l.title, head_w - 10.0))
        .collect();
    let height = |i: usize| {
        let text = lh * titles[i].len().max(1) as f64;
        if m.lifelines[i].actor {
            text + 50.0
        } else {
            text + 10.0
        }
    };
    let head_h = (0..n)
        .filter(|i| m.lifelines[*i].created.is_none())
        .map(height)
        .fold(0.0, f64::max);

    // the height of every tick
    let ticks = m
        .messages
        .iter()
        .map(|m| m.got.max(m.sent))
        .chain([m.last])
        .max()
        .unwrap_or(0)
        + 1;
    let mut half = vec![13.0f64; ticks];
    let labels: Vec<Vec<String>> = m
        .messages
        .iter()
        .map(|msg| wrapped(&pen, &msg.text, room(msg.from, msg.to, head_w)))
        .collect();
    for (msg, text) in m.messages.iter().zip(&labels) {
        let h = text.len() as f64 * lh;
        if msg.from == msg.to {
            for t in [msg.sent, msg.got] {
                half[t] = half[t].max(h / 2.0 + 3.0);
            }
        } else {
            half[msg.sent] = half[msg.sent].max(h + 3.0);
        }
    }
    let span_w = |(a, b): (usize, usize)| (b - a) as f64 * (head_w + GAP) + head_w;
    let notes: Vec<Vec<String>> = m
        .notes
        .iter()
        .map(|(_, span, _, text)| wrapped(&pen, text, span_w(*span) - 20.0))
        .collect();
    for ((kind, _, t, _), text) in m.notes.iter().zip(&notes) {
        let h = text.len().max(1) as f64 * lh;
        let pad = if matches!(kind, Note::Plain) {
            0.0
        } else {
            5.0
        };
        half[*t] = half[*t].max(h / 2.0 + pad + 3.0);
    }
    for (i, l) in m.lifelines.iter().enumerate() {
        if let Some(t) = l.created {
            half[t] = half[t].max(height(i) / 2.0 + 3.0);
        }
    }
    // frames that start or end together are drawn around each other
    let overlap = |a: &Fragment, b: &Fragment| a.lines.0 <= b.lines.1 && b.lines.0 <= a.lines.1;
    let mut depth_top = vec![0usize; m.fragments.len()];
    let mut depth_end = vec![0usize; m.fragments.len()];
    for (i, f) in m.fragments.iter().enumerate() {
        depth_top[i] = m.fragments[..i]
            .iter()
            .zip(&depth_top)
            .filter(|(g, _)| g.start == f.start && overlap(f, g))
            .map(|(_, d)| d + 1)
            .max()
            .unwrap_or(0);
    }
    for (i, f) in m.fragments.iter().enumerate().rev() {
        depth_end[i] = m
            .fragments
            .iter()
            .enumerate()
            .skip(i + 1)
            .filter(|(_, g)| g.end == f.end && overlap(f, g))
            .map(|(k, _)| depth_end[k] + 1)
            .max()
            .unwrap_or(0);
    }
    let mut above = vec![0.0f64; ticks];
    let mut below = vec![0.0f64; ticks];
    for (i, f) in m.fragments.iter().enumerate() {
        above[f.start] = above[f.start].max(7.0 * (depth_top[i] + 1) as f64);
        let e = f.end.unwrap_or(m.last).min(ticks - 1);
        below[e] = below[e].max(7.0 * (depth_end[i] + 1) as f64);
    }
    let mut at = Vec::with_capacity(ticks);
    // where a tick starts, with the frames that start in it, and ends
    let mut tops = Vec::with_capacity(ticks);
    let mut ends = Vec::with_capacity(ticks);
    let mut y = heads_y + head_h + 3.0;
    for t in 0..ticks {
        tops.push(y);
        y += above[t] + half[t];
        at.push(y);
        y += half[t];
        ends.push(y);
        y += below[t];
    }
    let bottom = at[m.last.min(ticks - 1)] + 10.0;
    let frame_h = ((bottom + 20.0) / 10.0).ceil() * 10.0;

    // the edge of what is on lifeline `i` at tick `t`, on a side
    let level = |i: usize, t: usize| {
        m.lifelines[i]
            .runs
            .iter()
            .filter(|r| r.0 <= t && r.1.is_none_or(|e| e >= t))
            .count()
    };
    let edge = |i: usize, t: usize, right: bool| match level(i, t) {
        0 => axis(i),
        n if right => axis(i) + RUN + NESTED * (n - 1) as f64,
        _ => axis(i) - RUN,
    };

    // what hides the lifelines
    let mut holes: Vec<Rect> = Vec::new();

    pen.bg = ground;
    pen.rect(Rect::new(0.0, 0.0, width - 1.0, frame_h - 1.0));
    pen.bg = CLEAR;
    if !title.is_empty() {
        corner(&mut pen, pt(0.0, 0.0), &title);
    }
    for (i, l) in desc.iter().enumerate() {
        let y = desc_y + lh * (i as f64 + 1.0) - BASELINE;
        pen.text(l, pt(10.0, y), Align::Left);
    }

    for (i, f) in m.fragments.iter().enumerate() {
        let end = f.end.unwrap_or(m.last).min(ticks - 1);
        let around = |g: &&Fragment, side: fn(&Fragment) -> usize| {
            let last = g.end.unwrap_or(m.last);
            g.start <= f.start && last >= end && side(g) == side(f)
        };
        let l = m.fragments[..i]
            .iter()
            .filter(|g| around(g, |f| f.lines.0))
            .count();
        let r = m.fragments[..i]
            .iter()
            .filter(|g| around(g, |f| f.lines.1))
            .count();
        let x = head_x(f.lines.0) + 7.0 * l as f64;
        let e = head_x(f.lines.1) + head_w - 7.0 * r as f64;
        let top = tops[f.start] + 3.0 + 7.0 * depth_top[i] as f64;
        let low = ends[end] + 4.0 + 7.0 * depth_end[i] as f64;
        pen.rect(Rect::new(x, top, e - x, low - top));
        let name: Vec<String> = f.name.lines().map(str::to_string).collect();
        let (w, h) = corner(&mut pen, pt(x, top), &name);
        holes.push(Rect::new(x, top, w, h));
        for t in &f.parts {
            let y = tops[(*t).min(ticks - 1)];
            pen.dashed(Dash::Dashed, |pen| pen.line(pt(x, y), pt(e, y)));
        }
    }

    for ((kind, span, t, _), text) in m.notes.iter().zip(&notes) {
        let depth = |side: fn(&Fragment) -> usize, i: usize| {
            m.fragments
                .iter()
                .filter(|g| g.start <= *t && g.end.unwrap_or(m.last) >= *t && side(g) == i)
                .count() as f64
                * 7.0
        };
        let th = text.len().max(1) as f64 * lh;
        let (x, w) = match kind {
            Note::Plain => {
                let w = text.iter().map(|l| pen.text_width(l)).fold(0.0, f64::max);
                (axis(span.0) - w / 2.0, w)
            }
            Note::State => (head_x(span.0), head_w),
            _ => {
                let x = head_x(span.0) + depth(|f| f.lines.0, span.0);
                (
                    x,
                    head_x(span.1) + head_w - depth(|f| f.lines.1, span.1) - x,
                )
            }
        };
        let pad = if matches!(kind, Note::Plain) {
            0.0
        } else {
            5.0
        };
        let r = Rect::new(x, at[*t] - th / 2.0 - pad, w, th + 2.0 * pad);
        match kind {
            Note::Plain => {}
            Note::Ref => {
                pen.rect(r);
                corner(&mut pen, pt(r.x, r.y), &["ref".to_string()]);
            }
            _ => pen.area(round_rect(r, r.h / 2.0)),
        }
        holes.push(r);
        write_up(
            &mut pen,
            text,
            x + w / 2.0,
            at[*t] + th / 2.0 - BASELINE,
            Align::Center,
        );
    }

    for (i, l) in m.lifelines.iter().enumerate() {
        if l.later && l.created.is_none() {
            return Err(format!(
                "obj={}\nCREATED_LATER, but no message creates it.",
                l.title.replace('\n', "\\n")
            ));
        }
        let own = height(i);
        let head = match l.created {
            Some(t) => Rect::new(head_x(i), at[t] - own / 2.0, head_w, own),
            None => Rect::new(head_x(i), heads_y, head_w, head_h),
        };
        pen.bg = ground;
        let th = lh * titles[i].len() as f64;
        if l.actor {
            actor(&mut pen, pt(axis(i), head.y), 1.0);
            write_up(
                &mut pen,
                &titles[i],
                axis(i),
                head.y + 50.0 + th - 3.5,
                Align::Center,
            );
        } else {
            pen.rect(head);
            if l.active {
                for x in [head.x + 10.0, head.right() - 10.0] {
                    pen.line(pt(x, head.y), pt(x, head.bottom()));
                }
            }
            write_up(
                &mut pen,
                &titles[i],
                axis(i),
                head.center().y + th / 2.0 - 3.5,
                Align::Center,
            );
        }
        let stop = l.destroyed.map_or(bottom, |t| at[t]);
        // the executions, and between them the lifeline
        let mut parts: Vec<(f64, f64)> = Vec::new();
        let mut runs: Vec<(f64, f64, usize)> = Vec::new();
        for (k, (a, b)) in l.runs.iter().enumerate() {
            let inner = l.runs[..k]
                .iter()
                .filter(|r| r.0 <= *a && r.1.is_none_or(|e| e >= *a))
                .count();
            let top = if *a == 0 && l.running && k == 0 {
                head.bottom()
            } else {
                at[*a]
            };
            let end = b.map_or(stop, |t| at[t]);
            runs.push((top, end, inner));
            parts.push((top, end));
        }
        for (top, end, inner) in runs {
            let x = axis(i) + NESTED * inner as f64;
            let r = Rect::new(x - RUN, top, 2.0 * RUN, end - top);
            // (it covers the one under it)
            let paper = pen.paper;
            if inner > 0 {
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
                    Some(paper),
                    None,
                );
            }
            pen.area(poly(&[pt(r.x, r.y), pt(r.right(), r.y)], false));
            pen.area(poly(
                &[pt(r.x, r.bottom()), pt(r.right(), r.bottom())],
                false,
            ));
            for x in [r.x, r.right()] {
                for (a, b) in free(r.y, r.bottom(), x, &holes, &[]) {
                    pen.line(pt(x, a), pt(x, b));
                }
            }
        }
        pen.bg = CLEAR;
        for (a, b) in free(head.bottom(), stop, axis(i), &holes, &parts) {
            pen.dashed(Dash::Dashed, |pen| pen.line(pt(axis(i), a), pt(axis(i), b)));
        }
        if l.destroyed.is_some() {
            let c = pt(axis(i), stop);
            pen.line(c + pt(-10.0, -10.0), c + pt(10.0, 10.0));
            pen.line(c + pt(-10.0, 10.0), c + pt(10.0, -10.0));
        }
    }
    for (i, t, start) in &m.coregions {
        let d = if *start { 1.0 } else { -1.0 };
        let (x, y) = (axis(*i), at[*t] - 5.0 * d);
        pen.lines(&[
            pt(x - 10.0, y + 10.0 * d),
            pt(x - 10.0, y),
            pt(x + 10.0, y),
            pt(x + 10.0, y + 10.0 * d),
        ]);
    }

    for (msg, text) in m.messages.iter().zip(&labels) {
        let (y1, y2) = (at[msg.sent], at[msg.got]);
        let filled = match msg.head {
            Head::Open => None,
            Head::Hollow => Some(false),
            Head::Filled => Some(true),
        };
        if let (Place::Line(i), true) = (msg.from, msg.from == msg.to) {
            let (a, b) = (edge(i, msg.sent, true), edge(i, msg.got, true));
            let far = a.max(b).max(axis(i)) + 30.0;
            let line = [pt(a, y1), pt(far, y1), pt(far, y2), pt(b, y2)];
            pen.dashed(msg.dash, |pen| pen.lines(&line));
            arrow_head(&mut pen, line[2], line[3], filled);
            let th = text.len() as f64 * lh;
            write_up(
                &mut pen,
                text,
                far + 4.5,
                (y1 + y2 + th) / 2.0 - 3.5,
                Align::Left,
            );
            continue;
        }
        // which way it goes
        let index = |p: Place| match p {
            Place::Line(i) => Some(i),
            _ => None,
        };
        let first_half = |i: usize| 2 * i < n.saturating_sub(1) || i == 0;
        let right = match (index(msg.from), index(msg.to)) {
            (Some(a), Some(b)) => a < b,
            (Some(a), None) if msg.to == Place::Gate => !first_half(a) || n == 1,
            (None, Some(b)) if msg.from == Place::Gate => first_half(b),
            _ => true,
        };
        let x_of = |p: Place, t: usize, other: Place, out: bool| match p {
            Place::Line(i) if m.lifelines[i].created == Some(t) && !out => {
                if right {
                    head_x(i)
                } else {
                    head_x(i) + head_w
                }
            }
            Place::Line(i) => edge(i, t, right == out),
            Place::Gate => {
                if right == out {
                    0.0
                } else {
                    width - 1.0
                }
            }
            Place::Dot => {
                let i = index(other).unwrap_or(0);
                if out {
                    head_x(i) + RUN
                } else {
                    head_x(i) + head_w - RUN
                }
            }
        };
        let a = pt(x_of(msg.from, msg.sent, msg.to, true), y1);
        let b = pt(x_of(msg.to, msg.got, msg.from, false), y2);
        let ink = pen.fg;
        let (mut start, mut end) = (a, b);
        if msg.from == Place::Dot {
            pen.dot(a, 10.0, ink);
            start.x += 10.0;
        }
        if msg.to == Place::Dot {
            pen.dot(b, 10.0, ink);
            end.x -= 10.0;
        }
        pen.dashed(msg.dash, |pen| pen.line(start, end));
        arrow_head(&mut pen, start, end, filled);
        if y1 == y2 {
            write_up(
                &mut pen,
                text,
                (start.x + end.x) / 2.0,
                y1 - 3.5,
                Align::Center,
            );
        } else {
            let (x, align) = if right {
                (start.x + 15.5, Align::Left)
            } else {
                (start.x - 15.5, Align::Right)
            };
            write_up(&mut pen, text, x, y1 - 3.5, align);
        }
    }
    for (a, b) in &m.orders {
        let place = |e: &String| {
            let (i, t) = m.events[e];
            pt(axis(i), at[t])
        };
        let (a, b) = (place(a), place(b));
        pen.dashed(Dash::Dashed, |pen| pen.line(a, b));
        arrow_head(&mut pen, a, a + (b - a) * 0.5, None);
    }
    Ok(Drawn {
        shapes: pen.shapes,
        size: Some((width, frame_h)),
        ..Drawn::default()
    })
}

/// What of the line from `a` to `b` at `x` is not in a hole or a part.
fn free(a: f64, b: f64, x: f64, holes: &[Rect], parts: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut cut: Vec<(f64, f64)> = holes
        .iter()
        .filter(|r| x > r.x && x < r.right())
        .map(|r| (r.y, r.bottom()))
        .chain(parts.iter().copied())
        .collect();
    cut.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    let mut at = a;
    for (s, e) in cut {
        if s > at {
            out.push((at, s.min(b)));
        }
        at = at.max(e);
    }
    if at < b {
        out.push((at, b));
    }
    out.retain(|(a, b)| b - a > 0.5);
    out
}
