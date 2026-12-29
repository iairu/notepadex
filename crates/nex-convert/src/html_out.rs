//! Writes HTML: one file with its pictures, diagrams and style inside, and
//! the chapters of EPUB books.

use crate::picture::{Kind, Picture, Pictures};
use crate::{attr_esc, esc, math, Align, Assets, Block, Document, Inline, Item, Output, Style};
use base64::Engine;
use std::collections::HashMap;

/// The kinds of pictures browsers show.
const WEB: &[Kind] = &[
    Kind::Png,
    Kind::Jpeg,
    Kind::Gif,
    Kind::Webp,
    Kind::Svg,
    Kind::Bmp,
    Kind::Ico,
];

/// The style of a page.
pub const CSS: &str = include_str!("export.css");

/// Draws what a page of a website has in files beside it. The addresses in
/// the document are those of the website already.
pub trait Page {
    /// Code in colours, as HTML; None to show it plain.
    fn code(&mut self, lang: &str, text: &str) -> Option<String>;
    /// A [`Block::Diagram`], as HTML.
    fn diagram(&mut self, source: &str) -> String;
    /// A picture, as HTML.
    fn image(&mut self, image: &crate::Image) -> String;
}

/// The blocks and notes of `doc` as HTML, without a page around them.
pub fn fragment(doc: &Document, assets: &Assets, page: &mut dyn Page) -> Output {
    let mut place = |_: Picture| String::new();
    let mut w = Writer::new(doc, assets, false, WEB, &mut place);
    w.page = Some(page);
    let mut body = w.blocks(&doc.blocks);
    body.push_str(&w.notes());
    Output {
        bytes: body.into_bytes(),
        warnings: std::mem::take(&mut w.pictures.warnings),
    }
}

pub fn write(doc: &Document, assets: &Assets) -> Output {
    let mut place = |p: Picture| {
        format!(
            "data:{};base64,{}",
            p.kind.mime(),
            base64::engine::general_purpose::STANDARD.encode(&p.bytes)
        )
    };
    let mut w = Writer::new(doc, assets, false, WEB, &mut place);
    let mut body = String::new();
    if doc.shows_title() {
        body.push_str(&title_block(doc));
    }
    body.push_str(&w.blocks(&doc.blocks));
    body.push_str(&w.notes());
    let warnings = std::mem::take(&mut w.pictures.warnings);
    let m = &doc.meta;
    let mut head = String::new();
    for a in &m.authors {
        head.push_str(&format!(
            "<meta name=\"author\" content=\"{}\">\n",
            attr_esc(a)
        ));
    }
    if let Some(d) = &m.description {
        head.push_str(&format!(
            "<meta name=\"description\" content=\"{}\">\n",
            attr_esc(d)
        ));
    }
    let html = format!(
        "<!DOCTYPE html>\n<html lang=\"{}\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<meta name=\"generator\" content=\"NotepadEX\">\n{head}<title>{}</title>\n<style>\n{CSS}</style>\n</head>\n<body>\n<main>\n{body}</main>\n</body>\n</html>\n",
        attr_esc(language(doc)),
        esc(&doc.title(assets.fallback_title)),
    );
    Output {
        bytes: html.into_bytes(),
        warnings,
    }
}

pub(crate) fn language(doc: &Document) -> &str {
    doc.meta
        .language
        .as_deref()
        .filter(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .unwrap_or("en")
}

pub(crate) fn title_block(doc: &Document) -> String {
    let m = &doc.meta;
    let mut s = format!(
        "<header>\n<h1 class=\"title\">{}</h1>\n",
        esc(m.title.as_deref().unwrap_or(""))
    );
    if !m.authors.is_empty() {
        s.push_str(&format!(
            "<p class=\"author\">{}</p>\n",
            esc(&m.authors.join(", "))
        ));
    }
    if let Some(d) = &m.date {
        s.push_str(&format!("<p class=\"date\">{}</p>\n", esc(d)));
    }
    s.push_str("</header>\n");
    s
}

/// Writes blocks as HTML that is XML too.
pub(crate) struct Writer<'a> {
    doc: &'a Document,
    pub pictures: Pictures<'a>,
    /// An EPUB chapter: the notes have the names of the book.
    epub: bool,
    /// A page of a website.
    page: Option<&'a mut dyn Page>,
    kinds: &'static [Kind],
    /// Puts a picture where the page finds it; returns its address.
    place: &'a mut dyn FnMut(Picture) -> String,
    placed: HashMap<String, Option<(String, f32, f32)>>,
    /// The notes referred to so far, and not written yet.
    waiting: Vec<String>,
    referred: HashMap<String, usize>,
    /// The file each place of the book is in.
    pub files: HashMap<String, String>,
    pub file: String,
}

