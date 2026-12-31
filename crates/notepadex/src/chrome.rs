//! The window's own chrome: NotepadEX draws its title bar instead of the
//! system's (as Dolisty does). The logo sits on the left, the command
//! palette in the middle and the window buttons on the right; the window's
//! edges and corners resize it. On macOS the window buttons are the system's,
//! on the left, and the logo is beside the command palette (mac_window.rs).

use crate::app::{App, APP_NAME};
use crate::mac_window;
use crate::palette::{Action, Row};
use crate::platform::IS_WEB;
use crate::roles::roles;
use egui::viewport::ResizeDirection;
use egui::{
    pos2, vec2, Color32, CursorIcon, FontId, Id, Key, LayerId, Modifiers, Order, Rect, Sense,
    Stroke, StrokeKind, Ui, UiBuilder, ViewportCommand,
};

pub const TITLEBAR_H: f32 = 36.0;
const BUTTON_W: f32 = 46.0;
/// The room of the window's own buttons at the right (on macOS the palette
/// keeps the same room on both sides, with the system's buttons in the left).
const BUTTONS_W: f32 = if IS_WEB { 0.0 } else { BUTTON_W * 3.0 };
const EDGE: f32 = 5.0;
const ROW_H: f32 = 24.0;
const MAX_ROWS: usize = 12;
/// The task modal's footer (Rerun Last Task, Spawn).
const TASK_FOOTER_H: f32 = 28.0;

/// The NotepadEX mark (docs/brand/logo/mark.svg, a 32-unit square): a
/// sheet with a folded corner in `colour` and the letters "EX" cut out,
/// showing `ground`.
fn logo_mark(painter: &egui::Painter, rect: Rect, colour: Color32, ground: Color32) {
    let s = rect.width() / 32.0;
    let at = |x: f32, y: f32| rect.min + vec2(x * s, y * s);
    let fill = |points: &[(f32, f32)], colour: Color32| {
        let points = points.iter().map(|(x, y)| at(*x, *y)).collect();
        painter.add(egui::Shape::convex_polygon(points, colour, Stroke::NONE));
    };
    fill(
        &[
            (0.0, 0.0),
            (24.0, 0.0),
            (32.0, 8.0),
            (32.0, 32.0),
            (0.0, 32.0),
        ],
        colour,
    );
    // E: three bars
    for (y0, y1, x1) in [(6.0, 9.6, 13.5), (14.2, 17.8, 11.0), (22.4, 26.0, 13.5)] {
        fill(&[(5.0, y0), (x1, y0), (x1, y1), (5.0, y1)], ground);
    }
    // X: two strokes
    fill(
        &[(15.5, 6.0), (19.388, 6.0), (27.0, 26.0), (23.112, 26.0)],
        ground,
    );
    fill(
        &[(23.112, 6.0), (27.0, 6.0), (19.388, 26.0), (15.5, 26.0)],
        ground,
    );
}

/// Minimise, maximise/restore or close, drawn around `c`.
fn window_glyph(painter: &egui::Painter, c: egui::Pos2, i: usize, maximized: bool, stroke: Stroke) {
    match i {
        0 => {
            painter.line_segment([c + vec2(-5.0, 0.5), c + vec2(5.0, 0.5)], stroke);
        }
        1 if maximized => {
            // Two overlapping squares: back to the earlier size.
            painter.rect_stroke(
                Rect::from_min_size(c + vec2(-5.0, -3.0), vec2(8.0, 8.0)),
                1.0,
                stroke,
                StrokeKind::Inside,
            );
            painter.line_segment([c + vec2(-3.0, -5.0), c + vec2(4.0, -5.0)], stroke);
            painter.line_segment([c + vec2(5.0, -4.0), c + vec2(5.0, 3.0)], stroke);
        }
        1 => {
            painter.rect_stroke(
                Rect::from_center_size(c, vec2(10.0, 10.0)),
                1.0,
                stroke,
                StrokeKind::Inside,
            );
        }
        _ => {
            painter.line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], stroke);
            painter.line_segment([c + vec2(-5.0, 5.0), c + vec2(5.0, -5.0)], stroke);
        }
    }
}

fn magnifier(painter: &egui::Painter, c: egui::Pos2, colour: Color32) {
    let stroke = Stroke::new(1.3, colour);
    painter.circle_stroke(c + vec2(-1.0, -1.0), 4.0, stroke);
    painter.line_segment([c + vec2(2.0, 2.0), c + vec2(5.5, 5.5)], stroke);
}

/// The title bar without the window's buttons.
pub fn without_buttons(bar: Rect, zoom: f32) -> Rect {
    if mac_window::ON {
        bar.with_min_x(bar.left() + mac_window::LIGHTS_W / zoom)
    } else {
        bar.with_max_x(bar.right() - BUTTONS_W)
    }
}

