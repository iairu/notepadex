//! Reads HTML: web pages and other files, the chapters of EPUB books, and
//! the HTML Markdown is turned into ([`crate::markdown`]).

use crate::dom::{El, Node};
use crate::{math, paragraph, tidy, Align, Block, Document, Image, Import, Inline, Item, Meta};
use crate::{without_caption, Style, Table, MEDIA};
use std::collections::{HashMap, HashSet};

/// An HTML file: its text and the pictures inside it (`data:` addresses).
pub fn read_file(bytes: &[u8]) -> Import {
    let text = decode(bytes);
    let root = crate::dom::from_html(&text);
    let mut doc = read(&root);
    let meta = |name: &str| {
        let mut found = Vec::new();
        root.walk(&mut |e| {
            if e.name == "meta" && e.attr("name").is_some_and(|n| n.eq_ignore_ascii_case(name)) {
                found.extend(e.attr("content").map(|c| c.trim().to_string()));
            }
        });
        found.retain(|v| !v.is_empty());
        found
    };
    let authors = meta("author");
    if !authors.is_empty() {
        doc.meta.authors = authors;
    }
    // the title, when the page does not show one
    let has_h1 = doc
        .blocks
        .iter()
        .any(|b| matches!(b, Block::Heading { level: 1, .. }));
    if !has_h1 && doc.meta.title.is_none() {
        doc.meta.title = root
            .find("title")
            .map(|t| t.text().split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|t| !t.is_empty());
    }
    let mut media = Vec::new();
    let mut names: HashMap<String, String> = HashMap::new();
    doc.each_image(&mut |i| {
        if !i.src.starts_with("data:") {
            return;
        }
        let name = names.entry(i.src.clone()).or_insert_with(|| {
            let Some(bytes) = data_url(&i.src) else {
                return String::new();
            };
            let Some(kind) = crate::picture::Kind::of(&bytes) else {
                return String::new();
            };
            let name = format!("image{}.{}", media.len() + 1, kind.extension());
            media.push((name.clone(), bytes));
            name
        });
        if !name.is_empty() {
            i.src = format!("{MEDIA}{name}");
        }
    });
    Import {
        document: doc,
        media,
    }
}

/// The bytes of a `data:` address.
pub fn data_url(url: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let (meta, data) = url.strip_prefix("data:")?.split_once(',')?;
    let decoded = percent_decode(data);
    if meta.ends_with(";base64") {
        let clean: Vec<u8> = decoded
            .into_iter()
            .filter(|c| !c.is_ascii_whitespace() && *c != b'=')
            .collect();
        base64::engine::general_purpose::STANDARD_NO_PAD
            .decode(clean)
            .ok()
    } else {
        Some(decoded)
    }
}

pub fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: Option<&u8>| c.and_then(|c| (*c as char).to_digit(16));
        if b[i] == b'%' {
            if let (Some(h), Some(l)) = (hex(b.get(i + 1)), hex(b.get(i + 2))) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// The text of an HTML file: UTF-8 or UTF-16, else Windows-1252, which is
/// what browsers take the old Western encodings for.
pub(crate) fn decode(bytes: &[u8]) -> String {
    match bytes {
        [0xff, 0xfe, rest @ ..] => {
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            return String::from_utf16_lossy(&units);
        }
        [0xfe, 0xff, rest @ ..] => {
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c))
                .collect();
            return String::from_utf16_lossy(&units);
        }
        _ => {}
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]).to_ascii_lowercase();
    if head.contains("charset=\"utf-8") || head.contains("charset=utf-8") {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    const HIGH: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
    let high: Vec<char> = HIGH.chars().collect();
    bytes
        .iter()
        .map(|b| match b {
            0x80..=0x9f => high[(b - 0x80) as usize],
            b => *b as char,
        })
        .collect()
}

/// Reads a document from its elements.
pub fn read(root: &El) -> Document {
    read_with(root, false)
}

/// Reads the HTML made from Markdown.
pub(crate) fn read_markdown(html: &str) -> Document {
    read_with(&crate::dom::from_html(html), true)
}

/// What a style sheet or a `style` attribute says of text.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Look {
    bold: Option<bool>,
    italic: Option<bool>,
    strike: bool,
    under: bool,
    sup: bool,
    sub: bool,
    mono: bool,
    hidden: bool,
    align: Option<Align>,
}

