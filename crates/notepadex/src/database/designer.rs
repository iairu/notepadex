//! The window that makes or changes a table without writing SQL: its
//! columns, indexes and foreign keys. The SQL is shown before it runs.

use crate::motion::UiExt as _;
use crate::scroll_menu::UiExt as _;
use crate::theme::Theme;
use egui::{vec2, Button, Context, RichText, TextEdit, Ui};
use nex_db::design::{self, Link, TableDesign};
use nex_db::Kind;
use std::collections::HashMap;

/// A foreign key to begin with, by the names of the columns.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NewLink {
    pub column: String,
    /// Empty: the table itself.
    pub to_table: String,
    pub to_column: String,
}

/// What a window is about to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    Create,
    Change,
    Drop,
}

pub struct Designer {
    pub id: u64,
    pub conn: String,
    /// The connection's name.
    pub on: String,
    pub kind: Kind,
    pub task: Task,
    pub schema: String,
    /// The table's name in the database.
    pub table: String,
    /// The design in the database; none while it is read.
    pub old: Option<TableDesign>,
    pub new: TableDesign,
    /// To be added once the design is there.
    pub link: Option<NewLink>,
    /// The statements shown before they run.
    pub sql: Option<Vec<String>>,
    pub running: bool,
    pub error: Option<String>,
    /// Asks whether the changes are to be dropped.
    closing: bool,
    focus: bool,
    /// A new column, whose name is typed next.
    focus_column: Option<u32>,
}

type ColumnsOf<'a> = dyn Fn(&str, &str) -> Vec<(String, bool)> + 'a;

/// The tables a foreign key can go to.
pub struct Known<'a> {
    /// (schema, table), those of the designer's own schema first.
    pub tables: Vec<(String, String)>,
    /// The columns of a table, and whether each is in its primary key.
    pub columns: &'a ColumnsOf<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Run,
    Document,
    Close,
}

impl Designer {
    pub fn new(id: u64, conn: String, on: String, kind: Kind, schema: String) -> Designer {
        Designer {
            id,
            conn,
            on,
            kind,
            task: Task::Create,
            new: TableDesign::new(&schema, kind),
            schema,
            table: String::new(),
            old: None,
            link: None,
            sql: None,
            running: false,
            error: None,
            closing: false,
            focus: true,
            focus_column: None,
        }
    }

    /// For a table there is.
    pub fn of(self, table: String, task: Task) -> Designer {
        let mut new = TableDesign::default();
        new.schema = self.schema.clone();
        new.name = table.clone();
        let sql = (task == Task::Drop).then(|| vec![new.drop_sql(self.kind)]);
        Designer {
            task,
            table,
            new,
            sql,
            ..self
        }
    }

    pub fn waits(&self) -> bool {
        self.task == Task::Change && self.old.is_none()
    }

