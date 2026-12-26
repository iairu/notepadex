//! Beyond Notepad++: Kanban boards kept as plain Markdown, in the format of
//! Obsidian's Kanban plugin ([`board`]).
//!
//! A Markdown file whose front matter has `kanban-plugin` opens as a board
//! in its tab: a column for each `##` heading, a card for each list item.
//! File > New Kanban Board starts one, and Open as Text shows the Markdown.
//!
//! - Drag a card to another place or column, and a column by its title.
//! - Click a card's box to tick it; double-click the card (or Enter) to
//!   edit it, Shift+Enter for a new line, Enter to finish, Escape to leave
//!   it as it was. Its right-click menu has the priority, dates and repeat
//!   (crate::todo), the archive and its links.
//! - A column can tick what is dropped in it (its menu), and can have a
//!   limit of cards, written `## Doing (3)`.
//! - The arrow keys choose a card and Ctrl+arrows move it, Space ticks it,
//!   N adds one below it, Delete removes it, Ctrl+Z and Ctrl+Y undo and
//!   redo.
//!
//! Every change is an edit of the document, so saving, undo
//! and the To-Do panel work as for any note.

pub mod board;

use crate::app::App;
use crate::scroll_menu::UiExt as _;
use crate::todo::{date, draw, Action};
use board::{At, Board, Card, Sort};
use egui::{pos2, vec2, Align2, Color32, FontId, Key, Modifiers, Pos2, Rect, Sense, Stroke, Ui};
use std::collections::{HashMap, HashSet};

pub const CMD_NEW: i32 = 927_450;
pub const CMD_AS_TEXT: i32 = 927_451;
const CMD_ADD_CARD: i32 = 927_452;
const CMD_ADD_LANE: i32 = 927_453;
const CMD_ARCHIVE_DONE: i32 = 927_454;
const CMD_COPY: i32 = 927_455;
const CMD_CUT: i32 = 927_456;
const CMD_DELETE: i32 = 927_457;
const CMD_DUPLICATE: i32 = 927_458;
/// Takes a command for the text away from the document under the board.
const CMD_NOTHING: i32 = 927_459;

pub const NEW_TITLE: &str = "New Kanban Board";

const NEW_BOARD: &str = "---\n\nkanban-plugin: board\n\n---\n\n## To do\n\n\n\n## In progress\n\n\n\n## Done\n\n**Complete**\n\n\n";

const LANE_W: f32 = 276.0;
const GAP: f32 = 10.0;

pub fn handles(id: i32) -> bool {
    (CMD_NEW..=CMD_NOTHING).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("File: New Kanban Board", CMD_NEW),
        ("Kanban: Show as Text / as Board", CMD_AS_TEXT),
        ("Kanban: Add Card", CMD_ADD_CARD),
        ("Kanban: Add Column", CMD_ADD_LANE),
        ("Kanban: Archive Done Cards", CMD_ARCHIVE_DONE),
    ]
    .into_iter()
    .map(|(t, id)| (t.to_string(), id))
}

/// Whether the front matter that starts with `lines` makes a board.
fn is_board_head<S: AsRef<str>>(mut lines: impl Iterator<Item = S>) -> bool {
    lines.next().is_some_and(|l| l.as_ref().trim_end() == "---")
        && lines
            .take(60)
            .take_while(|l| l.as_ref().trim_end() != "---")
            .any(|l| l.as_ref().starts_with("kanban-plugin:"))
}

pub fn is_board_text(text: &str) -> bool {
    is_board_head(text.lines())
}

/// Whether tab `index` is a board.
pub fn is_board(app: &App, index: usize) -> bool {
    let doc = &app.tabs[index].doc;
    doc.len_chars() > 3
        && doc.slice(0, 3) == "---"
        && doc.len_bytes() as u64 <= crate::todo::scan::MAX_BYTES
        && is_board_head((0..doc.len_lines()).map(|l| doc.line_text(l)))
        && may_be_board(app, index)
}

/// Whether tab `index` is Markdown, or has no file yet and no language
/// chosen: its front matter alone tells what it is, whatever its name.
fn may_be_board(app: &App, index: usize) -> bool {
    crate::markdown::is_markdown(app, index)
        || (app.tabs[index].doc.path.is_none()
            && crate::lsp::language_of(app, index).lang_type == nex_core::LangType::TEXT)
}

/// Whether tab `index` shows its board rather than its text.
pub fn shows(app: &App, index: usize) -> bool {
    is_board(app, index) && !app.kanban.as_text.contains(&app.tabs[index].id)
}

fn active_index(app: &App) -> Option<usize> {
    (!app.tabs.is_empty())
        .then(|| crate::views::document_index(app, app.active.min(app.tabs.len() - 1)))
}

pub fn active(app: &App) -> bool {
    active_index(app).is_some_and(|i| shows(app, i))
}

pub fn checked(app: &App, id: i32) -> bool {
    id == CMD_AS_TEXT
        && active_index(app).is_some_and(|i| app.kanban.as_text.contains(&app.tabs[i].id))
}

/// The commands that act on the board while one shows, instead of on the
/// caret's line in the Markdown, which is not seen.
pub fn translate(app: &App, id: i32) -> Option<i32> {
    use crate::resources::cmd::*;
    let to = match id {
        IDM_EDIT_COPY => CMD_COPY,
        IDM_EDIT_CUT => CMD_CUT,
        IDM_EDIT_DELETE => CMD_DELETE,
        IDM_EDIT_DUP_LINE => CMD_DUPLICATE,
        IDM_EDIT_PASTE | IDM_EDIT_SELECTALL | IDM_EDIT_SPLIT_LINES | IDM_EDIT_JOIN_LINES
        | IDM_EDIT_LINE_UP | IDM_EDIT_LINE_DOWN => CMD_NOTHING,
        _ => return None,
    };
    let index = active_index(app).filter(|i| shows(app, *i))?;
    let typing = app
        .kanban
        .views
        .get(&app.tabs[index].id)
        .is_some_and(|v| v.editing.is_some() || v.typing);
    Some(if typing { CMD_NOTHING } else { to })
}

// ----- state -------------------------------------------------------------------

