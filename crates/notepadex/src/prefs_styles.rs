//! Preferences in the look of Zed's settings window or of VS Code's
//! settings editor: the same settings, named, described and sorted as they
//! are there, one below the other.
//!
//! `items` knows every setting by itself, `controls` draws what changes
//! one, `zed` and `code` lay them out. What this module does is the same in
//! both: the window, the search, scrolling to a setting and changing it.
//! What is more than a setting (the preview of the Fonts page, the
//! indentation of single languages) opens the page it is on in Notepad++'s
//! look, with a way back.

mod code;
mod controls;
pub mod items;
#[cfg(test)]
mod tests;
mod zed;

use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, Ui, UiBuilder};
use serde_json::Value;

use crate::app::App;
use crate::dialog;
use crate::dialogs::{self, PREFERENCE_PAGES};
use crate::prefs_window::{Reveal, FLASH_SECS, PAGE_W_DLU, STYLED};
use items::{Item, Kept};

/// As `settings.json` names them, in the order of [`Style`].
pub const STYLES: &[&str] = &["notepad++", "vscode", "zed"];

/// Whose Preferences window ours looks and is sorted like.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    #[default]
    Npp,
    VsCode,
    Zed,
}

impl Style {
    pub const ALL: [Style; 3] = [Style::Npp, Style::VsCode, Style::Zed];

    /// From `config.xml`.
    pub fn read(v: &str) -> Style {
        let at = v.trim().parse::<usize>().ok();
        at.and_then(|i| Style::ALL.get(i).copied())
            .unwrap_or_default()
    }

    pub fn name(self) -> &'static str {
        match self {
            Style::Npp => "Notepad++",
            Style::VsCode => "VS Code",
            Style::Zed => "Zed",
        }
    }
}

/// A text being typed into the field of a setting.
struct Edit {
    item: usize,
    text: String,
}

/// The window while it is open.
#[derive(Default)]
pub struct State {
    pub style: Style,
    kept: Kept,
    was_open: bool,
    /// When the pages were last filled and greyed out.
    synced: Option<f64>,
    search: String,
    focus_search: bool,
    /// What the search finds, and for which text; None: look again.
    found: Option<(String, Vec<usize>)>,
    /// Zed's page.
    page: &'static str,
    /// Zed's pages, VS Code's groups that are unfolded in the list.
    unfolded: Vec<&'static str>,
    /// The page of Preferences shown as it is in Notepad++'s look, and the
    /// control on it to point at.
    sub: Option<usize>,
    reveal: Option<Reveal>,
    edit: Option<Edit>,
    /// What was wrong with the value last given to a setting.
    error: Option<(usize, String)>,
    go: Option<Go>,
    /// The setting that flashes, and since when.
    flash: Option<(usize, f64)>,
    /// The heading that is scrolled to.
    at: Option<(&'static str, &'static str)>,
}

/// Where to scroll.
enum Go {
    Top,
    Item(usize),
    Heading(&'static str, &'static str),
}

/// What was asked for in a frame.
enum Act {
    Set(usize, Value),
    Reset(usize),
    /// It opens a page or a window.
    Open(usize),
    Json,
    Copy(String),
}

/// A line of the list of settings.
struct Line {
    kind: Kind,
    height: f32,
}

enum Kind {
    /// A heading and how deep it is. `(a, b)` names it: a page or group and
    /// the section in it.
    Heading(&'static str, &'static str, usize),
    /// `twice`: it is in the list further down too (Commonly Used).
    Setting { item: usize, twice: bool },
}

impl State {
    /// The settings the search text finds, in the order of the table.
    fn found(&mut self, app: &App) -> &[usize] {
        let query = self.search.trim().to_lowercase();
        if self.found.as_ref().is_none_or(|(q, _)| *q != query) {
            let modified = query.contains(MODIFIED);
            let words = query.replace(MODIFIED, " ");
            let all = items::all().iter().enumerate();
            let list = all
                .filter(|(_, i)| finds(i, &words) && (!modified || i.modified(app, &self.kept)))
                .map(|(n, _)| n)
                .collect();
            self.found = Some((query, list));
        }
        self.found.as_ref().map_or(&[], |(_, list)| list)
    }

