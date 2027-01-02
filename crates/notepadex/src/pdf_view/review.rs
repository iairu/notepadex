//! What lies over the pages: links to follow, marks and comments to open,
//! and form fields to fill in; and the changes made with them.

use super::change::{self, By};
use super::content::{Field, FieldKind, Goal, Note, NoteKind};
use super::draw::{Drawing, Picture, Shape};
use super::look::{Markup, Rgb};
use super::pages::{From, Order};
use super::reader::Change;
use super::retext::NewLine;
use super::side::{note_colour, note_name};
use super::{Reach, View, POINTS};
use crate::app::App;
use crate::scroll_menu::ResponseExt as _;
use egui::{pos2, vec2, Color32, Pos2, Rect, Sense, Stroke, Ui};
use hayro::hayro_syntax::object::ObjectIdentifier;

/// The colours to mark with.
pub const COLOURS: [(&str, Rgb); 6] = [
    ("Yellow", [1.0, 0.87, 0.25]),
    ("Green", [0.6, 0.9, 0.45]),
    ("Blue", [0.5, 0.8, 1.0]),
    ("Pink", [1.0, 0.65, 0.8]),
    ("Orange", [1.0, 0.72, 0.35]),
    ("Red", [0.93, 0.25, 0.2]),
];

/// What the pointer does on the pages.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tool {
    /// Selects text.
    #[default]
    Select,
    /// Marks the text it is dragged over.
    Mark(Markup),
    /// Puts a comment where it clicks.
    Comment,
    /// Changes the text and pictures of the page itself.
    Change,
    /// Draws a shape, or puts a text box.
    Draw(Shape),
    /// Puts a frame around what is kept of a page.
    Crop,
}

/// Pieces of text (as shown) on the pages they are on.
pub type Places = Vec<(usize, Vec<Rect>)>;

/// A change of the file.
pub enum Edit {
    Mark(Markup, Places, usize, String),
    Comment(usize, Pos2, usize, String),
    Change(usize, ObjectIdentifier, Option<String>, Option<usize>),
    Reply(usize, ObjectIdentifier, String),
    Remove(usize, ObjectIdentifier),
    Fill(usize, ObjectIdentifier, Vec<String>),
    /// The page, which of its lines, what that reads now.
    Line(usize, usize, String, NewLine),
    /// The page, which of its pictures, where that is and is to be.
    Picture(usize, usize, Rect, Option<Rect>),
    Draw(usize, Option<ObjectIdentifier>, Box<Drawing>),
    Stamp(usize, Rect, Box<Picture>),
    Turn(Vec<usize>, i32),
    /// What is cut off the pages: left, top, right, bottom.
    Crop(Vec<usize>, [f32; 4]),
    Uncrop(Vec<usize>),
    /// The new order, and the page to show.
    Order(Order, usize),
}

/// What a card is about.
pub enum Subject {
    /// Text to be highlighted with a comment.
    Text(Places),
    /// A place to put a comment at.
    Spot(Pos2),
    Note(ObjectIdentifier),
}

/// The window with a comment.
pub struct Card {
    pub subject: Subject,
    pub page: usize,
    /// Where it belongs on the page.
    pub at: Rect,
    pub text: String,
    pub reply: String,
    pub focus: bool,
}

impl Card {
    pub fn note(&self) -> Option<ObjectIdentifier> {
        match self.subject {
            Subject::Note(id) => Some(id),
            _ => None,
        }
    }
}

/// The field being typed in.
pub struct Typing {
    pub widget: ObjectIdentifier,
    pub text: String,
    pub focus: bool,
}

/// What happened over the pages.
#[derive(Default)]
pub struct Did {
    pub goal: Option<Goal>,
    pub edits: Vec<Edit>,
    /// Select the text of a comment to copy it, an address...
    pub copy: Option<String>,
}

pub fn screen(page: Rect, zoom: f32, r: Rect) -> Rect {
    let k = POINTS * zoom;
    Rect::from_min_max(
        page.min + r.min.to_vec2() * k,
        page.min + r.max.to_vec2() * k,
    )
}

