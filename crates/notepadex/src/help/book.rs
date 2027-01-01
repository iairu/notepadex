//! The text of the Help Book: the pages of the documentation in English and
//! its translations (`website/content/docs/<language>`), the same ones as on
//! notepadex.com/docs, put into the program by build.rs. They are HTML, of
//! which only a small set of tags is used; [`parse`] turns a page into
//! [`Block`]s that [`super::view`] draws.

use std::collections::HashMap;
use std::sync::OnceLock;

/// Where a page of the website is, for links that leave the book.
const SITE: &str = "https://www.notepadex.com";
const REPO: &str = "https://github.com/iairu/notepadex";

/// The key of the first page.
pub const HOME: &str = "index";
/// The section made from the running program ([`super::reference`]).
pub const REFERENCE: &str = "reference";

/// A piece of a line, all in one look.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    /// A key of the keyboard.
    pub kbd: bool,
    /// Shown as it is, also on a Mac: `<kbd data-fixed="">`.
    pub fixed: bool,
    pub link: Option<String>,
}

pub type Line = Vec<Span>;

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading {
        level: u8,
        id: String,
        text: Line,
    },
    Text(Line),
    List {
        ordered: bool,
        items: Vec<Vec<Block>>,
    },
    Table {
        head: Vec<Line>,
        rows: Vec<Vec<Line>>,
    },
    Picture {
        name: String,
        alt: String,
        caption: Line,
    },
    Code(String),
    /// A note in a box.
    Callout(Vec<Block>),
    /// What differs by platform: the platforms, the tab's name, the text.
    Platforms(Vec<(Vec<String>, String, Vec<Block>)>),
    Question {
        question: Line,
        answer: Vec<Block>,
    },
    /// Links to other pages, each with a line about it: address, title, text.
    Cards(Vec<(String, String, String)>),
}

#[derive(Debug, Clone, Default)]
pub struct Page {
    /// "code/git"; a section's overview is "code", the first page "index".
    pub key: String,
    pub title: String,
    /// The name in the list of pages.
    pub nav: String,
    pub description: String,
    pub blocks: Vec<Block>,
    /// The same as `blocks`, as plain text in lower case, to search.
    pub plain: Vec<String>,
}

impl Page {
    pub fn new(key: &str, title: &str, description: &str, blocks: Vec<Block>) -> Page {
        let plain = blocks.iter().map(|b| plain(b).to_lowercase()).collect();
        Page {
            key: key.into(),
            title: title.into(),
            nav: title.into(),
            description: description.into(),
            blocks,
            plain,
        }
    }

