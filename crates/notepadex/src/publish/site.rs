//! Makes the website: which files are on it, their addresses, and the pages
//! every website has (all notes, tags, graph). The pages of the notes
//! themselves are in [`super::page`].
//!
//! Nothing here writes a file. [`make`] is given the files of the folder and
//! a way to read them, and returns the files of the website.

use super::code::Highlighter;
use super::page::{Ctx, Drawer};
use crate::note_meta::NoteMeta;
use crate::note_query::Data;
use crate::wiki::{Ref, Resolver, Stat, Target, Vault};
use nex_convert::{attr_esc, esc, Block, Document};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Notes larger than this are left out.
const MAX_NOTE: usize = 10 << 20;
/// The most text of a page the search looks through, in bytes.
const MAX_SEARCH: usize = 200_000;

/// A file of the notes folder.
#[derive(Debug, Clone)]
pub struct Source {
    pub path: PathBuf,
    /// Its path from the folder, with `/`.
    pub rel: String,
    pub stat: Stat,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Options {
    pub title: String,
    /// The note that is the front page; one named index, home or readme
    /// when it is empty.
    pub home: String,
    /// Only the notes with `publish: true`.
    pub marked_only: bool,
}

pub type Read<'a> = &'a dyn Fn(&Path) -> Result<Vec<u8>, String>;

pub struct Job<'a> {
    pub files: &'a [Source],
    pub read: Read<'a>,
    pub options: &'a Options,
    /// Local seconds since 1970, for the queries in notes.
    pub now: i64,
    /// Told how many of the pages are done; false stops the work.
    pub progress: &'a dyn Fn(usize, usize) -> bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Data(Vec<u8>),
    /// The same as this file of the notes folder.
    File(PathBuf),
}

/// A website: its files by their path in it.
#[derive(Debug, Clone, Default)]
pub struct Site {
    pub files: Vec<(String, Content)>,
    pub pages: usize,
    /// The pictures and other files notes link to.
    pub attachments: usize,
    /// The notes that say they are not to be published.
    pub left_out: usize,
    /// What could not be put in, a line each.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Markdown,
    Text,
    /// Obsidian's Bases: the tables of a query.
    Base,
    Canvas,
    Excalidraw,
    Drawio,
    Umlet,
}

impl Kind {
    /// What a file is by its name; None when it gets no page.
    pub fn of(rel: &str) -> Option<Kind> {
        let name = rel.rsplit('/').next().unwrap_or(rel);
        if let Some(drawio) = crate::diagram::kind_of(name) {
            return Some(if drawio {
                Kind::Drawio
            } else {
                Kind::Excalidraw
            });
        }
        Some(match crate::wiki::ext_of(name)?.as_str() {
            "txt" | "org" | "wiki" => Kind::Text,
            "base" => Kind::Base,
            "canvas" => Kind::Canvas,
            "uxf" => Kind::Umlet,
            e if crate::wiki::NOTE_EXTS.contains(&e) => Kind::Markdown,
            _ => return None,
        })
    }

    /// Notes say themselves whether they are published.
    pub fn is_note(self) -> bool {
        matches!(self, Kind::Markdown | Kind::Text)
    }

    pub fn is_drawing(self) -> bool {
        matches!(
            self,
            Kind::Canvas | Kind::Excalidraw | Kind::Drawio | Kind::Umlet
        )
    }
}

/// A file with a page of its own.
pub struct Page {
    pub path: PathBuf,
    pub rel: String,
    pub kind: Kind,
    pub text: String,
    pub meta: Arc<NoteMeta>,
    pub refs: Arc<Vec<Ref>>,
    pub stat: Stat,
    /// Its address from the website's folder.
    pub url: String,
    pub title: String,
    /// What is in it (Markdown).
    pub doc: Document,
}

