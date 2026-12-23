//! Reads EPUB books (2 and 3): the chapters in reading order as one
//! document, with their pictures, footnotes and links between them.

use crate::dom::{from_xhtml, from_xml, El, Node};
use crate::html_out::has_scheme;
use crate::package::{media_name, resolve, Package};
use crate::{html, Import, MEDIA};
use std::collections::HashMap;

/// A picture at a path in the archive.
const PATH: &str = "nex-epub:";

pub fn read(bytes: &[u8]) -> Result<Import, String> {
    let mut z = Package::open(bytes)?;
    if z.bytes("META-INF/rights.xml").is_some() {
        return Err("the book is protected (DRM) and can't be read".into());
    }
    let container = z
        .text("META-INF/container.xml")
        .ok_or("not an EPUB book: META-INF/container.xml is missing")?;
    let opf = from_xml(&container)?
        .find("rootfile")
        .and_then(|r| r.attr("full-path"))
        .ok_or("the book names no content")?
        .to_string();
    let package = from_xml(&z.text(&opf).ok_or("the book's content list is missing")?)?;

    // the files by their id, and whether each is the table of contents
    let mut items: HashMap<String, (String, bool)> = HashMap::new();
    let mut cover = None;
    for i in package.child("manifest").iter().flat_map(|m| m.els()) {
        let (Some(id), Some(href)) = (i.attr("id"), i.attr("href")) else {
            continue;
        };
        let path = resolve(&opf, &decoded(href));
        let is = |p: &str| {
            i.attr("properties")
                .is_some_and(|x| x.split(' ').any(|x| x == p))
        };
        if is("cover-image") {
            cover = Some(path.clone());
        }
        items.insert(id.to_string(), (path, is("nav")));
    }
    let metadata = package.child("metadata");
    let all = |name: &str| -> Vec<String> {
        metadata
            .iter()
            .flat_map(|m| m.els())
            .filter(|e| e.name == name)
            .map(|e| words(&e.text()))
            .filter(|t| !t.is_empty())
            .collect()
    };
    if cover.is_none() {
        cover = metadata
            .iter()
            .flat_map(|m| m.els())
            .find(|e| e.name == "meta" && e.attr("name") == Some("cover"))
            .and_then(|e| items.get(e.attr("content")?))
            .map(|(p, _)| p.clone());
    }

    // one document of all the chapters: a place's name is its file and id
    let mut root = El::default();
    let mut sheets: Vec<String> = Vec::new();
    let mut css = String::new();
    for i in package.child("spine").iter().flat_map(|s| s.els()) {
        let Some((path, false)) = i.attr("idref").and_then(|r| items.get(r)) else {
            continue;
        };
        let Some(text) = z.text(path) else { continue };
        let mut page = from_xhtml(&text);
        page.walk(&mut |e| {
            if e.name == "link" && e.attr("rel").is_some_and(|r| r.contains("stylesheet")) {
                sheets.extend(e.attr("href").map(|h| resolve(path, &decoded(h))));
            } else if e.name == "style" {
                css.push_str(&e.text());
            }
        });
        place(&mut page, path);
        let body = page.find("body").cloned().unwrap_or(page);
        root.children.push(Node::El(El {
            name: "div".into(),
            attrs: vec![("id".into(), format!("{path}#"))],
            children: body.children,
        }));
    }
    if root.children.is_empty() {
        return Err("the book has no chapters that can be read".into());
    }
    sheets.sort();
    sheets.dedup();
    for s in sheets {
        css.push_str(&z.text(&s).unwrap_or_default());
    }
    root.children.push(Node::El(El {
        name: "style".into(),
        attrs: Vec::new(),
        children: vec![Node::Text(css)],
    }));

    let mut doc = html::read(&root);
    let mut media: Vec<(String, Vec<u8>)> = Vec::new();
    let mut names: HashMap<String, Option<String>> = HashMap::new();
    let mut take = |path: &str| {
        names
            .entry(path.to_string())
            .or_insert_with(|| {
                let bytes = z.bytes(path)?;
                let name = media_name(path, &bytes, &media)?;
                media.push((name.clone(), bytes));
                Some(format!("{MEDIA}{name}"))
            })
            .clone()
    };
    doc.each_image(&mut |i| {
        if let Some(path) = i.src.strip_prefix(PATH) {
            i.src = take(path).unwrap_or_else(|| path.to_string());
        }
    });
    let first = |name: &str| all(name).into_iter().next();
    doc.meta = crate::Meta {
        cover: cover.as_deref().and_then(take),
        title: first("title"),
        authors: all("creator"),
        language: first("language").filter(|l| l != "und"),
        date: first("date"),
        // often with HTML in it
        description: first("description").map(|d| words(&crate::dom::from_html(&d).text())),
    };
    Ok(Import {
        document: doc,
        media,
    })
}

fn words(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn decoded(href: &str) -> String {
    String::from_utf8_lossy(&html::percent_decode(href)).into_owned()
}

/// Names the places, links and pictures of a chapter by the whole book.
fn place(e: &mut El, path: &str) {
    for (name, value) in &mut e.attrs {
        match (name.as_str(), e.name.as_str()) {
            ("id", _) | ("name", "a") => *value = format!("{path}#{value}"),
            ("href", "a") if !has_scheme(value) => {
                let (file, id) = value.split_once('#').unwrap_or((value, ""));
                let file = if file.is_empty() {
                    path.to_string()
                } else {
                    resolve(path, &decoded(file))
                };
                *value = format!("#{file}#{id}");
            }
            ("src" | "href" | "xlink:href", "img" | "image") if !has_scheme(value) => {
                *value = format!("{PATH}{}", resolve(path, &decoded(value)));
            }
            _ => {}
        }
    }
    for c in &mut e.children {
        if let Node::El(c) = c {
            place(c, path);
        }
    }
}
