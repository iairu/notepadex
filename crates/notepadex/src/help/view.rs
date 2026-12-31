//! Draws the Help Book, the same in its window, its panel and its tab: a
//! sidebar with a search field and the list of pages, the page's title over
//! its text, and a footer, as Settings > Preferences is laid out
//! (crate::prefs_window). Where it is narrow (a panel), the list takes the
//! page's place while it is open.

use super::book::{self, Block, Book, Hit, Line, Span, Target};
use super::Host;
use crate::dialog;
use crate::prefs_window::{hit_row, page_row, SIDEBAR_W};
use egui::text::{CCursor, LayoutJob, TextFormat};
use egui::{
    pos2, vec2, Align, Align2, Color32, CornerRadius, FontId, Margin, Rect, Sense, Stroke, Ui,
    UiBuilder,
};
use std::collections::{HashMap, HashSet};

const PAD: f32 = 20.0;
const HEADER_H: f32 = 52.0;
const FOOTER_H: f32 = 50.0;
/// Narrower than this, the list of pages is not beside the page.
const NARROW: f32 = 560.0;
/// Lines longer than this are hard to read.
const TEXT_W: f32 = 780.0;
/// The name of the search field to a screen reader.
pub const SEARCH: &str = "Search the Help Book";

/// The widths of a table's columns and the heights of its rows.
type Columns = std::rc::Rc<(Vec<f32>, Vec<f32>)>;

/// What the reader sees: the page, how far down, the search.
#[derive(Debug, Clone)]
pub struct View {
    pub page: String,
    /// The pages before and after this one, and how far down they were.
    back: Vec<(String, f32)>,
    forward: Vec<(String, f32)>,
    pub query: String,
    /// The hits of the search text they were found for, in the book of
    /// that many pages.
    hits: (String, usize, Vec<Hit>),
    /// The block to scroll to on the next frame.
    goto: Option<usize>,
    /// How far down to be on the next frame.
    jump: Option<f32>,
    offset: f32,
    /// Narrow: the list of pages is shown in place of the page.
    list: bool,
    /// Ctrl+F was pressed.
    pub find: bool,
    /// The sections unfolded and folded by hand.
    folds: HashMap<String, bool>,
    /// The questions opened, by page and block.
    questions: HashSet<(String, String)>,
    /// The platform chosen where the steps differ.
    platform: String,
    /// Ctrl+mouse wheel.
    pub zoom: f32,
    /// The sizes of the tables, by page, table and width.
    columns: HashMap<(String, usize, u32), Columns>,
}

impl Default for View {
    fn default() -> View {
        View {
            page: book::HOME.into(),
            back: Vec::new(),
            forward: Vec::new(),
            query: String::new(),
            hits: Default::default(),
            goto: None,
            jump: None,
            offset: 0.0,
            list: false,
            find: false,
            folds: HashMap::new(),
            questions: HashSet::new(),
            platform: if crate::platform::IS_WEB {
                "web"
            } else if cfg!(target_os = "windows") {
                "windows"
            } else if cfg!(target_os = "macos") {
                "mac"
            } else {
                "linux"
            }
            .into(),
            zoom: 1.0,
            columns: HashMap::new(),
        }
    }
}

impl View {
    /// The book opened at a page.
    pub fn at(page: &str) -> View {
        View {
            page: page.into(),
            ..View::default()
        }
    }

    /// This view for another place: as far down, on the same page.
    pub fn moved(mut self) -> View {
        self.jump = Some(self.offset);
        self.list = false;
        self
    }

    /// Goes to a page of the book, and to a heading on it.
    pub fn open(&mut self, book: &Book, key: &str, anchor: Option<&str>) {
        let Some(at) = book.find(key) else {
            return;
        };
        let block = anchor.and_then(|a| book.pages[at].headings().find(|h| h.1 == a).map(|h| h.3));
        self.open_block(key, block);
    }

    fn open_block(&mut self, key: &str, block: Option<usize>) {
        if key != self.page {
            self.back.push((self.page.clone(), self.offset));
            self.forward.clear();
            self.page = key.into();
        }
        self.jump = Some(0.0);
        self.goto = block;
        self.list = false;
    }

    fn travel(&mut self, back: bool) {
        let from = if back {
            &mut self.back
        } else {
            &mut self.forward
        };
        let Some((page, offset)) = from.pop() else {
            return;
        };
        let here = (std::mem::replace(&mut self.page, page), self.offset);
        if back {
            &mut self.forward
        } else {
            &mut self.back
        }
        .push(here);
        self.jump = Some(offset);
        self.goto = None;
        self.list = false;
    }

    pub fn zoom_by(&mut self, steps: f32) {
        self.zoom = (self.zoom + steps * 0.1).clamp(0.7, 2.5);
    }

    fn search(&mut self, book: &Book) {
        if self.hits.0 != self.query || self.hits.1 != book.pages.len() {
            let hits = book::search(book, &self.query);
            self.hits = (self.query.clone(), book.pages.len(), hits);
        }
    }
}

/// What the reader asked for that the book itself cannot do.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Close,
    /// Moves the book there.
    Move(Host),
    Web(String),
    /// Opens Preferences at a control.
    Setting(usize, String),
}

