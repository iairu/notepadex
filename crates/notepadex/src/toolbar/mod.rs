//! The toolbar. It starts as Notepad++'s; Settings > Customize Toolbar
//! (and the menu of its right mouse button) puts any command of the menus
//! on it, takes any button off, and shows or hides the buttons of each
//! plugin.
//!
//! The commands that can be added are those of the command palette: a test
//! ([`crate::uitest`]) sees to it that every entry of every menu is there,
//! so a new menu entry can be put on the toolbar without being listed here.

mod customize;
mod layout;

pub use customize::show as show_window;
pub use layout::{read_set, set_value, Item, Layout};

use crate::app::App;
use crate::palette::Action;
use crate::scroll_menu::UiExt as _;
use egui::{vec2, FontId, Rect, RichText, Sense, Stroke, TextureHandle, Ui};
use std::collections::HashMap;
use std::ops::Range;

/// Settings > Customize Toolbar...
pub const CMD_CUSTOMIZE: i32 = 970_000;
pub const TITLE: &str = "Customize Toolbar";

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [(format!("Settings: {TITLE}..."), CMD_CUSTOMIZE)].into_iter()
}

/// How often the commands that come and go (macros, plugins...) are looked
/// up again, in seconds.
const REFRESH: f64 = 1.0;

/// Enabled and disabled, for light mode and for dark mode.
pub type Icons = [TextureHandle; 4];

/// A command that can be on the toolbar.
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    /// How it is kept: its number, or `@` and its name when the number is
    /// only its place in a list (macros, Run commands, plugins...).
    pub key: String,
    pub id: i32,
    /// Its menu path as in the command palette, "Edit: Line Operations: Join".
    pub label: String,
    /// The plugin it belongs to.
    pub plugin: Option<String>,
}

impl Offer {
    /// The menu it is in, and its place there: ("Edit", "Line Operations >
    /// Join Lines").
    fn place(&self) -> (&str, String) {
        match self.label.split_once(": ") {
            Some((menu, rest)) => (menu, rest.replace(": ", " > ")),
            None => ("Other commands", self.label.clone()),
        }
    }

    /// Its name without the menus.
    fn name(&self) -> &str {
        self.label
            .rsplit_once(": ")
            .map_or(self.label.as_str(), |(_, n)| n)
    }
}

/// A button as it is drawn.
#[derive(Debug, Clone)]
struct Place {
    item: Item,
    /// `None`: a separator, or a command that is not there now (a plugin
    /// that is not loaded, a macro that was deleted).
    id: Option<i32>,
    name: String,
    plugin: Option<String>,
    /// Put there by its plugin, not by the user.
    own: bool,
    /// Its plugin's buttons are switched off.
    hidden: bool,
}

/// What a click in the toolbar's own menu does.
enum Act {
    Remove(usize),
    Move(usize, usize),
    Separator(usize),
    PluginOff(String),
}

#[derive(Default)]
pub struct Bar {
    pub layout: Layout,
    /// The icons of Notepad++'s buttons, by command.
    pub icons: HashMap<i32, Icons>,
    offers: Vec<Offer>,
    by_key: HashMap<String, usize>,
    looked_up: Option<f64>,
    places: Vec<Place>,
    /// What the places were made for: the layout, how many buttons the
    /// plugins added, and the language of the names.
    made_for: Option<(Layout, usize, String)>,
    /// The button the toolbar's menu is about.
    target: Option<usize>,
    pub window: customize::Window,
}

/// The plugin a command of the palette belongs to.
fn plugin_of(id: i32, label: &str) -> Option<String> {
    let bundled = crate::bundled_plugins::MENUS;
    if let Some((name, _)) = bundled
        .iter()
        .find(|(_, e)| id != 0 && e.iter().any(|(i, _)| *i == id))
    {
        return Some(name.to_string());
    }
    let (first, rest) = label.split_once(": ")?;
    if first == "Plugins" {
        return rest.split_once(": ").map(|(plugin, _)| plugin.to_string());
    }
    let named = ["Lua Scripts", "Language Server"];
    (named.contains(&first) || bundled.iter().any(|(n, _)| *n == first)).then(|| first.to_string())
}