fn widget_id(ui: &Ui, id: ObjectIdentifier) -> egui::Id {
    ui.scope_id()
        .with(("pdf_field", id.obj_number, id.gen_number))
}

/// The links, comments and fields of page `i`, which is at `page`.
pub fn overlay(ui: &mut Ui, v: &mut View, i: usize, page: Rect, zoom: f32, did: &mut Did) {
    v.read_extras(i);
    let Some(extras) = v.extras.get(&i).cloned() else {
        return;
    };
    let clip = ui.clip_rect();
    // while something is drawn or the page is changed, it is not used
    let used = !matches!(v.tool, Tool::Draw(_) | Tool::Change | Tool::Crop);
    for (n, link) in extras.links.iter().enumerate().filter(|_| used) {
        for (k, r) in link.rects.iter().enumerate() {
            let r = screen(page, zoom, *r);
            if !r.intersects(clip) {
                continue;
            }
            let id = ui.scope_id().with(("pdf_link", i, n, k));
            let resp = ui.interact(r, id, Sense::click());
            let label = match &link.goal {
                Goal::Url(u) => u.clone(),
                Goal::Place(p) => crate::said!("Page {}", p.page + 1),
                Goal::NextPage => crate::native_lang::ui("Next Page").into_owned(),
                Goal::PreviousPage => crate::native_lang::ui("Previous Page").into_owned(),
                Goal::FirstPage => crate::native_lang::ui("First Page").into_owned(),
                Goal::LastPage => crate::native_lang::ui("Last Page").into_owned(),
            };
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, &label));
            if resp.hovered() || resp.has_focus() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                ui.painter()
                    .rect_filled(r, 2.0, Color32::from_rgba_unmultiplied(0, 100, 255, 28));
            }
            if resp.clicked() && v.tool == Tool::Select {
                did.goal = Some(link.goal.clone());
            }
            if let Goal::Url(u) = &link.goal {
                resp.scroll_context_menu(|ui| {
                    if ui.button("Copy Link Address").clicked() {
                        did.copy = Some(u.clone());
                        ui.close();
                    }
                });
            }
            resp.on_hover_text(label);
        }
    }
    for n in extras.notes.iter().filter(|n| n.reply_to.is_none()) {
        note(ui, v, n, page, zoom, did);
    }
    for f in extras.fields.iter().filter(|_| used) {
        field(
            ui,
            v,
            i,
            f,
            &extras.fields,
            screen(page, zoom, f.rect),
            zoom,
            did,
        );
    }
}

