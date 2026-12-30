//! The tab of View > CSV Table View: the cells, what is selected of them,
//! and the keys, menus and buttons that change them. Every change is one
//! undo step of the document.

use super::edits::{self, At, Edits, Source};
use super::filter::{self, Filter};
use super::formula::{self, Cells, Change, Formulas, Plain, Shown};
use super::pages::{self, Done, Page, Setup};
use super::{column_name, excel, extension, is_table, reorder, row_order, sniff_document};
use super::{Delim, Parsed, Rows};
use crate::app::App;
use crate::scroll_bar::{scroll_bar, BAR};
use crate::scroll_menu::{ResponseExt, UiExt};
use crate::theme::Theme;
use egui::{
    pos2, vec2, Align2, Event, EventFilter, FontId, Id, Key, Modifiers, Pos2, Rect, RichText,
    Sense, Stroke, StrokeKind, Ui, Vec2,
};
use nex_core::{Document, TextState};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

mod spoken;

/// The row numbers at the left.
const GUTTER: f32 = 48.0;
/// The empty column at the right, where a new one starts.
const NEW_COL: f32 = 64.0;
const MIN_WIDTH: f32 = 28.0;
/// A column narrower than this has no room for the button of its filter.
const FILTER_WIDTH: f32 = 48.0;
/// A cell shows no more of a long text than this.
const SHOWN_CHARS: usize = 300;

/// The parsed document and the order of its rows, kept until the
/// document, the sort or the filter change.
struct Cache {
    key: ReadKey,
    /// The text that was read.
    text: TextState,
    /// The extension of the file, and how much of its text told the
    /// delimiter.
    ext: Option<String>,
    head: usize,
    delim: char,
    parsed: Parsed,
    /// What the formulas show.
    formulas: Formulas,
    /// Those of them that are the last results of Excel.
    theirs: HashSet<At>,
    order_key: Option<OrderKey>,
    /// How many records are above the others: the header.
    header: usize,
    order: Order,
}

/// The records shown below the header, in order.
enum Order {
    /// As in the file: nothing is sorted or filtered.
    All(Range<usize>),
    Some(Vec<usize>),
}

impl Default for Order {
    fn default() -> Self {
        Order::All(0..0)
    }
}

impl Order {
    fn len(&self) -> usize {
        match self {
            Order::All(all) => all.len(),
            Order::Some(rows) => rows.len(),
        }
    }

    fn get(&self, i: usize) -> Option<usize> {
        match self {
            Order::All(all) => all.clone().nth(i),
            Order::Some(rows) => rows.get(i).copied(),
        }
    }

    fn position(&self, record: usize) -> Option<usize> {
        match self {
            Order::All(all) => all.contains(&record).then(|| record - all.start),
            Order::Some(rows) => rows.iter().position(|r| *r == record),
        }
    }

    fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        let (all, rows) = match self {
            Order::All(all) => (all.clone(), &[][..]),
            Order::Some(rows) => (0..0, rows.as_slice()),
        };
        all.chain(rows.iter().copied())
    }

    /// Changes it with the records. When nothing is sorted or filtered it
    /// stays as in the file.
    fn change(&mut self, f: impl FnOnce(&mut Vec<usize>)) {
        if let Order::Some(rows) = self {
            f(rows);
        }
    }

    /// Leaves only the records `all`, those that there are.
    fn keep(self, all: Range<usize>) -> Order {
        match self {
            Order::All(_) => Order::All(all),
            Order::Some(mut rows) => {
                rows.retain(|r| all.contains(r));
                Order::Some(rows)
            }
        }
    }
}

/// The tab, the revision of its document, the sheet of a workbook and the
/// delimiter chosen.
type ReadKey = (u64, u64, usize, char);

/// What the order of the rows depends on.
#[derive(PartialEq)]
struct OrderKey {
    sort: Option<(usize, bool)>,
    filter: String,
    filters: BTreeMap<usize, Filter>,
    header: bool,
}

impl Cache {
    /// Reads the text of `doc` as a table.
    fn read(
        key: ReadKey,
        doc: &Document,
        file: Option<&excel::ExcelFile>,
        delim: Option<char>,
        ext: Option<String>,
    ) -> Cache {
        let (delim, head) = match (file, delim) {
            (Some(_), _) => (excel::DELIM, 0),
            (None, Some(delim)) => (delim, 0),
            (None, None) => sniff_document(doc, ext.as_deref()),
        };
        let mut parsed = Parsed::new(doc, delim, false);
        if file.is_none() {
            parsed.set_comma(formula::decimal_comma(&parsed, delim));
        }
        let mut cache = Cache {
            key,
            text: doc.text_state(),
            ext,
            head,
            delim,
            parsed,
            formulas: Formulas::default(),
            theirs: HashSet::new(),
            order_key: None,
            header: 0,
            order: Order::default(),
        };
        cache.work_out(file, None);
        cache
    }

    /// Reads what changed in `doc` since then. Returns whether that can be
    /// told, and the table is still read the same way.
    fn read_again(
        &mut self,
        key: ReadKey,
        doc: &Document,
        file: Option<&excel::ExcelFile>,
        ext: &Option<String>,
    ) -> bool {
        let same = |a: ReadKey, b: ReadKey| (a.0, a.2, a.3) == (b.0, b.2, b.3);
        if !same(self.key, key) || self.ext != *ext {
            return false;
        }
        let Some(edits) = doc.edits_since(&self.text) else {
            return false;
        };
        let first = edits.first().map_or(usize::MAX, |(old, _)| old.start);
        if file.is_none() && key.3 == '\0' && first <= self.head {
            let (delim, head) = sniff_document(doc, ext.as_deref());
            if delim != self.delim {
                return false;
            }
            self.head = head;
        }
        let mut touched = self.parsed.update(doc, &edits);
        if file.is_none() && touched.first < formula::COMMA_ROWS {
            let comma = formula::decimal_comma(&self.parsed, self.delim);
            if comma != self.parsed.comma() {
                self.parsed.set_comma(comma);
                touched.cells = None;
            }
        }
        self.work_out(file, touched.cells);
        (self.key, self.text) = (key, doc.text_state());
        self.order_key = None;
        true
    }

    /// Works out the formulas: only what depends on `changed`, when just
    /// these cells did.
    fn work_out(&mut self, file: Option<&excel::ExcelFile>, changed: Option<Vec<At>>) {
        let comma = self.parsed.comma();
        match (file, changed) {
            (Some(f), _) => (self.formulas.results, self.theirs) = f.results(&self.parsed),
            (None, Some(changed)) => self.formulas.update(&self.parsed, comma, &changed),
            (None, None) => self.formulas = Formulas::new(&self.parsed, comma),
        }
    }

    fn records(&self) -> usize {
        self.parsed.len()
    }

    fn result(&self, r: usize, c: usize) -> Option<&Shown> {
        self.formulas.results.get(&(r, c))
    }

    /// The text of a cell in the file.
    fn raw(&self, r: usize, c: usize) -> &str {
        self.parsed.text(r, c)
    }

    /// What a cell shows.
    fn shown(&self, r: usize, c: usize) -> &str {
        match self.result(r, c) {
            Some(s) => &s.text,
            None => self.raw(r, c),
        }
    }

    fn number(&self, r: usize, c: usize) -> Option<f64> {
        match self.result(r, c) {
            Some(s) => s.number,
            None => self.parsed.number(r, c),
        }
    }

    /// What a cell shows, read as a number: how rows are sorted.
    fn shown_number(&self, r: usize, c: usize) -> Option<f64> {
        match self.result(r, c) {
            Some(s) => formula::number(&s.text, self.parsed.comma()),
            None => self.parsed.number(r, c),
        }
    }

    /// How many rows are shown: the header, then `order`.
    fn rows(&self) -> usize {
        self.header + self.order.len()
    }

    /// The record of a row that is shown.
    fn row(&self, row: usize) -> Option<usize> {
        match row.checked_sub(self.header) {
            Some(i) => self.order.get(i),
            None => Some(row),
        }
    }

    /// The records of the shown rows `rows`.
    fn rows_in(&self, rows: Range<usize>) -> impl Iterator<Item = usize> + '_ {
        rows.map_while(|r| self.row(r))
    }

    /// The row that shows a record.
    fn position(&self, record: usize) -> Option<usize> {
        if record < self.header {
            return Some(record);
        }
        self.order.position(record).map(|i| i + self.header)
    }

    /// The record of the shown row `row`. The rows after the last are those
    /// a new record would be.
    fn record(&self, row: usize) -> usize {
        let new = || self.records() + row - self.rows();
        self.row(row).unwrap_or_else(new)
    }

    /// Whether one of the cells (`rows` as shown) is a formula.
    fn has_formula(&self, rows: Range<usize>, cols: Range<usize>) -> bool {
        let results = &self.formulas.results;
        if let Order::All(_) = self.order {
            let shown = |r| self.position(r).is_some_and(|r| rows.contains(&r));
            return results.keys().any(|(r, c)| cols.contains(c) && shown(*r));
        }
        let cols = cols.start..cols.end.min(self.parsed.cols);
        !results.is_empty()
            && self.rows_in(rows).any(|r| {
                cols.clone()
                    .any(|c| self.parsed.plain(r, c) == Plain::Formula)
            })
    }

    /// Goes through the cells `rows` (as shown) of a column: whether each is
    /// filled, and its number.
    fn each(&self, rows: Range<usize>, c: usize, mut f: impl FnMut(bool, Option<f64>)) {
        let mut one = |r: usize| f(!self.shown(r, c).is_empty(), self.number(r, c));
        let below = rows.start.max(self.header)..rows.end.min(self.rows());
        match &self.order {
            // many at once
            Order::All(all) if !below.is_empty() => {
                self.rows_in(rows.start..self.header.min(rows.end))
                    .for_each(&mut one);
                let place = |r: usize| all.start + r - self.header;
                let rows = place(below.start)..place(below.end);
                let _ = self.parsed.column(c, rows, &mut |r, plain| {
                    match plain {
                        Plain::Num(v) => f(true, Some(v)),
                        Plain::Text => f(true, None),
                        // formulas, and perhaps spaces
                        _ => f(!self.shown(r, c).is_empty(), self.number(r, c)),
                    }
                    Ok(())
                });
            }
            _ => self.rows_in(rows).for_each(one),
        }
    }
}

/// The rows shown, for a chart or a pivot table.
pub(super) struct Data<'a> {
    cache: &'a Cache,
    header: bool,
}

impl Rows for Data<'_> {
    fn columns(&self) -> usize {
        self.cache.parsed.cols
    }

    fn name(&self, c: usize) -> String {
        let name = if self.header && self.cache.records() > 0 {
            self.cache.shown(0, c).trim()
        } else {
            ""
        };
        match name {
            "" => crate::said!("Column {}", column_name(c)),
            n => n.to_string(),
        }
    }

    fn len(&self) -> usize {
        self.cache.order.len()
    }

    fn text(&self, r: usize, c: usize) -> &str {
        match self.cache.order.get(r) {
            Some(r) => self.cache.shown(r, c),
            None => "",
        }
    }

    fn number(&self, r: usize, c: usize) -> Option<f64> {
        self.cache.number(self.cache.order.get(r)?, c)
    }
}

/// Where a cell is being typed in.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Cell,
    Bar,
}

/// The cell being edited.
struct Editing {
    /// Its record and field, and its text when the editing began.
    at: At,
    old: String,
    text: String,
    place: Place,
    /// Give the field the keyboard, the caret at the end.
    focus: bool,
    /// Begun by typing: the arrow keys go to the next cell.
    typed: bool,
    /// The reference a click on a cell put in the formula: where it is in
    /// the text, its length, and the cell.
    pointed: Option<(usize, usize, At)>,
}

/// The selected cells, by shown row and column.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
struct Sel {
    anchor: (usize, usize),
    caret: (usize, usize),
}

impl Sel {
    fn cell(at: (usize, usize)) -> Sel {
        Sel {
            anchor: at,
            caret: at,
        }
    }