/// Every command that can be on the toolbar now, in the order of the menus.
fn offers(app: &App) -> Vec<Offer> {
    let mut out: Vec<Offer> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut add = |id: i32, label: &str, key: String| {
        if id != 0 && seen.insert(id) {
            out.push(Offer {
                key,
                id,
                // the menu bar's "▼" lists the documents, as Window does
                label: match label.strip_prefix("▼: ") {
                    Some(name) => format!("Window: {name}"),
                    None => label.to_string(),
                }
                .trim_end_matches(['.', '…'])
                .to_string(),
                plugin: plugin_of(id, label),
            });
        }
    };
    for e in &app.palette.entries {
        let Action::Command(id) = e.action else {
            continue;
        };
        // these work on what was clicked, or are in the menus too; the
        // profiles are numbered by their place in the list
        let elsewhere = [
            "Editor Context Menu: ",
            "Tab Context Menu: ",
            "Tray Icon Menu: ",
        ];
        if elsewhere.iter().any(|m| e.label.starts_with(m)) || crate::profiles::is_switch(id) {
            continue;
        }
        add(id, &e.label, id.to_string());
    }
    let live = crate::palette_live::entries(app);
    let live = live
        .into_iter()
        .filter_map(|e| match e.action {
            Action::Command(id) => Some((e.label, id)),
            _ => None,
        })
        // files, not commands
        .filter(|(_, id)| {
            !crate::file_prefs::is_recent(*id)
                && !crate::closed_unsaved::is_entry(*id)
                && !crate::saved_workspaces::is_entry(*id)
                && !crate::compare::is_document(*id)
        });
    for (label, id) in live.chain(crate::profiles::switch_entries(app)) {
        // a plugin can rename its menu entries while it runs
        let fixed = crate::npp::command_name(app, id);
        let key = format!("@{}", fixed.as_deref().unwrap_or(&label));
        add(id, &label, key);
    }
    out
}

impl Bar {
    fn offer(&self, key: &str) -> Option<&Offer> {
        self.by_key.get(key).map(|&i| &self.offers[i])
    }

    /// Looks up the commands and lays the buttons out again, if need be.
    fn sync(&mut self, app: &App, now: f64) {
        let own = app.npp.toolbar.len();
        let language = crate::native_lang::current_file();
        let live = own > 0
            || self.window.open
            || self
                .layout
                .items
                .iter()
                .flatten()
                .any(|i| i.key().is_some_and(|k| k.starts_with('@')));
        // Notepad++'s own toolbar needs no names looked up
        let needed = live || self.layout.items.is_some();
        let stale = match self.looked_up {
            None => needed,
            Some(t) => live && (now - t >= REFRESH || now < t),
        };
        let mut again = self
            .made_for
            .as_ref()
            .is_none_or(|(l, n, lang)| *l != self.layout || *n != own || *lang != language);
        if stale || (again && live) {
            self.offers = offers(app);
            self.by_key = (0..self.offers.len())
                .map(|i| (self.offers[i].key.clone(), i))
                .collect();
            self.looked_up = Some(now);
            again = true;
        }
        if again {
            self.places = self.lay_out(app);
            self.made_for = Some((self.layout.clone(), own, language));
        }
    }

    fn lay_out(&self, app: &App) -> Vec<Place> {
        let off = |p: &Option<String>| {
            p.as_ref()
                .is_some_and(|p| self.layout.plugins_off.contains(p))
        };
        let mut out: Vec<Place> = self
            .layout
            .items()
            .into_iter()
            .map(|item| {
                let offer = item.key().and_then(|k| self.offer(k));
                // before the names are looked up: Notepad++'s own buttons
                let known = self.offers.is_empty();
                let id = offer.map(|o| o.id).or_else(|| {
                    let id = item.key().filter(|_| known)?;
                    id.parse().ok()
                });
                let plugin = offer.and_then(|o| o.plugin.clone()).or_else(|| {
                    // not there now, but its name says whose it is
                    plugin_of(0, item.key()?.strip_prefix('@')?)
                });
                Place {
                    id,
                    name: match (offer, item.key()) {
                        (Some(o), _) => title(app, o.id, o.name()),
                        (None, Some(k)) => id.map_or_else(
                            || k.trim_start_matches('@').replace(": ", " > "),
                            |id| title(app, id, ""),
                        ),
                        (None, None) => String::new(),
                    },
                    hidden: off(&plugin),
                    plugin,
                    own: false,
                    item,
                }
            })
            .collect();
        // the buttons plugins add, at the end as in Notepad++
        for b in &app.npp.toolbar {
            let offer = self.offers.iter().find(|o| o.id == b.command);
            let key = offer.map_or_else(|| format!("@{}", b.tip), |o| o.key.clone());
            if self.layout.has(&key) || self.layout.removed.contains(&key) {
                continue;
            }
            let plugin = offer.and_then(|o| o.plugin.clone());
            out.push(Place {
                item: Item::button(key),
                id: Some(b.command),
                name: b.tip.clone(),
                hidden: off(&plugin),
                plugin,
                own: true,
            });
        }
        out
    }

