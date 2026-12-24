//! Changed cells, written into the file they come from.

use crate::package::{archive, child, children, part, relations, relations_part, xml, Book};
use crate::read::{cells, formula_of, rows, shared, Shared};
use crate::style::{prefix, set_attribute, Added};
use crate::value::{classify, escape, escape_plain, Value};
use crate::{cell_name, parse_range, At, Changes, Outcome, MAX_COLS, MAX_ROWS, MAX_TEXT};
use roxmltree::Node;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;

/// A table of the sheet: its part, its text and the cells with its names.
struct Table {
    part: String,
    text: String,
    header: (At, At),
}

/// Writes the cells of one sheet.
struct Cells<'a> {
    book: &'a Book,
    changes: &'a Changes,
    shared: Shared,
    /// Write shared formulas for each cell alone: one of them changed.
    apart: bool,
    styles: Added<'a>,
    /// Cells that name the columns of a table: always texts.
    names: HashSet<At>,
    prefix: String,
    out: String,
}

impl Cells<'_> {
    fn result(&mut self, r: &Outcome) -> (String, &'static str) {
        let p = &self.prefix;
        match (r.number, r.text.as_str()) {
            (Some(n), _) if n.is_finite() => (format!("<{p}v>{n}</{p}v>"), ""),
            (_, "TRUE") => (format!("<{p}v>1</{p}v>"), " t=\"b\""),
            (_, "FALSE") => (format!("<{p}v>0</{p}v>"), " t=\"b\""),
            (_, t) if t.starts_with('#') && !t.contains(' ') => {
                (format!("<{p}v>{}</{p}v>", escape_plain(t)), " t=\"e\"")
            }
            (_, t) => (format!("<{p}v>{}</{p}v>", escape(t)), " t=\"str\""),
        }
    }

    /// A cell with a new text, in the style it had.
    fn changed(&mut self, at: At, text: &str, style: usize, had: bool) -> Result<(), String> {
        let kind = self.book.styles.kind(style);
        let value = match self.names.contains(&at) {
            true => Value::Text(text.to_string()),
            false => classify(text, kind, self.changes.comma, self.book.date1904),
        };
        let name = cell_name(at);
        if text.encode_utf16().count() > MAX_TEXT && !matches!(value, Value::Formula(_)) {
            return Err(format!(
                "cell {name} has more than {MAX_TEXT} characters, which Excel can't hold"
            ));
        }
        let mut style = style;
        let mut kept = String::new();
        let kind_attr = match &value {
            Value::Empty => {
                if !had || style == 0 {
                    return Ok(());
                }
                ""
            }
            Value::Text(t) => {
                let p = &self.prefix;
                kept = format!(
                    "<{p}is><{p}t xml:space=\"preserve\">{}</{p}t></{p}is>",
                    escape(t)
                );
                " t=\"inlineStr\""
            }
            Value::Bool(b) => {
                kept = format!("<{0}v>{1}</{0}v>", self.prefix, u8::from(*b));
                " t=\"b\""
            }
            Value::Error(e) => {
                kept = format!("<{0}v>{1}</{0}v>", self.prefix, escape_plain(e));
                " t=\"e\""
            }
            Value::Number(v, format) => {
                if let Some(f) = format {
                    // a price stays a price when another number is typed
                    let plain = f.code == "General";
                    if f.kind != kind || !(plain || self.has_format(style)) {
                        style = self.styles.with(style, f.code);
                    }
                }
                kept = format!("<{0}v>{v}</{0}v>", self.prefix);
                ""
            }
            Value::Formula(f) => {
                kept = format!("<{0}f>{1}</{0}f>", self.prefix, escape_plain(f));
                match self.changes.results.get(&at) {
                    Some(r) => {
                        let (v, t) = self.result(r);
                        kept.push_str(&v);
                        t
                    }
                    None => "",
                }
            }
        };
        let p = &self.prefix;
        let _ = write!(self.out, "<{p}c r=\"{name}\"");
        if style != 0 {
            let _ = write!(self.out, " s=\"{style}\"");
        }
        self.out.push_str(kind_attr);
        if kept.is_empty() {
            self.out.push_str("/>");
        } else {
            let _ = write!(self.out, ">{kept}</{p}c>");
        }
        Ok(())
    }

    fn has_format(&self, style: usize) -> bool {
        style != 0
    }

    /// A cell whose text did not change: its formula may have another
    /// result now.
    fn same(&mut self, at: At, cell: Node<'_, '_>, source: &str) {
        let raw = &source[cell.range()];
        let Some(f) = child(cell, "f") else {
            self.out.push_str(raw);
            return;
        };
        let result = self.changes.results.get(&at).cloned();
        let alone = self.apart && f.attribute("t") == Some("shared");
        if result.is_none() && !alone {
            self.out.push_str(raw);
            return;
        }
        let p = self.prefix.clone();
        let formula = match alone {
            true => match formula_of(f, at, &self.shared) {
                Some(f) => format!("<{p}f>{}</{p}f>", escape_plain(&f)),
                None => String::new(),
            },
            false => source[f.range()].to_string(),
        };
        let (value, kind) = match &result {
            Some(r) => self.result(r),
            None => (
                child(cell, "v").map_or(String::new(), |v| source[v.range()].to_string()),
                "",
            ),
        };
        let _ = write!(self.out, "<{p}c r=\"{}\"", cell_name(at));
        for a in cell.attributes() {
            if a.name() == "r" || (a.name() == "t" && result.is_some()) {
                continue;
            }
            let _ = write!(self.out, " {}=\"{}\"", a.name(), escape_plain(a.value()));
        }
        let _ = write!(self.out, "{kind}>{formula}{value}</{p}c>");
    }
}

