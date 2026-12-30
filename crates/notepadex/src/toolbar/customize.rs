//! Settings > Customize Toolbar: the commands of the menus to tick, the
//! buttons of the toolbar in their order, and the plugins' switches.

use super::{draw_initials, face, Bar, Face, Item, Layout, Offer, Place, TITLE};
use crate::app::App;
use egui::text::{LayoutJob, TextWrapping};
use egui::{pos2, vec2, Align2, Rect, RichText, Sense, Ui};
use std::collections::BTreeMap;

const WIDTH: f32 = 720.0;
const LIST_H: f32 = 330.0;
const ROW_H: f32 = 22.0;
/// The widest name in the list of commands: its half of the window, less
/// the indent, the box and the scroll bar.
const TEXT_W: f32 = WIDTH / 2.0 - 60.0;

#[derive(Default)]
pub struct Window {
    pub open: bool,
    search: String,
    /// The button chosen in the list of the toolbar.
    selected: Option<usize>,
    /// Scroll to it.
    reveal: bool,
    /// What "Reset to Default" replaced, until something else changes.
    before_reset: Option<Layout>,
}

/// What was clicked, done once the window is drawn.
enum Do {
    Set(String, bool),
    Plugin(String, bool),
    Select(usize),
    Remove(usize),
    Move(usize, usize),
    Separator,
    Text(usize, String),
    Reset,
    Undo,
    Close,
}

/// A button being dragged to another place.
struct Dragged(usize);

pub fn show(app: &mut App, ctx: &egui::Context) {
    if !app.bar.window.open {
        return;
    }
    let mut bar = super::take(app);
    // the toolbar itself may be hidden
    bar.sync(app, ctx.input(|i| i.time));
    let mut open = true;
    let mut todo = Vec::new();
    let mut search = std::mem::take(&mut bar.window.search);
    crate::os_window::simple(ctx, "customize-toolbar", TITLE, WIDTH, &mut open, |ui| {
        window(app, &bar, &mut search, ui, &mut todo)
    });
    bar.window.search = search;
    bar.window.reveal = false;
    if !open {
        todo.push(Do::Close);
    }
    for t in todo {
        act(app, &mut bar, t);
        bar.sync(app, ctx.input(|i| i.time));
        ctx.request_repaint();
    }
    app.bar = bar;
}

fn act(app: &App, bar: &mut Bar, t: Do) {
    if !matches!(t, Do::Select(_) | Do::Close | Do::Undo | Do::Reset) {
        bar.window.before_reset = None;
    }
    match t {
        Do::Set(key, on) => {
            bar.set_on(app, &key, on);
            bar.places = bar.lay_out(app);
            bar.window.selected = bar.places.iter().position(|p| p.item.key() == Some(&key));
            bar.window.reveal = true;
        }
        Do::Plugin(name, true) => {
            bar.layout.plugins_off.remove(&name);
        }
        Do::Plugin(name, false) => {
            bar.layout.plugins_off.insert(name);
        }
        Do::Select(i) => bar.window.selected = Some(i),
        Do::Remove(i) => {
            bar.remove(i);
            bar.places = bar.lay_out(app);
            // the next one, to take several off in a row
            let last = bar.places.len().checked_sub(1);
            bar.window.selected = last.map(|l| i.min(l));
        }
        Do::Move(from, to) => {
            bar.window.selected = Some(bar.move_to(from, to));
            bar.window.reveal = true;
        }
        Do::Separator => {
            let end = bar.layout.items().len();
            let at = bar.window.selected.map_or(end, |i| (i + 1).min(end));
            bar.insert(at, Item::Separator);
            bar.window.selected = Some(at);
            bar.window.reveal = true;
        }
        Do::Text(i, new) => {
            let own = bar.places.get(i).is_some_and(|p| p.own);
            let mut items = bar.items_with_own(i);
            let i = if own { items.len() - 1 } else { i };
            if let Some(Item::Button { text, .. }) = items.get_mut(i) {
                *text = new;
                bar.layout.set_items(items);
                bar.window.selected = Some(i);
            }
        }
        Do::Reset => {
            bar.window.before_reset = Some(std::mem::take(&mut bar.layout));
            bar.window.selected = None;
        }
        Do::Undo => {
            if let Some(l) = bar.window.before_reset.take() {
                bar.layout = l;
            }
        }
        Do::Close => {
            bar.window = Window::default();
        }
    }
}

