//! What the log viewer draws: the bar of levels, filters and logs, the
//! timeline, the lines, and the Highlight Rules window.
//!
//! The lines are scrolled here rather than by an egui `ScrollArea`, whose
//! offsets in points are too coarse for millions of lines.

use super::*;
use crate::roles::black_or_white;
use crate::scroll_bar::{scroll_bar, BAR};
use crate::scroll_menu::UiExt;
use egui::text::{CCursor, LayoutJob, TextFormat};
use egui::{pos2, vec2, Color32, FontId, Rect, RichText, Sense, Stroke, Ui};
use nex_log::rules::colours;

/// The most characters of a line that are drawn (all are searched, and
/// copied).
const MAX_DRAWN: usize = 5_000;

fn rgb(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

fn is_dark(c: Color32) -> bool {
    299 * c.r() as u32 + 587 * c.g() as u32 + 114 * c.b() as u32 <= 140_000
}

/// The colour of a level on a dark or a light background.
fn level_colour(level: Level, dark: bool) -> Color32 {
    if crate::roles::high() {
        let r = crate::roles::roles_on(dark);
        return match level {
            Level::Fatal | Level::Error => r.bad,
            Level::Warn => r.warn,
            Level::Info => r.changed,
            Level::Debug => r.good,
            Level::Trace | Level::None => r.neutral,
        };
    }
    rgb(match (level, dark) {
        (Level::Fatal, true) => 0xFF7AC6,
        (Level::Fatal, false) => 0xA8006D,
        (Level::Error, true) => 0xFF7B72,
        (Level::Error, false) => 0xC62828,
        (Level::Warn, true) => 0xF2C14E,
        (Level::Warn, false) => 0x8F5B00,
        (Level::Info, true) => 0x6CB6FF,
        (Level::Info, false) => 0x0B5CAD,
        (Level::Debug, true) => 0x8BC48B,
        (Level::Debug, false) => 0x3F7A3F,
        (Level::Trace, true) => 0xA0A0A0,
        (Level::Trace, false) => 0x707070,
        (Level::None, true) => 0x909090,
        (Level::None, false) => 0x808080,
    })
}

/// The colours that tell merged logs apart.
fn source_colour(s: usize, dark: bool) -> Color32 {
    if crate::roles::high() {
        let lanes = &crate::roles::roles_on(dark).lanes;
        return lanes[s % lanes.len()];
    }
    const ON_DARK: [u32; 6] = [0x4FC3F7, 0xFFB74D, 0xAED581, 0xBA9BE8, 0xF48FB1, 0x4DD0C1];
    const ON_LIGHT: [u32; 6] = [0x0277BD, 0xB85C00, 0x4B7F1A, 0x6A3FB5, 0xB0305F, 0x00796B];
    rgb(if dark { ON_DARK } else { ON_LIGHT }[s % 6])
}

/// `12,345`.
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn shortened(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        format!("{}…", text.chars().take(max - 1).collect::<String>())
    }
}

/// What the bar and the menus ask for that needs the whole app.
enum Ask {
    Command(i32),
    AddTab(usize),
    Older(usize),
    Rule(String),
    Note(String),
}

/// Draws tab `index`'s log in place of its editor.
pub fn show(app: &mut App, ui: &mut Ui, index: usize) {
    let tab_id = app.tabs[index].id;
    let Some(mut view) = app.logs.views.remove(&tab_id) else {
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    if !view.wake_soon(ui.ctx()) {
        let full = ui.available_rect_before_wrap();
        ui.allocate_rect(full, Sense::hover());
        ui.painter().rect_filled(full, 0.0, app.theme.bg);
        ui.painter().text(
            full.center(),
            egui::Align2::CENTER_CENTER,
            "Opening the log…",
            FontId::proportional(14.0),
            app.theme.dim_text,
        );
        app.logs.views.insert(tab_id, view);
        return;
    }
    let is_active = active_doc(app) == index;
    let active_tab = app.active.min(app.tabs.len() - 1);
    let take_focus = is_active && std::mem::take(&mut app.tabs[active_tab].view.focus);
    let focus_id = egui::Id::unique(("log_view", tab_id));
    if take_focus {
        ui.memory_mut(|m| m.request_focus(focus_id));
    }
    let mut asks = Vec::new();
    let zone = zone() * parse::SECOND;
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    ui.painter().rect_filled(full, 0.0, app.theme.bg);

    let mut bar = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("log_bar", tab_id))
            .max_rect(full.shrink2(vec2(8.0, 4.0))),
    );
    bar.set_clip_rect(full.intersect(ui.clip_rect()));
    header(app, &mut bar, &mut view, tab_id, zone, focus_id, &mut asks);
    let mut y = bar.min_rect().bottom() + 4.0;
    if app.logs.settings.timeline && view.timeline.is_some() {
        let strip = Rect::from_min_max(pos2(full.left(), y), pos2(full.right(), y + 34.0));
        timeline(app, ui, &mut view, strip, zone);
        y = strip.bottom();
    }
    ui.painter()
        .hline(full.x_range(), y, Stroke::new(1.0, app.theme.line));
    let area = Rect::from_min_max(pos2(full.left(), y + 1.0), full.max);
    if area.height() > 20.0 {
        rows(app, ui, &mut view, area, focus_id, &mut asks);
    }
    view.apply_view();
    update_timeline(ui.ctx(), &mut view, full.width());
    app.logs.views.insert(tab_id, view);

    for ask in asks {
        match ask {
            Ask::Command(id) => {
                if !is_active {
                    app.activate(index);
                }
                app.pending_commands.push(id);
            }
            Ask::AddTab(i) => add_tab(app, ui.ctx(), tab_id, i),
            Ask::Older(s) => {
                if let Some(v) = app.logs.views.get_mut(&tab_id) {
                    load_older(v, ui.ctx(), s);
                }
            }
            Ask::Rule(text) => {
                let used = app.logs.settings.rules.len();
                app.logs.settings.rules.push(Highlight {
                    pattern: Pattern::new(&text, false, false),
                    enabled: true,
                    whole_line: false,
                    colour: RULE_COLOURS[used % RULE_COLOURS.len()],
                });
                save_settings(app, ui.ctx());
            }
            Ask::Note(n) => app.notify(ui.ctx(), n),
        }
    }
}

/// A small toggle of a search option.
fn option(ui: &mut Ui, on: &mut bool, label: &str, tip: &str) {
    let r = ui.selectable_label(*on, label).on_hover_text(tip);
    crate::a11y::rename(&r, tip);
    if r.clicked() {
        *on = !*on;
    }
}

