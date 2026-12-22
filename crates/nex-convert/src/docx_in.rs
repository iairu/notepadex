//! Reads Word documents (.docx): headings, lists, tables, pictures, notes,
//! links and equations. Deleted text of tracked changes, comments, headers
//! and footers and the table of contents are left out.

use crate::dom::{from_xml, El};
use crate::html::{task_box, Grid};
use crate::package::{media_name, resolve, Package};
use crate::{math, paragraph, plain, tidy, Align, Block, Document, Image, Import, Inline, Item};
use crate::{Style, MEDIA};
use std::collections::{HashMap, HashSet};

pub fn read(bytes: &[u8]) -> Result<Import, String> {
    if bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) {
        return Err("this is an old Word file (.doc), or one with a password: save it as a .docx without one in Word first".into());
    }
    let mut z = Package::open(bytes)?;
    let main = z
        .text("_rels/.rels")
        .and_then(|t| from_xml(&t).ok())
        .and_then(|r| {
            r.els()
                .find(|e| {
                    e.attr("Type")
                        .is_some_and(|t| t.ends_with("/officeDocument"))
                })
                .and_then(|e| e.attr("Target"))
                .map(|t| resolve("", t))
        })
        .unwrap_or_else(|| "word/document.xml".into());
    let text = z
        .text(&main)
        .ok_or("not a Word document: its text is missing")?;
    let document = from_xml(&text)?;
    let rels = Rels::read(&mut z, &main);
    let part = |z: &mut Package, kind: &str| {
        let path = rels.part(kind)?;
        Some((from_xml(&z.text(&path)?).ok()?, path))
    };
    let styles = part(&mut z, "/styles")
        .map(|(e, _)| read_styles(&e))
        .unwrap_or_default();
    let numbers = part(&mut z, "/numbering")
        .map(|(e, _)| read_numbers(&e))
        .unwrap_or_default();
    let footnotes = part(&mut z, "/footnotes");
    let endnotes = part(&mut z, "/endnotes");

    let mut r = Reader {
        z,
        styles,
        numbers,
        rels,
        media: Vec::new(),
        names: HashMap::new(),
        counters: HashMap::new(),
        started: HashSet::new(),
        boxes: Vec::new(),
        diagram: None,
        authors: Vec::new(),
        date: None,
        titled: false,
        referred: Vec::new(),
    };
    let mut blocks = r.blocks(document.child("body").unwrap_or(&document));
    // a title with authors or a date under it is not a chapter
    let title = match blocks.first() {
        Some(Block::Heading { level: 1, text, .. })
            if r.titled && !(r.authors.is_empty() && r.date.is_none()) =>
        {
            Some(plain(text))
        }
        _ => None,
    };
    if title.is_some() {
        blocks.remove(0);
    }
    let mut doc = Document {
        blocks,
        ..Default::default()
    };
    doc.meta.title = title;
    let mut notes = Vec::new();
    for (found, prefix) in [(footnotes, "f"), (endnotes, "e")] {
        let Some((e, path)) = found else { continue };
        r.rels = Rels::read(&mut r.z, &path);
        for n in e.els() {
            let label = format!("{prefix}{}", n.attr("id").unwrap_or(""));
            if r.referred.contains(&label) {
                let blocks = r.blocks(n);
                notes.push((label, blocks));
            }
        }
    }
    // numbered in the order they are referred to
    notes.sort_by_key(|(l, _)| r.referred.iter().position(|x| x == l));
    doc.each_inlines(&mut |v| {
        v.retain_mut(|i| {
            let Inline::Note(l) = i else { return true };
            let n = notes.iter().position(|(n, _)| n == l);
            *l = n.map(|n| (n + 1).to_string()).unwrap_or_default();
            n.is_some()
        })
    });
    doc.notes = notes
        .into_iter()
        .enumerate()
        .map(|(i, (_, b))| ((i + 1).to_string(), b))
        .collect();
    doc.meta.authors = r.authors;
    doc.meta.date = r.date;
    Ok(Import {
        document: doc,
        media: r.media,
    })
}

/// The relationships of a part: their kind, target and whether it is
/// outside the file.
struct Rels(HashMap<String, (String, String, bool)>);

impl Rels {
    fn read(z: &mut Package, part: &str) -> Rels {
        let path = match part.rsplit_once('/') {
            Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
            None => format!("_rels/{part}.rels"),
        };
        let mut out = HashMap::new();
        if let Some(e) = z.text(&path).and_then(|t| from_xml(&t).ok()) {
            for r in e.els() {
                let get = |n: &str| r.attr(n).unwrap_or("").to_string();
                let external = r.attr("TargetMode") == Some("External");
                let target = if external {
                    get("Target")
                } else {
                    resolve(part, &get("Target"))
                };
                out.insert(get("Id"), (get("Type"), target, external));
            }
        }
        Rels(out)
    }

