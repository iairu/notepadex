//! The docking manager: every panel (Folder as Workspace, Function List,
//! Git, Markdown Preview, the terminal, Search results...) can be docked on
//! any side of the window, or unpinned to float over it. A panel moves by
//! dragging its caption: dropped near an edge of the window it docks there
//! (the edge lights up while it is over it), dropped anywhere else it
//! floats where it was dropped. The ▾ button of the caption does the same
//! from a menu.
//!
//! A side dock holds two halves: dropped on the far half of a dock (or
//! with ▾ > Side by Side), a panel sits beside the panels already there
//! instead of behind them as a tab. In the left and right docks the halves
//! stack one above the other, in the top and bottom docks they stand next
//! to each other; the bar between them resizes them.

use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke, Ui};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    Left,
    Right,
    Top,
    Bottom,
    /// Unpinned: a window of its own over the editor.
    Float,
}

impl Place {
    pub const SIDES: [Place; 4] = [Place::Left, Place::Right, Place::Top, Place::Bottom];

    pub fn name(self) -> &'static str {
        match self {
            Place::Left => "left",
            Place::Right => "right",
            Place::Top => "top",
            Place::Bottom => "bottom",
            Place::Float => "float",
        }
    }

    fn from_name(s: &str) -> Option<Place> {
        [
            Place::Left,
            Place::Right,
            Place::Top,
            Place::Bottom,
            Place::Float,
        ]
        .into_iter()
        .find(|p| p.name() == s)
    }

    /// 0 to 3 for the sides.
    pub fn index(self) -> usize {
        match self {
            Place::Left => 0,
            Place::Right => 1,
            Place::Top => 2,
            Place::Bottom => 3,
            Place::Float => 4,
        }
    }
}

/// A caption being dragged.
#[derive(Debug, Clone)]
struct Drag {
    key: String,
    /// Where the pointer holds the window, from its top left corner.
    grab: egui::Vec2,
    /// The pointer went down here.
    from: egui::Pos2,
    /// Moved far enough to be a move, not a click.
    moving: bool,
    /// The size of the pane when the drag started.
    size: egui::Vec2,
}

#[derive(Debug, Default)]
pub struct Docking {
    /// The panes moved from where they start.
    places: HashMap<String, Place>,
    /// Where the floating panes are, and their size.
    floats: HashMap<String, Rect>,
    drag: Option<Drag>,
    /// A pane whose caption asked for a new place this frame.
    pub moved: bool,
    /// The pane just docked by dropping or the menu: it becomes the one
    /// shown in its dock.
    pub docked: Option<(String, Place)>,
    /// The panes in the second half of their dock.
    second: HashSet<String>,
    /// The share of each side dock its first half takes (0: unset, half).
    ratios: [f32; 4],
    /// The panes that can sit in a half of a dock (the panels).
    halves: HashSet<String>,
    /// Where each side dock of the panels was drawn this frame: dropped
    /// on one, a pane joins it.
    pub bodies: [Option<Rect>; 4],
    /// The same of the last frame.
    drawn: [Option<Rect>; 4],
    /// Where a pane in a window outside of NotepadEX's (a plugin's panel)
    /// would dock, while the user moves that window.
    over: Option<Target>,
    /// What is lit up as the place a pane goes to.
    shade: Option<Rect>,
    /// The width (sides) or height (top, bottom) of the docked panes, by
    /// [`size_key`]. Of this computer only: not in [`Docking::value`].
    sizes: HashMap<String, f32>,
    /// How often the sizes were replaced: egui keeps the size of a pane by
    /// its id, so the pane gets another one.
    resized: u32,
    /// The same of the floating panes, each by its own count.
    refloated: HashMap<String, u32>,
    /// Counts the changes of all that is kept.
    changes: u64,
    /// Which pane has the keyboard (crate::panel_keys).
    pub focus: crate::panel_keys::State,
}

/// The name of pane `key`'s size at `place`.
fn size_key(key: &str, place: Place) -> String {
    format!("{key}@{}", place.name())
}

/// The sizes a docked pane can have.
fn size_range(place: Place) -> std::ops::RangeInclusive<f32> {
    if matches!(place, Place::Left | Place::Right) {
        90.0..=900.0
    } else {
        60.0..=900.0
    }
}

