//! The panel: query, tree, and the list of what a query or a schema found.

use super::*;
use crate::scroll_menu::{ResponseExt as _, UiExt as _};
use egui::{pos2, vec2, Align2, Color32, FontId, Key, Rect, Sense, Ui};
use nex_data::query::Found;
use nex_data::Kind;
use std::hash::{DefaultHasher, Hash, Hasher};

pub struct Row {
    id: Id,
    depth: usize,
    /// The path of the node: what is open stays open when nodes come and go.
    hash: u64,
    open: bool,
    has_children: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum What {
    Value,
    Key,
}

/// The key or value being typed.
pub struct Editing {
    id: Id,
    what: What,
    text: String,
    focus: bool,
}

/// What the rows and menus asked for, done after the panel is drawn.
enum Act {
    Select(Id),
    Goto(Id),
    Toggle(Id),
    Edit(Id, What),
    Commit,
    Cancel,
    Op(Op, Option<Vec<usize>>),
    /// The operation, then type the key of the new node.
    Convert(Id, Format),
    Copy(String),
    Schema(Source),
    /// The schema the document names.
    Named,
    Command(i32),
}

struct Colours {
    key: Color32,
    text: Color32,
    number: Color32,
    word: Color32,
    dim: Color32,
}

fn colours(t: &crate::theme::Theme) -> Colours {
    // Catppuccin's, as the default themes of the editor
    let (key, text, number, word) = if t.is_dark() {
        (0x8CAAEE, 0xA6D189, 0xEF9F76, 0xCA9EE6)
    } else {
        (0x1E66F5, 0x2F7D20, 0xC2410C, 0x8839EF)
    };
    let c = |v: u32| Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
    Colours {
        key: c(key),
        text: c(text),
        number: c(number),
        word: c(word),
        dim: t.dim_text,
    }
}

/// The text of an element that holds nothing else, shown beside its name.
fn inline_text(tree: &Tree, id: Id) -> Option<Id> {
    if tree.node(id).kind != Kind::Element {
        return None;
    }
    let mut content = tree.node(id).children.iter().copied().filter(|c| {
        let n = tree.node(*c);
        n.kind != Kind::Attribute && !n.blank
    });
    let first = content.next()?;
    let only = content.next().is_none() && tree.node(first).kind == Kind::Text;
    only.then_some(first)
}

fn children(tree: &Tree, id: Id) -> impl Iterator<Item = Id> + '_ {
    let inline = inline_text(tree, id);
    tree.node(id)
        .children
        .iter()
        .copied()
        .filter(move |c| !tree.node(*c).blank && Some(*c) != inline)
}

/// The node of a row for any node: that of its element for a text shown
/// beside a name.
fn shown_as(tree: &Tree, id: Id) -> Id {
    match tree.node(id).parent {
        Some(p) if inline_text(tree, p) == Some(id) => p,
        _ => id,
    }
}

fn hash_of(tree: &Tree, parent: u64, id: Id, place: usize) -> u64 {
    let mut h = DefaultHasher::new();
    parent.hash(&mut h);
    match &tree.node(id).key {
        // elements of one name are told apart by their place
        Some(k) if tree.format != Format::Xml => k.hash(&mut h),
        k => (k, place).hash(&mut h),
    }
    h.finish()
}

/// Whether a node starts open: the first levels, except in long lists.
fn starts_open(tree: &Tree, id: Id, depth: usize, all: Option<bool>) -> bool {
    let long = |id: Id| tree.node(id).children.len() > 50;
    match all {
        Some(a) => a || depth == 0,
        None => depth == 0 || (depth < 3 && !long(id) && !tree.node(id).parent.is_some_and(long)),
    }
}

fn build_rows(tree: &Tree, toggled: &HashSet<u64>, all: Option<bool>) -> Vec<Row> {
    let mut out = Vec::new();
    let mut stack: Vec<(Id, usize, u64)> = Vec::new();
    if tree.format == Format::Xml {
        for (i, c) in children(tree, tree.root).enumerate() {
            stack.push((c, 0, hash_of(tree, 0, c, i)));
        }
        stack.reverse();
    } else {
        stack.push((tree.root, 0, 1));
    }
    while let Some((id, depth, hash)) = stack.pop() {
        let has_children = children(tree, id).next().is_some();
        let open = has_children && starts_open(tree, id, depth, all) != toggled.contains(&hash);
        out.push(Row {
            id,
            depth,
            hash,
            open,
            has_children,
        });
        if open {
            let from = stack.len();
            for (i, c) in children(tree, id).enumerate() {
                stack.push((c, depth + 1, hash_of(tree, hash, c, i)));
            }
            stack[from..].reverse();
        }
    }
    out
}

/// Opens what is around a node.
fn open_to(dv: &mut DataView, tree: &Tree, id: Id) {
    let mut line = vec![id];
    let mut at = id;
    while let Some(p) = tree.node(at).parent {
        line.push(p);
        at = p;
    }
    line.reverse();
    let xml = tree.format == Format::Xml;
    if xml {
        line.remove(0);
    }
    let mut hash = 1;
    for (depth, id) in line.iter().enumerate() {
        if depth > 0 || xml {
            let parent = tree.node(*id).parent.unwrap_or(tree.root);
            let place = children(tree, parent).position(|c| c == *id).unwrap_or(0);
            let above = if depth == 0 { 0 } else { hash };
            hash = hash_of(tree, above, *id, place);
        }
        if depth + 1 < line.len() {
            let open = starts_open(tree, *id, depth, dv.all) != dv.toggled.contains(&hash);
            if !open {
                dv.rows_key = None;
                if !dv.toggled.remove(&hash) {
                    dv.toggled.insert(hash);
                }
            }
        }
    }
}

fn one_line(s: &str) -> String {
    let mut out: String = s
        .chars()
        .take(300)
        .map(|c| if c == '\n' { '↵' } else { c })
        .filter(|c| *c != '\r')
        .collect();
    if s.chars().nth(300).is_some() {
        out.push('…');
    }
    out
}

