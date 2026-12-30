//! Pivot tables of the CSV table: its rows grouped by the values of some
//! columns, with a sum, a count or an average of others.

use super::formula::show_number;
use super::Rows;
use crate::theme::Theme;
use egui::{Align, Layout, RichText, Ui};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// More groups than these are not shown.
const MAX_ROWS: usize = 100_000;
const MAX_COLS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Sum {
    #[default]
    Total,
    Count,
    Average,
    Smallest,
    Largest,
    Different,
}

impl Sum {
    pub const ALL: [Sum; 6] = [
        Sum::Total,
        Sum::Count,
        Sum::Average,
        Sum::Smallest,
        Sum::Largest,
        Sum::Different,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Sum::Total => "Sum",
            Sum::Count => "Count",
            Sum::Average => "Average",
            Sum::Smallest => "Smallest",
            Sum::Largest => "Largest",
            Sum::Different => "Different values",
        }
    }
}

/// How dates such as `2026-12-24` are grouped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum By {
    #[default]
    Value,
    Year,
    Quarter,
    Month,
}

impl By {
    const ALL: [By; 4] = [By::Value, By::Year, By::Quarter, By::Month];

    fn label(self) -> &'static str {
        match self {
            By::Value => "each value",
            By::Year => "year",
            By::Quarter => "quarter",
            By::Month => "month",
        }
    }

    fn of(self, text: &str) -> String {
        let t = text.trim();
        if self == By::Value || !is_date(t) {
            return t.to_string();
        }
        match self {
            By::Year => t[..4].to_string(),
            By::Month => t[..7].to_string(),
            _ => {
                let month: u32 = t[5..7].parse().unwrap_or(1);
                format!("{} Q{}", &t[..4], (month.max(1) - 1) / 3 + 1)
            }
        }
    }
}

pub fn is_date(t: &str) -> bool {
    let b = t.as_bytes();
    b.len() >= 10
        && b[..10].iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        })
        && b.get(10).is_none_or(|c| matches!(c, b' ' | b'T'))
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Field {
    pub col: usize,
    pub by: By,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pivot {
    pub rows: Vec<Field>,
    pub cols: Vec<Field>,
    pub values: Vec<(usize, Sum)>,
    pub totals: bool,
}

impl Default for Pivot {
    fn default() -> Self {
        Pivot {
            rows: Vec::new(),
            cols: Vec::new(),
            values: Vec::new(),
            totals: true,
        }
    }
}

/// The numbers of a group.
#[derive(Default, Clone)]
struct Group<'a> {
    sum: f64,
    numbers: usize,
    filled: usize,
    min: Option<f64>,
    max: Option<f64>,
    different: BTreeSet<&'a str>,
}

impl<'a> Group<'a> {
    fn add(&mut self, text: &'a str, number: Option<f64>, what: Sum) {
        if text.trim().is_empty() {
            return;
        }
        self.filled += 1;
        if what == Sum::Different {
            self.different.insert(text.trim());
        }
        if let Some(n) = number {
            self.numbers += 1;
            self.sum += n;
            self.min = Some(self.min.map_or(n, |m| m.min(n)));
            self.max = Some(self.max.map_or(n, |m| m.max(n)));
        }
    }

    fn value(&self, what: Sum) -> Option<f64> {
        let any = self.numbers > 0;
        match what {
            Sum::Total => any.then_some(self.sum),
            Sum::Count => Some(self.filled as f64),
            Sum::Average => any.then_some(self.sum / self.numbers as f64),
            Sum::Smallest => self.min,
            Sum::Largest => self.max,
            Sum::Different => Some(self.different.len() as f64),
        }
    }
}

/// Numbers in their order, then texts, then what is empty.
type Key = Vec<(u8, u64, String, String)>;

fn key_part(text: String, number: Option<f64>) -> (u8, u64, String, String) {
    match number {
        _ if text.is_empty() => (2, 0, String::new(), text),
        Some(n) => {
            // as an unsigned number in the same order
            let bits = n.to_bits();
            let order = if n < 0.0 { !bits } else { bits | 1 << 63 };
            (0, order, String::new(), text)
        }
        None => (1, 0, text.to_lowercase(), text),
    }
}

/// A finished pivot table.
#[derive(Default)]
pub struct Table {
    pub header: Vec<String>,
    pub cells: Vec<Vec<(String, Option<f64>)>>,
    /// The columns that name the groups.
    pub names: usize,
    /// The last row and the last columns are totals.
    pub total_row: bool,
    pub total_cols: usize,
    pub note: Option<String>,
}

impl Rows for Table {
    fn columns(&self) -> usize {
        self.header.len() - self.total_cols
    }