#[allow(clippy::too_many_arguments)]
fn header(
    app: &App,
    ui: &mut Ui,
    view: &mut View,
    tab_id: u64,
    zone: i64,
    focus_id: egui::Id,
    asks: &mut Vec<Ask>,
) {
    let t = &app.theme;
    let dark = is_dark(t.bg);
    ui.spacing_mut().item_spacing.y = 4.0;

    // ----- the levels, the filter, and back to the text -----
    ui.horizontal_wrapped(|ui| {
        let counts = view.merged.counts();
        for level in Level::ALL {
            let i = level as usize;
            if counts[i] == 0 && view.levels[i] {
                continue;
            }
            let on = view.levels[i];
            let mut text = RichText::new(format!("{} {}", level.name(), thousands(counts[i])));
            text = if on {
                text.color(level_colour(level, dark))
            } else {
                text.color(t.disabled_text).strikethrough()
            };
            let r = ui
                .add(egui::Button::new(text).selected(false).frame(true))
                .on_hover_text(crate::shortcuts::shown(
                    "Click to show or hide this level, Ctrl+click to show it alone",
                ));
            r.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, level.name())
            });
            if r.clicked() {
                if ui.input(|i| i.modifiers.command) {
                    let alone = on && view.levels.iter().filter(|l| **l).count() == 1;
                    view.levels = [alone; 7];
                    view.levels[i] = true;
                } else {
                    view.levels[i] = !on;
                }
            }
        }
        if view.merged.total() > 0 {
            ui.separator();
        }

        let pattern = Pattern::new(&view.typed, view.regex, view.match_case);
        let filter_id = egui::Id::unique(("log_filter", tab_id));
        let mut edit = egui::TextEdit::singleline(&mut view.typed)
            .id(filter_id)
            .desired_width(180.0)
            .hint_text("Filter lines");
        if pattern.error().is_some() {
            edit = edit.text_color(t.error);
        }
        let mut r = ui.add(edit);
        if let Some(e) = pattern.error() {
            r = r.on_hover_text(e);
        }
        let entered = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        option(ui, &mut view.match_case, "Aa", "Match case");
        option(ui, &mut view.regex, ".*", "Regular expression");
        let usable = !pattern.is_empty() && pattern.error().is_none();
        let keep = ui
            .add_enabled(usable, egui::Button::new("Keep"))
            .on_hover_text(
                "Keep this filter (Enter). Lines that match any of the kept filters are shown",
            )
            .clicked();
        let hide = ui
            .add_enabled(usable, egui::Button::new("Hide"))
            .on_hover_text("Hide the lines that match instead")
            .clicked();
        if usable && (keep || hide || entered) {
            view.keep_filter(pattern, hide);
            view.typed.clear();
        }
        ui.separator();

        let mut follow = view.follow;
        let can = view
            .feeds
            .iter()
            .any(|f| !matches!(f.origin, Origin::Text { .. }));
        if can
            && ui
                .checkbox(&mut follow, "Follow")
                .on_hover_text("View > Monitoring (tail -f): show new lines as they are written")
                .clicked()
        {
            asks.push(Ask::Command(crate::resources::cmd::IDM_VIEW_MONITORING));
        }
        if ui
            .button("Open as Text")
            .on_hover_text("View > Log Viewer: back to the editor, at the selected line")
            .clicked()
        {
            asks.push(Ask::Command(CMD_LOG_VIEWER));
        }
    });

    // ----- the logs, going to a time, finding, and how much is shown -----
    ui.horizontal_wrapped(|ui| {
        let mut remove = None;
        let several = view.feeds.len() > 1;
        for s in 0..view.feeds.len() {
            let hidden = view.merged.sources[s].hidden;
            let mut name = RichText::new(shortened(&view.feeds[s].name, 32));
            if hidden {
                name = name.color(t.disabled_text).strikethrough();
            } else if several {
                name = name.color(source_colour(s, dark)).strong();
            }
            if view.feeds[s].missing.is_some() {
                name = name.color(t.error);
            }
            let r = ui
                .scroll_menu_button(name, |ui| {
                    source_menu(ui, view, s, several, &mut remove, asks);
                })
                .response;
            let f = &view.feeds[s];
            r.on_hover_ui(|ui| {
                match &f.path {
                    Some(p) => ui.label(p.display().to_string()),
                    None => ui.label(&f.name),
                };
                if let Some(why) = &f.missing {
                    ui.label(format!("Waiting for the file: {why}"));
                }
                if f.skipped > 0 {
                    ui.label(format!(
                        "Only the end is shown: {} before it were left out",
                        crate::image_view::file_size(f.skipped as usize)
                    ));
                }
            });
        }
        if let Some(s) = remove {
            view.remove(s);
        }
        ui.scroll_menu_button("Add Log", |ui| add_menu(app, ui, view, asks));
        ui.separator();

        let goto_id = egui::Id::unique(("log_goto", tab_id));
        let r = ui
            .add(
                egui::TextEdit::singleline(&mut view.goto)
                    .id(goto_id)
                    .desired_width(120.0)
                    .hint_text("Go to: 15:30, +5m"),
            )
            .on_hover_text(crate::shortcuts::shown(
                "A time (15:30), a date and time, a step (+5m, -1h), or a line number (Ctrl+G)",
            ));
        if std::mem::take(&mut view.focus_goto) {
            r.request_focus();
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            match view.go_to(zone / parse::SECOND) {
                Ok(()) => ui.memory_mut(|m| m.request_focus(focus_id)),
                Err(e) => asks.push(Ask::Note(e)),
            }
        }
        let find_id = egui::Id::unique(("log_find", tab_id));
        let r = ui.add(
            egui::TextEdit::singleline(&mut view.find)
                .id(find_id)
                .desired_width(120.0)
                .hint_text("Find"),
        );
        if std::mem::take(&mut view.focus_find) {
            r.request_focus();
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let back = ui.input(|i| i.modifiers.shift);
            asks.push(Ask::Command(if back {
                CMD_FIND_PREV
            } else {
                CMD_FIND_NEXT
            }));
            ui.memory_mut(|m| m.request_focus(find_id));
        }
        for (label, tip, id) in [
            ("▲", "Find Previous (Shift+F3)", CMD_FIND_PREV),
            ("▼", "Find Next (F3)", CMD_FIND_NEXT),
        ] {
            let r = ui.small_button(label).on_hover_text(tip);
            crate::a11y::rename(&r, tip);
            if r.clicked() {
                asks.push(Ask::Command(id));
            }
        }
        ui.separator();
        for (label, tip, id) in [
            ("▲ Error", "Previous Error", CMD_PREV_ERROR),
            ("▼ Error", "Next Error", CMD_NEXT_ERROR),
        ] {
            let r = ui.small_button(label).on_hover_text(tip);
            crate::a11y::rename(&r, tip);
            if r.clicked() {
                asks.push(Ask::Command(id));
            }
        }
        ui.separator();
        if ui
            .button("Highlight...")
            .on_hover_text("Rules that colour text or whole lines")
            .clicked()
        {
            asks.push(Ask::Command(CMD_HIGHLIGHT_RULES));
        }
        let (shown, total) = (view.merged.visible().len(), view.merged.total());
        let part = view.merged.progress();
        ui.weak(if view.feeds.iter().any(|f| f.loading) {
            crate::native_lang::ui("Reading…").into_owned()
        } else if part < 1.0 {
            crate::said!("Filtering… {:.0}%", part * 100.0)
        } else if shown < total {
            crate::said!("{} of {} lines", thousands(shown), thousands(total))
        } else {
            crate::said!("{} lines", thousands(total))
        });
    });

    // ----- the filters that are kept -----
    if view.filters.is_empty() && view.from.is_none() && view.until.is_none() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        let mut gone = None;
        for (i, f) in view.filters.iter_mut().enumerate() {
            let what = if f.exclude { "Hide" } else { "Show" };
            let mut text = RichText::new(format!("{what}: {}", shortened(&f.pattern.text, 40)));
            if !f.enabled {
                text = text.color(t.disabled_text).strikethrough();
            }
            let r = ui
                .selectable_label(f.enabled, text)
                .on_hover_text("Click to turn this filter off or on");
            if r.clicked() {
                f.enabled = !f.enabled;
            }
            let r = ui.small_button("✕").on_hover_text("Remove this filter");
            crate::a11y::rename(&r, &crate::said!("Remove filter {}", f.pattern.text));
            if r.clicked() {
                gone = Some(i);
            }
        }
        if let Some(i) = gone {
            view.filters.remove(i);
        }
        for (name, time) in [("From", &mut view.from), ("Until", &mut view.until)] {
            if let Some(at) = *time {
                ui.label(format!("{name} {}", parse::format_time(at + zone)));
                let r = ui.small_button("✕").on_hover_text("Remove this limit");
                crate::a11y::rename(&r, &crate::said!("Remove {name}"));
                if r.clicked() {
                    *time = None;
                }
            }
        }
        if ui.button("Clear Filters").clicked() {
            view.clear_filters();
        }
    });
}