impl<'a> Writer<'a> {
    pub fn new(
        doc: &'a Document,
        assets: &'a Assets<'a>,
        epub: bool,
        kinds: &'static [Kind],
        place: &'a mut dyn FnMut(Picture) -> String,
    ) -> Self {
        Writer {
            doc,
            pictures: Pictures::new(assets),
            epub,
            page: None,
            kinds,
            place,
            placed: HashMap::new(),
            waiting: Vec::new(),
            referred: HashMap::new(),
            files: HashMap::new(),
            file: String::new(),
        }
    }

    pub fn blocks(&mut self, blocks: &[Block]) -> String {
        blocks.iter().map(|b| self.block(b)).collect()
    }

    fn number(&self, note: &str) -> Option<usize> {
        self.doc
            .notes
            .iter()
            .position(|(n, _)| n == note)
            .map(|i| i + 1)
    }

    /// The notes referred to since the last time.
    pub fn notes(&mut self) -> String {
        let mut items = String::new();
        let mut i = 0;
        // a note may refer to another
        while i < self.waiting.len() {
            let label = self.waiting[i].clone();
            i += 1;
            let Some(n) = self.number(&label) else {
                continue;
            };
            let blocks = self.doc.notes[n - 1].1.clone();
            let mut text = self.blocks(&blocks);
            let back = format!(
                " <a href=\"#fnref{n}\" class=\"footnote-back\" role=\"doc-backlink\" aria-label=\"Back\">↩\u{fe0e}</a>"
            );
            match text.strip_suffix("</p>\n") {
                Some(t) => text = format!("{t}{back}</p>\n"),
                None => text.push_str(&format!("<p>{back}</p>\n")),
            }
            let epub = if self.epub {
                " epub:type=\"footnote\" role=\"doc-footnote\""
            } else {
                ""
            };
            if self.epub {
                items.push_str(&format!(
                    "<aside id=\"fn{n}\"{epub}>\n<div class=\"number\">{n}.</div>\n{text}</aside>\n"
                ));
            } else {
                items.push_str(&format!("<li id=\"fn{n}\" value=\"{n}\">{text}</li>\n"));
            }
        }
        self.waiting.clear();
        if items.is_empty() {
            return items;
        }
        if self.epub {
            format!(
                "<section class=\"footnotes\" epub:type=\"footnotes\">\n<hr/>\n{items}</section>\n"
            )
        } else {
            format!("<section class=\"footnotes\" role=\"doc-endnotes\">\n<hr/>\n<ol>\n{items}</ol>\n</section>\n")
        }
    }

    fn block(&mut self, b: &Block) -> String {
        match b {
            Block::Heading { level, id, text } => {
                let l = (*level).clamp(1, 6);
                format!(
                    "<h{l} id=\"{}\"{}>{}</h{l}>\n",
                    attr_esc(&place_name(id)),
                    direction(text),
                    self.inlines(text)
                )
            }
            Block::Para(v) => format!("<p{}>{}</p>\n", direction(v), self.inlines(v)),
            Block::Code { lang, text } => {
                let class = if lang.is_empty() {
                    String::new()
                } else {
                    format!(" class=\"language-{}\"", attr_esc(lang))
                };
                let coloured = self.page.as_mut().and_then(|p| p.code(lang, text));
                let text = coloured.unwrap_or_else(|| esc(text));
                format!("<pre><code{class}>{text}\n</code></pre>\n")
            }
            Block::Quote {
                alert: Some(a),
                blocks,
            } => {
                let mut title = a.clone();
                title[..1].make_ascii_uppercase();
                format!(
                    "<blockquote class=\"markdown-alert markdown-alert-{a}\">\n<p class=\"markdown-alert-title\">{title}</p>\n{}</blockquote>\n",
                    self.blocks(blocks)
                )
            }
            Block::Quote { blocks, .. } => {
                format!("<blockquote>\n{}</blockquote>\n", self.blocks(blocks))
            }
            Block::List {
                start,
                tight,
                items,
            } => self.list(*start, *tight, items),
            Block::Table(t) => {
                let mut s = String::from("<div class=\"table\"><table>\n");
                for (r, row) in std::iter::once(&t.head).chain(&t.rows).enumerate() {
                    s.push_str(match r {
                        0 => "<thead>\n<tr>",
                        1 => "<tbody>\n<tr>",
                        _ => "<tr>",
                    });
                    let tag = if r == 0 { "th" } else { "td" };
                    for i in 0..t.columns() {
                        let align = match t.align.get(i) {
                            Some(Align::Left) => " style=\"text-align: left\"",
                            Some(Align::Center) => " style=\"text-align: center\"",
                            Some(Align::Right) => " style=\"text-align: right\"",
                            _ => "",
                        };
                        let cell = match row.get(i).map(Vec::as_slice) {
                            None => String::new(),
                            Some([Block::Para(v)]) => self.inlines(v),
                            Some(b) => self.blocks(b),
                        };
                        s.push_str(&format!("<{tag}{align}>{cell}</{tag}>"));
                    }
                    s.push_str("</tr>\n");
                    if r == 0 {
                        s.push_str("</thead>\n");
                    }
                }
                if !t.rows.is_empty() {
                    s.push_str("</tbody>\n");
                }
                s.push_str("</table></div>\n");
                s
            }
            Block::Math(tex) => match self.pictures.math(tex, true) {
                Some(m) => format!(
                    "<div class=\"math\">{}</div>\n",
                    math::to_mathml(&m, tex, true)
                ),
                None => format!("<pre class=\"math\"><code>{}</code></pre>\n", esc(tex)),
            },
            Block::Diagram(source) => {
                if let Some(page) = &mut self.page {
                    return page.diagram(source);
                }
                let key = format!("mermaid:{source}");
                if !self.placed.contains_key(&key) {
                    let p = self.pictures.diagram(source, self.kinds);
                    let p = p.map(|p| {
                        let (w, h) = (p.width, p.height);
                        ((self.place)(p), w, h)
                    });
                    self.placed.insert(key.clone(), p);
                }
                match &self.placed[&key] {
                    Some((url, w, _)) => format!(
                        "<figure class=\"diagram\" data-mermaid=\"{}\"><img src=\"{}\" alt=\"Diagram\" width=\"{}\"/></figure>\n",
                        attr_esc(source),
                        attr_esc(url),
                        w.round()
                    ),
                    None => format!(
                        "<pre><code class=\"language-mermaid\">{}</code></pre>\n",
                        esc(source)
                    ),
                }
            }
            Block::Rule => "<hr/>\n".into(),
            Block::Defs(defs) => {
                let mut s = String::from("<dl>\n");
                for (term, texts) in defs {
                    s.push_str(&format!("<dt>{}</dt>\n", self.inlines(term)));
                    for t in texts {
                        s.push_str(&format!("<dd>{}</dd>\n", self.tight(t)));
                    }
                }
                s.push_str("</dl>\n");
                s
            }
            Block::Center(b) => format!(
                "<div class=\"center\" style=\"text-align: center\">\n{}</div>\n",
                self.blocks(b)
            ),
        }
    }

