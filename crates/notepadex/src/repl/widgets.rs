//! Draws the widgets of ipywidgets (nex_kernel::widgets) under the cell
//! that shows them, and changes their values as they are used. Without
//! their kernel (a notebook just opened, the web app) they show greyed.
//!
//! Widgets that bring JavaScript of their own (anywidget, ipympl) have no
//! twin here and say so.

use super::blocks::{self, Act, Block, Kind};
use super::{colours, decode, picture_of, Picture, PictureState};
use crate::theme::Theme;
use egui::{pos2, vec2, Color32, Rect, Sense, Stroke, Ui};
use nex_kernel::output::{Row, RowKind};
use nex_kernel::widgets::{Model, Widgets};
use nex_kernel::Output;
use serde_json::{json, Value};
use std::collections::HashMap;

/// Boxes nested deeper are left out: a box can hold itself.
const DEEPEST: usize = 24;
/// The room of the text before a widget.
const LABEL: f32 = 96.0;
/// The width of a widget that does not say.
const WIDE: f32 = 220.0;

/// What drawing needs beside the widgets.
pub struct Pen<'a> {
    pub theme: &'a Theme,
    pub acts: &'a mut Vec<Act>,
    pub markdown: &'a mut egui_commonmark::CommonMarkCache,
    /// The pictures, text and tables of the widgets that have such.
    pub drawn: &'a mut HashMap<String, Drawn>,
}

/// What a widget shows, made again when the widget changes.
pub struct Drawn {
    rev: u64,
    items: Vec<Item>,
}

enum Item {
    Rows(Vec<Row>),
    Picture(Picture),
    Blocks(Vec<Block>),
}

/// An output's picture, decoded, or its blocks, or its text.
fn item(ctx: &egui::Context, o: &Output) -> Item {
    let blocks = blocks::of_output(o);
    if !blocks.is_empty() {
        return Item::Blocks(blocks);
    }
    if let Some(mut p) = picture_of(o) {
        if let Ok(image) = decode(o, &p, ctx.pixels_per_point()) {
            p.state = PictureState::Ready {
                see_through: image.pixels().iter().any(|c| c.a() < 255),
                // `Store::seen` (textures::Seen) forgets it after a driver reset
                texture: ctx.load_texture("repl", image, egui::TextureOptions::LINEAR),
            };
            return Item::Picture(p);
        }
    }
    Item::Rows(o.rows())
}

/// The items of a widget with content of its own.
fn items_of(ctx: &egui::Context, m: &Model) -> Vec<Item> {
    match m.name() {
        "OutputModel" => m.outputs.iter().map(|o| item(ctx, o)).collect(),
        "ImageModel" => {
            use base64::Engine;
            let Some(bytes) = m.bytes.get("value") else {
                return Vec::new();
            };
            let mime = match m.text("format") {
                "svg" | "svg+xml" => "image/svg+xml",
                "jpg" | "jpeg" => "image/jpeg",
                "gif" => "image/gif",
                _ => "image/png",
            };
            let data = if mime == "image/svg+xml" {
                String::from_utf8_lossy(bytes).into_owned()
            } else {
                base64::engine::general_purpose::STANDARD.encode(bytes)
            };
            // the size it is shown at, when the widget says
            let size = |k: &str| m.text(k).trim_end_matches("px").parse::<f64>().ok();
            let shown = json!({
                "data": {mime: data},
                "metadata": {mime: {"width": size("width"), "height": size("height")}},
            });
            let o = Output::from_message("display_data", &shown);
            o.iter().map(|o| item(ctx, o)).collect()
        }
        _ => vec![Item::Blocks(blocks::of_html(m.text("value")))],
    }
}

fn content(ui: &mut Ui, w: &mut Widgets, id: &str, pen: &mut Pen, depth: usize) {
    let Some(m) = w.get(id) else { return };
    let mut drawn = match pen.drawn.remove(id) {
        Some(d) if d.rev == m.rev => d,
        _ => Drawn {
            rev: m.rev,
            items: items_of(ui.ctx(), m),
        },
    };
    for (i, item) in drawn.items.iter_mut().enumerate() {
        ui.push_id(i, |ui| match item {
            Item::Rows(rows) => text_rows(ui, rows),
            Item::Picture(p) => {
                let PictureState::Ready {
                    texture,
                    see_through,
                } = &p.state
                else {
                    return;
                };
                let size = crate::live_images::fit(p.size, ui.available_width());
                let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                if *see_through && !p.for_dark && ui.visuals().dark_mode {
                    ui.painter().rect_filled(r, 0.0, Color32::WHITE);
                }
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                ui.painter().image(texture.id(), r, uv, Color32::WHITE);
            }
            Item::Blocks(blocks) => {
                for (n, b) in blocks.iter_mut().enumerate() {
                    ui.push_id(n, |ui| block(ui, w, b, pen, depth));
                }
            }
        });
    }
    pen.drawn.insert(id.to_string(), drawn);
}