    /// The design of the table was read.
    pub fn put(&mut self, found: Result<Vec<TableDesign>, String>) {
        let design = found.and_then(|l| {
            let first = l.into_iter().next();
            first.ok_or_else(|| "The table is not there any more.".to_string())
        });
        match design {
            Ok(d) => {
                self.new = d.clone();
                self.old = Some(d);
                self.error = None;
                if let Some(l) = self.link.take() {
                    let column = self.new.column_named(&l.column).map(|c| c.id);
                    self.new.add_link(Link {
                        columns: column.into_iter().collect(),
                        to_table: l.to_table,
                        to_columns: vec![l.to_column],
                        ..Default::default()
                    });
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn changed(&self) -> bool {
        match self.task {
            Task::Create => self.new != TableDesign::new(&self.schema, self.kind),
            Task::Change => self.old.as_ref().is_some_and(|o| *o != self.new),
            Task::Drop => false,
        }
    }

    /// Makes the SQL, or says what is wrong.
    fn review(&mut self) {
        let sql = match (&self.old, self.new.problem(self.kind)) {
            (_, Some(p)) => Err(p),
            (Some(old), _) => self.new.change(old, self.kind),
            (None, _) => {
                let list = self.new.create(self.kind);
                let bad = list
                    .iter()
                    .find(|s| nex_db::sql::split(s, self.kind).len() != 1);
                match bad {
                    Some(b) => Err(format!("This would not be a single statement:\n{b}")),
                    None => Ok(list),
                }
            }
        };
        match sql {
            Ok(list) => {
                self.error = None;
                self.sql = Some(list);
            }
            Err(e) => self.error = Some(e),
        }
    }

    pub fn text(&self) -> String {
        let list = self.sql.iter().flatten();
        list.map(|s| format!("{s};\n")).collect()
    }

    fn title(&self) -> String {
        match self.task {
            Task::Create => format!("New Table on {}", self.on),
            Task::Change => crate::said!("Design Table {}", self.table),
            Task::Drop => crate::said!("Drop Table {}", self.table),
        }
    }
}

pub fn show(ctx: &Context, d: &mut Designer, known: &Known, t: &Theme) -> Option<Act> {
    let key = format!("db_design_{}", d.id);
    let native = crate::os_window::native(ctx);
    let style = ctx.global_style();
    let frame = if native {
        egui::Frame::NONE
            .fill(style.visuals.window_fill)
            .inner_margin(12.0)
    } else {
        egui::Frame::window(&style)
    };
    let size = if d.task == Task::Drop {
        vec2(560.0, 240.0)
    } else {
        vec2(900.0, 580.0)
    };
    let screen = ctx.content_rect().size();
    let size = if native {
        size
    } else {
        size.min(screen - vec2(40.0, 80.0))
    };
    let mut spec = crate::os_window::Spec::new(&key, d.title(), size);
    spec.resizable = true;
    let mut open = true;
    let (act, shown) = crate::os_window::show(ctx, spec, &mut open, frame, |ui| {
        ui.set_min_size(ui.available_size());
        contents(ui, d, known, t)
    });
    let mut act = act.flatten();
    let escape = shown.escape && !egui::Popup::is_any_open(ctx);
    if (escape || !open) && !d.running {
        if escape && d.sql.is_some() && d.task != Task::Drop {
            // back to the columns
            d.sql = None;
            d.error = None;
        } else if d.changed() && !d.closing {
            d.closing = true;
        } else {
            act = Some(Act::Close);
        }
    }
    if act == Some(Act::Close) && d.changed() && !d.closing {
        d.closing = true;
        act = None;
    }
    act
}

fn contents(ui: &mut Ui, d: &mut Designer, known: &Known, t: &Theme) -> Option<Act> {
    let mut act = None;
    // the buttons keep their place at the bottom
    let below = 36.0 + if d.error.is_some() { 64.0 } else { 0.0 };
    let height = (ui.available_height() - below).max(80.0);
    let area = vec2(ui.available_width(), height);
    ui.allocate_ui(area, |ui| {
        ui.set_min_size(area);
        if d.sql.is_some() {
            statements(ui, d);
        } else if d.waits() {
            if d.error.is_none() {
                ui.busy();
            }
        } else {
            form(ui, d, known, t);
        }
    });
    if let Some(e) = &d.error {
        egui::ScrollArea::vertical()
            .id_salt("db_design_error")
            .max_height(56.0)
            .show(ui, |ui| ui.colored_label(t.error, e));
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if d.closing {
            ui.label("Discard your changes to this table?");
            if ui.button("Discard").clicked() {
                act = Some(Act::Close);
            }
            if ui.button("Keep Editing").clicked() {
                d.closing = false;
            }
            return;
        }
        if d.sql.is_some() {
            let label = match d.task {
                Task::Create => "Create Table",
                Task::Change => "Change Table",
                Task::Drop => "Drop Table",
            };
            if ui.add_enabled(!d.running, Button::new(label)).clicked() {
                act = Some(Act::Run);
            }
            if d.task != Task::Drop && ui.add_enabled(!d.running, Button::new("Back")).clicked() {
                d.sql = None;
                d.error = None;
            }
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(d.text());
            }
            if ui.button("Open as Document").clicked() {
                act = Some(Act::Document);
            }
        } else {
            let ready = !d.waits() && d.changed();
            if ui
                .add_enabled(ready, Button::new("Review SQL..."))
                .on_hover_text("Look at the SQL, then run it")
                .clicked()
            {
                d.review();
            }
        }
        if ui.add_enabled(!d.running, Button::new("Cancel")).clicked() {
            act = Some(Act::Close);
        }
        if d.running {
            ui.busy();
        }
    });
    act
}

fn statements(ui: &mut Ui, d: &Designer) {
    let what = match d.task {
        Task::Create => format!("This makes the table \"{}\" on {}:", d.new.name, d.on),
        Task::Change => format!("This changes the table \"{}\" on {}:", d.table, d.on),
        Task::Drop => format!(
            "This deletes the table \"{}\" and all its rows from {}:",
            d.table, d.on
        ),
    };
    ui.label(what);
    let text = d.text();
    egui::ScrollArea::both()
        .max_height((ui.available_height() - 26.0).max(40.0))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add(
                TextEdit::multiline(&mut text.as_str())
                    .code_editor()
                    .desired_width(f32::INFINITY),
            );
        });
    ui.weak(match (d.kind, d.sql.as_ref().map_or(0, Vec::len)) {
        (Kind::MySql, 2..) => {
            "MySQL makes these statements one by one: if one fails, the ones before it stay."
        }
        _ if d.task == Task::Drop => "This cannot be undone.",
        (_, 2..) => "All of them are made, or none if one fails.",
        _ => "Nothing has been changed yet.",
    });
}