/// Draws the book in `rect`. `keys`: it has the keyboard, whose arrows and
/// Page Down scroll it.
pub fn show(
    ui: &mut Ui,
    rect: Rect,
    view: &mut View,
    book: &Book,
    pictures: &mut super::Pictures,
    host: Host,
    keys: bool,
) -> Option<Act> {
    let mut act = None;
    dialog::apply_dialog_style(ui);
    if book.find(&view.page).is_none() {
        view.page = book::HOME.into();
    }
    view.search(book);
    if ui.rect_contains_pointer(rect) {
        let turned = crate::app::wheel_turned(ui);
        if turned != 0.0 {
            view.zoom_by(turned);
        }
        let (back, forward) = ui.input(|i| {
            (
                i.pointer.button_pressed(egui::PointerButton::Extra1),
                i.pointer.button_pressed(egui::PointerButton::Extra2),
            )
        });
        if back || forward {
            view.travel(back);
        }
    }
    let narrow = rect.width() < NARROW;
    if view.find && narrow {
        view.list = true;
    }
    let visuals = ui.visuals().clone();
    let border = visuals.widgets.noninteractive.bg_stroke.color;
    let mut content = rect;
    if !narrow {
        let side = Rect::from_min_size(rect.min, vec2(SIDEBAR_W, rect.height()));
        let fill = if crate::roles::high() {
            visuals.panel_fill
        } else if visuals.dark_mode {
            visuals.panel_fill.lerp_to_gamma(Color32::BLACK, 0.18)
        } else {
            visuals.panel_fill.lerp_to_gamma(Color32::BLACK, 0.025)
        };
        let corner = CornerRadius {
            sw: if host == Host::Window { 6 } else { 0 },
            ..Default::default()
        };
        ui.painter().rect_filled(side, corner, fill);
        ui.painter()
            .vline(side.right(), side.y_range(), Stroke::new(1.0, border));
        sidebar(ui, side, view, book);
        content.min.x = side.right();
    }
    let page = book.find(&view.page).unwrap_or(0);
    header(ui, content, view, book, page, narrow);
    let body = Rect::from_min_max(
        pos2(content.left(), content.top() + HEADER_H),
        pos2(content.right(), content.bottom() - FOOTER_H),
    );
    if narrow && view.list {
        sidebar(ui, body, view, book);
    } else {
        page_text(ui, body, view, book, page, pictures, keys, &mut act);
    }
    let foot = Rect::from_min_max(pos2(content.left(), body.bottom()), content.max);
    ui.painter()
        .hline(foot.x_range(), foot.top(), Stroke::new(1.0, border));
    footer(ui, foot, view, book, page, host, narrow, &mut act);
    view.find = false;
    act
}

// ---- the list of pages -----------------------------------------------------------

fn sidebar(ui: &mut Ui, side: Rect, view: &mut View, book: &Book) {
    let visuals = ui.visuals().clone();
    let font = dialog::font();
    let field = Rect::from_min_size(side.min + vec2(12.0, 12.0), vec2(side.width() - 24.0, 24.0));
    let resp = ui
        .scope_builder(UiBuilder::new().max_rect(field), |ui| {
            ui.add_sized(
                field.size(),
                egui::TextEdit::singleline(&mut view.query)
                    .hint_text("🔍 Search help")
                    .margin(Margin::symmetric(8, 4))
                    .align(Align2::LEFT_CENTER),
            )
        })
        .inner;
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, SEARCH));
    if view.find {
        // with its text selected: typing starts a new search
        resp.request_focus();
        let mut edit = egui::TextEdit::load_state(ui.ctx(), resp.id).unwrap_or_default();
        edit.cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                CCursor::new(0),
                CCursor::new(view.query.chars().count()),
            )));
        edit.store(ui.ctx(), resp.id);
        ui.ctx().request_repaint();
    }
    // Enter opens the best page
    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    view.search(book);
    let list = Rect::from_min_max(
        pos2(side.left() + 8.0, field.bottom() + 10.0),
        pos2(side.right() - 8.0, side.bottom() - 8.0),
    );
    let mut open: Option<(usize, Option<usize>)> = None;
    if enter {
        if let Some(h) = view.hits.2.first() {
            open = Some((h.page, h.places.first().map(|p| p.0)));
        }
    }
    let here = book.find(&view.page).unwrap_or(0);
    let searching = !view.query.trim().is_empty();
    ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
        egui::ScrollArea::vertical()
            .id_salt(("help-pages", searching))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if searching {
                    for h in &view.hits.2 {
                        let p = &book.pages[h.page];
                        if page_row(
                            ui,
                            &visuals,
                            &font,
                            &crate::native_lang::ui(&p.nav),
                            h.page == here,
                            0.0,
                        )
                        .clicked()
                        {
                            open = Some((h.page, None));
                        }
                        for (block, words) in &h.places {
                            if hit_row(ui, &visuals, &font, words, None) {
                                open = Some((h.page, Some(*block)));
                            }
                        }
                    }
                    if view.hits.2.is_empty() {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new("No matching pages")
                                .color(visuals.weak_text_color()),
                        );
                    }
                    return;
                }
                if let Some(p) = book.pages.first() {
                    if page_row(
                        ui,
                        &visuals,
                        &font,
                        &crate::native_lang::ui(&p.nav),
                        here == 0,
                        0.0,
                    )
                    .clicked()
                    {
                        open = Some((0, None));
                    }
                }
                for s in &book.sections {
                    let first = s.pages[0];
                    let inside = s.pages.contains(&here);
                    let unfolded = view.folds.get(&s.title).copied().unwrap_or(inside);
                    let resp = page_row(
                        ui,
                        &visuals,
                        &font,
                        &crate::native_lang::ui(&s.title),
                        here == first,
                        10.0,
                    );
                    chevron(ui, resp.rect.left_center() + vec2(11.0, 0.0), unfolded);
                    if resp.clicked() {
                        if here == first {
                            view.folds.insert(s.title.clone(), !unfolded);
                        } else {
                            view.folds.insert(s.title.clone(), true);
                            open = Some((first, None));
                        }
                    }
                    if !unfolded {
                        continue;
                    }
                    for &i in &s.pages[1..] {
                        let p = &book.pages[i];
                        if page_row(
                            ui,
                            &visuals,
                            &font,
                            &crate::native_lang::ui(&p.nav),
                            i == here,
                            20.0,
                        )
                        .clicked()
                        {
                            open = Some((i, None));
                        }
                    }
                }
            });
    });
    if let Some((page, block)) = open {
        let key = book.pages[page].key.clone();
        view.open_block(&key, block);
    }
}

