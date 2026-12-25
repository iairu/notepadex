//! Beyond Notepad++: View > CSV Table View. A CSV or TSV file as a
//! spreadsheet, in its tab in place of the text.
//!
//! - this file reads tables, sorts and filters them;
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
mod scene;

use crate::app::App;
use std::ops::Range;

pub use grid::{command, frame, free, show, take_keys, weight, TableView, Tables};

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

/// The fields of a CSV text: each record's char range (without its line
/// ending), each field's char range and its value, quotes removed.
#[derive(Debug, Default, Clone)]
pub struct Parsed {
    pub records: Vec<Range<usize>>,
    pub fields: Vec<Vec<Range<usize>>>,
    pub values: Vec<Vec<String>>,
    /// Whether each field is written in quotes.
    pub quoted: Vec<Vec<bool>>,
    /// Where each record ends with its line ending.
    pub next: Vec<usize>,
    /// The length of the text, in chars.
    pub len: usize,
    /// The most fields of a record.
    pub cols: usize,
}

/// Parses `text` as RFC 4180 CSV with `delim` between fields: quoted
/// fields may hold the delimiter, line breaks and doubled quotes. Blank
/// lines are not records.
pub fn parse(text: &str, delim: char) -> Parsed {
    parse_with(text, delim, false)
}

