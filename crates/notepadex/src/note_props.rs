//! Beyond Notepad++: View > Properties, the front matter of the current
//! note as fields, as in Obsidian.
//!
//! Each property is a row: its kind (a menu to change it, move the
//! property or take it out), its name and its value. Texts, numbers and
//! dates are edit fields, true and false a check box, and lists show
//! their items. The names and values that other notes use are offered.
//! The document follows each change as one step that can be undone, and
//! only the lines of that property change (crate::front_matter).

use crate::app::App;
use crate::front_matter::{self, Edit, Entry, Shape};
use crate::note_query::value::{self, parse_date, parse_num, typed, Value, DAY};
use egui::{Id, RichText, Ui};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

pub const CMD_PROPERTIES: i32 = 907_400;
pub const CMD_ADD_PROPERTY: i32 = 907_401;
pub const CMD_INSERT_QUERY: i32 = 907_402;

pub const TITLE: &str = "Properties";

/// The most values of a property offered.
const MAX_OFFERED: usize = 30;

/// What Notes: Insert Query inserts.
const QUERY_TEMPLATE: &str = "```dataview\nTABLE file.tags AS \"Tags\", file.mtime AS \"Modified\"\nSORT file.mtime DESC\nLIMIT 20\n```\n";

pub fn handles(id: i32) -> bool {
    matches!(id, CMD_PROPERTIES | CMD_ADD_PROPERTY | CMD_INSERT_QUERY)
}

pub fn palette_entries() -> Vec<(String, i32)> {
    vec![
        (format!("View: {TITLE}"), CMD_PROPERTIES),
        ("Notes: Add Property".to_string(), CMD_ADD_PROPERTY),
        ("Notes: Insert Query".to_string(), CMD_INSERT_QUERY),
    ]
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    use crate::panels::Panel;
    match id {
        CMD_PROPERTIES => app.panels.toggle(Panel::Properties),
        CMD_ADD_PROPERTY => {
            if !app.panels.is_open(Panel::Properties) {
                app.panels.toggle(Panel::Properties);
            }
            app.note_props.focus_add = true;
        }
        CMD_INSERT_QUERY => {
            let i = current(app);
            if app.tabs[i].view.read_only {
                app.notify(ctx, "The document is read-only");
                return;
            }
            let doc = &mut app.tabs[i].doc;
            // on lines of its own
            let caret = doc.sel.caret;
            let line = doc.line_of(caret);
            let empty = doc.line_text(line).trim().is_empty();
            let at = if empty {
                doc.line_start(line)
            } else {
                doc.line_end(line)
            };
            let before = if empty { "" } else { "\n\n" };
            doc.replace_range(at, at, &format!("{before}{QUERY_TEMPLATE}"));
            if !app.panels.is_open(Panel::MarkdownPreview) {
                app.panels.toggle(Panel::MarkdownPreview);
            }
        }
        _ => {}
    }
}

/// The tab whose document is the current one.
fn current(app: &App) -> usize {
    crate::views::document_index(app, app.active.min(app.tabs.len() - 1))
}

// ----- changing a note -----------------------------------------------------------

/// Changes the document of tab `i` as `change` says, as one step to undo;
/// the caret stays where it is in the text.
fn edit_tab(
    app: &mut App,
    ctx: &egui::Context,
    i: usize,
    change: impl FnOnce(&str) -> Option<Edit>,
) {
    if app.tabs[i].view.read_only {
        app.notify(ctx, "The document is read-only");
        return;
    }
    let doc = &mut app.tabs[i].doc;
    let text = doc.text();
    let Some(e) = change(&text) else { return };
    let start = text[..e.start].chars().count();
    let end = start + text[e.start..e.end].chars().count();
    let sel = doc.sel;
    let before = doc.len_chars();
    doc.replace_range(start, end, &e.text);
    let after = doc.len_chars();
    let moved = |p: usize| {
        if p < start || (p == start && end > start) {
            p
        } else if p >= end {
            p + after - before
        } else {
            p.min(end + after - before)
        }
    };
    doc.select(moved(sel.anchor), moved(sel.caret));
}