    /// First row, first column, last row, last column.
    fn bounds(&self) -> (usize, usize, usize, usize) {
        let (a, b) = (self.anchor, self.caret);
        (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1))
    }

    fn has(&self, row: usize, col: usize) -> bool {
        let (r0, c0, r1, c1) = self.bounds();
        (r0..=r1).contains(&row) && (c0..=c1).contains(&col)
    }
}

/// What was copied here: pasted back, formulas stay formulas.
struct Copied {
    text: String,
    cells: Vec<Vec<String>>,
    records: Vec<usize>,
    col: usize,
    cut: bool,
}

pub struct TableView {
    /// Its tab, and the sheet when it is a workbook: the sort, the filters
    /// and the delimiter are kept for each.
    tab: Option<u64>,
    sheet: usize,
    pub(super) page: Page,
    pub(super) setup: Setup,
    pub(super) done: Done,
    /// When the setup of the pages was changed last, until it is written.
    pub(super) changed_at: Option<f64>,
    /// The next chart is one of the pivot table.
    pub(super) chart_pivot: bool,
    /// Another number whenever the rows shown may be others.
    pub(super) stamp: u64,
    delim: Delim,
    header: bool,
    /// The column sorted by, ascending or not.
    sort: Option<(usize, bool)>,
    filter: String,
    /// The filters of columns.
    filters: BTreeMap<usize, Filter>,
    menu: filter::Menu,
    cache: Option<Cache>,
    editing: Option<Editing>,
    sel: Sel,
    /// Enter goes back to the column where Tab began.
    tab_from: Option<usize>,
    copied: Option<Copied>,
    /// The order of the rows after a change made here: they stay where they
    /// are, also when they would sort or filter differently now.
    kept_order: Option<Order>,
    widths: Vec<f32>,
    /// How far it is scrolled, in points: exact in millions of rows.
    offset: (f32, f64),
    /// The size of what is seen of the rows below the header.
    view: Vec2,
    /// Scroll to the caret.
    reveal: bool,
    /// Scroll to the first rows: the header itself never scrolls away.
    top: bool,
    /// Take the document's caret to the cell.
    follow: bool,
    /// The selection of the text when the table was drawn last.
    text_at: Option<(usize, usize)>,
    /// It was drawn in this frame.
    drawn: bool,
    /// The press was dealt with; its release is no other click.
    pressed: bool,
    /// The press put a reference into the formula being typed.
    pointing: bool,
    /// Something that belongs to the cells was clicked: they get the
    /// keyboard, also after the release took it away.
    grab: bool,
    /// The text of the formula bar while nothing is edited.
    bar: String,
    /// The sums of the selection.
    stats: Option<(Sel, String)>,
    /// The keys taken before the menus' shortcuts.
    keys: Vec<Event>,
}

impl Default for TableView {
    fn default() -> Self {
        TableView {
            tab: None,
            sheet: 0,
            page: Page::Table,
            setup: Setup::default(),
            done: Done::default(),
            changed_at: None,
            chart_pivot: false,
            stamp: 0,
            delim: Delim::Auto,
            header: true,
            sort: None,
            filter: String::new(),
            filters: BTreeMap::new(),
            menu: filter::Menu::default(),
            cache: None,
            editing: None,
            sel: Sel::default(),
            tab_from: None,
            copied: None,
            kept_order: None,
            widths: Vec::new(),
            offset: (0.0, 0.0),
            view: Vec2::ZERO,
            reveal: false,
            top: false,
            follow: false,
            text_at: None,
            drawn: false,
            pressed: false,
            pointing: false,
            grab: false,
            bar: String::new(),
            stats: None,
            keys: Vec::new(),
        }
    }
}

/// How a sheet was shown when another one took its place.
struct Kept {
    delim: Delim,
    header: bool,
    sort: Option<(usize, bool)>,
    filter: String,
    filters: BTreeMap<usize, Filter>,
    widths: Vec<f32>,
    page: Page,
    setup: Setup,
}

impl TableView {
    /// The id of a part of it: two views can show a table each.
    pub(super) fn id(&self, part: impl std::hash::Hash + std::fmt::Debug) -> Id {
        Id::unique(("csv", self.tab, part))
    }

    fn grid_id(&self) -> Id {
        self.id("grid")
    }

    fn cell_editor_id(&self) -> Id {
        self.id("cell_editor")
    }

    fn bar_editor_id(&self) -> Id {
        self.id("formula_bar")
    }

    /// The delimiter that was chosen.
    pub fn delim(&self) -> Option<char> {
        self.delim.char()
    }

    pub fn has_header(&self) -> bool {
        self.header
    }

    /// Decimals are written `2,5`.
    pub(super) fn comma(&self) -> bool {
        self.cache.as_ref().is_some_and(|c| c.parsed.comma())
    }

    pub(super) fn data(&self) -> Data<'_> {
        Data {
            cache: self.cache.as_ref().expect("parsed"),
            header: self.header,
        }
    }

    fn filtered(&self) -> bool {
        !self.filter.is_empty() || self.filters.values().any(Filter::is_on)
    }
}

/// The tabs shown as tables, and what the table of each is like.
#[derive(Default)]
pub struct Tables {
    /// The tabs that show their table, by tab id.
    pub on: HashSet<u64>,
    /// The tables but the one in `App::table_view`.
    others: HashMap<u64, TableView>,
    /// The sheets of the workbooks that are not in front.
    sheets: HashMap<(u64, usize), Kept>,
}

/// The table of the document of tab `index`, if it was shown.
pub(super) fn of_document(app: &App, index: usize) -> Option<&TableView> {
    let tab = &app.tabs[index];
    let of = |id: u64| {
        let current = Some(&app.table_view).filter(|tv| tv.tab == Some(id));
        current.or_else(|| app.tables.others.get(&id))
    };
    of(tab.id).or_else(|| of(tab.split.twin?))
}

/// Makes `App::table_view` the table of tab `pane`, the way it was before.
fn turn_to(app: &mut App, pane: usize) {
    let index = crate::views::document_index(app, pane);
    let sheet = excel::of(&app.tabs[index].doc).map_or(0, |f| f.sheet());
    let id = app.tabs[pane].id;
    if app.table_view.tab != Some(id) {
        let new = app.tables.others.remove(&id).unwrap_or_default();
        let old = std::mem::replace(&mut app.table_view, new);
        if let Some(tab) = old.tab {
            app.tables.others.insert(tab, old);
        }
    }
    if app.table_view.tab == Some(id) && app.table_view.sheet == sheet {
        return;
    }
    // a table that was not shown before, or another sheet of a workbook
    let old = std::mem::take(&mut app.table_view);
    let page = old.page;
    if old.tab.is_some() {
        let kept = Kept {
            delim: old.delim,
            header: old.header,
            sort: old.sort,
            filter: old.filter,
            filters: old.filters,
            widths: old.widths,
            page: old.page,
            setup: old.setup,
        };
        app.tables.sheets.insert((id, old.sheet), kept);
    }
    let new = TableView {
        tab: Some(id),
        sheet,
        cache: old.cache,
        stamp: old.stamp,
        ..Default::default()
    };
    app.table_view = match app.tables.sheets.remove(&(id, sheet)) {
        Some(k) => TableView {
            delim: k.delim,
            header: k.header,
            sort: k.sort,
            filter: k.filter,
            filters: k.filters,
            widths: k.widths,
            page: k.page,
            setup: k.setup,
            ..new
        },
        // another sheet is on the same page as the last
        None => TableView {
            setup: pages::load(app, index),
            page,
            ..new
        },
    };
}

/// Keeps what is being typed in a cell of the table of tab `pane`.
pub(super) fn finish(app: &mut App, ctx: &egui::Context, pane: usize) {
    turn_to(app, pane);
    if app.table_view.editing.is_some() {
        let index = crate::views::document_index(app, pane);
        run(app, ctx, index, Act::Commit(0, 0));
    }
}

/// Every frame: forgets closed tabs, and keeps what was typed in a cell of a
/// tab that is not in front any more.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if app.tables.on.is_empty() && app.table_view.tab.is_none() {
        return;
    }
    let open: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    let tables = &mut app.tables;
    tables.on.retain(|id| open.contains(id));
    tables.others.retain(|id, _| open.contains(id));
    tables.sheets.retain(|(id, _), _| open.contains(id));
    if app.table_view.tab.is_some_and(|id| !open.contains(&id)) {
        app.table_view = TableView::default();
    }
    let mut left = Vec::new();
    for tv in std::iter::once(&mut app.table_view).chain(tables.others.values_mut()) {
        let Some(id) = tv.tab else { continue };
        if !std::mem::take(&mut tv.drawn) && tv.editing.is_some() {
            left.push(id);
        } else if !tables.on.contains(&id) {
            // shown as text again: it is read anew when it is a table next
            tv.cache = None;
        }
    }
    for id in left {
        if let Some(pane) = app.tabs.iter().position(|t| t.id == id) {
            finish(app, ctx, pane);
        }
    }
}

/// About how many bytes [`free`] would give back of tab `id`.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn weight(app: &App, id: u64) -> usize {
    let current = Some(&app.table_view).filter(|tv| tv.tab == Some(id));
    let cache = current
        .or_else(|| app.tables.others.get(&id))
        .and_then(|tv| tv.cache.as_ref());
    cache.map_or(0, |c| c.parsed.weight())
}

/// Lets go of the cells of tab `id`, which is not on screen (crate::sleep):
/// they are read from the document again.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn free(app: &mut App, id: u64) {
    let tv = match app.table_view.tab == Some(id) {
        true => Some(&mut app.table_view),
        false => app.tables.others.get_mut(&id),
    };
    if let Some(tv) = tv.filter(|tv| tv.editing.is_none()) {
        tv.cache = None;
        tv.done = Done::default();
    }
}

/// When the caret of the text was moved by something else, such as a search
/// or Undo, its cell is selected.
fn from_text(tv: &mut TableView, doc: &nex_core::Document) {
    let now = (doc.sel.anchor, doc.sel.caret);
    if tv.follow || tv.editing.is_some() || tv.text_at.replace(now) == Some(now) {
        return;
    }
    let cache = tv.cache.as_ref().expect("parsed");
    let at = doc.char_to_offset(now.0.min(now.1));
    let Some((r, c)) = cache.parsed.at(at) else {
        return;
    };
    // (a row that a filter hides has no cell to select)
    let Some(row) = cache.position(r) else {
        return;
    };
    let found = now.0 != now.1;
    if tv.sel.caret != (row, c) && (found || !tv.sel.has(row, c)) {
        tv.sel = Sel::cell((row, c));
        tv.tab_from = None;
        tv.reveal = true;
    }
}