impl Look {
    fn read(css: &str) -> Look {
        let mut l = Look::default();
        for d in css.split(';') {
            let Some((k, v)) = d.split_once(':') else {
                continue;
            };
            let v = v.replace("!important", "").trim().to_ascii_lowercase();
            match k.trim().to_ascii_lowercase().as_str() {
                "font-weight" => {
                    l.bold = Some(v.starts_with("bold") || v.parse::<u32>().is_ok_and(|w| w >= 600))
                }
                "font-style" => l.italic = Some(v == "italic" || v == "oblique"),
                "text-decoration" | "text-decoration-line" => {
                    l.strike = v.contains("line-through");
                    l.under = v.contains("underline");
                }
                "vertical-align" => {
                    l.sup = v == "super";
                    l.sub = v == "sub";
                }
                "font-family" => l.mono = v.contains("monospace") || v.contains("courier"),
                "display" => l.hidden = v == "none",
                "text-align" => {
                    l.align = match v.as_str() {
                        "center" => Some(Align::Center),
                        "right" | "end" => Some(Align::Right),
                        "left" | "start" => Some(Align::Left),
                        _ => None,
                    }
                }
                _ => {}
            }
        }
        l
    }

    fn over(self, base: Look) -> Look {
        Look {
            bold: self.bold.or(base.bold),
            italic: self.italic.or(base.italic),
            strike: self.strike || base.strike,
            under: self.under || base.under,
            sup: self.sup || base.sup,
            sub: self.sub || base.sub,
            mono: self.mono || base.mono,
            hidden: self.hidden || base.hidden,
            align: self.align.or(base.align),
        }
    }
}

/// The classes of the document's style sheets: `.italic { ... }`.
fn sheet(root: &El) -> HashMap<String, Look> {
    let mut css = String::new();
    root.walk(&mut |e| {
        if e.name == "style" {
            css.push_str(&e.text());
        }
    });
    let mut out: HashMap<String, Look> = HashMap::new();
    // comments
    while let Some(a) = css.find("/*") {
        let b = css[a..].find("*/").map_or(css.len(), |b| a + b + 2);
        css.replace_range(a..b, " ");
    }
    let mut rest = css.as_str();
    while let Some(open) = rest.find('{') {
        let selectors = &rest[..open];
        let body = &rest[open + 1..];
        if selectors.trim_start().starts_with('@') && !selectors.contains("font-face") {
            // @media screen { ... }: print and the like don't count
            let mut depth = 1;
            let end = body
                .char_indices()
                .find(|(_, c)| {
                    match c {
                        '{' => depth += 1,
                        '}' => depth -= 1,
                        _ => {}
                    }
                    depth == 0
                })
                .map_or(body.len(), |(i, _)| i + 1);
            rest = &body[end..];
            continue;
        }
        let end = body.find('}').unwrap_or(body.len());
        let look = Look::read(&body[..end]);
        if look != Look::default() {
            for s in selectors.split(',') {
                // .x, span.x: one class of one element
                let s = s.trim();
                if s.contains([' ', '>', ':', '[', '#', '+', '~']) {
                    continue;
                }
                let mut parts = s.split('.');
                if let (Some(_), Some(class), None) = (parts.next(), parts.next(), parts.next()) {
                    let old = out.get(class).copied().unwrap_or_default();
                    out.insert(class.to_string(), look.over(old));
                }
            }
        }
        rest = body.get(end + 1..).unwrap_or("");
    }
    out
}