/// What a row shows after the key.
fn value_text(tree: &Tree, id: Id, c: &Colours) -> (String, Color32) {
    let n = tree.node(id);
    match n.kind {
        Kind::String => (format!("\"{}\"", one_line(&n.value)), c.text),
        Kind::Number | Kind::Date => (n.value.clone(), c.number),
        Kind::Bool => (n.value.clone(), c.word),
        Kind::Null => ("null".into(), c.word),
        Kind::Alias => (format!("→ {}", n.value), c.dim),
        Kind::Attribute | Kind::Text => (one_line(&n.value), c.text),
        Kind::CData => (format!("CDATA {}", one_line(&n.value)), c.text),
        Kind::Comment | Kind::Instruction | Kind::Doctype => (one_line(n.value.trim()), c.dim),
        Kind::Element => match inline_text(tree, id) {
            Some(t) => (one_line(tree.node(t).value.trim()), c.text),
            None => {
                let count = children(tree, id)
                    .filter(|c| tree.node(*c).kind == Kind::Element)
                    .count();
                let s = if count > 0 {
                    format!("({count})")
                } else {
                    String::new()
                };
                (s, c.dim)
            }
        },
        Kind::Object | Kind::Array | Kind::Stream | Kind::Document => {
            let count = n.children.len();
            let mut s = match n.kind {
                Kind::Object => format!("{{{count}}}"),
                Kind::Stream => crate::said!("{count} documents"),
                _ => format!("[{count}]"),
            };
            // a glance at the scalars inside
            if n.kind == Kind::Object {
                let glance: Vec<String> = n
                    .children
                    .iter()
                    .map(|c| tree.node(*c))
                    .filter(|c| c.kind.is_scalar() && c.kind != Kind::Null)
                    .take(3)
                    .map(|c| {
                        let v: String = c.value.chars().take(24).collect();
                        format!("{}: {}", c.key.as_deref().unwrap_or(""), one_line(&v))
                    })
                    .collect();
                if !glance.is_empty() {
                    s.push_str("  ");
                    s.push_str(&glance.join(", "));
                }
            }
            (s, c.dim)
        }
    }
}

fn key_text(tree: &Tree, id: Id) -> String {
    let n = tree.node(id);
    match (n.kind, &n.key) {
        (Kind::Attribute, Some(k)) => format!("@{k}"),
        (Kind::Instruction, Some(k)) => format!("?{k}"),
        (_, Some(k)) => one_line(k),
        (Kind::Text | Kind::CData, _) => "text".into(),
        (Kind::Comment, _) => "comment".into(),
        (Kind::Doctype, _) => "DOCTYPE".into(),
        _ => match tree.index_in_parent(id) {
            Some(i) => i.to_string(),
            None => tree.format.name().into(),
        },
    }
}

/// Whether double-click and Enter edit the value.
fn editable(tree: &Tree, id: Id) -> bool {
    let n = tree.node(id);
    n.kind.is_scalar()
        || matches!(
            n.kind,
            Kind::Attribute | Kind::Text | Kind::CData | Kind::Comment
        )
        || (n.kind == Kind::Element
            && (inline_text(tree, id).is_some()
                || children(tree, id).all(|c| tree.node(c).kind == Kind::Attribute)))
}

fn value_of(tree: &Tree, id: Id) -> String {
    match inline_text(tree, id) {
        Some(t) => tree.node(t).value.clone(),
        None => match tree.node(id).kind {
            Kind::Null => "null".into(),
            _ => tree.node(id).value.clone(),
        },
    }
}

/// The positions of the sibling `by` away.
fn beside(tree: &Tree, id: Id, by: isize) -> Option<Vec<usize>> {
    let mut p = tree.positions(id);
    let last = p.pop()?;
    p.push(last.checked_add_signed(by)?);
    Some(p)
}

pub fn panel_ui(app: &mut App, ui: &mut Ui) {
    let index = active_index(app);
    enter(app, index);
    let ctx = ui.ctx().clone();
    refresh(app, &ctx, index);
    poll_check(app, &ctx, index);
    let mut acts: Vec<Act> = Vec::new();
    ui.spacing_mut().item_spacing.y = 3.0;
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| header(app, ui, index, &mut acts));
    let revision = app.tabs[index].doc.revision();
    let size = app.tabs[index].doc.len_bytes();
    let t = app.theme;
    let mut goto_error = None;
    if let Some((key, e)) = app.data_view.error.as_ref().filter(|e| e.0 .1 == revision) {
        let line = app.tabs[index]
            .doc
            .line_of(app.tabs[index].doc.offset_to_char(e.offset));
        let text = format!("{} · line {}: {}", key.2.name(), line + 1, e.message);
        if message(ui, &text, t.error, "Go to the place") {
            goto_error = Some(e.offset);
        }
    }
    let refused = app.data_view.refused.clone();
    if let Some(e) = refused {
        if message(ui, &e, t.error, "Dismiss") {
            app.data_view.refused = None;
        }
    }
    if let Some(offset) = goto_error {
        go_to(app, index, offset);
    }
    let Some(tree) = app.data_view.loaded.as_ref().map(|l| l.tree.clone()) else {
        let dv = &mut app.data_view;
        if dv.reading.is_some() {
            hint(ui, "Reading the document…");
        } else if size > LARGE && !dv.read_large {
            hint(
                ui,
                "This document is large: its tree takes a lot of memory.",
            );
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                if ui.button("Read It Anyway").clicked() {
                    dv.read_large = true;
                }
            });
        } else if dv.error.is_none() {
            hint(
                ui,
                "Open a JSON, YAML, TOML or XML document to see it as a tree here, or pick its format above.",
            );
        }
        run_acts(app, &ctx, index, None, acts);
        return;
    };
    let fresh = app.data_view.fresh(revision).is_some();
    if fresh {
        follow_caret(app, index, &tree);
        run_query(&mut app.data_view, &tree);
    }
    let dv = &mut app.data_view;
    let selected = dv.selected.as_ref().and_then(|p| tree.at_positions(p));
    if let (true, Some(id)) = (dv.reveal, selected) {
        open_to(dv, &tree, shown_as(&tree, id));
    }
    let key = dv.loaded.as_ref().map(|l| l.key);
    if dv.rows_key != key {
        dv.rows = build_rows(&tree, &dv.toggled, dv.all);
        dv.rows_key = key;
    }
    // the list below, the tree in the room that is left
    let room = ui.available_height();
    let list = dv.shown != Shown::Nothing;
    let list_h = if list {
        (room * 0.35).clamp(60.0, 320.0)
    } else {
        0.0
    };
    let foot_h = 22.0;
    let tree_h = (room - list_h - foot_h).max(40.0);
    let width = ui.available_width();
    ui.allocate_ui(vec2(width, tree_h), |ui| {
        ui.set_min_height(tree_h);
        tree_ui(app, ui, &tree, selected, fresh, &mut acts);
    });
    footer(app, ui, &tree, selected, &mut acts);
    if list {
        list_ui(app, ui, &tree, &mut acts);
    }
    run_acts(app, &ctx, index, Some(&tree), acts);
}

fn hint(ui: &mut Ui, text: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.add_space(6.0);
        ui.label(text);
    });
}