/// The boards of the open tabs.
#[derive(Default)]
pub struct Boards {
    /// Tabs shown as Markdown (by tab id).
    pub as_text: HashSet<u64>,
    views: HashMap<u64, View>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Card(At),
    /// A new card at the top of a column, or before card `.1` of it.
    NewCard(At),
    Lane(usize),
    NewLane,
}

struct Editing {
    place: Place,
    text: String,
    focused: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Held {
    Card(At),
    Lane(usize),
}

#[derive(Default)]
struct View {
    /// The document revision the board was read from.
    revision: Option<u64>,
    board: Board,
    selected: Option<At>,
    editing: Option<Editing>,
    held: Option<Held>,
    filter: String,
    /// The filter has the keyboard.
    typing: bool,
    /// Bring the selected card into view.
    reveal: bool,
}

/// What was done to the board in a frame, applied after it is drawn.
enum Do {
    Task(Action, At),
    Edit(Place, String),
    Move(At, At),
    MoveLane(usize, usize),
    RemoveLane(usize),
    Remove(At),
    Archive(At),
    ArchiveDone,
    ArchiveLane(usize),
    Duplicate(At),
    Sort(usize, Sort),
    Completes(usize, bool),
    Limit(usize, Option<usize>),
    /// Opens the note of a `[[link]]`.
    Follow(String),
    /// The card's text becomes a link to a note of that name.
    ToNote(At),
    AsText,
}

/// Forgets the boards of closed tabs.
pub fn frame(app: &mut App) {
    if app.kanban.views.is_empty() && app.kanban.as_text.is_empty() {
        return;
    }
    let ids: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.kanban.views.retain(|id, _| ids.contains(id));
    app.kanban.as_text.retain(|id| ids.contains(id));
}

/// Chooses the card at line `line` of the active tab, when it is a board.
pub fn reveal(app: &mut App, line: usize) {
    let Some(index) = active_index(app).filter(|i| shows(app, *i)) else {
        return;
    };
    let id = app.tabs[index].id;
    let mut view = app.kanban.views.remove(&id).unwrap_or_default();
    sync(app, index, &mut view);
    view.selected = view.board.at_line(line);
    view.filter.clear();
    view.reveal = true;
    app.kanban.views.insert(id, view);
}

fn new_board(app: &mut App) {
    let mut n = 1;
    while app
        .tabs
        .iter()
        .any(|t| t.doc.path.is_none() && t.untitled == format!("new board {n}.md"))
    {
        n += 1;
    }
    let mut doc = nex_core::Document::new();
    doc.set_text(NEW_BOARD);
    doc.set_caret(0, false);
    doc.mark_clean();
    app.push_tab(doc, format!("new board {n}.md"));
    // without a file yet, its name does not make it Markdown
    let id = app.tab().id;
    if let Some(markdown) = nex_core::lang::by_name("markdown") {
        app.lsp.chosen.insert(id, markdown);
    }
}

/// Reads the document again when it changed (an undo, an edit as text, a
/// tick in the To-Do panel).
fn sync(app: &App, index: usize, view: &mut View) {
    let doc = &app.tabs[index].doc;
    if view.revision == Some(doc.revision()) {
        return;
    }
    view.revision = Some(doc.revision());
    view.board = Board::parse(&doc.text());
    let there = |at: At| view.board.card(at).is_some();
    if view.selected.is_some_and(|at| !there(at)) {
        view.selected = None;
    }
    let gone = match view.editing.as_ref().map(|e| e.place) {
        Some(Place::Card(at)) => !there(at),
        Some(Place::NewCard((l, _)) | Place::Lane(l)) => l >= view.board.lanes.len(),
        _ => false,
    };
    if gone {
        view.editing = None;
    }
    view.held = None;
}

/// Writes the board back into the document, as one undo step.
fn commit(app: &mut App, ctx: &egui::Context, index: usize, view: &mut View) {
    let tab = &mut app.tabs[index];
    if tab.view.read_only {
        view.revision = None;
        app.notify(ctx, "The board is read-only");
        return;
    }
    let eol = crate::todo::scan::eol_of(&tab.doc);
    let selected = view.selected;
    tab.doc.set_text(&view.board.to_text(eol));
    sync(app, index, view);
    view.selected = selected.filter(|at| view.board.card(*at).is_some());
}

// ----- commands ------------------------------------------------------------------

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if id == CMD_NEW {
        new_board(app);
        return;
    }
    let Some(index) = active_index(app).filter(|_| id != CMD_NOTHING) else {
        return;
    };
    let tab_id = app.tabs[index].id;
    if !is_board(app, index) {
        app.notify(ctx, "The document is not a Kanban board");
        return;
    }
    if id == CMD_AS_TEXT {
        toggle_text(app, index);
        return;
    }
    if !shows(app, index) {
        app.kanban.as_text.remove(&tab_id);
    }
    let mut view = app.kanban.views.remove(&tab_id).unwrap_or_default();
    sync(app, index, &mut view);
    let mut dos = Vec::new();
    match id {
        CMD_ADD_CARD => {
            let place = match view.selected {
                Some((l, c)) => (l, c + 1),
                None => (0, view.board.lanes.first().map_or(0, |l| l.cards.len())),
            };
            if !view.board.lanes.is_empty() {
                start(&mut view, Place::NewCard(place));
            }
        }
        CMD_ADD_LANE => start(&mut view, Place::NewLane),
        CMD_ARCHIVE_DONE => dos.push(Do::ArchiveDone),
        CMD_COPY | CMD_CUT => {
            if let Some(at) = view.selected {
                if let Some(c) = view.board.card(at) {
                    ctx.copy_text(c.text());
                    if id == CMD_CUT {
                        dos.push(Do::Remove(at));
                    }
                }
            }
        }
        CMD_DELETE => dos.extend(view.selected.map(Do::Remove)),
        CMD_DUPLICATE => dos.extend(view.selected.map(Do::Duplicate)),
        _ => {}
    }
    apply(app, ctx, index, &mut view, dos);
    app.kanban.views.insert(tab_id, view);
}

fn toggle_text(app: &mut App, index: usize) {
    let id = app.tabs[index].id;
    if !app.kanban.as_text.remove(&id) {
        app.kanban.as_text.insert(id);
        app.tabs[index].view.focus = true;
    }
}

