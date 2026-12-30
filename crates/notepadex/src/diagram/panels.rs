//! The panels around a diagram: shapes on the left, properties on the
//! right, pages at the bottom.

use super::shelf::{self, Make, Section, Shelf};
use super::*;
use crate::app::read_config;
#[cfg(target_arch = "wasm32")]
use crate::app::write_config;
use crate::theme::Theme;
use crate::tint::Tint;
use egui::{pos2, vec2, Color32, Key, Rect, Sense, Stroke, Ui};
use nex_diagram::model::{Field, Value};

const STATE_FILE: &str = "diagram.json";

/// A shape on its way from the panel into the diagram.
pub struct Placing {
    pub make: Make,
    pub size: (f64, f64),
    pub shapes: Vec<nex_diagram::model::Shape>,
}

#[derive(Default)]
pub struct Side {
    pub hidden: bool,
    /// Drawn in the colours of the file whatever the theme.
    pub light: bool,
    /// The list of layers is closed.
    layers_closed: bool,
    /// The widths of the panels on the left and on the right.
    pub widths: [f32; 2],
    /// Excalidraw's shapes, and draw.io's.
    shelves: [Shelf; 2],
    pub placing: Option<Placing>,
    search: String,
    loaded: bool,
}

/// How the panels look, and what may be done.
pub struct Looks<'a> {
    pub theme: &'a Theme,
    /// The colours the diagram is shown in.
    pub tint: Tint,
    pub fonts: &'a Fonts,
    pub can_edit: bool,
    pub tab: u64,
}

impl Side {
    /// Reads the state and the libraries when the first diagram shows.
    pub fn load(&mut self) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }
        // (ids of new shapes differ from run to run in the web app too)
        model::stir((crate::platform::clock_secs() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let v: serde_json::Value = read_config(STATE_FILE)
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        self.hidden = v["hidden"].as_bool().unwrap_or(false);
        self.light = v["light"].as_bool().unwrap_or(false);
        self.layers_closed = v["layers"].as_bool() == Some(false);
        let width =
            |key: &str, default: f64| v[key].as_f64().unwrap_or(default).clamp(140.0, 600.0) as f32;
        self.widths = [width("left", 188.0), width("right", 232.0)];
        self.shelves[1].sections = shelf::built_in();
        for (drawio, name, text) in library_files() {
            if let Ok((kind, section)) = shelf::read(&text, &name) {
                if kind == drawio {
                    self.shelves[usize::from(kind)].sections.push(section);
                }
            }
        }
    }

    fn save(&self) {
        if !self.loaded {
            return;
        }
        let v = serde_json::json!({
            "hidden": self.hidden,
            "light": self.light,
            "layers": !self.layers_closed,
            "left": self.widths[0],
            "right": self.widths[1],
        });
        crate::app::store_config(STATE_FILE, &format!("{v:#}\n"));
    }

    pub fn toggle(&mut self, what: impl Fn(&mut Side) -> &mut bool) {
        self.load();
        let flag = what(self);
        *flag = !*flag;
        self.save();
    }

    /// Whether there are shapes to show on the left.
    pub fn has_shapes(&self, drawio: bool) -> bool {
        !self.shelves[usize::from(drawio)].sections.is_empty()
    }

    /// Asks for a library file and keeps it. Returns what to say.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open_library(&mut self, _: &egui::Context) -> Option<String> {
        let path = rfd::FileDialog::new()
            .set_title("Open Shape Library")
            .add_filter("Shape libraries", &["excalidrawlib", "xml", "drawio"])
            .pick_file()?;
        let name = path.file_stem()?.to_string_lossy().into_owned();
        Some(match std::fs::read(&path) {
            Ok(b) => self.take_library(&name, &String::from_utf8_lossy(&b)),
            Err(e) => format!("{}: {e}", path.display()),
        })
    }

    /// The browser hands the file over later.
    #[cfg(target_arch = "wasm32")]
    pub fn open_library(&mut self, ctx: &egui::Context) -> Option<String> {
        pick(ctx, Picked::Library);
        None
    }

    /// Adds the library in `text` and keeps it. Returns what to say.
    pub fn take_library(&mut self, name: &str, text: &str) -> String {
        self.load();
        let (drawio, section) = match shelf::read(text, name) {
            Ok(read) => read,
            Err(e) => return format!("{name}: {e}"),
        };
        let kept = write_library(name, drawio, text);
        let sections = &mut self.shelves[usize::from(drawio)].sections;
        sections.retain(|s| s.name != name);
        sections.push(section);
        self.hidden = false;
        let whose = if drawio { "draw.io" } else { "Excalidraw" };
        match kept {
            Ok(()) => format!("{name} is now beside every {whose} diagram"),
            Err(e) => format!("{name}: {e}"),
        }
    }

    /// Adds copied shapes to the user's own library.
    pub fn add_own(&mut self, drawio: bool, what: String, fonts: &Fonts) -> Result<(), String> {
        self.load();
        let make = Make::Snippet(what);
        let shapes = shelf::shapes_of(&make, (0.0, 0.0), drawio, fonts).unwrap_or_default();
        let size = frame_of(&shapes).unwrap_or_default();
        let Make::Snippet(what) = make else {
            return Ok(());
        };
        let old = library_files()
            .into_iter()
            .find(|(k, name, _)| *k == drawio && name == shelf::OWN)
            .map(|f| f.2);
        let text = shelf::with(old.as_deref(), drawio, &what, size)?;
        let (_, section) = shelf::read(&text, shelf::OWN)?;
        let sections = &mut self.shelves[usize::from(drawio)].sections;
        match sections.iter_mut().find(|s| s.name == shelf::OWN) {
            Some(s) => *s = section,
            None => sections.push(section),
        }
        write_library(shelf::OWN, drawio, &text)
    }
}