fn window(app: &App, bar: &Bar, search: &mut String, ui: &mut Ui, todo: &mut Vec<Do>) {
    let phone = crate::narrow::phone(ui.ctx());
    crate::narrow::beside(ui, |ui| {
        let gap = ui.spacing().item_spacing.x;
        let w = if phone {
            ui.available_width()
        } else {
            (ui.available_width() - gap) / 2.0
        };
        ui.vertical(|ui| {
            ui.set_width(w);
            commands(app, bar, search, ui, todo);
        });
        ui.vertical(|ui| {
            ui.set_width(w);
            buttons(app, bar, ui, todo);
        });
    });
    ui.add_space(4.0);
    plugins(bar, ui, todo);
    ui.separator();
    ui.horizontal(|ui| {
        if bar.window.before_reset.is_some() {
            if ui.button("Undo Reset").clicked() {
                todo.push(Do::Undo);
            }
        } else {
            let changed = bar.layout != Layout::default();
            if ui
                .add_enabled(changed, egui::Button::new("Reset to Default"))
                .on_hover_text("Notepad++'s toolbar, with the buttons of every plugin")
                .clicked()
            {
                todo.push(Do::Reset);
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Close").clicked() {
                todo.push(Do::Close);
            }
        });
    });
}

/// The commands, by their menus; those that match when something is typed.
fn commands(app: &App, bar: &Bar, search: &mut String, ui: &mut Ui, todo: &mut Vec<Do>) {
    ui.label(RichText::new("Menu commands").strong());
    let field = egui::TextEdit::singleline(search)
        .hint_text("Search the commands")
        .desired_width(f32::INFINITY);
    let field = ui.add(field);
    crate::a11y::rename(&field, "Search the commands");
    let words: Vec<String> = search.split_whitespace().map(str::to_lowercase).collect();
    let list = egui::ScrollArea::vertical()
        .id_salt("toolbar_commands")
        .max_height(LIST_H)
        .min_scrolled_height(LIST_H)
        .auto_shrink(false);
    if words.is_empty() {
        let mut menus: Vec<(&str, Vec<&Offer>)> = Vec::new();
        for o in &bar.offers {
            let menu = o.place().0;
            match menus.iter_mut().find(|(m, _)| *m == menu) {
                Some((_, all)) => all.push(o),
                None => menus.push((menu, vec![o])),
            }
        }
        list.show(ui, |ui| {
            for (menu, all) in menus {
                egui::CollapsingHeader::new(crate::native_lang::ui(menu))
                    .id_salt(("toolbar_menu", menu))
                    .show(ui, |ui| {
                        for o in all {
                            command(app, bar, ui, o, &o.place().1, todo);
                        }
                    });
            }
        });
        return;
    }
    let found: Vec<(&Offer, String)> = bar
        .offers
        .iter()
        .filter_map(|o| {
            let shown = o.label.replace(": ", " > ");
            // the name in the program's language, and in English
            let all = format!("{shown} {}", super::title(app, o.id, o.name())).to_lowercase();
            words.iter().all(|w| all.contains(w)).then_some((o, shown))
        })
        .collect();
    if found.is_empty() {
        list.show(ui, |ui| ui.label("No matching commands"));
        return;
    }
    let row = ui.spacing().interact_size.y;
    list.show_rows(ui, row, found.len(), |ui, rows| {
        for (o, shown) in &found[rows] {
            command(app, bar, ui, o, shown, todo);
        }
    });
}

