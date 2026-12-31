//! The frame of Settings > Preferences: a sidebar with a search field and
//! the list of pages, the page's title over its controls (which scroll
//! when the page is taller than the window), and a footer with Close.
//!
//! Searching lists, under each page that matches, the settings on it that
//! match, and the `settings.json` keys that match after the pages.
//! Clicking a setting opens its page, scrolls to it and flashes it; the
//! page shown marks every setting on it that matches.

use crate::dialog::{self, DialogState};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Rect, Sense, Stroke, Ui, UiBuilder};

/// State keys of the sidebar.
const LIST: &str = "IDC_LIST_DLGTITLE";
const FILTER: &str = "#filter";
/// The setting to scroll to and flash once its page shows.
const REVEAL: &str = "#reveal";
/// The window's key, its Notepad++ template.
const WINDOW: &str = "IDD_PREFERENCE_BOX";
/// The key of the window in the look of another editor, which has a size of
/// its own ([`crate::prefs_styles`]).
pub const STYLED: &str = "IDD_PREFERENCE_BOX styled";
/// Set when [`take_keys`] took Ctrl+F in this frame.
const FIND_KEY: &str = "preferences-find-key";
/// How long a revealed setting flashes, in seconds.
pub const FLASH_SECS: f64 = 1.6;

/// Width of the sidebar and of a page, in pixels.
pub const SIDEBAR_W: f32 = 196.0;
/// The width of every Preferences page template, in dialog units.
pub const PAGE_W_DLU: i32 = 400;
const PAD: f32 = 20.0;
const HEADER_H: f32 = 52.0;
const FOOTER_H: f32 = 50.0;
const ROW_H: f32 = 21.0;

pub struct Outcome {
    pub close: bool,
    /// "Edit settings.json" (the footer button or a key in the results).
    pub open_settings_json: bool,
    /// "All settings".
    pub list_settings: bool,
    /// "Setup...": this window in the look of another editor.
    pub setup: bool,
}

/// A setting that matches the search: its page, its control's key and
/// its label without the page's name ("Caret Settings: Blink rate").
pub struct Hit {
    pub page: usize,
    pub key: String,
    pub label: String,
}

/// The setting asked to be revealed, and since when (for its flash).
#[derive(Clone)]
pub struct Reveal {
    pub key: String,
    pub since: f64,
    /// Scroll to it on this frame (the first one its page shows).
    pub scroll: bool,
}

/// What the search text is, in lower case and trimmed.
pub fn query(state: &DialogState) -> String {
    state.text(FILTER).trim().to_lowercase()
}

/// Takes Ctrl+F (Cmd+F on macOS) for the search field.
pub fn take_find_key(ctx: &egui::Context) -> bool {
    ctx.input_mut(|i| {
        !i.modifiers.shift
            && !i.modifiers.alt
            && i.consume_key(egui::Modifiers::COMMAND, egui::Key::F)
    })
}

/// Ctrl+F goes to the search field while Preferences is drawn inside the
/// main window (the web app, a screen reader) and in front there: call
/// before the main window's shortcuts, one of which is Find. In a window
/// of its own, Preferences gets the key itself.
pub fn take_keys(app: &crate::app::App, ctx: &egui::Context) {
    if app.dialogs.preferences_open
        && !crate::os_window::native(ctx)
        && [WINDOW, STYLED]
            .iter()
            .any(|w| crate::os_window::in_front(ctx, crate::os_window::embedded_id(w)))
        && take_find_key(ctx)
    {
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique(FIND_KEY), true));
    }
}

/// Whether [`take_keys`] took Ctrl+F for this window in this frame.
pub fn took_find_key(ctx: &egui::Context) -> bool {
    ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::unique(FIND_KEY)))
        .is_some()
}

/// Whether the pages and the page do not fit beside each other, as on a
/// phone: one is shown after the other then.
fn narrow(ctx: &egui::Context) -> bool {
    let whole = SIDEBAR_W + (PAGE_W_DLU as f32 * dialog::DLU_X).round() + 2.0 * PAD;
    !crate::os_window::native(ctx) && ctx.content_rect().width() < whole + 12.0
}

/// The key of whether the page is shown, and not the list of pages, where
/// it is [`narrow`].
fn page_id() -> egui::Id {
    egui::Id::unique("preferences-page-shown")
}

/// Shows the page chosen, where there is no room for the list beside it.
pub fn show_page(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(page_id(), true));
}

/// The window's width where it is [`narrow`].
fn narrow_width(ctx: &egui::Context) -> f32 {
    (ctx.content_rect().width() - 12.0).clamp(160.0, 640.0)
}