    /// Blocks with the paragraphs' text on its own, as in a tight list.
    fn tight(&mut self, blocks: &[Block]) -> String {
        let mut s = String::new();
        for b in blocks {
            match b {
                Block::Para(v) => {
                    if !s.is_empty() && !s.ends_with('\n') {
                        s.push_str("<br/>");
                    }
                    s.push_str(&self.inlines(v))
                }
                b => {
                    if !s.is_empty() && !s.ends_with('\n') {
                        s.push('\n');
                    }
                    s.push_str(&self.block(b))
                }
            }
        }
        s
    }

    fn list(&mut self, start: Option<u64>, tight: bool, items: &[Item]) -> String {
        let tasks = !items.is_empty() && items.iter().all(|i| i.task.is_some());
        let class = if tasks { " class=\"tasks\"" } else { "" };
        let (open, close) = match start {
            None => (format!("<ul{class}>\n"), "</ul>\n"),
            Some(1) => (format!("<ol{class}>\n"), "</ol>\n"),
            Some(n) => (format!("<ol start=\"{n}\"{class}>\n"), "</ol>\n"),
        };
        let mut s = open;
        for i in items {
            let task = match i.task {
                None => "",
                // e-book readers show no boxes to tick
                Some(done) if self.epub => {
                    if done {
                        "☑ "
                    } else {
                        "☐ "
                    }
                }
                Some(true) => {
                    "<input type=\"checkbox\" disabled=\"disabled\" checked=\"checked\"/> "
                }
                Some(false) => "<input type=\"checkbox\" disabled=\"disabled\"/> ",
            };
            let body = if tight || i.blocks.is_empty() {
                format!("{task}{}", self.tight(&i.blocks))
            } else {
                let b = self.blocks(&i.blocks);
                match b.strip_prefix("<p>") {
                    Some(rest) => format!("<p>{task}{rest}"),
                    None => format!("{task}{b}"),
                }
            };
            // (a task has its box in place of a bullet)
            let class = match i.task {
                Some(_) if start.is_none() => " class=\"task\"",
                _ => "",
            };
            s.push_str(&format!("<li{class}>{body}</li>\n"));
        }
        s.push_str(close);
        s
    }

