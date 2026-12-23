//! Beyond Notepad++: Edit > Markdown Table. The GitHub-flavoured Markdown
//! table at the caret is lined up, grows and shrinks by rows and columns,
//! is sorted by a column, and Tab and Shift+Tab move between its cells, as
//! in Typora, Obsidian and VS Code's Markdown All in One. A CSV or TSV
//! selection becomes a Markdown table.

use crate::app::App;
use nex_core::Document;
use std::cmp::Ordering;
use unicode_width::UnicodeWidthStr;

pub const CMD_FORMAT: i32 = 905_200;
pub const CMD_ROW_ABOVE: i32 = 905_201;
pub const CMD_ROW_BELOW: i32 = 905_202;
pub const CMD_COL_LEFT: i32 = 905_203;
pub const CMD_COL_RIGHT: i32 = 905_204;
pub const CMD_DELETE_ROW: i32 = 905_205;
pub const CMD_DELETE_COL: i32 = 905_206;
pub const CMD_MOVE_COL_LEFT: i32 = 905_207;
pub const CMD_MOVE_COL_RIGHT: i32 = 905_208;
pub const CMD_ALIGN_LEFT: i32 = 905_209;
pub const CMD_ALIGN_CENTER: i32 = 905_210;
pub const CMD_ALIGN_RIGHT: i32 = 905_211;
pub const CMD_SORT_ASC: i32 = 905_212;
pub const CMD_SORT_DESC: i32 = 905_213;
pub const CMD_INSERT_TABLE: i32 = 905_214;
pub const CMD_FROM_CSV: i32 = 905_215;

pub const SUBMENU: &str = "Markdown Table";

/// Edit > Markdown Table; 0 is a separator.
pub const MENU: &[(&str, i32)] = &[
    ("Format Table", CMD_FORMAT),
    ("Insert Table", CMD_INSERT_TABLE),
    ("Convert CSV/TSV Selection to Table", CMD_FROM_CSV),
    ("", 0),
    ("Insert Row Above", CMD_ROW_ABOVE),
    ("Insert Row Below", CMD_ROW_BELOW),
    ("Insert Column Left", CMD_COL_LEFT),
    ("Insert Column Right", CMD_COL_RIGHT),
    ("Delete Row", CMD_DELETE_ROW),
    ("Delete Column", CMD_DELETE_COL),
    ("", 0),
    ("Move Column Left", CMD_MOVE_COL_LEFT),
    ("Move Column Right", CMD_MOVE_COL_RIGHT),
    ("Align Column Left", CMD_ALIGN_LEFT),
    ("Align Column Center", CMD_ALIGN_CENTER),
    ("Align Column Right", CMD_ALIGN_RIGHT),
    ("", 0),
    ("Sort Rows by Column (Ascending)", CMD_SORT_ASC),
    ("Sort Rows by Column (Descending)", CMD_SORT_DESC),
];

pub fn handles(id: i32) -> bool {
    (CMD_FORMAT..=CMD_FROM_CSV).contains(&id)
}

pub fn palette_entries() -> Vec<(String, i32)> {
    MENU.iter()
        .filter(|(_, id)| *id != 0)
        .map(|(t, id)| (format!("Markdown Table: {t}"), *id))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

/// A table of the document: its lines `first..=last`, the header (row 0)
/// and the body rows, without the delimiter row.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub first: usize,
    pub last: usize,
    pub indent: String,
    pub rows: Vec<Vec<String>>,
    pub aligns: Vec<Align>,
}

/// Where the caret is: a row of `Table::rows` (the delimiter row counts as
/// the header) and a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub row: usize,
    pub col: usize,
}

/// The `|` of a line that are not escaped (`\|`) nor in a code span.
fn pipes(line: &str) -> Vec<usize> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let mut code = 0usize; // the length of the open code span's backticks
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && code == 0 {
            i += 2;
            continue;
        }
        if c == '`' {
            let n = chars[i..].iter().take_while(|c| **c == '`').count();
            if code == 0 {
                // a span only opens if it is closed on the line
                let rest: String = chars[i + n..].iter().collect();
                if rest.contains(&"`".repeat(n)) {
                    code = n;
                }
            } else if n == code {
                code = 0;
            }
            i += n;
            continue;
        }
        if c == '|' && code == 0 {
            out.push(i);
        }
        i += 1;
    }
    out
}