fn command(app: &App, bar: &Bar, ui: &mut Ui, o: &Offer, shown: &str, todo: &mut Vec<Do>) {
    let shown = &*crate::native_lang::ui(shown);
    let mut on = bar.is_on(&o.key);
    ui.push_id(&o.key, |ui| {
        ui.horizontal(|ui| {
            // one line, however long the path is
            let font = egui::TextStyle::Button.resolve(ui.style());
            let colour = egui::Color32::PLACEHOLDER;
            let mut text = LayoutJob::simple_singleline(shown.into(), font, colour);
            text.wrap = TextWrapping::truncate_at_width(TEXT_W.min(ui.available_width() - 28.0));
            let resp = ui.checkbox(&mut on, text);
            let resp = match app.shortcut_text(o.id) {
                Some(s) => resp.on_hover_text(format!("{shown} ({s})")),
                None => resp.on_hover_text(shown),
            };
            if resp.changed() {
                todo.push(Do::Set(o.key.clone(), on));
            }
        });
    });
}

/// The buttons in their order: drag them, or use the buttons below.
fn buttons(app: &App, bar: &Bar, ui: &mut Ui, todo: &mut Vec<Do>) {
    ui.label(RichText::new("On the toolbar").strong());
    let selected = bar.window.selected.filter(|i| *i < bar.places.len());
    egui::ScrollArea::vertical()
        .id_salt("toolbar_buttons")
        .max_height(LIST_H - 32.0)
        .min_scrolled_height(LIST_H - 32.0)
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, p) in bar.places.iter().enumerate() {
                place(app, bar, ui, i, p, selected == Some(i), todo);
            }
            if bar.places.is_empty() {
                ui.label("Nothing: tick commands on the left.");
            }
        });
    ui.add_space(4.0);
    let chosen = selected.map(|i| (i, &bar.places[i]));
    ui.horizontal(|ui| {
        let up = chosen.filter(|(i, _)| *i > 0);
        if ui
            .add_enabled(up.is_some(), egui::Button::new("Move Up"))
            .clicked()
        {
            todo.extend(up.map(|(i, _)| Do::Move(i, i - 1)));
        }
        let end = bar.layout.items().len();
        let down = chosen.filter(|(i, _)| i + 1 < end);
        if ui
            .add_enabled(down.is_some(), egui::Button::new("Move Down"))
            .clicked()
        {
            todo.extend(down.map(|(i, _)| Do::Move(i, i + 1)));
        }
        if ui.button("Add Separator").clicked() {
            todo.push(Do::Separator);
        }
        if ui
            .add_enabled(chosen.is_some(), egui::Button::new("Remove"))
            .clicked()
        {
            todo.extend(chosen.map(|(i, _)| Do::Remove(i)));
        }
    });
    ui.horizontal(|ui| {
        ui.label("Text on the button:");
        let button = chosen.and_then(|(i, p)| match &p.item {
            Item::Button { text, .. } => Some((i, p, text.clone())),
            Item::Separator => None,
        });
        let (mut text, hint) = match &button {
            Some((_, p, text)) => {
                let hint = match face(app, bar, p, true) {
                    Face::Initials(t) => t,
                    _ => crate::native_lang::ui("None").into_owned(),
                };
                (text.clone(), hint)
            }
            None => Default::default(),
        };
        let field = egui::TextEdit::singleline(&mut text)
            .id_salt("toolbar_button_text")
            .hint_text(hint)
            .char_limit(24)
            .desired_width(f32::INFINITY);
        let field = ui.add_enabled(button.is_some(), field);
        crate::a11y::rename(&field, "Text on the button");
        if let Some((i, ..)) = button.filter(|_| field.changed()) {
            todo.push(Do::Text(i, text));
        }
    });
}