    fn part(&self, kind: &str) -> Option<String> {
        self.0
            .values()
            .find(|(k, _, _)| k.ends_with(kind))
            .map(|(_, t, _)| t.clone())
    }
}

#[derive(Debug, Clone, Default)]
struct WordStyle {
    name: String,
    based: String,
    outline: Option<u8>,
    number: Option<(String, u32)>,
    run: Option<El>,
}

fn val<'a>(e: &'a El, child: &str) -> Option<&'a str> {
    e.child(child).and_then(|c| c.attr("val"))
}

/// A switch such as `<w:b/>`: on unless it says off.
fn on(e: &El, child: &str) -> Option<bool> {
    e.child(child)
        .map(|c| !matches!(c.attr("val"), Some("0" | "false" | "off" | "none")))
}

fn read_styles(e: &El) -> HashMap<String, WordStyle> {
    let mut out = HashMap::new();
    for s in e.els().filter(|s| s.name == "style") {
        let ppr = s.child("pPr");
        out.insert(
            s.attr("styleId").unwrap_or("").to_string(),
            WordStyle {
                name: val(s, "name").unwrap_or("").to_ascii_lowercase(),
                based: val(s, "basedOn").unwrap_or("").to_string(),
                outline: ppr
                    .and_then(|p| val(p, "outlineLvl"))
                    .and_then(|v| v.parse().ok()),
                number: ppr.and_then(number_of),
                run: s.child("rPr").cloned(),
            },
        );
    }
    out
}

/// The list and the level a paragraph's properties name.
fn number_of(ppr: &El) -> Option<(String, u32)> {
    let n = ppr.child("numPr")?;
    let level = val(n, "ilvl").and_then(|v| v.parse().ok()).unwrap_or(0);
    Some((val(n, "numId")?.to_string(), level))
}

#[derive(Debug, Clone, Default)]
struct Level {
    format: String,
    text: String,
    start: u64,
}

#[derive(Debug, Clone, Default)]
struct Numbers {
    /// The levels of each list, and the scheme they come from.
    lists: HashMap<String, (String, HashMap<u32, Level>)>,
    /// The numbers lists start anew at, by list and level.
    starts: HashMap<(String, u32), u64>,
}

fn read_numbers(e: &El) -> Numbers {
    let level = |l: &El| Level {
        format: val(l, "numFmt").unwrap_or("decimal").to_string(),
        text: val(l, "lvlText").unwrap_or("").to_string(),
        start: val(l, "start").and_then(|s| s.parse().ok()).unwrap_or(1),
    };
    let index = |l: &El| l.attr("ilvl").and_then(|i| i.parse().ok()).unwrap_or(0);
    let mut schemes: HashMap<String, HashMap<u32, Level>> = HashMap::new();
    for a in e.els().filter(|a| a.name == "abstractNum") {
        let levels = a
            .els()
            .filter(|l| l.name == "lvl")
            .map(|l| (index(l), level(l)))
            .collect();
        schemes.insert(a.attr("abstractNumId").unwrap_or("").to_string(), levels);
    }
    let mut out = Numbers::default();
    for n in e.els().filter(|a| a.name == "num") {
        let id = n.attr("numId").unwrap_or("").to_string();
        let scheme = val(n, "abstractNumId").unwrap_or("").to_string();
        let mut levels = schemes.get(&scheme).cloned().unwrap_or_default();
        for o in n.els().filter(|o| o.name == "lvlOverride") {
            if let Some(l) = o.child("lvl") {
                levels.insert(index(o), level(l));
            }
            if let Some(s) = val(o, "startOverride").and_then(|s| s.parse().ok()) {
                out.starts.insert((id.clone(), index(o)), s);
            }
        }
        out.lists.insert(id, (scheme, levels));
    }
    out
}

/// What a paragraph is, by its style.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Role {
    Body,
    Heading(u8),
    Title,
    Quote,
    Code,
    Continue,
    Term,
    Definition,
    Caption,
    Author,
    Date,
    Contents,
    Rule,
}

fn role_of(name: &str) -> Role {
    if let Some(l) = name
        .strip_prefix("heading ")
        .and_then(|l| l.trim().parse::<u8>().ok())
    {
        return Role::Heading(l.clamp(1, 6));
    }
    match name {
        "title" => Role::Title,
        "author" => Role::Author,
        "date" => Role::Date,
        "caption" | "image caption" | "table caption" => Role::Caption,
        "quote" | "intense quote" | "block text" | "block quote" | "quotations" => Role::Quote,
        "definition term" => Role::Term,
        "definition" => Role::Definition,
        "horizontal rule" => Role::Rule,
        "html preformatted" | "macro" | "preformatted text" | "code" => Role::Code,
        "toc heading" => Role::Contents,
        n if n.starts_with("source code") || n.starts_with("code block") => Role::Code,
        n if n.starts_with("list continue") => Role::Continue,
        n if n.starts_with("toc ") || n.starts_with("table of figures") => Role::Contents,
        _ => Role::Body,
    }
}