/// Changes the note at `path`: in its tab when it is open (it is then
/// saved as any document), else its file.
pub fn edit_note(
    app: &mut App,
    ctx: &egui::Context,
    path: &Path,
    change: impl FnOnce(&str) -> Option<Edit> + 'static,
) {
    let tab = app
        .tabs
        .iter()
        .position(|t| t.doc.path.as_deref() == Some(path));
    if let Some(i) = tab {
        let i = crate::views::document_index(app, i);
        edit_tab(app, ctx, i, change);
        return;
    }
    // (the web app reads the file first)
    let (path, ctx) = (path.to_path_buf(), ctx.clone());
    crate::platform::with_files(app, vec![path.clone()], move |app| {
        edit_on_disk(app, &ctx, &path, change);
    });
}

fn edit_on_disk(
    app: &mut App,
    ctx: &egui::Context,
    path: &Path,
    change: impl FnOnce(&str) -> Option<Edit>,
) {
    if crate::drives::refuses(app, path) {
        return;
    }
    match edit_file(path, change) {
        Ok(Some(text)) => {
            crate::wiki::note_written(app, path, &text);
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            app.notify(ctx, crate::said!("Saved \"{name}\""));
        }
        Ok(None) => {}
        Err(e) => app.dialogs.message(
            "Edit property failed",
            crate::said!("Cannot change \"{}\".\n{e}", path.display()),
        ),
    }
}

/// Changes a file that is not open, in its own encoding. The new text, or
/// None when there was nothing to change.
fn edit_file(
    path: &Path,
    change: impl FnOnce(&str) -> Option<Edit>,
) -> std::io::Result<Option<String>> {
    let bytes = nex_core::fs::read(path)?;
    let mut doc = nex_core::Document::load(path)?;
    // what would not be written back as it was read is left alone
    if doc.file_bytes()? != bytes {
        return Err(std::io::Error::other(
            "Its encoding cannot be kept. Open the note to change it.",
        ));
    }
    let text = doc.text();
    let Some(e) = change(&text) else {
        return Ok(None);
    };
    let start = text[..e.start].chars().count();
    let end = start + text[e.start..e.end].chars().count();
    doc.replace_range(start, end, &e.text);
    doc.write_to(path)?;
    Ok(Some(doc.text()))
}

// ----- kinds ----------------------------------------------------------------------

/// How a property is shown and edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Text,
    List,
    Number,
    Checkbox,
    Date,
    DateTime,
}

impl Kind {
    const ALL: [Kind; 6] = [
        Kind::Text,
        Kind::List,
        Kind::Number,
        Kind::Checkbox,
        Kind::Date,
        Kind::DateTime,
    ];

    fn label(self) -> &'static str {
        match self {
            Kind::Text => "Text",
            Kind::List => "List",
            Kind::Number => "Number",
            Kind::Checkbox => "Checkbox",
            Kind::Date => "Date",
            Kind::DateTime => "Date & time",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Kind::Text => "Aa",
            Kind::List => "☰",
            Kind::Number => "#",
            Kind::Checkbox => "☑",
            Kind::Date => "📅",
            Kind::DateTime => "🕓",
        }
    }
}

/// The kind of a value; None when it is empty and says nothing.
fn kind_of(shape: &Shape) -> Option<Kind> {
    Some(match shape {
        Shape::Empty | Shape::Raw { .. } => return None,
        Shape::List(_) => Kind::List,
        Shape::Scalar { quoted: true, .. } => Kind::Text,
        Shape::Scalar { text, .. } => match typed(text) {
            Value::Num(_) => Kind::Number,
            Value::Bool(_) => Kind::Checkbox,
            Value::Date { time: false, .. } => Kind::Date,
            Value::Date { time: true, .. } => Kind::DateTime,
            _ => Kind::Text,
        },
    })
}

/// A text that stays one: in quotes when it looks like something else.
fn text_shape(text: &str) -> Shape {
    value::shape_of_edit(text, false, true)
}

/// The value turned into another kind. `now` is local seconds.
fn convert(shape: &Shape, to: Kind, now: i64) -> Shape {
    let values = shape.values();
    let text = values.join(", ");
    let date = |time: bool| {
        let secs = match parse_date(text.trim()) {
            Some(Value::Date { secs, .. }) => secs,
            _ => now,
        };
        let secs = if time {
            secs
        } else {
            secs.div_euclid(DAY) * DAY
        };
        Shape::text(date_text(secs, time))
    };
    match to {
        Kind::Text => text_shape(&text),
        Kind::List => Shape::List(values),
        Kind::Number => Shape::text(value::num_text(parse_num(text.trim()).unwrap_or(0.0))),
        Kind::Checkbox => {
            let on = matches!(
                text.trim().to_lowercase().as_str(),
                "true" | "yes" | "y" | "on" | "x" | "1" | "done"
            );
            Shape::text(on.to_string())
        }
        Kind::Date => date(false),
        Kind::DateTime => date(true),
    }
}

