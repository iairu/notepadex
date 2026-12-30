//! Boards and diagrams for a screen reader: Canvas boards, UMLet, draw.io
//! and Excalidraw. A picture of boxes and arrows says nothing to who cannot
//! see it, so each is given as a list: the shapes in the order one reads
//! them, a frame before what is in it, each with what it is connected to,
//! and then the connections.
//!
//! `nex-redraw` reads the four formats into one [`Sketch`]; this puts it
//! into words. Alt+Page Down and Alt+Page Up, which go from heading to
//! heading in a text, go from item to item here.

use crate::a11y_items::{asked, bounds, hang};
use crate::app::App;
use crate::navigation::{CMD_NEXT_SYMBOL, CMD_PREVIOUS_SYMBOL};
use egui::accesskit::{Action, Node, NodeId, Role};
use egui::{vec2, Context, Id, Pos2, Rect, Vec2};
use nex_diagram::geom::R;
use nex_redraw::{Form, Format, Head, Line, Setting, Shape, Sketch, Thing};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// The items that are given.
const MOST: usize = 2000;
/// The characters of a shape's text that are read, and of its name where
/// another item speaks of it.
const TEXT: usize = 2000;
const NAME: usize = 60;
/// The connections a shape tells of.
const TIES: usize = 20;

/// How a tab shows its board.
pub struct Surface {
    pub area: Rect,
    /// Where the board's own origin is on screen.
    pub origin: Pos2,
    pub zoom: f32,
    /// The ids of what is selected, and whether each is a line, if known.
    pub chosen: Vec<(String, Option<bool>)>,
}

impl Surface {
    fn rect(&self, r: &R) -> Rect {
        let at = |x: f64, y: f64| self.origin + vec2(x as f32, y as f32) * self.zoom;
        Rect::from_min_max(at(r.x, r.y), at(r.x + r.w, r.y + r.h))
    }
}

/// A shape or a connection in words.
#[derive(Clone, Debug, PartialEq)]
struct Item {
    id: String,
    line: bool,
    name: String,
    /// What it is connected to.
    about: String,
    rect: R,
}

#[derive(Debug, Default, PartialEq)]
struct Items {
    items: Vec<Item>,
    /// "4 shapes, 3 connections".
    about: String,
}

/// The items of the boards that were read, by tab.
#[derive(Default)]
pub struct Boards {
    read: HashMap<u64, ((u64, usize), Arc<Items>)>,
}

fn flat(text: &str, most: usize) -> String {
    let words = text.split_whitespace().filter(|w| *w != "---");
    let all = words.collect::<Vec<_>>().join(" ");
    match all.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", &all[..end]),
        None => all,
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What a shape is.
fn kind(s: &Shape, format: Format) -> &'static str {
    if format == Format::Canvas {
        return match s.form {
            Form::Frame => "group",
            _ if s.link.is_some() => "link",
            _ => "card",
        };
    }
    match s.form {
        Form::Rect => "rectangle",
        Form::Rounded => "rounded rectangle",
        Form::Ellipse => "ellipse",
        Form::Diamond => "diamond",
        Form::Text => "text",
        Form::Note => "note",
        Form::Actor => "actor",
        Form::Package(_) => "package",
        Form::Cube => "cube",
        Form::Frame => "frame",
        Form::Class(_) => "class",
        Form::Image(_) => "picture",
        Form::Drawing(_) => "shape",
    }
}

