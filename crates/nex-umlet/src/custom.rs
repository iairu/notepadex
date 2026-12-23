//! Drawings in the text of an element (`customelement=`, `_umletcode=`),
//! and elements that are all code (`<custom_code>`).

use crate::draw::*;
use crate::elements::Drawn;
use crate::script::{run, Host, Value};
use crate::text::{color_value, wrap, Props};

/// The settings a command draws with.
#[derive(Clone, Copy)]
struct Now {
    fg: Rgba,
    /// Without its opacity; `None` for no background.
    bg: Option<[u8; 3]>,
    opacity: f64,
    dash: Dash,
    width: f64,
}

struct Canvas<'p, 'a> {
    pen: &'p mut Pen<'a>,
    now: Now,
    first: Now,
    w: f64,
    h: f64,
    /// Of an element that is all code.
    lines: Option<Vec<String>>,
    wrap: bool,
    /// The size it gets for its text.
    size: Option<(f64, f64)>,
}

fn dash(v: &str) -> Result<Dash, String> {
    Ok(match v.trim() {
        "-" | "=" => Dash::Solid,
        "." | ":" | "=." => Dash::Dashed,
        ".." | "::" | "=.." => Dash::Dotted,
        _ => return Err(format!("lt={v}\nValid are: -, ., ..")),
    })
}

