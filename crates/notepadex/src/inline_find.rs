//! Beyond Notepad++: Find and Replace in a small bar over the top right
//! corner of the text, as in VS Code, in place of the dialog (Preferences >
//! Searching > Find and Replace inline), and "Highlight all matches", which
//! the bar and the dialog share.
//!
//! The bar works on the fields of the Find dialog (`Dialogs::find`), so that
//! Find Next, macros and Mark go on with what was typed here, and the other
//! way round.

use crate::app::App;
use crate::dialog::DialogState;
use crate::editor::{FOUND_STYLE, SCOPE_STYLE};
use crate::find::Query;
use crate::find_ops::dialog_button;
use crate::quick_find::{Finder, Stop};
use egui::{pos2, vec2, Align2, Color32, FontId, Id, Key, Modifiers, Rect, Sense, Stroke, Ui};
use nex_core::{Document, LineMark, SearchText, Selection};

/// Preferences > Searching.
pub const HIGHLIGHT: &str = "IDC_CHECK_HIGHLIGHTMATCHES";
const INLINE: &str = "IDC_CHECK_INLINEFIND";
/// The box of the Find dialog, which is the same setting.
pub const HIGHLIGHT_BOX: &str = "IDC_CHECK_HIGHLIGHTALL";

const WHAT: &str = "IDFINDWHAT";
const WITH: &str = "IDREPLACEWITH";
const MODE: &str = "radio:IDNORMAL";

const WIDTH: f32 = 500.0;
/// Narrower than this, the buttons one can do without are left out.
const NARROW: f32 = 430.0;
const ROW: f32 = 26.0;
const PAD: f32 = 5.0;
const BUTTON: f32 = 23.0;
const COUNT: f32 = 82.0;

/// Matches highlighted at once at most: more are not told apart anyway.
const MOST: usize = 10_000;

/// The bar while it is open.
#[derive(Debug, Default)]
pub struct Bar {
    replace: bool,
    /// The field that gets the keyboard, and whether its text is selected.
    focus: Option<(&'static str, bool)>,
    /// The field that had it in the last frame.
    had: Option<&'static str>,
    scope: Option<Scope>,
    /// The last search found nothing.
    pub not_found: bool,
    /// What is typed is no regular expression.
    broken: bool,
}

/// The part of the document searched: it grows and shrinks with its text.
#[derive(Debug)]
struct Scope {
    lineage: u64,
    start: LineMark,
    /// The char after it; none at the end of the document.
    after: Option<LineMark>,
}

impl Scope {
    /// The selection of `doc`, if there is one.
    fn of(doc: &Document) -> Option<Scope> {
        let (a, b) = (doc.sel.start(), doc.sel.end());
        (a < b).then(|| Scope {
            lineage: doc.lineage(),
            start: doc.text_mark(a),
            after: (b < doc.len_chars()).then(|| doc.text_mark(b + 1)),
        })
    }

    /// In chars; none for another document.
    fn range(&self, doc: &Document) -> Option<(usize, usize)> {
        if self.lineage != doc.lineage() {
            return None;
        }
        let end = match &self.after {
            Some(m) => doc.pos_of_mark(m).saturating_sub(1),
            None => doc.len_chars(),
        };
        let start = doc.pos_of_mark(&self.start);
        Some((start.min(end), end))
    }
}

fn field_id(field: &str) -> Id {
    Id::unique(("inline_find", field))
}

/// The field of the bar that has the keyboard.
fn focused(ctx: &egui::Context) -> Option<&'static str> {
    let id = ctx.memory(|m| m.focused())?;
    [WHAT, WITH].into_iter().find(|f| field_id(f) == id)
}

// ----- the settings ------------------------------------------------------------

/// "Highlight all matches" is on.
pub fn highlights_all(app: &App) -> bool {
    app.dialogs.preference_page("Searching").checked(HIGHLIGHT)
}

pub fn set_highlights_all(app: &mut App, on: bool) {
    let page = app.dialogs.preference_page_mut("Searching");
    page.set_checked(HIGHLIGHT, on);
}