/// A button that removes the row it is in.
fn remove(ui: &mut Ui, what: &str) -> bool {
    let r = ui
        .small_button("×")
        .on_hover_text(crate::said!("Remove {what}"));
    crate::a11y::button(&r, &crate::said!("Remove {what}"));
    r.clicked()
}

/// A box to tick without a text beside it.
fn tick(ui: &mut Ui, on: &mut bool, enabled: bool, name: &str) -> egui::Response {
    let r = ui.add_enabled(enabled, egui::Checkbox::without_text(on));
    crate::a11y::rename(&r, name);
    r
}

fn form(ui: &mut Ui, d: &mut Designer, known: &Known, t: &Theme) {
    ui.horizontal(|ui| {
        let l = ui.label("Table name:");
        let r = ui
            .add(TextEdit::singleline(&mut d.new.name).desired_width(260.0))
            .labelled_by(l.id);
        if std::mem::take(&mut d.focus) && d.task == Task::Create {
            r.request_focus();
        }
        if d.kind != Kind::Sqlite {
            ui.weak(format!("in {}", d.schema));
        }
    });
    ui.add_space(4.0);
    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            columns(ui, d);
            ui.add_space(12.0);
            links(ui, d, known, t);
            ui.add_space(12.0);
            indexes(ui, d);
            ui.add_space(8.0);
        });
}

