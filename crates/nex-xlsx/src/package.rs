//! The parts of a workbook's file.

use crate::style::Styles;
use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Cursor, Read, Write};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

/// The largest part that is read, unpacked.
const MAX_PART: u64 = 1 << 30;

const RELATIONS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const STRICT_RELATIONS: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SheetInfo {
    pub name: String,
    pub hidden: bool,
    /// Where it is in the file; none for a chart sheet, which has no cells.
    pub(crate) part: Option<String>,
}

/// The sheets of a workbook.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct About {
    pub sheets: Vec<SheetInfo>,
    /// The sheet Excel shows first.
    pub active: usize,
    /// Whether the days are counted from 1904.
    pub date1904: bool,
}

impl About {
    /// Whether the sheet `i` is there and has cells.
    pub fn has_cells(&self, i: usize) -> bool {
        self.sheets.get(i).is_some_and(|s| s.part.is_some())
    }

    /// The sheets that have cells and can be seen: their numbers.
    pub fn visible(&self) -> Vec<usize> {
        (0..self.sheets.len())
            .filter(|i| self.has_cells(*i))
            .filter(|i| !self.sheets[*i].hidden || *i == self.active)
            .collect()
    }

    pub fn position(&self, name: &str) -> Option<usize> {
        let found = self.sheets.iter().position(|s| s.name == name)?;
        self.has_cells(found).then_some(found)
    }
}

/// An opened workbook.
pub struct Book {
    pub(crate) bytes: Vec<u8>,
    about: About,
    pub(crate) date1904: bool,
    pub(crate) workbook: String,
    pub(crate) relations: HashMap<String, Relation>,
    pub(crate) styles: Styles,
    pub(crate) texts: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct Relation {
    pub kind: String,
    pub part: String,
}

/// Whether these bytes are an Excel file that needs a password (or an
/// `.xls` file under another name).
pub fn is_protected(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1])
}

pub(crate) fn xml(text: &str) -> Result<Document<'_>, String> {
    Document::parse(text).map_err(|e| format!("the workbook is damaged ({e})"))
}

pub(crate) fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.tag_name().name() == name)
}

pub(crate) fn children<'a, 'i: 'a>(
    n: Node<'a, 'i>,
    name: &'a str,
) -> impl Iterator<Item = Node<'a, 'i>> + 'a {
    n.children().filter(move |c| c.tag_name().name() == name)
}

