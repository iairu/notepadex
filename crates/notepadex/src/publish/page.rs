//! What is on the page of a note: its links lead to the other pages, the
//! notes, drawings and tables shown in it are part of it, and `#tags`,
//! `==highlights==` and callouts look as they do in the notes.

use super::code::Highlighter;
use super::site::{href, root_of, tag_place, Builder, Kind, Page};
use crate::note_query::{self, Data};
use crate::wiki::Target;
use nex_convert::html::percent_decode;
use nex_convert::html_out::has_scheme;
use nex_convert::markdown::{read_notes, WIKI};
use nex_convert::{attr_esc, esc, plain, Block, Document, Image, Inline, Item, Style, Table};
use std::path::{Path, PathBuf};

/// Notes shown in notes shown in notes, at most this deep.
const DEEPEST: usize = 5;
/// The most notes and boards shown in one page.
const MOST_EMBEDS: usize = 200;
/// The source of a [`Block::Diagram`] that is HTML of ours: its number in
/// [`Ctx::raw`] follows.
const RAW: &str = "nex-html:";

/// The page being made.
pub struct Ctx<'a> {
    pub page: usize,
    /// The way from the page to the website's folder.
    pub root: String,
    /// The file the text is from: the page's, or that of a note shown in it.
    pub from: PathBuf,
    /// HTML that is ready ([`RAW`]).
    pub raw: Vec<String>,
    /// More text for the search.
    pub extra: String,
    /// The notes this is shown in.
    inside: Vec<usize>,
    embeds: usize,
    /// Links count for the graph: not those a query found.
    counts: bool,
    data: &'a Data<'a>,
}

impl<'a> Ctx<'a> {
    pub fn new(page: usize, p: &Page, data: &'a Data<'a>) -> Ctx<'a> {
        Ctx {
            page,
            root: root_of(&p.url),
            from: p.path.clone(),
            raw: Vec::new(),
            extra: String::new(),
            inside: vec![page],
            embeds: 0,
            counts: true,
            data,
        }
    }

    pub fn raw(&mut self, html: String) -> Block {
        self.raw.push(html);
        Block::Diagram(format!("{RAW}{}", self.raw.len() - 1))
    }
}

/// Writes what is HTML already, code and pictures.
pub struct Drawer<'a> {
    pub raw: &'a [String],
    pub code: &'a mut Highlighter,
}