fn columns(ui: &mut Ui, d: &mut Designer) {
    let kind = d.kind;
    ui.strong("Columns");
    let focus = d.focus_column.take();
    let mut gone = None;
    let mut moved = None;
    egui::Grid::new("db_design_columns")
        .num_columns(8)
        .spacing([10.0, 6.0])
        .show(ui, |ui| {
            for (title, about) in [
                ("Name", ""),
                ("Type", ""),
                ("Key", "Part of the primary key, which tells the rows apart"),
                ("Required", "It must have a value (NOT NULL)"),
                (
                    "Counts up",
                    "The database gives each new row the next number",
                ),
                (
                    "Default",
                    "The value of a new row that does not say: SQL, so a text goes in 'quotes'",
                ),
            ] {
                let r = ui.weak(title);
                if !about.is_empty() {
                    r.on_hover_text(about);
                }
            }
            ui.end_row();
            let count = d.new.columns.len();
            for i in 0..count {
                let c = &mut d.new.columns[i];
                let id = c.id;
                let exists = d.old.as_ref().is_some_and(|o| o.column(id).is_some());
                let called = if c.name.is_empty() {
                    crate::said!("column {}", i + 1)
                } else {
                    c.name.clone()
                };
                let r = ui.add(TextEdit::singleline(&mut c.name).min_size(vec2(170.0, 0.0)));
                crate::a11y::rename(&r, &crate::said!("Name of {called}"));
                if focus == Some(c.id) {
                    r.request_focus();
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let r = ui.add_enabled(
                        !c.generated,
                        TextEdit::singleline(&mut c.ty).desired_width(130.0),
                    );
                    crate::a11y::rename(&r, &crate::said!("Type of {called}"));
                    ui.add_enabled_ui(!c.generated, |ui| {
                        let r = ui.scroll_menu_button("⏷", |ui| {
                            for ty in design::types(kind) {
                                if ui.button(*ty).clicked() {
                                    c.ty = ty.to_string();
                                }
                            }
                        });
                        crate::a11y::button(&r.response, &crate::said!("Types for {called}"));
                    });
                });
                let mut key = d.new.key.contains(&id);
                if tick(
                    ui,
                    &mut key,
                    !d.new.columns[i].generated,
                    &crate::said!("Key: {called}"),
                )
                .changed()
                {
                    if key {
                        d.new.key.push(id);
                    } else {
                        d.new.key.retain(|k| *k != id);
                        if kind == Kind::Sqlite {
                            d.new.columns[i].auto = false;
                        }
                    }
                }
                let c = &mut d.new.columns[i];
                let forced = key && kind != Kind::Sqlite;
                if forced {
                    tick(ui, &mut true, false, &crate::said!("Required: {called}"));
                } else {
                    tick(
                        ui,
                        &mut c.not_null,
                        !c.generated,
                        &crate::said!("Required: {called}"),
                    );
                }
                // these cannot change it later
                let fixed = exists && matches!(kind, Kind::Postgres | Kind::MsSql);
                let counted = tick(
                    ui,
                    &mut c.auto,
                    !fixed && !c.generated,
                    &crate::said!("Counts up: {called}"),
                );
                if counted.changed() && c.auto && kind == Kind::Sqlite {
                    c.ty = "INTEGER".into();
                    d.new.key = vec![id];
                }
                let c = &mut d.new.columns[i];
                let hint = if c.auto { "" } else { "none" };
                let r = ui.add_enabled(
                    !c.auto && !c.generated,
                    TextEdit::singleline(&mut c.default)
                        .hint_text(hint)
                        .min_size(vec2(170.0, 0.0)),
                );
                crate::a11y::rename(&r, &crate::said!("Default of {called}"));
                if c.generated {
                    r.on_disabled_hover_text(
                        "This column is computed from others: it can be renamed or removed here.",
                    );
                }
                ui.horizontal(|ui| {
                    if remove(ui, &called) {
                        gone = Some(id);
                    }
                    // the order of a table there is stays
                    if d.old.is_none() && count > 1 {
                        for (text, name, to) in [
                            ("⏶", "Up", i.checked_sub(1)),
                            ("⏷", "Down", Some(i + 1).filter(|n| *n < count)),
                        ] {
                            let r = ui.add_enabled(to.is_some(), Button::new(text).small());
                            crate::a11y::button(&r, &format!("{name}: {called}"));
                            if let Some(to) = to.filter(|_| r.clicked()) {
                                moved = Some((i, to));
                            }
                        }
                    }
                });
                ui.end_row();
            }
        });
    if let Some(id) = gone {
        d.new.remove_column(id);
    }
    if let Some((a, b)) = moved {
        d.new.columns.swap(a, b);
    }
    if ui.button("Add Column").clicked() {
        d.focus_column = Some(d.new.add_column(kind));
    }
}

/// A list to pick one text from; empty shows `none`.
fn pick(
    ui: &mut Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    name: &str,
    now: &mut String,
    all: &[String],
    none: &str,
) -> bool {
    let shown = if now.is_empty() { none } else { now.as_str() }.to_string();
    let mut changed = false;
    let r = egui::ComboBox::from_id_salt(salt)
        .selected_text(shown.clone())
        .show_ui(ui, |ui| {
            for a in all {
                let label = if a.is_empty() { none } else { a };
                if ui.selectable_label(a == now, label).clicked() && a != now {
                    *now = a.clone();
                    changed = true;
                }
            }
        });
    crate::a11y::rename(&r.response, &format!("{name}: {shown}"));
    changed
}

/// "(this table)" among the tables a foreign key can go to.
const ITSELF: &str = "(this table)";