/// ▸ or ▾, drawn: the fonts installed may lack them.
fn chevron(ui: &Ui, c: egui::Pos2, open: bool) {
    let points = if open {
        vec![
            c + vec2(-3.5, -2.0),
            c + vec2(0.0, 2.0),
            c + vec2(3.5, -2.0),
        ]
    } else {
        vec![
            c + vec2(-2.0, -3.5),
            c + vec2(2.0, 0.0),
            c + vec2(-2.0, 3.5),
        ]
    };
    let stroke = Stroke::new(1.4, ui.visuals().weak_text_color());
    ui.painter().add(egui::Shape::line(points, stroke));
}

// ---- above and below the page ------------------------------------------------------

/// A flat button with a drawn sign; true when clicked.
fn sign_button(
    ui: &mut Ui,
    rect: Rect,
    name: &str,
    on: bool,
    sign: impl FnOnce(&egui::Painter, egui::Pos2, Stroke),
) -> bool {
    let sense = if on { Sense::click() } else { Sense::hover() };
    let resp = ui.interact(rect, ui.scope_id().with(name), sense);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, name));
    if on && resp.hovered() {
        let fill = ui.visuals().widgets.hovered.weak_bg_fill;
        ui.painter().rect_filled(rect, dialog::RADIUS, fill);
    }
    let colour = if on {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color().gamma_multiply(0.5)
    };
    sign(ui.painter(), rect.center(), Stroke::new(1.6, colour));
    resp.on_hover_text(name).clicked()
}

fn arrow(p: &egui::Painter, c: egui::Pos2, dir: f32, stroke: Stroke) {
    let points = vec![
        c + vec2(-2.5 * dir, -5.0),
        c + vec2(2.5 * dir, 0.0),
        c + vec2(-2.5 * dir, 5.0),
    ];
    p.add(egui::Shape::line(points, stroke));
}

fn header(ui: &mut Ui, content: Rect, view: &mut View, book: &Book, page: usize, narrow: bool) {
    let y = content.top() + HEADER_H / 2.0;
    let at = |x: f32| Rect::from_center_size(pos2(x, y), vec2(24.0, 24.0));
    let mut x = content.left() + if narrow { 18.0 } else { PAD + 10.0 };
    if narrow {
        let name = if view.list {
            "Hide the list of pages"
        } else {
            "Show the list of pages"
        };
        if sign_button(ui, at(x), name, true, |p, c, s| {
            for dy in [-4.5, 0.0, 4.5] {
                p.line_segment([c + vec2(-6.0, dy), c + vec2(6.0, dy)], s);
            }
        }) {
            view.list = !view.list;
        }
        x += 26.0;
    }
    if sign_button(ui, at(x), "Back", !view.back.is_empty(), |p, c, s| {
        arrow(p, c, -1.0, s)
    }) {
        view.travel(true);
    }
    x += 26.0;
    if sign_button(ui, at(x), "Forward", !view.forward.is_empty(), |p, c, s| {
        arrow(p, c, 1.0, s)
    }) {
        view.travel(false);
    }
    x += 20.0;
    // "On this page": its headings
    let p = &book.pages[page];
    let mut right = content.right() - PAD;
    if p.headings().nth(1).is_some() && !view.list {
        let w = if narrow { 26.0 } else { 112.0 };
        let r = Rect::from_min_max(pos2(right - w, y - 12.0), pos2(right, y + 12.0));
        right = r.left() - 8.0;
        let text = if narrow { "" } else { "On this page" };
        let resp = ui.put(r, egui::Button::new(text));
        if narrow {
            chevron(ui, r.center(), true);
            crate::a11y::button(&resp, "On this page");
        }
        egui::Popup::menu(&resp).show(|ui| {
            crate::scroll_menu::fit_below(ui, |ui| {
                for (level, _, text, block) in p.headings() {
                    let indent = if level > 2 { "    " } else { "" };
                    if ui.button(format!("{indent}{text}")).clicked() {
                        view.goto = Some(block);
                        ui.close();
                    }
                }
            })
        });
    }
    let font = dialog::font();
    let size = font.size * if narrow { 1.25 } else { 1.55 };
    let mut job = LayoutJob::simple_singleline(
        crate::native_lang::ui(&p.title).into_owned(),
        FontId::new(size, font.family.clone()),
        ui.visuals().strong_text_color(),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((right - x).max(20.0));
    let galley = ui.painter().layout_job(job);
    let r = Rect::from_min_size(pos2(x, y - galley.size().y / 2.0), galley.size());
    crate::a11y::label(ui, ui.scope_id().with("help-title"), r, &p.title);
    ui.painter()
        .galley(r.min, galley, ui.visuals().strong_text_color());
}

#[allow(clippy::too_many_arguments)]
fn footer(
    ui: &mut Ui,
    foot: Rect,
    view: &mut View,
    book: &Book,
    page: usize,
    host: Host,
    narrow: bool,
    act: &mut Option<Act>,
) {
    let y = foot.center().y - 13.0;
    let mut left = foot.left() + if narrow { 10.0 } else { PAD };
    let button = |ui: &mut Ui, x: f32, w: f32, text: &str, on: bool| {
        let r = Rect::from_min_size(pos2(x, y), vec2(w, 26.0));
        let builder = UiBuilder::new()
            .max_rect(r)
            .layout(egui::Layout::centered_and_justified(
                egui::Direction::TopDown,
            ));
        ui.scope_builder(builder, |ui| ui.add_enabled(on, egui::Button::new(text)))
            .inner
    };
    let name = |i: usize| book.pages[i].nav.clone();
    let before = page.checked_sub(1);
    let after = Some(page + 1).filter(|i| *i < book.pages.len());
    for (text, to) in [("Previous", before), ("Next", after)] {
        let mut resp = button(ui, left, 78.0, text, to.is_some());
        if let Some(i) = to {
            resp = resp.on_hover_text(name(i));
            if resp.clicked() {
                view.open_block(&book.pages[i].key, None);
            }
        }
        left += 84.0;
    }
    // where the book can go from here
    let mut right = foot.right() - if narrow { 10.0 } else { PAD };
    if host == Host::Window {
        right -= 96.0;
        if button(ui, right, 96.0, "Close", true).clicked() {
            *act = Some(Act::Close);
        }
        right -= 8.0;
    }
    let places = [
        (
            Host::Window,
            "Open in Window",
            "Show the Help Book in a window of its own",
        ),
        (
            Host::Tab,
            "Open in Tab",
            "Show the Help Book in a tab beside your documents",
        ),
        (
            Host::Panel,
            "Dock as Panel",
            "Show the Help Book in a panel: drag its caption to any side, or float it",
        ),
    ];
    let places = places.into_iter().filter(|p| p.0 != host);
    if narrow {
        let resp = button(ui, right - 84.0, 84.0, "Move to", true);
        egui::Popup::menu(&resp).show(|ui| {
            for (to, text, tip) in places {
                if ui.button(text).on_hover_text(tip).clicked() {
                    *act = Some(Act::Move(to));
                    ui.close();
                }
            }
        });
        return;
    }
    for (to, text, tip) in places {
        right -= 116.0;
        if button(ui, right, 116.0, text, true)
            .on_hover_text(tip)
            .clicked()
        {
            *act = Some(Act::Move(to));
        }
        right -= 8.0;
    }
}

// ---- the page --------------------------------------------------------------------------

/// What the drawing of a page's blocks shares.
struct Draw<'a> {
    view: &'a mut View,
    /// The page drawn: Back may have gone to another one in this frame.
    page: &'a str,
    pictures: &'a mut super::Pictures,
    /// The words searched for, marked in the text.
    words: Vec<String>,
    size: f32,
    /// The link clicked.
    link: Option<String>,
    /// Counts the tables and questions of the page.
    count: usize,
}

