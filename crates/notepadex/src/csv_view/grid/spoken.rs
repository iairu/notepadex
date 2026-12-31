//! The table as a screen reader gets it: a grid with its headers, rows and
//! cells. Windows, macOS and Linux do not tell a reader which header a cell
//! is under, so each cell says that itself: "12.50, Price, B3".

use super::{column_name, formula, Cache, Sel, TableView};
use crate::a11y_items::{asked, bounds, hang};
use egui::accesskit::{Action, Node, NodeId, Role, SortDirection};
use egui::{Context, Rect};
use std::ops::Range;

/// The cells that are described: those on screen and the ones around them,
/// for a reader that goes on past the edge.
const CELLS: usize = 1500;
const COLUMNS: usize = 60;
/// The characters of a cell that are read.
const CHARS: usize = 4000;

/// What a screen reader wants of a cell: it is selected, or only shown.
pub(super) enum Wish {
    Select(usize, usize),
    Show(usize, usize),
}

/// `shown` widened on both sides to `most` of `0..len`.
fn widen(shown: Range<usize>, most: usize, len: usize) -> Range<usize> {
    let more = most.saturating_sub(shown.len());
    let from = shown.start.saturating_sub(more / 2);
    let to = (from + most.max(shown.len())).min(len);
    to.saturating_sub(most.max(shown.len())).min(from)..to
}

/// A range and `also`, in order.
fn with(range: Range<usize>, also: usize) -> Vec<usize> {
    let mut all: Vec<usize> = range.collect();
    if let Err(at) = all.binary_search(&also) {
        all.insert(at, also);
    }
    all
}

/// The rows and columns described, for those on screen.
fn described(
    tv: &TableView,
    cache: &Cache,
    rows: Range<usize>,
    cols: Range<usize>,
) -> (Vec<usize>, Vec<usize>) {
    let (r, c) = tv.sel.caret;
    let cols = with(widen(cols, COLUMNS, cache.parsed.cols), c);
    let most = (CELLS / cols.len()).max(1);
    let mut all = with(widen(rows, most, cache.rows() + 1), r);
    let header = usize::from(tv.header && cache.rows() > 0);
    if header == 1 && all.first() != Some(&0) {
        all.insert(0, 0);
    }
    (all, cols)
}

fn cell_id(tv: &TableView, r: usize, c: usize) -> NodeId {
    tv.id(("csv_cell", r, c)).accesskit_id()
}

/// What the column is called, for its cells.
fn header(tv: &TableView, cache: &Cache, c: usize) -> String {
    let name = if c >= cache.parsed.cols {
        return crate::native_lang::ui("New Column").into_owned();
    } else if tv.header && cache.records() > 0 {
        cache.shown(0, c).trim()
    } else {
        ""
    };
    match name {
        "" => crate::said!("Column {}", column_name(c)),
        n => n.chars().take(CHARS).collect(),
    }
}

fn cell_node(tv: &TableView, cache: &Cache, r: usize, c: usize) -> Node {
    let heads = r == 0 && tv.header && cache.rows() > 0;
    let record = cache.record(r);
    let inside = r < cache.rows() && c < cache.parsed.cols;
    let text = if inside { cache.shown(record, c) } else { "" };
    let mut node = Node::new(if heads {
        Role::ColumnHeader
    } else {
        Role::GridCell
    });
    if text.trim().is_empty() {
        node.set_label(crate::native_lang::ui("blank"));
    } else {
        node.set_label(text.chars().take(CHARS).collect::<String>());
    }
    let name = formula::cell_name(record, c);
    let mut about = if heads {
        crate::said!("header, {name}")
    } else {
        format!("{}, {name}", header(tv, cache, c))
    };
    if r >= cache.rows() {
        about.push_str(&crate::native_lang::ui(", new row"));
    }
    if let Some(error) = cache.result(record, c).and_then(|s| s.error) {
        about.push_str(&format!(", {error}"));
    }
    if (r, c) == tv.sel.caret && tv.sel.anchor != tv.sel.caret {
        let (r0, c0, r1, c1) = tv.sel.bounds();
        let name = |r, c| formula::cell_name(cache.record(r), c);
        about.push_str(&crate::said!(
            ", {} to {} selected",
            name(r0, c0),
            name(r1, c1)
        ));
    }
    node.set_description(about);
    node.set_row_index(r);
    node.set_column_index(c);
    node.set_row_index_text((record + 1).to_string());
    node.set_column_index_text(column_name(c));
    node.set_selected(tv.sel.has(r, c));
    if let (true, Some((_, up))) = (heads, tv.sort.filter(|s| s.0 == c)) {
        node.set_sort_direction(if up {
            SortDirection::Ascending
        } else {
            SortDirection::Descending
        });
    }
    for action in [Action::Click, Action::Focus, Action::ScrollIntoView] {
        node.add_action(action);
    }
    node
}