/// Everything the pages are made from, and what comes up on the way.
pub struct Builder<'a> {
    pub job: &'a Job<'a>,
    pub pages: Vec<Page>,
    /// The page of a file.
    pub page_of: HashMap<PathBuf, usize>,
    pub resolver: Resolver,
    /// The published notes, for the queries.
    pub vault: Vault,
    pub code: Highlighter,
    pub warnings: Vec<String>,
    /// The attachments: their file and address.
    pub attached: BTreeMap<PathBuf, String>,
    /// The links between pages, for the graph and the backlinks.
    pub links: BTreeSet<(usize, usize)>,
    pub files: Vec<(String, Content)>,
    /// The addresses in use.
    used: HashSet<String>,
    /// The drawings made, by what they were made from.
    pub drawings: HashMap<String, Result<Vec<(String, String)>, String>>,
}

impl Builder<'_> {
    pub fn warn(&mut self, line: String) {
        if !self.warnings.contains(&line) {
            self.warnings.push(line);
        }
    }

    /// Adds a file to the website; returns its address, which is `url` or
    /// one like it.
    pub fn add(&mut self, url: &str, content: Vec<u8>) -> String {
        let url = free(&mut self.used, url);
        self.files.push((url.clone(), Content::Data(content)));
        url
    }

    /// The address of a file that is not a page. It is on the website from
    /// now on.
    pub fn attach(&mut self, path: &Path, rel: &str) -> String {
        if let Some(url) = self.attached.get(path) {
            return url.clone();
        }
        let url = free(&mut self.used, &format!("files/{}", address(rel, None)));
        self.attached.insert(path.to_path_buf(), url.clone());
        self.files
            .push((url.clone(), Content::File(path.to_path_buf())));
        url
    }
}

/// `url`, or with a number when it is taken.
fn free(used: &mut HashSet<String>, url: &str) -> String {
    if used.insert(url.to_string()) {
        return url.to_string();
    }
    let at = url.rfind('.').unwrap_or(url.len());
    (2..)
        .map(|n| format!("{}-{n}{}", &url[..at], &url[at..]))
        .find(|u| used.insert(u.clone()))
        .unwrap_or_default()
}

/// A name for addresses: lower case letters and digits, words joined by `-`,
/// nothing that a web server or a file system takes for something else.
pub fn slug(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let mut out = String::new();
    let marks = |c: &char| !('\u{300}'..='\u{36f}').contains(c);
    for c in name.nfd().filter(marks).nfc().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        // (letters may take four bytes, and file names have 255)
        if out.len() >= 120 {
            break;
        }
    }
    let out = out.trim_end_matches('-');
    let device = matches!(out, "con" | "prn" | "aux" | "nul")
        || (out.len() == 4
            && (out.starts_with("com") || out.starts_with("lpt"))
            && out.ends_with(|c: char| c.is_ascii_digit()));
    match out {
        "" => "note".into(),
        out if device => format!("{out}-"),
        out => out.to_string(),
    }
}

/// The address for the file `rel`, with the extension `ext` or its own.
pub fn address(rel: &str, ext: Option<&str>) -> String {
    let (dir, name) = rel.rsplit_once('/').unwrap_or(("", rel));
    let mut out = String::new();
    for d in dir.split('/').filter(|d| !d.is_empty()) {
        out.push_str(&slug(d));
        out.push('/');
    }
    let (stem, own) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, Some(e)),
        _ => (name, None),
    };
    out.push_str(&slug(stem));
    let own = own.map(slug);
    if let Some(e) = ext.or(own.as_deref()) {
        out.push('.');
        out.push_str(e);
    }
    out
}

/// An address as a page has it: letters beyond ASCII percent-encoded.
pub fn href(url: &str) -> String {
    let mut out = String::new();
    for b in url.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~#".contains(&b) {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// The way back from the page `url` to the website's folder: `../../`.
pub fn root_of(url: &str) -> String {
    "../".repeat(url.matches('/').count())
}

/// The name of a note without its folder and extension.
pub fn stem(rel: &str) -> &str {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let ends = [".excalidraw.json", ".drawio.xml"];
    if let Some(s) = ends.iter().find_map(|e| name.strip_suffix(e)) {
        return s;
    }
    name.rsplit_once('.').map_or(name, |(s, _)| s)
}

fn folder(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(d, _)| d)
}

