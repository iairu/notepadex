//! The tabs of results: their rows in a grid, sorted and filtered.

use egui::{RichText, Ui};
use nex_db::{sql, Kind, ResultSet, Value};
use std::cmp::Ordering;

/// Rows of a table shown at a time.
pub const PAGE: usize = 200;

/// The table a tab browses.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Browse {
    pub schema: String,
    pub table: String,
    /// SQL after WHERE.
    pub filter: String,
    /// The filter as it is typed.
    pub typed: String,
    /// The column sorted by, ascending or not.
    pub sort: Option<(String, bool)>,
    /// The primary key: pages need an order.
    pub key: Vec<String>,
    pub page: usize,
}

impl Browse {
    /// The query of the page shown (one row more, to know if there are
    /// others), or of every row.
    pub fn query(&self, kind: Kind, all: bool) -> Result<String, String> {
        let mut q = format!(
            "SELECT * FROM {}",
            sql::quote_table(&self.schema, &self.table, kind)
        );
        let filter = self.filter.trim().trim_end_matches(';');
        if !filter.is_empty() {
            // on lines of its own: it may end in a comment
            q.push_str(&format!("\nWHERE (\n{filter}\n)"));
        }
        let quote = |c: &String| sql::quote_name(c, kind);
        let mut order: Vec<String> = Vec::new();
        if let Some((c, up)) = &self.sort {
            order.push(format!("{}{}", quote(c), if *up { "" } else { " DESC" }));
        }
        order.extend(
            self.key
                .iter()
                .filter(|k| self.sort.as_ref().is_none_or(|(c, _)| c != *k))
                .map(quote),
        );
        if !order.is_empty() {
            q.push_str(&format!("\nORDER BY {}", order.join(", ")));
        }
        if !all {
            q.push_str(&format!("\nLIMIT {}", PAGE + 1));
            if self.page > 0 {
                q.push_str(&format!(" OFFSET {}", self.page * PAGE));
            }
        }
        // a filter that closes the bracket and goes on is not a filter
        if sql::split(&q, kind).len() != 1 {
            return Err("The filter must be a single condition.".into());
        }
        Ok(q)
    }
}

pub struct Tab {
    pub id: u64,
    pub title: String,
    /// The connection it is from: the id, and its dialect.
    pub conn: String,
    pub kind: Kind,
    /// The statement, for the tooltip.
    pub sql: String,
    pub browse: Option<Browse>,
    pub set: ResultSet,
    pub seconds: f32,
    /// Its rows are on their way.
    pub busy: bool,
    pub error: Option<String>,
    /// Sorted and filtered here (a table's are by the database).
    pub sort: Option<(usize, bool)>,
    pub filter: String,
    /// The rows shown, and the sort and filter they are for.
    order: Vec<usize>,
    order_key: Option<(Option<(usize, bool)>, String)>,
    pub selected: Option<(usize, usize)>,
    /// Counts the results it had: the grid's columns are measured again.
    generation: u32,
}

/// What was clicked in a tab.
pub enum Act {
    /// The table is to be read again.
    Reload,
    /// The value of a cell, in a window.
    ShowValue(String, String),
}

impl Tab {
    pub fn new(id: u64, title: String, conn: String, kind: Kind) -> Tab {
        Tab {
            id,
            title,
            conn,
            kind,
            sql: String::new(),
            browse: None,
            set: ResultSet::default(),
            seconds: 0.0,
            busy: false,
            error: None,
            sort: None,
            filter: String::new(),
            order: Vec::new(),
            order_key: None,
            selected: None,
            generation: 0,
        }
    }

    pub fn put(&mut self, set: ResultSet, seconds: f32) {
        self.set = set;
        self.seconds = seconds;
        self.busy = false;
        self.error = None;
        self.order_key = None;
        self.selected = None;
        self.generation += 1;
    }

    /// The rows shown, in order.
    pub fn order(&mut self) -> &[usize] {
        let key = (self.sort, self.filter.clone());
        if self.order_key.as_ref() != Some(&key) {
            self.order = order(&self.set, self.sort, &self.filter);
            self.order_key = Some(key);
        }
        &self.order
    }

    /// The table's name for INSERT statements.
    pub fn table_name(&self) -> Option<String> {
        let b = self.browse.as_ref()?;
        Some(sql::quote_name(&b.table, self.kind))
    }

    /// "200 rows in 0.012 s".
    pub fn summary(&self) -> String {
        let n = self.set.rows.len();
        let time = if self.seconds < 10.0 {
            format!("{:.3} s", self.seconds)
        } else {
            format!("{:.0} s", self.seconds)
        };
        let what = match (&self.browse, self.set.total) {
            (Some(_), _) if n == 0 => "No rows".to_string(),
            (Some(b), _) => {
                let from = b.page * PAGE;
                format!("Rows {} to {}", from + 1, from + n)
            }
            (None, Some(total)) if self.set.truncated => format!("The first {n} of {total} rows"),
            (None, _) if self.set.truncated => format!("The first {n} rows (there are more)"),
            _ if n == 1 => "1 row".to_string(),
            _ => format!("{n} rows"),
        };
        format!("{what}, {time}")
    }
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Int(i) => Some(*i as f64),
        Value::Real(f) => Some(*f),
        Value::Number(n) => n.parse().ok(),
        _ => None,
    }
}