/// Starts typing in `place`.
fn start(view: &mut View, place: Place) {
    let text = match place {
        Place::Card(at) => view.board.card(at).map(Card::text).unwrap_or_default(),
        Place::Lane(l) => view
            .board
            .lanes
            .get(l)
            .map(|l| l.title().0.to_string())
            .unwrap_or_default(),
        Place::NewCard(_) | Place::NewLane => String::new(),
    };
    view.editing = Some(Editing {
        place,
        text,
        focused: false,
    });
}

fn apply(app: &mut App, ctx: &egui::Context, index: usize, view: &mut View, dos: Vec<Do>) {
    let today = date::today();
    for d in dos {
        let b = &mut view.board;
        let mut changed = true;
        match d {
            Do::Task(action, at) => {
                // the document is changed, and the board read again
                view.selected = Some(at);
                crate::todo::act(app, ctx, action);
                sync(app, index, view);
                changed = false;
            }
            Do::Edit(place, text) => match place {
                Place::Card(at) => match b.card_mut(at) {
                    Some(c) if !text.trim().is_empty() => c.set_text(&text),
                    _ => changed = false,
                },
                Place::NewCard((l, c)) => {
                    if text.trim().is_empty() || l >= b.lanes.len() {
                        changed = false;
                    } else {
                        // "tomorrow", "!high" and "every week" are read
                        // as in Add a Task
                        let (first, rest) = text.split_once('\n').unwrap_or((&text, ""));
                        let mut text = crate::todo::item::quick(first, today).body;
                        if !rest.is_empty() {
                            text = format!("{text}\n{rest}");
                        }
                        let at = b.add_card(l, &text, false).unwrap_or((l, 0));
                        let to = c.min(at.1);
                        let card = b.lanes[l].cards.remove(at.1);
                        b.lanes[l].insert(to, card);
                        view.selected = Some((l, to));
                        view.reveal = true;
                    }
                }
                Place::Lane(l) => match b.lanes.get_mut(l) {
                    Some(lane) if !text.trim().is_empty() => {
                        let limit = lane.title().1;
                        lane.set_title(&text, limit);
                    }
                    _ => changed = false,
                },
                Place::NewLane => {
                    if text.trim().is_empty() {
                        changed = false;
                    } else {
                        b.add_lane(text.trim());
                    }
                }
            },
            Do::Move(from, to) => {
                view.selected = b.move_card(from, to, today);
                view.reveal = true;
            }
            Do::MoveLane(from, to) => {
                b.move_lane(from, to);
                view.selected = None;
            }
            Do::RemoveLane(l) => {
                b.lanes.remove(l);
                view.selected = None;
            }
            Do::Remove(at) => {
                b.remove(at);
                // the card that takes its place
                let n = b.lanes[at.0].cards.len();
                view.selected = (n > 0).then(|| (at.0, at.1.min(n - 1)));
            }
            Do::Archive(at) => {
                b.archive(at);
                view.selected = None;
            }
            Do::ArchiveDone => {
                let n = b.archive_done();
                changed = n > 0;
                view.selected = None;
                app.notify(ctx, format!("{n} cards archived"));
            }
            Do::ArchiveLane(l) => {
                for i in (0..b.lanes[l].cards.len()).rev() {
                    b.archive((l, i));
                }
                view.selected = None;
            }
            Do::Duplicate((l, c)) => {
                if let Some(card) = b.card((l, c)).cloned() {
                    b.lanes[l].insert(c + 1, card);
                    view.selected = Some((l, c + 1));
                }
            }
            Do::Sort(l, by) => {
                b.sort(l, by);
                view.selected = None;
            }
            Do::Completes(l, on) => b.lanes[l].set_completes(on),
            Do::Limit(l, limit) => {
                let title = b.lanes[l].title().0.to_string();
                b.lanes[l].set_title(&title, limit);
            }
            Do::Follow(name) => {
                changed = false;
                if index != app.active {
                    app.activate(index);
                }
                crate::wiki::follow(app, ctx, &name, None);
            }
            Do::ToNote(at) => {
                if let Some(c) = b.card_mut(at) {
                    let item = c.item();
                    let name: String = draw::plain(&c.meta().text)
                        .chars()
                        .filter(|c| !"\\/:*?\"<>|#^[]".contains(*c))
                        .collect();
                    let body =
                        crate::todo::item::with_text(&item.body, &format!("[[{}]]", name.trim()));
                    c.raw[0] = crate::todo::item::Line { body, ..item }.to_string();
                }
            }
            Do::AsText => {
                toggle_text(app, index);
                changed = false;
            }
        }
        if changed {
            commit(app, ctx, index, view);
        }
        // (following a link may have opened or closed tabs)
        if index >= app.tabs.len() {
            return;
        }
    }
}

// ----- drawing ----------------------------------------------------------------------

/// Draws tab `index`'s board in place of its editor.
pub fn show(app: &mut App, ui: &mut Ui, index: usize) {
    let tab_id = app.tabs[index].id;
    let mut view = app.kanban.views.remove(&tab_id).unwrap_or_default();
    sync(app, index, &mut view);
    let mut dos = Vec::new();
    ui.push_id(("kanban", tab_id), |ui| {
        draw_board(app, ui, index, &mut view, &mut dos);
    });
    let ctx = ui.ctx().clone();
    if !dos.is_empty() {
        apply(app, &ctx, index, &mut view, dos);
        ctx.request_repaint();
    }
    app.kanban.views.insert(tab_id, view);
}

/// Where the cards and columns are this frame, for what is dropped.
#[derive(Default)]
struct Drawn {
    lanes: Vec<Rect>,
    cards: Vec<(At, Rect)>,
}

