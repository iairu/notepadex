//! What changes a setting: a switch, a list to pick from, a field. Drawn as
//! in Zed (small, at the right of the name) or as in VS Code (under the
//! description).

use egui::{pos2, vec2, Rect, Sense, Stroke, Ui, UiBuilder, Vec2};
use serde_json::Value;

use super::items::{self, Control, From, Item, Kept};
use super::{cross, font, muted, Act, Edit, State, Style};
use crate::app::App;
use crate::dialog;

pub const HEIGHT: f32 = 22.0;

/// How much room the control of a setting takes, of `width`.
pub fn size(ui: &Ui, i: &Item, value: Option<&Value>, style: Style, width: f32) -> Vec2 {
    let zed = style == Style::Zed;
    let pick = |a: f32, b: f32| if zed { a } else { b }.min(width);
    match i.control() {
        Control::Switch if zed => vec2(30.0, 18.0),
        Control::Switch => vec2(18.0, 18.0),
        Control::Number(..) => vec2(pick(116.0, 200.0), HEIGHT),
        Control::Pick(_) => vec2(pick(190.0, 320.0), HEIGHT),
        Control::Text | Control::Font => vec2(pick(230.0, 420.0), HEIGHT),
        Control::Colour => vec2(110.0, HEIGHT),
        Control::Strings => {
            let n = value.and_then(Value::as_array).map_or(0, Vec::len);
            vec2(pick(260.0, 420.0), (n + 1) as f32 * (HEIGHT + 2.0))
        }
        Control::Json => vec2(button_width(ui, JSON), HEIGHT),
        Control::Button(text) => vec2(button_width(ui, text), HEIGHT),
    }
}

const JSON: &str = "Edit in settings.json";

fn button_width(ui: &Ui, text: &str) -> f32 {
    let g = ui.painter().layout_no_wrap(
        crate::native_lang::ui(text).into_owned(),
        font(1.0),
        egui::Color32::PLACEHOLDER,
    );
    (g.size().x + 24.0).round()
}

/// The setting being drawn.
pub struct One<'a> {
    pub n: usize,
    pub item: &'a Item,
    pub value: Option<&'a Value>,
    pub enabled: bool,
    /// What a screen reader calls it.
    pub name: &'a str,
    pub style: Style,
    /// It is in the list twice.
    pub twice: bool,
}

/// VS Code has some switches the other way round.
fn flipped(one: &One, v: bool) -> bool {
    v != (one.style == Style::VsCode && one.item.code_flip)
}

/// Draws the control of a setting in `r`.
pub fn show(ui: &mut Ui, r: Rect, one: &One, app: &App, st: &mut State, acts: &mut Vec<Act>) {
    let salt = ("setting", one.n, one.twice);
    let mut ui = ui.new_child(UiBuilder::new().max_rect(r).id_salt(salt));
    let ui = &mut ui;
    if !one.enabled {
        ui.disable();
    }
    ui.spacing_mut().interact_size.y = r.height().min(HEIGHT);
    let resp = match one.item.control() {
        Control::Switch => switch(ui, r, one, acts),
        Control::Text | Control::Colour => field(ui, r, one, app, st, acts),
        Control::Number(a, b, decimal) => number(ui, r, one, (a, b, decimal), app, st, acts),
        Control::Pick(list) => pick(ui, r, one, &list, acts),
        Control::Font => font_list(ui, r, one, app, acts),
        Control::Strings => strings(ui, r, one, app, st, acts),
        Control::Json => push(ui, r, one, JSON, acts),
        Control::Button(text) => push(ui, r, one, text, acts),
    };
    // reached with the Tab key: into sight
    if resp.gained_focus() {
        ui.scroll_to_rect(r.expand2(vec2(0.0, 24.0)), None);
    }
}

