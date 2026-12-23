//! `PlotGrid`: bars, lines, points and pies from tables in the text.

use crate::draw::*;
use crate::elements::Drawn;
use crate::text::Props;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default)]
struct Table {
    name: String,
    /// The titles of the columns and rows; empty where there are none.
    columns: Vec<String>,
    rows: Vec<String>,
    values: Vec<Vec<f64>>,
}

impl Table {
    fn read(name: &str, lines: &[&str]) -> Result<Table, String> {
        let mut t = Table {
            name: name.to_string(),
            ..Table::default()
        };
        let number = |s: &str| s.trim().parse::<f64>().ok().filter(|v| v.is_finite());
        for (i, l) in lines.iter().enumerate() {
            let cells: Vec<&str> = l.split('\t').collect();
            if i == 0 && cells.iter().any(|c| number(c).is_none()) {
                t.columns = cells.iter().map(|c| c.trim().to_string()).collect();
                continue;
            }
            let titled = number(cells[0]).is_none();
            t.rows.push(if titled {
                cells[0].trim().to_string()
            } else {
                String::new()
            });
            t.values.push(
                cells[usize::from(titled)..]
                    .iter()
                    .map(|c| number(c).ok_or_else(|| format!("{l}\n{c} is not a number.")))
                    .collect::<Result<_, _>>()?,
            );
        }
        if t.columns.first().is_some_and(String::is_empty) && t.rows.iter().any(|r| !r.is_empty()) {
            t.columns.remove(0);
        }
        Ok(t)
    }

    fn inverted(&self) -> Table {
        let n = self.values.iter().map(Vec::len).max().unwrap_or(0);
        Table {
            name: self.name.clone(),
            columns: self.rows.clone(),
            rows: (0..n)
                .map(|i| self.columns.get(i).cloned().unwrap_or_default())
                .collect(),
            values: (0..n)
                .map(|i| {
                    self.values
                        .iter()
                        .map(|r| r.get(i).copied().unwrap_or(0.0))
                        .collect()
                })
                .collect(),
        }
    }
}

const KEYS: [&str; 12] = [
    "type",
    "colors",
    "data",
    "data.invert",
    "tooltip",
    "axis.desc.show",
    "axis.value.show",
    "axis.value.list",
    "value.min",
    "value.max",
    "grid.width",
    "axis.desc.list",
];

type Settings = BTreeMap<String, String>;

fn set(to: &mut Settings, line: &str) -> Result<(), String> {
    let (k, v) = line
        .split_once('=')
        .ok_or_else(|| format!("{line}\nneither data, nor plot, nor a setting"))?;
    let k = k.trim();
    if !KEYS.contains(&k) {
        return Err(format!("{line}\nValid are: {}", KEYS.join(", ")));
    }
    if v.trim() == "auto" {
        to.remove(k);
    } else {
        to.insert(k.to_string(), v.trim().to_string());
    }
    Ok(())
}

pub fn draw(text: &str, w: f64, h: f64, look: &Look) -> Result<Drawn, String> {
    // (its colours are its own: the text has no settings for the element)
    let p = Props::parse(text, &[])?;
    let mut tables: Vec<Table> = Vec::new();
    let mut plots: Vec<Settings> = Vec::new();
    let mut now = Settings::new();
    let mut width = None;
    let mut i = 0;
    while i < p.lines.len() {
        let l = p.lines[i].as_str();
        i += 1;
        let word = l.split_whitespace().next().unwrap_or("");
        match word {
            "" => {}
            "data" => {
                let mut rows = Vec::new();
                while i < p.lines.len() && !p.lines[i].trim().is_empty() {
                    rows.push(p.lines[i].as_str());
                    i += 1;
                }
                tables.push(Table::read(l["data".len()..].trim(), &rows)?);
            }
            "plot" => {
                let mut own = now.clone();
                for s in l.split_whitespace().skip(1) {
                    set(&mut own, s)?;
                }
                plots.push(own);
            }
            _ => {
                set(&mut now, l)?;
                if let Some(v) = now.get("grid.width") {
                    width = v.parse::<usize>().ok().filter(|v| (1..=100).contains(v));
                    if width.is_none() {
                        return Err(format!("grid.width={v}\na number of plots"));
                    }
                }
            }
        }
    }
    let all: Vec<f64> = tables
        .iter()
        .flat_map(|t| t.values.iter().flatten().copied())
        .collect();
    let columns = width.unwrap_or(((plots.len() as f64).sqrt().round() as usize).max(1));
    let rows = plots.len().div_ceil(columns).max(1);
    let (cw, ch) = (w / columns as f64, h / rows as f64);
    let mut pen = p.pen(look);
    for (i, s) in plots.iter().enumerate() {
        let cell = Rect::new((i % columns) as f64 * cw, (i / columns) as f64 * ch, cw, ch);
        let table = match s.get("data") {
            Some(d) => match d.strip_prefix('#').map(|n| n.parse::<usize>()) {
                Some(Ok(n)) => tables.get(n.wrapping_sub(1)),
                _ => tables.iter().find(|t| t.name == *d),
            }
            .ok_or_else(|| format!("data={d}\nThere is no such data."))?,
            // one after the other
            None => tables
                .get(i % tables.len().max(1))
                .ok_or("plot\nThere is no data to plot.")?,
        };
        let turned;
        let table = if s.get("data.invert").is_some_and(|v| v == "true") {
            turned = table.inverted();
            &turned
        } else {
            table
        };
        plot(&mut pen, table, s, cell, &all)?;
    }
    Ok(Drawn {
        shapes: pen.shapes,
        clip: true,
        ..Drawn::default()
    })
}