    fn name(&self, c: usize) -> String {
        self.header[c].clone()
    }

    fn len(&self) -> usize {
        self.cells.len() - usize::from(self.total_row)
    }

    fn text(&self, r: usize, c: usize) -> &str {
        &self.cells[r][c].0
    }

    fn number(&self, r: usize, c: usize) -> Option<f64> {
        if c < self.names {
            None
        } else {
            self.cells[r][c].1
        }
    }
}

impl Table {
    pub fn lines(&self) -> Vec<Vec<String>> {
        let rows = self.cells.iter();
        std::iter::once(self.header.clone())
            .chain(rows.map(|r| r.iter().map(|c| c.0.clone()).collect()))
            .collect()
    }
}

impl Pivot {
    /// The first column whose texts repeat, or the months of dates, and the
    /// sum of the first with numbers.
    pub fn guess(data: &dyn Rows) -> Pivot {
        let numbers = super::number_columns(data);
        let texts: Vec<usize> = (0..data.columns())
            .filter(|c| !numbers.contains(c))
            .collect();
        let rows = data.len().min(1000);
        let different = |c: usize| {
            let all: BTreeSet<&str> = (0..rows).map(|r| data.text(r, c)).collect();
            all.len()
        };
        let dates = |c: usize| rows > 0 && (0..rows).all(|r| is_date(data.text(r, c)));
        let repeats = texts.iter().copied().find(|c| different(*c) * 2 <= rows);
        let first = repeats.or(texts.first().copied());
        let by = match first {
            Some(c) if dates(c) && different(c) > 12 => By::Month,
            _ => By::Value,
        };
        let value = match numbers.iter().find(|n| Some(**n) != first) {
            Some(n) => (*n, Sum::Total),
            None => (first.unwrap_or(0), Sum::Count),
        };
        Pivot {
            rows: vec![Field {
                col: first.unwrap_or(0),
                by,
            }],
            values: if data.columns() == 0 {
                Vec::new()
            } else {
                vec![value]
            },
            ..Default::default()
        }
    }

    /// After columns of the table moved: `to` tells where each is now.
    pub fn moved(&mut self, to: &dyn Fn(usize) -> Option<usize>) {
        for list in [&mut self.rows, &mut self.cols] {
            list.retain_mut(|f| to(f.col).map(|c| f.col = c).is_some());
        }
        self.values
            .retain_mut(|(c, _)| to(*c).map(|n| *c = n).is_some());
    }

    /// Leaves out the columns that the table does not have.
    pub fn fit(&mut self, columns: usize) {
        self.moved(&|c| (c < columns).then_some(c));
    }