/// NULL first, then numbers, then the rest by its text.
pub fn compare(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Less,
        (_, Value::Null) => Ordering::Greater,
        (Value::Int(a), Value::Int(b)) => a.cmp(b),
        (Value::Text(a), Value::Text(b)) => a.cmp(b),
        (Value::Blob(a), Value::Blob(b)) => a.cmp(b),
        _ => match (number(a), number(b)) {
            (Some(a), Some(b)) => a.total_cmp(&b),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            _ => a.to_string().cmp(&b.to_string()),
        },
    }
}

fn order(set: &ResultSet, sort: Option<(usize, bool)>, filter: &str) -> Vec<usize> {
    let needle = filter.to_lowercase();
    let mut out: Vec<usize> = (0..set.rows.len())
        .filter(|&r| {
            needle.is_empty()
                || set.rows[r].iter().any(|v| match v {
                    Value::Null | Value::Blob(_) => false,
                    Value::Text(t) => t.to_lowercase().contains(&needle),
                    v => v.to_string().contains(&needle),
                })
        })
        .collect();
    if let Some((c, up)) = sort {
        out.sort_by(|&a, &b| {
            let o = compare(&set.rows[a][c], &set.rows[b][c]);
            if up {
                o
            } else {
                o.reverse()
            }
        });
    }
    out
}

/// A value on one line of the grid, cut short.
pub fn shown(v: &Value) -> String {
    const MAX: usize = 200;
    match v {
        Value::Text(t) => {
            let mut s: String = t
                .chars()
                .take(MAX)
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect();
            if t.chars().nth(MAX).is_some() {
                s.push('…');
            }
            s
        }
        Value::Blob(b) if b.len() > 16 => {
            format!("0x{}… ({} bytes)", nex_db::hex(&b[..16]), b.len())
        }
        v => v.to_string(),
    }
}

/// The grid of a tab.
pub fn grid(ui: &mut Ui, tab: &mut Tab, weak: egui::Color32) -> Option<Act> {
    use egui_extras::{Column, TableBuilder};
    let mut act = None;
    if tab.set.columns.is_empty() {
        return None;
    }
    tab.order();
    let row_h = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
    let set = &tab.set;
    let order = &tab.order;
    let first = tab.browse.as_ref().map_or(0, |b| b.page * PAGE);
    let sort = match &tab.browse {
        Some(b) => b
            .sort
            .as_ref()
            .and_then(|(name, up)| Some((set.columns.iter().position(|c| c.name == *name)?, *up))),
        None => tab.sort,
    };
    let mut selected = tab.selected;
    let mut sort_click = None;
    egui::ScrollArea::horizontal()
        .id_salt(("db_grid_h", tab.id))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut tb = TableBuilder::new(ui)
                .id_salt(("db_grid", tab.id, tab.generation, set.columns.len()))
                .striped(true)
                .resizable(true)
                .auto_shrink([false, false])
                .sense(egui::Sense::click())
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(Column::auto().at_least(36.0));
            for (i, c) in set.columns.iter().enumerate() {
                // as wide as its first rows, within reason
                let chars = set
                    .rows
                    .iter()
                    .take(50)
                    .map(|r| shown(&r[i]).chars().count())
                    .chain([c.name.chars().count() + 2])
                    .max()
                    .unwrap_or(0);
                let width = (chars as f32 * 7.5 + 12.0).clamp(50.0, 320.0);
                tb = tb.column(Column::initial(width).at_least(30.0).clip(true));
            }
            tb.header(row_h, |mut h| {
                h.col(|ui| {
                    ui.label(RichText::new("#").weak());
                });
                for (i, c) in set.columns.iter().enumerate() {
                    h.col(|ui| {
                        let arrow = match sort {
                            Some((s, true)) if s == i => " ▲",
                            Some((s, false)) if s == i => " ▼",
                            _ => "",
                        };
                        let text = RichText::new(format!("{}{arrow}", c.name)).strong();
                        let resp = ui
                            .add(
                                egui::Label::new(text)
                                    .sense(egui::Sense::click())
                                    .truncate(),
                            )
                            .on_hover_text(if c.ty.is_empty() {
                                "Click to sort".to_string()
                            } else {
                                format!("{}: click to sort", c.ty)
                            });
                        if resp.clicked() {
                            sort_click = Some(i);
                        }
                    });
                }
            })
            .body(|body| {
                body.rows(row_h, order.len(), |mut row| {
                    let r = order[row.index()];
                    row.set_selected(selected.is_some_and(|(s, _)| s == r));
                    row.col(|ui| {
                        ui.label(RichText::new((first + r + 1).to_string()).weak());
                    });
                    for (c, v) in set.rows[r].iter().enumerate() {
                        let (_, resp) = row.col(|ui| {
                            let mut text = RichText::new(shown(v));
                            if *v == Value::Null {
                                text = text.italics().color(weak);
                            }
                            if selected == Some((r, c)) {
                                text = text.underline();
                            }
                            let label = egui::Label::new(text).selectable(false).truncate();
                            if set.columns[c].numeric {
                                let right = egui::Layout::right_to_left(egui::Align::Center);
                                ui.with_layout(right, |ui| ui.add(label));
                            } else {
                                ui.add(label);
                            }
                        });
                        if resp.clicked() || resp.secondary_clicked() {
                            selected = Some((r, c));
                        }
                        if resp.double_clicked() {
                            act = Some(Act::ShowValue(set.columns[c].name.clone(), v.to_string()));
                        }
                        crate::scroll_menu::ResponseExt::scroll_context_menu(&resp, |ui| {
                            if ui.button("Copy Value").clicked() {
                                ui.ctx().copy_text(v.to_string());
                            }
                            if ui.button("Copy Row").clicked() {
                                let cells: Vec<String> =
                                    set.rows[r].iter().map(Value::to_string).collect();
                                ui.ctx().copy_text(cells.join("\t"));
                            }
                            if ui.button("Copy Column Name").clicked() {
                                ui.ctx().copy_text(set.columns[c].name.clone());
                            }
                            if ui.button("Show Value").clicked() {
                                act = Some(Act::ShowValue(
                                    set.columns[c].name.clone(),
                                    v.to_string(),
                                ));
                            }
                        });
                    }
                });
            });
        });
    tab.selected = selected;
    if let Some(i) = sort_click {
        let next = match sort {
            Some((s, true)) if s == i => Some(false),
            Some((s, false)) if s == i => None,
            _ => Some(true),
        };
        match &mut tab.browse {
            Some(b) => {
                b.sort = next.map(|up| (tab.set.columns[i].name.clone(), up));
                b.page = 0;
                act = Some(Act::Reload);
            }
            None => tab.sort = next.map(|up| (i, up)),
        }
    }
    act
}