const HALF: u8 = 125;

fn opaque([r, g, b]: [u8; 3]) -> Rgba {
    [r, g, b, 255]
}

fn darker(c: [u8; 3]) -> Rgba {
    opaque(c.map(|c| c.saturating_sub(75)))
}

fn plot(pen: &mut Pen, t: &Table, s: &Settings, cell: Rect, all: &[f64]) -> Result<(), String> {
    let kind = s.get("type").map_or("bar", String::as_str);
    if !["bar", "line", "pie", "scatter"].contains(&kind) {
        return Err(format!("type={kind}\nValid are: pie, line, bar, scatter"));
    }
    let names = s
        .get("colors")
        .map_or("red,blue,green,orange,cyan,magenta,pink,yellow", |c| c);
    let colors: Vec<[u8; 3]> = names
        .split(',')
        .map(|c| color(c).ok_or_else(|| format!("colors={names}\n{c} is not a colour.")))
        .collect::<Result<_, _>>()?;
    let color = |i: usize| colors[i % colors.len()];
    let values: Vec<f64> = t.values.iter().flatten().copied().collect();
    if values.is_empty() {
        return Ok(());
    }
    let title = |i: usize| t.columns.get(i).map_or("", String::as_str);
    let ink = pen.fg;
    let size = pen.size;

    if kind == "pie" {
        let area = Rect::new(cell.x + 15.0, cell.y + 15.0, cell.w - 30.0, cell.h - 30.0);
        let c = area.center();
        let r = area.w.min(area.h).max(4.0) / 2.0;
        let sum: f64 = values.iter().map(|v| v.abs()).sum();
        let mut a = 0.0;
        for (i, v) in values.iter().enumerate() {
            let part = if sum == 0.0 {
                0.0
            } else {
                v.abs() / sum * 360.0
            };
            let mut seg = arc(Rect::new(c.x - r, c.y - r, 2.0 * r, 2.0 * r), a, part);
            if part < 359.99 {
                seg.push(Seg::Line(c));
            }
            seg.push(Seg::Close);
            let [cr, cg, cb] = color(i);
            let stroke = Stroke {
                color: pen.paper,
                width: 1.0,
                dash: Dash::Solid,
            };
            pen.path(seg, Some([cr, cg, cb, HALF]), Some(stroke));
            let m = (a + part / 2.0).to_radians();
            pen.fg = darker(color(i));
            let at = pt(c.x + r * m.cos(), c.y - r * m.sin());
            pen.text(title(i), at, Align::Center);
            pen.fg = ink;
            a += part;
        }
        return Ok(());
    }

    let bar = kind == "bar";
    let shown = |key: &str, default: &str| -> Result<Vec<String>, String> {
        let v = s.get(key).map_or(default, String::as_str);
        v.split(',')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(|v| {
                if ["axis", "line", "marker", "text"].contains(&v) {
                    Ok(v.to_string())
                } else {
                    Err(format!("{key}={v}\nValid are: axis, line, marker, text"))
                }
            })
            .collect()
    };
    let desc = shown(
        "axis.desc.show",
        if kind == "line" {
            "axis,line,marker,text"
        } else {
            "axis,marker,text"
        },
    )?;
    let value = shown(
        "axis.value.show",
        if kind == "scatter" {
            "axis,marker,text"
        } else {
            "axis,line,marker,text"
        },
    )?;
    let has = |l: &[String], k: &str| l.iter().any(|v| v == k);

    // the range of the values
    let low = values.iter().copied().fold(f64::INFINITY, f64::min);
    let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let (mut low, mut high) = if bar {
        (low.min(0.0), high.max(0.0))
    } else {
        (low, high)
    };
    let mut marks: Vec<f64> = Vec::new();
    for v in s
        .get("axis.value.list")
        .map_or("relevant", String::as_str)
        .split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        if v == "relevant" {
            marks.extend(&values);
        } else {
            let n: f64 = v
                .parse()
                .map_err(|_| format!("axis.value.list={v}\nnumbers, or relevant"))?;
            marks.push(n);
            low = low.min(n);
            high = high.max(n);
        }
    }
    let limit = |key: &str, now: f64, f: fn(f64, f64) -> f64| match s.get(key) {
        None => Ok(now),
        Some(v) if v == "all" => Ok(all.iter().copied().fold(now, f)),
        Some(v) => v
            .parse::<f64>()
            .map_err(|_| format!("{key}={v}\na number, or all")),
    };
    low = limit("value.min", low, f64::min)?;
    high = limit("value.max", high, f64::max)?;
    if high <= low {
        high = low + 1.0;
    }
    marks.retain(|v| (low..=high).contains(v));
    marks.sort_by(f64::total_cmp);
    marks.dedup();

    let mark = |v: f64| {
        let s = format!("{v:.1}");
        if (s.parse::<f64>().unwrap_or(v) - v).abs() < 1e-9 {
            s
        } else {
            format!("{v}")
        }
    };
    let beside = if has(&value, "text") {
        marks
            .iter()
            .map(|v| pen.text_width(&mark(*v)))
            .fold(0.0, f64::max)
            + 8.0
            - 15.0
    } else {
        0.0
    }
    .max(0.0);
    let a = Rect::new(
        cell.x + 15.0 + beside,
        cell.y + 15.0,
        (cell.w - 30.0 - beside).max(1.0),
        (cell.h - 30.0).max(1.0),
    );
    let y = |v: f64| a.bottom() - (v.clamp(low, high) - low) / (high - low) * a.h;
    let n = t.values.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let x = |i: usize| a.x + a.w * (i as f64 + 0.5) / n as f64;
    let zero = y(0f64.clamp(low, high));
    let thin = Stroke {
        color: [ink[0], ink[1], ink[2], 20],
        width: 1.0,
        dash: Dash::Solid,
    };

    if bar {
        let many = t.values.len();
        let w = a.w / n as f64 / many as f64;
        for (r, row) in t.values.iter().enumerate() {
            for (i, v) in row.iter().enumerate() {
                let c = color(if many == 1 { i } else { r });
                let x = a.x + a.w * i as f64 / n as f64 + w * r as f64;
                let (top, low) = (y(*v).min(zero), y(*v).max(zero));
                pen.path(
                    poly(
                        &[pt(x, top), pt(x + w, top), pt(x + w, low), pt(x, low)],
                        true,
                    ),
                    Some([c[0], c[1], c[2], HALF]),
                    Some(Stroke {
                        color: pen.paper,
                        ..thin
                    }),
                );
            }
        }
    }
    if has(&desc, "line") {
        for i in 0..n {
            let l = poly(&[pt(x(i), a.y), pt(x(i), a.bottom())], false);
            pen.path(l, None, Some(thin));
        }
    }
    if has(&value, "line") {
        for v in &marks {
            let l = poly(&[pt(a.x, y(*v)), pt(a.right(), y(*v))], false);
            pen.path(l, None, Some(thin));
        }
    }
    if !bar {
        for (r, row) in t.values.iter().enumerate() {
            // one row has one colour
            let c = opaque(color(r));
            let points: Vec<Pt> = row
                .iter()
                .enumerate()
                .map(|(i, v)| pt(x(i), y(*v)))
                .collect();
            if kind == "line" {
                pen.path(
                    poly(&points, false),
                    None,
                    Some(Stroke { color: c, ..thin }),
                );
            } else {
                for p in &points {
                    pen.dot(*p, 2.5, c);
                }
            }
            if let (Some(p), Some(name)) = (points.last(), t.rows.get(r)) {
                pen.fg = darker(color(r));
                pen.text(name, *p, Align::Center);
                pen.fg = ink;
            }
        }
    }
    if has(&desc, "axis") {
        pen.line(pt(a.x, zero), pt(a.right(), zero));
    }
    if has(&value, "axis") {
        pen.line(pt(a.x, a.y), pt(a.x, a.bottom()));
    }
    for i in 0..n {
        if has(&desc, "marker") {
            pen.line(pt(x(i), zero), pt(x(i), zero + 5.0));
        }
        if has(&desc, "text") {
            pen.text(title(i), pt(x(i), zero + 5.0 + size), Align::Center);
        }
    }
    for v in &marks {
        if has(&value, "marker") {
            pen.line(pt(a.x - 5.0, y(*v)), pt(a.x, y(*v)));
        }
        if has(&value, "text") {
            pen.text(&mark(*v), pt(a.x - 7.0, y(*v) + size * 0.36), Align::Right);
        }
    }
    Ok(())
}