/// Something to do to the table.
enum Act {
    Select(Sel),
    Edit {
        text: Option<String>,
        place: Place,
    },
    /// Keep what was typed, then go rows down and columns right.
    Commit(isize, isize),
    Cancel,
    Clear,
    Copy {
        cut: bool,
    },
    RequestPaste,
    Paste(String),
    FillDown,
    InsertRows {
        below: bool,
    },
    DeleteRows,
    InsertCols {
        right: bool,
    },
    DeleteCols,
    Sort(Option<(usize, bool)>),
    SortToFile,
    Total(&'static str),
    /// The formulas selected become what they show.
    Freeze,
    ClearFilters,
    Page(Page),
    Sheet(usize),
    Undo,
    Redo,
    /// Saves a CSV table as a workbook, and a sheet as CSV.
    Export,
}

// ----- the keyboard -----------------------------------------------------

/// Whether the grid uses a key itself.
fn grid_key(key: Key, m: Modifiers) -> bool {
    let ctrl = m.ctrl || m.command;
    if m.alt {
        return false;
    }
    match key {
        Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight | Key::Home | Key::End => {
            true
        }
        Key::PageUp | Key::PageDown | Key::Tab | Key::Enter => !ctrl,
        Key::F2 | Key::Delete | Key::Backspace | Key::Escape => !ctrl && !m.shift,
        Key::A | Key::D => ctrl && !m.shift,
        Key::Space => ctrl != m.shift,
        _ => false,
    }
}

/// Whether a cell being edited gives a key to the table.
fn editor_key(key: Key, m: Modifiers, typed: bool) -> bool {
    if m.ctrl || m.command || m.alt {
        return false;
    }
    match key {
        Key::Enter | Key::Tab => true,
        Key::Escape => !m.shift,
        Key::ArrowUp | Key::ArrowDown => !m.shift,
        Key::ArrowLeft | Key::ArrowRight => typed && !m.shift,
        _ => false,
    }
}

/// While the table has the keyboard, takes its keys before the menus'
/// shortcuts do (called before them each frame).
pub fn take_keys(app: &mut App, ctx: &egui::Context) {
    if !super::active(app) {
        return;
    }
    turn_to(app, app.active.min(app.tabs.len() - 1));
    let tv = &mut app.table_view;
    let Some(focus) = ctx.memory(|m| m.focused()) else {
        return;
    };
    let typed = match &tv.editing {
        Some(e) if focus == tv.cell_editor_id() || focus == tv.bar_editor_id() => {
            Some(e.typed && e.place == Place::Cell)
        }
        _ if focus == tv.grid_id() => None,
        _ => return,
    };
    ctx.input_mut(|i| {
        let mut spaced = false;
        i.events.retain(|e| {
            let take = match (e, typed) {
                (
                    Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    },
                    Some(typed),
                ) => editor_key(*key, *modifiers, typed),
                (_, Some(_)) => false,
                (
                    Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    },
                    None,
                ) => {
                    let take = grid_key(*key, *modifiers);
                    spaced |= take && *key == Key::Space;
                    take
                }
                // the space of Shift+Space is not typed
                (Event::Text(t), None) if spaced && t == " " => return false,
                (Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_), None) => true,
                _ => false,
            };
            if take {
                tv.keys.push(e.clone());
            }
            !take
        });
    });
}

/// Edit > Cut, Copy, Paste, Delete and Select All, from the menus or the
/// toolbar, while the active tab shows a table. Returns whether the command
/// was the table's. Before any other command, such as Save, what is being
/// typed in a cell goes into the document.
pub fn command(app: &mut App, ctx: &egui::Context, id: i32) -> bool {
    use crate::resources::cmd::*;
    if !super::active(app) {
        return false;
    }
    let pane = app.active.min(app.tabs.len() - 1);
    turn_to(app, pane);
    if app.table_view.editing.is_some() {
        finish(app, ctx, pane);
        ctx.memory_mut(|m| m.request_focus(app.table_view.grid_id()));
    }
    let act = match id {
        IDM_EDIT_CUT => Act::Copy { cut: true },
        IDM_EDIT_COPY => Act::Copy { cut: false },
        IDM_EDIT_PASTE => Act::RequestPaste,
        IDM_EDIT_DELETE => Act::Clear,
        IDM_EDIT_SELECTALL => Act::Select(Sel {
            anchor: (usize::MAX, usize::MAX),
            caret: (0, 0),
        }),
        _ => return false,
    };
    // (on the other pages nothing is selected, and the text is not seen)
    if app.table_view.page == Page::Table && app.table_view.cache.is_some() {
        let index = crate::views::document_index(app, pane);
        run(app, ctx, index, act);
    }
    true
}

/// Undo and Redo, which the editor takes itself while it has the keyboard.
fn undo_keys(tv: &TableView, ctx: &egui::Context) -> Option<Act> {
    if !ctx.memory(|m| m.has_focus(tv.grid_id())) {
        return None;
    }
    ctx.input_mut(|i| {
        if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
            || i.consume_key(Modifiers::COMMAND, Key::Y)
        {
            Some(Act::Redo)
        } else if i.consume_key(Modifiers::COMMAND, Key::Z) {
            Some(Act::Undo)
        } else {
            None
        }
    })
}

/// Where Ctrl and an arrow lead: the end of the filled cells, or the next
/// filled one.
fn jump(cache: &Cache, from: (usize, usize), dr: isize, dc: isize) -> (usize, usize) {
    let (rows, cols) = (cache.rows(), cache.parsed.cols);
    let step = |(r, c): (usize, usize)| {
        let r = r.checked_add_signed(dr).filter(|r| *r < rows)?;
        let c = c.checked_add_signed(dc).filter(|c| *c < cols)?;
        Some((r, c))
    };
    let filled = |(r, c): (usize, usize)| cache.row(r).is_some_and(|r| !cache.raw(r, c).is_empty());
    let Some(mut at) = step(from) else {
        return from;
    };
    let run = filled(from) && filled(at);
    while let Some(next) = step(at) {
        if run && !filled(next) || !run && filled(at) {
            break;
        }
        at = next;
    }
    at
}

/// What a key asks for.
fn key_act(tv: &mut TableView, event: &Event, page: usize) -> Option<Act> {
    let cache = tv.cache.as_ref()?;
    let (rows, cols) = (cache.rows(), cache.parsed.cols);
    if tv.editing.is_some() {
        let Event::Key { key, modifiers, .. } = event else {
            return None;
        };
        let back = if modifiers.shift { -1 } else { 1 };
        return Some(match key {
            Key::Enter => Act::Commit(back, 0),
            Key::Tab => Act::Commit(0, back),
            Key::ArrowUp => Act::Commit(-1, 0),
            Key::ArrowDown => Act::Commit(1, 0),
            Key::ArrowLeft => Act::Commit(0, -1),
            Key::ArrowRight => Act::Commit(0, 1),
            _ => Act::Cancel,
        });
    }
    let (key, m) = match event {
        Event::Text(t) => {
            return Some(Act::Edit {
                text: Some(t.clone()),
                place: Place::Cell,
            })
        }
        Event::Copy => return Some(Act::Copy { cut: false }),
        Event::Cut => return Some(Act::Copy { cut: true }),
        Event::Paste(t) => return Some(Act::Paste(t.clone())),
        Event::Key { key, modifiers, .. } => (*key, *modifiers),
        _ => return None,
    };
    let ctrl = m.ctrl || m.command;
    let (r, c) = tv.sel.caret;
    let last = (rows.saturating_sub(1), cols.saturating_sub(1));
    let arrow = |dr: isize, dc: isize| {
        if ctrl {
            return jump(cache, (r, c), dr, dc);
        }
        (
            r.saturating_add_signed(dr).min(rows),
            c.saturating_add_signed(dc).min(cols),
        )
    };
    let to = match key {
        Key::Tab => {
            let from = tv.tab_from.unwrap_or(c);
            tv.tab_from = Some(from);
            let c = c
                .saturating_add_signed(if m.shift { -1 } else { 1 })
                .min(cols);
            tv.sel = Sel::cell((r, c));
            (tv.reveal, tv.follow) = (true, true);
            return None;
        }
        Key::Enter => {
            let r = r.saturating_add_signed(if m.shift { -1 } else { 1 });
            let c = tv.tab_from.unwrap_or(c);
            return Some(Act::Select(Sel::cell((r.min(rows), c))));
        }
        Key::F2 => {
            return Some(Act::Edit {
                text: None,
                place: Place::Cell,
            })
        }
        Key::Delete | Key::Backspace => return Some(Act::Clear),
        Key::Escape => return Some(Act::Select(Sel::cell((r, c)))),
        Key::A => {
            return Some(Act::Select(Sel {
                anchor: last,
                caret: (0, 0),
            }))
        }
        Key::D => return Some(Act::FillDown),
        Key::Space => {
            let (r0, c0, r1, c1) = tv.sel.bounds();
            return Some(Act::Select(if ctrl {
                Sel {
                    anchor: (last.0, c1),
                    caret: (0, c0),
                }
            } else {
                Sel {
                    anchor: (r1, last.1),
                    caret: (r0, 0),
                }
            }));
        }
        Key::ArrowUp => arrow(-1, 0),
        Key::ArrowDown => arrow(1, 0),
        Key::ArrowLeft => arrow(0, -1),
        Key::ArrowRight => arrow(0, 1),
        Key::Home => (if ctrl { 0 } else { r }, 0),
        Key::End => (if ctrl { last.0 } else { r }, last.1),
        Key::PageUp => (r.saturating_sub(page), c),
        Key::PageDown => ((r + page).min(last.0.max(r)), c),
        _ => return None,
    };
    tv.top = to.0 == 0;
    Some(Act::Select(Sel {
        anchor: if m.shift { tv.sel.anchor } else { to },
        caret: to,
    }))
}

// ----- the document -----------------------------------------------------

/// Whether a record passes the filters of the columns, but for one of them.
fn passes(
    cache: &Cache,
    filters: &BTreeMap<usize, Filter>,
    except: Option<usize>,
    r: usize,
) -> bool {
    filters
        .iter()
        .filter(|(c, f)| Some(**c) != except && f.is_on())
        .all(|(c, f)| {
            f.passes(
                cache.shown(r, *c),
                cache.number(r, *c),
                cache.parsed.comma(),
            )
        })
}

/// Reads the document again if it changed, and puts its rows in order.
fn refresh(app: &mut App, index: usize) {
    let tab_id = app.tabs[index].id;
    let ext = extension(app, index);
    let doc = &app.tabs[index].doc;
    let tv = &mut app.table_view;
    let file = excel::of(doc);
    let sheet = file.map_or(0, |f| f.sheet() + 1);
    let chosen = tv.delim.char().unwrap_or('\0');
    let key = (tab_id, doc.revision(), sheet, chosen);
    if tv.cache.as_ref().is_none_or(|c| c.key != key) {
        let cache = tv.cache.take().and_then(|mut c| {
            let again = c.read_again(key, doc, file, &ext);
            again.then_some(c)
        });
        let new = || Cache::read(key, doc, file, tv.delim.char(), ext.clone());
        let cache = cache.unwrap_or_else(new);
        // someone else changed the cell that is being edited, or moved it
        let old = |e: &Editing| cache.raw(e.at.0, e.at.1) == e.old;
        if tv.editing.as_ref().is_some_and(|e| !old(e)) {
            tv.editing = None;
        }
        tv.stats = None;
        tv.stamp += 1;
        tv.cache = Some(cache);
    }
    let filtered = tv.filtered();
    let cache = tv.cache.as_mut().expect("parsed");
    let same = tv.kept_order.is_none()
        && cache.order_key.as_ref().is_some_and(|k| {
            k.sort == tv.sort
                && k.header == tv.header
                && k.filter == tv.filter
                && k.filters == tv.filters
        });
    if !same {
        let records = cache.records();
        let header = usize::from(tv.header && records > 0);
        let all = tv.sort.is_none() && !filtered;
        cache.order = match tv.kept_order.take() {
            Some(kept) => kept.keep(header..records),
            None if all => Order::All(header..records),
            None => Order::Some(row_order(
                records,
                cache.parsed.cols,
                |r, c| cache.shown(r, c),
                |r, c| cache.shown_number(r, c),
                tv.header,
                tv.sort,
                &tv.filter,
                |r| passes(cache, &tv.filters, None, r),
            )),
        };
        cache.header = header;
        cache.order_key = Some(OrderKey {
            sort: tv.sort,
            filter: tv.filter.clone(),
            filters: tv.filters.clone(),
            header: tv.header,
        });
        tv.stamp += 1;
        tv.stats = None;
    }
    tv.kept_order = None;
    let (rows, cols) = (cache.rows(), cache.parsed.cols);
    for at in [&mut tv.sel.anchor, &mut tv.sel.caret] {
        *at = (at.0.min(rows), at.1.min(cols));
    }
}

/// Makes `edits` in the document. The rows stay where they are, but for what
/// `moved` does to the records of a table that is sorted or filtered.
fn change(app: &mut App, index: usize, edits: &Edits, moved: impl FnOnce(&mut Vec<usize>)) -> bool {
    let tab = &mut app.tabs[index];
    if tab.view.read_only || edits.is_empty() {
        return false;
    }
    let cache = app.table_view.cache.as_mut().expect("parsed");
    let mut order = std::mem::take(&mut cache.order);
    order.change(moved);
    tab.doc.replace_many(edits);
    app.table_view.kept_order = Some(order);
    refresh(app, index);
    (app.table_view.reveal, app.table_view.follow) = (true, true);
    true
}