/// Where a dragged pane would go if dropped now.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Target {
    /// Docked on a side, in the first half.
    Edge(Place),
    /// In a half of a side dock: the second one when `true`.
    Half(Place, bool),
}

/// What a pane's caption asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Caption {
    pub close: bool,
    /// The caption's room for the pane's own buttons: right of the title,
    /// left of the dock and close buttons.
    pub bar: Rect,
}

/// How high the caption of a pane is.
pub const CAPTION_H: f32 = 22.0;

/// Room the edges give for dropping a pane on them.
const EDGE: f32 = 56.0;

impl Docking {
    pub fn place(&self, key: &str, default: Place) -> Place {
        self.places.get(key).copied().unwrap_or(default)
    }

    /// Every pane back where it starts, before [`Docking::restore`].
    pub fn reset(&mut self) {
        self.places.clear();
        self.floats.clear();
        self.second.clear();
        self.ratios = [0.0; 4];
        self.docked = None;
        self.drag = None;
        self.changes += 1;
    }

    /// Another number after every change of what is kept: places, floating
    /// windows, halves and sizes.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// The sizes of the docked panes: `key@place=size;...`.
    pub fn sizes_value(&self) -> String {
        let mut all: Vec<String> = self
            .sizes
            .iter()
            .map(|(k, s)| format!("{k}={}", s.round()))
            .collect();
        all.sort();
        all.join(";")
    }

    /// Gives the docked panes the sizes of `value`, the others the ones
    /// they start with.
    pub fn restore_sizes(&mut self, value: &str) {
        self.sizes.clear();
        for item in value.split(';') {
            let Some((key, size)) = item.rsplit_once('=') else {
                continue;
            };
            if let Some(size) = size.parse::<f32>().ok().filter(|s| s.is_finite()) {
                self.sizes.insert(key.to_string(), size.clamp(60.0, 900.0));
            }
        }
        self.resized += 1;
        self.changes += 1;
    }

    /// Pane `key`, which starts with `first`, was drawn with `size`.
    fn sized(&mut self, ctx: &egui::Context, key: &str, place: Place, first: f32, size: f32) {
        // a window made very small, or minimized, says nothing
        let window = ctx.content_rect().size();
        if !size.is_finite() || window.x < 400.0 || window.y < 300.0 {
            return;
        }
        let key = size_key(key, place);
        let was = self.sizes.get(&key).copied().unwrap_or(first);
        if (was - size).abs() >= 1.0 {
            self.sizes.insert(key, size);
            self.changes += 1;
        }
    }

    pub fn set_place(&mut self, key: &str, place: Place) {
        self.set_half(key, place, false);
    }

    /// Docks pane `key` on `place`, in its second half when `second`.
    pub fn set_half(&mut self, key: &str, place: Place, second: bool) {
        self.places.insert(key.to_string(), place);
        if second && place != Place::Float {
            self.second.insert(key.to_string());
        } else {
            self.second.remove(key);
        }
        self.moved = true;
        self.changes += 1;
        self.docked = Some((key.to_string(), place));
    }

    /// Whether pane `key` is in the second half of its dock.
    pub fn is_second(&self, key: &str) -> bool {
        self.second.contains(key)
    }

    /// The share of side dock `side` its first half takes.
    pub fn ratio(&self, side: Place) -> f32 {
        match self.ratios.get(side.index()) {
            Some(r) if *r > 0.0 => *r,
            _ => 0.5,
        }
    }

    pub fn set_ratio(&mut self, side: Place, ratio: f32) {
        if let Some(r) = self.ratios.get_mut(side.index()) {
            *r = ratio.clamp(0.1, 0.9);
            self.moved = true;
            self.changes += 1;
        }
    }

