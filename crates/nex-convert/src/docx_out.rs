//! Writes Word documents (.docx, Office Open XML) with Word's own headings,
//! lists, tables, footnotes, check boxes and equations.

use crate::html_out::has_scheme;
use crate::package::Builder;
use crate::picture::{Kind, Picture, Pictures};
use crate::{attr_esc, esc, math, plain, rtl};
use crate::{Align, Assets, Block, Document, Inline, Item, Output, Style, Table};
use std::collections::HashMap;

/// The kinds of pictures every version of Word shows.
const WORD: &[Kind] = &[Kind::Png, Kind::Jpeg, Kind::Gif, Kind::Bmp];

/// The width of the text on the page (A4 with margins of an inch), in
/// twentieths of a point.
const TEXT_WIDTH: u32 = 9026;
/// An indent of a list level.
const STEP: u32 = 400;

const NS: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\" xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\" xmlns:w14=\"http://schemas.microsoft.com/office/word/2010/wordml\" mc:Ignorable=\"w14\"";
const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

pub fn write(doc: &Document, assets: &Assets) -> Result<Output, String> {
    let mut w = Writer {
        doc,
        pictures: Pictures::new(assets),
        rels: [Vec::new(), Vec::new()],
        in_note: false,
        media: Vec::new(),
        placed: HashMap::new(),
        numbers: Vec::new(),
        places: HashMap::new(),
        marks: 0,
        drawings: 0,
        notes: String::new(),
        note_count: 0,
    };
    w.name_places();
    let mut body = String::new();
    if doc.shows_title() {
        let m = &doc.meta;
        body.push_str(&styled("Title", m.title.as_deref().unwrap_or("")));
        if !m.authors.is_empty() {
            body.push_str(&styled("Author", &m.authors.join(", ")));
        }
        if let Some(d) = &m.date {
            body.push_str(&styled("Date", d));
        }
    }
    body.push_str(&w.blocks(&doc.blocks, &Place::default()));
    let document = format!(
        "{XML}<w:document {NS}><w:body>{body}<w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"708\" w:footer=\"708\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>"
    );
    let footnotes = format!(
        "{XML}<w:footnotes {NS}><w:footnote w:type=\"separator\" w:id=\"-1\"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type=\"continuationSeparator\" w:id=\"0\"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>{}</w:footnotes>",
        w.notes
    );

    let mut z = Builder::new();
    let mut types = String::from("<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>");
    for k in WORD {
        types.push_str(&format!(
            "<Default Extension=\"{}\" ContentType=\"{}\"/>",
            k.extension(),
            k.mime()
        ));
    }
    let wml = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    for (part, kind) in [
        ("/word/document.xml", format!("{wml}.document.main+xml")),
        ("/word/styles.xml", format!("{wml}.styles+xml")),
        ("/word/numbering.xml", format!("{wml}.numbering+xml")),
        ("/word/settings.xml", format!("{wml}.settings+xml")),
        ("/word/footnotes.xml", format!("{wml}.footnotes+xml")),
        (
            "/docProps/core.xml",
            "application/vnd.openxmlformats-package.core-properties+xml".into(),
        ),
        (
            "/docProps/app.xml",
            "application/vnd.openxmlformats-officedocument.extended-properties+xml".into(),
        ),
    ] {
        types.push_str(&format!(
            "<Override PartName=\"{part}\" ContentType=\"{kind}\"/>"
        ));
    }
    z.add(
        "[Content_Types].xml",
        format!("{XML}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">{types}</Types>").as_bytes(),
    )?;
    z.add(
        "_rels/.rels",
        rels(&[
            Rel::part("rId1", &format!("{REL}/officeDocument"), "word/document.xml"),
            Rel::part(
                "rId2",
                "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties",
                "docProps/core.xml",
            ),
            Rel::part(
                "rId3",
                &format!("{REL}/extended-properties"),
                "docProps/app.xml",
            ),
        ])
        .as_bytes(),
    )?;
    let mut main = vec![
        Rel::part("rIdStyles", &format!("{REL}/styles"), "styles.xml"),
        Rel::part("rIdNumbering", &format!("{REL}/numbering"), "numbering.xml"),
        Rel::part("rIdSettings", &format!("{REL}/settings"), "settings.xml"),
        Rel::part("rIdFootnotes", &format!("{REL}/footnotes"), "footnotes.xml"),
    ];
    let [doc_rels, note_rels] = std::mem::take(&mut w.rels);
    main.extend(doc_rels);
    z.add("word/_rels/document.xml.rels", rels(&main).as_bytes())?;
    if !note_rels.is_empty() {
        z.add("word/_rels/footnotes.xml.rels", rels(&note_rels).as_bytes())?;
    }
    z.add("word/document.xml", document.as_bytes())?;
    z.add("word/footnotes.xml", footnotes.as_bytes())?;
    let language = crate::html_out::language(doc);
    z.add("word/styles.xml", styles(language).as_bytes())?;
    z.add("word/numbering.xml", numbering(&w.numbers).as_bytes())?;
    z.add(
        "word/settings.xml",
        format!("{XML}<w:settings {NS}><w:zoom w:percent=\"100\"/><w:defaultTabStop w:val=\"720\"/><w:characterSpacingControl w:val=\"doNotCompress\"/><w:footnotePr><w:footnote w:id=\"-1\"/><w:footnote w:id=\"0\"/></w:footnotePr><w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat><m:mathPr><m:mathFont m:val=\"Cambria Math\"/></m:mathPr></w:settings>").as_bytes(),
    )?;
    let m = &doc.meta;
    z.add(
        "docProps/core.xml",
        format!(
            "{XML}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><dc:title>{}</dc:title><dc:creator>{}</dc:creator><dc:description>{}</dc:description><dc:language>{}</dc:language><dcterms:created xsi:type=\"dcterms:W3CDTF\">{now}</dcterms:created><dcterms:modified xsi:type=\"dcterms:W3CDTF\">{now}</dcterms:modified></cp:coreProperties>",
            esc(&doc.title(assets.fallback_title)),
            esc(&m.authors.join("; ")),
            esc(m.description.as_deref().unwrap_or("")),
            esc(language),
            now = esc(assets.now),
        )
        .as_bytes(),
    )?;
    z.add(
        "docProps/app.xml",
        format!("{XML}<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\"><Application>NotepadEX</Application></Properties>").as_bytes(),
    )?;
    for (name, bytes) in &w.media {
        z.store(&format!("word/media/{name}"), bytes)?;
    }
    Ok(Output {
        bytes: z.finish()?,
        warnings: w.pictures.warnings,
    })
}

struct Rel {
    id: String,
    kind: String,
    target: String,
    external: bool,
}

impl Rel {
    fn part(id: &str, kind: &str, target: &str) -> Rel {
        Rel {
            id: id.into(),
            kind: kind.into(),
            target: target.into(),
            external: false,
        }
    }
}

fn rels(list: &[Rel]) -> String {
    let mut s = format!("{XML}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
    for r in list {
        let mode = if r.external {
            " TargetMode=\"External\""
        } else {
            ""
        };
        s.push_str(&format!(
            "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"{mode}/>",
            r.id,
            r.kind,
            attr_esc(&r.target),
        ));
    }
    s.push_str("</Relationships>");
    s
}

/// Where a block is: how far it is set in, and in what.
#[derive(Clone, Default)]
struct Place {
    indent: u32,
    /// The level of the list around, from 1.
    list: u32,
    quote: bool,
    center: bool,
    right: bool,
    /// The width of the table cell around.
    cell: Option<u32>,
}

impl Place {
    fn width(&self) -> u32 {
        self.cell
            .unwrap_or(TEXT_WIDTH)
            .saturating_sub(self.indent)
            .max(400)
    }

    /// The style of a plain paragraph here.
    fn text_style(&self) -> &'static str {
        if self.quote {
            "Quote"
        } else if self.list > 0 {
            "ListContinue"
        } else if self.cell.is_some() {
            "TableText"
        } else {
            "BodyText"
        }
    }
}

/// How a run of text looks.
#[derive(Clone, Copy, Default)]
struct Look {
    bold: bool,
    italic: bool,
    strike: bool,
    under: bool,
    mark: bool,
    code: bool,
    link: bool,
    kbd: bool,
    vert: Option<&'static str>,
}

struct Writer<'a> {
    doc: &'a Document,
    pictures: Pictures<'a>,
    /// The relationships of the document and of its footnotes.
    rels: [Vec<Rel>; 2],
    in_note: bool,
    media: Vec<(String, Vec<u8>)>,
    placed: HashMap<String, Option<(String, f32, f32)>>,
    /// The numbered lists: their level and first number.
    numbers: Vec<(u32, u64)>,
    /// The bookmarks of the places links lead to.
    places: HashMap<String, String>,
    marks: usize,
    drawings: usize,
    notes: String,
    note_count: usize,
}