/// Text a widget caught, the end of it when it is long.
fn text_rows(ui: &mut Ui, rows: &[Row]) {
    const MOST: usize = 200;
    let c = colours(ui.visuals().dark_mode);
    if rows.len() > MOST {
        ui.weak(format!("({} earlier lines)", rows.len() - MOST));
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    for r in &rows[rows.len().saturating_sub(MOST)..] {
        let fore = match r.kind {
            RowKind::Stdout => c.stdout,
            RowKind::Stderr => c.stderr,
            RowKind::Result => c.result,
            RowKind::Media => c.media,
            RowKind::Error => c.error,
        };
        ui.label(egui::RichText::new(&r.text).monospace().color(fore));
    }
}

/// Draws a block of an output.
pub fn block(ui: &mut Ui, w: &mut Widgets, b: &mut Block, pen: &mut Pen, depth: usize) {
    match &mut b.kind {
        Kind::Table(t) => t.show(ui, pen.theme, pen.acts),
        Kind::Markdown(text) => blocks::markdown(ui, pen.markdown, text),
        Kind::Page(html) => blocks::page(ui, html, pen.acts),
        Kind::Widget(id, text) => {
            if w.get(id).is_some() {
                show(ui, w, id, pen, depth + 1);
            } else if !w.is_closed(id) {
                // its notebook was saved without its widgets
                ui.label(egui::RichText::new(text.as_str()).monospace());
                ui.weak("Run the cell to use this widget.");
            }
        }
    }
}

/// The number at the start of a CSS length in pixels, or of a share of
/// `room`.
fn length(s: &str, room: f32) -> Option<f32> {
    let s = s.trim();
    let (n, unit) = s.split_at(s.find(|c: char| c.is_ascii_alphabetic() || c == '%')?);
    let n: f32 = n.trim().parse().ok()?;
    let v = match unit {
        "px" => n,
        "%" | "vw" => room * n / 100.0,
        "em" | "rem" => n * 14.0,
        _ => return None,
    };
    v.is_finite().then(|| v.clamp(8.0, 4000.0))
}

/// Draws widget `id`.
pub fn show(ui: &mut Ui, w: &mut Widgets, id: &str, pen: &mut Pen, depth: usize) {
    if depth > DEEPEST {
        return;
    }
    let Some(m) = w.get(id) else { return };
    let layout = m.refs("layout").first().and_then(|l| w.get(l)).cloned();
    let css = |k: &str| layout.as_ref().map_or("", |l| l.text(k)).to_string();
    if css("display") == "none" || css("visibility") == "hidden" {
        return;
    }
    let room = ui.available_width();
    let width = length(&css("width"), room).map(|v| v.min(room.max(60.0)));
    // what only shows does so without a kernel too, and each widget in a
    // box says for itself
    let shows = [
        "Output",
        "Image",
        "HTML",
        "Label",
        "Valid",
        "Progress",
        "Box",
        "Tab",
        "Accordion",
        "Stack",
    ];
    let live = m.live || shows.iter().any(|s| m.name().contains(s));
    let usable = live && !m.flag("disabled");
    ui.push_id(id, |ui| {
        ui.add_enabled_ui(usable, |ui| {
            if let Some(v) = width {
                ui.set_max_width(v);
            }
            draw(ui, w, id, pen, depth, width);
        });
    });
}

fn draw(ui: &mut Ui, w: &mut Widgets, id: &str, pen: &mut Pen, depth: usize, width: Option<f32>) {
    let Some(m) = w.get(id) else { return };
    let name = m.name().to_string();
    // those with much in them are not copied to be drawn
    match name.as_str() {
        "OutputModel" => {
            ui.vertical(|ui| content(ui, w, id, pen, depth));
            return;
        }
        "ImageModel" => return content(ui, w, id, pen, depth),
        "HTMLModel" | "HTMLMathModel" => {
            let text = m.text("description").to_string();
            let plain = plain_html(m.text("value"));
            ui.horizontal(|ui| {
                label(ui, &text);
                match plain {
                    // the text beside a progress bar
                    Some(t) => {
                        ui.label(t);
                    }
                    None => {
                        ui.vertical(|ui| content(ui, w, id, pen, depth));
                    }
                }
            });
            return;
        }
        "AudioModel" | "VideoModel" => {
            let kind = match (name.as_str(), m.text("format")) {
                ("AudioModel", "wav") => "wav",
                ("AudioModel", "ogg") => "ogg",
                ("AudioModel", _) => "mp3",
                (_, "webm") => "webm",
                _ => "mp4",
            };
            let bytes = m.bytes.get("value").cloned();
            if ui.button("Play in Another Program").clicked() {
                pen.acts.extend(bytes.map(|b| Act::File(kind, b)));
            }
            return;
        }
        _ => {}
    }
    let m = m.clone();
    if boxes(ui, w, id, &m, pen, depth) {
        return;
    }
    let text = m.text("description").to_string();
    match name.as_str() {
        "ButtonModel" => button(ui, w, id, &m, width),
        "CheckboxModel" => {
            let mut on = m.flag("value");
            if ui.checkbox(&mut on, text).changed() {
                w.set(id, "value", json!(on));
            }
        }
        "ToggleButtonModel" => {
            let mut on = m.flag("value");
            if ui.toggle_value(&mut on, text).changed() {
                w.set(id, "value", json!(on));
            }
        }
        "ValidModel" => {
            let c = colours(ui.visuals().dark_mode);
            ui.horizontal(|ui| {
                label(ui, &text);
                if m.flag("value") {
                    ui.colored_label(c.ok, "\u{2714}");
                } else {
                    ui.colored_label(c.error, format!("\u{2716} {}", m.text("readout")));
                }
            });
        }
        "LabelModel" => {
            ui.label(m.text("value"));
        }
        "FileUploadModel" => {
            let n = m.state.get("value").and_then(Value::as_array);
            let n = n.map_or(0, Vec::len);
            let title = if text.is_empty() { "Upload" } else { &text };
            if ui.button(format!("{title} ({n})")).clicked() {
                pen.acts.push(Act::Upload(id.to_string()));
            }
        }
        "PlayModel" => play(ui, w, id, &m),
        _ if m.state.get("_view_name").is_none_or(Value::is_null) => {}
        _ => {
            ui.horizontal(|ui| {
                label(ui, &text);
                let wide = width.map_or(WIDE, |v| (v - LABEL).max(40.0));
                let wide = wide.min(ui.available_width().max(40.0));
                if !field(ui, w, id, &m, wide) {
                    let what = name.trim_end_matches("Model");
                    ui.weak(format!(
                        "The widget {what} runs in a browser: open the notebook in Jupyter to use it."
                    ));
                }
            });
        }
    }
}

/// HTML without any tag, as its text.
fn plain_html(html: &str) -> Option<String> {
    if html.contains('<') {
        return None;
    }
    let entities = [
        ("&nbsp;", "\u{a0}"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&#x27;", "'"),
        ("&quot;", "\""),
        ("&amp;", "&"),
    ];
    let mut out = html.to_string();
    for (from, to) in entities {
        out = out.replace(from, to);
    }
    Some(out)
}

/// The description before a widget.
fn label(ui: &mut Ui, text: &str) {
    if text.is_empty() {
        return;
    }
    let text = plain_html(text).unwrap_or_else(|| text.to_string());
    let size = vec2(LABEL, ui.spacing().interact_size.y);
    let right = egui::Layout::right_to_left(egui::Align::Center);
    ui.allocate_ui_with_layout(size, right, |ui| {
        ui.set_min_width(LABEL);
        ui.add(egui::Label::new(&text).truncate())
            .on_hover_text(&text);
    });
}

fn titles(m: &Model, i: usize) -> String {
    let new = m.texts("titles").into_iter().nth(i);
    // ipywidgets 7 has them by number
    let old = || {
        m.state.get("_titles")?[i.to_string()]
            .as_str()
            .map(String::from)
    };
    new.or_else(old).unwrap_or_else(|| (i + 1).to_string())
}

/// The widgets that hold others; false: it is none of them.
fn boxes(ui: &mut Ui, w: &mut Widgets, id: &str, m: &Model, pen: &mut Pen, depth: usize) -> bool {
    let name = m.name();
    let children = m.refs("children");
    let chosen = m.number("selected_index").map(|n| n as usize);
    match name {
        "HBoxModel" => {
            ui.horizontal_wrapped(|ui| {
                for c in &children {
                    show(ui, w, c, pen, depth + 1);
                }
            });
        }
        "VBoxModel" | "BoxModel" | "GridBoxModel" => {
            let layout = m.refs("layout").first().and_then(|l| w.get(l)).cloned();
            let css = |k: &str| layout.as_ref().map_or("", |l| l.text(k)).to_string();
            let columns = css("grid_template_columns");
            let across = match columns.strip_prefix("repeat(") {
                Some(r) => r.split(',').next().and_then(|n| n.trim().parse().ok()),
                None => Some(columns.split_whitespace().count()),
            };
            if name == "GridBoxModel" {
                let across = across.unwrap_or(1).max(1);
                egui::Grid::new("grid").show(ui, |ui| {
                    for (i, c) in children.iter().enumerate() {
                        ui.vertical(|ui| show(ui, w, c, pen, depth + 1));
                        if (i + 1) % across == 0 {
                            ui.end_row();
                        }
                    }
                });
            } else if name == "BoxModel" && !css("flex_flow").contains("column") {
                ui.horizontal_wrapped(|ui| {
                    for c in &children {
                        show(ui, w, c, pen, depth + 1);
                    }
                });
            } else {
                ui.vertical(|ui| {
                    for c in &children {
                        show(ui, w, c, pen, depth + 1);
                    }
                });
            }
        }
        "TabModel" => {
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    for i in 0..children.len() {
                        let on = chosen == Some(i);
                        if ui.selectable_label(on, titles(m, i)).clicked() {
                            w.set(id, "selected_index", json!(i));
                        }
                    }
                });
                ui.separator();
                if let Some(c) = chosen.and_then(|i| children.get(i)) {
                    show(ui, w, c, pen, depth + 1);
                }
            });
        }
        "AccordionModel" => {
            ui.vertical(|ui| {
                for (i, c) in children.iter().enumerate() {
                    let on = chosen == Some(i);
                    let arrow = if on { "\u{25BE}" } else { "\u{25B8}" };
                    let title = format!("{arrow} {}", titles(m, i));
                    if ui.selectable_label(on, title).clicked() {
                        let next = if on { Value::Null } else { json!(i) };
                        w.set(id, "selected_index", next);
                    }
                    if on {
                        ui.indent(i, |ui| show(ui, w, c, pen, depth + 1));
                    }
                }
            });
        }
        "StackModel" => {
            if let Some(c) = chosen.and_then(|i| children.get(i)) {
                show(ui, w, c, pen, depth + 1);
            }
        }
        _ => return false,
    }
    true
}