    /// The headings: level, id, text and the block each one is.
    pub fn headings(&self) -> impl Iterator<Item = (u8, &str, String, usize)> {
        self.blocks.iter().enumerate().filter_map(|(i, b)| match b {
            Block::Heading { level, id, text } => Some((*level, id.as_str(), line_text(text), i)),
            _ => None,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct Section {
    pub title: String,
    /// Indices in [`Book::pages`]; the first is the section's overview.
    pub pages: Vec<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct Book {
    /// Another one for each book made (super::the_book).
    pub serial: u64,
    pub sections: Vec<Section>,
    pub pages: Vec<Page>,
}

impl Book {
    pub fn find(&self, key: &str) -> Option<usize> {
        self.pages.iter().position(|p| p.key == key)
    }

    /// Adds a section, its overview first.
    pub fn push(&mut self, title: &str, pages: Vec<Page>) {
        let first = self.pages.len();
        self.sections.push(Section {
            title: title.into(),
            pages: (first..first + pages.len()).collect(),
        });
        self.pages.extend(pages);
    }
}

/// The documentation in English, without the reference section.
pub fn guides() -> &'static Book {
    static BOOK: OnceLock<Book> = OnceLock::new();
    BOOK.get_or_init(|| {
        let mut book = Book::default();
        for page in read(&packed("en").unwrap_or_default()) {
            let at = book.pages.len();
            if page.key.contains('/') {
                if let Some(s) = book.sections.last_mut() {
                    s.pages.push(at);
                }
            } else if page.key != HOME {
                book.sections.push(Section {
                    title: page.nav.clone(),
                    pages: vec![at],
                });
            }
            book.pages.push(page);
        }
        book
    })
}

/// The pages of a language as build.rs packed them; None when the program
/// does not have them.
pub fn packed(code: &str) -> Option<String> {
    let bytes = crate::resources::HELP_PAGES
        .iter()
        .find(|(c, _)| *c == code)?
        .1();
    let text = miniz_oxide::inflate::decompress_to_vec(bytes).ok()?;
    Some(String::from_utf8_lossy(&text).into_owned())
}

/// The pages of `text`: each is `\u{1}key\n` and its HTML.
fn read(text: &str) -> impl Iterator<Item = Page> + '_ {
    text.split('\u{1}')
        .filter_map(|part| part.split_once('\n'))
        .map(|(key, html)| parse_page(key, html))
}

/// The guides with the translated pages of `text`. What is not translated
/// yet is in English, as on the website: a page, or a section of one.
pub fn translated(text: &str) -> Book {
    let mut book = guides().clone();
    for page in read(text) {
        let Some(at) = book.find(&page.key) else {
            continue;
        };
        if let Some(whole) = with_english(page, &book.pages[at]) {
            book.pages[at] = whole;
        }
    }
    for s in &mut book.sections {
        s.title.clone_from(&book.pages[s.pages[0]].nav);
    }
    book
}

/// The headings (by id) that the translations of each page have, in their
/// order: `website/content/docs/translated.json`.
fn translated_headings(page: &str) -> Option<&'static Vec<String>> {
    static LISTS: OnceLock<HashMap<String, Vec<String>>> = OnceLock::new();
    let lists = LISTS.get_or_init(|| {
        let text = include_str!("../../../../website/content/docs/translated.json");
        serde_json::from_str(text).unwrap_or_default()
    });
    lists.get(page)
}

/// What is before the first heading of a page, and each heading with what
/// follows it.
fn sections_of(blocks: Vec<Block>) -> (Vec<Block>, Vec<Vec<Block>>) {
    let (mut intro, mut sections) = (Vec::new(), Vec::<Vec<Block>>::new());
    for b in blocks {
        if matches!(b, Block::Heading { level: 2 | 3, .. }) {
            sections.push(vec![b]);
        } else {
            sections.last_mut().unwrap_or(&mut intro).push(b);
        }
    }
    (intro, sections)
}

/// A translated page with the sections of the English one, `fitTranslation`
/// of docs.mjs: its own ones, and in English those it does not have. Its
/// headings get the English ids, which the links have. None when it fits
/// neither translated.json nor the English page.
fn with_english(own: Page, english: &Page) -> Option<Page> {
    let (mut blocks, mut own_sections) = sections_of(own.blocks);
    let (_, sections) = sections_of(english.blocks.clone());
    let list = translated_headings(&own.key).filter(|l| l.len() == own_sections.len());
    if list.is_none() && own_sections.len() != sections.len() {
        return None;
    }
    for (i, section) in sections.into_iter().enumerate() {
        let Some(Block::Heading { id, text, .. }) = section.first() else {
            continue;
        };
        let at = match list {
            // the id of a heading comes from its text until it is given another
            Some(l) => l
                .iter()
                .position(|x| x == id)
                .or_else(|| l.iter().position(|x| *x == slug(&line_text(text)))),
            None => Some(i),
        };
        let translated = at
            .map(|at| std::mem::take(&mut own_sections[at]))
            .filter(|s| !s.is_empty());
        let id_in_english = id.clone();
        let mut section = translated.unwrap_or(section);
        if let Some(Block::Heading { id, .. }) = section.first_mut() {
            *id = id_in_english;
        }
        blocks.extend(section);
    }
    // a name the documentation keeps in English ("Integrations") is called
    // here as in the menus and in Preferences
    let name = |own: &str, english: &str| match own == english {
        true => crate::native_lang::ui(own).into_owned(),
        false => own.to_string(),
    };
    let title = name(&own.title, &english.title);
    let mut page = Page::new(&own.key, &title, &own.description, blocks);
    page.nav = name(&own.nav, &english.nav);
    Some(page)
}

/// The guides with the shortcuts of a Mac. Vim's and Helix's keys are
/// pressed with Control there too.
pub fn for_mac(book: &mut Book) {
    for page in &mut book.pages {
        if page.key == "editing/vim-and-helix" {
            continue;
        }
        page.blocks.iter_mut().for_each(with_cmd);
        page.plain = page
            .blocks
            .iter()
            .map(|b| plain(b).to_lowercase())
            .collect();
    }
}

fn with_cmd(b: &mut Block) {
    fn line(l: &mut Line) {
        for s in l.iter_mut().filter(|s| !s.code && !s.fixed) {
            s.text = crate::shortcuts::shown(&s.text);
        }
    }
    match b {
        Block::Heading { text, .. } | Block::Text(text) => line(text),
        Block::List { items, .. } => items.iter_mut().flatten().for_each(with_cmd),
        Block::Table { head, rows } => {
            head.iter_mut().for_each(line);
            rows.iter_mut().flatten().for_each(line);
        }
        Block::Picture { caption, .. } => line(caption),
        Block::Code(_) => {}
        Block::Callout(blocks) => blocks.iter_mut().for_each(with_cmd),
        Block::Platforms(list) => {
            // (what the others press is said to them)
            let mac = list.iter_mut().filter(|p| p.0.iter().any(|k| k == "mac"));
            mac.flat_map(|p| &mut p.2).for_each(with_cmd);
        }
        Block::Question { question, answer } => {
            line(question);
            answer.iter_mut().for_each(with_cmd);
        }
        Block::Cards(cards) => {
            for (_, title, text) in cards {
                *title = crate::shortcuts::shown(title);
                *text = crate::shortcuts::shown(text);
            }
        }
    }
}

/// A page with the comment of its title and description before it.
pub fn parse_page(key: &str, html: &str) -> Page {
    let (head, body) = html
        .strip_prefix("<!--")
        .and_then(|r| r.split_once("-->"))
        .unwrap_or(("", html));
    let meta = |name: &str| {
        head.lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.trim() == name)
            .map(|(_, v)| unescape(v.trim()))
    };
    let title = meta("title").unwrap_or_else(|| key.into());
    let mut page = Page::new(
        key,
        &title,
        &meta("description").unwrap_or_default(),
        parse(body),
    );
    page.nav = meta("nav").unwrap_or(title);
    page
}

/// Where a link goes.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// A page of the book, and a heading on it.
    Page(String, Option<String>),
    /// A setting: page of Preferences and control.
    Setting(usize, String),
    Web(String),
}