    /// The panes moved, for config.xml: `key=place[@x,y,w,h];...`.
    pub fn value(&self) -> String {
        let mut keys: Vec<&String> = self.places.keys().collect();
        keys.sort();
        keys.into_iter()
            .map(|k| {
                let place = self.places.get(k).copied().unwrap_or(Place::Float);
                let mut v = format!("{k}={}", place.name());
                if self.second.contains(k.as_str()) {
                    v.push_str("/2");
                }
                if let Some(r) = self.floats.get(k) {
                    v.push_str(&format!(
                        "@{},{},{},{}",
                        r.min.x.round(),
                        r.min.y.round(),
                        r.width().round(),
                        r.height().round()
                    ));
                }
                v
            })
            .chain(Place::SIDES.into_iter().filter_map(|side| {
                let r = self.ratios[side.index()];
                (r > 0.0).then(|| format!("~{}={:.3}", side.name(), r))
            }))
            .collect::<Vec<_>>()
            .join(";")
    }

    pub fn restore(&mut self, value: &str) {
        self.changes += 1;
        for item in value.split(';') {
            let Some((key, rest)) = item.split_once('=') else {
                continue;
            };
            // the share of a side dock's first half: `~left=0.4`
            if let Some(side) = key.strip_prefix('~').and_then(Place::from_name) {
                if let (Ok(r), true) = (rest.parse::<f32>(), side != Place::Float) {
                    self.ratios[side.index()] = r.clamp(0.1, 0.9);
                }
                continue;
            }
            let (place, rect) = rest.split_once('@').unwrap_or((rest, ""));
            let (place, second) = match place.strip_suffix("/2") {
                Some(p) => (p, true),
                None => (place, false),
            };
            if let Some(p) = Place::from_name(place) {
                self.places.insert(key.to_string(), p);
                if second && p != Place::Float {
                    self.second.insert(key.to_string());
                }
            }
            let n: Vec<f32> = rect.split(',').filter_map(|v| v.parse().ok()).collect();
            if let [x, y, w, h] = n[..] {
                self.floats.insert(
                    key.to_string(),
                    Rect::from_min_size(pos2(x, y), vec2(w.max(120.0), h.max(80.0))),
                );
            }
        }
    }

    /// The caption of pane `key`: its title, a ▾ menu to dock or unpin it,
    /// a close button, and dragging it moves the pane.
    pub fn caption(
        &mut self,
        ui: &mut Ui,
        key: &str,
        title: &str,
        place: Place,
        t: &crate::theme::Theme,
    ) -> Caption {
        self.caption_in(ui, key, title, place, None, t)
    }

