//! `SequenceDiagram`: the sequence diagrams of older versions.

use crate::draw::*;
use crate::elements::Drawn;
use crate::sequence::arrow_head;
use crate::text::Props;

const ROW: f64 = 30.0;

struct Message<'a> {
    from: usize,
    to: usize,
    arrow: &'a str,
    text: &'a str,
    row: usize,
}

pub fn draw(text: &str, w: f64, h: f64, look: &Look) -> Result<Drawn, String> {
    let p = Props::parse(text, &[])?;
    let mut pen = p.pen(look);
    let lh = pen.line_height();
    let mut title = "";
    // the text and the id of every object
    let mut heads: Vec<(String, String)> = Vec::new();
    let mut messages: Vec<Message> = Vec::new();
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut frames: Vec<(usize, Option<usize>, &str)> = Vec::new();
    let mut row = 0;
    for l in p.lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()) {
        if let Some(t) = l.strip_prefix("title:") {
            title = t.trim();
            continue;
        }
        if let Some(t) = l.strip_prefix("iframe{") {
            frames.push((row, None, t.trim_start_matches(':')));
            row += 1;
            continue;
        }
        if l == "iframe}" {
            let open = frames.iter_mut().rev().find(|f| f.1.is_none());
            open.ok_or("iframe}\nThere is no open frame.")?.1 = Some(row);
            row += 1;
            continue;
        }
        if heads.is_empty() {
            for (i, o) in l.split('|').enumerate() {
                let o = o.trim();
                let inner = o.strip_prefix('_').and_then(|o| o.strip_suffix('_'));
                let (name, id) = inner.unwrap_or(o).split_once('~').unwrap_or((o, ""));
                let name = if inner.is_some() && !id.is_empty() {
                    format!("_{name}_")
                } else {
                    name.to_string()
                };
                let id = if id.is_empty() {
                    format!("id{}", i + 1)
                } else {
                    id.to_string()
                };
                heads.push((name, id));
            }
            continue;
        }
        let find = |id: &str| heads.iter().position(|h| h.1 == id.trim());
        for part in l.split(';').filter(|s| !s.trim().is_empty()) {
            let mut fields = part.splitn(3, ':');
            let line = fields.next().unwrap_or("");
            let bad = || format!("{part}\nA message is id1->id2:id1,id2:text");
            let at = line.find(['-', '.', '<']).ok_or_else(bad)?;
            let len = line[at..]
                .find(|c| !"-./<>".contains(c))
                .unwrap_or(line.len() - at);
            let arrow = &line[at..at + len];
            let (from, to) = (find(&line[..at]), find(&line[at + len..]));
            let (mut from, mut to) = from.zip(to).ok_or_else(bad)?;
            if arrow.starts_with('<') {
                std::mem::swap(&mut from, &mut to);
            }
            let mut text = fields.next().unwrap_or("");
            // the objects that are active, when the field has only these
            let ids: Option<Vec<usize>> = text.split(',').map(find).collect();
            if let Some(ids) = ids {
                runs.extend(ids.into_iter().map(|i| (i, row)));
                text = fields.next().unwrap_or("");
            }
            messages.push(Message {
                from,
                to,
                arrow,
                text,
                row,
            });
        }
        row += 1;
    }

    let head_w = heads
        .iter()
        .map(|h| pen.text_width(&h.0))
        .fold(40.0, f64::max)
        + 20.0;
    let mut gap = 40.0f64;
    for m in &messages {
        let far = m.from.abs_diff(m.to).max(1) as f64;
        gap = gap.max((pen.text_width(m.text) + 50.0) / far - head_w);
    }
    let top = if title.is_empty() { 0.0 } else { lh + 9.0 };
    let head_y = top + 10.0;
    let rows_y = head_y + ROW + 15.0;
    let nested = frames.len() as f64 * 5.0;
    let left = 10.0 + nested;
    let axis = |i: usize| left + head_w / 2.0 + i as f64 * (head_w + gap);
    let y = |r: usize| rows_y + ROW * (r as f64 + 0.5);
    let bottom = rows_y + ROW * row as f64 + 15.0;
    let right = axis(heads.len().saturating_sub(1)) + head_w / 2.0 + left;
    let up = |v: f64| (v / 10.0).ceil() * 10.0;
    let (w, h) = (up(right).max(w), up(bottom + 12.0).max(h));

    pen.rect(Rect::new(0.0, 0.0, w - 1.0, h - 1.0));
    pen.bg = CLEAR;
    if !title.is_empty() {
        pen.text(title, pt(9.0, lh + 1.0), Align::Left);
        let tw = pen.text_width(title) + 14.0;
        pen.lines(&[pt(0.0, top), pt(tw, top), pt(tw + top, 0.0)]);
    }
    let active = |i: usize, r: usize| runs.contains(&(i, r));
    for (i, (name, _)) in heads.iter().enumerate() {
        let x = axis(i);
        pen.rect(Rect::new(x - head_w / 2.0, head_y, head_w, ROW));
        pen.text(name, pt(x, head_y + 20.0), Align::Center);
        let mut from = head_y + ROW;
        let mut r = 0;
        while r < row {
            if !active(i, r) {
                r += 1;
                continue;
            }
            let start = r;
            while r < row && active(i, r) {
                r += 1;
            }
            let (a, b) = (y(start) - ROW / 2.0, y(r - 1) + ROW / 2.0);
            pen.dashed(Dash::Dashed, |pen| pen.line(pt(x, from), pt(x, a)));
            pen.rect(Rect::new(x - 10.0, a, 20.0, b - a));
            from = b;
        }
        pen.dashed(Dash::Dashed, |pen| pen.line(pt(x, from), pt(x, bottom)));
    }
    for (i, (start, end, name)) in frames.iter().enumerate() {
        let inset = 5.0 * (i as f64 + 1.0);
        let a = y(*start) - 10.0;
        let b = y(end.unwrap_or(row.saturating_sub(1))) - 10.0;
        pen.rect(Rect::new(inset, a, w - 1.0 - 2.0 * inset, b - a));
        pen.text(name, pt(inset + 10.0, a + lh + 1.0), Align::Left);
        let e = inset + 10.0 + pen.text_width(name) + 7.0;
        pen.lines(&[
            pt(inset, a + 20.0),
            pt(e, a + 20.0),
            pt(e + 10.0, a + 10.0),
            pt(e + 10.0, a),
        ]);
    }
    for m in &messages {
        let y = y(m.row);
        let edge = |i: usize, side: f64| {
            axis(i) + if active(i, m.row) { 10.0 * side } else { 0.0 }
        };
        let dash = if m.arrow.contains('.') {
            Dash::Dashed
        } else {
            Dash::Solid
        };
        if m.from == m.to {
            let x = edge(m.from, 1.0);
            let s = arc(Rect::new(x - 15.0, y - 9.0, 30.0, 19.0), 90.0, -180.0);
            let stroke = pen.stroke().map(|s| Stroke { dash, ..s });
            pen.path(s, None, stroke);
            arrow_head(&mut pen, pt(x + 12.0, y + 5.0), pt(x, y + 10.0), None);
            pen.text(m.text, pt(x + 27.0, y + 6.0), Align::Left);
            continue;
        }
        let side = if m.to > m.from { 1.0 } else { -1.0 };
        let (a, b) = (pt(edge(m.from, side), y), pt(edge(m.to, -side), y));
        pen.dashed(dash, |pen| pen.line(a, b));
        let heads = m.arrow.matches(['>', '<']).count();
        if m.arrow.contains('/') {
            pen.line(b, b + pt(-side * 7.0, -7.0));
        } else {
            arrow_head(&mut pen, a, b, (heads > 1).then_some(heads > 2));
        }
        pen.text(m.text, pt((a.x + b.x) / 2.0, y - 2.0), Align::Center);
    }
    Ok(Drawn {
        shapes: pen.shapes,
        ..Drawn::default()
    })
}