/// The menu of one log.
fn source_menu(
    ui: &mut Ui,
    view: &mut View,
    s: usize,
    several: bool,
    remove: &mut Option<usize>,
    asks: &mut Vec<Ask>,
) {
    let mut shown = !view.merged.sources[s].hidden;
    if several && ui.checkbox(&mut shown, "Show").clicked() {
        view.merged.set_hidden(s, !shown);
    }
    let f = &mut view.feeds[s];
    let label = match f.older.len() {
        0 => crate::native_lang::ui("No Older Files").into_owned(),
        1 => crate::native_lang::ui("Load Older File").into_owned(),
        n => format!("Load {n} Older Files"),
    };
    let names: Vec<String> = f
        .older
        .iter()
        .filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
        .collect();
    if ui
        .add_enabled(
            !f.older.is_empty() && !f.with_older,
            egui::Button::new(label),
        )
        .on_hover_text(names.join("\n"))
        .clicked()
    {
        asks.push(Ask::Older(s));
        ui.close();
    }
    ui.horizontal(|ui| {
        ui.label("Shift times by:");
        let r = ui
            .add(
                egui::TextEdit::singleline(&mut f.shift)
                    .desired_width(70.0)
                    .hint_text("+1h, -30s"),
            )
            .on_hover_text("For a clock that is wrong, or a time zone the log does not say");
        if r.changed() {
            let shift = match parse::parse_goto(&f.shift, 0) {
                Some(Goto::Relative(d)) => Some(d),
                _ if f.shift.trim().is_empty() => Some(0),
                _ => None,
            };
            if let Some(d) = shift {
                view.merged.set_shift(s, d);
            }
        }
    });
    if several && ui.button("Remove from View").clicked() {
        *remove = Some(s);
        ui.close();
    }
}

/// Add Log: files, or the other open documents.
fn add_menu(app: &App, ui: &mut Ui, view: &View, asks: &mut Vec<Ask>) {
    if !crate::platform::IS_WEB {
        if ui.button("Choose Files...").clicked() {
            asks.push(Ask::Command(CMD_ADD_LOGS));
            ui.close();
        }
        ui.separator();
    }
    let mut any = false;
    for (i, tab) in app.tabs.iter().enumerate().take(200) {
        let there = view.feeds.iter().any(|f| {
            f.path.is_some() && f.path == tab.doc.path
                || matches!(f.origin, Origin::Text { tab: id, .. } if id == tab.id)
        });
        if there || tab.split.shadow {
            continue;
        }
        any = true;
        if ui
            .button(tab.name())
            .on_hover_text(tab.full_name())
            .clicked()
        {
            asks.push(Ask::AddTab(i));
            ui.close();
        }
    }
    if !any {
        ui.add_enabled(false, egui::Button::new("No other document is open"));
    }
}

// ----- the timeline ---------------------------------------------------------------

/// Counts the entries over time again when the lines changed, four times a
/// second at most.
fn update_timeline(ctx: &egui::Context, view: &mut View, width: f32) {
    let n = ((width / 5.0) as usize).clamp(20, 600);
    let key = (view.merged.revision(), n);
    if view.timeline_of == key || view.merged.progress() < 1.0 {
        return;
    }
    let now = ctx.input(|i| i.time);
    if now < view.timeline_next {
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
        return;
    }
    let had = view.timeline.is_some();
    view.timeline = view.merged.timeline(n);
    view.timeline_of = key;
    view.timeline_next = now + 0.25;
    if had || view.timeline.is_some() {
        ctx.request_repaint();
    }
}