struct Field {
    code: String,
    result: bool,
    /// Where its result starts in the line.
    at: usize,
}

struct Reader<'a> {
    z: Package<'a>,
    styles: HashMap<String, WordStyle>,
    numbers: Numbers,
    rels: Rels,
    media: Vec<(String, Vec<u8>)>,
    names: HashMap<String, Option<String>>,
    /// The next number of each scheme's levels.
    counters: HashMap<(String, u32), u64>,
    /// The lists whose own start was used.
    started: HashSet<(String, u32)>,
    /// The text boxes met in a paragraph.
    boxes: Vec<Block>,
    diagram: Option<String>,
    authors: Vec<String>,
    date: Option<String>,
    /// The text starts with a title.
    titled: bool,
    referred: Vec<String>,
}

/// The document as it is put together.
#[derive(Default)]
struct Flow {
    out: Vec<Block>,
    /// The open lists, the outermost first.
    lists: Vec<Open>,
    /// Whether the last block is code or a quote that the next paragraph of
    /// the same style goes on with.
    joins: bool,
}

struct Open {
    level: u32,
    id: String,
    start: Option<u64>,
    tight: bool,
    items: Vec<Item>,
}

impl Flow {
    fn close(&mut self) {
        let Some(l) = self.lists.pop() else { return };
        let b = Block::List {
            start: l.start,
            tight: l.tight,
            items: l.items,
        };
        self.here(true).push(b);
    }

    fn close_all(&mut self) {
        while !self.lists.is_empty() {
            self.close();
        }
    }

    /// Where the next block goes: the last item, or after the lists.
    fn here(&mut self, inside: bool) -> &mut Vec<Block> {
        if !inside {
            self.close_all();
        }
        match self.lists.last_mut().and_then(|l| l.items.last_mut()) {
            Some(i) => &mut i.blocks,
            None => &mut self.out,
        }
    }
}