fn note(ui: &mut Ui, v: &mut View, n: &Note, page: Rect, zoom: f32, did: &mut Did) {
    let rects: Vec<Rect> = match n.quads.is_empty() {
        true => vec![screen(page, zoom, n.rect)],
        false => n.quads.iter().map(|q| screen(page, zoom, *q)).collect(),
    };
    let colour = note_colour(n);
    if !n.drawn {
        // the file leaves the drawing to the reader
        let p = ui.painter();
        for r in &rects {
            match n.kind {
                NoteKind::Mark(Markup::Highlight) => {
                    p.rect_filled(*r, 0.0, colour.gamma_multiply(0.4));
                }
                NoteKind::Mark(kind) => {
                    let y = match kind {
                        Markup::Strikeout => r.center().y,
                        _ => r.bottom() - 1.0,
                    };
                    p.hline(r.x_range(), y, Stroke::new(1.5, colour));
                }
                NoteKind::Text => {
                    let r = Rect::from_min_size(r.min, vec2(18.0, 15.0) * zoom.max(0.5));
                    p.rect(
                        r,
                        3.0,
                        colour,
                        Stroke::new(1.0, Color32::DARK_GRAY),
                        egui::StrokeKind::Inside,
                    );
                    for y in [0.3, 0.5, 0.7] {
                        let y = r.top() + r.height() * y;
                        p.hline(
                            r.shrink(3.0).x_range(),
                            y,
                            Stroke::new(1.0, Color32::DARK_GRAY),
                        );
                    }
                }
                NoteKind::Other => {
                    p.rect_stroke(*r, 0.0, Stroke::new(1.0, colour), egui::StrokeKind::Inside);
                }
            }
        }
    }
    let Some(id) = n.id else {
        return;
    };
    // the tools take care of it (super::edit)
    if matches!(v.tool, Tool::Draw(_) | Tool::Crop) || (v.edit.on && n.drawing.is_some()) {
        return;
    }
    let open = v.card.as_ref().and_then(|c| c.note()) == Some(id);
    for (k, r) in rects.iter().enumerate() {
        if !r.intersects(ui.clip_rect()) {
            continue;
        }
        let wid = ui.scope_id().with(("pdf_note", id.obj_number, k));
        let resp = ui.interact(*r, wid, Sense::click());
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                true,
                format!("{}: {}", note_name(n), n.text),
            )
        });
        if open || resp.has_focus() {
            ui.painter().rect_stroke(
                r.expand(1.0),
                2.0,
                Stroke::new(1.5, Color32::from_rgb(0, 100, 220)),
                egui::StrokeKind::Outside,
            );
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            v.open_note(n.page, id);
        }
        resp.scroll_context_menu(|ui| {
            if ui.button("Edit Comment…").clicked() {
                v.open_note(n.page, id);
                ui.close();
            }
            let words = match n.text.is_empty() {
                true => v.marked_text(n),
                false => n.text.clone(),
            };
            if ui
                .add_enabled(!words.is_empty(), egui::Button::new("Copy Text"))
                .clicked()
            {
                did.copy = Some(words);
                ui.close();
            }
            if ui.button("Delete").clicked() {
                did.edits.push(Edit::Remove(n.page, id));
                ui.close();
            }
        });
        if !n.text.trim().is_empty() && !open {
            let head = match n.author.is_empty() {
                true => String::new(),
                false => format!("{}\n", n.author),
            };
            resp.on_hover_text(format!("{head}{}", n.text));
        }
    }
}

/// The fields that can be filled in, for Tab.
fn next_field(fields: &[Field], from: ObjectIdentifier, back: bool) -> Option<ObjectIdentifier> {
    let all: Vec<ObjectIdentifier> = fields
        .iter()
        .filter(|f| !f.read_only)
        .map(|f| f.widget)
        .collect();
    let i = all.iter().position(|w| *w == from)?;
    match back {
        true => i.checked_sub(1).map(|i| all[i]),
        false => all.get(i + 1).copied(),
    }
}

#[allow(clippy::too_many_arguments)]
fn field(
    ui: &mut Ui,
    v: &mut View,
    page: usize,
    f: &Field,
    all: &[Field],
    r: Rect,
    zoom: f32,
    did: &mut Did,
) {
    if f.read_only || (!r.intersects(ui.clip_rect()) && v.next_field != Some(f.widget)) {
        return;
    }
    let id = widget_id(ui, f.widget);
    let typing = v.typing.as_ref().is_some_and(|t| t.widget == f.widget);
    let asked = v.next_field == Some(f.widget);
    if asked {
        v.next_field = None;
        ui.scroll_to_rect(r.expand(40.0), None);
    }
    // Tab goes from field to field, whatever else is on the page
    let mut tab = None;
    if ui.memory(|m| m.has_focus(id)) {
        crate::tab_order::leave(ui.ctx());
        ui.input_mut(|i| {
            if i.consume_key(egui::Modifiers::SHIFT, egui::Key::Tab) {
                tab = Some(true);
            } else if i.consume_key(egui::Modifiers::NONE, egui::Key::Tab) {
                tab = Some(false);
            }
        });
    }
    if typing {
        type_in(ui, v, page, f, r, zoom, tab.is_some(), did);
    } else {
        let resp = ui.interact(r, id, Sense::click());
        let kind = match &f.kind {
            FieldKind::Text { .. } => egui::Role::TextInput,
            FieldKind::Check { .. } => egui::Role::CheckBox,
            FieldKind::Radio { .. } => egui::Role::RadioButton,
            FieldKind::Choice { .. } => egui::Role::ComboBox,
        };
        resp.widget_info(|| match &f.kind {
            FieldKind::Check { .. } | FieldKind::Radio { .. } => {
                egui::WidgetInfo::selected(kind, true, f.is_on(), &f.label)
            }
            _ => {
                let mut info = egui::WidgetInfo::labeled(kind, true, &f.label);
                info.current_text_value = Some(f.values.join(", "));
                info
            }
        });
        let strength = if resp.hovered() { 60 } else { 34 };
        ui.painter().rect_filled(
            r,
            0.0,
            Color32::from_rgba_unmultiplied(60, 120, 255, strength),
        );
        if asked {
            resp.request_focus();
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(
                r,
                0.0,
                Stroke::new(1.5, Color32::from_rgb(0, 100, 220)),
                egui::StrokeKind::Outside,
            );
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(match &f.kind {
                FieldKind::Text { .. } => egui::CursorIcon::Text,
                _ => egui::CursorIcon::PointingHand,
            });
        }
        match &f.kind {
            FieldKind::Text { .. } => {
                if resp.clicked() || asked {
                    v.typing = Some(Typing {
                        widget: f.widget,
                        text: f.value().to_string(),
                        focus: true,
                    });
                    ui.ctx().request_repaint();
                }
            }
            FieldKind::Check { on } => {
                if resp.clicked() {
                    let state = if f.is_on() { "Off" } else { on };
                    did.edits
                        .push(Edit::Fill(page, f.widget, vec![state.to_string()]));
                }
            }
            FieldKind::Radio { on } => {
                if resp.clicked() && !f.is_on() {
                    did.edits
                        .push(Edit::Fill(page, f.widget, vec![on.to_string()]));
                }
            }
            FieldKind::Choice { .. } => choices(v, page, f, &resp, did),
        }
        if !f.label.is_empty() {
            resp.on_hover_text(&f.label);
        }
    }
    if let Some(back) = tab {
        v.next_field = next_field(all, f.widget, back);
        ui.ctx().request_repaint();
    }
}

