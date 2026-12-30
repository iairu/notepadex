//! Query blocks in the Markdown Preview: tables, lists and cards of
//! notes. A click on a note opens it, a click on a column's name sorts by
//! it, and a double-click on a property edits it in its note. The menu at
//! the right copies the result as a Markdown table or CSV.

use super::value::{shape_of_edit, Value};
use super::{Data, OutRow, Output, View};
use crate::app::App;
use crate::front_matter::Shape;
use crate::wiki::{Resolver, Vault};
use egui::{vec2, Id, RichText, Sense, Ui};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::Arc;

/// The lines shown before "Show more".
const PAGE: usize = 100;
/// Columns are not narrower to begin with.
const MIN_COLUMN: f32 = 96.0;
/// The workspace is read again this often while a query is shown.
const REFRESH_SECONDS: f32 = 11.0;

#[derive(Default)]
pub struct State {
    /// Whether the document of this tab, at this revision, has a query.
    wanted_for: Option<(u64, u64, bool)>,
}

/// Whether tab `index` is a `.base` file.
pub fn is_base(app: &App, index: usize) -> bool {
    app.tabs[index]
        .kind_path()
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("base"))
}

/// Whether a line of `text` opens a query block.
fn has_query(text: &str) -> bool {
    text.lines().any(|l| {
        let l = l.trim();
        let l = l.trim_start_matches(['>', ' ']);
        l.strip_prefix("```")
            .or_else(|| l.strip_prefix("~~~"))
            .is_some_and(|l| super::LANGS.contains(&l.trim_start_matches(['`', '~']).trim()))
    })
}

/// Whether the Markdown Preview shows a query now, so that the notes have
/// to be read.
pub fn wanted(app: &mut App) -> bool {
    if !app.panels.is_open(crate::panels::Panel::MarkdownPreview) {
        return false;
    }
    let i = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    let (id, revision) = (app.tabs[i].id, app.tabs[i].doc.revision());
    match app.note_query.wanted_for {
        Some((t, r, w)) if (t, r) == (id, revision) => w,
        _ => {
            let w = is_base(app, i)
                || (crate::markdown::is_markdown(app, i) && has_query(&app.tabs[i].doc.text()));
            app.note_query.wanted_for = Some((id, revision, w));
            w
        }
    }
}

/// What a click in a result asks for.
enum Action {
    Open(PathBuf),
    /// A link to a note there may not be yet.
    Follow(String),
    Tag(String),
    Set {
        path: PathBuf,
        key: String,
        shape: Shape,
    },
}

/// What the result of a block was made from.
#[derive(PartialEq, Clone)]
struct Key {
    lang: String,
    src: String,
    this: Option<PathBuf>,
    generation: u64,
    minute: i64,
}

type Found = Arc<Result<Vec<Output>, String>>;

thread_local! {
    static CACHE: RefCell<Vec<(Key, Found)>> = const { RefCell::new(Vec::new()) };
}

/// The query blocks of one preview, while it is drawn.
pub struct Blocks {
    vault: Arc<Vault>,
    resolver: Arc<Resolver>,
    this: Option<PathBuf>,
    now: i64,
    link: egui::Color32,
    /// The same query may be in a note twice.
    count: Cell<usize>,
    actions: RefCell<Vec<Action>>,
}

/// What a block remembers of how it is looked at.
#[derive(Clone, Default)]
struct Look {
    view: usize,
    /// The column sorted by, and whether from high to low.
    sort: Option<(usize, bool)>,
    more: usize,
    edit: Option<CellEdit>,
}

#[derive(Clone)]
struct CellEdit {
    note: usize,
    col: usize,
    text: String,
    focus: bool,
}

impl Blocks {
    /// For the document of tab `index`.
    pub fn new(app: &mut App, index: usize) -> Blocks {
        Blocks {
            vault: crate::wiki::vault(app),
            resolver: crate::wiki::resolver(app),
            this: app.tabs[index].doc.path.clone(),
            now: crate::platform::clock_secs(),
            link: app.theme.link,
            count: Cell::new(0),
            actions: RefCell::new(Vec::new()),
        }
    }