impl Canvas<'_, '_> {
    fn setting(&mut self, key: &str, v: &Value) -> Result<bool, String> {
        let t = v.text();
        let number = || v.num().ok_or_else(|| format!("{key}={t}\na number"));
        match key {
            "fg" => {
                self.now.fg = if t == "fg" {
                    self.first.fg
                } else {
                    color_value(key, &t, 1.0)?
                }
            }
            "bg" => {
                self.now.bg = if t == "bg" {
                    self.first.bg
                } else {
                    let c = color_value(key, &t, 1.0)?;
                    (c[3] > 0).then_some([c[0], c[1], c[2]])
                }
            }
            "lt" => self.now.dash = dash(&t)?,
            "lw" => self.now.width = number()?.clamp(0.0, 1000.0),
            "transparency" => self.now.opacity = 1.0 - number()?.clamp(0.0, 100.0) / 100.0,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn command(&mut self, name: &str, args: &[Value]) -> Result<Value, String> {
        let keep = self.now;
        let mut args = args;
        if let Some((Value::Object(o), rest)) = args.split_last() {
            for (k, v) in o {
                if !self.setting(k, v)? {
                    return Err(format!("{k}\nValid are: fg, bg, lt, lw, transparency"));
                }
            }
            args = rest;
        }
        let r = self.drawn(name, args);
        self.now = keep;
        r
    }

    fn drawn(&mut self, name: &str, args: &[Value]) -> Result<Value, String> {
        let wrong = |what: &str| format!("{name}()\nIt needs ({what}).");
        let n = |count: usize, what: &str| -> Result<Vec<f64>, String> {
            let v: Option<Vec<f64>> = args.iter().take(count).map(Value::num).collect();
            v.filter(|v| v.len() == count && v.iter().all(|v| v.is_finite()))
                .ok_or_else(|| wrong(what))
        };
        let pen = &mut *self.pen;
        pen.fg = self.now.fg;
        pen.width = self.now.width;
        pen.dash = self.now.dash;
        pen.bg = match self.now.bg {
            Some([r, g, b]) => [r, g, b, (self.now.opacity * 255.0) as u8],
            None => CLEAR,
        };
        match name {
            "drawLine" => {
                let v = n(4, "x1, y1, x2, y2")?;
                pen.line(pt(v[0], v[1]), pt(v[2], v[3]));
            }
            "drawRectangle" => {
                let v = n(4, "x, y, width, height")?;
                pen.rect(Rect::new(v[0], v[1], v[2], v[3]));
            }
            "drawRectangleRound" => {
                let v = n(5, "x, y, width, height, radius")?;
                // (older code gives two radii, of the whole corner)
                let r = if args.len() > 5 { v[4] / 2.0 } else { v[4] };
                pen.area(round_rect(Rect::new(v[0], v[1], v[2], v[3]), r));
            }
            "drawCircle" => {
                let v = n(3, "x, y, radius")?;
                pen.circle(pt(v[0], v[1]), v[2]);
            }
            "drawEllipse" => {
                let v = n(4, "x, y, width, height")?;
                pen.ellipse(Rect::new(v[0], v[1], v[2], v[3]));
            }
            "drawArc" => {
                let v = n(6, "x, y, width, height, start, extent, open")?;
                let open = args.get(6).is_some_and(Value::truth);
                let r = Rect::new(v[0], v[1], v[2], v[3]);
                let mut s = arc(r, v[4], v[5]);
                if !open {
                    if v[5].abs() < 360.0 {
                        s.push(Seg::Line(r.center()));
                    }
                    s.push(Seg::Close);
                }
                pen.area(s);
            }
            "drawText" => {
                let v = args
                    .get(1)
                    .and_then(Value::num)
                    .zip(args.get(2).and_then(Value::num));
                let (x, y) = v.ok_or_else(|| wrong("text, x, y, left | center | right"))?;
                let align = match args.get(3).map(|v| v.text().to_lowercase()).as_deref() {
                    Some("center") => Align::Center,
                    Some("right") => Align::Right,
                    _ => Align::Left,
                };
                let text = args[0].text();
                let lh = pen.line_height();
                for (i, l) in text.lines().enumerate() {
                    pen.text(l, pt(x, y + lh * i as f64), align);
                }
            }
            _ => return self.for_code(name, args),
        }
        Ok(Value::Null)
    }

    /// The commands of the elements that are all code.
    fn for_code(&mut self, name: &str, args: &[Value]) -> Result<Value, String> {
        let none = || Err(format!("{name}()\nThere is no such command."));
        let Some(lines) = &self.lines else {
            return none();
        };
        let num = |i: usize| args.get(i).and_then(Value::num).unwrap_or(0.0);
        let grid = |v: f64| (v / 10.0).round() * 10.0;
        let lh = self.pen.line_height();
        Ok(Value::Num(match name {
            "textHeight" => lh.round(),
            "textWidth" => self
                .pen
                .text_width(&args.first().map(Value::text).unwrap_or_default()),
            "onGrid" => grid(num(0)),
            "print" | "printLeft" | "printCenter" | "printRight" | "printFixedSize" => {
                let text = args.first().map(Value::text).unwrap_or_default();
                let (x, y) = if name == "print" {
                    (num(1), num(2))
                } else {
                    (0.0, num(1))
                };
                let (x, align) = match name {
                    "printCenter" => (self.w / 2.0, Align::Center),
                    "printRight" => (self.w - 5.0, Align::Right),
                    "print" => (x, Align::Left),
                    _ => (5.0, Align::Left),
                };
                let lines = if self.wrap {
                    wrap(&text, self.w - 10.0, &|s| self.pen.text_width(s))
                } else {
                    vec![text]
                };
                for (i, l) in lines.iter().enumerate() {
                    self.pen.text(l, pt(x, y + lh * i as f64), align);
                }
                lh * lines.len() as f64
            }
            "drawLineHorizontal" => {
                let y = num(0);
                self.pen.line(pt(0.0, y), pt(self.w, y));
                0.0
            }
            "drawLineVertical" => {
                let x = num(0);
                self.pen.line(pt(x, 0.0), pt(x, self.h));
                0.0
            }
            "setWordWrap" => {
                self.wrap = args.first().is_some_and(Value::truth);
                0.0
            }
            "setAutoresize" => {
                // the least width and height, and the space at the sides
                let w = lines
                    .iter()
                    .map(|l| self.pen.text_width(l))
                    .fold(0.0, f64::max)
                    + 2.0 * num(2);
                let h = lh * lines.len() as f64 + 10.0;
                let up = |v: f64| (v / 10.0).ceil() * 10.0;
                (self.w, self.h) = (up(w.max(num(0))), up(h.max(num(1))));
                self.size = Some((self.w, self.h));
                0.0
            }
            "allowResize" | "setLayer" => 0.0,
            "isManualResized" => return Ok(Value::Bool(false)),
            _ => return none(),
        }))
    }
}

impl Host for Canvas<'_, '_> {
    fn get(&self, name: &str) -> Option<Value> {
        Some(match name {
            "width" => Value::Num(self.w),
            "height" => Value::Num(self.h),
            "textlines" => Value::List(
                self.lines
                    .as_ref()?
                    .iter()
                    .map(|l| Value::Str(l.clone()))
                    .collect(),
            ),
            "left" | "center" | "right" => Value::Str(name.into()),
            "fg" | "bg" => Value::Str(name.into()),
            "lw" => Value::Num(self.now.width),
            "transparency" => Value::Num((1.0 - self.now.opacity) * 100.0),
            _ => {
                color(name)?;
                Value::Str(name.into())
            }
        })
    }

    fn set(&mut self, name: &str, v: &Value) -> Result<bool, String> {
        match name {
            "width" => self.w = v.num().unwrap_or(self.w),
            "height" => self.h = v.num().unwrap_or(self.h),
            _ => return self.setting(name, v),
        }
        Ok(true)
    }

    fn call(&mut self, name: &str, args: &[Value]) -> Option<Result<Value, String>> {
        Some(self.command(name, args))
    }
}

fn canvas<'p, 'a>(pen: &'p mut Pen<'a>, p: &Props, w: f64, h: f64) -> Canvas<'p, 'a> {
    let now = Now {
        fg: pen.fg,
        bg: p.bg.filter(|c| c[3] > 0).map(|c| [c[0], c[1], c[2]]),
        opacity: p.bg.map_or(0.5, |c| f64::from(c[3]) / 255.0),
        dash: pen.dash,
        width: pen.width,
    };
    Canvas {
        pen,
        now,
        first: now,
        w,
        h,
        lines: None,
        wrap: false,
        size: None,
    }
}

/// The byte where the call at the start of `s` ends, and what is not a
/// comment.
fn call_end(s: &str) -> (Option<usize>, &str) {
    let (mut depth, mut quote, mut end) = (0, false, None);
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        match c {
            '\\' if quote => {
                it.next();
            }
            '"' => quote = !quote,
            _ if quote => {}
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 && end.is_none() {
                    end = Some(i + 1);
                }
            }
            '/' if matches!(it.peek(), Some((_, '/'))) => return (end, &s[..i]),
            _ => {}
        }
    }
    (end, s)
}