impl Reader<'_> {
    /// The styles `id` is made of, itself first.
    fn chain<'s>(&'s self, id: &str) -> impl Iterator<Item = &'s WordStyle> {
        let mut next = self.styles.get(id);
        std::iter::from_fn(move || {
            let s = next?;
            next = self.styles.get(&s.based);
            Some(s)
        })
        // styles based on each other in a circle
        .take(16)
    }

    fn role(&self, id: &str) -> Role {
        for s in self.chain(id) {
            let role = role_of(&s.name);
            if role != Role::Body {
                return role;
            }
            if let Some(l @ 0..=5) = s.outline {
                return Role::Heading(l + 1);
            }
        }
        // a document without the style's definition
        if !self.styles.contains_key(id) {
            if let Some(l) = id
                .strip_prefix("Heading")
                .and_then(|n| n.parse::<u8>().ok())
            {
                return Role::Heading(l.clamp(1, 6));
            }
        }
        Role::Body
    }

    fn blocks(&mut self, e: &El) -> Vec<Block> {
        let mut f = Flow::default();
        self.flow(e, &mut f);
        f.close_all();
        f.out
    }

    fn flow(&mut self, e: &El, f: &mut Flow) {
        for c in e.els() {
            match c.name.as_str() {
                "p" => self.paragraph(c, f),
                "tbl" => {
                    let blocks = self.table(c);
                    // a table set in belongs to the item before it
                    let inset = c
                        .child("tblPr")
                        .and_then(|p| p.child("tblInd"))
                        .and_then(|i| i.attr("w"))
                        .and_then(|w| w.parse::<i32>().ok())
                        .is_some_and(|w| w >= 300);
                    f.here(inset).extend(blocks);
                    f.joins = false;
                }
                "sdt" => {
                    let contents = c
                        .child("sdtPr")
                        .and_then(|p| p.child("docPartObj"))
                        .and_then(|d| val(d, "docPartGallery"))
                        .is_some_and(|g| g.contains("Table of Contents"));
                    if let (false, Some(c)) = (contents, c.child("sdtContent")) {
                        self.flow(c, f);
                    }
                }
                "ins" | "moveTo" | "customXml" | "smartTag" => self.flow(c, f),
                "AlternateContent" => {
                    if let Some(c) = c.child("Choice").or(c.child("Fallback")) {
                        self.flow(c, f);
                    }
                }
                "oMathPara" | "oMath" => {
                    let tex = math::tex_of_omml(c);
                    if !tex.is_empty() {
                        f.here(false).push(Block::Math(tex));
                    }
                }
                _ => {}
            }
        }
    }

    fn paragraph(&mut self, p: &El, f: &mut Flow) {
        let none = El::default();
        let ppr = p.child("pPr").unwrap_or(&none);
        let style = val(ppr, "pStyle").unwrap_or("");
        let mut role = self.role(style);
        let outline = val(ppr, "outlineLvl").and_then(|v| v.parse::<u8>().ok());
        if let (Role::Body, Some(l @ 0..=5)) = (role, outline) {
            role = Role::Heading(l + 1);
        }
        let joined = std::mem::take(&mut f.joins);
        if role == Role::Contents {
            return;
        }
        if role == Role::Title {
            self.titled |= f.out.is_empty() && f.lists.is_empty();
            role = Role::Heading(1);
        }
        let left = ppr
            .child("ind")
            .and_then(|i| i.attr("left").or(i.attr("start")))
            .and_then(|l| l.parse::<i32>().ok())
            .unwrap_or(0);

        let mut number = number_of(ppr)
            .or_else(|| self.chain(style).find_map(|s| s.number.clone()))
            .filter(|(id, _)| id != "0" && !matches!(role, Role::Heading(_)));
        // Pandoc's items go on in a list with nothing for a number
        let goes_on = number.as_ref().is_some_and(|n| self.blank(n));
        if goes_on {
            let level = number.take().map_or(0, |(_, l)| l);
            while f.lists.len() > 1 && f.lists.last().is_some_and(|o| o.level > level) {
                f.close();
            }
            if role == Role::Body && !f.lists.is_empty() {
                role = Role::Continue;
            }
        }

        if role == Role::Code || (role == Role::Body && self.all_mono(p)) {
            let mut text = String::new();
            raw(p, &mut text);
            let to = f.here(goes_on || left >= 300);
            match to.last_mut() {
                Some(Block::Code { text: t, .. }) if joined => {
                    t.push('\n');
                    t.push_str(&text);
                }
                _ => to.push(Block::Code {
                    lang: String::new(),
                    text,
                }),
            }
            f.joins = true;
            return;
        }

        let mut line = Vec::new();
        self.line(p, &mut line, &mut Vec::new());
        let boxes = std::mem::take(&mut self.boxes);
        let mut blocks = match self.diagram.take() {
            Some(source) if plain(&line).trim().is_empty() => vec![Block::Diagram(source)],
            _ => paragraph(line),
        };
        let bordered = ppr
            .child("pBdr")
            .is_some_and(|b| b.child("bottom").is_some() || b.child("top").is_some());
        let mut ruled = role == Role::Rule || bordered;
        p.walk(&mut |e| ruled |= e.name == "rect" && e.attr("hr") == Some("t"));
        if blocks.is_empty() && boxes.is_empty() && ruled {
            blocks.push(Block::Rule);
        }

        if let Some((id, level)) = number {
            // an item that starts with a list, code or a table has no text
            let own = style == "ListParagraph";
            if (own || !blocks.is_empty()) && self.item(&id, level, &mut blocks, ppr, f) {
                f.here(true).extend(boxes);
                return;
            }
        }
        for b in blocks {
            self.put(b, role, left, joined, f);
        }
        if !boxes.is_empty() {
            f.here(false).extend(boxes);
        }
    }

    /// Adds a paragraph that is not in a list.
    fn put(&mut self, b: Block, role: Role, left: i32, joined: bool, f: &mut Flow) {
        let b = match (role, b) {
            (Role::Heading(level), Block::Para(mut text)) => {
                // the style makes it bold, and often the text does too
                while let [Inline::Style(Style::Strong | Style::Emph | Style::Under, v)] =
                    text.as_mut_slice()
                {
                    text = std::mem::take(v);
                }
                let id = text.iter().find_map(|i| match i {
                    Inline::Anchor(a) => Some(a.clone()),
                    _ => None,
                });
                f.here(false).push(Block::Heading {
                    level,
                    id: id.unwrap_or_default(),
                    text,
                });
                return;
            }
            (Role::Author, Block::Para(v)) => {
                let names = plain(&v);
                self.authors
                    .extend(names.split(", ").map(|a| a.trim().to_string()));
                return;
            }
            (Role::Date, Block::Para(v)) => {
                self.date = Some(plain(&v));
                return;
            }
            (Role::Term, Block::Para(v)) => {
                let to = f.here(false);
                match to.last_mut() {
                    Some(Block::Defs(d)) => d.push((v, Vec::new())),
                    _ => to.push(Block::Defs(vec![(v, Vec::new())])),
                }
                return;
            }
            (Role::Caption, Block::Para(v)) => {
                let under = match f.here(true).last() {
                    Some(Block::Para(p)) => {
                        matches!(p.as_slice(), [Inline::Image(i)] if i.alt == plain(&v))
                    }
                    _ => false,
                };
                if under {
                    return;
                }
                Block::Para(tidy(vec![Inline::Style(Style::Emph, v)]))
            }
            (_, b) => b,
        };
        match role {
            Role::Definition => {
                let to = f.here(false);
                match to.last_mut() {
                    Some(Block::Defs(d)) if !d.is_empty() => d.last_mut().unwrap().1.push(vec![b]),
                    _ => to.push(b),
                }
            }
            Role::Quote => {
                let alert = match &b {
                    Block::Para(v) => match v.as_slice() {
                        [Inline::Style(Style::Strong, t)] => Some(plain(t).to_ascii_lowercase()),
                        _ => None,
                    },
                    _ => None,
                }
                .filter(|t| {
                    ["note", "tip", "important", "warning", "caution"].contains(&t.as_str())
                });
                // a quote in a list is set in more than a quote is
                let to = f.here(left > 700);
                match to.last_mut() {
                    Some(Block::Quote { blocks, .. }) if joined => blocks.push(b),
                    _ => to.push(Block::Quote {
                        blocks: if alert.is_some() { Vec::new() } else { vec![b] },
                        alert,
                    }),
                }
                f.joins = true;
            }
            role => {
                let goes_on = role == Role::Continue
                    || (left >= 300 && matches!(b, Block::Math(_) | Block::Diagram(_)));
                f.here(goes_on).push(b);
            }
        }
    }

    /// Whether the items of a list have nothing for a number.
    fn blank(&self, (id, level): &(String, u32)) -> bool {
        let level = self.numbers.lists.get(id).and_then(|l| l.1.get(level));
        level.is_some_and(|l| {
            // a list of tasks has no numbers either, but boxes in the text
            l.format == "bullet" && l.text.trim().is_empty()
        })
    }

    /// Adds a list's paragraph; false when it is not one after all.
    fn item(
        &mut self,
        id: &str,
        level: u32,
        blocks: &mut Vec<Block>,
        ppr: &El,
        f: &mut Flow,
    ) -> bool {
        let Some((scheme, levels)) = self.numbers.lists.get(id) else {
            return false;
        };
        let scheme = scheme.clone();
        let l = levels.get(&level).cloned().unwrap_or_default();
        let mut task = None;
        if let Some(Block::Para(v)) = blocks.first_mut() {
            if let Some(Inline::Text(t)) = v.first_mut() {
                if let Some((done, rest)) = task_box(t) {
                    task = Some(done);
                    *t = rest.to_string();
                }
            }
        }
        match l.text.chars().next() {
            Some('☐' | '□') => task = task.or(Some(false)),
            Some('☑' | '☒') => task = task.or(Some(true)),
            _ => {}
        }
        if l.format == "none" && task.is_none() {
            return false;
        }
        let ordered = !matches!(l.format.as_str(), "bullet" | "none");

        // back to the list of this level; the first item may be deeper than
        // the ones after it
        while f.lists.len() > 1 && f.lists.last().is_some_and(|o| o.level > level) {
            f.close();
        }
        let key = (scheme.clone(), level);
        let own = (id.to_string(), level);
        let mut number = self.counters.get(&key).copied();
        if let Some(start) = self.numbers.starts.get(&own) {
            if self.started.insert(own) {
                number = Some(*start);
            }
        }
        let first = number.is_none();
        let number = number.unwrap_or(l.start);
        self.counters.insert(key, number + 1);
        // the levels below start again
        self.counters
            .retain(|(s, lv), _| *s != scheme || *lv <= level);

        let open = f.lists.last().filter(|o| o.level >= level);
        let fits = open
            .is_some_and(|o| o.start.is_some() == ordered && (!ordered || o.id == id && !first));
        if open.is_some() && !fits {
            f.close();
        }
        if !fits {
            f.lists.push(Open {
                level,
                id: id.to_string(),
                start: ordered.then_some(number),
                tight: true,
                items: Vec::new(),
            });
        }
        let open = f.lists.last_mut().unwrap();
        open.tight &= on(ppr, "contextualSpacing") != Some(false);
        open.items.push(Item {
            task,
            blocks: std::mem::take(blocks),
        });
        true
    }

    fn table(&mut self, t: &El) -> Vec<Block> {
        /// The elements `name` of a table, past what may be around them.
        fn parts<'a>(e: &'a El, name: &str, out: &mut Vec<&'a El>) {
            for c in e.els() {
                match c.name.as_str() {
                    n if n == name => out.push(c),
                    "sdt" | "sdtContent" | "ins" | "customXml" => parts(c, name, out),
                    _ => {}
                }
            }
        }
        let mut rows = Vec::new();
        parts(t, "tr", &mut rows);
        let rows: Vec<Vec<&El>> = rows
            .into_iter()
            .map(|r| {
                let mut c = Vec::new();
                parts(r, "tc", &mut c);
                c
            })
            .collect();
        // a frame around some text
        if rows.iter().all(|r| r.len() <= 1) {
            return rows
                .into_iter()
                .flatten()
                .flat_map(|c| self.blocks(c))
                .collect();
        }
        let mut grid = Grid::default();
        let mut align: Vec<Align> = Vec::new();
        let none = El::default();
        for row in rows {
            grid.start_row();
            for c in row {
                let pr = c.child("tcPr").unwrap_or(&none);
                let across = val(pr, "gridSpan")
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(1)
                    .clamp(1, 100);
                let below = pr
                    .child("vMerge")
                    .is_some_and(|m| m.attr("val") != Some("restart"));
                let blocks = if below { Vec::new() } else { self.blocks(c) };
                let col = grid.cell(blocks, across, 1);
                if align.len() <= col {
                    align.resize(col + 1, Align::None);
                }
                if align[col] == Align::None {
                    let jc = c
                        .child("p")
                        .and_then(|p| p.child("pPr"))
                        .and_then(|p| val(p, "jc"));
                    align[col] = match jc {
                        Some("center") => Align::Center,
                        Some("right" | "end") => Align::Right,
                        _ => Align::None,
                    };
                }
            }
        }
        grid.table(align).map(Block::Table).into_iter().collect()
    }

    /// Whether all the text of a paragraph is in a font of code.
    fn all_mono(&self, p: &El) -> bool {
        let mut any = false;
        let mut all = true;
        p.walk(&mut |r| match r.name.as_str() {
            "drawing" | "pict" | "oMath" => all = false,
            "r" if r.child("t").is_some_and(|t| !t.text().trim().is_empty()) => {
                any = true;
                // a run with the style of code is code in the text
                all &= r
                    .child("rPr")
                    .is_some_and(|p| mono(p) && p.child("rStyle").is_none());
            }
            _ => {}
        });
        any && all
    }

    /// The text of a paragraph and what is around it (links, changes).
    fn line(&mut self, e: &El, out: &mut Vec<Inline>, fields: &mut Vec<Field>) {
        for c in e.els() {
            match c.name.as_str() {
                "r" => self.run(c, out, fields),
                "hyperlink" => {
                    let mut text = Vec::new();
                    self.line(c, &mut text, fields);
                    let anchor = c.attr("anchor").map(|a| format!("#{a}"));
                    let url = match c.attr("r:id").and_then(|id| self.rels.0.get(id)) {
                        Some((_, t, _)) => Some(format!("{t}{}", anchor.unwrap_or_default())),
                        None => anchor,
                    };
                    push_link(out, url, c.attr("tooltip").unwrap_or(""), text);
                }
                "fldSimple" => {
                    let mut text = Vec::new();
                    self.line(c, &mut text, fields);
                    push_link(out, c.attr("instr").and_then(link_of), "", text);
                }
                "bookmarkStart" => out.extend(
                    c.attr("name")
                        .filter(|n| *n != "_GoBack")
                        .map(|n| Inline::Anchor(n.to_string())),
                ),
                "oMath" | "oMathPara" => {
                    let display = c.name == "oMathPara";
                    let all: Vec<&El> = if display {
                        c.els().filter(|m| m.name == "oMath").collect()
                    } else {
                        vec![c]
                    };
                    for m in all {
                        let tex = math::tex_of_omml(m);
                        if !tex.is_empty() {
                            out.push(Inline::Math { tex, display });
                        }
                    }
                }
                "sdt" => {
                    if let Some(c) = c.child("sdtContent") {
                        self.line(c, out, fields);
                    }
                }
                "ins" | "moveTo" | "smartTag" | "customXml" | "dir" | "bdo" => {
                    self.line(c, out, fields)
                }
                "AlternateContent" => {
                    if let Some(c) = c.child("Choice").or(c.child("Fallback")) {
                        self.line(c, out, fields);
                    }
                }
                _ => {}
            }
        }
    }

    fn run(&mut self, r: &El, out: &mut Vec<Inline>, fields: &mut Vec<Field>) {
        let none = El::default();
        let pr = r.child("rPr").unwrap_or(&none);
        if on(pr, "vanish") == Some(true) {
            return;
        }
        let mut text = String::new();
        for c in r.els() {
            // a field's code is not text
            let shown = fields.iter().all(|f| f.result);
            match c.name.as_str() {
                "fldChar" => {
                    self.styled(pr, &mut text, out);
                    match c.attr("fldCharType") {
                        Some("begin") => fields.push(Field {
                            code: String::new(),
                            result: false,
                            at: out.len(),
                        }),
                        Some("separate") => {
                            if let Some(f) = fields.last_mut() {
                                f.result = true;
                                f.at = out.len();
                            }
                        }
                        _ => {
                            let field = fields.pop();
                            if let Some((f, url)) = field.and_then(|f| {
                                let url = link_of(&f.code)?;
                                Some((f, url))
                            }) {
                                let inner = out.split_off(f.at.min(out.len()));
                                push_link(out, Some(url), "", inner);
                            }
                        }
                    }
                }
                "instrText" => {
                    if let Some(f) = fields.last_mut() {
                        f.code.push_str(&c.text());
                    }
                }
                _ if !shown => {}
                "t" => text.push_str(&c.text()),
                "tab" | "ptab" => text.push(' '),
                "noBreakHyphen" => text.push('\u{2011}'),
                "sym" => text.extend(symbol(c)),
                "br" | "cr" => {
                    if !matches!(c.attr("type"), Some("page" | "column")) {
                        self.styled(pr, &mut text, out);
                        out.push(Inline::Break);
                    }
                }
                "footnoteReference" | "endnoteReference" => {
                    self.styled(pr, &mut text, out);
                    let label = format!("{}{}", &c.name[..1], c.attr("id").unwrap_or(""));
                    if !self.referred.contains(&label) {
                        self.referred.push(label.clone());
                    }
                    out.push(Inline::Note(label));
                }
                "drawing" | "pict" | "object" => {
                    self.styled(pr, &mut text, out);
                    self.drawing(c, out);
                }
                "AlternateContent" => {
                    self.styled(pr, &mut text, out);
                    if let Some(c) = c.child("Choice").or(c.child("Fallback")) {
                        self.drawing(c, out);
                    }
                }
                _ => {}
            }
        }
        self.styled(pr, &mut text, out);
    }

    /// Puts `text` in `out` with the look of its run.
    fn styled(&self, pr: &El, text: &mut String, out: &mut Vec<Inline>) {
        if text.is_empty() {
            return;
        }
        let text = std::mem::take(text);
        // the run's own properties go before its style's
        let mut props = vec![pr];
        let mut code = false;
        let mut link = false;
        for s in self.chain(val(pr, "rStyle").unwrap_or("")) {
            code |= s.name.contains("verbatim") || s.name.contains("code");
            link |= s.name.contains("hyperlink");
            props.extend(s.run.as_ref());
        }
        let is = |tag: &str| props.iter().find_map(|p| on(p, tag)) == Some(true);
        let vert = props.iter().find_map(|p| val(p, "vertAlign"));
        code |= props.iter().any(|p| mono(p));
        let key = code && pr.child("bdr").is_some();
        let mut i = if code && !key && !text.trim().is_empty() {
            Inline::Code(text)
        } else {
            Inline::Text(text)
        };
        for (on, style) in [
            (key, Style::Kbd),
            (vert == Some("superscript"), Style::Sup),
            (vert == Some("subscript"), Style::Sub),
            (is("highlight"), Style::Mark),
            (is("strike") || is("dstrike"), Style::Strike),
            (is("u") && !link, Style::Under),
            (is("i"), Style::Emph),
            (is("b"), Style::Strong),
        ] {
            if on {
                i = Inline::Style(style, vec![i]);
            }
        }
        // code in two runs is one
        if let (Inline::Code(t), Some(Inline::Code(last))) = (&i, out.last_mut()) {
            last.push_str(t);
            return;
        }
        out.push(i);
    }

    fn drawing(&mut self, d: &El, out: &mut Vec<Inline>) {
        // the text in a box comes after the paragraph
        if let Some(t) = d.find("txbxContent") {
            let mut b = self.blocks(t);
            self.boxes.append(&mut b);
            return;
        }
        let about = d.find("docPr");
        let get = |n: &str| about.and_then(|a| a.attr(n)).unwrap_or("").to_string();
        if get("title") == "Mermaid diagram" && !get("descr").is_empty() {
            self.diagram = Some(get("descr"));
            return;
        }
        let shown = d
            .find("extent")
            .and_then(|e| e.attr("cx"))
            .and_then(|c| c.parse::<f32>().ok())
            .map(|c| c / 9525.0);
        let mut ids = Vec::new();
        d.walk(&mut |e| match e.name.as_str() {
            "blip" => ids.extend(e.attr("r:embed").or(e.attr("r:link")).map(str::to_string)),
            "imagedata" => ids.extend(e.attr("r:id").map(str::to_string)),
            _ => {}
        });
        for id in ids {
            let Some((_, target, external)) = self.rels.0.get(&id).cloned() else {
                continue;
            };
            let src = if external {
                Some(target)
            } else {
                self.media_of(target)
            };
            let Some(src) = src else { continue };
            // a picture made clearly smaller keeps its size
            let natural = src
                .strip_prefix(MEDIA)
                .and_then(|n| self.media.iter().find(|(m, _)| m == n))
                .and_then(|(_, b)| crate::picture::Picture::read(b.clone()).ok())
                .map(|p| p.width);
            out.push(Inline::Image(Image {
                src,
                alt: get("descr").replace('\n', " ").trim().to_string(),
                title: String::new(),
                width: match (shown, natural) {
                    (Some(s), Some(n)) if s >= 1.0 && s < 0.75 * n.min(600.0) => Some(s),
                    _ => None,
                },
            }));
        }
    }

    /// The picture at `path` in the file, taken out once.
    fn media_of(&mut self, path: String) -> Option<String> {
        if let Some(n) = self.names.get(&path) {
            return n.clone();
        }
        let name = self.z.bytes(&path).and_then(|b| {
            let name = media_name(&path, &b, &self.media)?;
            self.media.push((name.clone(), b));
            Some(format!("{MEDIA}{name}"))
        });
        self.names.insert(path, name.clone());
        name
    }
}