#[allow(clippy::too_many_arguments)]
fn page_text(
    ui: &mut Ui,
    body: Rect,
    view: &mut View,
    book: &Book,
    page: usize,
    pictures: &mut super::Pictures,
    keys: bool,
    act: &mut Option<Act>,
) {
    let p = &book.pages[page];
    let jump = view.jump.take();
    let goto = view.goto.take();
    let words = book::words(&view.query);
    let mut draw = Draw {
        size: dialog::font().size * 1.06 * view.zoom,
        view,
        page: &p.key,
        pictures,
        words,
        link: None,
        count: 0,
    };
    let out = ui
        .scope_builder(UiBuilder::new().max_rect(body), |ui| {
            let mut area = egui::ScrollArea::vertical()
                .id_salt("help-page")
                .auto_shrink([false, false]);
            if let Some(y) = jump {
                area = area.vertical_scroll_offset(y);
            }
            area.show(ui, |ui| {
                if keys {
                    // a field or a button in focus keeps Space, Home and End
                    let free = !ui.ctx().egui_wants_keyboard_input();
                    let (step, page) = (draw.size * 3.0, body.height() * 0.9);
                    let by = ui.input(|i| {
                        [
                            (egui::Key::ArrowDown, -step),
                            (egui::Key::ArrowUp, step),
                            (egui::Key::PageDown, -page),
                            (egui::Key::PageUp, page),
                            (egui::Key::Space, -page),
                            (egui::Key::End, f32::NEG_INFINITY),
                            (egui::Key::Home, f32::INFINITY),
                        ]
                        .iter()
                        .enumerate()
                        .filter(|(n, (k, _))| (free || *n < 4) && i.key_pressed(*k))
                        .map(|(_, (_, by))| by.clamp(-1e6, 1e6))
                        .sum::<f32>()
                    });
                    if by != 0.0 {
                        ui.scroll_with_delta(vec2(0.0, by));
                    }
                }
                let pad = if body.width() < NARROW { 12.0 } else { PAD };
                let width = (body.width() - 2.0 * pad - 6.0).clamp(80.0, TEXT_W * draw.view.zoom);
                let top = ui.cursor().min + vec2(pad, 2.0);
                let r = Rect::from_min_size(top, vec2(width, f32::INFINITY));
                ui.scope_builder(UiBuilder::new().max_rect(r), |ui| {
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    ui.set_width(width);
                    for (i, b) in p.blocks.iter().enumerate() {
                        let y = ui.cursor().top();
                        draw.block(ui, b, i == 0);
                        if goto == Some(i) {
                            let r = Rect::from_min_max(
                                pos2(top.x, y),
                                pos2(top.x + width, ui.cursor().top()),
                            );
                            ui.scroll_to_rect(r, Some(Align::TOP));
                        }
                    }
                    ui.add_space(24.0);
                });
            })
        })
        .inner;
    let link = draw.link.take();
    view.offset = out.state.clamped_offset().y;
    if let Some(href) = link {
        match book::target(&href, &view.page) {
            Target::Page(key, anchor) => view.open(book, &key, anchor.as_deref()),
            Target::Web(url) => *act = Some(Act::Web(url)),
            Target::Setting(page, control) => *act = Some(Act::Setting(page, control)),
        }
    }
}

/// How a line is drawn.
#[derive(Clone, Copy)]
struct Look {
    size: f32,
    colour: Color32,
    /// All of it bold: a heading, the head of a table.
    bold: bool,
}