/// A line that can be clicked.
fn message(ui: &mut Ui, text: &str, colour: Color32, tip: &str) -> bool {
    ui.horizontal_wrapped(|ui| {
        ui.add_space(6.0);
        ui.add(egui::Label::new(egui::RichText::new(text).color(colour)).sense(Sense::click()))
            .on_hover_text(tip)
            .clicked()
    })
    .inner
}

fn header(app: &mut App, ui: &mut Ui, index: usize, acts: &mut Vec<Act>) {
    let detected = detect(app, index);
    let format = app.data_view.pick.or(detected);
    ui.horizontal_wrapped(|ui| {
        egui::ComboBox::from_id_salt("data_format")
            .width(64.0)
            .selected_text(format.map_or("Format", Format::name))
            .show_ui(ui, |ui| {
                let auto = match detected {
                    Some(f) => crate::said!("Automatic ({})", f.name()),
                    None => crate::native_lang::ui("Automatic").into_owned(),
                };
                let dv = &mut app.data_view;
                ui.selectable_value(&mut dv.pick, None, auto);
                for f in Format::ALL {
                    ui.selectable_value(&mut dv.pick, Some(f), f.name());
                }
            });
        if ui
            .button("Format")
            .on_hover_text("Lay the document out anew; comments stay")
            .clicked()
        {
            acts.push(Act::Command(CMD_FORMAT));
        }
        if ui
            .button("Minify")
            .on_hover_text("As small as it goes, without comments")
            .clicked()
        {
            acts.push(Act::Command(CMD_MINIFY));
        }
        if ui
            .button("Sort")
            .on_hover_text("Sort all keys by name. Lists are sorted from their own menu")
            .clicked()
        {
            acts.push(Act::Command(CMD_SORT));
        }
        ui.scroll_menu_button("Convert", |ui| {
            for (i, f) in Format::ALL.into_iter().enumerate() {
                if Some(f) != format && ui.button(crate::said!("To {}", f.name())).clicked() {
                    acts.push(Act::Command(CMD_TO_JSON + i as i32));
                }
            }
        });
        if format != Some(Format::Xml) {
            schema_menu(app, ui, index, acts);
        }
    });
    let dv = &mut app.data_view;
    let Some(format) = format else {
        return;
    };
    let name = nex_data::query::language(format);
    // from the right, so that the field takes exactly the room that is left
    let row = vec2(ui.available_width(), ui.spacing().interact_size.y);
    let layout = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(row, layout, |ui| {
        let mut clear = false;
        for (text, tip, all) in [
            ("−", "Collapse all", Some(false)),
            ("+", "Expand all", Some(true)),
        ] {
            let b = ui.add(egui::Button::new(text).min_size(vec2(20.0, 0.0)));
            crate::a11y::button(&b, tip);
            if b.on_hover_text(tip).clicked() {
                dv.all = all;
                dv.toggled.clear();
                dv.rows_key = None;
            }
        }
        if !dv.query.is_empty() {
            let b = ui.button("×");
            crate::a11y::button(&b, "Clear the query");
            clear |= b.clicked();
        }
        let r = ui.add(
            egui::TextEdit::singleline(&mut dv.query)
                .id(egui::Id::unique("data_tree_query"))
                .desired_width(f32::INFINITY)
                .font(FontId::monospace(12.5))
                .hint_text(match format {
                    Format::Xml => "XPath: //book[@id='1']/title",
                    _ => "JSONPath: $.items[?@.price < 10].name",
                }),
        );
        crate::a11y::rename(&r, &crate::said!("{name} query"));
        if r.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            clear = true;
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            // Enter goes to the first
            if let Some(first) = dv.results.first() {
                acts.push(Act::Goto(*first));
            }
        }
        if clear {
            dv.query.clear();
        }
    });
}

