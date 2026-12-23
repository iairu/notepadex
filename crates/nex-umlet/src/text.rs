//! The text of an element: `key=value` lines that set how it looks, and
//! the lines written in it, with their markup, separators and wrapping.

use crate::draw::*;
use std::collections::BTreeMap;

/// Takes the marks off a line: `*bold*`, `/italic/`, `_underlined_`, around
/// the whole line, and `<<` `>>` for «guillemets».
pub fn markup(line: &str) -> (String, Style) {
    let mut style = Style::default();
    let mut s = line;
    loop {
        // (the spaces before and after stay)
        let core = s.trim();
        let mut inner = None;
        for (mark, on) in [
            ('*', &mut style.bold),
            ('/', &mut style.italic),
            ('_', &mut style.underline),
        ] {
            if !*on && core.len() > 2 && core.starts_with(mark) && core.ends_with(mark) {
                *on = true;
                inner = Some(&core[1..core.len() - 1]);
                break;
            }
        }
        match inner {
            Some(i) => s = i,
            None => break,
        }
    }
    let text = s
        .replace("<<", "\u{ab}")
        .replace(">>", "\u{bb}")
        .replace('\t', " ");
    (text, style)
}

/// A line that divides the text: `--` or `-`, `-.` (dashed), `-..` (dotted).
fn separator(line: &str) -> Option<Dash> {
    Some(match line {
        "--" | "-" => Dash::Solid,
        "-." => Dash::Dashed,
        "-.." => Dash::Dotted,
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// The element keeps its size and the text its lines.
    Free,
    /// `style=wordwrap`
    Wrap,
    /// `style=autoresize`
    Resize,
}

/// What the text of an element says.
#[derive(Clone, Debug)]
pub struct Props {
    /// The lines to write.
    pub lines: Vec<String>,
    /// The other `key=value` lines the element knows.
    pub values: BTreeMap<&'static str, String>,
    pub fg: Option<Rgba>,
    /// With its transparency applied.
    pub bg: Option<Rgba>,
    pub dash: Option<Dash>,
    pub width: Option<f64>,
    /// `fontsize=`
    pub size: Option<f64>,
    pub halign: Option<Align>,
    /// Top, middle, bottom.
    pub valign: Option<Align>,
    pub fit: Fit,
    /// The drawing commands after `customelement=`.
    pub commands: Option<String>,
    /// The script after `_umletcode=`.
    pub script: Option<String>,
}

fn decimal(key: &str, v: &str, range: std::ops::RangeInclusive<f64>) -> Result<f64, String> {
    v.trim()
        .parse::<f64>()
        .ok()
        .filter(|n| range.contains(n))
        .ok_or_else(|| {
            format!(
                "{key}={v}\na number from {} to {}",
                range.start(),
                range.end()
            )
        })
}

fn align(key: &str, v: &str, names: [&str; 3]) -> Result<Align, String> {
    match names
        .iter()
        .position(|n| n.eq_ignore_ascii_case(v.trim()))
    {
        Some(0) => Ok(Align::Left),
        Some(1) => Ok(Align::Center),
        Some(2) => Ok(Align::Right),
        _ => Err(format!("{key}={v}\nValid are: {}", names.join(", "))),
    }
}

/// A colour of the text: `None` for no colour at all.
pub fn color_value(key: &str, v: &str, opacity: f64) -> Result<Rgba, String> {
    match v.trim().to_ascii_lowercase().as_str() {
        "none" | "transparent" => return Ok(CLEAR),
        _ => {}
    }
    let [r, g, b] = color(v).ok_or_else(|| {
        format!("{key}={v}\na colour such as red or #3c7a00")
    })?;
    Ok([r, g, b, (opacity * 255.0) as u8])
}

/// The marks of a line's kind: `-`, `.` or `..`.
pub fn dash_value(v: &str) -> Option<Dash> {
    Some(match v.trim() {
        "-" => Dash::Solid,
        "." => Dash::Dashed,
        ".." => Dash::Dotted,
        _ => return None,
    })
}

impl Props {
    /// Reads `text`; `keys` are the settings only this element has. The
    /// error is what to show in place of the element.
    pub fn parse(text: &str, keys: &[&'static str]) -> Result<Props, String> {
        let mut p = Props {
            lines: Vec::new(),
            values: BTreeMap::new(),
            fg: None,
            bg: None,
            dash: None,
            width: None,
            size: None,
            halign: None,
            valign: None,
            fit: Fit::Free,
            commands: None,
            script: None,
        };
        let relation = keys.contains(&"lt");
        let mut opacity = 0.5;
        let mut background = None;
        let mut rest = text;
        while !rest.is_empty() {
            let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
            let ended = rest.len() > line.len();
            rest = after;
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.starts_with("//") {
                continue;
            }
            if let Some((key, v)) = line.split_once('=') {
                if let Some(k) = keys.iter().find(|k| **k == key) {
                    p.values.insert(k, v.to_string());
                    continue;
                }
                let known = match key {
                    "fg" => {
                        p.fg = Some(color_value(key, v, 1.0)?);
                        true
                    }
                    "bg" => {
                        color_value(key, v, 1.0)?;
                        background = Some(v);
                        true
                    }
                    "transparency" => {
                        opacity = 1.0 - decimal(key, v, 0.0..=100.0)? / 100.0;
                        true
                    }
                    "lt" => {
                        p.dash =
                            Some(dash_value(v).ok_or(format!("lt={v}\nValid are: -, ., .."))?);
                        true
                    }
                    "lw" => {
                        p.width = Some(decimal(key, v, 0.0..=100.0)?);
                        true
                    }
                    "fontsize" => {
                        p.size = Some(decimal(key, v, 1.0..=500.0)?);
                        true
                    }
                    "halign" if !relation => {
                        p.halign = Some(align(key, v, ["left", "center", "right"])?);
                        true
                    }
                    "valign" if !relation => {
                        p.valign = Some(align(key, v, ["top", "center", "bottom"])?);
                        true
                    }
                    "style" | "elementstyle" if !relation => {
                        p.fit = match v.trim().to_ascii_lowercase().as_str() {
                            "wordwrap" => Fit::Wrap,
                            "autoresize" => Fit::Resize,
                            "noresize" | "resize" => Fit::Free,
                            _ => {
                                return Err(format!(
                                    "{key}={v}\nValid are: autoresize, wordwrap, noresize"
                                ))
                            }
                        };
                        true
                    }
                    "layer" => {
                        v.trim()
                            .parse::<i32>()
                            .map_err(|_| format!("layer={v}\na whole number"))?;
                        true
                    }
                    "group" => true,
                    "customelement" if !relation => {
                        p.commands = Some(std::mem::take(&mut rest).to_string());
                        true
                    }
                    "_umletcode" if !relation => {
                        p.script = Some(std::mem::take(&mut rest).to_string());
                        true
                    }
                    _ => false,
                };
                if known {
                    continue;
                }
            }
            p.lines.push(line.to_string());
            // a line break at the end starts one more line
            if ended && rest.is_empty() {
                p.lines.push(String::new());
            }
        }
        p.bg = match background {
            Some(v) => Some(color_value("bg", v, opacity)?),
            None => None,
        };
        Ok(p)
    }

    pub fn value(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(|v| v.trim())
    }

    /// The pen the element is drawn with.
    pub fn pen<'a>(&self, look: &Look<'a>) -> Pen<'a> {
        let mut pen = Pen::new(look);
        pen.fg = self.fg.unwrap_or(pen.fg);
        pen.bg = self.bg.unwrap_or(CLEAR);
        pen.dash = self.dash.unwrap_or_default();
        pen.width = self.width.unwrap_or(1.0);
        pen.size = self.size.unwrap_or(pen.size);
        pen
    }

    /// The lines before the first separator, and the ones after it.
    pub fn split_title(&self) -> (Vec<String>, Vec<String>) {
        match self.lines.iter().position(|l| separator(l).is_some()) {
            Some(i) => (self.lines[..i].to_vec(), self.lines[i + 1..].to_vec()),
            None => {
                let mut title = self.lines.clone();
                while title.last().is_some_and(|l| l.is_empty()) {
                    title.pop();
                }
                (title, Vec::new())
            }
        }
    }
}

/// Breaks `line` where it is wider than `room`.
pub fn wrap(line: &str, room: f64, width: &dyn Fn(&str) -> f64) -> Vec<String> {
    if width(line) <= room {
        return vec![line.to_string()];
    }
    // the marks around the line go around every part of it
    let core = line.trim();
    if let Some(mark) = core
        .chars()
        .next()
        .filter(|m| "*/_".contains(*m) && core.len() > 2 && core.ends_with(*m))
    {
        return wrap(&core[1..core.len() - 1], room, &|s| {
            width(&format!("{mark}{s}{mark}"))
        })
        .into_iter()
        .map(|l| format!("{mark}{l}{mark}"))
        .collect();
    }
    let mut out = Vec::new();
    let mut now = String::new();
    for word in line.split_inclusive(' ') {
        let longer = format!("{now}{word}");
        if width(longer.trim_end()) <= room {
            now = longer;
            continue;
        }
        if !now.trim().is_empty() {
            out.push(now.trim_end().to_string());
        }
        now = String::new();
        // a word too long for a line of its own
        for c in word.chars() {
            now.push(c);
            if width(now.trim_end()) > room && now.chars().count() > 1 {
                now.pop();
                out.push(std::mem::take(&mut now));
                now.push(c);
            }
        }
    }
    if !now.trim().is_empty() || out.is_empty() {
        out.push(now.trim_end().to_string());
    }
    out
}

/// Where the lines of an element go.
pub struct Flow<'a> {
    pub area: Rect,
    /// The left and right edges at a height: an ellipse is narrower at its
    /// top. Separators run between them.
    pub edges: &'a dyn Fn(f64) -> (f64, f64),
    pub halign: Align,
    /// How the text is aligned after the first separator.
    pub after: Align,
    pub valign: Align,
    pub wrap: bool,
    /// `{innerclass` ... `innerclass}` draw classes in the class.
    pub inner: bool,
}