fn is_table_line(line: &str) -> bool {
    !line.trim().is_empty() && !pipes(line).is_empty()
}

/// The cells of a row, trimmed.
pub fn split_row(line: &str) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    cell_ranges(line)
        .into_iter()
        .map(|(a, b)| chars[a..b].iter().collect())
        .collect()
}

/// Where the cells of a row are, in chars, without the spaces around them.
pub fn cell_ranges(line: &str) -> Vec<(usize, usize)> {
    let chars: Vec<char> = line.chars().collect();
    let p = pipes(line);
    let lead = chars.iter().take_while(|c| c.is_whitespace()).count();
    let trail = chars.len() - chars.iter().rev().take_while(|c| c.is_whitespace()).count();
    let mut bounds: Vec<(usize, usize)> = Vec::new();
    let starts_with_pipe = p.first() == Some(&lead);
    let ends_with_pipe =
        trail > 0 && p.last() == Some(&(trail - 1)) && (p.len() > 1 || !starts_with_pipe);
    let mut start = if starts_with_pipe { lead + 1 } else { lead };
    for &q in &p {
        if starts_with_pipe && q == lead {
            continue;
        }
        if ends_with_pipe && q == trail - 1 {
            break;
        }
        bounds.push((start, q));
        start = q + 1;
    }
    let end = if ends_with_pipe { trail - 1 } else { trail };
    bounds.push((start, end.max(start)));
    bounds
        .into_iter()
        .map(|(a, b)| {
            let cell = &chars[a..b];
            let lead = cell.iter().take_while(|c| c.is_whitespace()).count();
            let trail = cell.iter().rev().take_while(|c| c.is_whitespace()).count();
            (a + lead, (b - trail.min(b - a)).max(a + lead))
        })
        .collect()
}

fn delimiter_cell(cell: &str) -> Option<Align> {
    let t = cell.trim();
    let left = t.starts_with(':');
    let right = t.ends_with(':') && t.len() > 1;
    let dashes = t.trim_start_matches(':').trim_end_matches(':');
    if dashes.is_empty() || !dashes.chars().all(|c| c == '-') {
        return None;
    }
    Some(match (left, right) {
        (true, true) => Align::Center,
        (true, false) => Align::Left,
        (false, true) => Align::Right,
        _ => Align::None,
    })
}

pub fn delimiter_row(line: &str) -> Option<Vec<Align>> {
    if !is_table_line(line) {
        return None;
    }
    split_row(line).iter().map(|c| delimiter_cell(c)).collect()
}

/// The table around line `line` of `lines`, if it has a delimiter row.
pub fn find(lines: &[String], line: usize) -> Option<Table> {
    if line >= lines.len() || !is_table_line(&lines[line]) {
        return None;
    }
    let mut first = line;
    while first > 0 && is_table_line(&lines[first - 1]) {
        first -= 1;
    }
    let mut last = line;
    while last + 1 < lines.len() && is_table_line(&lines[last + 1]) {
        last += 1;
    }
    // a table starts at the line above its delimiter row; the lines above
    // that, with pipes too, are not part of it
    let delim = (first + 1..=last).find(|&l| delimiter_row(&lines[l]).is_some())?;
    if line + 1 < delim {
        return None;
    }
    let first = delim - 1;
    let mut aligns = delimiter_row(&lines[delim])?;
    let mut rows: Vec<Vec<String>> = std::iter::once(first)
        .chain(delim + 1..=last)
        .map(|l| split_row(&lines[l]))
        .collect();
    let cols = rows
        .iter()
        .map(Vec::len)
        .chain(std::iter::once(aligns.len()))
        .max()
        .unwrap_or(1)
        .max(1);
    for r in &mut rows {
        r.resize(cols, String::new());
    }
    aligns.resize(cols, Align::None);
    let indent: String = lines[first]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    Some(Table {
        first,
        last,
        indent,
        rows,
        aligns,
    })
}