/// `from` is the page the link is on.
pub fn target(href: &str, from: &str) -> Target {
    let (path, anchor) = match href.split_once('#') {
        Some((p, a)) => (p, Some(a.to_string())),
        None => (href, None),
    };
    if path.is_empty() {
        return Target::Page(from.into(), anchor);
    }
    if let Some(setting) = href.strip_prefix("setting:") {
        if let Some((page, key)) = setting.split_once(':') {
            if let Ok(page) = page.parse() {
                return Target::Setting(page, key.into());
            }
        }
    }
    if let Some(rest) = path.strip_prefix("/docs/") {
        let key = rest.trim_matches('/');
        let key = if key.is_empty() { HOME } else { key };
        return Target::Page(key.into(), anchor);
    }
    if path.starts_with('/') {
        return Target::Web(format!("{SITE}{href}"));
    }
    Target::Web(href.into())
}

pub fn line_text(line: &[Span]) -> String {
    line.iter().map(|s| s.text.as_str()).collect()
}

/// The words of a block.
fn plain(b: &Block) -> String {
    let all = |blocks: &[Block]| blocks.iter().map(plain).collect::<Vec<_>>().join(" ");
    match b {
        Block::Heading { text, .. } | Block::Text(text) => line_text(text),
        Block::List { items, .. } => items.iter().map(|i| all(i)).collect::<Vec<_>>().join(" "),
        Block::Table { head, rows } => std::iter::once(head)
            .chain(rows)
            .flatten()
            .map(|c| line_text(c))
            .collect::<Vec<_>>()
            .join(" "),
        Block::Picture { caption, .. } => line_text(caption),
        Block::Code(t) => t.clone(),
        Block::Callout(b) => all(b),
        Block::Platforms(p) => p
            .iter()
            .map(|(_, _, b)| all(b))
            .collect::<Vec<_>>()
            .join(" "),
        Block::Question { question, answer } => format!("{} {}", line_text(question), all(answer)),
        Block::Cards(c) => c
            .iter()
            .map(|(_, a, b)| format!("{a} {b}"))
            .collect::<Vec<_>>()
            .join(" "),
    }
}

// ---- HTML ---------------------------------------------------------------------