fn is_inline(app: &App) -> bool {
    app.dialogs.preference_page("Searching").checked(INLINE)
}

/// Whether the matches are highlighted now: in the bar, or in the tabs Find
/// and Replace of the dialog.
pub fn highlights(app: &App) -> bool {
    let dialog = app.dialogs.find_open && app.dialogs.find_tab <= 1;
    highlights_all(app) && (dialog || app.find_results.inline.is_some())
}

/// Whether the bar is over the editor of tab `index`.
pub fn is_on(app: &App, index: usize) -> bool {
    app.find_results.inline.is_some() && index == app.active.min(app.tabs.len() - 1)
}

/// The chars "Find in selection" of the bar searches.
pub fn scope(app: &App) -> Option<(usize, usize)> {
    let scope = app.find_results.inline.as_ref()?.scope.as_ref()?;
    scope.range(&app.tabs.get(app.active)?.doc)
}

// ----- opening and closing -----------------------------------------------------

/// Whether the active document is shown as text the bar can be over.
fn over_text(app: &App) -> bool {
    let doc = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    crate::menu_bar::shows_text(app) && !crate::hex_view::shows(app, doc)
}

/// Search > Find, Replace, Find in Files and Mark: the bar for the first two
/// when Preferences ask for it and there is text to be over, else the dialog.
pub fn open(app: &mut App, ctx: &egui::Context, tab: usize) {
    if tab > 1 || !is_inline(app) || !over_text(app) {
        if tab <= 1 {
            app.find_results.inline = None;
        }
        crate::prefs::open_find(app, tab);
        return;
    }
    app.dialogs.find_open = false;
    let bar = app.find_results.inline.take();
    // from the bar itself, what is typed there stays
    let typing = bar.is_some() && focused(ctx).is_some();
    let s = crate::prefs::searching(app);
    let doc = &app.tab().doc;
    let seed = crate::prefs::find_seed(&s, doc)
        .filter(|t| !typing && !t.is_empty() && !t.contains(['\n', '\r']));
    let large = !typing && crate::prefs::checks_in_selection(&s, doc);
    let scope = if large { Scope::of(doc) } else { None };
    let find = &mut app.dialogs.find;
    if let Some(text) = seed {
        find.set_text(WHAT, text);
    }
    // what the bar has no button for is as VS Code does it
    find.set_checked("IDC_BACKWARDDIRECTION", false);
    find.set_checked("IDC_IN_SELECTION_CHECK", false);
    find.set_checked("IDC_REPLACEANDSTOP", false);
    find.set_checked("IDREDOTMATCHNL", false);
    find.set_checked("IDWRAP", true);
    let mut bar = bar.unwrap_or_default();
    bar.replace = tab == 1;
    bar.focus = Some((if tab == 1 && typing { WITH } else { WHAT }, true));
    bar.scope = scope.or(bar.scope);
    bar.not_found = false;
    app.find_results.inline = Some(bar);
    check(app);
    ctx.request_repaint();
}

fn close(app: &mut App) {
    if app.find_results.inline.take().is_some() {
        app.tab().view.focus = true;
    }
}

/// After each frame: the bar goes when Preferences turn it off.
pub fn frame(app: &mut App) {
    if app.find_results.inline.is_some() && !is_inline(app) {
        close(app);
    }
}

// ----- before the text is drawn ------------------------------------------------