/// The entries of a list to choose from.
fn choices(v: &mut View, page: usize, f: &Field, resp: &egui::Response, did: &mut Did) {
    let FieldKind::Choice {
        options,
        edit,
        multi,
        ..
    } = &f.kind
    else {
        return;
    };
    egui::Popup::menu(resp)
        .width(resp.rect.width().max(120.0))
        .close_behavior(match multi {
            true => egui::PopupCloseBehavior::CloseOnClickOutside,
            false => egui::PopupCloseBehavior::CloseOnClick,
        })
        .show(|ui| {
            crate::scroll_menu::fit(ui, |ui| {
                for (value, shown) in options {
                    let on = f.values.contains(value);
                    if ui.selectable_label(on, shown).clicked() {
                        let values = match (multi, on) {
                            (true, true) => {
                                f.values.iter().filter(|v| *v != value).cloned().collect()
                            }
                            (true, false) => {
                                // in the order of the list
                                options
                                    .iter()
                                    .map(|o| &o.0)
                                    .filter(|o| *o == value || f.values.contains(o))
                                    .cloned()
                                    .collect()
                            }
                            _ => vec![value.clone()],
                        };
                        did.edits.push(Edit::Fill(page, f.widget, values));
                    }
                }
                if *edit {
                    ui.separator();
                    if ui.button("Type Something Else…").clicked() {
                        v.typing = Some(Typing {
                            widget: f.widget,
                            text: f.value().to_string(),
                            focus: true,
                        });
                    }
                }
            });
        });
}