    /// Something changed that the pages show: looks again on the next frame.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub fn refresh(&mut self) {
        self.synced = None;
    }

    fn searching(&self) -> bool {
        !self.search.trim().is_empty()
    }

    fn unfold(&mut self, name: &'static str) {
        if !self.unfolded.contains(&name) {
            self.unfolded.push(name);
        }
    }

    fn fold(&mut self, name: &str) {
        self.unfolded.retain(|n| *n != name);
    }

    /// Goes to a setting and flashes it.
    pub fn show_item(&mut self, item: usize, now: f64) {
        self.search.clear();
        self.sub = None;
        self.page = items::all()[item].zed_page;
        self.unfold(self.page);
        self.go = Some(Go::Item(item));
        self.flash = Some((item, now));
    }

    /// How bright `item` flashes, 0 to 1.
    fn flashes(&self, item: usize, now: f64) -> f32 {
        match self.flash {
            Some((i, since)) if i == item => {
                if crate::motion::off() {
                    return 0.5;
                }
                (1.0 - (now - since) / FLASH_SECS).clamp(0.0, 1.0) as f32
            }
            _ => 0.0,
        }
    }
}

/// Finds only what was changed, as in VS Code.
const MODIFIED: &str = "@modified";

/// Whether the words typed are in the names a setting has here, in Zed, in
/// VS Code and in Notepad++'s look, or in what it does.
fn finds(i: &Item, words: &str) -> bool {
    if words.trim().is_empty() {
        return true;
    }
    let (path, name) = items::code_label(i.code_id);
    // in the language of the interface, and in English
    let (group, title) = i.code_name();
    let here = crate::native_lang::name;
    let text = format!(
        "{} {} {} {path} {name} {} {} {} {} {} {} {} {} {group} {title} {} {} {}",
        i.zed_page,
        i.zed_section,
        i.zed_title,
        i.code_id,
        i.zed_what,
        i.key.replace('_', " "),
        i.key,
        i.old_name(),
        here(i.zed_page),
        here(i.zed_section),
        i.title(),
        i.zed_says(),
        i.code_says(),
        here(i.old_name()),
    );
    let finds = |text: &str| crate::prefs_window::super_matches(text, words);
    // a page is found by what is only on it, too
    finds(&text)
        || items::only_on_page(i)
            .iter()
            .any(|label| finds(&format!("{text} {label}")))
}