/// The cell of the caret, at char `col` of line `line`.
pub fn cell_at(table: &Table, line_text: &str, line: usize, col: usize) -> Cell {
    let row = if line <= table.first + 1 {
        0
    } else {
        line - table.first - 1
    };
    let p = pipes(line_text);
    let lead = line_text.chars().take_while(|c| c.is_whitespace()).count();
    let before = p.iter().filter(|&&q| q < col).count();
    let before = if p.first() == Some(&lead) {
        before.saturating_sub(1)
    } else {
        before
    };
    Cell {
        row: row.min(table.rows.len() - 1),
        col: before.min(table.aligns.len() - 1),
    }
}

fn widths(table: &Table) -> Vec<usize> {
    (0..table.aligns.len())
        .map(|c| {
            let cells = table.rows.iter().map(|r| r[c].width()).max().unwrap_or(0);
            let min = match table.aligns[c] {
                Align::Center => 5,
                Align::Left | Align::Right => 4,
                Align::None => 3,
            };
            cells.max(min)
        })
        .collect()
}

fn pad(cell: &str, width: usize, align: Align) -> String {
    let gap = width.saturating_sub(cell.width());
    match align {
        Align::Right => format!("{}{cell}", " ".repeat(gap)),
        Align::Center => format!("{}{cell}{}", " ".repeat(gap / 2), " ".repeat(gap - gap / 2)),
        _ => format!("{cell}{}", " ".repeat(gap)),
    }
}

/// The lines of the table, its columns lined up.
pub fn render(table: &Table) -> Vec<String> {
    let w = widths(table);
    let row = |cells: &[String]| {
        let parts: Vec<String> = cells
            .iter()
            .enumerate()
            .map(|(c, s)| pad(s, w[c], table.aligns[c]))
            .collect();
        format!("{}| {} |", table.indent, parts.join(" | "))
    };
    let delim: Vec<String> = table
        .aligns
        .iter()
        .enumerate()
        .map(|(c, a)| {
            let n = w[c];
            match a {
                Align::None => "-".repeat(n),
                Align::Left => format!(":{}", "-".repeat(n - 1)),
                Align::Right => format!("{}:", "-".repeat(n - 1)),
                Align::Center => format!(":{}:", "-".repeat(n - 2)),
            }
        })
        .collect();
    let mut out = vec![row(&table.rows[0])];
    out.push(format!("{}| {} |", table.indent, delim.join(" | ")));
    for r in &table.rows[1..] {
        out.push(row(r));
    }
    out
}

/// The char range of a cell's text in the rendered table: `(line offset
/// from the table's first line, start char, end char)` within that line.
pub fn cell_span(table: &Table, cell: Cell) -> (usize, usize, usize) {
    let w = widths(table);
    let line = if cell.row == 0 { 0 } else { cell.row + 1 };
    let mut start = table.indent.chars().count() + 2;
    for wc in w.iter().take(cell.col) {
        start += wc + 3;
    }
    let text = &table.rows[cell.row][cell.col];
    let gap = w[cell.col].saturating_sub(text.width());
    let lead = match table.aligns[cell.col] {
        Align::Right => gap,
        Align::Center => gap / 2,
        _ => 0,
    };
    let s = start + lead;
    (line, s, s + text.chars().count())
}

/// Natural order of two cells: numbers by value, the rest without case,
/// empty cells last.
pub fn compare_cells(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.trim(), b.trim());
    match (a.is_empty(), b.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        _ => {}
    }
    match (number(a), number(b)) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(Ordering::Equal),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a
            .to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b)),
    }
}