/// The start tag of a row, for one that has other cells than before.
fn row_tag(row: Node<'_, '_>, source: &str, n: usize) -> String {
    let raw = &source[row.range()];
    let mut tag = raw[..raw.find('>').map_or(raw.len(), |i| i + 1)].to_string();
    if tag.ends_with("/>") {
        tag.truncate(tag.len() - 2);
        tag.push('>');
    }
    if row.attribute("r").is_none() {
        set_attribute(&mut tag, 0, "r", &(n + 1).to_string());
    }
    if row.attribute("spans").is_some() {
        // only a hint, and wrong now
        for quote in ['"', '\''] {
            if let Some(i) = tag.find(&format!(" spans={quote}")) {
                let end = tag[i + 8..].find(quote).map_or(tag.len(), |e| i + 9 + e);
                tag.replace_range(i..end, "");
            }
        }
    }
    tag
}

impl Book {
    /// The tables of a sheet.
    fn tables(&self, sheet: &str) -> Result<Vec<Table>, String> {
        let mut zip = archive(&self.bytes)?;
        let mut out = Vec::new();
        for r in relations(&mut zip, sheet)?.into_values() {
            if r.kind != "table" {
                continue;
            }
            let Some(text) = part(&mut zip, &r.part)? else {
                continue;
            };
            let doc = xml(&text)?;
            let top = doc.root_element();
            let range = top.attribute("ref").and_then(parse_range);
            if top.attribute("headerRowCount") == Some("0") {
                continue;
            }
            if let Some((a, b)) = range {
                drop(doc);
                out.push(Table {
                    part: r.part,
                    text,
                    header: (a, (a.0, b.1)),
                });
            }
        }
        Ok(out)
    }