#[derive(Debug)]
enum Node {
    Text(String),
    Tag {
        name: String,
        attrs: Vec<(String, String)>,
        children: Vec<Node>,
    },
}

impl Node {
    fn attr(&self, name: &str) -> Option<&str> {
        match self {
            Node::Tag { attrs, .. } => attrs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str()),
            Node::Text(_) => None,
        }
    }
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", "\u{a0}")
        .replace("&minus;", "\u{2212}")
        .replace("&amp;", "&")
}

/// The attributes of a tag: `a="b" c="d"`.
fn attributes(mut s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    while let Some((name, rest)) = s.split_once("=\"") {
        let Some((value, rest)) = rest.split_once('"') else {
            break;
        };
        out.push((name.trim().to_string(), unescape(value)));
        s = rest;
    }
    out
}

/// The tree of `html`. A closing tag without its opening one is left out,
/// and what is still open at the end is closed there.
fn tree(html: &str) -> Vec<Node> {
    type Open = (String, Vec<(String, String)>, Vec<Node>);
    let mut stack: Vec<Open> = vec![Default::default()];
    fn close(stack: &mut Vec<Open>) {
        if let Some((name, attrs, children)) = stack.pop() {
            if let Some(top) = stack.last_mut() {
                top.2.push(Node::Tag {
                    name,
                    attrs,
                    children,
                });
            }
        }
    }
    let mut rest = html;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.split_once("-->").map_or("", |(_, r)| r);
        } else if let Some(r) = rest.strip_prefix("</") {
            let (name, r) = r.split_once('>').unwrap_or((r, ""));
            rest = r;
            if let Some(at) = stack.iter().rposition(|t| t.0 == name.trim()) {
                while at > 0 && stack.len() > at {
                    close(&mut stack);
                }
            }
        } else if let Some(r) = rest.strip_prefix('<') {
            let (tag, r) = r.split_once('>').unwrap_or((r, ""));
            rest = r;
            let tag = tag.trim_end_matches('/');
            let (name, attrs) = tag.split_once(char::is_whitespace).unwrap_or((tag, ""));
            stack.push((name.to_ascii_lowercase(), attributes(attrs), Vec::new()));
            if matches!(name, "img" | "br" | "hr") {
                close(&mut stack);
            }
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            if let Some(top) = stack.last_mut() {
                top.2.push(Node::Text(unescape(&rest[..end])));
            }
            rest = &rest[end..];
        }
    }
    while stack.len() > 1 {
        close(&mut stack);
    }
    stack.pop().map(|t| t.2).unwrap_or_default()
}

/// The blocks of a page's HTML.
pub fn parse(html: &str) -> Vec<Block> {
    let html = html
        .replace("{{repo}}", REPO)
        .replace("{{issues}}", &format!("{REPO}/issues"))
        .replace("{{newissue}}", &format!("{REPO}/issues/new/choose"))
        .replace("{{version}}", env!("CARGO_PKG_VERSION"));
    let mut out = blocks(&tree(&html));
    // the ids of the headings, as docs.mjs gives them
    let mut used: Vec<String> = Vec::new();
    for b in &mut out {
        if let Block::Heading { id, text, .. } = b {
            if id.is_empty() {
                let base = slug(&line_text(text));
                *id = base.clone();
                let mut n = 2;
                while used.contains(id) {
                    *id = format!("{base}-{n}");
                    n += 1;
                }
            }
            used.push(id.clone());
        }
    }
    out
}

pub fn slug(text: &str) -> String {
    let mut s = String::new();
    for c in text.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.is_empty() && !s.ends_with('-') {
            s.push('-');
        }
    }
    s.truncate(60);
    s.trim_end_matches('-').to_string()
}

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "p" | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "ul"
            | "ol"
            | "table"
            | "figure"
            | "pre"
            | "div"
            | "details"
    )
}

fn blocks(nodes: &[Node]) -> Vec<Block> {
    let mut out = Vec::new();
    // text outside of any paragraph is one of its own
    let mut loose: Line = Vec::new();
    for n in nodes {
        match n {
            Node::Tag { name, children, .. } if is_block(name) => {
                flush(&mut loose, &mut out);
                block(n, name, children, &mut out);
            }
            _ => spans(n, &Span::default(), &mut loose),
        }
    }
    flush(&mut loose, &mut out);
    out
}

