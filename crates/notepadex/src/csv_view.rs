//! Beyond Notepad++: View > CSV Table View. The active CSV or TSV file as
//! a grid beside the editor: columns sorted by a click on their header,
//! rows filtered, cells edited in place (the document follows), and a
//! click on a cell takes the editor's caret there.

use crate::app::App;
use egui::{RichText, Ui};
use std::ops::Range;

pub const CMD_TABLE_VIEW: i32 = 905_300;
pub const TITLE: &str = "CSV Table View";

pub fn handles(id: i32) -> bool {
    id == CMD_TABLE_VIEW
}

/// The fields of a CSV text: each record's char range (without its line
/// ending), each field's char range and its value, quotes removed.
#[derive(Debug, Default, Clone)]
pub struct Parsed {
    pub records: Vec<Range<usize>>,
    pub fields: Vec<Vec<Range<usize>>>,
    pub values: Vec<Vec<String>>,
    /// The most fields of a record.
    pub cols: usize,
}

/// Parses `text` as RFC 4180 CSV with `delim` between fields: quoted
/// fields may hold the delimiter, line breaks and doubled quotes. Blank
/// lines are not records.
pub fn parse(text: &str, delim: char) -> Parsed {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut out = Parsed::default();
    let mut i = 0;
    let end_of_field = |c: char| c == delim || c == '\n' || c == '\r';
    while i < n {
        let start = i;
        let mut fields = Vec::new();
        let mut values = Vec::new();
        loop {
            let f = i;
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
        if end > start {
            out.cols = out.cols.max(fields.len());
            out.records.push(start..end);
            out.fields.push(fields);
            out.values.push(values);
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
    extension(app, index).is_some_and(|e| matches!(e.as_str(), "csv" | "tsv" | "tab" | "psv"))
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

/// The parsed document and the order of its rows, kept until the
/// document, the sort or the filter change.
struct Cache {
    key: (u64, u64, char),
    delim: char,
    parsed: Parsed,
    order_key: (Option<(usize, bool)>, String, bool),
    order: Vec<usize>,
}

/// The cell being edited: its record, field and text.
struct Editing {
    record: usize,
    field: usize,
    text: String,
    focus: bool,
}

pub struct TableView {
    /// The tab shown: the sort and the delimiter are kept per file.
    tab: Option<u64>,
    delim: Delim,
    header: bool,
    /// The column sorted by, ascending or not.
    sort: Option<(usize, bool)>,
    filter: String,
    cache: Option<Cache>,
    editing: Option<Editing>,
}

impl Default for TableView {
    fn default() -> Self {
        TableView {
            tab: None,
            delim: Delim::Auto,
            header: true,
            sort: None,
            filter: String::new(),
            cache: None,
            editing: None,
        }
    }
}

/// The records shown in order: the header (if any) left out, those
/// without `filter` left out, sorted by `sort`.
pub fn row_order(
    values: &[Vec<String>],
    header: bool,
    sort: Option<(usize, bool)>,
    filter: &str,
) -> Vec<usize> {
    let skip = usize::from(header && !values.is_empty());
    let needle = filter.to_lowercase();
    let mut order: Vec<usize> = (skip..values.len())
        .filter(|&r| {
            needle.is_empty() || values[r].iter().any(|v| v.to_lowercase().contains(&needle))
        })
        .collect();
    if let Some((col, asc)) = sort {
        let empty = String::new();
        order.sort_by(|&a, &b| {
            let va = values[a].get(col).unwrap_or(&empty);
            let vb = values[b].get(col).unwrap_or(&empty);
            let o = crate::md_table::compare_cells(va, vb);
            if asc {
                o
            } else {
                o.reverse()
            }
        });
    }
    order
}

/// The text with its records in `order` (the header first): each
/// record's own text kept, the line ending of the document between them.
pub fn reorder(text: &str, parsed: &Parsed, header: bool, order: &[usize], eol: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let rec = |r: usize| chars[parsed.records[r].clone()].iter().collect::<String>();
    let mut lines: Vec<String> = Vec::new();
    if header && !parsed.records.is_empty() {
        lines.push(rec(0));
    }
    let shown: std::collections::HashSet<usize> = order.iter().copied().collect();
    lines.extend(order.iter().map(|&r| rec(r)));
    // rows the filter hides keep their place after the others
    let skip = usize::from(header);
    lines.extend(
        (skip..parsed.records.len())
            .filter(|r| !shown.contains(r))
            .map(rec),
    );
    let mut out = lines.join(eol);
    if text.ends_with('\n') || text.ends_with('\r') {
        out.push_str(eol);
    }
    out
}

pub fn panel_ui(app: &mut App, ui: &mut Ui) {
    let index = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    let tab_id = app.tabs[index].id;
    if app.table_view.tab != Some(tab_id) {
        let keep = std::mem::take(&mut app.table_view.cache);
        app.table_view = TableView {
            tab: Some(tab_id),
            cache: keep,
            ..Default::default()
        };
    }
    let table_file = is_table(app, index);
    // the bar: the delimiter, the header row, the filter
    let mut sort_to_file = false;
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let tv = &mut app.table_view;
                ui.label("Delimiter:");
                egui::ComboBox::from_id_salt("csv_delim")
                    .selected_text(tv.delim.label())
                    .show_ui(ui, |ui| {
                        for d in Delim::ALL {
                            ui.selectable_value(&mut tv.delim, d, d.label());
                        }
                    });
                ui.checkbox(&mut tv.header, "First row is header");
                ui.label("Filter:");
                ui.add(egui::TextEdit::singleline(&mut tv.filter).desired_width(120.0));
                let sorted = tv.sort.is_some();
                if ui
                    .add_enabled(sorted, egui::Button::new("Apply Sort to File"))
                    .on_hover_text("Reorder the rows of the document as they are shown")
                    .clicked()
                {
                    sort_to_file = true;
                }
                if ui
                    .add_enabled(sorted, egui::Button::new("Unsort"))
                    .clicked()
                {
                    tv.sort = None;
                }
            });
        });
    if !table_file && app.table_view.delim == Delim::Auto {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.label(
                "Open a CSV or TSV file to see it as a table here, or pick its delimiter above.",
            );
        });
        return;
    }
    // parse once per revision
    let doc = &app.tabs[index].doc;
    let revision = doc.revision();
    let ext = extension(app, index);
    let want = app.table_view.delim.char().unwrap_or('\0');
    let stale = app
        .table_view
        .cache
        .as_ref()
        .is_none_or(|c| c.key != (tab_id, revision, want));
    if stale {
        let text = doc.text();
        let delim = app
            .table_view
            .delim
            .char()
            .unwrap_or_else(|| sniff(&text, ext.as_deref()));
        let parsed = parse(&text, delim);
        app.table_view.cache = Some(Cache {
            key: (tab_id, revision, want),
            delim,
            parsed,
            order_key: (None, "\u{0}".into(), false),
            order: Vec::new(),
        });
    }
    let tv = &mut app.table_view;
    let cache = tv.cache.as_mut().expect("parsed");
    let order_key = (tv.sort, tv.filter.clone(), tv.header);
    if cache.order_key != order_key {
        cache.order = row_order(&cache.parsed.values, tv.header, tv.sort, &tv.filter);
        cache.order_key = order_key;
    }
    let delim = cache.delim;
    if sort_to_file {
        let tab = &mut app.tabs[index];
        if !tab.view.read_only {
            let doc = &mut tab.doc;
            let text = doc.text();
            let eol = doc.eol.as_str();
            let new = reorder(&text, &cache.parsed, tv.header, &cache.order, eol);
            if new != text {
                let len = doc.len_chars();
                doc.replace_range(0, len, &new);
                doc.set_caret(0, false);
            }
            tv.sort = None;
        }
        return;
    }
    let parsed = &cache.parsed;
    let cols = parsed.cols.max(1);
    let header = tv.header && !parsed.values.is_empty();
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        let rows = parsed.values.len() - usize::from(header);
        let shown = cache.order.len();
        let mut s = format!(
            "{rows} rows × {cols} columns, separated by {}",
            match delim {
                '\t' => "tabs".to_string(),
                d => format!("\"{d}\""),
            }
        );
        if shown != rows {
            s.push_str(&format!(" · {shown} shown"));
        }
        ui.label(RichText::new(s).weak());
    });
    let mut goto: Option<usize> = None;
    let mut commit: Option<(usize, usize, String)> = None;
    let mut start_edit: Option<(usize, usize)> = None;
    let mut sort_click: Option<usize> = None;
    let row_h = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
    let order = &cache.order;
    let editing = &mut tv.editing;
    let sort = tv.sort;
    egui::ScrollArea::horizontal()
        .id_salt(("csv_table_h", tab_id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            use egui_extras::{Column, TableBuilder};
            let mut tb = TableBuilder::new(ui)
                .id_salt(("csv_table", tab_id, cols))
                .striped(true)
                .resizable(true)
                .auto_shrink([false, false])
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(Column::auto().at_least(36.0));
            for _ in 0..cols {
                tb = tb.column(Column::initial(120.0).at_least(40.0).clip(true));
            }
            tb.header(row_h, |mut h| {
                h.col(|ui| {
                    ui.label(RichText::new("#").strong());
                });
                for c in 0..cols {
                    h.col(|ui| {
                        let name = if header {
                            parsed.values[0].get(c).cloned().unwrap_or_default()
                        } else {
                            column_name(c)
                        };
                        let arrow = match sort {
                            Some((sc, true)) if sc == c => " ▲",
                            Some((sc, false)) if sc == c => " ▼",
                            _ => "",
                        };
                        let resp = ui
                            .add(
                                egui::Label::new(RichText::new(format!("{name}{arrow}")).strong())
                                    .sense(egui::Sense::click())
                                    .truncate(),
                            )
                            .on_hover_text("Click to sort by this column");
                        if resp.clicked() {
                            sort_click = Some(c);
                        }
                    });
                }
            })
            .body(|body| {
                body.rows(row_h, order.len(), |mut row| {
                    let r = order[row.index()];
                    row.col(|ui| {
                        ui.label(RichText::new((r + 1).to_string()).weak());
                    });
                    for c in 0..cols {
                        row.col(|ui| {
                            let is_editing = editing
                                .as_ref()
                                .is_some_and(|e| e.record == r && e.field == c);
                            if is_editing {
                                let e = editing.as_mut().expect("editing");
                                let resp = ui.add(
                                    egui::TextEdit::singleline(&mut e.text)
                                        .desired_width(f32::INFINITY),
                                );
                                if e.focus {
                                    resp.request_focus();
                                    e.focus = false;
                                }
                                let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                                if esc {
                                    *editing = None;
                                } else if resp.lost_focus() {
                                    commit = Some((r, c, e.text.clone()));
                                }
                                return;
                            }
                            let v = parsed.values[r].get(c).map_or("", String::as_str);
                            let shown = v.replace(['\r', '\n'], " ");
                            let resp = ui.add(
                                egui::Label::new(shown)
                                    .sense(egui::Sense::click())
                                    .truncate(),
                            );
                            if resp.double_clicked() {
                                start_edit = Some((r, c));
                            } else if resp.clicked() {
                                let f = parsed.fields[r]
                                    .get(c)
                                    .map_or(parsed.records[r].end, |f| f.start);
                                goto = Some(f);
                            }
                        });
                    }
                });
            });
        });
    if let Some(c) = sort_click {
        tv.sort = match tv.sort {
            Some((sc, true)) if sc == c => Some((c, false)),
            Some((sc, false)) if sc == c => None,
            _ => Some((c, true)),
        };
    }
    if let Some((r, c)) = start_edit {
        let text = parsed.values[r].get(c).cloned().unwrap_or_default();
        tv.editing = Some(Editing {
            record: r,
            field: c,
            text,
            focus: true,
        });
    }
    if let Some((r, c, text)) = commit {
        tv.editing = None;
        let old = parsed.values[r].get(c).cloned();
        let field = parsed.fields[r].get(c).cloned();
        let rec_end = parsed.records[r].end;
        let have = parsed.fields[r].len();
        let tab = &mut app.tabs[index];
        if old.as_deref() != Some(text.as_str()) && !tab.view.read_only {
            let doc = &mut tab.doc;
            match field {
                Some(f) => doc.replace_range(f.start, f.end, &escape(&text, delim)),
                None => {
                    // a short record gains the fields up to this one
                    let pad: String = std::iter::repeat_n(delim, c + 1 - have).collect();
                    doc.replace_range(rec_end, rec_end, &format!("{pad}{}", escape(&text, delim)));
                }
            }
        }
    }
    if let Some(pos) = goto {
        let tab = &mut app.tabs[index];
        tab.doc.set_caret(pos.min(tab.doc.len_chars()), false);
        tab.view.reveal_caret = true;
    }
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
        let o = row_order(&p.values, true, Some((1, true)), "");
        assert_eq!(o, vec![2, 1, 3]);
        let o = row_order(&p.values, true, Some((0, false)), "");
        assert_eq!(o, vec![3, 1, 2]);
        assert_eq!(row_order(&p.values, true, None, "A"), vec![2]);
        assert_eq!(row_order(&p.values, false, None, ""), vec![0, 1, 2, 3]);
        let o = row_order(&p.values, true, Some((1, true)), "");
        assert_eq!(
            reorder(text, &p, true, &o, "\n"),
            "name,n\na,9\nb,10\nc,100\n"
        );
        // hidden rows follow the shown ones
        let o = row_order(&p.values, true, Some((1, false)), "c");
        assert_eq!(
            reorder(text, &p, true, &o, "\n"),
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
    fn table_renders_without_panic() {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            use egui_extras::{Column, TableBuilder};
            TableBuilder::new(ui)
                .column(Column::auto())
                .columns(Column::initial(100.0), 2)
                .header(20.0, |mut h| {
                    h.col(|ui| {
                        ui.label("#");
                    });
                })
                .body(|body| {
                    body.rows(18.0, 3, |mut row| {
                        row.col(|ui| {
                            ui.label("x");
                        });
                    });
                });
        });
        out.textures_delta.clear();
    }
}