/// Puts `cells` in the table.
fn set_cells(app: &mut App, index: usize, cells: &BTreeMap<At, String>) -> bool {
    let eol = app.tabs[index].doc.eol.as_str();
    let cache = app.table_view.cache.as_ref().expect("parsed");
    let edits = source(cache, eol).set(cells);
    // records that are new come after the others
    let last = cells.keys().next_back().map_or(0, |at| at.0 + 1);
    let new = cache.records()..last;
    change(app, index, &edits, |order| order.extend(new))
}

fn source<'a>(cache: &'a Cache, eol: &'a str) -> Source<'a> {
    Source {
        parsed: &cache.parsed,
        delim: cache.delim,
        eol,
    }
}

/// The cells of the clipboard `text`, put at the selection: repeated when
/// the selection is some times as large.
fn pasted(tv: &TableView, text: &str) -> (BTreeMap<At, String>, Sel) {
    let cache = tv.cache.as_ref().expect("parsed");
    let plain = |t: &str| t.replace("\r\n", "\n");
    let own = tv.copied.as_ref().filter(|c| plain(&c.text) == plain(text));
    let read;
    let block: &Vec<Vec<String>> = match own {
        Some(c) => &c.cells,
        None => {
            read = edits::read_block(text, cache.delim);
            &read
        }
    };
    let (r0, c0, r1, c1) = tv.sel.bounds();
    let height = block.len();
    let width = block.iter().map(Vec::len).max().unwrap_or(0);
    let mut out = BTreeMap::new();
    if height == 0 || width == 0 {
        return (out, tv.sel);
    }
    let times = |have: usize, one: usize| {
        if have.is_multiple_of(one) {
            have
        } else {
            one
        }
    };
    let rows = times(r1 - r0 + 1, height);
    let cols = times(c1 - c0 + 1, width);
    for i in 0..rows {
        let record = cache.record(r0 + i);
        let line = &block[i % height];
        for j in 0..cols {
            let mut v = line.get(j % width).cloned().unwrap_or_default();
            if let Some(own) = own.filter(|o| !o.cut) {
                let down = record as isize - own.records[i % height] as isize;
                let right = (c0 + j) as isize - (own.col + j % width) as isize;
                if let Some(moved) = formula::copied(&v, cache.parsed.comma(), down, right) {
                    v = moved;
                }
            }
            out.insert((record, c0 + j), v);
        }
    }
    let sel = Sel {
        anchor: (r0 + rows - 1, c0 + cols - 1),
        caret: (r0, c0),
    };
    (out, sel)
}

/// The formulas that add up (or average, count...) the selection, and
/// where they go: the cells below, or a new row.
fn totals(tv: &TableView, function: &str) -> Result<(BTreeMap<At, String>, Sel), &'static str> {
    let cache = tv.cache.as_ref().expect("parsed");
    let first = usize::from(tv.header && cache.records() > 0);
    let formula_of = |c: usize, a: usize, b: usize| {
        let (a, b) = (formula::cell_name(a, c), formula::cell_name(b, c));
        format!("={function}({a}:{b})")
    };
    let (mut r0, c0, mut r1, c1) = tv.sel.bounds();
    let one = (r0, c0) == (r1, c1);
    if one && cache.raw(cache.record(r0), c0).is_empty() {
        // an empty cell: the numbers right above it
        let record = cache.record(r0);
        let mut top = record;
        while top > first && cache.number(top - 1, c0).is_some() {
            top -= 1;
        }
        if top == record {
            return Err("There are no numbers above this cell");
        }
        let cells = BTreeMap::from([((record, c0), formula_of(c0, top, record - 1))]);
        return Ok((cells, Sel::cell((r0, c0))));
    }
    if one {
        // the whole column of a cell
        (r0, r1) = (first, cache.rows() - 1);
    }
    r0 = r0.max(if r1 > r0 { first } else { r0 });
    r1 = r1.min(cache.rows().saturating_sub(1));
    if r0 > r1 {
        return Err("There are no numbers in the selection");
    }
    let records = || cache.rows_in(r0..r1 + 1);
    let (a, b) = (records().min().unwrap_or(0), records().max().unwrap_or(0));
    if b - a != r1 - r0 {
        return Err("The selected rows are not next to each other in the file: clear the filter and the sort first");
    }
    let cols: Vec<usize> = (c0..=c1)
        .filter(|c| (a..=b).any(|r| cache.number(r, *c).is_some()))
        .collect();
    if cols.is_empty() {
        return Err("There are no numbers in the selection");
    }
    let mut to = b + 1;
    while to < cache.records() && cols.iter().any(|c| !cache.raw(to, *c).is_empty()) {
        to += 1;
    }
    let row = cache.position(to).unwrap_or(cache.rows());
    let cells = cols
        .iter()
        .map(|c| ((to, *c), formula_of(*c, a, b)))
        .collect();
    let sel = Sel {
        anchor: (row, cols[cols.len() - 1]),
        caret: (row, cols[0]),
    };
    Ok((cells, sel))
}

/// Does `act`.
fn run(app: &mut App, ctx: &egui::Context, index: usize, act: Act) {
    refresh(app, index);
    let read_only = app.tabs[index].view.read_only;
    let eol = app.tabs[index].doc.eol.as_str();
    let tv = &mut app.table_view;
    let cache = tv.cache.as_ref().expect("parsed");
    let (rows, cols) = (cache.rows(), cache.parsed.cols);
    let (r0, c0, r1, c1) = tv.sel.bounds();
    // the selected cells that exist
    let real_rows = r0..(r1 + 1).min(rows).max(r0);
    let real_cols = c0..(c1 + 1).min(cols).max(c0);
    match act {
        Act::Select(sel) => {
            let real = |(r, c): (usize, usize)| match r {
                usize::MAX => (rows.saturating_sub(1), cols.saturating_sub(1)),
                _ => (r, c),
            };
            tv.sel = Sel {
                anchor: real(sel.anchor),
                caret: sel.caret,
            };
            tv.tab_from = None;
            (tv.reveal, tv.follow) = (true, true);
        }
        Act::Edit { text, place } => {
            if read_only {
                return;
            }
            let at = (cache.record(tv.sel.caret.0), tv.sel.caret.1);
            let old = cache.raw(at.0, at.1).to_string();
            tv.editing = Some(Editing {
                at,
                typed: text.is_some(),
                text: text.unwrap_or_else(|| old.clone()),
                old,
                place,
                // the formula bar has it already
                focus: place == Place::Cell,
                pointed: None,
            });
            tv.reveal = true;
        }
        Act::Cancel => {
            tv.editing = None;
            ctx.memory_mut(|m| m.request_focus(app.table_view.grid_id()));
        }
        Act::Commit(down, right) => {
            let Some(e) = tv.editing.take() else { return };
            if (down, right) != (0, 0) {
                ctx.memory_mut(|m| m.request_focus(tv.grid_id()));
                let (r, c) = tv.sel.caret;
                // what is new makes room for a next one
                let c_to = c.saturating_add_signed(right).min(cols + 1);
                let to = if right != 0 {
                    tv.tab_from = tv.tab_from.or(Some(c));
                    (r, c_to)
                } else {
                    let c = tv.tab_from.take().unwrap_or(c);
                    (r.saturating_add_signed(down).min(rows + 1), c)
                };
                tv.sel = Sel::cell(to);
                (tv.reveal, tv.follow) = (true, true);
            }
            if e.text != e.old {
                set_cells(app, index, &BTreeMap::from([(e.at, e.text)]));
            }
            refresh(app, index);
        }
        Act::Clear => {
            let cells = cache
                .rows_in(real_rows)
                .flat_map(|r| real_cols.clone().map(move |c| ((r, c), String::new())))
                .collect();
            set_cells(app, index, &cells);
        }
        Act::Copy { cut } => {
            if real_rows.is_empty() || real_cols.is_empty() || (cut && read_only) {
                return;
            }
            let block = |get: &dyn Fn(usize, usize) -> String| -> Vec<Vec<String>> {
                cache
                    .rows_in(real_rows.clone())
                    .map(|r| real_cols.clone().map(|c| get(r, c)).collect())
                    .collect()
            };
            let text = edits::write_block(&block(&|r, c| cache.shown(r, c).to_string()));
            ctx.copy_text(text.clone());
            tv.copied = Some(Copied {
                text,
                cells: block(&|r, c| cache.raw(r, c).to_string()),
                records: cache.rows_in(real_rows.clone()).collect(),
                col: c0,
                cut,
            });
            if cut {
                run(app, ctx, index, Act::Clear);
            }
        }
        Act::RequestPaste => {
            ctx.memory_mut(|m| m.request_focus(app.table_view.grid_id()));
            crate::editor::request_paste(ctx);
        }
        Act::Paste(text) => {
            let (cells, sel) = pasted(tv, &text);
            if !read_only && !cells.is_empty() {
                set_cells(app, index, &cells);
                app.table_view.sel = sel;
                refresh(app, index);
            }
        }
        Act::FillDown => {
            // the header's name is not a value to repeat
            let header = usize::from(tv.header);
            let top = match r1 > r0 {
                true => r0.max(if r1 > header { header } else { r0 }),
                false if r0 > 0 => r0 - 1,
                false => return,
            };
            if top >= rows {
                return;
            }
            let from = cache.record(top);
            let mut cells = BTreeMap::new();
            for r in top + 1..=r1 {
                let record = cache.record(r);
                for c in real_cols.clone() {
                    let v = cache.raw(from, c);
                    let down = record as isize - from as isize;
                    let v =
                        formula::copied(v, cache.parsed.comma(), down, 0).unwrap_or(v.to_string());
                    cells.insert((record, c), v);
                }
            }
            set_cells(app, index, &cells);
        }
        Act::InsertRows { below } => {
            let count = r1 - r0 + 1;
            // beside the row that is shown there, wherever it is in the file
            let (at, shown) = if below {
                (cache.record(r1.min(rows)) + 1, r1 + 1)
            } else {
                // the header stays the first row
                let r0 = r0.max(usize::from(tv.header && cache.records() > 0));
                (cache.record(r0), r0)
            };
            let at = at.min(cache.records());
            let edits = source(cache, eol).insert_rows(at, count);
            let header = usize::from(tv.header && cache.records() > 0);
            let moved = Change::Insert { at, count };
            let moved = |order: &mut Vec<usize>| {
                order
                    .iter_mut()
                    .for_each(|r| *r = moved.moved(*r).unwrap_or(*r));
                let place = shown.saturating_sub(header).min(order.len());
                order.splice(place..place, at..at + count);
            };
            if change(app, index, &edits, moved) {
                let tv = &mut app.table_view;
                let shown = shown.min(rows);
                tv.sel = Sel {
                    anchor: (shown + count - 1, c1),
                    caret: (shown, c0),
                };
                refresh(app, index);
            }
        }
        Act::DeleteRows => {
            let mut gone: Vec<usize> = cache.rows_in(real_rows).collect();
            gone.sort_unstable();
            if gone.is_empty() {
                return;
            }
            let edits = source(cache, eol).delete_rows(&gone);
            let moved = Change::Delete(gone);
            let moved = |order: &mut Vec<usize>| {
                *order = order.iter().filter_map(|r| moved.moved(*r)).collect();
            };
            if change(app, index, &edits, moved) {
                app.table_view.sel = Sel {
                    anchor: (r0, c0),
                    caret: (r0, c1),
                };
                refresh(app, index);
            }
        }
        Act::InsertCols { right } => {
            let count = c1 - c0 + 1;
            let at = if right { c1 + 1 } else { c0 }.min(cols);
            let edits = source(cache, eol).insert_cols(at, count);
            columns_moved(app, index, &edits, &Change::Insert { at, count });
            app.table_view.sel.anchor.1 = at + count - 1;
            app.table_view.sel.caret.1 = at;
            refresh(app, index);
        }
        Act::DeleteCols => {
            let gone: Vec<usize> = real_cols.collect();
            if gone.is_empty() {
                return;
            }
            let edits = if gone.len() == cols {
                vec![(0..cache.parsed.size(), String::new())]
            } else {
                source(cache, eol).delete_cols(&gone)
            };
            columns_moved(app, index, &edits, &Change::Delete(gone));
            app.table_view.sel.anchor.1 = c0;
            app.table_view.sel.caret.1 = c0;
            refresh(app, index);
        }
        Act::Sort(sort) => {
            tv.sort = sort;
            refresh(app, index);
        }
        Act::SortToFile => {
            if read_only {
                return;
            }
            let order = cache.order.iter();
            let new = reorder(&cache.parsed, tv.header, order, eol, cache.delim);
            let doc = &mut app.tabs[index].doc;
            if !cache.parsed.is_of(&new) {
                let len = doc.len_chars();
                doc.replace_range(0, len, &new);
                doc.set_caret(0, false);
            }
            tv.sort = None;
            refresh(app, index);
        }
        Act::Total(function) => match totals(tv, function) {
            Ok((cells, sel)) => {
                if set_cells(app, index, &cells) {
                    app.table_view.sel = sel;
                    refresh(app, index);
                }
            }
            Err(why) => app.notify(ctx, why),
        },
        Act::Freeze => {
            let (rows, cols) = (real_rows, real_cols);
            let chosen: HashSet<usize> = cache.rows_in(rows).collect();
            let cells = cache
                .formulas
                .results
                .iter()
                .filter(|((r, c), s)| s.error.is_none() && cols.contains(c) && chosen.contains(r))
                .map(|(at, s)| (*at, s.text.clone()))
                .collect();
            set_cells(app, index, &cells);
        }
        Act::ClearFilters => {
            tv.filter.clear();
            tv.filters.clear();
            refresh(app, index);
        }
        Act::Page(page) => {
            tv.page = page;
        }
        Act::Sheet(sheet) => excel::show_sheet(app, index, sheet),
        Act::Export => excel::export_table(app, ctx, index),
        Act::Undo | Act::Redo => {
            use crate::resources::cmd::{IDM_EDIT_REDO, IDM_EDIT_UNDO};
            let undo = matches!(act, Act::Undo);
            app.run_command(ctx, if undo { IDM_EDIT_UNDO } else { IDM_EDIT_REDO });
            refresh(app, index);
        }
    }
}