fn button(ui: &mut Ui, w: &mut Widgets, id: &str, m: &Model, width: Option<f32>) {
    let style = m.refs("style").first().and_then(|s| w.get(s)).cloned();
    let own = style.as_ref().and_then(|s| {
        let c = s.state.get("button_color");
        blocks::colour(c)
    });
    let fill = own.or(match m.text("button_style") {
        "primary" => Some(Color32::from_rgb(0x19, 0x76, 0xD2)),
        "success" => Some(Color32::from_rgb(0x38, 0x8E, 0x3C)),
        "info" => Some(Color32::from_rgb(0x00, 0x83, 0x8F)),
        "warning" => Some(Color32::from_rgb(0xF5, 0x7C, 0x00)),
        "danger" => Some(Color32::from_rgb(0xD3, 0x2F, 0x2F)),
        _ => None,
    });
    let mut text = egui::RichText::new(m.text("description"));
    if let Some(f) = fill {
        let light = f.r() as u32 * 3 + f.g() as u32 * 6 + f.b() as u32 > 1500;
        text = text.color(if light {
            Color32::BLACK
        } else {
            Color32::WHITE
        });
    }
    let mut b = egui::Button::new(text);
    if let Some(f) = fill {
        b = b.fill(f);
    }
    let size = vec2(width.unwrap_or(120.0), ui.spacing().interact_size.y);
    let mut r = ui.add(b.min_size(size));
    if !m.text("tooltip").is_empty() {
        r = r.on_hover_text(m.text("tooltip"));
    }
    if r.clicked() {
        w.event(id, "click");
    }
}

