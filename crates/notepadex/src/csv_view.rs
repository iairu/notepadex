//! Beyond Notepad++: View > CSV Table View. A CSV or TSV file as a
//! spreadsheet, in its tab in place of the text.
//!
//! - this file sorts and filters tables;
//! - [`records`] reads them from the text, after a change only that part;
//! - [`formula`] works out the cells that start with `=`;
//! - [`edits`] is what a change of cells, rows or columns changes in the
//!   text;
//! - [`filter`] is the filter of a column;
//! - [`chart`] and [`pivot`] are what [`pages`] shows beside the table;
//!   [`scene`] draws a chart in the tab or as a picture;
//! - [`excel`] opens and saves the sheets of Excel workbooks;
//! - [`grid`] is what the tab shows: the selection, the keyboard, the clipboard.

mod chart;
mod edits;
pub mod excel;
mod filter;
mod formula;
mod grid;
mod pages;
mod pivot;
mod records;
mod scene;

use crate::app::App;
use std::borrow::Cow;
use std::cmp::Ordering;

pub use grid::{command, frame, free, show, take_keys, weight, TableView, Tables};
pub use records::Parsed;

pub const CMD_TABLE_VIEW: i32 = 905_300;
pub const TITLE: &str = "CSV Table View";

pub fn handles(id: i32) -> bool {
    id == CMD_TABLE_VIEW
}

/// Whether tab `index` shows a table in place of its text. A clone in
/// another view has a choice of its own: one can be the table, and the other
/// the text.
pub fn shows(app: &App, index: usize) -> bool {
    let Some(tab) = app
        .tabs
        .get(index)
        .filter(|t| app.tables.on.contains(&t.id))
    else {
        return false;
    };
    let doc = crate::views::document_index(app, index);
    !app.compares.contains_key(&tab.id)
        && !crate::log_viewer::shows(app, doc)
        && !crate::huge_view::shows(app, doc)
        && !crate::hex_view::shows(app, doc)
}

/// Whether the active tab shows a table.
pub fn active(app: &App) -> bool {
    !app.tabs.is_empty() && shows(app, app.active.min(app.tabs.len() - 1))
}

/// View > CSV Table View: the active tab as a table, or as text again. The
/// caret of the text is in the cell that was selected.
pub fn toggle(app: &mut App, ctx: &egui::Context) {
    if app.tabs.is_empty() {
        return;
    }
    let index = app.active.min(app.tabs.len() - 1);
    let doc = crate::views::document_index(app, index);
    if crate::huge_view::shows(app, doc) {
        app.notify(ctx, "This file is too large to show as a table");
        return;
    }
    if crate::image_view::shows(app, doc) || crate::pdf_view::shows(app, doc) {
        app.notify(ctx, "This document has no text to show as a table");
        return;
    }
    let id = app.tabs[index].id;
    if shows(app, index) {
        grid::finish(app, ctx, index);
        app.tables.on.remove(&id);
    } else {
        // from a log or from bytes, straight to the table
        if crate::log_viewer::shows(app, doc) {
            crate::log_viewer::run(app, ctx, crate::log_viewer::CMD_LOG_VIEWER);
        }
        if crate::hex_view::shows(app, doc) {
            crate::hex_view::run(app, ctx, crate::hex_view::CMD_VIEW_IN_HEX);
        }
        app.tables.on.insert(id);
    }
    app.tabs[index].view.focus = true;
}

/// Parses `text` as RFC 4180 CSV with `delim` between fields: quoted
/// fields may hold the delimiter, line breaks and doubled quotes. Blank
/// lines are not records.
pub fn parse(text: &str, delim: char) -> Parsed {
    parse_with(text, delim, false)
}

/// [`parse`], where `blanks` makes blank lines records of one empty field.
pub fn parse_with(text: &str, delim: char, blanks: bool) -> Parsed {
    Parsed::new(text, delim, blanks)
}

/// The delimiter of a table file: by its extension, else the character
/// found the same number of times (and most often) on its first lines.
pub fn sniff(text: &str, ext: Option<&str>) -> char {
    match ext {
        Some("tsv" | "tab") => return '\t',
        Some("psv") => return '|',
        _ => {}
    }
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(20)
        .collect();
    let mut best = (',', 0usize, false);
    for d in [',', '\t', ';', '|'] {
        let counts: Vec<usize> = lines.iter().map(|l| count_outside_quotes(l, d)).collect();
        let min = counts.iter().copied().min().unwrap_or(0);
        let max = counts.iter().copied().max().unwrap_or(0);
        let steady = min > 0 && min == max;
        let better = (steady && !best.2) || (steady == best.2 && max > best.1);
        if max > 0 && better {
            best = (d, max, steady);
        }
    }
    best.0
}