    /// The button at `i` is the user's from now on, not its plugin's.
    fn items_with_own(&self, i: usize) -> Vec<Item> {
        let mut items = self.layout.items();
        if let Some(p) = self.places.get(i).filter(|p| p.own) {
            items.push(p.item.clone());
        }
        items
    }

    fn remove(&mut self, i: usize) {
        let Some(p) = self.places.get(i) else { return };
        if p.own {
            self.layout.removed.extend(p.item.key().map(str::to_string));
            return;
        }
        // a plugin's button the user had moved does not come back by itself
        let key = p.item.key().map(str::to_string);
        self.layout
            .removed
            .extend(key.filter(|k| k.starts_with("@Plugins: ")));
        let mut items = self.layout.items();
        items.remove(i);
        self.layout.set_items(items);
    }

    /// Moves the button at `from` to where the one at `to` is. Returns
    /// where it is now.
    fn move_to(&mut self, from: usize, to: usize) -> usize {
        let own = self.places.get(from).is_some_and(|p| p.own);
        let mut items = self.items_with_own(from);
        let from = if own { items.len() - 1 } else { from };
        if from >= items.len() {
            return from;
        }
        let to = to.min(items.len() - 1);
        let item = items.remove(from);
        items.insert(to, item);
        self.layout.set_items(items);
        to
    }

    fn insert(&mut self, at: usize, item: Item) {
        let mut items = self.layout.items();
        items.insert(at.min(items.len()), item);
        self.layout.set_items(items);
    }

    /// Whether the command has a button, shown or hidden with its plugin's.
    fn is_on(&self, key: &str) -> bool {
        self.places.iter().any(|p| p.item.key() == Some(key))
    }

    /// Puts a command on the toolbar, or takes it off.
    fn set_on(&mut self, app: &App, key: &str, on: bool) {
        if !on {
            while let Some(i) = self.places.iter().position(|p| p.item.key() == Some(key)) {
                self.remove(i);
                self.places = self.lay_out(app);
            }
            return;
        }
        // of a plugin that is hidden: it would not be seen
        if let Some(p) = self.offer(key).and_then(|o| o.plugin.clone()) {
            self.layout.plugins_off.remove(&p);
        }
        let own = self.layout.removed.remove(key)
            && self
                .offer(key)
                .is_some_and(|o| app.npp.toolbar.iter().any(|b| b.command == o.id));
        if !own && !self.layout.has(key) {
            self.insert(usize::MAX, Item::button(key));
        }
    }

    fn act(&mut self, act: Act) {
        match act {
            Act::Remove(i) => self.remove(i),
            Act::Move(from, to) => {
                self.move_to(from, to);
            }
            Act::Separator(i) => self.insert(i + 1, Item::Separator),
            Act::PluginOff(p) => {
                self.layout.plugins_off.insert(p);
            }
        }
    }
}

/// A command's name in the language of the program.
fn title(app: &App, id: i32, name: &str) -> String {
    let known = app.known_title(id);
    let name = known.as_deref().unwrap_or(name);
    let name = nex_rc::strip_mnemonic(&crate::native_lang::command(id, name));
    name.trim_end_matches(['.', '…']).to_string()
}

/// The letters that stand for a command without an icon: "Join Lines" is
/// "JL", "Trim" is "Tr".
fn initials(name: &str) -> String {
    let mut words = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty());
    let first = words.next().unwrap_or("?");
    let upper = |c: char| c.to_uppercase().next().unwrap_or(c);
    let mut chars = first.chars();
    let a = chars.next().map_or('?', upper);
    let b = match words.next() {
        Some(w) => w.chars().next().map(upper),
        None => chars.next(),
    };
    std::iter::once(a).chain(b).collect()
}

/// What a button looks like.
enum Face {
    Icon(egui::TextureId),
    IconText(egui::TextureId, String),
    Text(String),
    Initials(String),
}