    pub fn work_out(&self, data: &dyn Rows, comma: bool) -> Table {
        let mut out = Table::default();
        if self.values.is_empty() || (self.rows.is_empty() && self.cols.is_empty()) {
            return out;
        }
        let key = |r: usize, fields: &[Field]| -> Key {
            fields
                .iter()
                .map(|f| {
                    let text = f.by.of(data.text(r, f.col));
                    let number = match f.by {
                        By::Value => data.number(r, f.col),
                        _ => None,
                    };
                    key_part(text, number)
                })
                .collect()
        };
        // the groups in order, each with its place
        let mut rows: BTreeMap<Key, usize> = BTreeMap::new();
        let mut cols: BTreeMap<Key, usize> = BTreeMap::new();
        let mut places = Vec::with_capacity(data.len());
        for r in 0..data.len() {
            let n = rows.len();
            let row = *rows.entry(key(r, &self.rows)).or_insert(n);
            let n = cols.len();
            let col = *cols.entry(key(r, &self.cols)).or_insert(n);
            places.push((row, col));
        }
        if rows.len() > MAX_ROWS || cols.len() > MAX_COLS {
            out.note = Some(format!(
                "{} rows and {} columns are too many to show. Choose columns with fewer different values.",
                rows.len(),
                cols.len()
            ));
            return out;
        }
        let new = || vec![Group::default(); self.values.len()];
        let mut groups: HashMap<(usize, usize), Vec<Group>> = HashMap::new();
        let mut of_rows = vec![new(); rows.len()];
        let mut of_cols = vec![new(); cols.len()];
        let mut of_all = new();
        for (r, at) in places.iter().enumerate() {
            let group = groups.entry(*at).or_insert_with(new);
            for (i, (c, what)) in self.values.iter().enumerate() {
                let (text, number) = (data.text(r, *c), data.number(r, *c));
                group[i].add(text, number, *what);
                if self.totals {
                    of_rows[at.0][i].add(text, number, *what);
                    of_cols[at.1][i].add(text, number, *what);
                    of_all[i].add(text, number, *what);
                }
            }
        }

        let title = |f: &Field| match f.by {
            By::Value => data.name(f.col),
            by => format!("{} ({})", data.name(f.col), by.label()),
        };
        let shown = |k: &Key| {
            let parts: Vec<&str> = k
                .iter()
                .map(|p| if p.3.is_empty() { "(empty)" } else { &p.3 })
                .collect();
            parts.join(" · ")
        };
        let value_name =
            |(c, what): &(usize, Sum)| format!("{} of {}", what.label(), data.name(*c));
        out.header = self.rows.iter().map(title).collect();
        if self.rows.is_empty() {
            out.header.push(String::new());
        }
        out.names = out.header.len();
        let across = !self.cols.is_empty();
        for k in cols.keys() {
            for v in &self.values {
                out.header.push(match (across, self.values.len()) {
                    (false, _) => value_name(v),
                    (true, 1) => shown(k),
                    (true, _) => format!("{} · {}", shown(k), value_name(v)),
                });
            }
        }
        let sums = self.totals && across && cols.len() > 1;
        if sums {
            for v in &self.values {
                out.header.push(match self.values.len() {
                    1 => crate::native_lang::ui("Total").into_owned(),
                    _ => crate::said!("Total · {}", value_name(v)),
                });
            }
            out.total_cols = self.values.len();
        }
        let cells = |g: Option<&Vec<Group>>| -> Vec<(String, Option<f64>)> {
            self.values
                .iter()
                .enumerate()
                .map(|(i, (_, what))| {
                    let v = g.and_then(|g| g[i].value(*what));
                    (v.map_or(String::new(), |v| show_number(v, comma)), v)
                })
                .collect()
        };
        for (k, r) in &rows {
            let mut line: Vec<(String, Option<f64>)> = k
                .iter()
                .map(|p| {
                    let t = if p.3.is_empty() { "(empty)" } else { &p.3 };
                    (t.to_string(), None)
                })
                .collect();
            if line.is_empty() {
                line.push((
                    self.values
                        .iter()
                        .map(value_name)
                        .collect::<Vec<_>>()
                        .join(", "),
                    None,
                ));
            }
            for c in cols.values() {
                line.extend(cells(groups.get(&(*r, *c))));
            }
            if sums {
                line.extend(cells(Some(&of_rows[*r])));
            }
            out.cells.push(line);
        }
        if self.totals && rows.len() > 1 {
            let mut line = vec![(String::new(), None); out.names];
            line[0].0 = crate::native_lang::ui("Total").into_owned();
            for c in cols.values() {
                line.extend(cells(Some(&of_cols[*c])));
            }
            if sums {
                line.extend(cells(Some(&of_all)));
            }
            out.cells.push(line);
            out.total_row = true;
        }
        out
    }

    /// What is grouped and summed.
    pub fn controls(&mut self, ui: &mut Ui, data: &dyn Rows) {
        let names: Vec<String> = (0..data.columns()).map(|c| data.name(c)).collect();
        let dated: Vec<bool> = (0..data.columns())
            .map(|c| {
                let mut filled = (0..data.len().min(200))
                    .map(|r| data.text(r, c).trim())
                    .filter(|t| !t.is_empty())
                    .peekable();
                filled.peek().is_some() && filled.all(is_date)
            })
            .collect();
        let name = |c: usize| short(names.get(c).map_or("", String::as_str));
        egui::Grid::new("csv_pivot_fields")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                for (what, list) in [("Rows:", &mut self.rows), ("Columns:", &mut self.cols)] {
                    ui.label(what);
                    ui.horizontal_wrapped(|ui| {
                        let mut gone = None;
                        for (i, f) in list.iter_mut().enumerate() {
                            egui::ComboBox::from_id_salt((what, i))
                                .selected_text(name(f.col))
                                .show_ui(ui, |ui| {
                                    for c in 0..names.len() {
                                        if ui.selectable_label(f.col == c, name(c)).clicked() {
                                            *f = Field {
                                                col: c,
                                                by: By::Value,
                                            };
                                        }
                                    }
                                });
                            if dated.get(f.col) == Some(&true) {
                                ui.label("by");
                                egui::ComboBox::from_id_salt((what, i, "by"))
                                    .selected_text(f.by.label())
                                    .width(80.0)
                                    .show_ui(ui, |ui| {
                                        for by in By::ALL {
                                            ui.selectable_value(&mut f.by, by, by.label());
                                        }
                                    });
                            }
                            if remove(ui, &crate::said!("Remove {} from {what}", name(f.col))) {
                                gone = Some(i);
                            }
                            ui.add_space(6.0);
                        }
                        if let Some(i) = gone {
                            list.remove(i);
                        }
                        add_menu(ui, &crate::said!("Add to {what}"), &names, |col| {
                            list.push(Field { col, by: By::Value });
                        });
                    });
                    ui.end_row();
                }
                ui.label("Values:");
                ui.horizontal_wrapped(|ui| {
                    let mut gone = None;
                    for (i, (col, what)) in self.values.iter_mut().enumerate() {
                        egui::ComboBox::from_id_salt(("values", i, "sum"))
                            .selected_text(what.label())
                            .show_ui(ui, |ui| {
                                for s in Sum::ALL {
                                    ui.selectable_value(what, s, s.label());
                                }
                            });
                        ui.label("of");
                        egui::ComboBox::from_id_salt(("values", i))
                            .selected_text(name(*col))
                            .show_ui(ui, |ui| {
                                for c in 0..names.len() {
                                    ui.selectable_value(col, c, name(c));
                                }
                            });
                        if remove(ui, &format!("Remove {} from Values", name(*col))) {
                            gone = Some(i);
                        }
                        ui.add_space(6.0);
                    }
                    if let Some(i) = gone {
                        self.values.remove(i);
                    }
                    let numbers = super::number_columns(data);
                    add_menu(ui, "Add to Values", &names, |col| {
                        let number = numbers.contains(&col);
                        self.values
                            .push((col, if number { Sum::Total } else { Sum::Count }));
                    });
                });
                ui.end_row();
            });
    }
}

