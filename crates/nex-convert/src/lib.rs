//! Markdown to and from Word (.docx), EPUB and HTML, without Pandoc.
//!
//! Every format is read into one [`Document`] and written from it:
//!
//! - [`markdown::read`], [`html::read`], [`docx_in::read`], [`epub_in::read`]
//! - [`markdown_out::write`], [`html_out::write`], [`docx_out::write`],
//!   [`epub_out::write`]
//!
//! The crate reads no files and opens no connections. The program hands it
//! the pictures the document names ([`Document::image_sources`]) and draws
//! the Mermaid diagrams ([`Assets`]); an imported document hands back the
//! pictures that were in it ([`Import`]).

pub mod docx_in;
pub mod docx_out;
pub mod dom;
pub mod epub_in;
pub mod epub_out;
pub mod html;
pub mod html_out;
pub mod markdown;
pub mod markdown_out;
pub mod math;
pub mod package;
pub mod picture;
pub mod tasks;

use serde::{Deserialize, Deserializer, Serialize};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};

/// What an imported document's pictures are called until the program says
/// where it put them: `nex-media:image1.png`.
pub const MEDIA: &str = "nex-media:";

/// The deepest that blocks or styles may lie in each other in a document
/// that is taken from another process. (No reader makes deeper ones, see
/// `dom::MAX_DEPTH`, but one that was taken over by a file could.)
const MAX_NESTED: usize = 256;