fn flush(loose: &mut Line, out: &mut Vec<Block>) {
    let line = tidy(std::mem::take(loose));
    if !line.is_empty() {
        out.push(Block::Text(line));
    }
}

fn tags<'a>(nodes: &'a [Node], wanted: &'a str) -> impl Iterator<Item = &'a Node> {
    nodes
        .iter()
        .filter(move |n| matches!(n, Node::Tag { name, .. } if name == wanted))
}

fn inside(n: &Node) -> &[Node] {
    match n {
        Node::Tag { children, .. } => children,
        Node::Text(_) => &[],
    }
}

fn block(n: &Node, name: &str, children: &[Node], out: &mut Vec<Block>) {
    let class = n.attr("class").unwrap_or("");
    match name {
        "p" => out.push(Block::Text(line(children))),
        "h1" | "h2" | "h3" | "h4" => out.push(Block::Heading {
            level: name[1..].parse().unwrap_or(2),
            id: n.attr("id").unwrap_or("").into(),
            text: line(children),
        }),
        "ul" | "ol" => out.push(Block::List {
            ordered: name == "ol",
            items: tags(children, "li").map(|li| blocks(inside(li))).collect(),
        }),
        "pre" => out.push(Block::Code(raw(children).trim_matches('\n').to_string())),
        "table" => {
            let cells = |tr: &Node| {
                inside(tr)
                    .iter()
                    .filter(|c| matches!(c, Node::Tag { name, .. } if name == "td" || name == "th"))
                    .map(|c| line(inside(c)))
                    .collect::<Vec<_>>()
            };
            let rows = |part: &str| -> Vec<Vec<Line>> {
                tags(children, part)
                    .flat_map(|p| tags(inside(p), "tr"))
                    .map(cells)
                    .collect()
            };
            let mut body = rows("tbody");
            body.extend(tags(children, "tr").map(cells));
            out.push(Block::Table {
                head: rows("thead").into_iter().next().unwrap_or_default(),
                rows: body,
            });
        }
        "figure" => {
            let caption = tags(children, "figcaption")
                .next()
                .map(|c| line(inside(c)))
                .unwrap_or_default();
            for img in tags(children, "img") {
                let src = img.attr("src").unwrap_or("");
                out.push(Block::Picture {
                    name: src.rsplit('/').next().unwrap_or(src).into(),
                    alt: img.attr("alt").unwrap_or("").into(),
                    caption: caption.clone(),
                });
            }
        }
        "details" => {
            let question = tags(children, "summary")
                .next()
                .map(|s| line(inside(s)))
                .unwrap_or_default();
            let mut answer = Vec::new();
            let mut loose = Vec::new();
            for c in children {
                match c {
                    Node::Tag { name, .. } if name == "summary" => {}
                    Node::Tag { name, children, .. } if is_block(name) => {
                        flush(&mut loose, &mut answer);
                        block(c, name, children, &mut answer);
                    }
                    _ => spans(c, &Span::default(), &mut loose),
                }
            }
            flush(&mut loose, &mut answer);
            out.push(Block::Question { question, answer });
        }
        "div" if class == "os" => out.push(Block::Platforms(
            tags(children, "div")
                .map(|d| {
                    let keys: Vec<String> = d
                        .attr("data-os")
                        .unwrap_or("")
                        .split(',')
                        .map(|k| k.trim().to_string())
                        .collect();
                    let label = d.attr("data-label").map(str::to_string).unwrap_or_else(|| {
                        keys.iter()
                            .map(|k| platform_name(k))
                            .collect::<Vec<_>>()
                            .join(", ")
                    });
                    (keys, label, blocks(inside(d)))
                })
                .collect(),
        )),
        "div" if class.starts_with("cards") => out.push(Block::Cards(
            tags(children, "a")
                .map(|a| {
                    let text = |tag: &str| {
                        tags(inside(a), tag)
                            .map(|t| line_text(&line(inside(t))))
                            .collect::<String>()
                    };
                    (
                        a.attr("href").unwrap_or("").to_string(),
                        text("b"),
                        text("span"),
                    )
                })
                .collect(),
        )),
        "div" if class.starts_with("callout") => out.push(Block::Callout(blocks(children))),
        _ => out.extend(blocks(children)),
    }
}