fn read_with(root: &El, from_markdown: bool) -> Document {
    let mut ids = HashSet::new();
    let mut refs = HashSet::new();
    let mut wanted = HashSet::new();
    root.walk(&mut |e| {
        if let Some(id) = e.attr("id").or(e.attr("name").filter(|_| e.name == "a")) {
            ids.insert(id.to_string());
        }
        if let Some(target) = e.attr("href").and_then(|h| h.strip_prefix('#')) {
            let target = anchor(target);
            wanted.insert(target.clone());
            if is_note_ref(e) {
                refs.insert(target);
            }
        }
        if e.name == "sup" && e.has_class("footnote-reference") {
            refs.extend(
                e.find("a")
                    .and_then(|a| a.attr("href"))
                    .and_then(|h| h.strip_prefix('#'))
                    .map(anchor),
            );
        }
    });
    let mut r = Reader {
        from_markdown,
        sheet: if from_markdown {
            HashMap::new()
        } else {
            sheet(root)
        },
        note_ids: refs.intersection(&ids).cloned().collect(),
        wanted,
        pending: Vec::new(),
        notes: Vec::new(),
        task: None,
        meta: Meta::default(),
    };
    let body = root.find("body").unwrap_or(root);
    let blocks = r.flow(&body.children);
    let mut notes = std::mem::take(&mut r.notes);
    // in the order they are referred to
    let mut order = Vec::new();
    let mut doc = Document {
        blocks,
        ..Default::default()
    };
    doc.each_inlines(&mut |v| {
        order.extend(v.iter().filter_map(|i| match i {
            Inline::Note(n) => Some(n.clone()),
            _ => None,
        }))
    });
    notes.sort_by_key(|(n, _)| order.iter().position(|o| o == n).unwrap_or(usize::MAX));
    if !from_markdown {
        // the line over the notes of a page Word saved
        if !notes.is_empty() && doc.blocks.last() == Some(&Block::Rule) {
            doc.blocks.pop();
        }
        // the names of the elements mean nothing outside the page
        let names: HashMap<String, String> = notes
            .iter()
            .enumerate()
            .map(|(i, (n, _))| (n.clone(), (i + 1).to_string()))
            .collect();
        let rename = |n: &mut String| {
            if let Some(new) = names.get(n) {
                *n = new.clone();
            }
        };
        notes.iter_mut().for_each(|(n, _)| rename(n));
        doc.notes = std::mem::take(&mut notes);
        doc.each_inlines(&mut |v| {
            v.iter_mut().for_each(|i| {
                if let Inline::Note(n) = i {
                    rename(n);
                }
            })
        });
        notes = std::mem::take(&mut doc.notes);
        doc.meta = r.meta;
    }
    doc.notes = notes;
    doc
}

fn anchor(target: &str) -> String {
    String::from_utf8_lossy(&percent_decode(target)).into_owned()
}

fn is_note_ref(a: &El) -> bool {
    a.name == "a"
        && (a.attr("role") == Some("doc-noteref")
            || a.attr("epub:type").is_some_and(|t| t.contains("noteref"))
            || a.attr("data-footnote-ref").is_some()
            || ["footnote-ref", "footnoteRef", "noteref"]
                .iter()
                .any(|c| a.has_class(c))
            || office_note(a.attr("href").and_then(|h| h.strip_prefix('#')))
                .is_some_and(|_| a.attr("href").is_some_and(|h| !h.ends_with("anc"))))
}

/// The number of a note in the pages Word and LibreOffice save, by the name
/// of its place: `_ftn1`, `ftn1`, `_edn1`, `sdfootnote1sym`.
fn office_note(name: Option<&str>) -> Option<&str> {
    let name = name?;
    let rest = ["_ftn", "ftn", "_edn", "edn", "sdfootnote", "sdendnote"]
        .iter()
        .find_map(|p| name.strip_prefix(p))?;
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    let tail = matches!(&rest[end..], "" | "sym" | "anc");
    (end > 0 && tail).then_some(&rest[..end])
}

const BLOCKS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "body",
    "center",
    "dd",
    "details",
    "dialog",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "html",
    "li",
    "main",
    "menu",
    "ol",
    "p",
    "pre",
    "search",
    "section",
    "summary",
    "table",
    "ul",
];

/// Not part of the text.
const SKIP: &[&str] = &[
    "script", "style", "head", "title", "meta", "link", "noscript", "template", "nav", "button",
    "select", "textarea", "iframe", "object", "audio", "video", "canvas", "rp", "colgroup", "map",
];

fn has_block(e: &El) -> bool {
    BLOCKS.contains(&e.name.as_str()) || (e.name != "math" && e.els().any(has_block))
}

struct Reader {
    from_markdown: bool,
    sheet: HashMap<String, Look>,
    /// The elements that are footnotes.
    note_ids: HashSet<String>,
    /// The places links lead to.
    wanted: HashSet<String>,
    /// Places before the next text.
    pending: Vec<String>,
    notes: Vec<(String, Vec<Block>)>,
    /// The task box met in this item.
    task: Option<bool>,
    /// What the title block over the text says.
    meta: Meta,
}

/// The title, authors and date over a text, as this crate and Pandoc write
/// them.
fn title_block(e: &El) -> Option<Meta> {
    let mut meta = Meta::default();
    for c in e.els() {
        let text = c.text().split_whitespace().collect::<Vec<_>>().join(" ");
        if c.name == "h1" && c.has_class("title") {
            meta.title = Some(text);
        } else if c.name == "p" && c.has_class("author") {
            meta.authors.extend(text.split(", ").map(|a| a.to_string()));
        } else if c.name == "p" && c.has_class("date") {
            meta.date = Some(text);
        } else {
            return None;
        }
    }
    meta.title.as_ref()?;
    Some(meta)
}