    fn inlines(&mut self, v: &[Inline]) -> String {
        let mut s = String::new();
        for i in v {
            match i {
                Inline::Text(t) => s.push_str(&esc(t)),
                Inline::Style(style, v) => {
                    let tag = match style {
                        Style::Strong => "strong",
                        Style::Emph => "em",
                        Style::Strike => "del",
                        Style::Under => "u",
                        Style::Sup => "sup",
                        Style::Sub => "sub",
                        Style::Mark => "mark",
                        Style::Kbd => "kbd",
                        Style::Tag => "span",
                    };
                    s.push_str(&format!("<{tag}>{}</{tag}>", self.inlines(v)));
                }
                Inline::Code(t) => s.push_str(&format!("<code>{}</code>", esc(t))),
                Inline::Link { url, title, text } => {
                    let text = self.inlines(text);
                    let Some(url) = self.link(url) else {
                        s.push_str(&text);
                        continue;
                    };
                    let title = if title.is_empty() {
                        String::new()
                    } else {
                        format!(" title=\"{}\"", attr_esc(title))
                    };
                    s.push_str(&format!("<a href=\"{}\"{title}>{text}</a>", attr_esc(&url)));
                }
                Inline::Image(i) => s.push_str(&self.image(i)),
                Inline::Math { tex, display } => match self.pictures.math(tex, *display) {
                    Some(m) => s.push_str(&math::to_mathml(&m, tex, *display)),
                    None => s.push_str(&format!("<code>{}</code>", esc(tex))),
                },
                Inline::Break => s.push_str("<br/>\n"),
                Inline::Note(label) => {
                    let Some(n) = self.number(label) else {
                        continue;
                    };
                    if !self.waiting.contains(label) {
                        self.waiting.push(label.clone());
                    }
                    let times = self.referred.entry(label.clone()).or_default();
                    *times += 1;
                    // only the first can be come back to
                    let id = if *times == 1 {
                        format!(" id=\"fnref{n}\"")
                    } else {
                        String::new()
                    };
                    let epub = if self.epub {
                        " epub:type=\"noteref\""
                    } else {
                        ""
                    };
                    s.push_str(&format!(
                        "<sup><a href=\"#fn{n}\"{id} class=\"footnote-ref\"{epub} role=\"doc-noteref\">{n}</a></sup>"
                    ));
                }
                Inline::Anchor(a) => {
                    s.push_str(&format!("<a id=\"{}\"></a>", attr_esc(&place_name(a))))
                }
            }
        }
        s
    }

    /// Where a link goes; None when it goes nowhere from here.
    fn link(&self, url: &str) -> Option<String> {
        let Some(place) = url.strip_prefix('#') else {
            if self.epub && !has_scheme(url) {
                // a file beside the document is not in the book
                return None;
            }
            return Some(url.to_string());
        };
        if !self.epub {
            return Some(format!("#{}", place_name(place)));
        }
        let place = String::from_utf8_lossy(&crate::html::percent_decode(place)).into_owned();
        let file = self.files.get(&place)?;
        Some(if *file == self.file {
            format!("#{}", place_name(&place))
        } else {
            format!("{file}#{}", place_name(&place))
        })
    }

    fn image(&mut self, i: &crate::Image) -> String {
        if let Some(page) = &mut self.page {
            return page.image(i);
        }
        if !self.placed.contains_key(&i.src) {
            let p = self.pictures.get(&i.src, self.kinds).map(|p| {
                let (w, h) = (p.width, p.height);
                ((self.place)(p), w, h)
            });
            self.placed.insert(i.src.clone(), p);
        }
        let title = if i.title.is_empty() {
            String::new()
        } else {
            format!(" title=\"{}\"", attr_esc(&i.title))
        };
        let width = match i.width {
            Some(w) => format!(" width=\"{}\"", w.round()),
            None => String::new(),
        };
        let alt = attr_esc(&i.alt);
        match &self.placed[&i.src] {
            Some((url, _, _)) => {
                format!(
                    "<img src=\"{}\" alt=\"{alt}\"{title}{width}/>",
                    attr_esc(url)
                )
            }
            // a web page can still find it on the web
            None if !self.epub && (i.src.starts_with("http:") || i.src.starts_with("https:")) => {
                format!(
                    "<img src=\"{}\" alt=\"{alt}\"{title}{width}/>",
                    attr_esc(&i.src)
                )
            }
            None => format!(
                "<em>[{}]</em>",
                if i.alt.is_empty() { "picture" } else { &alt }
            ),
        }
    }
}

fn direction(v: &[Inline]) -> &'static str {
    if crate::rtl(&crate::plain(v)) {
        " dir=\"rtl\""
    } else {
        ""
    }
}

/// Whether an address names its protocol (`https:`, `mailto:`).
pub fn has_scheme(url: &str) -> bool {
    url.split_once(':').is_some_and(|(s, _)| {
        s.len() > 1
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    })
}

/// `id` as the pages have it: a name an XML `id` may have.
pub fn place_name(id: &str) -> String {
    let id: String = id
        .chars()
        .map(|c| if c.is_whitespace() { '-' } else { c })
        .collect();
    if id.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        id
    } else {
        format!("s-{id}")
    }
}