/// The first `w:num` of the numbered lists; 1 is bullets, 2 tasks.
const FIRST_NUMBER: usize = 3;

const SEPARATOR: &str = "<w:p><w:pPr><w:pStyle w:val=\"Separator\"/></w:pPr></w:p>";

fn styled(style: &str, text: &str) -> String {
    format!(
        "<w:p><w:pPr><w:pStyle w:val=\"{style}\"/>{}</w:pPr>{}</w:p>",
        if rtl(text) { "<w:bidi/>" } else { "" },
        run(text, Look::default())
    )
}

/// The properties of a paragraph, in the order the format asks for.
fn props(style: &str, at: &Place, number: Option<(usize, u32, bool)>, bidi: bool) -> String {
    let mut s = format!("<w:pPr><w:pStyle w:val=\"{style}\"/>");
    if let Some((id, level, _)) = number {
        s.push_str(&format!(
            "<w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{id}\"/></w:numPr>"
        ));
    }
    if bidi {
        s.push_str("<w:bidi/>");
    }
    // the numbering sets its own indent, unless there is more around it
    let own = number.map_or(0, |(_, l, _)| STEP * (l + 1));
    if at.indent > 0 && at.indent != own {
        let hanging = if number.is_some() {
            format!(" w:hanging=\"{STEP}\"")
        } else {
            String::new()
        };
        s.push_str(&format!("<w:ind w:left=\"{}\"{hanging}/>", at.indent));
    }
    if let Some((_, _, false)) = number {
        s.push_str("<w:contextualSpacing w:val=\"0\"/>");
    }
    if at.center {
        s.push_str("<w:jc w:val=\"center\"/>");
    } else if at.right {
        s.push_str("<w:jc w:val=\"right\"/>");
    }
    s.push_str("</w:pPr>");
    s
}

