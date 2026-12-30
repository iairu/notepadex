//! The parsers of the Function List, as Notepad++ has them
//! (`WinControls/FunctionList/functionParser.cpp`): the rules of
//! `functionList/*.xml`, picked for a language by `overrideMap.xml` or by
//! the language's name (`cpp.xml`), and run the way Notepad++ runs them.
//!
//! A rule file has one `<parser>`, with
//!
//! * a `commentExpr`: the comments, where nothing is found;
//! * a `<function mainExpr>`: each function, its name found inside the
//!   match by the `<functionName><nameExpr>` expressions (each one inside
//!   what the one before it matched) and, optionally, its class by the
//!   `<className><nameExpr>` ones;
//! * a `<classRange mainExpr openSymbole closeSymbole>`: each class, its
//!   body the balanced `openSymbole`...`closeSymbole` that follows, its name
//!   by `<className><nameExpr>`, and its methods by its own
//!   `<function mainExpr>` and `<functionName><funcNameExpr>`.
//!
//! With both, the classes come first and the functions are looked for
//! outside them. The expressions are Boost's (Scintilla's search, with
//! `SCFIND_REGEXP | SCFIND_POSIX | SCFIND_REGEXP_DOTMATCHESNL`): case
//! insensitive, `.` matching line breaks, `^` and `$` at every line, and
//! empty matches skipped. [`boost_to_fancy`] turns them into fancy_regex's
//! syntax.
//!
//! Notepad++ reads the rules from the `functionList` folder of the user's
//! settings, then from its own; NotepadEX from the `functionList` folder of
//! its settings, then from the copies it is built with
//! (`resources/npp/functionList`).

use fancy_regex::Regex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// One entry the parser found: a function, under its class when it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The function's name (Notepad++'s `_data`).
    pub name: String,
    /// Its class (`_data2`), empty for a function outside classes.
    pub class: String,
    /// Where the name is (bytes), `None` when no name was found.
    pub pos: Option<usize>,
    /// Where the class name is, when it was found in the function's text.
    pub class_pos: Option<usize>,
}

// ---- the expressions ----------------------------------------------------------

/// How deep `(?R)`, `(?1)` and `(?&name)` are followed: fancy_regex has no
/// recursion, so the group is written out again, this many times.
const MAX_RECURSION: u32 = 4;
/// Past this size, recursion is written out less deep.
const MAX_PATTERN: usize = 1 << 16;
/// What never matches, and is not zero-width (fancy_regex repeats no
/// group that only looks around).
const NEVER: &str = r"[^\s\S]";

/// A group of the expression: where its body is, and the free-spacing
/// mode at its start.
#[derive(Debug, Clone)]
struct GroupSpan {
    num: usize,
    name: Option<String>,
    body: (usize, usize),
    x: bool,
}

struct Translator {
    p: Vec<char>,
    groups: Vec<GroupSpan>,
    recording: bool,
    next_group: usize,
    max_depth: u32,
}

#[derive(Clone, Copy)]
struct Ctx {
    /// Inside a group written out for a recursion: its groups capture
    /// nothing.
    decapture: bool,
    depth: u32,
}

/// A Boost expression in fancy_regex's syntax: `\h` (horizontal space,
/// not a hexadecimal digit), `\R`, `\<` and `\>`; `[` and `&&` literal in
/// sets; `(?(?=...)yes|no)` conditions; `(?(DEFINE)...)`; `(?R)`, `(?1)`
/// and `(?&name)` written out a few levels deep; and the comments of
/// free-spacing mode taken out (so that what they say is not read as the
/// expression).
pub fn boost_to_fancy(pattern: &str) -> String {
    // as deep as the expression stays small: groups that call each other
    // grow it fast
    let mut out = String::new();
    for depth in (1..=MAX_RECURSION).rev() {
        out = translate(pattern, depth);
        if out.len() <= MAX_PATTERN {
            break;
        }
    }
    out
}

fn translate(pattern: &str, max_depth: u32) -> String {
    let mut t = Translator {
        p: pattern.chars().collect(),
        groups: Vec::new(),
        recording: true,
        next_group: 0,
        max_depth,
    };
    let ctx = Ctx {
        decapture: false,
        depth: 0,
    };
    let end = t.p.len();
    // first the groups, which `(?&name)` may use before they come
    let mut scratch = String::new();
    t.seq(0, end, &mut false, ctx, &mut scratch);
    t.recording = false;
    t.next_group = 0;
    let mut out = String::with_capacity(pattern.len());
    t.seq(0, end, &mut false, ctx, &mut out);
    out
}

impl Translator {
    fn at(&self, i: usize) -> Option<char> {
        self.p.get(i).copied()
    }

    fn starts(&self, i: usize, s: &str) -> bool {
        s.chars()
            .enumerate()
            .all(|(k, c)| self.at(i + k) == Some(c))
    }

    /// The index after the token at `i`: an escape, a set, a comment of
    /// free-spacing mode, or one character.
    fn skip(&self, i: usize, x: bool) -> usize {
        match self.p[i] {
            '\\' => (i + 2).min(self.p.len()),
            '[' => self.set_end(i),
            '#' if x => {
                let mut j = i;
                while j < self.p.len() && self.p[j] != '\n' {
                    j += 1;
                }
                j
            }
            _ => i + 1,
        }
    }

    /// The index after the set that starts at `i`.
    fn set_end(&self, i: usize) -> usize {
        let mut j = i + 1;
        if self.at(j) == Some('^') {
            j += 1;
        }
        if self.at(j) == Some(']') {
            j += 1;
        }
        while j < self.p.len() {
            match self.p[j] {
                ']' => return j + 1,
                '\\' => j += 2,
                '[' if matches!(self.at(j + 1), Some(':' | '=' | '.')) => {
                    let kind = self.p[j + 1];
                    let mut k = j + 2;
                    while k + 1 < self.p.len() && !(self.p[k] == kind && self.p[k + 1] == ']') {
                        k += 1;
                    }
                    j = k + 2;
                }
                _ => j += 1,
            }
        }
        self.p.len()
    }

    /// The flags of `(?flags)` or `(?flags:` at `i` (the `(`): the new
    /// free-spacing mode, the index of the `)` or `:` and which it is.
    fn flags(&self, i: usize, x: bool) -> Option<(bool, usize, char)> {
        if !self.starts(i, "(?") {
            return None;
        }
        let mut j = i + 2;
        let mut on = true;
        let mut nx = x;
        while let Some(c) = self.at(j) {
            match c {
                '-' => on = false,
                'x' => nx = on,
                'i' | 'm' | 's' | 'n' => {}
                ')' | ':' if j > i + 2 => return Some((nx, j, c)),
                _ => return None,
            }
            j += 1;
        }
        None
    }

    /// The index of the `)` that closes the group opened at `i`.
    fn close_of(&self, i: usize, x: bool) -> usize {
        let mut stack = vec![x];
        let mut j = i + 1;
        while j < self.p.len() {
            let cx = *stack.last().unwrap();
            match self.p[j] {
                '(' if self.starts(j, "(?#") => {
                    while j < self.p.len() && self.p[j] != ')' {
                        j += 1;
                    }
                    j += 1;
                }
                '(' => {
                    if let Some((nx, k, ')')) = self.flags(j, cx) {
                        *stack.last_mut().unwrap() = nx;
                        j = k + 1;
                    } else {
                        let nx = self.flags(j, cx).map_or(cx, |f| f.0);
                        stack.push(nx);
                        j += 1;
                    }
                }
                ')' => {
                    stack.pop();
                    if stack.is_empty() {
                        return j;
                    }
                    j += 1;
                }
                _ => j = self.skip(j, cx),
            }
        }
        self.p.len()
    }