    /// The caption of a pane that can sit in a half of its dock: `second`
    /// tells which half it is in, and its menu moves it to the other.
    pub fn caption_in(
        &mut self,
        ui: &mut Ui,
        key: &str,
        title: &str,
        place: Place,
        second: Option<bool>,
        t: &crate::theme::Theme,
    ) -> Caption {
        if second.is_some() {
            self.halves.insert(key.to_string());
        }
        let (bar, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), CAPTION_H), Sense::hover());
        let ctx = ui.ctx().clone();
        let pane = crate::panel_keys::Pane {
            key: key.to_string(),
            title: title.to_string(),
            place,
            second,
            rect: ui.max_rect(),
            layer: ui.layer_id(),
            root: ui.unique_id(),
        };
        self.focus.begin(&ctx, pane);
        let grab = ui.interact(
            bar,
            ui.scope_id().with(("dock_caption", key)),
            Sense::drag(),
        );
        ui.painter().rect_filled(bar, 0.0, t.soft_bg);
        ui.painter().with_clip_rect(bar).text(
            bar.left_center() + vec2(6.0, 0.0),
            Align2::LEFT_CENTER,
            crate::native_lang::ui(title),
            FontId::proportional(12.0),
            t.text,
        );
        // the pane that has the keyboard, as the active tab
        if self.focus.is(key) {
            let line = Rect::from_min_size(bar.min, vec2(bar.width(), crate::panel_keys::LINE));
            ui.painter()
                .rect_filled(line, 0.0, crate::panel_keys::ORANGE);
        }
        let button = |ui: &mut Ui, x: f32, salt: &str, tip: &str| {
            let r = Rect::from_center_size(pos2(x, bar.center().y), vec2(16.0, 16.0));
            let resp = ui.interact(r, ui.scope_id().with((salt, key)), Sense::click());
            crate::a11y::button(&resp, tip);
            if resp.hovered() {
                ui.painter().rect_filled(r, 2.0, t.hot_bg);
            }
            (r, resp.on_hover_text(tip))
        };
        // close
        let (x, close) = button(ui, bar.right() - 12.0, "dock_close", "Close");
        let c = x.center();
        let st = Stroke::new(1.3, t.text);
        ui.painter()
            .line_segment([c + vec2(-4.0, -4.0), c + vec2(4.0, 4.0)], st);
        ui.painter()
            .line_segment([c + vec2(-4.0, 4.0), c + vec2(4.0, -4.0)], st);
        // dock / unpin
        let (m, menu) = button(ui, bar.right() - 30.0, "dock_menu", "Dock or unpin");
        let c = m.center();
        ui.painter().add(egui::Shape::convex_polygon(
            vec![
                c + vec2(-4.0, -2.0),
                c + vec2(4.0, -2.0),
                c + vec2(0.0, 3.0),
            ],
            t.text,
            Stroke::NONE,
        ));
        egui::Popup::menu(&menu).show(|ui| {
            crate::scroll_menu::fit_below(ui, |ui| {
                for (label, p) in [
                    ("Dock Left", Place::Left),
                    ("Dock Right", Place::Right),
                    ("Dock Top", Place::Top),
                    ("Dock Bottom", Place::Bottom),
                    ("Unpin (Float)", Place::Float),
                ] {
                    let text = if p == place {
                        format!("✔ {label}")
                    } else {
                        label.to_string()
                    };
                    if ui.button(text).clicked() {
                        if p == Place::Float && !self.floats.contains_key(key) {
                            let screen = ctx.content_rect();
                            let size = vec2(360.0, 300.0);
                            self.floats.insert(
                                key.to_string(),
                                Rect::from_center_size(screen.center(), size),
                            );
                        }
                        self.set_place(key, p);
                        ui.close();
                    }
                }
                // the other half of the dock: beside the panels there
                if let (Some(second), true) = (second, place != Place::Float) {
                    ui.separator();
                    let label = if second {
                        "✔ Side by Side"
                    } else {
                        "Side by Side"
                    };
                    if ui
                        .button(label)
                        .on_hover_text("Show this panel beside the others in its dock")
                        .clicked()
                    {
                        self.set_half(key, place, !second);
                        ui.close();
                    }
                }
            })
        });
        // dragging the caption moves the pane
        if grab.drag_started() {
            if let Some(p) = grab.interact_pointer_pos() {
                let pane = ui.max_rect();
                self.drag = Some(Drag {
                    key: key.to_string(),
                    grab: p - pane.min,
                    from: p,
                    moving: false,
                    size: vec2(pane.width(), pane.height())
                        .max(vec2(220.0, 160.0))
                        .min(vec2(640.0, 480.0)),
                });
            }
        }
        if grab.hovered() || grab.dragged() {
            ctx.set_cursor_icon(egui::CursorIcon::Grab);
        }
        Caption {
            close: close.clicked() || self.focus.close.as_deref() == Some(key),
            bar: Rect::from_min_max(bar.min, pos2(bar.right() - 40.0, bar.bottom())),
        }
    }

    /// Where floating pane `key` is (placed in the middle at first).
    pub fn float_rect(&mut self, ctx: &egui::Context, key: &str, size: f32) -> Rect {
        let screen = ctx.content_rect();
        *self.floats.entry(key.to_string()).or_insert_with(|| {
            Rect::from_center_size(screen.center(), vec2(size.max(300.0), size.max(240.0)))
        })
    }

    /// Where floating pane `key` is, if it was placed.
    pub fn float_of(&self, key: &str) -> Option<Rect> {
        self.floats.get(key).copied()
    }

    /// Moves the border of `pane` by `by`, or the one between the halves of
    /// its dock. `shared`: its dock is one of the sides, which the panels
    /// share.
    pub fn resize(
        &mut self,
        ctx: &egui::Context,
        pane: &crate::panel_keys::Pane,
        shared: bool,
        by: egui::Vec2,
    ) {
        let (size, along) = match pane.place {
            Place::Float => {
                let least = vec2(160.0, 100.0);
                let most = ctx.content_rect().size().max(least);
                let size = (pane.rect.size() + by).clamp(least, most);
                self.set_float(&pane.key, Rect::from_min_size(pane.rect.min, size));
                // egui keeps the size of a window by its id
                *self.refloated.entry(pane.key.clone()).or_default() += 1;
                return;
            }
            Place::Left => (pane.rect.width() + by.x, by.y),
            Place::Right => (pane.rect.width() - by.x, by.y),
            Place::Top => (pane.rect.height() + by.y, by.x),
            Place::Bottom => (pane.rect.height() - by.y, by.x),
        };
        let place = pane.place;
        if along != 0.0 {
            let body = self.drawn[place.index()].filter(|_| shared);
            // both halves are there
            if let Some(b) = body.filter(|b| b.area() > 1.5 * pane.rect.area()) {
                let tall = matches!(place, Place::Left | Place::Right);
                let length = if tall { b.height() } else { b.width() };
                self.set_ratio(place, self.ratio(place) + along / length.max(1.0));
            }
            return;
        }
        let window = ctx.content_rect().size();
        let most = match place {
            Place::Left | Place::Right => window.x,
            _ => window.y,
        } * 0.8;
        let range = size_range(place);
        let size = size.min(most).clamp(*range.start(), *range.end());
        let key = if shared { place.name() } else { &pane.key };
        self.sizes.insert(size_key(key, place), size);
        self.resized += 1;
        self.changes += 1;
    }

    /// Everything as it was when [`Docking::value`] and
    /// [`Docking::sizes_value`] were asked.
    pub fn go_back(&mut self, places: &str, sizes: &str) {
        let floats: Vec<String> = self.floats.keys().cloned().collect();
        self.reset();
        self.restore(places);
        if self.sizes_value() != sizes {
            self.restore_sizes(sizes);
        }
        for key in floats {
            *self.refloated.entry(key).or_default() += 1;
        }
        self.moved = true;
    }

    /// True once pane `key` has had a floating place.
    pub fn has_float(&self, key: &str) -> bool {
        self.floats.contains_key(key)
    }

    pub fn set_float(&mut self, key: &str, rect: Rect) {
        if self.floats.get(key) == Some(&rect) {
            return;
        }
        self.floats.insert(key.to_string(), rect);
        self.changes += 1;
    }

    /// Shows pane `key` at its place, the docking manager lent to `body`.
    pub fn show<R>(
        &mut self,
        ui: &mut Ui,
        key: &str,
        place: Place,
        size: f32,
        fill: Color32,
        body: impl FnOnce(&mut Ui, &mut Docking) -> R,
    ) -> Option<R> {
        let float = if place == Place::Float {
            self.float_rect(ui.ctx(), key, size)
        } else {
            Rect::NOTHING
        };
        let first = size;
        let size = match self.sizes.get(&size_key(key, place)) {
            Some(s) if place != Place::Float => *s,
            _ => first,
        };
        let resized = match place {
            Place::Float => self.refloated.get(key).copied().unwrap_or(0),
            _ => self.resized,
        };
        let id = match resized {
            0 => format!("dock_{key}"),
            n => format!("dock_{key}_{n}"),
        };
        let (out, rect) = container(ui, key, id, place, size, fill, float, |ui| {
            let out = crate::crash::area(ui, key, |ui| body(ui, self));
            self.focus.keep_tab(ui.ctx());
            out
        });
        match place {
            Place::Float => {
                if let Some(r) = rect {
                    self.set_float(key, r);
                }
            }
            Place::Left | Place::Right => {
                if let Some(r) = rect {
                    self.sized(ui.ctx(), key, place, first, r.width());
                }
            }
            Place::Top | Place::Bottom => {
                if let Some(r) = rect {
                    self.sized(ui.ctx(), key, place, first, r.height());
                }
            }
        }
        out.flatten()
    }

    /// The pane being dragged by its caption, and where it is.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn dragged(&self) -> Option<(&str, Rect)> {
        let drag = self.drag.as_ref().filter(|d| d.moving)?;
        Some((&drag.key, *self.floats.get(&drag.key)?))
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn shade(&self) -> Option<Rect> {
        self.shade
    }

    fn target(&self, key: &str, screen: Rect, p: egui::Pos2) -> Option<Target> {
        drop_target(screen, p).map(Target::Edge).or_else(|| {
            self.halves
                .contains(key)
                .then(|| half_target(&self.drawn, p))
                .flatten()
        })
    }

    /// The window of pane `key`, one outside of NotepadEX's own, is moved
    /// with the pointer at `p`: lights up where it would dock.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn window_over(&mut self, key: &str, screen: Rect, p: egui::Pos2) {
        // it may never have been docked
        self.halves.insert(key.to_string());
        self.over = Some(p)
            .filter(|p| screen.contains(*p))
            .and_then(|p| self.target(key, screen, p));
    }

    /// The user let go of that window: docks it if it was over a place.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn window_dropped(&mut self, key: &str) {
        match self.over.take() {
            Some(Target::Edge(side)) => self.set_place(key, side),
            Some(Target::Half(side, second)) => self.set_half(key, side, second),
            None => {}
        }
    }

    fn shade_of(&self, target: Target, screen: Rect) -> Rect {
        match target {
            Target::Edge(side) => edge_rect(screen, side),
            Target::Half(side, second) => {
                let body = self.drawn[side.index()].unwrap_or(Rect::NOTHING);
                half_rect(body, side, second)
            }
        }
    }

    fn light_up(&mut self, ctx: &egui::Context, r: Rect, t: &crate::theme::Theme) {
        self.shade = Some(r);
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("dock_target"),
        ));
        painter.rect_filled(r, 0.0, t.accent.gamma_multiply(0.25));
        painter.rect_stroke(r, 0.0, Stroke::new(2.0, t.accent), egui::StrokeKind::Inside);
    }

    /// After the panes are drawn: moves the pane being dragged and docks
    /// it where it is dropped.
    pub fn frame_end(&mut self, ctx: &egui::Context, t: &crate::theme::Theme) {
        self.drawn = std::mem::take(&mut self.bodies);
        self.shade = None;
        if let Some(target) = self.over {
            let r = self.shade_of(target, ctx.content_rect());
            self.light_up(ctx, r, t);
        }
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        let (pointer, down) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        let Some(p) = pointer else {
            return;
        };
        if !drag.moving && (p - drag.from).length() > 8.0 {
            drag.moving = true;
        }
        let key = drag.key.clone();
        let (grab, size, moving) = (drag.grab, drag.size, drag.moving);
        if !moving {
            if !down {
                self.drag = None;
            }
            return;
        }
        // the pane follows the pointer, as a window
        let grab = vec2(grab.x.min(size.x - 40.0).max(10.0), grab.y.min(20.0));
        let min = p - grab;
        let size = self.floats.get(&key).map_or(size, |r| r.size());
        self.floats
            .insert(key.clone(), Rect::from_min_size(min, size));
        if self.places.get(&key) != Some(&Place::Float) {
            self.places.insert(key.clone(), Place::Float);
        }
        let screen = ctx.content_rect();
        let target = self.target(&key, screen, p);
        if down {
            // where it would dock
            if let Some(target) = target {
                let r = self.shade_of(target, screen);
                self.light_up(ctx, r, t);
            }
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            ctx.request_repaint();
        } else {
            if let Some(target) = target {
                match target {
                    Target::Edge(side) => self.set_place(&key, side),
                    Target::Half(side, second) => self.set_half(&key, side, second),
                }
                // unpinned again later, it starts in the middle
                self.floats.remove(&key);
            }
            self.moved = true;
            self.changes += 1;
            self.drag = None;
        }
    }
}