fn face(app: &App, bar: &Bar, p: &Place, enabled: bool) -> Face {
    let dark = app.theme.is_dark();
    let icon = p.id.and_then(|id| {
        let own = || app.npp.toolbar.iter().find(|b| b.command == id);
        match bar.icons.get(&id) {
            Some(i) => Some(i[usize::from(dark) * 2 + usize::from(!enabled)].id()),
            None => own().map(|b| b.icons[usize::from(dark)].id()),
        }
    });
    let text = match &p.item {
        Item::Button { text, .. } => text.trim(),
        Item::Separator => "",
    };
    match (icon, text.is_empty()) {
        (Some(i), true) => Face::Icon(i),
        (Some(i), false) => Face::IconText(i, text.into()),
        (None, false) => Face::Text(text.into()),
        (None, true) => Face::Initials(initials(&p.name)),
    }
}

/// The room before the first button.
const LEFT: f32 = 2.0;
const SEPARATOR_W: f32 = 8.0;
const PAD: f32 = 3.0;

fn text_font() -> FontId {
    FontId::proportional(12.0)
}

fn width(ui: &Ui, face: &Face, icon: f32) -> f32 {
    let text = |t: &str| {
        let c = ui.visuals().text_color();
        ui.painter()
            .layout_no_wrap(t.to_string(), text_font(), c)
            .size()
            .x
    };
    let content = match face {
        Face::Icon(_) | Face::Initials(_) => icon,
        Face::IconText(_, t) => icon + 4.0 + text(t),
        Face::Text(t) => (text(t) + 4.0).max(icon),
    };
    (content + 2.0 * PAD).ceil()
}

/// Quiet colours behind the buttons, for the light icons of dark themes.
fn dark_buttons(v: &mut egui::Visuals, theme: &crate::theme::Theme) {
    let hot = theme.tool_fill(true);
    let w = &mut v.widgets;
    // a button that is switched on: its outline tells it from the others,
    // which have none
    v.selection.bg_fill = theme.tool_fill(false);
    w.inactive.bg_stroke.color = theme.bg.lerp_to_gamma(theme.text, 0.4);
    for state in [&mut w.hovered, &mut w.active, &mut w.open] {
        state.weak_bg_fill = hot;
        state.bg_fill = hot;
    }
}

/// One button, `icon` points high and `w` wide.
fn button(
    ui: &mut Ui,
    face: &Face,
    icon: f32,
    w: f32,
    enabled: bool,
    checked: bool,
) -> egui::Response {
    let size = crate::app::icon_size(ui.ctx(), icon);
    let text = |t: &str| RichText::new(t).font(text_font());
    let min = vec2(w, icon + 2.0 * PAD);
    let look = |b: egui::Button<'static>| {
        b.frame_when_inactive(checked)
            .selected(checked)
            .min_size(min)
    };
    let resp = ui
        .add_enabled_ui(enabled, |ui| {
            ui.spacing_mut().button_padding = vec2(PAD, PAD);
            match face {
                Face::Icon(i) => crate::app::icon_button(ui, *i, size, None, look),
                Face::IconText(i, t) => crate::app::icon_button(ui, *i, size, Some(text(t)), look),
                Face::Text(t) => ui.add(look(egui::Button::new(text(t)))),
                Face::Initials(_) => ui.add(look(egui::Button::new(""))),
            }
        })
        .inner;
    if let Face::Initials(t) = face {
        let c = if enabled {
            ui.visuals().text_color()
        } else {
            ui.visuals().text_color().gamma_multiply(0.4)
        };
        draw_initials(ui, Rect::from_center_size(resp.rect.center(), size), t, c);
    }
    resp
}

/// A command's letters in a frame of the size of an icon.
fn draw_initials(ui: &Ui, rect: Rect, text: &str, colour: egui::Color32) {
    let p = ui.painter();
    let frame = Stroke::new(1.0, colour.gamma_multiply(0.55));
    p.rect_stroke(rect.shrink(0.5), 3.0, frame, egui::StrokeKind::Inside);
    let font = FontId::proportional((rect.height() * 0.56).round());
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        text,
        font,
        colour,
    );
}

fn separator(app: &App, ui: &mut Ui, icon: f32) {
    let size = vec2(SEPARATOR_W, icon + 2.0 * PAD);
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().vline(
        r.center().x,
        r.y_range().shrink(2.0),
        Stroke::new(1.0, app.theme.line),
    );
}

/// The toolbar, to draw it beside the rest of the App. The layout stays: if
/// drawing fails, the settings are still the user's.
fn take(app: &mut App) -> Bar {
    let bar = std::mem::take(&mut app.bar);
    app.bar.layout = bar.layout.clone();
    bar
}