/// Settings > Preferences in the look that was chosen. False: Notepad++'s
/// is, and it is not drawn here.
pub fn show(app: &mut App, ctx: &egui::Context) -> bool {
    if app.prefs_style.style == Style::Npp {
        app.prefs_style.was_open = false;
        return false;
    }
    let now = ctx.input(|i| i.time);
    let st = &mut app.prefs_style;
    if !st.was_open {
        *st = State {
            style: st.style,
            was_open: true,
            page: items::all()[0].zed_page,
            focus_search: true,
            ..Default::default()
        };
        st.unfold(items::all()[0].zed_page);
    }
    if let Some((page, control)) = app.dialogs.preference_asked.take() {
        go_to(&mut app.prefs_style, page, control, now);
    }
    // the values may change elsewhere too: a menu, settings.json
    let st = &mut app.prefs_style;
    if st.synced.is_none_or(|t| !(0.0..1.0).contains(&(now - t))) {
        st.synced = Some(now);
        st.kept.refresh(now);
        if st.search.contains(MODIFIED) {
            st.found = None;
        }
        for page in 0..PREFERENCE_PAGES.len() {
            dialogs::sync_preference_page(app, ctx, page);
        }
    }
    if let Some((_, since)) = app.prefs_style.flash {
        let left = since + FLASH_SECS - now;
        if left <= 0.0 {
            app.prefs_style.flash = None;
        } else if crate::motion::off() {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left + 0.01));
        } else {
            ctx.request_repaint();
        }
    }

    // `app` is read while the window is drawn: its state is on its own
    let style = app.prefs_style.style;
    let mut st = std::mem::take(&mut app.prefs_style);
    app.prefs_style.style = style;
    let native = crate::os_window::native(ctx);
    let look = ctx.global_style();
    let frame = if native {
        egui::Frame::NONE.fill(look.visuals.window_fill)
    } else {
        egui::Frame::window(&look).inner_margin(0.0)
    };
    let screen = ctx.content_rect().size();
    let size = if native {
        vec2(1000.0, 700.0)
    } else {
        vec2(
            (screen.x - 32.0).clamp(300.0, 1000.0),
            (screen.y - 72.0).clamp(300.0, 700.0),
        )
    };
    let mut spec =
        crate::os_window::Spec::new(STYLED, crate::native_lang::title(style.title()), size);
    spec.resizable = true;
    let mut open = true;
    let mut acts = Vec::new();
    let mut drawn = None;
    let (_, shown) = crate::os_window::show(ctx, spec, &mut open, frame, |ui| {
        dialog::apply_dialog_style(ui);
        let rect = ui.available_rect_before_wrap();
        ui.allocate_rect(rect, Sense::hover());
        if crate::prefs_window::took_find_key(ui.ctx())
            || native && crate::prefs_window::take_find_key(ui.ctx())
        {
            st.focus_search = true;
        }
        let sub = match style {
            Style::Zed => zed::show(ui, rect, app, &mut st, &mut acts),
            _ => code::show(ui, rect, app, &mut st, &mut acts),
        };
        if let Some((page, body)) = sub {
            drawn = Some((page, sub_page(ui, body, app, &mut st, page)));
        }
    });
    let mut close = !open;
    if shown.escape {
        // out of the field first, then back from a page, then out of the
        // search
        if st.edit.take().is_none() {
            if st.sub.take().is_some() {
                st.synced = None;
            } else if st.searching() {
                st.search.clear();
            } else {
                close = true;
            }
        }
    } else if close {
        // closed with its button while something was typed
        if let Some(edit) = st.edit.take() {
            controls::commit(edit, app, &st.kept, &mut acts);
        }
    }
    if !acts.is_empty() {
        ctx.request_repaint();
    }
    // what the actions set of `style` stays
    app.prefs_style = st;
    for act in acts {
        done(app, ctx, act);
    }
    if let Some((page, drawn)) = drawn {
        dialogs::after_preference_page(app, ctx, page, drawn);
        dialogs::sync_preference_page(app, ctx, page);
    }
    if close {
        app.dialogs.preferences_open = false;
        app.prefs_style.was_open = false;
    }
    true
}

impl Style {
    fn title(self) -> &'static str {
        match self {
            Style::Npp => "Preferences",
            Style::VsCode | Style::Zed => "Settings",
        }
    }
}

/// Goes to what is on `page` of Notepad++'s look, or to its `control`.
fn go_to(st: &mut State, page: usize, control: Option<String>, now: f64) {
    let title = PREFERENCE_PAGES[page].0;
    let mut all = items::all().iter();
    let item = match &control {
        Some(c) => all.position(|i| i.is_control(title, c)),
        None => all.position(|i| i.page() == Some(title)),
    };
    match item {
        Some(item) => {
            st.show_item(item, now);
        }
        // a button, or a list of more than one setting
        None => {
            st.sub = Some(page);
            st.reveal = control.map(|key| Reveal {
                key,
                since: now,
                scroll: true,
            });
        }
    }
}

/// After a setting was changed, or could not be.
fn changed(app: &mut App, item: usize, r: Result<(), String>) {
    let st = &mut app.prefs_style;
    st.error = r.err().map(|e| (item, e));
    st.kept.forget();
    st.synced = None;
}

fn done(app: &mut App, ctx: &egui::Context, act: Act) {
    match act {
        Act::Set(item, value) => {
            let i = &items::all()[item];
            let r = i.check(&value).and_then(|()| i.set(app, ctx, value));
            let r = r.map_err(|e| {
                let e = crate::native_lang::ui(&e);
                crate::said!("This has to be {e}.")
            });
            changed(app, item, r);
        }
        Act::Reset(item) => {
            let r = items::all()[item].reset(app, ctx);
            app.prefs_style.edit = None;
            changed(app, item, r);
        }
        Act::Open(item) => match items::all()[item].from {
            items::From::Page(page) => {
                app.prefs_style.sub = Some(page);
                app.prefs_style.reveal = None;
            }
            _ => {
                let r = items::all()[item].set(app, ctx, Value::Null);
                app.prefs_style.error = r.err().map(|e| (item, e));
            }
        },
        Act::Json => crate::settings_json::edit_global(app, ctx),
        Act::Copy(text) => ctx.copy_text(text),
    }
}