/// Play: the value goes up by a step every `interval` milliseconds.
fn play(ui: &mut Ui, w: &mut Widgets, id: &str, m: &Model) {
    let whole = |k: &str, or: f64| m.number(k).unwrap_or(or) as i64;
    let (min, max) = (whole("min", 0.0), whole("max", 100.0));
    let step = whole("step", 1.0).max(1);
    let value = whole("value", 0.0);
    let playing = m.flag("playing") || m.flag("_playing");
    // ipywidgets 7 calls it _playing
    let key = if m.state.contains_key("playing") {
        "playing"
    } else {
        "_playing"
    };
    ui.horizontal(|ui| {
        let icon = if playing { "\u{23F8}" } else { "\u{25B6}" };
        let hint = if playing { "Pause" } else { "Play" };
        if ui.button(icon).on_hover_text(hint).clicked() {
            if !playing && value >= max {
                w.set(id, "value", json!(min));
            }
            w.set(id, key, json!(!playing));
        }
        if ui.button("\u{23F9}").on_hover_text("Stop").clicked() {
            w.set(id, key, json!(false));
            w.set(id, "value", json!(min));
        }
        let repeat = m.flag("repeat") || m.flag("_repeat");
        ui.weak(value.to_string());
        if !playing || !m.live {
            return;
        }
        let every = m.number("interval").unwrap_or(100.0).max(10.0) / 1000.0;
        let now = ui.input(|i| i.time);
        let mem = ui.scope_id().with("played");
        let last = ui.data_mut(|d| *d.get_temp_mut_or(mem, now));
        if now - last >= every {
            ui.data_mut(|d| d.insert_temp(mem, now));
            if value + step <= max {
                w.set(id, "value", json!(value + step));
            } else if repeat {
                w.set(id, "value", json!(min));
            } else {
                w.set(id, key, json!(false));
            }
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(every));
    });
}

