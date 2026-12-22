//! The YAML front matter of notes, read and edited in place.
//!
//! The front matter is the block between two `---` lines at the top of a
//! note. [`read`] finds each property and the lines it takes; [`set`],
//! [`remove`], [`rename`] and [`shift`] return the smallest [`Edit`] of
//! the text that makes the change, so that comments, the order of the
//! other properties and their spelling stay as they were written.
//!
//! What a note's properties normally hold is understood: texts, numbers,
//! dates, `true`/`false`, `[a, b]` lists and `- item` lists. Anything else
//! (nested maps, anchors) is kept as [`Shape::Raw`] and never rewritten.

use std::ops::Range;

/// What a property holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shape {
    /// `key:` with nothing after it.
    Empty,
    /// One value. `quoted` is a text whatever it looks like (`"5"`).
    Scalar { text: String, quoted: bool },
    /// `[a, b]`, or `- a` lines.
    List(Vec<String>),
    /// YAML that is not edited here: its source, and its text when it is
    /// a `|` or `>` block.
    Raw {
        source: String,
        text: Option<String>,
    },
}

impl Shape {
    pub fn text(text: impl Into<String>) -> Shape {
        Shape::Scalar {
            text: text.into(),
            quoted: false,
        }
    }

    /// The values, whatever the shape.
    pub fn values(&self) -> Vec<String> {
        match self {
            Shape::Empty => Vec::new(),
            Shape::Scalar { text, .. } => vec![text.clone()],
            Shape::List(l) => l.clone(),
            Shape::Raw { text, .. } => text.iter().cloned().collect(),
        }
    }
}

/// A property and the lines of the text it takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub key: String,
    pub lines: Range<usize>,
    pub shape: Shape,
}

/// The front matter of a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Front {
    pub entries: Vec<Entry>,
    /// The line of the closing `---`.
    pub close: usize,
}

/// A change of a text: the bytes `start..end` become `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

impl Edit {
    #[cfg(test)]
    pub fn apply(&self, text: &str) -> String {
        format!("{}{}{}", &text[..self.start], self.text, &text[self.end..])
    }
}

/// Whether two property names are the same one: case does not count, and
/// a space is as good as a `-` (as in Dataview).
pub fn same_key(a: &str, b: &str) -> bool {
    let norm = |s: &str| -> Vec<char> {
        s.trim()
            .chars()
            .flat_map(char::to_lowercase)
            .map(|c| if c == ' ' { '-' } else { c })
            .collect()
    };
    a.eq_ignore_ascii_case(b) || norm(a) == norm(b)
}

// ----- reading ---------------------------------------------------------------

/// The front matter of `text`. None when it does not start with a `---`
/// line that is closed by another (or by `...`).
pub fn read(text: &str) -> Option<Front> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut body: Vec<&str> = Vec::new();
    let mut close = None;
    for (i, l) in lines.enumerate() {
        let t = l.trim_end();
        if t == "---" || t == "..." {
            close = Some(i + 1);
            break;
        }
        body.push(l);
    }
    let close = close?;
    let mut entries = Vec::new();
    let mut i = 0;
    while i < body.len() {
        let Some((key, value)) = key_line(body[i]) else {
            i += 1;
            continue;
        };
        // the lines that go with it: indented, or `- item`
        let mut end = i + 1;
        let mut j = i + 1;
        while j < body.len() {
            let l = body[j];
            let t = l.trim();
            let item = t == "-" || t.starts_with("- ");
            if t.is_empty() {
                j += 1;
                continue;
            }
            if !(l.starts_with([' ', '\t']) || item) {
                break;
            }
            j += 1;
            end = j;
        }
        entries.push(Entry {
            key,
            lines: i + 1..end + 1,
            shape: shape_of(value, &body[i + 1..end]),
        });
        i = end;
    }
    Some(Front { entries, close })
}

/// `key: value` of an unindented line.
fn key_line(line: &str) -> Option<(String, &str)> {
    if line.starts_with([' ', '\t', '#', '-', '{', '[']) {
        return None;
    }
    let line = line.trim_end();
    // "quoted key": value
    for q in ['"', '\''] {
        if let Some(rest) = line.strip_prefix(q) {
            let end = rest.find(q)?;
            let value = rest[end + 1..].trim_start().strip_prefix(':')?;
            return Some((rest[..end].to_string(), value.trim()));
        }
    }
    let at = line
        .char_indices()
        .find(|&(i, c)| c == ':' && line[i + 1..].chars().next().is_none_or(char::is_whitespace))
        .map(|(i, _)| i)
        // `key:value`, which is no YAML but often written
        .or_else(|| line.find(':'))?;
    let key = line[..at].trim();
    (!key.is_empty()).then(|| (key.to_string(), line[at + 1..].trim()))
}