    /// The alternatives of `[from, to)`, split at its own `|`.
    fn alternatives(&self, from: usize, to: usize, x: bool) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut start = from;
        let mut j = from;
        let mut x = x;
        while j < to {
            match self.p[j] {
                '(' => {
                    if let Some((nx, k, ')')) = self.flags(j, x) {
                        x = nx;
                        j = k + 1;
                    } else {
                        j = self.close_of(j, x) + 1;
                    }
                }
                '|' => {
                    out.push((start, j));
                    start = j + 1;
                    j += 1;
                }
                _ => j = self.skip(j, x),
            }
        }
        out.push((start, to.max(start)));
        out
    }

    fn seq(&mut self, from: usize, to: usize, x: &mut bool, ctx: Ctx, out: &mut String) {
        let mut i = from;
        while i < to {
            let c = self.p[i];
            match c {
                '\\' => i = self.escape(i, false, out),
                '[' => i = self.set(i, out),
                '#' if *x => i = self.skip(i, true),
                '(' => {
                    let close = self.close_of(i, *x).min(to);
                    i = self.group(i, close, x, ctx, out);
                }
                _ => {
                    out.push(c);
                    i += 1;
                }
            }
        }
    }

    fn escape(&mut self, i: usize, in_set: bool, out: &mut String) -> usize {
        let Some(c) = self.at(i + 1) else {
            out.push_str(r"\\");
            return i + 1;
        };
        match c {
            'h' if in_set => out.push_str(r"\t\p{Zs}"),
            'h' => out.push_str(r"[\t\p{Zs}]"),
            'H' if in_set => out.push_str(r"\S"),
            'H' => out.push_str(r"[^\t\p{Zs}]"),
            'R' if !in_set => out.push_str(r"(?:\r\n|[\n\x0B\f\r\x{85}\x{2028}\x{2029}])"),
            '<' if !in_set => out.push_str(r"\b(?=\w)"),
            '>' if !in_set => out.push_str(r"\b(?<=\w)"),
            'e' => out.push_str(r"\x1B"),
            'a' => out.push_str(r"\x07"),
            'Q' => {
                let mut j = i + 2;
                let mut lit = String::new();
                while j < self.p.len() && !self.starts(j, r"\E") {
                    lit.push(self.p[j]);
                    j += 1;
                }
                out.push_str(&fancy_regex::escape(&lit));
                return (j + 2).min(self.p.len());
            }
            'k' if !in_set && matches!(self.at(i + 2), Some('\'' | '{' | '<')) => {
                let close = match self.p[i + 2] {
                    '\'' => '\'',
                    '{' => '}',
                    _ => '>',
                };
                let mut j = i + 3;
                let mut name = String::new();
                while j < self.p.len() && self.p[j] != close {
                    name.push(self.p[j]);
                    j += 1;
                }
                out.push_str(&format!(r"\k<{name}>"));
                return (j + 1).min(self.p.len());
            }
            _ => {
                out.push('\\');
                out.push(c);
            }
        }
        i + 2
    }

    fn set(&mut self, i: usize, out: &mut String) -> usize {
        let end = self.set_end(i);
        out.push('[');
        let mut j = i + 1;
        if self.at(j) == Some('^') {
            out.push('^');
            j += 1;
        }
        if self.at(j) == Some(']') {
            out.push_str(r"\]");
            j += 1;
        }
        while j < end {
            let c = self.p[j];
            match c {
                ']' if j + 1 == end => {
                    out.push(']');
                    j += 1;
                }
                '\\' => j = self.escape(j, true, out),
                '[' if matches!(self.at(j + 1), Some(':')) => {
                    // a POSIX class, as it is
                    let mut k = j;
                    while k < end && !(self.p[k] == ':' && self.at(k + 1) == Some(']') && k > j + 1)
                    {
                        out.push(self.p[k]);
                        k += 1;
                    }
                    out.push_str(":]");
                    j = k + 2;
                }
                '[' if matches!(self.at(j + 1), Some('=' | '.')) => {
                    // [=a=] and [.a.]: the character
                    let kind = self.p[j + 1];
                    let mut k = j + 2;
                    while k + 1 < end && !(self.p[k] == kind && self.p[k + 1] == ']') {
                        out.push_str(&fancy_regex::escape(&self.p[k].to_string()));
                        k += 1;
                    }
                    j = k + 2;
                }
                '[' | '&' | '~' => {
                    out.push('\\');
                    out.push(c);
                    j += 1;
                }
                '-' if self.at(j + 1) == Some('-') => {
                    out.push_str(r"\-");
                    j += 1;
                }
                _ => {
                    out.push(c);
                    j += 1;
                }
            }
        }
        end
    }

    /// Writes out group `num` (0: the whole expression) where it is
    /// called.
    fn inline(&mut self, span: Option<GroupSpan>, ctx: Ctx, out: &mut String) {
        if self.recording {
            return;
        }
        let span = match span {
            Some(s) => s,
            None => {
                out.push_str(NEVER);
                return;
            }
        };
        if ctx.depth >= self.max_depth || out.len() > 4 * MAX_PATTERN {
            out.push_str(NEVER);
            return;
        }
        out.push_str("(?:");
        let mut x = span.x;
        self.seq(
            span.body.0,
            span.body.1,
            &mut x,
            Ctx {
                decapture: true,
                depth: ctx.depth + 1,
            },
            out,
        );
        out.push(')');
    }

    fn whole(&self) -> GroupSpan {
        GroupSpan {
            num: 0,
            name: None,
            body: (0, self.p.len()),
            x: false,
        }
    }

    fn group_named(&self, name: &str) -> Option<GroupSpan> {
        self.groups
            .iter()
            .find(|g| g.name.as_deref() == Some(name))
            .cloned()
    }

    fn group_numbered(&self, n: usize) -> Option<GroupSpan> {
        if n == 0 {
            return Some(self.whole());
        }
        self.groups.iter().find(|g| g.num == n).cloned()
    }

    /// The text between `from` and the first `stop` after it.
    fn until(&self, from: usize, stop: char) -> (String, usize) {
        let mut j = from;
        let mut s = String::new();
        while j < self.p.len() && self.p[j] != stop {
            s.push(self.p[j]);
            j += 1;
        }
        (s, j)
    }

    /// A capturing group: numbered (in document order, as Boost does) and
    /// remembered for recursion.
    fn capture(&mut self, name: Option<String>, body: (usize, usize), x: bool, ctx: Ctx) {
        if ctx.decapture {
            return;
        }
        self.next_group += 1;
        if self.recording {
            self.groups.push(GroupSpan {
                num: self.next_group,
                name,
                body,
                x,
            });
        }
    }

    /// Translates the group from `i` (its `(`) to `close` (its `)`);
    /// returns the index after it.
    fn group(&mut self, i: usize, close: usize, x: &mut bool, ctx: Ctx, out: &mut String) -> usize {
        let after = (close + 1).min(self.p.len());
        let body_x = *x;
        // a plain group: `prefix`, then the body from `body`
        let plain = |t: &mut Translator, prefix: &str, body: usize, out: &mut String| {
            out.push_str(prefix);
            let mut bx = body_x;
            t.seq(body.min(close), close, &mut bx, ctx, out);
            out.push(')');
        };
        if !self.starts(i, "(?") {
            self.capture(None, (i + 1, close), body_x, ctx);
            let prefix = if ctx.decapture { "(?:" } else { "(" };
            plain(self, prefix, i + 1, out);
            return after;
        }
        let j = i + 2;
        let rest: String = self.p[j..close.max(j)].iter().collect();
        // comments
        if self.at(j) == Some('#') {
            return after;
        }
        // recursion and subroutine calls
        if rest == "R" || rest == "0" {
            let w = self.whole();
            self.inline(Some(w), ctx, out);
            return after;
        }
        if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
            let n: usize = rest.parse().unwrap_or(0);
            let g = self.group_numbered(n);
            self.inline(g, ctx, out);
            return after;
        }
        if let Some(rel) = rest.strip_prefix('+').or_else(|| rest.strip_prefix('-')) {
            if let Ok(n) = rel.parse::<usize>() {
                let base = self.next_group;
                let target = if rest.starts_with('+') {
                    base + n
                } else {
                    (base + 1).saturating_sub(n)
                };
                let g = self.group_numbered(target);
                self.inline(g, ctx, out);
                return after;
            }
        }
        if let Some(name) = rest.strip_prefix('&').or_else(|| rest.strip_prefix("P>")) {
            let g = self.group_named(name);
            self.inline(g, ctx, out);
            return after;
        }
        if let Some(name) = rest.strip_prefix("P=") {
            out.push_str(&format!(r"\k<{name}>"));
            return after;
        }
        // conditions
        if self.at(j) == Some('(') {
            return self.condition(i, close, x, ctx, out);
        }
        // flags
        if let Some((nx, k, kind)) = self.flags(i, *x) {
            let text: String = self.p[i..=k].iter().collect();
            if kind == ')' {
                *x = nx;
                out.push_str(&text);
                return k + 1;
            }
            out.push_str(&text);
            let mut bx = nx;
            self.seq(k + 1, close, &mut bx, ctx, out);
            out.push(')');
            return after;
        }
        // named groups
        let named = if self.starts(j, "'") {
            Some((j + 1, '\''))
        } else if self.starts(j, "P<") {
            Some((j + 2, '>'))
        } else if self.starts(j, "<") && !self.starts(j, "<=") && !self.starts(j, "<!") {
            Some((j + 1, '>'))
        } else {
            None
        };
        if let Some((from, stop)) = named {
            let (name, k) = self.until(from, stop);
            self.capture(Some(name.clone()), (k + 1, close), body_x, ctx);
            let prefix = if ctx.decapture {
                "(?:".to_string()
            } else {
                format!("(?<{name}>")
            };
            plain(self, &prefix, k + 1, out);
            return after;
        }
        // lookarounds, atomic and non-capturing groups
        for prefix in ["(?<=", "(?<!", "(?=", "(?!", "(?>", "(?:", "(?|"] {
            if self.starts(i, prefix) {
                let shown = if prefix == "(?|" { "(?:" } else { prefix };
                plain(self, shown, i + prefix.chars().count(), out);
                return after;
            }
        }
        plain(self, "(?:", i + 2, out);
        after
    }

    /// `(?(cond)yes|no)`.
    fn condition(
        &mut self,
        i: usize,
        close: usize,
        x: &mut bool,
        ctx: Ctx,
        out: &mut String,
    ) -> usize {
        let after = (close + 1).min(self.p.len());
        let c_open = i + 2;
        let c_close = self.close_of(c_open, *x).min(close);
        let cond: String = self.p[c_open + 1..c_close].iter().collect();
        let body = (c_close + 1, close);
        let lookaround = ["?=", "?!", "?<=", "?<!"]
            .iter()
            .find(|p| cond.starts_with(**p));
        if let Some(kind) = lookaround {
            // (?(?=c)yes|no) is (?:(?=c)yes|(?!c)no)
            let mut c = String::new();
            let mut cx = *x;
            self.group(c_open, c_close, &mut cx, ctx, &mut c);
            let negated = match *kind {
                "?=" => c.replacen("(?=", "(?!", 1),
                "?!" => c.replacen("(?!", "(?=", 1),
                "?<=" => c.replacen("(?<=", "(?<!", 1),
                _ => c.replacen("(?<!", "(?<=", 1),
            };
            let alts = self.alternatives(body.0, body.1, *x);
            out.push_str("(?:");
            out.push_str(&c);
            let mut bx = *x;
            self.seq(alts[0].0, alts[0].1, &mut bx, ctx, out);
            out.push('|');
            out.push_str(&negated);
            if let Some(no) = alts.get(1) {
                let mut bx = *x;
                // a third alternative is an error in Boost; keep the rest
                self.seq(no.0, alts.last().unwrap().1, &mut bx, ctx, out);
            }
            out.push(')');
            return after;
        }
        if cond == "DEFINE" {
            // groups for (?&name): numbered, never matched here
            out.push_str("(?:");
            out.push_str(NEVER);
            let mut bx = *x;
            self.seq(body.0, body.1, &mut bx, ctx, out);
            out.push_str(")?");
            return after;
        }
        let name = cond
            .trim_matches(|c| c == '\'' || c == '<' || c == '>')
            .to_string();
        if name.starts_with('R') {
            // inside a recursion: never, as it is written out
            let alts = self.alternatives(body.0, body.1, *x);
            if let Some(no) = alts.get(1) {
                let mut bx = *x;
                self.seq(no.0, no.1, &mut bx, ctx, out);
            }
            return after;
        }
        let exists = if name.chars().all(|c| c.is_ascii_digit()) {
            name.parse::<usize>()
                .is_ok_and(|n| n <= self.next_group || self.recording)
        } else {
            self.recording || self.group_named(&name).is_some()
        };
        if ctx.decapture || !exists {
            // the group is not captured in this copy: never set
            let alts = self.alternatives(body.0, body.1, *x);
            out.push_str("(?:");
            if let Some(no) = alts.get(1) {
                let mut bx = *x;
                self.seq(no.0, no.1, &mut bx, ctx, out);
            }
            out.push(')');
            return after;
        }
        if name.chars().all(|c| c.is_ascii_digit()) {
            out.push_str(&format!("(?({name})"));
        } else {
            out.push_str(&format!("(?(<{name}>)"));
        }
        let mut bx = *x;
        self.seq(body.0, body.1, &mut bx, ctx, out);
        out.push(')');
        after
    }
}