fn number(s: &str) -> Option<f64> {
    let t = s.trim_end_matches('%').trim();
    let t = t.strip_prefix(['$', '€', '£']).unwrap_or(t);
    if let Ok(v) = t.parse::<f64>() {
        return v.is_finite().then_some(v);
    }
    // thousands separators: 1,234,567.89
    let plain: String = t.chars().filter(|c| *c != ',' && *c != '_').collect();
    (plain.len() < t.len())
        .then(|| plain.parse::<f64>().ok())
        .flatten()
        .filter(|v| v.is_finite())
}

/// A table edit: the new table and the cell the caret goes to.
fn apply(id: i32, mut t: Table, at: Cell) -> Option<(Table, Cell)> {
    let cols = t.aligns.len();
    let mut at = at;
    match id {
        CMD_FORMAT => {}
        CMD_ROW_ABOVE | CMD_ROW_BELOW => {
            // no row goes above the header
            let r = if id == CMD_ROW_ABOVE {
                at.row.max(1)
            } else {
                at.row + 1
            };
            t.rows.insert(r, vec![String::new(); cols]);
            at.row = r;
        }
        CMD_COL_LEFT | CMD_COL_RIGHT => {
            let c = if id == CMD_COL_LEFT {
                at.col
            } else {
                at.col + 1
            };
            for r in &mut t.rows {
                r.insert(c, String::new());
            }
            t.aligns.insert(c, Align::None);
            at.col = c;
        }
        CMD_DELETE_ROW => {
            if at.row == 0 {
                return None;
            }
            t.rows.remove(at.row);
            at.row = at.row.min(t.rows.len() - 1);
        }
        CMD_DELETE_COL => {
            if cols < 2 {
                return None;
            }
            for r in &mut t.rows {
                r.remove(at.col);
            }
            t.aligns.remove(at.col);
            at.col = at.col.min(cols - 2);
        }
        CMD_MOVE_COL_LEFT | CMD_MOVE_COL_RIGHT => {
            let other = if id == CMD_MOVE_COL_LEFT {
                at.col.checked_sub(1)?
            } else {
                Some(at.col + 1).filter(|c| *c < cols)?
            };
            for r in &mut t.rows {
                r.swap(at.col, other);
            }
            t.aligns.swap(at.col, other);
            at.col = other;
        }
        CMD_ALIGN_LEFT => t.aligns[at.col] = Align::Left,
        CMD_ALIGN_CENTER => t.aligns[at.col] = Align::Center,
        CMD_ALIGN_RIGHT => t.aligns[at.col] = Align::Right,
        CMD_SORT_ASC | CMD_SORT_DESC => {
            let c = at.col;
            let body = &mut t.rows[1..];
            body.sort_by(|a, b| {
                let o = compare_cells(&a[c], &b[c]);
                if id == CMD_SORT_DESC {
                    o.reverse()
                } else {
                    o
                }
            });
        }
        _ => return None,
    }
    Some((t, at))
}

/// Puts `table` in place of the document's lines `old_first..=old_last`
/// and selects the text of `cell`.
fn write(doc: &mut Document, old: &Table, table: &Table, cell: Cell) {
    let eol = doc.eol.as_str().to_string();
    let text = render(table).join(&eol);
    let start = doc.line_start(old.first);
    let end = doc.line_end(old.last);
    doc.begin_undo_group();
    if doc.slice(start, end) != text {
        doc.replace_range(start, end, &text);
    }
    doc.end_undo_group();
    let (line, a, b) = cell_span(table, cell);
    let ls = doc.line_start(table.first + line);
    doc.select(ls + a, ls + b);
}

/// The table at the caret and the caret's cell.
pub fn at_caret(doc: &Document) -> Option<(Table, Cell)> {
    let caret = doc.sel.caret;
    let line = doc.line_of(caret);
    let lines = lines_of_near(doc, line);
    let (offset, lines) = lines;
    let mut t = find(&lines, line - offset)?;
    t.first += offset;
    t.last += offset;
    let col = caret - doc.line_start(line);
    let cell = cell_at(&t, &doc.line_text(line), line, col);
    Some((t, cell))
}