/// [`sniff`] of a document, and how much of its text that looked at.
fn sniff_document(doc: &nex_core::Document, ext: Option<&str>) -> (char, usize) {
    let len = doc.len_bytes();
    let mut head = String::new();
    let mut more = 16 * 1024;
    // one line more: the last may go on
    while head.len() < len && head.lines().filter(|l| !l.trim().is_empty()).count() <= 20 {
        doc.read_bytes(head.len(), more, &mut head);
        more *= 2;
    }
    (sniff(&head, ext), head.len())
}

fn count_outside_quotes(line: &str, d: char) -> usize {
    let mut quoted = false;
    line.chars()
        .filter(|c| {
            if *c == '"' {
                quoted = !quoted;
            }
            !quoted && *c == d
        })
        .count()
}

/// A value as a field: quoted when it holds the delimiter, a quote or a
/// line break.
pub fn escape(value: &str, delim: char) -> String {
    if value.contains([delim, '"', '\n', '\r']) || value.starts_with(' ') || value.ends_with(' ') {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

/// Whether the file of tab `index` is a table: by its extension, or its
/// language.
pub fn extension(app: &App, index: usize) -> Option<String> {
    app.tabs[index]
        .kind_path()
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
}

pub fn is_table(app: &App, index: usize) -> bool {
    excel::of(&app.tabs[index].doc).is_some()
        // synced from another device: the sheet it had in front
        || excel::is_excel(app.tabs[index].kind_path())
        || extension(app, index)
            .is_some_and(|e| matches!(e.as_str(), "csv" | "tsv" | "tab" | "psv"))
        || crate::lsp::language_of(app, index)
            .name
            .to_ascii_lowercase()
            .contains("csv")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Delim {
    #[default]
    Auto,
    Comma,
    Semicolon,
    Tab,
    Pipe,
}

impl Delim {
    const ALL: [Delim; 5] = [
        Delim::Auto,
        Delim::Comma,
        Delim::Semicolon,
        Delim::Tab,
        Delim::Pipe,
    ];

    fn label(self) -> &'static str {
        match self {
            Delim::Auto => "Automatic",
            Delim::Comma => "Comma (,)",
            Delim::Semicolon => "Semicolon (;)",
            Delim::Tab => "Tab",
            Delim::Pipe => "Pipe (|)",
        }
    }

    fn char(self) -> Option<char> {
        match self {
            Delim::Auto => None,
            Delim::Comma => Some(','),
            Delim::Semicolon => Some(';'),
            Delim::Tab => Some('\t'),
            Delim::Pipe => Some('|'),
        }
    }
}

/// Rows with named columns: the table that is shown, or a pivot table.
trait Rows {
    fn columns(&self) -> usize;
    fn name(&self, c: usize) -> String;
    fn len(&self) -> usize;
    fn text(&self, r: usize, c: usize) -> &str;
    fn number(&self, r: usize, c: usize) -> Option<f64>;
}

/// The columns that have more numbers than texts.
fn number_columns(data: &dyn Rows) -> Vec<usize> {
    let rows = data.len().min(1000);
    (0..data.columns())
        .filter(|c| {
            let filled = (0..rows).filter(|r| !data.text(*r, *c).trim().is_empty());
            let numbers = (0..rows).filter(|r| data.number(*r, *c).is_some());
            let numbers = numbers.count();
            numbers > 0 && numbers * 2 > filled.count()
        })
        .collect()
}

/// Whether `text` has `needle`, which is in small letters, in small or
/// capital ones.
fn has(text: &str, needle: &str) -> bool {
    if !text.is_ascii() || !needle.is_ascii() {
        return text.to_lowercase().contains(needle);
    }
    let (text, needle) = (text.as_bytes(), needle.as_bytes());
    let Some(first) = needle.first() else {
        return true;
    };
    text.len() >= needle.len()
        && (0..=text.len() - needle.len()).any(|i| {
            text[i].to_ascii_lowercase() == *first
                && text[i..i + needle.len()].eq_ignore_ascii_case(needle)
        })
}

fn lower(text: &str) -> Cow<'_, str> {
    match text
        .bytes()
        .all(|b| b.is_ascii() && !b.is_ascii_uppercase())
    {
        true => text.into(),
        false => text.to_lowercase().into(),
    }
}

/// The records shown in order: the header (if any) left out, those
/// without `filter` or that do not pass left out, sorted by `sort`.
/// `cell`: what a cell shows, `number`: that as a number.
#[allow(clippy::too_many_arguments)]
pub fn row_order<'a>(
    records: usize,
    cols: usize,
    cell: impl Fn(usize, usize) -> &'a str,
    number: impl Fn(usize, usize) -> Option<f64>,
    header: bool,
    sort: Option<(usize, bool)>,
    filter: &str,
    passes: impl Fn(usize) -> bool,
) -> Vec<usize> {
    let skip = usize::from(header && records > 0);
    let needle = filter.to_lowercase();
    let mut order: Vec<usize> = (skip..records)
        .filter(|&r| passes(r))
        .filter(|&r| needle.is_empty() || (0..cols).any(|c| has(cell(r, c), &needle)))
        .collect();
    let Some((col, asc)) = sort else {
        return order;
    };
    let turned = |o: Ordering| if asc { o } else { o.reverse() };
    let text = |r: usize| cell(r, col).trim();
    // numbers, then texts, then what is empty; what is equal stays in order
    let mut numbers: Vec<(f64, &str, usize)> = Vec::new();
    let mut texts: Vec<(Cow<str>, &str, usize)> = Vec::new();
    let mut empty: Vec<usize> = Vec::new();
    for r in order.drain(..) {
        match (text(r), number(r, col)) {
            ("", _) => empty.push(r),
            (v, Some(n)) => numbers.push((n, v, r)),
            (v, None) => texts.push((lower(v), v, r)),
        }
    }
    numbers.sort_by(|a, b| turned(a.0.total_cmp(&b.0)));
    // the same number may be written in several ways
    for same in numbers.chunk_by_mut(|a, b| a.0.total_cmp(&b.0).is_eq()) {
        let first = same[0].1;
        if same.iter().any(|(_, v, _)| *v != first) {
            same.sort_by(|a, b| turned(lower(a.1).cmp(&lower(b.1))));
        }
    }
    texts.sort_by(|a, b| turned(a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1))));
    let numbers = numbers.into_iter().map(|n| n.2);
    let texts = texts.into_iter().map(|t| t.2);
    if asc {
        order.extend(numbers.chain(texts).chain(empty));
    } else {
        order.extend(empty.into_iter().chain(texts).chain(numbers));
    }
    order
}