fn schema_menu(app: &mut App, ui: &mut Ui, index: usize, acts: &mut Vec<Act>) {
    let active = app.data_view.schema.as_ref().map(|s| s.name.clone());
    let title = if active.is_some() {
        "✔ Schema"
    } else {
        "Schema"
    };
    ui.scroll_menu_button(title, |ui| {
        if ui
            .button("The One the Document Names")
            .on_hover_text("\"$schema\": …, # yaml-language-server: $schema=…, or #:schema …")
            .clicked()
        {
            acts.push(Act::Named);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if ui.button("Choose File...").clicked() {
            let file = rfd::FileDialog::new()
                .set_title("JSON Schema")
                .add_filter("JSON Schema", &["json", "yaml", "yml"])
                .pick_file();
            if let Some(f) = file {
                acts.push(Act::Schema(Source::File(f)));
            }
        }
        ui.scroll_menu_button("Open Document", |ui| {
            let mut any = false;
            for (i, tab) in app.tabs.iter().enumerate().take(200) {
                let f = detect(app, i);
                if i == index || !matches!(f, Some(Format::Json | Format::Yaml)) {
                    continue;
                }
                any = true;
                if ui
                    .button(tab.name())
                    .on_hover_text(tab.full_name())
                    .clicked()
                {
                    #[cfg(not(target_arch = "wasm32"))]
                    let base = tab.doc.path.as_deref().map(file_url);
                    #[cfg(target_arch = "wasm32")]
                    let base = None;
                    acts.push(Act::Schema(ready(tab.name(), tab.doc.text(), base)));
                }
            }
            if !any {
                ui.add_enabled(false, egui::Button::new("No other JSON or YAML is open"));
            }
        });
        if let Some(name) = active {
            ui.separator();
            ui.label(egui::RichText::new(name).weak());
            let dv = &mut app.data_view;
            if ui.button("Stop Checking").clicked() {
                dv.schema = None;
                dv.problems.clear();
                dv.problem_nodes.clear();
                dv.checked = None;
                if dv.shown == Shown::Problems {
                    dv.shown = Shown::Nothing;
                }
            }
        }
    });
}

/// Selects the node the caret moved to.
fn follow_caret(app: &mut App, index: usize, tree: &Tree) {
    let tab = &app.tabs[index];
    let caret = (tab.id, tab.doc.sel.caret);
    let dv = &mut app.data_view;
    if dv.caret == Some(caret) || dv.editing.is_some() {
        return;
    }
    dv.caret = Some(caret);
    // in the indentation of a line, what the line begins with
    let doc = &tab.doc;
    let mut at = caret.1;
    let line = doc.line_start(doc.line_of(at));
    if doc.slice(line, at).chars().all(char::is_whitespace) {
        while at < doc.len_chars() && matches!(doc.char_at(at), ' ' | '\t') {
            at += 1;
        }
    }
    let id = shown_as(tree, tree.node_at(doc.char_to_offset(at)));
    dv.selected = Some(tree.positions(id));
    dv.reveal = true;
}

fn run_query(dv: &mut DataView, tree: &Tree) {
    let Some(key) = dv.loaded.as_ref().map(|l| l.key) else {
        return;
    };
    let now = (dv.query.clone(), key);
    if dv.ran.as_ref() == Some(&now) {
        return;
    }
    let had = dv.ran.as_ref().is_some_and(|r| !r.0.trim().is_empty());
    dv.ran = Some(now);
    dv.value = None;
    if dv.query.trim().is_empty() {
        dv.results.clear();
        dv.found.clear();
        dv.query_error = None;
        if had && dv.shown == Shown::Results {
            dv.shown = if dv.schema.is_some() {
                Shown::Problems
            } else {
                Shown::Nothing
            };
        }
        return;
    }
    dv.shown = Shown::Results;
    dv.results.clear();
    dv.query_error = None;
    dv.found.clear();
    match nex_data::query::run(tree, &dv.query) {
        Ok(Found::Nodes(n)) => {
            dv.found = n.iter().map(|i| shown_as(tree, *i)).collect();
            dv.results = n;
        }
        Ok(Found::Value(v)) => dv.value = Some(v),
        Err(e) => dv.query_error = Some(e),
    }
}

const ROW_H: f32 = 20.0;
const STEP: f32 = 14.0;

fn tree_id() -> egui::Id {
    egui::Id::unique("data_tree_rows")
}

fn tree_ui(
    app: &mut App,
    ui: &mut Ui,
    tree: &Tree,
    selected: Option<Id>,
    fresh: bool,
    acts: &mut Vec<Act>,
) {
    let t = app.theme;
    let c = colours(&t);
    let id = tree_id();
    let area = ui.available_rect_before_wrap();
    let back = ui.interact(area, id, Sense::click());
    crate::a11y::rename(&back, TITLE);
    if back.clicked() {
        back.request_focus();
    }
    let focused = ui.memory(|m| m.has_focus(id));
    let dv = &mut app.data_view;
    let selected_row = selected.and_then(|s| dv.rows.iter().position(|r| r.id == s));
    if focused && dv.editing.is_none() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    tab: false,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: false,
                },
            )
        });
        keys(dv, tree, selected_row, acts);
    }
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt(("data_tree", dv.tab))
        .auto_shrink([false, false]);
    if std::mem::take(&mut dv.reveal) {
        if let Some(r) = selected_row {
            // only as far as it takes to see the row
            let id = ui.make_persistent_id(("data_tree", dv.tab));
            let top =
                egui::scroll_area::State::load(ui.ctx(), id).map_or(0.0, |s| s.clamped_offset().y);
            let (y, h) = (r as f32 * ROW_H, area.height());
            if y < top || y + ROW_H > top + h {
                scroll = scroll.vertical_scroll_offset((y - h / 2.0).max(0.0));
            }
        }
    }
    let total = dv.rows.len();
    ui.spacing_mut().item_spacing.y = 0.0;
    let rows = &dv.rows;
    let editing = &mut dv.editing;
    let problems = &dv.problem_nodes;
    let found = &dv.found;
    scroll.show_rows(ui, ROW_H, total, |ui, range| {
        for row in &rows[range] {
            let (r, resp) =
                ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
            let is_selected = selected == Some(row.id);
            let key = key_text(tree, row.id);
            let (value, colour) = value_text(tree, row.id, &c);
            crate::a11y::item(&resp, &format!("{key}: {value}"), is_selected);
            let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
            if is_selected {
                p.rect_filled(r, 0.0, t.accent.gamma_multiply(0.3));
            } else if resp.hovered() {
                p.rect_filled(r, 0.0, t.hot_bg);
            }
            if found.contains(&row.id) {
                p.rect_filled(Rect::from_min_size(r.min, vec2(3.0, ROW_H)), 0.0, t.accent);
            }
            let x = r.left() + 6.0 + row.depth as f32 * STEP;
            let arrow = Rect::from_min_size(pos2(x, r.top()), vec2(14.0, ROW_H));
            if row.has_children {
                let m = arrow.center();
                let points = if row.open {
                    vec![
                        m + vec2(-4.0, -2.0),
                        m + vec2(4.0, -2.0),
                        m + vec2(0.0, 3.0),
                    ]
                } else {
                    vec![
                        m + vec2(-2.0, -4.0),
                        m + vec2(3.0, 0.0),
                        m + vec2(-2.0, 4.0),
                    ]
                };
                p.add(egui::Shape::convex_polygon(
                    points,
                    c.dim,
                    egui::Stroke::NONE,
                ));
            }
            let font = FontId::proportional(13.0);
            let mid = r.center().y;
            let x = arrow.right() + 3.0;
            let has_key = tree.node(row.id).key.is_some();
            let edits = editing.as_ref().filter(|e| e.id == row.id).map(|e| e.what);
            let key_x = if edits == Some(What::Key) {
                let field = Rect::from_min_max(
                    pos2(x, r.top()),
                    pos2((x + 180.0).min(r.right() - 4.0), r.bottom()),
                );
                field_ui(ui, field, editing, acts);
                field.right()
            } else {
                let colour = if has_key { c.key } else { c.dim };
                p.text(
                    pos2(x, mid),
                    Align2::LEFT_CENTER,
                    &key,
                    font.clone(),
                    colour,
                )
                .right()
            };
            let value_x = key_x + 10.0;
            let long = editing.as_ref().is_some_and(|e| e.text.contains('\n'));
            if edits == Some(What::Value) && !long {
                let left = value_x.min(r.right() - 80.0).max(r.left());
                let field = Rect::from_min_max(pos2(left, r.top()), r.max - vec2(4.0, 0.0));
                field_ui(ui, field, editing, acts);
                continue;
            }
            p.text(pos2(value_x, mid), Align2::LEFT_CENTER, value, font, colour);
            if problems.contains(&row.id) {
                p.circle_filled(pos2(r.right() - 9.0, mid), 3.5, t.error);
            }
            let on_arrow = resp
                .interact_pointer_pos()
                .is_some_and(|p| row.has_children && p.x < arrow.right() + 2.0);
            if resp.double_clicked() && !on_arrow {
                let on_key = resp
                    .interact_pointer_pos()
                    .is_some_and(|p| p.x < key_x + 4.0);
                if on_key && has_key {
                    acts.push(Act::Edit(row.id, What::Key));
                } else if editable(tree, row.id) {
                    acts.push(Act::Edit(row.id, What::Value));
                } else if row.has_children {
                    acts.push(Act::Toggle(row.id));
                }
            } else if resp.clicked() {
                back.request_focus();
                if on_arrow {
                    acts.push(Act::Toggle(row.id));
                } else {
                    acts.push(Act::Goto(row.id));
                }
            } else if resp.secondary_clicked() {
                acts.push(Act::Select(row.id));
            }
            resp.scroll_context_menu(|ui| node_menu(ui, tree, row, fresh, acts));
        }
    });
}