impl Reader {
    fn look(&self, e: &El) -> Look {
        let mut l = Look::default();
        if !self.sheet.is_empty() {
            for c in e.attr("class").unwrap_or("").split_ascii_whitespace() {
                if let Some(s) = self.sheet.get(c) {
                    l = s.over(l);
                }
            }
        }
        if let Some(s) = e.attr("style") {
            l = Look::read(s).over(l);
        }
        l
    }

    fn skipped(&self, e: &El) -> bool {
        SKIP.contains(&e.name.as_str())
            || e.attr("hidden").is_some()
            || e.has_class("katex-html")
            || e.has_class("MJX_Assistive_MathML")
            || e.attr("role") == Some("doc-backlink")
            || [
                "footnote-back",
                "footnote-backref",
                "headerlink",
                "footnote-definition-label",
            ]
            .iter()
            .any(|c| e.has_class(c))
            // the way back from a note
            || (e.name == "a"
                && e.attr("href").is_some_and(|h| h.starts_with('#'))
                && e.attr("name")
                    .is_some_and(|n| self.note_ids.contains(n) && !n.ends_with("anc")))
            || self.look(e).hidden
    }

    fn mark(&mut self, e: &El) {
        if let Some(id) = e.attr("id").or(e.attr("name").filter(|_| e.name == "a")) {
            if self.wanted.contains(id) {
                self.pending.push(id.to_string());
            }
        }
    }

    fn flush(&mut self, line: &mut Vec<Inline>, out: &mut Vec<Block>) {
        out.extend(paragraph(std::mem::take(line)));
    }

    /// The blocks of `nodes`; text between them makes paragraphs.
    fn flow(&mut self, nodes: &[Node]) -> Vec<Block> {
        let mut out = Vec::new();
        let mut line = Vec::new();
        for n in nodes {
            match n {
                Node::Text(t) => self.text(t, &mut line),
                Node::El(e) if self.skipped(e) => {}
                Node::El(e) if has_block(e) => {
                    self.flush(&mut line, &mut out);
                    self.block(e, &mut out);
                }
                Node::El(e) => self.inline(e, &mut line),
            }
        }
        self.flush(&mut line, &mut out);
        out
    }

    fn text(&mut self, t: &str, line: &mut Vec<Inline>) {
        if !self.pending.is_empty() && t.contains(|c: char| !c.is_whitespace()) {
            line.extend(self.pending.drain(..).map(Inline::Anchor));
        }
        line.push(Inline::Text(t.to_string()));
    }

    fn line(&mut self, nodes: &[Node]) -> Vec<Inline> {
        let mut out = Vec::new();
        for n in nodes {
            match n {
                Node::Text(t) => self.text(t, &mut out),
                Node::El(e) => {
                    if BLOCKS.contains(&e.name.as_str()) && !out.is_empty() {
                        out.push(Inline::Text(" ".into()));
                    }
                    self.inline(e, &mut out)
                }
            }
        }
        out
    }