fn date_text(secs: i64, time: bool) -> String {
    let day = crate::edit_ops::format_date_time("yyyy-MM-dd", secs);
    if time {
        // the T of ISO 8601, as Obsidian writes it
        let t = crate::edit_ops::format_date_time("HH:mm:ss", secs);
        format!("{day}T{t}")
    } else {
        day
    }
}

// ----- what other notes use -----------------------------------------------------------

/// A property as the notes of the vault use it.
#[derive(Debug, Clone, Default)]
struct Known {
    name: String,
    count: usize,
    kinds: HashMap<Kind, usize>,
    /// The values, the most used first.
    values: Vec<(String, usize)>,
}

impl Known {
    fn kind(&self) -> Option<Kind> {
        // the same for the same notes, whatever the map's order
        Kind::ALL
            .into_iter()
            .filter(|k| self.kinds.contains_key(k))
            .max_by_key(|k| self.kinds[k])
    }
}

fn known_of<'a>(
    metas: impl Iterator<Item = &'a crate::note_meta::NoteMeta>,
) -> BTreeMap<String, Known> {
    let mut out: BTreeMap<String, Known> = BTreeMap::new();
    let mut values: HashMap<String, HashMap<String, usize>> = HashMap::new();
    for m in metas {
        for p in &m.props {
            let id = p.key.to_lowercase().replace(' ', "-");
            let k = out.entry(id.clone()).or_default();
            if k.name.is_empty() {
                k.name = p.key.clone();
            }
            k.count += 1;
            let shape = match (p.list, p.values.first()) {
                (true, _) => Shape::List(Vec::new()),
                (false, None) => Shape::Empty,
                (false, Some(v)) => Shape::Scalar {
                    text: v.clone(),
                    quoted: p.quoted,
                },
            };
            if p.raw {
                continue;
            }
            if let Some(kind) = kind_of(&shape) {
                *k.kinds.entry(kind).or_default() += 1;
            }
            let seen = values.entry(id).or_default();
            for v in p.values.iter().filter(|v| v.chars().count() <= 80) {
                *seen.entry(v.clone()).or_default() += 1;
            }
        }
    }
    for (id, seen) in values {
        if let Some(k) = out.get_mut(&id) {
            k.values = seen.into_iter().collect();
            k.values
                .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| value::natural(&a.0, &b.0)));
        }
    }
    out
}

// ----- the panel ------------------------------------------------------------------------

/// The field that is being edited.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Field {
    Name(String),
    Value(String),
}

/// What was typed into a field and is not in the document yet.
#[derive(Debug, Clone)]
struct Typed {
    tab: u64,
    field: Field,
    kind: Kind,
    text: String,
    /// The frame it was last shown in.
    pass: u64,
}

#[derive(Default)]
pub struct State {
    typed: Option<Typed>,
    /// The new item of each list: its property and text.
    item: Option<(String, String)>,
    /// The name typed under Add property.
    add: String,
    focus_add: bool,
    known: BTreeMap<String, Known>,
    known_for: Option<u64>,
    /// The month a calendar shows: (year, month).
    month: Option<(i64, u32)>,
}

/// A change the panel asks for.
enum Change {
    Set(String, Shape),
    Remove(String),
    Rename(String, String),
    Shift(String, bool),
    Follow(String),
}

/// What a typed value becomes; None when it is none of its kind.
fn shape_of(text: &str, kind: Kind) -> Option<Shape> {
    let t = text.trim();
    if t.is_empty() {
        return Some(Shape::Empty);
    }
    match kind {
        Kind::Number => parse_num(t).map(|_| Shape::text(t)),
        Kind::Date | Kind::DateTime => parse_date(t).map(|_| Shape::text(t)),
        _ => Some(text_shape(text)),
    }
}

fn change_of(t: &Typed) -> Option<Change> {
    match &t.field {
        Field::Name(key) => Some(Change::Rename(key.clone(), t.text.clone())),
        Field::Value(key) => shape_of(&t.text, t.kind).map(|s| Change::Set(key.clone(), s)),
    }
}