/// Before the editor of tab `index` is drawn: the highlighted matches, and
/// the room the bar takes.
pub fn prepare(app: &mut App, index: usize, doc_index: usize, marks: &mut Vec<(u8, usize, usize)>) {
    let on = is_on(app, index);
    let bar = app.find_results.inline.as_ref().filter(|_| on);
    app.tabs[index].view.find_cover = bar.map_or(egui::Vec2::ZERO, |b| {
        let text = app.tabs[index].view.text_rect;
        size(b.replace, text.map_or(WIDTH, |r| r.width())) + vec2(MARGIN, 0.0)
    });
    let doc = &app.tabs[doc_index].doc;
    let scope = bar.and_then(|b| b.scope.as_ref()?.range(doc));
    if let Some((a, b)) = scope {
        marks.insert(0, (SCOPE_STYLE, a, b));
    }
    let active = app.active.min(app.tabs.len() - 1);
    let here = crate::views::document_index(app, active) == doc_index;
    if !here || !highlights(app) {
        return;
    }
    let query = Query::from_dialog(&app.dialogs.find);
    if query.text.is_empty() {
        return;
    }
    // the match selected is a word too: Smart Highlighting would paint its
    // green over these
    let selected = doc.sel.end() - doc.sel.start() == query.text.chars().count();
    if selected && doc.selected_text().to_lowercase() == query.text.to_lowercase() {
        marks.retain(|m| m.0 != crate::editor::SMART_STYLE);
    }
    let window = window_of(doc, app.tabs[index].view.visible_lines);
    let ranges = matches_in(&app.tabs[index].view.map, doc, &query, window);
    let (lo, hi) = scope.unwrap_or((0, usize::MAX));
    let inside = ranges.into_iter().filter(|r| r.0 >= lo && r.1 <= hi);
    marks.extend(inside.map(|(a, b)| (FOUND_STYLE, a, b)));
}

/// After the editor of a tab is drawn: another frame when it shows lines
/// whose matches were not looked for (it went to a match far away).
pub fn drawn(app: &App, ctx: &egui::Context, index: usize, before: (usize, usize)) {
    let doc = &app.tabs[crate::views::document_index(app, index)].doc;
    let (first, last) = window_of(doc, before);
    let now = app.tabs[index].view.visible_lines;
    if highlights(app) && (now.0 < first || now.1.min(doc.len_lines()) > last) {
        ctx.request_repaint();
    }
}

/// The lines whose matches are highlighted: those on screen, and some around
/// them for the next frame while the text scrolls.
fn window_of(doc: &Document, (first, last): (usize, usize)) -> (usize, usize) {
    const AROUND: usize = 20;
    let last = (last + AROUND).min(doc.len_lines());
    (first.saturating_sub(AROUND).min(last), last)
}

/// The matches in lines `first..last`, in chars.
fn matches_in(
    map: &crate::minimap::MapState,
    doc: &Document,
    query: &Query,
    (first, last): (usize, usize),
) -> Vec<(usize, usize)> {
    if first >= last {
        return Vec::new();
    }
    let (a, b) = (doc.line_start(first), doc.line_full_end(last - 1));
    let known = |found: &crate::minimap::Found| {
        let from = found.ranges.partition_point(|r| r.1 <= a);
        let near = found.ranges[from..].iter().take_while(|r| r.0 < b);
        near.take(MOST).copied().collect()
    };
    if let Some(found) = map.found.as_ref().filter(|f| f.current) {
        return known(found);
    }
    // they are searched for on another thread, or the document is too large
    // for that: a plain text is found right here
    match Finder::new(query).ok().filter(Finder::is_plain) {
        Some(finder) => {
            let text = SearchText::new(doc);
            let (lo, hi) = (doc.char_to_offset(a), doc.char_to_offset(b));
            let mut out = Vec::new();
            finder.each(&text, lo, hi, &Stop::default(), |(a, b)| {
                if a < b && out.len() < MOST {
                    out.push((doc.offset_to_char(a), doc.offset_to_char(b)));
                }
            });
            out
        }
        None => map.found.as_ref().map(known).unwrap_or_default(),
    }
}

// ----- the bar -----------------------------------------------------------------

/// Between the bar and the right end of the text.
const MARGIN: f32 = 10.0;

/// The size of the bar over a text `room` points wide.
fn size(replace: bool, room: f32) -> egui::Vec2 {
    let rows = if replace { 2.0 } else { 1.0 };
    let width = WIDTH.min(room - 2.0 * MARGIN).max(200.0);
    vec2(width, 2.0 * PAD + rows * ROW)
}

