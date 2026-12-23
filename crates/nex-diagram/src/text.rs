//! Where the lines of a text go. The app measures with the fonts it draws
//! with, so that the screen, an exported picture and the file agree.

use crate::geom::{p, r, Align, Color, Face, Span, Text, P, R};

pub trait Measure {
    /// The width of a character of size 1.
    fn advance(&self, c: char, face: Face, bold: bool, italic: bool) -> f64;
    /// How far the font reaches above and below the baseline, at size 1.
    fn reach(&self, face: Face) -> (f64, f64);

    fn width(&self, text: &str, s: &Span) -> f64 {
        text.chars()
            .map(|c| self.advance(c, s.face, s.bold, s.italic))
            .sum::<f64>()
            * s.size
    }
}

/// Without fonts at hand: about the widths of Helvetica.
pub struct Rough;

impl Measure for Rough {
    fn advance(&self, c: char, face: Face, bold: bool, _: bool) -> f64 {
        let w = match (face, c) {
            (Face::Mono, _) => 0.6,
            (_, 'i' | 'j' | 'l' | '\'' | '|' | '!' | '.' | ',' | ':' | ';') => 0.25,
            (_, 'f' | 't' | 'r' | ' ' | '(' | ')' | 'I' | '-' | '/') => 0.31,
            (_, 'm' | 'M' | 'W' | 'w' | '@') => 0.85,
            (_, c) if c.is_uppercase() => 0.68,
            (_, c) if (c as u32) > 0x2e80 => 1.0,
            _ => 0.53,
        };
        if bold {
            w * 1.06
        } else {
            w
        }
    }

    fn reach(&self, _: Face) -> (f64, f64) {
        (0.92, 0.24)
    }
}

/// A piece of a line, in one style.
#[derive(Clone, Debug)]
pub struct Run {
    pub text: String,
    /// The left end of its baseline.
    pub at: P,
    pub width: f64,
    pub size: f64,
    pub face: Face,
    pub color: Color,
    pub background: Option<Color>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// The top and the height of its line.
    pub line: (f64, f64),
}

impl Run {
    /// The lines under and through it, with their width.
    pub fn marks(&self) -> impl Iterator<Item = (P, P, f64)> + '_ {
        let bare = self.text.trim_end().chars().count() as f64;
        let all = self.text.chars().count().max(1) as f64;
        let long = self.width * bare / all;
        [(self.underline, 0.12), (self.strike, -0.28)]
            .into_iter()
            .filter(|m| m.0)
            .map(move |m| {
                let a = self.at + p(0.0, m.1 * self.size);
                (a, a + p(long, 0.0), self.size * 0.06)
            })
    }
}

/// On a line of its own: a line across the text.
pub const RULE: char = '\u{2}';

#[derive(Clone, Debug, Default)]
pub struct Laid {
    pub runs: Vec<Run>,
    pub area: R,
    /// Lines across: where they begin and how long they are.
    pub rules: Vec<(P, f64)>,
}

struct Word<'a> {
    text: &'a str,
    width: f64,
    /// Only spaces: they stay on the line they follow.
    space: bool,
}

/// Breaks the text into lines and places them in its box, before turning.
pub fn layout(t: &Text, m: &dyn Measure) -> Laid {
    // the lines, each of (text, span, width)
    let mut lines: Vec<Vec<(String, usize, f64)>> = vec![Vec::new()];
    let mut width = 0.0;
    let limit = if t.wrap { t.area.w.max(1.0) } else { f64::MAX };
    for (i, span) in t.spans.iter().enumerate() {
        for (n, part) in span.text.split('\n').enumerate() {
            if n > 0 {
                lines.push(Vec::new());
                width = 0.0;
            }
            for w in words(part, span, m) {
                let bare = m.width(w.text.trim_end(), span);
                if t.wrap && width > 0.0 && width + bare > limit + 0.01 && !w.space {
                    lines.push(Vec::new());
                    width = 0.0;
                }
                if t.wrap && w.width > limit && bare > limit {
                    // a word longer than the line breaks where it must
                    for c in w.text.chars() {
                        let cw = m.advance(c, span.face, span.bold, span.italic) * span.size;
                        if !c.is_whitespace() && width > 0.0 && width + cw > limit + 0.01 {
                            lines.push(Vec::new());
                            width = 0.0;
                        }
                        push(&mut lines, c.encode_utf8(&mut [0; 4]), i, cw);
                        width += cw;
                    }
                    continue;
                }
                push(&mut lines, w.text, i, w.width);
                width += w.width;
            }
        }
    }
    let first = t.spans.first().cloned().unwrap_or_default();
    // sizes first, then places
    let mut sized: Vec<(f64, f64, f64)> = Vec::with_capacity(lines.len()); // width, height, baseline
    let mut last = first.size;
    for l in &mut lines {
        // spaces at the end of a line do not count
        if let Some((s, i, w)) = l.last_mut() {
            let cut = s.trim_end().len();
            if t.wrap && cut < s.len() {
                s.truncate(cut);
                *w = m.width(s, &t.spans[*i]);
            }
        }
        let size = l
            .iter()
            .map(|(_, i, _)| t.spans[*i].size)
            .fold(0.0, f64::max);
        let size = if size > 0.0 { size } else { last };
        last = size;
        let (up, down) = m.reach(l.first().map_or(first.face, |x| t.spans[x.1].face));
        let h = size * t.line_height;
        sized.push((
            l.iter().map(|x| x.2).sum(),
            h,
            (h - (up + down) * size) / 2.0 + up * size,
        ));
    }
    let high: f64 = sized.iter().map(|s| s.1).sum();
    let wide = sized.iter().map(|s| s.0).fold(0.0, f64::max);
    let mut y = match t.v {
        Align::Start => t.area.y,
        Align::Middle => t.area.y + (t.area.h - high) / 2.0,
        Align::End => t.area.bottom() - high,
    };
    let place = |w: f64, h: Align| match h {
        Align::Start => t.area.x,
        Align::Middle => t.area.x + (t.area.w - w) / 2.0,
        Align::End => t.area.right() - w,
    };
    let mut area = r(place(wide, t.h), y, wide, high);
    let mut runs = Vec::new();
    let mut rules = Vec::new();
    for (l, (w, h, base)) in lines.into_iter().zip(sized) {
        let own = l.first().and_then(|x| t.spans[x.1].align).unwrap_or(t.h);
        if l.iter().any(|x| x.0.contains(RULE)) {
            rules.push((p(t.area.x, y + h / 2.0), t.area.w));
            y += h;
            continue;
        }
        let mut x = place(w, own);
        if own != t.h && w > 0.0 {
            area = area.union(&r(x, y, w, h));
        }
        for (text, i, w) in l {
            let s = &t.spans[i];
            if !text.is_empty() {
                runs.push(Run {
                    text,
                    at: p(x, y + base),
                    width: w,
                    size: s.size,
                    face: s.face,
                    color: s.color.unwrap_or(t.color),
                    background: s.background,
                    bold: s.bold,
                    italic: s.italic,
                    underline: s.underline,
                    strike: s.strike,
                    line: (y, h),
                });
            }
            x += w;
        }
        y += h;
    }
    Laid { runs, area, rules }
}