fn apply(app: &mut App, ctx: &egui::Context, tab: usize, change: Change) {
    match change {
        Change::Set(key, shape) => edit_tab(app, ctx, tab, |t| front_matter::set(t, &key, &shape)),
        Change::Remove(key) => edit_tab(app, ctx, tab, |t| front_matter::remove(t, &key)),
        Change::Shift(key, up) => edit_tab(app, ctx, tab, |t| front_matter::shift(t, &key, up)),
        Change::Follow(name) => crate::wiki::follow(app, ctx, &name, None),
        Change::Rename(key, new) => {
            let new = new.trim().to_string();
            if new.is_empty() || new == key {
                return;
            }
            let taken = front_matter::read(&app.tabs[tab].doc.text()).is_some_and(|f| {
                f.entries.iter().any(|e| {
                    front_matter::same_key(&e.key, &new) && !front_matter::same_key(&e.key, &key)
                })
            });
            if taken {
                app.notify(ctx, format!("The note already has a property \"{new}\""));
                return;
            }
            edit_tab(app, ctx, tab, |t| front_matter::rename(t, &key, &new));
        }
    }
}

/// An edit field of the panel. What is typed is kept in `State::typed`
/// until Enter or a click elsewhere; Escape drops it.
fn field(ui: &mut Ui, s: &mut State, tab: u64, f: Field, kind: Kind, now: &str, width: f32) {
    let pass = ui.ctx().cumulative_pass_nr();
    let mine = s
        .typed
        .as_ref()
        .is_some_and(|t| t.tab == tab && t.field == f);
    let mut text = match &s.typed {
        Some(t) if mine => t.text.clone(),
        _ => now.to_string(),
    };
    let ok = matches!(f, Field::Name(_)) || shape_of(&text, kind).is_some();
    let mut edit = egui::TextEdit::singleline(&mut text)
        .id(Id::unique(("note_prop", tab, format!("{f:?}"))))
        .desired_width(width);
    if !ok {
        edit = edit.text_color(ui.visuals().error_fg_color);
    }
    if kind == Kind::Text && matches!(f, Field::Value(_)) {
        edit = edit.hint_text("Empty");
    }
    let resp = ui.add(edit);
    let resp = match (ok, kind) {
        (true, _) => resp,
        (false, Kind::Number) => resp.on_hover_text("Not a number"),
        (false, _) => resp.on_hover_text("Write the date as 2026-12-24 or 2026-12-24T10:30"),
    };
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if resp.lost_focus() && escape {
        s.typed = None;
    } else if resp.changed() || (mine && resp.has_focus()) {
        s.typed = Some(Typed {
            tab,
            field: f,
            kind,
            text,
            pass,
        });
    }
}

/// View > Properties.
pub fn panel_ui(app: &mut App, ui: &mut Ui) {
    // the panel keeps its size whatever it shows
    let room = ui.available_rect_before_wrap();
    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(room));
    inside.set_clip_rect(room.intersect(ui.clip_rect()));
    fields_ui(app, &mut inside);
    ui.allocate_rect(room, egui::Sense::hover());
}

fn fields_ui(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let pass = ctx.cumulative_pass_nr();
    // a field that lost the focus, or is no longer shown: into its document
    let left = app.note_props.typed.as_ref().is_some_and(|t| {
        let id = Id::unique(("note_prop", t.tab, format!("{:?}", t.field)));
        t.pass + 2 < pass || ctx.memory(|m| !m.has_focus(id))
    });
    if left {
        if let Some(t) = app.note_props.typed.take() {
            let tab = app.tabs.iter().position(|x| x.id == t.tab);
            if let (Some(tab), Some(c)) = (tab, change_of(&t)) {
                apply(app, &ctx, tab, c);
            }
        }
    }
    let index = current(app);
    let tab = &app.tabs[index];
    if !tab.view.wiki_links {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.add_space(6.0);
            ui.label("Open a Markdown or text note to see its properties here.");
        });
        return;
    }
    let tab_id = tab.id;
    let text = tab.doc.text();
    let entries = front_matter::read(&text)
        .map(|f| f.entries)
        .unwrap_or_default();
    let vault = crate::wiki::vault(app);
    if app.note_props.known_for != Some(vault.generation) {
        app.note_props.known = known_of(vault.notes.iter().map(|n| &*n.meta));
        app.note_props.known_for = Some(vault.generation);
    }
    let link = app.theme.link;
    let s = &mut app.note_props;
    let mut change = None;
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if entries.is_empty() {
                        ui.label(
                            RichText::new("This note has no properties yet.")
                                .color(ui.visuals().weak_text_color()),
                        );
                    }
                    for (i, e) in entries.iter().enumerate() {
                        ui.push_id(("prop", i), |ui| {
                            row(ui, s, tab_id, e, link, &mut change);
                        });
                    }
                    ui.add_space(4.0);
                    add_row(ui, s, &entries, &mut change);
                });
        });
    if let Some(c) = change {
        // a field still open goes first, so that it is not lost
        if let Some(t) = app.note_props.typed.take() {
            if let Some(first) = change_of(&t).filter(|_| t.tab == tab_id) {
                apply(app, &ctx, index, first);
            }
        }
        apply(app, &ctx, index, c);
    }
}