/// What a button or a key of the bar does.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Act {
    Next,
    Previous,
    ToggleReplace,
    Case,
    Word,
    Regex,
    Extended,
    InSelection,
    Highlight,
    SelectAll,
    Replace,
    ReplaceAll,
    Dialog,
    Close,
}

/// The keys of the bar while one of its fields has the keyboard, before the
/// menus take them.
pub fn take_keys(app: &mut App, ctx: &egui::Context) {
    let Some(bar) = &app.find_results.inline else {
        return;
    };
    // (Esc has taken the keyboard from the field already)
    let left = || ctx.memory(|m| m.focused().is_none());
    let had = || bar.had.filter(|_| left());
    let escape = ctx.input(|i| i.key_pressed(Key::Escape));
    let field = focused(ctx).or_else(|| had().filter(|_| escape));
    let Some(field) = field else { return };
    let (none, alt) = (Modifiers::NONE, Modifiers::ALT);
    let enter = if field == WITH {
        Act::Replace
    } else {
        Act::Next
    };
    let keys = [
        // those with the most modifiers first: egui lets Shift pass
        (Modifiers::COMMAND | alt, Key::Enter, Act::ReplaceAll),
        (alt, Key::Enter, Act::SelectAll),
        (Modifiers::COMMAND, Key::Enter, Act::Previous),
        (Modifiers::SHIFT, Key::Enter, Act::Previous),
        (none, Key::Enter, enter),
        (none, Key::Escape, Act::Close),
        (alt, Key::C, Act::Case),
        (alt, Key::W, Act::Word),
        (alt, Key::R, Act::Regex),
        (alt, Key::X, Act::Extended),
        (alt, Key::L, Act::InSelection),
    ];
    for (modifiers, key, act) in keys {
        let mut pressed = false;
        while ctx.input_mut(|i| i.consume_key(modifiers, key)) {
            // (one search for a key held down)
            pressed = true;
        }
        if pressed {
            do_it(app, ctx, act);
        }
    }
}

fn toggle(find: &mut DialogState, id: &str) {
    let on = find.checked(id);
    find.set_checked(id, !on);
}

fn set_mode(find: &mut DialogState, mode: &str) {
    let now = if find.radio("IDNORMAL") == mode {
        "IDNORMAL"
    } else {
        mode
    };
    find.set_text(MODE, now);
}

fn do_it(app: &mut App, ctx: &egui::Context, act: Act) {
    let find = &mut app.dialogs.find;
    match act {
        Act::Next => press(app, ctx, "IDC_FINDNEXT"),
        Act::Previous => press(app, ctx, "IDC_FINDPREV"),
        Act::Replace => press(app, ctx, "IDREPLACE"),
        Act::ReplaceAll => press(app, ctx, "IDREPLACEALL"),
        Act::ToggleReplace => {
            if let Some(b) = &mut app.find_results.inline {
                b.replace = !b.replace;
                b.focus = Some((if b.replace { WITH } else { WHAT }, true));
            }
        }
        Act::Case => toggle(find, "IDMATCHCASE"),
        Act::Word => toggle(find, "IDWHOLEWORD"),
        Act::Regex => set_mode(find, "IDREGEXP"),
        Act::Extended => set_mode(find, "IDEXTENDED"),
        Act::InSelection => {
            let new = Scope::of(app.doc());
            if let Some(b) = &mut app.find_results.inline {
                b.scope = match b.scope {
                    Some(_) => None,
                    None => new,
                };
            }
        }
        Act::Highlight => {
            let on = highlights_all(app);
            set_highlights_all(app, !on);
        }
        Act::SelectAll => select_all(app),
        Act::Dialog => {
            let tab = usize::from(app.find_results.inline.as_ref().is_some_and(|b| b.replace));
            app.find_results.inline = None;
            app.dialogs.open_find(tab, None);
        }
        Act::Close => close(app),
    }
    if matches!(
        act,
        Act::Case | Act::Word | Act::Regex | Act::Extended | Act::InSelection
    ) {
        search_typed(app, ctx);
    }
    ctx.request_repaint();
}