/// The libraries kept in the settings folder: whether draw.io's, the name
/// and the text.
#[cfg(not(target_arch = "wasm32"))]
fn library_files() -> Vec<(bool, String, String)> {
    let mut files: Vec<_> = std::fs::read_dir(library_dir())
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
        .collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|f| {
            let drawio = !f.extension()?.eq_ignore_ascii_case("excalidrawlib");
            let name = f.file_stem()?.to_string_lossy().into_owned();
            Some((drawio, name, std::fs::read_to_string(&f).ok()?))
        })
        .collect()
}

#[cfg(target_arch = "wasm32")]
fn library_files() -> Vec<(bool, String, String)> {
    let own = [false, true].map(|k| (k, shelf::OWN.to_string()));
    own.into_iter()
        .chain(library_names())
        .filter_map(|(k, name)| {
            let text = read_config(&library_key(&name, k))?;
            Some((k, name, text))
        })
        .collect()
}

/// The libraries opened in this browser: whether draw.io's, and the name.
#[cfg(target_arch = "wasm32")]
fn library_names() -> Vec<(bool, String)> {
    read_config(LIBRARIES_FILE)
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

#[cfg(target_arch = "wasm32")]
const LIBRARIES_FILE: &str = "diagram-libraries.json";

/// What the browser keeps a library under.
#[cfg(target_arch = "wasm32")]
fn library_key(name: &str, drawio: bool) -> String {
    let ending = if drawio { "xml" } else { "excalidrawlib" };
    if name == shelf::OWN {
        format!("diagram-own.{ending}")
    } else {
        format!("diagram-libraries/{name}.{ending}")
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn library_dir() -> std::path::PathBuf {
    crate::app::config_dir().join("diagram-libraries")
}

#[cfg(not(target_arch = "wasm32"))]
fn write_library(name: &str, drawio: bool, text: &str) -> Result<(), String> {
    let dir = library_dir();
    let ending = if drawio { "xml" } else { "excalidrawlib" };
    std::fs::create_dir_all(&dir)
        .and_then(|()| {
            nex_core::safe_write::write(dir.join(format!("{name}.{ending}")), text.as_bytes())
        })
        .map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
fn write_library(name: &str, drawio: bool, text: &str) -> Result<(), String> {
    write_config(&library_key(name, drawio), text)
        .map_err(|_| "it is here until the page is closed: the browser has no room to keep it")?;
    let mut names = library_names();
    let new = (drawio, name.to_string());
    if name != shelf::OWN && !names.contains(&new) {
        names.push(new);
        let list = serde_json::to_string(&names).map_err(|e| e.to_string())?;
        write_config(LIBRARIES_FILE, &list).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// A panel in `r`, with a grip on its `left` or right side.
fn panel(ui: &mut Ui, side: &mut Side, r: Rect, which: usize, t: &Theme) -> Ui {
    ui.painter().rect_filled(r, 0.0, t.bg);
    let x = if which == 0 { r.right() } else { r.left() };
    let line = Stroke::new(1.0, t.line);
    ui.painter()
        .line_segment([pos2(x, r.top()), pos2(x, r.bottom())], line);
    let grip = Rect::from_center_size(pos2(x, r.center().y), vec2(6.0, r.height()));
    let resp = ui.interact(
        grip,
        ui.scope_id().with(("diagram_grip", which)),
        Sense::DRAG,
    );
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if resp.dragged() {
        let by = resp.drag_delta().x * if which == 0 { 1.0 } else { -1.0 };
        side.widths[which] = (side.widths[which] + by).clamp(140.0, 600.0);
    }
    if resp.drag_stopped() {
        side.save();
    }
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("diagram_panel", which))
            .max_rect(r.shrink2(vec2(8.0, 6.0))),
    );
    inner.set_clip_rect(r.intersect(ui.clip_rect()));
    inner
}

/// The triangle before a heading at `r`, drawn: not every font has it.
fn triangle(ui: &Ui, r: Rect, open: bool) {
    let c = pos2(r.left() + 8.0, r.center().y);
    let tip = if open {
        [vec2(-4.0, -2.0), vec2(4.0, -2.0), vec2(0.0, 3.0)]
    } else {
        [vec2(-2.0, -4.0), vec2(3.0, 0.0), vec2(-2.0, 4.0)]
    };
    ui.painter().add(egui::Shape::convex_polygon(
        tip.map(|v| c + v).to_vec(),
        ui.visuals().text_color(),
        egui::Stroke::NONE,
    ));
}

/// The shapes. A click adds one, a drag puts it where it is dropped.
pub fn shapes(
    ui: &mut Ui,
    side: &mut Side,
    drawio: bool,
    r: Rect,
    look: &Looks,
) -> Option<Placing> {
    let t = look.theme;
    let mut ui = panel(ui, side, r, 0, t);
    let ui = &mut ui;
    let mut clicked = None;
    let mut dragged = None;
    ui.add(
        egui::TextEdit::singleline(&mut side.search)
            .hint_text("Search shapes")
            .desired_width(f32::INFINITY),
    );
    ui.add_space(4.0);
    let needle = side.search.trim().to_lowercase();
    let Shelf { sections, cache } = &mut side.shelves[usize::from(drawio)];
    egui::ScrollArea::vertical()
        .id_salt("diagram_shapes")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut none = true;
            let mut drawn = Vec::new();
            for Section {
                name,
                entries,
                open,
            } in sections
            {
                let matches: Vec<usize> = (0..entries.len())
                    .filter(|k| entries[*k].name.to_lowercase().contains(&needle))
                    .collect();
                if matches.is_empty() {
                    continue;
                }
                none = false;
                let searching = !needle.is_empty();
                let head = ui.add(
                    egui::Button::new(format!("     {}", crate::native_lang::ui(name)))
                        .frame(false),
                );
                triangle(ui, head.rect, *open || searching);
                if head.clicked() && !searching {
                    *open = !*open;
                }
                if !*open && !searching {
                    continue;
                }
                let across = (ui.available_width() / 44.0).floor().max(1.0);
                let cell = ui.available_width() / across;
                for row in matches.chunks(across as usize) {
                    let (line, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
                    if !ui.is_rect_visible(line) {
                        continue;
                    }
                    for (n, k) in row.iter().enumerate() {
                        let spot = Rect::from_min_size(
                            pos2(line.left() + n as f32 * cell, line.top()),
                            vec2(cell, 42.0),
                        );
                        let e = &mut entries[*k];
                        let id = ui.scope_id().with(("shape", &*name, *k));
                        let resp = ui
                            .interact(spot, id, Sense::click_and_drag())
                            .on_hover_text(&e.name);
                        resp.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, look.can_edit, &e.name)
                        });
                        if resp.hovered() {
                            ui.painter().rect_filled(spot, 3.0, t.hot_bg);
                        }
                        if look.can_edit && (resp.clicked() || resp.drag_started()) {
                            let what = Placing {
                                make: e.make.clone(),
                                size: e.size,
                                shapes: e.shapes(drawio, look.fonts).to_vec(),
                            };
                            if resp.clicked() {
                                clicked = Some(what);
                            } else {
                                dragged = Some(what);
                            }
                        }
                        drawn.push((spot, e.shapes(drawio, look.fonts).to_vec()));
                    }
                }
                ui.add_space(4.0);
            }
            if none {
                ui.colored_label(t.dim_text, "No shape has this name");
            }
            for (spot, shapes) in &drawn {
                Shelf::paint(cache, ui.painter(), shapes, *spot, look.fonts, look.tint);
            }
        });
    if dragged.is_some() {
        side.placing = dragged;
    }
    clicked
}

