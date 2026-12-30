//! What a field of the status bar opens on a click: a heading, a text and
//! buttons, without a title bar. A click elsewhere closes it.

use crate::theme::Theme;
use egui::{Align, FontId, Layout, Response, RichText, Sense, Stroke, Ui};

/// How wide the contents are.
pub const WIDTH: f32 = 340.0;

/// How wide a field with `text` is.
pub fn field_width(ui: &Ui, text: &str) -> f32 {
    let font = FontId::proportional(12.0);
    let galley = ui.painter().layout_no_wrap(
        crate::native_lang::ui(text).into_owned(),
        font,
        egui::Color32::PLACEHOLDER,
    );
    galley.size().x + 12.0
}

/// A field that can be clicked. `raised`: how far the text is above the
/// middle.
pub fn field(ui: &mut Ui, t: &Theme, text: &str, width: f32, raised: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 18.0), Sense::click());
    crate::a11y::button(&resp, text);
    if resp.hovered() {
        ui.painter().rect_filled(rect, 2.0, t.hot_bg);
    }
    let line = Stroke::new(1.0, t.line);
    ui.painter().vline(rect.left(), rect.y_range(), line);
    let font = FontId::proportional(12.0);
    let galley =
        ui.painter()
            .layout_no_wrap(crate::native_lang::ui(text).into_owned(), font, t.text);
    let at = egui::pos2(
        rect.left() + 6.0,
        rect.center().y - galley.size().y / 2.0 - raised,
    );
    ui.painter().galley(at, galley, t.text);
    resp
}

/// The popup of the field `resp`; `contents` says whether it closes.
pub fn show(resp: &Response, contents: impl FnOnce(&mut Ui) -> bool) {
    egui::Popup::menu(resp)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(WIDTH);
            // it has buttons, not the entries of a menu
            ui.set_style(ui.ctx().global_style());
            let close = egui::Frame::new()
                .inner_margin(6)
                // not justified, as a menu is
                .show(ui, |ui| ui.vertical(|ui| contents(ui)).inner)
                .inner;
            if close {
                ui.close();
            }
        });
}

pub fn heading(ui: &mut Ui, text: impl Into<String> + AsRef<str>) {
    ui.label(RichText::new(text).size(15.0).strong());
    ui.add_space(4.0);
}

/// The buttons under the text, at the right: text, what it does, whether it
/// can be pressed. Returns what was pressed.
pub fn buttons<T>(ui: &mut Ui, buttons: Vec<(&str, T, bool)>) -> Option<T> {
    let mut pressed = None;
    ui.add_space(8.0);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 24.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            for (text, what, enabled) in buttons.into_iter().rev() {
                let button = egui::Button::new(text).min_size(egui::vec2(75.0, 22.0));
                if ui.add_enabled(enabled, button).clicked() {
                    pressed = Some(what);
                }
            }
        },
    );
    pressed
}