/// The lines around `line` that could belong to its table: the run of
/// non-blank lines, so large documents are not copied whole.
fn lines_of_near(doc: &Document, line: usize) -> (usize, Vec<String>) {
    let n = doc.len_lines();
    let mut first = line;
    while first > 0 && is_table_line(&doc.line_text(first - 1)) {
        first -= 1;
    }
    let mut last = line;
    while last + 1 < n && is_table_line(&doc.line_text(last + 1)) {
        last += 1;
    }
    (first, (first..=last).map(|l| doc.line_text(l)).collect())
}

/// Runs a table command on the document. Returns a message when nothing
/// could be done.
pub fn run_on(doc: &mut Document, id: i32) -> Result<(), &'static str> {
    match id {
        CMD_INSERT_TABLE => {
            insert_table(doc);
            return Ok(());
        }
        CMD_FROM_CSV => return from_csv(doc),
        _ => {}
    }
    let (t, at) = at_caret(doc).ok_or("The caret is not in a Markdown table")?;
    let (new, cell) = apply(id, t.clone(), at).ok_or("This cannot be done here")?;
    write(doc, &t, &new, cell);
    Ok(())
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    let tab = app.tab();
    if tab.view.read_only {
        return;
    }
    let result = run_on(&mut tab.doc, id);
    tab.view.reveal_caret = true;
    tab.view.focus = true;
    if let Err(msg) = result {
        app.notify(ctx, msg);
    }
}

fn insert_table(doc: &mut Document) {
    let caret = doc.sel.start();
    let line = doc.line_of(caret);
    let indent: String = doc
        .line_text(line)
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    let t = Table {
        first: 0,
        last: 0,
        indent: indent.clone(),
        rows: vec![
            vec!["Column 1".into(), "Column 2".into()],
            vec![String::new(), String::new()],
        ],
        aligns: vec![Align::None, Align::None],
    };
    let eol = doc.eol.as_str().to_string();
    let lines = render(&t).join(&eol);
    // on a line of its own, after a blank line
    let blank = doc.line_text(line).trim().is_empty();
    let (at, text, first) = if blank {
        (doc.line_start(line), lines, line)
    } else {
        (doc.line_end(line), format!("{eol}{eol}{lines}"), line + 2)
    };
    let end = if blank { doc.line_end(line) } else { at };
    doc.replace_range(at, end, &text);
    let mut t = t;
    t.first = first;
    let (l, a, b) = cell_span(&t, Cell { row: 0, col: 0 });
    let ls = doc.line_start(first + l);
    doc.select(ls + a, ls + b);
}

/// The CSV or TSV selection as a Markdown table, its first row the header.
fn from_csv(doc: &mut Document) -> Result<(), &'static str> {
    if doc.sel.is_empty() {
        return Err("Select the CSV or TSV lines to convert");
    }
    let (s, e) = (doc.sel.start(), doc.sel.end());
    // whole lines
    let s = doc.line_start(doc.line_of(s));
    let e = doc.line_end(doc.line_of(e));
    let text = doc.slice(s, e);
    let delim = crate::csv_view::sniff(&text, None);
    let parsed = crate::csv_view::parse(&text, delim);
    if parsed.values.is_empty() {
        return Err("The selection holds no rows");
    }
    let cols = parsed.cols.max(1);
    let rows: Vec<Vec<String>> = parsed
        .values
        .iter()
        .map(|r| {
            let mut r: Vec<String> = r
                .iter()
                .map(|v| {
                    v.replace('|', "\\|")
                        .replace(['\r', '\n'], " ")
                        .trim()
                        .to_string()
                })
                .collect();
            r.resize(cols, String::new());
            r
        })
        .collect();
    let mut rows = rows;
    if rows.len() == 1 {
        rows.push(vec![String::new(); cols]);
    }
    let t = Table {
        first: doc.line_of(s),
        last: doc.line_of(e),
        indent: String::new(),
        aligns: vec![Align::None; cols],
        rows,
    };
    let out = render(&t).join(doc.eol.as_str());
    doc.replace_range(s, e, &out);
    doc.set_caret(s, false);
    Ok(())
}