// ----- what both draw ----------------------------------------------------------

/// The font of the settings, `scale` times the size of dialog text.
fn font(scale: f32) -> FontId {
    let f = dialog::font();
    FontId::new((f.size * scale * 2.0).round() / 2.0, f.family)
}

fn muted(ui: &Ui) -> Color32 {
    ui.visuals()
        .text_color()
        .lerp_to_gamma(ui.visuals().window_fill, 0.3)
}

fn line_colour(ui: &Ui) -> Color32 {
    ui.visuals()
        .window_fill
        .lerp_to_gamma(ui.visuals().text_color(), 0.15)
}

/// A page of Preferences as it is in Notepad++'s look, in `rect`.
fn sub_page(
    ui: &mut Ui,
    rect: Rect,
    app: &mut App,
    st: &mut State,
    page: usize,
) -> dialogs::PageDrawn {
    dialogs::sync_preference_page(app, ui.ctx(), page);
    let preview = dialogs::font_preview(app, ui.ctx(), page);
    let state = app.dialogs.preference_page_mut(PREFERENCE_PAGES[page].0);
    // on a phone: as wide as `rect`, beside the scroll bar
    let narrow = (crate::narrow::phone(ui.ctx()))
        .then(|| ((rect.width() - 12.0).max(200.0) / dialog::DLU_X) as i32);
    let size = vec2(
        (narrow.unwrap_or(PAGE_W_DLU) as f32 * dialog::DLU_X).round(),
        dialogs::preference_page_height(ui.ctx(), page, state, narrow),
    );
    let now = ui.input(|i| i.time);
    if st
        .reveal
        .as_ref()
        .is_some_and(|r| now - r.since > FLASH_SECS)
    {
        st.reveal = None;
    } else if st.reveal.is_some() {
        ui.ctx().request_repaint();
    }
    let mut ui = ui.new_child(UiBuilder::new().max_rect(rect).id_salt(("page", page)));
    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
    let drawn = egui::ScrollArea::both()
        .auto_shrink(false)
        .show(&mut ui, |ui| {
            let (r, _) = ui.allocate_exact_size(size, Sense::hover());
            let drawn = dialogs::draw_preference_page(
                ui,
                r.min,
                page,
                state,
                preview.as_ref(),
                &[],
                st.reveal.as_ref(),
                narrow,
            );
            crate::gpu::page(&mut app.gpu, ui, r.min, page, narrow);
            drawn
        })
        .inner;
    if let Some(r) = &mut st.reveal {
        r.scroll = false;
    }
    drawn
}

