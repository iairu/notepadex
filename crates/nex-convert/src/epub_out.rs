//! Writes EPUB 3 books, with the table of contents of EPUB 2 for older
//! readers. A chapter starts at each heading of the first level that has
//! more than one.

use crate::html_out::{language, place_name, title_block, Writer};
use crate::package::Builder;
use crate::picture::{Kind, Picture, Pictures};
use crate::{attr_esc, esc, plain, Assets, Block, Document, Inline, Output};
use sha1::{Digest, Sha1};
use std::collections::HashMap;

/// The kinds of pictures every e-book reader must show.
const BOOK: &[Kind] = &[Kind::Png, Kind::Jpeg, Kind::Gif, Kind::Svg];

const CSS: &str = "body { line-height: 1.5; }
h1, h2, h3, h4, h5, h6 { line-height: 1.25; page-break-after: avoid; break-after: avoid; }
img { max-width: 100%; height: auto; }
pre { white-space: pre-wrap; overflow-wrap: anywhere; background: #f3f5f7; color: #1f2328; padding: 0.8em; font-size: 0.85em; }
code, kbd { font-family: monospace; }
blockquote { margin: 1em 0; padding-left: 1em; border-left: 0.2em solid #c4ccd4; }
.markdown-alert-title { font-weight: bold; }
table { border-collapse: collapse; margin: 1em 0; }
th, td { border: 1px solid #c4ccd4; padding: 0.3em 0.6em; vertical-align: top; }
dt { font-weight: bold; }
li.task { list-style: none; }
ul.tasks { padding-left: 0.5em; }
.math, .diagram { text-align: center; margin: 1em 0; }
.footnotes { font-size: 0.9em; }
.footnotes aside { margin: 0.6em 0; }
.author, .date { color: #59636e; }
.cover { text-align: center; margin: 0; }
";

struct Entry {
    level: u8,
    text: String,
    href: String,
}

fn file(i: usize) -> String {
    format!("chapter{}.xhtml", i + 1)
}

/// The document's blocks, chapter by chapter.
fn chapters(doc: &Document) -> Vec<Vec<Block>> {
    let count = |l: u8| {
        doc.blocks
            .iter()
            .filter(|b| matches!(b, Block::Heading { level, .. } if *level == l))
            .count()
    };
    let split = (1..=3).find(|l| count(*l) > 1).unwrap_or(0);
    let mut parts: Vec<Vec<Block>> = vec![Vec::new()];
    for b in &doc.blocks {
        let starts = matches!(b, Block::Heading { level, .. } if *level <= split);
        let part = parts.last_mut().unwrap();
        // a heading right after a higher one stays on its page
        if starts && !part.iter().all(|b| matches!(b, Block::Heading { .. })) {
            parts.push(vec![b.clone()]);
        } else {
            part.push(b.clone());
        }
    }
    parts
}

/// Is given a heading's level, name and text, and whether it is in nothing.
type OnHeading<'a> = dyn FnMut(u8, &str, &[Inline], bool) + 'a;

fn headings(blocks: &[Block], top: bool, f: &mut OnHeading) {
    for b in blocks {
        match b {
            Block::Heading { level, id, text } => f(*level, id, text, top),
            Block::Quote { blocks, .. } => headings(blocks, false, f),
            Block::Center(blocks) => headings(blocks, top, f),
            Block::List { items, .. } => items.iter().for_each(|i| headings(&i.blocks, false, f)),
            _ => {}
        }
    }
}

pub fn write(doc: &Document, assets: &Assets) -> Result<Output, String> {
    let title = doc.title(assets.fallback_title);
    let lang = attr_esc(language(doc));

    let mut media: Vec<(String, Vec<u8>, &str)> = Vec::new();
    let mut warnings = Vec::new();
    let mut cover = None;
    if let Some(src) = &doc.meta.cover {
        let mut p = Pictures::new(assets);
        if let Some(p) = p.get(src, BOOK) {
            let name = format!("images/cover.{}", p.kind.extension());
            media.push((name.clone(), p.bytes, p.kind.mime()));
            cover = Some(name);
        }
        warnings.append(&mut p.warnings);
    }

    let parts = chapters(doc);
    let mut files = HashMap::new();
    let mut toc: Vec<Entry> = Vec::new();
    for (i, blocks) in parts.iter().enumerate() {
        headings(blocks, true, &mut |level, id, text, top| {
            files.entry(id.to_string()).or_insert(file(i));
            if top && level <= 3 {
                toc.push(Entry {
                    level,
                    text: plain(text),
                    href: format!("{}#{}", file(i), place_name(id)),
                });
            }
        });
        let mut part = Document {
            blocks: blocks.clone(),
            ..Default::default()
        };
        part.each_inlines(&mut |v| {
            for a in v.iter() {
                if let Inline::Anchor(a) = a {
                    files.entry(a.clone()).or_insert(file(i));
                }
            }
        });
    }
    if toc.is_empty() {
        toc.push(Entry {
            level: 1,
            text: title.clone(),
            href: file(0),
        });
    }

    let page = |title: &str, body: &str| {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" lang=\"{lang}\" xml:lang=\"{lang}\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>{}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/>\n</head>\n<body>\n{body}</body>\n</html>\n",
            esc(title)
        )
    };
    let mut pages: Vec<(String, String)> = Vec::new();
    {
        let mut n = 0;
        let mut place = |p: Picture| {
            n += 1;
            let name = format!("images/image{n}.{}", p.kind.extension());
            media.push((name.clone(), p.bytes, p.kind.mime()));
            name
        };
        let mut w = Writer::new(doc, assets, true, BOOK, &mut place);
        w.files = files;
        for (i, blocks) in parts.iter().enumerate() {
            w.file = file(i);
            let mut body = String::new();
            if i == 0 && doc.shows_title() {
                body.push_str(&title_block(doc));
            }
            body.push_str(&w.blocks(blocks));
            body.push_str(&w.notes());
            if body.is_empty() {
                body.push_str("<p></p>\n");
            }
            let name = blocks.iter().find_map(|b| match b {
                Block::Heading { text, .. } => Some(plain(text)),
                _ => None,
            });
            pages.push((file(i), page(name.as_deref().unwrap_or(&title), &body)));
        }
        warnings.append(&mut w.pictures.warnings);
    }

    // ----- the package
    let m = &doc.meta;
    let id = {
        let mut h = Sha1::new();
        h.update(title.as_bytes());
        for a in &m.authors {
            h.update(a.as_bytes());
        }
        h.update(assets.now.as_bytes());
        let hex: String = h
            .finalize()
            .iter()
            .take(16)
            .map(|b| format!("{b:02x}"))
            .collect();
        // a name-based UUID (version 5)
        format!(
            "urn:uuid:{}-{}-5{}-a{}-{}",
            &hex[..8],
            &hex[8..12],
            &hex[13..16],
            &hex[17..20],
            &hex[20..32]
        )
    };
    let mut metadata = format!(
        "<dc:identifier id=\"id\">{id}</dc:identifier>\n<dc:title>{}</dc:title>\n<dc:language>{lang}</dc:language>\n<meta property=\"dcterms:modified\">{}</meta>\n",
        esc(&title),
        esc(assets.now)
    );
    for a in &m.authors {
        metadata.push_str(&format!("<dc:creator>{}</dc:creator>\n", esc(a)));
    }
    if let Some(d) = m.date.as_deref().filter(|d| is_date(d)) {
        metadata.push_str(&format!("<dc:date>{}</dc:date>\n", esc(d)));
    }
    if let Some(d) = &m.description {
        metadata.push_str(&format!("<dc:description>{}</dc:description>\n", esc(d)));
    }
    let mut manifest = String::from("<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n<item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/>\n<item id=\"css\" href=\"style.css\" media-type=\"text/css\"/>\n");
    let mut spine = String::new();
    if let Some(c) = &cover {
        metadata.push_str("<meta name=\"cover\" content=\"cover-image\"/>\n");
        pages.insert(
            0,
            (
                "cover.xhtml".into(),
                page(
                    &title,
                    &format!("<section epub:type=\"cover\" class=\"cover\"><img src=\"{c}\" alt=\"Cover\"/></section>\n"),
                ),
            ),
        );
    }
    for (i, (name, text)) in pages.iter().enumerate() {
        let math = if text.contains("<math") {
            " properties=\"mathml\""
        } else {
            ""
        };
        manifest.push_str(&format!(
            "<item id=\"c{i}\" href=\"{name}\" media-type=\"application/xhtml+xml\"{math}/>\n"
        ));
        spine.push_str(&format!("<itemref idref=\"c{i}\"/>\n"));
    }
    for (i, (name, _, mime)) in media.iter().enumerate() {
        let (id, props) = if Some(name) == cover.as_ref() {
            ("cover-image".to_string(), " properties=\"cover-image\"")
        } else {
            (format!("i{i}"), "")
        };
        manifest.push_str(&format!(
            "<item id=\"{id}\" href=\"{name}\" media-type=\"{mime}\"{props}/>\n"
        ));
    }
    let opf = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"id\" xml:lang=\"{lang}\">\n<metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n{metadata}</metadata>\n<manifest>\n{manifest}</manifest>\n<spine toc=\"ncx\">\n{spine}</spine>\n</package>\n");
    let nav_page = page(
        &title,
        &format!(
            "<nav epub:type=\"toc\" id=\"toc\">\n<h1>{}</h1>\n{}</nav>\n",
            esc(&title),
            nav(&toc, &mut 0, 0)
        ),
    );
    let mut depth = 0;
    let points = ncx(&toc, &mut 0, 0, 1, &mut depth);
    let ncx_page = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\">\n<head>\n<meta name=\"dtb:uid\" content=\"{id}\"/>\n<meta name=\"dtb:depth\" content=\"{depth}\"/>\n<meta name=\"dtb:totalPageCount\" content=\"0\"/>\n<meta name=\"dtb:maxPageNumber\" content=\"0\"/>\n</head>\n<docTitle><text>{}</text></docTitle>\n<navMap>\n{points}</navMap>\n</ncx>\n", esc(&title));

    let mut z = Builder::new();
    // first and not compressed, so that the file's kind can be told
    z.store("mimetype", b"application/epub+zip")?;
    z.add("META-INF/container.xml", b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n<rootfiles>\n<rootfile full-path=\"EPUB/content.opf\" media-type=\"application/oebps-package+xml\"/>\n</rootfiles>\n</container>\n")?;
    z.add("EPUB/content.opf", opf.as_bytes())?;
    z.add("EPUB/nav.xhtml", nav_page.as_bytes())?;
    z.add("EPUB/toc.ncx", ncx_page.as_bytes())?;
    z.add("EPUB/style.css", CSS.as_bytes())?;
    for (name, text) in &pages {
        z.add(&format!("EPUB/{name}"), text.as_bytes())?;
    }
    for (name, bytes, _) in &media {
        z.store(&format!("EPUB/{name}"), bytes)?;
    }
    Ok(Output {
        bytes: z.finish()?,
        warnings,
    })
}

/// `2026`, `2026-12` or `2026-12-22`.
fn is_date(d: &str) -> bool {
    let parts: Vec<&str> = d.split('-').collect();
    parts.len() <= 3
        && parts.iter().enumerate().all(|(i, p)| {
            p.len() == if i == 0 { 4 } else { 2 } && p.bytes().all(|b| b.is_ascii_digit())
        })
}

fn label(e: &Entry) -> String {
    esc(if e.text.trim().is_empty() {
        "…"
    } else {
        &e.text
    })
}

/// The headings from `at` that are below `above`, as a list in a list.
fn nav(toc: &[Entry], at: &mut usize, above: u8) -> String {
    let mut s = String::from("<ol>\n");
    while let Some(e) = toc.get(*at).filter(|e| e.level > above) {
        *at += 1;
        s.push_str(&format!(
            "<li><a href=\"{}\">{}</a>",
            attr_esc(&e.href),
            label(e)
        ));
        if toc.get(*at).is_some_and(|n| n.level > e.level) {
            s.push('\n');
            s.push_str(&nav(toc, at, e.level));
        }
        s.push_str("</li>\n");
    }
    s.push_str("</ol>\n");
    s
}

fn ncx(toc: &[Entry], at: &mut usize, above: u8, level: usize, depth: &mut usize) -> String {
    *depth = (*depth).max(level);
    let mut s = String::new();
    while let Some(e) = toc.get(*at).filter(|e| e.level > above) {
        *at += 1;
        s.push_str(&format!(
            "<navPoint id=\"n{at}\" playOrder=\"{at}\"><navLabel><text>{}</text></navLabel><content src=\"{}\"/>",
            label(e),
            attr_esc(&e.href)
        ));
        if toc.get(*at).is_some_and(|n| n.level > e.level) {
            s.push('\n');
            s.push_str(&ncx(toc, at, e.level, level + 1, depth));
        }
        s.push_str("</navPoint>\n");
    }
    s
}