fn push(lines: &mut [Vec<(String, usize, f64)>], text: &str, span: usize, width: f64) {
    let Some(line) = lines.last_mut() else { return };
    match line.last_mut() {
        Some((s, i, w)) if *i == span => {
            s.push_str(text);
            *w += width;
        }
        _ => line.push((text.into(), span, width)),
    }
}

/// Splits after spaces and hyphens, and around wide characters.
fn words<'a>(line: &'a str, s: &Span, m: &dyn Measure) -> Vec<Word<'a>> {
    let mut out = Vec::new();
    let mut from = 0;
    let mut chars = line.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let end = i + c.len_utf8();
        let next = chars.peek().map(|n| n.1);
        let cut = match next {
            None => true,
            Some(n) => {
                (c.is_whitespace() && !n.is_whitespace())
                    || (c == '-' && !n.is_whitespace())
                    || (c as u32) >= 0x2e80
                    || (n as u32) >= 0x2e80
            }
        };
        if cut {
            let text = &line[from..end];
            out.push(Word {
                text,
                width: m.width(text, s),
                space: text.trim().is_empty(),
            });
            from = end;
        }
    }
    out
}

/// The size of plain text in one style, wrapped at `wrap`.
pub fn measure(s: &Span, line_height: f64, wrap: Option<f64>, m: &dyn Measure) -> (f64, f64) {
    let laid = layout(
        &Text {
            spans: vec![s.clone()],
            color: Color::BLACK,
            area: r(0.0, 0.0, wrap.unwrap_or(0.0), 0.0),
            h: Align::Start,
            v: Align::Start,
            wrap: wrap.is_some(),
            clip: false,
            line_height,
            angle: 0.0,
            pivot: P::default(),
            background: None,
        },
        m,
    );
    (laid.area.w, laid.area.h)
}

/// Plain text with line breaks where it wraps, as Excalidraw stores it.
pub fn wrapped(s: &Span, wrap: f64, m: &dyn Measure) -> String {
    let laid = layout(
        &Text {
            spans: vec![s.clone()],
            color: Color::BLACK,
            area: r(0.0, 0.0, wrap, 0.0),
            h: Align::Start,
            v: Align::Start,
            wrap: true,
            clip: false,
            line_height: 1.0,
            angle: 0.0,
            pivot: P::default(),
            background: None,
        },
        m,
    );
    let n = (laid.area.h / s.size.max(0.01)).round() as usize;
    let mut lines = vec![String::new(); n.max(1)];
    for run in laid.runs {
        let i = (run.line.0 / s.size.max(0.01)).round() as usize;
        if let Some(l) = lines.get_mut(i) {
            l.push_str(&run.text);
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(s: &str) -> Span {
        Span {
            text: s.into(),
            size: 10.0,
            face: Face::Mono,
            ..Default::default()
        }
    }

    #[test]
    fn wraps_at_words() {
        // every character is 6 wide
        assert_eq!(
            wrapped(&span("one two three"), 45.0, &Rough),
            "one two\nthree"
        );
        assert_eq!(
            wrapped(&span("abcdefghij kl"), 30.0, &Rough),
            "abcde\nfghij\nkl"
        );
        assert_eq!(wrapped(&span("a\n\nb"), 45.0, &Rough), "a\n\nb");
        assert_eq!(measure(&span("ab\nc"), 1.2, None, &Rough), (12.0, 24.0));
    }
}