    /// The file with `changes` made in a sheet. The rest of it stays as it
    /// is; Excel works out all formulas again when it opens it.
    pub fn write(&self, sheet: usize, changes: &Changes) -> Result<Vec<u8>, String> {
        if changes.cells.is_empty() {
            return Ok(self.bytes.clone());
        }
        let filled = || changes.cells.iter().filter(|(_, t)| !t.is_empty());
        if filled().any(|((r, c), _)| *r >= MAX_ROWS || *c >= MAX_COLS) {
            return Err(format!(
                "a sheet has at most {MAX_ROWS} rows and {MAX_COLS} columns"
            ));
        }
        let info = self.sheets().get(sheet);
        let name = info.and_then(|s| s.part.clone());
        let name = name.ok_or("the workbook has no such sheet")?;
        let mut zip = archive(&self.bytes)?;
        let source = part(&mut zip, &name)?.ok_or("the workbook is damaged")?;
        let doc = xml(&source)?;
        let top = doc.root_element();
        let data = child(top, "sheetData").ok_or("the workbook is damaged (no cells)")?;
        let tables = self.tables(&name)?;
        let mut names = HashSet::new();
        for t in &tables {
            let (a, b) = t.header;
            names.extend((a.1..=b.1).map(|c| (a.0, c)));
        }
        let shared = shared(data);
        let mut by_row: BTreeMap<usize, BTreeMap<usize, &str>> = BTreeMap::new();
        for ((r, c), text) in &changes.cells {
            by_row.entry(*r).or_default().insert(*c, text);
        }
        let mut result_rows: HashSet<usize> = changes.results.keys().map(|at| at.0).collect();
        let apart = !shared.is_empty()
            && rows(data).any(|(r, row)| {
                by_row.get(&r).is_some_and(|new| {
                    cells(row).any(|(c, cell)| {
                        new.contains_key(&c)
                            && child(cell, "f").is_some_and(|f| f.attribute("t") == Some("shared"))
                    })
                })
            });
        if apart {
            result_rows.extend(rows(data).map(|(r, _)| r));
        }
        let p = prefix(&source, data.range().start);
        let mut w = Cells {
            book: self,
            changes,
            shared,
            apart,
            styles: Added::new(&self.styles),
            names,
            prefix: p.clone(),
            out: String::with_capacity(source.len() + changes.cells.len() * 32),
        };
        let columns = column_styles(top);
        w.out.push_str(&source[..data.range().start]);
        let _ = write!(w.out, "<{p}sheetData>");
        let mut new_rows = by_row.iter().peekable();
        let new_row = |w: &mut Cells<'_>, r: usize, new: &BTreeMap<usize, &str>| {
            if new.values().all(|t| t.is_empty()) {
                return Ok(());
            }
            let _ = write!(w.out, "<{p}row r=\"{}\">", r + 1);
            for (c, text) in new {
                w.changed((r, *c), text, style_in(&columns, *c), false)?;
            }
            let _ = write!(w.out, "</{p}row>");
            Ok::<(), String>(())
        };
        for (r, row) in rows(data) {
            while let Some((at, new)) = new_rows.next_if(|(at, _)| **at < r) {
                new_row(&mut w, *at, new)?;
            }
            let none = BTreeMap::new();
            let new = new_rows.next_if(|(at, _)| **at == r).map(|(_, n)| n);
            if new.is_none() && !result_rows.contains(&r) {
                w.out.push_str(&source[row.range()]);
                continue;
            }
            let mut new = new.unwrap_or(&none).iter().peekable();
            w.out.push_str(&row_tag(row, &source, r));
            // the style of the row is that of its new cells
            let of_row = row
                .attribute("s")
                .filter(|_| matches!(row.attribute("customFormat"), Some("1" | "true")))
                .and_then(|s| s.parse::<usize>().ok());
            let empty = |c: usize| of_row.unwrap_or_else(|| style_in(&columns, c));
            for (c, cell) in cells(row) {
                while let Some((at, text)) = new.next_if(|(at, _)| **at < c) {
                    w.changed((r, *at), text, empty(*at), false)?;
                }
                match new.next_if(|(at, _)| **at == c) {
                    Some((_, text)) => w.changed((r, c), text, self.style_of(cell), true)?,
                    None => w.same((r, c), cell, &source),
                }
            }
            for (at, text) in new {
                w.changed((r, *at), text, empty(*at), false)?;
            }
            let _ = write!(w.out, "</{p}row>");
        }
        for (at, new) in new_rows {
            new_row(&mut w, *at, new)?;
        }
        let _ = write!(w.out, "</{p}sheetData>");
        w.out.push_str(&source[data.range().end..]);
        // where the cells are: before them in the file
        if let Some(d) = child(top, "dimension") {
            let old = d.attribute("ref").and_then(parse_range);
            if let Some((mut a, mut b)) = old {
                for ((r, c), _) in filled() {
                    a = (a.0.min(*r), a.1.min(*c));
                    b = (b.0.max(*r), b.1.max(*c));
                }
                let all = format!("{}:{}", cell_name(a), cell_name(b));
                set_attribute(&mut w.out, d.range().start, "ref", &all);
            }
        }
        let mut parts: HashMap<String, String> = HashMap::new();
        parts.extend(w.styles.text()?);
        parts.insert(name, w.out);
        for t in tables {
            parts.extend(renamed(t, changes)?);
        }
        parts.insert(self.workbook.clone(), self.calculated(&mut zip)?);
        let chain = self.relations.values().find(|r| r.kind == "calcChain");
        if let Some(chain) = chain {
            self.forget(&mut zip, &chain.part, &mut parts)?;
        }
        self.with_parts(&parts, chain.map(|c| c.part.as_str()))
    }

    /// The workbook part, told to work out its formulas when it is opened.
    fn calculated(
        &self,
        zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    ) -> Result<String, String> {
        let text = part(zip, &self.workbook)?.ok_or("the workbook is damaged")?;
        let doc = xml(&text)?;
        let top = doc.root_element();
        let mut out = text.clone();
        match child(top, "calcPr") {
            Some(c) => set_attribute(&mut out, c.range().start, "fullCalcOnLoad", "1"),
            None => {
                let before = [
                    "definedNames",
                    "externalReferences",
                    "functionGroups",
                    "sheets",
                ];
                if let Some(n) = before.iter().find_map(|n| child(top, n)) {
                    let p = prefix(&text, n.range().start);
                    out.insert_str(
                        n.range().end,
                        &format!("<{p}calcPr calcId=\"0\" fullCalcOnLoad=\"1\"/>"),
                    );
                }
            }
        }
        Ok(out)
    }

    /// Takes a part out of the lists that name it. The order in which
    /// formulas are worked out names cells that may have none now, which
    /// Excel takes for damage; it makes a new one.
    fn forget(
        &self,
        zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
        gone: &str,
        parts: &mut HashMap<String, String>,
    ) -> Result<(), String> {
        let list = relations_part(&self.workbook);
        let lists = [
            ("[Content_Types].xml".to_string(), "PartName"),
            (list, "Target"),
        ];
        for (name, attribute) in lists {
            let Some(text) = part(zip, &name)? else {
                continue;
            };
            let doc = xml(&text)?;
            let file = gone.rsplit('/').next().unwrap_or(gone);
            let found = doc.root_element().children().find(|n| {
                let named = n.attribute(attribute);
                named.is_some_and(|v| v.rsplit('/').next() == Some(file))
            });
            if let Some(n) = found {
                let mut out = text.clone();
                out.replace_range(n.range(), "");
                parts.insert(name, out);
            }
        }
        Ok(())
    }
}