/// The pane `key` at `place`: a docked panel on a side, or a window of its
/// own at `float`. `size` is its first width (sides) or height (top,
/// bottom) and `id` what egui knows it by. Returns what `body` did and
/// where it was drawn.
#[allow(clippy::too_many_arguments)]
fn container<R>(
    ui: &mut Ui,
    key: &str,
    id: String,
    place: Place,
    size: f32,
    fill: Color32,
    float: Rect,
    body: impl FnOnce(&mut Ui) -> R,
) -> (Option<R>, Option<Rect>) {
    let frame = egui::Frame::new().fill(fill);
    let panel = match place {
        Place::Left => Some(egui::Panel::left(id.clone())),
        Place::Right => Some(egui::Panel::right(id.clone())),
        Place::Top => Some(egui::Panel::top(id.clone())),
        Place::Bottom => Some(egui::Panel::bottom(id.clone())),
        Place::Float => None,
    };
    if let Some(panel) = panel {
        let out = panel
            .resizable(true)
            .default_size(size)
            .size_range(size_range(place))
            .frame(frame)
            .show(ui, body);
        return (Some(out.inner), Some(out.response.rect));
    }
    let ctx = ui.ctx().clone();
    // its name for a screen reader: "debugger" is the pane's key
    let mut name = key.to_string();
    if let Some(first) = name.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let Some(out) = egui::Window::new(name)
        .id(egui::Id::unique(("dock_float", id)))
        .title_bar(false)
        .resizable(true)
        .default_size(float.size())
        .min_size(vec2(140.0, 80.0))
        .current_pos(float.min)
        .movable(false)
        .frame(
            egui::Frame::window(&ctx.global_style())
                .fill(fill)
                .inner_margin(0.0),
        )
        .show(&ctx, body)
    else {
        return (None, None);
    };
    // the size the user gave it
    let r = out.response.rect;
    (out.inner, Some(Rect::from_min_size(float.min, r.size())))
}