fn upper(text: &str) -> String {
    let mut c = text.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

fn box_of(t: &Thing) -> R {
    match t {
        Thing::Shape(s) => s.bounds(),
        Thing::Line(l) => R::around(l.points.iter().copied()).unwrap_or_default(),
    }
}

/// `all` as one reads a page: row by row, and each from left to right.
fn in_rows(things: &[Thing], mut all: Vec<usize>) -> Vec<usize> {
    all.sort_by(|a, b| {
        let (a, b) = (box_of(&things[*a]), box_of(&things[*b]));
        a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))
    });
    let mut out = Vec::with_capacity(all.len());
    let mut row: Vec<usize> = Vec::new();
    let mut end = f64::MIN;
    for i in all {
        let b = box_of(&things[i]);
        // (its middle is beside the first of the row)
        if !row.is_empty() && b.y + b.h / 2.0 > end {
            row.sort_by(|a, b| box_of(&things[*a]).x.total_cmp(&box_of(&things[*b]).x));
            out.append(&mut row);
        }
        if row.is_empty() {
            end = b.y + b.h;
        }
        row.push(i);
    }
    row.sort_by(|a, b| box_of(&things[*a]).x.total_cmp(&box_of(&things[*b]).x));
    out.append(&mut row);
    out
}

/// Puts words that are drawn apart from what they belong to back there: a
/// label beside its shape, the words at the ends of a line.
fn join_words(sketch: &mut Sketch) {
    let mut to_line: HashMap<String, Vec<String>> = HashMap::new();
    let mut to_shape: HashMap<String, String> = HashMap::new();
    let bare: HashSet<String> = sketch
        .shapes()
        .filter(|s| s.text.trim().is_empty())
        .map(|s| s.id.clone())
        .collect();
    sketch.things.retain(|t| {
        let Thing::Shape(s) = t else { return true };
        if let Some(line) = &s.of_line {
            let words = to_line.entry(line.clone()).or_default();
            words.push(s.text.clone());
            return false;
        }
        match s.id.strip_suffix("-label") {
            Some(of) if s.form == Form::Text && bare.contains(of) => {
                to_shape.insert(of.to_string(), s.text.clone());
                false
            }
            _ => true,
        }
    });
    for t in &mut sketch.things {
        match t {
            Thing::Shape(s) => {
                if let Some(text) = to_shape.remove(&s.id) {
                    s.text = text;
                }
            }
            Thing::Line(l) => {
                for words in to_line.remove(&l.id).into_iter().flatten() {
                    if !l.label.is_empty() {
                        l.label.push_str(", ");
                    }
                    l.label.push_str(&words);
                }
            }
        }
    }
}