/// A row of the list of buttons.
fn place(
    app: &App,
    bar: &Bar,
    ui: &mut Ui,
    i: usize,
    p: &Place,
    selected: bool,
    todo: &mut Vec<Do>,
) {
    let size = vec2(ui.available_width(), ROW_H);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let gone = p.id.is_none() && p.item != Item::Separator;
    let name = if p.item == Item::Separator {
        crate::native_lang::ui("Separator").into_owned()
    } else if gone {
        format!("{} (not available)", p.name)
    } else if p.hidden {
        format!("{} (hidden with its plugin)", p.name)
    } else {
        p.name.clone()
    };
    crate::a11y::item(&resp, &name, selected);
    if selected && bar.window.reveal {
        ui.scroll_to_rect(rect, None);
    }
    let v = ui.visuals();
    let back = if selected {
        v.selection.bg_fill
    } else if resp.hovered() {
        v.widgets.hovered.weak_bg_fill
    } else {
        egui::Color32::TRANSPARENT
    };
    let mut colour = if selected {
        v.selection.stroke.color
    } else {
        v.text_color()
    };
    if gone || p.hidden {
        colour = colour.gamma_multiply(0.7);
    }
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, back);
    let c = rect.center().y;
    if p.item == Item::Separator {
        let x = rect.x_range().shrink(8.0);
        painter.hline(x, c, egui::Stroke::new(1.0, app.theme.line));
    } else {
        let icon = Rect::from_center_size(
            pos2(rect.left() + 16.0, c),
            crate::app::icon_size(ui.ctx(), 16.0),
        );
        match face(app, bar, p, true) {
            Face::Icon(t) | Face::IconText(t, _) => {
                crate::app::paint_icon(&painter, t, icon, icon.size());
            }
            Face::Text(_) | Face::Initials(_) => {
                draw_initials(ui, icon, &super::initials(&p.name), colour)
            }
        }
        painter.text(
            pos2(rect.left() + 32.0, c),
            Align2::LEFT_CENTER,
            &name,
            egui::TextStyle::Body.resolve(ui.style()),
            colour,
        );
    }
    if resp.clicked() {
        todo.push(Do::Select(i));
    }
    resp.dnd_set_drag_payload(Dragged(i));
    if resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    // dropped on the upper half of a row: before it
    let below = |pos: Option<egui::Pos2>| pos.is_some_and(|q| q.y > c);
    let pointer = ui.ctx().pointer_interact_pos();
    if resp.dnd_hover_payload::<Dragged>().is_some() {
        let y = if below(pointer) {
            rect.bottom() - 1.0
        } else {
            rect.top() + 1.0
        };
        let line = egui::Stroke::new(2.0, crate::dialog::accent(ui.visuals()));
        painter.hline(rect.x_range(), y, line);
    }
    if let Some(d) = resp.dnd_release_payload::<Dragged>() {
        let mut to = i + usize::from(below(pointer));
        // the places after it move up once it is taken out
        if d.0 < to {
            to -= 1;
        }
        if d.0 != to {
            todo.push(Do::Move(d.0, to));
        }
    }
}

/// A switch for each plugin: whether its buttons are shown.
fn plugins(bar: &Bar, ui: &mut Ui, todo: &mut Vec<Do>) {
    let mut all: BTreeMap<&str, usize> = BTreeMap::new();
    for name in bar.offers.iter().filter_map(|o| o.plugin.as_deref()) {
        all.entry(name).or_default();
    }
    for name in &bar.layout.plugins_off {
        all.entry(name).or_default();
    }
    for p in &bar.places {
        if let Some(name) = &p.plugin {
            *all.entry(name).or_default() += 1;
        }
    }
    if all.is_empty() {
        return;
    }
    ui.label(RichText::new("Show the buttons of these plugins").strong());
    egui::ScrollArea::vertical()
        .id_salt("toolbar_plugins")
        .max_height(74.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (name, count) in all {
                    let mut on = !bar.layout.plugins_off.contains(name);
                    let text = match count {
                        0 => crate::native_lang::name(name).into_owned(),
                        n => format!("{} ({n})", crate::native_lang::name(name)),
                    };
                    let resp = ui
                        .add_enabled(count > 0 || !on, egui::Checkbox::new(&mut on, text))
                        .on_disabled_hover_text(
                            "It has no buttons yet: tick its commands in the list above",
                        );
                    if resp.changed() {
                        todo.push(Do::Plugin(name.to_string(), on));
                    }
                }
            });
        });
}