impl nex_convert::html_out::Page for Drawer<'_> {
    fn code(&mut self, lang: &str, text: &str) -> Option<String> {
        self.code.html(lang, text)
    }

    fn diagram(&mut self, source: &str) -> String {
        source
            .strip_prefix(RAW)
            .and_then(|n| self.raw.get(n.parse::<usize>().ok()?).cloned())
            .unwrap_or_default()
    }

    fn image(&mut self, i: &Image) -> String {
        let src = attr_esc(&i.src);
        let alt = attr_esc(&i.alt);
        let width = match i.width {
            Some(w) => format!(" width=\"{}\"", w.round()),
            None => String::new(),
        };
        match media(&i.src) {
            Media::Audio => {
                format!("<audio controls preload=\"none\" src=\"{src}\" aria-label=\"{alt}\"></audio>")
            }
            Media::Video => format!(
                "<video controls preload=\"metadata\" src=\"{src}\" aria-label=\"{alt}\"{width}></video>"
            ),
            _ => {
                let title = if i.title.is_empty() {
                    String::new()
                } else {
                    format!(" title=\"{}\"", attr_esc(&i.title))
                };
                format!("<img src=\"{src}\" alt=\"{alt}\"{title}{width} loading=\"lazy\"/>")
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Media {
    Picture,
    Audio,
    Video,
    Other,
}

/// What browsers show a file as, by its name.
pub fn media(url: &str) -> Media {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref().unwrap_or("") {
        "png" | "jpg" | "jpeg" | "jfif" | "gif" | "webp" | "avif" | "svg" | "bmp" | "ico"
        | "apng" => Media::Picture,
        "mp3" | "ogg" | "oga" | "opus" | "wav" | "m4a" | "flac" | "aac" | "3gp" => Media::Audio,
        "mp4" | "webm" | "mov" | "mkv" | "ogv" | "m4v" => Media::Video,
        _ => Media::Other,
    }
}

/// The addresses of other sites that links may go to: nothing that runs in
/// the reader's browser or names a place on the writer's computer.
fn outside(url: &str) -> Option<String> {
    if url.starts_with("//") {
        return Some(format!("https:{url}"));
    }
    let scheme = url.split_once(':')?.0.to_ascii_lowercase();
    let fine = [
        "http", "https", "mailto", "tel", "sms", "ftp", "geo", "matrix", "xmpp",
    ];
    fine.contains(&scheme.as_str()).then(|| url.to_string())
}

/// A callout: its look and name, its title, and the rest of its first
/// paragraph.
type Callout = (&'static str, String, Vec<Inline>, Vec<Inline>);

/// The callout that a quote with this first paragraph is: `[!tip]- Title`.
fn callout(first: &[Inline]) -> Option<Callout> {
    use crate::live_blocks::Callout as C;
    let Some(Inline::Text(t)) = first.first() else {
        return None;
    };
    let (what, name, after) = crate::live_blocks::callout_of(&format!("> {t}"))?;
    let look = match what {
        C::Note => "note",
        C::Tip => "tip",
        C::Question | C::Example => "important",
        C::Warning => "warning",
        C::Danger => "caution",
        C::Quote => "quote",
    };
    // (counted with the "> " in front)
    let name = t.chars().skip(name.start - 2).take(name.len()).collect();
    let rest: String = t.chars().skip(after - 2).collect();
    let mut title = vec![Inline::Text(rest.trim_start().to_string())];
    let mut items = first[1..].iter().cloned();
    title.extend(items.by_ref().take_while(|i| *i != Inline::Break));
    Some((look, name, title, items.collect()))
}

/// The headings of `blocks`, those in boards and notes shown left out.
pub fn headings(blocks: &[Block], out: &mut Vec<(u8, String, String)>) {
    for b in blocks {
        if let Block::Heading { level, id, text } = b {
            out.push((*level, id.clone(), plain(text).trim().to_string()));
        }
    }
}

/// The text of a document, for the search.
pub fn text_of(doc: &Document) -> String {
    fn cells(t: &Table, out: &mut String) {
        for c in t.head.iter().chain(t.rows.iter().flatten()) {
            go(c, out);
        }
    }
    fn go(blocks: &[Block], out: &mut String) {
        for b in blocks {
            match b {
                Block::Heading { text, .. } | Block::Para(text) => {
                    out.push_str(plain(text).trim());
                    out.push('\n');
                }
                Block::Code { text, .. } | Block::Math(text) => {
                    out.push_str(text);
                    out.push('\n');
                }
                Block::Quote { blocks, .. } | Block::Center(blocks) => go(blocks, out),
                Block::List { items, .. } => items.iter().for_each(|i| go(&i.blocks, out)),
                Block::Table(t) => cells(t, out),
                Block::Defs(d) => {
                    for (term, texts) in d {
                        out.push_str(&plain(term));
                        out.push('\n');
                        texts.iter().for_each(|t| go(t, out));
                    }
                }
                Block::Diagram(_) | Block::Rule => {}
            }
        }
    }
    let mut out = String::new();
    go(&doc.blocks, &mut out);
    doc.notes.iter().for_each(|(_, b)| go(b, &mut out));
    out
}

fn same_heading(a: &str, b: &str) -> bool {
    let key = |s: &str| {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    key(a) == key(b)
}

/// The place of the heading a link names, by its text or its address.
fn place_of(blocks: &[Block], wanted: &str) -> Option<String> {
    // [[Note#Chapter#Section]]
    let wanted = wanted.rsplit('#').next().unwrap_or(wanted).trim();
    let mut all = Vec::new();
    headings(blocks, &mut all);
    all.iter()
        .find(|(_, id, _)| *id == wanted)
        .or_else(|| {
            all.iter()
                .find(|(_, id, text)| same_heading(text, wanted) || same_heading(id, wanted))
        })
        .map(|(_, id, _)| id.clone())
}

/// The part of a note under a heading.
fn section(blocks: Vec<Block>, id: &str) -> Vec<Block> {
    let mut from = None;
    let mut out = Vec::new();
    for b in blocks {
        if let Block::Heading { level, id: i, .. } = &b {
            match from {
                None if i == id => from = Some(*level),
                Some(l) if *level <= l => break,
                _ => {}
            }
        }
        if from.is_some() {
            out.push(b);
        }
    }
    out
}

impl Builder<'_> {
    /// `doc` with the links, pictures and notes of the website.
    pub fn document(&mut self, doc: Document, ctx: &mut Ctx) -> Document {
        let kanban =
            ctx.inside.len() == 1 && self.pages[ctx.page].meta.prop("kanban-plugin").is_some();
        let mut notes = Vec::new();
        for (label, blocks) in doc.notes {
            notes.push((label, self.blocks(blocks, ctx, &mut Vec::new())));
        }
        let blocks = if kanban {
            self.board_of_lanes(doc.blocks, ctx, &mut notes)
        } else {
            self.blocks(doc.blocks, ctx, &mut notes)
        };
        Document {
            meta: doc.meta,
            blocks,
            notes,
        }
    }

    /// A Kanban board: a column for each second heading. Archived cards
    /// stay at home.
    fn board_of_lanes(
        &mut self,
        blocks: Vec<Block>,
        ctx: &mut Ctx,
        notes: &mut Notes,
    ) -> Vec<Block> {
        let mut out = vec![ctx.raw("<div class=\"nx-lanes\">\n".into())];
        let mut open = false;
        let mut rule = false;
        for b in blocks {
            match b {
                Block::Heading { level, text, .. }
                    if rule && level <= 2 && plain(&text).trim() == "Archive" =>
                {
                    break
                }
                Block::Rule => rule = true,
                b @ Block::Heading { level: 2, .. } => {
                    let end = if open { "</section>\n" } else { "" };
                    out.push(ctx.raw(format!("{end}<section class=\"nx-lane\">\n")));
                    open = true;
                    out.extend(self.blocks(vec![b], ctx, notes));
                }
                // the board's mark for a column of finished cards
                Block::Para(v) if plain(&v).trim() == "Complete" => {}
                b => out.extend(self.blocks(vec![b], ctx, notes)),
            }
        }
        let end = if open {
            "</section>\n</div>\n"
        } else {
            "</div>\n"
        };
        out.push(ctx.raw(end.into()));
        out
    }

    fn blocks(&mut self, blocks: Vec<Block>, ctx: &mut Ctx, notes: &mut Notes) -> Vec<Block> {
        let mut out = Vec::with_capacity(blocks.len());
        for b in blocks {
            match b {
                Block::Heading { level, id, text } => out.push(Block::Heading {
                    level,
                    id,
                    text: self.inlines(text, ctx, false),
                }),
                Block::Para(v) => {
                    // a note or a drawing on a line of its own is shown there
                    if let [Inline::Image(i)] = v.as_slice() {
                        if let Some(shown) = self.embed(i, ctx, notes) {
                            out.extend(shown);
                            continue;
                        }
                    }
                    out.push(Block::Para(self.inlines(v, ctx, false)));
                }
                Block::Code { lang, text } => {
                    let word = lang.split([' ', ',', '{']).next().unwrap_or("");
                    if note_query::LANGS.contains(&word) {
                        out.extend(self.query(word, &text, ctx));
                    } else {
                        out.push(Block::Code { lang, text });
                    }
                }
                Block::Diagram(source) => {
                    let b = match self.mermaid(&source, ctx) {
                        Ok(html) => ctx.raw(html),
                        Err(e) => {
                            let rel = self.pages[ctx.page].rel.clone();
                            self.warn(format!("{rel}: a Mermaid diagram: {e}"));
                            Block::Code {
                                lang: "mermaid".into(),
                                text: source,
                            }
                        }
                    };
                    out.push(b);
                }
                Block::Quote { alert, mut blocks } => {
                    if let (None, Some(Block::Para(first))) = (&alert, blocks.first()) {
                        if let Some((look, name, title, body)) = callout(first) {
                            if body.is_empty() {
                                blocks.remove(0);
                            } else {
                                blocks[0] = Block::Para(body);
                            }
                            let title = if plain(&title).trim().is_empty() {
                                let mut c = name.chars();
                                let first: String =
                                    c.next().into_iter().flat_map(char::to_uppercase).collect();
                                vec![Inline::Text(first + c.as_str())]
                            } else {
                                title
                            };
                            out.push(ctx.raw(format!(
                                "<blockquote class=\"markdown-alert markdown-alert-{look}\">\n<div class=\"markdown-alert-title\">"
                            )));
                            out.push(Block::Para(self.inlines(title, ctx, false)));
                            out.push(ctx.raw("</div>\n".into()));
                            out.extend(self.blocks(blocks, ctx, notes));
                            out.push(ctx.raw("</blockquote>\n".into()));
                            continue;
                        }
                    }
                    out.push(Block::Quote {
                        alert,
                        blocks: self.blocks(blocks, ctx, notes),
                    });
                }
                Block::List {
                    start,
                    tight,
                    items,
                } => {
                    let mut new = Vec::with_capacity(items.len());
                    for i in items {
                        new.push(Item {
                            task: i.task,
                            blocks: self.blocks(i.blocks, ctx, notes),
                        });
                    }
                    out.push(Block::List {
                        start,
                        tight,
                        items: new,
                    });
                }
                Block::Table(t) => {
                    let mut row = |r: Vec<Vec<Block>>| -> Vec<Vec<Block>> {
                        r.into_iter().map(|c| self.blocks(c, ctx, notes)).collect()
                    };
                    out.push(Block::Table(Table {
                        align: t.align,
                        head: row(t.head),
                        rows: t.rows.into_iter().map(row).collect(),
                    }));
                }
                Block::Defs(defs) => {
                    let mut new = Vec::new();
                    for (term, texts) in defs {
                        let term = self.inlines(term, ctx, false);
                        let texts = texts
                            .into_iter()
                            .map(|t| self.blocks(t, ctx, notes))
                            .collect();
                        new.push((term, texts));
                    }
                    out.push(Block::Defs(new));
                }
                Block::Center(b) => out.push(Block::Center(self.blocks(b, ctx, notes))),
                b @ (Block::Math(_) | Block::Rule) => out.push(b),
            }
        }
        out
    }

    fn inlines(&mut self, v: Vec<Inline>, ctx: &mut Ctx, in_link: bool) -> Vec<Inline> {
        let mut out: Vec<Inline> = Vec::with_capacity(v.len());
        for i in v {
            match i {
                Inline::Text(t) if !in_link => {
                    let start = match out.last() {
                        None | Some(Inline::Break) => true,
                        Some(_) => false,
                    };
                    self.text(&t, start, ctx, &mut out);
                }
                Inline::Style(s, v) => out.push(Inline::Style(s, self.inlines(v, ctx, in_link))),
                Inline::Link { url, title, text } => {
                    let named = url.strip_prefix(WIKI).map(decode);
                    let mut text = self.inlines(text, ctx, true);
                    // [[Note#Heading]] without a text of its own
                    if named.as_deref().is_some_and(|n| n == plain(&text)) {
                        let shown = plain(&text).trim_start_matches('#').replace('#', " › ");
                        text = vec![Inline::Text(shown)];
                    }
                    match self.link(&url, ctx) {
                        Some(url) => out.push(Inline::Link { url, title, text }),
                        None => out.extend(text),
                    }
                }
                Inline::Image(i) => self.picture(i, ctx, in_link, &mut out),
                i => out.push(i),
            }
        }
        out
    }

    /// Text with its `#tags`, `==highlights==` and web addresses.
    fn text(&mut self, t: &str, start: bool, ctx: &Ctx, out: &mut Vec<Inline>) {
        let chars: Vec<char> = t.chars().collect();
        let marks = crate::md_format::highlights(&chars, |_| true);
        let mut at = 0;
        for (a, b) in marks {
            if a < at || b < a + 4 {
                continue;
            }
            self.words(&chars[at..a], start && at == 0, ctx, out);
            let mut inside = Vec::new();
            self.words(&chars[a + 2..b - 2], true, ctx, &mut inside);
            out.push(Inline::Style(Style::Mark, inside));
            at = b;
        }
        self.words(&chars[at..], start && at == 0, ctx, out);
    }

    fn words(&mut self, chars: &[char], start: bool, ctx: &Ctx, out: &mut Vec<Inline>) {
        let mut plain = String::new();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            let free = if i == 0 {
                start
            } else {
                chars[i - 1].is_whitespace() || "([{,;".contains(chars[i - 1])
            };
            if c == '#' && free {
                let len = chars[i + 1..]
                    .iter()
                    .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '/'))
                    .count();
                let word: String = chars[i + 1..i + 1 + len].iter().collect();
                let word = word.trim_end_matches(['/', '-']);
                let tag = crate::note_meta::normalize_tag(word);
                if !tag.is_empty() && self.pages[ctx.page].meta.tags.contains(&tag) {
                    flush(&mut plain, out);
                    out.push(Inline::Link {
                        url: format!("{}tags.html#{}", ctx.root, tag_place(&tag)),
                        title: String::new(),
                        text: vec![Inline::Text(format!("#{word}"))],
                    });
                    i += 1 + word.chars().count();
                    continue;
                }
            }
            if c == 'h' && (i == 0 || !chars[i - 1].is_alphanumeric()) {
                let len = chars[i..]
                    .iter()
                    .take_while(|c| !c.is_whitespace() && !"<>\"".contains(**c))
                    .count();
                let word: String = chars[i..i + len].iter().collect();
                if word.starts_with("https://") || word.starts_with("http://") {
                    let mut url = word.trim_end_matches(['.', ',', ';', ':', '!', '?', '\'']);
                    // the bracket around an address is not its own
                    while url.ends_with(')') && url.matches(')').count() > url.matches('(').count()
                    {
                        url = &url[..url.len() - 1];
                    }
                    if url.len() > "https://".len() {
                        flush(&mut plain, out);
                        out.push(Inline::Link {
                            url: url.to_string(),
                            title: String::new(),
                            text: vec![Inline::Text(url.to_string())],
                        });
                        i += url.chars().count();
                        continue;
                    }
                }
            }
            plain.push(c);
            i += 1;
        }
        flush(&mut plain, out);
    }

    /// The file an address in a note names, and the heading in it.
    fn target(&self, url: &str, from: &Path) -> Option<(Target, Option<String>)> {
        let split = |s: &str| match s.split_once('#') {
            Some((n, h)) => (n.to_string(), Some(h.to_string())),
            None => (s.to_string(), None),
        };
        if let Some(name) = url.strip_prefix(WIKI) {
            let (name, heading) = split(&decode(name));
            return Some((self.resolver.resolve(&name, Some(from))?.clone(), heading));
        }
        let (path, heading) = split(url);
        let path = decode(path.split('?').next().unwrap_or(&path));
        let found = self.resolver.resolve_path(path.trim(), Some(from))?;
        Some((found.clone(), heading.map(|h| decode(&h))))
    }

    /// Where a link goes on the website; None when it goes nowhere there.
    pub fn link(&mut self, url: &str, ctx: &mut Ctx) -> Option<String> {
        let here = match url.strip_prefix(WIKI) {
            Some(name) => decode(name).strip_prefix('#').map(str::to_string),
            None => url.strip_prefix('#').map(decode),
        };
        if let Some(heading) = here {
            let page = *ctx.inside.last().unwrap_or(&ctx.page);
            let id = place_of(&self.pages[page].doc.blocks, &heading);
            if page == ctx.page {
                // (a footnote or an anchor in the text is no heading)
                return Some(format!("#{}", id.unwrap_or(heading)));
            }
            let mut to = format!("{}{}", ctx.root, href(&self.pages[page].url));
            if let Some(id) = id {
                to.push_str(&format!("#{}", nex_convert::html_out::place_name(&id)));
            }
            return Some(to);
        }
        if !url.starts_with(WIKI) && (has_scheme(url) || url.starts_with("//")) {
            return outside(url);
        }
        let Some((target, heading)) = self.target(url, &ctx.from) else {
            // a note that is not written yet has no page, and that is fine
            if !url.starts_with(WIKI) {
                let rel = self.pages[ctx.page].rel.clone();
                self.warn(format!("{rel}: {} was not found", decode(url)));
            }
            return None;
        };
        self.address_of(&target, heading.as_deref(), ctx)
    }

    /// The address of a file, from the page being made. None for a note that
    /// is not published.
    pub fn address_of(
        &mut self,
        target: &Target,
        heading: Option<&str>,
        ctx: &mut Ctx,
    ) -> Option<String> {
        if let Some(&to) = self.page_of.get(&target.path) {
            if to != ctx.page && ctx.counts {
                self.links.insert((ctx.page, to));
            }
            let p = &self.pages[to];
            let mut url = format!("{}{}", ctx.root, href(&p.url));
            if let Some(id) = heading.and_then(|h| place_of(&p.doc.blocks, h)) {
                url.push_str(&format!("#{}", nex_convert::html_out::place_name(&id)));
            }
            return Some(url);
        }
        if Kind::of(&target.rel).is_some() {
            return None;
        }
        let url = self.attach(&target.path, &target.rel);
        Some(format!("{}{}", ctx.root, href(&url)))
    }

    /// A picture in a line of text.
    fn picture(&mut self, mut i: Image, ctx: &mut Ctx, in_link: bool, out: &mut Vec<Inline>) {
        let named = i.src.strip_prefix(WIKI).map(decode);
        // ![[a.png|200]], ![[a.png|200x100]] and ![Alt|200](a.png)
        let (alt, size) = match i.alt.rsplit_once('|') {
            Some((a, s)) => (a.to_string(), s.to_string()),
            None if named.is_some() => (String::new(), i.alt.clone()),
            None => (i.alt.clone(), String::new()),
        };
        let width = size.split('x').next().unwrap_or("").trim().parse::<f32>();
        if let Some(w) = width.ok().filter(|w| *w >= 1.0) {
            i.width = i.width.or(Some(w));
            i.alt = alt;
        }
        if let Some(n) = &named {
            // without a description of its own, the file's name is one
            if i.alt.is_empty() || i.alt == *n {
                i.alt = super::site::stem(n).to_string();
            }
        }
        if named.is_none() && (has_scheme(&i.src) || i.src.starts_with("//")) {
            let fine = i.src.starts_with("data:image/")
                || outside(&i.src).is_some_and(|u| u.starts_with("http"));
            if fine {
                out.push(Inline::Image(i));
            } else {
                out.push(Inline::Text(i.alt));
            }
            return;
        }
        let Some((target, heading)) = self.target(&i.src, &ctx.from) else {
            let rel = self.pages[ctx.page].rel.clone();
            let name = named.unwrap_or_else(|| decode(&i.src));
            self.warn(format!("{rel}: {name} was not found"));
            out.push(Inline::Text(i.alt));
            return;
        };
        let Some(url) = self.address_of(&target, heading.as_deref(), ctx) else {
            out.push(Inline::Text(i.alt));
            return;
        };
        if !self.page_of.contains_key(&target.path) && media(&url) != Media::Other {
            i.src = url;
            out.push(Inline::Image(i));
            return;
        }
        // a PDF, or a note in the middle of a line
        let text = match i.alt.as_str() {
            "" => target.rel.rsplit('/').next().unwrap_or("").to_string(),
            alt => alt.to_string(),
        };
        if in_link {
            out.push(Inline::Text(text));
        } else {
            out.push(Inline::Link {
                url,
                title: i.title,
                text: vec![Inline::Text(text)],
            });
        }
    }

    /// The note or drawing that `![[…]]` shows; None when it is none.
    fn embed(&mut self, i: &Image, ctx: &mut Ctx, notes: &mut Notes) -> Option<Vec<Block>> {
        if !i.src.starts_with(WIKI) && (has_scheme(&i.src) || i.src.starts_with("//")) {
            return None;
        }
        let (target, heading) = self.target(&i.src, &ctx.from)?;
        let &to = self.page_of.get(&target.path)?;
        let content = self.content_of(to, heading.as_deref(), ctx, notes)?;
        let url = self.address_of(&target, heading.as_deref(), ctx)?;
        if self.pages[to].kind.is_drawing() {
            return Some(content);
        }
        let mut out = vec![ctx.raw(format!(
            "<div class=\"nx-embed\">\n<p class=\"nx-from\"><a href=\"{}\">{}</a></p>\n",
            attr_esc(&url),
            esc(&self.pages[to].title)
        ))];
        out.extend(content);
        out.push(ctx.raw("</div>\n".into()));
        Some(out)
    }

    /// What is on page `to`, or under a heading of it, to be shown in the
    /// page being made. None when it is shown there already, or there is too
    /// much.
    fn content_of(
        &mut self,
        to: usize,
        heading: Option<&str>,
        ctx: &mut Ctx,
        notes: &mut Notes,
    ) -> Option<Vec<Block>> {
        let kind = self.pages[to].kind;
        if ctx.inside.contains(&to)
            || ctx.inside.len() > DEEPEST
            || ctx.embeds >= MOST_EMBEDS
            || kind == Kind::Base
        {
            return None;
        }
        ctx.embeds += 1;
        let n = ctx.embeds;
        ctx.inside.push(to);
        // the links in it are its own, not this page's
        let counts = std::mem::replace(&mut ctx.counts, false);
        let out = match kind {
            Kind::Markdown => {
                let mut doc = self.pages[to].doc.clone();
                if let Some(id) = heading.and_then(|h| place_of(&doc.blocks, h)) {
                    doc.blocks = section(doc.blocks, &id);
                }
                // names of its own, so that the page's stay what links expect
                for b in &mut doc.blocks {
                    if let Block::Heading { id, .. } = b {
                        *id = format!("e{n}-{id}");
                    }
                }
                doc.each_inlines(&mut |v| {
                    for i in v {
                        if let Inline::Note(label) = i {
                            *label = format!("{n}-{label}");
                        }
                    }
                });
                for (label, _) in &mut doc.notes {
                    *label = format!("{n}-{label}");
                }
                let from = std::mem::replace(&mut ctx.from, self.pages[to].path.clone());
                let doc = self.document(doc, ctx);
                ctx.from = from;
                notes.extend(doc.notes);
                doc.blocks
            }
            Kind::Text => {
                let text = esc(&self.pages[to].text);
                vec![ctx.raw(format!("<div class=\"nx-text\">{text}</div>\n"))]
            }
            _ => {
                let html = self.drawing(to, ctx, false);
                vec![ctx.raw(html)]
            }
        };
        ctx.inside.pop();
        ctx.counts = counts;
        Some(out)
    }

    /// The same as HTML, for the card of a board.
    pub fn shown(&mut self, to: usize, heading: Option<&str>, ctx: &mut Ctx) -> String {
        let mut notes = Vec::new();
        let Some(blocks) = self.content_of(to, heading, ctx, &mut notes) else {
            return String::new();
        };
        let doc = Document {
            blocks,
            notes,
            ..Default::default()
        };
        self.html(&doc, ctx)
    }

    /// The Markdown of a card.
    pub fn markdown(&mut self, text: &str, ctx: &mut Ctx) -> String {
        let doc = self.document(read_notes(text), ctx);
        ctx.extra.push_str(&text_of(&doc));
        self.html(&doc, ctx)
    }

    /// The notes a query finds, as a table or a list.
    pub fn query(&mut self, lang: &str, source: &str, ctx: &mut Ctx) -> Vec<Block> {
        let found = match note_query::parse(lang, source) {
            Ok(q) => q,
            Err(e) => {
                let rel = self.pages[ctx.page].rel.clone();
                self.warn(format!("{rel}: a query: {e}"));
                return vec![Block::Code {
                    lang: String::new(),
                    text: source.to_string(),
                }];
            }
        };
        let mut md = String::new();
        for q in &found {
            let out = note_query::run(q, ctx.data);
            if found.len() > 1 && !out.name.is_empty() {
                md.push_str(&format!("**{}**\n\n", out.name));
            }
            if out.rows().next().is_none() {
                md.push_str("*No notes found.*\n\n");
            } else if out.view == note_query::View::List {
                for r in out.rows() {
                    let cells: Vec<String> = r.cells.iter().map(|c| c.source()).collect();
                    md.push_str(&format!("- {}\n", cells.join(": ").replace('\n', " ")));
                }
                md.push('\n');
            } else {
                md.push_str(&note_query::ui::to_markdown(&out));
                md.push('\n');
            }
        }
        // links a query found are none of the note's, and what a property
        // says is not shown as a note
        let counts = std::mem::replace(&mut ctx.counts, false);
        let embeds = std::mem::replace(&mut ctx.embeds, MOST_EMBEDS);
        let blocks = self.blocks(read_notes(&md).blocks, ctx, &mut Vec::new());
        (ctx.counts, ctx.embeds) = (counts, embeds);
        blocks
    }

    /// A plain text note, as it is written, with its `[[links]]`.
    pub fn plain_text(&mut self, ctx: &mut Ctx) -> String {
        let text = self.pages[ctx.page].text.clone();
        let mut out = String::from("<div class=\"nx-text\">");
        for line in text.lines() {
            let chars: Vec<char> = line.chars().collect();
            let part = |a: usize, b: usize| esc(&chars[a..b].iter().collect::<String>());
            let mut at = 0;
            for l in crate::wiki::parse_line(&chars) {
                let Some(t) = self.resolver.resolve(&l.target, Some(&ctx.from)).cloned() else {
                    continue;
                };
                let Some(url) = self.address_of(&t, l.heading.as_deref(), ctx) else {
                    continue;
                };
                out.push_str(&part(at, l.start));
                let shown = &chars[l.start + 2..l.end - 2];
                let shown = match shown.iter().position(|c| *c == '|') {
                    Some(p) => &shown[p + 1..],
                    None => shown,
                };
                out.push_str(&format!(
                    "<a href=\"{}\">{}</a>",
                    attr_esc(&url),
                    esc(&shown.iter().collect::<String>())
                ));
                at = l.end;
            }
            out.push_str(&part(at, chars.len()));
            out.push('\n');
        }
        out.push_str("</div>\n");
        out
    }
}

/// The footnotes of a page: their label and text.
type Notes = Vec<(String, Vec<Block>)>;

fn flush(plain: &mut String, out: &mut Vec<Inline>) {
    if !plain.is_empty() {
        out.push(Inline::Text(std::mem::take(plain)));
    }
}

pub fn decode(s: &str) -> String {
    String::from_utf8_lossy(&percent_decode(s)).into_owned()
}