/// The text with its records in `order` (the header first): each
/// record's own text kept, the line ending of the document between them.
/// The formulas follow the rows they refer to.
pub fn reorder(
    parsed: &Parsed,
    header: bool,
    order: impl Iterator<Item = usize>,
    eol: &str,
    delim: char,
) -> String {
    let count = parsed.len();
    let mut all: Vec<usize> = Vec::with_capacity(count);
    if header && count > 0 {
        all.push(0);
    }
    all.extend(order);
    // rows the filter hides keep their place after the others
    let mut shown = vec![false; count];
    all.iter().for_each(|r| shown[*r] = true);
    all.extend((0..count).filter(|r| !shown[*r]));
    let mut new_row = vec![0; all.len()];
    for (new, old) in all.iter().enumerate() {
        new_row[*old] = new;
    }
    let mut out = String::with_capacity(parsed.size() + eol.len());
    for (i, record) in all.iter().filter_map(|r| parsed.record(*r)).enumerate() {
        if i > 0 {
            out.push_str(eol);
        }
        let source = record.source();
        let start = record.range().start;
        let mut at = 0;
        for c in 0..record.len() {
            let to = |old: usize| new_row.get(old).copied().unwrap_or(old);
            let new = formula::reordered(record.text(c), parsed.comma(), to);
            if let (Some(new), Some(field)) = (new, record.field(c)) {
                out.push_str(&source[at..field.start - start]);
                out.push_str(&escape(&new, delim));
                at = field.end - start;
            }
        }
        out.push_str(&source[at..]);
    }
    if parsed.closed() {
        out.push_str(eol);
    }
    out
}