/// The list of settings in `rect`: only the lines in sight are drawn, by
/// `draw`. Goes where [`State::go`] says.
fn list(
    ui: &mut Ui,
    rect: Rect,
    salt: &str,
    st: &mut State,
    lines: &[Line],
    mut draw: impl FnMut(&mut Ui, Rect, &Line, &mut State),
) {
    let mut y = 0.0;
    let tops: Vec<f32> = lines
        .iter()
        .map(|l| {
            y += l.height;
            y - l.height
        })
        .collect();
    let height = y;
    let place = |is: &dyn Fn(&Kind) -> bool| lines.iter().position(|l| is(&l.kind));
    let to = match st.go.take() {
        None => None,
        Some(Go::Top) => Some(0.0),
        Some(Go::Item(n)) => {
            place(&|k| matches!(k, Kind::Setting { item, twice: false } if *item == n))
                .map(|i| (tops[i] - rect.height() * 0.25).max(0.0))
        }
        Some(Go::Heading(a, b)) => {
            place(&|k| matches!(k, Kind::Heading(c, d, _) if *c == a && *d == b)).map(|i| tops[i])
        }
    };
    let mut ui = ui.new_child(UiBuilder::new().max_rect(rect).id_salt(salt));
    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
    let mut area = egui::ScrollArea::vertical()
        .id_salt(salt)
        .auto_shrink(false);
    if let Some(to) = to {
        area = area.vertical_scroll_offset(to);
    }
    area.show_viewport(&mut ui, |ui, seen| {
        // the last heading can come to the top too
        ui.set_height(height + 24.0);
        let origin = ui.max_rect().min;
        let width = rect.width() - 12.0;
        let first = tops.partition_point(|t| *t <= seen.min.y + 8.0);
        st.at = lines[..first].iter().rev().find_map(|l| match l.kind {
            Kind::Heading(a, b, _) => Some((a, b)),
            Kind::Setting { .. } => None,
        });
        // some more than is seen, for the Tab key
        for (line, top) in lines.iter().zip(&tops) {
            if top + line.height < seen.min.y - 120.0 || *top > seen.max.y + 120.0 {
                continue;
            }
            let r = Rect::from_min_size(origin + vec2(0.0, *top), vec2(width, line.height));
            draw(ui, r, line, st);
        }
        if lines.is_empty() {
            let r = Rect::from_min_size(origin, vec2(width, 60.0));
            let none = crate::native_lang::ui("No settings found");
            crate::a11y::label(ui, ui.scope_id().with("none"), r, &none);
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                none,
                font(1.1),
                muted(ui),
            );
        }
    });
}

/// The search field in `rect`.
fn search_field(ui: &mut Ui, rect: Rect, st: &mut State, hint: &str) {
    let hint = &*crate::native_lang::ui(hint);
    let id = ui.scope_id().with("search");
    let resp = ui.put(
        rect,
        egui::TextEdit::singleline(&mut st.search)
            .id(id)
            .hint_text(hint)
            .font(font(1.05))
            .align(Align2::LEFT_CENTER)
            .margin(egui::Margin::symmetric(8, 2)),
    );
    crate::a11y::rename(&resp, hint);
    if std::mem::take(&mut st.focus_search) {
        resp.request_focus();
    }
    if resp.changed() {
        st.go = Some(Go::Top);
    }
    if st.searching() {
        // clears it
        let r =
            Rect::from_center_size(pos2(rect.right() - 12.0, rect.center().y), vec2(16.0, 16.0));
        let x = ui.interact(r, id.with("clear"), Sense::click());
        crate::a11y::button(&x, &crate::native_lang::ui("Clear search"));
        cross(ui, r, &x);
        if x.clicked() {
            st.search.clear();
            st.focus_search = true;
            st.go = Some(Go::Top);
        }
    }
}

/// An x, brighter under the pointer.
fn cross(ui: &Ui, r: Rect, resp: &egui::Response) {
    let c = if resp.hovered() || resp.has_focus() {
        ui.visuals().strong_text_color()
    } else {
        muted(ui)
    };
    let s = Stroke::new(1.2, c);
    let m = r.center();
    for d in [vec2(3.5, 3.5), vec2(3.5, -3.5)] {
        ui.painter().line_segment([m - d, m + d], s);
    }
}

/// A piece of text that does something, such as "Edit in settings.json".
fn link(ui: &mut Ui, right: egui::Pos2, text: &str) -> egui::Response {
    let shown = crate::native_lang::ui(text);
    let galley = ui
        .painter()
        .layout_no_wrap(shown.to_string(), font(1.0), Color32::PLACEHOLDER);
    let r = Rect::from_min_max(
        right - vec2(galley.size().x + 16.0, 11.0),
        right + vec2(0.0, 11.0),
    );
    let resp = ui.interact(r, ui.scope_id().with(text), Sense::click());
    crate::a11y::button(&resp, &shown);
    let look = ui.style().interact(&resp);
    let (fill, stroke) = (look.weak_bg_fill, look.bg_stroke);
    ui.painter()
        .rect(r, dialog::RADIUS, fill, stroke, egui::StrokeKind::Inside);
    ui.painter().galley(
        r.center() - galley.size() / 2.0,
        galley,
        ui.visuals().text_color(),
    );
    resp
}