/// The width of a page in dialog units, where it is less than the
/// template's.
pub fn narrow_page(ctx: &egui::Context) -> Option<i32> {
    let room = ((narrow_width(ctx) - 16.0) / dialog::DLU_X) as i32;
    narrow(ctx).then(|| room.min(PAGE_W_DLU))
}

/// Draws the window. `titles` are the pages' names as shown; `hits` the
/// settings that match the search text (by page) and `json_hits` the
/// `settings.json` keys that do, with what they do. `body` draws the
/// page's controls with their origin and the setting to reveal.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    state: &mut DialogState,
    titles: &[String],
    page_height: f32,
    hits: &[Hit],
    json_hits: &[(&str, &str)],
    body: impl FnOnce(&mut Ui, egui::Pos2, Option<&Reveal>),
) -> Outcome {
    let mut out = Outcome {
        close: false,
        open_settings_json: false,
        list_settings: false,
        setup: false,
    };
    let page = state.selected.get(LIST).copied().unwrap_or(0);
    let now = ctx.input(|i| i.time);
    let reveal_id = egui::Id::unique("preferences-reveal");
    // a setting clicked on the frame before: scroll to it now that its
    // page shows, and flash it for a while
    let mut reveal: Option<Reveal> = ctx.data(|d| d.get_temp(reveal_id));
    if let Some(key) = state.texts.remove(REVEAL) {
        reveal = Some(Reveal {
            key,
            since: now,
            scroll: true,
        });
    } else if let Some(r) = &mut reveal {
        r.scroll = false;
    }
    if reveal.as_ref().is_some_and(|r| now - r.since > FLASH_SECS) {
        reveal = None;
    }
    match &reveal {
        Some(r) => {
            ctx.data_mut(|d| d.insert_temp(reveal_id, r.clone()));
            if crate::motion::off() && !r.scroll {
                // only to take the mark away again
                let left = (r.since + FLASH_SECS - now).max(0.0) + 0.01;
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
            } else {
                ctx.request_repaint();
            }
        }
        None => ctx.data_mut(|d| d.remove::<Reveal>(reveal_id)),
    }
    let screen = ctx.content_rect();
    let page_w = (PAGE_W_DLU as f32 * dialog::DLU_X).round();
    let narrow = narrow(ctx);
    let (width, side_w, pad) = if narrow {
        let width = narrow_width(ctx);
        (width, width, 8.0)
    } else {
        (SIDEBAR_W + page_w + 2.0 * PAD, SIDEBAR_W, PAD)
    };
    // the same size for every page: a taller page scrolls
    let height = if narrow {
        (screen.height() - 48.0).clamp(200.0, 760.0)
    } else {
        (screen.height() - 48.0).clamp(320.0, 620.0)
    };
    // where there is room for one of them: the page, or the list of pages
    let page_id = page_id();
    if reveal.as_ref().is_some_and(|r| r.scroll) {
        show_page(ctx);
    }
    let page_shown = ctx.data(|d| d.get_temp::<bool>(page_id)).unwrap_or(false);
    let (with_list, with_page) = (!narrow || !page_shown, !narrow || page_shown);
    let title = crate::native_lang::title("Preferences").into_owned();
    let native = crate::os_window::native(ctx);
    let frame = if native {
        egui::Frame::NONE.fill(ctx.global_style().visuals.window_fill)
    } else {
        egui::Frame::window(&ctx.global_style()).inner_margin(0.0)
    };
    let spec = crate::os_window::Spec::new(WINDOW, title, vec2(width, height));
    let (_, shown) = crate::os_window::show(ctx, spec, open, frame, |ui| {
        dialog::apply_dialog_style(ui);
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let visuals = ui.visuals().clone();
        let border = visuals.widgets.noninteractive.bg_stroke.color;
        let font = dialog::font();

        let side = Rect::from_min_size(
            rect.min,
            vec2(side_w, if narrow { height - FOOTER_H } else { height }),
        );
        if with_list {
            // ----- sidebar
            let side_fill = if crate::roles::high() {
                visuals.panel_fill
            } else if visuals.dark_mode {
                visuals.panel_fill.lerp_to_gamma(Color32::BLACK, 0.18)
            } else {
                visuals.panel_fill.lerp_to_gamma(Color32::BLACK, 0.025)
            };
            ui.painter().rect_filled(
                side,
                CornerRadius {
                    sw: 6,
                    ..Default::default()
                },
                side_fill,
            );
            if !narrow {
                ui.painter()
                    .vline(side.right(), side.y_range(), Stroke::new(1.0, border));
            }
            let search =
                Rect::from_min_size(side.min + vec2(12.0, 12.0), vec2(side_w - 24.0, 24.0));
            let filter = state.texts.entry(FILTER.to_string()).or_default();
            let resp = ui
                .scope_builder(UiBuilder::new().max_rect(search), |ui| {
                    ui.add_sized(
                        search.size(),
                        egui::TextEdit::singleline(filter)
                            .hint_text(format!(
                                "🔍 {}",
                                crate::native_lang::title("Search settings")
                            ))
                            .margin(egui::Margin::symmetric(8, 4))
                            .align(egui::Align2::LEFT_CENTER),
                    )
                })
                .inner;
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search settings")
            });
            let find = if native {
                take_find_key(ui.ctx())
            } else {
                ui.data_mut(|d| d.remove_temp::<bool>(egui::Id::unique(FIND_KEY)))
                    .is_some()
            };
            if find {
                // with its text selected: typing starts a new search
                resp.request_focus();
                let mut edit = egui::TextEdit::load_state(ui.ctx(), resp.id).unwrap_or_default();
                edit.cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(filter.chars().count()),
                    )));
                edit.store(ui.ctx(), resp.id);
                ui.ctx().request_repaint();
            }
            let query = filter.trim().to_lowercase();
            let list = Rect::from_min_max(
                pos2(side.left() + 8.0, search.bottom() + 10.0),
                pos2(side.right() - 8.0, side.bottom() - 8.0),
            );
            let mut chosen = page;
            let mut go_to_page = false;
            let mut reveal_next: Option<String> = None;
            ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("preferences-pages")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let mut shown = 0;
                        for (i, name) in titles.iter().enumerate() {
                            let page_hits = || hits.iter().filter(move |h| h.page == i);
                            if !query.is_empty()
                                && !super_matches(name, &query)
                                && page_hits().next().is_none()
                            {
                                continue;
                            }
                            shown += 1;
                            let resp = page_row(ui, &visuals, &font, name, i == page, 0.0);
                            if resp.clicked() {
                                chosen = i;
                                go_to_page = true;
                            }
                            // the page's settings that match, under it
                            if query.is_empty() {
                                continue;
                            }
                            for hit in page_hits() {
                                if hit_row(ui, &visuals, &font, &hit.label, None) {
                                    chosen = i;
                                    reveal_next = Some(hit.key.clone());
                                }
                            }
                        }
                        if !json_hits.is_empty() {
                            shown += 1;
                            ui.add_space(8.0);
                            let (row, _) = ui.allocate_exact_size(
                                vec2(ui.available_width(), ROW_H),
                                Sense::hover(),
                            );
                            ui.painter().text(
                                row.left_center() + vec2(12.0, 0.0),
                                Align2::LEFT_CENTER,
                                "settings.json",
                                font.clone(),
                                visuals.strong_text_color(),
                            );
                            for (key, what) in json_hits {
                                if hit_row(ui, &visuals, &font, key, Some(what)) {
                                    out.open_settings_json = true;
                                }
                            }
                        }
                        if shown == 0 {
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(crate::native_lang::title(
                                    "No matching settings",
                                ))
                                .color(visuals.weak_text_color()),
                            );
                        }
                    });
            });
            // Up and Down move through the pages while the sidebar has
            // nothing else to do with them
            if !ctx.egui_wants_keyboard_input() && ui.ui_contains_pointer() {
                let (up, down) = ui.input(|i| {
                    (
                        i.key_pressed(egui::Key::ArrowUp),
                        i.key_pressed(egui::Key::ArrowDown),
                    )
                });
                if up && chosen > 0 {
                    chosen -= 1;
                } else if down && chosen + 1 < titles.len() {
                    chosen += 1;
                }
            }
            state.selected.insert(LIST.to_string(), chosen);
            if narrow && go_to_page {
                show_page(ctx);
                ctx.request_repaint();
            }
            if let Some(key) = reveal_next {
                state.texts.insert(REVEAL.to_string(), key);
                ctx.request_repaint();
            }
        }

        let content = if narrow {
            rect
        } else {
            Rect::from_min_max(pos2(side.right(), rect.top()), rect.max)
        };
        if with_page {
            // ----- page
            let heading = titles.get(page).cloned().unwrap_or_default();
            // on a phone: back to the list of pages
            let mut heading_x = content.left() + pad;
            if narrow {
                let back = Rect::from_min_size(content.min + vec2(pad, 12.0), vec2(32.0, 30.0));
                let resp = ui.put(back, egui::Button::new("⏴"));
                crate::a11y::rename(&resp, "All pages");
                if resp.clicked() {
                    ctx.data_mut(|d| d.insert_temp(page_id, false));
                    ctx.request_repaint();
                }
                heading_x = back.right() + 10.0;
            }
            ui.painter().text(
                pos2(heading_x, content.top() + 18.0),
                Align2::LEFT_TOP,
                heading,
                egui::FontId::new(font.size * 1.55, font.family.clone()),
                visuals.strong_text_color(),
            );
            let view = Rect::from_min_max(
                pos2(content.left(), content.top() + HEADER_H),
                pos2(content.right(), content.bottom() - FOOTER_H),
            );
            ui.scope_builder(UiBuilder::new().max_rect(view), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("preferences-page", page))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let (r, _) = ui.allocate_exact_size(
                            vec2(view.width(), page_height + 12.0),
                            Sense::hover(),
                        );
                        body(ui, r.min + vec2(pad, 4.0), reveal.as_ref());
                    });
            });
        }

        // ----- footer
        let footer = Rect::from_min_max(
            pos2(content.left(), content.bottom() - FOOTER_H),
            content.max,
        );
        ui.painter()
            .hline(footer.x_range(), footer.top(), Stroke::new(1.0, border));
        // (outside the window they would make it wider, each frame)
        let button_w = ((footer.width() - 2.0 * pad - 8.0) / 2.0).min(96.0);
        let close = Rect::from_min_size(
            pos2(footer.right() - pad - button_w, footer.center().y - 13.0),
            vec2(button_w, 26.0),
        );
        let id = crate::resources::dialog("IDD_PREFERENCE_BOX")
            .control("IDC_BUTTON_CLOSE")
            .map(|c| c.id)
            .unwrap_or(0);
        let label = crate::native_lang::control("IDD_PREFERENCE_BOX", id, "Close");
        if ui
            .put(close, egui::Button::new(nex_rc::strip_mnemonic(&label)))
            .clicked()
        {
            out.close = true;
        }
        // NotepadEX's own: the settings Preferences has no page for, and
        // the per-language overrides (crate::settings_json)
        if !crate::platform::IS_WEB && !narrow {
            let json = Rect::from_min_size(
                pos2(content.left() + PAD, footer.center().y - 13.0),
                vec2(150.0, 26.0),
            );
            let resp = ui
                .put(
                    json,
                    egui::Button::new(crate::native_lang::title("Edit settings.json...")),
                )
                .on_hover_text(
                    "Every setting as text, also the ones Preferences has no page for \
                     and per-language ones, in Zed's settings.json form",
                );
            if resp.clicked() {
                out.open_settings_json = true;
            }
            let list = json.translate(vec2(json.width() + 8.0, 0.0));
            let list = Rect::from_min_size(list.min, vec2(110.0, json.height()));
            let resp = ui
                .put(
                    list,
                    egui::Button::new(crate::native_lang::title("All settings")),
                )
                .on_hover_text("Lists what settings.json can set, with each value now, in a tab");
            if resp.clicked() {
                out.list_settings = true;
            }
        }
        let setup = Rect::from_min_size(
            pos2(close.left() - button_w - 8.0, close.top()),
            vec2(button_w, close.height()),
        );
        let resp = ui
            .put(
                setup,
                egui::Button::new(crate::native_lang::title(crate::setup::TITLE)),
            )
            .on_hover_text("Preferences in the style of VS Code or Zed, and their hotkeys");
        if resp.clicked() {
            out.setup = true;
        }
    });
    // Escape closes it, as Cancel does in Notepad++
    if shown.escape {
        out.close = true;
    }
    if out.close || !*open {
        // it opens with the list of pages
        ctx.data_mut(|d| d.remove::<bool>(page_id));
    }
    out
}