/// How high each level is in a bar of the timeline, `full` being the height
/// of the bar with the most entries, `highest`. Together they are as high as
/// the bar has entries. A few warnings or errors among many other entries
/// are still seen: what they need for it is taken from the others and not
/// added, or a bar with fewer entries could be the higher one.
fn bar_heights(bar: &[u32; 7], highest: u32, full: f32) -> [f32; 7] {
    const LEAST: f32 = 2.0;
    let mut out = [0.0; 7];
    let total: u32 = bar.iter().sum();
    if total == 0 {
        return out;
    }
    let all = (total as f32 / highest.max(1) as f32 * full).max(LEAST);
    let severe = |i: usize| i >= Level::Warn as usize && bar[i] > 0;
    let least = LEAST.min(all / (0..7).filter(|i| severe(*i)).count().max(1) as f32);
    let mut raised = [false; 7];
    loop {
        // what is not raised shares the rest
        let rest = all - least * raised.iter().filter(|r| **r).count() as f32;
        let entries: u32 = (0..7).filter(|i| !raised[*i]).map(|i| bar[i]).sum();
        for i in 0..7 {
            out[i] = if raised[i] {
                least
            } else {
                rest * bar[i] as f32 / entries.max(1) as f32
            };
        }
        let low = |i: &usize| severe(*i) && !raised[*i] && out[*i] < least - 0.001;
        match (0..7).find(low) {
            Some(i) => raised[i] = true,
            None => return out,
        }
    }
}