/// The styles that whole columns have: first, last, style.
fn column_styles(top: Node<'_, '_>) -> Vec<(usize, usize, usize)> {
    let number = |n: Node<'_, '_>, a: &str| n.attribute(a).and_then(|v| v.parse::<usize>().ok());
    let Some(cols) = child(top, "cols") else {
        return Vec::new();
    };
    children(cols, "col")
        .filter_map(|c| {
            let (a, b) = (number(c, "min")?, number(c, "max")?);
            Some((a.checked_sub(1)?, b.checked_sub(1)?, number(c, "style")?))
        })
        .collect()
}

fn style_in(columns: &[(usize, usize, usize)], c: usize) -> usize {
    let found = columns.iter().find(|(a, b, _)| (*a..=*b).contains(&c));
    found.map_or(0, |(.., s)| *s)
}

/// A table whose column names changed with their cells: Excel wants both
/// to be the same.
fn renamed(t: Table, changes: &Changes) -> Result<Option<(String, String)>, String> {
    let (a, b) = t.header;
    let new: Vec<(usize, &String)> = (a.1..=b.1)
        .filter_map(|c| Some((c - a.1, changes.cells.get(&(a.0, c))?)))
        .collect();
    if new.is_empty() {
        return Ok(None);
    }
    let doc = xml(&t.text)?;
    let columns: Vec<Node<'_, '_>> = child(doc.root_element(), "tableColumns")
        .map(|c| c.children().filter(|n| n.is_element()).collect())
        .unwrap_or_default();
    let mut names: Vec<String> = columns
        .iter()
        .map(|c| c.attribute("name").unwrap_or_default().to_string())
        .collect();
    for (i, text) in &new {
        if let Some(n) = names.get_mut(*i) {
            n.clone_from(text);
        }
    }
    let mut seen = HashSet::new();
    for (i, n) in names.iter().enumerate() {
        if n.trim().is_empty() || !seen.insert(n.to_lowercase()) {
            let at = cell_name((a.0, a.1 + i));
            return Err(format!(
                "cell {at} names a column of an Excel table, so it needs a text that no other column of the table has"
            ));
        }
    }
    let mut out = t.text.clone();
    // the last first, so that the places of the others stay
    for (i, text) in new.iter().rev() {
        if let Some(c) = columns.get(*i) {
            let name = escape_plain(text).replace("&#10;", "_x000a_");
            set_attribute(&mut out, c.range().start, "name", &name);
        }
    }
    Ok(Some((t.part, out)))
}

const TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#;
const ROOT: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
const RELATED: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;
const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="2"><font><sz val="11"/><name val="Calibri"/><family val="2"/></font><font><b/><sz val="11"/><name val="Calibri"/><family val="2"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#;
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

/// A name Excel takes for a sheet.
fn sheet_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| match c {
            '[' | ']' | ':' | '*' | '?' | '/' | '\\' => '_',
            c if c.is_control() => ' ',
            c => c,
        })
        .take(31)
        .collect();
    let clean = clean.trim_matches(['\'', ' ']).to_string();
    if clean.is_empty() || clean.eq_ignore_ascii_case("history") {
        "Sheet1".into()
    } else {
        clean
    }
}

/// A new workbook with one sheet. `header`: the first row names the
/// columns; it is bold and stays in sight.
pub fn create(name: &str, changes: &Changes, header: bool) -> Result<Vec<u8>, String> {
    let mut widths: BTreeMap<usize, usize> = BTreeMap::new();
    for ((r, c), t) in &changes.cells {
        if *r < 1000 {
            let shown = match changes.results.get(&(*r, *c)) {
                Some(o) => o.text.chars().count(),
                None => t.lines().map(|l| l.chars().count()).max().unwrap_or(0),
            };
            let w = widths.entry(*c).or_default();
            *w = (*w).max(shown);
        }
    }
    let mut sheet = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"{MAIN}\"><sheetViews><sheetView workbookViewId=\"0\">");
    if header {
        sheet.push_str("<pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/><selection pane=\"bottomLeft\"/>");
    }
    sheet.push_str("</sheetView></sheetViews>");
    if !widths.is_empty() {
        sheet.push_str("<cols>");
        for (c, w) in widths.range(..MAX_COLS) {
            let w = (*w + 2).clamp(9, 60);
            let _ = write!(
                sheet,
                "<col min=\"{0}\" max=\"{0}\" width=\"{w}\" customWidth=\"1\"/>",
                c + 1
            );
        }
        sheet.push_str("</cols>");
    }
    sheet.push_str("<sheetData>");
    if header {
        // its cells take the style of the row
        sheet.push_str("<row r=\"1\" s=\"1\" customFormat=\"1\"/>");
    }
    sheet.push_str("</sheetData></worksheet>");
    let workbook = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"{MAIN}\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><bookViews><workbookView/></bookViews><sheets><sheet name=\"{}\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>", escape_plain(&sheet_name(name)));
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in [
        ("[Content_Types].xml", TYPES),
        ("_rels/.rels", ROOT),
        ("xl/workbook.xml", &workbook),
        ("xl/_rels/workbook.xml.rels", RELATED),
        ("xl/styles.xml", STYLES),
        ("xl/worksheets/sheet1.xml", &sheet),
    ] {
        use std::io::Write;
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(name, options).map_err(|e| e.to_string())?;
        zip.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    let bytes = zip.finish().map_err(|e| e.to_string())?.into_inner();
    Book::open(bytes)?.write(0, changes)
}