fn switch(ui: &mut Ui, r: Rect, one: &One, acts: &mut Vec<Act>) -> egui::Response {
    let on = flipped(one, one.value.and_then(Value::as_bool).unwrap_or(false));
    let resp = ui.interact(r, ui.scope_id().with("switch"), Sense::click());
    let enabled = one.enabled;
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, on, one.name));
    let v = ui.visuals();
    let accent = dialog::accent(v);
    let dim = |c: egui::Color32| {
        if enabled {
            c
        } else {
            c.lerp_to_gamma(v.window_fill, 0.55)
        }
    };
    let look = ui.style().interact(&resp);
    let p = ui.painter();
    if one.style == Style::Zed {
        let half = r.height() / 2.0;
        let (fill, edge) = if on {
            (accent, accent)
        } else {
            (look.bg_fill, muted(ui))
        };
        p.rect(
            r,
            half,
            dim(fill),
            Stroke::new(1.0, dim(edge)),
            egui::StrokeKind::Inside,
        );
        let x = if on {
            r.right() - half
        } else {
            r.left() + half
        };
        let knob = if on { v.window_fill } else { muted(ui) };
        p.circle_filled(pos2(x, r.center().y), half - 4.0, dim(knob));
    } else {
        let edge = if resp.hovered() { accent } else { muted(ui) };
        p.rect(
            r,
            3.0,
            v.text_edit_bg_color(),
            Stroke::new(1.0, dim(edge)),
            egui::StrokeKind::Inside,
        );
        if on {
            let c = r.center();
            p.line(
                vec![
                    c + vec2(-4.5, 0.0),
                    c + vec2(-1.5, 3.5),
                    c + vec2(4.5, -3.5),
                ],
                Stroke::new(1.8, dim(v.strong_text_color())),
            );
        }
    }
    if resp.has_focus() {
        let round = if one.style == Style::Zed { 11.0 } else { 5.0 };
        p.rect_stroke(
            r.expand(2.0),
            round,
            Stroke::new(1.0, accent),
            egui::StrokeKind::Outside,
        );
    }
    if resp.clicked() {
        acts.push(Act::Set(one.n, flipped(one, !on).into()));
    }
    resp
}

fn push(ui: &mut Ui, r: Rect, one: &One, text: &str, acts: &mut Vec<Act>) -> egui::Response {
    let resp = ui.put(r, egui::Button::new(text));
    crate::a11y::rename(
        &resp,
        &format!("{}: {}", crate::native_lang::ui(text), one.name),
    );
    if resp.clicked() {
        acts.push(if text == JSON {
            Act::Json
        } else {
            Act::Open(one.n)
        });
    }
    resp
}

/// As it stands in a field.
fn plain(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => match n.as_f64() {
            Some(f) if f.fract() == 0.0 => format!("{f:.0}"),
            _ => n.to_string(),
        },
        _ => String::new(),
    }
}

/// The field itself: what is typed is set with Enter and when the field is
/// left.
#[allow(clippy::too_many_arguments)]
fn typed(
    ui: &mut Ui,
    r: Rect,
    one: &One,
    now: String,
    hint: &str,
    app: &App,
    st: &mut State,
    acts: &mut Vec<Act>,
) -> egui::Response {
    let mine = st.edit.as_ref().filter(|e| e.item == one.n);
    let mut text = mine.map_or(now, |e| e.text.clone());
    let id = ui.scope_id().with("field");

    let resp = ui.put(
        r,
        egui::TextEdit::singleline(&mut text)
            .id(id)
            .hint_text(hint)
            .font(font(1.0))
            .align(egui::Align2::LEFT_CENTER)
            .margin(egui::Margin::symmetric(6, 2)),
    );
    crate::a11y::rename(&resp, one.name);
    if resp.changed() {
        // what was typed elsewhere is not lost
        if let Some(e) = st.edit.take().filter(|e| e.item != one.n) {
            commit(e, app, &st.kept, acts);
        }
        st.edit = Some(Edit { item: one.n, text });
        if st.error.as_ref().is_some_and(|(n, _)| *n == one.n) {
            st.error = None;
        }
    }
    if resp.lost_focus() && !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        if let Some(e) = st.edit.take() {
            if e.item == one.n {
                commit(e, app, &st.kept, acts);
            } else {
                st.edit = Some(e);
            }
        }
    }
    resp
}