fn timeline(app: &App, ui: &mut Ui, view: &mut View, rect: Rect, zone: i64) {
    let Some(tl) = view.timeline.take() else {
        return;
    };
    let t = &app.theme;
    let dark = is_dark(t.bg);
    let resp = ui
        .interact(
            rect,
            ui.scope_id().with("log_timeline"),
            Sense::click_and_drag(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    crate::a11y::button(
        &resp,
        "Timeline: click to go to a time, drag to show only a part",
    );
    let inner = rect.shrink2(vec2(8.0, 3.0));
    let p = ui.painter_at(rect);
    let n = tl.bars.len();
    let w = inner.width() / n as f32;
    let span = (tl.last - tl.first) as f64;
    let x_of = |time: i64| {
        inner.left() + ((time - tl.first) as f64 / span).clamp(0.0, 1.0) as f32 * inner.width()
    };
    let time_at = |x: f32| {
        let part = ((x - inner.left()) / inner.width()).clamp(0.0, 1.0) as f64;
        tl.first + (part * span) as i64
    };
    // the part on screen
    let rows = view.merged.visible();
    if !rows.is_empty() {
        let first = (view.top as usize).min(rows.len() - 1);
        let last = (first + view.page).min(rows.len() - 1);
        if let (Some(a), Some(b)) = (view.merged.time(rows[first]), view.merged.time(rows[last])) {
            let (a, b) = (x_of(a), x_of(b));
            p.rect_filled(
                Rect::from_min_max(
                    pos2(a - 1.0, rect.top()),
                    pos2(b.max(a) + 1.0, rect.bottom()),
                ),
                0.0,
                t.hot_bg,
            );
        }
    }
    let highest = tl
        .bars
        .iter()
        .map(|b| b.iter().sum::<u32>())
        .max()
        .unwrap_or(1)
        .max(1);
    for (i, bar) in tl.bars.iter().enumerate() {
        let x = inner.left() + i as f32 * w;
        let mut y = inner.bottom();
        let heights = bar_heights(bar, highest, inner.height());
        // the errors at the bottom, where they are seen
        for level in Level::ALL {
            let h = heights[level as usize];
            if h <= 0.0 {
                continue;
            }
            let mut c = level_colour(level, dark);
            if level < Level::Warn {
                c = c.gamma_multiply(0.55);
            }
            let top = (y - h).max(inner.top());
            p.rect_filled(
                Rect::from_min_max(pos2(x, top), pos2(x + (w - 1.0).max(1.0), y)),
                0.0,
                c,
            );
            y = top;
        }
    }
    let pointer = resp.interact_pointer_pos().or_else(|| resp.hover_pos());
    if resp.drag_started() {
        let origin = ui.input(|i| i.pointer.press_origin());
        view.timeline_from = origin.map(|o| time_at(o.x));
    }
    if let (Some(from), Some(at)) = (view.timeline_from, pointer) {
        let to = time_at(at.x);
        let (a, b) = (from.min(to), from.max(to));
        p.rect_filled(
            Rect::from_min_max(pos2(x_of(a), rect.top()), pos2(x_of(b), rect.bottom())),
            0.0,
            t.selection.gamma_multiply(0.5),
        );
        if resp.drag_stopped() && a < b {
            view.from = Some(a);
            view.until = Some(b);
        }
    }
    if resp.drag_stopped() {
        view.timeline_from = None;
    }
    if let Some(at) = pointer {
        let i = (((at.x - inner.left()) / w).max(0.0) as usize).min(n - 1);
        p.vline(at.x, rect.y_range(), Stroke::new(1.0, t.dim_text));
        if resp.clicked() {
            view.go_to_time(time_at(at.x));
        }
        let bar = tl.bars[i];
        resp.on_hover_ui_at_pointer(|ui| {
            let begins = tl.first + (i as f64 / n as f64 * span) as i64;
            ui.label(parse::format_time(begins + zone));
            let total = bar.iter().sum::<u32>();
            ui.label(format!(
                "{} {}",
                thousands(total as usize),
                if total == 1 { "entry" } else { "entries" }
            ));
            for level in Level::ALL {
                if bar[level as usize] > 0 {
                    ui.colored_label(
                        level_colour(level, dark),
                        format!(
                            "{} {}",
                            level.name(),
                            thousands(bar[level as usize] as usize)
                        ),
                    );
                }
            }
            ui.weak("Click to go there, drag to show only a part");
        });
    }
    view.timeline = Some(tl);
}

// ----- the lines --------------------------------------------------------------------

/// A row's text, laid out with the colours of its level, the highlight
/// rules and what is looked for. Returns the backgrounds as well: character
/// ranges and their colours, and that of the whole line.
type Backgrounds = (Option<Color32>, Vec<(usize, usize, Color32)>);

fn row_job(
    text: &str,
    fg: Color32,
    font: &FontId,
    rules: &[Highlight],
    find: &Pattern,
    found: Color32,
) -> (LayoutJob, Backgrounds) {
    let (whole, mut parts) = colours(rules, text);
    // what is looked for is seen above the rules
    for (a, b) in find.find_all(text) {
        parts.retain(|p| p.1 <= a || b <= p.0);
        let c = (found.r() as u32) << 16 | (found.g() as u32) << 8 | found.b() as u32;
        parts.push((a, b, c));
    }
    parts.sort_unstable();
    let whole = whole.map(rgb);
    let fg = whole.map_or(fg, black_or_white);
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let mut put = |s: &str, c: Color32| {
        if !s.is_empty() {
            job.append(s, 0.0, TextFormat::simple(font.clone(), c));
        }
    };
    let mut at = 0;
    let mut col = 0;
    let mut spans = Vec::with_capacity(parts.len());
    for (a, b, c) in parts {
        let c = rgb(c);
        put(&text[at..a], fg);
        put(&text[a..b], black_or_white(c));
        col += text[at..a].chars().count();
        let end = col + text[a..b].chars().count();
        spans.push((col, end, c));
        col = end;
        at = b;
    }
    put(&text[at..], fg);
    (job, (whole, spans))
}

fn rows(
    app: &App,
    ui: &mut Ui,
    view: &mut View,
    full: Rect,
    focus_id: egui::Id,
    asks: &mut Vec<Ask>,
) {
    let t = &app.theme;
    let colors = &app.settings.colors;
    let dark = is_dark(colors.bg);
    let font = FontId::monospace(app.settings.font_size.max(6.0));
    let (cw, rh) = ui.fonts_mut(|f| (f.glyph_width(&font, '0'), f.row_height(&font)));
    let rh = rh.ceil() + 2.0;

    // the bar below is there when a line is wider than the window
    let below = if view.wide { BAR } else { 0.0 };
    let area = Rect::from_min_max(full.min, full.max - vec2(BAR, below));
    let len = view.merged.visible().len();
    let page = (area.height() / rh) as f64;
    view.page = (page as usize).max(1);
    let max_top = (len as f64 - page).max(0.0);
    let working = view.merged.progress() < 1.0;

    // ----- the keyboard -----
    let resp = ui.interact(area, focus_id, Sense::click_and_drag());
    if resp.clicked() || resp.drag_started() || resp.secondary_clicked() {
        resp.request_focus();
    }
    if resp.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                focus_id,
                egui::EventFilter {
                    tab: false,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: false,
                },
            )
        });
        keys(ui, view, cw, asks);
    }

    // ----- where the view is -----
    if view.at_end {
        view.top = max_top;
        view.top_line = None;
    } else if let Some(line) = view.top_line {
        // the line stays where it is while others come and go around it;
        // while a filter is applied, until it is reached
        let row = view.merged.row_of(line);
        if !working || row < len {
            view.top = row as f64 + view.top.fract();
        }
    }
    let mut moved = false;
    if let Some(to) = view.reveal {
        let row = view.merged.row_of(to.id);
        if !working || row < len {
            view.reveal = None;
            let row = row as f64;
            if row < view.top.ceil() || row + 1.0 > view.top + page {
                view.top = (row - (page / 2.0).floor()).floor();
            }
            let x = to.col as f32 * cw;
            let width = area.width() - 12.0 * cw;
            if x < view.x || x > view.x + width {
                view.x = (x - width / 2.0).max(0.0);
            }
            moved = true;
        }
    }
    if ui.rect_contains_pointer(full) {
        let d = crate::autoscroll::wheel(ui, true);
        if d.y != 0.0 {
            view.top -= (d.y / rh) as f64;
            moved = true;
        }
        view.x -= d.x;
    }
    // a selection dragged past the edge scrolls
    let pointer = resp.interact_pointer_pos();
    if let Some(p) = pointer.filter(|_| resp.dragged_by(egui::PointerButton::Primary)) {
        let beyond = if p.y < area.top() {
            p.y - area.top()
        } else {
            (p.y - area.bottom()).max(0.0)
        };
        if beyond != 0.0 {
            view.top += (beyond / rh * 0.3) as f64;
            moved = true;
            ui.ctx().request_repaint();
        }
    }
    // the scroll bars
    let v = Rect::from_min_max(
        pos2(area.right(), area.top()),
        pos2(full.right(), area.bottom()),
    );
    if let Some(top) = scroll_bar(ui, t, v, true, view.top, page, len as f64) {
        view.top = top;
        moved = true;
    }
    let h = Rect::from_min_max(
        pos2(area.left(), area.bottom()),
        pos2(area.right(), full.bottom()),
    );

    let was_end = view.at_end;
    if moved {
        view.top = view.top.clamp(0.0, max_top);
        view.at_end = view.top >= max_top - 0.01;
    }
    view.top = view.top.clamp(0.0, max_top);
    if was_end && !view.at_end || view.at_end {
        view.rows_seen = len;
    }

    // ----- the margin: line numbers, and the logs' names -----
    let several = view.feeds.len() > 1;
    let digits = view
        .merged
        .sources
        .iter()
        .map(|s| s.len().max(1).ilog10() as usize + 1)
        .max()
        .unwrap_or(1)
        .max(4);
    let name_chars = if several {
        view.feeds
            .iter()
            .map(|f| f.name.chars().count())
            .max()
            .unwrap_or(0)
            .min(16)
    } else {
        0
    };
    let margin = (digits + 1 + if several { name_chars + 1 } else { 0 }) as f32 * cw + 8.0;
    let text_x = area.left() + margin + 6.0;
    let content = Rect::from_min_max(pos2(area.left() + margin, area.top()), area.max);
    let widest = view.widest + 4.0 * cw;
    if let Some(x) = scroll_bar(
        ui,
        t,
        h,
        false,
        view.x as f64,
        content.width() as f64,
        widest as f64,
    ) {
        view.x = x as f32;
    }
    view.x = view.x.clamp(0.0, (widest - content.width()).max(0.0));
    view.wide = widest > content.width();

    let p = ui.painter_at(area);
    p.rect_filled(area, 0.0, colors.bg);
    p.rect_filled(
        Rect::from_min_max(area.min, pos2(area.left() + margin, area.bottom())),
        0.0,
        colors.margin_bg,
    );
    let first = view.top.floor() as usize;
    let y0 = area.top() - (view.top.fract() as f32) * rh;
    let last = (first + view.page + 2).min(len);
    if !view.at_end {
        view.top_line = view.merged.visible().get(first).copied();
    }

    if len == 0 {
        let text = if view.feeds.iter().any(|f| f.loading) || working {
            crate::native_lang::ui("Reading…").into_owned()
        } else if let Some(why) = view.feeds.iter().find_map(|f| f.missing.as_ref()) {
            format!("Waiting for the file: {why}")
        } else if view.merged.total() > 0 {
            "The filters hide every line".to_string()
        } else {
            "The log is empty".to_string()
        };
        p.text(
            area.center(),
            egui::Align2::CENTER_CENTER,
            text,
            FontId::proportional(14.0),
            t.dim_text,
        );
    }

    let selection = view.selection();
    let find = Pattern::new(&view.find, false, false);
    let found = if dark { rgb(0xF6A821) } else { rgb(0xFFC94D) };
    let caret_row = view.caret.and_then(|c| view.merged.row_of_shown(c.id));
    let mut galleys = Vec::with_capacity(last.saturating_sub(first));
    let mut spoken = Vec::new();
    let text_p = p.with_clip_rect(content.intersect(p.clip_rect()));
    for row in first..last {
        let id = view.merged.visible()[row];
        let y = y0 + (row - first) as f32 * rh;
        let line = Rect::from_min_size(pos2(content.left(), y), vec2(content.width(), rh));
        let level = view.merged.level(id);
        let tint = level_colour(level, dark);
        let all = view.merged.text(id);
        let cut = byte_at(all, MAX_DRAWN);
        let fg = match level {
            Level::Fatal | Level::Error | Level::Warn => tint,
            Level::Debug | Level::Trace => colors.fg.gamma_multiply(0.7),
            Level::Info | Level::None => colors.fg,
        };
        let (mut job, (whole, spans)) = row_job(
            &all[..cut],
            fg,
            &font,
            &app.logs.settings.rules,
            &find,
            found,
        );
        if cut < all.len() {
            job.append(
                &format!(" … {} more", thousands(all[cut..].chars().count())),
                0.0,
                TextFormat::simple(font.clone(), t.dim_text),
            );
        }
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        view.widest = view.widest.max(galley.size().x);
        let x0 = text_x - view.x;
        let x_of = |col: usize| x0 + galley.pos_from_cursor(CCursor::new(col)).min.x;
        if let Some(c) = whole {
            text_p.rect_filled(line, 0.0, c);
        } else if caret_row == Some(row) {
            text_p.rect_filled(line, 0.0, colors.current_line);
        } else if level == Level::Fatal {
            text_p.rect_filled(line, 0.0, tint.gamma_multiply(0.15));
        }
        if let Some((a, b)) = selection {
            if (a.0..=b.0).contains(&row) {
                let from = if row == a.0 { x_of(a.1) } else { x0 };
                let to = if row == b.0 {
                    x_of(b.1)
                } else {
                    x0 + galley.size().x + cw
                };
                text_p.rect_filled(
                    Rect::from_min_max(pos2(from, y), pos2(to, y + rh)),
                    0.0,
                    // over a highlighted line too
                    colors
                        .selection
                        .gamma_multiply(if whole.is_some() { 0.6 } else { 1.0 }),
                );
            }
        }
        for (a, b, c) in spans {
            text_p.rect_filled(
                Rect::from_min_max(pos2(x_of(a), y), pos2(x_of(b), y + rh)),
                2.0,
                c,
            );
        }
        // a match that was found is selected: seen by its frame
        if let Some((a, b)) = selection.filter(|(a, b)| a.0 == b.0 && a.0 == row) {
            text_p.rect_stroke(
                Rect::from_min_max(pos2(x_of(a.1), y), pos2(x_of(b.1), y + rh)),
                2.0,
                Stroke::new(1.5, colors.caret),
                egui::StrokeKind::Outside,
            );
        }
        text_p.galley(pos2(x0, y + 1.0), galley.clone(), fg);
        // the margin
        let s = id.source as usize;
        if several {
            p.text(
                pos2(area.left() + 6.0, y + 1.0),
                egui::Align2::LEFT_TOP,
                shortened(&view.feeds[s].name, name_chars.max(2)),
                font.clone(),
                source_colour(s, is_dark(colors.margin_bg)),
            );
        }
        p.text(
            pos2(area.left() + margin - cw, y + 1.0),
            egui::Align2::RIGHT_TOP,
            (id.line + 1).to_string(),
            font.clone(),
            colors.margin_fg,
        );
        if level != Level::None {
            p.rect_filled(
                Rect::from_min_size(pos2(area.left() + margin - 3.0, y), vec2(3.0, rh)),
                0.0,
                tint,
            );
        }
        // where a new file began
        if view.feeds[s].marks.contains(&id.line) {
            p.hline(area.x_range(), y, Stroke::new(1.5, t.accent));
            let label = ui.painter().layout_no_wrap(
                crate::said!("{}: new file", view.feeds[s].name),
                FontId::proportional(11.0),
                black_or_white(t.accent),
            );
            let at = Rect::from_min_size(
                pos2(area.right() - label.size().x - 12.0, y),
                label.size() + vec2(8.0, 2.0),
            );
            p.rect_filled(at, 2.0, t.accent);
            p.galley(at.min + vec2(4.0, 1.0), label, black_or_white(t.accent));
        }
        spoken.push(all[..cut].to_string());
        galleys.push((row, id, galley));
    }
    if let Some(c) = view.caret.filter(|_| resp.has_focus()) {
        if let Some((row, _, g)) = galleys.iter().find(|g| g.1 == c.id) {
            let x = text_x - view.x + g.pos_from_cursor(CCursor::new(c.col)).min.x;
            let y = y0 + (row - first) as f32 * rh;
            text_p.vline(x, y..=y + rh, Stroke::new(1.5, colors.caret));
        }
    }
    accessible(
        ui,
        &resp,
        view,
        &spoken,
        first,
        pos2(text_x - view.x, y0),
        &font,
    );

    // ----- the mouse -----
    let place = |at: egui::Pos2| -> Option<Pos> {
        let (_, id, galley) = galleys
            .get((((at.y - y0) / rh).max(0.0) as usize).min(galleys.len().checked_sub(1)?))?;
        let local = vec2(at.x - (text_x - view.x), rh * 0.5);
        let most = view.merged.text(*id).chars().count();
        Some(Pos {
            id: *id,
            col: galley.cursor_from_pos(local).index.0.min(most),
        })
    };
    let at = pointer.and_then(place);
    if let Some(pos) = at {
        let text = view.merged.text(pos.id);
        if resp.triple_clicked() {
            let end = text.chars().count();
            view.select(Pos { col: 0, ..pos }, false);
            view.select(Pos { col: end, ..pos }, true);
        } else if resp.double_clicked() {
            let (a, b) = word_at(text, pos.col);
            view.select(Pos { col: a, ..pos }, false);
            view.select(Pos { col: b, ..pos }, true);
        } else if resp.drag_started_by(egui::PointerButton::Primary) {
            let origin = ui.input(|i| i.pointer.press_origin()).and_then(place);
            let extend = ui.input(|i| i.modifiers.shift);
            view.select(origin.unwrap_or(pos), extend);
        } else if resp.dragged_by(egui::PointerButton::Primary) {
            view.select(pos, true);
        } else if resp.clicked() {
            view.select(pos, ui.input(|i| i.modifiers.shift));
        }
        if resp.secondary_clicked() {
            // the menu is about the selection, or else the word there
            let selected = selection.filter(|(a, b)| {
                let here = (view.merged.row_of(pos.id), pos.col);
                a.0 == b.0 && *a <= here && here <= *b
            });
            if selected.is_some() {
                view.word = view.selected_text();
            } else {
                let text = view.merged.text(pos.id);
                let (a, b) = word_at(text, pos.col);
                view.word = text[byte_at(text, a)..byte_at(text, b)].trim().to_string();
                let inside = selection.is_some_and(|(a, b)| {
                    let row = view.merged.row_of(pos.id);
                    a.0 <= row && row <= b.0
                });
                if !inside {
                    view.select(pos, false);
                }
            }
        }
    }
    if resp.hovered() {
        ui.set_cursor_icon(egui::CursorIcon::Text);
    }
    resp.context_menu(|ui| context_menu(ui, view, asks));

    // ----- new lines below -----
    let new = len.saturating_sub(view.rows_seen);
    if !view.at_end && view.follow && new > 0 && !working {
        let text = if new == 1 {
            crate::native_lang::ui("▼ 1 new line").into_owned()
        } else {
            crate::said!("▼ {} new lines", thousands(new))
        };
        let size = vec2(160.0, 24.0);
        let at = Rect::from_center_size(pos2(area.center().x, area.bottom() - 22.0), size);
        if ui
            .put(
                at,
                egui::Button::new(RichText::new(text).color(black_or_white(t.accent)))
                    .fill(t.accent),
            )
            .on_hover_text(crate::shortcuts::shown(
                "Go to the end and stay there (Ctrl+End)",
            ))
            .clicked()
        {
            view.at_end = true;
        }
    }
}

