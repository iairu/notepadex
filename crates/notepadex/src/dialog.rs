//! Renders Notepad++ dialog templates.
//!
//! Every control is placed at the dialog-unit coordinates of the original
//! `.rc` template, converted to pixels the way Windows does for the
//! dialog font (8pt MS Shell Dlg: 4 horizontal units = 6px, 8 vertical
//! units = 13px at 96 DPI).

use egui::{
    pos2, vec2, Align, Align2, Color32, FontId, Layout, Pos2, Rect, Stroke, StrokeKind, Ui,
    UiBuilder,
};
use nex_rc::{strip_mnemonic, Control, ControlKind, Dialog};
use std::collections::HashMap;

pub const DLU_X: f32 = 6.0 / 4.0;
pub const DLU_Y: f32 = 13.0 / 8.0;
pub const FONT_SIZE: f32 = 11.5;

/// Outline of the control the command palette jumped to (brand magenta).
const HIGHLIGHT: Color32 = Color32::from_rgb(0xFF, 0x2A, 0x6D);

/// Values of a dialog's controls, keyed by control identifier name.
#[derive(Debug, Clone, Default)]
pub struct DialogState {
    pub checks: HashMap<String, bool>,
    pub texts: HashMap<String, String>,
    /// Items of list boxes and combo boxes.
    pub items: HashMap<String, Vec<String>>,
    /// Selected item of list boxes and drop-down lists.
    pub selected: HashMap<String, usize>,
    /// Positions of trackbars, 0..=100.
    pub sliders: HashMap<String, f32>,
    /// Edit control that takes the keyboard focus on the next frame.
    pub focus: Option<String>,
    /// Control to point out with a coloured outline, and the time
    /// (`egui::InputState::time`) until which it stays.
    pub highlight: Option<(String, f64)>,
}

impl DialogState {
    pub fn text(&self, id: &str) -> &str {
        self.texts.get(id).map(|s| s.as_str()).unwrap_or("")
    }

    pub fn set_text(&mut self, id: &str, value: impl Into<String>) {
        self.texts.insert(id.to_string(), value.into());
    }

    pub fn checked(&self, id: &str) -> bool {
        self.checks.get(id).copied().unwrap_or(false)
    }

    pub fn set_checked(&mut self, id: &str, value: bool) {
        self.checks.insert(id.to_string(), value);
    }

    /// Selected radio button of the group that starts with `first`.
    pub fn radio(&self, first: &str) -> String {
        self.texts
            .get(&format!("radio:{first}"))
            .cloned()
            .unwrap_or_else(|| first.to_string())
    }

    pub fn set_items(&mut self, id: &str, items: &[&str]) {
        self.items.insert(
            id.to_string(),
            items.iter().map(|s| s.to_string()).collect(),
        );
    }
}

/// What the user did in a dialog during this frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DialogEvents {
    /// Identifier of the push button that was clicked.
    pub clicked: Option<String>,
    /// Identifier of a control whose value changed.
    pub changed: Option<String>,
    /// Identifier of the edit field in which Enter was pressed.
    pub submitted: Option<String>,
}

pub fn size_px(dlg: &Dialog) -> egui::Vec2 {
    vec2(
        (dlg.w as f32 * DLU_X).round(),
        (dlg.h as f32 * DLU_Y).round(),
    )
}

fn rect_px(origin: Pos2, c: &Control) -> Rect {
    Rect::from_min_size(
        pos2(
            origin.x + (c.x as f32 * DLU_X).round(),
            origin.y + (c.y as f32 * DLU_Y).round(),
        ),
        vec2((c.w as f32 * DLU_X).round(), (c.h as f32 * DLU_Y).round()),
    )
}

pub fn key(c: &Control) -> String {
    if c.id_name.is_empty() {
        c.id.to_string()
    } else {
        c.id_name.clone()
    }
}