/// Whether `text` holds every word of `query` (lower case), or a word
/// that means the same ("colour" for "color", "tab" for "indent").
pub fn super_matches(text: &str, query: &str) -> bool {
    let hay = text.to_lowercase();
    query.split_whitespace().all(|w| {
        hay.contains(w)
            || SYNONYMS
                .iter()
                .filter(|(a, _)| *a == w)
                .any(|(_, b)| hay.contains(b))
    })
}

/// Words that find settings named otherwise: (typed, also found).
const SYNONYMS: &[(&str, &str)] = &[
    ("color", "colour"),
    ("colour", "color"),
    ("indent", "tab"),
    ("tabs", "indent"),
    ("theme", "dark mode"),
    ("theme", "style"),
    ("autosave", "automatic saving"),
    ("autosave", "backup"),
    ("autosave", "snapshot"),
    ("whitespace", "space"),
    ("spaces", "space"),
    ("numbers", "number"),
    ("ruler", "edge"),
    ("gutter", "margin"),
    ("wrap", "wrap"),
    ("autocomplete", "auto-completion"),
    ("autocompletion", "auto-completion"),
    ("brackets", "bracket"),
    ("encoding", "code page"),
    ("charset", "encoding"),
    ("eol", "line ending"),
    ("newline", "eol"),
    ("startup", "launch"),
    ("restore", "session"),
    ("lsp", "language server"),
    ("ai", "agent"),
    ("motion", "animation"),
    ("fade", "animation"),
    ("transitions", "animation"),
];