/// `drawLine(0, 0, width, height) fg=red`, one on each line.
pub fn commands(
    source: &str,
    p: &Props,
    w: f64,
    h: f64,
    look: &Look,
) -> Result<Vec<Shape>, String> {
    let mut pen = p.pen(look);
    let mut c = canvas(&mut pen, p, w, h);
    for line in source.lines() {
        let (end, line) = call_end(line);
        if line.trim().is_empty() {
            continue;
        }
        let end = end.ok_or_else(|| {
            format!(
                "{}\nA command is, for example, drawLine(0,0,10,10)",
                line.trim()
            )
        })?;
        c.now = c.first;
        for s in line[end..].split_whitespace() {
            let s = s.trim_end_matches(';');
            if s.is_empty() {
                continue;
            }
            let known = match s.split_once('=') {
                Some((k, v)) => c.setting(k, &Value::Str(v.into()))?,
                None => false,
            };
            if !known {
                return Err(format!("{s}\nValid are: fg=, bg=, lt=, lw=, transparency="));
            }
        }
        run(&line[..end], &mut c)?;
    }
    Ok(pen.shapes)
}

/// The code after `_umletcode=`.
pub fn script(source: &str, p: &Props, w: f64, h: f64, look: &Look) -> Result<Vec<Shape>, String> {
    let mut pen = p.pen(look);
    let mut c = canvas(&mut pen, p, w, h);
    run(source, &mut c)?;
    Ok(pen.shapes)
}

/// An element that is all code: `code` draws it and writes its text.
pub fn java(code: &str, text: &str, w: f64, h: f64, look: &Look) -> Result<Drawn, String> {
    let p = Props::parse(text, &[])?;
    let mut pen = p.pen(look);
    let mut c = canvas(&mut pen, &p, w, h);
    c.lines = Some(p.lines.clone());
    run(code, &mut c)?;
    let size = c.size;
    Ok(Drawn {
        shapes: pen.shapes,
        size,
        clip: true,
        error: None,
    })
}
