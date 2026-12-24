//! The number formats of a workbook: which cells are dates, and new ones
//! for what is typed.

use crate::package::{child, children, xml};
use crate::Kind;
use std::collections::HashMap;
use std::ops::Range;

#[derive(Default)]
pub struct Styles {
    /// The part and its text; none in a workbook without styles.
    pub source: Option<(String, String)>,
    /// The kind of each cell style, by the number cells have for it.
    kinds: Vec<Kind>,
    /// Each style's number format and its XML.
    formats: Vec<(u32, Range<usize>)>,
    codes: HashMap<u32, String>,
}

/// What a number format makes of a number.
fn kind_of(code: &str) -> Kind {
    // the part for positive numbers, without texts, colours and languages
    let mut plain = String::new();
    let mut elapsed = false;
    let mut chars = code.chars();
    while let Some(c) = chars.next() {
        match c {
            ';' => break,
            '"' => {
                chars.by_ref().find(|c| *c == '"');
            }
            '\\' | '_' | '*' => {
                chars.next();
            }
            '[' => {
                let inside: String = chars.by_ref().take_while(|c| *c != ']').collect();
                let low = inside.to_ascii_lowercase();
                elapsed |= !low.is_empty()
                    && (low.chars().all(|c| c == 'h')
                        || low.chars().all(|c| c == 'm')
                        || low.chars().all(|c| c == 's'));
            }
            c => plain.push(c.to_ascii_lowercase()),
        }
    }
    if elapsed {
        return Kind::Duration;
    }
    if plain.trim() == "@" {
        return Kind::Text;
    }
    if plain.contains("general") {
        return Kind::General;
    }
    let day = plain.contains(['y', 'd']);
    let time = plain.contains(['h', 's']);
    match (day, time, plain.contains('m')) {
        (true, true, _) => Kind::DateTime,
        (true, false, _) | (false, false, true) => Kind::Date,
        (false, true, _) => Kind::Time,
        _ if plain.contains('%') => Kind::Percent,
        _ => Kind::General,
    }
}

fn built_in(id: u32) -> Kind {
    match id {
        9 | 10 => Kind::Percent,
        14..=17 | 27..=31 | 34..=36 | 50..=54 | 57 | 58 => Kind::Date,
        18..=21 | 32 | 33 | 45 | 47 | 55 | 56 => Kind::Time,
        22 => Kind::DateTime,
        46 => Kind::Duration,
        49 => Kind::Text,
        _ => Kind::General,
    }
}

impl Styles {
    pub fn read(source: Option<(String, String)>) -> Result<Styles, String> {
        let mut out = Styles::default();
        if let Some((_, text)) = &source {
            let doc = xml(text)?;
            let top = doc.root_element();
            for f in child(top, "numFmts")
                .into_iter()
                .flat_map(|n| n.children().filter(|c| c.tag_name().name() == "numFmt"))
            {
                let id = f.attribute("numFmtId").and_then(|v| v.parse().ok());
                if let (Some(id), Some(code)) = (id, f.attribute("formatCode")) {
                    out.codes.insert(id, code.to_string());
                }
            }
            if let Some(list) = child(top, "cellXfs") {
                for x in children(list, "xf") {
                    let id = x.attribute("numFmtId").and_then(|v| v.parse().ok());
                    let id = id.unwrap_or(0);
                    out.kinds.push(match out.codes.get(&id) {
                        Some(code) => kind_of(code),
                        None => built_in(id),
                    });
                    out.formats.push((id, x.range()));
                }
            }
        }
        out.source = source;
        Ok(out)
    }

    pub fn kind(&self, style: usize) -> Kind {
        self.kinds.get(style).copied().unwrap_or_default()
    }
}

/// The styles with those that are added to them.
pub struct Added<'a> {
    styles: &'a Styles,
    codes: Vec<(u32, String)>,
    /// The style each new one is like, and its number format.
    like: Vec<(usize, u32)>,
    known: HashMap<(usize, &'static str), usize>,
}