/// One row of the list of pages, `on` for the page shown, its name
/// `indent` further to the right (the Help Book's list has sections).
pub fn page_row(
    ui: &mut Ui,
    visuals: &egui::Visuals,
    font: &egui::FontId,
    name: &str,
    on: bool,
    indent: f32,
) -> egui::Response {
    // for a finger, higher ones
    let height = if crate::narrow::phone(ui.ctx()) {
        32.0
    } else {
        ROW_H
    };
    let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    crate::a11y::item(&resp, name, on);
    let accent = dialog::accent(visuals);
    if on {
        ui.painter().rect_filled(
            row,
            dialog::RADIUS,
            accent.gamma_multiply(if visuals.dark_mode { 0.28 } else { 0.14 }),
        );
        ui.painter().rect_filled(
            Rect::from_min_size(pos2(row.left(), row.center().y - 7.0), vec2(3.0, 14.0)),
            1.5,
            accent,
        );
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(row, dialog::RADIUS, visuals.widgets.hovered.weak_bg_fill);
    }
    let colour = if on {
        visuals.strong_text_color()
    } else {
        visuals.text_color()
    };
    // a name that is too long ends in "…", and is whole under the mouse
    let mut job = egui::text::LayoutJob::simple_singleline(name.into(), font.clone(), colour);
    let left = 12.0 + indent;
    job.wrap = egui::text::TextWrapping::truncate_at_width((row.width() - left - 4.0).max(20.0));
    let galley = ui.painter().layout_job(job);
    let elided = galley.elided;
    let at = row.left_center() + vec2(left, -galley.size().y / 2.0);
    ui.painter().with_clip_rect(row).galley(at, galley, colour);
    if elided {
        resp.on_hover_text(name)
    } else {
        resp
    }
}

