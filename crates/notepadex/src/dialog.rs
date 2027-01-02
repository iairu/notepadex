//! Renders Notepad++ dialog templates.
//!
//! Every control is placed at the dialog-unit coordinates of the original
//! `.rc` template, converted to pixels the way Windows does for the
//! dialog font (8pt MS Shell Dlg: 4 horizontal units = 6px, 8 vertical
//! units = 13px at 96 DPI).

use crate::roles::roles;
use crate::scroll_menu::UiExt as _;
use egui::{
    pos2, vec2, Align, Align2, Color32, FontId, Layout, Pos2, Rect, Stroke, StrokeKind, Ui,
    UiBuilder,
};
use nex_rc::{strip_mnemonic, Control, ControlKind, Dialog};
use std::collections::HashMap;

pub const DLU_X: f32 = 6.0 / 4.0;
pub const DLU_Y: f32 = 13.0 / 8.0;
/// Size of the dialog font at Notepad++'s default of 8 points.
pub const FONT_SIZE: f32 = 11.5;

/// Preferences > General > Dialog Font: the size in points (Notepad++'s
/// default is 8).
static FONT_POINTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(8);

/// The family of what documents show ([`content_font`]), there only while
/// the interface has a font of the user's choice.
const CONTENT_FAMILY: &str = "content";

pub fn set_font_points(points: u32) {
    FONT_POINTS.store(points.clamp(6, 48), std::sync::atomic::Ordering::Relaxed);
}

/// The font of dialog text: Preferences > General > Dialog Font.
pub fn font() -> FontId {
    let points = FONT_POINTS.load(std::sync::atomic::Ordering::Relaxed) as f32;
    FontId::proportional((FONT_SIZE * points / 8.0 * 2.0).round() / 2.0)
}

/// Draws the whole interface, which is what egui calls proportional, in
/// `face`. Comes after everything that adds to that family or copies it.
pub fn set_interface_face(defs: &mut egui::FontDefinitions, face: &std::sync::Arc<egui::FontData>) {
    defs.font_data.insert("dialog".into(), face.clone());
    let list = defs
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default();
    let builtin = list.clone();
    list.insert(0, "dialog".into());
    defs.families
        .insert(egui::FontFamily::Name(CONTENT_FAMILY.into()), builtin);
}

/// The built-in font, whatever the interface is drawn in: for what belongs to
/// a document, such as the cards of a canvas or the text of a PDF file.
/// (Locks egui's fonts: not to be called within `fonts_mut`.)
pub fn content_font(ctx: &egui::Context, size: f32) -> FontId {
    let family = egui::FontFamily::Name(CONTENT_FAMILY.into());
    if ctx.fonts(|f| f.definitions().families.contains_key(&family)) {
        FontId::new(size, family)
    } else {
        FontId::proportional(size)
    }
}

/// Corner radius of buttons, fields and lists.
pub const RADIUS: f32 = 4.0;
/// Corner radius of the cards that group boxes are drawn as.
pub const CARD_RADIUS: f32 = 6.0;
/// The accent for the current light or dark look.
pub fn accent(visuals: &egui::Visuals) -> Color32 {
    crate::roles::roles_on(visuals.dark_mode).accent
}

/// Text on [`accent`].
pub fn on_accent(visuals: &egui::Visuals) -> Color32 {
    crate::roles::roles_on(visuals.dark_mode).on_accent
}

/// A button in the accent, for what is most likely wanted.
pub fn primary_button(visuals: &egui::Visuals, label: &str) -> egui::Button<'static> {
    let text = on_accent(visuals);
    egui::Button::new(egui::RichText::new(label).color(text)).fill(accent(visuals))
}

/// Background of a card (a group box): a step lighter than the dialog.
pub fn card_fill(visuals: &egui::Visuals) -> Color32 {
    let panel = visuals.panel_fill;
    if crate::roles::high() {
        return panel;
    }
    if visuals.dark_mode {
        panel.lerp_to_gamma(Color32::WHITE, 0.035)
    } else {
        panel.lerp_to_gamma(Color32::WHITE, 0.65)
    }
}

fn card_border(border: Color32, dark: bool) -> Color32 {
    if crate::roles::high() {
        return border;
    }
    if dark {
        border.gamma_multiply(0.7)
    } else {
        border.lerp_to_gamma(Color32::WHITE, 0.35)
    }
}

/// The font of a card's heading: the dialog font, a little larger.
fn heading_font(font: &FontId) -> FontId {
    FontId::new(font.size + 0.5, font.family.clone())
}

/// Values of a dialog's controls, keyed by control identifier name.
#[derive(Debug, Clone, Default)]
pub struct DialogState {
    pub checks: HashMap<String, bool>,
    pub texts: HashMap<String, String>,
    /// Items of list boxes and combo boxes.
    pub items: HashMap<String, Vec<String>>,
    /// Selected item of list boxes and drop-down lists.
    pub selected: HashMap<String, usize>,
    /// Selected rows of list views (several with Ctrl and Shift).
    pub multi: HashMap<String, std::collections::BTreeSet<usize>>,
    /// Positions of trackbars, 0..=100.
    pub sliders: HashMap<String, f32>,
    /// Edit control that takes the keyboard focus on the next frame.
    pub focus: Option<String>,
    /// Control to point out with a coloured outline, and the time
    /// (`egui::InputState::time`) until which it stays.
    pub highlight: Option<(String, f64)>,
    /// Controls shown (`true`) or hidden (`false`) against the template's
    /// `WS_VISIBLE`.
    pub visibility: HashMap<String, bool>,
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