/// The properties of what is selected, or of the next shape.
pub fn properties(
    ui: &mut Ui,
    side: &mut Side,
    view: &mut View,
    r: Rect,
    look: &Looks,
    after: &mut Vec<i32>,
) {
    let t = look.theme;
    let mut ui = panel(ui, side, r, 1, t);
    let ui = &mut ui;
    let list = view.model().map_or(Vec::new(), |m| m.layers());
    if !list.is_empty() {
        let whole = ui.max_rect();
        let rows = if side.layers_closed { 0 } else { list.len() };
        let room = (28.0 + rows as f32 * ROW).min(whole.height() * 0.45);
        let mut part = whole;
        part.min.y = part.max.y - room;
        ui.set_max_height((whole.height() - room - 8.0).max(0.0));
        ui.painter()
            .hline(r.x_range(), part.top() - 4.0, Stroke::new(1.0, t.line));
        let mut part = ui.new_child(egui::UiBuilder::new().id_salt("layers").max_rect(part));
        layers(&mut part, side, view, &list, look);
    }
    ui.add_enabled_ui(look.can_edit, |ui| {
        egui::ScrollArea::vertical()
            .id_salt("diagram_properties")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                let n = view.selected.len();
                ui.strong(match n {
                    0 => crate::native_lang::ui("Next shape").into_owned(),
                    1 => crate::native_lang::ui("Selected shape").into_owned(),
                    n => crate::said!("{n} shapes selected"),
                });
                if n > 0 {
                    arrange(ui, n, after);
                    place(ui, view);
                    ui.separator();
                }
                let ids = view.selected.clone();
                if view.props.is_none() {
                    view.props = view.model().map(|m| m.props(&ids));
                }
                let mut set = None;
                for prop in view.props.iter().flatten() {
                    if let Some(v) = field(ui, prop, look) {
                        set = Some((prop.key, v));
                    }
                }
                if let Some((key, v)) = set {
                    let was = view.pending;
                    if let Some(m) = view.edit() {
                        m.set_prop(&ids, key, v);
                    }
                    if ids.is_empty() && key != "viewBackgroundColor" {
                        // of the next shape: the file is as it was
                        view.pending = was;
                    }
                }
            });
    });
}