/// The text of a line of code.
fn raw(e: &El, out: &mut String) {
    for c in e.els() {
        match c.name.as_str() {
            "t" => out.push_str(&c.text()),
            "tab" => out.push('\t'),
            "br" | "cr" => out.push('\n'),
            "noBreakHyphen" => out.push('-'),
            "pPr" | "rPr" | "del" | "moveFrom" | "instrText" => {}
            _ => raw(c, out),
        }
    }
}

fn mono(pr: &El) -> bool {
    let Some(f) = pr
        .child("rFonts")
        .and_then(|f| f.attr("ascii").or(f.attr("hAnsi")))
    else {
        return false;
    };
    let f = f.to_ascii_lowercase();
    // not "Monotype Corsiva"
    f.ends_with(" mono")
        || f.contains(" mono ")
        || f.ends_with(" code")
        || [
            "consolas",
            "courier",
            "courier new",
            "menlo",
            "monaco",
            "lucida console",
            "source code pro",
            "monospace",
        ]
        .contains(&f.as_str())
}

fn push_link(out: &mut Vec<Inline>, url: Option<String>, title: &str, text: Vec<Inline>) {
    match url {
        Some(url) if !url.is_empty() && !text.is_empty() => out.push(Inline::Link {
            url,
            title: title.to_string(),
            text,
        }),
        _ => out.extend(text),
    }
}