/// The lines on screen for a screen reader.
fn accessible(
    ui: &Ui,
    resp: &egui::Response,
    view: &View,
    lines: &[String],
    first: usize,
    origin: egui::Pos2,
    font: &FontId,
) {
    let caret = view
        .caret
        .and_then(|c| Some((view.merged.row_of_shown(c.id)?.checked_sub(first)?, c.col)))
        .filter(|c| c.0 < lines.len());
    crate::a11y::read_only_text(
        ui,
        resp,
        egui::accesskit::Role::MultilineTextInput,
        TITLE,
        lines,
        caret,
        origin,
        font,
    );
}

fn keys(ui: &Ui, view: &mut View, cw: f32, asks: &mut Vec<Ask>) {
    use egui::{Event, Key};
    let page = view.page.saturating_sub(1).max(1);
    for ev in ui.input(|i| i.events.clone()) {
        let (key, m) = match ev {
            Event::Copy => {
                asks.push(Ask::Command(CMD_COPY));
                continue;
            }
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => (key, modifiers),
            _ => continue,
        };
        let len = view.merged.visible().len();
        if len == 0 || m.alt {
            continue;
        }
        let row = view.row().min(len - 1);
        let col = view.caret.map_or(0, |c| c.col);
        let to = match key {
            Key::ArrowUp => (row.saturating_sub(1), col),
            Key::ArrowDown => (row + view.caret.is_some() as usize, col),
            Key::PageUp => (row.saturating_sub(page), col),
            Key::PageDown => (row + page, col),
            Key::Home if m.command => (0, 0),
            Key::End if m.command => {
                view.at_end = true;
                (len - 1, usize::MAX)
            }
            Key::Home => (row, 0),
            Key::End => (row, usize::MAX),
            Key::ArrowLeft => (row, col.saturating_sub(1)),
            Key::ArrowRight => (row, col.saturating_add(1)),
            Key::Escape => {
                view.anchor = view.caret;
                continue;
            }
            _ => continue,
        };
        let row = to.0.min(len - 1);
        let id = view.merged.visible()[row];
        let end = view.merged.text(id).chars().count();
        let pos = Pos {
            id,
            col: to.1.min(end),
        };
        view.select(pos, m.shift);
        // the view follows by as much as is needed
        let bottom = row as f64 + 1.0 - page as f64;
        if (row as f64) < view.top {
            view.top = row as f64;
            view.at_end = false;
        } else if bottom > view.top {
            view.top = bottom;
        } else if key != Key::End {
            view.at_end &= row + 1 == len;
        }
        view.top_line = view.merged.visible().get(view.top as usize).copied();
        let x = pos.col.min(MAX_DRAWN) as f32 * cw;
        if x < view.x {
            view.x = x;
        }
    }
}