fn press(app: &mut App, ctx: &egui::Context, button: &str) {
    if app.dialogs.find.text(WHAT).is_empty() {
        return;
    }
    dialog_button(app, ctx, button);
}

/// Alt+Enter: a caret at every match.
fn select_all(app: &mut App) {
    let index = app.active.min(app.tabs.len() - 1);
    let Some(found) = app.tabs[index].view.map.found.clone() else {
        return;
    };
    let (lo, hi) = scope(app).unwrap_or((0, usize::MAX));
    let mut all = found
        .ranges
        .iter()
        .filter(|r| found.current && r.0 >= lo && r.1 <= hi)
        .map(|&(anchor, caret)| Selection { anchor, caret });
    if let Some(main) = all.next() {
        let others = all.collect();
        app.doc().set_selections(main, others);
        app.tab().view.focus = true;
    }
}

/// Whether what is typed can be searched for.
fn check(app: &mut App) {
    let query = Query::from_dialog(&app.dialogs.find);
    let broken = !query.text.is_empty() && Finder::new(&query).is_err();
    if let Some(b) = &mut app.find_results.inline {
        b.broken = broken;
        b.not_found &= !query.text.is_empty();
    }
}

/// The text to find, or how it is found, changed: the first match from the
/// selection on is selected.
fn search_typed(app: &mut App, ctx: &egui::Context) {
    check(app);
    crate::find_ops::find_typed(app, ctx);
}

/// "2 of 17", and whether that is bad news.
fn count(app: &App, index: usize) -> (String, bool) {
    let Some(bar) = &app.find_results.inline else {
        return Default::default();
    };
    if app.dialogs.find.text(WHAT).is_empty() {
        return Default::default();
    }
    if bar.broken {
        return (crate::native_lang::ui("Not valid").into_owned(), true);
    }
    let tab = &app.tabs[index];
    let doc = &app.tabs[crate::views::document_index(app, index)].doc;
    let Some(found) = &tab.view.map.found else {
        // a document too large to count in with every key
        let none = if bar.not_found { "No results" } else { "" };
        return (none.into(), bar.not_found);
    };
    let (lo, hi) = scope(app).unwrap_or((0, usize::MAX));
    let from = found.ranges.partition_point(|r| r.0 < lo);
    let to = found.ranges.partition_point(|r| r.1 <= hi).max(from);
    let inside = &found.ranges[from..to];
    if inside.is_empty() {
        return match found.current {
            true => (crate::native_lang::ui("No results").into_owned(), true),
            false => ("…".into(), false),
        };
    }
    let sel = (doc.sel.start(), doc.sel.end());
    let at = match inside.binary_search(&sel) {
        Ok(i) => (i + 1).to_string(),
        Err(_) => "?".into(),
    };
    (format!("{at} of {}", inside.len()), false)
}