/// What the note's property `publish` says.
fn published(meta: &NoteMeta) -> Option<bool> {
    let v = meta.prop("publish")?.first()?.trim().to_ascii_lowercase();
    match v.as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "" => None,
        // whatever else it says, it is no yes
        _ => Some(false),
    }
}

/// Text without Obsidian's `%% comments %%`, which only the writer sees.
/// Those in code are code.
pub fn without_comments(text: &str) -> String {
    if !text.contains("%%") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<(char, usize)> = None;
    let mut rest = text;
    let mut line_start = true;
    let mut ticks = 0;
    while !rest.is_empty() {
        if line_start {
            let line = rest.split('\n').next().unwrap_or("");
            let t = line.trim_start_matches([' ', '>', '\t']);
            let mark = t.chars().next().filter(|c| matches!(c, '`' | '~'));
            let run = mark.map_or(0, |m| t.chars().take_while(|c| *c == m).count());
            ticks = 0;
            let whole = (line.len() + 1).min(rest.len());
            let code = match (fence, mark) {
                (None, Some(m)) if run >= 3 => {
                    fence = Some((m, run));
                    true
                }
                (Some((c, n)), Some(m)) if m == c && run >= n && t.trim_end().len() == run => {
                    fence = None;
                    true
                }
                (f, _) => f.is_some(),
            };
            if code {
                out.push_str(&rest[..whole]);
                rest = &rest[whole..];
                continue;
            }
        }
        line_start = false;
        if ticks == 0 {
            if let Some(body) = rest.strip_prefix("%%") {
                // one that is never closed is only two signs
                if let Some(end) = body.find("%%") {
                    rest = &body[end + 2..];
                    continue;
                }
            }
        }
        let Some(c) = rest.chars().next() else { break };
        if c == '`' {
            let run = rest.chars().take_while(|c| *c == '`').count();
            if ticks == 0 {
                // code only when it ends on this line
                let line = rest[run..].split('\n').next().unwrap_or("");
                if line.contains(&"`".repeat(run)) {
                    ticks = run;
                }
            } else if ticks == run {
                ticks = 0;
            }
            out.push_str(&rest[..run]);
            rest = &rest[run..];
            continue;
        }
        line_start = c == '\n';
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// Makes the website of the job's files.
pub fn make(job: &Job) -> Result<Site, String> {
    let shown = |s: &&Source| !s.rel.split('/').any(|p| p.starts_with('.'));
    let files: Vec<&Source> = job.files.iter().filter(shown).collect();
    let mut site = Site::default();
    let mut warnings = Vec::new();
    // the notes, and the drawings on their own
    let mut found: Vec<(&Source, Kind, String, Arc<NoteMeta>)> = Vec::new();
    for f in &files {
        let Some(kind) = Kind::of(&f.rel) else {
            continue;
        };
        let bytes = match (job.read)(&f.path) {
            Ok(b) if b.len() > MAX_NOTE && kind.is_note() => {
                warnings.push(format!("{}: the note is too large", f.rel));
                continue;
            }
            Ok(b) => b,
            Err(e) => {
                warnings.push(format!("{}: {e}", f.rel));
                continue;
            }
        };
        let text = nex_core::Document::from_bytes(&bytes).text().to_string();
        let meta = if kind.is_note() {
            Arc::new(crate::note_meta::parse(&without_comments(&text)))
        } else {
            Arc::default()
        };
        if kind.is_note() && !published(&meta).unwrap_or(!job.options.marked_only) {
            site.left_out += 1;
            continue;
        }
        found.push((f, kind, text, meta));
    }
    let resolver = Resolver::new(
        files
            .iter()
            .map(|f| Target {
                path: f.path.clone(),
                rel: f.rel.clone(),
            })
            .collect(),
    );
    if job.options.marked_only {
        only_linked(&mut found, &resolver);
    }
    if found.is_empty() {
        return Err(if job.options.marked_only {
            "No note in this folder has the property \"publish: true\".".into()
        } else {
            "There are no notes to publish in this folder.".into()
        });
    }
    let home = home_of(&found, &job.options.home);
    // the pages every website has come first: they keep their addresses
    let mut used: HashSet<String> = ["index.html", "notes.html", "tags.html", "graph.html"]
        .map(String::from)
        .into();
    let mut pages: Vec<Page> = Vec::new();
    for (i, (f, kind, text, meta)) in found.into_iter().enumerate() {
        let url = if Some(i) == home {
            "index.html".to_string()
        } else {
            free(&mut used, &address(&f.rel, Some("html")))
        };
        let title = meta
            .prop("title")
            .and_then(|v| v.first())
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| stem(&f.rel).to_string());
        let clean = without_comments(&text);
        pages.push(Page {
            path: f.path.clone(),
            rel: f.rel.clone(),
            kind,
            refs: Arc::new(if kind.is_note() {
                crate::wiki::refs(&clean)
            } else {
                Vec::new()
            }),
            doc: if kind == Kind::Markdown {
                nex_convert::markdown::read_notes(&clean)
            } else {
                Document::default()
            },
            text: if kind.is_note() { clean } else { text },
            meta,
            stat: f.stat,
            url,
            title,
        });
    }
    let sources = pages
        .iter()
        .filter(|p| p.kind.is_note())
        .map(|p| {
            (
                p.path.clone(),
                p.rel.clone(),
                p.refs.clone(),
                p.meta.clone(),
            )
        })
        .collect();
    // queries know the published notes only
    let page_of: HashMap<PathBuf, usize> = pages
        .iter()
        .enumerate()
        .map(|(i, p)| (p.path.clone(), i))
        .collect();
    let allowed = Resolver::new(
        resolver
            .targets
            .iter()
            .filter(|t| !crate::wiki::is_note_path(&t.path) || page_of.contains_key(&t.path))
            .cloned()
            .collect(),
    );
    let mut vault = crate::wiki::build_vault(sources, &allowed, 1);
    for n in &mut vault.notes {
        if let Some(&i) = page_of.get(&n.path) {
            n.stat = pages[i].stat;
        }
    }
    let mut b = Builder {
        job,
        pages,
        page_of,
        resolver,
        vault,
        code: Highlighter::default(),
        warnings,
        attached: BTreeMap::new(),
        links: BTreeSet::new(),
        files: Vec::new(),
        used,
        drawings: HashMap::new(),
    };
    let total = b.pages.len();
    let mut bodies = Vec::with_capacity(total);
    for i in 0..total {
        if !(job.progress)(i, total) {
            return Err("Stopped".into());
        }
        bodies.push(b.body(i, &allowed));
    }
    (job.progress)(total, total);
    finish(&mut b, bodies, home);
    site.pages = total;
    site.attachments = b.attached.len();
    site.warnings = b.warnings;
    site.files = b.files;
    Ok(site)
}

/// Leaves out the drawings that no published note links to, not even by way
/// of another drawing.
fn only_linked(found: &mut Vec<(&Source, Kind, String, Arc<NoteMeta>)>, resolver: &Resolver) {
    let mut keep: HashSet<PathBuf> = HashSet::new();
    loop {
        let before = keep.len();
        let mut more = Vec::new();
        for (f, kind, text, _) in found.iter() {
            if kind.is_note() {
                for r in crate::wiki::refs(&without_comments(text)) {
                    more.extend(resolver.resolve_ref(&r, Some(&f.path)));
                }
            } else if *kind == Kind::Canvas && keep.contains(&f.path) {
                more.extend(super::board::files(text, &f.path, resolver));
            }
        }
        keep.extend(more.into_iter().map(|t| t.path.clone()));
        if keep.len() == before {
            break;
        }
    }
    found.retain(|(f, kind, ..)| kind.is_note() || keep.contains(&f.path));
}

/// The front page: the note chosen, or the one that is named like one.
fn home_of(found: &[(&Source, Kind, String, Arc<NoteMeta>)], chosen: &str) -> Option<usize> {
    let mut notes = found.iter().enumerate().filter(|(_, f)| f.1.is_note());
    if !chosen.is_empty() {
        return notes.find(|(_, f)| f.0.rel == chosen).map(|(i, _)| i);
    }
    let top: Vec<(usize, String)> = notes
        .filter(|(_, f)| !f.0.rel.contains('/'))
        .map(|(i, f)| (i, stem(&f.0.rel).to_lowercase()))
        .collect();
    ["index", "home", "readme"]
        .iter()
        .find_map(|n| top.iter().find(|(_, s)| s == n).map(|(i, _)| *i))
}

/// What [`Builder::body`] makes of a page.
#[derive(Default)]
pub struct Body {
    pub html: String,
    /// The headings: level, place and text.
    pub headings: Vec<(u8, String, String)>,
    /// The text for the search.
    pub text: String,
    /// The page's title shows in it already.
    pub titled: bool,
    pub language: Option<String>,
    pub description: Option<String>,
    pub byline: Vec<String>,
    /// It needs the whole width.
    pub wide: bool,
}

/// What is around the content of a page.
struct Shell<'a> {
    url: &'a str,
    title: &'a str,
    head: String,
    language: Option<&'a str>,
    class: &'a str,
}