/// Column names as spreadsheets have them: A..Z, AA..
pub fn column_name(mut c: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push((b'A' + (c % 26) as u8) as char);
        if c < 26 {
            break;
        }
        c = c / 26 - 1;
    }
    s.iter().rev().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(p: &Parsed, header: bool, sort: Option<(usize, bool)>, filter: &str) -> Vec<usize> {
        let number = |r: usize, c: usize| p.number(r, c);
        row_order(
            p.len(),
            p.cols,
            |r, c| p.text(r, c),
            number,
            header,
            sort,
            filter,
            |_| true,
        )
    }

    #[test]
    fn parses_quotes_and_line_breaks() {
        let t = "a,b,c\n\"x, y\",\"he said \"\"hi\"\"\",\"two\nlines\"\r\n\n1,,3";
        let p = parse(t, ',');
        let values = p.values();
        assert_eq!(values.len(), 3);
        assert_eq!(values[1], vec!["x, y", "he said \"hi\"", "two\nlines"]);
        assert_eq!(values[2], vec!["1", "", "3"]);
        assert_eq!(p.cols, 3);
        let field = p.record(1).unwrap().field(0).unwrap();
        assert_eq!(&t[field], "\"x, y\"");
        let p = parse("a\tb\n", '\t');
        assert_eq!(p.values(), vec![vec!["a", "b"]]);
        assert_eq!(parse("a,\n", ',').values()[0], vec!["a", ""]);
    }

    #[test]
    fn sniffs_delimiters() {
        assert_eq!(sniff("a;b;c\n1;2,5;3\n", None), ';');
        assert_eq!(sniff("a,b\n1,2\n", None), ',');
        assert_eq!(sniff("a\tb\n1\t2\n", None), '\t');
        assert_eq!(sniff("a,b", Some("tsv")), '\t');
        assert_eq!(sniff("\"x;y\",b\n1,2", None), ',');
    }

    #[test]
    fn sorts_filters_and_reorders() {
        let text = "name,n\nb,10\na,9\nc,100\n";
        let p = parse(text, ',');
        let o = order(&p, true, Some((1, true)), "");
        assert_eq!(o, vec![2, 1, 3]);
        let o = order(&p, true, Some((0, false)), "");
        assert_eq!(o, vec![3, 1, 2]);
        assert_eq!(order(&p, true, None, "A"), vec![2]);
        assert_eq!(order(&p, false, None, ""), vec![0, 1, 2, 3]);
        let o = order(&p, true, Some((1, true)), "");
        assert_eq!(
            reorder(&p, true, o.iter().copied(), "\n", ','),
            "name,n\na,9\nb,10\nc,100\n"
        );
        // hidden rows follow the shown ones
        let o = order(&p, true, Some((1, false)), "c");
        assert_eq!(
            reorder(&p, true, o.iter().copied(), "\n", ','),
            "name,n\nc,100\nb,10\na,9\n"
        );
    }

    #[test]
    fn escapes_and_names() {
        assert_eq!(escape("plain", ','), "plain");
        assert_eq!(escape("a,b", ','), "\"a,b\"");
        assert_eq!(escape("say \"x\"", '\t'), "\"say \"\"x\"\"\"");
        assert_eq!(escape("a,b", '\t'), "a,b");
        assert_eq!(column_name(0), "A");
        assert_eq!(column_name(25), "Z");
        assert_eq!(column_name(26), "AA");
        assert_eq!(column_name(27), "AB");
    }

    #[test]
    fn formulas_follow_sorted_rows() {
        let text = "n,a,b\nx,3,=B2*2\ny,1,=B3*2\nall,=SUM(B2:B3),\n";
        let p = parse(text, ',');
        assert_eq!(
            reorder(&p, true, [2, 1, 3].into_iter(), "\n", ','),
            "n,a,b\ny,1,=B2*2\nx,3,=B3*2\nall,=SUM(B2:B3),\n"
        );
    }

    #[test]
    fn sorts_numbers_texts_and_blanks() {
        let p = parse("10\nb\n\"\"\n9\nA\n$1.5\n", ',');
        assert_eq!(order(&p, false, Some((0, true)), ""), [5, 3, 0, 4, 1, 2]);
        assert_eq!(order(&p, false, Some((0, false)), ""), [2, 1, 4, 0, 3, 5]);
        // the same number, and the same text, stay in order or go by letter
        let p = parse("1.0,a\n1,B\n1.0,b\n1,b\n", ',');
        assert_eq!(order(&p, false, Some((0, true)), ""), [1, 3, 0, 2]);
        assert_eq!(order(&p, false, Some((0, false)), ""), [0, 2, 1, 3]);
        assert_eq!(order(&p, false, Some((1, true)), ""), [0, 1, 2, 3]);
        assert_eq!(order(&p, false, Some((1, false)), ""), [2, 3, 1, 0]);
        let p = parse("Straße,x\nÄrger,y\n", ',');
        assert_eq!(order(&p, false, None, "ÄR"), [1]);
        assert_eq!(order(&p, false, None, "X"), [0]);
    }
}