/// Draws the bar over the editor of tab `index`, which is drawn already.
pub fn overlay(app: &mut App, ui: &mut Ui, index: usize) {
    if !is_on(app, index) {
        return;
    }
    let Some(text) = app.tabs[index].view.text_rect else {
        return;
    };
    let ctx = ui.ctx().clone();
    let replace = app.find_results.inline.as_ref().is_some_and(|b| b.replace);
    let size = size(replace, text.width());
    let rect = Rect::from_min_size(
        pos2(text.right() - MARGIN - size.x, text.top()),
        vec2(size.x, size.y),
    );
    let t = app.theme;
    let corners = egui::CornerRadius {
        nw: 0,
        ne: 0,
        sw: 5,
        se: 5,
    };
    // a click between the buttons is not the text's
    ui.interact(rect, Id::unique("inline_find"), Sense::click_and_drag());
    if ui.rect_contains_pointer(rect) {
        ctx.set_cursor_icon(egui::CursorIcon::Default);
    }
    let p = ui.painter().clone();
    for i in 1..4 {
        let shade = Color32::from_black_alpha(26 / i as u8);
        p.rect_filled(rect.expand(i as f32), corners, shade);
    }
    p.rect(
        rect,
        corners,
        t.dialog_bg,
        Stroke::new(1.0, t.edge),
        egui::StrokeKind::Inside,
    );

    let mut acts: Vec<Act> = Vec::new();
    let wide = size.x >= NARROW;
    let first = rect.top() + PAD + ROW / 2.0;
    let at = |x: f32, y: f32, w: f32| Rect::from_center_size(pos2(x + w / 2.0, y), vec2(w, 22.0));
    let mut button = |ui: &mut Ui, r: Rect, face: Face, on: bool, tip: &str, act: Act| {
        if self::button(ui, &t, r, face, on, tip) {
            acts.push(act);
        }
    };
    let left = rect.left() + PAD;
    button(
        ui,
        Rect::from_min_max(
            pos2(left, rect.top() + PAD),
            pos2(left + 16.0, rect.bottom() - PAD),
        ),
        Face::Fold(replace),
        false,
        "Toggle Replace",
        Act::ToggleReplace,
    );

    // from the right: the buttons beside the field
    let mut x = rect.right() - PAD;
    let highlight = highlights_all(app);
    let scoped = scope(app).is_some();
    let mut right = vec![(Face::Text("✕"), false, "Close (Esc)", Act::Close)];
    if wide {
        let title = "Open the Find dialog (Count, Find All, Mark...)";
        right.push((Face::More, false, title, Act::Dialog));
        let title = "Highlight all matches";
        right.push((Face::Marker, highlight, title, Act::Highlight));
        let title = "Find in Selection (Alt+L)";
        right.push((Face::Lines, scoped, title, Act::InSelection));
    }
    let title = "Next Match (Enter)";
    right.push((Face::Arrow(1.0), false, title, Act::Next));
    let title = "Previous Match (Ctrl+Enter or Shift+Enter)";
    right.push((Face::Arrow(-1.0), false, title, Act::Previous));
    for (face, on, tip, act) in right {
        x -= BUTTON;
        button(ui, at(x, first, BUTTON - 1.0), face, on, tip, act);
    }

    let (told, bad) = count(app, index);
    let count_w = if wide { COUNT } else { 62.0 };
    x -= count_w;
    let place = Rect::from_min_size(pos2(x + 6.0, first - ROW / 2.0), vec2(count_w - 8.0, ROW));
    let red = if t.is_dark() {
        Color32::from_rgb(0xF4, 0x87, 0x71)
    } else {
        Color32::from_rgb(0xC4, 0x2B, 0x1C)
    };
    ui.painter().with_clip_rect(place).text(
        place.left_center(),
        Align2::LEFT_CENTER,
        &told,
        FontId::proportional(12.5),
        if bad { red } else { t.text },
    );
    crate::a11y::label(ui, Id::unique("inline_find_count"), place, &told);

    // the field, with the ways to search in it
    let field = Rect::from_min_max(pos2(left + 20.0, first - 11.5), pos2(x, first + 11.5));
    let find = &app.dialogs.find;
    let mode = find.radio("IDNORMAL");
    let regex = mode == "IDREGEXP";
    let ways = [
        (
            "Aa",
            find.checked("IDMATCHCASE"),
            "Match Case (Alt+C)",
            Act::Case,
        ),
        (
            "ab",
            find.checked("IDWHOLEWORD") && !regex,
            "Match Whole Word (Alt+W)",
            Act::Word,
        ),
        (".*", regex, "Use Regular Expression (Alt+R)", Act::Regex),
        (
            "\\n",
            mode == "IDEXTENDED",
            "Extended: \\n, \\r, \\t, \\0, \\x... (Alt+X)",
            Act::Extended,
        ),
    ];
    let ways_w = ways.len() as f32 * 22.0 + 2.0;
    let monospace = crate::prefs::searching(app).monospace;
    let mut bar = app.find_results.inline.take().unwrap_or_default();
    let wrong = (bad && !told.is_empty()).then_some(red);
    let look = Look {
        theme: &t,
        monospace,
        wrong,
    };
    let find = &mut app.dialogs.find;
    let typed = edit(ui, &look, field, ways_w, WHAT, "Find", find, &mut bar);
    for (i, (label, on, tip, act)) in ways.into_iter().enumerate() {
        let x = field.right() - ways_w + i as f32 * 22.0;
        let r = Rect::from_center_size(pos2(x + 11.0, first), vec2(20.0, 18.0));
        let face = match act {
            Act::Word => Face::Word,
            _ => Face::Text(label),
        };
        button(ui, r, face, on, tip, act);
    }
    if replace {
        let second = first + ROW;
        let field = Rect::from_min_max(
            pos2(field.left(), second - 11.5),
            pos2(field.right(), second + 11.5),
        );
        edit(ui, &look, field, 0.0, WITH, "Replace", find, &mut bar);
        let room = rect.right() - PAD - field.right() - 6.0;
        let one = (room * 0.42).floor();
        let x = field.right() + 6.0;
        let title = "Replace (Enter)";
        let r = at(x, second, one - 2.0);
        button(ui, r, Face::Named("Replace"), false, title, Act::Replace);
        let title = "Replace All (Ctrl+Alt+Enter)";
        let r = at(x + one + 2.0, second, room - one - 2.0);
        let face = Face::Named("Replace All");
        button(ui, r, face, false, title, Act::ReplaceAll);
    }
    // (not in the frame of the click that takes it away)
    bar.had = match focused(&ctx) {
        None if !acts.is_empty() || ctx.input(|i| i.pointer.any_down()) => bar.had,
        now => now,
    };
    app.find_results.inline = Some(bar);
    if typed {
        search_typed(app, &ctx);
        ctx.request_repaint();
    }
    for act in acts {
        // a click on a button: the field it left goes on taking the keys,
        // or Enter would replace the match in the text
        if let Some(b) = &mut app.find_results.inline {
            b.focus = b.focus.or(Some((b.had.unwrap_or(WHAT), false)));
        }
        do_it(app, &ctx, act);
    }
}