/// The one name of a platform that is translated, where it is drawn.
pub const WEB_APP: &str = "Web app";

fn platform_name(key: &str) -> &'static str {
    match key {
        "windows" => "Windows",
        "mac" => "macOS",
        "linux" => "Linux",
        _ => WEB_APP,
    }
}

/// The text of `nodes` as it is written (`<pre>`).
fn raw(nodes: &[Node]) -> String {
    nodes
        .iter()
        .map(|n| match n {
            Node::Text(t) => t.clone(),
            Node::Tag { children, .. } => raw(children),
        })
        .collect()
}

fn line(nodes: &[Node]) -> Line {
    let mut out = Vec::new();
    for n in nodes {
        spans(n, &Span::default(), &mut out);
    }
    tidy(out)
}

/// Adds the text of `n` to `out`, in the look `with` of what it is in.
fn spans(n: &Node, with: &Span, out: &mut Line) {
    match n {
        Node::Text(t) => out.push(Span {
            text: t.clone(),
            ..with.clone()
        }),
        Node::Tag { name, children, .. } => {
            let mut with = with.clone();
            match name.as_str() {
                "b" | "strong" => with.bold = true,
                "i" | "em" => with.italic = true,
                "code" => with.code = true,
                "kbd" => {
                    with.kbd = true;
                    with.fixed = n.attr("data-fixed").is_some();
                }
                "a" => with.link = n.attr("href").map(str::to_string),
                "br" => out.push(Span {
                    text: "\u{2}".into(),
                    ..Default::default()
                }),
                _ => {}
            }
            for c in children {
                spans(c, &with, out);
            }
        }
    }
}

/// White space as a browser shows it: runs of it are one space, and none
/// at the ends. Neighbours of the same look are joined.
fn tidy(line: Line) -> Line {
    let mut out: Line = Vec::new();
    let mut space = true;
    for s in line {
        let mut text = String::new();
        for c in s.text.chars() {
            if c == '\u{2}' {
                text.push('\n');
                space = true;
            } else if c.is_ascii_whitespace() {
                if !space {
                    text.push(' ');
                }
                space = true;
            } else {
                text.push(c);
                space = false;
            }
        }
        if text.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some(l)
                if !s.kbd
                    && Span {
                        text: String::new(),
                        ..l.clone()
                    } == Span {
                        text: String::new(),
                        ..s.clone()
                    } =>
            {
                l.text += &text
            }
            _ => out.push(Span { text, ..s }),
        }
    }
    if let Some(l) = out.last_mut() {
        l.text.truncate(l.text.trim_end_matches(' ').len());
        if l.text.is_empty() {
            out.pop();
        }
    }
    out
}

// ---- searching ------------------------------------------------------------------

/// A page that has every word searched for.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub page: usize,
    /// The places on it: the block, and the heading or the words around.
    pub places: Vec<(usize, String)>,
}

