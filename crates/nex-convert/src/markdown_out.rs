//! Writes Markdown: GitHub's, with the math, diagrams, footnotes and
//! definition lists the Markdown Preview shows.

use crate::{plain, Align, Block, Document, Inline, Item, Style, Table};
use std::collections::{HashMap, HashSet};
use unicode_width::UnicodeWidthStr;

pub fn write(doc: &Document) -> String {
    let mut w = Writer::default();
    w.places(doc);
    let mut out = front_matter(doc);
    out.push_str(&w.blocks(&doc.blocks));
    for (label, blocks) in &doc.notes {
        let label = w.note(label);
        let text = indent(&w.blocks(blocks), "    ");
        out.push_str(&format!("\n\n[^{label}]: {}", text.trim_start()));
    }
    let mut out = out.trim().to_string();
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

fn front_matter(doc: &Document) -> String {
    let m = &doc.meta;
    let mut s = String::new();
    let quoted = |v: &str| {
        let plain = v
            .chars()
            .all(|c| c.is_alphanumeric() || " .,()/-'’–—_+".contains(c))
            && v.starts_with(char::is_alphanumeric)
            && !matches!(v, "true" | "false" | "null" | "yes" | "no");
        if plain {
            v.to_string()
        } else {
            let v = v.replace('\\', "\\\\").replace('"', "\\\"");
            format!("\"{}\"", v.replace(['\n', '\r'], " "))
        }
    };
    let mut line = |k: &str, v: &str| s.push_str(&format!("{k}: {}\n", quoted(v)));
    if let Some(t) = &m.title {
        line("title", t);
    }
    if let [a] = m.authors.as_slice() {
        line("author", a);
    }
    for (k, v) in [
        ("date", &m.date),
        ("lang", &m.language),
        ("description", &m.description),
        ("cover", &m.cover),
    ] {
        if let Some(v) = v {
            line(k, v);
        }
    }
    if m.authors.len() > 1 {
        s.push_str("author:\n");
        for a in &m.authors {
            s.push_str(&format!("  - {}\n", quoted(a)));
        }
    }
    if s.is_empty() {
        s
    } else {
        format!("---\n{s}---\n\n")
    }
}

#[derive(Default)]
struct Writer {
    /// Where a link to a place in the document goes: the heading there.
    places: HashMap<String, String>,
    /// The places that are not headings, but that links lead to.
    anchors: HashSet<String>,
    notes: HashMap<String, String>,
    in_table: bool,
}

/// `s` with every line after the first set in by `by`.
fn indent(s: &str, by: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, l) in s.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
            if !l.is_empty() {
                out.push_str(by);
            }
        }
        out.push_str(l);
    }
    out
}

/// The longest run of `c` in `s`.
fn longest_run(s: &str, c: char) -> usize {
    s.split(|x| x != c).map(str::len).max().unwrap_or(0)
}

impl Writer {
    fn places(&mut self, doc: &Document) {
        let mut doc = doc.clone();
        let mut old = Vec::new();
        fn ids(blocks: &mut [Block], old: &mut Vec<Vec<String>>) {
            for b in blocks {
                match b {
                    Block::Heading { id, text, .. } => {
                        let mut names = vec![std::mem::take(id)];
                        names.extend(text.iter().filter_map(|i| match i {
                            Inline::Anchor(a) => Some(a.clone()),
                            _ => None,
                        }));
                        old.push(names);
                    }
                    Block::Quote { blocks, .. } | Block::Center(blocks) => ids(blocks, old),
                    Block::List { items, .. } => {
                        items.iter_mut().for_each(|i| ids(&mut i.blocks, old))
                    }
                    _ => {}
                }
            }
        }
        ids(&mut doc.blocks, &mut old);
        doc.name_headings();
        let mut new = Vec::new();
        ids(&mut doc.blocks, &mut new);
        for (old, new) in old.into_iter().zip(new) {
            for o in old {
                if !o.is_empty() {
                    self.places.entry(o).or_insert(new[0].clone());
                }
            }
        }
        fn links(v: &[Inline], out: &mut HashSet<String>) {
            for i in v {
                if let Inline::Link { url, .. } = i {
                    out.extend(url.strip_prefix('#').map(str::to_string));
                }
            }
        }
        let mut wanted = HashSet::new();
        doc.each_inlines(&mut |v| links(v, &mut wanted));
        wanted.retain(|w| !self.places.contains_key(w));
        self.anchors = wanted;
        let numbers = doc.notes.iter().all(|(n, _)| {
            !n.is_empty()
                && n.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
                && n.len() < 24
                && !n.starts_with("user-content-")
        });
        for (i, (n, _)) in doc.notes.iter().enumerate() {
            let label = if numbers {
                n.clone()
            } else {
                (i + 1).to_string()
            };
            self.notes.insert(n.clone(), label);
        }
    }