/// The text of a field, being typed.
#[allow(clippy::too_many_arguments)]
fn type_in(
    ui: &mut Ui,
    v: &mut View,
    page: usize,
    f: &Field,
    r: Rect,
    zoom: f32,
    leave: bool,
    did: &mut Did,
) {
    let Some(t) = v.typing.as_mut() else {
        return;
    };
    let (lines, password, max) = match &f.kind {
        FieldKind::Text {
            lines,
            password,
            max,
            ..
        } => (*lines, *password, *max),
        _ => (false, false, None),
    };
    let size = match f.look.size > 0.0 {
        true => f.look.size as f32,
        false if lines => 12.0,
        false => (f.rect.height() / 1.3).clamp(4.0, 12.0),
    };
    let size = (size * POINTS * zoom).clamp(6.0, 96.0);
    let id = widget_id(ui, f.widget);
    let font = match f.look.courier {
        true => egui::FontId::monospace(size),
        false => crate::dialog::content_font(ui.ctx(), size),
    };
    let edit = match lines {
        true => egui::TextEdit::multiline(&mut t.text),
        false => egui::TextEdit::singleline(&mut t.text),
    };
    let align = match f.look.align {
        1 => egui::Align::Center,
        2 => egui::Align::Max,
        _ => egui::Align::Min,
    };
    let margin = vec2(2.0, 0.0);
    let edit = edit
        .id(id)
        .font(font)
        .password(password)
        .text_color(Color32::BLACK)
        .background_color(Color32::WHITE)
        .margin(margin)
        .align(egui::Align2([
            align,
            match lines {
                true => egui::Align::Min,
                false => egui::Align::Center,
            },
        ]))
        .char_limit(max.unwrap_or(usize::MAX))
        .desired_width(r.width() - 2.0 * margin.x)
        .min_size(r.size());
    ui.painter().rect_filled(r, 0.0, Color32::WHITE);
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(r));
    inner.set_clip_rect(r.expand(2.0).intersect(ui.clip_rect()));
    let resp = inner.add(edit);
    let label = f.label.clone();
    resp.ctx
        .accesskit_node_builder(resp.id, |n| n.set_label(label));
    if std::mem::take(&mut t.focus) {
        resp.request_focus();
        // what is there is typed over
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
            let all = egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(t.text.chars().count()),
            );
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), id);
        }
        return;
    }
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if resp.lost_focus() || leave || !resp.has_focus() {
        let t = v.typing.take().unwrap();
        if t.text != f.value() && !escape {
            did.edits.push(Edit::Fill(page, f.widget, vec![t.text]));
        }
        if leave {
            resp.surrender_focus();
        }
    }
}