/// `text` in pieces, each with whether it is one of the words searched for.
fn marked<'a>(text: &'a str, words: &[String]) -> Vec<(&'a str, bool)> {
    // ASCII only: other letters may change their length in lower case
    let low = text.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let next = words
            .iter()
            .filter(|w| w.len() > 1)
            .filter_map(|w| low[at..].find(w.as_str()).map(|i| (at + i, w.len())))
            .min();
        let Some((start, len)) = next else {
            break;
        };
        if start > at {
            out.push((&text[at..start], false));
        }
        out.push((&text[start..start + len], true));
        at = start + len;
    }
    if at < text.len() {
        out.push((&text[at..], false));
    }
    out
}

impl Draw<'_> {
    fn look(&self, ui: &Ui) -> Look {
        Look {
            size: self.size,
            colour: ui.visuals().text_color(),
            bold: false,
        }
    }

    /// The layout of a line, the same with only its bold words (to draw
    /// again a little to the right: the interface's font has no bold), and
    /// the links in it as ranges of characters.
    #[allow(clippy::type_complexity)]
    fn job(
        &self,
        ui: &Ui,
        line: &[Span],
        look: Look,
        wrap: f32,
    ) -> (LayoutJob, Option<LayoutJob>, Vec<(usize, usize, String)>) {
        let v = ui.visuals();
        let family = dialog::font().family;
        let font = FontId::new(look.size, family);
        let accent = dialog::accent(v);
        let soft = v.text_color().gamma_multiply(0.09);
        let mut job = LayoutJob::default();
        job.wrap.max_width = wrap;
        let mut links = Vec::new();
        let mut bold = Vec::new();
        let mut chars = 0;
        for s in line {
            let mut f = TextFormat {
                font_id: font.clone(),
                color: look.colour,
                line_height: Some((look.size * 1.5).round()),
                italics: s.italic,
                ..Default::default()
            };
            let strong = s.bold || look.bold;
            if strong {
                f.color = v.strong_text_color();
                // room for the wider letters; it also keeps these words a
                // section of their own where both colours are the same
                f.extra_letter_spacing = look.size * 0.015;
            }
            if s.code || s.kbd {
                f.font_id = if s.code {
                    FontId::monospace(look.size * 0.93)
                } else {
                    FontId::new(look.size * 0.9, font.family.clone())
                };
                f.background = soft;
                f.background_margin = Margin::symmetric(4, if s.kbd { 1 } else { 0 });
                f.background_corner_radius = CornerRadius::same(3);
                f.expand_bg = 0.0;
            }
            if s.kbd {
                f.color = v.strong_text_color();
                f.background_stroke = Stroke::new(1.0, v.text_color().gamma_multiply(0.35));
            }
            let len = s.text.chars().count();
            if let Some(href) = &s.link {
                f.color = accent;
                f.underline = Stroke::new(1.0, accent.gamma_multiply(0.5));
                links.push((chars, chars + len, href.clone()));
            }
            chars += len;
            for (text, hit) in marked(&s.text, &self.words) {
                let mut f = f.clone();
                if hit {
                    f.background = crate::roles::roles().match_tint;
                }
                job.append(text, 0.0, f);
                // (joined with the one before if they look the same)
                bold.resize(job.sections.len(), strong);
            }
        }
        let again = bold.contains(&true).then(|| {
            let mut j = job.clone();
            for (s, bold) in j.sections.iter_mut().zip(&bold) {
                s.format.background = Color32::TRANSPARENT;
                s.format.background_stroke = Stroke::NONE;
                s.format.underline = Stroke::NONE;
                if !bold {
                    s.format.color = Color32::TRANSPARENT;
                }
            }
            j
        });
        (job, again, links)
    }

    /// Draws a line of text, wrapped at the width there is: it can be
    /// selected and copied, and its links clicked.
    fn line(&mut self, ui: &mut Ui, line: &[Span], look: Look) -> Rect {
        let width = ui.available_width().max(20.0);
        let (job, bold, links) = self.job(ui, line, look, width);
        let galley = ui.painter().layout_job(job);
        let mut sense = if ui.input(|i| i.has_touch_screen()) {
            Sense::hover()
        } else {
            Sense::click_and_drag()
        };
        sense -= Sense::FOCUSABLE;
        let (rect, resp) = ui.allocate_exact_size(galley.size(), sense);
        if !ui.is_rect_visible(rect) && !crate::a11y::enabled(ui.ctx()) {
            return rect;
        }
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Label, true, book::line_text(line))
        });
        egui::text_selection::LabelSelectionState::label_text_selection(
            ui,
            &resp,
            rect.min,
            galley.clone(),
            look.colour,
            Stroke::NONE,
        );
        if let Some(job) = bold {
            let again = ui.painter().layout_job(job);
            let by = (look.size * 0.035).max(0.4);
            ui.painter()
                .galley(rect.min + vec2(by, 0.0), again, look.colour);
        }
        for (n, (from, to, href)) in links.into_iter().enumerate() {
            // a rectangle for each row the link is on
            let mut rows: Vec<Rect> = Vec::new();
            for i in from..to {
                let a = galley.pos_from_cursor(CCursor::new(i));
                let b = galley.pos_from_cursor(CCursor::new(i + 1));
                let right = if (b.top() - a.top()).abs() < 1.0 {
                    b.right()
                } else {
                    a.right() + look.size * 0.5
                };
                let r = Rect::from_min_max(a.min, pos2(right, a.bottom()));
                match rows.last_mut() {
                    Some(l) if (l.top() - r.top()).abs() < 1.0 => *l = l.union(r),
                    _ => rows.push(r),
                }
            }
            for (k, r) in rows.into_iter().enumerate() {
                let r = r.translate(rect.min.to_vec2());
                let id = resp.id.with(("link", n, k));
                let resp = ui.interact(r, id, Sense::click());
                resp.widget_info(|| {
                    let text: String = book::line_text(line)
                        .chars()
                        .skip(from)
                        .take(to - from)
                        .collect();
                    egui::WidgetInfo::labeled(egui::Role::Link, true, text)
                });
                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                let web = matches!(book::target(&href, ""), Target::Web(_));
                let resp = if web { resp.on_hover_text(&href) } else { resp };
                if resp.has_focus() {
                    let stroke = Stroke::new(1.0, dialog::accent(ui.visuals()));
                    ui.painter()
                        .rect_stroke(r, 2.0, stroke, egui::StrokeKind::Outside);
                }
                if resp.clicked() {
                    self.link = Some(href.clone());
                }
            }
        }
        rect
    }

    fn blocks(&mut self, ui: &mut Ui, blocks: &[Block]) {
        for (i, b) in blocks.iter().enumerate() {
            self.block(ui, b, i == 0);
        }
    }

    /// `blocks` with `left` points free before them.
    fn indented(&mut self, ui: &mut Ui, left: f32, blocks: &[Block]) {
        let r = ui.available_rect_before_wrap();
        let r = Rect::from_min_max(pos2(r.left() + left, r.top()), r.max);
        ui.scope_builder(UiBuilder::new().max_rect(r), |ui| {
            ui.set_width(r.width());
            self.blocks(ui, blocks);
        });
    }

    fn block(&mut self, ui: &mut Ui, b: &Block, first: bool) {
        let gap = (self.size * 0.75).round();
        if !first {
            ui.add_space(gap);
        }
        let look = self.look(ui);
        match b {
            Block::Heading { level, text, .. } => {
                if !first {
                    ui.add_space(gap);
                }
                let size = self.size * [1.6, 1.32, 1.14, 1.0][(*level as usize).clamp(1, 4) - 1];
                self.line(
                    ui,
                    text,
                    Look {
                        size,
                        bold: true,
                        ..look
                    },
                );
            }
            Block::Text(line) => {
                self.line(ui, line, look);
            }
            Block::List { ordered, items } => {
                let left = self.size * if *ordered { 2.0 } else { 1.4 };
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        ui.add_space((self.size * 0.35).round());
                    }
                    let top = ui.cursor().min;
                    let middle = top.y + (self.size * 0.75).round();
                    if *ordered {
                        ui.painter().text(
                            pos2(top.x + left - self.size * 0.6, middle),
                            Align2::RIGHT_CENTER,
                            format!("{}.", i + 1),
                            FontId::new(self.size, dialog::font().family),
                            ui.visuals().weak_text_color(),
                        );
                    } else {
                        ui.painter().circle_filled(
                            pos2(top.x + left * 0.5, middle),
                            self.size * 0.15,
                            ui.visuals().weak_text_color(),
                        );
                    }
                    self.indented(ui, left, item);
                }
            }
            Block::Table { head, rows } => self.table(ui, head, rows),
            Block::Picture { name, alt, caption } => {
                self.pictures.show(ui, name, alt);
                if !caption.is_empty() {
                    ui.add_space(5.0);
                    let look = Look {
                        size: self.size * 0.9,
                        colour: ui.visuals().weak_text_color(),
                        bold: false,
                    };
                    self.line(ui, caption, look);
                }
            }
            Block::Code(text) => self.code(ui, text),
            Block::Callout(inner) => {
                let accent = dialog::accent(ui.visuals());
                let shape = ui.painter().add(egui::Shape::Noop);
                let top = ui.cursor().min;
                let width = ui.available_width();
                ui.add_space(9.0);
                let r = ui.available_rect_before_wrap();
                let r = Rect::from_min_max(
                    pos2(r.left() + 14.0, r.top()),
                    pos2(r.right() - 10.0, r.bottom()),
                );
                ui.scope_builder(UiBuilder::new().max_rect(r), |ui| {
                    ui.set_width(r.width());
                    self.blocks(ui, inner);
                });
                ui.add_space(9.0);
                let r = Rect::from_min_max(top, pos2(top.x + width, ui.cursor().top()));
                ui.painter().set(
                    shape,
                    egui::Shape::rect_filled(r, dialog::RADIUS, accent.gamma_multiply(0.10)),
                );
                let bar = Rect::from_min_size(r.min, vec2(3.0, r.height()));
                ui.painter().rect_filled(bar, 1.5, accent);
            }
            Block::Platforms(tabs) => self.platforms(ui, tabs),
            Block::Question { question, answer } => {
                let id = (self.page.to_owned(), book::line_text(question));
                let text = answer
                    .iter()
                    .map(|b| format!("{b:?}").to_lowercase())
                    .collect::<String>();
                let found = !self.words.is_empty() && self.words.iter().all(|w| text.contains(w));
                let open = found || self.view.questions.contains(&id);
                let top = ui.cursor().min;
                let r = ui.available_rect_before_wrap();
                let r = Rect::from_min_max(pos2(r.left() + self.size * 1.4, r.top()), r.max);
                let row = ui
                    .scope_builder(UiBuilder::new().max_rect(r), |ui| {
                        ui.set_width(r.width());
                        self.line(ui, question, Look { bold: true, ..look })
                    })
                    .inner;
                chevron(
                    ui,
                    pos2(top.x + self.size * 0.5, top.y + self.size * 0.75),
                    open,
                );
                let row = Rect::from_min_max(top, pos2(r.right(), row.bottom()));
                let resp = ui
                    .interact(row, ui.scope_id().with(("question", &id.1)), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                crate::a11y::button(&resp, &id.1);
                if resp.clicked() && !self.view.questions.remove(&id) {
                    self.view.questions.insert(id);
                }
                if open {
                    ui.add_space(gap * 0.5);
                    self.indented(ui, self.size * 1.4, answer);
                }
            }
            Block::Cards(cards) => self.cards(ui, cards),
        }
    }

    /// The tabs of the platforms, and the text of the one chosen.
    fn platforms(&mut self, ui: &mut Ui, tabs: &[(Vec<String>, String, Vec<Block>)]) {
        let shown = tabs
            .iter()
            .position(|(keys, _, _)| keys.contains(&self.view.platform))
            .unwrap_or(0);
        let border = ui.visuals().widgets.noninteractive.bg_stroke.color;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
            for (i, (keys, label, _)) in tabs.iter().enumerate() {
                let resp = ui.add(egui::Button::new(label).selected(i == shown));
                crate::a11y::tab(&resp, label, i == shown);
                if resp.clicked() {
                    self.view.platform = keys.first().cloned().unwrap_or_default();
                }
            }
        });
        ui.add_space(6.0);
        let top = ui.cursor().min;
        if let Some((_, _, blocks)) = tabs.get(shown) {
            self.indented(ui, 12.0, blocks);
        }
        ui.painter().vline(
            top.x + 1.0,
            top.y..=ui.cursor().top(),
            Stroke::new(1.0, border),
        );
    }

    fn cards(&mut self, ui: &mut Ui, cards: &[(String, String, String)]) {
        let width = ui.available_width();
        let gap = 10.0;
        let columns = if width > 440.0 { 2 } else { 1 };
        let w = ((width - gap * (columns - 1) as f32) / columns as f32).floor();
        let visuals = ui.visuals().clone();
        let look = self.look(ui);
        for (n, row) in cards.chunks(columns).enumerate() {
            if n > 0 {
                ui.add_space(gap);
            }
            let layouts: Vec<_> = row
                .iter()
                .map(|(_, title, text)| {
                    let line = |text: &str, bold: bool, colour: Color32, size: f32| {
                        let span = Span {
                            text: text.into(),
                            ..Default::default()
                        };
                        let look = Look { size, colour, bold };
                        let (a, b, _) = self.job(ui, &[span], look, w - 24.0);
                        let p = ui.painter();
                        (p.layout_job(a), b.map(|b| p.layout_job(b)))
                    };
                    (
                        line(&crate::native_lang::ui(title), true, look.colour, self.size),
                        line(text, false, visuals.weak_text_color(), self.size * 0.93),
                    )
                })
                .collect();
            let height = layouts
                .iter()
                .map(|(t, d)| t.0.size().y + d.0.size().y + 22.0)
                .fold(0.0, f32::max);
            let (area, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            for (i, ((href, title, _), (head, text))) in row.iter().zip(layouts).enumerate() {
                let r = Rect::from_min_size(
                    pos2(area.left() + i as f32 * (w + gap), area.top()),
                    vec2(w, height),
                );
                let resp = ui
                    .interact(r, ui.scope_id().with(("card", href)), Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, title));
                let edge = if resp.hovered() || resp.has_focus() {
                    dialog::accent(&visuals)
                } else {
                    visuals.widgets.noninteractive.bg_stroke.color
                };
                ui.painter().rect(
                    r,
                    dialog::CARD_RADIUS,
                    dialog::card_fill(&visuals),
                    Stroke::new(1.0, edge),
                    egui::StrokeKind::Inside,
                );
                let at = r.min + vec2(12.0, 10.0);
                let below = at + vec2(0.0, head.0.size().y + 2.0);
                ui.painter().galley(at, head.0, look.colour);
                if let Some(b) = head.1 {
                    ui.painter().galley(at + vec2(0.4, 0.0), b, look.colour);
                }
                ui.painter().galley(below, text.0, look.colour);
                if resp.clicked() {
                    self.link = Some(href.clone());
                }
            }
        }
    }

    fn code(&mut self, ui: &mut Ui, text: &str) {
        let v = ui.visuals().clone();
        let font = FontId::monospace(self.size * 0.93);
        let galley = ui
            .painter()
            .layout_no_wrap(text.into(), font, v.text_color());
        let width = ui.available_width();
        let height = galley.size().y + 20.0;
        let (area, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        if !ui.is_rect_visible(area) && !crate::a11y::enabled(ui.ctx()) {
            return;
        }
        ui.painter().rect(
            area,
            dialog::RADIUS,
            v.extreme_bg_color,
            Stroke::new(1.0, v.widgets.noninteractive.bg_stroke.color),
            egui::StrokeKind::Inside,
        );
        ui.scope_builder(UiBuilder::new().max_rect(area.shrink(1.0)), |ui| {
            egui::ScrollArea::horizontal()
                .id_salt(("help-code", text))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let size = galley.size() + vec2(20.0, 18.0);
                    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                    let r = Rect::from_min_size(r.min + vec2(10.0, 9.0), galley.size());
                    let mut sense = Sense::click_and_drag();
                    sense -= Sense::FOCUSABLE;
                    let resp = ui.interact(r, ui.scope_id().with("text"), sense);
                    crate::a11y::text_label(&resp, text);
                    egui::text_selection::LabelSelectionState::label_text_selection(
                        ui,
                        &resp,
                        r.min,
                        galley,
                        v.text_color(),
                        Stroke::NONE,
                    );
                });
        });
        if ui.rect_contains_pointer(area) {
            let r = Rect::from_min_size(
                pos2(area.right() - 56.0, area.top() + 5.0),
                vec2(50.0, 20.0),
            );
            let copy = egui::Button::new("Copy").fill(v.window_fill);
            if ui.put(r, copy).clicked() {
                ui.ctx().copy_text(text.into());
            }
        }
    }

    /// The width of each column (what its text needs, or a share of the
    /// width there is) and the height of each row.
    fn sizes(&mut self, ui: &Ui, head: &[Line], rows: &[Vec<Line>], width: f32) -> Columns {
        self.count += 1;
        let key = (
            self.page.to_owned(),
            self.count,
            (width * 4.0 + self.size * 100_000.0) as u32,
        );
        if let Some(w) = self.view.columns.get(&key) {
            return w.clone();
        }
        let n = rows
            .iter()
            .map(Vec::len)
            .chain([head.len()])
            .max()
            .unwrap_or(0);
        let look = self.look(ui);
        let mut needs = vec![40.0f32; n];
        for row in std::iter::once(head).chain(rows.iter().map(Vec::as_slice)) {
            for (need, cell) in needs.iter_mut().zip(row) {
                let (job, _, _) = self.job(ui, cell, look, f32::INFINITY);
                *need = need.max(ui.painter().layout_job(job).size().x + 22.0);
            }
        }
        let total: f32 = needs.iter().sum();
        if total > width {
            // the short columns keep what they need, the long ones share
            let fair = width / n as f32;
            let short: f32 = needs.iter().filter(|w| **w <= fair).sum();
            let long: f32 = needs.iter().filter(|w| **w > fair).sum();
            for w in needs.iter_mut().filter(|w| **w > fair) {
                *w = (width - short) * *w / long;
            }
            // none so narrow that its words break
            let least = (fair * 0.6).min(110.0);
            let missing: f32 = needs.iter().map(|w| (least - w).max(0.0)).sum();
            if missing > 0.0 {
                let widest = needs.iter().copied().fold(0.0, f32::max);
                for w in &mut needs {
                    if *w == widest {
                        *w -= missing;
                    } else {
                        *w = w.max(least.min(*w + missing));
                    }
                }
            }
        } else if let Some(last) = needs.last_mut() {
            *last += width - total;
        }
        if self.view.columns.len() > 200 {
            self.view.columns.clear();
        }
        let heights = std::iter::once(head)
            .filter(|h| !h.is_empty())
            .chain(rows.iter().map(Vec::as_slice))
            .enumerate()
            .map(|(i, row)| {
                let look = Look {
                    bold: i == 0 && !head.is_empty(),
                    ..look
                };
                row.iter()
                    .zip(&needs)
                    .map(|(cell, w)| {
                        let (job, _, _) = self.job(ui, cell, look, w - 20.0);
                        ui.painter().layout_job(job).size().y
                    })
                    .fold(self.size, f32::max)
                    + 10.0
            })
            .collect();
        let sizes = Columns::new((needs, heights));
        self.view.columns.insert(key, sizes.clone());
        sizes
    }

    fn table(&mut self, ui: &mut Ui, head: &[Line], rows: &[Vec<Line>]) {
        let width = ui.available_width();
        let sizes = self.sizes(ui, head, rows, width);
        let (widths, heights) = &*sizes;
        let v = ui.visuals().clone();
        let border = v.widgets.noninteractive.bg_stroke.color;
        let look = self.look(ui);
        let all = ui.cursor().min;
        let reads = crate::a11y::enabled(ui.ctx());
        let with_head = (!head.is_empty()).then_some(head);
        let lines = with_head.into_iter().chain(rows.iter().map(Vec::as_slice));
        for (i, row) in lines.enumerate() {
            let is_head = i == 0 && with_head.is_some();
            let look = Look {
                bold: is_head,
                ..look
            };
            let height = heights[i];
            let (r, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            if !ui.is_rect_visible(r) && !reads {
                continue;
            }
            if is_head {
                ui.painter()
                    .rect_filled(r, 0.0, v.text_color().gamma_multiply(0.06));
            }
            if i > 0 {
                ui.painter()
                    .hline(r.x_range(), r.top(), Stroke::new(1.0, border));
            }
            let mut x = r.left();
            for (n, (cell, w)) in row.iter().zip(widths).enumerate() {
                let c = Rect::from_min_size(pos2(x + 10.0, r.top() + 5.0), vec2(w - 20.0, height));
                // not a scope: the next row would begin below the text of the
                // last cell, also where another cell is higher
                let place = UiBuilder::new().id_salt((self.count, i, n)).max_rect(c);
                self.line(&mut ui.new_child(place), cell, look);
                x += w;
            }
        }
        let r = Rect::from_min_max(all, pos2(all.x + width, ui.cursor().top()));
        ui.painter().rect_stroke(
            r,
            dialog::RADIUS,
            Stroke::new(1.0, border),
            egui::StrokeKind::Inside,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_words() {
        let w = book::words("Git log");
        assert_eq!(
            marked("a GIT log, digits", &w),
            vec![
                ("a ", false),
                ("GIT", true),
                (" ", false),
                ("log", true),
                (", di", false),
                ("git", true),
                ("s", false)
            ]
        );
        // letters that are longer in lower case do not shift the marks
        assert_eq!(marked("İgit", &w), vec![("İ", false), ("git", true)]);
        assert_eq!(marked("x", &[]), vec![("x", false)]);
    }

    #[test]
    fn goes_back_and_forward() {
        let book = book::guides();
        let mut v = View::default();
        v.open(book, "code/git", None);
        v.offset = 120.0;
        v.open(book, "search/find-and-replace", None);
        v.travel(true);
        assert_eq!((v.page.as_str(), v.jump), ("code/git", Some(120.0)));
        v.travel(true);
        assert_eq!(v.page, book::HOME);
        v.travel(true);
        assert_eq!(v.page, book::HOME);
        v.travel(false);
        assert_eq!(v.page, "code/git");
        // a page that is not there is not gone to
        v.open(book, "no/such", None);
        assert_eq!(v.page, "code/git");
    }
}