/// The text field of a key or value in its row.
fn field_ui(ui: &mut Ui, rect: Rect, editing: &mut Option<Editing>, acts: &mut Vec<Act>) {
    let Some(e) = editing else {
        return;
    };
    let r = ui.put(
        rect,
        egui::TextEdit::singleline(&mut e.text).margin(vec2(3.0, 1.0)),
    );
    crate::a11y::rename(&r, if e.what == What::Key { "Key" } else { "Value" });
    if std::mem::take(&mut e.focus) {
        r.request_focus();
        // all of it, to be typed over
        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), r.id).unwrap_or_default();
        let end = egui::text::CCursor::new(e.text.chars().count());
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                end,
            )));
        state.store(ui.ctx(), r.id);
        return;
    }
    if r.lost_focus() {
        let (escape, enter) = ui.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::Enter)));
        if escape || enter {
            ui.memory_mut(|m| m.request_focus(tree_id()));
        }
        acts.push(if escape { Act::Cancel } else { Act::Commit });
    }
}

/// While the tree has the keyboard, takes its keys before the menus'
/// shortcuts and the editor do (called before them each frame).
pub fn take_keys(app: &mut App, ctx: &egui::Context) {
    use egui::Modifiers;
    let dv = &mut app.data_view;
    dv.keys.clear();
    if dv.editing.is_some() || !ctx.memory(|m| m.has_focus(tree_id())) {
        return;
    }
    const PLAIN: [Key; 12] = [
        Key::ArrowUp,
        Key::ArrowDown,
        Key::ArrowLeft,
        Key::ArrowRight,
        Key::PageUp,
        Key::PageDown,
        Key::Home,
        Key::End,
        Key::Enter,
        Key::F2,
        Key::Delete,
        Key::Backspace,
    ];
    let wanted = |m: Modifiers, k: Key| {
        let moves = matches!(k, Key::ArrowUp | Key::ArrowDown);
        (m.is_none() && PLAIN.contains(&k))
            || (m.alt && moves && !m.shift && !m.command)
            || (m.command && !m.alt && matches!(k, Key::Z | Key::Y))
    };
    ctx.input_mut(|i| {
        i.events.retain(|e| match e {
            egui::Event::Key {
                key,
                modifiers,
                pressed: true,
                ..
            } if wanted(*modifiers, *key) => {
                dv.keys.push((*modifiers, *key));
                false
            }
            egui::Event::Copy => {
                dv.keys.push((Modifiers::COMMAND, Key::C));
                false
            }
            // nothing is cut from or pasted into the text by mistake
            egui::Event::Cut | egui::Event::Paste(_) | egui::Event::Text(_) => false,
            _ => true,
        })
    });
}

fn keys(dv: &DataView, tree: &Tree, at: Option<usize>, acts: &mut Vec<Act>) {
    use egui::Modifiers;
    let hit = |m: Modifiers, k: Key| {
        dv.keys
            .iter()
            .any(|(pm, pk)| *pk == k && pm.alt == m.alt && pm.command == m.command)
    };
    if hit(Modifiers::COMMAND, Key::Z) || hit(Modifiers::COMMAND, Key::Y) {
        let redo = dv.keys.iter().any(|(m, k)| *k == Key::Y || m.shift);
        let name = if redo {
            "IDM_EDIT_REDO"
        } else {
            "IDM_EDIT_UNDO"
        };
        acts.extend(crate::resources::command_id(name).map(Act::Command));
        return;
    }
    let rows = &dv.rows;
    let Some(i) = at else {
        if hit(Modifiers::NONE, Key::ArrowDown) {
            acts.extend(rows.first().map(|r| Act::Goto(r.id)));
        }
        return;
    };
    let row = &rows[i];
    for (key, by) in [(Key::ArrowUp, -1), (Key::ArrowDown, 1)] {
        if hit(Modifiers::ALT, key) {
            acts.push(Act::Op(Op::Move(row.id, by), beside(tree, row.id, by)));
            return;
        }
    }
    let page = 15;
    let last = rows.len() - 1;
    for (key, to) in [
        (Key::ArrowUp, i.saturating_sub(1)),
        (Key::ArrowDown, (i + 1).min(last)),
        (Key::PageUp, i.saturating_sub(page)),
        (Key::PageDown, (i + page).min(last)),
        (Key::Home, 0),
        (Key::End, last),
    ] {
        if hit(Modifiers::NONE, key) && to != i {
            acts.push(Act::Goto(rows[to].id));
            return;
        }
    }
    if hit(Modifiers::NONE, Key::ArrowRight) && row.has_children {
        acts.push(if row.open {
            Act::Goto(rows[(i + 1).min(last)].id)
        } else {
            Act::Toggle(row.id)
        });
    } else if hit(Modifiers::NONE, Key::ArrowLeft) {
        if row.open {
            acts.push(Act::Toggle(row.id));
        } else if let Some(up) = rows[..i].iter().rev().find(|r| r.depth < row.depth) {
            acts.push(Act::Goto(up.id));
        }
    } else if hit(Modifiers::NONE, Key::Enter) {
        acts.push(if editable(tree, row.id) {
            Act::Edit(row.id, What::Value)
        } else {
            Act::Toggle(row.id)
        });
    } else if hit(Modifiers::NONE, Key::F2) {
        if tree.node(row.id).key.is_some() {
            acts.push(Act::Edit(row.id, What::Key));
        }
    } else if hit(Modifiers::NONE, Key::Delete) || hit(Modifiers::NONE, Key::Backspace) {
        acts.push(delete(tree, row.id));
    } else if hit(Modifiers::COMMAND, Key::C) {
        acts.push(Act::Copy(value_of(tree, row.id)));
    }
}

/// Deletes a node, and selects the one that takes its place.
fn delete(tree: &Tree, id: Id) -> Act {
    let up = tree.node(id).parent.unwrap_or(tree.root);
    let last = tree.node(up).children.last() == Some(&id);
    let next = if tree.node(up).children.len() == 1 {
        Some(tree.positions(up))
    } else if last {
        beside(tree, id, -1)
    } else {
        Some(tree.positions(id))
    };
    Act::Op(Op::Delete(id), next)
}