fn known_kind(s: &State, key: &str) -> Kind {
    let id = key.to_lowercase().replace(' ', "-");
    if matches!(id.as_str(), "tags" | "aliases" | "cssclasses") {
        return Kind::List;
    }
    s.known.get(&id).and_then(Known::kind).unwrap_or(Kind::Text)
}

/// The values of property `key` in other notes, without `but`.
fn offered(s: &State, key: &str, but: &[String]) -> Vec<String> {
    let id = key.to_lowercase().replace(' ', "-");
    s.known.get(&id).map_or(Vec::new(), |k| {
        k.values
            .iter()
            .map(|(v, _)| v.clone())
            .filter(|v| !but.contains(v))
            .take(MAX_OFFERED)
            .collect()
    })
}

fn row(
    ui: &mut Ui,
    s: &mut State,
    tab: u64,
    e: &Entry,
    link: egui::Color32,
    change: &mut Option<Change>,
) {
    let raw = matches!(e.shape, Shape::Raw { .. });
    let kind = kind_of(&e.shape).unwrap_or_else(|| known_kind(s, &e.key));
    let key = &e.key;
    let line = ui.available_width();
    let name_w = (line * 0.3).clamp(60.0, 150.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let icon = if raw { "{}" } else { kind.icon() };
        let menu = egui::Button::new(RichText::new(icon).small()).min_size(egui::vec2(30.0, 0.0));
        let (resp, _) = egui::containers::menu::MenuButton::from_button(menu).ui(ui, |ui| {
            if !raw {
                ui.label(RichText::new("Kind").weak());
                for k in Kind::ALL {
                    if ui
                        .selectable_label(k == kind, format!("{}  {}", k.icon(), k.label()))
                        .clicked()
                    {
                        let to = convert(&e.shape, k, crate::platform::clock_secs());
                        *change = Some(Change::Set(key.clone(), to));
                        ui.close();
                    }
                }
                ui.separator();
            }
            for (label, up) in [("Move Up", true), ("Move Down", false)] {
                if ui.button(label).clicked() {
                    *change = Some(Change::Shift(key.clone(), up));
                    ui.close();
                }
            }
            ui.separator();
            if ui.button("Remove Property").clicked() {
                *change = Some(Change::Remove(key.clone()));
                ui.close();
            }
        });
        crate::a11y::rename(&resp, &format!("{key}: {}", kind.label()));
        resp.on_hover_text(if raw { "YAML" } else { kind.label() });
        field(
            ui,
            s,
            tab,
            Field::Name(key.clone()),
            Kind::Text,
            key,
            name_w,
        );
        if let Shape::Raw { source, text } = &e.shape {
            ui.add(
                egui::Label::new(RichText::new(text.as_ref().unwrap_or(source)).monospace()).wrap(),
            )
            .on_hover_text("This YAML is changed in the note's text");
            return;
        }
        let now = e.shape.values().join(", ");
        let width = (ui.available_width() - 28.0).max(40.0);
        match kind {
            Kind::Checkbox => {
                let mut on = now.eq_ignore_ascii_case("true");
                let resp = ui.checkbox(&mut on, "");
                crate::a11y::rename(&resp, key);
                if resp.changed() {
                    *change = Some(Change::Set(key.clone(), Shape::text(on.to_string())));
                }
            }
            Kind::List => list(ui, s, key, &e.shape.values(), link, change),
            Kind::Number => field(ui, s, tab, Field::Value(key.clone()), kind, &now, width),
            Kind::Date | Kind::DateTime => {
                field(ui, s, tab, Field::Value(key.clone()), kind, &now, width);
                calendar_button(ui, s, key, &now, kind == Kind::DateTime, change);
            }
            Kind::Text => {
                let to = value::Link::parse(&now);
                let follow = if to.is_some() { 26.0 } else { 0.0 };
                field(
                    ui,
                    s,
                    tab,
                    Field::Value(key.clone()),
                    kind,
                    &now,
                    width - follow,
                );
                if let Some(l) = to {
                    if ui
                        .small_button("➡")
                        .on_hover_text(crate::said!("Open {}", l.label()))
                        .clicked()
                    {
                        *change = Some(Change::Follow(l.target));
                    }
                }
                let values = offered(s, key, std::slice::from_ref(&now));
                if !values.is_empty() {
                    let menu = ui.menu_button("⏷", |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(260.0)
                            .show(ui, |ui| {
                                for v in values {
                                    if ui.button(&v).clicked() {
                                        s.typed = None;
                                        *change = Some(Change::Set(key.clone(), text_shape(&v)));
                                        ui.close();
                                    }
                                }
                            });
                    });
                    crate::a11y::rename(&menu.response, &crate::said!("Values of {key}"));
                    menu.response.on_hover_text("Values other notes have");
                }
            }
        }
    });
}