/// The side a pane dropped at `p` docks on, if near an edge.
pub fn drop_target(screen: Rect, p: egui::Pos2) -> Option<Place> {
    // below the title, menu and tool bars
    let top = screen.top() + 86.0;
    if p.x < screen.left() + EDGE {
        Some(Place::Left)
    } else if p.x > screen.right() - EDGE {
        Some(Place::Right)
    } else if p.y > screen.bottom() - EDGE {
        Some(Place::Bottom)
    } else if p.y < top + EDGE + 14.0 && p.y > top - 30.0 {
        Some(Place::Top)
    } else {
        None
    }
}

/// The half of a side dock a pane dropped at `p` joins: the first or the
/// second, by which one `p` is in (along the dock's length).
fn half_target(bodies: &[Option<Rect>; 4], p: egui::Pos2) -> Option<Target> {
    Place::SIDES.into_iter().find_map(|side| {
        let body = bodies[side.index()]?;
        if !body.contains(p) {
            return None;
        }
        let second = if matches!(side, Place::Left | Place::Right) {
            p.y > body.center().y
        } else {
            p.x > body.center().x
        };
        Some(Target::Half(side, second))
    })
}

/// The half `second` of side dock `body`, along its length.
pub fn half_rect(body: Rect, side: Place, second: bool) -> Rect {
    let (a, b) = split_rect(body, side, 0.5);
    if second {
        b
    } else {
        a
    }
}