fn draw_board(app: &mut App, ui: &mut Ui, index: usize, view: &mut View, dos: &mut Vec<Do>) {
    let t = app.theme;
    let bg = app.settings.colors.bg;
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    ui.painter_at(full).rect_filled(full, 0.0, bg);
    let header = Rect::from_min_size(full.min, vec2(full.width(), 30.0));
    toolbar(ui, header, view, &t, dos);

    let area = Rect::from_min_max(pos2(full.left(), header.bottom()), full.max);
    let mut drawn = Drawn::default();
    let focused = Some(index) == active_index(app) && !app.palette.open;
    // a click on the empty board lets the card go
    let back = ui.interact(area, ui.scope_id().with("back"), Sense::click());
    if back.clicked() {
        view.selected = None;
    }
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(area)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(area.intersect(ui.clip_rect()));
    let entries = Entries::new(app, index);
    egui::ScrollArea::horizontal()
        .id_salt("lanes")
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            let n = view.board.lanes.len();
            let height = ui.available_height();
            let (all, _) = ui.allocate_exact_size(
                vec2(GAP + (LANE_W + GAP) * (n as f32 + 1.0), height),
                Sense::hover(),
            );
            for l in 0..n {
                let r = Rect::from_min_size(
                    all.min + vec2(GAP + (LANE_W + GAP) * l as f32, GAP),
                    vec2(LANE_W, height - 2.0 * GAP),
                );
                drawn.lanes.push(r);
                let mut lane = ui.new_child(egui::UiBuilder::new().max_rect(all));
                lane.push_id(("lane", l), |ui| {
                    lane_ui(ui, r, l, view, &entries, &t, &mut drawn, dos);
                });
            }
            // the place for a new column
            let r = Rect::from_min_size(
                all.min + vec2(GAP + (LANE_W + GAP) * n as f32, GAP),
                vec2(LANE_W, 32.0),
            );
            if view
                .editing
                .as_ref()
                .is_some_and(|e| e.place == Place::NewLane)
            {
                field(ui, r, view, false, dos);
                ui.scroll_to_rect(r, None);
            } else {
                let b = egui::Button::new("＋ Add a column").frame(false);
                if ui.put(r, b).clicked() {
                    start(view, Place::NewLane);
                }
            }
            if view.held.is_some() {
                // near the sides, the board moves along
                if let Some(p) = ui.ctx().pointer_latest_pos() {
                    let push = if p.x > area.right() - 30.0 {
                        -9.0
                    } else if p.x < area.left() + 30.0 {
                        9.0
                    } else {
                        0.0
                    };
                    if push != 0.0 {
                        ui.scroll_with_delta(vec2(push, 0.0));
                        ui.ctx().request_repaint();
                    }
                }
            }
        });
    drop_held(&child, area, view, &drawn, &t, dos);
    keys(app, ui, index, view, focused, dos);
}

fn toolbar(ui: &mut Ui, header: Rect, view: &mut View, t: &crate::theme::Theme, dos: &mut Vec<Do>) {
    ui.painter().rect_filled(header, 0.0, t.bg);
    ui.painter().line_segment(
        [header.left_bottom(), header.right_bottom()],
        Stroke::new(1.0, t.line),
    );
    let mut hui = ui.new_child(egui::UiBuilder::new().max_rect(header.shrink2(vec2(8.0, 2.0))));
    hui.horizontal_centered(|ui| {
        if ui
            .button("＋ Column")
            .on_hover_text("Add a column")
            .clicked()
        {
            start(view, Place::NewLane);
        }
        if ui
            .button("Archive Done")
            .on_hover_text("Move the cards that are done to the archive at the end of the file")
            .clicked()
        {
            dos.push(Do::ArchiveDone);
        }
        let r = ui.add(
            egui::TextEdit::singleline(&mut view.filter)
                .hint_text("Filter cards")
                .desired_width(150.0),
        );
        view.typing = r.has_focus();
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .button("Open as Text")
                .on_hover_text("Show the board's Markdown in the editor")
                .clicked()
            {
                dos.push(Do::AsText);
            }
            let cards = view.board.lanes.iter().flat_map(|l| &l.cards);
            let done = cards.clone().filter(|c| c.closed()).count();
            ui.weak(format!("{} cards · {done} done", cards.count()));
        });
    });
}

/// Makes the To-Do entries of cards, for the menus and actions of tasks.
struct Entries {
    source: std::sync::Arc<crate::todo::scan::Source>,
}

impl Entries {
    fn new(app: &App, index: usize) -> Entries {
        let tab = &app.tabs[index];
        Entries {
            source: std::sync::Arc::new(crate::todo::scan::Source {
                tab: Some(tab.id),
                path: tab.doc.path.clone(),
                rel: tab.name(),
            }),
        }
    }

    fn of(&self, c: &Card) -> crate::todo::scan::Entry {
        crate::todo::entry(self.source.clone(), c.line, &c.raw[0], c.item())
    }
}

/// The text field of what is typed, at `r`. Enter finishes it (and
/// Shift+Enter starts a new line on a card), Escape gives it up.
fn field(ui: &mut Ui, r: Rect, view: &mut View, lines: bool, dos: &mut Vec<Do>) {
    let Some(mut ed) = view.editing.take() else {
        return;
    };
    let edit = if lines {
        egui::TextEdit::multiline(&mut ed.text)
            .return_key(egui::KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))
            .hint_text("Task tomorrow !high #tag")
    } else {
        egui::TextEdit::singleline(&mut ed.text)
    };
    let id = ui.scope_id().with("kanban_field");
    // Enter and Escape are taken before the field sees them
    let has = ui.memory(|m| m.has_focus(id));
    let (enter, escape) = ui.input_mut(|i| {
        (
            has && !i.modifiers.shift && i.consume_key(Modifiers::NONE, Key::Enter),
            // (egui takes the focus away on Escape before this)
            ed.focused && i.consume_key(Modifiers::NONE, Key::Escape),
        )
    });
    let resp = ui.put(
        r,
        edit.id(id)
            .font(FontId::proportional(13.0))
            .desired_width(r.width())
            .desired_rows(1),
    );
    if !ed.focused {
        resp.request_focus();
        ed.focused = true;
        view.editing = Some(ed);
        return;
    }
    if escape {
        ui.memory_mut(|m| m.surrender_focus(id));
        return;
    }
    if enter || !resp.has_focus() {
        ui.memory_mut(|m| m.surrender_focus(id));
        // after Enter on a new card, the next one
        let again = match ed.place {
            Place::NewCard((l, c)) if enter && !ed.text.trim().is_empty() => {
                Some(Place::NewCard((l, c + 1)))
            }
            _ => None,
        };
        dos.push(Do::Edit(ed.place, ed.text));
        if let Some(p) = again {
            start(view, p);
        }
        return;
    }
    view.editing = Some(ed);
}