/// Where a comment (` # …`) after an unquoted value starts.
fn comment_at(v: &str) -> Option<usize> {
    if v.starts_with('#') {
        return Some(0);
    }
    let mut quote = None;
    let mut before = ' ';
    for (i, c) in v.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            // an apostrophe inside a word opens nothing
            None if (c == '"' || c == '\'') && !before.is_alphanumeric() => quote = Some(c),
            None if c == '#' && before.is_whitespace() => return Some(i),
            None => {}
        }
        before = c;
    }
    None
}

fn without_comment(v: &str) -> &str {
    match comment_at(v) {
        Some(i) => v[..i].trim(),
        None => v.trim(),
    }
}

/// A scalar without its quotes, and whether it had some.
pub fn unquote(v: &str) -> (String, bool) {
    let v = without_comment(v);
    if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
        return (v[1..v.len() - 1].replace("''", "'"), true);
    }
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        let mut out = String::new();
        let mut chars = v[1..v.len() - 1].chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(c @ ('"' | '\\' | '/')) => out.push(c),
                // a Windows path in quotes, say: kept as it is
                Some(c) => {
                    out.push('\\');
                    out.push(c);
                }
                None => out.push('\\'),
            }
        }
        return (out, true);
    }
    (v.to_string(), false)
}

/// The items of `a, "b, c", [[d]]`: split at the commas outside quotes
/// and brackets.
pub fn split_items(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote = None;
    let mut depth = 0i32;
    for c in s.chars() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' if cur.trim().is_empty() => quote = Some(c),
                '[' | '{' => depth += 1,
                ']' | '}' => depth -= 1,
                ',' if depth <= 0 => {
                    out.push(std::mem::take(&mut cur));
                    continue;
                }
                _ => {}
            },
        }
        cur.push(c);
    }
    out.push(cur);
    out.iter()
        .map(|i| unquote(i).0)
        .filter(|i| !i.is_empty())
        .collect()
}

/// `[[Note]]` alone: a link, which YAML would read as a list in a list.
fn is_link(v: &str) -> bool {
    v.starts_with("[[") && v.find("]]") == Some(v.len().saturating_sub(2))
}

fn shape_of(value: &str, more: &[&str]) -> Shape {
    let v = without_comment(value);
    let raw = |text: Option<String>| {
        let mut source = value.to_string();
        for l in more {
            source.push('\n');
            source.push_str(l);
        }
        Shape::Raw { source, text }
    };
    // `|` and `>` blocks
    if let Some(style) = v.chars().next().filter(|c| "|>".contains(*c)) {
        if v[1..]
            .chars()
            .all(|c| c.is_ascii_digit() || "+-".contains(c))
        {
            let indent = more
                .iter()
                .filter(|l| !l.trim().is_empty())
                .map(|l| l.len() - l.trim_start().len())
                .min()
                .unwrap_or(0);
            let lines: Vec<&str> = more
                .iter()
                .map(|l| l.get(indent..).unwrap_or("").trim_end())
                .collect();
            let text = lines.join(if style == '|' { "\n" } else { " " });
            return raw(Some(text));
        }
    }
    let content: Vec<&str> = more
        .iter()
        .copied()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .collect();
    if content.is_empty() {
        if v.is_empty() || v == "~" || v == "null" {
            return Shape::Empty;
        }
        if is_link(v) {
            return Shape::text(v);
        }
        if let Some(open) = v.strip_prefix('[') {
            return match open.strip_suffix(']') {
                Some(inner) => Shape::List(split_items(inner)),
                None => raw(None),
            };
        }
        if v.starts_with(['{', '&', '*', '!']) {
            return raw(None);
        }
        let (text, quoted) = unquote(v);
        return Shape::Scalar { text, quoted };
    }
    // `- item` lines, all of one indent and one line each
    let indent = content[0].len() - content[0].trim_start().len();
    let items: Option<Vec<&str>> = content
        .iter()
        .map(|l| {
            let t = l.trim_start();
            (l.len() - t.len() == indent).then_some(())?;
            t.strip_prefix("- ")
                .or_else(|| (t.trim_end() == "-").then_some(""))
        })
        .collect();
    match items {
        Some(items) if v.is_empty() => {
            let nested = |i: &&str| {
                let i = i.trim();
                !is_link(i)
                    && (i.starts_with(['{', '[', '&', '*', '!', '|', '>'])
                        || i.starts_with("- ")
                        || (!i.starts_with(['"', '\'']) && i.contains(": ")))
            };
            if items.iter().any(nested) {
                return raw(None);
            }
            Shape::List(
                items
                    .iter()
                    .map(|i| unquote(i).0)
                    .filter(|i| !i.is_empty())
                    .collect(),
            )
        }
        _ => raw(None),
    }
}