/// Changes the columns, with their widths, their filters and what the other
/// pages show of them.
fn columns_moved(app: &mut App, index: usize, edits: &Edits, moved: &Change) {
    if app.tabs[index].view.read_only {
        return;
    }
    let tv = &mut app.table_view;
    tv.sort = tv
        .sort
        .and_then(|(c, asc)| moved.moved(c).map(|c| (c, asc)));
    tv.filters = std::mem::take(&mut tv.filters)
        .into_iter()
        .filter_map(|(c, f)| Some((moved.moved(c)?, f)))
        .collect();
    if let Some(p) = &mut tv.setup.pivot {
        p.moved(&|c| moved.moved(c));
    }
    if let Some(c) = tv.setup.chart.as_mut().filter(|c| !c.pivot) {
        c.moved(&|c| moved.moved(c));
    }
    match moved {
        Change::Insert { at, count } => {
            let at = (*at).min(tv.widths.len());
            tv.widths.splice(at..at, vec![100.0; *count]);
        }
        Change::Delete(gone) => {
            let mut c = 0;
            tv.widths.retain(|_| {
                c += 1;
                gone.binary_search(&(c - 1)).is_err()
            });
        }
    }
    change(app, index, edits, |_| {});
}

// ----- the tab ----------------------------------------------------------

/// Draws the table of tab `pane` in place of its text.
pub fn show(app: &mut App, ui: &mut Ui, pane: usize) {
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    ui.painter().rect_filled(full, 0.0, app.theme.bg);
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("csv_tab", app.tabs[pane].id))
            .max_rect(full)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    inner.set_clip_rect(full.intersect(ui.clip_rect()));
    table(app, &mut inner, pane);
    // what was done here moved the caret of the text
    let index = crate::views::document_index(app, pane);
    let sel = app.tabs[index].doc.sel;
    app.table_view.text_at = Some((sel.anchor, sel.caret));
}

fn table(app: &mut App, ui: &mut Ui, pane: usize) {
    turn_to(app, pane);
    app.table_view.drawn = true;
    let index = crate::views::document_index(app, pane);
    let sheets: Vec<(usize, String)> = excel::of(&app.tabs[index].doc)
        .map(|f| f.sheets().into_iter().map(|(i, n)| (i, n.into())).collect())
        .unwrap_or_default();
    let workbook = excel::of(&app.tabs[index].doc).map(|f| f.sheet());
    let ctx = ui.ctx().clone();
    if pane == app.active && std::mem::take(&mut app.tabs[pane].view.focus) {
        ctx.memory_mut(|m| m.request_focus(app.table_view.grid_id()));
    }
    let read_only = app.tabs[index].view.read_only;
    let mut acts: Vec<Act> = Vec::new();
    let mut as_text = false;
    let table_file = is_table(app, index);
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for page in Page::ALL {
                    let on = app.table_view.page == page;
                    if ui.selectable_label(on, page.label()).clicked() && !on {
                        acts.push(Act::Commit(0, 0));
                        acts.push(Act::Page(page));
                    }
                }
                if let Some(now) = workbook {
                    ui.separator();
                    ui.label("Sheet:");
                    let name = sheets.iter().find(|s| s.0 == now);
                    egui::ComboBox::from_id_salt("csv_sheet")
                        .selected_text(name.map_or("", |s| s.1.as_str()))
                        .show_ui(ui, |ui| {
                            for (i, name) in &sheets {
                                if ui.selectable_label(*i == now, name).clicked() && *i != now {
                                    acts.push(Act::Commit(0, 0));
                                    acts.push(Act::Sheet(*i));
                                }
                            }
                        });
                }
                ui.separator();
                if ui
                    .button("Open as Text")
                    .on_hover_text(
                        "View > CSV Table View: back to the editor, at the selected cell",
                    )
                    .clicked()
                {
                    as_text = true;
                }
            });
            ui.horizontal_wrapped(|ui| {
                tool_bar(
                    &mut app.table_view,
                    ui,
                    read_only,
                    workbook.is_some(),
                    &mut acts,
                )
            });
        });
    if as_text {
        if pane != app.active {
            app.activate(pane);
        }
        app.pending_commands.push(super::CMD_TABLE_VIEW);
    }
    if !table_file && app.table_view.delim == Delim::Auto {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.label("This is no CSV or TSV file. Pick its delimiter above to see it as a table.");
        });
        return;
    }
    refresh(app, index);
    if index == pane {
        from_text(&mut app.table_view, &app.tabs[index].doc);
    }
    acts.extend(undo_keys(&app.table_view, &ctx));
    for act in acts.drain(..) {
        // a button was clicked: the typing goes on in the cells
        app.table_view.grab = true;
        run(app, &ctx, index, act);
    }
    if workbook != excel::of(&app.tabs[index].doc).map(|f| f.sheet()) {
        // another sheet is shown from the next frame on
        ctx.request_repaint();
        return;
    }
    if app.table_view.page != Page::Table {
        app.table_view.keys.clear();
        app.table_view.grab = false;
        summary(&app.table_view, ui, workbook.is_some());
        pages::ui(app, ui, index);
        return;
    }
    let row_h = (ui.text_style_height(&egui::TextStyle::Body) + 6.0).round();
    let page = ((app.table_view.view.y / row_h) as usize).max(2) - 1;
    for event in std::mem::take(&mut app.table_view.keys) {
        if let Some(act) = key_act(&mut app.table_view, &event, page) {
            run(app, &ctx, index, act);
        }
    }

    let theme = app.theme;
    summary(&app.table_view, ui, workbook.is_some());
    let full = ui.available_rect_before_wrap();
    let bar_h = row_h + 8.0;
    let bar = Rect::from_min_size(full.min, vec2(full.width(), bar_h));
    let stats = Rect::from_min_max(pos2(full.left(), full.bottom() - row_h - 2.0), full.max);
    let area = Rect::from_min_max(bar.left_bottom(), stats.right_top());
    ui.allocate_rect(full, Sense::hover());
    let mut lost = formula_bar(&mut app.table_view, ui, bar, read_only, &theme, &mut acts);
    if area.height() > row_h * 3.0 + BAR && area.width() > GUTTER + BAR + 40.0 {
        lost |= cells(
            &mut app.table_view,
            ui,
            area,
            row_h,
            read_only,
            &theme,
            &mut acts,
        );
        if crate::a11y::enabled(&ctx) {
            let name = app.tabs[index].name();
            ctx.accesskit_node_builder(app.table_view.grid_id(), |node| {
                node.set_label(format!("{name}, table"));
            });
        }
    }
    stats_line(&mut app.table_view, ui, stats, &theme);
    // a click put a reference into the formula: the typing goes on
    let pointing = app.table_view.pointing;
    if !ctx.input(|i| i.pointer.primary_down()) {
        app.table_view.pointing = false;
    }
    if lost && !pointing {
        // before the click that took the keyboard selects something else
        acts.insert(0, Act::Commit(0, 0));
    }
    let any = !acts.is_empty();
    for act in acts {
        if !matches!(act, Act::Edit { .. } | Act::Commit(..)) {
            app.table_view.grab = true;
        }
        run(app, &ctx, index, act);
    }
    if any {
        ctx.request_repaint();
    }
    let tv = &mut app.table_view;
    if tv.grab {
        if tv.editing.is_none() {
            ctx.memory_mut(|m| m.request_focus(tv.grid_id()));
        }
        tv.grab = ctx.input(|i| i.pointer.primary_down());
    }
    // the caret of the document goes along
    if std::mem::take(&mut tv.follow) {
        let cache = tv.cache.as_ref().expect("parsed");
        let r = cache.record(tv.sel.caret.0);
        let pos = match cache.parsed.record(r) {
            Some(r) => match r.field(tv.sel.caret.1) {
                Some(field) => field.start,
                None => r.range().end,
            },
            None => cache.parsed.size(),
        };
        let tab = &mut app.tabs[index];
        let pos = tab.doc.offset_to_char(pos);
        tab.doc.set_caret(pos, false);
        tab.view.reveal_caret = true;
    }
}

/// The delimiter, the header row, the filter, and what changes the table.
fn tool_bar(tv: &mut TableView, ui: &mut Ui, read_only: bool, workbook: bool, acts: &mut Vec<Act>) {
    if !workbook {
        ui.label("Delimiter:");
        egui::ComboBox::from_id_salt("csv_delim")
            .selected_text(tv.delim.label())
            .show_ui(ui, |ui| {
                for d in Delim::ALL {
                    ui.selectable_value(&mut tv.delim, d, d.label());
                }
            });
    }
    ui.checkbox(&mut tv.header, "First row is header");
    ui.label("Filter:");
    ui.add(egui::TextEdit::singleline(&mut tv.filter).desired_width(120.0));
    let filtered = egui::Button::new("Clear Filters");
    if ui.add_enabled(tv.filtered(), filtered).clicked() {
        acts.push(Act::ClearFilters);
    }
    if tv.page != Page::Table {
        return;
    }
    let sorted = tv.sort.is_some();
    if ui
        .add_enabled(
            sorted && !read_only,
            egui::Button::new("Apply Sort to File"),
        )
        .on_hover_text("Reorder the rows of the document as they are shown")
        .clicked()
    {
        acts.push(Act::SortToFile);
    }
    if ui
        .add_enabled(sorted, egui::Button::new("Unsort"))
        .clicked()
    {
        acts.push(Act::Sort(None));
    }
    let (text, hint) = if workbook {
        ("Save as CSV…", "Save what this sheet shows as a CSV file")
    } else {
        (
            "Save as Excel…",
            "Save a copy of the table as an Excel workbook",
        )
    };
    let export = egui::Button::new(text);
    if ui
        .add_enabled(tv.cache.is_some(), export)
        .on_hover_text(hint)
        .clicked()
    {
        acts.push(Act::Commit(0, 0));
        acts.push(Act::Export);
    }
    let (r0, c0, r1, c1) = tv.sel.bounds();
    // (in a `Ui` of their own these would not go on in the next line of a
    // narrow view)
    if read_only || tv.cache.is_none() {
        ui.disable();
    }
    ui.scroll_menu_button("Insert", |ui| {
        insert_items(ui, r1 - r0 + 1, c1 - c0 + 1, acts);
    });
    ui.scroll_menu_button("Delete", |ui| {
        delete_items(ui, r1 - r0 + 1, c1 - c0 + 1, acts);
    });
    ui.scroll_menu_button("Σ Sum", |ui| {
        for (name, function) in [
            ("Sum", "SUM"),
            ("Average", "AVERAGE"),
            ("Count", "COUNT"),
            ("Smallest", "MIN"),
            ("Largest", "MAX"),
        ] {
            if ui.button(name).clicked() {
                acts.push(Act::Total(function));
                ui.close();
            }
        }
    })
    .response
    .on_hover_text("Add a formula below the selected cells, or below the column");
}