    /// Greys a control out (`false`) or brings it back (`true`).
    pub fn set_enabled(&mut self, id: &str, enabled: bool) {
        let key = format!("{id}#disabled");
        if enabled {
            self.checks.remove(&key);
        } else {
            self.checks.insert(key, true);
        }
    }

    pub fn set_items(&mut self, id: &str, items: &[&str]) {
        self.items.insert(
            id.to_string(),
            items.iter().map(|s| s.to_string()).collect(),
        );
    }
}

/// Whether radio button `c` starts a group. "Add your character as part of
/// word" (Preferences > Delimiter) says it does, but Notepad++ switches it
/// with the button above it.
fn starts_group(c: &Control) -> bool {
    c.has_style("WS_GROUP") && c.id_name != "IDC_RADIO_WORDCHAR_CUSTOM"
}

/// Where [`DialogState`] keeps the value of a control.
#[derive(Debug, Clone, PartialEq)]
pub enum Held {
    Check,
    Text,
    /// A combo box: the index of its entry.
    Selected,
    Slider,
    /// A group of radio buttons, under the first of them: their ids.
    Radio(Vec<String>),
}

pub struct HeldControl {
    pub id: String,
    pub held: Held,
}

/// The controls of a dialog that hold a value (not lists), as [`show`]
/// keeps them.
pub fn settings(dlg: &Dialog) -> Vec<HeldControl> {
    let mut out: Vec<HeldControl> = Vec::new();
    // where the group being read is in `out`
    let mut group: Option<usize> = None;
    for c in &dlg.controls {
        if c.kind == ControlKind::RadioButton {
            match group {
                Some(i) if !starts_group(c) => {
                    if let Held::Radio(ids) = &mut out[i].held {
                        ids.push(key(c));
                    }
                }
                _ => {
                    group = Some(out.len());
                    out.push(HeldControl {
                        id: key(c),
                        held: Held::Radio(vec![key(c)]),
                    });
                }
            }
            continue;
        }
        if c.has_style("WS_GROUP") {
            group = None;
        }
        let held = match c.kind {
            ControlKind::CheckBox => Held::Check,
            ControlKind::Edit if !c.has_style("ES_READONLY") => Held::Text,
            ControlKind::ComboBox => Held::Selected,
            ControlKind::Custom if c.class.eq_ignore_ascii_case("msctls_trackbar32") => {
                Held::Slider
            }
            _ => continue,
        };
        // hidden, for good
        if !c.not_styles.iter().any(|s| s == "WS_VISIBLE") {
            out.push(HeldControl { id: key(c), held });
        }
    }
    out
}

/// The text of a dialog's state that names the edit field with a list that
/// has the keyboard.
pub const FIELD: &str = "#field";

/// What the user did in a dialog during this frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DialogEvents {
    /// Identifier of the push button that was clicked.
    pub clicked: Option<String>,
    /// Identifier of a control whose value changed.
    pub changed: Option<String>,
    /// Identifier of the edit field in which Enter was pressed.
    pub submitted: Option<String>,
    /// Identifier of the edit field with a list in which Ctrl+Enter was
    /// pressed (the Find dialog's "Find what").
    pub submitted_back: Option<String>,
    /// Escape was pressed in the dialog (`show_window`).
    pub escape: bool,
}

pub fn size_px(dlg: &Dialog) -> egui::Vec2 {
    vec2(
        (dlg.w as f32 * DLU_X).round(),
        (dlg.h as f32 * DLU_Y).round(),
    )
}