/// Sets what was typed into the field of a setting.
pub fn commit(edit: Edit, app: &App, kept: &Kept, acts: &mut Vec<Act>) {
    let i = &items::all()[edit.item];
    let now = i.value(app, kept);
    let text = edit.text;
    let value = match i.control() {
        Control::Number(_, _, decimal) => {
            let t = text.trim().replace(',', ".");
            match (t.parse::<i64>(), t.parse::<f64>()) {
                (Ok(n), _) => n.into(),
                (_, Ok(f)) if decimal => f.into(),
                _ => text.into(),
            }
        }
        Control::Strings => {
            if text.trim().is_empty() {
                return;
            }
            let mut list = now
                .as_ref()
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            list.push(text.trim().into());
            list.into()
        }
        _ => Value::from(text),
    };
    if now.as_ref() != Some(&value) {
        acts.push(Act::Set(edit.item, value));
    }
}

fn field(
    ui: &mut Ui,
    r: Rect,
    one: &One,
    app: &App,
    st: &mut State,
    acts: &mut Vec<Act>,
) -> egui::Response {
    let now = plain(one.value);
    if !matches!(one.item.control(), Control::Colour) {
        return typed(ui, r, one, now, "", app, st, acts);
    }
    let hex = now.trim_start_matches('#');
    let rgb = u32::from_str_radix(hex, 16).unwrap_or_default();
    let mut rgb = [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8];
    let swatch = Rect::from_min_size(r.min, vec2(28.0, r.height()));
    ui.scope_builder(UiBuilder::new().max_rect(swatch), |ui| {
        ui.spacing_mut().interact_size = swatch.size();
        let resp = ui.color_edit_button_srgb(&mut rgb);
        crate::a11y::rename(&resp, &crate::said!("Pick: {}", one.name));
        if resp.changed() {
            let [r, g, b] = rgb;
            acts.push(Act::Set(one.n, format!("#{r:02X}{g:02X}{b:02X}").into()));
        }
    });
    let text = Rect::from_min_max(pos2(swatch.right() + 4.0, r.top()), r.max);
    typed(ui, text, one, now, "", app, st, acts)
}

fn number(
    ui: &mut Ui,
    r: Rect,
    one: &One,
    (a, b, decimal): (f64, f64, bool),
    app: &App,
    st: &mut State,
    acts: &mut Vec<Act>,
) -> egui::Response {
    let now = plain(one.value);
    if one.style != Style::Zed {
        return typed(ui, r, one, now, "", app, st, acts);
    }
    // - [ 12 ] +
    let w = 24.0;
    let step = if decimal && b - a <= 10.0 { 0.1 } else { 1.0 };
    let n = one.value.and_then(Value::as_f64).unwrap_or(a);
    let sides = [
        (r.left(), "−", crate::said!("Decrease {}", one.name), -step),
        (
            r.right() - w,
            "+",
            crate::said!("Increase {}", one.name),
            step,
        ),
    ];
    for (x, sign, what, step) in sides {
        let at = Rect::from_min_size(pos2(x, r.top()), vec2(w, r.height()));
        let to = ((n + step) * 100.0).round() / 100.0;
        let can = (a..=b).contains(&to);
        let resp = ui
            .scope_builder(UiBuilder::new().max_rect(at).id_salt(sign), |ui| {
                ui.add_enabled(can, egui::Button::new(sign).min_size(at.size()))
            })
            .inner;
        crate::a11y::rename(&resp, &what);
        if resp.clicked() {
            let to = if to.fract() == 0.0 {
                Value::from(to as i64)
            } else {
                Value::from(to)
            };
            acts.push(Act::Set(one.n, to));
        }
    }
    let middle = r.shrink2(vec2(w + 2.0, 0.0));
    typed(ui, middle, one, now, "", app, st, acts)
}

/// The name of one of the values a setting can have.
fn word(style: Style, value: &Value, name: Option<&String>) -> String {
    match (name, value) {
        (Some(name), _) => name.clone(),
        (None, Value::String(s)) => {
            let zed = items::zed_word(s);
            match crate::native_lang::texts::exact(&zed) {
                Some(t) => t.to_string(),
                None if style == Style::Zed => zed,
                // as it is in settings.json
                None => items::code_word(s),
            }
        }
        (None, v) => plain(Some(v)),
    }
}