    fn note(&self, label: &str) -> String {
        self.notes
            .get(label)
            .cloned()
            .unwrap_or_else(|| label.to_string())
    }

    fn blocks(&self, blocks: &[Block]) -> String {
        let mut out = String::new();
        for (i, b) in blocks.iter().enumerate() {
            let s = self.block(b);
            if s.is_empty() {
                continue;
            }
            if !out.is_empty() {
                out.push_str("\n\n");
                // two lists after each other would be one
                if let (Some(Block::List { start: a, .. }), Block::List { start: b, .. }) =
                    (i.checked_sub(1).map(|i| &blocks[i]), b)
                {
                    if a.is_some() == b.is_some() {
                        out.push_str("<!-- -->\n\n");
                    }
                }
            }
            out.push_str(&s);
        }
        out
    }

    fn block(&self, b: &Block) -> String {
        match b {
            Block::Heading { level, text, .. } => {
                let text: Vec<Inline> = text
                    .iter()
                    .filter(|i| !matches!(i, Inline::Anchor(_)))
                    .map(|i| match i {
                        Inline::Break => Inline::Text(" ".into()),
                        i => i.clone(),
                    })
                    .collect();
                // "# **Title**": a heading is bold as it is
                let text = match text.as_slice() {
                    [Inline::Style(Style::Strong, v)] => v.clone(),
                    _ => text,
                };
                let mut t = self.inlines(&text);
                if t.ends_with('#') {
                    t.insert(t.len() - 1, '\\');
                }
                format!("{} {t}", "#".repeat((*level).clamp(1, 6) as usize))
            }
            Block::Para(v) => {
                let s = self.inlines(v);
                s.split('\n').map(line_start).collect::<Vec<_>>().join("\n")
            }
            Block::Code { lang, text } => {
                let fence = "`".repeat((longest_run(text, '`') + 1).max(3));
                format!("{fence}{lang}\n{text}\n{fence}")
            }
            Block::Diagram(text) => {
                let fence = "`".repeat((longest_run(text, '`') + 1).max(3));
                format!("{fence}mermaid\n{text}\n{fence}")
            }
            Block::Math(tex) => {
                let tex: Vec<&str> = tex.lines().filter(|l| !l.trim().is_empty()).collect();
                format!("$$\n{}\n$$", tex.join("\n"))
            }
            Block::Rule => "---".into(),
            Block::Quote { alert, blocks } => {
                let mut s = self.blocks(blocks);
                if let Some(a) = alert {
                    s = format!("[!{}]\n{s}", a.to_uppercase());
                }
                s.split('\n')
                    .map(|l| {
                        if l.is_empty() {
                            ">".to_string()
                        } else {
                            format!("> {l}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            Block::List {
                start,
                tight,
                items,
            } => self.list(*start, *tight, items),
            Block::Table(t) => self.table(t),
            Block::Defs(defs) => {
                let mut out: Vec<String> = Vec::new();
                for (term, texts) in defs {
                    let mut s = line_start(&self.inlines(term).replace('\n', " "));
                    for t in texts {
                        s.push_str(&format!("\n: {}", indent(&self.blocks(t), "  ")));
                    }
                    out.push(s);
                }
                out.join("\n\n")
            }
            Block::Center(b) => self.blocks(b),
        }
    }

    fn list(&self, start: Option<u64>, tight: bool, items: &[Item]) -> String {
        let mut out = String::new();
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                out.push_str(if tight { "\n" } else { "\n\n" });
            }
            let marker = match start {
                Some(n) => format!("{}. ", n + i as u64),
                None => "- ".to_string(),
            };
            let by = " ".repeat(marker.len());
            let mut text = String::new();
            for (j, b) in item.blocks.iter().enumerate() {
                let s = self.block(b);
                if s.is_empty() {
                    continue;
                }
                if !text.is_empty() {
                    let close = tight
                        && matches!(b, Block::List { .. })
                        && matches!(item.blocks[j - 1], Block::Para(_));
                    text.push_str(if close { "\n" } else { "\n\n" });
                }
                text.push_str(&s);
            }
            let task = match item.task {
                Some(true) => "[x] ",
                Some(false) => "[ ] ",
                None => "",
            };
            let line = format!("{marker}{task}{}", indent(&text, &by));
            out.push_str(line.trim_end());
        }
        out
    }

    /// A cell's text on one line.
    fn cell(&self, blocks: &[Block]) -> String {
        let mut lines = Vec::new();
        for b in blocks {
            match b {
                Block::Para(v) | Block::Heading { text: v, .. } => lines.push(self.inlines(v)),
                Block::Code { text, .. } | Block::Diagram(text) => {
                    lines.extend(text.lines().map(code_span))
                }
                Block::Math(tex) => lines.push(math(tex, false)),
                Block::List { start, items, .. } => {
                    for (i, item) in items.iter().enumerate() {
                        let mark = match (item.task, start) {
                            (Some(true), _) => "☑".to_string(),
                            (Some(false), _) => "☐".to_string(),
                            (None, Some(n)) => format!("{}.", n + i as u64),
                            (None, None) => "•".to_string(),
                        };
                        lines.push(format!("{mark} {}", self.cell(&item.blocks)));
                    }
                }
                Block::Quote { blocks, .. } | Block::Center(blocks) => {
                    lines.push(self.cell(blocks))
                }
                Block::Table(t) => {
                    for r in std::iter::once(&t.head).chain(&t.rows) {
                        let cells: Vec<String> = r.iter().map(|c| self.cell(c)).collect();
                        lines.push(cells.join(", "));
                    }
                }
                Block::Defs(defs) => {
                    for (t, d) in defs {
                        let d: Vec<String> = d.iter().map(|d| self.cell(d)).collect();
                        lines.push(format!("{}: {}", self.inlines(t), d.join("; ")));
                    }
                }
                Block::Rule => {}
            }
        }
        lines.retain(|l| !l.trim().is_empty());
        let s = lines.join("<br>");
        let s = s.replace("  \n", "<br>").replace("\\\n", "<br>");
        // a bar ends the cell, in code and math too
        let mut out = String::new();
        let mut escaped = false;
        for c in s.replace('\n', " ").chars() {
            if c == '|' && !escaped {
                out.push('\\');
            }
            escaped = c == '\\' && !escaped;
            out.push(c);
        }
        out
    }

    fn table(&self, t: &Table) -> String {
        let cols = t.columns().max(1);
        let inner = Writer {
            places: self.places.clone(),
            anchors: self.anchors.clone(),
            notes: self.notes.clone(),
            in_table: true,
        };
        let row = |r: &Vec<Vec<Block>>| -> Vec<String> {
            (0..cols)
                .map(|i| r.get(i).map(|c| inner.cell(c)).unwrap_or_default())
                .collect()
        };
        let mut rows = vec![row(&t.head)];
        rows.extend(t.rows.iter().map(row));
        let mut widths: Vec<usize> = (0..cols)
            .map(|i| {
                rows.iter()
                    .map(|r| UnicodeWidthStr::width(r[i].as_str()))
                    .max()
                    .unwrap_or(0)
                    .max(3)
            })
            .collect();
        // wide tables don't fit on a line anyway: no padding
        if widths.iter().sum::<usize>() + 3 * cols > 140 {
            widths = vec![3; cols];
        }
        let align = |i: usize| t.align.get(i).copied().unwrap_or_default();
        let line = |r: &[String]| {
            let mut s = String::from("|");
            for (i, c) in r.iter().enumerate() {
                let pad = widths[i].saturating_sub(UnicodeWidthStr::width(c.as_str()));
                let left = match align(i) {
                    Align::Right => pad,
                    Align::Center => pad / 2,
                    _ => 0,
                };
                s.push_str(&format!(
                    " {}{c}{} |",
                    " ".repeat(left),
                    " ".repeat(pad - left)
                ));
            }
            s
        };
        let mut out = vec![line(&rows[0])];
        let mut dashes = String::from("|");
        for (i, w) in widths.iter().enumerate() {
            let (l, r) = match align(i) {
                Align::None => ("-", "-"),
                Align::Left => (":", "-"),
                Align::Center => (":", ":"),
                Align::Right => ("-", ":"),
            };
            dashes.push_str(&format!(" {l}{}{r} |", "-".repeat(w - 2)));
        }
        out.push(dashes);
        out.extend(rows[1..].iter().map(|r| line(r)));
        out.join("\n")
    }

    fn inlines(&self, v: &[Inline]) -> String {
        let mut out = String::new();
        let dollars =
            plain(v).matches('$').count() > 1 || v.iter().any(|i| matches!(i, Inline::Math { .. }));
        self.put(v, &mut out, dollars, None);
        out
    }

    fn put(&self, v: &[Inline], out: &mut String, dollars: bool, after: Option<char>) {
        for (n, i) in v.iter().enumerate() {
            // the character that comes next, for the markers beside words
            let next = match v.get(n + 1) {
                Some(Inline::Break) => Some('\n'),
                Some(i) => first_char(std::slice::from_ref(i)),
                None => after,
            };
            match i {
                Inline::Text(t) => {
                    let before = out.chars().last();
                    out.push_str(&escape(t, before, next, dollars));
                }
                Inline::Style(s, inner) => {
                    let mut body = String::new();
                    let mark = match s {
                        Style::Strong => "**",
                        Style::Emph => "*",
                        Style::Strike => "~~",
                        _ => "",
                    };
                    self.put(inner, &mut body, dollars, None);
                    let tag = match s {
                        Style::Strong => "strong",
                        Style::Emph => "em",
                        Style::Strike => "del",
                        Style::Under => "u",
                        Style::Sup => "sup",
                        Style::Sub => "sub",
                        Style::Mark => "mark",
                        Style::Kbd => "kbd",
                        // (its text is all there is to a tag)
                        Style::Tag => {
                            out.push_str(&body);
                            continue;
                        }
                    };
                    if !mark.is_empty() && marks_work(out.chars().last(), &body, next) {
                        out.push_str(&format!("{mark}{body}{mark}"));
                    } else {
                        out.push_str(&format!("<{tag}>{body}</{tag}>"));
                    }
                }
                Inline::Code(t) => out.push_str(&code_span(t)),
                Inline::Link { url, title, text } => {
                    let url = match url.strip_prefix('#') {
                        Some(p) => match self.places.get(p) {
                            Some(slug) => format!("#{slug}"),
                            None => url.clone(),
                        },
                        None => url.clone(),
                    };
                    let shown = plain(text);
                    let web = ["http://", "https://", "mailto:"]
                        .iter()
                        .any(|s| url.starts_with(s));
                    if title.is_empty()
                        && web
                        && (shown == url || url.strip_prefix("mailto:") == Some(&shown))
                        && !url.contains([' ', '<', '>'])
                    {
                        out.push_str(&format!("<{shown}>"));
                        continue;
                    }
                    let mut body = String::new();
                    self.put(text, &mut body, dollars, None);
                    out.push_str(&format!("[{body}]({})", destination(&url, title)));
                }
                Inline::Image(i) => {
                    let alt = escape(&i.alt.replace('\n', " "), None, None, dollars);
                    if let Some(w) = i.width.filter(|_| !self.in_table) {
                        out.push_str(&format!(
                            "<img src=\"{}\" alt=\"{}\" width=\"{}\">",
                            crate::attr_esc(&i.src),
                            crate::attr_esc(&i.alt),
                            w.round()
                        ));
                    } else {
                        out.push_str(&format!("![{alt}]({})", destination(&i.src, &i.title)));
                    }
                }
                Inline::Math { tex, display } => out.push_str(&math(tex, *display)),
                Inline::Break => out.push_str("\\\n"),
                Inline::Note(n) => out.push_str(&format!("[^{}]", self.note(n))),
                Inline::Anchor(a) => {
                    if self.anchors.contains(a) {
                        out.push_str(&format!("<a id=\"{}\"></a>", crate::attr_esc(a)));
                    }
                }
            }
        }
    }
}

fn math(tex: &str, display: bool) -> String {
    let tex = tex.split_whitespace().collect::<Vec<_>>().join(" ");
    if display {
        format!("$${tex}$$")
    } else {
        format!("${tex}$")
    }
}

fn code_span(t: &str) -> String {
    let ticks = "`".repeat(longest_run(t, '`') + 1);
    let ticks = if t.contains('`') { ticks } else { "`".into() };
    let pad = if t.starts_with('`') || t.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{ticks}{pad}{t}{pad}{ticks}")
}

fn destination(url: &str, title: &str) -> String {
    let balanced = url.matches('(').count() == url.matches(')').count();
    let mut s = if url.is_empty() || url.contains([' ', '<', '>']) || !balanced {
        format!(
            "<{}>",
            url.replace('<', "%3C")
                .replace('>', "%3E")
                .replace(['\n', '\r'], "")
        )
    } else {
        url.to_string()
    };
    if !title.is_empty() {
        s.push_str(&format!(
            " \"{}\"",
            title
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('\n', " ")
        ));
    }
    s
}

fn first_char(v: &[Inline]) -> Option<char> {
    v.iter().find_map(|i| match i {
        Inline::Text(t) => t.chars().next(),
        Inline::Break => Some('\n'),
        Inline::Anchor(_) => None,
        Inline::Style(Style::Strong | Style::Emph, _) => Some('*'),
        Inline::Style(Style::Strike, _) => Some('~'),
        Inline::Style(..) => Some('<'),
        Inline::Code(_) => Some('`'),
        Inline::Link { .. } | Inline::Note(_) => Some('['),
        Inline::Image(_) => Some('!'),
        Inline::Math { .. } => Some('$'),
    })
}

fn punctuation(c: char) -> bool {
    !c.is_alphanumeric() && !c.is_whitespace()
}

/// Whether `*body*` between `before` and `after` is read as emphasis: the
/// flanking rules of CommonMark.
fn marks_work(before: Option<char>, body: &str, after: Option<char>) -> bool {
    let (Some(first), Some(last)) = (body.chars().next(), body.chars().last()) else {
        return false;
    };
    let edge = |outer: Option<char>| outer.is_none_or(|c| c.is_whitespace() || punctuation(c));
    let marker = |c: Option<char>| matches!(c, Some('*' | '~'));
    // ** beside another * would run together with it
    if marker(before) || marker(after) {
        return false;
    }
    (!punctuation(first) || edge(before)) && (!punctuation(last) || edge(after))
}

/// Text with the characters that would be Markdown escaped.
fn escape(t: &str, before: Option<char>, after: Option<char>, dollars: bool) -> String {
    let chars: Vec<char> = t.chars().collect();
    let mut out = String::with_capacity(t.len() + 8);
    for (i, &c) in chars.iter().enumerate() {
        let prev = if i > 0 { Some(chars[i - 1]) } else { before };
        let next = chars.get(i + 1).copied().or(after);
        let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let blank = |c: Option<char>| c.is_none_or(char::is_whitespace);
        let special = match c {
            '\\' => next.is_some_and(|n| n.is_ascii_punctuation()) || next.is_none(),
            '`' | '[' | ']' => true,
            '*' => !(blank(prev) && blank(next)),
            // snake_case is not emphasis
            '_' => !(word(prev) && word(next)) && !(blank(prev) && blank(next)),
            '~' => next == Some('~') || prev == Some('~'),
            '<' => next.is_some_and(|n| n.is_ascii_alphabetic() || "/!?".contains(n)),
            '&' => {
                let rest: String = chars[i + 1..].iter().take(32).collect();
                rest.find(';').is_some_and(|e| {
                    e > 0
                        && rest[..e]
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '#')
                })
            }
            '$' => dollars,
            _ => false,
        };
        if special {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A paragraph's line that would start a heading, a list or a quote.
fn line_start(l: &str) -> String {
    let digits = l.chars().take_while(char::is_ascii_digit).count();
    let after = |n: usize| l[n..].chars().next().is_none_or(char::is_whitespace);
    if (1..=9).contains(&digits) && l[digits..].starts_with(['.', ')']) && after(digits + 1) {
        return format!("{}\\{}", &l[..digits], &l[digits..]);
    }
    let hashes = l.chars().take_while(|c| *c == '#').count();
    let rule = |c: char| l.len() >= 3 && l.trim_end().chars().all(|x| x == c || x == ' ');
    if ((1..=6).contains(&hashes) && after(hashes))
        || l.starts_with('>')
        || (l.starts_with(['-', '+', '*', ':']) && after(1))
        || rule('-')
        || rule('=')
    {
        return format!("\\{l}");
    }
    l.to_string()
}