/// The items of a list, each with a button that takes it out, and a field
/// that adds one.
fn list(
    ui: &mut Ui,
    s: &mut State,
    key: &str,
    items: &[String],
    link: egui::Color32,
    change: &mut Option<Change>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 3.0);
        for (i, item) in items.iter().enumerate() {
            // an item that does not fit goes on the next line whole
            let font = egui::TextStyle::Body.resolve(ui.style());
            let shown = value::Link::parse(item).map_or(item.clone(), |l| l.label().to_string());
            let wide = ui.painter().layout_no_wrap(shown, font, link).size().x + 30.0;
            if i > 0 && ui.available_size_before_wrap().x < wide {
                ui.end_row();
            }
            egui::Frame::new()
                .fill(ui.visuals().widgets.inactive.weak_bg_fill)
                .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                .corner_radius(8.0)
                .inner_margin(egui::Margin::symmetric(6, 1))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    match value::Link::parse(item) {
                        Some(l) => {
                            let label = egui::Label::new(RichText::new(l.label()).color(link))
                                .sense(egui::Sense::click());
                            if ui.add(label).on_hover_text("Open the note").clicked() {
                                *change = Some(Change::Follow(l.target));
                            }
                        }
                        None => {
                            ui.label(item);
                        }
                    }
                    let x = ui.add(
                        egui::Label::new(RichText::new("×").weak()).sense(egui::Sense::click()),
                    );
                    crate::a11y::rename(&x, &crate::said!("Remove {item}"));
                    if x.on_hover_text("Remove").clicked() {
                        let mut items = items.to_vec();
                        items.remove(i);
                        *change = Some(Change::Set(key.to_string(), Shape::List(items)));
                    }
                });
        }
        let mut text = match &s.item {
            Some((k, t)) if k == key => t.clone(),
            _ => String::new(),
        };
        let resp = ui.add(
            egui::TextEdit::singleline(&mut text)
                .id(Id::unique(("note_prop_item", key)))
                .hint_text("Add…")
                .desired_width(70.0),
        );
        if resp.changed() {
            s.item = Some((key.to_string(), text.clone()));
        }
        let mut add = |item: String, s: &mut State| {
            s.item = None;
            if !item.is_empty() && !items.contains(&item) {
                let mut items = items.to_vec();
                items.push(item);
                *change = Some(Change::Set(key.to_string(), Shape::List(items)));
            }
        };
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            add(text.trim().to_string(), s);
            // the next item follows
            resp.request_focus();
        }
        let values = offered(s, key, items);
        if !values.is_empty() {
            let menu = ui.menu_button("⏷", |ui| {
                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for v in values {
                            if ui.button(&v).clicked() {
                                add(v, s);
                                ui.close();
                            }
                        }
                    });
            });
            crate::a11y::rename(&menu.response, &crate::said!("Values of {key}"));
            menu.response.on_hover_text("Values other notes have");
        }
    });
}