/// A value while it is dragged or typed, for a widget that tells the
/// kernel only at the end (`continuous_update=False`).
fn held<T: Clone + Send + Sync + 'static>(ui: &Ui, now: T) -> T {
    ui.data(|d| d.get_temp(ui.scope_id().with("held")))
        .unwrap_or(now)
}

/// Keeps `value` while it is `busy`; true when it is to be sent.
fn hold<T: Clone + Default + Send + Sync + 'static>(
    ui: &Ui,
    m: &Model,
    changed: bool,
    busy: bool,
    value: &T,
) -> bool {
    let id = ui.scope_id().with("held");
    let steady = m
        .state
        .get("continuous_update")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if steady {
        return changed;
    }
    if busy {
        if changed {
            ui.data_mut(|d| d.insert_temp(id, value.clone()));
        }
        return false;
    }
    let was = ui.data_mut(|d| d.remove_temp::<T>(id)).is_some();
    was || changed
}

/// The widgets that are one field after a description; false: unknown.
fn field(ui: &mut Ui, w: &mut Widgets, id: &str, m: &Model, wide: f32) -> bool {
    let name = m.name();
    let kind = name.trim_end_matches("Model");
    match kind {
        "IntSlider" | "FloatSlider" | "FloatLogSlider" => slider(ui, w, id, m, wide),
        "IntRangeSlider" | "FloatRangeSlider" | "SelectionRangeSlider" => {
            range_slider(ui, w, id, m, wide)
        }
        "SelectionSlider" => {
            let options = m.texts("_options_labels");
            let mut i: usize = held(ui, m.number("index").unwrap_or(0.0) as usize);
            ui.spacing_mut().slider_width = wide * 0.7;
            let last = options.len().saturating_sub(1);
            let r = ui.add(egui::Slider::new(&mut i, 0..=last).show_value(false));
            ui.label(options.get(i).map_or("", String::as_str));
            if hold(ui, m, r.changed(), r.dragged(), &i) {
                w.set(id, "index", json!(i));
            }
        }
        "IntText" | "FloatText" | "BoundedIntText" | "BoundedFloatText" => {
            let whole = kind.ends_with("IntText");
            let mut v = m.number("value").unwrap_or(0.0);
            let before = v;
            let step = m.number("step").unwrap_or(1.0);
            let mut d = egui::DragValue::new(&mut v)
                .speed(step)
                .update_while_editing(false);
            if whole {
                d = d.fixed_decimals(0);
            }
            if kind.starts_with("Bounded") {
                let min = m.number("min").unwrap_or(0.0);
                d = d.range(min..=m.number("max").unwrap_or(100.0).max(min));
            }
            ui.add_sized([wide.min(140.0), ui.spacing().interact_size.y], d);
            if v != before {
                w.set(id, "value", numeral(v, whole));
            }
        }
        "IntProgress" | "FloatProgress" => progress(ui, m, wide),
        "Text" | "Password" | "Combobox" | "Textarea" => text(ui, w, id, m, kind, wide),
        "Dropdown" => {
            let options = m.texts("_options_labels");
            let now = m.number("index").map(|n| n as usize);
            let shown = now.and_then(|i| options.get(i)).cloned();
            egui::ComboBox::from_id_salt("options")
                .width(wide)
                .selected_text(shown.unwrap_or_default())
                .show_ui(ui, |ui| {
                    for (i, o) in options.iter().enumerate() {
                        if ui.selectable_label(now == Some(i), o).clicked() {
                            w.set(id, "index", json!(i));
                        }
                    }
                });
        }
        "RadioButtons" | "ToggleButtons" => {
            let options = m.texts("_options_labels");
            let now = m.number("index").map(|n| n as usize);
            let tips = m.texts("tooltips");
            let mut one = |ui: &mut Ui, i: usize| {
                let on = now == Some(i);
                let mut r = if kind == "RadioButtons" {
                    ui.radio(on, &options[i])
                } else {
                    ui.selectable_label(on, &options[i])
                };
                if let Some(t) = tips.get(i).filter(|t| !t.is_empty()) {
                    r = r.on_hover_text(t);
                }
                if r.clicked() {
                    w.set(id, "index", json!(i));
                }
            };
            if kind == "RadioButtons" {
                ui.vertical(|ui| (0..options.len()).for_each(|i| one(ui, i)));
            } else {
                ui.horizontal_wrapped(|ui| (0..options.len()).for_each(|i| one(ui, i)));
            }
        }
        "Select" | "SelectMultiple" => select(ui, w, id, m, kind == "SelectMultiple", wide),
        "DatePicker" => date(ui, w, id, m),
        "ColorPicker" => {
            let now = m.state.get("value");
            let mut c = blocks::colour(now).unwrap_or(Color32::BLACK);
            let r = egui::color_picker::color_edit_button_srgba(
                ui,
                &mut c,
                egui::color_picker::Alpha::Opaque,
            );
            ui.label(m.text("value"));
            if r.changed() {
                let hex = format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
                w.set(id, "value", json!(hex));
            }
        }
        _ => return false,
    }
    true
}