/// The window of the comment that is open, near its place on the page.
pub fn card(
    ctx: &egui::Context,
    v: &mut View,
    colour: &mut usize,
    area: Rect,
    page: Option<(Rect, f32)>,
    did: &mut Did,
) {
    let Some(mut card) = v.card.take() else {
        return;
    };
    let note = card.note().and_then(|id| v.note(card.page, id).cloned());
    if card.note().is_some() && note.is_none() {
        // undone, or deleted
        return;
    }
    let width = 280.0;
    // below it, so that the text can be read
    let at = match page {
        Some((page, zoom)) => {
            let r = screen(page, zoom, card.at);
            pos2(r.left(), r.bottom() + 8.0)
        }
        None => area.center(),
    };
    let title = match &note {
        Some(n) => note_name(n).to_string(),
        None => crate::native_lang::ui("New comment").into_owned(),
    };
    let mut open = true;
    let mut keep = true;
    let replies: Vec<Note> = note
        .as_ref()
        .map(|n| v.replies(n).cloned().collect())
        .unwrap_or_default();
    let shown = egui::Window::new(title)
        .id(egui::Id::unique((
            "pdf_card",
            card.page,
            card.note().map(|n| n.obj_number),
        )))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(at)
        .default_width(width - 20.0)
        .constrain_to(area)
        .show(ctx, |ui| {
            ui.set_width(width - 20.0);
            if let Some(n) = &note {
                let by: Vec<&str> = [n.author.as_str(), n.date.as_str()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect();
                if !by.is_empty() {
                    ui.weak(by.join("  ·  "));
                }
            }
            let edit = egui::TextEdit::multiline(&mut card.text)
                .id_salt("pdf_card_text")
                .hint_text("Write a comment")
                .desired_rows(3)
                .desired_width(f32::INFINITY);
            let resp = ui.add(edit);
            if std::mem::take(&mut card.focus) {
                resp.request_focus();
            }
            let send = ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
            // the colours
            let can_colour = note.as_ref().is_none_or(|n| n.kind != NoteKind::Other);
            if can_colour {
                ui.horizontal(|ui| {
                    for (i, (name, c)) in COLOURS.iter().enumerate() {
                        let on = match &note {
                            Some(n) => n.colour.is_some_and(|m| near(m, *c)),
                            None => *colour == i,
                        };
                        if swatch(ui, name, *c, on).clicked() {
                            *colour = i;
                            if let Some(id) = card.note() {
                                did.edits.push(Edit::Change(card.page, id, None, Some(i)));
                            }
                        }
                    }
                });
            }
            for r in &replies {
                ui.separator();
                ui.horizontal(|ui| {
                    ui.weak(match r.author.is_empty() {
                        true => "Reply",
                        false => r.author.as_str(),
                    });
                    if let Some(id) = r.id {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Delete").clicked() {
                                did.edits.push(Edit::Remove(r.page, id));
                            }
                        });
                    }
                });
                ui.label(&r.text);
            }
            if note.is_some() {
                ui.separator();
                ui.add(
                    egui::TextEdit::singleline(&mut card.reply)
                        .id_salt("pdf_card_reply")
                        .hint_text("Reply")
                        .desired_width(f32::INFINITY),
                );
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let label = if note.is_some() {
                    "Save"
                } else {
                    "Add Comment"
                };
                if ui
                    .button(label)
                    .on_hover_text(crate::shortcuts::shown("Ctrl+Enter"))
                    .clicked()
                    || send
                {
                    let text = card.text.trim_end().to_string();
                    match (&card.subject, &note) {
                        (Subject::Note(id), Some(n)) => {
                            if text != n.text.trim_end() {
                                did.edits
                                    .push(Edit::Change(card.page, *id, Some(text), None));
                            }
                            let reply = card.reply.trim();
                            if !reply.is_empty() {
                                did.edits
                                    .push(Edit::Reply(card.page, *id, reply.to_string()));
                            }
                        }
                        (Subject::Text(places), _) => did.edits.push(Edit::Mark(
                            Markup::Highlight,
                            places.clone(),
                            *colour,
                            text,
                        )),
                        (Subject::Spot(at), _) => {
                            did.edits.push(Edit::Comment(card.page, *at, *colour, text));
                        }
                        _ => {}
                    }
                    keep = false;
                }
                if let Some(id) = card.note() {
                    if ui.button("Delete").clicked() {
                        did.edits.push(Edit::Remove(card.page, id));
                        keep = false;
                    }
                } else if ui.button("Cancel").clicked() {
                    keep = false;
                }
            });
        });
    let inside = shown.is_some_and(|s| s.response.contains_pointer());
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && (inside || !keep || page.is_some()) {
        keep = false;
    }
    if open && keep {
        v.card = Some(card);
    }
}

fn near(a: Rgb, b: Rgb) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02)
}

/// A button with a colour.
pub fn swatch(ui: &mut Ui, name: &str, c: Rgb, on: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
    let part = |v: f64| (v * 255.0).round() as u8;
    let fill = Color32::from_rgb(part(c[0]), part(c[1]), part(c[2]));
    let p = ui.painter();
    p.circle_filled(r.center(), 7.5, fill);
    if on || resp.hovered() || resp.has_focus() {
        let stroke = Stroke::new(if on { 2.0 } else { 1.0 }, ui.visuals().text_color());
        p.circle_stroke(r.center(), 9.0, stroke);
    }
    resp.on_hover_text(name)
}

// ----- making the changes -------------------------------------------------------

/// Makes `edit` in the document of tab `index`.
pub fn apply(app: &mut App, ctx: &egui::Context, index: usize, edit: Edit) {
    if let Err(e) = try_apply(app, index, edit) {
        app.notify(ctx, format!("The PDF was not changed: {e}"));
    }
}