/// [`parse`], where `blanks` makes blank lines records of one empty field.
pub fn parse_with(text: &str, delim: char, blanks: bool) -> Parsed {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut out = Parsed {
        len: n,
        ..Default::default()
    };
    let mut i = 0;
    let end_of_field = |c: char| c == delim || c == '\n' || c == '\r';
    while i < n {
        let start = i;
        let mut fields = Vec::new();
        let mut values = Vec::new();
        let mut quoted = Vec::new();
        loop {
            let f = i;
            quoted.push(i < n && chars[i] == '"');
            let mut v = String::new();
            if i < n && chars[i] == '"' {
                i += 1;
                while i < n {
                    if chars[i] == '"' {
                        if i + 1 < n && chars[i + 1] == '"' {
                            v.push('"');
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    v.push(chars[i]);
                    i += 1;
                }
            }
            // unquoted text, or what follows a closing quote
            while i < n && !end_of_field(chars[i]) {
                v.push(chars[i]);
                i += 1;
            }
            fields.push(f..i);
            values.push(v);
            if i < n && chars[i] == delim {
                i += 1;
                continue;
            }
            break;
        }
        let end = i;
        if i < n && chars[i] == '\r' {
            i += 1;
        }
        if i < n && chars[i] == '\n' {
            i += 1;
        }
        if end > start || blanks {
            out.cols = out.cols.max(fields.len());
            out.records.push(start..end);
            out.fields.push(fields);
            out.values.push(values);
            out.quoted.push(quoted);
            out.next.push(i);
        }
    }
    out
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
        .doc
        .path
        .as_deref()
        .and_then(|p| p.extension())
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
}

pub fn is_table(app: &App, index: usize) -> bool {
    excel::of(&app.tabs[index].doc).is_some()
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

/// The records shown in order: the header (if any) left out, those
/// without `filter` or that do not pass left out, sorted by `sort`.
/// `cell`: what a cell shows.
#[allow(clippy::too_many_arguments)]
pub fn row_order<'a>(
    records: usize,
    cols: usize,
    cell: impl Fn(usize, usize) -> &'a str,
    header: bool,
    sort: Option<(usize, bool)>,
    filter: &str,
    comma: bool,
    passes: impl Fn(usize) -> bool,
) -> Vec<usize> {
    let skip = usize::from(header && records > 0);
    let needle = filter.to_lowercase();
    let mut order: Vec<usize> = (skip..records)
        .filter(|&r| passes(r))
        .filter(|&r| {
            needle.is_empty() || (0..cols).any(|c| cell(r, c).to_lowercase().contains(&needle))
        })
        .collect();
    if let Some((col, asc)) = sort {
        // numbers, then texts, then what is empty
        let key = |r: usize| {
            let v = cell(r, col).trim();
            let number = formula::number(v, comma);
            let kind = match number {
                _ if v.is_empty() => 2,
                Some(_) => 0,
                None => 1,
            };
            (kind, number.unwrap_or(0.0), v.to_lowercase(), v)
        };
        let mut keyed: Vec<_> = order.into_iter().map(|r| (key(r), r)).collect();
        keyed.sort_by(|(a, _), (b, _)| {
            let o =
                a.0.cmp(&b.0)
                    .then(a.1.total_cmp(&b.1))
                    .then_with(|| a.2.cmp(&b.2));
            let o = if a.0 == 1 {
                o.then_with(|| a.3.cmp(b.3))
            } else {
                o
            };
            if asc {
                o
            } else {
                o.reverse()
            }
        });
        order = keyed.into_iter().map(|(_, r)| r).collect();
    }
    order
}

/// The text with its records in `order` (the header first): each
/// record's own text kept, the line ending of the document between them.
/// The formulas follow the rows they refer to.
pub fn reorder(
    text: &str,
    parsed: &Parsed,
    header: bool,
    order: &[usize],
    eol: &str,
    delim: char,
    comma: bool,
) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut all: Vec<usize> = Vec::with_capacity(parsed.records.len());
    if header && !parsed.records.is_empty() {
        all.push(0);
    }
    all.extend(order);
    // rows the filter hides keep their place after the others
    let mut shown = vec![false; parsed.records.len()];
    all.iter().for_each(|r| shown[*r] = true);
    all.extend((0..parsed.records.len()).filter(|r| !shown[*r]));
    let mut new_row = vec![0; all.len()];
    for (new, old) in all.iter().enumerate() {
        new_row[*old] = new;
    }
    let record = |r: usize| {
        let mut out = String::new();
        let mut at = parsed.records[r].start;
        for (field, v) in parsed.fields[r].iter().zip(&parsed.values[r]) {
            let to = |old: usize| new_row.get(old).copied().unwrap_or(old);
            if let Some(new) = formula::reordered(v, comma, to) {
                out.extend(&chars[at..field.start]);
                out.push_str(&escape(&new, delim));
                at = field.end;
            }
        }
        out.extend(&chars[at..parsed.records[r].end]);
        out
    };
    let lines: Vec<String> = all.iter().map(|r| record(*r)).collect();
    let mut out = lines.join(eol);
    if text.ends_with('\n') || text.ends_with('\r') {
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
        let cell = |r: usize, c: usize| p.values[r].get(c).map_or("", String::as_str);
        row_order(
            p.values.len(),
            p.cols,
            cell,
            header,
            sort,
            filter,
            false,
            |_| true,
        )
    }

    #[test]
    fn parses_quotes_and_line_breaks() {
        let t = "a,b,c\n\"x, y\",\"he said \"\"hi\"\"\",\"two\nlines\"\r\n\n1,,3";
        let p = parse(t, ',');
        assert_eq!(p.values.len(), 3);
        assert_eq!(p.values[1], vec!["x, y", "he said \"hi\"", "two\nlines"]);
        assert_eq!(p.values[2], vec!["1", "", "3"]);
        assert_eq!(p.cols, 3);
        let chars: Vec<char> = t.chars().collect();
        let f = p.fields[1][0].clone();
        assert_eq!(chars[f].iter().collect::<String>(), "\"x, y\"");
        let p = parse("a\tb\n", '\t');
        assert_eq!(p.values, vec![vec!["a", "b"]]);
        assert_eq!(parse("a,\n", ',').values[0], vec!["a", ""]);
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
            reorder(text, &p, true, &o, "\n", ',', false),
            "name,n\na,9\nb,10\nc,100\n"
        );
        // hidden rows follow the shown ones
        let o = order(&p, true, Some((1, false)), "c");
        assert_eq!(
            reorder(text, &p, true, &o, "\n", ',', false),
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
            reorder(text, &p, true, &[2, 1, 3], "\n", ',', false),
            "n,a,b\ny,1,=B2*2\nx,3,=B3*2\nall,=SUM(B2:B3),\n"
        );
    }

    #[test]
    fn sorts_numbers_texts_and_blanks() {
        let p = parse("10\nb\n\"\"\n9\nA\n$1.5\n", ',');
        assert_eq!(order(&p, false, Some((0, true)), ""), [5, 3, 0, 4, 1, 2]);
    }
}