fn alert_title(alert: &str) -> String {
    let mut c = alert.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

impl Writer<'_> {
    fn name_places(&mut self) {
        let mut names = Vec::new();
        fn go(blocks: &[Block], out: &mut Vec<String>) {
            for b in blocks {
                match b {
                    Block::Heading { id, .. } => out.push(id.clone()),
                    Block::Quote { blocks, .. } | Block::Center(blocks) => go(blocks, out),
                    Block::List { items, .. } => items.iter().for_each(|i| go(&i.blocks, out)),
                    _ => {}
                }
            }
        }
        go(&self.doc.blocks, &mut names);
        self.doc.clone().each_inlines(&mut |v| {
            names.extend(v.iter().filter_map(|i| match i {
                Inline::Anchor(a) => Some(a.clone()),
                _ => None,
            }))
        });
        for (n, id) in names.into_iter().enumerate() {
            // Word's bookmarks: letters, digits and _, 40 at most
            let clean: String = id
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .take(28)
                .collect();
            self.places
                .entry(id)
                .or_insert_with(|| format!("_{clean}_{n}"));
        }
    }

    fn rel(&mut self, kind: &str, target: &str, external: bool) -> String {
        let list = &mut self.rels[self.in_note as usize];
        let kind = format!("{REL}/{kind}");
        if let Some(r) = list.iter().find(|r| r.target == target && r.kind == kind) {
            return r.id.clone();
        }
        let id = format!("rId{}", list.len() + 10);
        list.push(Rel {
            id: id.clone(),
            kind,
            target: target.into(),
            external,
        });
        id
    }

    fn blocks(&mut self, blocks: &[Block], at: &Place) -> String {
        let mut s = String::new();
        for (i, b) in blocks.iter().enumerate() {
            let runs_on = i > 0
                && matches!(
                    (&blocks[i - 1], b),
                    (Block::Code { .. }, Block::Code { .. })
                        | (Block::Quote { .. }, Block::Quote { .. })
                );
            if runs_on {
                // or the two would be one
                s.push_str(SEPARATOR);
            }
            s.push_str(&self.block(b, at));
        }
        s
    }

    fn para(&mut self, style: &str, v: &[Inline], at: &Place) -> String {
        let p = props(style, at, None, rtl(&plain(v)));
        format!("<w:p>{p}{}</w:p>", self.inlines(v, Look::default(), at))
    }

    fn block(&mut self, b: &Block, at: &Place) -> String {
        match b {
            Block::Heading { level, id, text } => {
                let style = format!("Heading{}", (*level).clamp(1, 6));
                let p = props(&style, at, None, rtl(&plain(text)));
                let inner = self.inlines(text, Look::default(), at);
                format!("<w:p>{p}{}{inner}</w:p>", self.bookmark(id))
            }
            Block::Para(v) => self.para(at.text_style(), v, at),
            Block::Code { text, .. } => code(text, at),
            Block::Quote { alert, blocks } => {
                let inner = Place {
                    quote: true,
                    indent: at.indent + 360,
                    list: 0,
                    ..at.clone()
                };
                let mut s = String::new();
                if let Some(a) = alert {
                    let bold = Look {
                        bold: true,
                        ..Look::default()
                    };
                    let p = props("Quote", &inner, None, false);
                    s.push_str(&format!("<w:p>{p}{}</w:p>", run(&alert_title(a), bold)));
                }
                s.push_str(&self.blocks(blocks, &inner));
                s
            }
            Block::List {
                start,
                tight,
                items,
            } => self.list(*start, *tight, items, at),
            Block::Table(t) => self.table(t, at),
            Block::Math(tex) => match self.pictures.math(tex, true) {
                Some(m) => format!(
                    "<w:p>{}<m:oMathPara>{}</m:oMathPara></w:p>",
                    props(at.text_style(), at, None, false),
                    math::to_omml(&m)
                ),
                None => code(tex, at),
            },
            Block::Diagram(source) => {
                let key = format!("mermaid:{source}");
                if !self.placed.contains_key(&key) {
                    let p = self.pictures.diagram(source, WORD);
                    let p = p.map(|p| self.store(p));
                    self.placed.insert(key.clone(), p);
                }
                let Some(picture) = self.placed[&key].clone() else {
                    return code(source, at);
                };
                let at = Place {
                    center: true,
                    ..at.clone()
                };
                // the source is the picture's description: it can be read
                // back, and read aloud
                let image = crate::Image {
                    alt: source.clone(),
                    title: "Mermaid diagram".into(),
                    ..Default::default()
                };
                let d = self.drawing(&picture, &image, &at);
                format!("<w:p>{}{d}</w:p>", props(at.text_style(), &at, None, false))
            }
            Block::Rule => format!("<w:p>{}</w:p>", props("HorizontalRule", at, None, false)),
            Block::Defs(defs) => {
                let mut s = String::new();
                let inner = Place {
                    indent: at.indent + 720,
                    ..at.clone()
                };
                for (term, texts) in defs {
                    s.push_str(&self.para("DefinitionTerm", term, at));
                    for b in texts.iter().flatten() {
                        s.push_str(&match b {
                            Block::Para(v) => self.para("Definition", v, &inner),
                            b => self.block(b, &inner),
                        });
                    }
                }
                s
            }
            Block::Center(b) => {
                let at = Place {
                    center: true,
                    ..at.clone()
                };
                self.blocks(b, &at)
            }
        }
    }

    fn list(&mut self, start: Option<u64>, tight: bool, items: &[Item], at: &Place) -> String {
        let level = at.list.min(8);
        let number = match start {
            Some(n) => {
                self.numbers.push((level, n));
                FIRST_NUMBER + self.numbers.len() - 1
            }
            None => 1,
        };
        let inner = Place {
            indent: at.indent + STEP,
            list: at.list + 1,
            quote: false,
            ..at.clone()
        };
        let mut s = String::new();
        for i in items {
            let num = if i.task.is_some() { 2 } else { number };
            let (first, rest) = match i.blocks.split_first() {
                Some((Block::Para(v), rest)) => (v.as_slice(), rest),
                _ => (&[][..], i.blocks.as_slice()),
            };
            let bidi = rtl(&plain(first));
            let p = props("ListParagraph", &inner, Some((num, level, tight)), bidi);
            let task = i.task.map(check_box).unwrap_or_default();
            let text = self.inlines(first, Look::default(), &inner);
            s.push_str(&format!("<w:p>{p}{task}{text}</w:p>"));
            s.push_str(&self.blocks(rest, &inner));
        }
        s
    }

    fn table(&mut self, t: &Table, at: &Place) -> String {
        let cols = t.columns().max(1);
        let rows = || std::iter::once(&t.head).chain(&t.rows);
        // as wide as their text, so that a column of numbers stays narrow
        let weight: Vec<u32> = (0..cols)
            .map(|i| {
                let long = rows().filter_map(|r| r.get(i)).map(|c| {
                    c.iter()
                        .map(|b| match b {
                            Block::Para(v) => plain(v).chars().count(),
                            _ => 30,
                        })
                        .sum::<usize>()
                });
                long.max().unwrap_or(0).clamp(6, 60) as u32
            })
            .collect();
        let sum: u32 = weight.iter().sum();
        let full = at.width();
        let widths: Vec<u32> = weight.iter().map(|w| full * w / sum).collect();
        let jc = if at.center {
            "<w:jc w:val=\"center\"/>"
        } else {
            ""
        };
        let indent = if at.indent > 0 {
            format!("<w:tblInd w:w=\"{}\" w:type=\"dxa\"/>", at.indent)
        } else {
            String::new()
        };
        let mut s = format!("<w:tbl><w:tblPr><w:tblStyle w:val=\"MarkdownTable\"/><w:tblW w:w=\"{full}\" w:type=\"dxa\"/>{jc}{indent}<w:tblLook w:val=\"0420\" w:firstRow=\"1\" w:lastRow=\"0\" w:firstColumn=\"0\" w:lastColumn=\"0\" w:noHBand=\"0\" w:noVBand=\"1\"/></w:tblPr><w:tblGrid>");
        for w in &widths {
            s.push_str(&format!("<w:gridCol w:w=\"{w}\"/>"));
        }
        s.push_str("</w:tblGrid>");
        for (r, row) in rows().enumerate() {
            s.push_str("<w:tr>");
            if r == 0 {
                s.push_str("<w:trPr><w:cantSplit/><w:tblHeader/></w:trPr>");
            }
            let shade = if r == 0 {
                "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F0F2F4\"/>"
            } else {
                ""
            };
            for (i, width) in widths.iter().enumerate() {
                let align = t.align.get(i).copied().unwrap_or_default();
                let inner = Place {
                    cell: Some(width.saturating_sub(216).max(400)),
                    center: align == Align::Center,
                    right: align == Align::Right,
                    ..Place::default()
                };
                let mut text = row
                    .get(i)
                    .map(|c| self.blocks(c, &inner))
                    .unwrap_or_default();
                // a cell has a paragraph, even with nothing in it
                if text.is_empty() {
                    text = format!("<w:p>{}</w:p>", props("TableText", &inner, None, false));
                }
                s.push_str(&format!("<w:tc><w:tcPr><w:tcW w:w=\"{width}\" w:type=\"dxa\"/>{shade}</w:tcPr>{text}</w:tc>"));
            }
            s.push_str("</w:tr>");
        }
        s.push_str("</w:tbl>");
        s.push_str(SEPARATOR);
        s
    }

    fn bookmark(&mut self, id: &str) -> String {
        let Some(name) = self.places.get(id) else {
            return String::new();
        };
        self.marks += 1;
        format!(
            "<w:bookmarkStart w:id=\"{n}\" w:name=\"{name}\"/><w:bookmarkEnd w:id=\"{n}\"/>",
            n = self.marks
        )
    }

    fn inlines(&mut self, v: &[Inline], look: Look, at: &Place) -> String {
        let mut s = String::new();
        for i in v {
            match i {
                Inline::Text(t) => s.push_str(&run(t, look)),
                Inline::Style(style, v) => {
                    let mut l = look;
                    match style {
                        Style::Strong => l.bold = true,
                        Style::Emph => l.italic = true,
                        Style::Strike => l.strike = true,
                        Style::Under => l.under = true,
                        Style::Sup => l.vert = Some("superscript"),
                        Style::Sub => l.vert = Some("subscript"),
                        Style::Mark => l.mark = true,
                        Style::Kbd => l.kbd = true,
                        Style::Tag => {}
                    }
                    s.push_str(&self.inlines(v, l, at));
                }
                Inline::Code(t) => s.push_str(&run(t, Look { code: true, ..look })),
                Inline::Link { url, title, text } => {
                    let target = if let Some(place) = url.strip_prefix('#') {
                        let place = crate::html::percent_decode(place);
                        let place = String::from_utf8_lossy(&place).into_owned();
                        self.places.get(&place).map(|b| format!("w:anchor=\"{b}\""))
                    } else if has_scheme(url) || !url.contains(char::is_whitespace) {
                        let id = self.rel("hyperlink", &url.replace(' ', "%20"), true);
                        Some(format!("r:id=\"{id}\""))
                    } else {
                        None
                    };
                    let Some(target) = target else {
                        s.push_str(&self.inlines(text, look, at));
                        continue;
                    };
                    let tip = if title.is_empty() {
                        String::new()
                    } else {
                        format!(" w:tooltip=\"{}\"", attr_esc(title))
                    };
                    let text = self.inlines(text, Look { link: true, ..look }, at);
                    s.push_str(&format!(
                        "<w:hyperlink {target}{tip} w:history=\"1\">{text}</w:hyperlink>"
                    ));
                }
                Inline::Image(i) => {
                    if !self.placed.contains_key(&i.src) {
                        let p = self.pictures.get(&i.src, WORD).map(|p| self.store(p));
                        self.placed.insert(i.src.clone(), p);
                    }
                    match self.placed[&i.src].clone() {
                        Some(p) => s.push_str(&self.drawing(&p, i, at)),
                        None => {
                            let alt = if i.alt.is_empty() { "picture" } else { &i.alt };
                            let l = Look {
                                italic: true,
                                ..look
                            };
                            s.push_str(&run(&format!("[{alt}]"), l));
                        }
                    }
                }
                Inline::Math { tex, display } => match self.pictures.math(tex, *display) {
                    Some(m) => s.push_str(&math::to_omml(&m)),
                    None => s.push_str(&run(tex, Look { code: true, ..look })),
                },
                Inline::Break => s.push_str("<w:r><w:br/></w:r>"),
                Inline::Note(label) => s.push_str(&self.note(label, look)),
                Inline::Anchor(a) => s.push_str(&self.bookmark(a)),
            }
        }
        s
    }

    fn note(&mut self, label: &str, look: Look) -> String {
        let doc = self.doc;
        let Some((_, blocks)) = doc.notes.iter().find(|(n, _)| n == label) else {
            return String::new();
        };
        if self.in_note {
            // Word has no notes in notes
            let text: Vec<String> = blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Para(v) => Some(plain(v)),
                    _ => None,
                })
                .collect();
            return run(&format!(" ({})", text.join(" ")), look);
        }
        self.note_count += 1;
        let n = self.note_count;
        self.in_note = true;
        let text = self.blocks(blocks, &Place::default());
        self.in_note = false;
        let mut text = text.replace("w:val=\"BodyText\"", "w:val=\"FootnoteText\"");
        let mark = "<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space=\"preserve\"> </w:t></w:r>";
        match text.find("</w:pPr>") {
            Some(end) if text.starts_with("<w:p>") => text.insert_str(end + 8, mark),
            _ => text.insert_str(
                0,
                &format!("<w:p><w:pPr><w:pStyle w:val=\"FootnoteText\"/></w:pPr>{mark}</w:p>"),
            ),
        }
        self.notes
            .push_str(&format!("<w:footnote w:id=\"{n}\">{text}</w:footnote>"));
        format!("<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteReference w:id=\"{n}\"/></w:r>")
    }

    fn store(&mut self, p: Picture) -> (String, f32, f32) {
        let name = format!("image{}.{}", self.media.len() + 1, p.kind.extension());
        self.media.push((name.clone(), p.bytes));
        (name, p.width, p.height)
    }

    fn drawing(
        &mut self,
        (name, width, height): &(String, f32, f32),
        image: &crate::Image,
        at: &Place,
    ) -> String {
        // fit in the text: 15 twentieths of a point to the pixel
        let w = image.width.unwrap_or(*width).min(at.width() as f32 / 15.0);
        let h = height * w / width;
        let (w, h) = if h > 860.0 {
            (w * 860.0 / h, 860.0)
        } else {
            (w, h)
        };
        let emu = |px: f32| (px * 9525.0).max(1.0) as u64;
        let (cx, cy) = (emu(w), emu(h));
        let id = self.rel("image", &format!("media/{name}"), false);
        self.drawings += 1;
        let n = self.drawings;
        let title = if image.title.is_empty() {
            String::new()
        } else {
            format!(" title=\"{}\"", attr_esc(&image.title))
        };
        format!(
            "<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{cx}\" cy=\"{cy}\"/><wp:docPr id=\"{n}\" name=\"Picture {n}\" descr=\"{}\"{title}/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect=\"1\"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:nvPicPr><pic:cNvPr id=\"{n}\" name=\"{name}\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"{id}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>",
            attr_esc(&image.alt)
        )
    }
}