/// The height of a layer in the list.
const ROW: f32 = 22.0;

/// The layers of a draw.io page, the topmost first.
fn layers(
    ui: &mut Ui,
    side: &mut Side,
    view: &mut View,
    list: &[nex_diagram::model::Layer],
    look: &Looks,
) {
    let t = look.theme;
    enum Do {
        Choose(usize),
        Add,
        Remove(usize),
        Rename(usize, String),
        Show(usize, bool),
        Lock(usize, bool),
        Move(usize, usize),
        Take(usize),
    }
    let mut todo = None;
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.horizontal(|ui| {
        let head = ui.add(egui::Button::new("     Layers").frame(false));
        triangle(ui, head.rect, !side.layers_closed);
        if head.clicked() {
            side.layers_closed = !side.layers_closed;
            side.save();
        }
        if look.can_edit {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let add = ui.small_button("+").on_hover_text("New layer");
                add.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, true, "New layer")
                });
                if add.clicked() {
                    todo = Some(Do::Add);
                }
            });
        }
    });
    let now = view.model().map_or(0, |m| m.layer());
    let some = !view.selected.is_empty();
    if !side.layers_closed {
        egui::ScrollArea::vertical()
            .id_salt("diagram_layers")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, layer) in list.iter().enumerate().rev() {
                    let (row, resp) =
                        ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                    resp.widget_info(|| {
                        let on = i == now;
                        let what = crate::said!("Layer {}", layer.name);
                        egui::WidgetInfo::selected(egui::Role::Button, true, on, what)
                    });
                    if i == now {
                        ui.painter()
                            .rect_filled(row, 3.0, ui.visuals().selection.bg_fill);
                    } else if resp.hovered() {
                        ui.painter().rect_filled(row, 3.0, t.hot_bg);
                    }
                    let mut spot = Rect::from_min_size(row.min, vec2(ROW, ROW));
                    let mut mark = |ui: &mut Ui, eye: bool, on: bool, tip: &str| {
                        let id = ui.scope_id().with(("layer", i, eye));
                        let sense = if look.can_edit {
                            Sense::click()
                        } else {
                            Sense::hover()
                        };
                        let resp = ui.interact(spot, id, sense).on_hover_text(tip);
                        resp.widget_info(|| {
                            let what = format!("{tip}: {}", layer.name);
                            egui::WidgetInfo::labeled(egui::Role::Button, look.can_edit, what)
                        });
                        layer_mark(ui.painter(), spot, eye, on, ui.visuals().text_color());
                        spot = spot.translate(vec2(ROW, 0.0));
                        resp.clicked()
                    };
                    let tip = if layer.shown {
                        "Hide layer"
                    } else {
                        "Show layer"
                    };
                    if mark(ui, true, layer.shown, tip) {
                        todo = Some(Do::Show(i, !layer.shown));
                    }
                    let tip = if layer.locked {
                        "Unlock layer"
                    } else {
                        "Lock layer"
                    };
                    if mark(ui, false, layer.locked, tip) {
                        todo = Some(Do::Lock(i, !layer.locked));
                    }
                    let name = Rect::from_min_max(pos2(spot.left() + 2.0, row.top()), row.max);
                    if let Some((_, text)) = view.naming_layer.as_mut().filter(|n| n.0 == i) {
                        let e =
                            egui::TextEdit::singleline(text).id(ui.scope_id().with("layer_name"));
                        let resp = ui.put(name.shrink(1.0), e);
                        if resp.lost_focus() {
                            if !ui.input(|i| i.key_pressed(Key::Escape)) {
                                todo = Some(Do::Rename(i, text.trim().to_string()));
                            }
                            view.naming_layer = None;
                        } else if !resp.has_focus() {
                            resp.request_focus();
                        }
                        continue;
                    }
                    let ink = if layer.shown {
                        ui.visuals().text_color()
                    } else {
                        t.dim_text
                    };
                    let font = egui::TextStyle::Body.resolve(ui.style());
                    ui.painter()
                        .with_clip_rect(name.intersect(ui.clip_rect()))
                        .text(
                            name.left_center(),
                            egui::Align2::LEFT_CENTER,
                            crate::native_lang::name(&layer.name),
                            font,
                            ink,
                        );
                    if resp.clicked() {
                        todo = Some(Do::Choose(i));
                    }
                    if !look.can_edit {
                        continue;
                    }
                    if resp.double_clicked() {
                        view.naming_layer = Some((i, layer.name.clone()));
                    }
                    resp.context_menu(|ui| {
                        if ui.button("Rename").clicked() {
                            view.naming_layer = Some((i, layer.name.clone()));
                            ui.close();
                        }
                        for (label, on, what) in [
                            ("Move Up", i + 1 < list.len(), Do::Move(i, i + 1)),
                            ("Move Down", i > 0, Do::Move(i, i.max(1) - 1)),
                            ("Move Selection Here", some, Do::Take(i)),
                            ("Delete Layer", list.len() > 1, Do::Remove(i)),
                        ] {
                            if ui.add_enabled(on, egui::Button::new(label)).clicked() {
                                todo = Some(what);
                                ui.close();
                            }
                        }
                    });
                }
            });
    }
    let Some(todo) = todo else {
        return;
    };
    if let Do::Choose(i) = todo {
        if let Ok(d) = &mut view.doc {
            d.edit().choose_layer(i);
        }
        return;
    }
    let ids = view.selected.clone();
    let Some(m) = view.edit() else {
        return;
    };
    match todo {
        Do::Add => m.add_layer(),
        Do::Remove(i) => m.remove_layer(i),
        Do::Rename(i, name) if !name.is_empty() => m.rename_layer(i, &name),
        Do::Show(i, on) => m.show_layer(i, on),
        Do::Lock(i, on) => m.lock_layer(i, on),
        Do::Move(a, b) => m.move_layer(a, b),
        Do::Take(i) => m.to_layer(&ids, i),
        Do::Rename(..) | Do::Choose(_) => {}
    }
    // what is hidden or gone is not selected
    view.select(ids);
}