    fn found(&self, lang: &str, src: &str) -> Found {
        let key = Key {
            lang: lang.to_string(),
            src: src.to_string(),
            this: self.this.clone(),
            generation: self.vault.generation,
            minute: self.now / 60,
        };
        CACHE.with_borrow_mut(|cache| {
            if let Some((_, f)) = cache.iter().find(|(k, _)| *k == key) {
                return f.clone();
            }
            let found = Arc::new(super::parse(lang, src).map(|queries| {
                let data = Data::new(&self.vault, &self.resolver, self.now, self.this.as_deref());
                queries.iter().map(|q| super::run(q, &data)).collect()
            }));
            if cache.len() >= 32 {
                cache.remove(0);
            }
            cache.push((key, found.clone()));
            found
        })
    }

    /// Shows the result of a block.
    pub fn show(&self, ui: &mut Ui, lang: &str, src: &str) {
        // the preview lays its blocks out in a wrapping row
        // with no space between the words
        let size = vec2(ui.available_width(), 0.0);
        ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
            self.block(ui, lang, src);
        });
    }

    fn block(&self, ui: &mut Ui, lang: &str, src: &str) {
        self.count.set(self.count.get() + 1);
        let id = Id::unique(("note_query", self.this.as_deref(), self.count.get()));
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f32(REFRESH_SECONDS));
        ui.add_space(4.0);
        let found = self.found(lang, src);
        match &*found {
            Err(e) => error(ui, e, src),
            Ok(outputs) => {
                ui.push_id(id, |ui| {
                    // texts are not selected: a double-click edits
                    ui.style_mut().interaction.selectable_labels = false;
                    let mut look: Look = ui.data(|d| d.get_temp(id)).unwrap_or_default();
                    self.output(ui, id, outputs, &mut look);
                    ui.data_mut(|d| d.insert_temp(id, look));
                });
            }
        }
        ui.add_space(6.0);
    }

    fn output(&self, ui: &mut Ui, id: Id, outputs: &[Output], look: &mut Look) {
        look.view = look.view.min(outputs.len().saturating_sub(1));
        let Some(out) = outputs.get(look.view) else {
            return;
        };
        let shown: usize = out.groups.iter().map(|g| g.rows.len()).sum();
        ui.horizontal(|ui| {
            if outputs.len() > 1 {
                for (i, o) in outputs.iter().enumerate() {
                    if ui.selectable_label(i == look.view, &o.name).clicked() && i != look.view {
                        *look = Look {
                            view: i,
                            ..Look::default()
                        };
                    }
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("…", |ui| {
                    if ui.button("Copy as Markdown Table").clicked() {
                        ui.ctx().copy_text(to_markdown(out));
                        ui.close();
                    }
                    if ui.button("Copy as CSV").clicked() {
                        ui.ctx().copy_text(to_csv(out));
                        ui.close();
                    }
                })
                .response
                .on_hover_text("Copy the result");
                let what = if out.rows().any(|r| r.note.is_none()) {
                    "group"
                } else {
                    "result"
                };
                let s = if out.total == 1 { "" } else { "s" };
                // a note may be in several groups
                let count = if shown < out.total {
                    crate::said!("{shown} of {} {what}s", out.total)
                } else {
                    format!("{} {what}{s}", out.total)
                };
                ui.label(RichText::new(count).weak().small());
            });
        });
        if shown == 0 {
            ui.label(RichText::new("No notes match this query.").weak());
            return;
        }
        // the columns share the width; many of them scroll sideways, all
        // the groups together
        let cols = out.columns.len() as f32;
        let gaps = ui.spacing().item_spacing.x * cols;
        let width = (ui.available_width() - gaps) / cols;
        if out.view == View::Table && width < MIN_COLUMN {
            egui::ScrollArea::horizontal()
                .id_salt((id, look.view, "scroll"))
                .auto_shrink([false, true])
                .show(ui, |ui| self.groups(ui, id, out, MIN_COLUMN, look));
        } else {
            self.groups(ui, id, out, width, look);
        }
        if shown > PAGE + look.more && ui.button("Show more").clicked() {
            look.more += PAGE;
        }
    }

    fn groups(&self, ui: &mut Ui, id: Id, out: &Output, width: f32, look: &mut Look) {
        let mut left = PAGE + look.more;
        for (g, group) in out.groups.iter().enumerate() {
            if left == 0 {
                break;
            }
            if let Some(key) = &group.key {
                ui.add_space(if g == 0 { 0.0 } else { 6.0 });
                ui.horizontal(|ui| {
                    if key.is_empty() {
                        let name = out.group.as_deref().unwrap_or("");
                        ui.label(RichText::new(crate::said!("No {name}")).strong().italics());
                    } else {
                        self.value(ui, key, true);
                    }
                    ui.label(RichText::new(group.rows.len().to_string()).weak());
                });
            }
            let mut rows: Vec<&OutRow> = group.rows.iter().collect();
            if let Some((c, desc)) = look.sort.filter(|(c, _)| *c < out.columns.len()) {
                rows.sort_by(|a, b| super::sorted(&a.cells[c], &b.cells[c], desc));
            }
            rows.truncate(left);
            left -= rows.len();
            match out.view {
                View::Table => self.table(ui, (id, g, width), out, &rows, look),
                View::List => self.list(ui, &rows),
                View::Cards => self.cards(ui, out, &rows),
            }
        }
    }

    /// The table of group `g`, its columns `width` wide.
    fn table(
        &self,
        ui: &mut Ui,
        (id, g, width): (Id, usize, f32),
        out: &Output,
        rows: &[&OutRow],
        look: &mut Look,
    ) {
        let cols = out.columns.len();
        let grouped = out.groups.len() > 1;
        let row_h = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
        let body = |ui: &mut Ui, look: &mut Look| {
            use egui_extras::{Column, TableBuilder};
            // a panel made wider or narrower lays its tables out again
            let step = (width * cols as f32 / 24.0) as i32;
            let mut tb = TableBuilder::new(ui)
                .id_salt((id, g, cols, look.view, step))
                .striped(true)
                .vscroll(false)
                .resizable(!grouped)
                .sense(Sense::click())
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
            for _ in 0..cols {
                tb = tb.column(Column::initial(width).at_least(40.0).clip(true));
            }
            let head = if g == 0 { row_h } else { 0.0 };
            let rows_of = |body: egui_extras::TableBody, look: &mut Look| {
                body.rows(row_h, rows.len(), |mut row| {
                    let r = rows[row.index()];
                    for c in 0..cols {
                        let (_, resp) = row.col(|ui| self.cell(ui, out, r, c, look));
                        self.start_edit(&resp, out, r, c, look);
                    }
                });
            };
            if head > 0.0 {
                tb.header(head, |mut h| {
                    for (c, (name, _)) in out.columns.iter().enumerate() {
                        let (_, resp) = h.col(|ui| {
                            let arrow = match look.sort {
                                Some((s, false)) if s == c => " ⏶",
                                Some((s, true)) if s == c => " ⏷",
                                _ => "",
                            };
                            ui.add(
                                egui::Label::new(RichText::new(format!("{name}{arrow}")).strong())
                                    .truncate(),
                            );
                        });
                        crate::a11y::rename(&resp, &crate::said!("Sort by {name}"));
                        // up, down, then as the query has it
                        if resp.on_hover_text("Click to sort").clicked() {
                            look.sort = match look.sort {
                                Some((s, false)) if s == c => Some((c, true)),
                                Some((s, true)) if s == c => None,
                                _ => Some((c, false)),
                            };
                        }
                    }
                })
                .body(|b| rows_of(b, look));
            } else {
                tb.body(|b| rows_of(b, look));
            }
        };
        body(ui, look);
    }

    /// The property a cell edits, and the note it is of.
    fn editable<'a>(&self, out: &'a Output, r: &OutRow, c: usize) -> Option<(usize, &'a str)> {
        let note = r.note?;
        let key = out.columns[c].1.as_deref()?;
        // YAML that is not understood is left to the editor
        let known = match self.vault.notes[note].meta.property(key) {
            Some(p) => !p.raw,
            None => true,
        };
        known.then_some((note, key))
    }

    fn start_edit(
        &self,
        resp: &egui::Response,
        out: &Output,
        r: &OutRow,
        c: usize,
        look: &mut Look,
    ) {
        let Some((note, _)) = self.editable(out, r, c) else {
            return;
        };
        if matches!(r.cells[c], Value::Bool(_)) || !resp.double_clicked() {
            return;
        }
        look.edit = Some(CellEdit {
            note,
            col: c,
            text: match &r.cells[c] {
                Value::List(l) => l
                    .iter()
                    .map(|v| {
                        let s = v.source();
                        if s.contains(',') {
                            format!("\"{s}\"")
                        } else {
                            s
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
                v => v.source(),
            },
            focus: true,
        });
    }

    fn set(&self, note: usize, key: &str, shape: Shape) {
        self.actions.borrow_mut().push(Action::Set {
            path: self.vault.notes[note].path.clone(),
            key: key.to_string(),
            shape,
        });
    }

    fn cell(&self, ui: &mut Ui, out: &Output, r: &OutRow, c: usize, look: &mut Look) {
        let v = &r.cells[c];
        let editable = self.editable(out, r, c);
        if let (Some((note, key)), Some(edit)) = (editable, &mut look.edit) {
            if edit.note == note && edit.col == c {
                let resp =
                    ui.add(egui::TextEdit::singleline(&mut edit.text).desired_width(f32::INFINITY));
                if std::mem::take(&mut edit.focus) {
                    resp.request_focus();
                } else if !resp.has_focus() {
                    if !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        let list = matches!(v, Value::List(_))
                            || (v.is_empty() && matches!(key, "tags" | "aliases"));
                        let shape = shape_of_edit(&edit.text, list, matches!(v, Value::Str(_)));
                        self.set(note, key, shape);
                    }
                    look.edit = None;
                }
                return;
            }
        }
        if let (Value::Bool(b), Some((note, key))) = (v, editable) {
            let mut on = *b;
            if ui.checkbox(&mut on, "").changed() {
                self.set(note, key, Shape::text(on.to_string()));
            }
            return;
        }
        self.value(ui, v, false);
    }

    /// Leaves out the space before what comes next in a row.
    fn join(ui: &mut Ui) {
        ui.add_space(-ui.spacing().item_spacing.x);
    }

    fn list(&self, ui: &mut Ui, rows: &[&OutRow]) {
        for r in rows {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.label("•");
                for (i, v) in r.cells.iter().enumerate() {
                    if i > 0 && !v.is_empty() {
                        if i == 1 {
                            Self::join(ui);
                        }
                        ui.label(if i == 1 { ":" } else { "·" });
                    }
                    self.value(ui, v, false);
                }
            });
        }
    }

    fn cards(&self, ui: &mut Ui, out: &Output, rows: &[&OutRow]) {
        let avail = ui.available_width();
        let gap = 8.0;
        let per_row = ((avail + gap) / (190.0 + gap)).floor().max(1.0);
        let width = (avail - gap * (per_row - 1.0)) / per_row;
        let pictures = rows.iter().any(|r| r.image.is_some());
        for line in rows.chunks(per_row as usize) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for r in line {
                    egui::Frame::group(ui.style())
                        .fill(ui.visuals().faint_bg_color)
                        .show(ui, |ui| {
                            let inner = width - 14.0;
                            ui.set_width(inner);
                            ui.vertical(|ui| self.card(ui, out, r, inner, pictures));
                        });
                }
            });
        }
    }

    fn card(&self, ui: &mut Ui, out: &Output, r: &OutRow, width: f32, pictures: bool) {
        ui.spacing_mut().item_spacing = vec2(4.0, 3.0);
        if pictures {
            let size = vec2(width, width * 0.6);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            if let Some(src) = &r.image {
                let of = r.note.map(|i| self.vault.notes[i].path.as_path());
                let base = crate::md_images::base_uri(of);
                let uri = crate::md_images::resolve(src, &base);
                let image = egui::Image::from_uri(uri).show_loading_spinner(false);
                let natural = image.load_and_calc_size(ui, size).unwrap_or(size);
                let fit = (size.x / natural.x).min(size.y / natural.y).min(1.0);
                let at = egui::Rect::from_center_size(rect.center(), natural * fit);
                image.paint_at(ui, at);
            }
        }
        for (c, v) in r.cells.iter().enumerate() {
            if c == 0 {
                self.value(ui, v, true);
                continue;
            }
            if v.is_empty() {
                continue;
            }
            ui.label(RichText::new(&out.columns[c].0).weak().small());
            ui.horizontal_wrapped(|ui| self.value(ui, v, false));
        }
    }

    /// A value: links and tags can be clicked.
    fn value(&self, ui: &mut Ui, v: &Value, strong: bool) {
        let rich = |s: String| {
            let t = RichText::new(s);
            if strong {
                t.strong()
            } else {
                t
            }
        };
        match v {
            Value::Null => {}
            Value::Bool(b) => {
                ui.add_enabled(false, egui::Checkbox::without_text(&mut b.clone()));
            }
            Value::Link(l) => {
                let missing = l.note.is_none();
                let mut text = rich(l.label().to_string()).color(self.link);
                if missing {
                    text = text.italics();
                }
                let resp = ui.add(egui::Label::new(text).sense(Sense::click()).truncate());
                let resp = match l.note {
                    Some(i) => resp.on_hover_text(&self.vault.notes[i].rel),
                    None => resp.on_hover_text(format!("{}: no such note yet", l.target)),
                };
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    self.actions.borrow_mut().push(match l.note {
                        Some(i) => Action::Open(self.vault.notes[i].path.clone()),
                        None => Action::Follow(l.target.clone()),
                    });
                }
            }
            Value::Note(i) | Value::File(i) => {
                let n = &self.vault.notes[*i];
                let link = super::value::Link {
                    target: n.rel.clone(),
                    display: Some(n.name.clone()),
                    note: Some(*i),
                };
                self.value(ui, &Value::Link(link), strong);
            }
            Value::List(l) => {
                for (i, x) in l.iter().enumerate() {
                    if i > 0 && !matches!(x, Value::Str(s) if s.starts_with('#')) {
                        Self::join(ui);
                        ui.label(",");
                    }
                    self.value(ui, x, strong);
                }
            }
            Value::Str(s) if s.starts_with("https://") || s.starts_with("http://") => {
                ui.add(egui::Hyperlink::from_label_and_url(
                    rich(s.clone()).color(self.link),
                    s,
                ));
            }
            Value::Str(s) if s.len() > 1 && s.starts_with('#') && !s.contains(' ') => {
                let resp = ui
                    .add(egui::Label::new(rich(s.clone()).color(self.link)).sense(Sense::click()))
                    .on_hover_text("Show the notes with this tag");
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    self.actions.borrow_mut().push(Action::Tag(s.clone()));
                }
            }
            v => {
                // the label shows its whole text on hover when it is cut
                let text = v.text().replace('\n', " ");
                ui.add(egui::Label::new(rich(text)).truncate());
            }
        }
    }

    /// After the preview is drawn: does what was clicked.
    pub fn finish(&self, app: &mut App, ctx: &egui::Context) {
        for a in self.actions.take() {
            match a {
                Action::Open(path) => {
                    crate::wiki::open(app, &path);
                }
                Action::Follow(name) => crate::wiki::follow(app, ctx, &name, None),
                Action::Tag(tag) => {
                    app.wiki.tags.query = tag;
                    if !app.panels.is_open(crate::panels::Panel::Tags) {
                        app.panels.toggle(crate::panels::Panel::Tags);
                    }
                }
                Action::Set { path, key, shape } => {
                    crate::note_props::edit_note(app, ctx, &path, move |text| {
                        crate::front_matter::set(text, &key, &shape)
                    });
                }
            }
        }
    }
}