fn pick(
    ui: &mut Ui,
    r: Rect,
    one: &One,
    list: &[(Value, Option<String>)],
    acts: &mut Vec<Act>,
) -> egui::Response {
    let known = |v: &Value| list.iter().find(|(l, _)| l == v);
    let now = one.value.map_or(String::new(), |v| {
        word(one.style, v, known(v).and_then(|(_, name)| name.as_ref()))
    });
    let resp = ui
        .scope_builder(UiBuilder::new().max_rect(r), |ui| {
            egui::ComboBox::from_id_salt("pick")
                .width(r.width())
                .height(320.0)
                .truncate()
                .selected_text(now)
                .show_ui(ui, |ui| {
                    dialog::apply_dialog_style(ui);
                    ui.spacing_mut().interact_size.y = 20.0;
                    for (value, name) in list {
                        let on = one.value == Some(value);
                        let text = word(one.style, value, name.as_ref());
                        let resp = ui.selectable_label(on, text);
                        if on && ui.is_sizing_pass() {
                            resp.scroll_to_me(Some(egui::Align::Center));
                        }
                        if resp.clicked() && !on {
                            acts.push(Act::Set(one.n, value.clone()));
                        }
                    }
                })
                .response
        })
        .inner;
    crate::a11y::rename(&resp, one.name);
    resp
}

fn font_list(ui: &mut Ui, r: Rect, one: &One, app: &App, acts: &mut Vec<Act>) -> egui::Response {
    let now = plain(one.value);
    // as the page has them, "(default)" too
    let mut fonts: Vec<String> = match &one.item.from {
        From::Pref(p) => crate::config::split_preference(&p.key)
            .and_then(|(page, _, id)| {
                let id = id.split('#').next()?;
                app.dialogs.preference_page(page).items.get(id).cloned()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    if fonts.is_empty() {
        fonts = crate::font_picker::with_installed(&[], Some(ui.ctx()));
    }
    let mut sel = match fonts.iter().position(|f| *f == now) {
        Some(at) => at,
        None => {
            fonts.insert(0, now);
            0
        }
    };
    let id = ui.scope_id().with("name");
    let label = crate::a11y::label(ui, id, r, one.name);
    let salt = ("setting", one.item.code_id);
    if crate::font_picker::combo(ui, salt, r, Some(label), &fonts, &mut sel, None) {
        acts.push(Act::Set(one.n, fonts[sel].as_str().into()));
    }
    ui.interact(r, id.with("room"), Sense::hover())
}

/// A list of texts: each with a way to take it out, and a field for more.
fn strings(
    ui: &mut Ui,
    r: Rect,
    one: &One,
    app: &App,
    st: &mut State,
    acts: &mut Vec<Act>,
) -> egui::Response {
    let list = one.value.and_then(Value::as_array);
    let list = list.map(Vec::as_slice).unwrap_or_default();
    let row = |k: usize| {
        let top = r.top() + k as f32 * (HEIGHT + 2.0);
        Rect::from_min_size(pos2(r.left(), top), vec2(r.width(), HEIGHT))
    };
    for (k, text) in list.iter().enumerate() {
        let text = plain(Some(text));
        let at = row(k);
        let fill = ui.visuals().faint_bg_color;
        ui.painter().rect_filled(at, dialog::RADIUS, fill);
        ui.painter()
            .with_clip_rect(at.intersect(ui.clip_rect()))
            .text(
                at.left_center() + vec2(8.0, 0.0),
                egui::Align2::LEFT_CENTER,
                &text,
                font(1.0),
                ui.visuals().text_color(),
            );
        let id = ui.scope_id().with(("text", k));
        crate::a11y::label(ui, id, at, &text);
        let x = Rect::from_center_size(pos2(at.right() - 12.0, at.center().y), vec2(16.0, 16.0));
        let resp = ui.interact(x, id.with("remove"), Sense::click());
        crate::a11y::button(&resp, &crate::said!("Remove {text}"));
        cross(ui, x, &resp);
        if resp.clicked() {
            let mut left = list.to_vec();
            left.remove(k);
            acts.push(Act::Set(one.n, left.into()));
        }
    }
    let at = row(list.len());
    typed(ui, at, one, String::new(), "Add Item", app, st, acts)
}
