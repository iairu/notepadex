//! The tabs of results: their rows in a grid, sorted and filtered.

use egui::{RichText, Ui};
use nex_db::{sql, Changes, ColumnInfo, Kind, ResultSet, Value};
use std::cmp::Ordering;

/// Rows of a table shown at a time.
pub const PAGE: usize = 200;

pub const CHANGES_FIRST: &str = "Commit or discard the changes first.";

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
        // SQL Server has pages only of rows in an order
        let pages = kind == Kind::MsSql && !all;
        if pages && order.is_empty() {
            order.push("(SELECT NULL)".into());
        }
        if !order.is_empty() {
            q.push_str(&format!("\nORDER BY {}", order.join(", ")));
        }
        if pages {
            q.push_str(&format!(
                "\nOFFSET {} ROWS FETCH NEXT {} ROWS ONLY",
                self.page * PAGE,
                PAGE + 1
            ));
        } else if !all {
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

/// A cell being typed in.
pub struct Editing {
    pub row: usize,
    pub column: usize,
    pub text: String,
    /// The text it had: left as it is, nothing changes.
    before: String,
    pub focus: bool,
    /// In a window: it has lines, or is long.
    pub window: bool,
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
    /// How the database runs [`Tab::sql`]; there are no rows then.
    pub plan: Option<nex_db::Plan>,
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
    /// The columns of the table, once known.
    pub columns: Vec<ColumnInfo>,
    /// Why its rows cannot be changed.
    pub locked: Option<String>,
    /// Not in the database yet.
    pub changes: Changes,
    pub editing: Option<Editing>,
    /// What is wrong with what was typed.
    pub note: Option<String>,
    scroll_to: Option<usize>,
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
            plan: None,
            set: ResultSet::default(),
            seconds: 0.0,
            busy: false,
            error: None,
            sort: None,
            filter: String::new(),
            order: Vec::new(),
            order_key: None,
            selected: None,
            columns: Vec::new(),
            locked: None,
            changes: Changes::default(),
            editing: None,
            note: None,
            scroll_to: None,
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
        self.discard();
        self.generation += 1;
    }

    /// Whether it has the rows of a statement: neither a table nor a plan.
    pub fn is_result(&self) -> bool {
        self.browse.is_none() && self.plan.is_none()
    }

    /// Whether rows can be changed and deleted; without a primary key only
    /// new ones can be added.
    pub fn keyed(&self) -> bool {
        self.browse.as_ref().is_some_and(|b| !b.key.is_empty())
    }

    /// There are changes the database does not have yet.
    pub fn changed(&self) -> bool {
        !self.changes.is_empty()
    }

    pub fn discard(&mut self) {
        self.changes = Changes::default();
        self.editing = None;
        self.note = None;
        // a new row may have been selected
        self.selected = self.selected.filter(|(r, _)| *r < self.set.rows.len());
    }

    fn info(&self, column: usize) -> Option<&ColumnInfo> {
        let name = &self.set.columns.get(column)?.name;
        self.columns.iter().find(|c| c.name == *name)
    }

    /// Whether something can be written to a column.
    fn writable(&self, column: usize) -> bool {
        self.info(column).is_some_and(|c| !c.generated)
    }

    pub fn add_row(&mut self) {
        self.finish(None);
        self.changes.added.push(vec![None; self.set.columns.len()]);
        self.selected = Some((self.set.rows.len() + self.changes.added.len() - 1, 0));
        self.scroll_to = Some(self.order().len() + self.changes.added.len() - 1);
    }

    /// The statements of the changes.
    pub fn statements(&self) -> Result<Vec<String>, String> {
        let b = self
            .browse
            .as_ref()
            .ok_or("These are not the rows of a table.")?;
        let table = sql::quote_table(&b.schema, &b.table, self.kind);
        self.changes
            .statements(&self.set, &table, &b.key, self.kind)
    }

    fn put_cell(&mut self, row: usize, column: usize, value: Option<Value>) {
        match (row.checked_sub(self.set.rows.len()), value) {
            (Some(new), v) => self.changes.added[new][column] = v,
            (None, Some(v)) => self.changes.set(&self.set, row, column, v),
            (None, None) => self.changes.undo(row, column),
        }
    }

    fn start(&mut self, row: usize, column: usize, window: bool) {
        self.note = None;
        let text = match cell(&self.set, &self.changes, row, column).0 {
            None | Some(Value::Null) => String::new(),
            Some(v) => v.to_string(),
        };
        self.selected = Some((row, column));
        self.editing = Some(Editing {
            row,
            column,
            window: window || text.contains(char::is_control) || text.len() > 1000,
            before: text.clone(),
            text,
            focus: true,
        });
    }

    /// Takes what was typed as the cell's value, and goes on to the next
    /// cell (`Some(true)`) or the one before. False when it does not fit
    /// the column: it stays to be corrected.
    pub fn finish(&mut self, on: Option<bool>) -> bool {
        self.note = None;
        let Some(mut e) = self.editing.take() else {
            return true;
        };
        if e.text != e.before {
            let read = self
                .set
                .rows
                .get(e.row)
                .map_or(&Value::Null, |r| &r[e.column]);
            let info = self.info(e.column).cloned().unwrap_or_default();
            match nex_db::typed(&e.text, read, &info, self.kind) {
                Ok(v) => self.put_cell(e.row, e.column, Some(v)),
                Err(m) => {
                    self.note = Some(m);
                    e.focus = true;
                    self.editing = Some(e);
                    return false;
                }
            }
        }
        let fits = |c: &usize| {
            let v = cell(&self.set, &self.changes, e.row, *c).0;
            self.writable(*c) && !v.is_some_and(too_long)
        };
        let next = match on {
            Some(true) => (e.column + 1..self.set.columns.len()).find(fits),
            Some(false) => (0..e.column).rev().find(fits),
            None => None,
        };
        if let Some(c) = next {
            self.start(e.row, c, false);
        }
        true
    }

    fn edit(&mut self, what: Do) {
        match what {
            Do::Finish(on) => {
                self.finish(on);
            }
            Do::Cancel => {
                self.editing = None;
                self.note = None;
            }
            // what is typed elsewhere counts first
            what => {
                if !self.finish(None) {
                    return;
                }
                match what {
                    Do::Start(r, c, window) => self.start(r, c, window),
                    Do::Put(r, c, v) => self.put_cell(r, c, v),
                    Do::Undo(r, c) => self.changes.undo(r, c),
                    Do::Delete(r, on) => match r.checked_sub(self.set.rows.len()) {
                        Some(new) => {
                            self.changes.added.remove(new);
                            self.selected = None;
                        }
                        None => self.changes.delete(r, on),
                    },
                    Do::Finish(_) | Do::Cancel => {}
                }
            }
        }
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
                crate::said!("Rows {} to {}", from + 1, from + n)
            }
            (None, Some(total)) if self.set.truncated => format!("The first {n} of {total} rows"),
            (None, _) if self.set.truncated => format!("The first {n} rows (there are more)"),
            _ if n == 1 => "1 row".to_string(),
            _ => crate::said!("{n} rows"),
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

/// More than this is slow to lay out as it is typed.
fn too_long(v: &Value) -> bool {
    match v {
        Value::Text(t) => t.len() > 100_000,
        Value::Blob(b) => b.len() > 50_000,
        _ => false,
    }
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
            crate::said!("0x{}… ({} bytes)", nex_db::hex(&b[..16]), b.len())
        }
        v => v.to_string(),
    }
}