#[cfg(test)]
mod tests {
    use super::*;
    use nex_db::Column;

    #[test]
    fn a_table_is_read_page_by_page() {
        let mut b = Browse {
            schema: "public".into(),
            table: "a b".into(),
            key: vec!["id".into()],
            ..Default::default()
        };
        assert_eq!(
            b.query(Kind::Postgres, false).unwrap(),
            "SELECT * FROM \"public\".\"a b\"\nORDER BY \"id\"\nLIMIT 201"
        );
        b.sort = Some(("n".into(), false));
        b.filter = "x = 1 -- one".into();
        b.page = 2;
        assert_eq!(
            b.query(Kind::MySql, false).unwrap(),
            "SELECT * FROM `public`.`a b`\nWHERE (\nx = 1 -- one\n)\nORDER BY `n` DESC, `id`\nLIMIT 201 OFFSET 400"
        );
        assert!(b.query(Kind::MySql, true).unwrap().ends_with("`id`"));
        b.filter = "1); drop table x; --".into();
        assert!(b.query(Kind::Sqlite, false).is_err());
        b.filter = "a = ';'".into();
        assert!(b.query(Kind::Sqlite, false).is_ok());
    }

    #[test]
    fn rows_are_sorted_and_filtered() {
        let mut t = Tab::new(1, "t".into(), "c".into(), Kind::Sqlite);
        let v = |v: Value, s: &str| vec![v, Value::Text(s.into())];
        t.put(
            ResultSet {
                columns: vec![Column::new("n", "", true), Column::new("s", "", false)],
                rows: vec![
                    v(Value::Int(10), "Bee"),
                    v(Value::Number("9.5".into()), "ant"),
                    v(Value::Null, "cat"),
                ],
                ..Default::default()
            },
            0.5,
        );
        assert_eq!(t.order(), [0, 1, 2]);
        t.sort = Some((0, true));
        assert_eq!(t.order(), [2, 1, 0]);
        t.sort = Some((0, false));
        t.filter = "E".into();
        assert_eq!(t.order(), [0]);
        assert_eq!(t.summary(), "3 rows, 0.500 s");
        t.set.truncated = true;
        t.set.total = Some(7);
        assert_eq!(t.summary(), "The first 3 of 7 rows, 0.500 s");
    }

    #[test]
    fn long_values_are_cut() {
        assert_eq!(shown(&Value::Text("a\nb".into())), "a b");
        assert_eq!(shown(&Value::Text("x".repeat(500))).chars().count(), 201);
        assert!(shown(&Value::Blob(vec![0; 99])).ends_with("(99 bytes)"));
    }
}