/// An expression of a rule, as Scintilla searches with it: case
/// insensitive, `.` matching line breaks, `^` and `$` at each line (a CRLF
/// being one break). `None` when it does not compile, as Notepad++ then
/// finds nothing with it.
pub fn compile(pattern: &str) -> Option<Regex> {
    if pattern.is_empty() {
        return None;
    }
    let translated = boost_to_fancy(pattern);
    fancy_regex::RegexBuilder::new(&format!("(?imsR){translated}"))
        .backtrack_limit(2_000_000)
        .build()
        .ok()
}

/// The first non-empty match of `re` in `text[begin..end]` (lookbehinds see
/// before `begin`, nothing is seen after `end`): Scintilla's
/// `SCI_SEARCHINTARGET` with Boost.
fn search(re: &Regex, text: &str, begin: usize, end: usize) -> Option<(usize, usize)> {
    let end = boundary(text, end);
    let mut from = boundary(text, begin);
    let hay = &text[..end];
    while from <= end {
        match re.find_from_pos(hay, from) {
            Ok(Some(m)) if m.end() > m.start() => return Some((m.start(), m.end())),
            Ok(Some(m)) => {
                from = m.start() + hay[m.start()..].chars().next().map_or(1, char::len_utf8);
            }
            _ => return None,
        }
    }
    None
}

/// `pos`, moved forward out of a character (Scintilla's
/// `MovePositionOutsideChar`).
fn boundary(text: &str, pos: usize) -> usize {
    let mut p = pos.min(text.len());
    while !text.is_char_boundary(p) {
        p += 1;
    }
    p
}

/// The text of a match as Notepad++ reads it (into 1024 bytes).
fn cut(text: &str, a: usize, b: usize) -> String {
    let a = boundary(text, a);
    let mut b = boundary(text, b).min(a + 1023);
    while !text.is_char_boundary(b) {
        b -= 1;
    }
    text[a..b].to_string()
}

fn in_zones(pos: Option<usize>, zones: &[(usize, usize)]) -> bool {
    pos.is_some_and(|p| zones.iter().any(|&(a, b)| p >= a && p < b))
}

/// The zones between `zones` in `[begin, end]`, as Notepad++ makes them
/// (`getInvertZones`: a byte left out at each edge).
fn invert_zones(zones: &[(usize, usize)], begin: usize, end: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let Some(first) = zones.first() else {
        out.push((begin, end));
        return out;
    };
    if begin < first.0 {
        out.push((begin, first.0 - 1));
    }
    for w in zones.windows(2) {
        let (b, e) = (w[0].1 + 1, w[1].0.saturating_sub(1));
        if b < e {
            out.push((b, e));
        }
    }
    let last = zones[zones.len() - 1].1 + 1;
    if last < end {
        out.push((last, end));
    }
    out
}

/// The text found by `exprs`, each one searched inside the match of the
/// one before (`parseSubLevel`), and where.
fn sub_level(
    text: &str,
    begin: usize,
    end: usize,
    exprs: &[Option<Regex>],
) -> (String, Option<usize>) {
    if begin >= end {
        return (String::new(), None);
    }
    let Some(first) = exprs.first() else {
        return (String::new(), None);
    };
    let Some((s, e)) = first.as_ref().and_then(|re| search(re, text, begin, end)) else {
        return (String::new(), None);
    };
    if exprs.len() >= 2 {
        return sub_level(text, s, e, &exprs[1..]);
    }
    (cut(text, s, e), Some(s))
}

// ---- the parsers ------------------------------------------------------------------

/// A `<function>`: its expression, and those of its name and class.
#[derive(Default)]
struct FunctionRule {
    main: Option<Regex>,
    names: Vec<Option<Regex>>,
    classes: Vec<Option<Regex>>,
}

/// A `<classRange>`.
struct ClassRule {
    main: Option<Regex>,
    /// `(openSymbole|closeSymbole)`, and `openSymbole`, when both are set.
    symbols: Option<(Option<Regex>, Option<Regex>)>,
    class_names: Vec<Option<Regex>>,
    /// The methods: their class is the class's name.
    methods: FunctionRule,
}

enum Kind {
    Function(FunctionRule),
    Class(ClassRule),
    Mixed(ClassRule, FunctionRule),
}

/// The `<parser>` of a rule file.
pub struct Parser {
    /// The `id` of the `<parser>` (`cplusplus_syntax`).
    #[cfg_attr(not(test), allow(dead_code))]
    pub id: String,
    comment: Option<Regex>,
    kind: Kind,
}

/// Loads a rule file's text the way pugixml reads it for Notepad++: line
/// breaks and tabs inside attribute values are kept (an XML parser would
/// make them spaces, and the comments of free-spacing expressions end at
/// line breaks).
fn keep_attribute_breaks(xml: &str) -> String {
    let xml = xml.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(xml.len() + xml.len() / 8);
    let b = xml.as_bytes();
    let mut i = 0;
    let mut start = 0;
    let mut in_tag = false;
    let mut quote: Option<u8> = None;
    while i < b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else if c == b'\n' || c == b'\t' {
                out.push_str(&xml[start..i]);
                out.push_str(if c == b'\n' { "&#10;" } else { "&#9;" });
                start = i + 1;
            }
            i += 1;
            continue;
        }
        if in_tag {
            match c {
                b'"' | b'\'' => quote = Some(c),
                b'>' => in_tag = false,
                _ => {}
            }
            i += 1;
            continue;
        }
        if xml[i..].starts_with("<!--") {
            i = xml[i..].find("-->").map_or(b.len(), |e| i + e + 3);
            continue;
        }
        if xml[i..].starts_with("<![CDATA[") {
            i = xml[i..].find("]]>").map_or(b.len(), |e| i + e + 3);
            continue;
        }
        if c == b'<' {
            in_tag = true;
        }
        i += 1;
    }
    out.push_str(&xml[start..]);
    out
}

fn exprs(node: Option<roxmltree::Node>, child: &str) -> Vec<Option<Regex>> {
    node.map(|n| {
        n.children()
            .filter(|c| c.has_tag_name(child))
            .filter_map(|c| c.attribute("expr").filter(|e| !e.is_empty()))
            .map(compile)
            .collect()
    })
    .unwrap_or_default()
}