/// What was done to a cell or row of the grid.
enum Do {
    /// Types in it, in the window for long values or in the cell.
    Start(usize, usize, bool),
    /// What was typed is its value; on to the next cell or the one before.
    Finish(Option<bool>),
    Cancel,
    /// `None`: the default, in a new row.
    Put(usize, usize, Option<Value>),
    Undo(usize, usize),
    Delete(usize, bool),
}

/// The value of a cell now (`None`: a new row's default), and whether it is
/// changed.
fn cell<'a>(
    set: &'a ResultSet,
    changes: &'a Changes,
    row: usize,
    column: usize,
) -> (Option<&'a Value>, bool) {
    match row.checked_sub(set.rows.len()) {
        Some(new) => {
            let v = changes.added[new][column].as_ref();
            (v, v.is_some())
        }
        None => match changes.get(row, column) {
            Some(v) => (Some(v), true),
            None => (Some(&set.rows[row][column]), false),
        },
    }
}

/// The grid of a tab. `editable`: its cells can be typed in now.
pub fn grid(ui: &mut Ui, tab: &mut Tab, t: &crate::theme::Theme, editable: bool) -> Option<Act> {
    use egui_extras::{Column, TableBuilder};
    let mut act = None;
    if tab.set.columns.is_empty() {
        return None;
    }
    tab.order();
    let weak = t.dim_text;
    let row_h = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
    let mut todo = None;
    let mut editing = tab.editing.take();
    let scroll_to = tab.scroll_to.take();
    let set = &tab.set;
    let order = &tab.order;
    let changes = &tab.changes;
    let keyed = tab.keyed();
    let can_write: Vec<bool> = (0..set.columns.len()).map(|c| tab.writable(c)).collect();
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
            if let Some(row) = scroll_to {
                tb = tb.scroll_to_row(row, None);
            }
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
                                crate::native_lang::ui("Click to sort").into_owned()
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
                body.rows(row_h, order.len() + changes.added.len(), |mut row| {
                    // new rows come last
                    let new = row.index().checked_sub(order.len());
                    let r = new.map_or_else(|| order[row.index()], |n| set.rows.len() + n);
                    let deleted = changes.is_deleted(r);
                    row.set_selected(selected.is_some_and(|(s, _)| s == r));
                    row.col(|ui| {
                        let n = new.map_or_else(|| (first + r + 1).to_string(), |_| "new".into());
                        let mut text = RichText::new(n).weak();
                        if deleted {
                            text = text.strikethrough();
                        }
                        ui.label(text);
                    });
                    for (c, can_write) in can_write.iter().enumerate() {
                        let (value, changed) = cell(set, changes, r, c);
                        let write = editable && *can_write && !deleted && (new.is_some() || keyed);
                        let here = editing
                            .as_mut()
                            .filter(|e| (e.row, e.column, e.window) == (r, c, false));
                        if let Some(e) = here {
                            row.col(|ui| {
                                let resp = ui.add(
                                    egui::TextEdit::singleline(&mut e.text)
                                        .desired_width(f32::INFINITY),
                                );
                                crate::a11y::rename(&resp, &set.columns[c].name);
                                if std::mem::take(&mut e.focus) {
                                    resp.request_focus();
                                }
                                // (Tab goes to the next cell)
                                crate::tab_order::leave(ui.ctx());
                                let key = |k| ui.input(|i| i.key_pressed(k));
                                if key(egui::Key::Escape) {
                                    todo = Some(Do::Cancel);
                                } else if resp.lost_focus() {
                                    let back = ui.input(|i| i.modifiers.shift);
                                    let next = key(egui::Key::Tab).then_some(!back);
                                    todo = Some(Do::Finish(next));
                                }
                            });
                            continue;
                        }
                        let (_, resp) = row.col(|ui| {
                            if changed && !deleted {
                                let back = t.accent.gamma_multiply(0.22);
                                ui.painter().rect_filled(ui.max_rect(), 0.0, back);
                            }
                            let mut text =
                                RichText::new(value.map_or_else(|| "default".into(), shown));
                            if value.is_none_or(|v| *v == Value::Null) {
                                text = text.italics().color(weak);
                            }
                            if deleted {
                                text = text.strikethrough().color(t.error);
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
                        let text = || value.map_or_else(String::new, Value::to_string);
                        let long = value.is_some_and(too_long);
                        let show = || Act::ShowValue(set.columns[c].name.clone(), text());
                        if resp.double_clicked() {
                            if write && !long {
                                todo = Some(Do::Start(r, c, false));
                            } else {
                                act = Some(show());
                            }
                        }
                        crate::scroll_menu::ResponseExt::scroll_context_menu(&resp, |ui| {
                            let mut item = |ui: &mut Ui, on: bool, label: &str, what: Do| {
                                if ui.add_enabled(on, egui::Button::new(label)).clicked() {
                                    todo = Some(what);
                                }
                            };
                            if write {
                                let is = |v: &Value| value == Some(v);
                                let empty = Value::Text(String::new());
                                item(ui, !long, "Edit Value", Do::Start(r, c, false));
                                item(ui, !long, "Edit in Window...", Do::Start(r, c, true));
                                let null = Do::Put(r, c, Some(Value::Null));
                                item(ui, !is(&Value::Null), "Set to NULL", null);
                                let on = !is(&empty);
                                item(ui, on, "Set to Empty Text", Do::Put(r, c, Some(empty)));
                                if new.is_some() {
                                    item(ui, changed, "Set to Default", Do::Put(r, c, None));
                                } else {
                                    item(ui, changed, "Undo Change", Do::Undo(r, c));
                                }
                            }
                            if editable && (new.is_some() || keyed) {
                                let label = match (new, deleted) {
                                    (Some(_), _) => "Remove New Row",
                                    (None, true) => "Keep Row",
                                    (None, false) => "Delete Row",
                                };
                                item(ui, true, label, Do::Delete(r, !deleted));
                                ui.separator();
                            }
                            if ui.button("Copy Value").clicked() {
                                ui.ctx().copy_text(text());
                            }
                            if ui.button("Copy Row").clicked() {
                                let cells: Vec<String> = (0..set.columns.len())
                                    .map(|c| cell(set, changes, r, c).0)
                                    .map(|v| v.map_or_else(String::new, Value::to_string))
                                    .collect();
                                ui.ctx().copy_text(cells.join("\t"));
                            }
                            if ui.button("Copy Column Name").clicked() {
                                ui.ctx().copy_text(set.columns[c].name.clone());
                            }
                            if ui.button("Show Value").clicked() {
                                act = Some(show());
                            }
                        });
                    }
                });
            });
        });
    tab.selected = selected;
    tab.editing = editing;
    if let Some(what) = todo {
        tab.edit(what);
    }
    if let Some(i) = sort_click {
        let next = match sort {
            Some((s, true)) if s == i => Some(false),
            Some((s, false)) if s == i => None,
            _ => Some(true),
        };
        match &mut tab.browse {
            // the rows would be read again, and the changes lost
            Some(_) if !tab.changes.is_empty() => tab.note = Some(CHANGES_FIRST.into()),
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