struct Look<'a> {
    theme: &'a crate::theme::Theme,
    monospace: bool,
    /// The colour of the frame when nothing is found.
    wrong: Option<Color32>,
}

/// A field of the bar in `r`, of which `taken` at the right is for buttons;
/// whether its text changed.
#[allow(clippy::too_many_arguments)]
fn edit(
    ui: &mut Ui,
    look: &Look,
    r: Rect,
    taken: f32,
    field: &'static str,
    hint: &str,
    find: &mut DialogState,
    bar: &mut Bar,
) -> bool {
    let t = look.theme;
    let id = field_id(field);
    let frame = match look.wrong {
        Some(c) if field == WHAT => c,
        _ if ui.memory(|m| m.has_focus(id)) => t.accent,
        _ => t.edge,
    };
    ui.painter().rect(
        r,
        3.0,
        t.ctrl_bg,
        Stroke::new(1.0, frame),
        egui::StrokeKind::Inside,
    );
    let mut text = find.text(field).to_string();
    let font = match look.monospace {
        true => FontId::monospace(13.0),
        false => FontId::proportional(13.0),
    };
    let mut room = r.shrink2(vec2(6.0, 2.0));
    room.max.x = (r.right() - taken - 2.0).max(room.min.x + 20.0);
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(room)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    inner.set_clip_rect(room.expand(1.0).intersect(ui.clip_rect()));
    let resp = inner.add(
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .font(font)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .hint_text(hint)
            .min_size(room.size())
            .align(egui::Align2::LEFT_CENTER)
            .desired_width(room.width()),
    );
    crate::a11y::rename(&resp, hint);
    if let Some((_, all)) = bar.focus.filter(|f| f.0 == field) {
        bar.focus = None;
        resp.request_focus();
        if !all {
            return take(resp.changed(), find, field, text);
        }
        // with its text selected: typing starts anew
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        let all = egui::text::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::new(text.chars().count()),
        );
        state.cursor.set_char_range(Some(all));
        state.store(ui.ctx(), id);
    }
    take(resp.changed(), find, field, text)
}