fn child<'a, 'i>(n: roxmltree::Node<'a, 'i>, name: &str) -> Option<roxmltree::Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(name))
}

fn attr<'a>(n: roxmltree::Node<'a, '_>, name: &str) -> &'a str {
    n.attribute(name).unwrap_or("")
}

impl Parser {
    /// The parser of a rule file; `None` when it has none
    /// (`loadFuncListFromXmlTree`).
    pub fn from_xml(xml: &str) -> Option<Parser> {
        let text = keep_attribute_breaks(xml);
        let doc = roxmltree::Document::parse(&text).ok()?;
        let root = doc.root();
        let npp = child(root, "NotepadPlus")?;
        let fl = child(npp, "functionList")?;
        let p = child(fl, "parser")?;
        let id = attr(p, "id");
        if id.is_empty() {
            return None;
        }
        let comment = compile(attr(p, "commentExpr"));
        let class_range = child(p, "classRange");
        let function = child(p, "function");
        let unit = |f: roxmltree::Node| FunctionRule {
            main: compile(attr(f, "mainExpr")),
            names: exprs(child(f, "functionName"), "nameExpr"),
            classes: exprs(child(f, "className"), "nameExpr"),
        };
        let zone = |c: roxmltree::Node| {
            let (open, close) = (attr(c, "openSymbole"), attr(c, "closeSymbole"));
            let class_names = exprs(child(c, "className"), "nameExpr");
            let f = child(c, "function");
            ClassRule {
                main: compile(attr(c, "mainExpr")),
                symbols: (!open.is_empty() && !close.is_empty())
                    .then(|| (compile(&format!("({open}|{close})")), compile(open))),
                methods: FunctionRule {
                    main: f.and_then(|f| compile(attr(f, "mainExpr"))),
                    names: exprs(f.and_then(|f| child(f, "functionName")), "funcNameExpr"),
                    classes: exprs(child(c, "className"), "nameExpr"),
                },
                class_names,
            }
        };
        let kind = match (class_range, function) {
            (Some(c), Some(f)) => Kind::Mixed(zone(c), unit(f)),
            (Some(c), None) => Kind::Class(zone(c)),
            (None, Some(f)) => Kind::Function(unit(f)),
            // Notepad++ keeps no parser then: the list stays empty
            (None, None) => Kind::Function(FunctionRule::default()),
        };
        Some(Parser {
            id: id.to_string(),
            comment,
            kind,
        })
    }

    /// What the parser finds in `text`, in Notepad++'s order: the classes'
    /// methods, then the functions outside classes.
    pub fn parse(&self, text: &str) -> Vec<Found> {
        let end = text.len();
        let mut out = Vec::new();
        let comments = self.comment_zones(text, 0, end);
        match &self.kind {
            Kind::Function(f) => {
                for (b, e) in invert_zones(&comments, 0, end) {
                    function_parse(f, text, b, e, "", None, &mut out);
                }
            }
            Kind::Class(c) => {
                let mut scanned = Vec::new();
                for (b, e) in invert_zones(&comments, 0, end) {
                    class_parse(c, text, &mut scanned, &comments, b, e, &mut out);
                }
            }
            Kind::Mixed(c, f) => {
                let mut scanned = Vec::new();
                class_parse(c, text, &mut scanned, &comments, 0, end, &mut out);
                // the second level
                for &(b, e) in &scanned.clone() {
                    let mut inner = Vec::new();
                    class_parse(c, text, &mut inner, &comments, b, e, &mut out);
                }
                for (b, e) in invert_zones(&scanned, 0, end) {
                    function_parse(f, text, b, e, "", Some(&comments), &mut out);
                }
            }
        }
        out
    }

    fn comment_zones(&self, text: &str, mut begin: usize, end: usize) -> Vec<(usize, usize)> {
        let mut zones = Vec::new();
        let Some(re) = &self.comment else {
            return zones;
        };
        while begin < end {
            let Some((s, e)) = search(re, text, begin, end) else {
                break;
            };
            if e > end {
                break;
            }
            zones.push((s, e));
            if e == end {
                break;
            }
            begin = e;
        }
        zones
    }
}

/// `funcParse`.
fn function_parse(
    f: &FunctionRule,
    text: &str,
    mut begin: usize,
    end: usize,
    class: &str,
    comments: Option<&[(usize, usize)]>,
    out: &mut Vec<Found>,
) {
    if begin >= end {
        return;
    }
    let Some(main) = &f.main else {
        return;
    };
    while let Some((s, e)) = search(main, text, begin, end) {
        // a match that ends with the zone is left out, as Notepad++ does
        if e >= end {
            break;
        }
        let mut found = Found {
            name: String::new(),
            class: String::new(),
            pos: None,
            class_pos: None,
        };
        if f.names.is_empty() && f.classes.is_empty() {
            found.name = cut(text, s, e);
            found.pos = Some(s);
        } else {
            if !f.names.is_empty() {
                (found.name, found.pos) = sub_level(text, s, e, &f.names);
            }
            if !class.is_empty() {
                found.class = class.to_string();
            } else if !f.classes.is_empty() {
                (found.class, found.class_pos) = sub_level(text, s, e, &f.classes);
            }
        }
        if found.pos.is_some() || found.class_pos.is_some() {
            let outside =
                comments.is_none_or(|z| !in_zones(found.pos, z) && !in_zones(found.class_pos, z));
            if outside {
                out.push(found);
            }
        }
        begin = e;
    }
}

/// Where the body that starts at `begin` ends: after its balancing close
/// symbol (`getBodyClosePos`).
fn body_close(
    both: &Regex,
    open: Option<&Regex>,
    text: &str,
    begin: usize,
    comments: &[(usize, usize)],
) -> usize {
    let len = text.len();
    if begin >= len {
        return len;
    }
    let mut open_count: usize = 1;
    let mut found = search(both, text, begin, len);
    let mut end;
    loop {
        match found {
            Some((s, e)) => {
                end = e;
                if !in_zones(Some(s), comments) {
                    if open.and_then(|o| search(o, text, s, e)).is_some() {
                        open_count += 1;
                    } else {
                        open_count = open_count.saturating_sub(1);
                    }
                }
            }
            None => {
                open_count = 0;
                end = begin;
            }
        }
        if open_count == 0 {
            break;
        }
        found = search(both, text, end, len);
    }
    end
}

/// `classParse`.
fn class_parse(
    c: &ClassRule,
    text: &str,
    scanned: &mut Vec<(usize, usize)>,
    comments: &[(usize, usize)],
    mut begin: usize,
    end: usize,
    out: &mut Vec<Found>,
) {
    if begin >= end {
        return;
    }
    let Some(main) = &c.main else {
        return;
    };
    while let Some((s, mut e)) = search(main, text, begin, end) {
        let (class_name, _) = sub_level(text, s, e, &c.class_names);
        if let Some((Some(both), open)) = &c.symbols {
            e = body_close(both, open.as_ref(), text, e, comments);
        }
        if e > end {
            break;
        }
        scanned.push((s, e));
        if e == end {
            break;
        }
        if !in_zones(Some(s), comments) {
            function_parse(&c.methods, text, s, e, &class_name, Some(comments), out);
        }
        begin = e;
    }
}

// ---- which parser ---------------------------------------------------------------

/// `overrideMap.xml`: rule files by language number, and by UDL name.
type OverrideMap = (HashMap<u32, String>, Vec<(String, String)>);

/// The parsers of the languages, read once (`FunctionParsersManager`).
#[derive(Default)]
pub struct Parsers {
    /// `overrideMap.xml`: rule files by language number and by UDL name.
    map: Option<OverrideMap>,
    loaded: HashMap<String, Option<Arc<Parser>>>,
    /// Where the user's rules are, for tests.
    dir: Option<PathBuf>,
}

/// The rule files NotepadEX is built with.
fn builtin(name: &str) -> Option<&'static str> {
    crate::resources::FUNCTION_LISTS
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, t)| *t)
}

#[cfg(not(target_arch = "wasm32"))]
fn read_rule(dir: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(name)).ok()
}

#[cfg(target_arch = "wasm32")]
fn read_rule(_dir: &Path, _name: &str) -> Option<String> {
    None
}

fn parse_override_map(xml: &str) -> Option<OverrideMap> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let npp = child(doc.root(), "NotepadPlus")?;
    let fl = child(npp, "functionList")?;
    let mut langs = HashMap::new();
    let mut udls = Vec::new();
    if let Some(map) = child(fl, "associationMap") {
        for a in map.children().filter(|c| c.has_tag_name("association")) {
            let id = attr(a, "id");
            if id.is_empty() {
                continue;
            }
            match a
                .attribute("langID")
                .and_then(|v| v.trim().parse::<i64>().ok())
            {
                Some(n) if n >= 0 => {
                    langs.insert(n as u32, id.to_string());
                }
                _ => {
                    let udl = attr(a, "userDefinedLangName");
                    if !udl.is_empty() {
                        udls.push((udl.to_string(), id.to_string()));
                    }
                }
            }
        }
    }
    Some((langs, udls))
}