pub fn rect_px(origin: Pos2, c: &Control) -> Rect {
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

/// Whether a control is shown: as the template says, unless the program
/// shows or hides it.
pub fn shown(state: &DialogState, c: &Control) -> bool {
    match state.visibility.get(&key(c)) {
        Some(v) => *v,
        None => !c.not_styles.iter().any(|s| s == "WS_VISIBLE"),
    }
}

/// Applies the compact metrics of a Windows dialog to `ui`.
pub fn apply_dialog_style(ui: &mut Ui) {
    let style = ui.style_mut();
    style.override_font_id = Some(font());
    style.spacing.button_padding = vec2(6.0, 0.0);
    style.spacing.interact_size = vec2(16.0, 14.0);
    style.spacing.icon_width = 14.0;
    style.spacing.icon_width_inner = 8.0;
    style.spacing.icon_spacing = 6.0;
    style.spacing.item_spacing = vec2(4.0, 2.0);
    let radius = egui::CornerRadius::same(RADIUS as u8);
    let w = &mut style.visuals.widgets;
    for v in [
        &mut w.noninteractive,
        &mut w.inactive,
        &mut w.hovered,
        &mut w.active,
        &mut w.open,
    ] {
        v.corner_radius = radius;
    }
    // a field with the keyboard focus is outlined in the accent
    let accent = accent(&style.visuals);
    style.visuals.widgets.hovered.bg_stroke.color = style
        .visuals
        .widgets
        .hovered
        .bg_stroke
        .color
        .lerp_to_gamma(accent, 0.25);
}

/// The label of a check box or radio button goes on in a second line where
/// [`crate::narrow`] made room for one.
fn wrap_if_tall(ui: &mut Ui, r: Rect) {
    if r.height() >= 26.0 {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
    }
}

/// What a trackbar goes over, and where it stands until it is set: the
/// percent of its range, except where the number itself is kept.
fn slider_range(id: &str) -> (std::ops::RangeInclusive<f32>, f32) {
    match id {
        // Notepad++ completes from the first character on
        "IDC_AUTOC_CHAR_SLIDER" => (1.0..=9.0, 1.0),
        _ => match crate::frame_rate::latches(id) {
            Some(n) => (0.0..=(n - 1) as f32, 0.0),
            None => (0.0..=100.0, 50.0),
        },
    }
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
    let font = font();
    // Radio buttons form a group from one WS_GROUP radio to the next.
    let mut radio_group = String::new();

    // Group boxes first: they are cards behind the other controls, with
    // their caption as a heading in the top-left corner. A group box
    // inside another one is only outlined, so the cards do not stack up.
    let groups: Vec<&Control> = dlg
        .controls
        .iter()
        .filter(|c| c.kind == ControlKind::GroupBox && visible(c) && shown(state, c))
        .collect();
    let dark = ui.visuals().dark_mode;
    let card_fill = card_fill(ui.visuals());
    let heading = ui.visuals().strong_text_color();
    for c in &groups {
        let r = rect_px(origin, c);
        let nested = groups.iter().any(|g| {
            !std::ptr::eq(*g, *c)
                && g.x <= c.x
                && g.y <= c.y
                && c.x + c.w <= g.x + g.w
                && c.y + c.h <= g.y + g.h
        });
        let frame = Rect::from_min_max(pos2(r.left(), r.top() + 1.0), r.max);
        if nested {
            ui.painter().rect_stroke(
                frame,
                CARD_RADIUS - 2.0,
                Stroke::new(1.0, group_border.gamma_multiply(0.8)),
                StrokeKind::Inside,
            );
        } else {
            ui.painter().rect(
                frame,
                CARD_RADIUS,
                card_fill,
                Stroke::new(1.0, card_border(group_border, dark)),
                StrokeKind::Inside,
            );
        }
        let caption = strip_mnemonic(&crate::native_lang::control(&dlg.name, c.id, &c.text));
        if !caption.is_empty() {
            let galley = ui
                .painter()
                .layout_no_wrap(caption, heading_font(&font), heading);
            ui.painter()
                .galley(pos2(r.left() + 8.0, r.top() + 4.0), galley, heading);
        }
    }

    // screen readers: the static text before a field names it, as in a
    // Win32 dialog
    let mut name_of_field: Option<egui::Id> = None;
    for c in &dlg.controls {
        if c.kind == ControlKind::RadioButton {
            if starts_group(c) || radio_group.is_empty() {
                radio_group = format!("radio:{}", key(c));
            }
        } else if c.has_style("WS_GROUP") {
            radio_group.clear();
        }
        if c.kind == ControlKind::GroupBox || !visible(c) || !shown(state, c) {
            continue;
        }
        let r = rect_px(origin, c);
        let k = key(c);
        let label = strip_mnemonic(&crate::native_lang::control(&dlg.name, c.id, &c.text));
        // a control the program greys out ("<id>#disabled")
        let mut greyed;
        let ui: &mut Ui = if state.checked(&format!("{k}#disabled")) {
            greyed = ui.new_child(
                UiBuilder::new()
                    .max_rect(ui.max_rect())
                    .id_salt(("disabled", k.as_str())),
            );
            greyed.disable();
            &mut greyed
        } else {
            &mut *ui
        };
        let text_color = if ui.is_enabled() {
            text_color
        } else {
            ui.visuals().weak_text_color()
        };
        // "#monospace": edit fields in the fixed-width font
        let mono = state.checked("#monospace");
        match c.kind {
            ControlKind::Text | ControlKind::Icon => {
                // a text the program sets takes the template's place
                let label = match state.texts.get(&k) {
                    Some(t) => crate::native_lang::ui(t).into_owned(),
                    None => label,
                };
                if label.trim().is_empty() {
                    continue;
                }
                let align = if c.has_style("SS_RIGHT") {
                    Align::Max
                } else if c.has_style("SS_CENTER") {
                    Align::Center
                } else {
                    Align::Min
                };
                // a web address that answers clicks is a link
                let text_color = if c.has_style("SS_NOTIFY") && label.starts_with("http") {
                    link
                } else {
                    text_color
                };
                let spoken = strip_link_markup(&label);
                let layout = |ui: &Ui, scale: f32| {
                    let font = FontId::new(font.size * scale, font.family.clone());
                    let width = r.width().max(1.0);
                    let mut job =
                        egui::text::LayoutJob::simple(label.clone(), font, text_color, width);
                    job.halign = align;
                    ui.painter().layout_job(job)
                };
                let mut galley = layout(ui, 1.0);
                // a word that is longer in another language ("Größe:") where
                // there is room for one line
                if galley.rows.len() > 1 && r.height() < 26.0 {
                    galley = [0.92, 0.84, 0.76]
                        .into_iter()
                        .map(|scale| layout(ui, scale))
                        .find(|g| g.rows.len() == 1)
                        .unwrap_or(galley);
                }
                let x = match align {
                    Align::Min => r.left(),
                    Align::Center => r.center().x,
                    Align::Max => r.right(),
                };
                ui.painter()
                    .galley(pos2(x, r.top() - 1.0), galley, text_color);
                // SS_NOTIFY: a text that answers clicks ("(?)" tips)
                if c.has_style("SS_NOTIFY") {
                    let resp =
                        ui.interact(r, ui.scope_id().with(("notify", &k)), egui::Sense::click());
                    crate::a11y::button(&resp, &spoken);
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        events.clicked = Some(k.clone());
                    }
                } else {
                    let id = ui.scope_id().with(("static", &k));
                    name_of_field = Some(crate::a11y::label(ui, id, r, &spoken));
                }
            }
            ControlKind::PushButton | ControlKind::DefPushButton => {
                // a label the program sets ("Undock") takes the template's place
                let label = match state.texts.get(&format!("{k}#label")) {
                    Some(t) => crate::native_lang::ui(t).into_owned(),
                    None => label,
                };
                // screen readers: a name for an arrow ("˄")
                let spoken = crate::a11y::control_name(&k, &label);
                let button = if c.kind == ControlKind::DefPushButton && ui.is_enabled() {
                    // the default button: filled with the accent
                    let accent = accent(ui.visuals());
                    let on = on_accent(ui.visuals());
                    egui::Button::new(egui::RichText::new(label).color(on))
                        .wrap()
                        .fill(accent)
                        .stroke(Stroke::new(1.0, accent))
                } else {
                    egui::Button::new(label).wrap()
                };
                let resp = ui.put(r, button);
                if let Some(name) = &spoken {
                    crate::a11y::rename(&resp, name);
                }
                if resp.clicked() {
                    events.clicked = Some(k);
                }
            }
            ControlKind::CheckBox => {
                let spoken = crate::a11y::control_name(&k, &label);
                let mut value = state.checked(&k);
                let resp = ui
                    .scope_builder(
                        UiBuilder::new()
                            .max_rect(r)
                            .layout(Layout::left_to_right(Align::Center)),
                        |ui| {
                            wrap_if_tall(ui, r);
                            ui.checkbox(&mut value, label)
                        },
                    )
                    .inner;
                if let Some(name) = &spoken {
                    crate::a11y::rename(&resp, name);
                }
                let tip = state.text(&format!("{k}#tip"));
                let resp = if tip.is_empty() {
                    resp
                } else {
                    resp.on_hover_text(tip)
                };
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
                        |ui| {
                            wrap_if_tall(ui, r);
                            ui.radio(selected, label)
                        },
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
                let frame = if borderless {
                    egui::Frame::NONE
                } else {
                    egui::Frame::NONE
                        .fill(field_bg)
                        .stroke(Stroke::new(1.0, border))
                        .corner_radius(RADIUS)
                };
                let resp = ui
                    .scope_builder(UiBuilder::new().max_rect(r), |ui| {
                        // a read-only text longer than its box scrolls (the
                        // licence of the About box)
                        if read_only && c.has_style("ES_MULTILINE") {
                            return frame
                                .show(ui, |ui| {
                                    ui.set_min_size(r.size() - vec2(2.0, 2.0));
                                    egui::ScrollArea::vertical()
                                        .id_salt((dlg.name.as_str(), k.as_str()))
                                        .max_height(r.height() - 2.0)
                                        // not 64 px at least: as tall as the box
                                        .min_scrolled_height(0.0)
                                        .auto_shrink(false)
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::TextEdit::multiline(text)
                                                    .desired_rows(1)
                                                    .interactive(false)
                                                    .frame(egui::Frame::NONE)
                                                    .margin(egui::Margin::symmetric(3, 1))
                                                    .desired_width(f32::INFINITY),
                                            )
                                        })
                                        .inner
                                })
                                .inner;
                        }
                        let mut edit = if c.has_style("ES_MULTILINE") {
                            // as tall as its box, not four rows at least
                            egui::TextEdit::multiline(text).desired_rows(1)
                        } else {
                            // one line: in the middle of the field, and
                            // centred or to the right as the template says
                            let align = if c.has_style("ES_CENTER") {
                                Align2::CENTER_CENTER
                            } else if c.has_style("ES_RIGHT") {
                                Align2::RIGHT_CENTER
                            } else {
                                Align2::LEFT_CENTER
                            };
                            egui::TextEdit::singleline(text).align(align)
                        };
                        if mono {
                            edit = edit.font(egui::TextStyle::Monospace);
                        }
                        // a token or a password shows as dots
                        if c.has_style("ES_PASSWORD") {
                            edit = edit.password(true);
                        }
                        ui.add_sized(
                            r.size(),
                            edit.interactive(!read_only)
                                .frame(if borderless {
                                    egui::Frame::NONE
                                } else {
                                    egui::Frame::NONE
                                        .fill(field_bg)
                                        .stroke(Stroke::new(1.0, border))
                                        .corner_radius(RADIUS)
                                })
                                .margin(egui::Margin::symmetric(3, 1)),
                        )
                    })
                    .inner;
                let resp = match name_of_field.take() {
                    Some(name) => resp.labelled_by(name),
                    None => resp,
                };
                if state.focus.as_deref() == Some(k.as_str()) {
                    resp.request_focus();
                    if !c.has_style("ES_MULTILINE") {
                        select_text(&resp, state.text(&k));
                    }
                    // a window's first frame only measures it: the focus is asked
                    // for again once the field is drawn
                    if ui.is_visible() && !ui.is_sizing_pass() {
                        state.focus = None;
                    }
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
                let items = crate::native_lang::combo(
                    &dlg.name,
                    c.id,
                    state.items.get(&k).cloned().unwrap_or_default(),
                );
                if crate::font_picker::is_font_list(&k) {
                    let mut sel = state.selected.get(&k).copied().unwrap_or(0);
                    let first = (k == crate::font_prefs::EDITOR)
                        .then_some(crate::installed_fonts::Kind::Mono);
                    let salt = (dlg.name.as_str(), k.as_str());
                    let label = name_of_field.take();
                    if crate::font_picker::combo(ui, salt, r, label, &items, &mut sel, first) {
                        events.changed = Some(k.clone());
                    }
                    state.selected.insert(k, sel);
                } else if c.has_style("CBS_DROPDOWNLIST") {
                    let mut sel = state.selected.get(&k).copied().unwrap_or(0);
                    let current = items.get(sel).cloned().unwrap_or_default();
                    let name = name_of_field.take();
                    ui.scope_builder(UiBuilder::new().max_rect(r), |ui| {
                        ui.spacing_mut().interact_size.y = r.height();
                        let combo = egui::ComboBox::from_id_salt((dlg.name.as_str(), k.as_str()))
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
                        let mut resp = combo.response;
                        if let Some(name) = name {
                            resp = resp.labelled_by(name);
                        }
                        let tip = state.text(&format!("{k}#tip"));
                        if !tip.is_empty() {
                            resp.on_hover_text(tip);
                        }
                    });
                    state.selected.insert(k, sel);
                } else {
                    // editable combo box: an edit field, and the list of its
                    // items (the history) behind the arrow
                    let (r, arrow) = if items.is_empty() {
                        (r, None)
                    } else {
                        let w = 16.0;
                        (
                            Rect::from_min_max(r.min, pos2(r.right() - w, r.bottom())),
                            Some(Rect::from_min_max(pos2(r.right() - w, r.top()), r.max)),
                        )
                    };
                    if let Some(a) = arrow {
                        let mut pick = None;
                        ui.scope_builder(UiBuilder::new().max_rect(a), |ui| {
                            ui.spacing_mut().button_padding = vec2(2.0, 0.0);
                            let history = ui.scroll_menu_button("⏷", |ui| {
                                for item in &items {
                                    if ui.button(item.as_str()).clicked() {
                                        pick = Some(item.clone());
                                    }
                                }
                            });
                            crate::a11y::rename(&history.response, "History");
                        });
                        if let Some(p) = pick {
                            state.texts.insert(k.clone(), p);
                            events.changed = Some(k.clone());
                        }
                    }
                    let name = name_of_field.take();
                    let text = state.texts.entry(k.clone()).or_default();
                    let resp = ui
                        .scope_builder(UiBuilder::new().max_rect(r), |ui| {
                            ui.add_sized(
                                r.size(),
                                if mono {
                                    egui::TextEdit::singleline(text)
                                        .font(egui::TextStyle::Monospace)
                                } else {
                                    egui::TextEdit::singleline(text)
                                }
                                .margin(egui::Margin::symmetric(3, 1)),
                            )
                        })
                        .inner;
                    // screen readers: named by the text before it ("Find what :")
                    let resp = match name {
                        Some(label) => resp.labelled_by(label),
                        None => resp,
                    };
                    if state.focus.as_deref() == Some(k.as_str()) {
                        resp.request_focus();
                        select_text(&resp, state.text(&k));
                        // a window's first frame only measures it: the focus is asked
                        // for again once the field is drawn
                        if ui.is_visible() && !ui.is_sizing_pass() {
                            state.focus = None;
                        }
                    }
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        events.submitted = Some(k.clone());
                        // The field keeps the keyboard, as on Windows: a screen
                        // reader would read all of the dialog again.
                        resp.request_focus();
                    }
                    if resp.has_focus() {
                        state.texts.insert(FIELD.to_string(), k.clone());
                        let back = |i: &mut egui::InputState| {
                            i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter)
                        };
                        if ui.input_mut(back) {
                            events.submitted_back = Some(k.clone());
                        }
                    }
                    if resp.changed() {
                        events.changed = Some(k);
                    }
                }
            }
            ControlKind::ListBox => {
                ui.painter()
                    .rect_filled(r, RADIUS, ui.visuals().extreme_bg_color);
                ui.painter()
                    .rect_stroke(r, RADIUS, Stroke::new(1.0, border), StrokeKind::Inside);
                let items = state.items.get(&k).cloned().unwrap_or_default();
                let mut sel = state.selected.get(&k).copied().unwrap_or(0);
                ui.scope_builder(UiBuilder::new().max_rect(r.shrink(1.0)), |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt((dlg.name.as_str(), k.as_str()))
                        .max_height(r.height() - 2.0)
                        .min_scrolled_height(0.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                                for (i, item) in items.iter().enumerate() {
                                    let shown = crate::native_lang::name(item);
                                    let resp = ui.selectable_label(i == sel, shown.as_ref());
                                    crate::tab_order::item(&resp, i == sel);
                                    if resp.clicked() {
                                        sel = i;
                                        events.changed = Some(k.clone());
                                    }
                                    // a double click acts on the item
                                    if resp.double_clicked() {
                                        events.submitted = Some(k.clone());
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
                    let text =
                        strip_link_markup(&crate::native_lang::control(&dlg.name, c.id, &c.text));
                    let rect = ui.painter().text(
                        r.left_top(),
                        Align2::LEFT_TOP,
                        text.clone(),
                        font.clone(),
                        link,
                    );
                    let resp = ui
                        .interact(
                            rect,
                            ui.scope_id().with(("link", k.as_str())),
                            egui::Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, &text));
                    if resp.hovered() {
                        ui.painter().line_segment(
                            [rect.left_bottom(), rect.right_bottom()],
                            Stroke::new(1.0, link),
                        );
                    }
                    if resp.clicked() {
                        events.clicked = Some(k.clone());
                    }
                }
                "colourpicker" => {
                    // a colour as "RRGGBB"; a click opens the picker
                    let hex = state.texts.entry(k.clone()).or_default();
                    let v = u32::from_str_radix(hex.trim(), 16).unwrap_or(0);
                    let mut rgb = [(v >> 16) as u8, (v >> 8) as u8, v as u8];
                    let resp = ui
                        .scope_builder(UiBuilder::new().max_rect(r), |ui| {
                            ui.spacing_mut().interact_size = r.size();
                            egui::widgets::color_picker::color_edit_button_srgb(ui, &mut rgb)
                        })
                        .inner;
                    if resp.changed() {
                        *hex = format!("{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
                        events.changed = Some(k.clone());
                    }
                }
                "msctls_trackbar32" => {
                    let (range, start) = slider_range(&k);
                    let value = state.sliders.entry(k.clone()).or_insert(start);
                    if !range.contains(value) {
                        *value = start;
                    }
                    let latches = crate::frame_rate::latches(&k).is_some();
                    let resp = ui
                        .scope_builder(UiBuilder::new().max_rect(r), |ui| {
                            ui.spacing_mut().slider_width = r.width() - 8.0;
                            let mut slider =
                                egui::Slider::new(&mut *value, range).show_value(false);
                            if latches {
                                slider = slider.step_by(1.0);
                            }
                            crate::theme::slider(ui, slider)
                        })
                        .inner;
                    if latches {
                        let (off, on) = (border, accent(ui.visuals()));
                        crate::frame_rate::marks(ui.painter(), resp.rect, *value, off, on);
                    }
                    // screen readers: a slider has no text of its own
                    let resp = match name_of_field.take() {
                        Some(label) => resp.labelled_by(label),
                        None => {
                            if let Some(name) = crate::a11y::control_name(&k, "") {
                                crate::a11y::rename(&resp, &name);
                            }
                            resp
                        }
                    };
                    if resp.changed() {
                        events.changed = Some(k);
                    }
                }
                crate::shortcuts::press::CLASS => {
                    // (it says what it is itself)
                    name_of_field = None;
                    crate::shortcuts::press::show(ui, r, &k, state, &mut events);
                }
                "syslistview32" => list_view(ui, dlg, c, r, &k, state, &mut events),
                "systabcontrol32" if state.items.contains_key(&k) => {
                    let items = state.items.get(&k).cloned().unwrap_or_default();
                    let mut sel = state.selected.get(&k).copied().unwrap_or(0);
                    // tabs are named as dialogs are (Find, Replace, ...)
                    let labels: Vec<String> = items
                        .iter()
                        .map(|i| strip_mnemonic(&crate::native_lang::title(i)))
                        .collect();
                    if let Some(i) = tabs(ui, r, &labels, sel, (dlg.name.as_str(), k.as_str())) {
                        sel = i;
                        events.changed = Some(k.clone());
                    }
                    state.selected.insert(k, sel);
                }
                _ => {
                    // tab controls and other owner-drawn areas
                    ui.painter()
                        .rect_filled(r, RADIUS, ui.visuals().extreme_bg_color);
                    ui.painter().rect_stroke(
                        r,
                        RADIUS,
                        Stroke::new(1.0, border),
                        StrokeKind::Inside,
                    );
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
            let still = crate::motion::off();
            let alpha = if still {
                1.0
            } else {
                ((until - now) / 0.5).clamp(0.0, 1.0) as f32
            };
            let mut r = rect_px(origin, c);
            if c.kind == ControlKind::ComboBox {
                r.set_height((13.0 * DLU_Y).round());
            }
            ui.painter().rect_stroke(
                r.expand(3.0),
                3.0,
                Stroke::new(2.0, roles().pointed.gamma_multiply(alpha)),
                StrokeKind::Outside,
            );
            if still {
                let left = std::time::Duration::from_secs_f64(until - now);
                ui.ctx().request_repaint_after(left);
            } else {
                ui.ctx().request_repaint();
            }
        }
    }
    events
}

/// A row of tabs across `r`: the selected one is underlined in the
/// accent, over a hairline along the bottom of `r`. Returns the tab that
/// was clicked, when it is not the selected one.
pub fn tabs(
    ui: &mut Ui,
    r: Rect,
    labels: &[String],
    sel: usize,
    salt: impl std::hash::Hash + std::fmt::Debug + Copy,
) -> Option<usize> {
    let font = font();
    let accent = accent(ui.visuals());
    let strong = ui.visuals().strong_text_color();
    let weak = ui.visuals().text_color();
    let line = ui.visuals().widgets.noninteractive.bg_stroke.color;
    let base = r.bottom();
    ui.painter()
        .hline(r.left()..=r.right(), base - 0.5, Stroke::new(1.0, line));
    // closer together where they do not fit otherwise
    let texts: f32 = labels
        .iter()
        .map(|l| {
            let g = ui.painter().layout_no_wrap(l.clone(), font.clone(), strong);
            g.size().x
        })
        .sum();
    let n = labels.len().max(1) as f32;
    // or, on a phone, smaller
    let k = ((r.width() - 8.0 * n) / texts.max(1.0)).clamp(0.6, 1.0);
    let font = FontId::new(font.size * k, font.family);
    let texts = texts * k;
    let pad = ((r.width() - texts) / n / 2.0).clamp(3.0, 10.0);
    let mut picked = None;
    let mut x = r.left();
    for (i, label) in labels.iter().enumerate() {
        let on = i == sel;
        let colour = if on { strong } else { weak };
        let galley = ui
            .painter()
            .layout_no_wrap(label.clone(), font.clone(), colour);
        let w = galley.size().x + 2.0 * pad;
        let tab = Rect::from_min_max(pos2(x, r.top()), pos2(x + w, base));
        let resp = ui.interact(
            tab,
            ui.scope_id().with((salt, "tab", i)),
            egui::Sense::click(),
        );
        crate::a11y::tab(&resp, label, on);
        if resp.hovered() && !on {
            ui.painter().rect_filled(
                tab.shrink2(vec2(1.0, 2.0)),
                RADIUS,
                ui.visuals().widgets.hovered.weak_bg_fill,
            );
        }
        ui.painter().galley(
            pos2(
                tab.left() + pad,
                tab.center().y - galley.size().y / 2.0 - 1.0,
            ),
            galley,
            colour,
        );
        if on {
            ui.painter().rect_filled(
                Rect::from_min_max(
                    pos2(tab.left() + 6.0, base - 3.0),
                    pos2(tab.right() - 6.0, base),
                ),
                1.5,
                accent,
            );
        }
        if resp.clicked() && !on {
            picked = Some(i);
        }
        x += w;
    }
    picked
}

/// A report-style list view: the rows of `state.items[k]` with their cells
/// separated by tabs, under the headers of `state.items["k#cols"]`. The
/// relative widths of the columns may be given in `state.items["k#widths"]`.
/// A click on a header reports `k#colN` as clicked; a double click or Enter
/// on a row reports `k` as submitted.
fn list_view(
    ui: &mut Ui,
    dlg: &Dialog,
    c: &Control,
    r: Rect,
    k: &str,
    state: &mut DialogState,
    events: &mut DialogEvents,
) {
    let visuals = ui.visuals().clone();
    let border = visuals.widgets.inactive.bg_stroke.color;
    ui.painter()
        .rect_filled(r, RADIUS, visuals.extreme_bg_color);
    ui.painter()
        .rect_stroke(r, RADIUS, Stroke::new(1.0, border), StrokeKind::Inside);
    let font = font();
    let cols = state
        .items
        .get(&format!("{k}#cols"))
        .cloned()
        .unwrap_or_default();
    let rows = state.items.get(k).cloned().unwrap_or_default();
    let ncols = cols.len().max(1);
    let weights: Vec<f32> = match state.items.get(&format!("{k}#widths")) {
        Some(w) if w.len() == ncols => w.iter().map(|x| x.parse().unwrap_or(1.0)).collect(),
        _ => vec![1.0; ncols],
    };
    let total: f32 = weights.iter().sum::<f32>().max(0.001);
    let inner = r.shrink(1.0);
    let mut xs = vec![inner.left()];
    for w in &weights {
        let last = *xs.last().unwrap();
        xs.push(last + inner.width() * w / total);
    }
    let row_h = 17.0;
    let mut top = inner.top();
    let header = !cols.is_empty() && !c.has_style("LVS_NOCOLUMNHEADER");
    if header {
        for (i, title) in cols.iter().enumerate() {
            let cell = Rect::from_min_max(pos2(xs[i], top), pos2(xs[i + 1], top + row_h + 2.0));
            let resp = ui.interact(
                cell,
                ui.scope_id().with((dlg.name.as_str(), k, "col", i)),
                egui::Sense::click(),
            );
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ColumnHeader, true, title));
            let fill = if resp.hovered() {
                visuals.widgets.hovered.weak_bg_fill
            } else {
                visuals.widgets.inactive.weak_bg_fill
            };
            ui.painter().rect_filled(cell, 0.0, fill);
            ui.painter().line_segment(
                [cell.right_top(), cell.right_bottom()],
                Stroke::new(1.0, border),
            );
            ui.painter().with_clip_rect(cell).text(
                cell.left_center() + vec2(5.0, 0.0),
                Align2::LEFT_CENTER,
                crate::native_lang::ui(title),
                font.clone(),
                visuals.text_color(),
            );
            if resp.clicked() {
                events.clicked = Some(format!("{k}#col{i}"));
            }
        }
        top += row_h + 2.0;
    }
    let body = Rect::from_min_max(pos2(inner.left(), top), inner.max);
    let single = c.has_style("LVS_SINGLESEL");
    // rows to show in red (the Shortcut Mapper's conflicts)
    let red = state
        .multi
        .get(&format!("{k}#red"))
        .cloned()
        .unwrap_or_default();
    let mut chosen = state.multi.get(k).cloned().unwrap_or_default();
    let mut anchor = state.selected.get(k).copied().unwrap_or(0);
    let mut submitted = false;
    ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
        egui::ScrollArea::both()
            .id_salt((dlg.name.as_str(), k, "rows"))
            .auto_shrink([false, false])
            .show_rows(ui, row_h, rows.len(), |ui, range| {
                for i in range {
                    let (rect, resp) = ui.allocate_exact_size(
                        vec2(body.width().max(xs[ncols] - xs[0]), row_h),
                        egui::Sense::click(),
                    );
                    let on = chosen.contains(&i);
                    crate::a11y::item(&resp, &rows[i].replace('\t', ", "), on);
                    if on {
                        ui.painter()
                            .rect_filled(rect, 0.0, visuals.selection.bg_fill);
                    } else if resp.hovered() {
                        ui.painter()
                            .rect_filled(rect, 0.0, visuals.widgets.hovered.weak_bg_fill);
                    }
                    let colour = if on {
                        visuals.selection.stroke.color
                    } else if red.contains(&i) {
                        roles().bad
                    } else {
                        visuals.text_color()
                    };
                    for (j, cell) in rows[i].split('\t').enumerate().take(ncols) {
                        let x0 = rect.left() + (xs[j] - xs[0]);
                        let x1 = rect.left() + (xs[j + 1] - xs[0]);
                        let clip =
                            Rect::from_min_max(pos2(x0, rect.top()), pos2(x1 - 2.0, rect.bottom()));
                        ui.painter().with_clip_rect(clip).text(
                            pos2(x0 + 4.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            cell,
                            font.clone(),
                            colour,
                        );
                    }
                    if resp.clicked() {
                        let m = ui.input(|i| i.modifiers);
                        if !single && m.shift {
                            chosen = (anchor.min(i)..=anchor.max(i)).collect();
                        } else if !single && m.command {
                            if !chosen.remove(&i) {
                                chosen.insert(i);
                            }
                            anchor = i;
                        } else {
                            chosen = [i].into();
                            anchor = i;
                        }
                        events.changed = Some(k.to_string());
                    }
                    if resp.double_clicked() {
                        chosen = [i].into();
                        anchor = i;
                        submitted = true;
                    }
                }
            });
    });
    if submitted {
        events.submitted = Some(k.to_string());
    }
    state.selected.insert(k.to_string(), anchor);
    state.multi.insert(k.to_string(), chosen);
}