/// Picks a day; the time of a date and time stays.
fn calendar_button(
    ui: &mut Ui,
    s: &mut State,
    key: &str,
    now: &str,
    time: bool,
    change: &mut Option<Change>,
) {
    let today = crate::platform::clock_secs();
    let at = match parse_date(now) {
        Some(Value::Date { secs, .. }) => secs,
        _ => today,
    };
    let menu = egui::containers::menu::MenuButton::new("⏷")
        .config(
            egui::containers::menu::MenuConfig::new()
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
        )
        .ui(ui, |ui| {
            let (y, m) = s.month.unwrap_or_else(|| {
                let (y, m, _) = crate::commands::civil_from_days(at.div_euclid(DAY));
                (y, m)
            });
            let step = |by: i64| {
                let n = y * 12 + i64::from(m) - 1 + by;
                (n.div_euclid(12), n.rem_euclid(12) as u32 + 1)
            };
            let Some(first) = value::days_from_civil(y, m, 1) else {
                s.month = None;
                return;
            };
            ui.horizontal(|ui| {
                if ui.button("◀").clicked() {
                    s.month = Some(step(-1));
                }
                if ui.button("▶").clicked() {
                    s.month = Some(step(1));
                }
                let name = crate::edit_ops::format_date_time("MMMM yyyy", first * DAY);
                ui.label(RichText::new(name).strong());
            });
            let mut pick = None;
            egui::Grid::new("calendar")
                .spacing([2.0, 2.0])
                .show(ui, |ui| {
                    for d in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
                        ui.label(RichText::new(d).weak().small());
                    }
                    ui.end_row();
                    let start = first - (first + 3).rem_euclid(7);
                    for week in 0..6 {
                        for day in 0..7 {
                            let day = start + week * 7 + day;
                            let (_, month, d) = crate::commands::civil_from_days(day);
                            let mut text = RichText::new(format!("{d:2}"));
                            if month != m {
                                text = text.weak();
                            }
                            if day == today.div_euclid(DAY) {
                                text = text.strong().underline();
                            }
                            let on = day == at.div_euclid(DAY) && !now.is_empty();
                            if ui.selectable_label(on, text).clicked() {
                                pick = Some(day);
                            }
                        }
                        ui.end_row();
                    }
                });
            if ui.button("Today").clicked() {
                pick = Some(today.div_euclid(DAY));
            }
            if let Some(day) = pick {
                let secs = day * DAY + at.rem_euclid(DAY);
                s.typed = None;
                *change = Some(Change::Set(
                    key.to_string(),
                    Shape::text(date_text(secs, time)),
                ));
                ui.close();
            }
        });
    if menu.1.is_none() {
        // the next calendar starts at its own date
        if menu.0.clicked() {
            s.month = None;
        }
    }
    crate::a11y::rename(&menu.0, &crate::said!("Pick {key}"));
}

/// The field that adds a property, and the names other notes use.
fn add_row(ui: &mut Ui, s: &mut State, entries: &[Entry], change: &mut Option<Change>) {
    let mut name = None;
    ui.horizontal(|ui| {
        let resp = ui.add(
            egui::TextEdit::singleline(&mut s.add)
                .hint_text("Add property")
                .desired_width((ui.available_width() - 60.0).clamp(60.0, 220.0)),
        );
        if std::mem::take(&mut s.focus_add) {
            resp.request_focus();
        }
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let plus = ui.button("+").on_hover_text("Add the property");
        crate::a11y::rename(&plus, "Add property");
        if enter || plus.clicked() {
            name = Some(s.add.trim().to_string());
        }
        let has = |id: &str| entries.iter().any(|e| front_matter::same_key(&e.key, id));
        let mut known: Vec<&Known> = s.known.values().filter(|k| !has(&k.name)).collect();
        known.sort_by_key(|k| std::cmp::Reverse(k.count));
        let mut names: Vec<String> = known.iter().map(|k| k.name.clone()).collect();
        for usual in ["tags", "aliases"] {
            if !has(usual) && !names.iter().any(|n| n.eq_ignore_ascii_case(usual)) {
                names.push(usual.to_string());
            }
        }
        names.truncate(MAX_OFFERED);
        if !names.is_empty() {
            let menu = ui.menu_button("⏷", |ui| {
                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for n in names {
                            if ui.button(&n).clicked() {
                                name = Some(n);
                                ui.close();
                            }
                        }
                    });
            });
            crate::a11y::rename(&menu.response, "Properties of other notes");
            menu.response.on_hover_text("Properties other notes have");
        }
    });
    let Some(name) = name.filter(|n| !n.is_empty()) else {
        return;
    };
    s.add.clear();
    // the one there is stays as it is
    if entries
        .iter()
        .any(|e| front_matter::same_key(&e.key, &name))
    {
        return;
    }
    let shape = match known_kind(s, &name) {
        Kind::List => Shape::List(Vec::new()),
        Kind::Checkbox => Shape::text("false"),
        _ => Shape::Empty,
    };
    *change = Some(Change::Set(name, shape));
}