/// An eye, or a padlock.
fn layer_mark(p: &egui::Painter, r: Rect, eye: bool, on: bool, ink: Color32) {
    let c = r.center();
    let ink = if on { ink } else { ink.gamma_multiply(0.35) };
    let line = Stroke::new(1.3, ink);
    if eye {
        let half = |up: f32| -> Vec<egui::Pos2> {
            (0..=8)
                .map(|k| {
                    let a = k as f32 / 8.0 * std::f32::consts::PI;
                    c + vec2(-6.0 * a.cos(), up * 4.0 * a.sin())
                })
                .collect()
        };
        p.line(half(-1.0), line);
        p.line(half(1.0), line);
        if on {
            p.circle_filled(c, 1.8, ink);
        } else {
            p.line_segment([c + vec2(-5.0, 5.0), c + vec2(5.0, -5.0)], line);
        }
    } else {
        let body = Rect::from_center_size(c + vec2(0.0, 2.5), vec2(9.0, 6.5));
        p.rect_filled(body, 1.0, ink);
        // open, the shackle hangs on one side
        let x = if on { 0.0 } else { 3.0 };
        let shackle: Vec<egui::Pos2> = (0..=8)
            .map(|k| {
                let a = k as f32 / 8.0 * std::f32::consts::PI;
                c + vec2(x - 2.8 * a.cos(), -2.5 - 3.0 * a.sin())
            })
            .collect();
        p.line(shackle, line);
    }
}