    fn block(&mut self, e: &El, out: &mut Vec<Block>) {
        let named = e
            .attr("id")
            .filter(|i| self.note_ids.contains(*i))
            .or_else(|| {
                office_note(e.attr("id").filter(|_| e.name == "div"))?;
                let mut name = None;
                e.walk(&mut |a| {
                    let n = a.attr("name").filter(|n| self.note_ids.contains(*n));
                    name = name.or(n);
                });
                name
            });
        if let Some(id) = named {
            let id = id.to_string();
            let mut blocks = self.flow(&e.children);
            // "1. " or "[1]" that the page puts before the note
            if let Some(Block::Para(v)) = blocks.first_mut() {
                if let Some(Inline::Text(t)) = v.first_mut() {
                    let rest =
                        t.trim_start_matches(|c: char| c.is_ascii_digit() || "[](). *".contains(c));
                    let number = t.trim_start_matches(|c: char| c.is_ascii_digit());
                    let numbered = number.len() < t.len()
                        && (number == "." || number.is_empty() || number.starts_with(". "));
                    if t.starts_with(['[', '*', '.']) || numbered {
                        *t = rest.to_string();
                    }
                    if t.is_empty() {
                        v.remove(0);
                    }
                }
                if v.is_empty() {
                    blocks.remove(0);
                }
            }
            if !self.notes.iter().any(|(n, _)| *n == id) {
                self.notes.push((id, blocks));
            }
            return;
        }
        if self.meta.title.is_none()
            && !self.from_markdown
            && matches!(e.name.as_str(), "header" | "section" | "div")
        {
            if let Some(meta) = title_block(e) {
                self.meta = meta;
                return;
            }
        }
        match e.name.as_str() {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let text = tidy(self.line(&e.children));
                let has_text = !crate::plain(&text).trim().is_empty()
                    || text.iter().any(|i| matches!(i, Inline::Image(_)));
                if has_text {
                    out.push(Block::Heading {
                        level: e.name.as_bytes()[1] - b'0',
                        id: e.attr("id").unwrap_or("").to_string(),
                        text,
                    });
                }
            }
            "pre" => self.pre(e, out),
            "blockquote" => {
                self.mark(e);
                let alert = ["note", "tip", "important", "warning", "caution"]
                    .iter()
                    .find(|a| {
                        e.has_class(&format!("markdown-alert-{a}"))
                            || e.has_class(&format!("markdown-alert-{}", a.to_uppercase()))
                    });
                let mut blocks = self.flow(&e.children);
                if alert.is_some() && !self.from_markdown {
                    // the word "Note" the page shows over it
                    let titled = matches!(blocks.first(), Some(Block::Para(v))
                        if Some(crate::plain(v).trim().to_ascii_lowercase().as_str())
                            == alert.copied());
                    if titled {
                        blocks.remove(0);
                    }
                }
                if !blocks.is_empty() {
                    out.push(Block::Quote {
                        alert: alert.map(|a| a.to_string()),
                        blocks,
                    });
                }
            }
            "ul" | "ol" | "menu" => self.list(e, out),
            "dl" => {
                let mut defs: Vec<(Vec<Inline>, Vec<Vec<Block>>)> = Vec::new();
                let mut stack: Vec<&El> = e.els().collect();
                stack.reverse();
                while let Some(c) = stack.pop() {
                    match c.name.as_str() {
                        "dt" => defs.push((tidy(self.line(&c.children)), Vec::new())),
                        "dd" => {
                            let b = self.flow(&c.children);
                            match defs.last_mut() {
                                Some(d) => d.1.push(b),
                                None => out.extend(b),
                            }
                        }
                        _ => {
                            let kids: Vec<&El> = c.els().collect();
                            stack.extend(kids.into_iter().rev());
                        }
                    }
                }
                defs.retain(|(t, d)| !t.is_empty() || !d.is_empty());
                if !defs.is_empty() {
                    out.push(Block::Defs(defs));
                }
            }
            "table" => self.table(e, out),
            "hr" => out.push(Block::Rule),
            "figure" if e.attr("data-mermaid").is_some() => out.push(Block::Diagram(
                e.attr("data-mermaid").unwrap_or("").trim_end().to_string(),
            )),
            "div" if e.has_class("mermaid") && e.els().next().is_none() => {
                out.push(Block::Diagram(e.text().trim().to_string()))
            }
            "figure" => {
                let blocks = self.flow(&e.children);
                out.extend(without_caption(blocks));
            }
            "summary" => {
                let text = tidy(self.line(&e.children));
                if !text.is_empty() {
                    out.push(Block::Para(vec![Inline::Style(Style::Strong, text)]));
                }
            }
            _ => {
                self.mark(e);
                let blocks = if e.has_class("footnotes") || e.attr("role") == Some("doc-endnotes") {
                    // the rule over the notes is not the document's
                    let mut b = self.flow(&e.children);
                    b.retain(|b| !matches!(b, Block::Rule));
                    b
                } else {
                    self.flow(&e.children)
                };
                let centred = e.name == "center"
                    || e.attr("align")
                        .is_some_and(|a| a.eq_ignore_ascii_case("center"))
                    || self.look(e).align == Some(Align::Center);
                if centred && !blocks.is_empty() {
                    out.push(Block::Center(blocks));
                } else {
                    out.extend(blocks);
                }
            }
        }
    }

    fn pre(&mut self, e: &El, out: &mut Vec<Block>) {
        fn raw(e: &El, out: &mut String) {
            for n in &e.children {
                match n {
                    Node::Text(t) => out.push_str(t),
                    Node::El(c) if c.name == "br" => out.push('\n'),
                    Node::El(c) => {
                        raw(c, out);
                        // a line of its own in some pages
                        if c.name == "div" && !out.ends_with('\n') {
                            out.push('\n');
                        }
                    }
                }
            }
        }
        let mut text = String::new();
        raw(e, &mut text);
        let text = text.strip_suffix('\n').unwrap_or(&text).to_string();
        let code = e.child("code").unwrap_or(e);
        let mut lang = String::new();
        for c in [code, e] {
            for class in c.attr("class").unwrap_or("").split_ascii_whitespace() {
                let found = ["language-", "lang-", "highlight-source-"]
                    .iter()
                    .find_map(|p| class.strip_prefix(p));
                if let (Some(l), true) = (found, lang.is_empty()) {
                    lang = l.to_string();
                }
            }
        }
        if let (true, Some(class)) = (lang.is_empty(), e.attr("class")) {
            // Pandoc's: <pre class="sourceCode rust">
            if let Some(l) = class.strip_prefix("sourceCode ") {
                lang = l.split_ascii_whitespace().next().unwrap_or("").to_string();
            }
        }
        if lang == "mermaid" || e.has_class("mermaid") {
            out.push(Block::Diagram(text.trim_end().to_string()));
        } else if lang == "math" || (lang == "latex" && self.from_markdown) {
            out.push(Block::Math(text.trim().to_string()));
        } else {
            out.push(Block::Code { lang, text });
        }
    }

    fn list(&mut self, e: &El, out: &mut Vec<Block>) {
        let mut items = Vec::new();
        let mut tight = true;
        for c in &e.children {
            let li = match c {
                Node::El(li) => li,
                Node::Text(_) => continue,
            };
            if self.skipped(li) {
                continue;
            }
            if li.name != "li" {
                // <ul><ul>: a list inside the item before
                let b = self.flow(std::slice::from_ref(c));
                match items.last_mut() {
                    Some(Item { blocks, .. }) => blocks.extend(b),
                    None if !b.is_empty() => items.push(Item {
                        task: None,
                        blocks: b,
                    }),
                    None => {}
                }
                continue;
            }
            if li.attr("id").is_some_and(|i| self.note_ids.contains(i)) {
                self.block(li, out);
                continue;
            }
            self.mark(li);
            tight &= !li.els().any(|c| c.name == "p");
            let outer = self.task.take();
            let mut blocks = self.flow(&li.children);
            let mut task = std::mem::replace(&mut self.task, outer);
            // ☐ and ☑, as e-books and Word documents have them
            if let Some(Block::Para(v)) = blocks.first_mut() {
                if let (None, Some(Inline::Text(t))) = (task, v.first_mut()) {
                    if let Some((done, rest)) = task_box(t) {
                        task = Some(done);
                        *t = rest.to_string();
                    }
                }
            }
            items.push(Item { task, blocks });
        }
        if items.is_empty() {
            return;
        }
        out.push(Block::List {
            start: (e.name == "ol").then(|| {
                e.attr("start")
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(1)
            }),
            tight,
            items,
        });
    }

    fn table(&mut self, e: &El, out: &mut Vec<Block>) {
        let mut rows: Vec<(&El, bool)> = Vec::new();
        for c in e.els() {
            match c.name.as_str() {
                "tr" => rows.push((c, false)),
                "caption" => {
                    let text = tidy(self.line(&c.children));
                    if !text.is_empty() {
                        out.push(Block::Para(vec![Inline::Style(Style::Emph, text)]));
                    }
                }
                "thead" | "tbody" | "tfoot" => rows.extend(
                    c.els()
                        .filter(|r| r.name == "tr")
                        .map(|r| (r, c.name == "thead")),
                ),
                _ => {}
            }
        }
        let cells = |r: &El| r.els().filter(|c| c.name == "td" || c.name == "th").count();
        // a table that only places things on the page
        let layout = matches!(e.attr("role"), Some("presentation" | "none"));
        if layout || rows.iter().all(|(r, _)| cells(r) <= 1) {
            for (r, _) in rows {
                for c in r.els() {
                    out.extend(self.flow(&c.children));
                }
            }
            return;
        }
        let mut grid = Grid::default();
        let mut align: Vec<Align> = Vec::new();
        for (i, (r, _)) in rows.iter().enumerate() {
            grid.start_row();
            for c in r.els() {
                if c.name != "td" && c.name != "th" {
                    continue;
                }
                let span = |n: &str| {
                    c.attr(n)
                        .and_then(|s| s.trim().parse::<usize>().ok())
                        .unwrap_or(1)
                        .clamp(1, 100)
                };
                let a = self.look(c).align.unwrap_or_else(|| {
                    match c.attr("align").map(str::to_ascii_lowercase).as_deref() {
                        Some("center") => Align::Center,
                        Some("right") => Align::Right,
                        Some("left") => Align::Left,
                        _ => Align::None,
                    }
                });
                let blocks = self.flow(&c.children);
                let col = grid.cell(blocks, span("colspan"), span("rowspan"));
                if align.len() <= col {
                    align.resize(col + 1, Align::None);
                }
                if align[col] == Align::None && (c.name == "td" || i == 0) {
                    align[col] = a;
                }
            }
        }
        out.extend(grid.table(align).map(Block::Table));
    }

    fn styled(&mut self, e: &El, style: Option<Style>, out: &mut Vec<Inline>) {
        let l = self.look(e);
        let mut inner = self.line(&e.children);
        // <b style="font-weight: normal">, around all that Google Docs copies
        let style = style.filter(|s| match s {
            Style::Strong => l.bold != Some(false),
            Style::Emph => l.italic != Some(false),
            _ => true,
        });
        let more = [
            (l.bold == Some(true), Style::Strong),
            (l.italic == Some(true), Style::Emph),
            (l.strike, Style::Strike),
            (l.under && e.name != "a", Style::Under),
            (l.sup, Style::Sup),
            (l.sub, Style::Sub),
        ];
        if l.mono && style.is_none() && inner.iter().all(|i| matches!(i, Inline::Text(_))) {
            let t = crate::plain(&inner);
            if !t.trim().is_empty() {
                inner = vec![Inline::Code(t)];
            }
        }
        for (on, s) in more {
            if on && style != Some(s) {
                inner = vec![Inline::Style(s, inner)];
            }
        }
        match style {
            Some(s) => out.push(Inline::Style(s, inner)),
            None => out.extend(inner),
        }
    }

    fn inline(&mut self, e: &El, out: &mut Vec<Inline>) {
        if self.skipped(e) {
            return;
        }
        if e.name != "sup" {
            self.mark(e);
        }
        match e.name.as_str() {
            "br" => out.push(Inline::Break),
            "b" | "strong" => self.styled(e, Some(Style::Strong), out),
            "i" | "em" | "cite" | "dfn" | "var" => self.styled(e, Some(Style::Emph), out),
            "s" | "del" | "strike" => self.styled(e, Some(Style::Strike), out),
            "u" | "ins" => self.styled(e, Some(Style::Under), out),
            "sub" => self.styled(e, Some(Style::Sub), out),
            "mark" => self.styled(e, Some(Style::Mark), out),
            "kbd" => self.styled(e, Some(Style::Kbd), out),
            crate::TAG if self.from_markdown => self.styled(e, Some(Style::Tag), out),
            "sup" => {
                let a = e.find("a");
                if let Some(note) = a
                    .filter(|a| is_note_ref(a) || e.has_class("footnote-reference"))
                    .and_then(|a| self.note_of(a))
                {
                    out.push(Inline::Note(note));
                    return;
                }
                self.mark(e);
                self.styled(e, Some(Style::Sup), out)
            }
            "code" | "tt" | "samp" => {
                let t = e.text();
                if !t.is_empty() {
                    out.push(Inline::Code(t.replace('\n', " ")));
                }
            }
            "q" => {
                out.push(Inline::Text("“".into()));
                self.styled(e, None, out);
                out.push(Inline::Text("”".into()));
            }
            "rt" => {
                out.push(Inline::Text("(".into()));
                self.styled(e, None, out);
                out.push(Inline::Text(")".into()));
            }
            "a" => {
                if let Some(note) = Some(e)
                    .filter(|e| is_note_ref(e))
                    .and_then(|a| self.note_of(a))
                {
                    out.push(Inline::Note(note));
                    return;
                }
                let mut text = Vec::new();
                self.styled(e, None, &mut text);
                let Some(url) = e.attr("href").map(str::trim).filter(|h| !h.is_empty()) else {
                    out.extend(text);
                    return;
                };
                let empty = crate::plain(&text).trim().is_empty() && !text.iter().any(has_image);
                if empty || matches!(crate::plain(&text).trim(), "¶" | "#" | "§") {
                    return;
                }
                if url.to_ascii_lowercase().starts_with("javascript:") {
                    out.extend(text);
                    return;
                }
                out.push(Inline::Link {
                    url: url.to_string(),
                    title: e.attr("title").unwrap_or("").to_string(),
                    text,
                });
            }
            "img" | "image" => {
                // an SVG <image> is how many books show their cover
                let src = e
                    .attr("src")
                    .or(e.attr("xlink:href"))
                    .or(e.attr("href"))
                    .unwrap_or("")
                    .trim();
                if src.is_empty() {
                    return;
                }
                out.extend(self.pending.drain(..).map(Inline::Anchor));
                let px = |v: &str| {
                    v.trim()
                        .trim_end_matches("px")
                        .trim()
                        .parse::<f32>()
                        .ok()
                        .filter(|w| *w >= 1.0)
                };
                let width = e.attr("width").and_then(px).or_else(|| {
                    e.attr("style")?
                        .split(';')
                        .filter_map(|d| d.split_once(':'))
                        .find(|(k, _)| k.trim().eq_ignore_ascii_case("width"))
                        .and_then(|(_, v)| px(v))
                });
                out.push(Inline::Image(Image {
                    src: src.to_string(),
                    alt: e.attr("alt").unwrap_or("").trim().to_string(),
                    title: e.attr("title").unwrap_or("").trim().to_string(),
                    width,
                }));
            }
            "svg" => {
                if let Some(i) = e.find("image") {
                    self.inline(i, out);
                }
            }
            "math" => {
                let tex = math::tex_of_mathml(e);
                if !tex.is_empty() {
                    out.push(Inline::Math {
                        tex,
                        display: e.attr("display") == Some("block"),
                    });
                }
            }
            "span" if e.has_class("math-inline") || e.has_class("math-display") => {
                let t = e.text();
                let t = t.trim();
                // Pandoc's page for MathJax: \( ... \)
                let t = t
                    .strip_prefix("\\(")
                    .and_then(|t| t.strip_suffix("\\)"))
                    .or(t.strip_prefix("\\[").and_then(|t| t.strip_suffix("\\]")))
                    .unwrap_or(t);
                out.push(Inline::Math {
                    tex: t.trim().to_string(),
                    display: e.has_class("math-display"),
                });
            }
            "input" => {
                if e.attr("type")
                    .is_some_and(|t| t.eq_ignore_ascii_case("checkbox"))
                {
                    self.task = Some(e.attr("checked").is_some());
                }
            }
            _ => self.styled(e, None, out),
        }
    }

    fn note_of(&self, a: &El) -> Option<String> {
        let id = anchor(a.attr("href")?.strip_prefix('#')?);
        self.note_ids.contains(&id).then_some(id)
    }
}