fn try_apply(app: &mut App, index: usize, edit: Edit) -> Result<(), String> {
    super::ready(app, index)?;
    let by = By {
        author: app.collab.author(),
        date: change::pdf_date(
            web_time::SystemTime::now()
                .duration_since(web_time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
        ),
    };
    let tab_id = app.tabs[index].id;
    let v = app.pdfs.views.get(&tab_id).ok_or("it is not open")?;
    let doc = v.doc.as_ref().map_err(|e| e.clone())?;
    let gone = || "the comment is gone".to_string();
    let change = match &edit {
        Edit::Mark(kind, places, c, words) => Change::Mark {
            kind: *kind,
            places: places.clone(),
            colour: COLOURS[*c].1,
            words: words.clone(),
        },
        Edit::Comment(page, at, c, words) => Change::Comment {
            page: *page,
            at: *at,
            colour: COLOURS[*c].1,
            words: words.clone(),
        },
        Edit::Change(page, id, words, c) => Change::Note {
            note: v.note(*page, *id).ok_or_else(gone)?.clone(),
            words: words.clone(),
            colour: c.map(|c| COLOURS[c].1),
        },
        Edit::Reply(page, id, words) => Change::Reply {
            to: v.note(*page, *id).ok_or_else(gone)?.clone(),
            words: words.clone(),
        },
        Edit::Remove(page, id) => {
            let n = v.note(*page, *id).ok_or_else(gone)?;
            // with the answers to it
            let ids = std::iter::once(*id).chain(v.replies(n).filter_map(|r| r.id));
            Change::Remove {
                page: *page,
                ids: ids.map(|id| (id.obj_number, id.gen_number)).collect(),
            }
        }
        Edit::Fill(page, widget, values) => {
            let f = v
                .extras
                .get(page)
                .and_then(|e| e.fields.iter().find(|f| f.widget == *widget))
                .ok_or("the field is gone")?;
            Change::Fill {
                field: Box::new(f.clone()),
                values: values.clone(),
            }
        }
        Edit::Line(page, which, old, new) => Change::Line {
            page: *page,
            which: *which,
            old: old.clone(),
            new: new.clone(),
        },
        Edit::Picture(page, which, old, to) => Change::Picture {
            page: *page,
            which: *which,
            old: *old,
            to: *to,
        },
        Edit::Draw(page, id, drawing) => Change::Draw {
            page: *page,
            id: id.map(|id| (id.obj_number, id.gen_number)),
            drawing: (**drawing).clone(),
        },
        Edit::Stamp(page, at, picture) => Change::Stamp {
            page: *page,
            at: *at,
            picture: (**picture).clone(),
        },
        Edit::Turn(pages, by) => Change::Turn(pages.clone(), *by),
        Edit::Crop(pages, margins) => Change::Crop(pages.clone(), *margins),
        Edit::Uncrop(pages) => Change::Uncrop(pages.clone()),
        Edit::Order(new, _) => Change::Order(new.clone()),
    };
    let added = doc.change(change, &by)?;
    let reach = match &edit {
        Edit::Mark(_, places, ..) if places.len() == 1 => Reach::Over(places[0].0),
        // more than one page
        Edit::Mark(_, places, ..) => {
            let pages: Vec<usize> = places.iter().map(|p| p.0).collect();
            super::append(app, index, &added, Reach::Over(pages[0]))?;
            if let Some(v) = app.pdfs.views.get_mut(&tab_id) {
                for p in &pages[1..] {
                    v.changed(*p);
                }
            }
            return Ok(());
        }
        Edit::Comment(page, ..)
        | Edit::Change(page, ..)
        | Edit::Reply(page, ..)
        | Edit::Remove(page, _)
        | Edit::Draw(page, ..)
        | Edit::Stamp(page, ..) => Reach::Over(*page),
        // (a field may be on more than one page)
        Edit::Fill(page, ..) => Reach::Fields(*page),
        Edit::Line(page, ..) | Edit::Picture(page, ..) => Reach::Text(*page),
        Edit::Turn(..) | Edit::Crop(..) | Edit::Uncrop(_) => Reach::Pages(None),
        Edit::Order(new, here) => {
            let from = |p: &From| match p {
                From::Here(i) => Some(*i),
                _ => None,
            };
            Reach::Pages(Some((new.pages.iter().map(from).collect(), *here)))
        }
    };
    super::append(app, index, &added, reach)?;
    if let Some(v) = app.pdfs.views.get_mut(&tab_id) {
        match &edit {
            Edit::Draw(page, id, d) => {
                v.edit.ghost(*page, d);
                if id.is_none() && v.tool == Tool::Change {
                    super::edit::choose_last(v, *page);
                }
            }
            Edit::Stamp(page, ..) => super::edit::choose_last(v, *page),
            _ => {}
        }
    }
    Ok(())
}