// ----- writing ---------------------------------------------------------------

/// Whether `s` written without quotes means something else in YAML than
/// the text itself.
fn needs_quotes(s: &str, in_flow: bool) -> bool {
    s.is_empty()
        || s != s.trim()
        || s.contains(['\n', '\t', '\r'])
        || s.contains(": ")
        || s.ends_with(':')
        || s.contains(" #")
        || s.starts_with([
            '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`', '[', ']', '{', '}', ',',
        ])
        || s.starts_with("- ")
        || s.starts_with("? ")
        || matches!(s, "-" | "?" | "~" | "---" | "...")
        || (in_flow && s.contains([',', '[', ']', '{', '}']))
}

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn scalar(s: &str, quoted: bool, in_flow: bool) -> String {
    if quoted || needs_quotes(s, in_flow) {
        quote(s)
    } else {
        s.to_string()
    }
}

fn write_key(key: &str) -> String {
    if needs_quotes(key, false) || key.contains(':') {
        quote(key)
    } else {
        key.to_string()
    }
}

/// The lines of a property.
fn write(key: &str, shape: &Shape, flow: bool, indent: &str, eol: &str) -> String {
    let key = write_key(key);
    match shape {
        Shape::Empty => format!("{key}:{eol}"),
        Shape::Scalar { text, quoted } => {
            format!("{key}: {}{eol}", scalar(text, *quoted, false))
        }
        Shape::List(items) if flow || items.is_empty() => {
            let items: Vec<String> = items.iter().map(|i| scalar(i, false, true)).collect();
            format!("{key}: [{}]{eol}", items.join(", "))
        }
        Shape::List(items) => {
            let mut out = format!("{key}:{eol}");
            for i in items {
                out.push_str(&format!("{indent}- {}{eol}", scalar(i, false, false)));
            }
            out
        }
        Shape::Raw { source, .. } => {
            format!("{key}: {}{eol}", source.replace('\n', eol))
        }
    }
}

/// The byte each line of `text` starts at, and the end of the text.
fn line_starts(text: &str) -> Vec<usize> {
    let mut out = vec![0];
    out.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    out.push(text.len());
    out
}

fn eol_of(text: &str) -> &'static str {
    match text.find('\n') {
        Some(i) if text[..i].ends_with('\r') => "\r\n",
        _ => "\n",
    }
}

/// Sets property `key` to `shape`, adding it (and the front matter) when
/// the note does not have it. None when it already is that, or when it
/// holds YAML that is not edited here.
pub fn set(text: &str, key: &str, shape: &Shape) -> Option<Edit> {
    let eol = eol_of(text);
    let starts = line_starts(text);
    let Some(front) = read(text) else {
        let at = if text.starts_with('\u{feff}') { 3 } else { 0 };
        return Some(Edit {
            start: at,
            end: at,
            text: format!("---{eol}{}---{eol}", write(key, shape, false, "  ", eol)),
        });
    };
    let Some(e) = front.entries.iter().find(|e| same_key(&e.key, key)) else {
        let at = starts[front.close];
        return Some(Edit {
            start: at,
            end: at,
            text: write(key, shape, false, "  ", eol),
        });
    };
    if e.shape == *shape || matches!(e.shape, Shape::Raw { .. }) {
        return None;
    }
    let (start, end) = (starts[e.lines.start], starts[e.lines.end]);
    let old = &text[start..end];
    let mut lines = old.lines();
    let first = lines.next().unwrap_or("");
    // a list keeps the way it was written
    let flow = matches!(e.shape, Shape::List(_)) && first.trim_end().ends_with(']');
    let indent = lines
        .find(|l| l.trim_start().starts_with('-'))
        .map_or("  ", |l| &l[..l.len() - l.trim_start().len()]);
    let mut new = write(&e.key, shape, flow, indent, eol);
    // and its comment
    if let Some((_, value)) = key_line(first) {
        if let Some(c) = comment_at(value) {
            let line_end = new.find(eol).unwrap_or(new.len());
            new.insert_str(line_end, &format!(" {}", value[c..].trim_end()));
        }
    }
    Some(Edit {
        start,
        end,
        text: new,
    })
}