fn has_image(i: &Inline) -> bool {
    match i {
        Inline::Image(_) => true,
        Inline::Style(_, v) | Inline::Link { text: v, .. } => v.iter().any(has_image),
        _ => false,
    }
}

/// `☐ text` and `☑ text`: whether it is done, and the text.
pub(crate) fn task_box(t: &str) -> Option<(bool, &str)> {
    let t = t.trim_start();
    let c = t.chars().next()?;
    let done = match c {
        '☐' | '□' => false,
        '☑' | '☒' | '✅' => true,
        _ => return None,
    };
    Some((done, t[c.len_utf8()..].trim_start()))
}

/// A table with cells that reach over columns and rows, as plain rows.
#[derive(Default)]
pub(crate) struct Grid {
    rows: Vec<Vec<Option<Vec<Block>>>>,
    /// Rows still covered from above, by column.
    covered: Vec<usize>,
    col: usize,
}

impl Grid {
    pub fn start_row(&mut self) {
        self.rows.push(Vec::new());
        self.col = 0;
    }

    fn put(&mut self, cell: Option<Vec<Block>>, down: usize) {
        if self.covered.len() <= self.col {
            self.covered.resize(self.col + 1, 0);
        }
        self.covered[self.col] = down;
        self.rows.last_mut().unwrap().push(cell);
        self.col += 1;
    }