fn links(ui: &mut Ui, d: &mut Designer, known: &Known, t: &Theme) {
    ui.strong("Foreign keys");
    if d.new.links.is_empty() {
        ui.weak("None. A foreign key links a column to a row of another table.");
    }
    let own: Vec<(u32, String)> = d
        .new
        .columns
        .iter()
        .map(|c| (c.id, c.name.clone()))
        .collect();
    let own_names: Vec<String> = own.iter().map(|(_, n)| n.clone()).collect();
    let own_key = d.new.names(&d.new.key);
    let label = |schema: &str, table: &str| {
        if schema.is_empty() || schema == d.schema {
            table.to_string()
        } else {
            format!("{schema}.{table}")
        }
    };
    let mut places: HashMap<String, (String, String)> = HashMap::new();
    let mut tables = vec![ITSELF.to_string()];
    for (s, n) in &known.tables {
        let l = label(s, n);
        if s == &d.schema && *n == d.table {
            continue;
        }
        places.insert(l.clone(), (s.clone(), n.clone()));
        tables.push(l);
    }
    let actions: Vec<String> = design::actions(d.kind)
        .iter()
        .map(|a| a.to_string())
        .collect();
    let schema = d.schema.clone();
    let mut gone = None;
    for (n, l) in d.new.links.iter_mut().enumerate() {
        let id = l.id;
        ui.horizontal_wrapped(|ui| {
            let what = crate::said!("foreign key {}", n + 1);
            if remove(ui, &what) {
                gone = Some(id);
            }
            if l.locked {
                let of: Vec<String> = l
                    .columns
                    .iter()
                    .filter_map(|c| own.iter().find(|(i, _)| i == c).map(|(_, n)| n.clone()))
                    .collect();
                ui.label(format!(
                    "{} → {} ({})",
                    of.join(", "),
                    label(&l.to_schema, &l.to_table),
                    l.to_columns.join(", ")
                ))
                .on_hover_text("It has options that are not shown here: it can only be removed.");
                return;
            }
            let to_own = l.to_table.is_empty();
            let theirs: Vec<(String, bool)> = if to_own {
                own_names
                    .iter()
                    .map(|n| (n.clone(), own_key.contains(n)))
                    .collect()
            } else {
                let s = if l.to_schema.is_empty() {
                    &schema
                } else {
                    &l.to_schema
                };
                (known.columns)(s, &l.to_table)
            };
            let their_key: Vec<String> =
                theirs.iter().filter(|c| c.1).map(|c| c.0.clone()).collect();
            let their_names: Vec<String> = theirs.into_iter().map(|c| c.0).collect();
            let pairs = l.columns.len().max(1);
            for p in 0..pairs {
                let mut now = l
                    .columns
                    .get(p)
                    .and_then(|c| own.iter().find(|(i, _)| i == c))
                    .map(|(_, n)| n.clone())
                    .unwrap_or_default();
                let name = crate::said!("Column of {what}");
                if pick(
                    ui,
                    ("db_link_from", id, p),
                    &name,
                    &mut now,
                    &own_names,
                    "column",
                ) {
                    if let Some((c, _)) = own.iter().find(|(_, n)| *n == now) {
                        match l.columns.get_mut(p) {
                            Some(slot) => *slot = *c,
                            None => l.columns.push(*c),
                        }
                    }
                }
            }
            ui.label("→");
            let mut now = if to_own {
                ITSELF.to_string()
            } else {
                label(&l.to_schema, &l.to_table)
            };
            if pick(
                ui,
                ("db_link_table", id),
                &crate::said!("Table of {what}"),
                &mut now,
                &tables,
                "table",
            ) {
                let (s, n) = places.get(&now).cloned().unwrap_or_default();
                l.to_schema = if s == schema { String::new() } else { s };
                l.to_table = n;
                l.to_columns.clear();
            }
            // its primary key, until another column is picked
            if l.to_columns.is_empty() && their_key.len() == pairs {
                l.to_columns = their_key;
            }
            if l.to_columns.len() < pairs {
                l.to_columns.resize(pairs, String::new());
            }
            for (p, c) in l.to_columns.iter_mut().enumerate() {
                pick(
                    ui,
                    ("db_link_to", id, p),
                    &format!("Column {what} goes to"),
                    c,
                    &their_names,
                    "column",
                );
            }
            let more = ui
                .add_enabled(l.columns.len() == pairs, Button::new("+").small())
                .on_hover_text("Add a pair of columns");
            crate::a11y::button(&more, &format!("Add a pair of columns to {what}"));
            if more.clicked() {
                let free = own.iter().find(|(i, _)| !l.columns.contains(i));
                if let Some((i, _)) = free {
                    l.columns.push(*i);
                    l.to_columns.push(String::new());
                }
            }
            if pairs > 1 {
                let less = ui
                    .add(Button::new("−").small())
                    .on_hover_text("Remove the last pair of columns");
                crate::a11y::button(&less, &format!("Remove a pair of columns of {what}"));
                if less.clicked() {
                    l.columns.pop();
                    l.to_columns.truncate(l.columns.len());
                }
            }
            for (label, a) in [
                ("on delete", &mut l.on_delete),
                ("on update", &mut l.on_update),
            ] {
                ui.label(RichText::new(label).color(t.dim_text));
                let name = format!("{label} of {what}");
                pick(ui, ("db_link", label, id), &name, a, &actions, "refuse");
            }
        });
    }
    if let Some(id) = gone {
        d.new.links.retain(|l| l.id != id);
    }
    if ui.button("Add Foreign Key").clicked() {
        d.new.add_link(Link {
            to_table: known
                .tables
                .iter()
                .find(|(s, n)| *s == d.schema && *n != d.table)
                .map(|(_, n)| n.clone())
                .unwrap_or_default(),
            ..Default::default()
        });
    }
}