impl<'a> Added<'a> {
    pub fn new(styles: &'a Styles) -> Added<'a> {
        Added {
            styles,
            codes: Vec::new(),
            like: Vec::new(),
            known: HashMap::new(),
        }
    }

    /// The style that is `base` with the number format `code`.
    pub fn with(&mut self, base: usize, code: &'static str) -> usize {
        let base_id = match self.styles.formats.get(base) {
            Some((id, _)) => *id,
            // no styles to add to
            None => return base,
        };
        if let Some(s) = self.known.get(&(base, code)) {
            return *s;
        }
        let id = match code {
            "General" => 0,
            "0%" => 9,
            "0.00%" => 10,
            "#,##0" => 3,
            "#,##0.00" => 4,
            code => {
                let old = self.styles.codes.iter().find(|(_, c)| *c == code);
                let new = self.codes.iter().find(|(_, c)| c == code);
                match old.map(|o| *o.0).or(new.map(|n| n.0)) {
                    Some(id) => id,
                    None => {
                        let all = self
                            .styles
                            .codes
                            .keys()
                            .chain(self.codes.iter().map(|c| &c.0));
                        let id = all.copied().max().unwrap_or(0).max(163) + 1;
                        self.codes.push((id, code.to_string()));
                        id
                    }
                }
            }
        };
        let style = if id == base_id {
            base
        } else {
            self.like.push((base, id));
            self.styles.formats.len() + self.like.len() - 1
        };
        self.known.insert((base, code), style);
        style
    }

    /// The styles part, when something was added.
    pub fn text(&self) -> Result<Option<(String, String)>, String> {
        let Some((part, text)) = self
            .styles
            .source
            .as_ref()
            .filter(|_| !self.like.is_empty())
        else {
            return Ok(None);
        };
        let doc = xml(text)?;
        let top = doc.root_element();
        let list = child(top, "cellXfs").ok_or("the workbook is damaged (no cell styles)")?;
        let prefix = prefix(text, list.range().start);
        // later places first, so that the earlier ones stay
        let mut out = text.clone();
        let mut xfs = String::new();
        for (base, id) in &self.like {
            xfs.push_str(&with_format(
                &text[self.styles.formats[*base].1.clone()],
                *id,
            ));
        }
        let end = text[..list.range().end]
            .rfind("</")
            .unwrap_or(list.range().end);
        out.insert_str(end, &xfs);
        set_attribute(
            &mut out,
            list.range().start,
            "count",
            &(self.styles.formats.len() + self.like.len()).to_string(),
        );
        if !self.codes.is_empty() {
            let new: String = self
                .codes
                .iter()
                .map(|(id, code)| {
                    format!(
                        "<{prefix}numFmt numFmtId=\"{id}\" formatCode=\"{}\"/>",
                        crate::value::escape_plain(code)
                    )
                })
                .collect();
            let filled = child(top, "numFmts").filter(|n| n.has_children());
            match filled {
                Some(n) => {
                    let end = text[..n.range().end].rfind("</").unwrap_or(n.range().end);
                    out.insert_str(end, &new);
                    let count = children(n, "numFmt").count() + self.codes.len();
                    set_attribute(&mut out, n.range().start, "count", &count.to_string());
                }
                None => {
                    let all = format!(
                        "<{prefix}numFmts count=\"{}\">{new}</{prefix}numFmts>",
                        self.codes.len()
                    );
                    match child(top, "numFmts") {
                        Some(n) => out.replace_range(n.range(), &all),
                        // it comes before all others
                        None => {
                            let first = top
                                .first_element_child()
                                .map_or(list.range().start, |c| c.range().start);
                            out.insert_str(first, &all);
                        }
                    }
                }
            }
        }
        Ok(Some((part.clone(), out)))
    }
}

/// The prefix of the element that starts at `at`: `x:` in `<x:cellXfs`.
pub fn prefix(text: &str, at: usize) -> String {
    let name = &text[at + 1..];
    let name = &name[..name.find([' ', '>', '/', '\t', '\r', '\n']).unwrap_or(0)];
    name.rfind(':').map_or(String::new(), |i| name[..=i].into())
}

/// Where the start tag at `at` ends: its `>`, or the `/` before it.
fn tag_end(text: &str, at: usize) -> usize {
    let mut quote = None;
    for (i, c) in text[at..].char_indices() {
        match (quote, c) {
            (Some(q), c) if q == c => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => {
                let end = at + i;
                return if text[..end].ends_with('/') {
                    end - 1
                } else {
                    end
                };
            }
            _ => {}
        }
    }
    text.len()
}

/// Sets an attribute of the element whose start tag is at `at`.
pub fn set_attribute(text: &mut String, at: usize, name: &str, value: &str) {
    let end = tag_end(text, at);
    let mut from = at;
    let found = loop {
        let Some(i) = text[from..end].find(name).map(|i| from + i) else {
            break None;
        };
        let after = text[i + name.len()..end].trim_start();
        if text[..i].ends_with([' ', '\t', '\r', '\n']) && after.starts_with('=') {
            let open = end - after.len() + 1;
            let quote = open + text[open..end].find(['"', '\'']).unwrap_or(0);
            let mark = text[quote..].chars().next().unwrap_or('"');
            let close = text[quote + 1..end].find(mark).map(|c| quote + 1 + c);
            break close.map(|c| quote + 1..c);
        }
        from = i + name.len();
    };
    match found {
        Some(r) => text.replace_range(r, value),
        None => text.insert_str(end, &format!(" {name}=\"{value}\"")),
    }
}

fn with_format(xf: &str, id: u32) -> String {
    let mut out = xf.to_string();
    set_attribute(&mut out, 0, "numFmtId", &id.to_string());
    set_attribute(&mut out, 0, "applyNumberFormat", "1");
    out
}