fn code(text: &str, at: &Place) -> String {
    let at = Place {
        center: false,
        right: false,
        ..at.clone()
    };
    format!(
        "<w:p>{}{}</w:p>",
        props("SourceCode", &at, None, false),
        run(text, Look::default())
    )
}

/// A check box that can be ticked in Word.
fn check_box(done: bool) -> String {
    let (val, c) = if done { (1, '☒') } else { (0, '☐') };
    let font = "<w:rFonts w:ascii=\"MS Gothic\" w:eastAsia=\"MS Gothic\" w:hAnsi=\"MS Gothic\" w:hint=\"eastAsia\"/>";
    format!("<w:sdt><w:sdtPr><w14:checkbox><w14:checked w14:val=\"{val}\"/><w14:checkedState w14:val=\"2612\" w14:font=\"MS Gothic\"/><w14:uncheckedState w14:val=\"2610\" w14:font=\"MS Gothic\"/></w14:checkbox></w:sdtPr><w:sdtContent><w:r><w:rPr>{font}</w:rPr><w:t>{c}</w:t></w:r></w:sdtContent></w:sdt><w:r><w:t xml:space=\"preserve\"> </w:t></w:r>")
}

/// Text as a run; its tabs and line ends as Word's.
fn run(text: &str, l: Look) -> String {
    let mut props = String::new();
    if l.code || l.kbd {
        props.push_str("<w:rStyle w:val=\"VerbatimChar\"/>");
    } else if l.link {
        props.push_str("<w:rStyle w:val=\"Hyperlink\"/>");
    }
    for (on, tag) in [
        (l.bold, "<w:b/><w:bCs/>"),
        (l.italic, "<w:i/><w:iCs/>"),
        (l.strike, "<w:strike/>"),
        (l.mark, "<w:highlight w:val=\"yellow\"/>"),
        (l.under, "<w:u w:val=\"single\"/>"),
        (
            l.kbd,
            "<w:bdr w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"A0A0A0\"/>",
        ),
    ] {
        if on {
            props.push_str(tag);
        }
    }
    if let Some(v) = l.vert {
        props.push_str(&format!("<w:vertAlign w:val=\"{v}\"/>"));
    }
    if rtl(text) {
        props.push_str("<w:rtl/>");
    }
    let mut s = String::from("<w:r>");
    if !props.is_empty() {
        s.push_str(&format!("<w:rPr>{props}</w:rPr>"));
    }
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            s.push_str("<w:br/>");
        }
        for (j, part) in line.split('\t').enumerate() {
            if j > 0 {
                s.push_str("<w:tab/>");
            }
            if !part.is_empty() {
                s.push_str(&format!("<w:t xml:space=\"preserve\">{}</w:t>", esc(part)));
            }
        }
    }
    s.push_str("</w:r>");
    s
}