fn context_menu(ui: &mut Ui, view: &mut View, asks: &mut Vec<Ask>) {
    let word = view.word.clone();
    let quoted = format!("\"{}\"", shortened(&word, 30));
    let item = |ui: &mut Ui, enabled: bool, label: String| {
        let r = ui.add_enabled(enabled, egui::Button::new(label));
        if r.clicked() {
            ui.close();
        }
        r.clicked()
    };
    if item(
        ui,
        view.caret.is_some(),
        crate::native_lang::ui("Copy").into_owned(),
    ) {
        asks.push(Ask::Command(CMD_COPY));
    }
    if item(ui, true, crate::native_lang::ui("Select All").into_owned()) {
        asks.push(Ask::Command(CMD_SELECT_ALL));
    }
    if !word.is_empty() {
        ui.separator();
        if item(ui, true, format!("Show Only Lines with {quoted}")) {
            view.keep_filter(Pattern::new(&word, false, false), false);
        }
        if item(ui, true, format!("Hide Lines with {quoted}")) {
            view.keep_filter(Pattern::new(&word, false, false), true);
        }
        if item(ui, true, crate::said!("Highlight {quoted}")) {
            asks.push(Ask::Rule(word.clone()));
        }
        if item(ui, true, crate::said!("Find {quoted}")) {
            view.find = word;
        }
    }
    ui.separator();
    let time = view.caret.and_then(|c| view.merged.time(c.id));
    if item(ui, time.is_some(), "Hide Lines Before This Time".into()) {
        view.from = time;
    }
    if item(ui, time.is_some(), "Hide Lines After This Time".into()) {
        view.until = time;
    }
    let filtered = view.filtered();
    if item(ui, filtered, "Show This Line without Filters".into()) {
        view.clear_filters();
        view.reveal = view.caret;
        view.at_end = false;
    }
    ui.separator();
    if item(ui, true, "Highlight Rules...".into()) {
        asks.push(Ask::Command(CMD_HIGHLIGHT_RULES));
    }
    if item(
        ui,
        true,
        crate::native_lang::ui("Open as Text").into_owned(),
    ) {
        asks.push(Ask::Command(CMD_LOG_VIEWER));
    }
}