fn take(changed: bool, find: &mut DialogState, field: &str, text: String) -> bool {
    if changed {
        find.set_text(field, text);
    }
    changed
}

/// What a button shows.
#[derive(Clone, Copy)]
enum Face {
    Text(&'static str),
    /// Text on a button that is seen as one.
    Named(&'static str),
    /// "ab" between two borders.
    Word,
    /// Down (1) or up (-1).
    Arrow(f32),
    /// The arrow before the rows; open with Replace.
    Fold(bool),
    Lines,
    Marker,
    More,
}

/// A button of the bar in `r`; whether it was clicked.
fn button(ui: &mut Ui, t: &crate::theme::Theme, r: Rect, face: Face, on: bool, tip: &str) -> bool {
    let resp = ui.interact(r, Id::unique(("inline_find", tip)), Sense::click());
    // (the keys are not part of its name)
    let name = tip.split(" (").next().unwrap_or(tip);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    let p = ui.painter();
    let named = matches!(face, Face::Named(_));
    if on {
        p.rect(
            r,
            3.0,
            t.accent.gamma_multiply(0.25),
            Stroke::new(1.0, t.accent),
            egui::StrokeKind::Inside,
        );
    } else if resp.hovered() || resp.has_focus() {
        p.rect_filled(r, 3.0, t.hot_bg);
    } else if named {
        p.rect_filled(r, 3.0, t.soft_bg);
    }
    if named || resp.has_focus() {
        let edge = if resp.has_focus() { t.accent } else { t.edge };
        p.rect_stroke(r, 3.0, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
    }
    let c = r.center();
    let ink = Stroke::new(1.3, t.text);
    let small = FontId::proportional(12.0);
    let line = |a: egui::Vec2, b: egui::Vec2| {
        p.line_segment([c + a, c + b], ink);
    };
    match face {
        Face::Text(s) | Face::Named(s) => {
            p.with_clip_rect(r.intersect(p.clip_rect())).text(
                c,
                Align2::CENTER_CENTER,
                s,
                small,
                t.text,
            );
        }
        Face::Word => {
            p.text(
                c - vec2(0.0, 1.0),
                Align2::CENTER_CENTER,
                "ab",
                small,
                t.text,
            );
            line(vec2(-7.5, 6.0), vec2(7.5, 6.0));
            line(vec2(-7.5, 6.0), vec2(-7.5, 3.0));
            line(vec2(7.5, 6.0), vec2(7.5, 3.0));
        }
        Face::Arrow(d) => {
            line(vec2(0.0, -5.0), vec2(0.0, 5.0));
            line(vec2(0.0, 5.0 * d), vec2(-4.0, 1.0 * d));
            line(vec2(0.0, 5.0 * d), vec2(4.0, 1.0 * d));
        }
        Face::Fold(true) => {
            line(vec2(-4.0, -2.0), vec2(0.0, 2.0));
            line(vec2(0.0, 2.0), vec2(4.0, -2.0));
        }
        Face::Fold(false) => {
            line(vec2(-2.0, -4.0), vec2(2.0, 0.0));
            line(vec2(2.0, 0.0), vec2(-2.0, 4.0));
        }
        Face::Lines => {
            for (y, w) in [(-4.0, 6.0), (0.0, 3.0), (4.0, 6.0)] {
                line(vec2(-6.0, y), vec2(w, y));
            }
        }
        Face::Marker => {
            for (x, y, w) in [(-6.0, -4.0, 5.0), (1.0, -4.0, 5.0), (-3.0, 3.0, 7.0)] {
                let found = Rect::from_min_size(c + vec2(x, y - 2.0), vec2(w, 4.0));
                let colour = crate::editor::mark_colour(FOUND_STYLE).to_opaque();
                p.rect_filled(found, 1.0, colour);
            }
        }
        Face::More => {
            for x in [-5.0, 0.0, 5.0] {
                p.circle_filled(c + vec2(x, 0.0), 1.4, t.text);
            }
        }
    }
    resp.on_hover_text(tip).clicked()
}