/// The sketch in words.
fn items_of(mut sketch: Sketch, format: Format) -> Items {
    join_words(&mut sketch);
    let pen = |t: &Thing| matches!(t, Thing::Line(l) if l.pen && l.label.trim().is_empty());
    let strokes = sketch.things.iter().filter(|t| pen(t)).count();
    sketch.things.retain(|t| !pen(t));
    let things = &sketch.things;
    let frames = sketch.frames();
    let is_line = |i: &usize| matches!(things[*i], Thing::Line(_));

    // the shapes, those in a frame after it
    let mut inside: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for i in (0..things.len()).filter(|i| !is_line(i)) {
        inside.entry(frames[i]).or_default().push(i);
    }
    let mut order = Vec::new();
    let mut next = in_rows(things, inside.remove(&None).unwrap_or_default());
    next.reverse();
    while let Some(i) = next.pop() {
        order.push(i);
        let within = in_rows(things, inside.remove(&Some(i)).unwrap_or_default());
        next.extend(within.into_iter().rev());
    }
    let lines = in_rows(things, (0..things.len()).filter(is_line).collect());

    // what each is called; those without a text are counted
    let mut names: HashMap<&str, String> = HashMap::new();
    let mut unnamed: HashMap<&str, usize> = HashMap::new();
    for i in &order {
        let Thing::Shape(s) = &things[*i] else {
            continue;
        };
        let mut name = flat(&s.all_text(), NAME);
        if name.is_empty() {
            let what = kind(s, format);
            let n = unnamed.entry(what).or_default();
            *n += 1;
            name = format!("{} {n}", upper(what));
        }
        names.insert(&s.id, name);
    }
    let end = |l: &Line, k: usize| l.ends[k].as_deref().and_then(|id| names.get(id));

    // where the connections of each shape go
    #[derive(Default)]
    struct Ties {
        to: Vec<String>,
        from: Vec<String>,
        with: Vec<String>,
    }
    let mut ties: HashMap<&str, Ties> = HashMap::new();
    for i in &lines {
        let Thing::Line(l) = &things[*i] else {
            continue;
        };
        let ([Some(a), Some(b)], [Some(to_a), Some(to_b)]) =
            ([&l.ends[0], &l.ends[1]], [end(l, 0), end(l, 1)])
        else {
            continue;
        };
        let label = flat(&l.label, NAME);
        let say = |name: &str| match label.as_str() {
            "" => name.to_string(),
            label => format!("{name} ({label})"),
        };
        let (at_a, at_b) = (l.heads[0] != Head::None, l.heads[1] != Head::None);
        let (from_a, from_b) = (say(to_b), say(to_a));
        let of_a = ties.entry(a).or_default();
        match (at_a, at_b) {
            (false, true) => of_a.to.push(from_a),
            (true, false) => of_a.from.push(from_a),
            _ => of_a.with.push(from_a),
        }
        if a == b {
            continue;
        }
        let of_b = ties.entry(b).or_default();
        match (at_a, at_b) {
            (false, true) => of_b.from.push(from_b),
            (true, false) => of_b.to.push(from_b),
            _ => of_b.with.push(from_b),
        }
    }

    let mut items = Vec::new();
    for i in &order {
        let Thing::Shape(s) = &things[*i] else {
            continue;
        };
        let text = flat(&s.all_text(), TEXT);
        let mut name = match text.is_empty() {
            true => names[s.id.as_str()].clone(),
            false => format!("{text}, {}", kind(s, format)),
        };
        if let Some(Thing::Shape(frame)) = frames[*i].map(|f| &things[f]) {
            name.push_str(&format!(", in {}", names[frame.id.as_str()]));
        }
        let mut about = Vec::new();
        if let Some(t) = ties.get(s.id.as_str()) {
            for (what, all) in [
                ("leads to", &t.to),
                ("comes from", &t.from),
                ("connected with", &t.with),
            ] {
                if all.is_empty() {
                    continue;
                }
                let more = match all.len().saturating_sub(TIES) {
                    0 => String::new(),
                    n => crate::said!(" and {n} more"),
                };
                let some = &all[..all.len().min(TIES)];
                let what = crate::native_lang::ui(what);
                about.push(format!("{what} {}{more}", some.join(", ")));
            }
        }
        if let Some(link) = s.link.as_ref().filter(|l| **l != s.text) {
            about.push(crate::said!("links to {}", flat(link, TEXT)));
        }
        items.push(Item {
            id: s.id.clone(),
            line: false,
            name,
            about: about.join("; "),
            rect: s.bounds(),
        });
    }
    for i in &lines {
        let Thing::Line(l) = &things[*i] else {
            continue;
        };
        items.push(Item {
            id: l.id.clone(),
            line: true,
            name: line_name(l, end(l, 0), end(l, 1)),
            about: String::new(),
            rect: box_of(&things[*i]),
        });
    }
    let shape = match format {
        Format::Canvas => ("card", "cards"),
        _ => ("shape", "shapes"),
    };
    let mut about = vec![
        count(order.len(), shape.0, shape.1),
        count(lines.len(), "connection", "connections"),
    ];
    if strokes > 0 {
        about.push(count(strokes, "pen stroke", "pen strokes"));
    }
    if items.len() > MOST {
        about.push(crate::said!("the first {MOST} are listed"));
        items.truncate(MOST);
    }
    Items {
        items,
        about: about.join(", "),
    }
}