/// Deserializes what is inside a block or a style, down to [`MAX_NESTED`].
fn nested<'de, D: Deserializer<'de>, T: Deserialize<'de>>(from: D) -> Result<T, D::Error> {
    thread_local!(static DEPTH: Cell<usize> = const { Cell::new(0) });
    let depth = DEPTH.get();
    if depth >= MAX_NESTED {
        return Err(serde::de::Error::custom("nested too deeply"));
    }
    DEPTH.set(depth + 1);
    let done = T::deserialize(from);
    DEPTH.set(depth);
    done
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    Docx,
    Epub,
    Html,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Docx => "docx",
            Format::Epub => "epub",
            Format::Html => "html",
        }
    }

    /// The format of a file, by its name.
    pub fn of_name(name: &str) -> Option<Format> {
        let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
        Some(match ext.as_str() {
            "docx" | "docm" | "dotx" | "dotm" => Format::Docx,
            "epub" => Format::Epub,
            "html" | "htm" | "xhtml" | "xht" => Format::Html,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub date: Option<String>,
    pub language: Option<String>,
    pub description: Option<String>,
    /// The cover picture (EPUB).
    pub cover: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub meta: Meta,
    pub blocks: Vec<Block>,
    /// The footnotes: their label and text.
    pub notes: Vec<(String, Vec<Block>)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Block {
    Heading {
        level: u8,
        id: String,
        text: Vec<Inline>,
    },
    Para(Vec<Inline>),
    Code {
        lang: String,
        text: String,
    },
    Quote {
        /// `note`, `tip`, `important`, `warning` or `caution`.
        alert: Option<String>,
        #[serde(deserialize_with = "nested")]
        blocks: Vec<Block>,
    },
    List {
        /// The first number of a numbered list.
        start: Option<u64>,
        /// No space between the items.
        tight: bool,
        #[serde(deserialize_with = "nested")]
        items: Vec<Item>,
    },
    Table(#[serde(deserialize_with = "nested")] Table),
    /// A formula on its own, in LaTeX.
    Math(String),
    /// A Mermaid diagram.
    Diagram(String),
    Rule,
    /// Terms and their definitions.
    Defs(#[serde(deserialize_with = "nested")] Vec<(Vec<Inline>, Vec<Vec<Block>>)>),
    Center(#[serde(deserialize_with = "nested")] Vec<Block>),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// A task, and whether it is done.
    pub task: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Align {
    #[default]
    None,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Table {
    pub align: Vec<Align>,
    /// The first row, the header.
    pub head: Vec<Vec<Block>>,
    pub rows: Vec<Vec<Vec<Block>>>,
}

impl Table {
    pub fn columns(&self) -> usize {
        self.rows
            .iter()
            .map(Vec::len)
            .chain([self.head.len()])
            .max()
            .unwrap_or(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Style {
    Strong,
    Emph,
    Strike,
    Under,
    Sup,
    Sub,
    Mark,
    Kbd,
    /// A `#tag` ([`TAG`]).
    Tag,
}

/// The HTML element around a `#tag` of a document read with
/// [`markdown::read_events`].
pub const TAG: &str = "nex-tag";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Inline {
    Text(String),
    Style(Style, #[serde(deserialize_with = "nested")] Vec<Inline>),
    Code(String),
    Link {
        url: String,
        title: String,
        #[serde(deserialize_with = "nested")]
        text: Vec<Inline>,
    },
    Image(Image),
    Math {
        tex: String,
        display: bool,
    },
    Break,
    /// A footnote's reference.
    Note(String),
    /// A place links lead to.
    Anchor(String),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Image {
    pub src: String,
    pub alt: String,
    pub title: String,
    /// The width it is shown at, in CSS pixels.
    pub width: Option<f32>,
}

/// Draws SVG as PNG, at a scale.
pub type SvgToPng<'a> = dyn Fn(&[u8], f32) -> Result<Vec<u8>, String> + 'a;
/// Makes a PNG file of another picture.
pub type ToPng<'a> = dyn Fn(&[u8]) -> Result<Vec<u8>, String> + 'a;

/// What the program gives an export.
pub struct Assets<'a> {
    /// The pictures of [`Document::image_sources`], or why there is none.
    pub images: &'a HashMap<String, Result<Vec<u8>, String>>,
    /// Draws a Mermaid diagram as SVG.
    pub diagram: &'a dyn Fn(&str) -> Result<String, String>,
    /// Draws SVG as PNG, at a scale.
    pub svg_to_png: &'a SvgToPng<'a>,
    /// Makes a PNG file of a picture of another kind (not SVG).
    pub to_png: &'a ToPng<'a>,
    /// The title of a document that names none (its file's name).
    pub fallback_title: &'a str,
    /// Now, as `2026-12-22T16:00:00Z`.
    pub now: &'a str,
}

/// An exported file.
#[derive(Debug, Clone, Default)]
pub struct Output {
    pub bytes: Vec<u8>,
    /// What could not be put in, a line each.
    pub warnings: Vec<String>,
}

/// An imported file.
#[derive(Debug, Clone, Default)]
pub struct Import {
    pub document: Document,
    /// The pictures it had: their file name and bytes. The document calls
    /// them [`MEDIA`] and the name.
    pub media: Vec<(String, Vec<u8>)>,
}

/// Writes `doc` as `format`.
pub fn export(doc: &Document, format: Format, assets: &Assets) -> Result<Output, String> {
    match format {
        Format::Docx => docx_out::write(doc, assets),
        Format::Epub => epub_out::write(doc, assets),
        Format::Html => Ok(html_out::write(doc, assets)),
    }
}

/// Reads a file of `format`.
pub fn import(bytes: &[u8], format: Format) -> Result<Import, String> {
    match format {
        Format::Docx => docx_in::read(bytes),
        Format::Epub => epub_in::read(bytes),
        Format::Html => Ok(html::read_file(bytes)),
    }
}

impl Import {
    /// Takes in the pictures a page names by a path beside it, so that they
    /// can be kept with the Markdown: `read(path)` has their bytes.
    pub fn take_pictures(&mut self, read: &dyn Fn(&str) -> Option<Vec<u8>>) {
        let media = &mut self.media;
        let mut names: HashMap<String, Option<String>> = HashMap::new();
        self.document.each_image(&mut |i| {
            if html_out::has_scheme(&i.src) || i.src.starts_with("//") {
                return;
            }
            let name = names.entry(i.src.clone()).or_insert_with(|| {
                let path = i.src.split(['?', '#']).next()?;
                let path = String::from_utf8_lossy(&html::percent_decode(path)).into_owned();
                let bytes = read(&path)?;
                let name = package::media_name(&path, &bytes, media)?;
                media.push((name.clone(), bytes));
                Some(name)
            });
            if let Some(name) = name {
                i.src = format!("{MEDIA}{name}");
            }
        });
    }

    /// The document as Markdown, its pictures found at `media(name)`.
    pub fn to_markdown(&self, media: &dyn Fn(&str) -> String) -> String {
        let mut doc = self.document.clone();
        doc.each_image(&mut |i| {
            if let Some(name) = i.src.strip_prefix(MEDIA) {
                i.src = media(name);
            }
        });
        if let Some(name) = doc
            .meta
            .cover
            .as_deref()
            .and_then(|c| c.strip_prefix(MEDIA))
        {
            doc.meta.cover = Some(media(name));
        }
        markdown_out::write(&doc)
    }
}

impl Document {
    /// Calls `f` for every run of text, pictures and the like.
    pub fn each_inlines(&mut self, f: &mut dyn FnMut(&mut Vec<Inline>)) {
        for b in self
            .blocks
            .iter_mut()
            .chain(self.notes.iter_mut().flat_map(|(_, b)| b.iter_mut()))
        {
            b.each_inlines(f);
        }
    }

    pub fn each_image(&mut self, f: &mut dyn FnMut(&mut Image)) {
        self.each_inlines(&mut |v| {
            for i in v {
                if let Inline::Image(i) = i {
                    f(i);
                }
            }
        });
    }

    /// The pictures the document names, each once.
    pub fn image_sources(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out: Vec<String> = Vec::new();
        self.clone().each_image(&mut |i| {
            if seen.insert(i.src.clone()) {
                out.push(i.src.clone());
            }
        });
        out.extend(self.meta.cover.clone().filter(|c| seen.insert(c.clone())));
        out
    }

    /// Names the headings without a name as GitHub does (`#my-heading`).
    pub fn name_headings(&mut self) {
        let mut slugs = Slugs::default();
        fn go(blocks: &mut [Block], slugs: &mut Slugs) {
            for b in blocks {
                match b {
                    Block::Heading { id, text, .. } => {
                        if id.is_empty() {
                            *id = slugs.next(&plain(text));
                        } else {
                            slugs.0.insert(id.clone());
                        }
                    }
                    Block::Quote { blocks, .. } | Block::Center(blocks) => go(blocks, slugs),
                    Block::List { items, .. } => {
                        for i in items {
                            go(&mut i.blocks, slugs);
                        }
                    }
                    _ => {}
                }
            }
        }
        go(&mut self.blocks, &mut slugs);
    }

    /// The title to show in a list of books or on a window.
    pub fn title(&self, fallback: &str) -> String {
        if let Some(t) = &self.meta.title {
            return t.clone();
        }
        self.blocks
            .iter()
            .find_map(|b| match b {
                Block::Heading { level: 1, text, .. } => {
                    Some(plain(text)).filter(|t| !t.is_empty())
                }
                _ => None,
            })
            .unwrap_or_else(|| fallback.to_string())
    }

    /// Whether the front matter's title is still to be shown: the document
    /// does not open with it.
    pub fn shows_title(&self) -> bool {
        let Some(title) = &self.meta.title else {
            return false;
        };
        !matches!(self.blocks.first(), Some(Block::Heading { level: 1, text, .. })
            if plain(text).trim().eq_ignore_ascii_case(title.trim()))
    }
}

impl Block {
    fn each_inlines(&mut self, f: &mut dyn FnMut(&mut Vec<Inline>)) {
        fn inl(v: &mut Vec<Inline>, f: &mut dyn FnMut(&mut Vec<Inline>)) {
            f(v);
            for i in v {
                match i {
                    Inline::Style(_, v) | Inline::Link { text: v, .. } => inl(v, f),
                    _ => {}
                }
            }
        }
        match self {
            Block::Heading { text, .. } | Block::Para(text) => inl(text, f),
            Block::Quote { blocks, .. } | Block::Center(blocks) => {
                blocks.iter_mut().for_each(|b| b.each_inlines(f))
            }
            Block::List { items, .. } => items
                .iter_mut()
                .flat_map(|i| i.blocks.iter_mut())
                .for_each(|b| b.each_inlines(f)),
            Block::Table(t) => t
                .head
                .iter_mut()
                .chain(t.rows.iter_mut().flatten())
                .flatten()
                .for_each(|b| b.each_inlines(f)),
            Block::Defs(defs) => {
                for (term, texts) in defs {
                    inl(term, f);
                    texts.iter_mut().flatten().for_each(|b| b.each_inlines(f));
                }
            }
            Block::Code { .. } | Block::Math(_) | Block::Diagram(_) | Block::Rule => {}
        }
    }
}

/// The text of `v` without its styles.
pub fn plain(v: &[Inline]) -> String {
    let mut s = String::new();
    for i in v {
        match i {
            Inline::Text(t) | Inline::Code(t) => s.push_str(t),
            Inline::Style(_, v) | Inline::Link { text: v, .. } => s.push_str(&plain(v)),
            Inline::Image(i) => s.push_str(&i.alt),
            Inline::Math { tex, .. } => s.push_str(tex),
            Inline::Break => s.push(' '),
            Inline::Note(_) | Inline::Anchor(_) => {}
        }
    }
    s
}

/// Heading names, as GitHub makes them.
#[derive(Default)]
pub struct Slugs(HashSet<String>);

impl Slugs {
    pub fn next(&mut self, text: &str) -> String {
        let mut slug = String::new();
        for c in text.trim().chars() {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                slug.extend(c.to_lowercase());
            } else if c == ' ' {
                slug.push('-');
            }
        }
        if slug.is_empty() {
            slug = "section".into();
        }
        let base = slug.clone();
        let mut n = 0;
        while self.0.contains(&slug) {
            n += 1;
            slug = format!("{base}-{n}");
        }
        self.0.insert(slug.clone());
        slug
    }
}

/// Whether text is read from right to left: its first letter is.
pub(crate) fn rtl(s: &str) -> bool {
    s.chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(|c| matches!(c as u32, 0x590..=0x8ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff))
}

/// `s` for XML and HTML text.
pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            // not allowed in XML
            '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            c => o.push(c),
        }
    }
    o
}

/// `s` for an attribute in double quotes.
pub fn attr_esc(s: &str) -> String {
    esc(s).replace('"', "&quot;").replace('\n', "&#10;")
}

/// Text as the documents have it: runs of the same style joined, spaces
/// outside the styles and only one of them, none at the ends.
pub(crate) fn tidy(v: Vec<Inline>) -> Vec<Inline> {
    let mut v = hoist(v);
    trim_start(&mut v);
    trim_end(&mut v);
    v
}

fn blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

fn hoist(v: Vec<Inline>) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::new();
    for i in v {
        match i {
            Inline::Text(t) => push_text(&mut out, &t),
            Inline::Style(s, inner) => {
                let mut inner = hoist(inner);
                // *foo * is not emphasis in Markdown: the space goes outside
                let before = trim_start(&mut inner);
                let after = trim_end(&mut inner);
                if before {
                    push_text(&mut out, " ");
                }
                let visible = !inner.is_empty();
                if visible {
                    match out.last_mut() {
                        Some(Inline::Style(last, v)) if *last == s => {
                            let mut joined = std::mem::take(v);
                            joined.extend(inner);
                            *v = hoist(joined);
                        }
                        // "a " + space + "b" in one style is one run
                        _ => out.push(Inline::Style(s, inner)),
                    }
                }
                if after && (visible || !before) {
                    push_text(&mut out, " ");
                }
            }
            Inline::Link { url, title, text } => {
                let mut text = hoist(text);
                // every link is underlined
                while let [Inline::Style(Style::Under, inner)] = text.as_mut_slice() {
                    text = std::mem::take(inner);
                }
                let before = trim_start(&mut text);
                let after = trim_end(&mut text);
                if before {
                    push_text(&mut out, " ");
                }
                match out.last_mut() {
                    Some(Inline::Link {
                        url: u, text: t, ..
                    }) if *u == url => {
                        let mut joined = std::mem::take(t);
                        joined.extend(text);
                        *t = hoist(joined);
                    }
                    _ if text.is_empty() => {}
                    _ => out.push(Inline::Link { url, title, text }),
                }
                if after {
                    push_text(&mut out, " ");
                }
            }
            Inline::Break => {
                trim_end(&mut out);
                out.push(Inline::Break);
            }
            i => out.push(i),
        }
    }
    // one style on both sides of a space: **a** **b** is **a b**
    let mut joined: Vec<Inline> = Vec::new();
    for i in out {
        if let Inline::Style(s, inner) = i {
            let n = joined.len();
            let same = n >= 2
                && matches!(&joined[n - 1], Inline::Text(t) if t == " ")
                && matches!(&joined[n - 2], Inline::Style(l, _) if *l == s)
                && !matches!(s, Style::Kbd | Style::Sup | Style::Sub | Style::Tag);
            if same {
                joined.pop();
                if let Some(Inline::Style(_, v)) = joined.last_mut() {
                    let mut all = std::mem::take(v);
                    all.push(Inline::Text(" ".into()));
                    all.extend(inner);
                    *v = hoist(all);
                }
            } else {
                joined.push(Inline::Style(s, inner));
            }
        } else {
            joined.push(i);
        }
    }
    joined
}

fn ends_blank(v: &[Inline]) -> bool {
    match v.last() {
        Some(Inline::Text(t)) => t.ends_with(blank),
        Some(Inline::Break) => true,
        _ => false,
    }
}

fn push_text(out: &mut Vec<Inline>, t: &str) {
    let mut s = String::new();
    let mut space = ends_blank(out);
    for c in t.chars() {
        if blank(c) {
            if !space {
                s.push(' ');
            }
            space = true;
        } else {
            s.push(c);
            space = false;
        }
    }
    if s.is_empty() {
        return;
    }
    if let Some(Inline::Text(last)) = out.last_mut() {
        last.push_str(&s);
    } else {
        out.push(Inline::Text(s));
    }
}

/// Removes the space at the start; true when there was some.
fn trim_start(v: &mut Vec<Inline>) -> bool {
    let mut any = false;
    // an anchor has no width
    let at = v
        .iter()
        .position(|i| !matches!(i, Inline::Anchor(_)))
        .unwrap_or(0);
    while at < v.len() {
        match &mut v[at] {
            Inline::Text(t) => {
                let cut = t.trim_start_matches(blank).to_string();
                any |= cut.len() != t.len();
                *t = cut;
                if !t.is_empty() {
                    break;
                }
                v.remove(at);
            }
            Inline::Break => {
                v.remove(at);
                any = true;
            }
            _ => break,
        }
    }
    any
}

fn trim_end(v: &mut Vec<Inline>) -> bool {
    let mut any = false;
    loop {
        match v.last_mut() {
            Some(Inline::Text(t)) => {
                let cut = t.trim_end_matches(blank).len();
                any |= cut != t.len();
                t.truncate(cut);
                if !t.is_empty() {
                    break;
                }
                v.pop();
            }
            Some(Inline::Break) => {
                v.pop();
                any = true;
            }
            _ => break,
        }
    }
    any
}

/// A paragraph, or the formula it is.
pub(crate) fn paragraph(v: Vec<Inline>) -> Vec<Block> {
    let v = tidy(v);
    if v.is_empty() {
        return Vec::new();
    }
    if let [Inline::Math { tex, display: true }] = v.as_slice() {
        return vec![Block::Math(tex.clone())];
    }
    vec![Block::Para(v)]
}

/// Pictures without the caption under them that only says what their
/// description does.
pub(crate) fn without_caption(mut v: Vec<Block>) -> Vec<Block> {
    let mut i = 1;
    while i < v.len() {
        let same = match (&v[i - 1], &v[i]) {
            (Block::Para(p), Block::Para(c)) => {
                matches!(p.as_slice(), [Inline::Image(i)] if !i.alt.is_empty() && plain(c) == i.alt)
            }
            _ => false,
        };
        if same {
            v.remove(i);
        } else {
            i += 1;
        }
    }
    v
}

#[cfg(test)]
mod tests;