fn shell(site: &str, s: &Shell, content: &str) -> String {
    let root = root_of(s.url);
    let title = if s.title == site || s.url == "index.html" {
        esc(site)
    } else {
        format!("{} - {}", esc(s.title), esc(site))
    };
    let lang = match s.language {
        Some(l) => format!(" lang=\"{}\"", attr_esc(l)),
        None => String::new(),
    };
    let link = |url: &str, text: &str| {
        let here = if url == s.url {
            " aria-current=\"page\""
        } else {
            ""
        };
        format!("<a href=\"{root}{url}\"{here}>{text}</a>")
    };
    format!(
        "<!DOCTYPE html>\n<html{lang}>\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <meta name=\"generator\" content=\"NotepadEX\">\n{head}<title>{title}</title>\n\
         <link rel=\"stylesheet\" href=\"{root}assets/site.css\">\n\
         <script defer src=\"{root}assets/pages.js\"></script>\n\
         <script defer src=\"{root}assets/site.js\"></script>\n</head>\n\
         <body data-root=\"{root}\" data-page=\"{page}\">\n\
         <a class=\"nx-skip\" href=\"#nx-main\">Skip to content</a>\n\
         <div class=\"nx-bar\">\n\
         <button type=\"button\" id=\"nx-menu\" aria-controls=\"nx-side\" aria-expanded=\"false\" aria-label=\"Menu\">☰</button>\n\
         <a class=\"nx-site\" href=\"{root}index.html\">{site}</a>\n\
         <div class=\"nx-search\" role=\"search\" hidden><input type=\"search\" id=\"nx-query\" placeholder=\"Search\" aria-label=\"Search the notes\" autocomplete=\"off\" spellcheck=\"false\"><div id=\"nx-found\" aria-live=\"polite\" hidden></div></div>\n\
         </div>\n\
         <div class=\"nx-page\">\n\
         <nav id=\"nx-side\" aria-label=\"Notes\">\n<p class=\"nx-views\">{all}{tags}{graph}</p>\n<div id=\"nx-tree\"></div>\n</nav>\n\
         <main id=\"nx-main\" class=\"{class}\">\n{content}</main>\n</div>\n</body>\n</html>\n",
        head = s.head,
        page = attr_esc(&href(s.url)),
        site = esc(site),
        all = link("notes.html", "All notes"),
        tags = link("tags.html", "Tags"),
        graph = link("graph.html", "Graph"),
        class = s.class,
    )
}