fn node_menu(ui: &mut Ui, tree: &Tree, row: &Row, fresh: bool, acts: &mut Vec<Act>) {
    let id = row.id;
    let n = tree.node(id);
    let xml = tree.format == Format::Xml;
    let is_root = n.parent.is_none() || (xml && n.parent == Some(tree.root));
    ui.add_enabled_ui(fresh, |ui| {
        if editable(tree, id) && ui.button("Edit Value").clicked() {
            acts.push(Act::Edit(id, What::Value));
        }
        if n.key.is_some() && n.kind != Kind::Instruction && ui.button("Rename").clicked() {
            acts.push(Act::Edit(id, What::Key));
        }
        add_menu(ui, tree, id, acts);
        if n.kind.is_scalar() || (!xml && n.children.is_empty() && n.kind != Kind::Alias) {
            type_menu(ui, tree, id, acts);
        }
        if !is_root {
            if n.kind != Kind::Attribute && ui.button("Duplicate").clicked() {
                acts.push(Act::Op(Op::Duplicate(id), beside(tree, id, 1)));
            }
            if ui.button("Delete").clicked() {
                acts.push(delete(tree, id));
            }
            ui.separator();
            for (title, by) in [("Move Up", -1), ("Move Down", 1)] {
                if ui.button(title).clicked() {
                    acts.push(Act::Op(Op::Move(id, by), beside(tree, id, by)));
                }
            }
        }
        if n.children.len() > 1 && !matches!(n.kind, Kind::Stream) {
            sort_menu(ui, tree, id, acts);
        }
    });
    ui.separator();
    if ui.button("Copy Path").clicked() {
        acts.push(Act::Copy(tree.path(id)));
    }
    if ui.button("Copy Value").clicked() {
        acts.push(Act::Copy(copy_value(tree, id)));
    }
    if row.has_children {
        ui.scroll_menu_button("Open in New Document as", |ui| {
            for f in Format::ALL {
                if ui.button(f.name()).clicked() {
                    acts.push(Act::Convert(id, f));
                }
            }
        });
    }
}

/// A scalar as it is; a collection as JSON.
fn copy_value(tree: &Tree, id: Id) -> String {
    let n = tree.node(tree.resolve(id));
    let whole = matches!(n.kind, Kind::Object | Kind::Array | Kind::Stream);
    match tree.data(id) {
        Ok(d) if whole => nex_data::convert::write(&d, Format::Json, "  ").text,
        _ if n.kind == Kind::Element => tree.text_of(id),
        _ => value_of(tree, tree.resolve(id)),
    }
}

fn add_menu(ui: &mut Ui, tree: &Tree, id: Id, acts: &mut Vec<Act>) {
    let n = tree.node(id);
    if n.kind == Kind::Element {
        ui.scroll_menu_button("Add", |ui| {
            for (title, kind, name, value) in [
                ("Element", Kind::Element, "element", ""),
                ("Attribute", Kind::Attribute, "name", ""),
                ("Text", Kind::Text, "", "text"),
                ("Comment", Kind::Comment, "", " comment "),
            ] {
                if ui.button(title).clicked() {
                    let mut name = name.to_string();
                    if kind == Kind::Attribute {
                        name = nex_data::edit::free_key(tree, id, &name);
                    }
                    let place = if kind == Kind::Attribute {
                        n.children
                            .iter()
                            .filter(|c| tree.node(**c).kind == Kind::Attribute)
                            .count()
                    } else {
                        usize::MAX
                    };
                    let op = Op::InsertXml {
                        parent: id,
                        kind,
                        name,
                        value: value.into(),
                    };
                    let mut at = tree.positions(id);
                    at.push(place);
                    acts.push(Act::Op(op, Some(at)));
                }
            }
        });
        return;
    }
    // into a collection, or after an entry of one
    let (parent, index) = match (n.kind, n.parent) {
        (Kind::Object | Kind::Array, _) => (id, n.children.len()),
        (_, Some(p)) if matches!(tree.node(p).kind, Kind::Object | Kind::Array) => {
            (p, tree.index_in_parent(id).unwrap_or(0) + 1)
        }
        _ => return,
    };
    let title = if parent == id { "Add" } else { "Add After" };
    // a [[table]] list holds only tables
    let tables = tree.format == Format::Toml
        && tree.node(parent).kind == Kind::Array
        && !tree.node(parent).flow;
    ui.scroll_menu_button(title, |ui| {
        for (title, value) in [
            ("Text", Data::String(String::new())),
            ("Number", Data::Number("0".into())),
            ("True or False", Data::Bool(false)),
            ("Null", Data::Null),
            ("Object", Data::Object(Vec::new())),
            ("List", Data::Array(Vec::new())),
        ] {
            let no = (tables && !matches!(value, Data::Object(_)))
                || (tree.format == Format::Toml && value == Data::Null);
            if !no && ui.button(title).clicked() {
                let key = (tree.node(parent).kind == Kind::Object)
                    .then(|| nex_data::edit::free_key(tree, parent, "key"));
                let mut at = tree.positions(parent);
                // where a table of TOML puts it, its caret finds
                at.push(index);
                let op = Op::Insert {
                    parent,
                    index: if tables { usize::MAX } else { index },
                    key,
                    value,
                };
                acts.push(Act::Op(op, Some(at)));
            }
        }
    });
}

fn type_menu(ui: &mut Ui, tree: &Tree, id: Id, acts: &mut Vec<Act>) {
    let n = tree.node(id);
    ui.scroll_menu_button("Change Type", |ui| {
        let as_text = match n.kind {
            Kind::Object | Kind::Array | Kind::Null => String::new(),
            _ => n.value.clone(),
        };
        let number = match Data::from_typed(&as_text) {
            d @ Data::Number(_) => d,
            _ => Data::Number("0".into()),
        };
        for (title, kind, value) in [
            ("Text", Kind::String, Data::String(as_text.clone())),
            ("Number", Kind::Number, number),
            ("True or False", Kind::Bool, Data::Bool(as_text == "true")),
            ("Null", Kind::Null, Data::Null),
            ("Object", Kind::Object, Data::Object(Vec::new())),
            ("List", Kind::Array, Data::Array(Vec::new())),
        ] {
            let no = n.kind == kind || (tree.format == Format::Toml && value == Data::Null);
            if !no && ui.button(title).clicked() {
                acts.push(Act::Op(Op::Set(id, value), Some(tree.positions(id))));
            }
        }
    });
}