/// How high the field for `text` is in a card `width` wide.
fn field_height(ui: &Ui, text: &str, width: f32) -> f32 {
    let g = ui.painter().layout(
        format!("{text} "),
        FontId::proportional(13.0),
        Color32::WHITE,
        width - 10.0,
    );
    g.size().y + 10.0
}

#[allow(clippy::too_many_arguments)]
fn lane_ui(
    ui: &mut Ui,
    r: Rect,
    l: usize,
    view: &mut View,
    entries: &Entries,
    t: &crate::theme::Theme,
    drawn: &mut Drawn,
    dos: &mut Vec<Do>,
) {
    let held = view.held == Some(Held::Lane(l));
    let p = ui.painter().clone();
    p.rect(
        r,
        6.0,
        if held { t.hot_bg } else { t.soft_bg },
        Stroke::new(1.0, t.line),
        egui::StrokeKind::Inside,
    );
    let inner = r.shrink(8.0);
    let head = Rect::from_min_size(inner.min, vec2(inner.width(), 24.0));
    let lane = &view.board.lanes[l];
    let (title, limit) = lane.title();
    let title = title.to_string();
    let (completes, count) = (lane.completes(), lane.cards.len());

    // the heading: its name (drag it to move the column), count and menu
    if view
        .editing
        .as_ref()
        .is_some_and(|e| e.place == Place::Lane(l))
    {
        field(ui, head, view, false, dos);
    } else {
        let grip = Rect::from_min_max(head.min, head.max - vec2(28.0, 0.0));
        let resp = ui.interact(grip, ui.scope_id().with("head"), Sense::click_and_drag());
        crate::a11y::item(&resp, &format!("{title}, {count} cards"), false);
        let over = limit.is_some_and(|n| count > n);
        let number = match limit {
            Some(n) => format!("{count}/{n}"),
            None => count.to_string(),
        };
        let number = p.layout_no_wrap(
            number,
            FontId::proportional(11.5),
            if over {
                draw::due_colour(0, 1, false, t)
            } else {
                t.dim_text
            },
        );
        let mut job = egui::text::LayoutJob::simple_singleline(
            title.clone(),
            FontId::proportional(14.0),
            t.text,
        );
        job.wrap =
            egui::text::TextWrapping::truncate_at_width(grip.width() - number.size().x - 12.0);
        let name = p.layout_job(job);
        let mut at = pos2(grip.left() + 2.0, grip.center().y - name.size().y / 2.0);
        let w = name.size().x;
        p.galley(at, name, t.text);
        at = pos2(at.x + w + 8.0, grip.center().y - number.size().y / 2.0);
        p.galley(at, number, t.dim_text);
        if resp.double_clicked() {
            start(view, Place::Lane(l));
        }
        if resp.drag_started() {
            view.held = Some(Held::Lane(l));
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        let menu = Rect::from_min_max(pos2(head.right() - 24.0, head.top()), head.max);
        let mut mui = ui.new_child(egui::UiBuilder::new().max_rect(menu));
        mui.menu_button("⋮", |ui| {
            lane_menu(ui, l, view, limit, completes, count, dos);
        });
    }

    // the button under the cards
    let foot = Rect::from_min_max(pos2(inner.left(), inner.bottom() - 24.0), inner.max);
    if ui
        .put(foot, egui::Button::new("＋ Add a card").frame(false))
        .clicked()
    {
        start(view, Place::NewCard((l, count)));
    }

    let list = Rect::from_min_max(
        pos2(inner.left(), head.bottom() + 6.0),
        pos2(inner.right(), foot.top() - 4.0),
    );
    let mut lui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(list)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    let filter = view.filter.trim().to_lowercase();
    egui::ScrollArea::vertical()
        .id_salt("cards")
        .auto_shrink([false, false])
        .show(&mut lui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.set_clip_rect(ui.clip_rect().intersect(list.expand2(vec2(3.0, 0.0))));
            let new_at = |view: &View| match view.editing.as_ref().map(|e| e.place) {
                Some(Place::NewCard((lane, c))) if lane == l => Some(c),
                _ => None,
            };
            for c in 0..=count {
                if new_at(view) == Some(c) {
                    let text = view.editing.as_ref().map_or("", |e| &e.text);
                    let h = field_height(ui, text, ui.available_width()).max(28.0);
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
                    ui.scroll_to_rect(r, None);
                    ui.push_id("new", |ui| field(ui, r, view, true, dos));
                }
                if c == count {
                    break;
                }
                if !filter.is_empty()
                    && !view.board.lanes[l].cards[c]
                        .raw
                        .iter()
                        .any(|s| s.to_lowercase().contains(&filter))
                {
                    continue;
                }
                ui.push_id(c, |ui| card_ui(ui, (l, c), view, entries, t, drawn, dos));
            }
        });
}

fn lane_menu(
    ui: &mut Ui,
    l: usize,
    view: &mut View,
    limit: Option<usize>,
    completes: bool,
    count: usize,
    dos: &mut Vec<Do>,
) {
    let mut done = None;
    if ui.button("Rename").clicked() {
        start(view, Place::Lane(l));
        ui.close();
    }
    if ui.button("Add Card at Top").clicked() {
        start(view, Place::NewCard((l, 0)));
        ui.close();
    }
    let mut on = completes;
    if ui
        .checkbox(&mut on, "Cards here are done")
        .on_hover_text("A card dropped in this column is ticked")
        .clicked()
    {
        done = Some(Do::Completes(l, on));
    }
    ui.scroll_menu_button("Card Limit", |ui| {
        for n in [None, Some(1), Some(2), Some(3), Some(5), Some(8), Some(10)] {
            let name = n.map_or("No limit".to_string(), |n| n.to_string());
            if ui.selectable_label(limit == n, name).clicked() {
                done = Some(Do::Limit(l, n));
            }
        }
    });
    ui.scroll_menu_button("Sort Cards", |ui| {
        for (name, by) in [
            ("By Due Date", Sort::Due),
            ("By Priority", Sort::Priority),
            ("By Text", Sort::Text),
        ] {
            if ui.button(name).clicked() {
                done = Some(Do::Sort(l, by));
            }
        }
    });
    ui.separator();
    if ui
        .add_enabled(l > 0, egui::Button::new("Move Left"))
        .clicked()
    {
        done = Some(Do::MoveLane(l, l - 1));
    }
    if ui
        .add_enabled(
            l + 1 < view.board.lanes.len(),
            egui::Button::new("Move Right"),
        )
        .clicked()
    {
        done = Some(Do::MoveLane(l, l + 2));
    }
    ui.separator();
    if ui
        .add_enabled(count > 0, egui::Button::new("Archive All Cards"))
        .clicked()
    {
        done = Some(Do::ArchiveLane(l));
    }
    if ui.button("Delete Column").clicked() {
        done = Some(Do::RemoveLane(l));
    }
    if let Some(d) = done {
        dos.push(d);
        ui.close();
    }
}

