//! The frame of Settings > Preferences: a sidebar with a search field and
//! the list of pages, the page's title over its controls (which scroll
//! when the page is taller than the window), and a footer with Close.

use crate::dialog::{self, DialogState};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, Rect, Sense, Stroke, Ui, UiBuilder};

/// State keys of the sidebar.
const LIST: &str = "IDC_LIST_DLGTITLE";
const FILTER: &str = "#filter";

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
}

/// Draws the window. `titles` are the pages' names as shown; `matches`
/// says whether a page has a setting whose label holds the search text.
/// `body` draws the page's controls with their origin and returns how
/// tall the page is.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ctx: &egui::Context,
    open: &mut bool,
    state: &mut DialogState,
    titles: &[String],
    page_height: f32,
    matches: &dyn Fn(usize, &str) -> bool,
    body: impl FnOnce(&mut Ui, egui::Pos2),
) -> Outcome {
    let mut out = Outcome { close: false };
    let page = state.selected.get(LIST).copied().unwrap_or(0);
    let screen = ctx.content_rect();
    let page_w = (PAGE_W_DLU as f32 * dialog::DLU_X).round();
    let width = SIDEBAR_W + page_w + 2.0 * PAD;
    // the same size for every page: a taller page scrolls
    let height = (screen.height() - 48.0).clamp(320.0, 620.0);
    let title = crate::native_lang::title("Preferences").into_owned();
    egui::Window::new(title)
        .id(egui::Id::unique(("dialog", "IDD_PREFERENCE_BOX")))
        .open(open)
        .collapsible(false)
        .resizable(false)
        .frame(egui::Frame::window(&ctx.global_style()).inner_margin(0.0))
        .pivot(Align2::CENTER_CENTER)
        .default_pos(screen.center())
        .show(ctx, |ui| {
            dialog::apply_dialog_style(ui);
            let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            let visuals = ui.visuals().clone();
            let border = visuals.widgets.noninteractive.bg_stroke.color;
            let font = dialog::font();

            // ----- sidebar
            let side = Rect::from_min_size(rect.min, vec2(SIDEBAR_W, height));
            let side_fill = if visuals.dark_mode {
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
            ui.painter()
                .vline(side.right(), side.y_range(), Stroke::new(1.0, border));
            let search =
                Rect::from_min_size(side.min + vec2(12.0, 12.0), vec2(SIDEBAR_W - 24.0, 24.0));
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
            let query = filter.trim().to_lowercase();
            let list = Rect::from_min_max(
                pos2(side.left() + 8.0, search.bottom() + 10.0),
                pos2(side.right() - 8.0, side.bottom() - 8.0),
            );
            let mut chosen = page;
            ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("preferences-pages")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let mut shown = 0;
                        for (i, name) in titles.iter().enumerate() {
                            if !query.is_empty()
                                && !name.to_lowercase().contains(&query)
                                && !matches(i, &query)
                            {
                                continue;
                            }
                            shown += 1;
                            let (row, resp) = ui.allocate_exact_size(
                                vec2(ui.available_width(), ROW_H),
                                Sense::click(),
                            );
                            let on = i == page;
                            crate::a11y::item(&resp, name, on);
                            let accent = dialog::accent(&visuals);
                            if on {
                                ui.painter().rect_filled(
                                    row,
                                    dialog::RADIUS,
                                    accent.gamma_multiply(if visuals.dark_mode {
                                        0.28
                                    } else {
                                        0.14
                                    }),
                                );
                                ui.painter().rect_filled(
                                    Rect::from_min_size(
                                        pos2(row.left(), row.center().y - 7.0),
                                        vec2(3.0, 14.0),
                                    ),
                                    1.5,
                                    accent,
                                );
                            } else if resp.hovered() {
                                ui.painter().rect_filled(
                                    row,
                                    dialog::RADIUS,
                                    visuals.widgets.hovered.weak_bg_fill,
                                );
                            }
                            let colour = if on {
                                visuals.strong_text_color()
                            } else {
                                visuals.text_color()
                            };
                            ui.painter().with_clip_rect(row).text(
                                row.left_center() + vec2(12.0, 0.0),
                                Align2::LEFT_CENTER,
                                name,
                                font.clone(),
                                colour,
                            );
                            if resp.clicked() {
                                chosen = i;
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

            // ----- page
            let content = Rect::from_min_max(pos2(side.right(), rect.top()), rect.max);
            let heading = titles.get(page).cloned().unwrap_or_default();
            ui.painter().text(
                pos2(content.left() + PAD, content.top() + 18.0),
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
                        body(ui, r.min + vec2(PAD, 4.0));
                    });
            });

            // ----- footer
            let footer = Rect::from_min_max(
                pos2(content.left(), content.bottom() - FOOTER_H),
                content.max,
            );
            ui.painter()
                .hline(footer.x_range(), footer.top(), Stroke::new(1.0, border));
            let close = Rect::from_min_size(
                pos2(footer.right() - PAD - 96.0, footer.center().y - 13.0),
                vec2(96.0, 26.0),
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
        });
    out
}