fn numeral(v: f64, whole: bool) -> Value {
    if whole {
        json!(v.round() as i64)
    } else {
        json!(v)
    }
}

/// How many digits a step has after the point.
fn digits(step: f64) -> usize {
    (0..8)
        .find(|&n| {
            let s = step * 10f64.powi(n);
            (s - s.round()).abs() < 1e-6 * s.abs().max(1.0)
        })
        .unwrap_or(8) as usize
}

fn slider(ui: &mut Ui, w: &mut Widgets, id: &str, m: &Model, wide: f32) {
    let whole = m.name().starts_with("Int");
    let log = m.name().starts_with("FloatLog");
    let min = m.number("min").unwrap_or(0.0);
    let max = m.number("max").unwrap_or(100.0).max(min);
    let step = m.number("step").unwrap_or(if whole { 1.0 } else { 0.1 });
    let base = m.number("base").unwrap_or(10.0);
    let value = m.number("value").unwrap_or(min);
    let mut v: f64 = held(ui, if log { value.log(base) } else { value });
    let mut s = egui::Slider::new(&mut v, min..=max)
        .step_by(step)
        .show_value(false);
    if m.text("orientation") == "vertical" {
        s = s.vertical();
    }
    ui.spacing_mut().slider_width = wide * 0.7;
    let r = ui.add(s);
    // the number beside it can be typed
    let places = if whole { 0 } else { digits(step).max(1) };
    let mut typed = false;
    let readout = m.state.get("readout").and_then(Value::as_bool);
    if readout.unwrap_or(true) {
        if log {
            ui.label(format!("{:.4}", base.powf(v)));
        } else {
            let d = egui::DragValue::new(&mut v)
                .range(min..=max)
                .speed(step)
                .fixed_decimals(places)
                .update_while_editing(false);
            typed = ui.add(d).changed();
        }
    }
    if hold(ui, m, r.changed() || typed, r.dragged(), &v) {
        let v = if log { base.powf(v) } else { v };
        w.set(id, "value", numeral(v, whole));
    }
}