impl Parsers {
    /// Rules from `dir` first (instead of the settings folder).
    #[cfg(test)]
    pub fn with_dir(dir: PathBuf) -> Parsers {
        Parsers {
            dir: Some(dir),
            ..Default::default()
        }
    }

    fn user_dir(&self) -> PathBuf {
        self.dir
            .clone()
            .unwrap_or_else(|| crate::app::config_dir().join("functionList"))
    }

    fn rule_text(&self, name: &str) -> Option<String> {
        read_rule(&self.user_dir(), name).or_else(|| builtin(name).map(str::to_string))
    }

    fn map(&mut self) -> &OverrideMap {
        if self.map.is_none() {
            let map = self
                .rule_text("overrideMap.xml")
                .and_then(|t| parse_override_map(&t))
                .unwrap_or_default();
            self.map = Some(map);
        }
        self.map.as_ref().unwrap()
    }

    /// The rule file of a language: `overrideMap.xml`'s, else the
    /// language's name (`php.xml`). A UDL has one only through
    /// `overrideMap.xml`.
    pub fn rule_file(&mut self, language: &nex_core::Language) -> Option<String> {
        use nex_core::LangType;
        match language.lang_type {
            LangType::USER => {
                let name = language.short_name;
                self.map()
                    .1
                    .iter()
                    .find(|(udl, _)| udl == name)
                    .map(|(_, id)| id.clone())
            }
            LangType::EXTERNAL => None,
            t => {
                // the JavaScript embedded in HTML is parsed as JavaScript
                let t = if t == LangType::JS_EMBEDDED {
                    LangType::JAVASCRIPT
                } else {
                    t
                };
                if let Some(id) = self.map().0.get(&(t as u32)) {
                    return Some(id.clone());
                }
                let name = nex_core::lang::LANGUAGES
                    .iter()
                    .find(|l| l.lang_type == t)
                    .map_or(language.name, |l| l.name);
                Some(format!("{name}.xml"))
            }
        }
    }

    /// The parser of a language, `None` when it has no rules.
    pub fn parser(&mut self, language: &nex_core::Language) -> Option<Arc<Parser>> {
        let file = self.rule_file(language)?;
        if let Some(p) = self.loaded.get(&file) {
            return p.clone();
        }
        let parser = self
            .rule_text(&file)
            .and_then(|t| Parser::from_xml(&t))
            .map(Arc::new);
        self.loaded.insert(file, parser.clone());
        parser
    }
}

/// The Function List of a document, as `-export=functionList` writes it
/// (`FunctionListPanel::serialize`): the root (the file name), the classes
/// with their functions, and the functions outside classes.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn to_json(file_name: &str, found: &[Found]) -> String {
    let mut nodes: Vec<(String, Vec<String>)> = Vec::new();
    let mut leaves = Vec::new();
    for f in found {
        if f.class.is_empty() {
            leaves.push(f.name.clone());
        } else if let Some(n) = nodes.iter_mut().find(|n| n.0 == f.class) {
            n.1.push(f.name.clone());
        } else {
            nodes.push((f.class.clone(), vec![f.name.clone()]));
        }
    }
    // nlohmann::json orders an object's keys
    let mut j = serde_json::Map::new();
    if !leaves.is_empty() {
        j.insert("leaves".into(), serde_json::json!(leaves));
    }
    if !nodes.is_empty() {
        let nodes: Vec<_> = nodes
            .into_iter()
            .map(|(name, leaves)| serde_json::json!({ "leaves": leaves, "name": name }))
            .collect();
        j.insert("nodes".into(), serde_json::json!(nodes));
    }
    j.insert("root".into(), serde_json::json!(file_name));
    serde_json::Value::Object(j).to_string()
}

// ---- the panel ----------------------------------------------------------------

/// An entry of the tree: a function, under its class when it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub class: String,
    /// Where it is (chars), when its name was found.
    pub pos: Option<usize>,
    /// Its line.
    pub line: Option<usize>,
}

/// What the panel shows for a document, as `reload` made it.
struct Shown {
    tab: u64,
    language: &'static str,
    /// The root: the file name.
    root: String,
    /// `None` when the language has no parser.
    entries: Option<Vec<Entry>>,
    /// Those of a long text, which are still looked for.
    making: Option<crate::workers::Making<Vec<Entry>>>,
}

/// The state of the tree of one file, kept while other files are shown
/// (`TreeParams`): the search text, the sort, the classes expanded.
#[derive(Debug, Default, Clone)]
struct FileView {
    filter: String,
    sorted: bool,
    root_collapsed: bool,
    expanded: std::collections::HashSet<String>,
    selected: Option<Row>,
}

/// A row of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Row {
    Root,
    Class(String),
    /// An entry, by its index in `Shown::entries`.
    Leaf(usize),
}

/// The Function List panel (`FunctionListPanel`).
#[derive(Default)]
pub struct ListState {
    parsers: Parsers,
    shown: Option<Shown>,
    files: HashMap<u64, FileView>,
    /// The revision of the active document when it was last seen saved.
    saved: Option<(u64, u64)>,
    /// The caret line the selection was last put on.
    marked: Option<(u64, usize)>,
    /// The pass the panel was last drawn in: shown again, it reloads.
    drawn_pass: u64,
    reload: bool,
    icons: HashMap<String, egui::TextureHandle>,
    /// Their size, in pixels of the screen.
    icon_px: u32,
    /// Preferences > "Sort functions (A to Z) by default"
    /// (`<GUIConfig name="MISC" sortFunctionList>`).
    pub sort_by_default: bool,
}

impl ListState {
    /// The icons are made anew: the icon theme or its colours changed.
    pub fn forget_icons(&mut self) {
        self.icons.clear();
    }

    /// The tab `id` closed.
    pub fn forget(&mut self, id: u64) {
        self.files.remove(&id);
    }
}

impl std::fmt::Debug for ListState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListState")
            .field("sort_by_default", &self.sort_by_default)
            .finish_non_exhaustive()
    }
}

const ICON_ROOT: &str = "panels/treeview/project_file.ico";
const ICON_NODE: &str = "panels/treeview/funcList_node.ico";
const ICON_LEAF: &str = "panels/treeview/funcList_leaf.ico";
const ICON_SORT: &str = "panels/toolbar/funclstSort.ico";
const ICON_RELOAD: &str = "panels/toolbar/funclstReload.ico";
const ICON_PREFS: &str = "panels/toolbar/funclstPreferences.ico";

/// The entries of a document's text by its language's parser.
fn entries_of(parser: &Parser, doc: &nex_core::FrozenText) -> Vec<Entry> {
    let text = doc.clone().into_text();
    let found = parser.parse(&text);
    // byte offsets of the text to chars, in one pass
    let mut wanted: Vec<usize> = found.iter().filter_map(|f| f.pos).collect();
    wanted.sort_unstable();
    wanted.dedup();
    let mut chars = HashMap::new();
    let mut ch = 0usize;
    let mut it = text.char_indices().peekable();
    for w in wanted {
        while it.next_if(|&(b, _)| b < w).is_some() {
            ch += 1;
        }
        chars.insert(w, ch);
    }
    let entry = |f: Found| {
        let pos = f.pos.and_then(|p| chars.get(&p).copied());
        Entry {
            name: f.name,
            class: f.class,
            line: pos.map(|p| doc.line_of(p)),
            pos,
        }
    };
    found.into_iter().map(entry).collect()
}

/// `-export=functionList`: the list of document `index`, written next to
/// its file as `<file>.result.json` (`FunctionListPanel::serialize`).
#[cfg(not(target_arch = "wasm32"))]
pub fn export(app: &mut crate::app::App, index: usize) -> Option<PathBuf> {
    let path = app.tabs.get(index)?.doc.path.clone()?;
    if !path.is_file() {
        return None;
    }
    let language = crate::lsp::language_of(app, index);
    let found = app
        .panels
        .function_list
        .parsers
        .parser(language)
        .map(|p| p.parse(&app.tabs[index].doc.text()))
        .unwrap_or_default();
    let name = path.file_name()?.to_string_lossy().to_string();
    let mut out = path.clone().into_os_string();
    out.push(".result.json");
    let out = PathBuf::from(out);
    std::fs::write(&out, to_json(&name, &found)).ok()?;
    Some(out)
}