/// The words of a search, in lower case.
pub fn words(query: &str) -> Vec<String> {
    query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// The pages with every word of `query`, the best first: words in the
/// title count most, then headings, then how often they are in the text.
pub fn search(book: &Book, query: &str) -> Vec<Hit> {
    let words = words(query);
    if words.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(usize, Hit)> = Vec::new();
    for (i, p) in book.pages.iter().enumerate() {
        let title = p.title.to_lowercase();
        let about = p.description.to_lowercase();
        let everywhere = |w: &String| {
            title.contains(w.as_str())
                || about.contains(w.as_str())
                || p.plain.iter().any(|b| b.contains(w.as_str()))
        };
        if !words.iter().all(everywhere) {
            continue;
        }
        // (the page about it, before others that have it in their title)
        let mut score = if title == words.join(" ") { 100 } else { 0 };
        for w in &words {
            if title.split(|c: char| !c.is_alphanumeric()).any(|t| t == w) {
                score += 200;
            } else if title.contains(w.as_str()) {
                score += 100;
            }
            if about.contains(w.as_str()) {
                score += 10;
            }
            score += p
                .plain
                .iter()
                .filter(|b| b.contains(w.as_str()))
                .count()
                .min(12);
        }
        let all = |b: &str| words.iter().all(|w| b.contains(w.as_str()));
        let mut places: Vec<(usize, String)> = p
            .headings()
            .filter(|(_, _, t, _)| all(&t.to_lowercase()))
            .map(|(_, _, t, b)| (b, t))
            .collect();
        score += places.len().min(3) * 25;
        if places.is_empty() && !all(&title) {
            // the first place in the text with all of them, or with one
            let at = p.plain.iter().position(|b| all(b)).or_else(|| {
                p.plain
                    .iter()
                    .position(|b| words.iter().any(|w| b.contains(w.as_str())))
            });
            if let Some(b) = at {
                if all(&p.plain[b]) {
                    score += 15;
                }
                places.push((b, around(&plain(&p.blocks[b]), &words)));
            }
        }
        places.truncate(4);
        // the program's own lists hold every word: the guides come first
        if p.key.starts_with(REFERENCE) {
            score /= 2;
        }
        found.push((score, Hit { page: i, places }));
    }
    found.sort_by_key(|(score, h)| (std::cmp::Reverse(*score), h.page));
    found.into_iter().map(|(_, h)| h).collect()
}

/// A few words of `text` around the first of `words` in it.
fn around(text: &str, words: &[String]) -> String {
    let all: Vec<&str> = text.split_whitespace().collect();
    let at = all
        .iter()
        .position(|t| {
            let t = t.to_lowercase();
            words.iter().any(|w| t.contains(w.as_str()))
        })
        .unwrap_or(0);
    let from = at.saturating_sub(2);
    let mut out = all[from..all.len().min(from + 9)].join(" ");
    if from > 0 {
        out.insert(0, '…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_to_blocks() {
        let b = parse(
            "<p>Press <kbd>Ctrl</kbd> <kbd>K</kbd> in\n<b>A &gt; B</b>, see <a href=\"/docs/code/git/#x\">git</a>.</p>\n\
             <h2>Two words!</h2><h2>Two words</h2>\n<ul><li>one</li><li>two<ul><li>deep</li></ul></li></ul>\
             <pre>a &lt; b\n  c</pre>",
        );
        let Block::Text(l) = &b[0] else { panic!() };
        assert_eq!(line_text(l), "Press Ctrl K in A > B, see git.");
        assert!(l.iter().any(|s| s.kbd && s.text == "K"));
        assert!(l.iter().any(|s| s.bold && s.text == "A > B"));
        let link = l.iter().find_map(|s| s.link.clone()).unwrap();
        assert_eq!(
            target(&link, "index"),
            Target::Page("code/git".into(), Some("x".into()))
        );
        assert!(matches!(&b[1], Block::Heading { id, .. } if id == "two-words"));
        assert!(matches!(&b[2], Block::Heading { id, .. } if id == "two-words-2"));
        let Block::List { items, .. } = &b[3] else {
            panic!()
        };
        assert_eq!(items.len(), 2);
        assert!(matches!(&items[1][1], Block::List { .. }));
        assert_eq!(b[4], Block::Code("a < b\n  c".into()));
    }

    #[test]
    fn links() {
        assert_eq!(target("/docs/", "x"), Target::Page("index".into(), None));
        assert_eq!(
            target("#a", "x"),
            Target::Page("x".into(), Some("a".into()))
        );
        assert_eq!(
            target("/downloads/", "x"),
            Target::Web("https://www.notepadex.com/downloads/".into())
        );
        assert_eq!(
            target("setting:3:IDC_X", "x"),
            Target::Setting(3, "IDC_X".into())
        );
    }

    fn each_line(blocks: &[Block], f: &mut impl FnMut(&Span)) {
        for b in blocks {
            match b {
                Block::Heading { text, .. } | Block::Text(text) => text.iter().for_each(&mut *f),
                Block::List { items, .. } => items.iter().for_each(|i| each_line(i, f)),
                Block::Table { head, rows } => std::iter::once(head)
                    .chain(rows)
                    .flatten()
                    .flatten()
                    .for_each(&mut *f),
                Block::Picture { caption, .. } => caption.iter().for_each(&mut *f),
                Block::Code(_) => {}
                Block::Callout(b) => each_line(b, f),
                Block::Platforms(p) => p.iter().for_each(|(_, _, b)| each_line(b, f)),
                Block::Question { question, answer } => {
                    question.iter().for_each(&mut *f);
                    each_line(answer, f);
                }
                Block::Cards(c) => c.iter().for_each(|(href, t, _)| {
                    f(&Span {
                        text: t.clone(),
                        link: Some(href.clone()),
                        ..Default::default()
                    })
                }),
            }
        }
    }

    /// Every page is there, holds text, and every link and picture in it
    /// leads somewhere.
    fn whole(code: &str, book: &Book, wrong: &mut Vec<String>) {
        for p in &book.pages {
            let mut say = |what: String| wrong.push(format!("{code}/{}: {what}", p.key));
            if p.title.is_empty() || p.description.is_empty() || p.blocks.is_empty() {
                say("empty".into());
            }
            each_line(&p.blocks, &mut |s| {
                if s.text.contains("</") && !s.code || s.text.contains("{{") && !s.code {
                    say(format!("{:?}", s.text));
                }
                let Some(href) = &s.link else { return };
                if let Target::Page(key, anchor) = target(href, &p.key) {
                    match book.find(&key) {
                        // made by the program (reference.rs)
                        None if key.starts_with(REFERENCE) => {}
                        None => say(format!("no page {key}")),
                        Some(i) => {
                            if let Some(a) = anchor {
                                if !book.pages[i].headings().any(|h| h.1 == a) {
                                    say(format!("no heading {key}#{a}"));
                                }
                            }
                        }
                    }
                }
            });
            for b in &p.blocks {
                if let Block::Picture { name, .. } = b {
                    if !crate::resources::HELP_PICTURES.iter().any(|x| x.0 == name) {
                        say(format!("no picture {name}"));
                    }
                }
            }
        }
    }

    #[test]
    fn the_book_is_whole() {
        let book = guides();
        assert!(book.sections.len() >= 10, "{}", book.sections.len());
        assert!(book.pages.len() >= 80, "{}", book.pages.len());
        assert_eq!(book.pages[0].key, HOME);
        let mut wrong = Vec::new();
        whole("en", book, &mut wrong);
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Every language of the interface has the book, and shows each page
    /// that is translated.
    #[test]
    fn the_translations_are_whole() {
        let english = guides();
        let mut wrong = Vec::new();
        for (code, _) in crate::native_lang::texts::FILES {
            let Some(text) = packed(code) else {
                wrong.push(format!("{code}: no book"));
                continue;
            };
            let book = translated(&text);
            whole(code, &book, &mut wrong);
            for (own, en) in book.pages.iter().zip(&english.pages) {
                if own.key != en.key || own.description == en.description {
                    wrong.push(format!("{code}/{}: in English", en.key));
                }
                let ids = |p: &Page| -> Vec<String> {
                    p.headings()
                        .filter(|h| h.0 < 4)
                        .map(|h| h.1.into())
                        .collect()
                };
                if ids(own) != ids(en) {
                    wrong.push(format!("{code}/{}: other headings", en.key));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A section that is not translated yet is in English, in its place.
    #[test]
    fn a_new_section_is_in_english() {
        let page = |html: &str| parse_page("no/such", html);
        let english = page("<p>a</p><h2 id=\"x\">X</h2><p>b</p>");
        let own = with_english(page("<p>á</p><h2>Ý</h2><p>č</p>"), &english).unwrap();
        assert_eq!(own.plain, ["á", "ý", "č"]);
        assert_eq!(own.headings().next().unwrap().1, "x");
        // neither the English page's headings nor those of translated.json
        assert!(with_english(page("<p>á</p>"), &english).is_none());
        let en = guides();
        let key = "ai/agent-panel";
        let english = &en.pages[en.find(key).unwrap()];
        let list = translated_headings(key).unwrap();
        let html: String = list.iter().map(|_| "<h2>Ý</h2><p>č</p>").collect();
        let mut more = english.clone();
        more.blocks.push(Block::Heading {
            level: 2,
            id: "new".into(),
            text: Vec::new(),
        });
        let own = with_english(parse_page(key, &html), &more).unwrap();
        assert_eq!(own.headings().last().unwrap().1, "new");
        assert_eq!(own.plain[..2], ["ý", "č"]);
    }

    #[test]
    fn finds_pages() {
        let book = guides();
        let first = |q: &str| book.pages[search(book, q)[0].page].key.clone();
        assert_eq!(first("regular expressions"), "search/regular-expressions");
        assert_eq!(first("git"), "code/git");
        assert_eq!(first("Macros"), "editing/macros");
        assert!(search(book, "zzqqxx").is_empty());
        assert!(search(book, " ").is_empty());
    }
}