/// Takes property `key` out; the front matter goes with its last one.
pub fn remove(text: &str, key: &str) -> Option<Edit> {
    let front = read(text)?;
    let starts = line_starts(text);
    let e = front.entries.iter().find(|e| same_key(&e.key, key))?;
    let mut range = starts[e.lines.start]..starts[e.lines.end];
    let rest = text[starts[1]..range.start].trim().is_empty()
        && text[range.end..starts[front.close]].trim().is_empty();
    if front.entries.len() == 1 && rest {
        let bom = if text.starts_with('\u{feff}') { 3 } else { 0 };
        range = bom..starts[front.close + 1];
    }
    Some(Edit {
        start: range.start,
        end: range.end,
        text: String::new(),
    })
}

/// Gives property `key` another name. None when there is no such property
/// or another one already has the name.
pub fn rename(text: &str, key: &str, new: &str) -> Option<Edit> {
    let new = new.trim();
    let front = read(text)?;
    let at = front.entries.iter().position(|e| same_key(&e.key, key))?;
    let taken = front
        .entries
        .iter()
        .enumerate()
        .any(|(i, e)| i != at && same_key(&e.key, new));
    let old = &front.entries[at];
    if new.is_empty() || taken || old.key == new {
        return None;
    }
    let start = line_starts(text)[old.lines.start];
    let line = text[start..].lines().next()?;
    let len = match line.chars().next()? {
        q @ ('"' | '\'') => line[1..].find(q)? + 2,
        _ => old.key.len(),
    };
    Some(Edit {
        start,
        end: start + len,
        text: write_key(new),
    })
}