/// The place of a tag on the page of the tags.
pub fn tag_place(tag: &str) -> String {
    format!("tag-{}", nex_convert::html_out::place_name(tag))
}

/// Puts the pages in their frames, and makes the pages of the website
/// itself.
fn finish(b: &mut Builder, bodies: Vec<Body>, home: Option<usize>) {
    let title = match b.job.options.title.trim() {
        "" => "Notes".to_string(),
        t => t.to_string(),
    };
    let n = b.pages.len();
    // as a reader looks for them: by folder and name
    let mut order: Vec<usize> = (0..n).collect();
    let key = |i: &usize| {
        let p = &b.pages[*i];
        (folder(&p.rel).to_lowercase(), p.title.to_lowercase())
    };
    order.sort_by(|x, y| {
        let ((dx, tx), (dy, ty)) = (key(x), key(y));
        crate::note_query::value::natural(&dx, &dy)
            .then_with(|| crate::note_query::value::natural(&tx, &ty))
    });
    let place: HashMap<usize, usize> = order.iter().enumerate().map(|(k, i)| (*i, k)).collect();
    let mut into: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &(from, to) in &b.links {
        into[to].push(from);
    }
    for list in &mut into {
        list.sort_by_key(|i| place[i]);
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for (i, body) in bodies.iter().enumerate() {
        let p = &b.pages[i];
        let root = root_of(&p.url);
        let mut head = String::new();
        if let Some(d) = &body.description {
            let _ = writeln!(
                head,
                "<meta name=\"description\" content=\"{}\">",
                attr_esc(d)
            );
        }
        let mut s = String::new();
        let dir = folder(&p.rel);
        if !dir.is_empty() {
            let _ = writeln!(
                s,
                "<p class=\"nx-path\">{}</p>",
                esc(&dir.replace('/', " / "))
            );
        }
        s.push_str("<article>\n");
        let mut top = String::new();
        if !body.titled {
            let _ = writeln!(top, "<h1>{}</h1>", esc(&p.title));
        }
        if !body.byline.is_empty() {
            let _ = writeln!(
                top,
                "<p class=\"date\">{}</p>",
                esc(&body.byline.join(" · "))
            );
        }
        if !top.is_empty() {
            let _ = write!(s, "<header>\n{top}</header>\n");
        }
        let contents: Vec<_> = body.headings.iter().filter(|h| h.0 <= 3).collect();
        if contents.len() > 3 {
            s.push_str("<details class=\"nx-contents\"><summary>On this page</summary>\n<ul>\n");
            for (level, id, text) in contents {
                let _ = writeln!(
                    s,
                    "<li class=\"nx-l{level}\"><a href=\"#{}\">{}</a></li>",
                    attr_esc(&nex_convert::html_out::place_name(id)),
                    esc(text)
                );
            }
            s.push_str("</ul>\n</details>\n");
        }
        s.push_str(&body.html);
        s.push_str("</article>\n");
        if !p.meta.tags.is_empty() {
            s.push_str("<p class=\"nx-tags\">");
            for t in &p.meta.tags {
                let _ = write!(
                    s,
                    "<a class=\"nx-tag\" href=\"{root}tags.html#{}\">#{}</a> ",
                    attr_esc(&tag_place(t)),
                    esc(t)
                );
            }
            s.push_str("</p>\n");
        }
        if !into[i].is_empty() {
            s.push_str(
                "<section class=\"nx-links\" aria-labelledby=\"nx-linked\">\n\
                 <h2 id=\"nx-linked\">Linked from</h2>\n<ul>\n",
            );
            for &from in &into[i] {
                s.push_str(&entry(&b.pages[from], &root));
            }
            s.push_str("</ul>\n</section>\n");
        }
        let frame = Shell {
            url: &p.url,
            title: &p.title,
            head,
            language: body.language.as_deref(),
            class: if body.wide { "nx-wide" } else { "" },
        };
        out.push((p.url.clone(), shell(&title, &frame, &s)));
    }
    let plain = |url, name| Shell {
        url,
        title: name,
        head: String::new(),
        language: None,
        class: "",
    };
    // every note, for those without JavaScript too
    let mut list = String::new();
    let mut last: Option<&str> = None;
    for &i in &order {
        let p = &b.pages[i];
        let dir = folder(&p.rel);
        if last != Some(dir) {
            if last.is_some() {
                list.push_str("</ul>\n");
            }
            if !dir.is_empty() {
                let _ = writeln!(list, "<h2>{}</h2>", esc(&dir.replace('/', " / ")));
            }
            list.push_str("<ul>\n");
            last = Some(dir);
        }
        list.push_str(&entry(p, ""));
    }
    list.push_str("</ul>\n");
    let all = format!("<article>\n<h1>All notes</h1>\n{list}</article>\n");
    out.push((
        "notes.html".into(),
        shell(&title, &plain("notes.html", "All notes"), &all),
    ));
    if home.is_none() {
        let front = format!("<article>\n<h1>{}</h1>\n{list}</article>\n", esc(&title));
        out.push((
            "index.html".into(),
            shell(&title, &plain("index.html", &title), &front),
        ));
    }
    // the tags
    let mut tags: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for &i in &order {
        for t in &b.pages[i].meta.tags {
            tags.entry(t).or_default().push(i);
        }
    }
    let mut s = String::from("<article>\n<h1>Tags</h1>\n");
    if tags.is_empty() {
        s.push_str("<p>The notes have no tags.</p>\n");
    }
    for (t, notes) in &tags {
        let _ = write!(
            s,
            "<h2 id=\"{}\">#{}</h2>\n<ul>\n",
            attr_esc(&tag_place(t)),
            esc(t)
        );
        for &i in notes {
            s.push_str(&entry(&b.pages[i], ""));
        }
        s.push_str("</ul>\n");
    }
    s.push_str("</article>\n");
    out.push((
        "tags.html".into(),
        shell(&title, &plain("tags.html", "Tags"), &s),
    ));
    let graph = Shell {
        head: "<script defer src=\"assets/graph.js\"></script>\n".into(),
        class: "nx-wide",
        ..plain("graph.html", "Graph")
    };
    let s = "<h1>Graph</h1>\n\
             <p>Every dot is a note and every line a link. Drag to move, scroll to zoom, click a note to open it. The same notes are in the <a href=\"notes.html\">list of all notes</a>.</p>\n\
             <canvas id=\"nx-graph\" role=\"img\" aria-label=\"The notes and the links between them\"></canvas>\n";
    out.push(("graph.html".into(), shell(&title, &graph, s)));

    // what the scripts read: files of their own, so that the website also
    // works from a folder, where pages can't fetch anything
    let json = |v: &serde_json::Value| v.to_string();
    let pages: Vec<serde_json::Value> = order
        .iter()
        .map(|&i| {
            let p = &b.pages[i];
            serde_json::json!([href(&p.url), p.title, folder(&p.rel)])
        })
        .collect();
    let search: Vec<serde_json::Value> = order
        .iter()
        .map(|&i| {
            let heads: Vec<&str> = bodies[i].headings.iter().map(|h| h.2.as_str()).collect();
            let text = cut(&bodies[i].text, MAX_SEARCH);
            serde_json::json!([heads.join("\n"), b.pages[i].meta.tags.join(" "), text])
        })
        .collect();
    let links: Vec<(usize, usize)> = b.links.iter().map(|(x, y)| (place[x], place[y])).collect();
    let keys: Vec<&str> = order.iter().map(|&i| b.pages[i].rel.as_str()).collect();
    let spots: Vec<serde_json::Value> = crate::notes_graph::lay_out(&keys, &links)
        .into_iter()
        .zip(&order)
        .map(|(at, &i)| {
            let tag = b.pages[i].meta.tags.first();
            let hue = tag.map(|t| crate::notes_graph::tag_hue(t.split('/').next().unwrap_or(t)));
            serde_json::json!([at.x.round(), at.y.round(), hue])
        })
        .collect();
    let scripts = [
        (
            "assets/pages.js",
            format!("window.nxPages={};\n", json(&pages.into())),
        ),
        (
            "assets/search.js",
            format!("window.nxText={};\n", json(&search.into())),
        ),
        (
            "assets/graph.js",
            format!(
                "window.nxGraph={{\"dots\":{},\"lines\":{}}};\n",
                json(&spots.into()),
                json(&serde_json::json!(links))
            ),
        ),
        ("assets/site.js", include_str!("site.js").to_string()),
        (
            "assets/site.css",
            format!(
                "{}{}{}",
                nex_convert::html_out::CSS,
                include_str!("site.css"),
                super::code::CSS
            ),
        ),
        // GitHub Pages takes the files as they are
        (".nojekyll", String::new()),
    ];
    let scripts = scripts.map(|(url, text)| (url.to_string(), text));
    b.files.extend(
        out.into_iter()
            .chain(scripts)
            .map(|(url, text)| (url, Content::Data(text.into_bytes()))),
    );
}

fn entry(p: &Page, root: &str) -> String {
    format!(
        "<li><a href=\"{root}{}\">{}</a></li>\n",
        attr_esc(&href(&p.url)),
        esc(&p.title)
    )
}

/// The start of `s`, at most `max` bytes.
fn cut(s: &str, max: usize) -> &str {
    let mut end = max.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

impl Builder<'_> {
    /// The content of page `i`.
    fn body(&mut self, i: usize, allowed: &Resolver) -> Body {
        // (the queries of the page ask the vault while the rest changes)
        let vault = std::mem::take(&mut self.vault);
        let path = self.pages[i].path.clone();
        let data = Data::new(&vault, allowed, self.job.now, Some(&path));
        let mut ctx = Ctx::new(i, &self.pages[i], &data);
        let mut body = Body::default();
        match self.pages[i].kind {
            Kind::Markdown => {
                let doc = self.pages[i].doc.clone();
                let doc = self.document(doc, &mut ctx);
                let title = self.pages[i].title.to_lowercase();
                body.titled = match doc.blocks.first() {
                    // a note named by its file shows its own heading
                    Some(Block::Heading { level: 1, text, .. }) => {
                        self.pages[i].meta.prop("title").is_none()
                            || nex_convert::plain(text).trim().to_lowercase() == title
                    }
                    _ => false,
                };
                super::page::headings(&doc.blocks, &mut body.headings);
                body.text = super::page::text_of(&doc);
                body.language = doc.meta.language.clone().filter(|l| {
                    !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                });
                body.description = doc.meta.description.clone();
                body.byline = doc.meta.authors.clone();
                body.byline.extend(doc.meta.date.clone());
                body.html = self.html(&doc, &mut ctx);
                if self.pages[i].meta.prop("kanban-plugin").is_some() {
                    body.wide = true;
                }
            }
            Kind::Text => {
                body.text = self.pages[i].text.clone();
                body.html = self.plain_text(&mut ctx);
            }
            Kind::Base => {
                let blocks = self.query("base", &self.pages[i].text.clone(), &mut ctx);
                let doc = Document {
                    blocks,
                    ..Default::default()
                };
                body.text = super::page::text_of(&doc);
                body.html = self.html(&doc, &mut ctx);
                body.wide = true;
            }
            _ => {
                body.html = self.drawing(i, &mut ctx, true);
                body.wide = true;
            }
        }
        body.text.push_str(&ctx.extra);
        drop(ctx);
        drop(data);
        self.vault = vault;
        body
    }

    /// `doc`, its links and pictures already those of the website, as HTML.
    pub fn html(&mut self, doc: &Document, ctx: &mut Ctx) -> String {
        let images = HashMap::new();
        let assets = nex_convert::Assets {
            images: &images,
            diagram: &|_| Err(String::new()),
            svg_to_png: &|_, _| Err(String::new()),
            to_png: &|_| Err(String::new()),
            fallback_title: "",
            now: "",
        };
        let mut drawer = Drawer {
            raw: &ctx.raw,
            code: &mut self.code,
        };
        let out = nex_convert::html_out::fragment(doc, &assets, &mut drawer);
        for w in out.warnings {
            self.warn(format!("{}: {w}", self.pages[ctx.page].rel));
        }
        String::from_utf8(out.bytes).unwrap_or_default()
    }
}