/// Tab and Shift+Tab in a Markdown table: the table is lined up and the
/// caret goes to the next or previous cell, its text selected. Tab in the
/// last cell adds a row. Returns false outside a table.
pub fn tab_key(doc: &mut Document, back: bool) -> bool {
    if doc.has_multiple() || doc.line_of(doc.sel.start()) != doc.line_of(doc.sel.end()) {
        return false;
    }
    let Some((t, at)) = at_caret(doc) else {
        return false;
    };
    let cols = t.aligns.len();
    let rows = t.rows.len();
    let mut new = t.clone();
    let next = if back {
        if at.col > 0 {
            Cell {
                row: at.row,
                col: at.col - 1,
            }
        } else if at.row > 0 {
            Cell {
                row: at.row - 1,
                col: cols - 1,
            }
        } else {
            at
        }
    } else if at.col + 1 < cols {
        Cell {
            row: at.row,
            col: at.col + 1,
        }
    } else if at.row + 1 < rows {
        Cell {
            row: at.row + 1,
            col: 0,
        }
    } else {
        new.rows.push(vec![String::new(); cols]);
        Cell { row: rows, col: 0 }
    };
    write(doc, &t, &new, next);
    true
}

/// The Enter key in a table shown live: to the cell below, in a new row
/// after the last one. In an empty last row it leaves the table, and the
/// row goes. False when the caret is not in a table.
pub fn enter_key(doc: &mut Document) -> bool {
    if doc.has_multiple() || doc.line_of(doc.sel.start()) != doc.line_of(doc.sel.end()) {
        return false;
    }
    let Some((t, at)) = at_caret(doc) else {
        return false;
    };
    // before the table, or after its end: a line of its own
    let caret = doc.sel.caret;
    let line = doc.line_of(caret);
    if caret == doc.line_start(line)
        || (caret == doc.line_end(line) && line == t.last && at.row > 0)
    {
        return false;
    }
    let last = at.row + 1 == t.rows.len();
    if last && at.row > 0 && t.rows[at.row].iter().all(String::is_empty) {
        let eol = doc.eol.as_str().to_string();
        let start = doc.line_start(line);
        doc.begin_undo_group();
        doc.replace_range(start, doc.line_end(line), &eol);
        doc.set_caret(start + eol.chars().count(), false);
        doc.end_undo_group();
        return true;
    }
    let mut new = t.clone();
    if last {
        new.rows.push(vec![String::new(); t.aligns.len()]);
    }
    let below = Cell {
        row: at.row + 1,
        col: at.col,
    };
    write(doc, &t, &new, below);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &str) -> Vec<String> {
        s.lines().map(str::to_string).collect()
    }

    fn doc(s: &str) -> Document {
        let mut d = Document::new();
        // the tests write "\n" whatever the platform's line ending is
        d.eol = nex_core::Eol::Unix;
        d.set_text(s);
        d
    }

    #[test]
    fn splits_rows() {
        assert_eq!(split_row("| a | b |"), vec!["a", "b"]);
        assert_eq!(split_row("a | b"), vec!["a", "b"]);
        assert_eq!(split_row("| a \\| x | `c|d` |"), vec!["a \\| x", "`c|d`"]);
        assert_eq!(split_row("| a | |"), vec!["a", ""]);
        assert_eq!(split_row("  |x|"), vec!["x"]);
    }

    #[test]
    fn finds_and_formats() {
        let l = lines("text\n|a|bb|\n|:-|-:|\n|1|2|\n|333|4|\nafter");
        let t = find(&l, 3).unwrap();
        assert_eq!((t.first, t.last), (1, 4));
        assert_eq!(t.aligns, vec![Align::Left, Align::Right]);
        assert_eq!(
            render(&t),
            vec![
                "| a    |   bb |",
                "| :--- | ---: |",
                "| 1    |    2 |",
                "| 333  |    4 |",
            ]
        );
        assert!(find(&l, 0).is_none());
        assert!(find(&lines("a|b\nc|d"), 0).is_none());
    }

    #[test]
    fn wide_characters_line_up() {
        let l = lines("|名前|x|\n|-|-|\n|a|b|");
        let t = find(&l, 0).unwrap();
        let r = render(&t);
        assert_eq!(r[0], "| 名前 | x   |");
        assert_eq!(r[2], "| a    | b   |");
    }

    #[test]
    fn tab_moves_between_cells_and_adds_rows() {
        let mut d = doc("| a | b |\n|---|---|\n| 1 | 2 |\n");
        d.set_caret(2, false); // in "a"
        assert!(tab_key(&mut d, false));
        assert_eq!(d.selected_text(), "b");
        assert!(tab_key(&mut d, false));
        assert_eq!(d.selected_text(), "1");
        assert!(tab_key(&mut d, false));
        assert!(tab_key(&mut d, false)); // past the last cell: a new row
        assert_eq!(d.line_text(3), "|     |     |");
        assert_eq!(d.line_of(d.sel.caret), 3);
        assert!(tab_key(&mut d, true));
        assert_eq!(d.selected_text(), "2");
        let mut plain = doc("no table here");
        assert!(!tab_key(&mut plain, false));
    }

    #[test]
    fn rows_and_columns() {
        let mut d = doc("| a | b |\n|---|---|\n| 1 | 2 |");
        d.set_caret(d.line_start(2) + 2, false);
        run_on(&mut d, CMD_COL_RIGHT).unwrap();
        assert_eq!(d.line_text(0), "| a   |     | b   |");
        run_on(&mut d, CMD_DELETE_COL).unwrap();
        assert_eq!(d.line_text(0), "| a   | b   |");
        run_on(&mut d, CMD_ROW_ABOVE).unwrap();
        assert_eq!(d.len_lines(), 4);
        assert_eq!(d.line_text(2), "|     |     |");
        run_on(&mut d, CMD_DELETE_ROW).unwrap();
        assert_eq!(d.text(), "| a   | b   |\n| --- | --- |\n| 1   | 2   |");
        // the header row stays
        d.set_caret(1, false);
        assert!(run_on(&mut d, CMD_DELETE_ROW).is_err());
        run_on(&mut d, CMD_MOVE_COL_RIGHT).unwrap();
        assert_eq!(d.line_text(0), "| b   | a   |");
        run_on(&mut d, CMD_ALIGN_CENTER).unwrap();
        assert_eq!(d.line_text(1), "| --- | :---: |");
    }

    #[test]
    fn sorts_by_column() {
        let mut d = doc("| n | name |\n|---|---|\n| 10 | b |\n| 9 | a |\n| | c |\n| 100 | D |");
        d.set_caret(2, false);
        run_on(&mut d, CMD_SORT_ASC).unwrap();
        let col: Vec<String> = (2..6)
            .map(|l| split_row(&d.line_text(l))[0].clone())
            .collect();
        assert_eq!(col, vec!["9", "10", "100", ""]);
        d.set_caret(d.line_start(0) + 7, false);
        run_on(&mut d, CMD_SORT_DESC).unwrap();
        let col: Vec<String> = (2..6)
            .map(|l| split_row(&d.line_text(l))[1].clone())
            .collect();
        assert_eq!(col, vec!["D", "c", "b", "a"]);
    }

    #[test]
    fn converts_csv_and_inserts_tables() {
        let mut d = doc("name,qty\n\"Smith, J\",3\nx|y,4");
        d.select_all();
        run_on(&mut d, CMD_FROM_CSV).unwrap();
        assert_eq!(
            d.text(),
            "| name     | qty |\n| -------- | --- |\n| Smith, J | 3   |\n| x\\|y     | 4   |"
        );
        let mut d = doc("intro");
        d.set_caret(5, false);
        run_on(&mut d, CMD_INSERT_TABLE).unwrap();
        assert_eq!(
            d.text(),
            "intro\n\n| Column 1 | Column 2 |\n| -------- | -------- |\n|          |          |"
        );
        assert_eq!(d.selected_text(), "Column 1");
    }
}
