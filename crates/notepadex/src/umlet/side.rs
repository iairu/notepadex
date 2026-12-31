//! The panels beside a diagram: the palettes of elements, and the text and
//! properties of what is selected.

use super::{edit, paint, Change, Drawing, View};
use crate::app::{read_config, write_config};
use crate::scroll_menu::UiExt as _;
use crate::theme::Theme;
use crate::tint::Tint;
use egui::{pos2, vec2, Key, Modifiers, Pos2, Rect, Sense, Stroke, Ui};
use nex_umlet::{pt, Diagram, Element, Pt};

/// The palette of the elements the user put there.
pub const OWN: &str = "My Palette";
const OWN_FILE: &str = "umlet-palette.uxf";
const STATE_FILE: &str = "umlet.json";

struct Palette {
    name: String,
    diagram: Diagram,
    drawing: Drawing,
}

pub struct Side {
    /// Read when the first diagram shows.
    palettes: Vec<Palette>,
    chosen: String,
    /// The element last clicked in the palette.
    picked: Option<usize>,
    /// The elements dragged out of the palette, and where the pointer took
    /// hold of them.
    pub placing: Option<(Vec<Element>, Pt)>,
    pub hidden: bool,
    /// Drawn on white whatever the theme.
    pub white: bool,
    pub width: f32,
    /// How much of the height the palette has.
    split: f32,
    loaded: bool,
    /// Where the palette was drawn last.
    #[cfg(test)]
    pub place: Option<paint::At>,
}

impl Default for Side {
    fn default() -> Side {
        Side {
            palettes: Vec::new(),
            chosen: String::new(),
            picked: None,
            placing: None,
            hidden: false,
            white: false,
            width: 300.0,
            split: 0.5,
            loaded: false,
            #[cfg(test)]
            place: None,
        }
    }
}

impl Side {
    /// Reads the palettes and how the panels were left, once.
    pub fn load(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        if let Some(v) =
            read_config(STATE_FILE).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        {
            self.hidden = v["hidden"].as_bool().unwrap_or(false);
            self.white = v["white"].as_bool().unwrap_or(false);
            if let Some(w) = v["width"].as_f64() {
                self.width = (w as f32).clamp(160.0, 900.0);
            }
            if let Some(s) = v["split"].as_f64() {
                self.split = (s as f32).clamp(0.1, 0.9);
            }
            self.chosen = v["palette"].as_str().unwrap_or_default().to_string();
        }
        let mut add = |name: String, diagram: Diagram| {
            self.palettes.push(Palette {
                name,
                diagram,
                drawing: Drawing::default(),
            });
        };
        for p in &nex_umlet::palettes::PALETTES {
            add(p.name.to_string(), p.diagram());
        }
        if let Some(d) = read_config(OWN_FILE).and_then(|t| nex_umlet::file::parse(&t).ok()) {
            add(OWN.to_string(), d);
        }
        // palettes made with UMLet, or as diagrams
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut files: Vec<_> = std::fs::read_dir(palette_dir())
                .into_iter()
                .flatten()
                .filter_map(|e| Some(e.ok()?.path()))
                .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("uxf")))
                .collect();
            files.sort();
            for f in files {
                let d = std::fs::read(&f)
                    .ok()
                    .and_then(|b| nex_umlet::file::parse(&String::from_utf8_lossy(&b)).ok());
                if let (Some(d), Some(name)) = (d, f.file_stem()) {
                    add(name.to_string_lossy().into_owned(), d);
                }
            }
        }
        if !self.palettes.iter().any(|p| p.name == self.chosen) {
            self.chosen = self.palettes[0].name.clone();
        }
    }

    fn save(&self) {
        if !self.loaded {
            return;
        }
        let v = serde_json::json!({
            "hidden": self.hidden,
            "white": self.white,
            "width": self.width,
            "split": self.split,
            "palette": self.chosen,
        });
        crate::app::store_config(STATE_FILE, &format!("{v:#}\n"));
    }

    pub fn toggle_hidden(&mut self) {
        self.load();
        self.hidden = !self.hidden;
        self.save();
    }

    pub fn toggle_white(&mut self) {
        self.load();
        self.white = !self.white;
        self.save();
    }

    /// Puts `elements` in the user's palette, below what is there.
    pub fn add_own(&mut self, elements: &[Element]) -> Result<(), String> {
        self.load();
        if !self.palettes.iter().any(|p| p.name == OWN) {
            self.palettes.push(Palette {
                name: OWN.to_string(),
                diagram: Diagram::default(),
                drawing: Drawing::default(),
            });
        }
        let Some(own) = self.palettes.iter_mut().find(|p| p.name == OWN) else {
            return Ok(());
        };
        let from = elements
            .iter()
            .map(|e| e.rect)
            .reduce(|a, b| a.union(&b))
            .unwrap_or_default();
        let below = own.diagram.bounds().map_or(10.0, |b| b.bottom() + 20.0);
        let by = edit::offset(pt(from.x, from.y), pt(10.0, below));
        own.diagram.insert(elements, by);
        own.drawing = Drawing::default();
        let text = own.diagram.to_xml();
        self.chosen = OWN.to_string();
        self.save();
        write_config(OWN_FILE, &text).map_err(|e| format!("{OWN_FILE}: {e}"))
    }

    fn remove_own(&mut self, i: usize) {
        if let Some(own) = self.palettes.iter_mut().find(|p| p.name == OWN) {
            let ids = own.diagram.grouped(i);
            edit::remove(&mut own.diagram, &ids);
            own.drawing = Drawing::default();
            crate::app::store_config(OWN_FILE, &own.diagram.to_xml());
        }
        self.picked = None;
    }
}