/// The space between text and the border at its sides.
pub const MARGIN: f64 = 5.0;
/// Half the space around a separator.
const SEPARATOR: f64 = 2.5;
/// The space around the frame of an inner class.
const INNER: f64 = 4.0;

/// The size of `lines` written below each other.
pub fn size_of(pen: &Pen, lines: &[String], inner: bool) -> (f64, f64) {
    let (mut w, mut h, mut depth) = (0f64, 0.0, 0.0);
    for l in lines {
        if inner && l == "{innerclass" {
            depth += 1.0;
            h += INNER;
        } else if inner && l == "innerclass}" {
            depth -= 1.0;
            h += INNER;
        } else if separator(l).is_some() {
            h += 2.0 * SEPARATOR;
        } else {
            w = w.max(pen.text_width(l) + depth * 2.0 * MARGIN);
            h += pen.line_height();
        }
    }
    (w, h)
}

impl Flow<'_> {
    /// Writes `lines`. Returns where the text ends.
    pub fn write(&self, pen: &mut Pen, lines: &[String]) -> f64 {
        let lines: Vec<String> = if self.wrap {
            let room = self.area.w - 2.0 * MARGIN;
            lines
                .iter()
                .flat_map(|l| {
                    if separator(l).is_some() {
                        vec![l.clone()]
                    } else {
                        wrap(l, room, &|s| pen.text_width(s))
                    }
                })
                .collect()
        } else {
            lines.to_vec()
        };
        let (_, h) = size_of(pen, &lines, self.inner);
        let lh = pen.line_height();
        let mut y = match self.valign {
            Align::Left => self.area.y,
            Align::Center => self.area.y + (self.area.h - h) / 2.0,
            Align::Right => self.area.bottom() - h + BASELINE,
        };
        let mut halign = self.halign;
        // the classes around: where they start and the alignment outside
        let mut inner: Vec<(f64, Align, usize)> = Vec::new();
        for l in &lines {
            let inset = inner.len() as f64 * MARGIN;
            if self.inner && l == "{innerclass" {
                inner.push((y, halign, pen.shapes.len()));
                halign = self.halign;
                y += INNER;
            } else if self.inner && l == "innerclass}" {
                if let Some((top, outside, under)) = inner.pop() {
                    let r = Rect::new(
                        self.area.x + inset,
                        top,
                        self.area.w - 2.0 * inset,
                        y - top,
                    );
                    // under its text
                    let text = pen.shapes.split_off(under);
                    pen.rect(r);
                    pen.shapes.extend(text);
                    halign = outside;
                }
                y += INNER;
            } else if let Some(dash) = separator(l) {
                y += SEPARATOR;
                let (a, b) = (self.edges)(y);
                pen.dashed(dash, |p| p.line(pt(a + inset, y), pt(b - inset, y)));
                y += SEPARATOR;
                halign = self.after;
            } else {
                y += lh;
                let (a, b) = (self.edges)(y - lh / 2.0);
                let x = match halign {
                    Align::Left => a + inset + MARGIN,
                    Align::Center => (a + b) / 2.0,
                    Align::Right => b - inset - MARGIN,
                };
                pen.text(l, pt(x, y - BASELINE), halign);
            }
        }
        y
    }
}