/// One indented row of the search results; true when clicked.
pub fn hit_row(
    ui: &mut Ui,
    visuals: &egui::Visuals,
    font: &egui::FontId,
    label: &str,
    hint: Option<&str>,
) -> bool {
    let (row, resp) =
        ui.allocate_exact_size(vec2(ui.available_width(), ROW_H - 2.0), Sense::click());
    crate::a11y::item(&resp, label, false);
    if resp.hovered() {
        ui.painter()
            .rect_filled(row, dialog::RADIUS, visuals.widgets.hovered.weak_bg_fill);
    }
    let small = egui::FontId::new(font.size * 0.92, font.family.clone());
    ui.painter()
        .with_clip_rect(row.shrink2(vec2(4.0, 0.0)))
        .text(
            row.left_center() + vec2(24.0, 0.0),
            Align2::LEFT_CENTER,
            label,
            small,
            visuals.weak_text_color(),
        );
    let resp = match hint {
        Some(h) => resp.on_hover_text(h),
        None => resp.on_hover_text(label),
    };
    resp.clicked()
}

/// Paints the mark of a setting that matches the search over its control
/// at `rect` (a light tint, so the control still reads through it):
/// brighter while it is the one revealed (`flash`, 0 to 1).
pub fn mark(ui: &Ui, rect: Rect, flash: f32) {
    let visuals = ui.visuals();
    let accent = dialog::accent(visuals);
    let rect = rect.expand(2.0);
    let base = if visuals.dark_mode { 0.10 } else { 0.07 };
    let fill = accent.gamma_multiply(base + 0.25 * flash);
    ui.painter().rect_filled(rect, dialog::RADIUS, fill);
    ui.painter().rect_stroke(
        rect,
        dialog::RADIUS,
        Stroke::new(1.0 + flash, accent.gamma_multiply(0.6 + 0.4 * flash)),
        egui::StrokeKind::Outside,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_synonyms() {
        assert!(super_matches("Caret Settings: Blink rate", "blink"));
        assert!(super_matches("Caret Settings: Blink rate", "rate blink"));
        assert!(!super_matches("Caret Settings: Blink rate", "blink speed"));
        assert!(super_matches("Custom colour", "color"));
        assert!(super_matches("Tab size", "indent"));
        assert!(super_matches("anything", ""));
    }
}