fn sort_menu(ui: &mut Ui, tree: &Tree, id: Id, acts: &mut Vec<Act>) {
    let n = tree.node(id);
    let list = n.kind == Kind::Array;
    let mut entry = |ui: &mut Ui, title: &str, by: SortBy, descending: bool| {
        if ui.button(title).clicked() {
            let op = Op::Sort {
                id,
                by,
                descending,
                deep: false,
            };
            acts.push(Act::Op(op, Some(tree.positions(id))));
        }
    };
    ui.scroll_menu_button("Sort", |ui| {
        if !list {
            entry(ui, "By Name, A to Z", SortBy::Key, false);
            entry(ui, "By Name, Z to A", SortBy::Key, true);
        }
        entry(ui, "By Value, Ascending", SortBy::Value, false);
        entry(ui, "By Value, Descending", SortBy::Value, true);
        // the keys the entries have
        let mut fields: Vec<String> = Vec::new();
        for c in children(tree, id).take(50) {
            for f in &tree.node(tree.resolve(c)).children {
                let f = tree.node(*f);
                let plain = f.kind.is_scalar() || matches!(f.kind, Kind::Attribute | Kind::Element);
                if let (true, Some(k)) = (plain, &f.key) {
                    let k = match f.kind {
                        Kind::Attribute => format!("@{k}"),
                        _ => k.clone(),
                    };
                    if !fields.contains(&k) && fields.len() < 30 {
                        fields.push(k);
                    }
                }
            }
        }
        if fields.is_empty() || !(list || n.kind == Kind::Element) {
            return;
        }
        ui.separator();
        for f in fields {
            ui.scroll_menu_button(crate::said!("By {f}"), |ui| {
                entry(ui, "Ascending", SortBy::Field(f.clone()), false);
                entry(ui, "Descending", SortBy::Field(f.clone()), true);
            });
        }
    });
}

/// The path of the selected node, and what is being edited over several
/// lines.
fn footer(app: &mut App, ui: &mut Ui, tree: &Tree, selected: Option<Id>, acts: &mut Vec<Act>) {
    let t = app.theme;
    let dv = &mut app.data_view;
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        let path = selected.map(|s| tree.path(s)).unwrap_or_default();
        let r = ui
            .add(
                egui::Label::new(
                    egui::RichText::new(&path)
                        .monospace()
                        .size(11.5)
                        .color(t.dim_text),
                )
                .sense(Sense::click())
                .truncate(),
            )
            .on_hover_text("Click to copy the path");
        if r.clicked() {
            acts.push(Act::Copy(path));
        }
    });
    let long = dv
        .editing
        .as_ref()
        .is_some_and(|e| e.what == What::Value && e.text.contains('\n'));
    if !long {
        return;
    }
    let mut open = true;
    egui::Window::new("Edit Value")
        .id(egui::Id::unique("data_tree_value"))
        .collapsible(false)
        .open(&mut open)
        .default_size(vec2(460.0, 260.0))
        .show(ui.ctx(), |ui| {
            let Some(e) = &mut dv.editing else {
                return;
            };
            egui::ScrollArea::vertical()
                .max_height(ui.available_height().max(140.0) - 36.0)
                .show(ui, |ui| {
                    let r = ui.add(
                        egui::TextEdit::multiline(&mut e.text)
                            .code_editor()
                            .desired_width(f32::INFINITY),
                    );
                    if std::mem::take(&mut e.focus) {
                        r.request_focus();
                    }
                });
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    acts.push(Act::Commit);
                }
                if ui.button("Cancel").clicked() {
                    acts.push(Act::Cancel);
                }
            });
        });
    if !open {
        acts.push(Act::Cancel);
    }
}

fn list_ui(app: &mut App, ui: &mut Ui, tree: &Tree, acts: &mut Vec<Act>) {
    let t = app.theme;
    let c = colours(&t);
    let dv = &mut app.data_view;
    ui.separator();
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        if !dv.query.trim().is_empty() {
            let title = if dv.query_error.is_some() || dv.value.is_some() {
                crate::native_lang::ui("Result").into_owned()
            } else {
                crate::said!("Results ({})", dv.results.len())
            };
            ui.selectable_value(&mut dv.shown, Shown::Results, title);
        }
        if dv.schema.is_some() {
            let title = crate::said!("Schema Problems ({})", dv.problems.len());
            ui.selectable_value(&mut dv.shown, Shown::Problems, title);
        }
        if dv.shown == Shown::Results {
            let r = &dv.results;
            if !r.is_empty()
                && ui
                    .button("Copy")
                    .on_hover_text("The values found, one to a line")
                    .clicked()
            {
                let all: Vec<String> = r
                    .iter()
                    .map(|i| {
                        let mut out = copy_value(tree, *i);
                        out.truncate(out.trim_end().len());
                        out
                    })
                    .collect();
                acts.push(Act::Copy(all.join("\n")));
            }
        }
    });
    let line = |ui: &mut Ui, text: &str, colour| {
        ui.horizontal_wrapped(|ui| {
            ui.add_space(6.0);
            ui.label(egui::RichText::new(text).color(colour));
        });
    };
    let rows: std::borrow::Cow<[Id]> = match dv.shown {
        Shown::Results => match (&dv.query_error, &dv.value) {
            (Some(e), _) => return line(ui, e, t.error),
            (_, Some(v)) => return line(ui, v, t.text),
            _ if dv.results.is_empty() => return line(ui, "Nothing found.", t.dim_text),
            _ => dv.results.as_slice().into(),
        },
        Shown::Problems if dv.checking.is_some() && dv.problems.is_empty() => {
            return line(ui, "Checking…", t.dim_text)
        }
        Shown::Problems if dv.problems.is_empty() => {
            return line(ui, "The document fits its schema.", t.dim_text)
        }
        Shown::Problems => dv.problems.iter().map(|p| p.node).collect(),
        Shown::Nothing => return,
    };
    let problems = (dv.shown == Shown::Problems).then_some(&dv.problems);
    egui::ScrollArea::vertical()
        .id_salt(("data_list", problems.is_some()))
        .auto_shrink([false, false])
        .show_rows(ui, ROW_H, rows.len(), |ui, range| {
            for i in range {
                let (r, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                let path = tree.path(rows[i]);
                let (text, colour) = match problems {
                    Some(p) => (one_line(&p[i].message), t.text),
                    None => value_text(tree, rows[i], &c),
                };
                crate::a11y::item(&resp, &format!("{path}: {text}"), false);
                let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                if resp.hovered() {
                    p.rect_filled(r, 0.0, t.hot_bg);
                }
                let font = FontId::proportional(12.5);
                let left = p.text(
                    r.left_center() + vec2(8.0, 0.0),
                    Align2::LEFT_CENTER,
                    &path,
                    font.clone(),
                    c.key,
                );
                p.text(
                    pos2(left.right() + 10.0, r.center().y),
                    Align2::LEFT_CENTER,
                    &text,
                    font,
                    colour,
                );
                if resp.on_hover_text(format!("{path}\n{text}")).clicked() {
                    acts.push(Act::Goto(rows[i]));
                }
            }
        });
}

