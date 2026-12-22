//! Replaces what a pattern found: the replacement with what the
//! metavariables stand for put in, indented as the place it goes to.

use super::{pieces, Arity, Match, Pattern, Piece};
use std::ops::Range;

/// A replacement: code with the metavariables of the pattern in it.
#[derive(Debug, Clone)]
pub struct Template {
    pieces: Vec<Piece>,
}

impl Template {
    /// Fails when `text` uses a metavariable the pattern does not have.
    pub fn new(text: &str, pattern: &Pattern) -> Result<Template, String> {
        let pieces = pieces(&text.replace("\r\n", "\n"));
        for p in &pieces {
            if let Piece::Var(arity, name) = p {
                if !pattern.vars().iter().any(|(n, _)| n == name) {
                    let dollars = match arity {
                        Arity::One => "$",
                        Arity::Any => "$$",
                        Arity::Many => "$$$",
                    };
                    return Err(format!("{dollars}{name} is not in the pattern"));
                }
            }
        }
        Ok(Template { pieces })
    }
}

/// One change of a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// The match it replaces (an index in the matches given).
    pub index: usize,
    /// Bytes of the text.
    pub range: Range<usize>,
    pub text: String,
    /// The matches replaced in it: itself and those inside what it keeps.
    pub count: usize,
}

/// A line of a replacement; `fixed`: it begins inside a string, so its
/// indentation stays.
#[derive(Debug, Clone, Default)]
struct Line {
    text: String,
    fixed: bool,
}

/// The changes that replace `matches` (in document order, as
/// [`Pattern::find`] gives them) in `text`. A match inside another is
/// replaced within the code that the outer one keeps. Without overlaps, in
/// order. New lines end with `eol`.
pub fn edits(text: &str, matches: &[Match], template: &Template, eol: &str) -> Vec<Edit> {
    let all: Vec<(usize, &Match)> = matches.iter().enumerate().collect();
    let r = Rewriter { text, template };
    let mut out = Vec::new();
    let mut end = 0;
    for (i, &(index, m)) in all.iter().enumerate() {
        if m.range.start < end {
            continue;
        }
        end = m.range.end;
        let mut count = 0;
        let lines = r.replaced(m, &all[i + 1..], &mut count);
        let new = lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join(eol);
        let mut range = m.range.clone();
        if new.is_empty() {
            range = whole_lines(text, range);
        }
        out.push(Edit {
            index,
            range,
            text: new,
            count,
        });
    }
    out
}

/// Code that is taken out takes its line with it when nothing else is on
/// it.
fn whole_lines(text: &str, range: Range<usize>) -> Range<usize> {
    let start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let end = text[range.end..]
        .find('\n')
        .map_or(text.len(), |i| range.end + i + 1);
    let alone =
        text[start..range.start].trim().is_empty() && text[range.end..end].trim().is_empty();
    if alone {
        start..end
    } else {
        range
    }
}

/// The white space at the start of the line that `at` is on.
fn indent_at(text: &str, at: usize) -> &str {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    indent_of(&text[start..at])
}

fn indent_of(line: &str) -> &str {
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

fn append(out: &mut Vec<Line>, mut lines: Vec<Line>) {
    if lines.is_empty() {
        return;
    }
    let rest = lines.split_off(1);
    match out.last_mut() {
        Some(last) => last.text.push_str(&lines[0].text),
        None => out.append(&mut lines),
    }
    out.extend(rest);
}

struct Rewriter<'a> {
    text: &'a str,
    template: &'a Template,
}

impl Rewriter<'_> {
    /// The replacement of `m`; `inner` are the matches after it.
    fn replaced(&self, m: &Match, inner: &[(usize, &Match)], count: &mut usize) -> Vec<Line> {
        *count += 1;
        let base = indent_at(self.text, m.range.start);
        let mut out = vec![Line::default()];
        // the indentation of the replacement's own line
        let mut own = String::new();
        let mut skip_comma = false;
        for (i, piece) in self.template.pieces.iter().enumerate() {
            match piece {
                Piece::Text(t) => {
                    let mut t = t.as_str();
                    if std::mem::take(&mut skip_comma) {
                        if let Some(after) = t.trim_start().strip_prefix(',') {
                            t = after.trim_start_matches([' ', '\t']);
                        }
                    }
                    for (k, line) in t.split('\n').enumerate() {
                        if k == 0 {
                            out.last_mut().expect("a line").text.push_str(line);
                            if i == 0 {
                                own = indent_of(line).to_string();
                            }
                        } else {
                            own = indent_of(line).to_string();
                            let last = k == t.split('\n').count() - 1;
                            let blank = line.trim().is_empty() && !last;
                            out.push(Line {
                                text: if blank {
                                    String::new()
                                } else {
                                    format!("{base}{line}")
                                },
                                fixed: false,
                            });
                        }
                    }
                }
                Piece::Var(_, name) => {
                    let capture = m.captures.iter().find(|c| c.name == *name);
                    let Some((c, range)) = capture.and_then(|c| Some((c, c.range.clone()?))) else {
                        // nothing: the comma that was for it goes too
                        let last = &mut out.last_mut().expect("a line").text;
                        match last.trim_end().strip_suffix(',') {
                            Some(before) => *last = before.to_string(),
                            None => skip_comma = true,
                        }
                        continue;
                    };
                    let from = indent_at(self.text, range.start);
                    let to = format!("{base}{own}");
                    let inside: Vec<(usize, &Match)> = inner
                        .iter()
                        .filter(|(_, x)| {
                            x.range.start >= range.start
                                && x.range.end <= range.end
                                && x.range != m.range
                        })
                        .copied()
                        .collect();
                    let mut lines = self.kept(range, &c.in_string, &inside, count);
                    for l in lines.iter_mut().skip(1).filter(|l| !l.fixed) {
                        if let Some(rest) = l.text.strip_prefix(from).filter(|r| !r.is_empty()) {
                            l.text = format!("{to}{rest}");
                        }
                    }
                    append(&mut out, lines);
                }
            }
        }
        out
    }

    /// The code of `range` as it is, but for the matches in it.
    fn kept(
        &self,
        range: Range<usize>,
        in_string: &[usize],
        matches: &[(usize, &Match)],
        count: &mut usize,
    ) -> Vec<Line> {
        let mut out = vec![Line::default()];
        let mut at = range.start;
        let plain = |a: usize, b: usize| {
            let mut start = a;
            self.text[a..b]
                .split('\n')
                .map(|l| {
                    let line = Line {
                        text: l.strip_suffix('\r').unwrap_or(l).to_string(),
                        fixed: start != a && in_string.contains(&start),
                    };
                    start += l.len() + 1;
                    line
                })
                .collect::<Vec<_>>()
        };
        for (i, (_, m)) in matches.iter().enumerate() {
            if m.range.start < at {
                continue;
            }
            append(&mut out, plain(at, m.range.start));
            append(&mut out, self.replaced(m, &matches[i + 1..], count));
            at = m.range.end;
        }
        append(&mut out, plain(at, range.end));
        out
    }
}
