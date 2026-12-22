//! The Hierarchy panel: who calls a function and what it calls, or the
//! types above and below a type, as a tree whose levels are asked from the
//! language server when they are opened.

use crate::app::App;
use crate::lsp_features::{go_to, Pending};
use crate::panels::Panel;
use crate::scroll_menu::ResponseExt as _;
use egui::{pos2, vec2, Align2, Color32, FontId, Key, Modifiers, Rect, Sense, Ui};
use nex_lsp::{HierarchyItem, Position, Query, Range, Way};
use std::path::{Path, PathBuf};

/// The most rows one level can have.
const MAX_CHILDREN: usize = 1000;

struct Node {
    item: HierarchyItem,
    parent: Option<usize>,
    /// `None` until the server was asked.
    children: Option<Vec<usize>>,
    open: bool,
    /// The question it was asked with last, while no answer came.
    asked: Option<u64>,
    /// The same function or type is further up: it is not opened again.
    repeats: bool,
}

pub struct Tree {
    /// The document it was asked for in.
    tab: u64,
    way: Way,
    nodes: Vec<Node>,
    roots: Vec<usize>,
    selected: Option<usize>,
    /// Counts the questions, so that late answers to old ones are known.
    asked: u64,
    /// What is shown while there is no tree.
    note: String,
    /// Scroll to the selection.
    reveal: bool,
}

impl Default for Tree {
    fn default() -> Self {
        Tree {
            tab: 0,
            way: Way::Callers,
            nodes: Vec::new(),
            roots: Vec::new(),
            selected: None,
            asked: 0,
            note:
                "Put the caret on a function or type, then choose NPP Plug-Ins > Language Server > \
                   Show Calls To, Show Calls From, Show Supertypes or Show Subtypes."
                    .into(),
            reveal: false,
        }
    }
}

fn same(a: &HierarchyItem, b: &HierarchyItem) -> bool {
    a.symbol.name == b.symbol.name
        && a.symbol.path == b.symbol.path
        && a.symbol.selection == b.symbol.selection
}

impl Tree {
    fn clear(&mut self) {
        self.nodes.clear();
        self.roots.clear();
        self.selected = None;
    }

    fn set_roots(&mut self, items: Vec<HierarchyItem>) {
        self.clear();
        self.roots = self.add(None, items);
        self.selected = self.roots.first().copied();
    }

    fn add(&mut self, parent: Option<usize>, items: Vec<HierarchyItem>) -> Vec<usize> {
        let mut out = Vec::new();
        for item in items.into_iter().take(MAX_CHILDREN) {
            let mut up = parent;
            let mut repeats = false;
            while let Some(n) = up {
                repeats |= same(&self.nodes[n].item, &item);
                up = self.nodes[n].parent;
            }
            out.push(self.nodes.len());
            self.nodes.push(Node {
                item,
                parent,
                children: None,
                open: false,
                asked: None,
                repeats,
            });
        }
        out
    }