/// `<a href="...">text</a>` of SysLink controls becomes plain text.
fn strip_link_markup(text: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in text.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// Applies the compact metrics of a Windows dialog to `ui`.
pub fn apply_dialog_style(ui: &mut Ui) {
    let style = ui.style_mut();
    style.override_font_id = Some(FontId::proportional(FONT_SIZE));
    style.spacing.button_padding = vec2(3.0, 0.0);
    style.spacing.interact_size = vec2(16.0, 14.0);
    style.spacing.icon_width = 13.0;
    style.spacing.icon_width_inner = 7.0;
    style.spacing.icon_spacing = 4.0;
    style.spacing.item_spacing = vec2(4.0, 2.0);
}

/// Shows the controls of `dlg` with the dialog's top-left corner at
/// `origin`. Controls for which `visible` returns false are skipped.
pub fn show_controls(
    ui: &mut Ui,
    dlg: &Dialog,
    origin: Pos2,
    state: &mut DialogState,
    visible: &dyn Fn(&Control) -> bool,
) -> DialogEvents {
    let mut events = DialogEvents::default();
    let text_color = ui.visuals().text_color();
    let border = ui.visuals().widgets.inactive.bg_stroke.color;
    let group_border = ui.visuals().widgets.noninteractive.bg_stroke.color;
    let field_bg = ui.visuals().extreme_bg_color;
    let link = ui.visuals().hyperlink_color;
    let font = FontId::proportional(FONT_SIZE);
    // Radio buttons form a group from one WS_GROUP radio to the next.
    let mut radio_group = String::new();

    // Group boxes first: they are frames behind the other controls.
    for c in dlg
        .controls
        .iter()
        .filter(|c| c.kind == ControlKind::GroupBox)
    {
        if !visible(c) || c.not_styles.iter().any(|s| s == "WS_VISIBLE") {
            continue;
        }
        let r = rect_px(origin, c);
        let frame = Rect::from_min_max(pos2(r.left(), r.top() + 6.0), r.max);
        ui.painter().rect_stroke(
            frame,
            2.0,
            Stroke::new(1.0, group_border),
            StrokeKind::Inside,
        );
        let caption = strip_mnemonic(&c.text);
        if !caption.is_empty() {
            let galley = ui
                .painter()
                .layout_no_wrap(caption, font.clone(), text_color);
            let x = if c.has_style("BS_CENTER") {
                r.center().x - galley.size().x / 2.0
            } else {
                r.left() + 9.0
            };
            let bg = Rect::from_min_size(pos2(x - 2.0, r.top()), galley.size() + vec2(4.0, 0.0));
            ui.painter().rect_filled(bg, 0.0, ui.visuals().panel_fill);
            ui.painter().galley(pos2(x, r.top()), galley, text_color);
        }
    }

    for c in &dlg.controls {
        if c.kind == ControlKind::RadioButton {
            if c.has_style("WS_GROUP") || radio_group.is_empty() {
                radio_group = format!("radio:{}", key(c));
            }
        } else if c.has_style("WS_GROUP") {
            radio_group.clear();
        }
        if c.kind == ControlKind::GroupBox
            || !visible(c)
            || c.not_styles.iter().any(|s| s == "WS_VISIBLE")
        {
            continue;
        }
        let r = rect_px(origin, c);
        let k = key(c);
        let label = strip_mnemonic(&c.text);
        match c.kind {
            ControlKind::Text | ControlKind::Icon => {
                if label.is_empty() {
                    continue;
                }
                let align = if c.has_style("SS_RIGHT") {
                    Align::Max
                } else if c.has_style("SS_CENTER") {
                    Align::Center
                } else {
                    Align::Min
                };
                let mut job = egui::text::LayoutJob::simple(
                    label,
                    font.clone(),
                    text_color,
                    r.width().max(1.0),
                );
                job.halign = align;
                let galley = ui.painter().layout_job(job);
                let x = match align {
                    Align::Min => r.left(),
                    Align::Center => r.center().x,
                    Align::Max => r.right(),
                };
                ui.painter()
                    .galley(pos2(x, r.top() - 1.0), galley, text_color);
            }
            ControlKind::PushButton | ControlKind::DefPushButton => {
                let mut button = egui::Button::new(label).wrap();
                if c.kind == ControlKind::DefPushButton {
                    button = button.stroke(Stroke::new(1.5, Color32::from_rgb(0x00, 0x78, 0xD4)));
                }
                if ui.put(r, button).clicked() {
                    events.clicked = Some(k);
                }
            }
            ControlKind::CheckBox => {
                let mut value = state.checked(&k);
                let resp = ui
                    .scope_builder(
                        UiBuilder::new()
                            .max_rect(r)
                            .layout(Layout::left_to_right(Align::Center)),
                        |ui| ui.checkbox(&mut value, label),
                    )
                    .inner;
                if resp.changed() {
                    state.set_checked(&k, value);
                    events.changed = Some(k);
                }
            }
            ControlKind::RadioButton => {
                let group = radio_group.clone();
                let selected = match state.texts.get(&group) {
                    Some(s) => *s == k,
                    None => group == format!("radio:{k}"), // first of the group
                };
                let resp = ui
                    .scope_builder(
                        UiBuilder::new()
                            .max_rect(r)
                            .layout(Layout::left_to_right(Align::Center)),
                        |ui| ui.radio(selected, label),
                    )
                    .inner;
                if resp.clicked() {
                    state.texts.insert(group, k.clone());
                    events.changed = Some(k);
                }
            }
            ControlKind::Edit => {
                let text = state.texts.entry(k.clone()).or_default();
                let read_only = c.has_style("ES_READONLY");
                let borderless = c.not_styles.iter().any(|s| s == "WS_border");
                let resp = ui
                    .scope_builder(UiBuilder::new().max_rect(r), |ui| {
                        let edit = if c.has_style("ES_MULTILINE") {
                            egui::TextEdit::multiline(text)
                        } else {
                            egui::TextEdit::singleline(text)
                        };
                        ui.add_sized(
                            r.size(),
                            edit.interactive(!read_only)
                                .frame(if borderless {
                                    egui::Frame::NONE
                                } else {
                                    egui::Frame::NONE
                                        .fill(field_bg)
                                        .stroke(Stroke::new(1.0, border))
                                })
                                .margin(egui::Margin::symmetric(3, 1)),
                        )
                    })
                    .inner;
                if state.focus.as_deref() == Some(k.as_str()) {
                    resp.request_focus();
                    state.focus = None;
                }
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    events.submitted = Some(k.clone());
                }
                if resp.changed() {
                    events.changed = Some(k);
                }
            }
            ControlKind::ComboBox => {
                let r = Rect::from_min_size(r.min, vec2(r.width(), (13.0 * DLU_Y).round()));
                let items = state.items.get(&k).cloned().unwrap_or_default();
                if c.has_style("CBS_DROPDOWNLIST") {
                    let mut sel = state.selected.get(&k).copied().unwrap_or(0);
                    let current = items.get(sel).cloned().unwrap_or_default();
                    ui.scope_builder(UiBuilder::new().max_rect(r), |ui| {
                        ui.spacing_mut().interact_size.y = r.height();
                        egui::ComboBox::from_id_salt((dlg.name.as_str(), k.as_str()))
                            .width(r.width())
                            .selected_text(current)
                            .show_ui(ui, |ui| {
                                for (i, item) in items.iter().enumerate() {
                                    if ui.selectable_label(i == sel, item).clicked() {
                                        sel = i;
                                        events.changed = Some(k.clone());
                                    }
                                }
                            });
                    });
                    state.selected.insert(k, sel);
                } else {
                    // editable combo box: an edit field (history lists come later)
                    let text = state.texts.entry(k.clone()).or_default();
                    let resp = ui
                        .scope_builder(UiBuilder::new().max_rect(r), |ui| {
                            ui.add_sized(
                                r.size(),
                                egui::TextEdit::singleline(text)
                                    .margin(egui::Margin::symmetric(3, 1)),
                            )
                        })
                        .inner;
                    if state.focus.as_deref() == Some(k.as_str()) {
                        resp.request_focus();
                        state.focus = None;
                    }
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        events.submitted = Some(k.clone());
                    }
                    if resp.changed() {
                        events.changed = Some(k);
                    }
                }
            }
            ControlKind::ListBox => {
                ui.painter()
                    .rect_filled(r, 0.0, ui.visuals().extreme_bg_color);
                ui.painter()
                    .rect_stroke(r, 0.0, Stroke::new(1.0, border), StrokeKind::Inside);
                let items = state.items.get(&k).cloned().unwrap_or_default();
                let mut sel = state.selected.get(&k).copied().unwrap_or(0);
                ui.scope_builder(UiBuilder::new().max_rect(r.shrink(1.0)), |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt((dlg.name.as_str(), k.as_str()))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                                for (i, item) in items.iter().enumerate() {
                                    if ui.selectable_label(i == sel, item).clicked() {
                                        sel = i;
                                        events.changed = Some(k.clone());
                                    }
                                }
                            });
                        });
                });
                state.selected.insert(k, sel);
            }
            ControlKind::ScrollBar => {}
            ControlKind::Custom => match c.class.to_ascii_lowercase().as_str() {
                "syslink" => {
                    let text = strip_link_markup(&c.text);
                    ui.painter()
                        .text(r.left_top(), Align2::LEFT_TOP, text, font.clone(), link);
                }
                "msctls_trackbar32" => {
                    let value = state.sliders.entry(k.clone()).or_insert(50.0);
                    let resp = ui
                        .scope_builder(UiBuilder::new().max_rect(r), |ui| {
                            ui.spacing_mut().slider_width = r.width() - 8.0;
                            ui.add(egui::Slider::new(value, 0.0..=100.0).show_value(false))
                        })
                        .inner;
                    if resp.changed() {
                        events.changed = Some(k);
                    }
                }
                _ => {
                    // list views, tab controls and other owner-drawn areas
                    ui.painter()
                        .rect_filled(r, 0.0, ui.visuals().extreme_bg_color);
                    ui.painter()
                        .rect_stroke(r, 0.0, Stroke::new(1.0, border), StrokeKind::Inside);
                }
            },
            ControlKind::GroupBox => {}
        }
    }

    if let Some((wanted, until)) = state.highlight.clone() {
        let now = ui.input(|i| i.time);
        if now >= until {
            state.highlight = None;
        } else if let Some(c) = dlg.controls.iter().find(|c| key(c) == wanted) {
            // fades out over the last half second
            let alpha = ((until - now) / 0.5).clamp(0.0, 1.0) as f32;
            let mut r = rect_px(origin, c);
            if c.kind == ControlKind::ComboBox {
                r.set_height((13.0 * DLU_Y).round());
            }
            ui.painter().rect_stroke(
                r.expand(3.0),
                3.0,
                Stroke::new(2.0, HIGHLIGHT.gamma_multiply(alpha)),
                StrokeKind::Outside,
            );
            ui.ctx().request_repaint();
        }
    }
    events
}

/// Shows a dialog template as a floating window. Returns the events and
/// keeps `open` up to date with the title bar's close button.
pub fn show_window(
    ctx: &egui::Context,
    dlg: &Dialog,
    title: &str,
    open: &mut bool,
    state: &mut DialogState,
    visible: &dyn Fn(&Control) -> bool,
    extra: impl FnOnce(&mut Ui, Pos2),
) -> DialogEvents {
    let mut events = DialogEvents::default();
    let size = size_px(dlg);
    egui::Window::new(title)
        .id(egui::Id::unique(("dialog", dlg.name.as_str())))
        .open(open)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .collapsible(false)
        .resizable(false)
        .frame(egui::Frame::window(&ctx.global_style()).inner_margin(0.0))
        .show(ctx, |ui| {
            apply_dialog_style(ui);
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            events = show_controls(ui, dlg, rect.min, state, visible);
            extra(ui, rect.min);
        });
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_units() {
        let dlg = crate::resources::dialog("IDD_PREFERENCE_BOX");
        assert_eq!(size_px(dlg), vec2(870.0, 382.0));
        assert_eq!(strip_link_markup("<a href=\"x\">Home</a>"), "Home");
    }
}