/// "Arrow from A to B: then".
fn line_name(l: &Line, a: Option<&String>, b: Option<&String>) -> String {
    let (at_a, at_b) = (l.heads[0] != Head::None, l.heads[1] != Head::None);
    let what = match at_a || at_b {
        true => crate::native_lang::ui("Arrow"),
        // (other languages have another word for a line of text)
        false => match crate::native_lang::ui("Connecting line") {
            std::borrow::Cow::Borrowed(_) => "Line".into(),
            line => line,
        },
    };
    let (from, to) = if at_a && !at_b { (b, a) } else { (a, b) };
    let mut name = match (from, to) {
        (Some(a), Some(b)) if at_a == at_b && at_a => {
            crate::said!("{what} both ways between {a} and {b}")
        }
        (Some(a), Some(b)) if at_a == at_b => crate::said!("{what} between {a} and {b}"),
        (Some(a), Some(b)) => crate::said!("{what} from {a} to {b}"),
        (Some(a), None) => crate::said!("{what} from {a}, to nothing"),
        (None, Some(b)) => crate::said!("{what} to {b}, from nothing"),
        (None, None) => crate::said!("{what}, not connected"),
    };
    let label = flat(&l.label, TEXT);
    if !label.is_empty() {
        name.push_str(&format!(": {label}"));
    }
    name
}

/// The ids an item can have in its file: `nex-redraw` gives another one to
/// what has a name that is taken.
fn ids_in_file(id: &str) -> Vec<String> {
    let mut out = vec![id.to_string()];
    let mut at = id;
    while let Some(less) = at.strip_suffix("-line").or(at.strip_suffix('+')) {
        out.push(less.to_string());
        at = less;
    }
    if let Some(less) = at.strip_prefix("shape-") {
        out.push(less.to_string());
    }
    out
}

fn is_chosen(item: &Item, chosen: &[(String, Option<bool>)]) -> bool {
    let ids = ids_in_file(&item.id);
    let same = |(id, line): &(String, Option<bool>)| {
        line.is_none_or(|l| l == item.line) && ids.contains(id)
    };
    chosen.iter().any(same)
}

/// Whether tab `index` shows a board or a diagram rather than its text.
fn shows(app: &App, index: usize) -> bool {
    crate::canvas::shows(app, index)
        || crate::umlet::shows(app, index)
        || crate::diagram::shows(app, index)
}

fn surface(app: &App, index: usize) -> Option<Surface> {
    if crate::canvas::shows(app, index) {
        crate::canvas::surface(app, index)
    } else if crate::umlet::shows(app, index) {
        crate::umlet::surface(app, index)
    } else {
        crate::diagram::surface(app, index)
    }
}

/// The items of the board in tab `index`, read again when it has changed.
fn items(app: &mut App, index: usize) -> Option<Arc<Items>> {
    let (format, page) = crate::redraw::source(app, index)?;
    let tab = &app.tabs[index];
    let (tab_id, key) = (tab.id, (tab.doc.revision(), page));
    if let Some((_, items)) = app.board_items.read.get(&tab_id).filter(|r| r.0 == key) {
        return Some(items.clone());
    }
    let text = app.tabs[index].doc.text();
    let fonts = crate::diagram::measure(app);
    let set = Setting {
        page,
        fonts: &fonts,
        now: 0.0,
    };
    // one that cannot be read says so itself
    let read = nex_redraw::read(&text, format, &set);
    let items = Arc::new(read.map_or_else(|_| Items::default(), |s| items_of(s, format)));
    let open: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.board_items.read.retain(|id, _| open.contains(id));
    app.board_items.read.insert(tab_id, (key, items.clone()));
    Some(items)
}

/// Selects `item`, and brings it into view.
fn choose(app: &mut App, index: usize, item: &Item) {
    let Some(s) = surface(app, index) else { return };
    let ids = ids_in_file(&item.id);
    let at = s.rect(&item.rect);
    let by = if s.area.shrink(10.0).contains_rect(at) {
        Vec2::ZERO
    } else {
        s.area.center() - at.center()
    };
    if crate::canvas::shows(app, index) {
        crate::canvas::choose(app, index, &ids, item.line, by);
    } else if crate::umlet::shows(app, index) {
        crate::umlet::choose(app, index, &ids, by);
    } else {
        crate::diagram::choose(app, index, &ids, by);
    }
}