/// The buttons that line up and order.
fn arrange(ui: &mut Ui, n: usize, after: &mut Vec<i32>) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.menu_button("Order", |ui| {
            for (label, keys, id) in [
                ("Bring to Front", "Ctrl+Shift+]", CMD_FRONT),
                ("Bring Forward", "Ctrl+]", CMD_FORWARD),
                ("Send Backward", "Ctrl+[", CMD_BACKWARD),
                ("Send to Back", "Ctrl+Shift+[", CMD_BACK),
            ] {
                if ui
                    .add(egui::Button::new(label).shortcut_text(crate::shortcuts::shown(keys)))
                    .clicked()
                {
                    after.push(id);
                    ui.close();
                }
            }
        });
        ui.menu_button("Align", |ui| {
            for (i, (name, how)) in LINES.iter().enumerate() {
                let few = if matches!(how, LineUp::Across | LineUp::Down) {
                    3
                } else {
                    2
                };
                if ui.add_enabled(n >= few, egui::Button::new(*name)).clicked() {
                    after.push(CMD_LINE_UP + i as i32);
                    ui.close();
                }
            }
        });
    });
}

/// Position, size and turn.
fn place(ui: &mut Ui, view: &mut View) {
    let Some(frame) = view.frame() else {
        return;
    };
    let one = match &view.selected[..] {
        [id] => view.model().and_then(|m| m.shape(id)).cloned(),
        _ => None,
    };
    let b = one.as_ref().map_or(frame, |s| s.rect);
    let sized = one.as_ref().is_some_and(|s| s.resizable);
    let turned = one.as_ref().is_some_and(|s| s.rotatable);
    let mut new = b;
    let mut angle = one.as_ref().map_or(0.0, |s| s.angle.to_degrees());
    let mut changed = false;
    egui::Grid::new("diagram_place")
        .num_columns(4)
        .spacing([6.0, 4.0])
        .show(ui, |ui| {
            let mut number = |ui: &mut Ui, label: &str, v: &mut f64, on: bool, suffix: &str| {
                let l = ui.label(label);
                let drag = egui::DragValue::new(v)
                    .speed(1.0)
                    .max_decimals(1)
                    .suffix(suffix)
                    .update_while_editing(false);
                changed |= ui.add_enabled(on, drag).labelled_by(l.id).changed();
            };
            number(ui, "X", &mut new.x, true, "");
            number(ui, "Y", &mut new.y, true, "");
            ui.end_row();
            number(ui, "W", &mut new.w, sized, "");
            number(ui, "H", &mut new.h, sized, "");
            ui.end_row();
            if turned {
                number(ui, "Turn", &mut angle, true, "°");
                ui.end_row();
            }
        });
    if !changed {
        return;
    }
    let ids = view.selected.clone();
    let Some(m) = view.edit() else {
        return;
    };
    if new.min() != b.min() {
        m.translate(&ids, new.min() - b.min());
    }
    if let Some(s) = one {
        if (new.w, new.h) != (b.w, b.h) && new.w >= 1.0 && new.h >= 1.0 {
            m.set_rect(&s.id, new, false);
        }
        if (angle - s.angle.to_degrees()).abs() > 1e-6 {
            m.set_angle(&s.id, angle.to_radians());
        }
    }
}