/// The properties of a note at the top of its Markdown Preview.
pub fn preview_ui(ui: &mut Ui, front: &front_matter::Front) {
    if front.entries.is_empty() {
        return;
    }
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::Grid::new("note_properties")
            .num_columns(2)
            .spacing([16.0, 3.0])
            .show(ui, |ui| {
                for e in &front.entries {
                    ui.label(RichText::new(&e.key).weak());
                    let text = match &e.shape {
                        Shape::Raw { source, text } => text.clone().unwrap_or(source.clone()),
                        s => s
                            .values()
                            .iter()
                            .map(|v| match value::Link::parse(v) {
                                Some(l) => l.label().to_string(),
                                None => v.clone(),
                            })
                            .collect::<Vec<_>>()
                            .join(", "),
                    };
                    ui.add(egui::Label::new(text).wrap());
                    ui.end_row();
                }
            });
    });
    ui.add_space(6.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_and_conversions() {
        let q = |t: &str| Shape::Scalar {
            text: t.into(),
            quoted: true,
        };
        assert_eq!(kind_of(&Shape::text("5")), Some(Kind::Number));
        assert_eq!(kind_of(&q("5")), Some(Kind::Text));
        assert_eq!(kind_of(&Shape::text("2026-12-24")), Some(Kind::Date));
        assert_eq!(kind_of(&Shape::Empty), None);
        assert_eq!(convert(&Shape::text("5"), Kind::Text, 0), q("5"));
        assert_eq!(convert(&q("5"), Kind::Number, 0), Shape::text("5"));
        assert_eq!(
            convert(&Shape::text("a"), Kind::List, 0),
            Shape::List(vec!["a".into()])
        );
        assert_eq!(
            convert(&Shape::Empty, Kind::Date, DAY * 2 + 5),
            Shape::text("1970-01-03")
        );
        assert_eq!(
            convert(&Shape::text("2026-12-24"), Kind::DateTime, 0),
            Shape::text("2026-12-24T00:00:00")
        );
        assert_eq!(shape_of("x", Kind::Number), None);
        assert_eq!(shape_of("", Kind::Number), Some(Shape::Empty));
    }

    #[test]
    fn learns_from_other_notes() {
        let metas = [
            crate::note_meta::parse("---\nStatus: done\ndue: 2026-01-01\n---\n"),
            crate::note_meta::parse("---\nstatus: open\ndue: soon\n---\n"),
            crate::note_meta::parse("---\nstatus: open\ndue: 2026-02-01\n---\n"),
        ];
        let k = known_of(metas.iter());
        assert_eq!(k["status"].count, 3);
        assert_eq!(k["status"].values[0], ("open".to_string(), 2));
        assert_eq!(k["due"].kind(), Some(Kind::Date));
    }

    #[test]
    fn edits_files_in_their_encoding() {
        let dir = std::env::temp_dir().join(format!("nex-props-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("note.md");
        let write = |shape: Shape| edit_file(&path, |t| front_matter::set(t, "a", &shape));
        // UTF-8 with a byte order mark and Windows line endings
        std::fs::write(&path, "\u{feff}---\r\na: 1\r\n---\r\nčau\r\n").unwrap();
        assert!(write(Shape::text("2")).unwrap().is_some());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "\u{feff}---\r\na: 2\r\n---\r\nčau\r\n"
        );
        assert!(write(Shape::text("2")).unwrap().is_none());
        // UTF-16
        let utf16 = |s: &str| -> Vec<u8> {
            [0xff, 0xfe]
                .into_iter()
                .chain(s.encode_utf16().flat_map(u16::to_le_bytes))
                .collect()
        };
        std::fs::write(&path, utf16("---\na: 1\n---\nčau\n")).unwrap();
        write(Shape::text("2")).unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            utf16("---\na: 2\n---\nčau\n")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