/// Describes the table: `rows` and `cols` are on screen, and `cell` and
/// `number` are where a cell and the number of a row are seen.
pub(super) fn describe(
    tv: &TableView,
    ctx: &Context,
    rows: Range<usize>,
    cols: Range<usize>,
    cell: impl Fn(usize, usize) -> Option<Rect>,
    number: impl Fn(usize) -> Option<Rect>,
) {
    let cache = tv.cache.as_ref().expect("parsed");
    let (rows, cols) = described(tv, cache, rows, cols);
    let mut nodes = Vec::with_capacity(rows.len() * (cols.len() + 2));
    let mut top = Vec::with_capacity(rows.len());
    for &r in &rows {
        let mut row = Node::new(Role::Row);
        row.set_row_index(r);
        let mut head = Node::new(Role::RowHeader);
        head.set_label(if r < cache.rows() {
            crate::said!("Row {}", cache.record(r) + 1)
        } else {
            crate::native_lang::ui("New Row").into_owned()
        });
        head.set_row_index(r);
        if let Some(seen) = number(r) {
            head.set_bounds(bounds(seen));
        }
        let head_id = tv.id(("csv_row", r)).accesskit_id();
        row.push_child(head_id);
        nodes.push((head_id, head));
        for &c in &cols {
            let mut node = cell_node(tv, cache, r, c);
            if let Some(seen) = cell(r, c) {
                node.set_bounds(bounds(seen));
            }
            row.push_child(cell_id(tv, r, c));
            nodes.push((cell_id(tv, r, c), node));
        }
        let id = tv.id(("csv_line", r)).accesskit_id();
        top.push(id);
        nodes.push((id, row));
    }
    let caret = cell_id(tv, tv.sel.caret.0, tv.sel.caret.1);
    ctx.accesskit_node_builder(tv.grid_id(), |node| {
        node.set_role(Role::Grid);
        node.set_label("Table");
        node.set_description(size(cache));
        node.set_row_count(cache.rows());
        node.set_column_count(cache.parsed.cols);
        node.set_multiselectable();
        node.set_active_descendant(caret);
    });
    hang(ctx, tv.grid_id(), top, nodes);
}

fn size(cache: &Cache) -> String {
    let count = |n: usize, what: &str| match n {
        1 => format!("1 {what}"),
        n => format!("{n} {what}s"),
    };
    let (rows, cols) = (cache.rows(), cache.parsed.cols);
    format!("{}, {}", count(rows, "row"), count(cols, "column"))
}

/// What a screen reader asks of the cells in this frame.
pub(super) fn wishes(
    tv: &TableView,
    ctx: &Context,
    rows: Range<usize>,
    cols: Range<usize>,
) -> Vec<Wish> {
    let asked = asked(ctx);
    if asked.is_empty() {
        return Vec::new();
    }
    let cache = tv.cache.as_ref().expect("parsed");
    let (rows, cols) = described(tv, cache, rows, cols);
    let mut out = Vec::new();
    for (id, action) in asked {
        let cells = || rows.iter().flat_map(|r| cols.iter().map(|c| (*r, *c)));
        let Some((r, c)) = cells().find(|(r, c)| cell_id(tv, *r, *c) == id) else {
            continue;
        };
        out.push(match action {
            Action::Click | Action::Focus => Wish::Select(r, c),
            Action::ScrollIntoView => Wish::Show(r, c),
            _ => continue,
        });
    }
    out
}

impl Wish {
    /// The cell alone, as a click selects it.
    pub(super) fn selection(&self) -> Option<Sel> {
        match self {
            Wish::Select(r, c) => Some(Sel::cell((*r, *c))),
            Wish::Show(..) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_grows_to_both_sides() {
        assert_eq!(widen(40..50, 30, 100), 30..60);
        assert_eq!(widen(0..10, 30, 100), 0..30);
        assert_eq!(widen(95..100, 30, 100), 70..100);
        assert_eq!(widen(2..5, 30, 6), 0..6);
        assert_eq!(widen(10..50, 30, 100), 10..50);
        assert_eq!(with(3..6, 9), [3, 4, 5, 9]);
        assert_eq!(with(3..6, 1), [1, 3, 4, 5]);
        assert_eq!(with(3..6, 4), [3, 4, 5]);
    }
}