/// A slider with two knobs.
fn range_slider(ui: &mut Ui, w: &mut Widgets, id: &str, m: &Model, wide: f32) {
    let options = m.texts("_options_labels");
    let pick = m.name().starts_with("Selection");
    let whole = pick || m.name().starts_with("Int");
    let key = if pick { "index" } else { "value" };
    let (min, max, step) = if pick {
        (0.0, options.len().saturating_sub(1) as f64, 1.0)
    } else {
        let min = m.number("min").unwrap_or(0.0);
        let max = m.number("max").unwrap_or(100.0).max(min);
        (min, max, m.number("step").unwrap_or(1.0))
    };
    let end = |i: usize, or: f64| m.state.get(key).and_then(|v| v[i].as_f64()).unwrap_or(or);
    let mut v: [f64; 2] = held(ui, [end(0, min), end(1, max)]);
    let size = vec2(wide * 0.7, ui.spacing().interact_size.y);
    let (rect, r) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let rail = rect.x_range().shrink(6.0);
    let x_of = |v: f64| {
        let t = if max > min {
            (v - min) / (max - min)
        } else {
            0.0
        };
        rail.min + rail.span() * t as f32
    };
    let mut changed = false;
    let mem = ui.scope_id().with("knob");
    if let Some(p) = r.interact_pointer_pos() {
        // the knob that is nearer, until it is let go
        let near = {
            let (a, b) = (x_of(v[0]), x_of(v[1]));
            usize::from((p.x - a).abs() > (p.x - b).abs() || (a == b && p.x > a))
        };
        let k = ui.data_mut(|d| *d.get_temp_mut_or(mem, near));
        let t = ((p.x - rail.min) / rail.span().max(1.0)).clamp(0.0, 1.0) as f64;
        let mut at = min + ((max - min) * t / step.max(1e-9)).round() * step.max(1e-9);
        at = at.min(max);
        at = if k == 0 { at.min(v[1]) } else { at.max(v[0]) };
        changed = v[k] != at;
        v[k] = at;
    } else {
        ui.data_mut(|d| d.remove_temp::<usize>(mem));
    }
    let look = ui.style().interact(&r);
    let p = ui.painter();
    let y = rect.center().y;
    p.hline(
        rail,
        y,
        Stroke::new(4.0, ui.visuals().widgets.inactive.bg_fill),
    );
    let between = egui::Rangef::new(x_of(v[0]), x_of(v[1]));
    p.hline(between, y, Stroke::new(4.0, ui.visuals().selection.bg_fill));
    for v in v {
        p.circle(pos2(x_of(v), y), 6.0, look.bg_fill, look.fg_stroke);
    }
    let places = if whole { 0 } else { digits(step).max(1) };
    let say = |v: f64| match options.get(v as usize) {
        Some(o) if pick => o.clone(),
        _ => format!("{v:.places$}"),
    };
    ui.label(format!("{} \u{2013} {}", say(v[0]), say(v[1])));
    if hold(ui, m, changed, r.is_pointer_button_down_on(), &v) {
        let ends = v.map(|v| numeral(v, whole));
        w.set(id, key, json!(ends));
    }
}