fn indexes(ui: &mut Ui, d: &mut Designer) {
    ui.strong("Indexes");
    if d.new.indexes.is_empty() {
        ui.weak("None. An index makes it faster to find rows by a column.");
    }
    let own: Vec<(u32, String)> = d
        .new
        .columns
        .iter()
        .map(|c| (c.id, c.name.clone()))
        .collect();
    let named = |ids: &[u32]| {
        let names: Vec<&str> = ids
            .iter()
            .filter_map(|i| own.iter().find(|(o, _)| o == i).map(|(_, n)| n.as_str()))
            .collect();
        names.join(", ")
    };
    let mut gone = None;
    for (n, i) in d.new.indexes.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            let what = format!("index {}", n + 1);
            if remove(ui, &what) {
                gone = Some(i.id);
            }
            if i.locked {
                ui.label(format!("{} ({})", i.name, named(&i.columns)))
                    .on_hover_text(
                        "It has options that are not shown here: it can only be removed.",
                    );
                return;
            }
            if d.kind == Kind::Sqlite && i.constraint {
                ui.label("Unique together:");
            } else {
                let r = ui.add(TextEdit::singleline(&mut i.name).desired_width(200.0));
                crate::a11y::rename(&r, &crate::said!("Name of {what}"));
            }
            let shown = match named(&i.columns) {
                s if s.is_empty() => crate::native_lang::ui("Columns ⏷").into_owned(),
                s => format!("{s} ⏷"),
            };
            // it stays open: an index can have several
            let stay = egui::containers::menu::MenuConfig::new()
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
            let menu = egui::containers::menu::MenuButton::new(shown).config(stay);
            menu.ui(ui, |ui| {
                for (c, name) in &own {
                    let mut on = i.columns.contains(c);
                    if ui.checkbox(&mut on, name).changed() {
                        if on {
                            i.columns.push(*c);
                        } else {
                            i.columns.retain(|x| x != c);
                        }
                    }
                }
            });
            if !i.constraint {
                ui.checkbox(&mut i.unique, "Unique")
                    .on_hover_text("No two rows have the same values in these columns");
            }
        });
    }
    if let Some(id) = gone {
        d.new.indexes.retain(|i| i.id != id);
    }
    if ui.button("Add Index").clicked() {
        // of the first column that has none
        let has = |c: &u32| {
            d.new.key.first() == Some(c)
                || d.new.indexes.iter().any(|i| i.columns.first() == Some(c))
        };
        let first = own.iter().map(|(c, _)| *c).find(|c| !has(c));
        d.new.add_index(first.into_iter().collect());
    }
}