fn numbering(numbers: &[(u32, u64)]) -> String {
    let mut s = format!("{XML}<w:numbering {NS}>");
    let level = |i: u32, fmt: &str, text: &str| {
        format!(
            "<w:lvl w:ilvl=\"{i}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{fmt}\"/><w:lvlText w:val=\"{text}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{}\" w:hanging=\"{STEP}\"/></w:pPr></w:lvl>",
            STEP * (i + 1)
        )
    };
    let kinds: [&dyn Fn(u32) -> String; 3] = [
        &|i| level(i, "bullet", ["•", "◦", "▪"][i as usize % 3]),
        &|i| level(i, "none", ""),
        &|i| {
            let fmt = ["decimal", "lowerLetter", "lowerRoman"][i as usize % 3];
            level(i, fmt, &format!("%{}.", i + 1))
        },
    ];
    for (id, kind) in kinds.iter().enumerate() {
        s.push_str(&format!(
            "<w:abstractNum w:abstractNumId=\"{id}\"><w:multiLevelType w:val=\"hybridMultilevel\"/>"
        ));
        for i in 0..9 {
            s.push_str(&kind(i));
        }
        s.push_str("</w:abstractNum>");
    }
    s.push_str("<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num><w:num w:numId=\"2\"><w:abstractNumId w:val=\"1\"/></w:num>");
    for (i, (level, start)) in numbers.iter().enumerate() {
        s.push_str(&format!("<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"2\"/><w:lvlOverride w:ilvl=\"{level}\"><w:startOverride w:val=\"{start}\"/></w:lvlOverride></w:num>", i + FIRST_NUMBER));
    }
    s.push_str("</w:numbering>");
    s
}