fn card_ui(
    ui: &mut Ui,
    at: At,
    view: &mut View,
    entries: &Entries,
    t: &crate::theme::Theme,
    drawn: &mut Drawn,
    dos: &mut Vec<Do>,
) {
    let width = ui.available_width();
    if view
        .editing
        .as_ref()
        .is_some_and(|e| e.place == Place::Card(at))
    {
        let text = view.editing.as_ref().map_or("", |e| &e.text);
        let h = field_height(ui, text, width).max(28.0);
        let (r, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
        drawn.cards.push((at, r));
        field(ui, r, view, true, dos);
        return;
    }
    let card = view.board.lanes[at.0].cards[at.1].clone();
    let held = view.held == Some(Held::Card(at));
    let look = Look::new(ui, &card, width, t);
    let (r, _) = ui.allocate_exact_size(vec2(width, look.height), Sense::hover());
    drawn.cards.push((at, r));
    let selected = view.selected == Some(at);
    if selected && std::mem::take(&mut view.reveal) {
        ui.scroll_to_rect(r.expand(4.0), None);
    }
    if !ui.is_rect_visible(r) && !held {
        return;
    }
    let resp = ui.interact(r, ui.scope_id().with("card"), Sense::click_and_drag());
    let mut name = draw::plain(&look.text);
    if card.closed() {
        name.push_str(", done");
    }
    crate::a11y::item(&resp, &name, selected);
    let paint = ui.painter().clone();
    look.paint(
        &paint,
        r,
        selected,
        resp.hovered(),
        if held { 0.35 } else { 1.0 },
        t,
    );
    if card.item().status.is_some() {
        let b = look.check(r);
        let tick = ui.interact(b.expand(4.0), ui.scope_id().with("box"), Sense::click());
        tick.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::CheckBox, true, card.closed(), &name)
        });
        if tick.hovered() {
            draw::check_box(&paint, b, look.status, t.accent, true, t);
        }
        if tick.clicked() {
            dos.push(Do::Task(Action::Tick(entries.of(&card)), at));
        }
    }
    if resp.clicked() {
        view.selected = Some(at);
        ui.memory_mut(|m| {
            if let Some(f) = m.focused() {
                m.surrender_focus(f);
            }
        });
    }
    if resp.double_clicked() {
        start(view, Place::Card(at));
    }
    if resp.drag_started_by(egui::PointerButton::Primary) {
        view.held = Some(Held::Card(at));
        view.selected = Some(at);
    }
    if held {
        // the card under the pointer
        if let Some(p) = ui.ctx().pointer_latest_pos() {
            let start = ui.input(|i| i.pointer.press_origin()).unwrap_or(r.center());
            let layer = egui::LayerId::new(egui::Order::Tooltip, ui.scope_id().with("held"));
            let top = ui.ctx().layer_painter(layer);
            // (the board may have scrolled since the press)
            let grab: Pos2 = r.min + (p - start);
            look.paint(
                &top,
                Rect::from_min_size(grab, r.size()),
                true,
                false,
                0.92,
                t,
            );
        }
    }
    resp.context_menu(|ui| card_menu(ui, at, &card, view, entries, t, dos));
}

fn card_menu(
    ui: &mut Ui,
    at: At,
    card: &Card,
    view: &mut View,
    entries: &Entries,
    t: &crate::theme::Theme,
    dos: &mut Vec<Do>,
) {
    view.selected = Some(at);
    let mut done = None;
    if ui.button("Edit Text").clicked() {
        start(view, Place::Card(at));
        ui.close();
    }
    let mut action = None;
    draw::change_menu(ui, &entries.of(card), date::today(), t, &mut action);
    if let Some(a) = action {
        done = Some(Do::Task(a, at));
    }
    ui.scroll_menu_button("Move to", |ui| {
        for (l, lane) in view.board.lanes.iter().enumerate() {
            let here = l == at.0;
            if ui
                .add_enabled(!here, egui::Button::new(lane.title().0))
                .clicked()
            {
                done = Some(Do::Move(at, (l, lane.cards.len())));
            }
        }
    });
    ui.separator();
    let mut links: Vec<String> = Vec::new();
    for l in &card.raw {
        let chars: Vec<char> = l.chars().collect();
        for w in crate::wiki::parse_line(&chars) {
            if !links.contains(&w.target) {
                links.push(w.target);
            }
        }
    }
    for name in &links {
        if ui.button(format!("Open {name}")).clicked() {
            done = Some(Do::Follow(name.clone()));
        }
    }
    if links.is_empty()
        && ui
            .button("Link to a Note")
            .on_hover_text("The card's text becomes a [[link]] to a note of that name")
            .clicked()
    {
        done = Some(Do::ToNote(at));
    }
    if ui.button("Copy Text").clicked() {
        ui.ctx().copy_text(card.text());
        ui.close();
    }
    if ui.button("Duplicate").clicked() {
        done = Some(Do::Duplicate(at));
    }
    ui.separator();
    if ui.button("Archive").clicked() {
        done = Some(Do::Archive(at));
    }
    if ui.button("Delete").clicked() {
        done = Some(Do::Remove(at));
    }
    if let Some(d) = done {
        dos.push(d);
        ui.close();
    }
}

/// A card laid out.
struct Look {
    text: String,
    status: char,
    boxed: bool,
    height: f32,
    title: std::sync::Arc<egui::Galley>,
    details: Option<std::sync::Arc<egui::Galley>>,
    chips: Option<std::sync::Arc<egui::Galley>>,
    edge: Option<Color32>,
}

const PAD: f32 = 9.0;