/// The palette's icon: left of the window buttons, or at the end.
fn palette_icon_rect(bar: Rect) -> Rect {
    let buttons = if mac_window::ON { 0.0 } else { BUTTONS_W };
    Rect::from_min_size(
        pos2(bar.right() - buttons - BUTTON_W, bar.top()),
        vec2(BUTTON_W, bar.height()),
    )
}

/// The rectangle of the palette box in the title bar.
fn palette_box(bar: Rect) -> Rect {
    // Room is kept for the window buttons, and the same on the left so the
    // box stays centred. The web app has no window buttons, only the logo.
    let side = if IS_WEB { 40.0 } else { BUTTON_W * 3.0 + 12.0 };
    let room = bar.width() - 2.0 * side;
    let width = room.clamp(120.0, 560.0);
    Rect::from_center_size(bar.center(), vec2(width, 24.0))
}

impl App {
    /// The title bar, drawn into `bar`.
    pub fn titlebar(&mut self, ui: &mut Ui, bar: Rect) {
        let ctx = ui.ctx().clone();
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let painter = ui.painter().clone();
        let t = self.theme;
        painter.rect_filled(bar, 0.0, t.bg);
        painter.hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, t.line));

        // Drag the bar to move the window, double-click to maximise.
        let strip = Rect::from_min_max(bar.min, pos2(bar.right() - BUTTON_W * 3.0, bar.bottom()));
        // (In the web app the browser owns the window: nothing to drag. On
        // macOS the system does it: mac_window.rs.)
        if !IS_WEB && !mac_window::ON {
            let drag = ui.interact(
                strip,
                Id::unique("titlebar-drag"),
                Sense::CLICK | Sense::DRAG,
            );
            crate::a11y::hidden(&drag);
            if drag.double_clicked() {
                ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
            } else if drag.drag_started_by(egui::PointerButton::Primary) {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
        }

        let mark = if focused {
            t.logo()
        } else {
            t.logo().lerp_to_gamma(t.bg, 0.4)
        };
        // The logo on the left; on macOS left of what is in the middle.
        let logo = |middle: f32| {
            let x = match mac_window::ON {
                true => middle - 20.0,
                false => bar.left() + 20.0,
            };
            let at = Rect::from_center_size(pos2(x, bar.center().y), vec2(20.0, 20.0));
            // (not under the buttons of a small window)
            if !mac_window::ON || without_buttons(bar, ctx.zoom_factor()).contains_rect(at) {
                logo_mark(&painter, at, mark, t.bg);
            }
        };

        // Command palette box in the middle; it shows the window title.
        // With the palette disabled, the title alone.
        let field = palette_box(bar);
        let as_icon = self.palette_as_icon();
        let title_only = as_icon || self.palette_disabled() || self.is_locked();
        #[cfg(target_os = "macos")]
        mac_window::title_bar(
            bar,
            match title_only {
                true => as_icon.then(|| palette_icon_rect(bar)),
                false => Some(field),
            },
        );
        if as_icon {
            self.palette_icon(ui, bar, focused);
        }
        if title_only {
            let colour = if focused { t.text } else { t.dim_text };
            let font = FontId::proportional(12.5);
            let mut title = self.window_title();
            // (not under the palette's icon)
            let icon = if as_icon { 2.0 * BUTTON_W } else { 0.0 };
            let max = field.width().min(bar.width() - 2.0 * BUTTONS_W - icon) - 16.0;
            let mut galley = painter.layout_no_wrap(title.clone(), font.clone(), colour);
            while galley.size().x > max && title.chars().count() > 4 {
                let cut: String = title.chars().skip(4).collect();
                title = format!("…{cut}");
                galley = painter.layout_no_wrap(title.clone(), font.clone(), colour);
            }
            let at = field.center() - galley.size() / 2.0;
            logo(at.x);
            painter.galley(at, galley, colour);
        } else if self.palette.open {
            logo(field.left());
        } else {
            logo(field.left());
            let tip = crate::native_lang::ui("Search documents and commands (Ctrl+Shift+P)");
            let resp = ui
                .interact(field, Id::unique("titlebar-palette"), Sense::click())
                .on_hover_text(tip.as_ref());
            crate::a11y::button(
                &resp,
                crate::native_lang::ui("Search documents and commands").as_ref(),
            );
            let hot = resp.hovered();
            painter.rect_filled(field, 0.0, if hot { t.hot_bg } else { t.ctrl_bg });
            painter.rect_stroke(
                field,
                0.0,
                Stroke::new(1.0, if hot { t.hot_edge } else { t.edge }),
                StrokeKind::Inside,
            );
            let colour = if focused { t.text } else { t.dim_text };
            let font = FontId::proportional(12.5);
            let mut title = self.window_title();
            let max = field.width() - 44.0;
            let mut galley = painter.layout_no_wrap(title.clone(), font.clone(), colour);
            // shorten long paths from the left, keeping the file name visible
            while galley.size().x > max && title.chars().count() > 4 {
                let cut: String = title.chars().skip(4).collect();
                title = format!("…{cut}");
                galley = painter.layout_no_wrap(title.clone(), font.clone(), colour);
            }
            let total = 16.0 + galley.size().x;
            let left = field.center().x - total / 2.0;
            magnifier(&painter, pos2(left + 5.0, field.center().y), t.dim_text);
            painter.galley(
                pos2(left + 16.0, field.center().y - galley.size().y / 2.0),
                galley,
                colour,
            );
            if resp.clicked() {
                self.palette.show("");
            }
        }

        // Window buttons on the right.
        if IS_WEB || mac_window::ON {
            return;
        }
        for (i, label) in [
            "Minimize",
            if maximized { "Restore" } else { "Maximize" },
            "Close",
        ]
        .into_iter()
        .enumerate()
        {
            let r = Rect::from_min_size(
                pos2(bar.right() - BUTTON_W * (3 - i) as f32, bar.top()),
                vec2(BUTTON_W, bar.height()),
            );
            let resp = ui.interact(r, Id::unique(("window-button", i)), Sense::CLICK);
            crate::a11y::button(&resp, label);
            let hot = resp.hovered();
            if hot {
                let fill = if i == 2 { roles().danger } else { t.hot_bg };
                let fill = if resp.is_pointer_button_down_on() {
                    fill.gamma_multiply(0.8)
                } else {
                    fill
                };
                painter.rect_filled(r, 0.0, fill);
            }
            let colour = if hot && i == 2 {
                roles().on_danger
            } else if hot || focused {
                t.text
            } else {
                t.dim_text
            };
            window_glyph(&painter, r.center(), i, maximized, Stroke::new(1.2, colour));
            if resp.on_hover_text(label).clicked() {
                // Preferences > MISC.: "Minimize to system tray"
                if i == 0 && crate::tray::minimize(self, &ctx) {
                    continue;
                }
                ctx.send_viewport_cmd(match i {
                    0 => ViewportCommand::Minimized(true),
                    1 => ViewportCommand::Maximized(!maximized),
                    _ => ViewportCommand::Close,
                });
            }
        }
    }

    /// Preferences > Title Bar > Command Palette > Move to an icon.
    fn palette_as_icon(&self) -> bool {
        let page = self.dialogs.preference_page(crate::window_prefs::TITLE_BAR);
        page.checked(crate::window_prefs::PALETTE_ICON)
            && !self.palette_disabled()
            && !self.is_locked()
    }

    /// The palette's icon, left of the window buttons.
    fn palette_icon(&mut self, ui: &Ui, bar: Rect, focused: bool) {
        let t = self.theme;
        let r = palette_icon_rect(bar);
        let resp = ui.interact(r, Id::unique("titlebar-palette"), Sense::click());
        crate::a11y::button(
            &resp,
            crate::native_lang::ui("Search documents and commands").as_ref(),
        );
        let hot = resp.hovered() || self.palette.open;
        if hot {
            ui.painter().rect_filled(r, 0.0, t.hot_bg);
        }
        let colour = if hot || focused { t.text } else { t.dim_text };
        magnifier(ui.painter(), r.center(), colour);
        let tip = crate::native_lang::ui("Search documents and commands (Ctrl+Shift+P)");
        if resp.on_hover_text(tip.as_ref()).clicked() && !self.palette.open {
            self.palette.show("");
        }
    }

    /// What frames the window while it is locked.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn lock_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        // Zen Mode and the like have none
        if self.sync_decorations(&ctx) {
            return;
        }
        egui::Panel::top("titlebar")
            .exact_size(TITLEBAR_H)
            .frame(egui::Frame::new())
            .show_separator_line(false)
            .show(ui, |ui| {
                let bar = ui.max_rect();
                self.titlebar(ui, bar);
            });
        self.window_edges(&ctx);
    }

    /// The open palette: an input over the title bar's box with the
    /// result list below it.
    pub fn palette_ui(&mut self, ctx: &egui::Context, bar: Rect) {
        if !self.palette.open {
            return;
        }
        crate::ext_tools::palette_frame(self, ctx);
        // opened by this very click (pressed and released in one frame)
        let opening = self.palette.focus;
        if opening {
            crate::profiles::update_palette(self);
            crate::palette_live::update(self);
        }
        let documents: Vec<(String, String)> = self
            .tabs
            .iter()
            .map(|t| (t.name(), t.full_name()))
            .collect();
        let line_count = self.tabs[self.active.min(self.tabs.len() - 1)]
            .doc
            .len_lines();
        let rows: Vec<Row> = {
            let shortcut = |id: i32| self.shortcut_text(id);
            self.palette.rows(&documents, line_count, &shortcut)
        };
        let selectable = rows.iter().any(|r| r.action.is_some());
        if self.palette.selected >= rows.len() {
            self.palette.selected = rows.len().saturating_sub(1);
        }

        // Zed's task modal (`!`): Alt+Enter runs what was typed as a
        // one-off command, Ctrl+Enter runs without keeping it in the recent
        // tasks, Tab puts the selected task's command in the input, and
        // Shift+Delete forgets a recent task. (Before plain Enter: that
        // matches Alt+Enter too.)
        let tasks_mode = self.palette.mode() == crate::palette::Mode::Tasks;
        if tasks_mode {
            crate::tab_order::leave(ctx);
        }
        let task_keys = if tasks_mode {
            ctx.input_mut(|i| {
                let ctrl_alt = i.consume_key(Modifiers::COMMAND | Modifiers::ALT, Key::Enter);
                let alt = i.consume_key(Modifiers::ALT, Key::Enter);
                let ctrl = i.consume_key(Modifiers::COMMAND, Key::Enter);
                let tab = i.consume_key(Modifiers::NONE, Key::Tab);
                let forget = i.consume_key(Modifiers::SHIFT, Key::Delete);
                (ctrl_alt, alt, ctrl, tab, forget)
            })
        } else {
            Default::default()
        };
        let (mut one_off, mut no_history) =
            (task_keys.0 || task_keys.1, task_keys.0 || task_keys.2);
        let (complete, forget) = (task_keys.3, task_keys.4);

        // Keys the list handles before the text field sees them.
        let (up, down, enter, escape, page_up, page_down) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Escape),
                i.consume_key(Modifiers::NONE, Key::PageUp),
                i.consume_key(Modifiers::NONE, Key::PageDown),
            )
        });
        let n = rows.len();
        if n > 0 {
            let before = self.palette.selected;
            if down {
                self.palette.selected = (self.palette.selected + 1) % n; // wraps, as in VS Code
            }
            if up {
                self.palette.selected = (self.palette.selected + n - 1) % n;
            }
            if page_down {
                self.palette.selected = (self.palette.selected + MAX_ROWS - 1).min(n - 1);
            }
            if page_up {
                self.palette.selected = self.palette.selected.saturating_sub(MAX_ROWS - 1);
            }
            if before != self.palette.selected {
                self.palette.reveal = true;
            }
        }

        // Post-It and Distraction Free Mode have no title bar: at the top
        let window = ctx.content_rect();
        let bar = match bar.is_positive() {
            true => bar,
            false => window.with_max_y(window.top()),
        };
        let field = palette_box(bar);
        let width = field
            .width()
            .max(360.0)
            .min(ctx.content_rect().width() - 16.0);
        let top_left = pos2(bar.center().x - width / 2.0, bar.top() + 4.0);
        let visible_rows = n.min(MAX_ROWS);
        let list_h = visible_rows as f32 * ROW_H;
        let footer_h = if tasks_mode { TASK_FOOTER_H } else { 0.0 };
        let frame_rect = Rect::from_min_size(
            top_left,
            vec2(width, 6.0 + 26.0 + 6.0 + list_h + 4.0 + footer_h),
        );
        // what the task modal's footer offers
        let selected_task = rows
            .get(self.palette.selected)
            .and_then(|r| match r.action {
                Some(Action::Task(i)) => Some(i),
                _ => None,
            });
        let footer = tasks_mode.then(|| {
            let query = self.palette.query[1..].trim().to_string();
            let mods = ctx.input(|i| i.modifiers);
            let rerun = selected_task.is_some_and(|i| i < self.palette.tasks_recent);
            let main = if (mods.alt || selected_task.is_none()) && !query.is_empty() {
                if mods.command {
                    ("Spawn Oneshot Without History", "Ctrl+Alt+Enter", 1)
                } else {
                    ("Spawn Oneshot", "Alt+Enter", 1)
                }
            } else if mods.command {
                if rerun {
                    ("Rerun Without History", "Ctrl+Enter", 2)
                } else {
                    ("Spawn Without History", "Ctrl+Enter", 2)
                }
            } else if rerun {
                ("Rerun", "Enter", 0)
            } else {
                ("Spawn", "Enter", 0)
            };
            (self.tasks.last.is_some(), main, mods.command)
        });
        let mut footer_clicked: Option<u8> = None;

        let mut chosen: Option<usize> = None;
        let mut query_changed = false;
        egui::Area::new(Id::unique("command-palette"))
            .order(Order::Tooltip)
            .fixed_pos(top_left)
            .show(ctx, |ui| {
                ui.set_min_size(frame_rect.size());
                ui.set_max_size(frame_rect.size());
                let painter = ui.painter().clone();
                let t = self.theme;
                // shadow, body and border
                let shadow = Color32::from_black_alpha(70);
                painter.rect_filled(
                    frame_rect.translate(vec2(0.0, 4.0)).expand(3.0),
                    2.0,
                    crate::roles::wash(shadow, 1.0, Color32::TRANSPARENT),
                );
                painter.rect_filled(frame_rect, 0.0, t.bg);
                painter.rect_stroke(
                    frame_rect,
                    0.0,
                    Stroke::new(1.0, t.edge),
                    StrokeKind::Inside,
                );

                // input
                let input =
                    Rect::from_min_size(top_left + vec2(6.0, 6.0), vec2(width - 12.0, 26.0));
                painter.rect_filled(input, 0.0, t.ctrl_bg);
                painter.rect_stroke(input, 0.0, Stroke::new(1.0, t.accent), StrokeKind::Inside);
                let mut child =
                    ui.new_child(UiBuilder::new().max_rect(input.shrink2(vec2(6.0, 3.0))));
                child.visuals_mut().override_text_color = Some(t.text);
                child.visuals_mut().selection.bg_fill = t.text_selection();
                child.visuals_mut().selection.stroke = Stroke::new(1.0, t.text);
                child.visuals_mut().text_cursor.stroke = Stroke::new(1.5, t.accent);
                let edit_id = Id::unique("command-palette-input");
                let placeholder = crate::native_lang::ui(self.palette.placeholder());
                let output = egui::TextEdit::singleline(&mut self.palette.query)
                    .id(edit_id)
                    .frame(egui::Frame::NONE)
                    .hint_text(egui::RichText::new(placeholder).color(t.dim_text))
                    .font(FontId::proportional(13.0))
                    .desired_width(f32::INFINITY)
                    .show(&mut child);
                if self.palette.focus {
                    output.response.request_focus();
                    // cursor after the prefix, as VS Code does for ">"
                    let end = egui::text::CCursor::new(self.palette.query.chars().count());
                    let mut state = output.state.clone();
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::one(end)));
                    state.store(ui.ctx(), edit_id);
                    self.palette.focus = false;
                }
                // keep typing in the input even after a click on the list
                if !output.response.has_focus() {
                    output.response.request_focus();
                }
                query_changed = output.response.changed();

                // result list
                let list = Rect::from_min_size(
                    input.left_bottom() + vec2(0.0, 6.0),
                    vec2(width - 12.0, list_h),
                );
                let mut list_ui = ui.new_child(UiBuilder::new().max_rect(list));
                egui::ScrollArea::vertical()
                    .id_salt("command-palette-list")
                    .max_height(list_h)
                    .auto_shrink([false, false])
                    .show(&mut list_ui, |ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                        let font = FontId::proportional(13.0);
                        for (i, row) in rows.iter().enumerate() {
                            let (r, resp) = ui.allocate_exact_size(
                                vec2(ui.available_width(), ROW_H),
                                Sense::click(),
                            );
                            let selected = selectable && i == self.palette.selected;
                            let spoken = if row.detail.is_empty() {
                                row.label.clone()
                            } else {
                                format!("{}, {}", row.label, row.detail)
                            };
                            crate::a11y::item(&resp, &spoken, selected);
                            if selected {
                                crate::a11y::active_item(ui.ctx(), edit_id, resp.id);
                            }
                            if selected && self.palette.reveal {
                                ui.scroll_to_rect(r, None);
                            }
                            if !ui.is_rect_visible(r) {
                                continue;
                            }
                            let p = ui.painter();
                            if selected {
                                p.rect_filled(r, 0.0, t.selection);
                                p.rect_filled(
                                    Rect::from_min_size(r.min, vec2(2.0, r.height())),
                                    0.0,
                                    t.accent,
                                );
                            } else if resp.hovered() && row.action.is_some() {
                                p.rect_filled(r, 0.0, t.hot_bg);
                            }
                            if row.separator {
                                p.hline(r.x_range(), r.top(), Stroke::new(1.0, t.edge));
                            }
                            // label with the matched characters highlighted
                            let mut job = egui::text::LayoutJob::default();
                            let base = if row.action.is_some() {
                                t.text
                            } else {
                                t.dim_text
                            };
                            for (ci, ch) in row.label.chars().enumerate() {
                                let colour = if row.matched.contains(&ci) {
                                    t.accent
                                } else {
                                    base
                                };
                                job.append(
                                    &ch.to_string(),
                                    0.0,
                                    egui::TextFormat {
                                        font_id: font.clone(),
                                        color: colour,
                                        ..Default::default()
                                    },
                                );
                            }
                            let detail = p.layout_no_wrap(
                                row.detail.clone(),
                                FontId::proportional(12.0),
                                t.dim_text,
                            );
                            let detail_w = detail.size().x;
                            let clip = Rect::from_min_max(
                                r.min,
                                pos2(r.right() - detail_w - 20.0, r.bottom()),
                            );
                            let galley = p.layout_job(job);
                            p.with_clip_rect(clip).galley(
                                pos2(r.left() + 10.0, r.center().y - galley.size().y / 2.0),
                                galley,
                                base,
                            );
                            p.galley(
                                pos2(
                                    r.right() - detail_w - 10.0,
                                    r.center().y - detail.size().y / 2.0,
                                ),
                                detail,
                                t.dim_text,
                            );
                            if resp.clicked() && row.action.is_some() {
                                chosen = Some(i);
                            }
                        }
                    });
                // the task modal's footer, as Zed's
                if let Some((has_last, (label, key, kind), _)) = footer {
                    let strip = Rect::from_min_max(
                        pos2(frame_rect.left(), frame_rect.bottom() - footer_h),
                        frame_rect.right_bottom(),
                    );
                    painter.hline(strip.x_range(), strip.top(), Stroke::new(1.0, t.edge));
                    let button = |ui: &mut Ui, right: bool, label: &str, key: &str| {
                        let font = FontId::proportional(12.0);
                        let text = ui.painter().layout_no_wrap(
                            crate::native_lang::ui(label).into_owned(),
                            font.clone(),
                            t.text,
                        );
                        let key = crate::shortcuts::shown(key);
                        let keys = ui.painter().layout_no_wrap(key.clone(), font, t.dim_text);
                        let w = text.size().x + keys.size().x + 22.0;
                        let r = if right {
                            Rect::from_min_size(
                                pos2(strip.right() - 6.0 - w, strip.top() + 3.0),
                                vec2(w, strip.height() - 6.0),
                            )
                        } else {
                            Rect::from_min_size(
                                strip.left_top() + vec2(6.0, 3.0),
                                vec2(w, strip.height() - 6.0),
                            )
                        };
                        let resp =
                            ui.interact(r, Id::unique(("task-footer", right)), Sense::click());
                        crate::a11y::item(&resp, &format!("{label}, {key}"), false);
                        let p = ui.painter();
                        if resp.hovered() {
                            p.rect_filled(r, 2.0, t.hot_bg);
                        }
                        let y = r.center().y - text.size().y / 2.0;
                        let tw = text.size().x;
                        p.galley(pos2(r.left() + 8.0, y), text, t.text);
                        p.galley(pos2(r.left() + 14.0 + tw, y), keys, t.dim_text);
                        resp.clicked()
                    };
                    if has_last && button(ui, false, "Rerun Last Task", "") {
                        footer_clicked = Some(3);
                    }
                    if button(ui, true, label, key) {
                        footer_clicked = Some(kind);
                    }
                }
            });
        self.palette.reveal = false;
        if query_changed {
            self.palette.selected = 0;
            self.palette.reveal = true;
        }
        if enter && selectable {
            chosen = Some(self.palette.selected);
        }
        match footer_clicked {
            Some(0) => chosen = Some(self.palette.selected),
            Some(1) => one_off = true,
            Some(2) => {
                no_history = true;
                chosen = Some(self.palette.selected);
            }
            Some(_) => {
                self.palette.close();
                self.tab().view.focus = true;
                self.pending_commands.push(crate::tasks::CMD_TASK_RERUN);
                return;
            }
            None => {}
        }
        // (the `!` may just have been deleted)
        let task_query = self.palette.query.strip_prefix('!');
        if let Some(query) = task_query.map(|q| q.trim().to_string()) {
            if one_off && !query.is_empty() {
                self.palette.close();
                self.tab().view.focus = true;
                crate::tasks::run_one_off(self, ctx, &query, !no_history);
                return;
            }
            if no_history {
                chosen = Some(self.palette.selected);
            }
            if complete {
                // Zed's Tab: the selected task's command, to change and run
                if let Some(i) = selected_task {
                    if let Some(line) = crate::tasks::offered_command(self, i) {
                        self.palette.query = format!("!{line}");
                        self.palette.focus = true;
                        self.palette.selected = 0;
                    }
                }
                return;
            }
            if forget {
                if let Some(i) = selected_task.filter(|&i| i < self.palette.tasks_recent) {
                    crate::tasks::forget_recent(self, i);
                }
                return;
            }
        }

        // A click anywhere else closes the palette, and so does Escape.
        let clicked_outside = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !frame_rect.contains(p))
        });
        if escape || (clicked_outside && !opening) {
            self.palette.close();
            self.tab().view.focus = true;
            return;
        }

        if let Some((label, action)) = chosen
            .and_then(|i| rows.get(i))
            .and_then(|r| Some((r.label.clone(), r.action.clone()?)))
        {
            if matches!(action, Action::Command(_)) {
                let label = self.palette.english(&label, &action);
                crate::palette_live::used(self, &label);
            }
            match action {
                Action::SetQuery(prefix) => {
                    self.palette.show(prefix);
                    return;
                }
                Action::Query(text) => {
                    self.palette.query = text;
                    self.palette.focus = true;
                    self.palette.selected = 0;
                    return;
                }
                Action::Slash { command, args } => {
                    if let Some(name) = self.palette.slash.get(command).map(|c| c.name.clone()) {
                        crate::palette_live::used(self, &format!("/{name}"));
                    }
                    self.palette.close();
                    crate::ext_tools::run_slash(self, ctx, command, args);
                    self.tab().view.focus = true;
                    return;
                }
                Action::Command(id) => {
                    self.pending_commands.push(id);
                }
                Action::Setting { page, control } => {
                    let now = ctx.input(|i| i.time);
                    self.dialogs.open_preference(page, control, now);
                    crate::palette_live::used(self, &label);
                    self.palette.close();
                    return;
                }
                Action::Document(index) => self.activate(index),
                Action::File(path) => {
                    self.palette.close();
                    self.open_path_then(&path, |app| app.tab().view.focus = true);
                    return;
                }
                Action::Folder(dir) => {
                    self.palette.close();
                    crate::file_finder::open_recent(self, ctx, &dir);
                    return;
                }
                Action::Symbol(i) => {
                    self.palette.symbol_history.add(label.trim_start());
                    self.palette.close();
                    if !crate::breadcrumbs::go_to_palette_symbol(self, i) {
                        crate::lsp::go_to_palette_symbol(self, ctx, i);
                    }
                    return;
                }
                Action::Task(i) => {
                    self.palette.close();
                    self.tab().view.focus = true;
                    crate::tasks::run_offered(self, ctx, i, !no_history);
                    return;
                }
                Action::OneShot(command) => {
                    self.palette.close();
                    self.tab().view.focus = true;
                    crate::tasks::run_one_off(self, ctx, &command, !no_history);
                    return;
                }
                Action::Line(line) => {
                    let tab = self.tab();
                    let pos = tab.doc.line_start(line - 1);
                    tab.doc.set_caret(pos, false);
                    tab.view.reveal_caret = true;
                    tab.view.desired_col = None;
                }
            }
            self.palette.close();
            self.tab().view.focus = true;
        }
    }

    /// The window's edges and corners resize it; a hairline marks its end.
    pub fn window_edges(&mut self, ctx: &egui::Context) {
        // (on macOS the system does it, and draws the edge)
        if IS_WEB || mac_window::ON || ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
            return;
        }
        use ResizeDirection as D;
        let full = ctx.content_rect();
        let (g, c) = (EDGE, EDGE * 2.5);
        let buttons = full.right() - BUTTON_W * 3.0;
        let zones = [
            (
                Rect::from_min_max(
                    pos2(full.left() + c, full.top()),
                    pos2(buttons, full.top() + g),
                ),
                D::North,
                CursorIcon::ResizeVertical,
            ),
            (
                Rect::from_min_max(
                    pos2(full.left() + c, full.bottom() - g),
                    pos2(full.right() - c, full.bottom()),
                ),
                D::South,
                CursorIcon::ResizeVertical,
            ),
            (
                Rect::from_min_max(
                    pos2(full.left(), full.top() + c),
                    pos2(full.left() + g, full.bottom() - c),
                ),
                D::West,
                CursorIcon::ResizeHorizontal,
            ),
            (
                Rect::from_min_max(
                    pos2(full.right() - g, full.top() + TITLEBAR_H),
                    pos2(full.right(), full.bottom() - c),
                ),
                D::East,
                CursorIcon::ResizeHorizontal,
            ),
            (
                Rect::from_min_size(full.left_top(), vec2(c, c)),
                D::NorthWest,
                CursorIcon::ResizeNwSe,
            ),
            (
                Rect::from_min_max(
                    pos2(full.left(), full.bottom() - c),
                    pos2(full.left() + c, full.bottom()),
                ),
                D::SouthWest,
                CursorIcon::ResizeNeSw,
            ),
            (
                Rect::from_min_max(
                    pos2(full.right() - c, full.bottom() - c),
                    full.right_bottom(),
                ),
                D::SouthEast,
                CursorIcon::ResizeNwSe,
            ),
        ];
        // On their own top layer, so a dialog does not cover them.
        let layer = LayerId::new(Order::Tooltip, Id::unique("window-edges"));
        let edges = Ui::new(
            ctx.clone(),
            Id::unique("window-edges-ui"),
            UiBuilder::new().layer_id(layer).max_rect(full),
        );
        for (i, (rect, direction, cursor)) in zones.into_iter().enumerate() {
            let resp = edges
                // (not `Sense::drag()`: Tab would go there)
                .interact(rect, Id::unique(("window-edge", i)), Sense::DRAG)
                .on_hover_cursor(cursor);
            crate::a11y::hidden(&resp);
            if resp.drag_started() {
                ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
            }
        }
        // Windows draws its own border and shadow around the frameless
        // window; elsewhere a hairline marks the edge.
        if !cfg!(windows) {
            edges.painter().rect_stroke(
                full,
                0.0,
                Stroke::new(1.0, self.theme.edge),
                StrokeKind::Inside,
            );
        }
    }

    /// Preferences > Title Bar > "Use the system's title bar".
    pub fn native_titlebar(&self) -> bool {
        crate::window_prefs::native_titlebar(
            self.dialogs.preference_page(crate::window_prefs::TITLE_BAR),
        )
    }

    /// Preferences > Title Bar > Command Palette > Disable.
    /// Ctrl+P opens Go to File: the palette is on, and the Shortcut Mapper
    /// gave the key to no command but Print.
    pub fn go_to_file_key(&self) -> bool {
        let key = egui::KeyboardShortcut::new(Modifiers::CTRL, Key::P);
        !self.palette_disabled()
            && !self
                .shortcuts
                .iter()
                .any(|(s, id)| *s == key && *id != crate::resources::cmd::IDM_FILE_PRINT)
            // the Emacs keymap's Ctrl+P (Line Up)
            && !self.scintilla_keys.changed.values().any(|k| k.contains(&key))
    }

    pub fn palette_disabled(&self) -> bool {
        crate::window_prefs::palette_disabled(
            self.dialogs.preference_page(crate::window_prefs::TITLE_BAR),
        )
    }

    /// With the palette disabled, only the lists that menu commands open
    /// in it stay: Go to Symbol (`@`, `#`), Slash Commands (`/`) and Run
    /// Task (`!`). The palette itself (commands, documents, lines, help)
    /// closes.
    pub fn close_disabled_palette(&mut self) {
        use crate::palette::Mode;
        if self.palette.open
            && !matches!(
                self.palette.mode(),
                Mode::Symbols | Mode::WorkspaceSymbols | Mode::SlashCommands | Mode::Tasks
            )
        {
            self.palette.close();
            self.tab().view.focus = true;
        }
    }

    /// Gives the window the system's frame or takes it away, as "Use the
    /// system's title bar" (Preferences, Title Bar) says, at once: no
    /// restart. Post-It and Distraction Free have none either way. Returns
    /// whether the system frames the window (and so resizes it).
    pub fn sync_decorations(&mut self, ctx: &egui::Context) -> bool {
        if IS_WEB {
            return false;
        }
        let native = self.native_titlebar() && !self.modes.bare();
        if self.decorations != Some(native) {
            self.decorations = Some(native);
            // (mac_window.rs does it on macOS)
            if !mac_window::ON {
                ctx.send_viewport_cmd(ViewportCommand::Decorations(native));
            }
        }
        native
    }

    /// Title shown in the title bar and given to the system (taskbar).
    pub fn window_title(&self) -> String {
        if self.is_locked() {
            return crate::said!("Locked - {APP_NAME}");
        }
        let tab = &self.tabs[self.active.min(self.tabs.len() - 1)];
        // Preferences > MISC. > "Show only filename in title bar"
        let short = self
            .dialogs
            .preference_page("MISC.")
            .checked("IDC_CHECK_SHORTTITLE");
        let mut title = format!(
            "{}{} - {APP_NAME}",
            if tab.doc.is_dirty() { "*" } else { "" },
            if short { tab.name() } else { tab.full_name() }
        );
        // -titleAdd="text"
        if let Some(add) = &self.cmdline.title_add {
            title.push_str(" - ");
            title.push_str(add);
        }
        title
    }
}