fn go_to(app: &mut App, index: usize, offset: usize) {
    let tab = &mut app.tabs[index];
    let at = tab.doc.offset_to_char(offset);
    tab.doc.set_caret(at, false);
    tab.view.reveal_caret = true;
    app.data_view.caret = Some((tab.id, at));
}

/// What the typed text means for a node.
fn typed(tree: &Tree, id: Id, text: &str) -> Data {
    match tree.node(id).kind {
        Kind::Number | Kind::Bool | Kind::Null => Data::from_typed(text),
        Kind::Date => Data::Date(text.trim().into()),
        _ => Data::String(text.into()),
    }
}

fn run_acts(app: &mut App, ctx: &egui::Context, index: usize, tree: Option<&Tree>, acts: Vec<Act>) {
    let revision = app.tabs[index].doc.revision();
    let fresh = app.data_view.fresh(revision).is_some();
    for act in acts {
        match (act, tree) {
            (Act::Command(id), _) => app.run_command(ctx, id),
            (Act::Copy(text), _) => ctx.copy_text(text),
            (Act::Named, _) => {
                if let Err(e) = check_named(app, ctx) {
                    app.data_view.refused = Some(e);
                }
            }
            (Act::Schema(source), _) => {
                app.data_view.refused = None;
                app.data_view.schema = None;
                start_check(app, ctx, index, source);
            }
            (Act::Select(id), Some(tree)) => {
                app.data_view.selected = Some(tree.positions(id));
            }
            (Act::Goto(id), Some(tree)) => {
                app.data_view.selected = Some(tree.positions(shown_as(tree, id)));
                app.data_view.reveal = true;
                if fresh {
                    // to the value of a key, as the caret would find it
                    let n = tree.node(id);
                    let at = if id == tree.root { 0 } else { n.entry.start };
                    go_to(app, index, at);
                }
            }
            (Act::Toggle(id), Some(_)) => {
                let dv = &mut app.data_view;
                if let Some(r) = dv.rows.iter().find(|r| r.id == id) {
                    let hash = r.hash;
                    if !dv.toggled.remove(&hash) {
                        dv.toggled.insert(hash);
                    }
                    dv.rows_key = None;
                }
            }
            (Act::Edit(id, what), Some(tree)) if fresh => {
                let dv = &mut app.data_view;
                dv.selected = Some(tree.positions(id));
                dv.refused = None;
                dv.editing = Some(Editing {
                    id,
                    what,
                    text: match what {
                        What::Key => tree.node(id).key.clone().unwrap_or_default(),
                        What::Value => value_of(tree, id),
                    },
                    focus: true,
                });
            }
            (Act::Cancel, _) => app.data_view.editing = None,
            (Act::Commit, Some(tree)) => {
                let Some(e) = app.data_view.editing.take() else {
                    continue;
                };
                let at = Some(tree.positions(e.id));
                match e.what {
                    What::Key if tree.node(e.id).key.as_deref() != Some(&e.text) => {
                        apply(app, index, &Op::Rename(e.id, e.text), at);
                    }
                    What::Value if value_of(tree, e.id) != e.text => {
                        let data = typed(tree, e.id, &e.text);
                        let date = matches!(data, Data::Date(_));
                        let ok = apply(app, index, &Op::Set(e.id, data), at.clone());
                        if !ok && date {
                            // no date any more
                            let data = Data::from_typed(&e.text);
                            apply(app, index, &Op::Set(e.id, data), at);
                        }
                    }
                    _ => {}
                }
            }
            (Act::Op(op, select), Some(_)) => {
                let caret = matches!(select.as_ref().and_then(|s| s.last()), Some(&usize::MAX))
                    || (tree.is_some_and(|t| t.format == Format::Toml)
                        && matches!(op, Op::Insert { .. } | Op::Duplicate(_)));
                if caret {
                    // the end of what was inserted is in the new node
                    if apply(app, index, &op, None) {
                        app.data_view.caret = None;
                        let doc = &mut app.tabs[index].doc;
                        let mut at = doc.sel.caret;
                        while at > 0 && doc.char_at(at - 1).is_whitespace() {
                            at -= 1;
                        }
                        doc.set_caret(at, false);
                    }
                } else {
                    apply(app, index, &op, select);
                }
            }
            (Act::Convert(id, to), Some(tree)) => {
                if let Err(e) = convert(app, tree, id, to) {
                    app.data_view.refused = Some(e);
                }
            }
            _ => {}
        }
        // an edit makes the other acts' nodes stale
        if app.tabs.get(index).map(|t| t.doc.revision()) != Some(revision) {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str, f: Format, all: Option<bool>) -> Vec<String> {
        let tree = nex_data::parse(text, f).expect("reads");
        let c = colours(&crate::theme::Theme::new(crate::theme::Mode::Light));
        build_rows(&tree, &HashSet::new(), all)
            .iter()
            .map(|r| {
                format!(
                    "{}{} {}",
                    " ".repeat(r.depth),
                    key_text(&tree, r.id),
                    value_text(&tree, r.id, &c).0
                )
            })
            .collect()
    }

    #[test]
    fn rows_show_keys_and_values() {
        assert_eq!(
            rows(
                r#"{"a": [1, "x\ny"], "b": {"c": null}}"#,
                Format::Json,
                None
            ),
            [
                "JSON {2}",
                " a [2]",
                "  0 1",
                "  1 \"x↵y\"",
                " b {1}",
                "  c null"
            ]
        );
        assert_eq!(
            rows(
                "<r k='v'>\n <t>text</t>\n <!-- c -->\n <e/>\n</r>",
                Format::Xml,
                None
            ),
            ["r (2)", " @k v", " t text", " comment c", " e "]
        );
        assert_eq!(
            rows(r#"{"a": {"b": 1}}"#, Format::Json, Some(false)),
            ["JSON {1}", " a {1}  b: 1"]
        );
    }

    #[test]
    fn opens_the_way_to_a_node() {
        let text = "a:\n  b:\n    c:\n      d:\n        - 1\n";
        let tree = nex_data::parse(text, Format::Yaml).expect("reads");
        let id = tree.node_at(text.len() - 2);
        let mut dv = DataView {
            all: Some(false),
            ..Default::default()
        };
        open_to(&mut dv, &tree, id);
        let rows = build_rows(&tree, &dv.toggled, dv.all);
        assert!(rows.iter().any(|r| r.id == id));
        // once open it stays as it is
        let before = dv.toggled.clone();
        open_to(&mut dv, &tree, id);
        assert_eq!(dv.toggled, before);
    }
}