    /// Adds a cell; returns its column.
    pub fn cell(&mut self, blocks: Vec<Block>, across: usize, down: usize) -> usize {
        while self.covered.get(self.col).is_some_and(|d| *d > 0) {
            let d = self.covered[self.col] - 1;
            self.put(None, d);
        }
        let at = self.col;
        self.put(Some(blocks), down - 1);
        for _ in 1..across {
            self.put(None, down - 1);
        }
        at
    }

    pub fn table(self, mut align: Vec<Align>) -> Option<Table> {
        let cols = self.rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut rows: Vec<Vec<Vec<Block>>> = self
            .rows
            .into_iter()
            .filter(|r| r.iter().flatten().any(|c| !c.is_empty()))
            .map(|r| {
                let mut r: Vec<Vec<Block>> = r.into_iter().map(Option::unwrap_or_default).collect();
                r.resize(cols, Vec::new());
                r
            })
            .collect();
        if rows.is_empty() || cols == 0 {
            return None;
        }
        align.resize(cols, Align::None);
        // Markdown has no table without a header: the first row is it
        let mut head = rows.remove(0);
        // it is bold as it is
        for b in head.iter_mut().flatten() {
            if let Block::Para(v) = b {
                while let [Inline::Style(Style::Strong, inner)] = v.as_mut_slice() {
                    *v = std::mem::take(inner);
                }
            }
        }
        Some(Table { align, head, rows })
    }
}