/// The address of a field's `HYPERLINK "https://..." \l "place"`.
fn link_of(code: &str) -> Option<String> {
    let mut words = Vec::new();
    let mut rest = code.trim().strip_prefix("HYPERLINK")?.trim_start();
    while !rest.is_empty() {
        let (word, after) = match rest.strip_prefix('"') {
            Some(q) => q.split_once('"').unwrap_or((q, "")),
            None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
        };
        words.push(word);
        rest = after.trim_start();
    }
    let mut url = String::new();
    let mut place = String::new();
    let mut words = words.into_iter();
    while let Some(w) = words.next() {
        match w {
            "\\l" => place = format!("#{}", words.next().unwrap_or("")),
            // a tip and a frame
            "\\o" | "\\t" => {
                words.next();
            }
            w if w.starts_with('\\') => {}
            w if url.is_empty() => url = w.to_string(),
            _ => {}
        }
    }
    url.push_str(&place);
    (!url.is_empty()).then_some(url)
}

/// The characters of the symbol fonts that have a character of their own.
fn symbol(e: &El) -> Option<char> {
    let code = u32::from_str_radix(e.attr("char")?, 16).ok()?;
    let font = e.attr("font").unwrap_or("").to_ascii_lowercase();
    if !(0xf000..=0xf0ff).contains(&code) && !font.starts_with("wingdings") && font != "symbol" {
        return char::from_u32(code);
    }
    let low = code & 0xff;
    if font == "symbol" {
        // Greek letters lie where the Latin ones do
        const GREEK: &str = "αβχδεφγηιϕκλμνοπθρστυϖωξψζ";
        return match low {
            0x61..=0x7a => GREEK.chars().nth((low - 0x61) as usize),
            0x41..=0x5a => GREEK
                .chars()
                .nth((low - 0x41) as usize)
                .and_then(|c| c.to_uppercase().next()),
            0xa3 => Some('≤'),
            0xb3 => Some('≥'),
            0xb9 => Some('≠'),
            0xb1 => Some('±'),
            0xb4 => Some('×'),
            0xb7 => Some('•'),
            0xae => Some('→'),
            0xac => Some('←'),
            0xde => Some('⇒'),
            0xa5 => Some('∞'),
            0xb0 => Some('°'),
            0xbb => Some('≈'),
            _ => None,
        };
    }
    match low {
        0xfc => Some('✓'),
        0xfb => Some('✗'),
        0xfe | 0x52 => Some('☑'),
        0xfd | 0x54 => Some('☒'),
        0xa8 | 0x6f => Some('☐'),
        0xe0 | 0xe8 => Some('→'),
        0xdf | 0xe7 => Some('←'),
        0x4a => Some('☺'),
        0x6c | 0x9f => Some('•'),
        _ => None,
    }
}