/// `target` seen from the part `from`.
fn resolve(from: &str, target: &str) -> String {
    if let Some(t) = target.strip_prefix('/') {
        return t.to_string();
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for p in target.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// The part that has the relations of `part`.
pub(crate) fn relations_part(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

pub(crate) fn archive(bytes: &[u8]) -> Result<Archive<'_>, String> {
    ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("this is not an Excel workbook ({e})"))
}

pub(crate) fn part(zip: &mut Archive<'_>, name: &str) -> Result<Option<String>, String> {
    let Some(index) = zip.index_for_name(name) else {
        return Ok(None);
    };
    let damaged = |e: String| format!("the workbook is damaged ({name}: {e})");
    let file = zip.by_index(index).map_err(|e| damaged(e.to_string()))?;
    let mut out = Vec::new();
    file.take(MAX_PART + 1)
        .read_to_end(&mut out)
        .map_err(|e| damaged(e.to_string()))?;
    if out.len() as u64 > MAX_PART {
        return Err(damaged("too large".into()));
    }
    // the parts Excel writes are UTF-8, with a byte order mark at times
    if out.starts_with(&[0xEF, 0xBB, 0xBF]) {
        out.drain(..3);
    }
    if out.starts_with(&[0xFF, 0xFE]) || out.starts_with(&[0xFE, 0xFF]) {
        let big = out[0] == 0xFE;
        let units: Vec<u16> = out[2..]
            .as_chunks()
            .0
            .iter()
            .map(|b| match big {
                true => u16::from_be_bytes(*b),
                false => u16::from_le_bytes(*b),
            })
            .collect();
        return Ok(Some(String::from_utf16_lossy(&units)));
    }
    String::from_utf8(out)
        .map(Some)
        .map_err(|e| damaged(e.to_string()))
}

pub(crate) fn relations(
    zip: &mut Archive<'_>,
    of: &str,
) -> Result<HashMap<String, Relation>, String> {
    let Some(text) = part(zip, &relations_part(of))? else {
        return Ok(HashMap::new());
    };
    let doc = xml(&text)?;
    let found = children(doc.root_element(), "Relationship")
        .filter(|r| r.attribute("TargetMode") != Some("External"))
        .filter_map(|r| {
            let kind = r.attribute("Type")?.rsplit('/').next()?.to_string();
            let part = resolve(of, r.attribute("Target")?);
            Some((r.attribute("Id")?.to_string(), Relation { kind, part }))
        })
        .collect();
    Ok(found)
}

/// The text of a shared or inline string: its runs, without the phonetic
/// hints of East Asian texts.
pub(crate) fn string_of(si: Node<'_, '_>) -> String {
    let mut out = String::new();
    for n in si.children() {
        match n.tag_name().name() {
            "t" => out.push_str(n.text().unwrap_or("")),
            "r" => children(n, "t").for_each(|t| out.push_str(t.text().unwrap_or(""))),
            _ => {}
        }
    }
    crate::value::unescape(&out)
}

impl Book {
    pub fn open(bytes: Vec<u8>) -> Result<Book, String> {
        if is_protected(&bytes) {
            return Err(
                "the workbook is protected with a password, or an old .xls file. Save it in Excel as an .xlsx file without a password first"
                    .into(),
            );
        }
        let mut zip = archive(&bytes)?;
        let root = relations(&mut zip, "")?;
        let workbook = root
            .values()
            .find(|r| r.kind == "officeDocument")
            .map(|r| r.part.clone())
            .ok_or("this is not an Excel workbook")?;
        let text = part(&mut zip, &workbook)?.ok_or("this is not an Excel workbook")?;
        let doc = xml(&text)?;
        let top = doc.root_element();
        if top.tag_name().name() != "workbook" {
            return Err("this is not an Excel workbook".into());
        }
        let relations = relations(&mut zip, &workbook)?;
        let on = |v: Option<&str>| matches!(v, Some("1" | "true"));
        let date1904 = on(child(top, "workbookPr").and_then(|p| p.attribute("date1904")));
        let sheets: Vec<SheetInfo> = child(top, "sheets")
            .into_iter()
            .flat_map(|s| s.children().filter(|c| c.tag_name().name() == "sheet"))
            .map(|s| {
                let id = s
                    .attribute((RELATIONS, "id"))
                    .or_else(|| s.attribute((STRICT_RELATIONS, "id")));
                let relation = id.and_then(|id| relations.get(id));
                SheetInfo {
                    name: s.attribute("name").unwrap_or_default().to_string(),
                    hidden: s.attribute("state").is_some_and(|s| s != "visible"),
                    part: relation
                        .filter(|r| r.kind == "worksheet")
                        .map(|r| r.part.clone()),
                }
            })
            .collect();
        let usable = |s: &SheetInfo| s.part.is_some();
        if !sheets.iter().any(usable) {
            return Err("the workbook has no sheet with cells".into());
        }
        let active = child(top, "bookViews")
            .and_then(|v| child(v, "workbookView"))
            .and_then(|v| v.attribute("activeTab"))
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|i| sheets.get(*i).is_some_and(|s| usable(s) && !s.hidden))
            .or_else(|| sheets.iter().position(|s| usable(s) && !s.hidden))
            .or_else(|| sheets.iter().position(usable))
            .unwrap_or(0);
        let find = |kind: &str| {
            let r = relations.values().find(|r| r.kind == kind);
            r.map(|r| r.part.clone())
        };
        let styles = match find("styles") {
            Some(p) => part(&mut zip, &p)?.map(|t| (p, t)),
            None => None,
        };
        let styles = Styles::read(styles)?;
        let mut texts = Vec::new();
        if let Some(t) = find("sharedStrings") {
            if let Some(t) = part(&mut zip, &t)? {
                let doc = xml(&t)?;
                texts = children(doc.root_element(), "si").map(string_of).collect();
            }
        }
        drop(zip);
        drop(doc);
        Ok(Book {
            bytes,
            about: About {
                sheets,
                active,
                date1904,
            },
            date1904,
            workbook,
            relations,
            styles,
            texts,
        })
    }

    /// What is known without reading a sheet.
    pub fn about(&self) -> &About {
        &self.about
    }

    pub fn sheets(&self) -> &[SheetInfo] {
        &self.about.sheets
    }

    /// The file as it was opened.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The file with `parts` in place of those it has, and without `gone`.
    pub(crate) fn with_parts(
        &self,
        parts: &HashMap<String, String>,
        gone: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        let failed = |e: String| format!("the workbook could not be written ({e})");
        let mut zip = archive(&self.bytes)?;
        let mut out = ZipWriter::new(Cursor::new(Vec::with_capacity(self.bytes.len())));
        // Excel wants no ZIP64 fields in files that do not need them
        let options = SimpleFileOptions::default();
        for i in 0..zip.len() {
            let file = zip.by_index_raw(i).map_err(|e| failed(e.to_string()))?;
            let name = file.name().map_err(|e| failed(e.to_string()))?.to_string();
            if gone == Some(name.as_str()) {
                continue;
            }
            match parts.get(&name) {
                Some(text) => {
                    drop(file);
                    out.start_file(name, options)
                        .map_err(|e| failed(e.to_string()))?;
                    out.write_all(text.as_bytes())
                        .map_err(|e| failed(e.to_string()))?;
                }
                None => out.raw_copy_file(file).map_err(|e| failed(e.to_string()))?,
            }
        }
        let out = out.finish().map_err(|e| failed(e.to_string()))?;
        Ok(out.into_inner())
    }
}