/// Selects the text of a field that gets the keyboard from the program, as
/// Windows does: what is typed takes its place.
fn select_text(field: &egui::Response, text: &str) {
    use egui::text::{CCursor, CCursorRange};
    let mut state = egui::TextEdit::load_state(&field.ctx, field.id).unwrap_or_default();
    let all = CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()));
    state.cursor.set_char_range(Some(all));
    state.store(&field.ctx, field.id);
}

/// Shows a dialog template in a window of its own (see `os_window`). Returns the events and
/// keeps `open` up to date with the title bar's close button.
pub fn show_window(
    ctx: &egui::Context,
    dlg: &Dialog,
    title: &str,
    open: &mut bool,
    state: &mut DialogState,
    visible: &dyn Fn(&Control) -> bool,
    extra: impl FnOnce(&mut Ui, Pos2, &Dialog),
) -> DialogEvents {
    let mut events = DialogEvents::default();
    let docked = state.text("#dock") == "1";
    let native = crate::os_window::native(ctx) && !docked;
    // on a phone: its controls below each other
    let narrow = crate::narrow::dialog_width(ctx, dlg)
        .filter(|_| !native)
        .map(|width| crate::narrow::arrange(ctx, dlg, state, visible, width));
    let dlg = narrow.as_ref().unwrap_or(dlg);
    let placed: &dyn Fn(&Control) -> bool = &crate::narrow::placed;
    let visible = if narrow.is_some() { placed } else { visible };
    let mut size = size_px(dlg);
    // a shorter dialog (the Find dialog's resize toggle), in dialog units
    if let Some(h) = state
        .texts
        .get("#height_dlu")
        .filter(|_| narrow.is_none())
        .and_then(|h| h.parse::<f32>().ok())
    {
        size.y = size.y.min((h * DLU_Y).round());
    }
    // a see-through dialog (the Find dialog's Transparency)
    let opacity = state
        .texts
        .get("#opacity")
        .and_then(|o| o.parse::<f32>().ok())
        .unwrap_or(1.0);
    let screen = ctx.content_rect();
    // a dialog taller than the window scrolls
    let max_height = (screen.height() - 40.0).max(100.0);
    // in a window of its own the window is the dialog's frame
    let frame = if native {
        egui::Frame::NONE.fill(ctx.global_style().visuals.window_fill)
    } else {
        egui::Frame::window(&ctx.global_style())
            .inner_margin(0.0)
            .multiply_with_opacity(opacity)
    };
    let mut spec = crate::os_window::Spec::new(
        &dlg.name,
        crate::native_lang::title(title).into_owned(),
        vec2(size.x, size.y.min(max_height)),
    )
    .modal(crate::os_window::is_modal(&dlg.name));
    spec.opacity = opacity;
    spec.embedded = docked;
    let (_, shown) = crate::os_window::show(ctx, spec, open, frame, |ui| {
        if !native {
            ui.multiply_opacity(opacity);
        }
        apply_dialog_style(ui);
        let body = |ui: &mut Ui| {
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            events = show_controls(ui, dlg, rect.min, state, visible);
            extra(ui, rect.min, dlg);
        };
        if size.y > max_height {
            egui::ScrollArea::vertical()
                .max_height(max_height)
                .min_scrolled_height(max_height)
                .show(ui, body);
        } else {
            body(ui);
        }
    });
    // the Find dialog's Transparency "on losing focus"
    state.set_checked("#hovered", shown.focused);
    events.escape = shown.escape;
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