/// Where the user's palettes are looked for: `.uxf` files.
#[cfg(not(target_arch = "wasm32"))]
fn palette_dir() -> std::path::PathBuf {
    crate::app::config_dir().join("umlet-palettes")
}

pub struct Look<'a> {
    pub theme: &'a Theme,
    /// The colours the diagram is shown in.
    pub tint: Tint,
    pub can_edit: bool,
    pub tab: u64,
}

/// The panels in `rect`, with the divider at their left.
pub fn show(ui: &mut Ui, side: &mut Side, view: &mut View, rect: Rect, look: &Look<'_>) -> Change {
    let t = look.theme;
    ui.painter().rect_filled(rect, 0.0, t.bg);
    let mut change = Change::None;
    let grip = Rect::from_min_max(
        pos2(rect.left() - 3.0, rect.top()),
        pos2(rect.left() + 3.0, rect.bottom()),
    );
    let middle = rect.top() + rect.height() * side.split;
    let bar = Rect::from_min_max(
        pos2(rect.left() + 3.0, middle - 3.0),
        pos2(rect.right(), middle + 3.0),
    );
    let top = Rect::from_min_max(rect.min, pos2(rect.right(), middle)).shrink2(vec2(6.0, 4.0));
    let bottom = Rect::from_min_max(pos2(rect.left(), middle), rect.max).shrink2(vec2(6.0, 6.0));
    let mut child = |r: Rect, name: &str| {
        let mut c = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("umlet_side", name))
                .max_rect(r)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        c.set_clip_rect(r.intersect(ui.clip_rect()));
        c
    };
    if palette(&mut child(top, "palette"), side, view, look) {
        change = Change::Done;
    }
    let typed = properties(&mut child(bottom, "properties"), view, look);
    if typed != Change::None {
        change = typed;
    }
    for (r, icon, name) in [
        (grip, egui::CursorIcon::ResizeHorizontal, "width"),
        (bar, egui::CursorIcon::ResizeVertical, "split"),
    ] {
        let resp = ui
            .interact(r, ui.scope_id().with(("umlet_grip", name)), Sense::DRAG)
            .on_hover_cursor(icon);
        if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged()) {
            if name == "width" {
                side.width = (rect.right() - p.x).clamp(160.0, 900.0);
            } else {
                side.split = ((p.y - rect.top()) / rect.height().max(1.0)).clamp(0.1, 0.9);
            }
        }
        if resp.drag_stopped() {
            side.save();
        }
        let hot = resp.hovered() || resp.dragged();
        let c = if hot { t.accent } else { t.line };
        let ends = if name == "width" {
            [rect.left_top(), rect.left_bottom()]
        } else {
            [pos2(rect.left(), middle), pos2(rect.right(), middle)]
        };
        ui.painter().line_segment(ends, Stroke::new(1.0, c));
    }
    change
}