impl Look {
    fn new(ui: &Ui, card: &Card, width: f32, t: &crate::theme::Theme) -> Look {
        let item = card.item();
        let meta = card.meta();
        let closed = card.closed();
        let boxed = item.status.is_some();
        let left = if boxed { PAD + 22.0 } else { PAD };
        let wrap = width - left - PAD;
        let p = ui.painter();
        let title = p.layout_job(draw::text_job(&meta.text, 13.0, closed, wrap, 12, t));
        // the first lines of what belongs to it
        let lines = card.details();
        let details = (!lines.is_empty()).then(|| {
            let text: Vec<String> = lines
                .iter()
                .take(8)
                .map(|l| {
                    let indent = " ".repeat((l.len() - l.trim_start().len()).min(8));
                    match crate::todo::item::Line::parse(l) {
                        Some(i) => {
                            let mark = match i.status {
                                Some('x' | 'X') => "☑",
                                Some(_) => "☐",
                                None => "•",
                            };
                            format!("{indent}{mark} {}", draw::plain(&i.body))
                        }
                        None => draw::plain(l),
                    }
                })
                .collect();
            let mut job = egui::text::LayoutJob::simple(
                text.join("\n"),
                FontId::proportional(11.5),
                t.dim_text,
                wrap,
            );
            job.wrap.max_rows = 8;
            p.layout_job(job)
        });
        let mut job = draw::chips_job(&meta, closed, card.progress(), date::today(), t);
        job.wrap.max_width = wrap;
        let chips = (!job.is_empty()).then(|| p.layout_job(job));
        let mut height = 2.0 * PAD + title.size().y.max(15.0);
        for g in [&details, &chips].into_iter().flatten() {
            height += 5.0 + g.size().y;
        }
        Look {
            text: meta.text,
            status: item.status.unwrap_or(' '),
            boxed,
            height,
            title,
            details,
            chips,
            edge: draw::priority_colour(meta.priority, t).filter(|_| !closed),
        }
    }

    /// Its check box, on a card at `r`.
    fn check(&self, r: Rect) -> Rect {
        Rect::from_min_size(r.min + vec2(PAD, PAD + 0.5), vec2(15.0, 15.0))
    }

    fn paint(
        &self,
        p: &egui::Painter,
        r: Rect,
        selected: bool,
        hot: bool,
        opacity: f32,
        t: &crate::theme::Theme,
    ) {
        let mut p = p.clone();
        p.multiply_opacity(opacity);
        let edge = if selected {
            Stroke::new(1.6, t.accent)
        } else {
            Stroke::new(1.0, if hot { t.hot_edge } else { t.line })
        };
        p.rect(r, 5.0, t.ctrl_bg, edge, egui::StrokeKind::Inside);
        if let Some(c) = self.edge {
            let bar = Rect::from_min_size(r.min + vec2(2.0, 5.0), vec2(3.0, r.height() - 10.0));
            p.rect_filled(bar, 1.5, c);
        }
        let mut left = r.left() + PAD;
        if self.boxed {
            draw::check_box(&p, self.check(r), self.status, t.dim_text, false, t);
            left += 22.0;
        }
        let mut y = r.top() + PAD;
        if self.text.is_empty() {
            p.text(
                pos2(left, y),
                Align2::LEFT_TOP,
                "(empty)",
                FontId::proportional(13.0),
                t.disabled_text,
            );
        }
        p.galley(pos2(left, y), self.title.clone(), t.text);
        y += self.title.size().y.max(15.0);
        for g in [&self.details, &self.chips].into_iter().flatten() {
            y += 5.0;
            p.galley(pos2(left, y), g.clone(), t.dim_text);
            y += g.size().y;
        }
    }
}

/// Where the card or column held would go, and the drop.
fn drop_held(
    ui: &Ui,
    area: Rect,
    view: &mut View,
    drawn: &Drawn,
    t: &crate::theme::Theme,
    dos: &mut Vec<Do>,
) {
    let Some(held) = view.held else { return };
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    let (pointer, down, escape) = ui.input(|i| {
        (
            i.pointer.latest_pos(),
            i.pointer.primary_down(),
            i.key_pressed(Key::Escape),
        )
    });
    if escape {
        view.held = None;
        return;
    }
    let target = pointer.filter(|p| area.contains(*p)).and_then(|p| {
        let near = |r: &Rect| {
            r.expand2(vec2(GAP / 2.0, f32::INFINITY))
                .x_range()
                .contains(p.x)
        };
        let l = drawn.lanes.iter().position(near)?;
        Some((p, l))
    });
    let painter = ui.painter_at(area);
    let line = Stroke::new(3.0, t.accent);
    let done = match (held, target) {
        (Held::Card(from), Some((p, l))) => {
            let mut cards = drawn.cards.iter().filter(|((lane, _), _)| *lane == l);
            let before = cards.clone().find(|(_, r)| p.y < r.center().y);
            let list = drawn.lanes[l].shrink(8.0);
            let (at, y) = match before {
                Some(((_, c), r)) => (*c, r.top() - 3.0),
                None => (
                    view.board.lanes[l].cards.len(),
                    cards
                        .next_back()
                        .map_or(list.top() + 32.0, |(_, r)| r.bottom() + 3.0),
                ),
            };
            let y = y.clamp(list.top() + 27.0, list.bottom() - 26.0);
            painter.hline(list.x_range(), y, line);
            let same = from.0 == l && (at == from.1 || at == from.1 + 1);
            (!same).then_some(Do::Move(from, (l, at)))
        }
        (Held::Lane(from), Some((p, l))) => {
            let r = drawn.lanes[l];
            let to = if p.x > r.center().x { l + 1 } else { l };
            let x = if to > l {
                r.right() + GAP / 2.0
            } else {
                r.left() - GAP / 2.0
            };
            painter.vline(x, r.y_range(), line);
            (to != from && to != from + 1).then_some(Do::MoveLane(from, to))
        }
        _ => None,
    };
    if !down {
        view.held = None;
        dos.extend(done);
    }
}