/// Swaps property `key` with the one before it (`up`) or after it.
pub fn shift(text: &str, key: &str, up: bool) -> Option<Edit> {
    let front = read(text)?;
    let starts = line_starts(text);
    let i = front.entries.iter().position(|e| same_key(&e.key, key))?;
    let first = if up { i.checked_sub(1)? } else { i };
    let (a, b) = (front.entries.get(first)?, front.entries.get(first + 1)?);
    let (a0, a1) = (starts[a.lines.start], starts[a.lines.end]);
    let (b0, b1) = (starts[b.lines.start], starts[b.lines.end]);
    Some(Edit {
        start: a0,
        end: b1,
        text: format!("{}{}{}", &text[b0..b1], &text[a1..b0], &text[a0..a1]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = "---\ntitle: \"Plan: one\"\nstatus: draft # for now\ntags: [a, \"b, c\"]\naliases:\n- Plan\n- 'It''s'\nauthor: [[Ada]]\nnested:\n  a: 1\nabout: |\n  two\n  lines\nn: \"5\"\nempty:\n---\nBody\n";

    fn shape(text: &str, key: &str) -> Shape {
        let f = read(text).unwrap();
        f.entries
            .into_iter()
            .find(|e| e.key == key)
            .unwrap_or_else(|| panic!("no {key}"))
            .shape
    }

    #[test]
    fn reads_shapes() {
        let q = |t: &str| Shape::Scalar {
            text: t.into(),
            quoted: true,
        };
        let l = |v: &[&str]| Shape::List(v.iter().map(|s| s.to_string()).collect());
        assert_eq!(shape(NOTE, "title"), q("Plan: one"));
        assert_eq!(shape(NOTE, "status"), Shape::text("draft"));
        assert_eq!(shape(NOTE, "tags"), l(&["a", "b, c"]));
        assert_eq!(shape(NOTE, "aliases"), l(&["Plan", "It's"]));
        assert_eq!(shape(NOTE, "author"), Shape::text("[[Ada]]"));
        assert!(matches!(
            shape(NOTE, "nested"),
            Shape::Raw { text: None, .. }
        ));
        assert_eq!(shape(NOTE, "about").values(), ["two\nlines"]);
        assert_eq!(shape(NOTE, "n"), q("5"));
        assert_eq!(shape(NOTE, "empty"), Shape::Empty);
        assert_eq!(read(NOTE).unwrap().close, 15);
        assert!(read("no\n---\n").is_none());
        assert!(read("---\nnever: closed\n").is_none());
        // a time and a web address are values, not keys
        let t = "---\nurl: https://a.b/c#d\nat: 10:30\n---\n";
        assert_eq!(shape(t, "url"), Shape::text("https://a.b/c#d"));
        assert_eq!(shape(t, "at"), Shape::text("10:30"));
        let t = "---\nitems:\n  - name: x\n---\n";
        assert!(matches!(shape(t, "items"), Shape::Raw { .. }));
    }

    #[test]
    fn sets_only_what_changes() {
        let set = |t: &str, k: &str, s: Shape| set(t, k, &s).map(|e| e.apply(t));
        let out = set(NOTE, "Status", Shape::text("done")).unwrap();
        assert_eq!(out, NOTE.replace("draft # for now", "done # for now"));
        // lists keep their style
        let l = |v: &[&str]| Shape::List(v.iter().map(|s| s.to_string()).collect());
        let out = set(NOTE, "tags", l(&["a", "x, y"])).unwrap();
        assert_eq!(out, NOTE.replace("\"b, c\"", "\"x, y\""));
        let out = set(NOTE, "aliases", l(&["Plan"])).unwrap();
        assert_eq!(out, NOTE.replace("- 'It''s'\n", ""));
        // nothing to do, and nothing done to what is not understood
        assert_eq!(set(NOTE, "status", Shape::text("draft")), None);
        assert_eq!(set(NOTE, "nested", Shape::text("x")), None);
        // new properties, and new front matter
        let out = set(NOTE, "due", Shape::text("2027-01-01")).unwrap();
        assert_eq!(out, NOTE.replace("empty:\n", "empty:\ndue: 2027-01-01\n"));
        assert_eq!(
            set("# A\r\n", "tags", l(&["x"])).unwrap(),
            "---\r\ntags:\r\n  - x\r\n---\r\n# A\r\n"
        );
        assert_eq!(
            set("\u{feff}hi", "a", Shape::text("[[B]]")).unwrap(),
            "\u{feff}---\na: \"[[B]]\"\n---\nhi"
        );
    }

    #[test]
    fn written_values_read_back() {
        for v in [
            "plain",
            "a: b",
            "x #y",
            "#tag",
            "[[Note]]",
            "say \"hi\"",
            "C:\\new",
            "- dash",
            "it's",
            "two\nlines",
            "@me",
            "ends:",
            "žluťoučký",
        ] {
            let t = set("x", "k", &Shape::text(v)).unwrap().apply("x");
            assert_eq!(shape(&t, "k").values(), [v], "{t}");
            let list = Shape::List(vec![v.into(), "b".into()]);
            let t = set("x", "k", &list).unwrap().apply("x");
            assert_eq!(shape(&t, "k"), list, "{t}");
            let t = "---\nk: [z]\n---\n";
            let t = set(t, "k", &list).unwrap().apply(t);
            assert_eq!(shape(&t, "k"), list, "{t}");
        }
    }

    #[test]
    fn removes_renames_and_moves() {
        let t = "---\na: 1\n# note\n\"b c\":\n  - x\nd: 2\n---\nBody";
        assert_eq!(
            remove(t, "b c").unwrap().apply(t),
            "---\na: 1\n# note\nd: 2\n---\nBody"
        );
        assert_eq!(
            rename(t, "b c", "e").unwrap().apply(t),
            t.replace("\"b c\"", "e")
        );
        assert_eq!(rename(t, "a", "D"), None);
        assert_eq!(
            shift(t, "d", true).unwrap().apply(t),
            "---\na: 1\n# note\nd: 2\n\"b c\":\n  - x\n---\nBody"
        );
        assert_eq!(shift(t, "a", true), None);
        assert_eq!(shift(t, "d", false), None);
        let one = "---\na: 1\n---\nBody";
        assert_eq!(remove(one, "a").unwrap().apply(one), "Body");
        // closed at the very end of the text
        let bare = "---\na: 1\n---";
        assert_eq!(remove(bare, "a").unwrap().apply(bare), "");
    }
}