// ----- Highlight Rules ------------------------------------------------------------------

/// The Highlight Rules window, with the settings of the log viewer.
pub fn rules_window(app: &mut App, ctx: &egui::Context) {
    let Some(settings) = app.logs.dialog.as_mut() else {
        return;
    };
    let mut open = true;
    let mut ok = false;
    let mut cancel = false;
    let error = app.theme.error;
    crate::os_window::simple(
        ctx,
        "log-highlight-rules",
        "Highlight Rules",
        560.0,
        &mut open,
        |ui| {
            ui.label(
                "Text the rules match is coloured in every log. The first rule that matches wins.",
            );
            ui.add_space(6.0);
            let mut gone = None;
            let mut up = None;
            egui::ScrollArea::vertical()
                .max_height(280.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    egui::Grid::new("log-rules")
                        .num_columns(7)
                        .spacing(vec2(8.0, 6.0))
                        .show(ui, |ui| {
                            for (i, r) in settings.rules.iter_mut().enumerate() {
                                rule_row(ui, i, r, error, &mut up, &mut gone);
                                ui.end_row();
                            }
                        });
                });
            if let Some(i) = up {
                settings.rules.swap(i, i - 1);
            }
            if let Some(i) = gone {
                settings.rules.remove(i);
            }
            if settings.rules.is_empty() {
                ui.weak("There are no rules yet.");
            }
            if ui.button("Add Rule").clicked() {
                let n = settings.rules.len();
                settings.rules.push(Highlight {
                    pattern: Pattern::new("", false, false),
                    enabled: true,
                    whole_line: false,
                    colour: RULE_COLOURS[n % RULE_COLOURS.len()],
                });
            }
            ui.separator();
            ui.checkbox(&mut settings.timeline, "Show the timeline above the lines");
            ui.checkbox(&mut settings.open_logs, "Open .log files in the log viewer");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ok = ui.button("OK").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        },
    );
    if ok {
        if let Some(mut s) = app.logs.dialog.take() {
            s.rules.retain(|r| !r.pattern.is_empty());
            // the files open already stay as they are
            if s.open_logs && !app.logs.settings.open_logs {
                app.logs.seen = app.tabs.iter().map(|t| t.id).collect();
            }
            app.logs.settings = s;
            save_settings(app, ctx);
        }
    } else if cancel || !open {
        app.logs.dialog = None;
    }
}

fn rule_row(
    ui: &mut Ui,
    i: usize,
    r: &mut Highlight,
    error: Color32,
    up: &mut Option<usize>,
    gone: &mut Option<usize>,
) {
    let on = ui
        .checkbox(&mut r.enabled, "")
        .on_hover_text("Use this rule");
    crate::a11y::rename(&on, "Use this rule");
    let mut c = [
        (r.colour >> 16) as u8,
        (r.colour >> 8) as u8,
        r.colour as u8,
    ];
    if egui::widgets::color_picker::color_edit_button_srgb(ui, &mut c).changed() {
        r.colour = (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
    }
    let (mut text, mut regex, mut case) = (
        r.pattern.text.clone(),
        r.pattern.regex,
        r.pattern.match_case,
    );
    let mut edit = egui::TextEdit::singleline(&mut text).hint_text("Text to highlight");
    if r.pattern.error().is_some() {
        edit = edit.text_color(error);
    }
    let field = ui.add_sized(vec2(220.0, ui.spacing().interact_size.y), edit);
    if let Some(e) = r.pattern.error() {
        field.on_hover_text(e);
    }
    ui.horizontal(|ui| {
        option(ui, &mut case, "Aa", "Match case");
        option(ui, &mut regex, ".*", "Regular expression");
    });
    let new = (text.as_str(), regex, case);
    if new
        != (
            r.pattern.text.as_str(),
            r.pattern.regex,
            r.pattern.match_case,
        )
    {
        r.pattern = Pattern::new(&text, regex, case);
    }
    ui.checkbox(&mut r.whole_line, "Whole line");
    let b = ui
        .add_enabled(i > 0, egui::Button::new("▲").small())
        .on_hover_text("Move up");
    crate::a11y::rename(&b, "Move up");
    if b.clicked() {
        *up = Some(i);
    }
    let b = ui.small_button("✕").on_hover_text("Remove this rule");
    crate::a11y::rename(&b, "Remove this rule");
    if b.clicked() {
        *gone = Some(i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// None, Trace, Debug, Info, Warn, Error, Fatal.
    fn heights(bar: [u32; 7]) -> [f32; 7] {
        bar_heights(&bar, 400, 28.0)
    }

    fn total(bar: [u32; 7]) -> f32 {
        heights(bar).iter().sum()
    }

    #[test]
    fn a_bar_is_as_high_as_it_has_entries() {
        assert!((total([0, 0, 0, 100, 60, 30, 10]) - 14.0).abs() < 0.01);
        assert!((total([0, 0, 0, 200, 0, 0, 0]) - 14.0).abs() < 0.01);
        assert!((total([100, 50, 50, 100, 50, 49, 1]) - 28.0).abs() < 0.01);
        // the levels in it as well
        let h = heights([0, 0, 0, 200, 100, 100, 0]);
        assert!((h[3] - 14.0).abs() < 0.01 && (h[4] - 7.0).abs() < 0.01);
        assert_eq!(total([0; 7]), 0.0);
    }

    /// A few errors made a bar higher than one with many more entries.
    #[test]
    fn fewer_entries_are_never_higher() {
        let few = total([0, 0, 0, 3, 1, 1, 0]);
        assert!(few < total([0, 0, 0, 40, 0, 0, 0]));
        assert!(few <= total([0, 0, 0, 6, 0, 0, 0]));
    }

    #[test]
    fn one_error_among_many_entries_is_seen() {
        let h = heights([0, 0, 0, 397, 1, 1, 1]);
        assert!(h[4..].iter().all(|h| *h >= 1.99), "{h:?}");
        assert!((h.iter().sum::<f32>() - 28.0).abs() < 0.01);
        // also where there is hardly room
        let h = heights([0, 0, 0, 3, 1, 1, 1]);
        assert!(h[4..].iter().all(|h| *h > 0.6), "{h:?}");
        assert!((h.iter().sum::<f32>() - 2.0).abs() < 0.01);
    }
}