fn keys(
    app: &mut App,
    ui: &mut Ui,
    index: usize,
    view: &mut View,
    focused: bool,
    dos: &mut Vec<Do>,
) {
    let free = ui.ctx().memory(|m| m.focused().is_none());
    if !focused || !free || view.editing.is_some() || crate::os_window::modal_open() {
        return;
    }
    // (Ctrl+C and Ctrl+X arrive as events)
    let (mut copy, mut cut, mut paste) = (false, false, None);
    ui.input_mut(|i| {
        i.events.retain(|e| match e {
            egui::Event::Copy => {
                copy = true;
                false
            }
            egui::Event::Cut => {
                cut = true;
                false
            }
            egui::Event::Paste(s) => {
                paste = Some(s.clone());
                false
            }
            _ => true,
        });
    });
    if copy || cut {
        app.pending_commands
            .push(if cut { CMD_CUT } else { CMD_COPY });
    }
    let lanes = view.board.lanes.len();
    if let Some(s) = paste.filter(|s| !s.trim().is_empty() && lanes > 0) {
        // each line without an indent is a card
        let place = view.selected.map_or((0, 0), |(l, c)| (l, c + 1));
        dos.push(Do::Edit(Place::NewCard(place), paste_text(&s)));
        return;
    }
    let key = |ui: &mut Ui, m: Modifiers, k: Key| ui.input_mut(|i| i.consume_key(m, k));
    if key(ui, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || key(ui, Modifiers::COMMAND, Key::Y)
    {
        app.tabs[index].doc.redo();
        ui.ctx().request_repaint();
        return;
    }
    if key(ui, Modifiers::COMMAND, Key::Z) {
        app.tabs[index].doc.undo();
        ui.ctx().request_repaint();
        return;
    }
    let arrows = [
        (Key::ArrowLeft, -1i64, 0i64),
        (Key::ArrowRight, 1, 0),
        (Key::ArrowUp, 0, -1),
        (Key::ArrowDown, 0, 1),
    ];
    for (k, dx, dy) in arrows {
        // Ctrl+arrow moves the card
        if key(ui, Modifiers::COMMAND, k) {
            let Some((l, c)) = view.selected else { return };
            let to = l as i64 + dx;
            if dx != 0 && (0..lanes as i64).contains(&to) {
                let n = view.board.lanes[to as usize].cards.len();
                dos.push(Do::Move((l, c), (to as usize, c.min(n))));
            } else if dy < 0 && c > 0 {
                dos.push(Do::Move((l, c), (l, c - 1)));
            } else if dy > 0 && c + 1 < view.board.lanes[l].cards.len() {
                dos.push(Do::Move((l, c), (l, c + 2)));
            }
            return;
        }
        if key(ui, Modifiers::NONE, k) {
            view.selected = next_card(&view.board, view.selected, dx, dy);
            view.reveal = true;
            return;
        }
    }
    if key(ui, Modifiers::NONE, Key::Escape) {
        view.selected = None;
    }
    if key(ui, Modifiers::NONE, Key::N) && lanes > 0 {
        // (the letter itself is not for the new field)
        ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_))));
        let place = view
            .selected
            .map_or((0, view.board.lanes[0].cards.len()), |(l, c)| (l, c + 1));
        start(view, Place::NewCard(place));
        return;
    }
    let Some(at) = view.selected else { return };
    if key(ui, Modifiers::NONE, Key::Enter) || key(ui, Modifiers::NONE, Key::F2) {
        start(view, Place::Card(at));
    } else if key(ui, Modifiers::NONE, Key::Delete) || key(ui, Modifiers::NONE, Key::Backspace) {
        dos.push(Do::Remove(at));
    } else if key(ui, Modifiers::NONE, Key::Space) {
        if let Some(c) = view.board.card(at) {
            let e = Entries::new(app, index).of(c);
            dos.push(Do::Task(Action::Tick(e), at));
        }
    }
}

/// Pasted text as a card: a list item's own mark is left out.
fn paste_text(s: &str) -> String {
    let s = s.trim().replace("\r\n", "\n");
    let (first, rest) = s.split_once('\n').unwrap_or((&s, ""));
    let first = crate::todo::item::Line::parse(first).map_or(first.to_string(), |l| l.body);
    if rest.is_empty() {
        first
    } else {
        format!("{first}\n{rest}")
    }
}

/// The card an arrow key goes to; columns without cards are passed over.
fn next_card(b: &Board, from: Option<At>, dx: i64, dy: i64) -> Option<At> {
    let first = || (0..b.lanes.len()).find(|&l| !b.lanes[l].cards.is_empty());
    let Some((l, c)) = from else {
        return first().map(|l| (l, 0));
    };
    if dy != 0 {
        let n = b.lanes[l].cards.len() as i64;
        return Some((l, (c as i64 + dy).clamp(0, n - 1) as usize));
    }
    let mut to = l as i64 + dx;
    while (0..b.lanes.len() as i64).contains(&to) {
        let n = b.lanes[to as usize].cards.len();
        if n > 0 {
            return Some((to as usize, c.min(n - 1)));
        }
        to += dx;
    }
    from
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boards_are_known_by_their_front_matter() {
        assert!(is_board_text(NEW_BOARD));
        assert!(is_board_text("---\r\nkanban-plugin: basic\r\n---\r\n"));
        assert!(!is_board_text("---\ntags: a\n---\nkanban-plugin: board\n"));
        assert!(!is_board_text("kanban-plugin: board"));
        assert!(!is_board_text(""));
        let b = Board::parse(NEW_BOARD);
        assert_eq!(b.lanes.len(), 3);
        assert!(b.lanes[2].completes());
    }

    #[test]
    fn arrows_go_from_card_to_card() {
        let b = Board::parse("## A\n- a\n- b\n## B\n## C\n- c\n");
        assert_eq!(next_card(&b, None, 1, 0), Some((0, 0)));
        assert_eq!(next_card(&b, Some((0, 0)), 0, 1), Some((0, 1)));
        assert_eq!(next_card(&b, Some((0, 1)), 0, 1), Some((0, 1)));
        assert_eq!(next_card(&b, Some((0, 1)), 1, 0), Some((2, 0)));
        assert_eq!(next_card(&b, Some((2, 0)), 1, 0), Some((2, 0)));
        assert_eq!(next_card(&Board::default(), None, 0, 1), None);
    }

    #[test]
    fn pasted_items_lose_their_mark() {
        assert_eq!(paste_text("- [ ] a\r\n\t- b\n"), "a\n\t- b");
        assert_eq!(paste_text(" plain "), "plain");
    }
}