fn progress(ui: &mut Ui, m: &Model, wide: f32) {
    let min = m.number("min").unwrap_or(0.0);
    let max = m.number("max").unwrap_or(100.0);
    let value = m.number("value").unwrap_or(0.0);
    let part = if max > min {
        ((value - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let c = colours(ui.visuals().dark_mode);
    let fill = match m.text("bar_style") {
        "success" => c.ok,
        "danger" => c.error,
        "warning" => c.stderr,
        _ => c.link,
    };
    let size = vec2(wide, 14.0);
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 3.0, ui.visuals().widgets.inactive.bg_fill);
    let done = Rect::from_min_size(r.min, vec2(r.width() * part as f32, r.height()));
    p.rect_filled(done, 3.0, fill);
}

fn text(ui: &mut Ui, w: &mut Widgets, id: &str, m: &Model, kind: &str, wide: f32) {
    let mut s: String = held(ui, m.text("value").to_string());
    let hint = m.text("placeholder").to_string();
    let edit = if kind == "Textarea" {
        let rows = m.number("rows").unwrap_or(3.0).clamp(1.0, 40.0);
        egui::TextEdit::multiline(&mut s).desired_rows(rows as usize)
    } else {
        egui::TextEdit::singleline(&mut s).password(kind == "Password")
    };
    let r = ui.add(edit.hint_text(hint).desired_width(wide));
    let mut changed = r.changed();
    if kind == "Combobox" {
        let options = m.texts("options");
        ui.menu_button("\u{25BE}", |ui| {
            for o in &options {
                if ui.button(o).clicked() {
                    s = o.clone();
                    changed = true;
                }
            }
        });
    }
    if hold(ui, m, changed, r.has_focus(), &s) {
        w.set(id, "value", json!(s));
    }
    let entered = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if kind == "Text" && entered {
        w.event(id, "submit");
    }
}

fn select(ui: &mut Ui, w: &mut Widgets, id: &str, m: &Model, many: bool, wide: f32) {
    let options = m.texts("_options_labels");
    let mut on: Vec<usize> = match m.state.get("index") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|v| Some(v.as_u64()? as usize))
            .collect(),
        Some(v) => v.as_u64().map(|v| v as usize).into_iter().collect(),
        None => Vec::new(),
    };
    let rows = m.number("rows").unwrap_or(5.0).clamp(1.0, 40.0) as f32;
    let tall = rows * (ui.spacing().interact_size.y + ui.spacing().item_spacing.y);
    egui::Frame::group(ui.style())
        .inner_margin(2.0)
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("options")
                .max_height(tall)
                .show(ui, |ui| {
                    ui.set_min_width(wide);
                    ui.vertical(|ui| {
                        for (i, o) in options.iter().enumerate() {
                            if !ui.selectable_label(on.contains(&i), o).clicked() {
                                continue;
                            }
                            if !many {
                                w.set(id, "index", json!(i));
                                continue;
                            }
                            // Ctrl adds one, Shift those in between
                            let (ctrl, shift) =
                                ui.input(|k| (k.modifiers.command, k.modifiers.shift));
                            if ctrl {
                                match on.iter().position(|&n| n == i) {
                                    Some(at) => drop(on.remove(at)),
                                    None => on.push(i),
                                }
                            } else if let Some(&from) = on.first().filter(|_| shift) {
                                on = (from.min(i)..=from.max(i)).collect();
                            } else {
                                on = vec![i];
                            }
                            on.sort_unstable();
                            w.set(id, "index", json!(on));
                        }
                    });
                });
        });
}

/// A date, typed as 2026-12-24.
fn date(ui: &mut Ui, w: &mut Widgets, id: &str, m: &Model) {
    let part = |k: &str| m.state.get("value")?.get(k)?.as_i64();
    // (months count from 0 there)
    let now = match (part("year"), part("month"), part("date")) {
        (Some(y), Some(mo), Some(d)) => format!("{y:04}-{:02}-{d:02}", mo + 1),
        _ => String::new(),
    };
    let mem = ui.scope_id().with("held");
    let mut s: String = held(ui, now);
    let field = egui::TextEdit::singleline(&mut s).hint_text("YYYY-MM-DD");
    let r = ui.add(field.desired_width(110.0));
    if r.changed() {
        ui.data_mut(|d| d.insert_temp(mem, s.clone()));
    }
    if !r.lost_focus() {
        return;
    }
    ui.data_mut(|d| d.remove_temp::<String>(mem));
    let n: Vec<i64> = s.trim().split('-').filter_map(|p| p.parse().ok()).collect();
    if s.trim().is_empty() {
        w.set(id, "value", Value::Null);
    } else if let [y, mo @ 1..=12, d @ 1..=31] = n[..] {
        let v = json!({"year": y, "month": mo - 1, "date": d});
        w.set(id, "value", v);
    }
}