/// The rows shown, in order, with their depth.
fn rows(shown: &Shown, view: &FileView) -> Vec<(Row, usize)> {
    let Some(entries) = &shown.entries else {
        return Vec::new();
    };
    let mut out = vec![(Row::Root, 0)];
    if view.root_collapsed {
        return out;
    }
    let key = |r: &Row| -> String {
        match r {
            Row::Root => String::new(),
            Row::Class(c) => c.to_lowercase(),
            Row::Leaf(i) => entries[*i].name.to_lowercase(),
        }
    };
    if !view.filter.is_empty() {
        // the search view: the matching functions, without their classes
        let needle = view.filter.to_uppercase();
        let mut leaves: Vec<usize> = (0..entries.len())
            .filter(|&i| entries[i].name.to_uppercase().contains(&needle))
            .collect();
        if view.sorted {
            leaves.sort_by_key(|&i| key(&Row::Leaf(i)));
        } else {
            leaves.sort_by_key(|&i| entries[i].pos.unwrap_or(usize::MAX));
        }
        out.extend(leaves.into_iter().map(|i| (Row::Leaf(i), 1)));
        return out;
    }
    // the classes, where their first function is, and the functions
    let mut top: Vec<(Row, usize)> = Vec::new();
    let mut classes: Vec<(String, Vec<usize>)> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        let pos = e.pos.unwrap_or(usize::MAX);
        if e.class.is_empty() {
            top.push((Row::Leaf(i), pos));
        } else if let Some(c) = classes.iter_mut().find(|c| c.0 == e.class) {
            c.1.push(i);
        } else {
            top.push((Row::Class(e.class.clone()), pos));
            classes.push((e.class.clone(), vec![i]));
        }
    }
    if view.sorted {
        top.sort_by_key(|(r, _)| key(r));
    } else {
        top.sort_by_key(|(_, p)| *p);
    }
    for (row, _) in top {
        if let Row::Class(c) = &row {
            let mut leaves = classes.iter().find(|x| &x.0 == c).unwrap().1.clone();
            if view.sorted {
                leaves.sort_by_key(|&i| key(&Row::Leaf(i)));
            } else {
                leaves.sort_by_key(|&i| entries[i].pos.unwrap_or(usize::MAX));
            }
            let open = view.expanded.contains(c);
            out.push((row.clone(), 1));
            if open {
                out.extend(leaves.into_iter().map(|i| (Row::Leaf(i), 2)));
            }
        } else {
            out.push((row, 1));
        }
    }
    out
}

/// The entry the caret is in: the last one that starts on or above its
/// line (`findMarkEntry`).
fn marked_entry(entries: &[Entry], line: usize) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None;
    for (i, e) in entries.iter().enumerate() {
        if let Some(l) = e.line.filter(|l| *l <= line) {
            if best.is_none_or(|(bl, _)| l > bl) {
                best = Some((l, i));
            }
        }
    }
    best.map(|(_, i)| i)
}

impl crate::app::App {
    /// Reads the document's functions again (`FunctionListPanel::reload`).
    /// Those of a long one come later, and the list stays as it is until
    /// then.
    fn function_list_reload(&mut self, ctx: &egui::Context, index: usize) {
        let tab = self.tabs[index].id;
        let language = crate::lsp::language_of(self, index);
        let root = self.tabs[index].name();
        let doc = &self.tabs[index].doc;
        let fl = &mut self.panels.function_list;
        let (mut entries, mut making) = (None, None);
        if let Some(parser) = fl.parsers.parser(language) {
            let text = doc.frozen_text();
            if doc.len_bytes() <= crate::workers::SMALL {
                entries = Some(entries_of(&parser, &text));
            } else {
                let work = move || entries_of(&parser, &text);
                making = Some(crate::workers::Making::start(ctx, work));
                let old = fl.shown.take();
                let old = old.filter(|s| s.tab == tab && s.language == language.name);
                entries = Some(old.and_then(|s| s.entries).unwrap_or_default());
            }
        }
        let language = language.name;
        let first = !fl.files.contains_key(&tab);
        let sort = fl.sort_by_default;
        let view = fl.files.entry(tab).or_default();
        if first {
            view.sorted = sort;
        }
        fl.shown = Some(Shown {
            tab,
            language,
            root,
            entries,
            making,
        });
        fl.marked = None;
    }