fn styles(language: &str) -> String {
    let mut s = format!(
        "{XML}<w:styles {NS}><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:eastAsia=\"Calibri\" w:cs=\"Calibri\"/><w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/><w:lang w:val=\"{}\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after=\"160\" w:line=\"264\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults>",
        attr_esc(language)
    );
    let mut para = |id: &str, name: &str, ppr: &str, rpr: &str| {
        let (default, based) = if id == "Normal" {
            (" w:default=\"1\"", "")
        } else {
            ("", "<w:basedOn w:val=\"Normal\"/>")
        };
        s.push_str(&format!("<w:style w:type=\"paragraph\"{default} w:styleId=\"{id}\"><w:name w:val=\"{name}\"/>{based}<w:qFormat/><w:pPr>{ppr}</w:pPr><w:rPr>{rpr}</w:rPr></w:style>"));
    };
    let mono = "<w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/>";
    let soft = "<w:color w:val=\"59636E\"/>";
    let size = |n: u32| format!("<w:sz w:val=\"{n}\"/><w:szCs w:val=\"{n}\"/>");
    para("Normal", "Normal", "", "");
    para("BodyText", "Body Text", "", "");
    para(
        "Title",
        "Title",
        "<w:spacing w:after=\"80\" w:line=\"240\" w:lineRule=\"auto\"/>",
        &format!("<w:b/><w:bCs/>{}", size(52)),
    );
    para("Author", "Author", "<w:spacing w:after=\"0\"/>", soft);
    para("Date", "Date", "<w:spacing w:after=\"360\"/>", soft);
    for (i, points) in [36, 30, 26, 24, 22, 22].into_iter().enumerate() {
        let n = i + 1;
        para(
            &format!("Heading{n}"),
            &format!("heading {n}"),
            &format!("<w:keepNext/><w:keepLines/><w:spacing w:before=\"{}\" w:after=\"100\"/><w:outlineLvl w:val=\"{i}\"/>", 400 - 40 * i),
            &format!("<w:b/><w:bCs/><w:color w:val=\"1F3864\"/>{}", size(points)),
        );
    }
    para(
        "ListParagraph",
        "List Paragraph",
        "<w:contextualSpacing/>",
        "",
    );
    para("ListContinue", "List Continue", "", "");
    para(
        "Quote",
        "Quote",
        "<w:pBdr><w:left w:val=\"single\" w:sz=\"18\" w:space=\"10\" w:color=\"C4CCD4\"/></w:pBdr>",
        soft,
    );
    para(
        "SourceCode",
        "Source Code",
        "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F3F5F7\"/><w:spacing w:line=\"252\" w:lineRule=\"auto\"/>",
        &format!("{mono}<w:noProof/>{}", size(19)),
    );
    para(
        "TableText",
        "Table Text",
        "<w:spacing w:before=\"40\" w:after=\"40\" w:line=\"252\" w:lineRule=\"auto\"/>",
        "",
    );
    para(
        "Separator",
        "Separator",
        "<w:spacing w:after=\"0\" w:line=\"160\" w:lineRule=\"exact\"/>",
        &size(8),
    );
    para(
        "HorizontalRule",
        "Horizontal Rule",
        "<w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"C4CCD4\"/></w:pBdr>",
        "",
    );
    para(
        "DefinitionTerm",
        "Definition Term",
        "<w:keepNext/><w:spacing w:after=\"0\"/>",
        "<w:b/><w:bCs/>",
    );
    para("Definition", "Definition", "<w:ind w:left=\"720\"/>", "");
    para(
        "FootnoteText",
        "footnote text",
        "<w:spacing w:after=\"40\" w:line=\"240\" w:lineRule=\"auto\"/>",
        &size(18),
    );
    for (id, name, rpr) in [
        (
            "VerbatimChar",
            "Verbatim Char",
            format!(
                "{mono}<w:noProof/>{}<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F3F5F7\"/>",
                size(20)
            ),
        ),
        (
            "Hyperlink",
            "Hyperlink",
            "<w:color w:val=\"0563C1\"/><w:u w:val=\"single\"/>".to_string(),
        ),
        (
            "FootnoteReference",
            "footnote reference",
            "<w:vertAlign w:val=\"superscript\"/>".to_string(),
        ),
    ] {
        s.push_str(&format!("<w:style w:type=\"character\" w:styleId=\"{id}\"><w:name w:val=\"{name}\"/><w:rPr>{rpr}</w:rPr></w:style>"));
    }
    s.push_str("<w:style w:type=\"table\" w:default=\"1\" w:styleId=\"TableNormal\"><w:name w:val=\"Normal Table\"/><w:tblPr><w:tblInd w:w=\"0\" w:type=\"dxa\"/><w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"108\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"108\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>");
    let border: String = ["top", "left", "bottom", "right", "insideH", "insideV"]
        .iter()
        .map(|b| format!("<w:{b} w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"C4CCD4\"/>"))
        .collect();
    s.push_str(&format!("<w:style w:type=\"table\" w:styleId=\"MarkdownTable\"><w:name w:val=\"Markdown Table\"/><w:basedOn w:val=\"TableNormal\"/><w:tblPr><w:tblBorders>{border}</w:tblBorders></w:tblPr><w:tblStylePr w:type=\"firstRow\"><w:rPr><w:b/><w:bCs/></w:rPr></w:tblStylePr></w:style></w:styles>"));
    s
}