fn counted(what: &str, one: &str, many: &str, n: usize, place: &str) -> String {
    let text = if n == 1 {
        format!("{what} {one} {place}")
    } else {
        format!("{what} {n} {many} {place}")
    };
    text.trim_end().to_string()
}

fn insert_items(ui: &mut Ui, rows: usize, cols: usize, acts: &mut Vec<Act>) {
    let (row, col) = (("Row", "Rows", rows), ("Column", "Columns", cols));
    for ((one, many, n), place, act) in [
        (row, "Above", Act::InsertRows { below: false }),
        (row, "Below", Act::InsertRows { below: true }),
        (col, "Left", Act::InsertCols { right: false }),
        (col, "Right", Act::InsertCols { right: true }),
    ] {
        if ui.button(counted("Insert", one, many, n, place)).clicked() {
            acts.push(act);
            ui.close();
        }
    }
}

fn delete_items(ui: &mut Ui, rows: usize, cols: usize, acts: &mut Vec<Act>) {
    for (one, many, n, act) in [
        ("Row", "Rows", rows, Act::DeleteRows),
        ("Column", "Columns", cols, Act::DeleteCols),
    ] {
        if ui.button(counted("Delete", one, many, n, "")).clicked() {
            acts.push(act);
            ui.close();
        }
    }
}

/// The menu of the cells, the row numbers and the column letters.
fn context_menu(tv: &TableView, ui: &mut Ui, read_only: bool, acts: &mut Vec<Act>) {
    let (r0, c0, r1, c1) = tv.sel.bounds();
    let mut item = |ui: &mut Ui, on: bool, text: &str, key: &str, act: Act| {
        let button = egui::Button::new(text).shortcut_text(crate::shortcuts::shown(key));
        if ui.add_enabled(on, button).clicked() {
            acts.push(act);
            ui.close();
        }
    };
    let edit = !read_only;
    item(ui, edit, "Cut", "Ctrl+X", Act::Copy { cut: true });
    item(ui, true, "Copy", "Ctrl+C", Act::Copy { cut: false });
    item(ui, edit, "Paste", "Ctrl+V", Act::RequestPaste);
    item(ui, edit, "Clear", "Del", Act::Clear);
    item(ui, edit, "Fill Down", "Ctrl+D", Act::FillDown);
    let formulas = tv
        .cache
        .as_ref()
        .is_some_and(|c| c.has_formula(r0..r1 + 1, c0..c1 + 1));
    item(
        ui,
        edit && formulas,
        "Replace Formulas with Results",
        "",
        Act::Freeze,
    );
    ui.separator();
    ui.add_enabled_ui(edit, |ui| {
        insert_items(ui, r1 - r0 + 1, c1 - c0 + 1, acts);
        delete_items(ui, r1 - r0 + 1, c1 - c0 + 1, acts);
    });
    ui.separator();
    let col = tv.sel.caret.1;
    for (text, asc) in [("Sort Ascending", true), ("Sort Descending", false)] {
        if ui.button(text).clicked() {
            acts.push(Act::Sort(Some((col, asc))));
            ui.close();
        }
    }
}

fn summary(tv: &TableView, ui: &mut Ui, workbook: bool) {
    let cache = tv.cache.as_ref().expect("parsed");
    let rows = cache.records() - usize::from(tv.header && cache.records() > 0);
    let shown = cache.order.len();
    let mut s = crate::said!("{rows} rows × {} columns", cache.parsed.cols);
    match cache.delim {
        _ if workbook => {}
        '\t' => s.push_str(", separated by tabs"),
        d => s.push_str(&crate::said!(", separated by \"{d}\"")),
    }
    if shown != rows {
        s.push_str(&format!(" · {shown} shown"));
    }
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        ui.label(RichText::new(s).weak());
    });
}

/// The sums of the selected numbers, under the table.
fn stats_line(tv: &mut TableView, ui: &mut Ui, rect: Rect, t: &Theme) {
    if tv.stats.as_ref().is_none_or(|(sel, _)| *sel != tv.sel) {
        let cache = tv.cache.as_ref().expect("parsed");
        let (r0, c0, r1, c1) = tv.sel.bounds();
        let (mut filled, mut n, mut sum) = (0usize, 0usize, 0.0);
        let (mut min, mut max) = (f64::MAX, f64::MIN);
        for c in c0..(c1 + 1).min(cache.parsed.cols) {
            cache.each(r0..r1 + 1, c, |full, number| {
                filled += usize::from(full);
                if let Some(v) = number {
                    n += 1;
                    sum += v;
                    min = min.min(v);
                    max = max.max(v);
                }
            });
        }
        let show = |v| formula::show_number(v, cache.parsed.comma());
        let text = match (filled, n) {
            (0 | 1, _) => String::new(),
            (_, 0) => crate::said!("Count: {filled}"),
            _ => format!(
                "Sum: {}   Average: {}   Min: {}   Max: {}   Count: {filled}",
                show(sum),
                show(sum / n as f64),
                show(min),
                show(max),
            ),
        };
        tv.stats = Some((tv.sel, text));
    }
    let text = tv.stats.as_ref().map_or("", |s| s.1.as_str());
    let p = ui.painter_at(rect);
    p.hline(rect.x_range(), rect.top(), Stroke::new(1.0, t.line));
    if !text.is_empty() {
        let font = egui::TextStyle::Body.resolve(ui.style());
        let at = rect.left_center() + vec2(8.0, 0.0);
        p.text(at, Align2::LEFT_CENTER, text, font, t.text);
        crate::a11y::label(ui, tv.id("csv_stats"), rect, text);
    }
}

fn set_cursor(ctx: &egui::Context, id: Id, at: usize) {
    let mut state = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
    let end = egui::text::CCursor::new(at);
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(end)));
    state.store(ctx, id);
}

/// A field a cell is edited in.
fn field(e: &mut Editing, ui: &mut Ui, id: Id, rect: Rect) -> egui::Response {
    if e.focus {
        let at = match e.pointed {
            Some((start, len, _)) => start + len,
            None => e.text.chars().count(),
        };
        set_cursor(ui.ctx(), id, at);
    }
    let edit = egui::TextEdit::singleline(&mut e.text)
        .id(id)
        .margin(egui::Margin::symmetric(4, 2))
        .align(Align2::LEFT_CENTER)
        .desired_width(rect.width() - 8.0)
        .event_filter(EventFilter {
            tab: true,
            horizontal_arrows: true,
            vertical_arrows: true,
            escape: true,
        });
    let resp = ui.put(rect, edit);
    if e.focus {
        resp.request_focus();
        e.focus = false;
    }
    if resp.changed() {
        e.pointed = None;
    }
    resp
}

/// The name of the cell and its text, as the file has it. Returns whether
/// it lost the keyboard to something else.
fn formula_bar(
    tv: &mut TableView,
    ui: &mut Ui,
    rect: Rect,
    read_only: bool,
    t: &Theme,
    acts: &mut Vec<Act>,
) -> bool {
    let cache = tv.cache.as_ref().expect("parsed");
    let caret = (cache.record(tv.sel.caret.0), tv.sel.caret.1);
    let name = formula::cell_name(caret.0, caret.1);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let name_rect = Rect::from_min_size(rect.min, vec2(GUTTER + 12.0, rect.height()));
    ui.painter().text(
        name_rect.center(),
        Align2::CENTER_CENTER,
        &name,
        font,
        t.text,
    );
    crate::a11y::label(ui, tv.id("csv_cell_name"), name_rect, &name);
    let at = Rect::from_min_max(
        pos2(name_rect.right(), rect.top() + 2.0),
        pos2(rect.right() - 6.0, rect.bottom() - 3.0),
    );
    let id = tv.bar_editor_id();
    if let Some(e) = &mut tv.editing {
        let mine = e.place == Place::Bar;
        // the field in the cell is drawn later, and asks for it then
        let cells = !mine && std::mem::take(&mut e.focus);
        let resp = field(e, ui, id, at);
        e.focus = cells;
        if resp.gained_focus() || resp.has_focus() {
            e.place = Place::Bar;
            e.typed = false;
            e.focus = false;
        }
        return mine && resp.lost_focus();
    }
    tv.bar.clear();
    tv.bar.push_str(cache.raw(caret.0, caret.1));
    let edit = egui::TextEdit::singleline(&mut tv.bar)
        .id(id)
        .margin(egui::Margin::symmetric(4, 2))
        .align(Align2::LEFT_CENTER)
        .desired_width(at.width() - 8.0)
        .interactive(!read_only);
    let resp = ui.put(at, edit);
    crate::a11y::rename(&resp, "Text of the cell");
    if resp.has_focus() && !read_only {
        acts.push(Act::Edit {
            text: None,
            place: Place::Bar,
        });
    }
    false
}

/// The width that shows the texts of a column.
fn fitting(cache: &Cache, ui: &Ui, font: &FontId, col: usize, most: f32) -> f32 {
    let digit = ui.fonts_mut(|f| f.glyph_width(font, '0'));
    let long = cache
        .rows_in(0..200)
        .map(|r| cache.shown(r, col).chars().take(200).count())
        .max()
        .unwrap_or(0);
    (long as f32 * digit + 14.0).clamp(56.0, most).round()
}