    /// The rows shown, with their depth.
    fn rows(&self) -> Vec<(usize, usize)> {
        fn walk(t: &Tree, nodes: &[usize], depth: usize, out: &mut Vec<(usize, usize)>) {
            for &n in nodes {
                out.push((n, depth));
                if let (true, Some(c)) = (t.nodes[n].open, &t.nodes[n].children) {
                    walk(t, c, depth + 1, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, &self.roots, 0, &mut out);
        out
    }

    /// Whether the row can be opened: not known to be a leaf.
    fn expandable(&self, n: usize) -> bool {
        let n = &self.nodes[n];
        !n.repeats && n.children.as_ref().is_none_or(|c| !c.is_empty())
    }

    /// Where a double click on `n` goes: the call for a caller, otherwise
    /// the item itself.
    fn target(&self, n: usize) -> Option<(PathBuf, Range)> {
        let node = &self.nodes[n];
        let path = node.item.symbol.path.clone()?;
        let call = (self.way == Way::Callers)
            .then(|| node.item.from_ranges.first().copied())
            .flatten();
        Some((path, call.unwrap_or(node.item.symbol.selection)))
    }

    /// The calls behind `n`, and the file they are in.
    fn calls(&self, n: usize) -> Option<(PathBuf, &[Range])> {
        let node = &self.nodes[n];
        let file = match self.way {
            Way::Callers => &node.item,
            Way::Callees => &self.nodes[node.parent?].item,
            _ => return None,
        };
        Some((file.symbol.path.clone()?, &node.item.from_ranges))
    }
}

fn way_title(way: Way) -> &'static str {
    match way {
        Way::Callers => "Calls To",
        Way::Callees => "Calls From",
        Way::Supertypes => "Supertypes",
        Way::Subtypes => "Subtypes",
    }
}

/// Shows the hierarchy of what is at `pos` of document `tab`.
pub fn show(app: &mut App, ctx: &egui::Context, tab: u64, pos: Position, way: Way) {
    if !app.panels.visible(Panel::Hierarchy) {
        app.panels.toggle(Panel::Hierarchy);
    }
    let tree = &mut app.lsp.hierarchy;
    tree.clear();
    tree.tab = tab;
    tree.way = way;
    tree.asked += 1;
    tree.note = "Asking the language server...".into();
    let asked = tree.asked;
    crate::lsp_features::ask(
        app,
        ctx,
        tab,
        Query::PrepareHierarchy {
            pos,
            types: way.is_types(),
        },
        Pending::HierarchyRoot { asked },
    );
}

/// The roots came (or the reason why there are none).
pub fn roots(
    app: &mut App,
    ctx: &egui::Context,
    asked: u64,
    items: Result<Vec<HierarchyItem>, String>,
) {
    let tree = &mut app.lsp.hierarchy;
    if tree.asked != asked {
        return;
    }
    match items {
        Ok(items) if items.is_empty() => {
            tree.note = if tree.way.is_types() {
                "There is no type at the caret.".into()
            } else {
                "There is no function at the caret.".into()
            }
        }
        Ok(items) => {
            tree.set_roots(items);
            for n in tree.roots.clone() {
                open(app, ctx, n);
            }
        }
        Err(e) => tree.note = e,
    }
}

/// A level came.
pub fn level(
    app: &mut App,
    asked: u64,
    items: Result<Vec<HierarchyItem>, String>,
) -> Option<String> {
    let tree = &mut app.lsp.hierarchy;
    let n = tree.nodes.iter().position(|n| n.asked == Some(asked))?;
    tree.nodes[n].asked = None;
    match items {
        Ok(items) => {
            let children = tree.add(Some(n), items);
            tree.nodes[n].children = Some(children);
            None
        }
        // it can be tried again
        Err(e) => {
            tree.nodes[n].open = false;
            Some(e)
        }
    }
}

/// Opens a row, asking for its level the first time.
fn open(app: &mut App, ctx: &egui::Context, n: usize) {
    let tree = &mut app.lsp.hierarchy;
    if !tree.expandable(n) {
        return;
    }
    tree.nodes[n].open = true;
    if tree.nodes[n].children.is_some() || tree.nodes[n].asked.is_some() {
        return;
    }
    tree.asked += 1;
    let asked = tree.asked;
    tree.nodes[n].asked = Some(asked);
    let query = Query::Hierarchy {
        item: Box::new(tree.nodes[n].item.clone()),
        way: tree.way,
    };
    // the document it started in may be closed by now
    let tab = tree.tab;
    let tab = app
        .tabs
        .iter()
        .map(|t| t.id)
        .find(|id| *id == tab)
        .unwrap_or_else(|| app.tab().id);
    crate::lsp_features::ask(app, ctx, tab, query, Pending::HierarchyLevel { asked });
}

/// Looks the other way from the same roots.
fn turn(app: &mut App, ctx: &egui::Context, way: Way) {
    let tree = &mut app.lsp.hierarchy;
    let items: Vec<HierarchyItem> = tree
        .roots
        .iter()
        .map(|&n| tree.nodes[n].item.clone())
        .collect();
    tree.way = way;
    tree.set_roots(items);
    for n in tree.roots.clone() {
        open(app, ctx, n);
    }
}

enum Act {
    Open(usize),
    Close(usize),
    Select(usize),
    Go(PathBuf, Range),
    Turn(Way),
    Caret,
    /// The hierarchy of this row's item, from the top.
    Root(usize, Way),
}

fn kind_color(kind: u32, t: &crate::theme::Theme) -> Color32 {
    match kind {
        // classes, enums, interfaces and structs
        5 | 10 | 11 | 23 => Color32::from_rgb(0xD0, 0x90, 0x00),
        // functions, methods and constructors
        6 | 9 | 12 => Color32::from_rgb(0x9A, 0x5C, 0xD0),
        _ => t.dim_text,
    }
}

fn kind_letter(kind: u32) -> &'static str {
    match kind {
        5 => "C",
        6 | 9 => "m",
        10 => "E",
        11 => "I",
        12 => "f",
        23 => "S",
        2..=4 => "M",
        _ => "\u{2022}",
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub fn panel_ui(app: &mut App, ui: &mut Ui) {
    let t = app.theme;
    let ctx = ui.ctx().clone();
    let id = egui::Id::unique("hierarchy_tree");
    let mut act = None;
    let tree = &mut app.lsp.hierarchy;

    ui.horizontal(|ui| {
        ui.add_space(4.0);
        let ways = if tree.way.is_types() {
            [Way::Supertypes, Way::Subtypes]
        } else {
            [Way::Callers, Way::Callees]
        };
        for way in ways {
            let on = tree.way == way;
            let r = ui.add_enabled(
                !tree.roots.is_empty(),
                egui::Button::new(way_title(way)).selected(on),
            );
            if r.clicked() && !on {
                act = Some(Act::Turn(way));
            }
        }
        if ui
            .button("\u{27F3}")
            .on_hover_text("Ask again, for what is at the caret now")
            .clicked()
        {
            act = Some(Act::Caret);
        }
    });
    ui.add_space(4.0);

    if tree.roots.is_empty() {
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(6, 4))
            .show(ui, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(&tree.note).color(t.dim_text)).wrap());
            });
    }

    // the tree takes the keyboard once clicked
    let rows = tree.rows();
    let focused = ui.memory(|m| m.has_focus(id));
    if focused {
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
        let at = rows.iter().position(|(n, _)| Some(*n) == tree.selected);
        let pressed = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if let Some(at) = at {
            let n = rows[at].0;
            let is_open = tree.nodes[n].open && tree.expandable(n);
            if pressed(Key::ArrowDown) && at + 1 < rows.len() {
                act = Some(Act::Select(rows[at + 1].0));
            } else if pressed(Key::ArrowUp) && at > 0 {
                act = Some(Act::Select(rows[at - 1].0));
            } else if pressed(Key::ArrowRight) {
                act = match &tree.nodes[n].children {
                    Some(c) if is_open => c.first().map(|&c| Act::Select(c)),
                    _ => Some(Act::Open(n)),
                };
            } else if pressed(Key::ArrowLeft) {
                act = if is_open {
                    Some(Act::Close(n))
                } else {
                    tree.nodes[n].parent.map(Act::Select)
                };
            } else if pressed(Key::Enter) {
                act = tree.target(n).map(|(p, r)| Act::Go(p, r));
            }
            tree.reveal |= matches!(act, Some(Act::Select(_)));
        }
    }

    let area = ui.available_rect_before_wrap();
    if ui.interact(area, id, Sense::click()).clicked() {
        ui.memory_mut(|m| m.request_focus(id));
    }
    let row_h = (ui.text_style_height(&egui::TextStyle::Body) + 6.0).max(20.0);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let small = FontId::proportional(font.size * 0.88);
    egui::ScrollArea::both()
        .id_salt("hierarchy")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for &(n, depth) in &rows {
                let node = &tree.nodes[n];
                let s = &node.item.symbol;
                let name = ui
                    .painter()
                    .layout_no_wrap(s.name.clone(), font.clone(), t.text);
                let mut note = match tree.target(n) {
                    Some((p, r)) => format!("{}:{}", file_name(&p), r.start.line + 1),
                    None => String::new(),
                };
                let calls = node.item.from_ranges.len();
                if calls > 1 {
                    note.push_str(&format!("  \u{00D7}{calls}"));
                }
                if node.repeats {
                    note.push_str("  (recursive)");
                }
                if node.asked.is_some() {
                    note.push_str("  ...");
                } else if node.open && node.children.as_ref().is_some_and(Vec::is_empty) {
                    note.push_str(match tree.way {
                        Way::Callers => "  (no callers)",
                        Way::Callees => "  (no calls)",
                        _ => "  (none)",
                    });
                }
                let note = ui.painter().layout_no_wrap(note, small.clone(), t.dim_text);
                let indent = depth as f32 * 16.0;
                let width = (indent + 44.0 + name.size().x + 10.0 + note.size().x + 8.0)
                    .max(ui.available_width());
                let (rect, resp) = ui.allocate_exact_size(vec2(width, row_h), Sense::click());
                let selected = tree.selected == Some(n);
                crate::a11y::item(&resp, &s.name, selected);
                if selected {
                    crate::a11y::active_item(ui.ctx(), id, resp.id);
                    ui.painter().rect_filled(rect, 0.0, t.selection);
                    if std::mem::take(&mut tree.reveal) {
                        resp.scroll_to_me(None);
                    }
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect, 0.0, t.hot_bg);
                }
                let left = rect.left() + indent;
                let arrow = Rect::from_min_size(pos2(left, rect.top()), vec2(20.0, row_h));
                if tree.expandable(n) {
                    let c = arrow.center();
                    let pts = if node.open {
                        [vec2(-4.0, -2.0), vec2(4.0, -2.0), vec2(0.0, 3.0)]
                    } else {
                        [vec2(-2.0, -4.0), vec2(3.0, 0.0), vec2(-2.0, 4.0)]
                    };
                    ui.painter().add(egui::Shape::convex_polygon(
                        pts.iter().map(|p| c + *p).collect(),
                        t.dim_text,
                        egui::Stroke::NONE,
                    ));
                }
                ui.painter().text(
                    pos2(left + 30.0, rect.center().y),
                    Align2::CENTER_CENTER,
                    kind_letter(s.kind),
                    FontId::monospace(font.size),
                    kind_color(s.kind, &t),
                );
                let x = left + 42.0;
                let y = |g: &egui::Galley| rect.center().y - g.size().y / 2.0;
                let end = x + name.size().x;
                let (name_y, note_y) = (y(&name), y(&note));
                ui.painter().galley(pos2(x, name_y), name, t.text);
                ui.painter()
                    .galley(pos2(end + 10.0, note_y), note, t.dim_text);

                let on_arrow = resp
                    .interact_pointer_pos()
                    .is_some_and(|p| arrow.contains(p));
                let toggle = if node.open {
                    Act::Close(n)
                } else {
                    Act::Open(n)
                };
                if resp.clicked() {
                    ui.memory_mut(|m| m.request_focus(id));
                    act = Some(if on_arrow { toggle } else { Act::Select(n) });
                } else if resp.secondary_clicked() {
                    act = Some(Act::Select(n));
                }
                if resp.double_clicked() && !on_arrow {
                    act = tree.target(n).map(|(p, r)| Act::Go(p, r));
                }
                resp.scroll_context_menu(|ui| {
                    if let Some(p) = &s.path {
                        if ui.button("Go to Definition").clicked() {
                            act = Some(Act::Go(p.clone(), s.selection));
                        }
                    }
                    if let Some((p, calls)) = tree.calls(n) {
                        for r in calls {
                            let title = format!("Go to Call in Line {}", r.start.line + 1);
                            if ui.button(title).clicked() {
                                act = Some(Act::Go(p.clone(), *r));
                            }
                        }
                    }
                    ui.separator();
                    let ways = if tree.way.is_types() {
                        [Way::Supertypes, Way::Subtypes]
                    } else {
                        [Way::Callers, Way::Callees]
                    };
                    for way in ways {
                        let title = format!("Start Here: {}", way_title(way));
                        if ui.button(title).clicked() {
                            act = Some(Act::Root(n, way));
                        }
                    }
                });
                let mut tip = s.name.clone();
                if let Some(d) = &s.detail {
                    tip.push('\n');
                    tip.push_str(d);
                }
                if let Some(p) = &s.path {
                    tip.push_str(&format!("\n{}:{}", p.display(), s.selection.start.line + 1));
                }
                resp.on_hover_text(tip);
            }
        });

    match act {
        Some(Act::Open(n)) => {
            tree.selected = Some(n);
            open(app, &ctx, n);
        }
        Some(Act::Close(n)) => {
            tree.selected = Some(n);
            tree.nodes[n].open = false;
        }
        Some(Act::Select(n)) => tree.selected = Some(n),
        Some(Act::Go(path, range)) => go_to(app, &path, range),
        Some(Act::Turn(way)) => turn(app, &ctx, way),
        Some(Act::Caret) => {
            let way = tree.way;
            crate::lsp_features::hierarchy_at_caret(app, &ctx, way);
        }
        Some(Act::Root(n, way)) => {
            tree.roots = vec![n];
            turn(app, &ctx, way);
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nex_lsp::features::Symbol;

    fn item(name: &str, line: u32) -> HierarchyItem {
        let at = Position { line, character: 0 };
        let range = Range { start: at, end: at };
        HierarchyItem {
            symbol: Symbol {
                name: name.into(),
                detail: None,
                kind: 12,
                path: Some(PathBuf::from(format!("/{name}.rs"))),
                range,
                selection: range,
                container: None,
                depth: 0,
            },
            from_ranges: vec![Range {
                start: Position {
                    line: line + 5,
                    character: 0,
                },
                end: Position {
                    line: line + 5,
                    character: 1,
                },
            }],
            server: 1,
            raw: Default::default(),
        }
    }

    #[test]
    fn rows_recursion_and_targets() {
        let mut t = Tree::default();
        t.set_roots(vec![item("a", 1)]);
        assert!(t.expandable(0), "not asked yet");
        let c = t.add(Some(0), vec![item("b", 2), item("a", 1)]);
        t.nodes[0].children = Some(c);
        assert_eq!(t.rows(), [(0, 0)], "closed");
        t.nodes[0].open = true;
        assert_eq!(t.rows(), [(0, 0), (1, 1), (2, 1)]);
        // `a` calling itself is not opened for ever
        assert!(t.nodes[2].repeats && !t.expandable(2));
        t.nodes[1].children = Some(vec![]);
        assert!(!t.expandable(1), "known to have none");
        // a caller leads to its call, a callee to its definition
        assert_eq!(t.target(1).unwrap().1.start.line, 7);
        assert_eq!(t.calls(1).unwrap().0, Path::new("/b.rs"));
        t.way = Way::Callees;
        assert_eq!(t.target(1).unwrap().1.start.line, 2);
        assert_eq!(t.calls(1).unwrap().0, Path::new("/a.rs"));
        assert!(t.calls(0).is_none(), "nothing calls the root here");
    }
}