fn error(ui: &mut Ui, error: &str, src: &str) {
    egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .inner_margin(egui::Margin::same(6))
        .corner_radius(3.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(crate::said!("Query: {error}")).color(ui.visuals().error_fg_color),
            );
            ui.label(RichText::new(src.trim_end()).monospace());
        });
}

/// The rows as they are copied: with the group in front when there is one.
fn lines(out: &Output, cell: impl Fn(&Value) -> String) -> Vec<Vec<String>> {
    let mut head: Vec<String> = out.columns.iter().map(|(n, _)| n.clone()).collect();
    let grouped = out.groups.iter().any(|g| g.key.is_some());
    if grouped {
        head.insert(0, out.group.clone().unwrap_or_default());
    }
    let mut all = vec![head];
    for g in &out.groups {
        for r in &g.rows {
            let mut line: Vec<String> = r.cells.iter().map(&cell).collect();
            if grouped {
                line.insert(0, g.key.as_ref().map(&cell).unwrap_or_default());
            }
            all.push(line);
        }
    }
    all
}

pub fn to_markdown(out: &Output) -> String {
    let mut text = String::new();
    for (i, line) in lines(out, Value::source).iter().enumerate() {
        let cells: Vec<String> = line
            .iter()
            .map(|c| c.replace('|', "\\|").replace('\n', " "))
            .collect();
        text.push_str(&format!("| {} |\n", cells.join(" | ")));
        if i == 0 {
            text.push_str(&format!("|{}\n", " --- |".repeat(line.len())));
        }
    }
    text
}

pub fn to_csv(out: &Output) -> String {
    let mut text = String::new();
    for line in lines(out, Value::text) {
        let cells: Vec<String> = line
            .iter()
            .map(|c| {
                if c.contains([',', '"', '\n', '\r']) {
                    format!("\"{}\"", c.replace('"', "\"\""))
                } else {
                    c.clone()
                }
            })
            .collect();
        text.push_str(&cells.join(","));
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_query_blocks() {
        assert!(super::has_query("a\n```dataview\nLIST\n```"));
        assert!(super::has_query("> ~~~ base\n"));
        assert!(!super::has_query("```sql query\n```\nquery"));
    }
}