/// Draws the toolbar; returns the command that was clicked.
pub fn show(app: &mut App, ui: &mut Ui, look: &crate::window_prefs::Toolbar) -> Option<i32> {
    let mut bar = take(app);
    bar.sync(app, ui.input(|i| i.time));
    let mut acts = Vec::new();
    let clicked = draw(app, &mut bar, ui, look, &mut acts);
    for a in acts {
        bar.act(a);
        ui.ctx().request_repaint();
    }
    let clicked = clicked.and_then(|i| {
        let p = &bar.places[i];
        match p.item.key() {
            // the list it is numbered by may have changed since
            Some(k) if k.starts_with('@') && !p.own => {
                offers(app).iter().find(|o| o.key == k).map(|o| o.id)
            }
            _ => p.id,
        }
    });
    app.bar = bar;
    clicked
}

/// The lines of a toolbar that wraps, for buttons and separators
/// (`true`) of these widths. No line begins or ends with a separator.
fn lines(widths: &[(bool, f32)], room: f32) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut line: Option<Range<usize>> = None;
    let mut x = 0.0;
    for (i, (separator, w)) in widths.iter().enumerate() {
        // (the separators between two buttons count once the second is there)
        x += w;
        if *separator {
            continue;
        }
        line = Some(match line.take() {
            Some(l) if x <= room => l.start..i + 1,
            before => {
                out.extend(before);
                x = LEFT + w;
                i..i + 1
            }
        });
    }
    out.extend(line);
    out
}