/// The table itself. Returns whether the field of a cell lost the keyboard
/// to something else.
fn cells(
    tv: &mut TableView,
    ui: &mut Ui,
    area: Rect,
    row_h: f32,
    read_only: bool,
    t: &Theme,
    acts: &mut Vec<Act>,
) -> bool {
    let ctx = ui.ctx().clone();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let cache = tv.cache.as_ref().expect("parsed");
    let (rows, cols) = (cache.rows(), cache.parsed.cols);
    let header = usize::from(tv.header && rows > 0);
    while tv.widths.len() < cols {
        let c = tv.widths.len();
        tv.widths.push(fitting(cache, ui, &font, c, 240.0));
    }
    tv.widths.truncate(cols);
    // the left edge of each column, the new one's and the end
    let mut xs = Vec::with_capacity(cols + 2);
    let mut x = 0.0;
    for w in tv.widths.iter().copied().chain([NEW_COL]) {
        xs.push(x);
        x += w;
    }
    xs.push(x);

    // ----- where things are -----
    let top = row_h * (1 + header) as f32;
    let seen = area.size() - vec2(GUTTER + BAR, top);
    // the bar below is there when the columns are wider than the window
    let wide = x > seen.x;
    let below = if wide { BAR } else { 0.0 };
    let body = Rect::from_min_max(
        area.min + vec2(GUTTER, top),
        (area.max - vec2(BAR, below)).max(area.min + vec2(GUTTER + 1.0, top + 1.0)),
    );
    let letters = Rect::from_min_max(
        area.min + vec2(GUTTER, 0.0),
        pos2(body.right(), area.top() + row_h),
    );
    let frozen = letters.translate(vec2(0.0, row_h));
    let gutter = Rect::from_min_max(
        area.min + vec2(0.0, row_h),
        pos2(body.left(), body.bottom()),
    );
    tv.view = body.size();
    let (grid_id, cell_id, bar_id) = (tv.grid_id(), tv.cell_editor_id(), tv.bar_editor_id());
    let resp = ui.interact(body, grid_id, Sense::click_and_drag());

    // ----- where it is scrolled to -----
    // the rows below the header, and the empty one for a new record
    let high = (rows - header + 1) as f64 * row_h as f64;
    // where a screen reader goes on its own
    let mut goal = None;
    let first = (tv.offset.1 / row_h as f64) as usize + header;
    let on_screen = first.min(rows)..(first + (body.height() / row_h) as usize + 2).min(rows + 1);
    let from = xs[..=cols].partition_point(|l| *l <= tv.offset.0);
    let to = xs[..cols].partition_point(|l| *l < tv.offset.0 + body.width());
    let seen_cols = from.saturating_sub(1).min(to)..to;
    for wish in spoken::wishes(tv, &ctx, on_screen, seen_cols) {
        if let Some(sel) = wish.selection() {
            if tv.editing.is_some() {
                acts.push(Act::Commit(0, 0));
            }
            acts.push(Act::Select(sel));
        } else if let spoken::Wish::Show(r, c) = wish {
            goal = Some((r, c));
        }
    }
    if std::mem::take(&mut tv.reveal) {
        goal = Some(tv.sel.caret);
    }
    if let Some((caret_r, caret_c)) = goal {
        let into = |offset: f64, view: f32, a: f64, b: f64| {
            let view = view as f64;
            if a < offset || b - a > view {
                a
            } else if b > offset + view {
                b - view
            } else {
                offset
            }
        };
        let (a, b) = (xs[caret_c] as f64, xs[caret_c + 1] as f64);
        tv.offset.0 = into(tv.offset.0 as f64, tv.view.x, a, b) as f32;
        if std::mem::take(&mut tv.top) {
            tv.offset.1 = 0.0;
        } else if caret_r >= header {
            let y = (caret_r - header) as f64 * row_h as f64;
            tv.offset.1 = into(tv.offset.1, tv.view.y, y, y + row_h as f64);
        }
    }
    if ui.rect_contains_pointer(area) {
        let d = crate::autoscroll::wheel(ui, true);
        tv.offset.0 -= d.x;
        tv.offset.1 -= d.y as f64;
    }
    let ui_painter = ui.painter().clone();
    ui_painter.rect_filled(area, 0.0, t.bg);
    let down = Rect::from_min_max(
        pos2(body.right(), body.top()),
        pos2(area.right(), body.bottom()),
    );
    let page = tv.view.y as f64;
    if let Some(to) = scroll_bar(ui, t, down, true, tv.offset.1, page, high) {
        tv.offset.1 = to;
    }
    if wide {
        let along = Rect::from_min_max(
            pos2(body.left(), body.bottom()),
            pos2(body.right(), area.bottom()),
        );
        let (at, page) = (tv.offset.0 as f64, tv.view.x as f64);
        if let Some(to) = scroll_bar(ui, t, along, false, at, page, x as f64) {
            tv.offset.0 = to as f32;
        }
    }
    tv.offset.0 = tv.offset.0.min(x - tv.view.x).max(0.0);
    tv.offset.1 = tv.offset.1.min(high - tv.view.y as f64).max(0.0);
    let offset = tv.offset;
    let focused = ctx.memory(|m| m.has_focus(grid_id));
    if focused {
        let filter = EventFilter {
            tab: true,
            horizontal_arrows: true,
            vertical_arrows: true,
            escape: true,
        };
        ctx.memory_mut(|m| m.set_focus_lock_filter(grid_id, filter));
    }

    // ----- what is where -----
    let col_at = |x: f32| {
        let x = x - body.left() + offset.0;
        xs[..=cols].partition_point(|l| *l <= x).saturating_sub(1)
    };
    let row_at = |y: f32| {
        if header == 1 && y < body.top() && offset.1 <= 0.0 {
            return 0;
        }
        let y = ((y - body.top()) as f64 + offset.1).max(0.0);
        ((y / row_h as f64) as usize + header).min(rows)
    };
    let row_y = |r: usize| {
        if r < header {
            frozen.top()
        } else {
            body.top() + ((r - header) as f64 * row_h as f64 - offset.1) as f32
        }
    };
    let col_x = |c: usize| body.left() + xs[c] - offset.0;
    let cell_rect = |r: usize, c: usize| {
        Rect::from_min_max(
            pos2(col_x(c), row_y(r)),
            pos2(col_x(c + 1), row_y(r) + row_h),
        )
    };
    let first_row = (offset.1 / row_h as f64) as usize + header;
    let last_row = (first_row + (body.height() / row_h) as usize + 1).min(rows);
    let (first_col, last_col) = (col_at(body.left()), col_at(body.right()));

    // ----- the pointer -----
    let shift = ctx.input(|i| i.modifiers.shift);
    let press = |r: &egui::Response| {
        r.is_pointer_button_down_on() && ctx.input(|i| i.pointer.primary_down())
    };
    let frozen_resp = (header == 1)
        .then(|| ui.interact(frozen, tv.id("csv_header_row"), Sense::click_and_drag()));
    let at_pointer = |p: Pos2| (row_at(p.y), col_at(p.x));
    for r in [Some(&resp), frozen_resp.as_ref()].into_iter().flatten() {
        let Some(p) = r.interact_pointer_pos() else {
            continue;
        };
        let down = press(r);
        // a click that came and went within a frame
        if down || (r.clicked() && !tv.pressed) {
            let begins = !std::mem::replace(&mut tv.pressed, down);
            let at = if header == 1 && r.id != grid_id {
                // held in the header, the pointer may go down into the rows
                (if p.y < body.top() { 0 } else { row_at(p.y) }, col_at(p.x))
            } else {
                at_pointer(p)
            };
            let cell = (cache.record(at.0), at.1);
            if let Some(e) = tv.editing.as_mut() {
                let field = match e.place {
                    Place::Cell => cell_id,
                    Place::Bar => bar_id,
                };
                if point(&ctx, field, e, cell, begins) {
                    tv.pointing = true;
                    continue;
                }
            }
            if begins {
                tv.grab = true;
            }
            let sel = Sel {
                anchor: if begins && !shift { at } else { tv.sel.anchor },
                caret: at,
            };
            if begins || sel != tv.sel {
                acts.push(Act::Select(sel));
                if down {
                    ctx.request_repaint();
                }
            }
        }
        if r.secondary_clicked() {
            let at = at_pointer(p);
            if !tv.sel.has(at.0, at.1) {
                tv.sel = Sel::cell(at);
                tv.follow = true;
            }
            tv.grab = true;
        }
        if r.double_clicked() && tv.editing.is_none() {
            acts.push(Act::Edit {
                text: None,
                place: Place::Cell,
            });
        }
    }

    // ----- the cells -----
    let grid_line = Stroke::new(1.0, t.line.gamma_multiply(0.7));
    let sheet = Rect::from_min_max(area.min, body.max);
    ui_painter.rect_filled(sheet, 0.0, t.ctrl_bg);
    let body_painter = ui.painter_at(body);
    let frozen = Rect::from_min_max(frozen.min, pos2(body.right(), frozen.bottom()));
    let frozen_painter = ui.painter_at(frozen);
    let editing_at = tv.editing.as_ref().map(|e| e.at);
    let strong = t.soft_bg;
    let visible = (0..header).chain(first_row..=last_row);
    for r in visible.clone() {
        let record = cache.record(r);
        let p = if r < header {
            frozen_painter.rect_filled(frozen, 0.0, strong);
            &frozen_painter
        } else {
            &body_painter
        };
        for c in first_col..=last_col {
            let rect = cell_rect(r, c);
            let selected = tv.sel.has(r, c);
            if selected && tv.sel.anchor != tv.sel.caret {
                p.rect_filled(rect, 0.0, t.link.gamma_multiply(0.16));
            }
            p.hline(rect.x_range(), rect.bottom() - 0.5, grid_line);
            p.vline(rect.right() - 0.5, rect.y_range(), grid_line);
            let shown = match (&tv.editing, editing_at == Some((record, c))) {
                (Some(e), true) => e.text.as_str(),
                _ => cache.shown(record, c),
            };
            let result = cache.result(record, c);
            if shown.is_empty() {
                continue;
            }
            let text: String = shown
                .chars()
                .take(SHOWN_CHARS)
                .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
                .collect();
            let colour = match result {
                Some(s) if s.error.is_some() => t.error,
                Some(_) if cache.theirs.contains(&(record, c)) => t.dim_text,
                _ => t.text,
            };
            let galley = p.layout_no_wrap(text, font.clone(), colour);
            let right = r >= header && cache.number(record, c).is_some();
            let inner = rect.shrink2(vec2(5.0, 0.0));
            let x = if right {
                (inner.right() - galley.size().x).max(inner.left())
            } else {
                inner.left()
            };
            let y = rect.center().y - galley.size().y / 2.0;
            p.with_clip_rect(p.clip_rect().intersect(rect.shrink2(vec2(2.0, 0.0))))
                .galley(pos2(x, y), galley, colour);
        }
    }
    // the outline of the selection, and of the cell the keys go to
    let (r0, c0, r1, c1) = tv.sel.bounds();
    let accent = if focused || tv.editing.is_some() {
        t.link
    } else {
        t.dim_text
    };
    let outline = |a: (usize, usize), b: (usize, usize), w: f32| {
        let rect = cell_rect(a.0, a.1).union(cell_rect(b.0, b.1));
        // an outline from the frozen header into rows scrolled away
        let p = if a.0 < header && b.0 < header {
            &frozen_painter
        } else {
            &body_painter
        };
        p.rect_stroke(
            rect.shrink(0.5),
            0.0,
            Stroke::new(w, accent),
            StrokeKind::Inside,
        );
    };
    if r0 < header && r1 >= header {
        outline((header, c0), (r1, c1), 1.0);
        outline((0, c0), (0, c1), 1.0);
    } else {
        outline((r0, c0), (r1, c1), 1.0);
    }
    outline(tv.sel.caret, tv.sel.caret, 2.0);

    // ----- the row numbers -----
    let gutter_resp = ui.interact(gutter, tv.id("csv_rows"), Sense::click_and_drag());
    ui_painter.rect_filled(gutter, 0.0, t.bg);
    let numbers = ui.painter_at(gutter);
    let below = ui.painter_at(Rect::from_min_max(
        pos2(gutter.left(), body.top()),
        gutter.max,
    ));
    let small = FontId::proportional((font.size - 1.5).max(8.0));
    for r in visible {
        let rect = Rect::from_min_size(pos2(gutter.left(), row_y(r)), vec2(GUTTER, row_h));
        let p = if r < header { &numbers } else { &below };
        if (r0..=r1).contains(&r) {
            p.rect_filled(rect, 0.0, t.hot_bg);
        }
        p.hline(rect.x_range(), rect.bottom() - 0.5, grid_line);
        let name = if r < rows {
            (cache.record(r) + 1).to_string()
        } else {
            "+".to_string()
        };
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            &name,
            small.clone(),
            t.dim_text,
        );
    }
    if crate::a11y::enabled(&ctx) {
        // the frozen header, else the rows below it
        let within = |r: usize, rect: Rect| {
            let clip = if r < header {
                Rect::from_min_max(area.min, frozen.max)
            } else {
                Rect::from_min_max(pos2(area.left(), body.top()), body.max)
            };
            Some(rect.intersect(clip)).filter(|r| r.is_positive())
        };
        let cell = |r, c| {
            let right = Rect::from_min_max(pos2(body.left(), area.top()), body.max);
            within(r, cell_rect(r, c).intersect(right))
        };
        let number = |r| {
            let at = pos2(gutter.left(), row_y(r));
            within(r, Rect::from_min_size(at, vec2(GUTTER, row_h)))
        };
        let cols = first_col..(last_col + 1).min(cols);
        spoken::describe(tv, &ctx, first_row..last_row + 1, cols, cell, number);
    }
    let last = (rows.saturating_sub(1), cols.saturating_sub(1));
    if let Some(p) = gutter_resp.interact_pointer_pos() {
        let row = if header == 1 && p.y < body.top() {
            0
        } else {
            row_at(p.y)
        };
        let down = press(&gutter_resp);
        if down || (gutter_resp.clicked() && !tv.pressed) {
            let begins = !std::mem::replace(&mut tv.pressed, down);
            let from = if begins && !shift {
                row
            } else {
                tv.sel.anchor.0
            };
            let sel = Sel {
                anchor: (from, last.1),
                caret: (row, 0),
            };
            if begins || sel != tv.sel {
                acts.push(Act::Select(sel));
            }
            tv.grab = true;
        }
        if gutter_resp.secondary_clicked() && !(tv.sel.has(row, 0) && tv.sel.has(row, last.1)) {
            tv.sel = Sel {
                anchor: (row, last.1),
                caret: (row, 0),
            };
        }
    }

    // ----- the column letters -----
    let letters = Rect::from_min_max(letters.min, pos2(body.right(), letters.bottom()));
    let corner = Rect::from_min_size(area.min, vec2(GUTTER, row_h));
    ui_painter.rect_filled(corner.union(letters), 0.0, t.bg);
    ui_painter.hline(sheet.x_range(), letters.bottom() - 0.5, grid_line);
    let corner_resp = ui.interact(corner, tv.id("csv_corner"), Sense::click());
    crate::a11y::button(&corner_resp, "Select All Cells");
    if corner_resp.hovered() {
        ui_painter.rect_filled(corner, 0.0, t.hot_bg);
    }
    if corner_resp.clicked() {
        acts.push(Act::Select(Sel {
            anchor: last,
            caret: (0, 0),
        }));
        tv.grab = true;
    }
    let p = ui.painter_at(letters);
    let mut menus = vec![resp, gutter_resp];
    menus.extend(frozen_resp);
    let mut resize: Option<(usize, f32)> = None;
    let mut funnels = Vec::new();
    for c in first_col..=last_col {
        let rect = Rect::from_min_max(
            pos2(col_x(c), letters.top()),
            pos2(col_x(c + 1), letters.bottom()),
        );
        let seen = rect.intersect(letters);
        if !seen.is_positive() {
            continue;
        }
        let resp = ui.interact(seen, tv.id(("csv_col", c)), Sense::click_and_drag());
        if (c0..=c1).contains(&c) || resp.hovered() {
            p.rect_filled(rect, 0.0, t.hot_bg);
        }
        p.vline(rect.right() - 0.5, rect.y_range(), grid_line);
        let new = c == cols;
        let name = if new { "+".into() } else { column_name(c) };
        let roomy = !new && rect.width() >= FILTER_WIDTH;
        p.text(
            match roomy {
                // beside the two buttons
                true => pos2((rect.left() + rect.right() - 36.0) / 2.0, rect.center().y),
                false => rect.center(),
            },
            Align2::CENTER_CENTER,
            &name,
            small.clone(),
            t.dim_text,
        );
        let label = if new {
            crate::native_lang::ui("New Column").into_owned()
        } else {
            crate::said!("Column {name}")
        };
        crate::a11y::button(&resp, &label);
        if let Some(at) = resp.interact_pointer_pos() {
            let to = col_at(at.x);
            let down = press(&resp);
            if down || (resp.clicked() && !tv.pressed) {
                let begins = !std::mem::replace(&mut tv.pressed, down);
                let from = if begins && !shift {
                    to
                } else {
                    tv.sel.anchor.1
                };
                let sel = Sel {
                    anchor: (last.0, from),
                    caret: (0, to),
                };
                if begins || sel != tv.sel {
                    acts.push(Act::Select(sel));
                }
                tv.grab = true;
            }
            if resp.secondary_clicked() && !(tv.sel.has(0, c) && tv.sel.has(last.0, c)) {
                tv.sel = Sel {
                    anchor: (last.0, c),
                    caret: (0, c),
                };
            }
        }
        menus.push(resp);
        if new {
            continue;
        }
        // sorts by the column
        let sorted = tv.sort.filter(|s| s.0 == c).map(|s| s.1);
        let button = Rect::from_center_size(
            pos2(rect.right() - 14.0, rect.center().y),
            vec2(14.0, row_h - 4.0),
        );
        let seen = button.intersect(letters);
        if seen.is_positive() {
            let resp = ui
                .interact(seen, tv.id(("csv_sort", c)), Sense::click())
                .on_hover_text("Sort by this column: up, down, or as in the file");
            crate::a11y::button(&resp, &format!("Sort by column {name}"));
            if resp.hovered() {
                p.rect_filled(button, 2.0, t.soft_bg);
            }
            sort_arrow(&p, button.center(), sorted, t);
            if resp.clicked() {
                acts.push(Act::Sort(match sorted {
                    None => Some((c, true)),
                    Some(true) => Some((c, false)),
                    Some(false) => None,
                }));
            }
        }
        let button = button.translate(vec2(-16.0, 0.0));
        let seen = button.intersect(letters);
        let on = tv.filters.get(&c).is_some_and(Filter::is_on);
        if roomy && seen.is_positive() {
            let resp = ui
                .interact(seen, tv.id(("csv_filter", c)), Sense::click())
                .on_hover_text("Show only some rows by the values of this column");
            crate::a11y::button(&resp, &crate::said!("Filter column {name}"));
            if resp.hovered() || on {
                p.rect_filled(button, 2.0, t.soft_bg);
            }
            funnel(
                &p,
                button.center(),
                if on { t.link } else { t.disabled_text },
            );
            funnels.push((c, resp));
        }
        // its right edge is dragged to size it
        let edge = Rect::from_min_max(
            pos2(rect.right() - 4.0, rect.top()),
            pos2(rect.right() + 3.0, rect.bottom()),
        )
        .intersect(letters);
        if edge.is_positive() {
            let resp = ui
                .interact(edge, tv.id(("csv_edge", c)), Sense::click_and_drag())
                .on_hover_and_drag_cursor(egui::CursorIcon::ResizeColumn);
            crate::a11y::hidden(&resp);
            if resp.double_clicked() {
                resize = Some((c, fitting(cache, ui, &font, c, 600.0)));
            } else if let Some(at) = resp.interact_pointer_pos().filter(|_| resp.dragged()) {
                resize = Some((c, (at.x - rect.left()).max(MIN_WIDTH)));
            }
        }
    }
    if let Some((c, w)) = resize {
        tv.widths[c] = w;
    }
    if !ctx.input(|i| i.pointer.primary_down()) {
        tv.pressed = false;
    }

    // ----- hints and menus -----
    if let Some(p) = menus[0].hover_pos() {
        let (r, c) = at_pointer(p);
        let result = cache.result(cache.record(r), c);
        let theirs = cache.theirs.contains(&(cache.record(r), c));
        let why = match result.and_then(|s| s.error) {
            None if theirs => Some(
                "The result Excel had when it saved the workbook: this formula is not worked out here",
            ),
            why => why,
        };
        if let Some(why) = why {
            menus[0].clone().on_hover_text_at_pointer(why);
        }
    }
    for resp in &menus {
        resp.scroll_context_menu(|ui| context_menu(tv, ui, read_only, acts));
    }

    for (c, resp) in &funnels {
        egui::Popup::menu(resp)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                let menu = &mut tv.menu;
                if menu.stamp != tv.stamp || menu.col != *c {
                    let shown = |r: usize, c: usize| cache.shown(r, c);
                    let rows = row_order(
                        cache.records(),
                        cols,
                        shown,
                        |_, _| None,
                        tv.header,
                        None,
                        &tv.filter,
                        |r| passes(cache, &tv.filters, Some(*c), r),
                    );
                    let cell = |r: usize| (cache.shown(r, *c), cache.number(r, *c));
                    menu.turn_to(*c, tv.stamp);
                    menu.values = filter::distinct(rows.into_iter().map(cell));
                }
                let data = Data {
                    cache,
                    header: tv.header,
                };
                let f = tv.filters.entry(*c).or_default();
                if let Some(up) = menu.show(ui, f, &data.name(*c), t) {
                    acts.push(Act::Sort(Some((*c, up))));
                }
                if *f == Filter::default() {
                    tv.filters.remove(c);
                }
            });
    }

    // ----- the cell being edited, over the others -----
    // the press and the release both take the keyboard from the formula
    let refocus = tv.pointing;
    if let Some(e) = tv.editing.as_mut().filter(|_| refocus) {
        e.focus = true;
    }
    let Some(e) = tv.editing.as_mut().filter(|e| e.place == Place::Cell) else {
        return false;
    };
    let row = cache.position(e.at.0).unwrap_or(rows);
    let mut rect = cell_rect(row, e.at.1.min(cols));
    let clip = if row < header { frozen } else { body };
    let long = e.text.chars().count() as f32 * font.size * 0.62 + 20.0;
    rect.max.x = rect
        .right()
        .max((rect.left() + long).min(clip.right()))
        .max(rect.left() + 60.0);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
    child.set_clip_rect(clip);
    child.painter().rect_filled(rect, 0.0, t.ctrl_bg);
    let resp = field(e, &mut child, cell_id, rect);
    resp.lost_focus() && !refocus
}