    pub(crate) fn function_list_ui(&mut self, ui: &mut egui::Ui) {
        use egui::{vec2, Color32, Sense};
        let t = self.theme;
        let index = self.active.min(self.tabs.len() - 1);
        let tab = self.tabs[index].id;
        let language = crate::lsp::language_of(self, index).name;
        // reload when the document, its language or its file changes, when
        // it is saved, and when the panel is shown again
        let pass = ui.ctx().cumulative_pass_nr();
        let (dirty, revision) = {
            let d = &self.tabs[index].doc;
            (d.is_dirty(), d.revision())
        };
        let fl = &mut self.panels.function_list;
        let mut reload = std::mem::take(&mut fl.reload)
            || fl.drawn_pass + 1 < pass
            || fl
                .shown
                .as_ref()
                .is_none_or(|s| s.tab != tab || s.language != language);
        if !dirty && fl.saved != Some((tab, revision)) {
            // a save (or a document seen saved for the first time)
            if fl.saved.is_some_and(|(t, _)| t == tab) {
                reload = true;
            }
            fl.saved = Some((tab, revision));
        }
        fl.drawn_pass = pass;
        if reload {
            self.function_list_reload(ui.ctx(), index);
        }
        let fl = &mut self.panels.function_list;
        if let Some(shown) = &mut fl.shown {
            if let Some(made) = shown.making.as_ref().and_then(|m| m.take()) {
                shown.making = None;
                shown.entries = Some(made.unwrap_or_default());
                fl.marked = None;
            }
        }
        // a language without parser: NotepadEX's own outline
        if self
            .panels
            .function_list
            .shown
            .as_ref()
            .is_some_and(|s| s.entries.is_none())
        {
            self.function_list_outline_ui(ui, index);
            return;
        }
        self.function_list_icons(ui.ctx());
        let dark = t.is_dark();
        let fl = &mut self.panels.function_list;
        let icon = |fl: &ListState, name: &str| -> Option<egui::TextureId> {
            let set = if dark { "dark" } else { "standard" };
            fl.icons
                .get(format!("icons/{set}/{name}").as_str())
                .map(|h| h.id())
        };
        // the caret's function is selected, its class expanded
        let caret_line = {
            let doc = &self.tabs[index].doc;
            doc.line_of(doc.sel.caret)
        };
        if fl.marked != Some((tab, caret_line)) {
            fl.marked = Some((tab, caret_line));
            if let Some(entries) = fl.shown.as_ref().and_then(|s| s.entries.as_ref()) {
                let view = fl.files.entry(tab).or_default();
                match marked_entry(entries, caret_line) {
                    Some(i) => {
                        if !entries[i].class.is_empty() && view.filter.is_empty() {
                            view.expanded.insert(entries[i].class.clone());
                        }
                        view.selected = Some(Row::Leaf(i));
                    }
                    None => view.selected = Some(Row::Root),
                }
            }
        }
        // the toolbar: search, Sort, Reload, Preferences
        let mut toggle_sort = false;
        let mut do_reload = false;
        let mut toggle_default = false;
        let no_match = {
            let view = fl.files.entry(tab).or_default();
            let shown = fl.shown.as_ref().unwrap();
            !view.filter.is_empty() && rows(shown, view).len() <= 1
        };
        let sort_tip = crate::native_lang::panel("FunctionList/SortTip", "Sort");
        let reload_tip = crate::native_lang::panel("FunctionList/ReloadTip", "Reload");
        let prefs_tip = crate::native_lang::panel("FunctionList/PreferencesTip", "Preferences");
        let initial_sort = crate::native_lang::panel(
            "FunctionList/PreferencesInitialSort",
            "Sort functions (A to Z) by default",
        );
        let (sort_icon, reload_icon, prefs_icon) = (
            icon(fl, ICON_SORT),
            icon(fl, ICON_RELOAD),
            icon(fl, ICON_PREFS),
        );
        let sort_by_default = fl.sort_by_default;
        ui.horizontal(|ui| {
            let view = fl.files.entry(tab).or_default();
            let mut edit = egui::TextEdit::singleline(&mut view.filter)
                .desired_width(100.0)
                .id_salt("funclist-search");
            if no_match {
                // Notepad++ makes the field red when nothing matches
                edit = edit
                    .background_color(Color32::from_rgb(255, 102, 102))
                    .text_color(Color32::WHITE);
            }
            let r = ui.add(edit);
            if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                view.filter.clear();
            }
            let icon_size = crate::app::icon_size(ui.ctx(), 16.0);
            let tool = |ui: &mut egui::Ui, tex: Option<egui::TextureId>, on: bool, alt: &str| {
                let look = |b: egui::Button<'static>| b.selected(on).frame_when_inactive(on);
                match tex {
                    Some(id) => crate::app::icon_button(ui, id, icon_size, None, look),
                    None => ui.add(look(egui::Button::new(alt.to_owned()))),
                }
            };
            if tool(ui, sort_icon, view.sorted, "A↓")
                .on_hover_text(sort_tip.as_ref())
                .clicked()
            {
                toggle_sort = true;
            }
            if tool(ui, reload_icon, false, "⟳")
                .on_hover_text(reload_tip.as_ref())
                .clicked()
            {
                do_reload = true;
            }
            let prefs = tool(ui, prefs_icon, false, "⚙").on_hover_text(prefs_tip.as_ref());
            egui::Popup::menu(&prefs).show(|ui| {
                let mut on = sort_by_default;
                if ui.checkbox(&mut on, initial_sort.as_ref()).clicked() {
                    toggle_default = true;
                    ui.close();
                }
            });
        });
        if toggle_default {
            fl.sort_by_default = !fl.sort_by_default;
        }
        if toggle_sort {
            let view = fl.files.entry(tab).or_default();
            view.sorted = !view.sorted;
        }
        if do_reload {
            fl.reload = true;
        }
        ui.add_space(4.0);
        // the tree
        let shown = fl.shown.as_ref().unwrap();
        let view = fl.files.entry(tab).or_default().clone();
        let list = rows(shown, &view);
        let entries = shown.entries.clone().unwrap_or_default();
        let root_name = shown.root.clone();
        // the document itself has the icon of its file
        let file_icon = crate::file_icons::file(
            ui.ctx(),
            self.extensions.store.icon_theme(),
            Path::new(&self.tabs[index].name()),
        );
        let (root_icon, node_icon, leaf_icon) = (
            file_icon.map(|t| t.id()).or(icon(fl, ICON_ROOT)),
            icon(fl, ICON_NODE),
            icon(fl, ICON_LEAF),
        );
        let row_h = (ui.text_style_height(&egui::TextStyle::Body) + 4.0).max(18.0);
        let mut select = None;
        let mut toggle = None;
        let mut open = None;
        egui::ScrollArea::both()
            .id_salt("funclist")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (row, depth) in &list {
                    let (label, tex, expandable, expanded) = match row {
                        Row::Root => (root_name.clone(), root_icon, true, !view.root_collapsed),
                        Row::Class(c) => (c.clone(), node_icon, true, view.expanded.contains(c)),
                        Row::Leaf(i) => (entries[*i].name.clone(), leaf_icon, false, false),
                    };
                    let galley = ui.painter().layout_no_wrap(
                        label,
                        egui::TextStyle::Body.resolve(ui.style()),
                        t.text,
                    );
                    let indent = *depth as f32 * 16.0;
                    let width =
                        (indent + 16.0 + 20.0 + galley.size().x + 8.0).max(ui.available_width());
                    let (rect, resp) = ui.allocate_exact_size(vec2(width, row_h), Sense::click());
                    let selected = view.selected.as_ref() == Some(row);
                    if selected {
                        let sel = egui::Rect::from_min_max(
                            egui::pos2(rect.left() + indent + 16.0, rect.top()),
                            egui::pos2(
                                rect.left() + indent + 36.0 + galley.size().x + 4.0,
                                rect.bottom(),
                            ),
                        );
                        ui.painter().rect_filled(sel, 0.0, t.selection);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(rect, 0.0, t.hot_bg);
                    }
                    let left = rect.left() + indent;
                    let arrow =
                        egui::Rect::from_min_size(egui::pos2(left, rect.top()), vec2(16.0, row_h));
                    if expandable
                        && !crate::file_icons::chevron(ui.painter(), arrow.center(), expanded)
                    {
                        let c = arrow.center();
                        let pts = if expanded {
                            vec![
                                c + vec2(-4.0, -2.0),
                                c + vec2(4.0, -2.0),
                                c + vec2(0.0, 3.0),
                            ]
                        } else {
                            vec![
                                c + vec2(-2.0, -4.0),
                                c + vec2(3.0, 0.0),
                                c + vec2(-2.0, 4.0),
                            ]
                        };
                        ui.painter().add(egui::Shape::convex_polygon(
                            pts,
                            t.dim_text,
                            egui::Stroke::NONE,
                        ));
                    }
                    if let Some(id) = tex {
                        let c = egui::pos2(left + 26.0, rect.center().y);
                        let size = crate::app::icon_size(ui.ctx(), 16.0);
                        let r = egui::Rect::from_center_size(c, size);
                        crate::app::paint_icon(ui.painter(), id, r, size);
                    }
                    ui.painter().galley(
                        egui::pos2(left + 38.0, rect.center().y - galley.size().y / 2.0),
                        galley,
                        t.text,
                    );
                    let on_arrow = resp
                        .interact_pointer_pos()
                        .is_some_and(|p| arrow.contains(p));
                    if resp.clicked() {
                        select = Some(row.clone());
                        if expandable && on_arrow {
                            toggle = Some(row.clone());
                        }
                    }
                    if resp.double_clicked() {
                        match row {
                            Row::Leaf(i) => open = entries[*i].pos,
                            _ if !on_arrow => toggle = Some(row.clone()),
                            _ => {}
                        }
                    }
                    if let Row::Leaf(i) = row {
                        if let Some(l) = entries[*i].line {
                            resp.on_hover_text(crate::said!("Line {}", l + 1));
                        }
                    }
                }
            });
        // Enter on the selected row, as Notepad++'s tree takes it
        let enter = ui.ui_contains_pointer()
            && ui.memory(|m| m.focused().is_none())
            && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let fl = &mut self.panels.function_list;
        let view = fl.files.entry(tab).or_default();
        if let Some(r) = select {
            view.selected = Some(r);
        }
        if enter {
            match view.selected.clone() {
                Some(Row::Leaf(i)) => open = entries.get(i).and_then(|e| e.pos),
                Some(r) => toggle = Some(r),
                None => {}
            }
        }
        match toggle {
            Some(Row::Root) => view.root_collapsed = !view.root_collapsed,
            Some(Row::Class(c)) if !view.expanded.remove(&c) => {
                view.expanded.insert(c);
            }
            _ => {}
        }
        if let Some(pos) = open {
            // to the function, its line in the middle of the editor
            let tab = &mut self.tabs[index];
            let pos = pos.min(tab.doc.len_chars());
            tab.doc.set_caret(pos, false);
            let line = tab.doc.line_of(pos);
            let (a, b) = tab.view.visible_lines;
            tab.view.scroll_to_line = Some(line.saturating_sub(b.saturating_sub(a) / 2));
            tab.view.reveal_caret = true;
            tab.view.desired_col = None;
            tab.view.focus = true;
        }
    }

    fn function_list_icons(&mut self, ctx: &egui::Context) {
        let fl = &mut self.panels.function_list;
        // another screen, or another zoom: made anew to stay sharp
        let px = crate::app::icon_pixel_size(ctx, 16);
        if !fl.icons.is_empty() && fl.icon_px == px {
            return;
        }
        fl.icon_px = px;
        use crate::icon_palette::{Hue, Role};
        let palette = crate::file_icons::look(ctx).palette;
        for set in ["standard", "dark"] {
            for name in [
                ICON_ROOT,
                ICON_NODE,
                ICON_LEAF,
                ICON_SORT,
                ICON_RELOAD,
                ICON_PREFS,
            ] {
                let path = format!("icons/{set}/{name}");
                // with an icon theme: the plain shapes, in its colours
                let img = match palette {
                    Some(p) => crate::app::load_icon_sized(&format!("icons/dark/{name}"), px).map(
                        |mut img| {
                            let colour = match name {
                                ICON_NODE => p.role(Role::Hue(Hue::Orange)),
                                ICON_LEAF => p.role(Role::Hue(Hue::Purple)),
                                _ => p.neutral,
                            };
                            crate::icon_palette::tint(&mut img, colour);
                            img
                        },
                    ),
                    None => crate::app::load_icon_sized(&path, px),
                };
                if let Some(img) = img {
                    let tex = crate::textures::kept(
                        ctx,
                        format!("{path}#{px}"),
                        img,
                        egui::TextureOptions::LINEAR,
                    );
                    fl.icons.insert(path, tex);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn builtin_parser(file: &str) -> Parser {
        Parser::from_xml(builtin(file).unwrap()).unwrap()
    }

    fn names(file: &str, text: &str) -> Vec<(String, String)> {
        builtin_parser(file)
            .parse(text)
            .into_iter()
            .map(|f| (f.class, f.name))
            .collect()
    }

    fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn every_builtin_rule_loads_and_compiles() {
        for (name, text) in crate::resources::FUNCTION_LISTS {
            if *name == "overrideMap.xml" {
                assert!(parse_override_map(text).is_some());
                continue;
            }
            let p = Parser::from_xml(text).unwrap_or_else(|| panic!("{name}: no parser"));
            assert!(!p.id.is_empty());
            let check = |what: &str, re: &Option<Regex>| {
                assert!(re.is_some(), "{name}: {what} does not compile");
            };
            let check_rule = |f: &FunctionRule| {
                check("function mainExpr", &f.main);
                f.names.iter().for_each(|r| check("nameExpr", r));
                f.classes.iter().for_each(|r| check("className", r));
            };
            let check_class = |c: &ClassRule| {
                check("classRange mainExpr", &c.main);
                c.class_names.iter().for_each(|r| check("className", r));
                c.methods
                    .names
                    .iter()
                    .for_each(|r| check("funcNameExpr", r));
                check("classRange function", &c.methods.main);
                if let Some((both, open)) = &c.symbols {
                    check("symbols", both);
                    check("openSymbole", open);
                }
            };
            match &p.kind {
                Kind::Function(f) => check_rule(f),
                Kind::Class(c) => check_class(c),
                Kind::Mixed(c, f) => {
                    check_class(c);
                    check_rule(f);
                }
            }
        }
    }

    #[test]
    fn translation() {
        assert_eq!(boost_to_fancy(r"\h+"), r"[\t\p{Zs}]+");
        assert_eq!(boost_to_fancy(r"[\h\w]"), r"[\t\p{Zs}\w]");
        assert_eq!(boost_to_fancy(r"[^[\]]"), r"[^\[\]]");
        assert_eq!(boost_to_fancy(r"[[:alpha:]_]"), r"[[:alpha:]_]");
        assert_eq!(boost_to_fancy("(?x) a # b [\n c"), "(?x) a \n c");
        assert_eq!(boost_to_fancy(r"(?(?=a)ab|c)"), r"(?:(?=a)ab|(?!a)c)");
        assert_eq!(boost_to_fancy(r"(?'n'a)\k'n'"), r"(?<n>a)\k<n>");
        assert_eq!(
            boost_to_fancy(r"(a(?1)?b)"),
            r"(a(?:a(?:a(?:a(?:a[^\s\S]?b)?b)?b)?b)?b)"
        );
        assert_eq!(boost_to_fancy(r"(?'s'x)(?&s)"), r"(?<s>x)(?:x)");
        let re = compile(r"(?x)\{- (?> [^{-] | \{(?!-) | -(?!\}) | (?R) )* -\}").unwrap();
        assert_eq!(
            re.find("a {- x {- y -} z -} b").unwrap().unwrap().as_str(),
            "{- x {- y -} z -}"
        );
    }

    #[test]
    fn scintilla_search() {
        // case insensitive, `.` over lines, `^` at lines, empty matches skipped
        let re = compile("^fn .x").unwrap();
        assert_eq!(search(&re, "a\nFN \nx", 0, 7), Some((2, 7)));
        let empty = compile("a*").unwrap();
        assert_eq!(search(&empty, "bba", 0, 3), Some((2, 3)));
        // nothing after the end is seen; lookbehind sees before the start
        let re = compile(r"(?<=x)ab$").unwrap();
        assert_eq!(search(&re, "xabc", 1, 3), Some((1, 3)));
        assert_eq!(search(&re, "xabc", 1, 4), None);
        // a CRLF is one line break; `.` stops before it with (?-s)
        let re = compile(r"(?-s)^b.*$").unwrap();
        assert_eq!(search(&re, "a\r\nbc\r\nd", 0, 9), Some((3, 5)));
    }

    #[test]
    fn rule_files_keep_line_breaks() {
        let xml = "<NotepadPlus><functionList><parser id=\"t\" commentExpr=\"(?x) a # one\n| b\">\
                   <function mainExpr=\"x\"/></parser></functionList></NotepadPlus>";
        let p = Parser::from_xml(xml).unwrap();
        let re = p.comment.unwrap();
        assert!(re.is_match("b").unwrap());
    }

    #[test]
    fn c_functions() {
        let text = "/* int no(void) { } */\nint main(int argc, char **argv)\n{\n  if (x) {\n  }\n  return foo(1);\n}\n\nstatic void helper(void) {\n}\n// void gone() {}\n";
        assert_eq!(
            names("c.xml", text),
            pairs(&[("", "main(int argc, char **argv)"), ("", "helper(void)")])
        );
    }

    #[test]
    fn cpp_classes_and_functions() {
        let text = "class Point {\npublic:\n  int x() const {\n    return 1;\n  }\n  void move(int d) {\n  }\n};\n\nvoid Point::draw()\n{\n}\n\nint main()\n{\n}\n";
        let found = names("cpp.xml", text);
        assert_eq!(
            found,
            pairs(&[
                ("Point", "x"),
                ("Point", "move"),
                ("Point", "draw"),
                ("", "main")
            ])
        );
    }

    #[test]
    fn python_classes() {
        let text = "def top(a):\n    pass\n\nclass Shape(object):\n    def area(self):\n        return 0\n\n    def name(self):\n        pass\n\ndef last():\n    pass\n";
        let found = names("python.xml", text);
        assert!(found.contains(&("".into(), "top(a)".into())), "{found:?}");
        assert!(
            found.contains(&("Shape".into(), "area(self)".into())),
            "{found:?}"
        );
        assert!(
            found.contains(&("Shape".into(), "name(self)".into())),
            "{found:?}"
        );
        assert!(found.contains(&("".into(), "last()".into())), "{found:?}");
    }

    #[test]
    fn ini_sections() {
        // the last section ends the document: Notepad++ leaves it out
        assert_eq!(
            names("ini.xml", "[core]\nx=1\n; [no]\n[ui]\ny=2\n"),
            pairs(&[("", "core"), ("", "ui")])
        );
    }

    #[test]
    fn rule_files_by_language() {
        let mut p = Parsers::with_dir(std::env::temp_dir().join("notepadex-no-such-dir"));
        let lang = |t| {
            nex_core::lang::LANGUAGES
                .iter()
                .find(|l| l.lang_type == t)
                .unwrap()
        };
        use nex_core::LangType;
        assert_eq!(p.rule_file(lang(LangType::CPP)).as_deref(), Some("cpp.xml"));
        assert_eq!(
            p.rule_file(lang(LangType::JS_EMBEDDED)).as_deref(),
            Some("javascript.js.xml")
        );
        assert!(p.parser(lang(LangType::CPP)).is_some());
        assert!(p.parser(lang(LangType::TEXT)).is_none());
        // UDLs through overrideMap.xml
        let udl = crate::udl::language("NppExec");
        assert_eq!(p.rule_file(udl).as_deref(), Some("nppexec.xml"));
        assert!(p.parser(udl).is_some());
        assert!(p.rule_file(crate::udl::language("Nothing")).is_none());
    }

    #[test]
    fn user_rules_come_first() {
        let dir = std::env::temp_dir().join(format!("notepadex-fl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("overrideMap.xml"),
            "<NotepadPlus><functionList><associationMap><association id=\"mine.xml\" langID=\"2\"/></associationMap></functionList></NotepadPlus>",
        )
        .unwrap();
        std::fs::write(
            dir.join("mine.xml"),
            "<NotepadPlus><functionList><parser id=\"mine\"><function mainExpr=\"^@\\w+\"/></parser></functionList></NotepadPlus>",
        )
        .unwrap();
        let mut p = Parsers::with_dir(dir.clone());
        let c = nex_core::lang::LANGUAGES
            .iter()
            .find(|l| l.lang_type == nex_core::LangType::C)
            .unwrap();
        let parser = p.parser(c).unwrap();
        assert_eq!(parser.id, "mine");
        let found: Vec<_> = parser
            .parse("@one\n@two\nx")
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert_eq!(found, ["@one", "@two"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Notepad++'s own unit tests (`PowerEditor/Test/FunctionList`): the
    /// list exported for each `unitTest` file is the one Notepad++ exports.
    #[test]
    fn notepad_plus_plus_unit_tests() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/functionList");
        // the rules Notepad++'s tests add (filesForTesting: a UDL's parser)
        let rules = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/functionList-rules");
        let mut parsers = Parsers::with_dir(rules);
        let mut dirs = Vec::new();
        for e in std::fs::read_dir(&root).unwrap() {
            let dir = e.unwrap().path();
            if !dir.is_dir() {
                continue;
            }
            let lang = dir.file_name().unwrap().to_string_lossy().to_string();
            dirs.push((dir.clone(), lang.clone()));
            for sub in std::fs::read_dir(&dir).unwrap() {
                let sub = sub.unwrap().path();
                if sub.is_dir() {
                    dirs.push((sub, lang.clone()));
                }
            }
        }
        dirs.sort();
        let mut failed = Vec::new();
        let mut checked = 0;
        for (dir, lang) in dirs {
            let (Ok(text), Ok(expected)) = (
                std::fs::read(dir.join("unitTest")),
                std::fs::read_to_string(dir.join("unitTest.expected.result")),
            ) else {
                continue;
            };
            let language = match lang.strip_prefix("udl-") {
                Some(udl) => crate::udl::language(udl),
                None => match nex_core::lang::LANGUAGES.iter().find(|l| l.name == lang) {
                    Some(l) => l,
                    None => panic!("no language {lang}"),
                },
            };
            // Notepad++'s tests run on Windows, where git checks the files
            // out with CRLF line breaks
            let text = String::from_utf8_lossy(&text)
                .replace("\r\n", "\n")
                .replace('\n', "\r\n");
            let found = parsers
                .parser(language)
                .map(|p| p.parse(&text))
                .unwrap_or_default();
            let got = to_json("unitTest", &found).replace(r"\r\n", r"\n");
            let expected = expected.trim_end().replace(r"\r\n", r"\n");
            checked += 1;
            if got != expected {
                failed.push(format!(
                    "{}:\n  expected {expected}\n  got      {got}",
                    dir.display()
                ));
            }
        }
        assert!(checked >= 40, "{checked} tests found");
        assert!(
            failed.is_empty(),
            "{} of {checked} differ:\n{}",
            failed.len(),
            failed.join("\n")
        );
    }

    #[test]
    fn json_export() {
        let f = |class: &str, name: &str| Found {
            name: name.into(),
            class: class.into(),
            pos: Some(0),
            class_pos: None,
        };
        assert_eq!(
            to_json("a.cpp", &[f("P", "x"), f("", "main"), f("P", "y")]),
            r#"{"leaves":["main"],"nodes":[{"leaves":["x","y"],"name":"P"}],"root":"a.cpp"}"#
        );
    }
}