/// The header over a page in Notepad++'s look: what it is under, its name
/// and the way back.
fn crumbs(ui: &mut Ui, rect: Rect, st: &mut State, page: usize) {
    let title = crate::native_lang::title(PREFERENCE_PAGES[page].0);
    let r = Rect::from_center_size(pos2(rect.left() + 11.0, rect.center().y), vec2(22.0, 22.0));
    let back = ui.interact(r, ui.scope_id().with("back"), Sense::click());
    crate::a11y::button(&back, &crate::native_lang::ui("Back"));
    if back.hovered() || back.has_focus() {
        ui.painter()
            .rect_filled(r, dialog::RADIUS, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    let s = Stroke::new(1.5, ui.visuals().text_color());
    let c = r.center() - vec2(1.5, 0.0);
    ui.painter().line_segment([c, c + vec2(4.0, -4.0)], s);
    ui.painter().line_segment([c, c + vec2(4.0, 4.0)], s);
    let over = items::all()
        .iter()
        .find(|i| i.page() == Some(PREFERENCE_PAGES[page].0))
        .map_or("Settings", |i| match st.style {
            Style::VsCode => i.code_group.split('/').next().unwrap_or_default(),
            _ => i.zed_page,
        });
    let over = crate::native_lang::name(over);
    let at = ui.painter().text(
        pos2(r.right() + 8.0, rect.center().y),
        Align2::LEFT_CENTER,
        format!("{over}  ›  "),
        font(1.15),
        muted(ui),
    );
    let at = ui.painter().text(
        at.right_center(),
        Align2::LEFT_CENTER,
        &title,
        font(1.15),
        ui.visuals().strong_text_color(),
    );
    crate::a11y::label(ui, ui.scope_id().with("page-title"), at, &title);
    if back.clicked() {
        st.sub = None;
        st.synced = None;
    }
}

/// A row of the list at the left.
struct Nav<'a> {
    text: &'a str,
    /// How far in it is.
    indent: f32,
    on: bool,
    /// Whether what is under it shows; None: nothing is.
    open: Option<bool>,
    strong: bool,
}

/// Draws it, and says whether it was clicked and whether its arrow was.
fn nav_row(ui: &mut Ui, row: Nav) -> (bool, bool) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
    crate::a11y::item(&resp, row.text, row.on);
    if resp.gained_focus() {
        resp.scroll_to_me(None);
    }
    if row.on {
        let fill = dialog::accent(ui.visuals()).gamma_multiply(0.2);
        ui.painter().rect_filled(r, dialog::RADIUS, fill);
    } else if resp.hovered() || resp.has_focus() {
        let fill = ui.visuals().widgets.hovered.weak_bg_fill;
        ui.painter().rect_filled(r, dialog::RADIUS, fill);
    }
    let mut arrow = false;
    let left = r.left() + 6.0 + row.indent;
    if let Some(open) = row.open {
        let c = pos2(left + 6.0, r.center().y);
        crate::explorer::chevron(ui.painter(), c, open, muted(ui));
        let on_arrow = |p: egui::Pos2| p.x < left + 14.0;
        arrow = resp.clicked() && resp.interact_pointer_pos().is_some_and(on_arrow);
    }
    let colour = if row.on || row.strong {
        ui.visuals().strong_text_color()
    } else {
        muted(ui)
    };
    // a name that is longer than the list is wide ends in "…"
    let at = left + 18.0;
    let text = row.text.to_string();
    let mut job = egui::text::LayoutJob::simple_singleline(text, font(1.05), colour);
    job.wrap = egui::text::TextWrapping::truncate_at_width((r.right() - 4.0 - at).max(0.0));
    let galley = ui.painter().layout_job(job);
    let cut = galley.elided;
    let top = r.center().y - galley.size().y / 2.0;
    ui.painter().galley(pos2(at, top), galley, colour);
    let clicked = resp.clicked();
    if cut {
        resp.on_hover_text(row.text);
    }
    (clicked, arrow)
}

/// What was wrong with the value given to `item`.
fn error_of(st: &State, item: usize) -> Option<&str> {
    let (n, e) = st.error.as_ref()?;
    (*n == item).then_some(e.as_str())
}