/// Returns the place that was clicked.
fn draw(
    app: &App,
    bar: &mut Bar,
    ui: &mut Ui,
    look: &crate::window_prefs::Toolbar,
    acts: &mut Vec<Act>,
) -> Option<usize> {
    let icon = look.set.size() as f32;
    let mut clicked = None;
    // what is drawn: the places, a separator before the plugins' buttons,
    // and no separators where hidden buttons leave them side by side
    let mut shown: Vec<(Option<usize>, Option<Face>, f32)> = Vec::new();
    let mut own = false;
    for (i, p) in bar.places.iter().enumerate() {
        if p.item == Item::Separator {
            shown.push((Some(i), None, SEPARATOR_W));
            continue;
        }
        let (Some(id), false) = (p.id, p.hidden) else {
            continue;
        };
        if p.own && !std::mem::replace(&mut own, true) {
            shown.push((None, None, SEPARATOR_W));
        }
        let f = face(app, bar, p, app.command_enabled(id));
        let w = width(ui, &f, icon);
        shown.push((Some(i), Some(f), w));
    }

    let room = ui.available_width();
    let mut rects = Vec::new();

    // On the desktop what does not fit is in a menu at the end, as in
    // Notepad++; in the web app the toolbar scrolls sideways. Either wraps
    // if Preferences > Toolbar says so.
    let total: f32 = LEFT + shown.iter().map(|s| s.2).sum::<f32>();
    let mut fits = shown.len();
    if !look.wrap && !crate::platform::IS_WEB && total > room {
        let room = room - 22.0;
        let mut x = LEFT;
        fits = shown
            .iter()
            .take_while(|s| {
                x += s.2;
                x <= room
            })
            .count();
    }
    let mut row = |ui: &mut Ui, line: Range<usize>| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.set_min_width(room);
        if app.theme.is_dark() {
            dark_buttons(ui.visuals_mut(), &app.theme);
        }
        ui.add_space(LEFT);
        for (i, f, w) in &shown[line] {
            let (Some(i), Some(f)) = (*i, f) else {
                separator(app, ui, icon);
                continue;
            };
            let p = &bar.places[i];
            let id = p.id.unwrap_or(0);
            let enabled = app.command_enabled(id);
            let resp = ui
                .push_id(("tool", i), |ui| {
                    button(ui, f, icon, *w, enabled, app.command_checked(id))
                })
                .inner;
            rects.push((resp.rect, i));
            crate::a11y::button(&resp, &p.name);
            let tip = match app.shortcut_text(id) {
                Some(s) => format!("{} ({s})", p.name),
                None => p.name.clone(),
            };
            let resp = if enabled {
                resp.on_hover_text(tip)
            } else {
                resp.on_disabled_hover_text(tip)
            };
            if resp.clicked() {
                clicked = Some(i);
            }
        }
        if fits < shown.len() {
            let more = ui.scroll_menu_button("»", |ui| {
                for (i, f, _) in &shown[fits..] {
                    let (Some(i), Some(_)) = (*i, f) else {
                        ui.separator();
                        continue;
                    };
                    let p = &bar.places[i];
                    let id = p.id.unwrap_or(0);
                    let tick = if app.command_checked(id) { "✔ " } else { "" };
                    let mut b = egui::Button::new(format!("{tick}{}", p.name));
                    if let Some(s) = app.shortcut_text(id) {
                        b = b.shortcut_text(s);
                    }
                    if ui.add_enabled(app.command_enabled(id), b).clicked() {
                        clicked = Some(i);
                    }
                }
            });
            crate::a11y::rename(&more.response, "More toolbar buttons");
        }
    };
    let whole = if look.wrap {
        let widths: Vec<_> = shown.iter().map(|s| (s.1.is_none(), s.2)).collect();
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for line in lines(&widths, room) {
                ui.horizontal(|ui| row(ui, line));
            }
        })
        .response
    } else if crate::platform::IS_WEB {
        egui::ScrollArea::horizontal()
            .id_salt("tool_bar_scroll")
            .scroll_source(crate::app::bar_scroll_source())
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| ui.horizontal(|ui| row(ui, 0..fits)).response)
            .inner
    } else {
        ui.horizontal(|ui| row(ui, 0..fits)).response
    };

    // the right mouse button, on a button (greyed out or not) or beside them
    if whole.container_secondary_clicked() {
        let at = ui.ctx().pointer_interact_pos();
        let hit = |r: &Rect| at.is_some_and(|at| r.contains(at));
        bar.target = rects.iter().find(|(r, _)| hit(r)).map(|r| r.1);
    }
    let target = bar.target;
    whole.container_context_menu(|ui| {
        if let Some((i, p)) = target.and_then(|i| Some((i, bar.places.get(i)?))) {
            ui.label(RichText::new(&p.name).weak());
            if ui.button("Remove from Toolbar").clicked() {
                acts.push(Act::Remove(i));
                ui.close();
            }
            let last = bar.places.len() - 1;
            if ui
                .add_enabled(i > 0, egui::Button::new("Move Left"))
                .clicked()
            {
                acts.push(Act::Move(i, i - 1));
                ui.close();
            }
            let right = i < last && !p.own;
            if ui
                .add_enabled(right, egui::Button::new("Move Right"))
                .clicked()
            {
                acts.push(Act::Move(i, i + 1));
                ui.close();
            }
            let b = egui::Button::new("Add Separator After");
            if ui.add_enabled(!p.own, b).clicked() {
                acts.push(Act::Separator(i));
                ui.close();
            }
            if let Some(plugin) = &p.plugin {
                if ui.button(format!("Hide the Buttons of {plugin}")).clicked() {
                    acts.push(Act::PluginOff(plugin.clone()));
                    ui.close();
                }
            }
            ui.separator();
        }
        if ui.button(format!("{TITLE}...")).clicked() {
            bar.window.open = true;
            ui.close();
        }
    });
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_for_commands_without_an_icon() {
        assert_eq!(initials("Join Lines"), "JL");
        assert_eq!(initials("Trim"), "Tr");
        assert_eq!(initials("ASCII -> HEX"), "AH");
        assert_eq!(initials("UTF-8-BOM"), "U8");
        assert_eq!(initials("検索"), "検索");
        assert_eq!(initials("..."), "?");
    }

    #[test]
    fn lines_of_a_toolbar_that_wraps() {
        let (b, s) = ((false, 20.0), (true, 8.0));
        let bar = [b, b, s, b, b, s, b];
        assert_eq!(lines(&bar, 200.0), std::slice::from_ref(&(0..7)));
        // the separator is where the line ends: on neither
        assert_eq!(lines(&bar, 50.0), [0..2, 3..5, 6..7]);
        assert_eq!(lines(&bar, 70.0), [0..4, 4..7]);
        // however narrow, a button on each
        assert_eq!(lines(&bar, 5.0).len(), 5);
        assert_eq!(lines(&[s, b, s], 200.0), std::slice::from_ref(&(1..2)));
        assert!(lines(&[], 200.0).is_empty());
    }

    #[test]
    fn plugins_of_commands() {
        let of = |id, label| plugin_of(id, label);
        assert_eq!(of(22000, "x").as_deref(), Some("Converter"));
        let compare = "Plugins: Compare: Set as First";
        assert_eq!(of(22100, compare).as_deref(), Some("Compare"));
        assert_eq!(of(1, "Plugins: Plugins Admin"), None);
        assert_eq!(of(1, "Lua Scripts: Run").as_deref(), Some("Lua Scripts"));
        assert_eq!(of(1, "File: New"), None);
    }
}