/// Gives a screen reader the items of the board in tab `index`, and does
/// what it asks of them.
pub fn describe(app: &mut App, ctx: &Context, index: usize) {
    if !crate::a11y::enabled(ctx) {
        return;
    }
    let Some(all) = items(app, index) else { return };
    let tab_id = app.tabs[index].id;
    // (an item of the same place in the list is the same node, whatever its
    // name: ids are not unique in every file)
    let id = |i: usize| Id::unique(("board-item", tab_id, i)).accesskit_id();
    for (node, action) in asked(ctx) {
        let found = (0..all.items.len()).find(|i| id(*i) == node);
        let wanted = matches!(
            action,
            Action::Click | Action::Focus | Action::ScrollIntoView
        );
        if let Some(i) = found.filter(|_| wanted) {
            choose(app, index, &all.items[i]);
            ctx.request_repaint();
        }
    }
    let Some(s) = surface(app, index) else { return };
    let chosen: Vec<usize> = match s.chosen.is_empty() {
        true => Vec::new(),
        false => {
            let all = all.items.iter().enumerate();
            all.filter(|(_, it)| is_chosen(it, &s.chosen))
                .map(|(i, _)| i)
                .collect()
        }
    };
    let mut nodes: Vec<(NodeId, Node)> = Vec::with_capacity(all.items.len());
    for (i, item) in all.items.iter().enumerate() {
        let mut node = Node::new(Role::ListItem);
        node.set_label(item.name.as_str());
        if !item.about.is_empty() {
            node.set_description(item.about.as_str());
        }
        node.set_selected(chosen.contains(&i));
        node.set_position_in_set(i);
        node.set_size_of_set(all.items.len());
        for action in [Action::Click, Action::Focus, Action::ScrollIntoView] {
            node.add_action(action);
        }
        let seen = s.rect(&item.rect).intersect(s.area);
        if seen.width() >= 0.0 && seen.height() >= 0.0 {
            node.set_bounds(bounds(seen));
        }
        nodes.push((id(i), node));
    }
    let list = Id::unique(("board-items", tab_id));
    let name = crate::said!("Items of {}", app.tabs[index].name());
    ctx.accesskit_node_builder(list, |node| {
        node.set_role(Role::List);
        node.set_label(name);
        node.set_description(all.about.as_str());
        node.set_size_of_set(all.items.len());
        node.set_bounds(bounds(s.area));
    });
    let top = nodes.iter().map(|n| n.0).collect();
    hang(ctx, list, top, nodes);
    // the keys are the board's while nothing has the focus
    let free = ctx.memory(|m| m.focused().is_none());
    if let (true, true, [one]) = (free, index == app.active, &chosen[..]) {
        ctx.accesskit_node_builder(egui::accesskit_root_id(), |node| {
            node.set_active_descendant(id(*one));
        });
    }
}

/// The board the keys go to.
fn active(app: &App) -> Option<usize> {
    let last = app.tabs.len().checked_sub(1)?;
    let index = crate::views::document_index(app, app.active.min(last));
    shows(app, index).then_some(index)
}

pub fn handles(app: &App, id: i32) -> bool {
    matches!(id, CMD_NEXT_SYMBOL | CMD_PREVIOUS_SYMBOL) && active(app).is_some()
}