/// Side dock `body` cut in two along its length, the first half taking
/// `ratio` of it.
pub fn split_rect(body: Rect, side: Place, ratio: f32) -> (Rect, Rect) {
    if matches!(side, Place::Left | Place::Right) {
        let y = body.top() + body.height() * ratio;
        (
            Rect::from_min_max(body.min, pos2(body.right(), y)),
            Rect::from_min_max(pos2(body.left(), y), body.max),
        )
    } else {
        let x = body.left() + body.width() * ratio;
        (
            Rect::from_min_max(body.min, pos2(x, body.bottom())),
            Rect::from_min_max(pos2(x, body.top()), body.max),
        )
    }
}

/// Where a pane dropped on `side` would go, shown while dragging.
fn edge_rect(screen: Rect, side: Place) -> Rect {
    let top = screen.top() + 86.0;
    let body = Rect::from_min_max(pos2(screen.left(), top), screen.max);
    match side {
        Place::Left => Rect::from_min_size(body.min, vec2(240.0, body.height())),
        Place::Right => Rect::from_min_max(pos2(body.right() - 240.0, body.top()), body.max),
        Place::Top => Rect::from_min_size(body.min, vec2(body.width(), 180.0)),
        _ => Rect::from_min_max(pos2(body.left(), body.bottom() - 180.0), body.max),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_places() {
        let mut d = Docking::default();
        d.set_place("terminal", Place::Right);
        d.floats.insert(
            "git".into(),
            Rect::from_min_size(pos2(10.0, 20.0), vec2(300.0, 200.0)),
        );
        d.set_place("git", Place::Float);
        let v = d.value();
        let mut e = Docking::default();
        e.restore(&v);
        assert_eq!(e.place("terminal", Place::Bottom), Place::Right);
        assert_eq!(e.place("git", Place::Left), Place::Float);
        assert_eq!(e.floats["git"].min, pos2(10.0, 20.0));
        assert_eq!(e.place("other", Place::Top), Place::Top);
    }

    #[test]
    fn keeps_halves() {
        let mut d = Docking::default();
        d.set_half("git", Place::Left, true);
        d.set_place("documentlist", Place::Left);
        d.set_ratio(Place::Left, 0.3);
        let v = d.value();
        assert!(v.contains("git=left/2"), "{v}");
        let mut e = Docking::default();
        e.restore(&v);
        assert!(e.is_second("git"));
        assert!(!e.is_second("documentlist"));
        assert_eq!(e.place("git", Place::Right), Place::Left);
        assert!((e.ratio(Place::Left) - 0.3).abs() < 1e-3);
        assert_eq!(e.ratio(Place::Right), 0.5);
        // docked again on an edge, it is in the first half
        e.set_place("git", Place::Right);
        assert!(!e.is_second("git"));
    }

    #[test]
    fn keeps_sizes() {
        let mut d = Docking::default();
        let before = d.changes();
        d.restore_sizes("left@left=312;terminal@bottom=NaN;agent_panel@right=5000;bad");
        assert_ne!(d.changes(), before);
        assert_eq!(d.sizes_value(), "agent_panel@right=900;left@left=312");
        // config.xml, which goes to other computers, has none
        assert_eq!(d.value(), "");
        d.restore_sizes("");
        assert_eq!(d.sizes_value(), "");
    }

    #[test]
    fn halves() {
        let mut bodies = [None; 4];
        bodies[0] = Some(Rect::from_min_size(pos2(0.0, 100.0), vec2(250.0, 600.0)));
        bodies[3] = Some(Rect::from_min_size(pos2(250.0, 500.0), vec2(750.0, 200.0)));
        assert_eq!(
            half_target(&bodies, pos2(150.0, 200.0)),
            Some(Target::Half(Place::Left, false))
        );
        assert_eq!(
            half_target(&bodies, pos2(150.0, 600.0)),
            Some(Target::Half(Place::Left, true))
        );
        assert_eq!(
            half_target(&bodies, pos2(900.0, 600.0)),
            Some(Target::Half(Place::Bottom, true))
        );
        assert_eq!(half_target(&bodies, pos2(500.0, 300.0)), None);
        let (a, b) = split_rect(bodies[3].unwrap(), Place::Bottom, 0.25);
        assert_eq!(a.width(), 187.5);
        assert_eq!(b.left(), a.right());
    }

    #[test]
    fn a_window_from_outside_docks() {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 800.0));
        let mut d = Docking::default();
        d.drawn[0] = Some(Rect::from_min_size(pos2(0.0, 100.0), vec2(250.0, 600.0)));
        d.window_over("npp", screen, pos2(500.0, 400.0));
        d.window_dropped("npp");
        assert_eq!(d.place("npp", Place::Float), Place::Float);
        d.window_over("npp", screen, pos2(150.0, 600.0));
        d.window_dropped("npp");
        assert_eq!(d.place("npp", Place::Float), Place::Left);
        assert!(d.is_second("npp"));
        // outside of NotepadEX it floats
        d.set_place("npp", Place::Float);
        d.window_over("npp", screen, pos2(-20.0, 400.0));
        d.window_dropped("npp");
        assert_eq!(d.place("npp", Place::Left), Place::Float);
    }

    #[test]
    fn edges() {
        let s = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 800.0));
        assert_eq!(drop_target(s, pos2(10.0, 400.0)), Some(Place::Left));
        assert_eq!(drop_target(s, pos2(990.0, 400.0)), Some(Place::Right));
        assert_eq!(drop_target(s, pos2(500.0, 790.0)), Some(Place::Bottom));
        assert_eq!(drop_target(s, pos2(500.0, 140.0)), Some(Place::Top));
        assert_eq!(drop_target(s, pos2(500.0, 200.0)), None);
        assert_eq!(drop_target(s, pos2(500.0, 400.0)), None);
    }
}