/// A name that fits on a button.
pub fn short(name: &str) -> String {
    let one: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if one.chars().count() > 32 {
        one.chars().take(31).chain(['…']).collect()
    } else {
        one
    }
}

fn remove(ui: &mut Ui, name: &str) -> bool {
    let resp = ui.small_button("×").on_hover_text("Remove");
    crate::a11y::button(&resp, name);
    resp.clicked()
}

fn add_menu(ui: &mut Ui, title: &str, names: &[String], mut add: impl FnMut(usize)) {
    use crate::scroll_menu::UiExt;
    let resp = ui
        .scroll_menu_button("+", |ui| {
            for (c, n) in names.iter().enumerate() {
                if ui.button(short(n)).clicked() {
                    add(c);
                    ui.close();
                }
            }
        })
        .response;
    crate::a11y::button(&resp, title.trim_end_matches(':'));
}

impl Table {
    pub fn show(&self, ui: &mut Ui, t: &Theme) {
        use egui_extras::{Column, TableBuilder};
        let height = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
        let font = egui::TextStyle::Body.resolve(ui.style());
        let digit = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
        let ui_height = ui.available_height();
        let rows = self.cells.len();
        let columns = self.header.len();
        let first_total = columns - self.total_cols;
        egui::ScrollArea::horizontal()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut tb = TableBuilder::new(ui)
                    .id_salt("csv_pivot")
                    .striped(true)
                    .auto_shrink([false, false])
                    .min_scrolled_height(0.0)
                    .max_scroll_height((ui_height - height - 14.0).max(40.0))
                    .cell_layout(Layout::left_to_right(Align::Center));
                for c in 0..columns {
                    let long = self
                        .cells
                        .iter()
                        .take(200)
                        .map(|r| r[c].0.chars().count())
                        .chain([self.header[c].chars().count() + 1])
                        .max()
                        .unwrap_or(0);
                    let w = (long as f32 * digit + 14.0).clamp(60.0, 260.0);
                    tb = tb.column(Column::initial(w).at_least(40.0).clip(true).resizable(true));
                }
                let layout = |c: usize| match c < self.names {
                    true => Layout::left_to_right(Align::Center),
                    false => Layout::right_to_left(Align::Center),
                };
                tb.header(height, |mut h| {
                    for (c, name) in self.header.iter().enumerate() {
                        h.col(|ui| {
                            ui.with_layout(layout(c), |ui| {
                                ui.label(RichText::new(name).strong())
                                    .on_hover_text(name.as_str());
                            });
                        });
                    }
                })
                .body(|body| {
                    body.rows(height, rows, |mut row| {
                        let r = row.index();
                        let total = self.total_row && r + 1 == rows;
                        for (c, (text, _)) in self.cells[r].iter().enumerate() {
                            row.col(|ui| {
                                let mut text = RichText::new(text).color(t.text);
                                if total || c >= first_total {
                                    text = text.strong();
                                }
                                ui.with_layout(layout(c), |ui| ui.label(text));
                            });
                        }
                    });
                });
            });
    }
}