/// A click on a cell while a formula waits for one: its name goes into the
/// formula, or the range up to it while the pointer is held. `field`: where
/// the formula is typed.
fn point(ctx: &egui::Context, field: Id, e: &mut Editing, cell: At, begins: bool) -> bool {
    if !formula::is_formula(&e.text) && e.text != "=" {
        return false;
    }
    let (start, len, from) = match e.pointed {
        Some(p) if !begins => p,
        // another cell instead of the one before
        Some((start, len, _)) => (start, len, cell),
        None if !begins => return false,
        None => {
            let at = egui::text_edit::TextEditState::load(ctx, field)
                .and_then(|s| s.cursor.char_range())
                .map_or(usize::MAX, |r| usize::from(r.primary.index));
            let at = at.min(e.text.chars().count());
            let before = e.text.chars().take(at).filter(|c| *c != ' ').last();
            if !before.is_some_and(|c| "=(+-*/^&,;<>:".contains(c)) {
                return false;
            }
            (at, 0, cell)
        }
    };
    let name = if from == cell {
        formula::cell_name(cell.0, cell.1)
    } else {
        let (a, b) = (from, cell);
        format!(
            "{}:{}",
            formula::cell_name(a.0.min(b.0), a.1.min(b.1)),
            formula::cell_name(a.0.max(b.0), a.1.max(b.1))
        )
    };
    let chars: Vec<char> = e.text.chars().collect();
    let end = (start + len).min(chars.len());
    e.text = chars[..start.min(end)]
        .iter()
        .copied()
        .chain(name.chars())
        .chain(chars[end..].iter().copied())
        .collect();
    e.pointed = Some((start, name.chars().count(), from));
    e.focus = true;
    true
}

/// Up, down, or both when the column is not sorted by.
fn sort_arrow(p: &egui::Painter, at: Pos2, sorted: Option<bool>, t: &Theme) {
    let triangle = |y: f32, up: bool, colour| {
        let tip = if up { -3.0 } else { 3.0 };
        let points = vec![
            at + vec2(-3.5, y),
            at + vec2(3.5, y),
            at + vec2(0.0, y + tip),
        ];
        p.add(egui::Shape::convex_polygon(points, colour, Stroke::NONE));
    };
    match sorted {
        Some(up) => triangle(if up { 1.5 } else { -1.5 }, up, t.text),
        None => {
            triangle(-1.0, true, t.disabled_text);
            triangle(1.0, false, t.disabled_text);
        }
    }
}

/// The sign of a filter.
fn funnel(p: &egui::Painter, at: Pos2, colour: egui::Color32) {
    let half = |side: f32| {
        let points = vec![
            at + vec2(0.0, -4.0),
            at + vec2(5.0 * side, -4.0),
            at + vec2(1.2 * side, 0.5),
            at + vec2(1.2 * side, 4.5),
            at + vec2(0.0, 4.5),
        ];
        p.add(egui::Shape::convex_polygon(points, colour, Stroke::NONE));
    };
    half(1.0);
    half(-1.0);
}