/// The palette: its name, and its elements to take. True when one was
/// added to the diagram.
fn palette(ui: &mut Ui, side: &mut Side, view: &mut View, look: &Look<'_>) -> bool {
    let before = side.chosen.clone();
    egui::ComboBox::from_id_salt("umlet_palette")
        .width(ui.available_width())
        .selected_text(crate::native_lang::ui(&side.chosen))
        .height(420.0)
        .show_ui(ui, |ui| {
            for p in &side.palettes {
                ui.selectable_value(
                    &mut side.chosen,
                    p.name.clone(),
                    crate::native_lang::ui(&p.name),
                );
            }
        })
        .response
        .on_hover_text("The palettes. Double-click an element to add it, or drag it");
    if side.chosen != before {
        side.picked = None;
        side.save();
    }
    let own = side.chosen == OWN;
    let Some(p) = side.palettes.iter_mut().find(|p| p.name == side.chosen) else {
        return false;
    };
    let mut added = false;
    let mut remove = None;
    let (picked, placing) = (&mut side.picked, &mut side.placing);
    #[cfg(test)]
    let place = &mut side.place;
    egui::Frame::NONE.fill(look.tint.paper()).show(ui, |ui| {
        egui::ScrollArea::both()
            .id_salt(&p.name)
            .auto_shrink(false)
            .show(ui, |ui| {
                let Some(all) = p.diagram.bounds() else {
                    ui.weak("Empty");
                    return;
                };
                const EDGE: f32 = 10.0;
                let room = ui.available_width() - 2.0 * EDGE;
                let zoom = (room / all.w.max(1.0) as f32).clamp(0.5, 1.0);
                let size = vec2(all.w as f32, all.h as f32) * zoom + vec2(EDGE, EDGE) * 2.0;
                let (r, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
                let at = paint::At {
                    origin: r.min + vec2(EDGE, EDGE) - vec2(all.x as f32, all.y as f32) * zoom,
                    zoom,
                };
                #[cfg(test)]
                {
                    *place = Some(at);
                }
                paint::draw(ui.painter(), at, p.drawing.of(&p.diagram, look.tint));
                let under = |q: Pos2| edit::hit(&p.diagram, at.back(q), 8.0);
                let hovered = resp.hover_pos().and_then(under);
                for (i, c) in [
                    (hovered, look.theme.accent.gamma_multiply(0.5)),
                    (*picked, look.theme.accent),
                ] {
                    if let Some(e) = i.and_then(|i| p.diagram.elements.get(i)) {
                        ui.painter().rect_stroke(
                            at.rect(&e.rect).expand(2.0),
                            2.0,
                            Stroke::new(1.0, c),
                            egui::StrokeKind::Outside,
                        );
                    }
                }
                let pressed = ui.input(|i| i.pointer.press_origin());
                if resp.drag_started() && look.can_edit {
                    if let Some((q, i)) = pressed.and_then(|q| Some((q, under(q)?))) {
                        *picked = Some(i);
                        let part = p.diagram.part(&p.diagram.grouped(i));
                        *placing = Some((part.elements, at.back(q)));
                    }
                }
                if resp.clicked() || resp.secondary_clicked() {
                    *picked = hovered;
                }
                if resp.double_clicked() && look.can_edit {
                    if let Some(i) = hovered {
                        added |= add(view, &p.diagram.part(&p.diagram.grouped(i)).elements);
                    }
                }
                resp.context_menu(|ui| {
                    let chosen = *picked;
                    let ok = chosen.is_some() && look.can_edit;
                    if ui
                        .add_enabled(ok, egui::Button::new("Add to Diagram"))
                        .clicked()
                    {
                        if let Some(i) = chosen {
                            added |= add(view, &p.diagram.part(&p.diagram.grouped(i)).elements);
                        }
                    }
                    if own
                        && ui
                            .add_enabled(chosen.is_some(), egui::Button::new("Remove from Palette"))
                            .clicked()
                    {
                        remove = chosen;
                    }
                });
            });
    });
    if let Some(i) = remove {
        side.remove_own(i);
    }
    added
}

/// Adds `elements` in the middle of what shows, beside what is there.
fn add(view: &mut View, elements: &[Element]) -> bool {
    let Some(b) = elements.iter().map(|e| e.rect).reduce(|a, b| a.union(&b)) else {
        return false;
    };
    let centre = view.at().back(view.area.center());
    let mut by = edit::offset(b.center(), centre);
    if let Ok(d) = &view.diagram {
        while d.elements.iter().any(|e| {
            let r = elements[0].rect.moved(by);
            (e.rect.x, e.rect.y) == (r.x, r.y)
        }) {
            by = pt(by.x + 20.0, by.y + 20.0);
        }
    }
    view.insert(elements, by)
}

/// What an element is called in the properties' title.
fn title(e: &Element) -> String {
    let kind = e.kind().trim_start_matches("UML");
    let mut out = String::new();
    for c in kind.chars() {
        if c.is_uppercase() && !out.is_empty() && !out.ends_with(char::is_uppercase) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// Sets a property of what is selected, or of the diagram.
pub fn set(view: &mut View, key: &str, value: Option<&str>) -> bool {
    let ids = view.selected.clone();
    let Some(d) = view.edit() else {
        return false;
    };
    if ids.is_empty() {
        let mut notes = Element::new("", Default::default(), d.help.as_deref().unwrap_or(""));
        notes.set_value(key, value);
        d.help = Some(notes.text.trim_start_matches('\n').to_string()).filter(|h| !h.is_empty());
    } else {
        edit::change(d, &ids, |e| e.set_value(key, value));
    }
    true
}

/// Colours to choose from; Some(None) takes the colour away.
pub fn colors(ui: &mut Ui, tint: &Tint) -> Option<Option<String>> {
    let mut out = None;
    egui::Grid::new("umlet_colors")
        .spacing(vec2(4.0, 4.0))
        .show(ui, |ui| {
            for (i, name) in nex_umlet::draw::COLORS.iter().enumerate() {
                let [r, g, b] = nex_umlet::draw::color(name).unwrap_or_default();
                let swatch = egui::Button::new("")
                    .fill(tint.color([r, g, b, 255]))
                    .min_size(vec2(22.0, 22.0));
                let resp = ui.add(swatch).on_hover_text(*name);
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, *name));
                if resp.clicked() {
                    out = Some(Some(name.to_string()));
                    ui.close();
                }
                if i % 5 == 4 {
                    ui.end_row();
                }
            }
        });
    if ui.button("Default").clicked() {
        out = Some(None);
        ui.close();
    }
    out
}

/// The text of the selected element (or the diagram's notes), and its
/// properties to choose from.
fn properties(ui: &mut Ui, view: &mut View, look: &Look<'_>) -> Change {
    let Ok(d) = &view.diagram else {
        return Change::None;
    };
    let ids = view.selected.clone();
    let one = match ids[..] {
        [i] => d.elements.get(i),
        _ => None,
    };
    let name = match (one, ids.len()) {
        (Some(e), _) => title(e),
        (None, 0) => "Notes of the diagram".to_string(),
        (None, n) => crate::said!("{n} elements"),
    };
    let first = ids.first().and_then(|i| d.elements.get(*i));
    let mut chosen: Option<(String, Option<String>)> = None;
    ui.horizontal(|ui| {
        ui.strong(name);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_enabled_ui(look.can_edit, |ui| {
                ui.menu_button("+ Property", |ui| {
                    ui.set_min_width(240.0);
                    for p in edit::properties(first) {
                        ui.scroll_menu_button(format!("{}   {}", p.key, p.what), |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(360.0)
                                .show(ui, |ui| {
                                    for v in p.values {
                                        if ui.button(*v).clicked() {
                                            chosen = Some((p.key.into(), Some(v.to_string())));
                                            ui.close();
                                        }
                                    }
                                    if ui.button("Remove").clicked() {
                                        chosen = Some((p.key.into(), None));
                                        ui.close();
                                    }
                                });
                        });
                    }
                })
                .response
                .on_hover_text("Set a property of the selection");
                if !ids.is_empty() {
                    for (label, key, tip) in [
                        ("Bg", "bg", "Background colour"),
                        ("Fg", "fg", "Colour of lines and text"),
                    ] {
                        ui.menu_button(label, |ui| {
                            if let Some(c) = colors(ui, &look.tint) {
                                chosen = Some((key.into(), c));
                            }
                        })
                        .response
                        .on_hover_text(tip);
                    }
                }
            });
        });
    });
    if let Some((key, value)) = chosen {
        return if set(view, &key, value.as_deref()) {
            Change::Done
        } else {
            Change::None
        };
    }
    if ids.len() > 1 {
        ui.weak("Fg, Bg and + Property change all of them.");
        return Change::None;
    }

    let mut text = match one {
        Some(e) => e.text.clone(),
        None => d.help.clone().unwrap_or_default(),
    };
    let mut code = one.and_then(|e| e.code.clone());
    let error = one.and_then(|e| {
        let look = nex_umlet::Look {
            size: d.font_size(),
            ..nex_umlet::Look::PRINT
        };
        nex_umlet::draw(e, &look).error
    });
    let id = text_id(look.tab);
    // Ctrl+Space, before the field sees the key
    let complete = ui.memory(|m| m.has_focus(id))
        && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Space));
    let suggested: Vec<String> = caret_line(ui.ctx(), id, &text)
        .filter(|_| ui.memory(|m| m.has_focus(id)))
        .map(|(typed, _)| edit::suggestions(one, &typed))
        .unwrap_or_default();
    let below = 24.0
        + if error.is_some() { 40.0 } else { 0.0 }
        + if code.is_some() {
            ui.available_height() * 0.5
        } else {
            0.0
        };
    let height = (ui.available_height() - below).max(40.0);
    let mut accept = complete.then(|| suggested.first().cloned()).flatten();
    let (mut changed, mut code_changed) = (false, false);
    egui::ScrollArea::vertical()
        .id_salt("umlet_text")
        .max_height(height)
        .min_scrolled_height(height)
        .show(ui, |ui| {
            let resp = ui.add_sized(
                vec2(ui.available_width(), height),
                egui::TextEdit::multiline(&mut text)
                    .id(id)
                    .code_editor()
                    .interactive(look.can_edit)
                    .hint_text(if one.is_none() {
                        "Notes, or fontsize= for the whole diagram"
                    } else {
                        "The element's text, and properties as key=value"
                    })
                    .desired_width(f32::INFINITY),
            );
            changed = resp.changed();
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, "Properties")
            });
        });
    ui.horizontal(|ui| {
        egui::ScrollArea::horizontal()
            .id_salt("umlet_suggestions")
            .show(ui, |ui| {
                for s in suggested.iter().take(12) {
                    // (pressed, not clicked: the field keeps the keyboard)
                    let b = ui
                        .add(egui::Button::new(s).small().sense(Sense::click()))
                        .on_hover_text(crate::shortcuts::shown("Ctrl+Space takes the first one"));
                    if b.is_pointer_button_down_on() {
                        accept = Some(s.clone());
                    }
                }
            });
    });
    if let Some(e) = &error {
        ui.colored_label(look.theme.error, e.lines().collect::<Vec<_>>().join(": "));
    }
    if let Some(code) = &mut code {
        ui.label("Java code of the element");
        egui::ScrollArea::vertical()
            .id_salt("umlet_code")
            .show(ui, |ui| {
                code_changed = ui
                    .add(
                        egui::TextEdit::multiline(code)
                            .code_editor()
                            .interactive(look.can_edit)
                            .desired_width(f32::INFINITY),
                    )
                    .changed();
            });
    }
    if let Some((s, (typed, at))) = accept.zip(caret_line(ui.ctx(), id, &text)) {
        let from = at - typed.chars().count();
        let chars: Vec<char> = text.chars().collect();
        let end = (at..chars.len())
            .find(|i| chars[*i] == '\n')
            .unwrap_or(chars.len());
        text = chars[..from]
            .iter()
            .copied()
            .chain(s.chars())
            .chain(chars[end..].iter().copied())
            .collect();
        put_caret(ui.ctx(), id, from + s.chars().count());
        ui.memory_mut(|m| m.request_focus(id));
        changed = true;
    }
    if !look.can_edit || !(changed || code_changed) {
        return Change::None;
    }
    let Some(d) = view.edit() else {
        return Change::None;
    };
    match ids[..] {
        [i] => {
            if code_changed {
                d.elements[i].code = code;
            }
            edit::set_text(d, i, &text);
        }
        _ => d.help = Some(text).filter(|t| !t.is_empty()),
    }
    Change::Typed
}

/// The properties' text field of tab `tab`.
pub fn text_id(tab: u64) -> egui::Id {
    egui::Id::unique(("umlet_properties", tab))
}

/// What is typed before the caret in its line, and where the caret is
/// (in characters).
fn caret_line(ctx: &egui::Context, id: egui::Id, text: &str) -> Option<(String, usize)> {
    let state = egui::TextEdit::load_state(ctx, id)?;
    let at = usize::from(state.cursor.char_range()?.primary.index);
    let before: String = text.chars().take(at).collect();
    let at = before.chars().count();
    let line = before.rsplit('\n').next().unwrap_or("").to_string();
    Some((line, at))
}

pub fn put_caret(ctx: &egui::Context, id: egui::Id, at: usize) {
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let c = egui::text::CCursor::new(at);
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(c)));
    state.store(ctx, id);
}