/// One property. Returns its new value.
fn field(ui: &mut Ui, prop: &Prop, look: &Looks) -> Option<Value> {
    let id = egui::Id::unique(("diagram_property", look.tab, prop.key));
    let mut out = None;
    match &prop.field {
        Field::Color(list) => {
            ui.label(prop.label);
            let now = match &prop.value {
                Some(Value::Color(c)) => Some(*c),
                _ => None,
            };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
                for name in *list {
                    let c = Color::parse(name);
                    if swatch(ui, c, &look.tint, now == Some(c), prop.label, name) {
                        out = Some(Value::Color(c));
                    }
                }
                ui.spacing_mut().interact_size = vec2(20.0, 20.0);
                let mut c = now
                    .flatten()
                    .map_or(Color32::GRAY, |c| draw::color(c, &Tint::OWN));
                let more = egui::color_picker::color_edit_button_srgba(
                    ui,
                    &mut c,
                    egui::color_picker::Alpha::Opaque,
                )
                .on_hover_text(if look.tint.is_own() {
                    "Another colour"
                } else {
                    "Another colour, as the file has it: the theme shades it"
                });
                if !look.tint.is_own() {
                    // as the shapes show it
                    let shown = now.flatten().map_or(c, |c| draw::color(c, &look.tint));
                    ui.painter().rect_filled(more.rect.shrink(1.0), 2.0, shown);
                }
                if more.changed() {
                    out = Some(Value::Color(Some(Color([c.r(), c.g(), c.b(), 255]))));
                }
            });
        }
        Field::Choice(list) => {
            let now = match &prop.value {
                Some(Value::Text(t)) => t.as_str(),
                _ => "",
            };
            if list.len() <= 4 {
                ui.label(prop.label);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
                    for (v, name) in *list {
                        if ui.selectable_label(now == *v, *name).clicked() && now != *v {
                            out = Some(Value::Text(v.to_string()));
                        }
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    ui.label(prop.label);
                    let shown = list.iter().find(|(v, _)| *v == now).map_or(now, |l| l.1);
                    egui::ComboBox::from_id_salt(id)
                        .selected_text(shown)
                        .width(ui.available_width() - 8.0)
                        .show_ui(ui, |ui| {
                            for (v, name) in *list {
                                if ui.selectable_label(now == *v, *name).clicked() {
                                    out = Some(Value::Text(v.to_string()));
                                }
                            }
                        });
                });
            }
        }
        Field::Num(low, high, step) => {
            ui.horizontal(|ui| {
                let l = ui.label(prop.label);
                let mut v = match prop.value {
                    Some(Value::Num(v)) => v,
                    _ => *low,
                };
                let drag = egui::DragValue::new(&mut v)
                    .range(*low..=*high)
                    .speed(step / 4.0)
                    .max_decimals(2)
                    .update_while_editing(false);
                if ui.add(drag).labelled_by(l.id).changed() {
                    let v = if *step >= 1.0 { v.round() } else { v };
                    out = Some(Value::Num(v));
                }
            });
        }
        Field::Flag => {
            let mut on = matches!(prop.value, Some(Value::Flag(true)));
            let mixed = prop.value.is_none();
            let check = egui::Checkbox::new(&mut on, prop.label).indeterminate(mixed);
            if ui.add(check).changed() {
                out = Some(Value::Flag(on));
            }
        }
        Field::Text | Field::Long => {
            // written when the field is left
            let now = match &prop.value {
                Some(Value::Text(t)) => t.clone(),
                _ => String::new(),
            };
            let long = prop.field == Field::Long;
            let mut text = ui
                .data(|d| d.get_temp::<String>(id))
                .unwrap_or_else(|| now.clone());
            let l = ui.label(prop.label);
            let edit = if long {
                egui::TextEdit::multiline(&mut text).desired_rows(3)
            } else {
                egui::TextEdit::singleline(&mut text)
            };
            let resp = ui
                .add(edit.id(id.with("field")).desired_width(f32::INFINITY))
                .labelled_by(l.id);
            if resp.has_focus() {
                ui.data_mut(|d| d.insert_temp(id, text));
            } else if resp.lost_focus() {
                ui.data_mut(|d| d.remove::<String>(id));
                if text != now && !ui.input(|i| i.key_pressed(Key::Escape)) {
                    out = Some(Value::Text(text));
                }
            } else {
                ui.data_mut(|d| d.remove::<String>(id));
            }
        }
    }
    out
}