/// Goes to the next or the previous item.
pub fn run(app: &mut App, ctx: &Context, id: i32) {
    let Some(index) = active(app) else { return };
    let (Some(all), Some(s)) = (items(app, index), surface(app, index)) else {
        return;
    };
    let forward = id == CMD_NEXT_SYMBOL;
    let chosen = |it: &Item| is_chosen(it, &s.chosen);
    let to = if forward {
        match all.items.iter().rposition(chosen) {
            Some(i) => i + 1,
            None => 0,
        }
    } else {
        match all.items.iter().position(chosen) {
            Some(i) => i.wrapping_sub(1),
            None => all.items.len().wrapping_sub(1),
        }
    };
    match all.items.get(to) {
        Some(item) => choose(app, index, item),
        None if all.items.is_empty() => {
            crate::a11y::announce(ctx, crate::native_lang::ui("The board is empty"))
        }
        None if forward => {
            crate::a11y::announce(ctx, crate::native_lang::ui("No item after this one"))
        }
        None => crate::a11y::announce(ctx, crate::native_lang::ui("No item before this one")),
    }
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fonts() -> nex_diagram::model::Fonts {
        Arc::new(nex_diagram::text::Rough)
    }

    fn read(text: &str, format: Format) -> Items {
        let fonts = fonts();
        let set = Setting {
            page: 0,
            fonts: &fonts,
            now: 0.0,
        };
        items_of(nex_redraw::read(text, format, &set).unwrap(), format)
    }

    fn told(items: &Items) -> Vec<(&str, &str)> {
        let all = items.items.iter();
        all.map(|i| (i.name.as_str(), i.about.as_str())).collect()
    }

    #[test]
    fn a_board_is_read_frame_by_frame_with_its_connections() {
        let board = r##"{"nodes":[
            {"id":"c","type":"text","text":"Ship","x":600,"y":40,"width":100,"height":60},
            {"id":"b","type":"text","text":"# Build\nand test","x":150,"y":50,"width":100,"height":60},
            {"id":"a","type":"text","text":"Plan","x":20,"y":40,"width":100,"height":60},
            {"id":"e","type":"text","text":"","x":20,"y":400,"width":100,"height":60},
            {"id":"g","type":"group","label":"Sprint 1","x":0,"y":0,"width":300,"height":200}
          ],"edges":[
            {"id":"1","fromNode":"a","toNode":"b","label":"then"},
            {"id":"a","fromNode":"b","toNode":"c","toEnd":"none"},
            {"id":"3","fromNode":"c","toNode":"a","fromEnd":"arrow"}
          ]}"##;
        let items = read(board, Format::Canvas);
        assert_eq!(items.about, "5 cards, 3 connections");
        assert_eq!(
            told(&items),
            [
                ("Sprint 1, group", ""),
                (
                    "Plan, card, in Sprint 1",
                    "leads to Build and test (then); connected with Ship"
                ),
                (
                    "Build and test, card, in Sprint 1",
                    "comes from Plan (then); connected with Ship"
                ),
                ("Ship, card", "connected with Plan, Build and test"),
                ("Card 1", ""),
                ("Arrow from Plan to Build and test: then", ""),
                ("Arrow both ways between Ship and Plan", ""),
                ("Line between Build and test and Ship", ""),
            ]
        );
        // the arrow that has the id of a card, and the one named "1"
        let line = |name: &str| {
            items
                .items
                .iter()
                .find(|i| i.name.starts_with(name))
                .unwrap()
        };
        assert!(is_chosen(line("Line"), &[("a".into(), Some(true))]));
        assert!(!is_chosen(line("Line"), &[("a".into(), Some(false))]));
        assert!(is_chosen(line("Plan"), &[("a".into(), Some(false))]));
        assert!(is_chosen(line("Arrow from"), &[("1".into(), None)]));
    }

    #[test]
    fn every_format_has_its_shapes_and_their_connections() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let board = dir.join("../nex-redraw/tests/sample.canvas");
        let board = std::fs::read_to_string(board).unwrap();
        let fonts = fonts();
        let set = Setting {
            page: 0,
            fonts: &fonts,
            now: 0.0,
        };
        for format in Format::ALL {
            let text = match format {
                Format::Canvas => board.clone(),
                _ => {
                    nex_redraw::convert(&board, Format::Canvas, format, &set)
                        .unwrap()
                        .text
                }
            };
            let items = read(&text, format);
            let ties = items.items.iter().filter(|i| !i.about.is_empty()).count();
            let lines = items.items.iter().filter(|i| i.line).count();
            assert!(ties > 0 && lines > 0, "{format:?}: {items:#?}");
        }
    }
}