/// A colour to click on.
fn swatch(ui: &mut Ui, c: Option<Color>, tint: &Tint, on: bool, what: &str, name: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
    let name = if c.is_none() { "none" } else { name };
    resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::Button,
            ui.is_enabled(),
            on,
            format!("{what} {name}"),
        )
    });
    let p = ui.painter();
    let edge = ui.visuals().widgets.noninteractive.fg_stroke.color;
    match c {
        Some(c) => {
            p.rect_filled(r.shrink(2.0), 3.0, draw::color(c, tint));
        }
        None => {
            p.rect_filled(r.shrink(2.0), 3.0, tint.paper());
            let l = [r.shrink(4.0).left_bottom(), r.shrink(4.0).right_top()];
            p.line_segment(l, Stroke::new(1.5, Color32::RED));
        }
    }
    let line = if on {
        Stroke::new(2.0, ui.visuals().selection.stroke.color)
    } else {
        Stroke::new(1.0, edge.gamma_multiply(0.4))
    };
    let at = if on { r } else { r.shrink(2.0) };
    p.rect_stroke(at, 3.0, line, egui::StrokeKind::Inside);
    resp.on_hover_text(name).clicked()
}

/// The tabs of the pages.
pub fn pages(ui: &mut Ui, view: &mut View, r: Rect, look: &Looks) {
    let t = look.theme;
    ui.painter().rect_filled(r, 0.0, t.bg);
    let line = Stroke::new(1.0, t.line);
    ui.painter()
        .line_segment([r.left_top(), r.right_top()], line);
    let Some((names, now)) = view.model().map(|m| (m.pages(), m.page())) else {
        return;
    };
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(6.0, 2.0))));
    ui.set_clip_rect(r.intersect(ui.clip_rect()));
    enum Do {
        Show(usize),
        Add(bool),
        Remove(usize),
        Rename(usize, String),
        Move(usize, usize),
    }
    let mut todo = None;
    egui::ScrollArea::horizontal()
        .id_salt("diagram_pages")
        .show(&mut ui, |ui| {
            ui.horizontal_centered(|ui| {
                for (i, name) in names.iter().enumerate() {
                    if let Some((_, text)) = view.naming.as_mut().filter(|n| n.0 == i) {
                        let id = ui.scope_id().with("page_name");
                        let e = egui::TextEdit::singleline(text).id(id).desired_width(90.0);
                        let resp = ui.add(e);
                        if resp.lost_focus() {
                            if !ui.input(|i| i.key_pressed(Key::Escape)) {
                                todo = Some(Do::Rename(i, text.trim().to_string()));
                            }
                            view.naming = None;
                        } else if !resp.has_focus() {
                            resp.request_focus();
                        }
                        continue;
                    }
                    let resp = ui.selectable_label(i == now, name);
                    if resp.clicked() {
                        todo = Some(Do::Show(i));
                    }
                    if resp.double_clicked() && look.can_edit {
                        view.naming = Some((i, name.clone()));
                    }
                    if look.can_edit {
                        resp.context_menu(|ui| {
                            if ui.button("Rename").clicked() {
                                view.naming = Some((i, name.clone()));
                                ui.close();
                            }
                            for (label, on, what) in [
                                ("Move Left", i > 0, Do::Move(i, i.max(1) - 1)),
                                ("Move Right", i + 1 < names.len(), Do::Move(i, i + 1)),
                                ("Delete Page", names.len() > 1, Do::Remove(i)),
                            ] {
                                if ui.add_enabled(on, egui::Button::new(label)).clicked() {
                                    todo = Some(what);
                                    ui.close();
                                }
                            }
                        });
                    }
                }
                if look.can_edit {
                    let add = ui
                        .button("+")
                        .on_hover_text("New page (right-click: a copy of this one)");
                    if add.clicked() {
                        todo = Some(Do::Add(false));
                    }
                    if add.secondary_clicked() {
                        todo = Some(Do::Add(true));
                    }
                }
            });
        });
    let Some(todo) = todo else {
        return;
    };
    let mut same = false;
    if let Do::Show(i) = todo {
        if let Ok(d) = &mut view.doc {
            d.edit().show_page(i);
        }
    } else if let Some(m) = view.edit() {
        match todo {
            Do::Add(copy) => m.add_page(copy),
            Do::Remove(i) => m.remove_page(i),
            Do::Rename(i, name) => {
                same = true;
                if !name.is_empty() {
                    m.rename_page(i, &name);
                }
            }
            Do::Move(a, b) => {
                same = true;
                m.move_page(a, b);
            }
            Do::Show(_) => {}
        }
    }
    view.props = None;
    if !same {
        view.select(Vec::new());
        view.fit = true;
    }
}
